//! Known folders, the Recycle Bin, elevation, restore points, the clipboard and the console.

use super::{Owned, from_pwstr, system_dll, wide};
use std::path::PathBuf;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Restore::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, PCSTR, PCWSTR, w};

pub fn folder(id: GUID) -> Option<PathBuf> {
    // SAFETY: Windows allocates the string; it is copied, then freed.
    unsafe {
        let p = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
        let s = from_pwstr(p);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
        Some(s.into())
    }
}

pub fn downloads() -> Option<PathBuf> {
    folder(FOLDERID_Downloads)
}

/// (bytes, items) in the Recycle Bin of every drive.
pub fn recycle_bin() -> (u64, u64) {
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: `i` is sized as Windows expects; a null path means all drives.
    unsafe {
        let _ = SHQueryRecycleBinW(PCWSTR::null(), &mut i);
    }
    (i.i64Size.max(0) as u64, i.i64NumItems.max(0) as u64)
}

/// Starts this program again as administrator and waits for it. Windows shows its own prompt.
pub fn run_elevated(args: &str) -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, args) = (wide(exe), wide(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: strings outlive the call; the process handle is closed by `Owned`.
    unsafe {
        ShellExecuteExW(&mut i).map_err(|_| "the Windows prompt was declined, so nothing changed".to_string())?;
        let h = Owned(i.hProcess);
        WaitForSingleObject(h.0, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(h.0, &mut code).map_err(|e| e.message())?;
        Ok(code)
    }
}

/// Creates a System Restore point (admin only). Windows skips it if one was made in the last day.
pub fn restore_point(name: &str) -> Result<(), String> {
    let mut info = RESTOREPOINTINFOW { dwEventType: BEGIN_SYSTEM_CHANGE, dwRestorePtType: MODIFY_SETTINGS, ..Default::default() };
    let text = wide(name);
    let n = text.len().min(255);
    let mut description = [0u16; 256];
    description[..n].copy_from_slice(&text[..n]);
    info.szDescription = description;
    let mut status = STATEMGRSTATUS::default();
    // srclient.dll is missing on some editions, so it is loaded only when needed.
    let dll = system_dll("srclient.dll").ok_or("System Restore is not available on this PC")?;
    // SAFETY: the export has the signature of SRSetRestorePointW in srrestoreptapi.h.
    unsafe {
        let f = GetProcAddress(dll, PCSTR(c"SRSetRestorePointW".as_ptr().cast())).ok_or("System Restore is not available on this PC")?;
        type Set = unsafe extern "system" fn(*const RESTOREPOINTINFOW, *mut STATEMGRSTATUS) -> i32;
        let f: Set = std::mem::transmute(f);
        if f(&info, &mut status) != 0 {
            return Ok(());
        }
    }
    Err("Windows did not create a restore point. System protection may be off.".into())
}

pub fn message_box(title: &str, text: &str) -> bool {
    let (t, m) = (wide(title), wide(text));
    // SAFETY: NUL-terminated strings.
    unsafe { MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONINFORMATION) == IDYES }
}

/// Copies text by piping it to Windows' own `clip`.
pub fn copy_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut c = Command::new(system_exe("clip.exe"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = std::iter::once(0xFEFF).chain(text.encode_utf16()).flat_map(|c| c.to_le_bytes()).collect();
    c.stdin.take().ok_or("clip did not start")?.write_all(&bytes).map_err(|e| e.to_string())?;
    c.wait().map_err(|e| e.to_string())?;
    Ok(())
}

/// Full path of a program in System32, so a planted copy elsewhere is never started.
pub fn system_exe(name: &str) -> PathBuf {
    folder(FOLDERID_System).unwrap_or(r"C:\Windows\System32".into()).join(name)
}

/// Only load DLLs from System32 from now on.
pub fn harden() {
    // SAFETY: a process-wide switch with no memory arguments.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}
