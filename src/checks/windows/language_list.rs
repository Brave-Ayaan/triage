//! Websites see your languages.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "language_list",
        area: Area::Windows,
        name: "Websites see your languages",
        explain: "Lets websites read your language list to show local content.",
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
    note: "Some sites may open in the wrong language.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut")]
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
            let f = &sample::run("language_list", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
