//! Fast and slow cores.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "core_types",
        area: Area::Cpu,
        name: "Fast and slow cores",
        explain: "On processors with fast (P) and slow (E) cores: where the programs you use ran. Windows only tells which core it \
                  prefers for each thread, so this is an estimate.",
        why: "A heavy program on the slow cores takes longer, although the fast ones are free.",
        fix: "One click: tells Windows not to slow this program down to save power. Windows mostly does that on battery, so when \
              plugged in it may change nothing. Undo gives the choice back to Windows.",
        source: "https://learn.microsoft.com/windows/win32/procthread/quality-of-service",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// Share of its work a program did on slow cores, or `None` when it did too little to tell.
fn slow_share(a: &AppWatch, fast: &[bool]) -> Option<f32> {
    let all: f32 = a.cores.iter().sum();
    let slow: f32 = a.cores.iter().zip(fast).filter(|(_, f)| !**f).map(|(c, _)| c).sum();
    // A third of one core over the whole watch.
    (all >= 33.0).then(|| slow / all)
}

fn run(i: &Info, s: &Snapshot, cfg: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let fast = &s.cpu.fast;
    if !fast.contains(&true) || !fast.contains(&false) {
        return Finding::skipped(i, "Your CPU has one core type, so there is nothing to choose.");
    }
    let listed = |a: &AppWatch| cfg.games.list.iter().any(|g| same_exe(&a.path, g)) || game_folder(&a.path);
    let mut mine: Vec<_> = w
        .apps
        .iter()
        // Programs in efficiency mode have their own check.
        .filter(|a| (a.focused || listed(a)) && !a.eco)
        .filter_map(|a| Some((a, slow_share(a, fast)?)))
        .collect();
    mine.sort_by(|a, b| b.1.total_cmp(&a.1));
    let Some((a, share)) = mine.first().filter(|m| m.1 >= 0.7) else {
        let mut f = Finding::new(i, Severity::Fine, "Heavy programs run on the fast cores");
        if mine.is_empty() {
            f.title = "No program you used was heavy enough to tell".into();
        }
        for (a, x) in mine.iter().take(4) {
            f = f.ev(a.name.clone(), format!("{:.0}% of its work on slow cores (estimate)", x * 100.0));
        }
        return vec![f];
    };
    let f = Finding::new(i, Severity::Info, format!("{} may work mostly on the slow cores (estimate)", a.name))
        .impact("may take longer than needed (estimate)")
        .what("You used this program during the watch, but Windows preferred slow cores for most of its work.")
        .ev("work on slow cores", format!("{:.0}% (estimate)", share * 100.0))
        .ev("program", a.path.clone())
        .meter("slow", *share, format!("{:.0}% on slow cores", share * 100.0));
    vec![super::efficiency_mode::full_speed(f, s, a, true)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn a_heavy_program_belongs_on_fast_cores() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("core_types", &s)[0].severity, Severity::Fine);
        // Threads 12 and up are slow cores on the sample PC.
        s.watch.as_mut().unwrap().apps[0].cores = (0..22).map(|i| if i >= 14 { 60.0 } else { 0.0 }).collect();
        let f = &sample::run("core_types", &s)[0];
        assert!(f.severity == Severity::Info && matches!(f.fix, Fix::OneClick { .. }));
        s.watch.as_mut().unwrap().apps[0].focused = false;
        assert_eq!(sample::run("core_types", &s)[0].severity, Severity::Fine, "background work belongs there");
        s.cpu.fast = vec![true; 22];
        assert!(sample::run("core_types", &s)[0].what.contains("one core type"));
    }
}
