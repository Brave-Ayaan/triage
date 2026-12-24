//! TRIM.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "trim",
        area: Area::Storage,
        name: "TRIM",
        explain: "Whether Windows tells the SSD which blocks are free.",
        why: "Without TRIM an SSD gets slower the more you write.",
        fix: "Guided: the command that turns it back on.",
        source: "https://learn.microsoft.com/windows-server/administration/windows-commands/fsutil-behavior",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if !s.disks.iter().any(|d| d.ssd == Some(true)) {
        return Finding::skipped(i, "This PC has no SSD.");
    }
    if s.trim_on != Some(false) {
        return Finding::fine(i, "TRIM is on");
    }
    vec![
        Finding::new(i, Severity::Warn, "TRIM is turned off")
            .impact("slower writes over time")
            .what("Someone or some tool turned TRIM off. It is on by default for good reason.")
            .guided(
                &[
                    "Open Terminal as administrator.",
                    "Type: fsutil behavior set DisableDeleteNotify 0",
                    "No restart is needed. Scan again to confirm.",
                ],
                "",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn off() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("trim", &s)[0].severity, Severity::Fine);
        s.trim_on = Some(false);
        assert_eq!(sample::run("trim", &s)[0].severity, Severity::Warn);
        s.disks[0].ssd = Some(false);
        assert_eq!(sample::run("trim", &s)[0].severity, Severity::Skipped);
    }
}
