//! Network adapter power saving.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "adapter_power",
        area: Area::Network,
        name: "Network adapter power saving",
        explain: "Whether Windows may switch the network adapter off to save power.",
        why: "It is the default and usually fine. On some PCs it causes short drop-outs or extra delay.",
        fix: "One click, optional: keeps the adapter on. Needs admin and a restart. Undo restores the old value.",
        source: "https://learn.microsoft.com/troubleshoot/windows-client/networking/power-management-on-network-adapter",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let all: Vec<_> = s.adapters.iter().filter(|a| a.up && a.power_saving.is_some()).collect();
    if all.is_empty() {
        return Finding::skipped(i, "No connected adapter has this setting.");
    }
    all.into_iter()
        .map(|a| {
            if a.power_saving != Some(true) {
                return Finding::new(i, Severity::Fine, format!("{} is never switched off", a.name));
            }
            let change = Change {
                label: format!("Power saving of {}", a.name),
                setting: Setting::machine(&a.driver_key, "PnPCapabilities"),
                // These two bits forbid switching off and waking the PC. The driver's other bits stay.
                new: Value::Dword(a.power_caps | 0x18),
                new_text: "off".into(),
                old_text: "on".into(),
            };
            Finding::new(i, Severity::Info, format!("Windows may switch {} off to save power", a.name))
                .impact("only worth changing if the connection drops")
                .what("Nothing forbids it. Whether it happens depends on the adapter's driver.")
                .ev("adapter", a.desc.clone())
                .toggle(change, "Takes effect after a restart. Uses slightly more battery, and this adapter can no longer wake the PC.")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn optional_switch() {
        assert_eq!(sample::run("adapter_power", &sample::healthy())[0].severity, Severity::Fine);
        let f = &sample::run("adapter_power", &sample::troubled())[0];
        let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!() };
        assert_eq!(changes[0].new, Value::Dword(24));
        assert!(crate::core::elevate::allowed(&changes[0].setting, &changes[0].new));
    }
}
