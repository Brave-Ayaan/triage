//! Why RAM boosters don't help.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "boosters",
        area: Area::Memory,
        name: "Why RAM boosters don't help",
        explain: "Apps that promise to \"free\" memory push programs' data out to the drive.",
        why: "The number looks better for a moment, then everything has to be read back, so the PC gets slower. Windows already uses free memory as a cache and gives it back the instant a program needs it.",
        fix: "",
        source: "https://learn.microsoft.com/windows/win32/memory/working-set",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.ram.total == 0 {
        return Finding::skipped(i, "Windows did not report memory use.");
    }
    vec![
        Finding::new(i, Severity::Info, i.name)
            .impact("good to know")
            .ev("in use now", format!("{} of {}", size(s.ram.used), size(s.ram.total))),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn is_only_information() {
        assert_eq!(sample::run("boosters", &sample::healthy())[0].severity, Severity::Info);
    }
}
