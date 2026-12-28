//! Numbers in plain, regional form.

use crate::win::locale::{self, decimal};

/// One decimal place with the user's decimal sign.
pub fn dec(v: f64, places: usize) -> String {
    format!("{v:.places$}").replace('.', decimal())
}

/// "1.8 GB", "640 MB", "12 KB".
pub fn size(b: u64) -> String {
    let (v, u) = split(b);
    format!("{v} {u}")
}

/// A size without a zero after the decimal sign: "32 GB".
pub fn whole(b: u64) -> String {
    size(b).replace(&format!("{}0 ", decimal()), " ")
}

/// A size as (number, unit).
pub fn split(b: u64) -> (String, &'static str) {
    // The unit is chosen after rounding, so nothing reads "1024 KB".
    let (k, m, g) = (b as f64 / 1024.0, b as f64 / 1_048_576.0, b as f64 / 1_073_741_824.0);
    if b < 1024 {
        (b.to_string(), "B")
    } else if k.round() < 1024.0 {
        (dec(k, 0), "KB")
    } else if m.round() < 1024.0 {
        (dec(m, 0), "MB")
    } else if g.round() < 1000.0 {
        (dec(g, if g >= 99.95 { 0 } else { 1 }), "GB")
    } else {
        (dec(g / 1024.0, 1), "TB")
    }
}

/// "1 file", "3 files", "1,204 files".
pub fn count(n: u64, what: &str) -> String {
    let end = match n {
        1 => "",
        _ if what.ends_with('s') => "es",
        _ => "s",
    };
    format!("{} {what}{end}", thousands(n))
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let sep = locale::thousands();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out += sep;
        }
        out.push(c);
    }
    out
}

/// "3 days ago", "5 weeks ago", "today".
pub fn ago(then: i64, now: i64) -> String {
    let d = (locale::day_number(now) - locale::day_number(then)).max(0);
    match d {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..14 => format!("{d} days ago"),
        14..60 => format!("{} weeks ago", d / 7),
        60..730 => format!("{} months ago", d / 30),
        _ => format!("{} years ago", d / 365),
    }
}

/// "61°C", or "142°F" when `unit` is "f".
pub fn degrees(c: f32, unit: &str) -> String {
    if unit == "f" { format!("{:.0}°F", c * 1.8 + 32.0) } else { format!("{c:.0}°C") }
}

/// "2 d 4 h", "3 h 5 min", "12 min".
pub fn span(s: u64) -> String {
    let (d, h, m) = (s / 86_400, s / 3600 % 24, s / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} d {h} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(size(500), "500 B");
        assert_eq!(size(4_402_341_478), "4.1 GB");
        assert_eq!(size(343 << 30), "343 GB");
        assert_eq!(size(2 << 40), "2.0 TB");
        assert_eq!((size((1 << 20) - 1), size((1 << 30) - 1)), ("1 MB".into(), "1.0 GB".into()));
        assert_eq!((size((100 << 30) - 1), size((1000 << 30) - 1)), ("100 GB".into(), "1.0 TB".into()));
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(2914, "file"), "2,914 files");
        assert_eq!(ago(0, 21 * 86_400), "3 weeks ago");
        assert_eq!(ago(23 * 3600, 33 * 3600), "yesterday", "dates count, not hours");
        assert_eq!(span(187_200), "2 d 4 h");
    }
}
