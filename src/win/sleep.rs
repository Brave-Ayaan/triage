//! Which devices may wake the PC, wake timers on battery, and the reports `powercfg` writes.

use super::{unwide, wide};
use std::path::Path;
use windows::Win32::System::Power::*;
use windows::core::PCWSTR;

fn list(flags: u32, query: u32) -> Vec<String> {
    let mut out = Vec::new();
    for i in 0..1000 {
        let mut buf = [0u16; 512];
        let mut n = size_of_val(&buf) as u32;
        // SAFETY: the buffer is passed with its size in bytes. The array is aligned for UTF-16.
        if unsafe { DevicePowerEnumDevices(i, flags, query, Some(buf.as_mut_ptr().cast()), &mut n) } == 0 {
            break;
        }
        out.push(unwide(&buf));
    }
    out
}

/// The devices the user can allow to wake the PC, and whether they may now. The same names as
/// `powercfg /devicequery wake_programmable`, but from the API, so nothing is cut or translated.
pub fn devices() -> Vec<(String, bool)> {
    const WAKE: u32 = PDCAP_WAKE_FROM_S0_SUPPORTED.0
        | PDCAP_WAKE_FROM_S1_SUPPORTED.0
        | PDCAP_WAKE_FROM_S2_SUPPORTED.0
        | PDCAP_WAKE_FROM_S3_SUPPORTED.0
        | PDCAP_WAKE_FROM_D0_SUPPORTED.0
        | PDCAP_WAKE_FROM_D1_SUPPORTED.0
        | PDCAP_WAKE_FROM_D2_SUPPORTED.0
        | PDCAP_WAKE_FROM_D3_SUPPORTED.0;
    // SAFETY: opens and closes the device list of this process. The lists in between only read.
    unsafe {
        let open = DevicePowerOpen(None) != 0;
        let can = list(DEVICEPOWER_FILTER_DEVICES_PRESENT | DEVICEPOWER_FILTER_WAKEPROGRAMMABLE, WAKE);
        let on = list(DEVICEPOWER_FILTER_DEVICES_PRESENT | DEVICEPOWER_FILTER_WAKEENABLED, WAKE);
        if open {
            DevicePowerClose();
        }
        can.into_iter().map(|d| (d.clone(), on.contains(&d))).collect()
    }
}

/// Whether one device may wake the PC. An error when it is not on the list.
pub fn may_wake(name: &str) -> Result<bool, String> {
    devices().into_iter().find(|d| d.0 == name).map(|d| d.1).ok_or("this device is not connected, or cannot wake the PC".into())
}

/// Needs administrator rights.
pub fn set_wake(name: &str, on: bool) -> Result<(), String> {
    // Only a name that Windows itself just listed goes any further.
    may_wake(name)?;
    let w = wide(name);
    let flag = if on { DEVICEPOWER_SET_WAKEENABLED } else { DEVICEPOWER_CLEAR_WAKEENABLED };
    // SAFETY: a NUL-terminated name, and the reserved argument is null as documented.
    unsafe { DevicePowerSetDeviceState(PCWSTR(w.as_ptr()), flag, None) };
    // Looking again says more than the return value, which differs from its documentation.
    if may_wake(name)? == on { Ok(()) } else { Err("Windows did not take the change".into()) }
}

/// How long one report of Windows may take.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs a `powercfg` report into a file of `dir`, and deletes the file after reading it. `go` is asked
/// all the time whether to go on.
pub fn report(dir: &Path, name: &str, args: &[&str], go: &mut dyn FnMut() -> bool) -> Result<String, String> {
    let file = dir.join(name);
    let mut c = super::power::powercfg();
    c.args(args).arg("/output").arg(&file).current_dir(dir);
    let o = super::shell::output(c, LIMIT, go);
    let text = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    o?;
    let b = text.map_err(|_| "Windows did not write the report".to_string())?;
    // The file can be UTF-16.
    Ok(if b.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&b[2..].as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&b).into_owned()
    })
}

/// What a `powercfg` command prints, line by line. It is in the language of the PC, so it is only shown.
pub fn lines(arg: &str) -> Vec<String> {
    ask(arg).unwrap_or_default()
}

/// The same, or `None` when the command failed.
pub fn ask(arg: &str) -> Option<Vec<String>> {
    let mut c = super::power::powercfg();
    c.arg(arg);
    let o = super::shell::output(c, LIMIT, &mut || true).ok().filter(|o| o.status.success())?;
    Some(super::console_text(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

#[cfg(test)]
mod tests {
    /// Reads only.
    #[test]
    fn asks_this_pc() {
        for _ in 0..3 {
            let t = std::time::Instant::now();
            println!("{} in {:?}", super::devices().len(), t.elapsed());
        }
        let all = super::devices();
        assert!(all.iter().all(|d| !d.0.is_empty()));
        assert!(super::may_wake("no such device & calc").is_err());
        // Refused before anything is written.
        assert!(super::set_wake("no such device & calc", false).is_err());
        println!("{} can wake, {} may", all.len(), all.iter().filter(|d| d.1).count());
    }
}
