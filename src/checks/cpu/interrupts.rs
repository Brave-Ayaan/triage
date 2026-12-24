//! Driver interrupts.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "interrupts",
        area: Area::Cpu,
        name: "Driver interrupts",
        explain: "How much processor time goes to hardware interrupts and drivers. Windows only names the driver in a recorded trace.",
        why: "A misbehaving driver interrupts everything else, which shows up as stutter and crackling sound.",
        fix: "Guided: newer drivers, unplugging devices, or a trace that names the driver.",
        source: "https://learn.microsoft.com/windows-hardware/test/wpt/cpu-analysis",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let (dpc, int) = (w.avg(|x| x.dpc), w.avg(|x| x.interrupt));
    let total = dpc + int;
    // One driver keeps one core busy. Three quarters of a core is a lot on any PC, however many
    // cores share the total.
    let limit = (75.0 / s.cpu.threads.max(1) as f32).min(5.0);
    let sev = match total {
        t if t >= limit * 3.0 => Severity::Problem,
        t if t >= limit => Severity::Warn,
        _ => return Finding::fine(i, format!("Drivers use {}% of the CPU", dec(total as f64, 1))),
    };
    vec![
        Finding::new(i, sev, "A driver is using a lot of processor time")
            .impact(format!("{}% of the processor (measured), can cause stutter", dec(total as f64, 1)))
            .ev("deferred calls (DPC)", format!("{}%", dec(dpc as f64, 1)))
            .ev("interrupts", format!("{}%", dec(int as f64, 1)))
            .ev("which driver", "Windows only shows this in a recorded trace")
            .guided(
                &[
                    "Install the newest network, graphics and sound drivers from the PC maker's site.",
                    "Unplug USB devices one by one and scan again.",
                    "Still high? Record a trace with Windows Performance Recorder to see the driver's name.",
                ],
                "Triage never installs drivers itself.",
                Some("https://learn.microsoft.com/windows-hardware/test/wpt/windows-performance-recorder"),
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn thresholds() {
        let mut s = sample::healthy();
        for (dpc, sev) in [(0.5, Severity::Fine), (4.0, Severity::Warn), (20.0, Severity::Problem)] {
            s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.dpc = dpc);
            assert_eq!(sample::run("interrupts", &s)[0].severity, sev);
        }
    }
}
