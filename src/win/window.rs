//! A window of Triage's own: what the user does in it, the letters of its font, and putting pixels
//! on it. It lives on one thread, and the app draws from another, so it moves and grows while the
//! app is busy.

use super::wide;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

/// What both threads know.
pub struct Shared {
    window: AtomicIsize,
    /// Width and height in pixels, in the upper and lower half.
    size: AtomicU64,
    dpi: AtomicU32,
    /// Percent.
    zoom: AtomicU32,
    /// Width and height of a cell, for the mouse.
    cell: AtomicU64,
    /// Letters made of pixels.
    retro: AtomicBool,
    /// Windows threw the picture away.
    pub stale: AtomicBool,
}

fn pair(v: u64) -> (usize, usize) {
    ((v >> 32) as usize, v as u32 as usize)
}
fn both(a: usize, b: usize) -> u64 {
    (a as u64) << 32 | b as u64
}

impl Shared {
    fn hwnd(&self) -> HWND {
        HWND(self.window.load(Relaxed) as *mut _)
    }
    pub fn size(&self) -> (usize, usize) {
        pair(self.size.load(Relaxed))
    }
    /// Height of the letters in pixels.
    pub fn letters(&self) -> i32 {
        self.letters_at(self.zoom.load(Relaxed))
    }
    fn letters_at(&self, zoom: u32) -> i32 {
        (LETTERS * self.dpi.load(Relaxed) as f32 / 96.0 * zoom as f32 / 100.0).round().max(6.0) as i32
    }
    /// Switches between pixels and smooth letters.
    pub fn retro(&self, on: bool) {
        self.retro.store(on, Relaxed);
    }
    /// The frame takes the colours of the app. Windows 10 only knows dark or light.
    pub fn bar(&self, color: [u8; 3]) {
        let [r, g, b] = color.map(u32::from);
        let (dark, color) = (BOOL::from(r + g + b < 384), COLORREF(r | g << 8 | b << 16));
        // SAFETY: both values have the four bytes that are passed.
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd(), DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
            let _ = DwmSetWindowAttribute(self.hwnd(), DWMWA_CAPTION_COLOR, (&raw const color).cast(), 4);
        }
    }
    /// Ends the window, from the thread of the app.
    pub fn close(&self) {
        // SAFETY: a message to a window of this process; one that is gone is an error and no harm.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), DONE, WPARAM(0), LPARAM(0)) };
    }
}

/// As large as in Windows Terminal.
const LETTERS: f32 = 16.0;
const DONE: u32 = WM_APP + 1;
const ZOOM: (u32, u32) = (50, 300);
/// The smallest picture the app can draw, and the one it starts with.
const LEAST: (usize, usize) = (80, 24);
const FIRST: (usize, usize) = (132, 40);

/// Where the window was, for the next time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub zoom: u32,
    pub large: bool,
}

struct State {
    shared: Arc<Shared>,
    send: Box<dyn Fn(Event)>,
    /// The first half of a sign that comes in two.
    half: Option<u16>,
    at: (u16, u16),
    down: Option<MouseButton>,
    wheel: i32,
    /// The place before full screen.
    before: Option<WINDOWPLACEMENT>,
    place: Place,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` with the state. Windows can call the window inside of a call made here, and then there is none.
fn with<T: Default>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f))).unwrap_or_default()
}

fn held(k: VIRTUAL_KEY) -> bool {
    // SAFETY: a plain question.
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

fn modifiers() -> KeyModifiers {
    let mut m = KeyModifiers::NONE;
    for (k, what) in [(VK_SHIFT, KeyModifiers::SHIFT), (VK_CONTROL, KeyModifiers::CONTROL), (VK_MENU, KeyModifiers::ALT)] {
        if held(k) {
            m |= what;
        }
    }
    m
}

/// Keys that stand for no letter.
fn special(vk: u16, shift: bool) -> Option<KeyCode> {
    Some(match VIRTUAL_KEY(vk) {
        VK_UP => KeyCode::Up,
        VK_DOWN => KeyCode::Down,
        VK_LEFT => KeyCode::Left,
        VK_RIGHT => KeyCode::Right,
        VK_HOME => KeyCode::Home,
        VK_END => KeyCode::End,
        VK_PRIOR => KeyCode::PageUp,
        VK_NEXT => KeyCode::PageDown,
        VK_INSERT => KeyCode::Insert,
        VK_DELETE => KeyCode::Delete,
        VK_RETURN => KeyCode::Enter,
        VK_ESCAPE => KeyCode::Esc,
        VK_BACK => KeyCode::Backspace,
        VK_TAB if shift => KeyCode::BackTab,
        VK_TAB => KeyCode::Tab,
        VIRTUAL_KEY(n @ 0x70..=0x7B) => KeyCode::F((n - 0x6F) as u8),
        _ => return None,
    })
}

/// The letter or digit behind a key that is held with ctrl, which makes no text.
fn with_ctrl(vk: u16) -> Option<char> {
    char::from_u32(vk as u32).filter(|c| c.is_ascii_digit() || c.is_ascii_uppercase()).map(|c| c.to_ascii_lowercase())
}

fn send_key(code: KeyCode, m: KeyModifiers, kind: KeyEventKind) {
    with(|s| (s.send)(Event::Key(KeyEvent::new_with_kind(code, m, kind))));
}

/// Tells the app to look at the size again. The numbers are not used.
fn changed() {
    with(|s| (s.send)(Event::Resize(0, 0)));
}

fn zoom(step: Option<i32>) {
    with(|s| {
        let old = s.shared.zoom.load(Relaxed);
        let next = |z: u32, n: i32| (z as i32 + n * 10).clamp(ZOOM.0 as i32, ZOOM.1 as i32) as u32;
        let new = step.map_or(100, |n| next(old, n));
        s.shared.zoom.store(new, Relaxed);
        // Letters made of pixels have few sizes, and every press should show.
        if let (Some(n), true) = (step, s.shared.retro.load(Relaxed)) {
            let before = s.shared.letters_at(old);
            let mut z = new;
            while grid(s.shared.letters_at(z)) == grid(before) && next(z, n.signum()) != z {
                z = next(z, n.signum());
            }
            s.shared.zoom.store(z, Relaxed);
        }
    });
    changed();
}

fn mouse(kind: MouseEventKind, x: i32, y: i32) {
    with(|s| {
        let (cw, ch) = pair(s.shared.cell.load(Relaxed));
        let at = ((x.max(0) as usize / cw.max(1)) as u16, (y.max(0) as usize / ch.max(1)) as u16);
        let moved = matches!(kind, MouseEventKind::Moved | MouseEventKind::Drag(_));
        // A terminal also only tells about a new cell.
        if moved && at == s.at {
            return;
        }
        s.at = at;
        (s.send)(Event::Mouse(MouseEvent { kind, column: at.0, row: at.1, modifiers: modifiers() }));
    });
}

fn full_screen(h: HWND) {
    let before = with(|s| s.before.take());
    // SAFETY: a window of this thread, and structures that carry their sizes.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let frame = WS_OVERLAPPEDWINDOW.0 as isize;
        let flags = SWP_NOOWNERZORDER | SWP_FRAMECHANGED;
        if let Some(p) = before {
            SetWindowLongPtrW(h, GWL_STYLE, style | frame);
            let _ = SetWindowPlacement(h, &p);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
            return;
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowPlacement(h, &mut p).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i).as_bool() {
            with(|s| s.before = Some(p));
            SetWindowLongPtrW(h, GWL_STYLE, style & !frame);
            let r = i.rcMonitor;
            let _ = SetWindowPos(h, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
        }
    }
}

/// Handles a key that is pressed. False leaves it to Windows.
fn pressed(h: HWND, vk: u16, alt: bool) -> bool {
    let m = modifiers();
    let ctrl = m.contains(KeyModifiers::CONTROL) && !m.contains(KeyModifiers::ALT);
    match VIRTUAL_KEY(vk) {
        VK_F4 if alt => return false,
        VK_RETURN if alt => full_screen(h),
        VK_F11 => full_screen(h),
        VK_OEM_PLUS | VK_ADD if ctrl => zoom(Some(1)),
        VK_OEM_MINUS | VK_SUBTRACT if ctrl => zoom(Some(-1)),
        VIRTUAL_KEY(0x30) | VK_NUMPAD0 if ctrl => zoom(None),
        _ => match special(vk, m.contains(KeyModifiers::SHIFT)) {
            Some(code) => send_key(code, m, KeyEventKind::Press),
            None => match with_ctrl(vk).filter(|_| ctrl) {
                Some(c) => send_key(KeyCode::Char(c), m, KeyEventKind::Press),
                None => return false,
            },
        },
    }
    true
}

fn typed(unit: u16, m: KeyModifiers) {
    let c = with(|s| {
        if (0xD800..0xDC00).contains(&unit) {
            s.half = Some(unit);
            return None;
        }
        let all: Vec<u16> = s.half.take().into_iter().chain([unit]).collect();
        char::decode_utf16(all).next()?.ok()
    });
    // Ctrl and the keys above also arrive as signs from the days of teletypes.
    if let Some(c) = c.filter(|c| !c.is_control()) {
        send_key(KeyCode::Char(c), m, KeyEventKind::Press);
    }
}

unsafe extern "system" fn window(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    let (x, y) = (b.0 as u16 as i16 as i32, (b.0 >> 16) as u16 as i16 as i32);
    let button = |m: u32| match m {
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK => MouseButton::Left,
        WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK => MouseButton::Right,
        _ => MouseButton::Middle,
    };
    // SAFETY: a window of this thread, with the arguments as Windows gave them for each message.
    unsafe {
        match m {
            WM_SIZE => {
                if a.0 as u32 != SIZE_MINIMIZED {
                    with(|s| s.shared.size.store(both(x as u16 as usize, y as u16 as usize), Relaxed));
                    changed();
                }
            }
            WM_DPICHANGED => {
                with(|s| s.shared.dpi.store(a.0 as u16 as u32, Relaxed));
                let r = &*(b.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                changed();
            }
            WM_GETMINMAXINFO => {
                let least = with(|s| {
                    let (cw, ch) = pair(s.shared.cell.load(Relaxed));
                    Some(outer(cw * LEAST.0, ch * LEAST.1, s.shared.dpi.load(Relaxed)))
                });
                if let Some((w, tall)) = least {
                    // Never more than the screen, however large the letters are.
                    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                    (*(b.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: w.min(sw), y: tall.min(sh) };
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                with(|s| s.shared.stale.store(true, Relaxed));
                changed();
            }
            WM_SETFOCUS => with(|s| (s.send)(Event::FocusGained)),
            WM_KILLFOCUS => with(|s| (s.send)(Event::FocusLost)),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !pressed(h, a.0 as u16, m == WM_SYSKEYDOWN && held(VK_MENU)) {
                    return DefWindowProcW(h, m, a, b);
                }
            }
            WM_KEYUP => send_key(KeyCode::Null, KeyModifiers::NONE, KeyEventKind::Release),
            WM_CHAR => typed(a.0 as u16, modifiers()),
            // Alt and space open the menu of the window.
            WM_SYSCHAR if a.0 != 0x20 => typed(a.0 as u16, modifiers()),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                SetCapture(h);
                with(|s| s.down = Some(button(m)));
                mouse(MouseEventKind::Down(button(m)), x, y);
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                with(|s| s.down = None);
                let _ = ReleaseCapture();
                mouse(MouseEventKind::Up(button(m)), x, y);
            }
            WM_CAPTURECHANGED => with(|s| s.down = None),
            WM_MOUSEMOVE => {
                let kind = with(|s| s.down).map_or(MouseEventKind::Moved, MouseEventKind::Drag);
                mouse(kind, x, y);
            }
            WM_MOUSEWHEEL => {
                let turned = (a.0 >> 16) as u16 as i16 as i32;
                let steps = with(|s| {
                    s.wheel += turned;
                    let n = s.wheel / WHEEL_DELTA as i32;
                    s.wheel -= n * WHEEL_DELTA as i32;
                    n
                });
                if held(VK_CONTROL) {
                    if steps != 0 {
                        zoom(Some(steps));
                    }
                } else {
                    let mut p = POINT { x, y };
                    let _ = ScreenToClient(h, &mut p);
                    let kind = if steps > 0 { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown };
                    (0..steps.abs()).for_each(|_| mouse(kind, p.x, p.y));
                }
            }
            // The app stops what runs first, and then ends the window.
            WM_CLOSE => send_key(KeyCode::Char('c'), KeyModifiers::CONTROL, KeyEventKind::Press),
            DONE => {
                keep(h);
                let _ = DestroyWindow(h);
            }
            // The PC shuts down, and this process ends as soon as this returns.
            WM_ENDSESSION if a.0 != 0 => {
                send_key(KeyCode::Char('c'), KeyModifiers::CONTROL, KeyEventKind::Press);
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, a, b),
        }
    }
    LRESULT(0)
}

/// Notes where the window is.
fn keep(h: HWND) {
    with(|s| {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        // SAFETY: a window of this thread, and a structure that carries its size.
        let _ = unsafe { GetWindowPlacement(h, &mut p) };
        let p = s.before.unwrap_or(p);
        let r = p.rcNormalPosition;
        s.place = Place {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
            zoom: s.shared.zoom.load(Relaxed),
            large: p.showCmd == SW_SHOWMAXIMIZED.0 as u32,
        };
    });
}

/// The size of a window with this much room inside.
fn outer(w: usize, h: usize, dpi: u32) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    // SAFETY: valid out pointer.
    let _ = unsafe { AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), dpi) };
    (r.right - r.left, r.bottom - r.top)
}

/// Where the letters of the first PCs are in the list of fonts.
const OLD: usize = 5;

/// The number of the picture in the exe.
pub const ICON: u16 = 1;
const CLASS: PCWSTR = w!("TriageWindow");

/// Makes the window. It belongs to this thread, which has to call `run` next.
pub fn open(place: Option<Place>, bar: [u8; 3], retro: bool, show: bool, send: Box<dyn Fn(Event)>) -> Result<Arc<Shared>, String> {
    let text = |e: windows::core::Error| e.message();
    // SAFETY: the class and the window belong to this thread; names are NUL-terminated; structures
    // carry their sizes.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let me = HINSTANCE::from(GetModuleHandleW(None).map_err(text)?);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window),
            hInstance: me,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The test runner has no picture.
            hIcon: LoadIconW(Some(me), PCWSTR(ICON as usize as *const u16)).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let zoom = place.map_or(100, |p| p.zoom).clamp(ZOOM.0, ZOOM.1);
        let shared = Arc::new(Shared {
            window: AtomicIsize::new(0),
            size: AtomicU64::new(0),
            dpi: AtomicU32::new(96),
            zoom: AtomicU32::new(zoom),
            cell: AtomicU64::new(both(1, 1)),
            retro: AtomicBool::new(retro),
            stale: AtomicBool::new(false),
        });
        let state = State {
            shared: shared.clone(),
            send,
            half: None,
            at: (u16::MAX, 0),
            down: None,
            wheel: 0,
            before: None,
            place: Place::default(),
        };
        STATE.set(Some(state));
        // A place that no screen shows any more would hide the window.
        let known = place.filter(|p| {
            let r = RECT { left: p.x, top: p.y, right: p.x + p.w, bottom: p.y + p.h };
            p.w > 100 && p.h > 100 && !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid()
        });
        let (x, y) = known.map_or((CW_USEDEFAULT, CW_USEDEFAULT), |p| (p.x, p.y));
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Triage"), WS_OVERLAPPEDWINDOW, x, y, 800, 600, None, None, Some(me), None)
            .map_err(text)?;
        shared.window.store(h.0 as isize, Relaxed);
        let dpi = GetDpiForWindow(h);
        shared.dpi.store(dpi, Relaxed);
        let cell = Font::new(shared.letters(), retro).ok_or("Windows has no font for the window")?.cell;
        shared.cell.store(both(cell.0, cell.1), Relaxed);
        shared.bar(bar);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i);
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = GetWindowPlacement(h, &mut p);
        let r = &mut p.rcNormalPosition;
        if let Some(k) = known {
            *r = RECT { left: k.x, top: k.y, right: k.x + k.w, bottom: k.y + k.h };
        } else {
            // Where Windows wants it, but all of it on the screen. These places count from the free part of it.
            let (sw, sh) = (i.rcWork.right - i.rcWork.left, i.rcWork.bottom - i.rcWork.top);
            let (w, tall) = outer(cell.0 * FIRST.0, cell.1 * FIRST.1, dpi);
            let (w, tall) = (w.min(sw), tall.min(sh));
            let (x, y) =
                (r.left.min(i.rcMonitor.left + sw - w).max(i.rcMonitor.left), r.top.min(i.rcMonitor.top + sh - tall).max(i.rcMonitor.top));
            *r = RECT { left: x, top: y, right: x + w, bottom: y + tall };
        }
        let how = match known {
            _ if !show => SW_HIDE,
            Some(p) if p.large => SW_SHOWMAXIMIZED,
            _ => SW_SHOWNORMAL,
        };
        p.showCmd = how.0 as u32;
        let _ = SetWindowPlacement(h, &p);
        Ok(shared)
    }
}

/// Serves the window until it is gone. Where it was.
pub fn run() -> Place {
    let mut m = MSG::default();
    // SAFETY: messages of this thread's windows.
    unsafe {
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    STATE.take().map(|s| s.place).unwrap_or_default()
}

/// Pixels of the screen for one pixel of a retro letter, in halves.
fn grid(letters: i32) -> f32 {
    (letters as f32 * 1.2 / 16.0 * 2.0).round().max(2.0) / 2.0
}

/// Letters of one size.
pub struct Font {
    /// The cell the letters are drawn in, before they grow. The same as `cell` for smooth ones.
    small: (usize, usize),
    /// How much they grow, or 0 for smooth ones.
    pub grid: f32,
    /// How far down the retro letters stand.
    line: i32,
    dc: HDC,
    old: HGDIOBJ,
    map: HBITMAP,
    bits: *mut [u8; 4],
    /// Normal and bold, then the fonts for signs these do not have.
    fonts: Vec<HFONT>,
    old_font: HGDIOBJ,
    pub cell: (usize, usize),
}

impl Font {
    pub fn new(letters: i32, retro: bool) -> Option<Self> {
        let quality = if retro { NONANTIALIASED_QUALITY } else { ANTIALIASED_QUALITY };
        // Drawn small, as in the days of 16 rows for a letter.
        let (full, letters) = (letters, if retro { 14 } else { letters });
        let make = |name: PCWSTR, weight: FONT_WEIGHT| {
            // SAFETY: a plain request; Windows takes the closest font it has.
            unsafe {
                CreateFontW(
                    -letters,
                    0,
                    0,
                    0,
                    weight.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    quality,
                    (FIXED_PITCH.0 | FF_MODERN.0) as u32,
                    name,
                )
            }
        };
        // SAFETY: every object is freed by `Drop`; out pointers and sizes are valid.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let first = make(w!("Cascadia Mono"), FW_NORMAL);
            let old_font = SelectObject(dc, first.into());
            let mut name = [0u16; 32];
            let n = GetTextFaceW(dc, Some(&mut name)).max(1) as usize - 1;
            // Windows 10 may not have it, and what it takes instead is thin and wide.
            let main = if String::from_utf16_lossy(&name[..n.min(32)]) == "Cascadia Mono" { w!("Cascadia Mono") } else { w!("Consolas") };
            SelectObject(dc, old_font);
            let _ = DeleteObject(first.into());
            let fonts = vec![
                make(main, FW_NORMAL),
                make(main, FW_BOLD),
                make(w!("Segoe UI Symbol"), FW_NORMAL),
                make(w!("Yu Gothic UI"), FW_NORMAL),
                make(w!("Microsoft YaHei UI"), FW_NORMAL),
                make(w!("Fixedsys"), FW_NORMAL),
            ];
            SelectObject(dc, fonts[0].into());
            let mut t = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut t);
            let small = if retro { (8, 16) } else { (t.tmAveCharWidth.max(3) as usize, t.tmHeight.max(6) as usize) };
            let grid = if retro { grid(full) } else { 0.0 };
            SelectObject(dc, fonts[OLD].into());
            let _ = GetTextMetricsW(dc, &mut t);
            let line = t.tmAscent;
            let grown = |n: usize| (n as f32 * grid).round() as usize;
            let cell = if retro { (grown(small.0), grown(small.1)) } else { small };
            let head = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                // The widest sign takes two cells.
                biWidth: small.0 as i32 * 2,
                // Negative: the first row is the top one.
                biHeight: -(small.1 as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
            let Ok(map) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                SelectObject(dc, old_font);
                fonts.iter().for_each(|f| _ = DeleteObject((*f).into()));
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, map.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0xFF_FF_FF));
            Some(Font { dc, old, map, bits: bits.cast(), fonts, old_font, cell, small, grid, line })
        }
    }

    /// Whether this font has a picture for the sign.
    fn has(&self, font: HFONT, s: &[u16]) -> bool {
        let mut glyphs = vec![0u16; s.len()];
        let t = PCWSTR(s.as_ptr());
        // SAFETY: both buffers have the length that is passed.
        unsafe {
            SelectObject(self.dc, font.into());
            GetGlyphIndicesW(self.dc, t, s.len() as i32, glyphs.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS) != GDI_ERROR as u32
                && !glyphs.contains(&0xFFFF)
        }
    }

    /// One sign in white on black, for so many cells. One byte for each pixel.
    pub fn draw(&mut self, s: &str, bold: bool, cells: u16) -> Vec<u8> {
        let (w, h) = (self.small.0 * cells.clamp(1, 2) as usize, self.small.1);
        let mut text: Vec<u16> = s.encode_utf16().collect();
        // Fixedsys has one weight, and its other letters depend on the language of Windows.
        let old = self.grid > 0.0 && s.is_ascii();
        let own = self.fonts[if old { OLD } else { bold as usize }];
        let font = [own].into_iter().chain(self.fonts[2..OLD].iter().copied()).find(|f| old || self.has(*f, &text)).unwrap_or(own);
        let stride = self.small.0 * 2;
        // SAFETY: the bitmap has stride x h pixels, and Windows is done with it after the flush.
        unsafe {
            let px = std::slice::from_raw_parts_mut(self.bits, stride * h);
            px.fill([0; 4]);
            SelectObject(self.dc, font.into());
            // Everything stands on the line of the retro letters.
            let mut t = TEXTMETRICW::default();
            let _ = GetTextMetricsW(self.dc, &mut t);
            let top = if self.grid > 0.0 && font == own { self.line - t.tmAscent } else { 0 };
            let mut r = RECT { left: 0, top, right: w as i32, bottom: h as i32 };
            let how = DT_SINGLELINE | DT_NOPREFIX | if font == own { DT_LEFT | DT_TOP | DT_NOCLIP } else { DT_CENTER | DT_VCENTER };
            DrawTextW(self.dc, &mut text, &mut r, how);
            let _ = GdiFlush();
            let small: Vec<u8> = (0..h).flat_map(|y| px[y * stride..y * stride + w].iter().map(|p| p[1])).collect();
            if self.grid == 0.0 { small } else { grow(&small, (w, h), (self.cell.0 * cells.clamp(1, 2) as usize, self.cell.1)) }
        }
    }
}

/// Makes a picture larger. A pixel that covers two old ones takes a share of both.
fn grow(from: &[u8], (w, h): (usize, usize), (tw, th): (usize, usize)) -> Vec<u8> {
    let parts = |i: usize, n: usize, to: usize| {
        let (a, b) = (i as f32 * n as f32 / to as f32, (i + 1) as f32 * n as f32 / to as f32);
        let mid = (a.floor() + 1.0).min(b);
        [(a as usize, (mid - a) / (b - a)), ((mid as usize).min(n - 1), (b - mid) / (b - a))]
    };
    let mut to = Vec::with_capacity(tw * th);
    for y in 0..th {
        for x in 0..tw {
            let sum: f32 = parts(y, h, th).iter().flat_map(|v| parts(x, w, tw).map(|u| from[v.0 * w + u.0] as f32 * u.1 * v.1)).sum();
            to.push(sum.round() as u8);
        }
    }
    to
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: made in `new`, freed once, after nothing is selected any more.
        unsafe {
            SelectObject(self.dc, self.old_font);
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.map.into());
            self.fonts.iter().for_each(|f| _ = DeleteObject((*f).into()));
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Shared {
    /// Tells the window how large a cell is, for the mouse.
    pub fn set_cell(&self, cell: (usize, usize)) {
        self.cell.store(both(cell.0, cell.1), Relaxed);
    }

    /// Puts a part of the picture on the window: left, top, right and bottom.
    pub fn put(&self, px: &[[u8; 4]], size: (usize, usize), part: (usize, usize, usize, usize)) {
        let (left, top, right, bottom) = (part.0, part.1, part.2.min(size.0), part.3.min(size.1));
        if px.len() < size.0 * size.1 || left >= right || top >= bottom {
            return;
        }
        let head = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.0 as i32,
            biHeight: -((bottom - top) as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        // SAFETY: only the rows from top to bottom are read, and the check above says that they are there.
        unsafe {
            let dc = GetDC(Some(self.hwnd()));
            let (w, h) = ((right - left) as i32, (bottom - top) as i32);
            let rows = px[top * size.0..].as_ptr().cast();
            StretchDIBits(dc, left as i32, top as i32, w, h, left as i32, 0, w, h, Some(rows), &info, DIB_RGB_COLORS, SRCCOPY);
            ReleaseDC(Some(self.hwnd()), dc);
        }
    }
}

/// Says why the window could not be used, where there is no terminal to say it.
pub fn sorry(text: &str) {
    let t = wide(text);
    // SAFETY: NUL-terminated strings.
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), w!("Triage"), MB_OK | MB_ICONERROR) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// Signs the screens use have a picture in one of the fonts, and it fits its cell.
    #[test]
    fn the_font_draws_every_sign() {
        for retro in [false, true] {
            signs(Font::new(24, retro).unwrap());
        }
        let f = Font::new(24, true).unwrap();
        assert_eq!((f.cell, f.grid), ((16, 32), 2.0));
        assert_eq!(grow(&[0, 200], (2, 1), (3, 1)), [0, 100, 200]);
        // Every size zoom can ask for is one of the grid.
        assert!((6..150).all(|n| grid(n) >= 1.0 && grid(n) * 2.0 % 1.0 == 0.0));
    }

    fn signs(mut f: Font) {
        assert!(f.cell.0 >= 10 && f.cell.1 > f.cell.0);
        for c in "aW9°±·×–…‹›€←↑→↓⇥√■▪▲▶▸►▼▾◀◄●◐◢◯✓✗".chars() {
            assert!(f.draw(&c.to_string(), false, 1).iter().any(|p| *p > 100), "{c}");
            let t: Vec<u16> = c.to_string().encode_utf16().collect();
            assert!(f.fonts.clone().into_iter().any(|x| f.has(x, &t)), "{c}");
        }
        assert_eq!(f.draw("日", false, 2).len(), f.cell.0 * 2 * f.cell.1);
        assert_eq!(f.draw("a", false, 1) == f.draw("a", true, 1), f.grid > 0.0, "the old font has one weight");
        assert!(f.draw(" ", false, 1).iter().all(|p| *p == 0));
    }

    /// A window that is never shown gets real messages, and the app hears of keys, clicks and sizes.
    #[test]
    fn what_the_user_does_arrives() {
        let (tx, rx) = channel();
        let shared = open(None, [20; 3], false, false, Box::new(move |e| _ = tx.send(e))).unwrap();
        let h = shared.hwnd();
        shared.set_cell((10, 20));
        let post = |m: u32, a: usize, b: isize| {
            // SAFETY: a window of this thread.
            unsafe { SendMessageW(h, m, Some(WPARAM(a)), Some(LPARAM(b))) };
        };
        rx.try_iter().count();
        post(WM_SIZE, 0, 600 << 16 | 1000);
        assert_eq!((shared.size(), rx.try_iter().next()), ((1000, 600), Some(Event::Resize(0, 0))));
        post(WM_KEYDOWN, VK_DOWN.0 as usize, 0);
        post(WM_CHAR, 'S' as usize, 0);
        post(WM_CHAR, 0xD83D, 0);
        post(WM_CHAR, 0xDE00, 0);
        post(WM_CHAR, 0x1B, 0);
        let keys: Vec<KeyCode> = rx.try_iter().map(|e| if let Event::Key(k) = e { k.code } else { panic!("{e:?}") }).collect();
        assert_eq!(keys, [KeyCode::Down, KeyCode::Char('S'), KeyCode::Char('😀')]);
        post(WM_LBUTTONDOWN, 0, 45 << 16 | 33);
        post(WM_MOUSEMOVE, 0, 46 << 16 | 34);
        post(WM_MOUSEMOVE, 0, 46 << 16 | 54);
        post(WM_LBUTTONUP, 0, 46 << 16 | 54);
        let clicks: Vec<_> =
            rx.try_iter().map(|e| if let Event::Mouse(m) = e { (m.kind, m.column, m.row) } else { panic!("{e:?}") }).collect();
        use MouseEventKind::*;
        let left = MouseButton::Left;
        assert_eq!(clicks, [(Down(left), 3, 2), (Drag(left), 5, 2), (Up(left), 5, 2)], "one event for each new cell");
        // Closing asks the app, and only the app ends the window.
        post(WM_CLOSE, 0, 0);
        let Some(Event::Key(k)) = rx.try_iter().next() else { panic!() };
        assert_eq!((k.code, k.modifiers), (KeyCode::Char('c'), KeyModifiers::CONTROL));
        zoom(Some(2));
        assert_eq!(shared.zoom.load(Relaxed), 120);
        shared.put(&[[0; 4]; 4], (2, 2), (0, 0, 9, 9));
        shared.close();
        let p = run();
        assert!(p.zoom == 120 && p.w > 100 && p.h > 100 && !p.large, "{p:?}");
        // It opens where it was, and not a little higher each time.
        open(Some(p), [20; 3], false, false, Box::new(|_| ())).unwrap().close();
        assert_eq!(run(), p);
    }

    #[test]
    fn keys_without_letters() {
        assert_eq!(special(VK_TAB.0, true), Some(KeyCode::BackTab));
        assert_eq!(special(VK_F1.0 + 4, false), Some(KeyCode::F(5)));
        assert_eq!((special(b'A' as u16, false), with_ctrl(b'C' as u16), with_ctrl(VK_SPACE.0)), (None, Some('c'), None));
    }
}
