//! Thin wrappers around the Windows API. All `unsafe` code lives in this folder, in
//! `core::delete` (file handles), and in a few calls in `core::collect`, `core::sampler` and
//! `core::bench`. Each wrapper returns plain data and never keeps raw pointers.

pub mod aio;
pub mod ask;
pub mod audio;
pub mod battery;
pub mod close;
pub mod cpusets;
pub mod desk;
pub mod detail;
pub mod dirs;
pub mod disks;
pub mod display;
pub mod dotnet;
pub mod etw;
pub mod events;
pub mod firmware;
pub mod gpu;
pub mod gpu12;
pub mod gpubench;
pub mod listen;
pub mod locale;
pub mod net;
pub mod pci;
pub mod pdh;
pub mod pipe;
pub mod power;
pub mod press;
pub mod procs;
pub mod reg;
pub mod security;
pub mod services;
pub mod shell;
pub mod sleep;
pub mod symbols;
pub mod symserver;
pub mod tasks;
pub mod toast;
pub mod trust;
pub mod window;
pub mod wmi;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::core::PWSTR;

/// NUL-terminated UTF-16.
pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Reads UTF-16 up to the first NUL.
pub fn unwide(s: &[u16]) -> String {
    let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// Copies a NUL-terminated string owned by Windows.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_pwstr(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() }
}

/// Whether a path leads to another PC. Even asking whether such a file exists sends a request there,
/// and with it the user's sign-in.
pub fn remote(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 1 && b[..2].iter().all(|c| matches!(c, b'\\' | b'/')) && !path.starts_with(r"\\?\")
        || path.to_lowercase().starts_with(r"\\?\unc\")
}

/// Seconds since Windows started.
pub fn uptime() -> u64 {
    // SAFETY: no arguments.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

/// When the user signed in to this session, in seconds since 1970.
pub fn signed_in() -> Option<i64> {
    use windows::Win32::System::RemoteDesktop::*;
    let (mut p, mut n) = (windows::core::PWSTR::null(), 0);
    // SAFETY: Windows gives a buffer of `n` bytes with this struct in it, and it is freed once.
    unsafe {
        WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfo, &mut p, &mut n).ok()?;
        let t = if n as usize >= size_of::<WTSINFOW>() { p.0.cast::<WTSINFOW>().read_unaligned().LogonTime } else { 0 };
        WTSFreeMemory(p.0.cast());
        (t > 0).then(|| filetime_to_unix(t as u64))
    }
}

/// A buffer aligned for any Windows struct.
pub fn aligned(bytes: usize) -> Vec<u64> {
    vec![0; bytes.div_ceil(8)]
}

/// Closes the handle when dropped.
pub struct Owned(pub HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by a successful open call and is closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// What a console program of Windows printed. They write in the PC's old code page, not in UTF-8.
pub fn console_text(b: &[u8]) -> String {
    use windows::Win32::Globalization::*;
    if b.is_empty() || b.is_ascii() {
        return String::from_utf8_lossy(b).into();
    }
    // SAFETY: the first call asks for the size, and both slices carry their own length.
    unsafe {
        let n = MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
        let mut w = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
        String::from_utf16_lossy(&w)
    }
}

/// 100 ns ticks since 1601 to Unix seconds.
pub fn filetime_to_unix(ft: u64) -> i64 {
    (ft / 10_000_000) as i64 - 11_644_473_600
}

/// Seconds since 1970.
pub fn unix(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now() -> i64 {
    unix(std::time::SystemTime::now())
}

/// Loads a DLL from System32 only, so a planted file next to the exe is never used.
pub fn system_dll(name: &str) -> Option<windows::Win32::Foundation::HMODULE> {
    use windows::Win32::System::LibraryLoader::*;
    let w = wide(name);
    // SAFETY: the name is NUL-terminated; the module stays loaded for the whole process.
    unsafe { LoadLibraryExW(windows::core::PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok() }
}
