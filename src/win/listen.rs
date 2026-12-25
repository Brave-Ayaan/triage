//! How the watcher waits: asleep until Windows says that something changed, or until the next tick.
//! One thread, one hidden window for broadcasts and the tray icon, and a few event objects.

use super::{Owned, wide};
use crate::core::settings::Hive;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Why it woke up. Nothing at all means the time was up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woke {
    /// A screen, the power plan, the power mode or the power source changed, or the PC woke up.
    Settings,
    /// Something that starts with Windows may be new.
    Startup,
    /// A line in the System log about the display driver or a new service.
    Log,
    /// Somebody asks for the last seconds.
    Pipe,
    /// Turn off, or the user signs out.
    Stop,
    Tray(Pick),
}

/// What the user chose in the menu of the tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Alert(usize),
    Open,
    Pause,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Calm,
    Told,
    Bad,
}

/// What the tray icon shows.
#[derive(Clone, PartialEq)]
pub struct Tray {
    pub health: Health,
    pub tip: String,
    /// Titles of the newest alerts.
    pub recent: Vec<String>,
}

thread_local! {
    static HEARD: RefCell<Vec<Woke>> = const { RefCell::new(vec![]) };
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    /// The number of Explorer's message that it started again, without the icons it had.
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    static AGAIN: Cell<bool> = const { Cell::new(false) };
}

const TRAY_MESSAGE: u32 = WM_APP + 1;
const CLASS: PCWSTR = w!("TriageWatcher");

fn hear(w: Woke) {
    HEARD.with_borrow_mut(|h| {
        if !h.contains(&w) {
            h.push(w);
        }
    });
}

unsafe extern "system" fn window(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match m {
        WM_DISPLAYCHANGE => hear(Woke::Settings),
        WM_POWERBROADCAST => {
            hear(Woke::Settings);
            return LRESULT(1);
        }
        // The process may be ended right after this returns, so the loop never sees it in time.
        WM_ENDSESSION if a.0 != 0 => hear(Woke::Stop),
        // Sent straight to this window, so the loop never gets to see it.
        m if m != 0 && m == TASKBAR.get() => AGAIN.set(true),
        TRAY_MESSAGE if matches!(b.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => menu(h),
        // SAFETY: the default for everything else, with the arguments as they came.
        _ => return unsafe { DefWindowProcW(h, m, a, b) },
    }
    LRESULT(0)
}

fn menu(h: HWND) {
    let recent = TRAY.with_borrow(|t| t.as_ref().map(|t| t.recent.clone()).unwrap_or_default());
    // SAFETY: the menu is destroyed again, texts are NUL-terminated and copied by Windows, and the
    // window is the one this thread owns.
    let pick = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str| {
            // An ampersand would underline the next letter.
            let t = wide(text.replace('&', "&&"));
            let _ = AppendMenuW(m, MF_STRING, id, PCWSTR(t.as_ptr()));
        };
        for (i, t) in recent.iter().enumerate() {
            add(i + 10, t);
        }
        if recent.is_empty() {
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 9, w!("No recent alerts"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(1, "Open Triage");
        add(2, "Pause for 1 hour");
        add(3, "Turn the watcher off");
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(h);
        let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
        let _ = DestroyMenu(m);
        pick.0
    };
    match pick {
        1 => hear(Woke::Tray(Pick::Open)),
        2 => hear(Woke::Tray(Pick::Pause)),
        3 => hear(Woke::Tray(Pick::Off)),
        n if n >= 10 => hear(Woke::Tray(Pick::Alert(n as usize - 10))),
        _ => {}
    }
}

/// An event Windows sets when a registry key changes.
struct Key {
    key: HKEY,
    event: Owned,
    what: Woke,
}

impl Key {
    fn new(hive: Hive, path: &str, what: Woke) -> Option<Self> {
        let (p, mut key) = (wide(path), HKEY::default());
        let root = if hive == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE };
        // SAFETY: NUL-terminated path, valid out pointer. The key is closed by `Drop`.
        unsafe {
            RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, KEY_NOTIFY | KEY_WOW64_64KEY, &mut key).ok().ok()?;
            let Ok(event) = CreateEventW(None, false, false, None) else {
                let _ = RegCloseKey(key);
                return None;
            };
            let k = Key { key, event: Owned(event), what };
            k.arm().then_some(k)
        }
    }

    /// Windows tells about one change, so this is asked again after each.
    fn arm(&self) -> bool {
        let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC;
        // SAFETY: the key and the event live as long as `self`.
        unsafe { RegNotifyChangeKeyValue(self.key, true, what, Some(self.event.0), true).is_ok() }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, closed once.
        unsafe {
            let _ = RegCloseKey(self.key);
        }
    }
}

struct Log {
    handle: EVT_HANDLE,
    event: Owned,
}

impl Log {
    fn new() -> Option<Self> {
        let q = "*[System[(Provider[@Name='Display'] and EventID=4101) or \
                 (Provider[@Name='Service Control Manager'] and EventID=7045)]]";
        let q = wide(q);
        // SAFETY: NUL-terminated texts; both handles are closed by their owners.
        unsafe {
            let event = Owned(CreateEventW(None, true, false, None).ok()?);
            let q = PCWSTR(q.as_ptr());
            let handle = EvtSubscribe(None, Some(event.0), w!("System"), q, None, None, None, EvtSubscribeToFutureEvents.0).ok()?;
            Some(Log { handle, event })
        }
    }

    /// Takes all lines that wait. What they say is read from the log itself.
    fn drain(&self) {
        // SAFETY: every handle Windows hands out is closed here.
        unsafe {
            let _ = ResetEvent(self.event.0);
            let (mut batch, mut n) = ([0isize; 16], 0);
            while EvtNext(self.handle, &mut batch, 0, 0, &mut n).is_ok() && n > 0 {
                for e in &batch[..n as usize] {
                    let _ = EvtClose(EVT_HANDLE(*e));
                }
            }
        }
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, closed once.
        unsafe {
            let _ = EvtClose(self.handle);
        }
    }
}

pub struct Ears {
    window: HWND,
    stop: Owned,
    keys: Vec<Key>,
    log: Option<Log>,
    icon: Option<HICON>,
}

impl Ears {
    /// `stop` is the name of the event that ends the watcher.
    pub fn new(stop: &str) -> Result<Self, String> {
        let name = wide(stop);
        let text = |e: windows::core::Error| e.message();
        // SAFETY: the class and the window belong to this thread; names are NUL-terminated.
        unsafe {
            let stop = Owned(CreateEventW(None, false, false, PCWSTR(name.as_ptr())).map_err(text)?);
            let me = HINSTANCE::from(GetModuleHandleW(None).map_err(text)?);
            let class = WNDCLASSW { lpfnWndProc: Some(window), hInstance: me, lpszClassName: CLASS, ..Default::default() };
            RegisterClassW(&class);
            // A normal window that is never shown: a message-only one gets no broadcasts.
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, CLASS, WS_POPUP, 0, 0, 0, 0, None, None, Some(me), None).map_err(text)?;
            const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
            let keys = [
                // The active plan and the power mode of both power sources are values in here.
                Key::new(Hive::Machine, r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes", Woke::Settings),
                Key::new(Hive::User, RUN, Woke::Startup),
                Key::new(Hive::Machine, RUN, Woke::Startup),
            ];
            TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            Ok(Ears { window, stop, keys: keys.into_iter().flatten().collect(), log: Log::new(), icon: None })
        }
    }

    /// Sleeps until something happens, at most `ms` milliseconds.
    pub fn wait(&mut self, ms: u32, pipe: Option<HANDLE>) -> Vec<Woke> {
        let mut all: Vec<(HANDLE, Woke)> = vec![(self.stop.0, Woke::Stop)];
        all.extend(pipe.map(|p| (p, Woke::Pipe)));
        all.extend(self.keys.iter().map(|k| (k.event.0, k.what)));
        all.extend(self.log.iter().map(|l| (l.event.0, Woke::Log)));
        let handles: Vec<HANDLE> = all.iter().map(|a| a.0).collect();
        // SAFETY: every handle is alive, and messages go to the window of this thread.
        unsafe {
            let r = MsgWaitForMultipleObjectsEx(Some(&handles), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if r == WAIT_FAILED {
                // Never a loop at full speed.
                Sleep(ms.min(1000));
            }
            if let Some((_, what)) = all.get(r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize) {
                let i = r.0 as usize;
                if let Some(k) = self.keys.iter().find(|k| k.event.0 == handles[i]) {
                    k.arm();
                }
                if let Some(l) = self.log.as_ref().filter(|l| l.event.0 == handles[i]) {
                    l.drain();
                }
                hear(*what);
            }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        if AGAIN.take()
            && let Some(t) = TRAY.take()
        {
            self.tray(Some(t));
        }
        HEARD.take()
    }

    /// Shows, changes or removes the icon next to the clock.
    pub fn tray(&mut self, t: Option<Tray>) {
        if TRAY.with_borrow(|old| *old == t) {
            return;
        }
        let had = TRAY.replace(t.clone()).is_some() && self.icon.is_some();
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.window, uID: 1, ..Default::default() };
        // SAFETY: the structure carries its size; the old icon is destroyed after the new one is set.
        unsafe {
            let Some(t) = t else {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
                self.icon.take().into_iter().for_each(|i| drop(DestroyIcon(i)));
                return;
            };
            let new = icon(t.health);
            d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            d.uCallbackMessage = TRAY_MESSAGE;
            d.hIcon = new.unwrap_or_default();
            for (to, from) in d.szTip.iter_mut().take(127).zip(t.tip.encode_utf16()) {
                *to = from;
            }
            if !had || !Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
            }
            std::mem::replace(&mut self.icon, new).into_iter().for_each(|i| drop(DestroyIcon(i)));
        }
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        self.tray(None);
        // SAFETY: made by this thread, destroyed once.
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

/// Medi's face, 16 by 16.
const FACE: [&str; 16] = [
    "................",
    ".......##.......",
    ".......##.......",
    "..############..",
    ".##############.",
    ".##..........##.",
    ".##.oo....oo.##.",
    ".##.oo....oo.##.",
    ".##.oo....oo.##.",
    ".##..........##.",
    ".##..oooooo..##.",
    ".##..........##.",
    ".##############.",
    "..############..",
    "................",
    "................",
];

/// The picture as rows from top to bottom, blue, green, red and opacity.
fn pixels(h: Health) -> Vec<u8> {
    let [r, g, b] = match h {
        Health::Calm => [0xA1, 0xA1, 0xAA],
        Health::Told => [0xFB, 0xBF, 0x24],
        Health::Bad => [0xF4, 0x72, 0xB6],
    };
    let one = |c: char| match c {
        '#' => [b, g, r, 255],
        'o' => [255, 255, 255, 255],
        _ => [0; 4],
    };
    FACE.iter().flat_map(|l| l.chars()).flat_map(one).collect()
}

fn icon(h: Health) -> Option<HICON> {
    let (mask, color) = ([0u8; 32], pixels(h));
    // SAFETY: one bit for each of the 256 pixels in the mask, four bytes in the picture.
    unsafe { CreateIcon(None, 16, 16, 1, 32, mask.as_ptr(), color.as_ptr()).ok() }
}

/// Seconds since the user last touched the keyboard or the mouse.
pub fn idle() -> u64 {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: the structure carries its size. Both clocks turn over together.
    unsafe {
        if !GetLastInputInfo(&mut i).as_bool() {
            return 0;
        }
        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(i.dwTime) as u64 / 1000
    }
}

/// Whether a notification would disturb: a full-screen program, a presentation, the hour after the
/// first sign-in, or nobody there to see it.
pub fn disturbs() -> bool {
    // SAFETY: a plain question.
    let s = unsafe { SHQueryUserNotificationState() };
    s.is_ok_and(|s| [QUNS_NOT_PRESENT, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME].contains(&s))
}

/// Bytes of memory that are free.
pub fn free_memory() -> u64 {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the structure carries its size.
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
    }
    m.ullAvailPhys
}

/// Gives back memory that was only needed to start.
pub fn trim_memory() {
    // SAFETY: this process only. What is needed again comes back by itself.
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::K32EmptyWorkingSet(GetCurrentProcess());
    }
}

/// Working set and private bytes of this process.
pub fn own_memory() -> (u64, u64) {
    use windows::Win32::System::ProcessStatus::*;
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let n = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: the larger structure is documented for this call, and its size is passed.
    unsafe {
        let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), n);
    }
    (m.WorkingSetSize as u64, m.PrivateUsage as u64)
}

/// The mark that only one watcher runs. `None` when another one holds it.
pub fn only_one(name: &str) -> Option<Owned> {
    let n = wide(name);
    // SAFETY: NUL-terminated name; the handle is closed by `Owned`.
    unsafe {
        let h = Owned(CreateMutexW(None, false, PCWSTR(n.as_ptr())).ok()?);
        (GetLastError() != ERROR_ALREADY_EXISTS).then_some(h)
    }
}

pub fn exists(name: &str) -> bool {
    let n = wide(name);
    // SAFETY: as above. "Access denied" would mean that it is there.
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(n.as_ptr())) {
            Ok(h) => {
                drop(Owned(h));
                true
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

/// Sets the event a watcher waits for. False when none listens.
pub fn ring(name: &str) -> bool {
    let n = wide(name);
    // SAFETY: as above.
    unsafe {
        let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(n.as_ptr())) else { return false };
        SetEvent(Owned(h).0).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn one_at_a_time_and_a_bell_that_wakes_it() {
        let name = format!(r"Local\triage-test-{}", std::process::id());
        let (lock, bell) = (format!("{name}-lock"), format!("{name}-bell"));
        assert!(!exists(&lock) && !ring(&bell));
        let one = only_one(&lock).unwrap();
        assert!(exists(&lock) && only_one(&lock).is_none());
        let mut ears = Ears::new(&bell).unwrap();
        let start = Instant::now();
        // Other programs may change the power plan or a Run key meanwhile, so only "stop" counts.
        assert!(!ears.wait(50, None).contains(&Woke::Stop));
        assert!(ring(&bell));
        while !ears.wait(1000, None).contains(&Woke::Stop) {
            assert!(start.elapsed() < Duration::from_secs(20));
        }
        drop(one);
        assert!(!exists(&lock));
    }

    #[test]
    fn the_icon_has_the_colour_of_the_health() {
        assert!(FACE.iter().all(|l| l.len() == 16));
        let all = [Health::Calm, Health::Told, Health::Bad].map(pixels);
        assert!(all.iter().all(|p| p.len() == 1024) && all[0] != all[1] && all[1] != all[2]);
        assert!(free_memory() > 0 && own_memory().0 > 0);
    }
}
