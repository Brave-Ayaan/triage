//! Efficiency mode.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "efficiency_mode",
        area: Area::Cpu,
        name: "Efficiency mode",
        explain: "Programs Windows runs in efficiency mode (slower, on the small cores).",
        why: "It saves power for background work, but makes a program you care about slow.",
        fix: "Guided: untick Efficiency mode for the program in Task Manager.",
        source: "https://learn.microsoft.com/windows/win32/procthread/quality-of-service",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, cfg: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let eco: Vec<_> = w.apps.iter().filter(|a| a.eco).collect();
    let is_game = |a: &&&AppWatch| cfg.games.list.iter().any(|g| same_exe(&a.path, g));
    if let Some(g) = eco.iter().find(is_game) {
        return vec![
            Finding::new(i, Severity::Warn, format!("{} runs in efficiency mode", g.name))
                .impact("noticeably slower (estimate)")
                .what("A program on your games list is slowed down to save power.")
                .ev("program", g.path.clone())
                .guided(&["Open Task Manager and find the program under Details.", "Right-click it and untick Efficiency mode."], "", None),
        ];
    }
    if eco.is_empty() {
        return Finding::fine(i, "No app is slowed down to save power");
    }
    let mut f = Finding::new(i, Severity::Fine, format!("{} in efficiency mode", count(eco.len() as u64, "app")));
    for a in eco.iter().take(6) {
        f = f.ev(a.name.clone(), "efficiency mode");
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_listed_games_matter() {
        let mut s = sample::healthy();
        s.watch.as_mut().unwrap().apps[0].eco = true;
        assert_eq!(sample::run("efficiency_mode", &s)[0].severity, Severity::Fine);
        let mut cfg = Config::default();
        cfg.games.list = vec!["BROWSER".into()];
        assert_eq!(CHECK.run(&s, &cfg)[0].severity, Severity::Warn);
    }
}
