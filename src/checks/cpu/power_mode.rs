//! Power plan and mode.

use crate::core::prelude::*;
use crate::win::power;

static CHECK: Simple = Simple::new(
    Info {
        id: "power_mode",
        area: Area::Cpu,
        name: "Power plan and mode",
        explain: "The Windows power plan and power mode for the current power source.",
        why: "In a power-saving mode the processor speeds up less readily, even when the PC is plugged in.",
        fix: "One click: switches to Balanced. Undo puts the old plan or mode back.",
        source: "https://support.microsoft.com/windows/change-the-power-mode-for-your-windows-pc-c2aff038-22c9-f46d-5ca0-78696fdf2de8",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let p = &s.power;
    if p.plan.is_empty() {
        return Finding::skipped(i, "Windows did not report a power plan.");
    }
    let mode = if p.on_ac { &p.mode_ac } else { &p.mode_dc };
    let name = if mode.is_empty() { "not available" } else { power::mode_name(mode) };
    let source = if p.on_ac { "plugged in" } else { "on battery" };
    let base =
        |sev, t: String| Finding::new(i, sev, t).ev("power source", source).ev("power plan", p.plan_name.clone()).ev("power mode", name);
    let mut changes = Vec::new();
    if p.plan == power::POWER_SAVER {
        changes.push(Change {
            label: "Power plan".into(),
            setting: Setting::PowerPlan,
            new: Value::Text(power::BALANCED.into()),
            new_text: "Balanced".into(),
            old_text: p.plan_name.clone(),
        });
    }
    // Windows only follows the mode under Balanced. Under a plan it does not know, an old value may
    // still be there. (Leaving Power saver would bring it back, so it counts there too.)
    if mode == power::MODE_EFFICIENCY && [power::BALANCED, power::POWER_SAVER].contains(&p.plan.as_str()) {
        changes.push(Change {
            label: format!("Power mode ({source})"),
            setting: Setting::ModeOn { ac: p.on_ac },
            new: Value::Text(power::MODE_BALANCED.into()),
            new_text: "Balanced".into(),
            old_text: name.into(),
        });
    }
    if p.on_ac && !changes.is_empty() {
        return vec![
            base(Severity::Warn, "Power saving is on while plugged in".into())
                .impact("speeds up less readily")
                .what("Windows is saving power although the PC is plugged in, so the processor speeds up less readily.")
                .one_click(changes, "Slightly more power use and fan noise while the PC is busy."),
        ];
    }
    if !p.on_ac && mode == power::MODE_PERFORMANCE {
        return vec![
            base(Severity::Info, "Best performance is on while on battery".into())
                .impact("shorter battery life")
                .what("On battery, Balanced usually feels the same and lasts longer. You can change it in Settings, Power.")
                .guided(
                    &["Open Settings, System, Power & battery.", "Set the power mode on battery to Balanced."],
                    "",
                    Some("ms-settings:powersleep"),
                ),
        ];
    }
    // The other power source has its own mode, which nobody notices until the charger is plugged in.
    if !p.on_ac && p.plan == power::BALANCED && p.mode_ac == power::MODE_EFFICIENCY {
        let change = Change {
            label: "Power mode (plugged in)".into(),
            setting: Setting::ModeOn { ac: true },
            new: Value::Text(power::MODE_BALANCED.into()),
            new_text: "Balanced".into(),
            old_text: power::mode_name(&p.mode_ac).into(),
        };
        return vec![
            base(Severity::Info, "Power saving is also on when plugged in".into())
                .impact("speeds up less readily")
                .what("On battery that is a good choice. Plugged in, the PC would save power as well.")
                .toggle(change, "Slightly more power use and fan noise while the PC is plugged in and busy."),
        ];
    }
    vec![base(Severity::Fine, format!("Power mode is {name}, {source}"))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn saving_power_on_ac_is_worth_fixing() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("power_mode", &s)[0].severity, Severity::Fine);
        s.power.mode_ac = power::MODE_EFFICIENCY.into();
        let f = &sample::run("power_mode", &s)[0];
        assert!(matches!(&f.fix, Fix::OneClick { changes, .. } if changes.len() == 1));
        s.power.plan = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c".into();
        assert_eq!(sample::run("power_mode", &s)[0].severity, Severity::Fine, "High performance ignores the mode");
        s.power.plan = power::BALANCED.into();
        s.power.on_ac = false;
        s.power.mode_dc = power::MODE_EFFICIENCY.into();
        assert_eq!(sample::run("power_mode", &s)[0].severity, Severity::Info, "plugged in it saves as well");
        s.power.mode_ac = power::MODE_BALANCED.into();
        assert_eq!(sample::run("power_mode", &s)[0].severity, Severity::Fine, "fine on battery");
    }
}
