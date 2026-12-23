//! Background CPU hogs.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "background_hogs",
        area: Area::Cpu,
        name: "Background CPU hogs",
        explain: "Programs without a window that kept the processor busy during the watch.",
        why: "Work you did not ask for takes processor time from what you are doing, and costs battery and fan noise.",
        fix: "",
        source: "https://learn.microsoft.com/windows-server/administration/performance-tuning/",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let threads = s.cpu.threads.max(1) as f32;
    // Three quarters of one core, all the time, or 5% of the whole chip.
    let limit = (75.0 / threads).min(5.0);
    let hogs: Vec<_> = w
        .apps
        .iter()
        .filter(|a| !a.windowed && !crate::core::sampler::part_of_windows(&a.name) && a.cpu >= limit && a.name != "triage")
        .collect();
    let Some(top) = hogs.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)) else {
        return Finding::fine(i, "No background CPU hogs");
    };
    let sev = if top.cpu >= 15.0 { Severity::Problem } else { Severity::Warn };
    let mut f = Finding::new(i, sev, format!("{} keeps the CPU busy in the background", top.name))
        .impact(format!("{}% of the processor (measured)", dec(hogs.iter().map(|a| a.cpu).sum::<f32>() as f64, 1)))
        .what(format!("{} used the processor during the whole watch, without a window open.", top.name))
        .meter("cpu", top.cpu / 100.0, format!("{}% average", dec(top.cpu as f64, 1)))
        .guided(
            &[
                "Give it ten minutes: updates and indexing finish on their own.",
                "Still busy? Restart it, or select it on the Dashboard and press k to end it.",
                "If it comes back at every start, turn it off on the Startup tab.",
            ],
            "Antivirus scans and Windows updates are normal. Let them finish.",
            None,
        );
    for a in hogs.iter().take(5) {
        f = f.ev(a.name.clone(), format!("{}% average, {}% peak", dec(a.cpu as f64, 1), dec(a.cpu_peak as f64, 0)));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_windowless_apps_count() {
        assert_eq!(sample::run("background_hogs", &sample::healthy())[0].severity, Severity::Fine);
        let f = &sample::run("background_hogs", &sample::troubled())[0];
        assert_eq!(f.severity, Severity::Problem);
        assert!(f.title.contains("Updater"));
        let mut s = sample::troubled();
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| a.windowed = true);
        assert_eq!(sample::run("background_hogs", &s)[0].severity, Severity::Fine);
    }
}
