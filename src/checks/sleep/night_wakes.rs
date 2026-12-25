//! Wake-ups in the night that nobody asked for.

use crate::core::prelude::*;
use crate::core::sleep::{MANY, night};

static CHECK: Simple = Simple::new(
    Info {
        id: "night_wakes",
        area: Area::Sleep,
        name: "Woken at night",
        explain: "How often the PC woke up between 22:00 and 7:00 without a person, and what woke it, from Windows' event log. A device \
                  counts only when the PC went back to sleep within 10 minutes.",
        why: "Every wake-up costs power and can start the fans. In a bag the PC also gets warm.",
        fix: "Guided: open the sleep timeline (Z), which names every wake-up and can switch off what causes it.",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(d) = &s.sleep else { return Finding::skipped(i, "Not read yet. A new scan does it.") };
    let (from, to) = night(d.taken);
    let slept = d.sessions.iter().any(|x| x.to > from && x.from < to);
    let causes = d.causes(from, to);
    let n: usize = causes.iter().map(|c| c.1).sum();
    let Some((worst, _)) = causes.first() else {
        return Finding::fine(i, if slept { "Nothing woke the PC last night" } else { "The PC did not sleep last night" });
    };
    let times = |n: usize| if n == 1 { "once".to_string() } else { format!("{n} times") };
    let mostly = if causes.len() > 1 { "mostly by" } else { "by" };
    let sev = if n >= MANY { Severity::Warn } else { Severity::Info };
    let mut f = Finding::new(i, sev, format!("Woken {} last night, {mostly}: {worst}", times(n)));
    for (by, n) in causes.iter().take(6) {
        f = f.ev(by, times(*n));
    }
    if sev == Severity::Info {
        return vec![f];
    }
    vec![f.impact(if d.battery.is_some() { "costs battery while you sleep" } else { "costs power, and can start the fans" }).guided(
        &[
            "Press Z to see every wake-up on a timeline.",
            if d.battery.is_some() {
                "Press f there to choose which devices may still wake the PC, and whether timers may on battery."
            } else {
                "Press f there to choose which devices may still wake the PC."
            },
        ],
        "",
        None,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn counts_only_what_nobody_wanted() {
        assert_eq!(sample::run("night_wakes", &sample::healthy())[0].severity, Severity::Fine);
        let f = &sample::run("night_wakes", &sample::troubled())[0];
        assert!(f.severity == Severity::Warn && f.title == "Woken 14 times last night, mostly by: Example Wi-Fi 6E", "{}", f.title);
    }
}
