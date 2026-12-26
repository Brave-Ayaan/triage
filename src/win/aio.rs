//! A temporary file with many reads or writes under way at once, through a completion port.

use super::{Owned, wide};
use std::mem::ManuallyDrop;
use std::path::Path;
use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::core::{Error, PCWSTR};

/// Memory and offsets for unbuffered access are multiples of this. It fits every common drive.
pub const SECTOR: usize = 4096;

pub struct TempFile {
    port: Owned,
    file: Owned,
}

impl TempFile {
    /// Creates the file. Windows deletes it when it closes, also after a crash of the program.
    pub fn create(path: &Path) -> windows::core::Result<Self> {
        // Past Windows' own cache, so the drive is measured and not the memory.
        let flags = FILE_FLAG_OVERLAPPED | FILE_FLAG_NO_BUFFERING | FILE_FLAG_DELETE_ON_CLOSE | FILE_ATTRIBUTE_TEMPORARY;
        let w = wide(path);
        // SAFETY: the path ends with a zero. Both handles are closed by `Owned`.
        unsafe {
            let access = (GENERIC_READ | GENERIC_WRITE).0;
            // CREATE_NEW never opens something that is there already, such as a link to another file.
            let file = Owned(CreateFileW(PCWSTR(w.as_ptr()), access, FILE_SHARE_NONE, None, CREATE_NEW, flags, None)?);
            let port = Owned(CreateIoCompletionPort(file.0, None, 0, 1)?);
            Ok(TempFile { port, file })
        }
    }

    /// Keeps `depth` blocks of `size` bytes under way. `next` prepares the memory of a block and says
    /// where it goes, or `None` to stop. `done` hears about each finished one.
    ///
    /// It only returns when nothing is under way any more, because Windows writes into the memory
    /// until then.
    pub fn run(
        &self,
        write: bool,
        depth: usize,
        size: usize,
        next: &mut dyn FnMut(&mut [u8]) -> Option<u64>,
        done: &mut dyn FnMut(u64, &[u8]),
    ) -> windows::core::Result<()> {
        assert!(size.is_multiple_of(SECTOR) && size > 0 && depth > 0);
        // Not zeros, so that every page is there before the clock runs.
        let (n, mut memory) = (depth * size + SECTOR, Vec::new());
        memory.try_reserve_exact(n).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        memory.resize(n, 1u8);
        // Freed at the end, and never when this is left while Windows may still write there.
        let mut whole = ManuallyDrop::new((memory, vec![OVERLAPPED::default(); depth]));
        let (memory, asks) = &mut *whole;
        let skip = memory.as_ptr().align_offset(SECTOR);
        // Raw pointers from here on: Rust must not assume that nobody else writes there.
        let memory = memory[skip..].as_mut_ptr();
        let asks = asks.as_mut_ptr();
        let (mut under_way, mut failed) = (0usize, None);
        // SAFETY: slot `i` has its own part of `memory` and its own OVERLAPPED, and both live until the
        // loop below has seen the end of every request. A slice of a part exists only while no request
        // uses that part.
        unsafe {
            let mut start = |i: usize| -> windows::core::Result<bool> {
                let part = memory.add(i * size);
                let Some(at) = next(std::slice::from_raw_parts_mut(part, size)) else { return Ok(false) };
                let ask = asks.add(i);
                ask.write(OVERLAPPED::default());
                (*ask).Anonymous.Anonymous.Offset = at as u32;
                (*ask).Anonymous.Anonymous.OffsetHigh = (at >> 32) as u32;
                let r = if write {
                    WriteFile(self.file.0, Some(std::slice::from_raw_parts(part, size)), None, Some(ask))
                } else {
                    ReadFile(self.file.0, Some(std::slice::from_raw_parts_mut(part, size)), None, Some(ask))
                };
                match r {
                    // The port also hears of requests that ended at once.
                    Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(e),
                    _ => Ok(true),
                }
            };
            for i in 0..depth {
                match start(i) {
                    Ok(true) => under_way += 1,
                    Ok(false) => break,
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            while under_way > 0 {
                let (mut bytes, mut key, mut ask) = (0, 0, std::ptr::null_mut());
                let r = GetQueuedCompletionStatus(self.port.0, &mut bytes, &mut key, &mut ask, u32::MAX);
                if ask.is_null() {
                    // The port itself broke. The requests may still run, so their memory stays.
                    return Err(r.err().unwrap_or(E_FAIL.into()));
                }
                under_way -= 1;
                let i = ask.offset_from(asks) as usize;
                let at = (*ask).Anonymous.Anonymous.Offset as u64 | ((*ask).Anonymous.Anonymous.OffsetHigh as u64) << 32;
                match r {
                    Ok(()) if bytes as usize == size => done(at, std::slice::from_raw_parts(memory.add(i * size), size)),
                    // A short block would count as a very fast one.
                    Ok(()) => failed = failed.or(Some(Error::new(E_FAIL, "a block came back short"))),
                    Err(e) => failed = failed.or(Some(e)),
                }
                if failed.is_none() {
                    match start(i) {
                        Ok(more) => under_way += more as usize,
                        Err(e) => failed = Some(e),
                    }
                }
            }
        }
        drop(ManuallyDrop::into_inner(whole));
        failed.map_or(Ok(()), Err)
    }
}
