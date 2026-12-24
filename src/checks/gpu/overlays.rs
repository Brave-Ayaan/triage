//! Programs that draw over games.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "overlays",
        area: Area::Gpu,
        name: "Game overlays",
        explain: "Running programs that can draw over games: chat, launchers, recorders and tuning tools. Triage sees that a \
                  program runs, not whether its overlay is switched on, and it can only measure the program itself, not what \
                  the overlay costs inside a game.",
        why: "Every overlay hooks into the game's picture. Several at once can cost frames, cause stutter or crash games.",
        fix: "One click: turns off Windows' own game captures (Game DVR). Undo puts it back. Others are guided.",
        source: "https://support.microsoft.com/windows/record-game-clips-on-your-windows-device-2f477001-54d4-1276-9144-b0416a307f3c",
    },
    run,
)
.reads(|| vec![captures()]);
inventory::submit!(CheckEntry(&CHECK));

/// (name, its programs, where its overlay is switched off)
const KNOWN: [(&str, &[&str], &str); 9] = [
    ("Xbox Game Bar", &["gamebar.exe", "gamebarftserver.exe"], "Game Bar: Settings, Gaming, Game Bar. Captures can be turned off here."),
    ("Discord", &["discord.exe"], "Discord: User Settings, Game Overlay, and turn it off."),
    ("Steam", &["steam.exe", "gameoverlayui.exe", "gameoverlayui64.exe"], "Steam: Settings, In Game, and turn off the Steam Overlay."),
    (
        "NVIDIA overlay",
        &["nvidia overlay.exe", "nvidia share.exe", "nvsphelper64.exe"],
        "NVIDIA app: Settings, Features, NVIDIA Overlay off.",
    ),
    ("AMD Adrenalin", &["radeonsoftware.exe", "amdrsserv.exe"], "AMD Adrenalin: Settings, Preferences, In-Game Overlay off."),
    (
        "RivaTuner or MSI Afterburner",
        &["rtss.exe", "msiafterburner.exe"],
        "RivaTuner: turn off \"Show On-Screen Display\", or close it with Afterburner.",
    ),
    ("Overwolf", &["overwolf.exe"], "Overwolf: turn off the overlay for each game under Settings, Overlay & Hotkeys, or close it."),
    ("Medal", &["medal.exe", "medalencoder.exe"], "Medal: turn off the overlay and recording in its settings."),
    ("Ubisoft Connect", &["upc.exe", "ubisoftconnect.exe"], "Ubisoft Connect: Settings, and turn off the in-game overlay."),
];

fn captures() -> Setting {
    Setting::user(r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled")
}

/// Which known overlays are among these running programs.
pub fn running(programs: &[String]) -> Vec<String> {
    let has = |list: &[&str]| programs.iter().any(|p| list.contains(&p.to_lowercase().as_str()));
    KNOWN.iter().filter(|k| has(k.1)).map(|k| k.0.to_string()).collect()
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let on: Vec<_> = KNOWN.iter().filter(|k| s.overlays.iter().any(|o| o == k.0)).collect();
    let title = match on.len() {
        0 => "No known overlay is running".to_string(),
        1 => format!("One program can draw over games: {}", on[0].0),
        n => format!("{n} programs can draw over games"),
    };
    let mut f = Finding::new(i, if on.len() >= 2 { Severity::Info } else { Severity::Fine }, title);
    for (name, programs, _) in &on {
        let cost = s.watch.as_ref().map(|w| {
            let mine = || w.apps.iter().filter(|a| programs.iter().any(|p| same_exe(&a.path, p)));
            let sum = |f: fn(&AppWatch) -> f32| dec(mine().map(f).sum::<f32>() as f64, 1);
            format!("runs, {}% CPU, {}% GPU", sum(|a| a.cpu), sum(|a| a.gpu))
        });
        f = f.ev(*name, cost.unwrap_or("runs".into()));
    }
    let Some(record) = s.num(&captures(), 1) else { return vec![f] };
    f = f.ev("game captures by Windows", if record == 0 { "off" } else { "on" });
    if on.is_empty() {
        return vec![f];
    }
    // One finding can only carry one fix, so the setting Windows documents gets its own.
    if on.iter().any(|k| k.0 == "Xbox Game Bar") && record != 0 {
        let change = Change {
            label: "Game captures (Game DVR)".into(),
            setting: captures(),
            new: Value::Dword(0),
            new_text: "off".into(),
            old_text: "on".into(),
        };
        let own = Finding::new(i, Severity::Info, "Windows can record games")
            .what("Game Bar runs and may capture games. Without captures it has much less to do.")
            .toggle(change, "Win + Alt + R and Win + Alt + G stop working. Screenshots with Win + Shift + S still do.");
        return vec![f.guided(&on.iter().map(|k| k.2).collect::<Vec<_>>(), NOTE, None), own];
    }
    vec![f.guided(&on.iter().map(|k| k.2).collect::<Vec<_>>(), NOTE, None)]
}

const NOTE: &str = "Keep the ones you use. Problems mostly come from several at the same time.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn finds_known_programs() {
        let names = ["Steam.exe", "notepad.exe", "GameBar.exe", "steamwebhelper.exe"].map(String::from);
        assert_eq!(running(&names), ["Xbox Game Bar", "Steam"]);
        let mut s = sample::healthy();
        assert_eq!(sample::run("overlays", &s)[0].severity, Severity::Fine);
        s.overlays = running(&names);
        let f = sample::run("overlays", &s);
        assert!(f[0].severity == Severity::Info && matches!(f[0].fix, Fix::Guided { .. }));
        assert!(matches!(&f[1].fix, Fix::OneClick { optional: true, .. }), "a matter of taste");
        s.settings.retain(|(k, _)| *k != captures());
        s.settings.push((captures(), Value::Dword(0)));
        assert_eq!(sample::run("overlays", &s).len(), 1, "nothing to switch off");
    }
}
