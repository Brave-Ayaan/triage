//! Free space.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "free_space",
        area: Area::Storage,
        name: "Free space",
        explain: "How full each drive is.",
        why: "SSDs need free space to write quickly, and Windows needs some for updates and the page file.",
        fix: "Guided: clean up, move large files, uninstall what you no longer use.",
        source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

/// How bad it is that a drive is this full. A small share can still be plenty on a big drive, and a
/// full data drive is only full, while a full Windows drive breaks things.
pub fn level(v: &Volume) -> Option<Severity> {
    match 1.0 - v.free as f32 / v.total.max(1) as f32 {
        u if u > 0.95 && !v.system && v.free < 50 * GB => Some(Severity::Info),
        u if u > 0.95 && v.system && v.free < 50 * GB => Some(Severity::Problem),
        u if u > 0.85 && v.system && v.free < 150 * GB => Some(Severity::Warn),
        _ => None,
    }
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut out = Vec::new();
    // Recovery partitions and the like are made to be full.
    for v in s.volumes.iter().filter(|v| v.total > 4 * GB || v.system) {
        let used = 1.0 - v.free as f32 / v.total as f32;
        let title = format!("{}: has {} free", v.letter, size(v.free));
        let f = |sev| Finding::new(i, sev, title.clone()).ev("free", size(v.free)).ev("size", size(v.total));
        let Some(sev) = level(v) else {
            out.push(f(Severity::Fine));
            continue;
        };
        let ssd = s.disks.iter().any(|d| Some(d.index) == v.disk && d.ssd == Some(true));
        let impact = match (v.system, ssd) {
            (true, true) => "slower writes, failing updates",
            (true, false) => "failing updates",
            (false, true) => "slower writes, no room for new files",
            (false, false) => "no room for new files",
        };
        out.push(
            f(sev)
                .impact(impact)
                .what(format!("Drive {}: is {:.0}% full.", v.letter, used * 100.0))
                .meter("used", used, format!("{:.0}%", used * 100.0))
                .guided(
                    &[
                        "Press 4 for the Cleaner and look through what can go.",
                        "Move videos and other large files to another drive.",
                        "Uninstall games you no longer play.",
                    ],
                    "",
                    None,
                ),
        );
    }
    if out.is_empty() { Finding::skipped(i, "No local drive was found.") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn levels() {
        let mut s = sample::healthy();
        for (free, sev) in [(312, Severity::Fine), (120, Severity::Warn), (20, Severity::Problem)] {
            s.volumes[0].free = free * GB;
            assert_eq!(sample::run("free_space", &s)[0].severity, sev);
        }
        s.volumes.push(Volume { letter: 'E', total: 1000 * GB, free: 10 * GB, ..Default::default() });
        let f = &sample::run("free_space", &s)[1];
        assert!(f.severity == Severity::Info && !f.impact.contains("updates"), "a full backup drive");
        (s.volumes[0].total, s.volumes[0].free) = (4000 * GB, 400 * GB);
        assert_eq!(sample::run("free_space", &s)[0].severity, Severity::Fine);
    }
}
