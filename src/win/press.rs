//! Windows' own compression for files that are read but rarely written: the one of `compact /exe`.
//! Programs read such a file like any other, and Windows unpacks it by itself when something writes to it.

use super::{Owned, wide};
use std::path::Path;
use windows::Win32::Foundation::{ERROR_COMPRESSION_NOT_BENEFICIAL, ERROR_OBJECT_NOT_EXTERNALLY_BACKED, FILETIME, GENERIC_READ};
use windows::Win32::Storage::Compression::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_DELETE_EXTERNAL_BACKING, FSCTL_GET_EXTERNAL_BACKING, FSCTL_SET_EXTERNAL_BACKING};
use windows::core::PCWSTR;

/// Windows compresses blocks of this size, each on its own.
pub const BLOCK: usize = 16 * 1024;

/// A file that is open for reading and for this kind of compression, and that nobody can write to meanwhile.
pub struct Open(Owned);

/// For a thread that works for minutes while nobody waits: everything else goes first.
pub fn stay_back() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    // SAFETY: only concerns the calling thread.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// Whether the drive has the one file system that can do this.
pub fn supported(letter: char) -> bool {
    let w = wide(format!("{letter}:\\"));
    let mut name = [0; 16];
    // SAFETY: NUL-terminated path, and the buffer is passed with its size.
    unsafe { GetVolumeInformationW(PCWSTR(w.as_ptr()), None, None, None, None, Some(&mut name)).is_ok() && super::unwide(&name) == "NTFS" }
}

fn message(e: windows::core::Error) -> String {
    match e.code().0 as u32 & 0xffff {
        5 => "Windows denied access".into(),
        32 | 33 => "it is in use".into(),
        _ => e.message(),
    }
}

impl Open {
    /// Never follows a link, and never fetches a file from the cloud.
    pub fn new(p: &Path) -> Result<Open, String> {
        let s = p.to_string_lossy();
        let w = if s.starts_with(r"\\") { wide(p) } else { wide(format!(r"\\?\{s}")) };
        // Someone who may only read a file must not change how it is stored either.
        let access = GENERIC_READ.0 | FILE_WRITE_ATTRIBUTES.0;
        let flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_SEQUENTIAL_SCAN;
        // SAFETY: NUL-terminated path; the handle is closed by `Owned`.
        let h = unsafe { CreateFileW(PCWSTR(w.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_DELETE, None, OPEN_EXISTING, flags, None) };
        let o = Open(Owned(h.map_err(message)?));
        // Reading it here must not look as if the user had opened it.
        let leave = FILETIME { dwLowDateTime: u32::MAX, dwHighDateTime: u32::MAX };
        // SAFETY: an open handle and a value that lives during the call.
        unsafe { SetFileTime(o.0.0, None, Some(&leave), Some(&leave)).map_err(message)? };
        Ok(o)
    }

    fn ask(&self, code: u32, input: &[u32], out: &mut [u32]) -> windows::core::Result<()> {
        let mut n = 0;
        let i = (!input.is_empty()).then_some(input.as_ptr().cast());
        let o = (!out.is_empty()).then_some(out.as_mut_ptr().cast());
        // SAFETY: both buffers are passed with their sizes in bytes and live during the call.
        unsafe { DeviceIoControl(self.0.0, code, i, size_of_val(input) as u32, o, size_of_val(out) as u32, Some(&mut n), None) }
    }

    /// Whether it is compressed this way already.
    pub fn pressed(&self) -> bool {
        self.ask(FSCTL_GET_EXTERNAL_BACKING, &[], &mut [0; 8]).is_ok()
    }

    /// Compresses it. False when that would not make it smaller, and then it stays as it is.
    pub fn press(&self, strong: bool) -> Result<bool, String> {
        let how = if strong { FILE_PROVIDER_COMPRESSION_LZX } else { FILE_PROVIDER_COMPRESSION_XPRESS16K };
        // WOF_EXTERNAL_INFO {version, provider} and FILE_PROVIDER_EXTERNAL_INFO_V1 {version, algorithm, flags}.
        match self.ask(FSCTL_SET_EXTERNAL_BACKING, &[1, WOF_PROVIDER_FILE, 1, how, 0], &mut []) {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_COMPRESSION_NOT_BENEFICIAL.to_hresult() => Ok(false),
            Err(e) => Err(message(e)),
        }
    }

    /// Stores it the normal way again. False when it already was.
    pub fn loosen(&self) -> Result<bool, String> {
        match self.ask(FSCTL_DELETE_EXTERNAL_BACKING, &[], &mut []) {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_OBJECT_NOT_EXTERNALLY_BACKED.to_hresult() => Ok(false),
            Err(e) => Err(message(e)),
        }
    }

    /// Length and the space it takes on the drive.
    pub fn sizes(&self) -> Option<(u64, u64)> {
        let mut i = FILE_STANDARD_INFO::default();
        let mut c = FILE_COMPRESSION_INFO::default();
        // SAFETY: both structures match their classes and sizes.
        unsafe {
            GetFileInformationByHandleEx(self.0.0, FileStandardInfo, (&raw mut i).cast(), size_of_val(&i) as u32).ok()?;
            GetFileInformationByHandleEx(self.0.0, FileCompressionInfo, (&raw mut c).cast(), size_of_val(&c) as u32).ok()?;
        }
        // For a compressed file only the second one knows what is really stored.
        let real = if self.pressed() { c.CompressedFileSize } else { i.AllocationSize };
        Some((i.EndOfFile.max(0) as u64, real.max(0) as u64))
    }

    /// Reads up to a buffer full from this place on.
    pub fn read(&self, at: u64, buf: &mut [u8]) -> usize {
        let mut o = windows::Win32::System::IO::OVERLAPPED::default();
        (o.Anonymous.Anonymous.Offset, o.Anonymous.Anonymous.OffsetHigh) = (at as u32, (at >> 32) as u32);
        let mut n = 0;
        // SAFETY: the handle is synchronous, so the buffers are only used during the call.
        let r = unsafe { ReadFile(self.0.0, Some(buf), Some(&mut n), Some(&mut o)) };
        if r.is_ok() { n as usize } else { 0 }
    }
}

/// Compresses in memory only, to see what it would bring.
pub struct Trial(COMPRESSOR_HANDLE);

impl Trial {
    pub fn new() -> Option<Trial> {
        let mut h = COMPRESSOR_HANDLE::default();
        // SAFETY: a valid out pointer; closed on drop.
        unsafe { CreateCompressor(COMPRESS_ALGORITHM(COMPRESS_ALGORITHM_XPRESS_HUFF.0 | COMPRESS_RAW), None, &mut h).ok()? };
        Some(Trial(h))
    }
    /// The size of a block afterwards, never more than before.
    pub fn size(&self, b: &[u8]) -> usize {
        let mut out = vec![0u8; b.len() * 2 + 1024];
        let mut n = 0;
        // SAFETY: both buffers are passed with their sizes.
        let r = unsafe { Compress(self.0, Some(b.as_ptr().cast()), b.len(), Some(out.as_mut_ptr().cast()), out.len(), &mut n) };
        if r.is_ok() { n.min(b.len()) } else { b.len() }
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        // SAFETY: created in `new` and closed once.
        unsafe {
            let _ = CloseCompressor(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn a_file_gets_smaller_reads_the_same_and_comes_back() {
        let t = TempDir::new();
        let text: Vec<u8> = (0..400_000u32).flat_map(|i| format!("line {} of a text\r\n", i % 977).into_bytes()).collect();
        let f = t.path().join("a.txt");
        std::fs::write(&f, &text).unwrap();
        crate::testutil::age(&f, 200);
        let time = std::fs::metadata(&f).unwrap().modified().unwrap();
        for strong in [false, true] {
            let o = Open::new(&f).unwrap();
            assert!(!o.pressed());
            let before = o.sizes().unwrap();
            assert!(before.0 == text.len() as u64 && before.1 >= before.0);
            assert_eq!(o.press(strong), Ok(true));
            let after = o.sizes().unwrap();
            assert!(o.pressed() && after.0 == before.0 && after.1 < before.1 / 3, "{before:?} {after:?}");
            drop(o);
            assert_eq!(std::fs::read(&f).unwrap(), text);
            assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), time, "it was not changed");
            // The folder list has to tell the truth about it as well.
            let l = crate::win::dirs::list(t.path()).unwrap();
            assert!(l[0].bytes.abs_diff(after.1) < 5000, "{} is not {}", l[0].bytes, after.1);
            let o = Open::new(&f).unwrap();
            assert_eq!((o.loosen(), o.loosen(), o.pressed()), (Ok(true), Ok(false), false));
            drop(o);
            assert_eq!(std::fs::read(&f).unwrap(), text);
            assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), time);
        }
        // Writing unpacks it, as with any other program that knows nothing of this.
        Open::new(&f).unwrap().press(false).unwrap();
        use std::io::Write;
        std::fs::File::options().append(true).open(&f).unwrap().write_all(b"end").unwrap();
        assert!(!Open::new(&f).unwrap().pressed());
        assert_eq!(std::fs::read(&f).unwrap(), [&text[..], b"end"].concat());
    }

    #[test]
    fn what_does_not_shrink_or_is_in_use_stays() {
        let t = TempDir::new();
        let mut r = crate::core::bench::Rng(5);
        let noise: Vec<u8> = (0..40_000).flat_map(|_| r.next().to_le_bytes()).collect();
        let f = t.path().join("a.bin");
        std::fs::write(&f, &noise).unwrap();
        assert_eq!(Open::new(&f).unwrap().press(false), Ok(false));
        assert_eq!(std::fs::read(&f).unwrap(), noise);
        let w = std::fs::File::options().write(true).open(&f).unwrap();
        assert_eq!(Open::new(&f).err().unwrap(), "it is in use");
        drop(w);
        let t = Trial::new().unwrap();
        assert_eq!(t.size(&noise[..BLOCK]), BLOCK);
        assert!(t.size(&[7; BLOCK]) < 500);
        let mut b = [0; 100];
        assert_eq!(Open::new(&f).unwrap().read(1000, &mut b), 100);
        assert_eq!(b, noise[1000..1100]);
    }
}
