//! Charging.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "charge_rate",
        area: Area::Thermals,
        name: "Charging",
        explain: "Whether the battery really charges while plugged in, and how fast.",
        why: "A charger that is too weak drains the battery under load and makes the laptop slow itself down.",
        fix: "Guided: the right charger.",
        source: "https://learn.microsoft.com/windows/win32/power/battery-status-str",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let p = &s.power;
    if !p.battery || s.battery.is_none() {
        return Finding::skipped(i, "This PC has no battery.");
    }
    let Some(rate) = p.rate_mw else {
        return Finding::skipped(i, "The battery does not report how fast it charges.");
    };
    let watts = rate as f32 / 1000.0;
    let level = p.percent.map_or("unknown".to_string(), |v| format!("{v}%"));
    let ev = |f: Finding| f.ev("battery", level.clone()).ev("rate", format!("{watts:.0} W"));
    if p.on_ac && watts < -1.0 {
        // One reading can be a moment of heavy work, or a charge limit letting the battery fall.
        let rates: Vec<i32> = s.watch.iter().flat_map(|w| &w.samples).filter_map(|x| x.rate_mw).collect();
        let steady = rates.len() >= 3 && rates.iter().all(|r| *r < -1000);
        return vec![
            ev(Finding::new(i, if steady { Severity::Warn } else { Severity::Info }, "The battery drains although it is plugged in"))
                .impact("the laptop may slow itself down")
                .what(if steady {
                    "It did so during the whole watch. The charger may deliver less power than the laptop uses, or a charge limit is letting the battery fall."
                } else {
                    "That was one moment. It is normal right after plugging in, during heavy work, or with a charge limit. A full scan looks longer."
                })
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
        assert_eq!(sample::run("charge_rate", &s)[0].title, "Charging at 36 W");
        s.power.rate_mw = Some(-12_000);
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Info, "one moment proves nothing");
        s.watch.as_mut().unwrap().samples.iter_mut().step_by(10).for_each(|x| x.rate_mw = Some(-9000));
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Warn);
        s.power.on_ac = false;
        assert!(sample::run("charge_rate", &s)[0].title.contains("using 12 W"));
        s.power.rate_mw = None;
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Skipped);
        s.power.rate_mw = Some(-12_000);
        assert_eq!(sample::run("charge_rate", &s)[0].severity, Severity::Fine);
    }
}
