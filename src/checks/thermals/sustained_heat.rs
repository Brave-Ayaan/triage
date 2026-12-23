//! Sustained heat.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "sustained_heat",
        area: Area::Thermals,
        name: "Sustained heat",
        explain: "Whether the PC stayed hot or limited itself for a good part of the watch.",
        why: "Short peaks are normal. Staying at the limit means the cooling cannot keep up.",
        fix: "",
        source: "https://learn.microsoft.com/windows-hardware/customize/power-settings/static-configuration-options-for-the-performance-state-engine",
    },
    run,
).watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let n = w.samples.len().max(1);
    let hot = w.samples.iter().filter(|x| x.temp_c.is_some_and(|t| t >= 90.0) || x.limit_pct < 85.0).count();
    let share = hot * 100 / n;
    if share < 25 {
        return Finding::fine(i, "No sustained heat or power limits");
    }
    vec![
        Finding::new(i, Severity::Warn, "The PC runs at its heat or power limit")
            .impact(format!("{share}% of the watch (measured)"))
            .ev("seconds at the limit", format!("{hot} of {n}"))
            .guided(
                &[
                    "Free the air vents and clean the fans.",
                    "Raise the back of a laptop so air gets underneath.",
                    "Use the original charger.",
                ],
                "",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn a_quarter_of_the_time() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("sustained_heat", &s)[0].severity, Severity::Fine);
        let v = &mut s.watch.as_mut().unwrap().samples;
        v.iter_mut().take(20).for_each(|x| x.temp_c = Some(97.0));
        assert_eq!(sample::run("sustained_heat", &s)[0].severity, Severity::Warn);
    }
}
