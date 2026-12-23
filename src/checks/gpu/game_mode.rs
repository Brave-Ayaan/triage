//! Game Mode.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "game_mode",
        area: Area::Gpu,
        name: "Game Mode",
        explain: "Windows gives the game in front priority and holds back updates while you play.",
        why: "With it off, background work can cause stutter during games.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://support.microsoft.com/windows/use-game-mode-while-gaming-on-your-windows-device-95b7b0f7-f7f9-0c70-8dbe-3dc64cb41aa7",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    quiet_when: true,
    note: "Microsoft recommends leaving it on. A few older games run better without it.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Software\Microsoft\GameBar", "AutoGameModeEnabled")]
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
            let f = &sample::run("game_mode", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
