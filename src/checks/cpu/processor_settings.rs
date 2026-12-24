//! Processor settings Windows hides from its own settings pages.

use crate::core::prelude::*;
use crate::win::power::{self, BOOST, MAX_MHZ, MAX_MHZ_FAST, MAX_STATE_FAST, PROCESSOR, limits};

static CHECK: Simple = Simple::new(
    Info {
        id: "processor_settings",
        area: Area::Cpu,
        name: "Hidden processor settings",
        explain: "Settings of the active power plan that Windows does not show: boost mode, highest and lowest speed, highest clock, cores that \
                  stay awake, and the energy preference, for mains and battery.",
        why: "Without boost, or with a highest speed below 100%, the processor never reaches the speed you paid for. Tuning \
              programs and old guides like to change these and leave them behind.",
        fix: "One click: allows boost and full speed again while plugged in. Undo puts the exact old numbers back. On battery \
              nothing is changed.",
        source: "https://learn.microsoft.com/windows-hardware/customize/power-settings/options-for-perf-state-engine-perfboostmode",
    },
    run,
)
.reads(reads);
inventory::submit!(CheckEntry(&CHECK));

fn reads() -> Vec<Setting> {
    let Ok((plan, _)) = power::plan() else { return vec![] };
    PROCESSOR.iter().flat_map(|p| [true, false].map(|ac| Setting::Processor { plan: plan.clone(), id: p.0.into(), ac })).collect()
}

fn text(id: &str, n: u32) -> String {
    match (id, n) {
        (BOOST, 0) => "off".into(),
        (BOOST, 1 | 3) => "on".into(),
        (BOOST, 2 | 4) => "on (aggressive)".into(),
        (BOOST, n) => format!("mode {n}"),
        ("36687f9e-e3a5-4dbf-b1dc-15eb381c6863", n) => n.to_string(),
        (MAX_MHZ | MAX_MHZ_FAST, 0) => "no limit".into(),
        (MAX_MHZ | MAX_MHZ_FAST, n) => format!("{n} MHz"),
        (_, n) => format!("{n}%"),
    }
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let key = |id: &str, ac| Setting::Processor { plan: s.power.plan.clone(), id: id.into(), ac };
    let get = |id: &str, ac| s.get(&key(id, ac)).and_then(Value::num);
    if PROCESSOR.iter().all(|p| get(p.0, true).is_none()) {
        return Finding::skipped(i, "Windows did not let Triage read these settings.");
    }
    // Only the fast cores of a processor with two kinds have the second limit.
    let mixed = s.cpu.fast_cores < s.cpu.cores;
    let used = || PROCESSOR.iter().filter(|p| ![MAX_STATE_FAST, MAX_MHZ_FAST].contains(&p.0) || mixed);
    let mut changes = Vec::new();
    for (id, name) in used() {
        let Some(n) = get(id, true).filter(|n| limits(id, *n)) else { continue };
        let new = match *id {
            BOOST => 1,
            MAX_MHZ | MAX_MHZ_FAST => 0,
            _ => 100,
        };
        changes.push(Change {
            label: format!("Processor {name} (plugged in)"),
            setting: key(id, true),
            new: Value::Dword(new),
            new_text: text(id, new),
            old_text: text(id, n),
        });
    }
    let battery = s.power.battery && used().any(|(id, _)| get(id, false).is_some_and(|n| limits(id, n)));
    let (sev, title) = match (changes.is_empty(), battery) {
        (false, _) => (Severity::Warn, "A hidden setting limits the CPU while plugged in"),
        (_, true) => (Severity::Fine, "Hidden settings limit the CPU on battery only"),
        _ => (Severity::Fine, "None of the hidden settings limits the CPU"),
    };
    let mut f = Finding::new(i, sev, title);
    for (id, name) in used() {
        let t = |ac| get(id, ac).map_or("n/a".into(), |n| text(id, n));
        f = f.ev(*name, if s.power.battery { format!("{} plugged in, {} on battery", t(true), t(false)) } else { t(true) });
    }
    if changes.is_empty() {
        return vec![if battery { f.what("On battery a limit saves energy, so Triage leaves it alone.") } else { f }];
    }
    let what = format!("The power plan \"{}\" holds the processor back although the PC is plugged in.", s.power.plan_name);
    vec![
        f.impact("the processor cannot reach its full speed")
            .what(what)
            .one_click(changes, "More heat and fan noise under load. If you set this limit on purpose to keep the PC cool, leave it."),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;
    use crate::win::power::MAX_STATE;

    #[test]
    fn only_limits_on_mains_are_flagged() {
        let mut s = sample::healthy();
        let set = |s: &mut Snapshot, id: &str, ac, n| {
            let k = Setting::Processor { plan: s.power.plan.clone(), id: id.into(), ac };
            s.settings.retain(|(x, _)| *x != k);
            s.settings.push((k, Value::Dword(n)));
        };
        assert_eq!(sample::run("processor_settings", &s)[0].severity, Severity::Fine);
        set(&mut s, MAX_STATE, false, 60);
        let f = &sample::run("processor_settings", &s)[0];
        assert!(f.severity == Severity::Fine && f.fix == Fix::None && f.title.contains("battery only"));
        set(&mut s, MAX_STATE, true, 99);
        set(&mut s, BOOST, true, 0);
        set(&mut s, MAX_MHZ, true, 3000);
        let f = &sample::run("processor_settings", &s)[0];
        let Fix::OneClick { changes, .. } = &f.fix else { panic!("{f:?}") };
        let got: Vec<_> = changes.iter().map(|c| (c.old_text.as_str(), c.new_text.as_str())).collect();
        assert_eq!(got, [("off", "on"), ("99%", "100%"), ("3000 MHz", "no limit")], "the preview shows both numbers");
        assert!(changes.iter().all(|c| matches!(c.setting, Setting::Processor { ac: true, .. })));
        s.settings.clear();
        assert_eq!(sample::run("processor_settings", &s)[0].severity, Severity::Skipped);
    }
}
