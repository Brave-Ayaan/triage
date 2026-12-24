//! Files that can go.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "cleanable",
        area: Area::Storage,
        name: "Files that can go",
        explain: "Temporary files, caches and leftovers the Cleaner found.",
        why: "They do not slow a PC down by themselves, but on a full drive the space matters.",
        fix: "Guided: opens the Cleaner, which shows everything first.",
        source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some((safe, all)) = s.cleanable else {
        return Finding::skipped(i, "Open the Cleaner (press 4) to measure this.");
    };
    let sev = if safe > 5 * GB { Severity::Info } else { Severity::Fine };
    vec![
        Finding::new(i, sev, format!("{} cleanable", size(all)))
            .impact(format!("{} of it is safe to remove", size(safe)))
            .ev("safe", size(safe))
            .ev("check first", size(all - safe))
            .guided(
                &["Press 4 to open the Cleaner.", "Look through the ticked items, then press c."],
                "Most files go to an undo area first. The preview marks what is permanent.",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn sizes() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("cleanable", &s)[0].severity, Severity::Fine);
        s.cleanable = Some((9 * GB, 41 * GB));
        assert_eq!(sample::run("cleanable", &s)[0].title, "41.0 GB cleanable");
    }
}
