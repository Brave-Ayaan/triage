//! Dust detector: does the same work make the PC hotter than it used to?

use crate::core::bench::{Bench, Heat};
use crate::core::prelude::*;
use crate::win::locale::date;

static CHECK: Simple = Simple::new(
    Info {
        id: "dust",
        area: Area::Thermals,
        name: "Dust detector",
        explain: "Compares how hot the PC gets during the benchmark with your first runs. The work is the same every time, and only runs with the same power source, power mode and starting temperature count.",
        why: "Dust in the vents, dried thermal paste or a weak fan come slowly, so nobody notices. The PC gets hotter and slower at the same work.",
        fix: "Guided: how to clean the vents and fans.",
        source: "https://www.intel.com/content/www/us/en/support/articles/000005791.html",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

const DAY: i64 = 86_400;
/// Dust takes months. Within three weeks a difference has other reasons.
const WEEKS: i64 = 21 * DAY;
/// Hotter by this much at the same work is more than runs differ by themselves.
const HOTTER: f32 = 8.0;
/// A clock lower by this share, while it is not cooler, means heat holds it back.
const SLOWER: f32 = 0.08;

/// Same power source, mode and plan, and a start within 5 °C, which stands for the same room.
fn alike(a: &Bench, b: &Bench) -> bool {
    let start = match (a.temp_c, b.temp_c) {
        (Some(x), Some(y)) => (x - y).abs() <= 5.0,
        // Without a sensor nobody knows. The result then counts as a hint only.
        (x, y) => x == y,
    };
    a.on_ac == b.on_ac && a.mode == b.mode && a.plan == b.plan && start
}

fn middle(v: impl Iterator<Item = f32>) -> Option<f32> {
    let mut v: Vec<f32> = v.collect();
    v.sort_by(f32::total_cmp);
    // Of two runs neither is the odd one.
    Some((v.get(v.len() / 2)? + v[(v.len() - 1) / 2]) / 2.0)
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(last) = s.benches.last() else {
        return Finding::skipped(i, "Needs benchmarks. Press b now, and again in a few weeks.");
    };
    let same: Vec<&Bench> = s.benches.iter().filter(|b| alike(b, last)).collect();
    let Some(first) = same.first().filter(|f| last.time - f.time >= WEEKS) else {
        let from = same.first().map_or(last.time, |f| f.time);
        let why = format!(
            "Needs benchmarks of a few weeks under the same conditions. The first is from {}. Run one again after {}.",
            date(from),
            date(from + WEEKS)
        );
        return Finding::skipped(i, why);
    };
    // Up to three runs on each side, so one odd run decides nothing.
    let old: Vec<_> = same.iter().filter(|b| b.time <= first.time + 2 * WEEKS && last.time - b.time >= WEEKS).take(3).collect();
    let new: Vec<_> = same.iter().rev().filter(|b| last.time - b.time < 2 * WEEKS && b.time - first.time >= WEEKS).take(3).collect();
    let get = |v: &[&&Bench], f: fn(&Heat) -> Option<f32>| middle(v.iter().filter_map(|b| f(b.heat.as_ref()?)));

    let mut worst: Option<(f32, String, bool)> = None;
    let mut ev = Vec::new();
    // Windows does not say what its own sensor sits on, so it is not called the processor's.
    type Get = fn(&Heat) -> Option<f32>;
    let parts: [(&str, Get, Get); 2] = [("processor work", |h| h.cpu_c, |h| h.cpu_mhz), ("graphics work", |h| h.gpu_c, |h| h.gpu_mhz)];
    for (name, temp, clock) in parts {
        let heat = get(&old, temp).zip(get(&new, temp));
        if let Some((a, b)) = heat {
            ev.push((format!("{name}, temperature"), format!("{a:.0} → {b:.0} °C")));
        }
        let mut slower = 0.0;
        if let Some((x, y)) = get(&old, clock).zip(get(&new, clock)) {
            ev.push((format!("{name}, clock"), format!("{:.2} → {:.2} GHz", x / 1000.0, y / 1000.0)));
            slower = 1.0 - y / x.max(1.0);
        }
        // Many PCs show no processor temperature without a driver. Then only the clock can tell, and it
        // has to fall further before that means something.
        let hot = heat.map_or(0.0, |(a, b)| b - a);
        let text = if hot >= HOTTER {
            format!("{hot:.0} °C hotter than in {} at the same {name}", month(first.time))
        } else if heat.is_some() && slower >= SLOWER && hot >= -2.0 {
            format!("{:.0}% slower than in {} at the same {name} and heat", slower * 100.0, month(first.time))
        } else if heat.is_none() && slower >= 2.0 * SLOWER {
            format!("{:.0}% slower than in {} at the same {name}", slower * 100.0, month(first.time))
        } else {
            continue;
        };
        let size = (hot / HOTTER).max(slower / SLOWER);
        if worst.as_ref().is_none_or(|w| size > w.0) {
            worst = Some((size, text, heat.is_some()));
        }
    }
    if ev.is_empty() {
        return Finding::skipped(i, "Your benchmarks have no temperature under load, and no clocks either.");
    }
    let mut f = match worst {
        Some((_, text, sure)) => Finding::new(i, if sure { Severity::Warn } else { Severity::Info }, text)
            .what(if sure {
                "Dusty vents, dried thermal paste or a blocked fan are the usual causes. A new driver or a warmer room can look the same."
            } else {
                "This PC shows no temperature for this part, so heat is only the most likely cause. Dusty vents, dried thermal paste or a blocked fan slow a PC down like this. Other programs running during the benchmark can too."
            })
            .impact("measured with the benchmark")
            .guided(
                &[
                    "Shut the PC down and unplug it. Wait until it is cool.",
                    "Blow short bursts of compressed air through the vents, from the outside. Hold the can upright.",
                    "Keep the fan still with a toothpick or finger, so the air does not spin it.",
                    "Use a laptop on something hard. Beds and cushions block the vents.",
                    "Run the benchmark again (b). If it stays hot after cleaning, a workshop can clean the inside and renew the thermal paste.",
                ],
                "Do not use a vacuum cleaner: it can build up static electricity. Opening the PC may end its warranty.",
                Some("https://www.dell.com/support/kbdoc/en-us/000130867"),
            ),
        None => Finding::new(i, Severity::Fine, "As cool as in your first benchmarks"),
    };
    for (k, v) in ev {
        f = f.ev(k, v);
    }
    vec![f.ev("runs compared", format!("{} from {}, {} from {}", old.len(), date(first.time), new.len(), date(last.time)))]
}

fn month(t: i64) -> &'static str {
    const NAMES: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    NAMES[(crate::win::locale::local(t).wMonth as usize).clamp(1, 12) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    fn at(day: i64, cpu_c: f32, mhz: f32) -> Bench {
        let heat = Heat { cpu_c: Some(cpu_c), cpu_mhz: Some(mhz), gpu_c: None, gpu_mhz: None };
        Bench { time: sample::NOW - (200 - day) * DAY, on_ac: true, temp_c: Some(45.0), heat: Some(heat), ..Default::default() }
    }

    fn of(benches: Vec<Bench>) -> Finding {
        let s = Snapshot { benches, ..sample::healthy() };
        sample::run("dust", &s).remove(0)
    }

    #[test]
    fn heat_that_grew_over_months() {
        assert_eq!(of(vec![]).severity, Severity::Skipped);
        let f = of(vec![at(0, 80.0, 4000.0), at(10, 90.0, 4000.0)]);
        assert!(f.severity == Severity::Skipped, "ten days say nothing: {f:?}");
        assert_eq!(of(vec![at(0, 80.0, 4000.0), at(100, 82.0, 3950.0)]).severity, Severity::Fine);
        let f = of(vec![at(0, 80.0, 4000.0), at(100, 89.0, 4000.0)]);
        assert!(f.severity == Severity::Warn && f.title.starts_with("9 °C hotter"), "{f:?}");
        let f = of(vec![at(0, 95.0, 4000.0), at(100, 95.0, 3400.0)]);
        assert!(f.title.starts_with("15% slower"), "at its limit it gets slower instead of hotter: {f:?}");
        assert_eq!(
            of(vec![at(0, 80.0, 4000.0), at(100, 60.0, 3000.0)]).severity,
            Severity::Fine,
            "a cooler and slower run has another cause"
        );
    }

    #[test]
    fn other_conditions_are_not_compared() {
        let warm = Bench { temp_c: Some(58.0), ..at(100, 90.0, 4000.0) };
        let battery = Bench { on_ac: false, ..at(100, 90.0, 4000.0) };
        for b in [warm, battery] {
            assert_eq!(of(vec![at(0, 80.0, 4000.0), b]).severity, Severity::Skipped);
        }
        // Without a temperature only a clear loss counts, and as a hint.
        let blind = |day, mhz| Bench { heat: Some(Heat { cpu_mhz: Some(mhz), ..Default::default() }), ..at(day, 0.0, 0.0) };
        assert_eq!(of(vec![blind(0, 3000.0), blind(100, 2700.0)]).severity, Severity::Fine);
        assert_eq!(of(vec![blind(0, 3000.0), blind(100, 2400.0)]).severity, Severity::Info);
        let none = |day, mhz| Bench { temp_c: None, ..blind(day, mhz) };
        assert_eq!(of(vec![none(0, 3000.0), none(100, 2400.0)]).severity, Severity::Info, "a PC without any sensor");
        assert_eq!(of(vec![none(0, 3000.0), blind(100, 2400.0)]).severity, Severity::Skipped);
        // One odd run between normal ones does not count.
        let v = vec![at(0, 80.0, 4000.0), at(99, 81.0, 4000.0), at(100, 81.0, 4000.0), at(101, 92.0, 4000.0)];
        assert_eq!(of(v).severity, Severity::Fine);
    }
}
