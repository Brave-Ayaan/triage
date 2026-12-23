//! Background game recording.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "game_dvr",
        area: Area::Gpu,
        name: "Background game recording",
        explain: "Whether Windows keeps recording your games in the background, so you can save the last minutes.",
        why: "Constant recording costs graphics power and writes to the drive all the time.",
        fix: "One click: turns background recording off. Undo turns it on again.",
        source: "https://support.microsoft.com/windows/record-game-clips-on-your-windows-device-2f477001-54d4-1276-9144-b0416a307f3c",
    },
    run,
)
.reads(|| vec![setting()]);
inventory::submit!(CheckEntry(&CHECK));

fn setting() -> Setting {
    Setting::user(r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "HistoricalCaptureEnabled")
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.num(&setting(), 0) != Some(1) {
        return Finding::fine(i, "Games are not recorded in the background");
    }
    vec![
        Finding::new(i, Severity::Warn, "Windows records your games in the background")
            .impact("~2-10% fewer frames per second (estimate)")
            .what("Windows records all the time while you play, in case you want to save a clip.")
            .ev("background recording", "on")
            .one_click(
                vec![Change {
                    label: "Background game recording".into(),
                    setting: setting(),
                    new: Value::Dword(0),
                    new_text: "off".into(),
                    old_text: "on".into(),
                }],
                "You can still start a recording yourself with Win + Alt + R.",
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_when_on() {
        assert_eq!(sample::run("game_dvr", &sample::healthy())[0].severity, Severity::Fine);
        assert_eq!(sample::run("game_dvr", &sample::troubled())[0].severity, Severity::Warn);
    }
}
