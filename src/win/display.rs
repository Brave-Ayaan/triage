//! Monitors, refresh rates and window animations.

use super::{unwide, wide};
use crate::core::snapshot::Display;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR};

fn mode(device: &str, i: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let w = wide(device);
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: `m` is sized as Windows expects.
    unsafe { EnumDisplaySettingsExW(PCWSTR(w.as_ptr()), i, &mut m, ENUM_DISPLAY_SETTINGS_FLAGS(0)).as_bool().then_some(m) }
}

/// The devices whose screen is part of the PC.
fn built_in() -> Vec<String> {
    use windows::Win32::Devices::Display::*;
    let (mut np, mut nm) = (0, 0);
    // SAFETY: both lists are as long as Windows asked for, and every request carries its own size.
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return vec![];
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return vec![];
        }
        paths.truncate(np as usize);
        let inside = [
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
        ];
        paths.retain(|p| inside.contains(&p.targetInfo.outputTechnology));
        paths
            .iter()
            .filter_map(|p| {
                let mut n = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                n.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                n.header.size = size_of_val(&n) as u32;
                (n.header.adapterId, n.header.id) = (p.sourceInfo.adapterId, p.sourceInfo.id);
                (DisplayConfigGetDeviceInfo(&mut n.header) == 0).then(|| unwide(&n.viewGdiDeviceName))
            })
            .collect()
    }
}

pub fn list() -> Vec<Display> {
    let mut out = Vec::new();
    let built_in = built_in();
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
        let mut rates: Vec<u32> = (0..)
            .map_while(|i| mode(&device, ENUM_DISPLAY_SETTINGS_MODE(i)))
            .filter(|x| (x.dmPelsWidth, x.dmPelsHeight) == (m.dmPelsWidth, m.dmPelsHeight))
            // SAFETY: a plain number, whichever way the union is read. Interlaced modes draw half a
            // picture at a time, so their rate counts double.
            .filter(|x| unsafe { x.Anonymous2.dmDisplayFlags } & DM_INTERLACED.0 == 0)
            .map(|x| x.dmDisplayFrequency)
            .collect();
        rates.sort_unstable();
        rates.dedup();
        let max_hz = rates.last().copied().unwrap_or(m.dmDisplayFrequency);
        out.push(Display {
            adapter: unwide(&d.DeviceString),
            width: m.dmPelsWidth,
            height: m.dmPelsHeight,
            hz: m.dmDisplayFrequency,
            max_hz,
            rates,
            scale: scale(&m),
            built_in: built_in.contains(&device),
            device,
        });
    }
    out
}

/// The text size of the screen with this mode, in percent.
fn scale(m: &DEVMODEW) -> u32 {
    let (mut x, mut y) = (96, 96);
    // SAFETY: plain calls on this thread, whose setting is put back. The position is the part of
    // the union that display modes use.
    unsafe {
        // Otherwise Windows tells a console program that every screen has 96 dpi.
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let at = m.Anonymous1.Anonymous2.dmPosition;
        let screen = MonitorFromPoint(POINT { x: at.x, y: at.y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        SetThreadDpiAwarenessContext(old);
    }
    x * 100 / 96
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
