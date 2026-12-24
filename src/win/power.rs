//! Power source, power plan and power mode.

use super::{system_dll, wide};
use crate::core::settings::Hive;
use crate::core::snapshot::Power;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::System::Power::*;
use windows::core::{GUID, PCSTR};

pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
pub const POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
pub const MODE_EFFICIENCY: &str = "961cc777-2547-4f9d-8174-7d86181b8a7a";
pub const MODE_BALANCED: &str = "00000000-0000-0000-0000-000000000000";
pub const MODE_PERFORMANCE: &str = "ded574b5-45a0-4f42-8737-46345c09c238";

pub fn mode_name(guid: &str) -> &'static str {
    match guid {
        MODE_EFFICIENCY => "Best power efficiency",
        MODE_BALANCED => "Balanced",
        MODE_PERFORMANCE => "Best performance",
        _ => "custom",
    }
}

fn guid_text(g: &GUID) -> String {
    format!("{g:?}").to_lowercase()
}

pub fn parse_guid(s: &str) -> Option<GUID> {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok().map(GUID::from_u128))?
}

/// The active power plan: (GUID, friendly name).
pub fn plan() -> Result<(String, String), String> {
    // SAFETY: Windows allocates the GUID; it is copied and freed here. The name buffer is sized.
    unsafe {
        let mut p = std::ptr::null_mut();
        PowerGetActiveScheme(None, &mut p).ok().map_err(|e| e.message())?;
        let g = *p;
        LocalFree(Some(HLOCAL(p.cast())));
        let mut buf = [0u16; 256];
        let mut n = 512;
        let _ = PowerReadFriendlyName(None, Some(&g), None, None, Some(buf.as_mut_ptr().cast()), &mut n);
        Ok((guid_text(&g), super::unwide(&buf)))
    }
}

pub fn set_plan(guid: &str) -> Result<(), String> {
    let g = parse_guid(guid).ok_or("not a power plan id")?;
    // SAFETY: `g` is a valid GUID for the duration of the call.
    unsafe { PowerSetActiveScheme(None, Some(&g)).ok().map_err(|e| e.message()) }
}

pub fn status() -> SYSTEM_POWER_STATUS {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` is a valid out pointer.
    unsafe {
        let _ = GetSystemPowerStatus(&mut s);
    }
    s
}

const SCHEMES: &str = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";

fn export(name: &std::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
    // SAFETY: a loaded module and a NUL-terminated name.
    unsafe { GetProcAddress(system_dll("powrprof.dll")?, PCSTR(name.as_ptr().cast())) }
}

/// Power modes for (plugged in, battery). Empty when this PC has no power mode slider.
/// Windows 11 has documented functions for this. Windows 10 only keeps the choice in the registry.
pub fn modes() -> (String, String) {
    let get = |f: &std::ffi::CStr, value: &str| {
        let documented = export(f).and_then(|f| {
            let mut g = GUID::zeroed();
            // SAFETY: PowerGetUserConfigured..PowerMode(out GUID) returns a Win32 error code.
            let f: unsafe extern "system" fn(*mut GUID) -> u32 = unsafe { std::mem::transmute(f) };
            (unsafe { f(&mut g) } == 0).then(|| guid_text(&g))
        });
        documented.unwrap_or_else(|| super::reg::text(Hive::Machine, SCHEMES, value).trim_matches(['{', '}']).to_lowercase())
    };
    (
        get(c"PowerGetUserConfiguredACPowerMode", "ActiveOverlayAcPowerScheme"),
        get(c"PowerGetUserConfiguredDCPowerMode", "ActiveOverlayDcPowerScheme"),
    )
}

/// The power mode while plugged in, or on battery.
pub fn mode(ac: bool) -> Result<String, String> {
    let (on, off) = modes();
    let m = if ac { on } else { off };
    if m.is_empty() { Err("this PC has no power mode setting".into()) } else { Ok(m) }
}

/// Sets a power mode. Windows 11 has a documented function for each power source. The Windows 10
/// call behind the slider has no header and only works on the power source in use, so the other
/// one is refused there instead of changing the wrong mode.
pub fn set_mode(ac: bool, guid: &str) -> Result<(), String> {
    let g = parse_guid(guid).ok_or("not a power mode id")?;
    let done = |e: u32| if e == 0 { Ok(()) } else { Err(format!("Windows refused (error {e})")) };
    if let Some(f) = export(if ac { c"PowerSetUserConfiguredACPowerMode" } else { c"PowerSetUserConfiguredDCPowerMode" }) {
        // SAFETY: PowerSetUserConfigured..PowerMode(const GUID*) returns a Win32 error code.
        let f: unsafe extern "system" fn(*const GUID) -> u32 = unsafe { std::mem::transmute(f) };
        return done(unsafe { f(&g) });
    }
    if (status().ACLineStatus != 0) != ac {
        let what = if ac { "Plug the PC in first" } else { "Unplug the charger first" };
        return Err(format!("{what}: Windows only changes the power mode of the power source in use"));
    }
    let f = export(c"PowerSetActiveOverlayScheme").ok_or("this version of Windows has no power mode setting")?;
    // SAFETY: the export takes one GUID by value and returns a Win32 error code.
    let f: unsafe extern "system" fn(GUID) -> u32 = unsafe { std::mem::transmute(f) };
    done(unsafe { f(g) })
}

pub fn read() -> Power {
    let s = status();
    let (plan, plan_name) = plan().unwrap_or_default();
    let (mode_ac, mode_dc) = modes();
    let battery = s.BatteryFlag & 128 == 0 && s.BatteryFlag != 255;
    Power {
        // 255 means Windows does not know. Without a battery there is only one answer.
        on_ac: s.ACLineStatus == 1 || !battery,
        battery,
        // 255 means Windows does not know.
        percent: Some(s.BatteryLifePercent as u32).filter(|p| *p <= 100),
        plan,
        plan_name,
        mode_ac,
        mode_dc,
        rate_mw: None,
    }
}

/// Opens a file, folder, `ms-settings:` page or web page with its normal app.
pub fn open_link(target: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};
    let t = wide(target);
    // SAFETY: strings are NUL-terminated.
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn guid_round_trip() {
        let g = super::parse_guid(super::BALANCED).unwrap();
        assert_eq!(super::guid_text(&g), super::BALANCED);
        assert!(super::parse_guid("nope").is_none());
    }
}
