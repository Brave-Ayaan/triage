//! Dates, times and decimal signs in the user's regional format.

use super::unwide;
use std::sync::OnceLock;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::*;
use windows::Win32::System::Time::*;
use windows::core::{PCWSTR, w};

/// The user's own region. Tests always run as English (United States) in UTC.
const REGION: PCWSTR = if cfg!(test) { w!("en-US") } else { PCWSTR::null() };

/// Unix seconds to local date and time.
pub fn local(unix: i64) -> SYSTEMTIME {
    let t = (unix + 11_644_473_600).max(0) as u64 * 10_000_000;
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain conversions between valid structs.
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut utc);
        if cfg!(test) {
            return utc;
        }
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut out);
    }
    out
}

/// "2:14 PM" or "14:14". `style` is "auto", "12" or "24".
pub fn time(unix: i64, style: &str) -> String {
    let (t, mut buf) = (local(unix), [0u16; 40]);
    let fmt = match style {
        "12" => w!("h:mm tt"),
        "24" => w!("HH:mm"),
        _ => PCWSTR::null(),
    };
    // A custom format and TIME_NOSECONDS cannot be combined.
    let flags = if fmt.is_null() { TIME_NOSECONDS } else { Default::default() };
    // SAFETY: the null locale name means the user's own format.
    unsafe { GetTimeFormatEx(REGION, flags, Some(&t), fmt, Some(&mut buf)) };
    unwide(&buf)
}

/// The user's short date.
pub fn date(unix: i64) -> String {
    let (t, mut buf) = (local(unix), [0u16; 80]);
    // SAFETY: as above.
    unsafe { GetDateFormatEx(REGION, DATE_SHORTDATE, Some(&t), PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    unwide(&buf)
}

/// Month and day, such as "Dec 22", in the user's own order ("22 Dec").
pub fn day(unix: i64) -> String {
    let mut order = [0u16; 80];
    let (t, mut buf) = (local(unix), [0u16; 80]);
    // SAFETY: as above.
    unsafe {
        GetLocaleInfoEx(REGION, LOCALE_SSHORTDATE, Some(&mut order));
        let o = unwide(&order);
        let day_first = o.find('d') < o.find('M');
        let f = if day_first { w!("d MMM") } else { w!("MMM d") };
        GetDateFormatEx(REGION, Default::default(), Some(&t), f, Some(&mut buf), PCWSTR::null());
    }
    unwide(&buf)
}

/// Counts local calendar days, to compare two dates.
pub fn day_number(unix: i64) -> i64 {
    let t = local(unix);
    super::events::days(t.wYear as i64, t.wMonth as i64, t.wDay as i64)
}

/// The user's decimal sign, read once.
pub fn decimal() -> &'static str {
    static D: OnceLock<String> = OnceLock::new();
    D.get_or_init(|| sign(LOCALE_SDECIMAL).filter(|s| !s.is_empty()).unwrap_or(".".into()))
}

/// What the user puts between thousands, read once. Some regions use nothing.
pub fn thousands() -> &'static str {
    static T: OnceLock<String> = OnceLock::new();
    T.get_or_init(|| sign(LOCALE_STHOUSAND).unwrap_or(",".into()))
}

/// The user's currency sign, and whether it goes before the number and with a space. Read once.
pub fn currency() -> &'static (String, bool, bool) {
    static C: OnceLock<(String, bool, bool)> = OnceLock::new();
    C.get_or_init(|| {
        // LOCALE_ICURRENCY: 0 "$1", 1 "1$", 2 "$ 1", 3 "1 $".
        let place = sign(LOCALE_ICURRENCY).and_then(|s| s.parse().ok()).unwrap_or(0);
        (sign(LOCALE_SCURRENCY).unwrap_or("$".into()), place % 2 == 0, place >= 2)
    })
}

/// A number with a currency sign, placed as the user's region does it.
pub fn money(n: &str, unit: &str) -> String {
    let (_, before, space) = currency();
    let gap = if *space { " " } else { "" };
    if *before { format!("{unit}{gap}{n}") } else { format!("{n}{gap}{unit}") }
}

fn sign(which: u32) -> Option<String> {
    let mut buf = [0u16; 16];
    // SAFETY: as above.
    let n = unsafe { GetLocaleInfoEx(REGION, which, Some(&mut buf)) };
    (n > 0).then(|| unwide(&buf))
}
