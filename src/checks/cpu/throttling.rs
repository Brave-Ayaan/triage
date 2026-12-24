//! CPU throttling.

use crate::core::prelude::*;
use crate::win::power;

static CHECK: Simple = Simple::new(
    Info {
        id: "throttling",
        area: Area::Cpu,
        name: "CPU throttling",
        explain: "Whether the processor was held below its normal speed while it was working.",
        why: "A chip that is too hot or short of power slows itself down, so heavy work takes longer.",
        fix: "Guided: cooling, charger and dust.",
        source: "https://learn.microsoft.com/windows-hardware/customize/power-settings/static-configuration-options-for-the-performance-state-engine",
    },
    run,
).watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let p = &s.power;
    if !p.on_ac || p.plan == power::POWER_SAVER || p.mode_ac == power::MODE_EFFICIENCY {
        return Finding::skipped(
            i,
            "Windows is saving power now, so a slow processor is on purpose. Plug in, choose Balanced and scan again.",
        );
    }
    // With less to do, Windows lowers the speed on purpose.
    let busy: Vec<_> = w.samples.iter().filter(|x| x.cpu >= 70.0).collect();
    if busy.len() < 5 {
        return Finding::fine(i, "No throttling seen (the PC was not busy enough to tell)");
    }
    let n = busy.len() as f32;
    let limit = busy.iter().map(|x| x.limit_pct).sum::<f32>() / n;
    let known: Vec<f32> = busy.iter().filter_map(|x| x.perf_pct).collect();
    let Some(perf) = (!known.is_empty()).then(|| known.iter().sum::<f32>() / known.len() as f32) else {
        return Finding::skipped(i, "Windows does not report the processor's speed on this PC.");
    };
    let ghz = busy.iter().map(|x| x.mhz).sum::<f32>() / n / 1000.0;
    // Below 80% of the rated base speed under load, or a firmware limit, is not normal.
    let slow = limit < 85.0 || perf < 80.0;
    let title = if slow {
        "The CPU is held back under load".to_string()
    } else {
        format!("Runs at {} GHz under load, no throttling", dec(ghz as f64, 1))
    };
    let f = Finding::new(i, if slow { Severity::Warn } else { Severity::Fine }, title)
        .ev("speed under load", format!("{} GHz", dec(ghz as f64, 1)))
        .ev("of its rated base speed", format!("{perf:.0}%"))
        .ev("limit set by the PC", format!("{limit:.0}%"))
        .ev("busy seconds seen", busy.len().to_string());
    if !slow {
        return vec![f];
    }
    vec![
        f.impact(format!("runs at {:.0}% of its rated speed (measured)", perf.min(limit)))
            .meter("speed", perf.min(limit) / 100.0, format!("{:.0}% of rated", perf.min(limit)))
            .guided(
                &[
                    "Check that the air vents are free and the laptop stands on a hard surface.",
                    "Use the charger that came with the PC: a weak one limits the processor.",
                    "Clean dust from the fans. On older PCs, new thermal paste helps.",
                ],
                "If it stays slow when cool, look for a performance mode in the PC maker's own app.",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn needs_load_and_a_limit() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Fine);
        let set = |s: &mut Snapshot, cpu, perf, limit| {
            for x in &mut s.watch.as_mut().unwrap().samples {
                (x.cpu, x.perf_pct, x.limit_pct) = (cpu, Some(perf), limit);
            }
        };
        set(&mut s, 90.0, 55.0, 100.0);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Warn);
        set(&mut s, 90.0, 120.0, 70.0);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Warn);
        s.power.mode_ac = power::MODE_EFFICIENCY.into();
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Skipped, "saving power is a choice");
        s.power.mode_ac = power::MODE_BALANCED.into();
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.perf_pct = None);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Skipped, "no reading is not 0%");
        set(&mut s, 5.0, 30.0, 100.0);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Fine, "slow clocks while idle are normal");
    }
}
