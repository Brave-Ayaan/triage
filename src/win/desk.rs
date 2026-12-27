//! A picture on the desktop: above the wallpaper, below every window, see-through where nothing is drawn.

use super::{Owned, wide};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateEventW;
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

thread_local! {
    static DID: RefCell<Vec<Did>> = const { RefCell::new(vec![]) };
    /// Where the button went down inside the window, and whether the mouse moved since.
    static HELD: Cell<Option<(POINT, bool)>> = const { Cell::new(None) };
    static GONE: Cell<bool> = const { Cell::new(false) };
    static SCREENS: Cell<bool> = const { Cell::new(false) };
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
    let _ = unsafe { SetWindowPos(h, Some(HWND_BOTTOM), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) };
}

unsafe extern "system" fn window(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    let did = |d| DID.with_borrow_mut(|v| v.push(d));
    match m {
        // Whatever Windows wants, it stays below the other windows.
        WM_WINDOWPOSCHANGING => {
            // SAFETY: this message carries a WINDOWPOS that may be changed.
            let p = unsafe { &mut *(b.0 as *mut WINDOWPOS) };
            p.hwndInsertAfter = HWND_BOTTOM;
            p.flags &= !SWP_NOZORDER;
        }
        // A click must not take the keyboard from the program in use.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let (p, r) = (cursor(), frame(h));
            HELD.set(Some((POINT { x: p.x - r.left, y: p.y - r.top }, false)));
            // SAFETY: a window of this thread.
            unsafe { SetCapture(h) };
        }
        WM_MOUSEMOVE => {
            if let Some((at, moved)) = HELD.get() {
                let (p, r) = (cursor(), frame(h));
                let (x, y) = (p.x - at.x, p.y - at.y);
                if moved || (x - r.left).abs() + (y - r.top).abs() > 4 {
                    HELD.set(Some((at, true)));
                    put(h, x, y);
                }
            }
        }
        WM_LBUTTONUP => {
            if let Some((_, moved)) = HELD.take() {
                did(if moved { Did::Moved } else { Did::Poke });
            }
            // SAFETY: gives back what WM_LBUTTONDOWN took.
            let _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => HELD.set(None),
        WM_LBUTTONDBLCLK => did(Did::Open),
        WM_RBUTTONUP => did(Did::Menu),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => SCREENS.set(true),
        // Explorer started again, and took everything on the desktop with it.
        WM_DESTROY => GONE.set(true),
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
    fonts: HashMap<i32, HFONT>,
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
            Some(Sheet { dc, map, old, bits: bits.cast(), size: (w, h), fonts: HashMap::new() })
        }
    }

    fn pixels(&mut self) -> &mut [[u8; 4]] {
        // SAFETY: Windows made width x height pixels of 4 bytes, and is done with them after the flush.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize)
        }
    }

    fn draw(&mut self, p: &Picture) {
        self.pixels().copy_from_slice(&p.px);
        for t in &p.texts {
            let font = *self.fonts.entry(t.h).or_insert_with(|| {
                // SAFETY: a plain request; Windows takes the closest font it has.
                unsafe {
                    CreateFontW(
                        -t.h,
                        0,
                        0,
                        0,
                        FW_SEMIBOLD.0 as i32,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET,
                        OUT_DEFAULT_PRECIS,
                        CLIP_DEFAULT_PRECIS,
                        ANTIALIASED_QUALITY,
                        (FIXED_PITCH.0 | FF_MODERN.0) as u32,
                        w!("Cascadia Mono"),
                    )
                }
            });
            let mut s: Vec<u16> = t.text.encode_utf16().collect();
            let mut r = RECT { left: t.x, top: t.y, right: t.x + t.w, bottom: t.y + t.h * 2 };
            let how = DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | if t.right { DT_RIGHT } else { DT_LEFT };
            let [red, green, blue] = t.color.map(u32::from);
            // SAFETY: the font lives as long as the sheet; the text passes its length.
            unsafe {
                let old = SelectObject(self.dc, font.into());
                SetTextColor(self.dc, COLORREF(red | green << 8 | blue << 16));
                DrawTextW(self.dc, &mut s, &mut r, how);
                SelectObject(self.dc, old);
            }
        }
        // GDI knows no opacity and leaves 0 where it wrote. Text only stands on the panel.
        for (new, old) in self.pixels().iter_mut().zip(&p.px) {
            new[3] = old[3];
            (0..3).for_each(|i| new[i] = new[i].min(old[3]));
        }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: made in `new` and `draw`, freed once, after nothing is selected any more.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.map.into());
            self.fonts.values().for_each(|f| _ = DeleteObject((*f).into()));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// The picture with its texts, as it goes to the screen.
#[cfg(test)]
pub fn finished(p: &Picture) -> Vec<[u8; 4]> {
    let mut s = Sheet::new(p.w, p.h).unwrap();
    s.draw(p);
    s.pixels().to_vec()
}

pub struct Desk {
    window: Option<HWND>,
    sheet: Option<Sheet>,
    stop: Owned,
    /// The top left corner somebody chose.
    at: Option<(i32, i32)>,
}

impl Desk {
    /// `stop` is the name of the event that ends it.
    pub fn new(stop: &str, at: Option<(i32, i32)>) -> Result<Self, String> {
        let name = wide(stop);
        // SAFETY: the class belongs to this process; names are NUL-terminated.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let stop = Owned(CreateEventW(None, false, false, PCWSTR(name.as_ptr())).map_err(|e| e.message())?);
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
            Ok(Desk { window: None, sheet: None, stop, at })
        }
    }

    fn window(&mut self) -> Option<HWND> {
        if GONE.take() {
            self.window = None;
        }
        if self.window.is_none() {
            // SAFETY: owned by the desktop, so "show desktop" does not hide it.
            self.window = unsafe {
                let desktop = FindWindowW(w!("Progman"), None).ok()?;
                let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
                let (x, y) = self.at.unwrap_or_default();
                let me = GetModuleHandleW(None).ok().map(HINSTANCE::from);
                let h = CreateWindowExW(style, CLASS, w!("Medi"), WS_POPUP, x, y, 1, 1, Some(desktop), None, me, None).ok();
                h.inspect(|h| _ = ShowWindow(*h, SW_SHOWNOACTIVATE))
            };
            SCREENS.set(true);
        }
        self.window
    }

    /// Pixels of the screen for each of a normal one.
    pub fn scale(&mut self) -> f32 {
        // SAFETY: a window of this thread.
        self.window().map_or(1.0, |h| unsafe { GetDpiForWindow(h) } as f32 / 96.0).clamp(0.5, 6.0)
    }

    /// Brings it back when its screen is gone. Without a place of its own it goes to the lower right.
    fn place(&self, h: HWND, (w, tall): (i32, i32)) {
        let r = frame(h);
        // SAFETY: the structure carries its size.
        let area = unsafe {
            let m = if self.at.is_some() {
                MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
            };
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(m, &mut i).as_bool() {
                return;
            }
            i.rcWork
        };
        let (x, y) = if self.at.is_some() { (r.left, r.top) } else { (area.right - w - w / 12, area.bottom - tall - w / 12) };
        put(h, x.min(area.right - w).max(area.left), y.min(area.bottom - tall).max(area.top));
    }

    pub fn show(&mut self, p: &Picture) {
        let Some(h) = self.window() else { return };
        if self.sheet.as_ref().is_none_or(|s| s.size != (p.w, p.h)) {
            self.sheet = Sheet::new(p.w, p.h);
            SCREENS.set(true);
        }
        let Some(s) = &mut self.sheet else { return };
        s.draw(p);
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let size = SIZE { cx: p.w, cy: p.h };
        // SAFETY: the bitmap is selected and has this size; every pointer lives through the call.
        let _ = unsafe {
            UpdateLayeredWindow(h, None, None, Some(&size), Some(s.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA)
        };
        if SCREENS.take() && HELD.get().is_none() {
            self.place(h, (p.w, p.h));
        }
    }

    /// Where it is, for the next start.
    pub fn moved(&mut self) -> Option<(i32, i32)> {
        let r = frame(self.window()?);
        self.at = Some((r.left, r.top));
        SCREENS.set(true);
        self.at
    }

    /// Sleeps for this long, or until the user does something. `None` means it should end.
    pub fn wait(&mut self, ms: u32) -> Option<Vec<Did>> {
        // SAFETY: the event is alive, and messages go to the windows of this thread.
        unsafe {
            if MsgWaitForMultipleObjectsEx(Some(&[self.stop.0]), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) == WAIT_OBJECT_0 {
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
        }
        Some(DID.take())
    }

    /// Shows a menu at the mouse. The number of the chosen line; an empty line separates.
    pub fn menu(&mut self, lines: &[String]) -> Option<usize> {
        let h = self.window()?;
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
        if let Some(h) = self.window.take().filter(|_| !GONE.get()) {
            // SAFETY: made by this thread, destroyed once.
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}
