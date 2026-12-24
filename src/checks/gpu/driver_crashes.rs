//! Crashes of the display driver.

use crate::core::prelude::*;
use crate::win::locale;

static CHECK: Simple = Simple::new(
    Info {
        id: "driver_crashes",
        area: Area::Gpu,
        name: "Display driver crashes",
        explain: "How often the display driver stopped responding (event 4101), or caused a blue screen, in the last 30 days, before \
                  and after the driver was last changed.",
        why: "Each time the picture freezes for a few seconds, and games and drawing programs can close.",
        fix: "Guided: the usual causes, and the card maker's driver page. Triage never installs drivers.",
        source: "https://learn.microsoft.com/windows-hardware/drivers/display/timeout-detection-and-recovery",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    // Windows does not say which chip it was. With two, the dedicated one is the likely one.
    let Some(g) = s.dedicated_gpu().or(s.gpus.first()) else {
        return Finding::skipped(i, "Windows lists no graphics chip.");
    };
    let n = s.driver_crashes.len();
    let changed = |f: Finding| {
        let when = if g.changed > 0 { locale::date(g.changed) } else { "n/a".into() };
        f.ev("driver now", format!("{}, {}", short_name(&g.name), driver_version(g))).ev("last driver change", when)
    };
    if n == 0 {
        return vec![changed(Finding::new(i, Severity::Fine, "No display driver crash in 30 days"))];
    }
    let new = s.driver_crashes.iter().filter(|c| g.changed > 0 && c.0 >= g.changed).count();
    // One can come from anything. Several are a pattern.
    let sev = if n >= 3 { Severity::Warn } else { Severity::Info };
    let mut f =
        changed(Finding::new(i, sev, format!("The display driver crashed {}", if n == 1 { "once".into() } else { format!("{n} times") })))
            .impact("in the last 30 days (from the Windows log)")
            .what(match (g.changed > 0, new) {
                (false, _) => "Windows had to restart the display driver.",
                (_, 0) => "All of it was before the driver was last changed, so it may be over.",
                (_, x) if x == n => "All of it was with the driver that is installed now.",
                _ => "It happened with the old driver and with the one that is installed now.",
            });
    if g.changed > 0 {
        f = f.ev("with the driver now", new.to_string()).ev("with an older driver", (n - new).to_string());
    }
    for (t, what) in s.driver_crashes.iter().take(5) {
        f = f.ev(format!("{} {}", locale::day(*t), locale::time(*t, "")), what.clone());
    }
    let name = g.name.to_lowercase();
    let page = if name.contains("nvidia") {
        "https://www.nvidia.com/drivers"
    } else if name.contains("amd") || name.contains("radeon") {
        "https://www.amd.com/support"
    } else {
        "https://www.intel.com/content/www/us/en/download-center/home.html"
    };
    vec![f.guided(
        &[
            "Remove overclocking and undervolting of the card first: it is the most common cause.",
            "Check the temperature while you play. Heat and a weak charger or power supply also cause it.",
            "If it began after a driver change, install the version before it. Otherwise install the newest one.",
        ],
        "Press o for the card maker's own driver page.",
        Some(page),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn counts_before_and_after_the_driver_change() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("driver_crashes", &s)[0].severity, Severity::Fine);
        s.gpus[0].changed = 1000;
        s.driver_crashes = vec![(3000, "a".into()), (2000, "a".into()), (500, "a".into())];
        let f = &sample::run("driver_crashes", &s)[0];
        assert!(f.severity == Severity::Warn && f.title.ends_with("3 times"));
        assert!(f.evidence.contains(&("with the driver now".into(), "2".into())));
        s.driver_crashes.truncate(1);
        assert_eq!(sample::run("driver_crashes", &s)[0].severity, Severity::Info);
    }
}
