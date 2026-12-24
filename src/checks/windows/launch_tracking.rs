//! App launch tracking.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "launch_tracking",
        area: Area::Windows,
        name: "App launch tracking",
        explain: "Windows remembers which apps you open, to improve Start and search.",
        why: "It does not slow the PC down. It is a privacy choice.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: None,
    quiet_when: false,
    note: "The \"most used\" list in Start stops updating, and Triage can no longer tell which apps you do not use.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "Start_TrackProgs")]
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
            let f = &sample::run("launch_tracking", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
