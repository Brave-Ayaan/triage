//! Temperatures.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "temperatures",
        area: Area::Thermals,
        name: "Temperatures",
        explain: "The temperatures Windows and the drivers report.",
        why: "Hot parts slow themselves down and wear out sooner.",
        fix: "",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/design-guide",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut t = s.temps.clone();
    if let Some(w) = &s.watch {
        let max = |f: &dyn Fn(&SysSample) -> Option<f32>| w.samples.iter().filter_map(f).reduce(f32::max);
        t.extend(max(&|x| x.temp_c).map(|v| ("PC (hottest zone)".to_string(), v)));
        t.extend(max(&|x| x.gpu_temp.or(x.nvidia.as_ref().map(|n| n.temp_c as f32))).map(|v| ("Graphics card".to_string(), v)));
    }
    let Some(hot) = t.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Finding::skipped(i, "Not readable on this PC without a driver, and Triage never installs one.");
    };
    // Drives get slow at a lower temperature than chips do.
    let too_hot = t.iter().find(|(n, v)| *v >= if n.contains("drive") { 70.0 } else { 92.0 });
    let mut f =
        match too_hot {
            Some((n, v)) => Finding::new(i, Severity::Warn, format!("{n} reaches {v:.0} °C"))
                .impact("may slow down to protect itself")
                .guided(&["Free the air vents and clean the fans.", "Do not use a laptop on a bed or cushion."], "", None),
            None => Finding::new(i, Severity::Fine, format!("Temperatures are fine (highest {:.0} °C)", hot.1)),
        };
    for (n, v) in &t {
        f = f.ev(n.clone(), format!("{v:.0} °C"));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn limits() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Fine);
        s.temps[0].1 = 75.0;
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Warn);
        s.temps.clear();
        s.watch = None;
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Skipped);
    }
}
