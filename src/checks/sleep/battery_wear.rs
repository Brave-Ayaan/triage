//! Battery wear.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "battery_wear",
        area: Area::Sleep,
        name: "Battery wear",
        explain: "How much charge the battery still holds compared with when it was new.",
        why: "A worn battery lasts less long, and some laptops may slow down when it cannot deliver enough power.",
        fix: "Guided: a replacement battery, and a charge limit that slows the wear.",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(b) = s.battery.as_ref().filter(|b| b.design_mwh > 0 && b.full_mwh > 0) else {
        return Finding::skipped(i, "This PC has no battery, or it does not report its capacity.");
    };
    let share = (b.full_mwh as f32 / b.design_mwh as f32).min(1.0);
    let wh = |m: u32| format!("{} Wh", dec(m as f64 / 1000.0, 1));
    let sev = match share {
        x if x < 0.6 => Severity::Problem,
        x if x < 0.8 => Severity::Warn,
        _ => Severity::Fine,
    };
    let f = Finding::new(i, sev, format!("Battery holds {:.0}% of its original charge", share * 100.0)).meter(
        "health",
        share,
        format!("{:.0}%", share * 100.0),
    );
    // Some batteries only report numbers without a unit.
    let mut f = if b.relative { f } else { f.ev("when new", wh(b.design_mwh)).ev("now", wh(b.full_mwh)) };
    if b.cycles > 0 {
        f = f.ev("charge cycles", b.cycles.to_string());
    }
    if let Some(d) = &s.sleep {
        f = f.ev("forecast", d.forecast_text());
    }
    if sev == Severity::Fine {
        return vec![f];
    }
    vec![f.impact("shorter battery life").guided(
        &[
            "Ask the PC maker about a replacement battery.",
            "Set a charge limit of 80% in the PC maker's app if it has one. It slows the wear.",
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
    fn wear_levels() {
        let mut s = sample::healthy();
        for (now, sev) in [(65_100, Severity::Fine), (50_000, Severity::Warn), (33_000, Severity::Problem)] {
            s.battery.as_mut().unwrap().full_mwh = now;
            assert_eq!(sample::run("battery_wear", &s)[0].severity, sev);
        }
        s.battery = None;
        assert_eq!(sample::run("battery_wear", &s)[0].severity, Severity::Skipped);
    }
}
