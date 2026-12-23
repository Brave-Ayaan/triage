//! Who is running, who owns a file, and folders only administrators can write to.

use super::{Owned, aligned, from_pwstr, wide};
use std::path::Path;
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, PWSTR};

pub const ADMINS: &str = "S-1-5-32-544";
pub const SYSTEM: &str = "S-1-5-18";

fn sid_text(sid: PSID) -> Option<String> {
    let mut p = PWSTR::null();
    // SAFETY: `sid` is valid for the call; the string is copied, then freed.
    unsafe {
        ConvertSidToStringSidW(sid, &mut p).ok()?;
        let s = from_pwstr(p);
        LocalFree(Some(HLOCAL(p.0.cast())));
        Some(s)
    }
}

fn token(pid: u32) -> Option<Owned> {
    // SAFETY: handles are closed by `Owned`.
    unsafe {
        let p = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut t = HANDLE::default();
        OpenProcessToken(p.0, TOKEN_QUERY, &mut t).ok()?;
        Some(Owned(t))
    }
}

pub fn elevated() -> bool {
    let Some(t) = token(std::process::id()) else { return false };
    let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
    // SAFETY: `e` matches the requested class and size.
    unsafe {
        let size = size_of_val(&e) as u32;
        GetTokenInformation(t.0, TokenElevation, Some((&raw mut e).cast()), size, &mut n).is_ok() && e.TokenIsElevated != 0
    }
}

/// The user a process runs as, as a SID string.
pub fn process_user(pid: u32) -> Option<String> {
    let t = token(pid)?;
    let (mut buf, mut n) = (aligned(256), 0);
    // SAFETY: aligned buffer larger than TOKEN_USER plus the longest SID.
    unsafe {
        GetTokenInformation(t.0, TokenUser, Some(buf.as_mut_ptr().cast()), 256, &mut n).ok()?;
        sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// When a process started, as a Windows file time.
pub fn process_started(pid: u32) -> Option<i64> {
    super::procs::list().into_iter().find(|p| p.pid == pid).map(|p| p.created)
}

/// Owner of an open file, as a SID string.
pub fn owner(h: HANDLE) -> Option<String> {
    let (mut sid, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: `sid` points into `sd`, which is freed after the SID is copied.
    unsafe {
        let r = GetSecurityInfo(h, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut sid), None, None, None, Some(&mut sd));
        if r.is_err() {
            return None;
        }
        let s = sid_text(sid);
        LocalFree(Some(HLOCAL(sd.0)));
        s
    }
}

/// Creates a folder that only administrators can change (everyone may read it when `readable`).
/// If it already exists it must be owned by administrators: anyone can create folders in
/// ProgramData, so a folder planted there earlier is refused.
pub fn admin_dir(path: &Path, readable: bool) -> Result<(), String> {
    let users = if readable { "(A;OICI;FRFX;;;BU)" } else { "" };
    let sddl = wide(format!("O:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY){users}"));
    let p = wide(path);
    // SAFETY: the descriptor is allocated by Windows and freed after use.
    let made = unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut sd, None).map_err(|e| e.message())?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let r = CreateDirectoryW(PCWSTR(p.as_ptr()), Some(&sa));
        LocalFree(Some(HLOCAL(sd.0)));
        r
    };
    if made.is_ok() || admin_owned(path) {
        Ok(())
    } else {
        Err(format!("{} is not owned by administrators, so it is not safe to use", path.display()))
    }
}

/// True for a real folder (not a link) owned by administrators or the system.
pub fn admin_owned(path: &Path) -> bool {
    let Ok(h) = crate::core::delete::open_no_follow(path) else { return false };
    !h.is_link() && owner(h.handle()).is_some_and(|s| s == ADMINS || s == SYSTEM)
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    // SAFETY: fills the buffer from the system random generator.
    let r = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(r.is_ok(), "Windows could not provide random numbers");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_this_process() {
        let me = std::process::id();
        assert!(super::process_user(me).unwrap().starts_with("S-1-5-"));
        assert_ne!(super::random_token(), super::random_token());
        assert_eq!(super::random_token().len(), 64);
    }
}
