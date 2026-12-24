//! Monitors, refresh rates and window animations.

use super::{unwide, wide};
use crate::core::snapshot::Display;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR};

fn mode(device: &str, i: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let w = wide(device);
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: `m` is sized as Windows expects.
    unsafe { EnumDisplaySettingsExW(PCWSTR(w.as_ptr()), i, &mut m, ENUM_DISPLAY_SETTINGS_FLAGS(0)).as_bool().then_some(m) }
}

pub fn list() -> Vec<Display> {
    let mut out = Vec::new();
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: `d` is sized as Windows expects.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() {
            break;
        }
        let device = unwide(&d.DeviceName);
        let Some(m) = mode(&device, ENUM_CURRENT_SETTINGS) else { continue };
        if m.dmPelsWidth == 0 {
            continue;
        }
        let max_hz = (0..)
            .map_while(|i| mode(&device, ENUM_DISPLAY_SETTINGS_MODE(i)))
            .filter(|x| (x.dmPelsWidth, x.dmPelsHeight) == (m.dmPelsWidth, m.dmPelsHeight))
            .map(|x| x.dmDisplayFrequency)
            .max()
            .unwrap_or(m.dmDisplayFrequency);
        // SAFETY: a null device context means the primary screen; it is released right after.
        let scale = unsafe {
            let dc = GetDC(None);
            let v = GetDeviceCaps(Some(dc), LOGPIXELSX);
            let real = GetDeviceCaps(Some(dc), DESKTOPHORZRES);
            let seen = GetDeviceCaps(Some(dc), HORZRES).max(1);
            ReleaseDC(None, dc);
            // A program that is not DPI-aware sees 96 dpi and a smaller desktop; undo that.
            (v * 100 / 96) * real / seen
        };
        out.push(Display {
            adapter: unwide(&d.DeviceString),
            width: m.dmPelsWidth,
            height: m.dmPelsHeight,
            hz: m.dmDisplayFrequency,
            max_hz,
            scale: scale as u32,
            device,
        });
    }
    out
}

pub fn refresh(device: &str) -> Result<u32, String> {
    mode(device, ENUM_CURRENT_SETTINGS).map(|m| m.dmDisplayFrequency).ok_or("the display is not connected".into())
}

/// Changes only the refresh rate, after asking the driver whether it accepts the mode. A faster rate
/// lasts until the user signs out, unless `keep_refresh` follows: a screen that stays black must not
/// come back black.
pub fn set_refresh(device: &str, hz: u32) -> Result<(), String> {
    let saved = mode(device, ENUM_REGISTRY_SETTINGS).map_or(0, |m| m.dmDisplayFrequency);
    change(device, hz, if hz > saved { CDS_TYPE(0) } else { CDS_UPDATEREGISTRY })
}

/// Saves the refresh rate the display has now.
pub fn keep_refresh(device: &str) -> Result<(), String> {
    change(device, refresh(device)?, CDS_UPDATEREGISTRY)
}

fn change(device: &str, hz: u32, how: CDS_TYPE) -> Result<(), String> {
    let mut m = mode(device, ENUM_CURRENT_SETTINGS).ok_or("the display is not connected")?;
    m.dmDisplayFrequency = hz;
    m.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT;
    let w = wide(device);
    for flags in [CDS_TEST, how] {
        // SAFETY: `m` came from Windows and `w` is NUL-terminated.
        let r = unsafe { ChangeDisplaySettingsExW(PCWSTR(w.as_ptr()), Some(&m), None, flags, None) };
        if r != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("the display does not accept {hz} Hz"));
        }
    }
    Ok(())
}

pub fn animations() -> Result<bool, String> {
    let mut on = BOOL(0);
    // SAFETY: this action writes one BOOL.
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default()).map_err(|e| e.message())?;
    }
    Ok(on.as_bool())
}

pub fn set_animations(on: bool) -> Result<(), String> {
    // SAFETY: this action takes the new state in the pointer argument itself.
    unsafe {
        SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, Some(on as usize as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)
            .map_err(|e| e.message())
    }
}
