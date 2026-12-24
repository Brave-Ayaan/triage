//! Windows on a hard drive.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "windows_on_hdd",
        area: Area::Storage,
        name: "Windows on a hard drive",
        explain: "Whether Windows itself is on an SSD.",
        why: "A hard drive has moving parts and is many times slower for the small reads Windows does all day.",
        fix: "Guided: moving Windows to an SSD.",
        source: "https://learn.microsoft.com/windows-server/storage/storage-spaces/understand-the-cache",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    match s.system_disk().and_then(|d| d.ssd.map(|x| (d, x))) {
        None => Finding::skipped(i, "Windows did not say what kind of drive it is on."),
        Some((_, true)) => Finding::fine(i, "Windows is on an SSD"),
        Some((d, false)) => vec![
            Finding::new(i, Severity::Problem, "Windows is on a hard drive")
                .impact("an SSD is usually the upgrade you notice most")
                .ev("drive", d.model.clone())
                .guided(
                    &[
                        "Buy an SSD that fits your PC (most take a 2.5-inch SATA one).",
                        "Copy Windows over with the SSD maker's free tool, or install it fresh.",
                        "Keep the hard drive for videos and backups.",
                    ],
                    "",
                    None,
                ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn hdd() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("windows_on_hdd", &s)[0].severity, Severity::Fine);
        s.disks[0].ssd = Some(false);
        assert_eq!(sample::run("windows_on_hdd", &s)[0].severity, Severity::Problem);
        s.disks[0].ssd = None;
        assert_eq!(sample::run("windows_on_hdd", &s)[0].severity, Severity::Skipped);
    }
}
