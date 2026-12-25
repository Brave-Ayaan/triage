//! Known folders, the Recycle Bin, elevation, restore points, the clipboard and the console.

use super::{Owned, from_pwstr, system_dll, unwide, wide};
use std::path::{Path, PathBuf};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Restore::*;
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

/// Starts this program again as administrator. Windows shows its own prompt. Returns the process.
pub fn start_elevated(args: &str) -> Result<Owned, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, args) = (wide(exe), wide(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        // SAFETY: no arguments. With an owner the prompt opens in front instead of blinking in the taskbar.
        hwnd: unsafe { GetForegroundWindow() },
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: strings outlive the call; the process handle is closed by `Owned`.
    unsafe {
        ShellExecuteExW(&mut i).map_err(|e| {
            if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() {
                DECLINED.to_string()
            } else {
                format!("Windows could not start the helper: {}", e.message())
            }
        })?;
        if i.hProcess.is_invalid() {
            return Err("Windows did not start the helper".into());
        }
        Ok(Owned(i.hProcess))
    }
}

pub const DECLINED: &str = "the Windows prompt was declined, so nothing changed";

/// Creates a System Restore point (admin only). Windows skips it if one was made in the last day,
/// and does not say so.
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
            // Closes the change it was opened for, or the next program's point would nest in it.
            info.dwEventType = END_SYSTEM_CHANGE;
            info.llSequenceNumber = status.llSequenceNumber;
            f(&info, &mut status);
            return Ok(());
        }
    }
    Err("Windows did not create a restore point. System protection may be off.".into())
}

/// Makes a console window when Triage was opened without one: from Explorer, Windows leaves that to us.
pub fn own_console() {
    use windows::Win32::System::Console::*;
    // SAFETY: plain calls. Only when there is no console, and no pipe or file in its place.
    unsafe {
        if GetConsoleCP() == 0 && GetStdHandle(STD_OUTPUT_HANDLE).map_or(true, |h| h.is_invalid()) {
            let _ = AllocConsole();
        }
    }
}

/// Lets go of the console, when Windows made it for this process alone (before Windows 11 24H2).
pub fn leave_console() {
    use windows::Win32::System::Console::*;
    // SAFETY: the buffer passes its own size. A terminal somebody works in has more than one process.
    unsafe {
        if GetConsoleProcessList(&mut [0; 4]) == 1 {
            let _ = FreeConsole();
        }
    }
}

pub fn message_box(title: &str, text: &str) -> bool {
    let (t, m) = (wide(title), wide(text));
    // SAFETY: NUL-terminated strings.
    unsafe { MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONINFORMATION) == IDYES }
}

/// The program a shortcut file starts.
pub fn shortcut_target(file: &Path) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::Interface;
    let path = wide(file);
    let mut buf = [0u16; 1024];
    // SAFETY: plain COM calls; the path is NUL-terminated and the buffer passes its own size.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(PCWSTR(path.as_ptr()), STGM_READ).ok()?;
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
    }
    Some(unwide(&buf)).filter(|t| !t.is_empty())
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

/// A program of Windows with only the variables it needs. Any program of the user can set variables
/// such as COR_PROFILER, which make .NET load its code, and administrator steps must not take them.
pub fn clean_command(name: &str) -> std::process::Command {
    let system = system_exe("");
    let windows = system.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut c = std::process::Command::new(system_exe(name));
    c.env_clear().env("SystemRoot", &windows).env("windir", &windows).env("PATH", &system).env("PATHEXT", ".COM;.EXE");
    c.env("SystemDrive", windows.to_string_lossy().chars().take(2).collect::<String>());
    c
}

/// Only load DLLs from System32 from now on.
pub fn harden() {
    // SAFETY: a process-wide switch with no memory arguments.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}
