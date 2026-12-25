//! Who is running, who owns a file, and folders only administrators can write to.

use super::{Owned, from_pwstr, wide};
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

/// The account a process runs under, as a SID string. `None` when Windows does not show it.
pub fn user(pid: u32) -> Option<String> {
    let t = token(pid)?;
    let (mut b, mut n) = (super::aligned(256), 0);
    // SAFETY: the buffer is aligned and passed with its size; the SID points into it and is copied.
    unsafe {
        GetTokenInformation(t.0, TokenUser, Some(b.as_mut_ptr().cast()), 256, &mut n).ok()?;
        sid_text((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid)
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

/// The account's full name, such as "Sam Example". Often empty.
pub fn display_name() -> String {
    use windows::Win32::Security::Authentication::Identity::*;
    let (mut buf, mut n) = ([0u16; 256], 256);
    // SAFETY: the buffer length is passed in `n`.
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut n) };
    if ok != 0 { super::unwide(&buf) } else { String::new() }
}

/// Lets an administrator look at other people's processes, needed when somebody without admin
/// rights starts Triage and an administrator types their password, read every folder, and record
/// what the kernel does.
pub fn enable_reading() {
    // SAFETY: the token handle is closed by `Owned`; the structure holds exactly one privilege.
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut t).is_err() {
            return;
        }
        let t = Owned(t);
        for name in [SE_DEBUG_NAME, SE_BACKUP_NAME, SE_SYSTEM_PROFILE_NAME] {
            let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
            if LookupPrivilegeValueW(None, name, &mut p.Privileges[0].Luid).is_ok() {
                p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
                let _ = AdjustTokenPrivileges(t.0, false, Some(&p), 0, None, None);
            }
        }
    }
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

/// The user a process runs as, as a SID string.
pub fn user_of(pid: u32) -> Option<String> {
    let t = token(pid)?;
    let (mut buf, mut n) = (super::aligned(256), 0);
    // SAFETY: the buffer is aligned and passes its size; the SID points into it and is copied.
    unsafe {
        GetTokenInformation(t.0, TokenUser, Some(buf.as_mut_ptr().cast()), 256, &mut n).ok()?;
        sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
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
    if made.is_ok() || admin_owned(path) && access_list(path).is_some_and(|a| a == normal_form(&sddl).unwrap_or_default()) {
        Ok(())
    } else {
        Err(format!("other users can change {}, so it is not safe to use. Remove that folder and try again", path.display()))
    }
}

/// The access list part of a security descriptor as text.
fn list_text(sd: PSECURITY_DESCRIPTOR) -> Option<String> {
    let mut p = PWSTR::null();
    // SAFETY: `sd` is valid for the call; the string is copied, then freed.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, DACL_SECURITY_INFORMATION, &mut p, None).ok()?;
        let s = from_pwstr(p);
        LocalFree(Some(HLOCAL(p.0.cast())));
        Some(s[s.find('(')?..].to_string())
    }
}

/// The access list Windows writes for a descriptor in text form.
fn normal_form(sddl: &[u16]) -> Option<String> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: NUL-terminated text; the descriptor is freed after use.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut sd, None).ok()?;
        let s = list_text(sd);
        LocalFree(Some(HLOCAL(sd.0)));
        s
    }
}

fn access_list(path: &Path) -> Option<String> {
    let h = crate::core::delete::open_no_follow(path).ok()?;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the descriptor is allocated by Windows and freed after use.
    unsafe {
        let r = GetSecurityInfo(h.handle(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, None, None, Some(&mut sd));
        if r.is_err() {
            return None;
        }
        let s = list_text(sd);
        LocalFree(Some(HLOCAL(sd.0)));
        s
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
        assert_ne!(super::random_token(), super::random_token());
        assert_eq!(super::random_token().len(), 64);
    }

    #[test]
    fn a_folder_others_can_write_to_is_refused() {
        let t = crate::testutil::TempDir::new();
        // This folder belongs to the user who runs the test, with inherited rights.
        let d = t.file("x\\a", 1).parent().unwrap().to_path_buf();
        assert!(super::admin_dir(&d, true).is_err());
        let want = super::normal_form(&super::wide("O:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)")).unwrap();
        assert!(want.contains("BA") && super::access_list(&d).is_some_and(|a| a != want));
    }
}
