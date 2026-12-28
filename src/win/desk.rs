//! Pictures on the desktop: above the wallpaper, below every window, see-through where nothing is drawn.

use super::{Owned, wide};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Red, green, blue.
pub type Rgb = [u8; 3];

pub struct Text {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    /// Height of a line in pixels.
    pub h: i32,
    pub right: bool,
    pub color: Rgb,
    pub text: String,
}

/// Rows from top to bottom: blue, green, red (already times opacity) and opacity.
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub px: Vec<[u8; 4]>,
    pub texts: Vec<Text>,
}

impl Picture {
    pub fn new(w: i32, h: i32) -> Self {
        Picture { w, h, px: vec![[0; 4]; (w * h) as usize], texts: vec![] }
    }

    /// A rectangle that replaces what was there. `a` is its opacity.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, [r, g, b]: Rgb, a: u8) {
        let part = |c: u8| (c as u32 * a as u32 / 255) as u8;
        let c = [part(b), part(g), part(r), a];
        for y in y.max(0)..(y + h).min(self.h) {
            let row = (y * self.w) as usize;
            let (from, to) = (x.clamp(0, self.w) as usize, (x + w).clamp(0, self.w) as usize);
            self.px[row + from..row + to].fill(c);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Poke,
    Open,
    Menu,
    /// Somebody put it somewhere else.
    Moved,
}

#[derive(Clone, Copy)]
struct Held {
    window: HWND,
    /// Where the button went down inside the window, and whether the mouse moved since.
    at: POINT,
    moved: bool,
}

thread_local! {
    static DID: RefCell<Vec<(HWND, Did)>> = const { RefCell::new(vec![]) };
    static HELD: Cell<Option<Held>> = const { Cell::new(None) };
    static GONE: RefCell<Vec<HWND>> = const { RefCell::new(vec![]) };
    static SCREENS: Cell<bool> = const { Cell::new(false) };
    static LOCKED: Cell<bool> = const { Cell::new(false) };
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    // SAFETY: valid out pointer.
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

fn frame(h: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: valid out pointer. A window that is gone leaves zeros.
    let _ = unsafe { GetWindowRect(h, &mut r) };
    r
}

fn put(h: HWND, x: i32, y: i32) {
    // SAFETY: a window of this thread.
    let _ = unsafe { SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
}

unsafe extern "system" fn window(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    let did = |d| DID.with_borrow_mut(|v| v.push((h, d)));
    match m {
        // Whatever Windows wants, it stays below the other windows. A plain move must not change the
        // order: doing that for every step of the mouse makes it flicker over the wallpaper.
        WM_WINDOWPOSCHANGING => {
            // SAFETY: this message carries a WINDOWPOS that may be changed.
            let p = unsafe { &mut *(b.0 as *mut WINDOWPOS) };
            if !p.flags.contains(SWP_NOZORDER) {
                p.hwndInsertAfter = HWND_BOTTOM;
            }
        }
        // A click must not take the keyboard from the program in use.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let (p, r) = (cursor(), frame(h));
            HELD.set(Some(Held { window: h, at: POINT { x: p.x - r.left, y: p.y - r.top }, moved: false }));
            // SAFETY: a window of this thread.
            unsafe { SetCapture(h) };
        }
        WM_MOUSEMOVE => {
            if let Some(held) = HELD.get().filter(|_| !LOCKED.get()) {
                let (p, r) = (cursor(), frame(h));
                let (x, y) = (p.x - held.at.x, p.y - held.at.y);
                if held.moved || (x - r.left).abs() + (y - r.top).abs() > 4 {
                    HELD.set(Some(Held { moved: true, ..held }));
                    put(h, x, y);
                }
            }
        }
        WM_LBUTTONUP => {
            if let Some(held) = HELD.take() {
                did(if held.moved { Did::Moved } else { Did::Poke });
            }
            // SAFETY: gives back what WM_LBUTTONDOWN took.
            let _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => HELD.set(None),
        WM_LBUTTONDBLCLK => did(Did::Open),
        WM_RBUTTONUP => did(Did::Menu),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => SCREENS.set(true),
        // Explorer started again, and took everything on the desktop with it.
        WM_DESTROY => GONE.with_borrow_mut(|g| g.push(h)),
        // SAFETY: the default for everything else, with the arguments as they came.
        _ => return unsafe { DefWindowProcW(h, m, a, b) },
    }
    LRESULT(0)
}

const CLASS: PCWSTR = w!("TriageWidget");

/// A memory bitmap that the text is drawn into.
struct Sheet {
    dc: HDC,
    map: HBITMAP,
    old: HGDIOBJ,
    bits: *mut [u8; 4],
    size: (i32, i32),
}

impl Sheet {
    fn new(w: i32, h: i32) -> Option<Self> {
        let head = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative: the first row is the top one.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        // SAFETY: valid structure and out pointer; everything is freed by `Drop`.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let Ok(map) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, map.into());
            SetBkMode(dc, TRANSPARENT);
            Some(Sheet { dc, map, old, bits: bits.cast(), size: (w, h) })
        }
    }

    fn pixels(&mut self) -> &mut [[u8; 4]] {
        // SAFETY: Windows made width x height pixels of 4 bytes, and is done with them after the flush.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize)
        }
    }

    /// The picture and its texts, in the upper left corner.
    fn draw(&mut self, p: &Picture, fonts: &mut Fonts) {
        let wide = self.size.0 as usize;
        let row = |y: i32| y as usize * wide..y as usize * wide + p.w as usize;
        // The texts alone first, white on black: how light a pixel is says how much ink covers it.
        let mut ink = vec![0u8; if p.texts.is_empty() { 0 } else { p.px.len() }];
        if !p.texts.is_empty() {
            let px = self.pixels();
            (0..p.h).for_each(|y| px[row(y)].fill([0; 4]));
            // Windows reads from an empty text too, and crashes.
            for t in p.texts.iter().filter(|t| !t.text.is_empty()) {
                let mut s: Vec<u16> = t.text.encode_utf16().collect();
                let mut r = RECT { left: t.x, top: t.y, right: t.x + t.w, bottom: (t.y + t.h * 3 / 2).min(p.h) };
                let how = DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | if t.right { DT_RIGHT } else { DT_LEFT };
                // SAFETY: the font lives longer than this call; the text passes its length.
                unsafe {
                    let old = SelectObject(self.dc, fonts.get(t.h).into());
                    SetTextColor(self.dc, COLORREF(0xFF_FFFF));
                    DrawTextW(self.dc, &mut s, &mut r, how);
                    SelectObject(self.dc, old);
                }
            }
            let px = self.pixels();
            for y in 0..p.h {
                let to = &mut ink[(y * p.w) as usize..((y + 1) * p.w) as usize];
                to.iter_mut().zip(&px[row(y)]).for_each(|(i, c)| *i = c[1]);
            }
        }
        let px = self.pixels();
        for y in 0..p.h {
            px[row(y)].copy_from_slice(&p.px[(y * p.w) as usize..((y + 1) * p.w) as usize]);
        }
        for t in &p.texts {
            let [r, g, b] = t.color;
            for y in t.y.max(0)..(t.y + t.h * 3 / 2).min(p.h) {
                for x in t.x.max(0)..(t.x + t.w).min(p.w) {
                    let a = ink[(y * p.w + x) as usize] as u32;
                    if a > 0 {
                        let c = &mut px[y as usize * wide + x as usize];
                        *c = std::array::from_fn(|i| (([b, g, r, 255][i] as u32 * a + c[i] as u32 * (255 - a)) / 255) as u8);
                    }
                }
            }
        }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: made in `new`, freed once, after nothing is selected any more.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.map.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// The font in every height that was needed so far.
#[derive(Default)]
struct Fonts(HashMap<i32, HFONT>);

impl Fonts {
    fn get(&mut self, h: i32) -> HFONT {
        *self.0.entry(h).or_insert_with(|| {
            // Every Windows has this one, so all letters have the width the cards count with.
            // SAFETY: a plain request.
            unsafe {
                CreateFontW(
                    -h,
                    0,
                    0,
                    0,
                    FW_BOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    (FIXED_PITCH.0 | FF_MODERN.0) as u32,
                    w!("Consolas"),
                )
            }
        })
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: made in `get`, freed once, while selected nowhere.
        self.0.values().for_each(|f| _ = unsafe { DeleteObject((*f).into()) });
    }
}

/// The picture with its texts, as it goes to the screen.
#[cfg(test)]
pub fn finished(p: &Picture) -> Vec<[u8; 4]> {
    let mut s = Sheet::new(p.w, p.h).unwrap();
    s.draw(p, &mut Fonts::default());
    s.pixels().to_vec()
}

/// A screen: its part without the taskbar, and its pixels for each of a normal one.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    /// Left, top, right, bottom.
    pub area: [i32; 4],
    pub scale: f32,
}

/// The screen at a place, or the main one.
pub fn screen(at: Option<(i32, i32)>) -> Screen {
    // SAFETY: the structure carries its size; valid out pointers.
    unsafe {
        let p = at.map_or(POINT::default(), |(x, y)| POINT { x, y });
        let m = MonitorFromPoint(p, if at.is_some() { MONITOR_DEFAULTTONEAREST } else { MONITOR_DEFAULTTOPRIMARY });
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let r = i.rcWork;
        Screen { area: [r.left, r.top, r.right, r.bottom], scale: (dpi as f32 / 96.0).clamp(0.5, 6.0) }
    }
}

/// Lets Windows run this process on the slow and thrifty processors.
fn thrifty() {
    let s = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    };
    // SAFETY: the structure matches the class, and its size is passed. This process only.
    let _ = unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const s).cast(), size_of_val(&s) as u32) };
}

/// The windows of all widgets, by their number.
pub struct Desk {
    windows: HashMap<usize, HWND>,
    /// One for all of them, as large as the largest needs.
    sheet: Option<Sheet>,
    fonts: Fonts,
    stop: Owned,
    news: Owned,
}

impl Desk {
    /// The names of two events: one ends it, the other says that the settings changed.
    pub fn new(stop: &str, news: &str) -> Result<Self, String> {
        // SAFETY: the class belongs to this process; names are NUL-terminated.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            thrifty();
            let event = |n: &str| CreateEventW(None, false, false, PCWSTR(wide(n).as_ptr())).map(Owned).map_err(|e| e.message());
            let (stop, news) = (event(stop)?, event(news)?);
            let me = HINSTANCE::from(GetModuleHandleW(None).map_err(|e| e.message())?);
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window),
                hInstance: me,
                hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&class);
            Ok(Desk { windows: HashMap::new(), sheet: None, fonts: Fonts::default(), stop, news })
        }
    }

    pub fn lock(&self, on: bool) {
        LOCKED.set(on);
    }

    /// Forgets the windows Windows took away. The numbers of those that have to be drawn again.
    pub fn lost(&mut self) -> Vec<usize> {
        let gone = GONE.take();
        let ids: Vec<usize> = self.windows.iter().filter(|w| gone.contains(w.1)).map(|w| *w.0).collect();
        ids.iter().for_each(|i| _ = self.windows.remove(i));
        ids
    }

    /// Whether screens came, went or changed since the last question.
    pub fn screens_changed(&self) -> bool {
        SCREENS.take()
    }

    /// Whether the user drags one of them right now.
    pub fn busy(&self) -> bool {
        HELD.get().is_some()
    }

    pub fn show(&mut self, id: usize, at: (i32, i32), p: &Picture) {
        let new = !self.windows.contains_key(&id);
        if new {
            // SAFETY: owned by the desktop, so "show desktop" does not hide it.
            let h = unsafe {
                let Ok(desktop) = FindWindowW(w!("Progman"), None) else { return };
                let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
                let me = GetModuleHandleW(None).ok().map(HINSTANCE::from);
                CreateWindowExW(style, CLASS, w!("Triage widget"), WS_POPUP, at.0, at.1, 1, 1, Some(desktop), None, me, None)
            };
            let Ok(h) = h else { return };
            self.windows.insert(id, h);
        }
        let Some(h) = self.windows.get(&id).copied() else { return };
        let old = self.sheet.as_ref().map_or((0, 0), |s| s.size);
        if old.0 < p.w || old.1 < p.h {
            self.sheet = Sheet::new(old.0.max(p.w), old.1.max(p.h));
        }
        let Some(s) = &mut self.sheet else { return };
        s.draw(p, &mut self.fonts);
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let size = SIZE { cx: p.w, cy: p.h };
        // SAFETY: the bitmap is selected and at least this large; every pointer lives through the call.
        unsafe {
            let _ =
                UpdateLayeredWindow(h, None, None, Some(&size), Some(s.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            if new {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        self.place(id, at);
    }

    /// Puts it there, unless it is there already or in the hand of the user.
    pub fn place(&self, id: usize, at: (i32, i32)) {
        if let Some(h) = self.windows.get(&id)
            && self.at(id) != Some(at)
            && HELD.get().is_none_or(|x| x.window != *h)
        {
            put(*h, at.0, at.1);
        }
    }

    pub fn hide(&mut self, id: usize) {
        if let Some(h) = self.windows.remove(&id) {
            // SAFETY: made by this thread, destroyed once.
            let _ = unsafe { DestroyWindow(h) };
        }
    }

    pub fn at(&self, id: usize) -> Option<(i32, i32)> {
        let r = frame(*self.windows.get(&id)?);
        Some((r.left, r.top))
    }

    /// Whether any of a few points of it can be seen. One that was never shown counts as seen.
    pub fn seen(&self, id: usize) -> bool {
        let Some(h) = self.windows.get(&id) else { return true };
        let r = frame(*h);
        let at = |x: i32, y: i32| POINT { x: r.left + (r.right - r.left) * x / 16, y: r.top + (r.bottom - r.top) * y / 16 };
        // SAFETY: plain questions.
        [(8, 8), (2, 2), (14, 2), (2, 14), (14, 14)].into_iter().any(|(x, y)| unsafe { WindowFromPoint(at(x, y)) } == *h)
    }

    /// Sleeps for this long, or until something happens. `None` means it should end. With what the
    /// user did comes whether the settings changed.
    pub fn wait(&mut self, ms: u32) -> Option<(bool, Vec<(usize, Did)>)> {
        // SAFETY: the events are alive, and messages go to the windows of this thread.
        let news = unsafe {
            let why = MsgWaitForMultipleObjectsEx(Some(&[self.stop.0, self.news.0]), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if why == WAIT_OBJECT_0 {
                return None;
            }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    return None;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            why.0 == WAIT_OBJECT_0.0 + 1
        };
        let id = |h: HWND| self.windows.iter().find(|w| *w.1 == h).map(|w| *w.0);
        Some((news, DID.take().into_iter().filter_map(|(h, d)| Some((id(h)?, d))).collect()))
    }

    /// Shows a menu at the mouse. The number of the chosen line; an empty line separates.
    pub fn menu(&mut self, id: usize, lines: &[String]) -> Option<usize> {
        let h = *self.windows.get(&id)?;
        // SAFETY: the menu is destroyed again, texts are NUL-terminated and copied by Windows, and
        // the window is the one this thread owns.
        let pick = unsafe {
            let m = CreatePopupMenu().ok()?;
            for (i, l) in lines.iter().enumerate() {
                // An ampersand would underline the next letter.
                let t = wide(l.replace('&', "&&"));
                let _ = AppendMenuW(m, if l.is_empty() { MF_SEPARATOR } else { MF_STRING }, i + 1, PCWSTR(t.as_ptr()));
            }
            let p = cursor();
            // Without this the menu stays open when the user clicks elsewhere.
            let _ = SetForegroundWindow(h);
            let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
            let _ = DestroyMenu(m);
            pick.0
        };
        (pick as usize).checked_sub(1)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let ids: Vec<usize> = self.windows.keys().copied().collect();
        ids.into_iter().for_each(|i| self.hide(i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local!(static STACKED: Cell<usize> = const { Cell::new(0) });

    unsafe extern "system" fn spy(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        // SAFETY: the arguments as they came; the second message carries a WINDOWPOS.
        unsafe {
            let r = window(h, m, a, b);
            if m == WM_WINDOWPOSCHANGING && !(*(b.0 as *const WINDOWPOS)).flags.contains(SWP_NOZORDER) {
                STACKED.set(STACKED.get() + 1);
            }
            r
        }
    }

    /// Changing the order of the windows with every move of the mouse makes them flicker over the wallpaper.
    #[test]
    fn dragging_leaves_the_order_of_windows_alone() {
        // SAFETY: a window of this thread that is never shown, destroyed at the end.
        unsafe {
            let me = GetModuleHandleW(None).unwrap().into();
            let name = w!("TriageWidgetTest");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(spy), hInstance: me, lpszClassName: name, ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, name, name, WS_POPUP, 0, 0, 9, 9, None, None, Some(me), None).unwrap();
            STACKED.set(0);
            (1..50).for_each(|i| put(h, i, i));
            assert_eq!((frame(h).left, STACKED.get()), (49, 0));
            // What wants to raise it still sends it to the bottom.
            let mut p = WINDOWPOS { hwndInsertAfter: HWND_TOP, ..Default::default() };
            window(h, WM_WINDOWPOSCHANGING, WPARAM(0), LPARAM(&raw mut p as isize));
            assert_eq!(p.hwndInsertAfter, HWND_BOTTOM);
            let _ = DestroyWindow(h);
        }
    }
}
