//! Charging.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "charge_rate",
        area: Area::Thermals,
        name: "Charging",
        explain: "Whether the battery really charges while plugged in, and how fast.",
        why: "A charger that is too weak drains the battery under load and makes the laptop slow itself down.",
        fix: "",
        source: "https://learn.microsoft.com/windows-hardware/design/component-guidelines/battery-charging",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let p = &s.power;
    if !p.battery || s.battery.is_none() {
        return Finding::skipped(i, "This PC has no battery.");
    }
    let watts = p.rate_mw as f32 / 1000.0;
    let ev = |f: Finding| f.ev("battery", format!("{}%", p.percent)).ev("rate", format!("{watts:.0} W"));
    if p.on_ac && watts < -1.0 {
        return vec![
            ev(Finding::new(i, Severity::Warn, "The battery drains although it is plugged in"))
                .impact("the laptop may slow itself down")
                .what("The charger delivers less power than the laptop uses.")
                .guided(
                    &["Use the charger that came with the laptop.", "Charging over USB-C? Use one with at least the same wattage."],
                    "",
                    None,
                ),
        ];
    }
    let title = match (p.on_ac, watts) {
        (true, w) if w > 1.0 => format!("Charging at {w:.0} W"),
        (true, _) => "Plugged in, not charging (full or at its limit)".into(),
        (false, w) => format!("On battery, using {:.0} W", -w),
    };
    vec![ev(Finding::new(i, Severity::Fine, title))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn draining_while_plugged_in() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("charge_rate", &s)[0].title, "Charging at 41 W");
        s.power.rate_mw = -12_000;
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Warn);
        s.power.on_ac = false;
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Fine);
    }
}
