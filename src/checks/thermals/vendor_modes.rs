//! PC maker's performance modes.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "vendor_modes",
        area: Area::Thermals,
        name: "PC maker's performance modes",
        explain: "Many laptops have their own quiet, balanced and performance modes, besides the Windows one.",
        why: "The maker's mode decides how much power and fan speed the laptop allows, which can matter more than the Windows setting.",
        fix: "Guided: the PC maker's own app.",
        source: "https://support.microsoft.com/windows/change-the-power-mode-for-your-windows-pc-c2aff038-22c9-f46d-5ca0-78696fdf2de8",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

/// (maker, its app, how to find the mode)
const TOOLS: [(&str, &str); 7] = [
    ("hp", "myHP, or the gaming hub on gaming laptops"),
    ("hewlett", "HP Power Manager"),
    ("dell", "Dell Power Manager or Alienware Command Center"),
    ("lenovo", "Lenovo Vantage (or Fn + Q)"),
    ("asus", "MyASUS or Armoury Crate (or Fn + F)"),
    ("acer", "AcerSense, PredatorSense or NitroSense"),
    ("micro-star", "MSI Center"),
];

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let maker = s.pc.maker.to_lowercase();
    let tool = TOOLS.iter().find(|(m, _)| maker.starts_with(m)).filter(|_| s.pc.laptop);
    let Some((_, tool)) = tool else {
        return Finding::skipped(i, "No known performance app for this PC.");
    };
    vec![
        Finding::new(i, Severity::Info, "Your laptop has its own performance modes")
            .impact("good to know")
            .ev("maker", s.pc.maker.clone())
            .ev("where", *tool)
            .ev("current mode", "not readable without the maker's app")
            .guided(
                &["Plugged in and working hard: choose Performance.", "In a quiet room or on battery: choose Balanced or Quiet."],
                "Triage explains these modes but never controls the maker's app.",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn known_makers() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("vendor_modes", &s)[0].severity, Severity::Skipped);
        s.pc.maker = "LENOVO".into();
        assert_eq!(sample::run("vendor_modes", &s)[0].severity, Severity::Info);
    }
}
