//! Asking programs to close, the way the X of their window does. Nothing here ends a process.

use super::procs::{open, started};
use super::unwide;
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HWND, LPARAM, WPARAM};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

#[derive(Default)]
pub struct Seen {
    /// Visible main windows with a title, by process id. A handle is only a number here.
    pub windows: HashMap<u32, Vec<isize>>,
    /// Store apps. The window around them belongs to a part of Windows, so they cannot be asked.
    pub store: HashSet<u32>,
}

fn owner(h: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a stale window handle only makes the call fail.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn look() -> Seen {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the `Seen` passed below, alive for the whole enumeration.
        unsafe {
            let seen = &mut *(out.0 as *mut Seen);
            let mut name = [0u16; 64];
            GetClassNameW(h, &mut name);
            match unwide(&name).as_str() {
                "Windows.UI.Core.CoreWindow" => drop(seen.store.insert(owner(h))),
                "ApplicationFrameWindow" => {
                    if let Ok(inside) = FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) {
                        seen.store.insert(owner(inside));
                    }
                }
                // A window that belongs to another one is a dialog or a tool of it.
                _ => {
                    let main = GetWindow(h, GW_OWNER).is_err();
                    if main && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                        seen.windows.entry(owner(h)).or_default().push(h.0 as isize);
                    }
                }
            }
        }
        true.into()
    }
    let mut seen = Seen::default();
    // SAFETY: the callback only runs during this call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut seen as isize));
    }
    seen
}

/// Posts WM_CLOSE to the windows of a process, but only if it is still the one the user saw. Returns
/// how many were asked. The program may ask the user to save, or stay.
pub fn ask(pid: u32, created: i64) -> Result<u32, String> {
    // Windows does not give the number to another process while this handle is open.
    let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return Ok(0) };
    if started(&h) != Some(created) {
        return Ok(0);
    }
    let (mut asked, mut busy) = (0, false);
    for w in look().windows.remove(&pid).unwrap_or_default() {
        let w = HWND(w as *mut _);
        // SAFETY: plain calls; a stale window handle only makes them fail.
        unsafe {
            // The window may be gone since, and its number belong to someone else.
            if owner(w) != pid {
                continue;
            }
            // Closing the window behind an open question confuses many programs.
            if !IsWindowEnabled(w).as_bool() {
                busy = true;
                continue;
            }
            match PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0)) {
                Ok(()) => asked += 1,
                Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                    return Err("it runs as administrator, so it cannot be asked".into());
                }
                Err(e) => return Err(e.message()),
            }
        }
    }
    if asked == 0 && busy { Err("it has a question open. Answer that first".into()) } else { Ok(asked) }
}

/// The process whose window shows this console, or 0. Windows Terminal need not be a parent of it.
pub fn console_owner() -> u32 {
    // SAFETY: no pointers; without a console there is no window, and no owner.
    owner(unsafe { GetAncestor(GetConsoleWindow(), GA_ROOTOWNER) })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::win::procs;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;

    const STAY: &str = "TRIAGE_TEST_STAY";

    unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        // SAFETY: called by Windows for the window made below.
        unsafe {
            match m {
                WM_CLOSE if std::env::var(STAY).is_ok_and(|v| v == "1") => LRESULT(0),
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, m, a, b),
            }
        }
    }

    /// The program the other tests start: one window outside the screen, for at most 30 seconds.
    #[test]
    #[ignore = "started by other tests"]
    fn a_program_with_a_window() {
        if std::env::var(STAY).is_err() {
            return;
        }
        // SAFETY: plain window calls on this thread; the class name and procedure live as long as the program.
        unsafe {
            let hinstance = GetModuleHandleW(None).unwrap().into();
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinstance, lpszClassName: w!("TriageTest"), ..Default::default() };
            RegisterClassW(&class);
            let style = WS_POPUP | WS_VISIBLE;
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let h =
                CreateWindowExW(ex, w!("TriageTest"), w!("Triage test"), style, -32000, -32000, 10, 10, None, None, Some(hinstance), None)
                    .unwrap();
            SetTimer(Some(h), 1, 30_000, None);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() && (m.message, m.hwnd) != (WM_TIMER, h) {
                DispatchMessageW(&m);
            }
        }
    }

    /// A program of this test's own. It ends with the test, whatever happens.
    pub struct Program(pub Child, pub i64);
    impl Drop for Program {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    pub fn start(stay: bool) -> Program {
        let c = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "win::close::tests::a_program_with_a_window"])
            .env(STAY, if stay { "1" } else { "0" })
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut p = Program(c, 0);
        let end = Instant::now() + Duration::from_secs(20);
        while !look().windows.contains_key(&p.0.id()) {
            assert!(Instant::now() < end, "the test program shows no window");
            std::thread::sleep(Duration::from_millis(50));
        }
        p.1 = procs::list(false).iter().find(|x| x.pid == p.0.id()).unwrap().created;
        p
    }

    #[test]
    fn a_window_is_asked_and_nothing_is_forced() {
        let mut p = start(false);
        assert_eq!(ask(p.0.id(), p.1 + 1), Ok(0), "another process with the same number");
        assert!(p.0.try_wait().unwrap().is_none());
        assert_eq!(ask(p.0.id(), p.1), Ok(1));
        assert!(p.0.wait().unwrap().success(), "it ended by itself");
        let mut p = start(true);
        assert_eq!(ask(p.0.id(), p.1), Ok(1));
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(p.0.try_wait().unwrap(), None, "it may stay");
    }
}
