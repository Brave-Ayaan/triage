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

/// Starts a console program in a window of its own, which also gets what it prints. Only for a command
/// that prints on one thread, because meanwhile this program has no output.
pub fn in_new_window(c: &mut std::process::Command) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Console::*;
    const NEW_CONSOLE: u32 = 0x10;
    let all = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    // SAFETY: the handles are only put away and put back, never closed.
    unsafe {
        let old = all.map(|h| GetStdHandle(h).unwrap_or_default());
        all.iter().for_each(|h| drop(SetStdHandle(*h, Default::default())));
        let r = c.creation_flags(NEW_CONSOLE).spawn();
        all.iter().zip(old).for_each(|(h, o)| drop(SetStdHandle(*h, o)));
        r.map(drop)
    }
}

/// Triage was opened from Explorer or the Start menu: no console, and no pipe or file in its place.
pub fn no_console() -> bool {
    use windows::Win32::System::Console::*;
    // SAFETY: plain calls.
    unsafe { GetConsoleCP() == 0 && GetStdHandle(STD_OUTPUT_HANDLE).map_or(true, |h| h.is_invalid()) }
}

/// Whether somebody waits in a terminal for this program to end.
pub fn in_terminal() -> bool {
    use windows::Win32::System::Console::*;
    // SAFETY: the buffer passes its own size.
    unsafe { GetConsoleProcessList(&mut [0; 4]) > 1 }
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

/// What a program prints. It is ended when it takes longer than `limit`, or when `go` says to stop,
/// so nothing that waits for it can hang.
pub fn output(
    mut c: std::process::Command,
    limit: std::time::Duration,
    go: &mut dyn FnMut() -> bool,
) -> Result<std::process::Output, String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut p = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut pipe = p.stdout.take().ok_or("the program did not start")?;
    let text = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = pipe.read_to_end(&mut b);
        b
    });
    let start = std::time::Instant::now();
    let why = loop {
        match p.try_wait() {
            Ok(Some(status)) => return Ok(std::process::Output { status, stdout: text.join().unwrap_or_default(), stderr: vec![] }),
            Err(e) => break e.to_string(),
            Ok(None) if start.elapsed() >= limit => break format!("Windows needed more than {} seconds", limit.as_secs()),
            Ok(None) if !go() => break "stopped".into(),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    let _ = p.kill();
    let _ = p.wait();
    Err(why)
}

/// Only load DLLs from System32 from now on.
pub fn harden() {
    // SAFETY: a process-wide switch with no memory arguments.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Nothing that waits for a program of Windows may hang with it.
    #[test]
    fn a_slow_program_is_ended() {
        let slow = || {
            let mut c = clean_command("ping.exe");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        };
        let at = Instant::now();
        assert!(output(slow(), Duration::from_millis(300), &mut || true).unwrap_err().contains("needed more"));
        assert_eq!(output(slow(), Duration::from_secs(20), &mut || false).unwrap_err(), "stopped");
        assert!(at.elapsed() < Duration::from_secs(5), "{:?}", at.elapsed());
        let mut c = clean_command("ping.exe");
        c.args(["-n", "1", "127.0.0.1"]);
        let o = output(c, Duration::from_secs(20), &mut || true).unwrap();
        assert!(o.status.success() && !o.stdout.is_empty());
    }
}
