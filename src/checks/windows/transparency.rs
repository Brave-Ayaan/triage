//! Transparency effects.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "transparency",
        area: Area::Windows,
        name: "Transparency effects",
        explain: "See-through taskbar, menus and window edges.",
        why: "The graphics chip has to blur what is behind them. You are most likely to notice it on weak built-in graphics or on battery.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://support.microsoft.com/windows/make-windows-easier-to-see-c97c2b0d-cadb-93f0-5fd1-59ccfe19345d",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: None,
    quiet_when: true,
    note: "A matter of taste.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency")]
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
            let f = &sample::run("transparency", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
