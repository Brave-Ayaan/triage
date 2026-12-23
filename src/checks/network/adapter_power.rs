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
    let Some(a) = s.adapters.iter().find(|a| a.up && a.power_saving.is_some()) else {
        return Finding::skipped(i, "No connected adapter has this setting.");
    };
    let on = a.power_saving == Some(true);
    if !on {
        return Finding::fine(i, format!("{} is never switched off", a.name));
    }
    let change = Change {
        label: format!("Power saving of {}", a.name),
        setting: Setting::machine(&a.driver_key, "PnPCapabilities"),
        // 24 is the documented value for "do not let Windows turn this device off".
        new: Value::Dword(24),
        new_text: "off".into(),
        old_text: "on".into(),
    };
    vec![
        Finding::new(i, Severity::Info, format!("Windows may switch {} off to save power", a.name))
            .impact("only worth changing if the connection drops")
            .ev("adapter", a.desc.clone())
            .toggle(change, "Takes effect after a restart. Uses slightly more battery."),
    ]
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
        assert!(crate::core::elevate::allowed(&changes[0].setting, &changes[0].new));
    }
}
