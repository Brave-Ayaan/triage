//! Graphics driver age.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "driver_age",
        area: Area::Gpu,
        name: "Graphics driver age",
        explain: "How old each graphics driver is.",
        why: "New drivers fix crashes and often make new games faster. Old ones are rarely a problem for everything else.",
        fix: "Guided: opens the maker's official download page.",
        source: "https://learn.microsoft.com/windows-hardware/drivers/dashboard/understanding-windows-update-automatic-and-optional-rules-for-driver-distribution",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

/// Where the drivers of a graphics chip come from.
pub fn link(name: &str) -> (&'static str, &'static str) {
    let n = name.to_lowercase();
    if n.contains("nvidia") {
        ("NVIDIA", "https://www.nvidia.com/drivers")
    } else if n.contains("amd") || n.contains("radeon") {
        ("AMD", "https://www.amd.com/support")
    } else if n.contains("intel") {
        ("Intel", "https://www.intel.com/content/www/us/en/download-center/home.html")
    } else {
        ("Windows Update", "ms-settings:windowsupdate")
    }
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut out = Vec::new();
    for g in s.gpus.iter().filter(|g| g.driver_date > 0) {
        let (days, name) = ((s.taken - g.driver_date) / 86_400, short_name(&g.name));
        let sev = match days {
            // Triage does not know the newest version, and old cards may already have their last one.
            d if d > 180 => Severity::Info,
            _ => {
                out.extend(Finding::fine(i, format!("{name} driver is from {}", ago(g.driver_date, s.taken))));
                continue;
            }
        };
        let (vendor, url) = link(&g.name);
        out.push(
            Finding::new(i, sev, format!("{name} driver is from {}", ago(g.driver_date, s.taken)))
                .impact("mostly matters for new games")
                .what("There may be a newer one. Older cards may already have their last driver.")
                .ev("installed", driver_version(g))
                .guided(
                    &[
                        &format!("Press o to open {vendor}'s official download page."),
                        "Laptops: if the PC maker offers its own driver, prefer that one.",
                        "Install it and restart.",
                    ],
                    "Triage never downloads or installs drivers itself.",
                    Some(url),
                ),
        );
    }
    if out.is_empty() { Finding::skipped(i, "Windows did not report a graphics driver.") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn ages_and_links() {
        assert!(sample::run("driver_age", &sample::healthy()).iter().all(|f| f.severity == Severity::Fine));
        let f = &sample::run("driver_age", &sample::troubled())[0];
        assert_eq!(f.severity, Severity::Info);
        assert!(matches!(&f.fix, Fix::Guided { link: Some(l), .. } if l.contains("nvidia.com")));
    }
}
