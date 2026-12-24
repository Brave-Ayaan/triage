//! Background CPU hogs.

use crate::core::paths::env_dir;
use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "background_hogs",
        area: Area::Cpu,
        name: "Background CPU hogs",
        explain: "Programs that kept the processor busy during the watch while you were not using them.",
        why: "Work you did not ask for takes processor time from what you are doing, and costs battery and fan noise.",
        fix: "Guided: wait for it to finish, restart it, or stop it from starting with Windows.",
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
        .filter(|a| !(a.windowed && a.focused) && !crate::core::sampler::part_of_windows(&a.name) && a.cpu >= limit && a.name != "triage")
        .collect();
    let Some(top) = hogs.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)) else {
        return Finding::fine(i, "No background CPU hogs");
    };
    // A program with a window may be doing what it was asked to do.
    let sev = match top.cpu {
        _ if top.windowed => Severity::Info,
        c if c >= 15.0 => Severity::Problem,
        _ => Severity::Warn,
    };
    let windows = env_dir("SystemRoot").to_string_lossy().to_lowercase();
    let part = !windows.is_empty() && top.path.to_lowercase().starts_with(&windows);
    let mut f = Finding::new(i, sev, format!("{} keeps the CPU busy in the background", top.name))
        .impact(format!("{}% of the processor (measured)", dec(hogs.iter().map(|a| a.cpu).sum::<f32>() as f64, 1)))
        .what(match (part, top.windowed) {
            (true, _) => format!("{} belongs to Windows and worked in the background during the watch.", top.name),
            (_, true) => format!("{} has a window open, but nobody used it during the watch.", top.name),
            _ => format!("{} used the processor during the watch, without a window open.", top.name),
        })
        .meter("cpu", top.cpu / 100.0, format!("{}% average", dec(top.cpu as f64, 1)))
        .guided(
            if part {
                &[
                    "Give it an hour: Windows installs updates and sorts files when the PC is idle.",
                    "Still busy after that? Restart the PC and scan again.",
                    "If it comes back every day, look for an update in Settings, Windows Update.",
                ]
            } else {
                &[
                    "Give it ten minutes: updates and indexing finish on their own.",
                    "Still busy? Restart it, or select it on the Dashboard and press k to end it.",
                    "If it comes back at every start, turn it off on the Startup tab.",
                ]
            },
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
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| (a.windowed, a.focused) = (true, true));
        assert_eq!(sample::run("background_hogs", &s)[0].severity, Severity::Fine);
        // A minimised program that burns a core is worth a mention.
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| a.focused = false);
        assert_eq!(sample::run("background_hogs", &s)[0].severity, Severity::Info);
    }
}
