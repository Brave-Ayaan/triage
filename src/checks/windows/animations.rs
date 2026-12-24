//! Window animations.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "animations",
        area: Area::Windows,
        name: "Animation effects",
        explain: "Fades and slides inside windows, menus and the Settings app.",
        why: "They cost almost no speed on a normal PC, but without them things appear at once.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://support.microsoft.com/windows/make-windows-easier-to-see-c97c2b0d-cadb-93f0-5fd1-59ccfe19345d",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: None,
    quiet_when: true,
    note: "A matter of taste. Turning them off helps most on old PCs and remote desktops.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::Animations]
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
            let f = &sample::run("animations", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
