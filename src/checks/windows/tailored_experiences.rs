//! Tailored experiences.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "tailored_experiences",
        area: Area::Windows,
        name: "Tailored experiences",
        explain: "Lets Microsoft use diagnostic data for personal tips and ads.",
        why: "It does not slow the PC down. It is a privacy choice.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://support.microsoft.com/windows/diagnostics-feedback-and-privacy-in-windows-28808a2b-a31b-dd73-dcd3-4559a5199319",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: None,
    quiet_when: false,
    note: "Nothing else changes.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled")]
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
            let f = &sample::run("tailored_experiences", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
