//! CPU throttling: whether, why, how long and how much.

use crate::core::prelude::*;
use crate::win::power;

static CHECK: Simple = Simple::new(
    Info {
        id: "throttling",
        area: Area::Cpu,
        name: "Throttle detective",
        explain: "Whether the processor was held below its normal speed while it worked, for how long, and why. Where the \
                  reason comes from: a limit is Windows' \"% Performance Limit\" counter below 97% on any processor. It counts as \
                  heat when a Windows thermal zone names heat as its reason (bit 1) or the PC reports 90 °C or more, and as power \
                  when the zone names current (bit 2). A limit without heat also counts as power: that part is an estimate, \
                  because Microsoft does not say what the bits of \"Performance Limit Flags\" mean, so Triage shows them as they \
                  are. A power saving plan or mode, or a hidden Windows limit, is named first. Event 37 in the System log shows \
                  limits set by the PC's firmware.",
        why: "A chip that is too hot or short of power slows itself down, so heavy work takes longer.",
        fix: "Guided: cooling, charger, or the Windows setting that causes it.",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/thermal-policy",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// A stretch of the watch in which the processor was held back while it worked.
#[derive(Debug, PartialEq)]
struct Episode {
    at: usize,
    seconds: usize,
    why: Hold,
    ghz: f32,
}

/// With less to do, Windows lowers the speed on purpose.
fn working(x: &SysSample) -> bool {
    x.cpu >= 30.0 || x.top_core.0 >= 80.0
}

fn episodes(samples: &[SysSample]) -> Vec<Episode> {
    let mut v: Vec<Episode> = Vec::new();
    for (i, x) in samples.iter().enumerate().filter(|(_, x)| working(x)) {
        let Some(why) = x.hold() else { continue };
        match v.last_mut() {
            Some(e) if e.why == why && e.at + e.seconds == i => {
                e.ghz = (e.ghz * e.seconds as f32 + x.mhz / 1000.0) / (e.seconds + 1) as f32;
                e.seconds += 1;
            }
            _ => v.push(Episode { at: i, seconds: 1, why, ghz: x.mhz / 1000.0 }),
        }
    }
    v
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let p = &s.power;
    let busy: Vec<_> = w.samples.iter().filter(|x| x.cpu >= 70.0).collect();
    let all = episodes(&w.samples);
    let held: usize = all.iter().map(|e| e.seconds).sum();
    if busy.len() < 5 && held < 5 {
        return Finding::fine(i, "No throttling seen (the PC was not busy enough to tell)");
    }
    let avg = |v: &[&SysSample], f: fn(&SysSample) -> f32| v.iter().map(|x| f(x)).sum::<f32>() / v.len().max(1) as f32;
    let known: Vec<&SysSample> = busy.iter().copied().filter(|x| x.perf_pct.is_some()).collect();
    if known.is_empty() && held == 0 {
        return Finding::skipped(i, "Windows does not report the processor's speed on this PC.");
    }
    let limit = w.samples.iter().filter(|x| working(x)).map(SysSample::limit).fold(100.0, f32::min);
    let perf = if known.is_empty() { 100.0 } else { avg(&known, |x| x.perf_pct.unwrap_or(0.0)) };
    let ghz = |v: f32| format!("{} GHz", dec(v as f64, 1));
    let longest = all.iter().max_by_key(|e| e.seconds);
    // Below 80% of the rated speed under load, or a clear limit for a few seconds, is not normal.
    let slow = held >= 5 && limit < 85.0 || perf < 80.0;
    let free: Vec<&SysSample> = w.samples.iter().filter(|x| x.cpu >= 70.0 && x.hold().is_none()).collect();
    let reported = w.samples.iter().any(|x| x.zone != (false, false));
    // What Windows measured counts more than what the settings suggest.
    let saving = p.saving() && !(reported && longest.is_some_and(|e| e.why == Hold::Heat));
    let capped = [power::MAX_STATE, power::MAX_STATE_FAST, power::MAX_MHZ, power::MAX_MHZ_FAST].iter().any(|id| {
        let key = Setting::Processor { plan: p.plan.clone(), id: id.to_string(), ac: p.on_ac };
        s.get(&key).and_then(Value::num).is_some_and(|n| power::limits(id, n))
    });
    let title = match longest.filter(|_| slow) {
        _ if !slow && held > 0 => format!("Short speed limits only, {held} s in total"),
        _ if !slow => format!("Runs at {} under load, no throttling", ghz(avg(&busy, |x| x.mhz) / 1000.0)),
        Some(e) => {
            let why = match e.why {
                _ if saving => "to save power",
                _ if capped => "by a Windows setting",
                Hold::Heat => "by heat",
                Hold::Power if reported => "by the power limit",
                Hold::Power => "probably by the power limit",
            };
            format!("Held to {} for {} s {why}", ghz(e.ghz), e.seconds)
        }
        None => "The CPU is held back under load".into(),
    };
    let sev = match slow {
        false => Severity::Fine,
        _ if saving => Severity::Info,
        _ => Severity::Warn,
    };
    let mut f = Finding::new(i, sev, title)
        .ev("speed under load", if busy.is_empty() { "n/a".into() } else { ghz(avg(&busy, |x| x.mhz) / 1000.0) })
        .ev("of its rated base speed", if known.is_empty() { "n/a".into() } else { format!("{perf:.0}%") })
        .ev("lowest limit while it worked", format!("{limit:.0}%"))
        .ev("held back", format!("{held} of {} s", w.samples.len()));
    for e in all.iter().filter(|e| e.seconds >= 3).take(4) {
        let why = if e.why == Hold::Heat { "heat" } else { "power" };
        f = f.ev(format!("from second {}", e.at + 1), format!("{} s at {}, {why}", e.seconds, ghz(e.ghz)));
    }
    let flags = w.samples.iter().fold(0, |a, x| a | x.limit_flags);
    if flags != 0 {
        f = f.ev("Windows' own code", format!("{flags:#x} (its meaning is not published)"));
    }
    if !s.firmware_limits.is_empty() {
        let secs: u32 = s.firmware_limits.iter().map(|x| x.1).sum();
        f = f.ev("limits by firmware, last 7 days", format!("{} times, {secs} s", s.firmware_limits.len()));
    }
    if !slow {
        return vec![f];
    }
    let lost = match longest.filter(|e| free.len() >= 3 && e.ghz * 1000.0 < avg(&free, |x| x.mhz)) {
        Some(e) => {
            let best = avg(&free, |x| x.mhz) / 1000.0;
            format!("{:.0}% slower than the {} it reached in the same minute (measured)", (1.0 - e.ghz / best) * 100.0, ghz(best))
        }
        None => format!("runs at {:.0}% of its rated speed (measured)", perf.min(limit)),
    };
    let what = match longest {
        _ if saving => "Windows saves power now, so the processor is slow on purpose.",
        _ if capped => "A hidden setting of the power plan does not let the processor reach its full speed.",
        Some(e) if e.why == Hold::Heat && reported => "Windows reports that heat slows the processor down.",
        Some(e) if e.why == Hold::Heat => "The processor was held back while the PC was very hot. That heat is the reason is an estimate.",
        Some(_) if reported => "Windows reports that an electrical limit slows the processor down.",
        Some(_) => "The PC limited the processor without reporting heat, so this is most likely the maker's power limit (an estimate).",
        None => "The processor stayed far below its rated speed, but Windows reports no limit.",
    };
    let steps: &[&str] = match longest.map(|e| e.why) {
        _ if saving => &["Plug the PC in.", "Use the one-click fix of \"Power plan and mode\" in this area, if it is offered."],
        _ if capped => &["Use the one-click fix of \"Hidden processor settings\" in this area."],
        Some(Hold::Power) => &[
            "Use the charger that came with the PC: a weak one limits the processor.",
            "Choose a faster mode in the PC maker's own app. \"Maker's performance modes\" under Thermals says which one.",
        ],
        _ => &[
            "Check that the air vents are free and the laptop stands on a hard surface.",
            "Clean dust from the fans. On older PCs, new thermal paste helps.",
            "Use the charger that came with the PC: a weak one limits the processor.",
        ],
    };
    vec![f.impact(lost).what(what).meter("speed", perf.min(limit) / 100.0, format!("{:.0}% of rated", perf.min(limit))).guided(
        steps,
        "Thin laptops reach their power limit in long work even when nothing is wrong.",
        None,
    )]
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
        let f = &sample::run("throttling", &s)[0];
        assert!(f.severity == Severity::Info && f.title.ends_with("to save power"), "saving power is a choice");
        s.power.mode_ac = power::MODE_BALANCED.into();
        set(&mut s, 90.0, 120.0, 100.0);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.perf_pct = None);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Skipped, "no reading is not 0%");
        set(&mut s, 5.0, 30.0, 100.0);
        assert_eq!(sample::run("throttling", &s)[0].severity, Severity::Fine, "slow clocks while idle are normal");
    }

    #[test]
    fn says_why_and_how_long() {
        let mut s = sample::healthy();
        for (n, x) in s.watch.as_mut().unwrap().samples.iter_mut().enumerate() {
            (x.cpu, x.perf_pct, x.mhz) = (90.0, Some(180.0), 4200.0);
            if (10..50).contains(&n) {
                (x.limit_low, x.mhz) = (Some(74.0), 3100.0);
            }
        }
        let f = &sample::run("throttling", &s)[0];
        assert_eq!(f.title, "Held to 3.1 GHz for 40 s probably by the power limit");
        assert!(f.impact.starts_with("26% slower than the 4.2 GHz") && f.what.contains("estimate"), "{}", f.impact);
        s.watch.as_mut().unwrap().samples[10..50].iter_mut().for_each(|x| x.zone.0 = true);
        let f = &sample::run("throttling", &s)[0];
        assert!(f.title.ends_with("by heat") && f.what.contains("reports"));
        (s.power.on_ac, s.power.battery) = (false, true);
        let f = &sample::run("throttling", &s)[0];
        assert!(f.severity == Severity::Warn && f.title.ends_with("by heat"), "heat is heat on battery too");
        s.power.on_ac = true;
        let key = Setting::Processor { plan: s.power.plan.clone(), id: power::MAX_STATE.into(), ac: true };
        s.settings.retain(|(k, _)| *k != key);
        s.settings.push((key, Value::Dword(74)));
        assert!(sample::run("throttling", &s)[0].title.ends_with("by a Windows setting"));
    }

    #[test]
    fn a_change_of_reason_starts_a_new_episode() {
        let x = |low, zone| SysSample { cpu: 90.0, mhz: 2000.0, limit_low: Some(low), zone, ..Default::default() };
        let v = [x(60.0, (false, false)), x(60.0, (true, false)), x(60.0, (true, false)), x(100.0, (false, false)), x(60.0, (true, false))];
        let got: Vec<_> = episodes(&v).iter().map(|e| (e.at, e.seconds, e.why)).collect();
        assert_eq!(got, [(0, 1, Hold::Power), (1, 2, Hold::Heat), (4, 1, Hold::Heat)]);
    }
}
