//! GPU scheduling.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "gpu_scheduling",
        area: Area::Gpu,
        name: "GPU scheduling",
        explain: "Hardware-accelerated GPU scheduling, a Windows option that lets the card manage its own memory.",
        why: "It can lower delay a little and is required for frame generation. Some older drivers are more stable without it.",
        fix: "One click, optional. Needs admin and a restart. Undo restores the old value.",
        source: "https://devblogs.microsoft.com/directx/hardware-accelerated-gpu-scheduling/",
    },
    run,
)
.reads(|| vec![setting()]);
inventory::submit!(CheckEntry(&CHECK));

fn setting() -> Setting {
    Setting::machine(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode")
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    // 2 is on, 1 is off. Without a value the driver does not offer it.
    let on = match s.get(&setting()).and_then(Value::num) {
        Some(2) => true,
        Some(1) => false,
        _ => return Finding::skipped(i, "Your graphics driver does not offer this option."),
    };
    let word = |b| if b { "on" } else { "off" };
    let change = Change {
        label: "GPU scheduling".into(),
        setting: setting(),
        new: Value::Dword(if on { 1 } else { 2 }),
        new_text: word(!on).into(),
        old_text: word(on).into(),
    };
    let sev = if on { Severity::Fine } else { Severity::Info };
    vec![
        Finding::new(i, sev, format!("GPU scheduling is {}", word(on)))
            .impact(if on { "" } else { "small effect, optional" })
            .ev("now", word(on))
            .toggle(change, "Takes effect after a restart."),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn states() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("gpu_scheduling", &s)[0].severity, Severity::Skipped);
        s.settings.retain(|(k, _)| *k != setting());
        s.settings.push((setting(), Value::Dword(1)));
        let f = &sample::run("gpu_scheduling", &s)[0];
        assert!(matches!(&f.fix, Fix::OneClick { changes, optional: true, .. } if changes[0].new == Value::Dword(2)));
        assert!(setting().needs_admin());
    }
}
