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
        Ok((guid_text(&g), scheme_name(&g)))
    }
}

fn scheme_name(g: &GUID) -> String {
    let (mut buf, mut n) = ([0u16; 256], 512);
    // SAFETY: the buffer has room for the `n` bytes it is said to have.
    unsafe {
        let _ = PowerReadFriendlyName(None, Some(g), None, None, Some(buf.as_mut_ptr().cast()), &mut n);
    }
    super::unwide(&buf)
}

/// The name of any power plan, or its GUID when it has none.
pub fn plan_name(guid: &str) -> String {
    parse_guid(guid).map(|g| scheme_name(&g)).filter(|n| !n.is_empty()).unwrap_or_else(|| guid.into())
}

pub fn set_plan(guid: &str) -> Result<(), String> {
    let g = parse_guid(guid).ok_or("not a power plan id")?;
    // SAFETY: `g` is a valid GUID for the duration of the call.
    unsafe { PowerSetActiveScheme(None, Some(&g)).ok().map_err(|e| e.message()) }
}

/// Who keeps the PC awake, as Windows words it: "[PROCESS] ...". Only administrators may ask.
pub fn requests() -> Vec<String> {
    super::sleep::lines("/requests").into_iter().filter(|l| l.starts_with('[')).collect()
}

/// Whether something keeps the PC, or its screen, from going to sleep.
pub fn kept_awake() -> Option<(bool, bool)> {
    const EXECUTION_STATE: POWER_INFORMATION_LEVEL = POWER_INFORMATION_LEVEL(16);
    let mut s = 0u32;
    // SAFETY: Windows fills the four bytes of `s`.
    let r = unsafe { CallNtPowerInformation(EXECUTION_STATE, None, 0, Some((&raw mut s).cast()), 4) };
    r.is_ok().then_some((s & ES_SYSTEM_REQUIRED.0 != 0, s & ES_DISPLAY_REQUIRED.0 != 0))
}

pub fn status() -> SYSTEM_POWER_STATUS {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` is a valid out pointer.
    unsafe {
        let _ = GetSystemPowerStatus(&mut s);
    }
    s
}

const SUB_PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
pub const BOOST: &str = "be337238-0d82-4146-a960-4f3749d470c7";
pub const MAX_STATE: &str = "bc5038f7-23e0-4960-96da-33abaf5935ec";
/// The same for the fast cores of a processor with two kinds.
pub const MAX_STATE_FAST: &str = "bc5038f7-23e0-4960-96da-33abaf5935ed";

/// The highest speed in megahertz, 0 for no limit.
pub const MAX_MHZ: &str = "75b0ae3f-bce0-45a7-8c89-c9611c25e100";
pub const MAX_MHZ_FAST: &str = "75b0ae3f-bce0-45a7-8c89-c9611c25e101";

/// Whether this value of a setting keeps the processor from its full speed.
pub fn limits(id: &str, n: u32) -> bool {
    match id {
        BOOST => n == 0,
        MAX_STATE | MAX_STATE_FAST => n < 100,
        MAX_MHZ | MAX_MHZ_FAST => n > 0,
        _ => false,
    }
}

/// The processor settings Windows hides, with the names its documentation uses.
pub const PROCESSOR: [(&str, &str); 8] = [
    (BOOST, "boost mode"),
    (MAX_STATE, "highest speed allowed"),
    (MAX_STATE_FAST, "highest speed allowed, fast cores"),
    (MAX_MHZ, "highest clock"),
    (MAX_MHZ_FAST, "highest clock, fast cores"),
    ("893dee8e-2bef-41e0-89c6-b55d0929964c", "lowest speed"),
    ("0cc5b647-c1df-4637-891a-dec35c318583", "cores that stay awake, at least"),
    ("36687f9e-e3a5-4dbf-b1dc-15eb381c6863", "energy preference (0 fast, 100 saving)"),
];

/// The sleep settings of a plan, and in them "Allow wake timers": 0 no, 1 yes, 2 only important ones.
const SUB_SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const WAKE_TIMERS: &str = "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d";

/// One processor setting of a power plan.
pub fn processor(plan: &str, id: &str, ac: bool) -> Result<u32, String> {
    index(plan, &SUB_PROCESSOR, id, ac)
}

pub fn set_processor(plan: &str, id: &str, ac: bool, v: u32) -> Result<(), String> {
    set_index(plan, &SUB_PROCESSOR, id, ac, v)
}

/// Whether timers may wake the PC on battery.
pub fn wake_timers(plan: &str) -> Result<u32, String> {
    index(plan, &SUB_SLEEP, WAKE_TIMERS, false)
}

pub fn set_wake_timers(plan: &str, v: u32) -> Result<(), String> {
    set_index(plan, &SUB_SLEEP, WAKE_TIMERS, false, v)
}

fn index(plan: &str, group: &GUID, id: &str, ac: bool) -> Result<u32, String> {
    let (p, i) = parse_guid(plan).zip(parse_guid(id)).ok_or("not a power setting")?;
    let mut v = 0;
    // SAFETY: valid GUIDs and an out pointer.
    let e = unsafe {
        if ac {
            PowerReadACValueIndex(None, Some(&p), Some(group), Some(&i), &mut v).0
        } else {
            PowerReadDCValueIndex(None, Some(&p), Some(group), Some(&i), &mut v)
        }
    };
    if e == 0 { Ok(v) } else { Err(format!("Windows has no such power setting (error {e})")) }
}

fn set_index(plan: &str, group: &GUID, id: &str, ac: bool, v: u32) -> Result<(), String> {
    let (p, i) = parse_guid(plan).zip(parse_guid(id)).ok_or("not a power setting")?;
    // SAFETY: valid GUIDs.
    let e = unsafe {
        if ac {
            PowerWriteACValueIndex(None, &p, Some(group), Some(&i), v).0
        } else {
            PowerWriteDCValueIndex(None, &p, Some(group), Some(&i), v)
        }
    };
    if e != 0 {
        return Err(format!("Windows refused (error {e})"));
    }
    // Windows only looks at the new value when the plan is chosen again.
    if self::plan()?.0 == plan { set_plan(plan) } else { Ok(()) }
}

pub(super) fn powercfg() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = super::shell::clean_command("powercfg.exe");
    const NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(NO_WINDOW).stdin(std::process::Stdio::null());
    c
}

/// Tells Windows never to slow a program down to save power, or leaves that to Windows again.
/// Needs administrator rights.
pub fn set_full_speed(exe: &str, on: bool) -> Result<(), String> {
    let run = |a: &[&str]| powercfg().arg("/powerthrottling").args(a).output().map_err(|e| e.to_string());
    // An entry the user made must survive an undo, so Triage does not make it its own.
    if on {
        let list = run(&["list"])?;
        if !list.status.success() {
            return Err("Windows did not say which programs it already leaves at full speed".into());
        }
        if super::console_text(&list.stdout).to_lowercase().contains(&exe.to_lowercase()) {
            return Err("Windows already leaves this program at full speed".into());
        }
    }
    let o = run(&[if on { "disable" } else { "reset" }, "/path", exe])?;
    if o.status.success() { Ok(()) } else { Err(format!("powercfg stopped with {}", o.status)) }
}

/// Which programs asked for a faster system timer in the next ten seconds, and its period in
/// milliseconds, from Windows' own energy report. Needs administrator rights.
pub fn timer_users(dir: &std::path::Path, go: &mut dyn FnMut() -> bool) -> Result<Vec<(String, f32)>, String> {
    let text = super::sleep::report(dir, "energy.xml", &["/energy", "/xml", "/duration", "10"], go)?;
    Ok(parse_timers(&text))
}

/// Every request is a period in 100 ns, a process number and the path of the program. The words
/// around them are in the language of the PC, so only the values are looked at.
fn parse_timers(report: &str) -> Vec<(String, f32)> {
    let values: Vec<&str> = report.split('<').filter_map(|p| p.split_once('>')).map(|p| p.1.trim()).filter(|t| !t.is_empty()).collect();
    let mut out: Vec<(String, f32)> = Vec::new();
    for (i, path) in values.iter().enumerate().filter(|(_, v)| v.starts_with(r"\Device\") && v.to_lowercase().ends_with(".exe")) {
        let before = &values[i.saturating_sub(5)..i];
        let n: Vec<u32> = before.iter().filter_map(|v| v.parse().ok()).collect();
        let [.., period, _pid] = n[..] else { continue };
        if !(1000..=156_250).contains(&period) {
            continue;
        }
        let (name, ms) = (path.rsplit('\\').next().unwrap_or(path).to_string(), period as f32 / 1e4);
        match out.iter_mut().find(|o| o.0.eq_ignore_ascii_case(&name)) {
            Some(o) => o.1 = o.1.min(ms),
            None => out.push((name, ms)),
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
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
    if cfg!(test) {
        return;
    }
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};
    let t = wide(target);
    // Windows may wait for the other app, and Triage's own picture must not.
    std::thread::spawn(move || {
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // This thread ends right after the call.
            fMask: SEE_MASK_NOASYNC,
            lpVerb: w!("open"),
            lpFile: PCWSTR(t.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: the strings are NUL-terminated and live longer than the call. COM belongs to this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = ShellExecuteExW(&mut i);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_timer_requests_in_any_language() {
        let entry = |ms: u32, path: &str| {
            format!(
                "<Detail><Name>Angeforderter Zeitraum</Name><Value>{ms}</Value></Detail><Detail><Name>PID</Name><Value>42</Value></Detail><Detail><Name>Pfad</Name><Value>{path}</Value></Detail>"
            )
        };
        let player = r"\Device\HarddiskVolume3\Apps\Player.exe";
        let text = entry(10_000, player) + &entry(5_000, player) + &entry(10_000, r"\Device\X\b.exe") + &entry(7, r"\Device\X\c.exe");
        assert_eq!(super::parse_timers(&text), [("Player.exe".to_string(), 0.5), ("b.exe".into(), 1.0)]);
        assert!(super::parse_timers("no report").is_empty());
    }

    /// Reads only.
    #[test]
    fn reads_the_processor_settings_of_this_pc() {
        assert!(super::processor(super::BALANCED, super::MAX_STATE, true).is_ok_and(|v| v <= 100));
        assert!(super::processor(super::BALANCED, super::BALANCED, true).is_err());
    }

    #[test]
    fn guid_round_trip() {
        let g = super::parse_guid(super::BALANCED).unwrap();
        assert_eq!(super::guid_text(&g), super::BALANCED);
        assert!(super::parse_guid("nope").is_none());
    }
}
