//! Background downloads.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "bandwidth_hogs",
        area: Area::Network,
        name: "Background downloads",
        explain: "Programs without a window that moved a lot of data over the network during the watch.",
        why: "They take bandwidth from calls, games and downloads.",
        fix: "Guided: pause its sync, or let it finish.",
        source: "https://learn.microsoft.com/windows/win32/api/iphlpapi/nf-iphlpapi-getextendedtcptable",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let total = w.avg(|x| x.net_bps);
    let mut hogs: Vec<_> =
        w.apps.iter().filter(|a| !a.windowed && !crate::core::sampler::part_of_windows(&a.name) && a.net_bps > 1e6).collect();
    hogs.sort_by(|a, b| b.net_bps.total_cmp(&a.net_bps));
    let rate = |b: f32| format!("{}/s", size(b as u64));
    let known: f32 = w.apps.iter().map(|a| a.net_bps).sum();
    if hogs.is_empty() && total > 1e6 && known < total / 2.0 {
        return vec![
            Finding::new(i, Severity::Info, format!("{} moved over the network, but Triage could not tell by which program", rate(total)))
                .impact("only administrators see exact numbers")
                .what("Windows did not show enough to name a program. Task Manager's Processes tab lists network use."),
        ];
    }
    let Some(top) = hogs.first() else {
        return Finding::fine(i, format!("Nothing downloads in the background ({} in total)", rate(total)));
    };
    let mut f = Finding::new(i, Severity::Warn, format!("{} uses the network in the background", top.name))
        .impact(format!("about {} (estimate)", rate(top.net_bps)))
        .what("Windows only shows exact numbers per program to administrators, so these are estimates.")
        .guided(&["Cloud sync: pause it, or let it finish.", "Updaters: let them finish, then check the Startup tab."], "", None);
    for a in hogs.iter().take(5) {
        f = f.ev(a.name.clone(), rate(a.net_bps));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn sync_client() {
        assert_eq!(sample::run("bandwidth_hogs", &sample::healthy())[0].severity, Severity::Fine);
        assert!(sample::run("bandwidth_hogs", &sample::troubled())[0].title.contains("Sync"));
        let mut s = sample::healthy();
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.net_bps = 9e6);
        assert!(sample::run("bandwidth_hogs", &s)[0].title.contains("could not tell"));
    }
}
