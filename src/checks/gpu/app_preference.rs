//! Graphics card per app.

use crate::core::prelude::*;
use crate::win::gpu::{PREFS, parse_pref, with_high_performance};

static CHECK: Simple = Simple::new(
    Info {
        id: "app_preference",
        area: Area::Gpu,
        name: "Graphics card per app",
        explain: "Which graphics chip demanding programs use, on PCs that have two.",
        why: "A game usually runs several times slower on the small built-in graphics than on the dedicated card.",
        fix: "One click: tells Windows to use the high-performance card for the program. Undo restores the old choice.",
        source: "https://support.microsoft.com/windows/system-display-settings-in-windows-37f0e05e-98a9-474c-317a-e85422daa8bb",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, cfg: &Config) -> Vec<Finding> {
    let Some(card) = s.dedicated_gpu().filter(|_| s.hybrid()) else {
        return Finding::skipped(i, "This PC has only one graphics chip.");
    };
    let small: Vec<u64> = s.gpus.iter().filter(|g| !g.dedicated).map(|g| g.luid).collect();
    let game = |p: &str| game_folder(p) || cfg.games.list.iter().any(|g| same_exe(p, g));
    let choice = |p: &str| s.gpu_choices.iter().find(|(x, _)| x.eq_ignore_ascii_case(p)).map_or("", |x| &x.1);
    let mut wrong: Vec<(String, String)> = Vec::new();
    // Other programs that draw a lot. The small chip may be just right for them.
    let mut maybe: Vec<(String, String)> = Vec::new();
    // Set to the fast card, but seen on the small one.
    let mut ignored = None;
    let mut on_card = false;
    for a in s.watch.iter().flat_map(|w| &w.apps) {
        let demanding = game(&a.path) && a.gpu >= 1.0 || a.gpu_3d >= 25.0;
        if a.path.is_empty() || !a.windowed || !demanding {
            continue;
        }
        if !small.contains(&a.gpu_luid) {
            on_card = true;
            continue;
        }
        // Whoever chose "power saving" for a program meant it.
        match parse_pref(choice(&a.path)) {
            0 => {}
            2 => {
                ignored = ignored.or(Some(a));
                continue;
            }
            _ => continue,
        }
        if game(&a.path) {
            wrong.push((a.name.clone(), a.path.clone()));
        } else {
            maybe.push((a.name.clone(), a.path.clone()));
        }
    }
    let saving = s.gpu_choices.iter().find(|(p, v)| parse_pref(v) == 1 && game(p));
    let name = short_name(&card.name);
    let change = |list: &[(String, String)]| -> Vec<Change> {
        list.iter()
            .map(|(n, p)| Change {
                label: format!("Graphics card for {n}"),
                setting: Setting::user(PREFS, p),
                new: Value::Text(with_high_performance(choice(p))),
                new_text: "high performance".into(),
                old_text: "Windows decides".into(),
            })
            .collect()
    };
    if let Some((first, _)) = wrong.first() {
        let mut f = Finding::new(i, Severity::Problem, format!("{first} runs on the integrated graphics"))
            .impact("often several times slower in games (estimate)")
            .what(format!("Your PC has a {name}, but this program does not use it."))
            .one_click(change(&wrong), "Takes effect the next time the program starts. Uses more battery while it runs.");
        for (n, p) in wrong.iter().take(5) {
            f = f.ev(n.clone(), p.clone());
        }
        return vec![f];
    }
    if let Some((first, path)) = maybe.first() {
        let mut f = Finding::new(i, Severity::Info, format!("{first} draws on the integrated graphics"))
            .impact("only worth changing if it feels slow")
            .what(format!("It used {} a lot during the watch. The {name} is faster, but uses more battery.", "the small graphics chip"))
            .ev(first.clone(), path.clone())
            .one_click(change(&maybe[..1]), "Takes effect the next time the program starts. Uses more battery while it runs.");
        if let Fix::OneClick { optional, .. } = &mut f.fix {
            *optional = true;
        }
        return vec![f];
    }
    if let Some(a) = ignored {
        return vec![
            Finding::new(i, Severity::Info, format!("{} still draws on the integrated graphics", a.name))
                .impact("slower than it could be")
                .what(format!("It is set to use the {name}, but did not do so during the watch."))
                .ev("program", a.path.clone())
                .guided(
                    &[
                        "Close the program completely and start it again: the choice only counts from the next start.",
                        "Look for a graphics card choice in the program's own settings.",
                    ],
                    "",
                    None,
                ),
        ];
    }
    if let Some((p, _)) = saving {
        return vec![
            Finding::new(i, Severity::Info, format!("{} is set to the power-saving graphics", file_name(p)))
                .impact("slower, if that was not on purpose")
                .what(format!("Somebody chose the small graphics chip for this game. The {name} is much faster."))
                .ev("program", p.clone())
                .guided(
                    &["Open Settings, System, Display, Graphics.", "Select the game and choose High performance."],
                    "",
                    Some("ms-settings:display-advancedgraphics"),
                ),
        ];
    }
    let set: Vec<String> = s.gpu_choices.iter().map(|x| file_name(&x.0).to_lowercase()).collect();
    let unknown: Vec<_> = cfg.games.list.iter().filter(|g| !set.iter().any(|x| same_exe(x, g))).cloned().collect();
    if !unknown.is_empty() && s.watch.is_some() {
        return vec![
            Finding::new(i, Severity::Info, format!("{} without a graphics choice", count(unknown.len() as u64, "listed game")))
                .impact("Windows decides, and usually gets it right")
                .what("Start the game and run a full scan, so Triage can see which card it uses.")
                .ev("games", unknown.join(", "))
                .guided(
                    &["Open Settings, System, Display, Graphics.", "Add the game and choose High performance."],
                    "",
                    Some("ms-settings:display-advancedgraphics"),
                ),
        ];
    }
    if s.watch.is_none() {
        return Finding::skipped(i, "Triage has to see a demanding program run. Start one, then press s for a full scan.");
    }
    Finding::fine(i, if on_card { format!("Demanding apps use the {name}") } else { "No demanding app was running".into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn finds_games_on_the_small_chip() {
        assert_eq!(sample::run("app_preference", &sample::healthy())[0].severity, Severity::Fine);
        let s = sample::troubled();
        let f = &sample::run("app_preference", &s)[0];
        let Fix::OneClick { changes, .. } = &f.fix else { panic!() };
        assert_eq!(changes.len(), 1);
        assert!(matches!(&changes[0].setting, Setting::Reg { name, .. } if name.ends_with(r"\Game\Game.exe")));
    }

    #[test]
    fn a_video_is_not_a_game() {
        let mut s = sample::troubled();
        s.gpu_choices.clear();
        let a = s.watch.as_mut().unwrap().apps.iter_mut().find(|a| a.name == "Game").unwrap();
        a.path = r"C:\Apps\Browser\browser.exe".into();
        a.gpu_3d = 5.0;
        assert_eq!(sample::run("app_preference", &s)[0].severity, Severity::Fine);
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| a.gpu_3d = 50.0);
        let f = &sample::run("app_preference", &s)[0];
        assert!(f.severity == Severity::Info && matches!(f.fix, Fix::OneClick { optional: true, .. }));
        // An explicit choice is respected.
        s.gpu_choices = vec![(r"C:\Apps\Browser\browser.exe".into(), "GpuPreference=1;".into())];
        assert_eq!(sample::run("app_preference", &s)[0].severity, Severity::Fine);
    }

    #[test]
    fn a_running_game_is_not_blamed_without_evidence() {
        let mut s = sample::troubled();
        s.gpu_choices.clear();
        let mut cfg = Config::default();
        cfg.games.list = vec!["game".into()];
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Problem);
        let card = s.dedicated_gpu().unwrap().luid;
        let path = s.watch.as_ref().unwrap().apps.iter().find(|a| a.name == "Game").unwrap().path.clone();
        s.gpu_choices = vec![(path, "SwapEffectUpgradeEnable=1;GpuPreference=2;".into())];
        assert!(CHECK.run(&s, &cfg)[0].title.contains("still draws"));
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| a.gpu_luid = card);
        assert_ne!(CHECK.run(&s, &cfg)[0].severity, Severity::Problem);
    }

    #[test]
    fn listed_games_set_to_power_saving() {
        let mut cfg = Config::default();
        cfg.games.list = vec!["demo".into()];
        let mut s = sample::troubled();
        s.watch = None;
        let f = &CHECK.run(&s, &cfg)[0];
        assert_eq!((f.severity, f.title.starts_with("demo")), (Severity::Info, true));
        s.gpu_choices[0].1 = "GpuPreference=2;".into();
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Skipped, "nothing was watched, so nothing is claimed");
        s.gpus.remove(1);
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Skipped);
    }
}
