//! Timers that may wake the PC on battery.

use crate::core::prelude::*;
use crate::core::sleep::{MANY, Sleep, Who};

static CHECK: Simple = Simple::new(
    Info {
        id: "wake_timers",
        area: Area::Sleep,
        name: "Wake timers on battery",
        explain: "Whether scheduled tasks may wake the PC while it runs on battery.",
        why: "Updates and maintenance can wake a laptop at night or in a bag, and use its battery there.",
        fix: "One click: timers no longer wake the PC on battery. Plugged in, nothing changes.",
        source: "https://learn.microsoft.com/windows-hardware/customize/power-settings/sleep-settings-automatically-wake-for-tasks",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

pub const NOTE: &str = "Tasks that wanted to wake the PC run when you next use it. An alarm or a recording that relies on waking the PC \
                        does not work on battery then.";

/// The change that keeps timers from waking the PC on battery, while they may.
pub fn change(d: &Sleep) -> Option<Change> {
    let (plan, _) = d.timers.as_ref().filter(|t| t.1 != 0 && d.battery.is_some())?;
    Some(Change {
        label: "Wake timers on battery".into(),
        setting: Setting::WakeTimers { plan: plan.clone() },
        new: Value::Dword(0),
        new_text: "off".into(),
        old_text: word(d).into(),
    })
}

pub fn word(d: &Sleep) -> &'static str {
    match d.timers.as_ref().map(|t| t.1) {
        None => "n/a",
        Some(0) => "off",
        Some(2) => "important ones only",
        Some(_) => "on",
    }
}

/// How often a timer woke the PC on battery in the last week.
pub fn woke(d: &Sleep) -> usize {
    d.sessions.iter().filter(|s| s.who == Who::Itself && s.by.contains("timer") && !d.plugged(s.to)).count()
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(d) = s.sleep.as_ref().filter(|d| d.battery.is_some()) else {
        return Finding::skipped(i, "This PC has no battery.");
    };
    if d.timers.is_none() {
        return Finding::skipped(i, "This PC has no such setting.");
    }
    let n = woke(d);
    let f = |sev| {
        let f = Finding::new(i, sev, format!("Wake timers on battery: {}", word(d)));
        if n > 0 { f.ev("woke the PC on battery this week", count(n as u64, "time")) } else { f }
    };
    // Windows' own choice for laptops, and the one where only restarts for updates wake the PC, are fine.
    match change(d).filter(|_| d.timers.as_ref().is_some_and(|t| t.1 == 1)) {
        None => vec![f(Severity::Fine)],
        Some(c) if n >= MANY => vec![f(Severity::Warn).impact("costs battery while the PC sleeps").one_click(vec![c], NOTE)],
        Some(c) => vec![f(Severity::Info).toggle(c, NOTE)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_all_timers_are_worth_a_change() {
        let mut s = sample::troubled();
        assert!(matches!(sample::run("wake_timers", &s)[0].fix, Fix::OneClick { optional: true, .. }));
        for n in [0, 2] {
            s.sleep.as_mut().unwrap().timers.as_mut().unwrap().1 = n;
            assert_eq!(sample::run("wake_timers", &s)[0].severity, Severity::Fine);
        }
        s.sleep.as_mut().unwrap().timers = None;
        assert_eq!(sample::run("wake_timers", &s)[0].severity, Severity::Skipped);
    }
}
