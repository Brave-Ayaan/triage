//! Drive health.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "ssd_health",
        area: Area::Storage,
        name: "Drive health",
        explain: "Wear and warnings reported by the drive itself.",
        why: "A worn drive gets slow, and a failing one loses your files.",
        fix: "Guided: back up, then replace the drive.",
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
        let failing = h.critical || h.spare_pct < h.spare_min;
        let (sev, title) = match () {
            _ if failing => (Severity::Problem, format!("{} reports a problem", d.model)),
            _ if left < 10 => (Severity::Warn, format!("{} is almost worn out", d.model)),
            _ if h.hot => (Severity::Warn, format!("{} is too warm", d.model)),
            _ => (Severity::Fine, format!("{}: health {left}%", d.model)),
        };
        let f = Finding::new(i, sev, title)
            .ev("drive", d.model.clone())
            .ev("life left", format!("{left}%"))
            .ev("spare blocks", format!("{}%", h.spare_pct))
            .ev("written so far", format!("{} TB", dec(h.written_tb as f64, 0)))
            .ev("temperature", format!("{:.0} °C", h.temp_c));
        out.push(if sev >= Severity::Warn && !failing && left >= 10 {
            f.impact("slows itself down to cool off").what("The drive says its temperature is above its limit.").guided(
                &["Give the PC more air, and clean the vents.", "A desktop SSD without a heat sink: add one."],
                "",
                None,
            )
        } else if sev >= Severity::Warn {
            let what = if failing {
                "The drive itself reports a fault: little spare space, errors, or read-only."
            } else {
                "The drive is near the end of the use it was made for."
            };
            f.impact("your files are at risk").what(what).guided(
                &["Back up your files today.", "Replace the drive. Its warranty may cover it."],
                "",
                None,
            )
        } else {
            f
        });
    }
    if out.is_empty() {
        return Finding::skipped(i, "Triage reads the health of NVMe drives only, and found none that answers.");
    }
    for d in s.disks.iter().filter(|d| d.health.is_none()) {
        let text = format!("The health of {} is unknown: Triage reads NVMe drives only.", d.model);
        let f = Finding::new(i, Severity::Skipped, format!("{}: health not read", d.model));
        out.push(f.what(text));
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
        assert_eq!(sample::run("ssd_health", &s)[0].title, "Example NVMe 1TB: health 98%");
        s.disks.push(Disk { model: "Old SATA".into(), ..Default::default() });
        assert!(sample::run("ssd_health", &s)[1].title.contains("Old SATA"), "an unread drive is named");
        s.disks.pop();
        s.disks[0].health.as_mut().unwrap().hot = true;
        let f = &sample::run("ssd_health", &s)[0];
        assert!(f.severity == Severity::Warn && !f.impact.contains("files"), "warm is not dying");
        s.disks[0].health.as_mut().unwrap().used_pct = 120;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Warn);
        s.disks[0].health.as_mut().unwrap().critical = true;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Problem);
        s.disks[0].health = None;
        assert_eq!(sample::run("ssd_health", &s)[0].severity, Severity::Skipped);
    }
}
