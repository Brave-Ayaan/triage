//! Temperatures.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "temperatures",
        area: Area::Thermals,
        name: "Temperatures",
        explain: "The temperatures that drives, the graphics card and the PC's own sensor report.",
        why: "Hot parts slow themselves down and wear out sooner.",
        fix: "Guided: air vents, fans and dust.",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/design-guide",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

const ZONE: &str = "Sensor in the case (not the processor)";

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut t = s.temps.clone();
    if let Some(w) = &s.watch {
        // Short peaks are normal, so this is what was reached for five seconds in total.
        let held = |f: &dyn Fn(&SysSample) -> Option<f32>| {
            let mut v: Vec<f32> = w.samples.iter().filter_map(f).collect();
            v.sort_by(|a, b| b.total_cmp(a));
            v.get(4.min(v.len().saturating_sub(1))).copied()
        };
        // Windows does not say what this sensor sits on. It is not the processor's own.
        t.extend(held(&|x| x.temp_c).map(|v| (ZONE.to_string(), v)));
        t.extend(held(&|x| x.gpu_temp.or(x.nvidia.as_ref().map(|n| n.temp_c as f32))).map(|v| ("Graphics card".to_string(), v)));
    }
    let Some(hot) = t.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Finding::skipped(i, "Not readable on this PC without a driver, and Triage never installs one.");
    };
    // Drives get slow at a lower temperature than chips do.
    // The case sensor is judged by the "Sustained heat" check, so one cause is not counted twice.
    let too_hot = t.iter().find(|(n, v)| n != ZONE && *v >= if n.contains("drive") { 70.0 } else { 92.0 });
    let mut f = match too_hot {
        Some((n, v)) => Finding::new(i, Severity::Warn, format!("{n} reaches {v:.0} °C")).impact("may slow down to protect itself").guided(
            if n.contains("drive") {
                &["Give the PC more air, and clean the vents.", "A desktop SSD without a heat sink: add one."]
            } else {
                &["Free the air vents and clean the fans.", "Do not use a laptop on a bed or cushion."]
            },
            "",
            None,
        ),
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
        let v = &mut s.watch.as_mut().unwrap().samples;
        v[7].gpu_temp = Some(95.0);
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Fine, "one second is a peak");
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.gpu_temp = Some(95.0));
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Warn);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.gpu_temp = None);
        s.temps[0].1 = 75.0;
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Warn);
        s.temps.clear();
        s.watch = None;
        assert_eq!(sample::run("temperatures", &s)[0].severity, Severity::Skipped);
    }
}
