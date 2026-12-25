//! Sustained heat.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "sustained_heat",
        area: Area::Thermals,
        name: "Sustained heat",
        explain: "Whether the PC stayed hot for a good part of the watch. The CPU throttling check looks at speed limits.",
        why: "Short peaks are normal. Staying hot means the cooling cannot keep up.",
        fix: "Guided: air vents, fans and dust.",
        source: "https://learn.microsoft.com/windows-hardware/drivers/kernel/passive-and-active-cooling-modes",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let n = w.samples.len().max(1);
    if w.samples.iter().all(|x| x.temp_c.is_none()) {
        return Finding::skipped(i, "This PC has no temperature sensor that Windows can read without a driver.");
    }
    let hot = w.samples.iter().filter(|x| x.temp_c.is_some_and(|t| t >= HOT_C)).count();
    let share = hot * 100 / n;
    if share < 25 {
        return Finding::fine(i, "No sustained heat");
    }
    vec![
        Finding::new(i, Severity::Warn, "The PC stays very hot")
            .impact(format!("{share}% of the watch (measured)"))
            .ev("seconds at 90 °C or more", format!("{hot} of {n}"))
            .guided(&["Free the air vents and clean the fans.", "Raise the back of a laptop so air gets underneath."], "", None),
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
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.limit_pct = 60.0);
        assert_eq!(sample::run("sustained_heat", &s)[0].severity, Severity::Fine, "a power limit is not heat");
        let v = &mut s.watch.as_mut().unwrap().samples;
        v.iter_mut().take(20).for_each(|x| x.temp_c = Some(97.0));
        assert_eq!(sample::run("sustained_heat", &s)[0].severity, Severity::Warn);
    }
}
