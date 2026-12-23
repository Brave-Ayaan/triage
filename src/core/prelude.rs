//! Everything a check needs: `use crate::core::prelude::*;`

pub use super::config::Config;
pub use super::fmt::{ago, count, dec, size};
pub use super::model::*;
pub use super::settings::{Setting, Value};
pub use super::snapshot::*;

/// The last part of a path.
pub fn file_name(p: &str) -> &str {
    p.rsplit('\\').next().unwrap_or(p)
}

/// Compares a path with a program name, with or without ".exe".
pub fn same_exe(path: &str, name: &str) -> bool {
    let clean = |s: &str| file_name(s).to_lowercase().trim_end_matches(".exe").to_string();
    !name.is_empty() && clean(path) == clean(name)
}

/// "NVIDIA GeForce RTX 4060 Laptop GPU" to "RTX 4060 Laptop", "Intel(R) Core(TM) i7" to "Core i7".
pub fn short_name(name: &str) -> String {
    let mut n = name.to_string();
    for x in ["(R)", "(TM)", "(tm)", "NVIDIA GeForce ", "NVIDIA ", "AMD ", " GPU", " CPU", " Processor"] {
        n = n.replace(x, "");
    }
    if let Some(i) = n.find(" @ ") {
        n.truncate(i);
    }
    // Plain "Intel Graphics" needs its maker's name to make sense.
    if n != "Intel Graphics" {
        n = n.trim_start_matches("Intel ").to_string();
    }
    n.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// NVIDIA's own version number is hidden in the last five digits of the Windows one.
pub fn driver_version(g: &Gpu) -> String {
    let digits: String = g.driver.chars().filter(|c| c.is_ascii_digit()).collect();
    if g.name.contains("NVIDIA") && digits.len() > 5 {
        let d = &digits[digits.len() - 5..];
        return format!("{}.{}", &d[..3], &d[3..]);
    }
    g.driver.clone()
}

/// The answer of the Wi-Fi checks when there is no Wi-Fi reading.
pub fn no_wifi(i: &Info, s: &Snapshot) -> Vec<Finding> {
    let hidden = s.adapters.iter().any(|a| a.wifi && a.up);
    Finding::skipped(
        i,
        if hidden {
            "Windows only shows Wi-Fi details to apps with location access. Turn on \"Let desktop apps access your location\" in Settings, Privacy, to use this check."
        } else {
            "No Wi-Fi is connected."
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(short_name("NVIDIA GeForce RTX 4060 Laptop GPU"), "RTX 4060 Laptop");
        assert_eq!(short_name("Intel(R) Core(TM) i7-9700 CPU @ 3.00GHz"), "Core i7-9700");
        assert_eq!(short_name("Intel(R) Graphics"), "Intel Graphics");
        assert!(same_exe(r"C:\Games\Demo.EXE", "demo") && !same_exe(r"C:\Games\Demo.exe", ""));
        let g = Gpu { name: "NVIDIA X".into(), driver: "32.0.15.9144".into(), ..Default::default() };
        assert_eq!(driver_version(&g), "591.44");
    }
}
