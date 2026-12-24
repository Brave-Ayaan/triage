//! Graphics clocks that do not follow the work.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "stuck_clocks",
        area: Area::Gpu,
        name: "Stuck graphics clocks",
        explain: "Whether the graphics card stayed slow while it worked, or never rested because an idle program keeps memory on it. NVIDIA's driver \
                  reports a performance state from 0 (fastest) to 15. For other cards the clock speed decides, compared with \
                  the highest one the driver names.",
        why: "A card stuck in a slow state wastes the speed you paid for. One that never rests wastes battery and makes heat.",
        fix: "Guided: power mode, the PC maker's mode, or the program that keeps the card awake.",
        source: "https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// Slow for a card that works, and fast for one that rests.
fn slow(x: &SysSample) -> Option<bool> {
    match (x.nvidia.as_ref().and_then(|n| n.state), x.gpu_clock) {
        (Some(p), _) => Some(p >= 5),
        (_, Some((now, max))) => Some(now < max * 0.45),
        _ => None,
    }
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let known: Vec<(&SysSample, bool)> = w.samples.iter().filter_map(|x| Some((x, slow(x)?))).collect();
    if known.is_empty() {
        return Finding::skipped(i, "The graphics driver does not report its clocks, or the card slept to save the battery.");
    }
    let speed = |x: &SysSample| {
        let state = x.nvidia.as_ref().and_then(|n| n.state).map(|p| format!("state P{p}"));
        let mhz = x.gpu_clock.map(|c| format!("{:.0} of {:.0} MHz", c.0, c.1));
        [state, mhz].into_iter().flatten().collect::<Vec<_>>().join(", ")
    };
    let busy: Vec<_> = known.iter().filter(|k| k.0.card_3d >= 50.0).collect();
    // Playing video keeps other parts busy while the clocks rest, so only drawing counts as work.
    // Heat and power have their own check, and slow a card down for a good reason.
    let capped = |x: &SysSample| x.nvidia.as_ref().and_then(|n| n.reasons).is_some_and(|r| r & 0xEC != 0);
    let stuck: Vec<_> = busy.iter().filter(|k| k.1 && !capped(k.0)).collect();
    if busy.len() >= 5 && stuck.len() * 10 >= busy.len() * 7 {
        let (what, first) = if s.power.saving() {
            (
                "Windows is saving power now, which is the likely cause.",
                "Plug the PC in, and use the fix of \"Power plan and mode\" under CPU if it is offered.",
            )
        } else {
            (
                "The card had work and was not held back by heat or power. A quiet or eco mode of the PC maker is the likely cause.",
                "Choose a faster mode in the PC maker's own app. \"Maker's performance modes\" under Thermals says which one.",
            )
        };
        return vec![
            Finding::new(i, Severity::Warn, "The graphics card stays slow although it works")
                .impact(format!("slow in {} of {} busy seconds (measured)", stuck.len(), busy.len()))
                .what(what)
                .ev("while busy", speed(stuck[0].0))
                .guided(
                    &[
                        first,
                        "Restart the PC: a driver that got stuck starts fresh.",
                        "Then update the graphics driver from the card maker's page.",
                    ],
                    "",
                    None,
                ),
        ];
    }
    let idle: Vec<_> = known.iter().filter(|k| k.0.card < 3.0).collect();
    let awake: Vec<_> = idle.iter().filter(|k| !k.1).collect();
    // Reading a card can wake it as well, so without a program that holds on to it nobody is to blame.
    let mut users: Vec<_> = w.apps.iter().filter(|a| a.vram.0 > 50 * MB).collect();
    users.sort_by_key(|a| std::cmp::Reverse(a.vram.0));
    if !users.is_empty() && idle.len() >= 20 && idle.len() * 10 >= known.len() * 9 && awake.len() * 10 >= idle.len() * 9 {
        let mut f = Finding::new(i, Severity::Info, "The graphics card never rests")
            .impact("costs battery and makes heat")
            .what("Nothing used the card, but it kept running fast. A program that stays connected to it, or a setting of its driver, is the likely cause. Reading the card can wake it as well.")
            .ev("while idle", speed(awake[0].0));
        for a in users.iter().take(4) {
            f = f.ev(a.name.clone(), format!("{} on the card", size(a.vram.0)));
        }
        return vec![f.guided(
            &[
                "Close the programs listed under evidence one after another, and look whether the card gets slower on X-RAY.",
                "In the driver's settings, set power management to Normal or Optimal, not to maximum performance.",
                "Several displays or a very high refresh rate can also keep a card awake. That is normal.",
            ],
            "",
            None,
        )];
    }
    let mut f = Finding::new(i, Severity::Fine, "Graphics clocks follow the work");
    if let Some(k) = busy.first() {
        f = f.ev("while busy", speed(k.0));
    }
    if let Some(k) = idle.last() {
        f = f.ev("while idle", speed(k.0));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn slow_at_work_and_fast_at_rest() {
        let mut s = sample::healthy();
        s.watch.as_mut().unwrap().apps[0].vram.0 = 400 * MB;
        let set = |s: &mut Snapshot, card, state: Option<u32>, clock| {
            for x in &mut s.watch.as_mut().unwrap().samples {
                (x.card, x.card_3d, x.gpu_clock) = (card, card, clock);
                x.nvidia.as_mut().unwrap().state = state;
                x.nvidia.as_mut().unwrap().reasons = Some(0);
            }
        };
        for (card, state, clock, sev) in [
            (80.0, Some(0), None, Severity::Fine),
            (80.0, Some(8), None, Severity::Warn),
            (0.0, Some(8), None, Severity::Fine),
            (0.0, Some(0), None, Severity::Info),
            (80.0, None, Some((400.0, 2500.0)), Severity::Warn),
            (80.0, None, Some((2400.0, 2500.0)), Severity::Fine),
            (80.0, None, None, Severity::Skipped),
        ] {
            set(&mut s, card, state, clock);
            assert_eq!(sample::run("stuck_clocks", &s)[0].severity, sev, "{card} {state:?} {clock:?}");
        }
        set(&mut s, 80.0, Some(8), None);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.card_3d = 2.0);
        assert_eq!(sample::run("stuck_clocks", &s)[0].severity, Severity::Fine, "only playing video");
        set(&mut s, 0.0, Some(0), None);
        s.watch.as_mut().unwrap().apps[0].vram.0 = 0;
        assert_eq!(sample::run("stuck_clocks", &s)[0].severity, Severity::Fine, "maybe Triage itself woke it");
        set(&mut s, 80.0, Some(8), None);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.nvidia.as_mut().unwrap().reasons = Some(0x20));
        assert_eq!(sample::run("stuck_clocks", &s)[0].severity, Severity::Fine, "heat has its own check");
    }
}
