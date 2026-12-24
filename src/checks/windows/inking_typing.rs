//! Inking and typing personalization.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "inking_typing",
        area: Area::Windows,
        name: "Inking and typing personalization",
        explain: "Windows collects words you type and write to build a dictionary of your own.",
        why: "It does not slow the PC down. It is a privacy choice.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services",
    },
    settings,
    on: 0,
    off: 1,
    default_on: true,
    needs: None,
    quiet_when: false,
    note: "Suggestions while you type get less personal.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    let set = |name| Setting::user(r"Software\Microsoft\InputPersonalization", name);
    vec![set("RestrictImplicitTextCollection"), set("RestrictImplicitInkCollection")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn switches_both_ways() {
        let mut s = sample::healthy();
        for (value, quiet) in [(1, true), (0, false)] {
            for set in settings() {
                s.settings.retain(|(k, _)| *k != set);
                s.settings.push((set, Value::Dword(value)));
            }
            let f = &sample::run("inking_typing", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
