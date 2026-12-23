//! Display on battery.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "battery_refresh",
        area: Area::Thermals,
        name: "Display on battery",
        explain: "The refresh rate while running on battery.",
        why: "A lower rate saves power; a higher one looks smoother. Neither is wrong.",
        fix: "One click, optional: switches to the highest rate. Undo switches back.",
        source: "https://support.microsoft.com/windows/change-the-refresh-rate-on-your-monitor-in-windows-c8ea729e-0678-015c-c415-f806f04aae5a",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if !s.pc.laptop || s.power.on_ac {
        return Finding::skipped(i, "Only matters while a laptop runs on battery.");
    }
    let Some(d) = s.displays.iter().find(|d| d.hz + 2 < d.max_hz) else {
        return Finding::fine(i, "Display at full speed on battery");
    };
    let change = Change {
        label: "Refresh rate on battery".into(),
        setting: Setting::Refresh { device: d.device.clone() },
        new: Value::Dword(d.max_hz),
        new_text: format!("{} Hz", d.max_hz),
        old_text: format!("{} Hz", d.hz),
    };
    vec![
        Finding::new(i, Severity::Info, format!("Display at {} Hz on battery", d.hz))
            .impact("saves battery, less smooth")
            .ev("supported", format!("{} Hz", d.max_hz))
            .toggle(change, "Uses more battery: often 5-15% shorter life (estimate)."),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn battery_only() {
        let mut s = sample::typical();
        assert_eq!(sample::run("battery_refresh", &s)[0].severity, Severity::Skipped);
        s.power.on_ac = false;
        let f = &sample::run("battery_refresh", &s)[0];
        assert!(matches!(&f.fix, Fix::OneClick { optional: true, .. }));
    }
}
