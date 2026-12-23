//! Drive health.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "ssd_health",
        area: Area::Storage,
        name: "Drive health",
        explain: "Wear and warnings reported by the drive itself.",
        why: "A worn drive gets slow, and a failing one loses your files.",
        fix: "",
        source: "https://nvmexpress.org/specifications/",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut out = Vec::new();
    for d in &s.disks {
        let Some(h) = &d.health else { continue };
        let left = 100u32.saturating_sub(h.used_pct);
        let sev = if h.critical || h.spare_pct < 10 {
            Severity::Problem
        } else if left < 10 {
            Severity::Warn
        } else {
            Severity::Fine
        };
        let title = match sev {
            Severity::Problem => format!("{} reports a problem", d.model),
            Severity::Warn => format!("{} is almost worn out", d.model),
            _ => format!("SSD health {left}%"),
        };
        let f = Finding::new(i, sev, title)
            .ev("drive", d.model.clone())
            .ev("life left", format!("{left}%"))
            .ev("spare blocks", format!("{}%", h.spare_pct))
            .ev("written so far", format!("{} TB", dec(h.written_tb as f64, 0)))
            .ev("temperature", format!("{:.0} °C", h.temp_c));
        out.push(if sev >= Severity::Warn {
            f.impact("your files are at risk").what("The drive says it is near the end of its life.").guided(
                &["Back up your files today.", "Replace the drive. Its warranty may cover it."],
                "",
                None,
            )
        } else {
            f
        });
    }
    if out.is_empty() {
        return Finding::skipped(i, "Your drives do not report their health without a special driver, and Triage never installs one.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn wear_and_warnings() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("ssd_health", &s)[0].title, "SSD health 98%");
        s.disks[0].health.as_mut().unwrap().used_pct = 120;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Warn);
        s.disks[0].health.as_mut().unwrap().critical = true;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Problem);
        s.disks[0].health = None;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Skipped);
    }
}
