//! Background disk use.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "disk_hogs",
        area: Area::Storage,
        name: "Background disk use",
        explain: "Programs without a window that read or wrote a lot during the watch.",
        why: "Everything else has to wait for the drive, most of all on hard drives.",
        fix: "",
        source: "https://learn.microsoft.com/windows-server/administration/performance-tuning/",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let mut hogs: Vec<_> = w
        .apps
        .iter()
        .filter(|a| !a.windowed && !crate::core::sampler::part_of_windows(&a.name) && a.disk_bps > 5e6 && a.name != "triage")
        .collect();
    hogs.sort_by(|a, b| b.disk_bps.total_cmp(&a.disk_bps));
    let Some(top) = hogs.first() else { return Finding::fine(i, "No background disk hogs") };
    let rate = |b: f32| format!("{}/s", size(b as u64));
    let mut f = Finding::new(i, Severity::Warn, format!("{} keeps the drive busy", top.name))
        .impact(format!("{} on average (measured)", rate(top.disk_bps)))
        .guided(
            &[
                "Sync and indexing finish on their own. Give them an hour after big changes.",
                "Does it never stop? Restart the program or pause its sync.",
            ],
            "Do not stop Windows Update or your antivirus.",
            None,
        );
    for a in hogs.iter().take(5) {
        f = f.ev(a.name.clone(), rate(a.disk_bps));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn sync_client() {
        assert_eq!(sample::run("disk_hogs", &sample::healthy())[0].severity, Severity::Fine);
        assert!(sample::run("disk_hogs", &sample::troubled())[0].title.contains("Sync"));
    }
}
