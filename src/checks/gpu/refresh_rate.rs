//! Display refresh rate.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "refresh_rate",
        area: Area::Gpu,
        name: "Display refresh rate",
        explain: "Whether each display runs at the highest refresh rate it supports.",
        why: "Below its highest rate a display redraws less often than it could, so motion and scrolling look less smooth.",
        fix: "One click: switches to the highest rate at the current resolution. Undo switches back.",
        source: "https://support.microsoft.com/windows/change-the-refresh-rate-on-your-monitor-in-windows-c8ea729e-0678-015c-c415-f806f04aae5a",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.displays.is_empty() {
        return Finding::skipped(i, "No display is connected.");
    }
    // 59 and 60, or 143 and 144, are the same mode with different rounding. A rate of 0 or 1 means
    // the driver does not say.
    let slow: Vec<_> = s.displays.iter().filter(|d| d.hz > 1 && d.hz + 2 < d.max_hz).collect();
    let on_battery = s.pc.laptop && !s.power.on_ac;
    let Some(d) = slow.first().filter(|_| !on_battery) else {
        let list: Vec<_> = s.displays.iter().map(|d| format!("{} Hz", d.hz)).collect();
        return Finding::fine(i, format!("Display at {}", list.join(" and ")));
    };
    let changes = slow
        .iter()
        .map(|d| Change {
            label: format!("Refresh rate of {}", d.title()),
            setting: Setting::Refresh { device: d.device.clone() },
            new: Value::Dword(d.max_hz),
            new_text: format!("{} Hz", d.max_hz),
            old_text: format!("{} Hz", d.hz),
        })
        .collect();
    vec![
        Finding::new(i, Severity::Warn, format!("Display runs at {} Hz of its {} Hz", d.hz, d.max_hz))
            .impact(format!("{} instead of {} pictures a second", d.max_hz, d.hz))
            .what(format!("Your display can redraw {} times a second, but Windows is set to {}.", d.max_hz, d.hz))
            .ev("now", format!("{} x {} at {} Hz", d.width, d.height, d.hz))
            .ev("supported", format!("{} Hz", d.max_hz))
            .meter("rate", d.hz as f32 / d.max_hz as f32, format!("{} of {} Hz", d.hz, d.max_hz))
            .one_click(
                changes,
                "The screen may go black for a second while it switches. If Settings shows a \"Dynamic\" rate, this replaces it.",
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn below_maximum() {
        assert_eq!(sample::run("refresh_rate", &sample::healthy())[0].severity, Severity::Fine);
        let mut s = sample::typical();
        let f = &sample::run("refresh_rate", &s)[0];
        assert!(matches!(&f.fix, Fix::OneClick { changes, .. } if changes[0].new == Value::Dword(165)));
        s.power.on_ac = false;
        assert_eq!(sample::run("refresh_rate", &s)[0].severity, Severity::Fine, "saving battery is a fair choice");
        s = sample::healthy();
        s.displays[0].hz = 164;
        assert_eq!(sample::run("refresh_rate", &s)[0].severity, Severity::Fine);
    }
}
