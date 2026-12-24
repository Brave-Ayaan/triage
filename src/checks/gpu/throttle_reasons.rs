//! Graphics throttling.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "throttle_reasons",
        area: Area::Gpu,
        name: "Graphics throttling",
        explain: "Why an NVIDIA card held its speed back while it was working, as reported by its driver.",
        why: "Heat or a weak power supply makes the card run slower than it can.",
        fix: "Guided: cooling, charger and power cables.",
        source: "https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

// Bits from nvml.h.
const POWER_CAP: u64 = 0x04;
const HW_SLOWDOWN: u64 = 0x08;
const SW_THERMAL: u64 = 0x20;
const HW_THERMAL: u64 = 0x40;
const POWER_BRAKE: u64 = 0x80;

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let all: Vec<_> = w.samples.iter().filter_map(|x| x.nvidia.as_ref().and_then(|n| Some((x.card, n.temp_c, n.reasons?)))).collect();
    if all.is_empty() {
        let nvidia = s.gpus.iter().any(|g| g.name.to_lowercase().contains("nvidia"));
        return Finding::skipped(
            i,
            if nvidia {
                "Not measured: the NVIDIA driver gave no answer, or the card was asleep to save the battery."
            } else {
                "Not measured: only NVIDIA drivers say why a card slows down."
            },
        );
    }
    let busy: Vec<_> = all.iter().filter(|x| x.0 >= 50.0).collect();
    if busy.is_empty() {
        return Finding::fine(i, "No graphics throttling (the card was not busy)");
    }
    let share = |bits: u64| busy.iter().filter(|n| n.2 & bits != 0).count() * 100 / busy.len();
    let (heat, power) = (share(SW_THERMAL | HW_THERMAL), share(POWER_BRAKE));
    let hot = busy.iter().map(|n| n.1).max().unwrap_or(0);
    let f = |sev, t: &str| {
        Finding::new(i, sev, t)
            .ev("held back by heat", format!("{heat}% of the time"))
            .ev("held back by the power supply", format!("{power}% of the time"))
            .ev("at its power limit", format!("{}% of the time (normal at full load)", share(POWER_CAP)))
            .ev("highest temperature", format!("{hot} \u{b0}C"))
    };
    if heat >= 10 {
        let sev = if share(HW_THERMAL) >= 10 { Severity::Problem } else { Severity::Warn };
        return vec![
            f(sev, "The graphics card slows down because of heat").impact(format!("held back {heat}% of the time (measured)")).guided(
                &[
                    "Free the air vents and clean the fans.",
                    "Raise the back of a laptop by a few centimetres.",
                    "Try the PC maker's cooling or performance mode.",
                ],
                "",
                None,
            ),
        ];
    }
    if power >= 10 {
        return vec![
            f(Severity::Warn, "The graphics card does not get enough power")
                .impact(format!("held back {power}% of the time (measured)"))
                .guided(&["Laptop: use the original charger, not USB-C.", "Desktop: check the power cables of the card."], "", None),
        ];
    }
    // The driver sets this bit for heat and power, but also for a moment when the speed changes.
    let slow = share(HW_SLOWDOWN);
    if slow >= 10 {
        return vec![
            f(Severity::Info, "The graphics card slowed itself down")
                .impact(format!("{slow}% of the time (measured)"))
                .what("Its driver does not say why. Short slowdowns while the speed changes are normal."),
        ];
    }
    vec![f(Severity::Fine, "No graphics throttling")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn reasons() {
        let mut s = sample::healthy();
        let set = |s: &mut Snapshot, gpu, bits| {
            for x in &mut s.watch.as_mut().unwrap().samples {
                x.card = gpu;
                x.nvidia.as_mut().unwrap().reasons = Some(bits);
            }
        };
        for (gpu, bits, sev) in [
            (95.0, POWER_CAP, Severity::Fine),
            (95.0, SW_THERMAL, Severity::Warn),
            (95.0, HW_THERMAL, Severity::Problem),
            (95.0, POWER_BRAKE, Severity::Warn),
            (95.0, HW_SLOWDOWN, Severity::Info),
            (5.0, HW_THERMAL, Severity::Fine),
        ] {
            set(&mut s, gpu, bits);
            assert_eq!(sample::run("throttle_reasons", &s)[0].severity, sev);
        }
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.nvidia = None);
        assert_eq!(sample::run("throttle_reasons", &s)[0].severity, Severity::Skipped);
    }
}
