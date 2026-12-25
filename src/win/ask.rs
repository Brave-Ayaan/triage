//! How `triage lag` asks the watcher: a named pipe that says one thing to whoever connects and
//! closes. The watcher never reads from it, so there is nothing anybody could send to it.

use super::{Owned, security, wide};
use std::io::Read;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

/// The longest answer. It is also the size of the buffer, so writing never waits for the reader.
pub const MOST: usize = 16 * 1024;
/// How many may be connected at once.
const PLACES: u32 = 4;

fn path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

/// Who may connect: this user, on this PC, from a program with normal rights. Not the network, not
/// other users, and no sandboxed programs of this user.
fn rights() -> Result<String, String> {
    let me = security::user_of(std::process::id()).ok_or("Windows did not say who this is")?;
    Ok(format!("D:P(D;;GA;;;NU)(A;;GA;;;{me})S:(ML;;NRNWNX;;;ME)"))
}

/// One waiting end of the pipe. The boxed structure must not move while Windows waits with it.
struct End {
    pipe: Owned,
    event: Owned,
    wait: Box<OVERLAPPED>,
}

impl Drop for End {
    fn drop(&mut self) {
        // SAFETY: Windows must be done with `wait` before it is freed.
        unsafe {
            if CancelIoEx(self.pipe.0, Some(&*self.wait)).is_ok() {
                let mut n = 0;
                let _ = GetOverlappedResult(self.pipe.0, &*self.wait, &mut n, true);
            }
        }
    }
}

pub struct Server {
    name: String,
    end: End,
    /// Answered, and maybe not read yet.
    old: Vec<Owned>,
}

fn end(name: &str, first: bool) -> Result<End, String> {
    let (n, sddl) = (wide(path(name)), wide(rights()?));
    let text = |e: windows::core::Error| e.message();
    // SAFETY: the descriptor is freed after the pipe is made; every handle has an owner; `wait` is
    // boxed and outlives the request (see `Drop`).
    unsafe {
        let event = Owned(CreateEventW(None, true, false, None).map_err(text)?);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut sd, None).map_err(text)?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        // Outbound: nobody can write to it. The first one fails when the name is taken already.
        let mut open = PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED;
        if first {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let mode = PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let h = CreateNamedPipeW(PCWSTR(n.as_ptr()), open, mode, PLACES, MOST as u32, 0, 0, Some(&sa));
        let failed = windows::core::Error::from_thread();
        LocalFree(Some(HLOCAL(sd.0)));
        if h == INVALID_HANDLE_VALUE {
            return Err(failed.message());
        }
        let mut e = End { pipe: Owned(h), wait: Box::new(OVERLAPPED { hEvent: event.0, ..Default::default() }), event };
        match ConnectNamedPipe(e.pipe.0, Some(&mut *e.wait)) {
            Err(x) if x.code() == ERROR_PIPE_CONNECTED.to_hresult() => SetEvent(e.event.0).map_err(text)?,
            Err(x) if x.code() != ERROR_IO_PENDING.to_hresult() => return Err(x.message()),
            _ => {}
        }
        Ok(e)
    }
}

impl Server {
    pub fn new(name: &str) -> Result<Self, String> {
        Ok(Server { name: name.into(), end: end(name, true)?, old: vec![] })
    }

    /// Set when somebody connected.
    pub fn event(&self) -> HANDLE {
        self.end.event.0
    }

    /// Gives the one who connected the answer, and waits for the next.
    pub fn answer(&mut self, text: &str) -> Result<(), String> {
        // The new end first: with none left, another program could take the name.
        let next = end(&self.name, false)?;
        let done = std::mem::replace(&mut self.end, next);
        let bytes = &text.as_bytes()[..text.len().min(MOST)];
        // SAFETY: the buffer and `o` live until the write is over: it fits the pipe's buffer, and
        // if Windows waits all the same, it is cancelled first.
        unsafe {
            let event = Owned(CreateEventW(None, true, false, None).map_err(|e| e.message())?);
            let (mut o, mut n) = (OVERLAPPED { hEvent: event.0, ..Default::default() }, 0);
            if WriteFile(done.pipe.0, Some(bytes), None, Some(&mut o)).is_err() && GetLastError() == ERROR_IO_PENDING {
                if WaitForSingleObject(event.0, 200) != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(done.pipe.0, Some(&o));
                }
                let _ = GetOverlappedResult(done.pipe.0, &o, &mut n, true);
            }
        }
        // Closing right away would take the text from a reader that is not that fast.
        if self.old.len() as u32 >= PLACES - 2 {
            self.old.remove(0);
        }
        let mut done = done;
        let pipe = std::mem::replace(&mut done.pipe, Owned(HANDLE::default()));
        self.old.push(pipe);
        Ok(())
    }

    /// Closes the ends that were answered before.
    pub fn close_old(&mut self) {
        self.old.clear();
    }
}

/// What the watcher says. Fails when it does not run, or when the other end is somebody else.
pub fn ask(name: &str) -> Result<String, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    let (tx, rx) = std::sync::mpsc::channel();
    let p = path(name);
    std::thread::spawn(move || {
        let get = || -> Result<String, String> {
            // SECURITY_IDENTIFICATION: the other end may see who this is, never act as it.
            let f = std::fs::File::options().read(true).security_qos_flags(0x1_0000).open(p).map_err(|e| e.to_string())?;
            let mut pid = 0;
            // SAFETY: valid pipe handle and out pointer.
            unsafe { GetNamedPipeServerProcessId(HANDLE(f.as_raw_handle()), &mut pid).map_err(|e| e.message())? };
            let me = security::user_of(std::process::id());
            if me.is_none() || security::user_of(pid) != me {
                return Err("another user answered instead of the watcher".into());
            }
            let mut out = Vec::new();
            // The end of the pipe is an error for Windows. What came before it counts.
            let _ = f.take(MOST as u64).read_to_end(&mut out);
            String::from_utf8(out).map_err(|_| "the watcher sent something unreadable".into())
        };
        let _ = tx.send(get());
    });
    rx.recv_timeout(std::time::Duration::from_secs(20)).map_err(|_| "the watcher does not answer")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_answers_this_user_and_cannot_be_written_to() {
        let name = format!("triage-test-ask-{}", std::process::id());
        let mut s = Server::new(&name).unwrap();
        assert!(Server::new(&name).is_err(), "the name can only be taken once");
        assert!(std::fs::File::options().write(true).open(path(&name)).is_err(), "nobody can send it anything");
        let long = "x".repeat(MOST + 500);
        for text in ["one", "two", &long, "four", "five"] {
            let n = name.clone();
            let t = std::thread::spawn(move || ask(&n));
            // SAFETY: the event lives as long as the server.
            assert_eq!(unsafe { WaitForSingleObject(s.event(), 10_000) }, WAIT_OBJECT_0);
            s.answer(text).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            s.close_old();
            assert_eq!(t.join().unwrap().unwrap(), text[..text.len().min(MOST)]);
        }
        // Somebody who connects and never reads holds nobody up.
        let lazy: Vec<_> = (0..3)
            .map(|_| {
                let f = std::fs::File::open(path(&name)).unwrap();
                s.answer(&long).unwrap();
                f
            })
            .collect();
        drop((lazy, s));
        assert!(ask(&name).is_err());
    }

    #[test]
    fn only_this_user_is_on_the_list() {
        let r = rights().unwrap();
        assert!(r.starts_with("D:P(D;;GA;;;NU)(A;;GA;;;S-1-") && r.matches("(A;").count() == 1, "{r}");
    }
}
