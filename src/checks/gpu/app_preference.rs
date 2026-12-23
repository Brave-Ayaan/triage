//! Graphics card per app.

use crate::core::prelude::*;
use crate::win::gpu::PREFS;

static CHECK: Simple = Simple::new(
    Info {
        id: "app_preference",
        area: Area::Gpu,
        name: "Graphics card per app",
        explain: "Which graphics chip demanding programs use, on PCs that have two.",
        why: "A game on the small built-in graphics runs many times slower than on the dedicated card.",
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
    let game = |p: &str| cfg.games.list.iter().any(|g| same_exe(p, g));
    let pref = |p: &str| s.gpu_prefs.iter().find(|(x, _)| x.eq_ignore_ascii_case(p)).map_or(0, |x| x.1);
    let mut wrong: Vec<(String, String)> = Vec::new();
    for a in s.watch.iter().flat_map(|w| &w.apps) {
        // Listed games count sooner, but only when they were seen on the integrated chip.
        let busy = a.windowed && a.gpu >= if game(&a.path) { 1.0 } else { 15.0 };
        if !a.path.is_empty() && pref(&a.path) != 2 && busy && small.contains(&a.gpu_luid) {
            wrong.push((a.name.clone(), a.path.clone()));
        }
    }
    // Games that were set to the power-saving chip on purpose or by mistake.
    for (p, v) in &s.gpu_prefs {
        if *v == 1 && game(p) && !wrong.iter().any(|(_, x)| x.eq_ignore_ascii_case(p)) {
            wrong.push((file_name(p).into(), p.clone()));
        }
    }
    let name = short_name(&card.name);
    if let Some((first, _)) = wrong.first() {
        let changes = wrong
            .iter()
            .map(|(n, p)| Change {
                label: format!("Graphics card for {n}"),
                setting: Setting::user(PREFS, p),
                new: Value::Text("GpuPreference=2;".into()),
                new_text: "high performance".into(),
                old_text: if pref(p) == 1 { "power saving" } else { "Windows decides" }.into(),
            })
            .collect();
        let mut f = Finding::new(i, Severity::Problem, format!("{first} runs on the integrated graphics"))
            .impact("often 3-10x slower in games (estimate)")
            .what(format!("Your PC has a {name}, but this program does not use it."))
            .one_click(changes, "Takes effect the next time the program starts. Uses more battery while it runs.");
        for (n, p) in wrong.iter().take(5) {
            f = f.ev(n.clone(), p.clone());
        }
        return vec![f];
    }
    let set: Vec<String> = s.gpu_prefs.iter().map(|x| file_name(&x.0).to_lowercase()).collect();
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
    Finding::fine(i, format!("Demanding apps use the {name}"))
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
        assert_eq!(changes[0].setting, Setting::user(PREFS, r"C:\Apps\Game\Game.exe"));
    }

    #[test]
    fn a_running_game_is_not_blamed_without_evidence() {
        let mut s = sample::troubled();
        s.gpu_prefs.clear();
        let mut cfg = Config::default();
        cfg.games.list = vec!["game".into()];
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Problem);
        let card = s.dedicated_gpu().unwrap().luid;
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
        assert_eq!((f.severity, f.title.starts_with("demo")), (Severity::Problem, true));
        s.gpu_prefs[0].1 = 2;
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Fine);
        s.gpus.remove(1);
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Skipped);
    }
}
