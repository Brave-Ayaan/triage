//! A private two-way line between Triage and its elevated helper: a named pipe that only this PC
//! can reach, carrying one JSON message per line.

use super::{Owned, wide};
use serde::{Serialize, de::DeserializeOwned};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Pipes::*;
use windows::core::PCWSTR;

const MAX_BYTES: usize = 256 * 1024 * 1024;

fn path(token: &str) -> String {
    format!(r"\\.\pipe\triage-{token}")
}

pub struct Wire {
    f: File,
    buf: Vec<u8>,
}

impl Wire {
    fn handle(&self) -> HANDLE {
        HANDLE(self.f.as_raw_handle())
    }

    /// The app's end. Fails when the name exists already, so nobody can sit there first.
    pub fn create(token: &str) -> Result<Self, String> {
        let p = wide(path(token));
        // SAFETY: NUL-terminated name; the handle is owned by the file from here on. The default
        // access list lets only this user, administrators and the system write.
        unsafe {
            let h = CreateNamedPipeW(
                PCWSTR(p.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                1 << 16,
                1 << 16,
                0,
                None,
            );
            if h == INVALID_HANDLE_VALUE {
                return Err(windows::core::Error::from_thread().message());
            }
            Ok(Wire { f: File::from_raw_handle(h.0), buf: vec![] })
        }
    }

    /// Waits until the process `pid` connects. Anyone else is sent away.
    pub fn accept(&self, pid: u32) -> Result<(), String> {
        loop {
            // SAFETY: the handle is a pipe made by `create`.
            unsafe {
                if let Err(e) = ConnectNamedPipe(self.handle(), None)
                    && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
                {
                    return Err(e.message());
                }
                let mut who = 0;
                let _ = GetNamedPipeClientProcessId(self.handle(), &mut who);
                if who == pid {
                    return Ok(());
                }
                let _ = DisconnectNamedPipe(self.handle());
                if who == std::process::id() {
                    return Err("the helper ended before it answered".into());
                }
            }
        }
    }

    /// The helper's end, and the process that owns the other one.
    pub fn connect(token: &str) -> Result<(Self, u32), String> {
        use std::os::windows::fs::OpenOptionsExt;
        // SECURITY_IDENTIFICATION: the other end may see who this is, never act as it.
        let f = File::options().read(true).write(true).security_qos_flags(0x1_0000).open(path(token)).map_err(|e| e.to_string())?;
        let (w, mut pid) = (Wire { f, buf: vec![] }, 0);
        // SAFETY: valid pipe handle and out pointer.
        unsafe { GetNamedPipeServerProcessId(w.handle(), &mut pid).map_err(|e| e.message())? };
        Ok((w, pid))
    }

    pub fn send(&mut self, v: &impl Serialize) -> Result<(), String> {
        let mut text = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        text.push(b'\n');
        self.f.write_all(&text).map_err(|_| "the connection to the helper ended".into())
    }

    /// Waits until the other end has read everything. Closing at once would drop the rest.
    pub fn delivered(&self) {
        let _ = self.f.sync_all();
    }

    /// A message if one is there. Never waits: a pipe handle does one thing at a time, so a thread
    /// that waits for a message could not send one.
    pub fn poll<T: DeserializeOwned>(&mut self) -> Result<Option<T>, String> {
        // What has arrived counts, also when the other end is gone by now.
        if let Some(v) = self.take()? {
            return Ok(Some(v));
        }
        let mut n = 0;
        // SAFETY: only asks how many bytes are waiting.
        unsafe { PeekNamedPipe(self.handle(), None, 0, None, Some(&mut n), None).map_err(|_| "the connection to the helper ended")? };
        if n > 0 {
            self.fill(n as usize)?;
        }
        self.take()
    }

    /// Waits for the next message.
    pub fn recv<T: DeserializeOwned>(&mut self) -> Result<T, String> {
        loop {
            if let Some(v) = self.take()? {
                return Ok(v);
            }
            self.fill(1 << 16)?;
        }
    }

    fn fill(&mut self, n: usize) -> Result<(), String> {
        let at = self.buf.len();
        self.buf.resize(at + n.min(1 << 16), 0);
        let got = self.f.read(&mut self.buf[at..]).unwrap_or(0);
        self.buf.truncate(at + got);
        if got == 0 || self.buf.len() > MAX_BYTES {
            return Err("the connection to the helper ended".into());
        }
        Ok(())
    }

    fn take<T: DeserializeOwned>(&mut self) -> Result<Option<T>, String> {
        let Some(i) = self.buf.iter().position(|b| *b == b'\n') else { return Ok(None) };
        let line: Vec<u8> = self.buf.drain(..=i).collect();
        serde_json::from_slice(&line).map(Some).map_err(|_| "the helper sent something unreadable".into())
    }
}

/// Connects to a waiting pipe when `child` ends, so `accept` never waits for a dead helper.
pub fn wake_when_gone(child: &Owned, token: &str) {
    use windows::Win32::System::Threading::*;
    let mut h = HANDLE::default();
    // SAFETY: duplicates a live handle into this process; the thread below closes the copy.
    unsafe {
        let me = GetCurrentProcess();
        if DuplicateHandle(me, child.0, me, &mut h, 0, false, DUPLICATE_SAME_ACCESS).is_err() {
            return;
        }
    }
    let (h, p) = (h.0 as isize, path(token));
    std::thread::spawn(move || {
        let h = Owned(HANDLE(h as *mut _));
        // SAFETY: the duplicated handle stays open until this thread ends.
        unsafe { WaitForSingleObject(h.0, INFINITE) };
        let _ = File::options().read(true).write(true).open(p);
        std::thread::sleep(Duration::from_millis(50));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper may end right after its last answer.
    #[test]
    fn messages_that_arrived_survive_the_end_of_the_other_side() {
        let token = crate::win::security::random_token();
        let mut a = Wire::create(&token).unwrap();
        let t = std::thread::spawn(move || {
            let mut b = Wire::connect(&token).unwrap().0;
            b.send(&1u32).unwrap();
            b.send(&2u32).unwrap();
            b.delivered();
        });
        a.accept(std::process::id()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(a.poll::<u32>().unwrap(), Some(1));
        t.join().unwrap();
        assert_eq!(a.poll::<u32>().unwrap(), Some(2));
        assert!(a.poll::<u32>().is_err());
    }

    #[test]
    fn talks_both_ways() {
        let token = crate::win::security::random_token();
        let mut a = Wire::create(&token).unwrap();
        assert!(Wire::create(&token).is_err(), "the name can only be taken once");
        let t = std::thread::spawn(move || {
            let (mut b, pid) = Wire::connect(&token).unwrap();
            assert_eq!(pid, std::process::id());
            let v: Vec<u32> = b.recv().unwrap();
            assert_eq!(b.poll::<u32>().unwrap(), None);
            b.send(&v.len()).unwrap();
            // The other end closes: waiting ends with an error, not for ever.
            assert!(b.recv::<u32>().is_err() && b.poll::<u32>().is_err());
        });
        a.accept(std::process::id()).unwrap();
        a.send(&vec![7u32; 100_000]).unwrap();
        assert_eq!(a.recv::<usize>().unwrap(), 100_000);
        drop(a);
        t.join().unwrap();
    }
}
