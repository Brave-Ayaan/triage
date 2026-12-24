//! Suggestions and tips.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "suggested_content",
        area: Area::Windows,
        name: "Suggestions and tips",
        explain: "Suggested apps in Start on Windows 10, and tips and offers in Windows and its settings.",
        why: "Fewer interruptions. It does not make the PC faster.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: None,
    quiet_when: false,
    note: "Covers Windows tips and suggestions in Settings. Windows 11 has its own switch for Start: Settings, Personalisation, Start.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    let path = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
    ["SubscribedContent-338388Enabled", "SubscribedContent-338389Enabled", "SubscribedContent-338393Enabled"]
        .map(|n| Setting::user(path, n))
        .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn switches_both_ways() {
        let mut s = sample::healthy();
        for (value, quiet) in [(0, true), (1, false)] {
            for set in settings() {
                s.settings.retain(|(k, _)| *k != set);
                s.settings.push((set, Value::Dword(value)));
            }
            let f = &sample::run("suggested_content", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
