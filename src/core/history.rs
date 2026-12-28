//! What changed over time, and what it did.

use super::bench::{Bench, Comparison, compare};
use super::changes::{Kind, Log, Record, State};
use super::fmt::{dec, size};
use super::mark::Mark;
use super::paths::{Paths, read_lines};
use super::scan::ScanLine;
use super::settings::Setting;

pub struct History {
    pub scans: Vec<ScanLine>,
    pub benches: Vec<Bench>,
    pub marks: Vec<Mark>,
}

impl History {
    pub fn load(paths: &Paths) -> Self {
        History { scans: read_lines(&paths.scans()), benches: read_lines(&paths.benches()), marks: read_lines(&paths.marks()) }
    }
}

#[derive(Debug, PartialEq)]
pub struct Notable {
    pub time: i64,
    pub what: String,
    pub effect: String,
}

/// Changes that are still in place, newest first, with their measured effect when a benchmark
/// ran on both sides.
pub fn notable(log: &Log, benches: &[Bench]) -> Vec<Notable> {
    let mut out: Vec<Notable> = Vec::new();
    for (r, state) in log.changes() {
        if !matches!(state, State::Active | State::Final) {
            continue;
        }
        let (what, effect) = match &r.kind {
            Kind::Setting { label, new_text, setting, .. } => {
                let effect = if setting.affects_speed() { measured(log, benches, r.time, setting) } else { String::new() };
                (format!("{label}: {new_text}"), effect)
            }
            // Moving files frees nothing until the undo area is emptied.
            Kind::Files { label, bytes, .. } if state == State::Active => {
                (format!("Cleaned {label}"), format!("{} in the undo area", size(*bytes)))
            }
            Kind::Files { label, bytes, .. } | Kind::Permanent { label, bytes } => {
                (format!("Cleaned {label}"), format!("{} freed", size(*bytes)))
            }
            Kind::Packed { label, bytes, .. } => (label.clone(), format!("{} saved", size(*bytes))),
            _ => continue,
        };
        out.push(Notable { time: r.time, what, effect });
    }
    out.reverse();
    out
}

/// Settings written or undone after `from`, up to `to`.
fn between(log: &Log, from: i64, to: i64) -> impl Iterator<Item = (&Record, &Setting)> {
    log.records.iter().filter(move |r| from < r.time && r.time <= to).filter_map(|r| {
        let what = if let Kind::Undone { of } = r.kind { log.get(of)? } else { r };
        if let Kind::Setting { setting, .. } = &what.kind { Some((what, setting)) } else { None }
    })
}

/// Compares two runs, knowing what Triage changed between them.
pub fn versus(log: &Log, old: &Bench, new: &Bench) -> Comparison {
    compare(old, new, between(log, old.time, new.time).any(|(_, s)| s.is_power()))
}

/// The clearest difference between the last run before a change and the first one after it.
fn measured(log: &Log, benches: &[Bench], at: i64, setting: &Setting) -> String {
    let before = benches.iter().rev().find(|b| b.time <= at);
    let after = benches.iter().find(|b| b.time > at && (!setting.needs_restart() || b.boot > at));
    let (Some(b), Some(a)) = (before, after) else {
        return if setting.needs_restart() { "not measured since a restart" } else { "not measured" }.into();
    };
    let c = versus(log, b, a);
    if !c.differs.is_empty() {
        return "runs not comparable".into();
    }
    let others: std::collections::HashSet<_> =
        between(log, b.time, a.time).map(|x| x.1).filter(|s| s.affects_speed() && *s != setting).collect();
    let mut s = c.largest().map_or("no measurable change".into(), |l| format!("{} {}", l.0.title().to_lowercase(), percent(l.3)));
    if !others.is_empty() {
        s += &format!(", together with {}", super::fmt::count(others.len() as u64, "other change"));
    }
    s
}

/// "+17.5%"
pub fn percent(v: f64) -> String {
    format!("{}{}%", if v >= 0.0 { "+" } else { "-" }, dec((v * 100.0).abs(), 1))
}

/// The most recent change that took effect between two benchmark runs, as the likely cause.
pub fn cause(log: &Log, old: &Bench, new: &Bench) -> Option<(String, i64)> {
    log.changes()
        .into_iter()
        .rev()
        .find(|(r, s)| {
            *s == State::Active
                && (old.time..=new.time).contains(&r.time)
                && matches!(&r.kind, Kind::Setting { setting, .. }
                    if setting.affects_speed() && (!setting.needs_restart() || new.boot > r.time))
        })
        .map(|(r, _)| (r.label().to_string(), r.time))
}

/// The scan that best stands for "last week": the newest one at least five days older. Of the same
/// kind, because a quick scan cannot find what a full one does.
pub fn last_week(scans: &[ScanLine], now: i64, quick: bool) -> Option<&ScanLine> {
    scans.iter().rev().find(|s| s.quick == quick && now - s.time > 5 * 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bench::Part;
    use crate::core::settings::Value;

    fn bench(time: i64, v: f64) -> Bench {
        let plan = if time < 5 { "a" } else { "b" }.to_string();
        Bench {
            time,
            parts: vec![(Part::MemBandwidth, v)],
            on_ac: true,
            mode: plan.clone(),
            plan,
            temp_c: None,
            gpu_way: 1,
            heat: None,
            boot: 0,
            skipped: vec![],
        }
    }

    #[test]
    fn links_a_change_to_its_effect() {
        let t = crate::testutil::TempDir::new();
        let mut l = Log::open(t.path().join("c"), "s".into());
        let set = |label: &str| Kind::Setting {
            label: label.into(),
            setting: Setting::PowerPlan,
            old: Value::Absent,
            new: Value::Absent,
            old_text: "a".into(),
            new_text: "b".into(),
        };
        l.add(5, "f", set("Power mode")).unwrap();
        let batch = "b".to_string();
        l.add(19, "f", Kind::Files { label: "Temp".into(), batch, count: 1, bytes: 1 << 30, elevated: false }).unwrap();
        l.add(20, "f", Kind::Permanent { label: "Recycle Bin".into(), bytes: 2 << 30 }).unwrap();
        let undone = l.add(30, "f", set("Other")).unwrap();
        l.add(31, "f", Kind::Undone { of: undone }).unwrap();
        let b = [bench(1, 71.0), bench(10, 83.4)];
        let n = notable(&l, &b);
        assert_eq!(n.len(), 3);
        assert_eq!((n[0].what.as_str(), n[0].effect.as_str()), ("Cleaned Recycle Bin", "2.0 GB freed"));
        assert_eq!(n[1].effect, "1.0 GB in the undo area", "its space is not back yet");
        assert_eq!((n[2].what.as_str(), n[2].effect.as_str()), ("Power mode: b", "memory bandwidth +17.5%"));
        assert_eq!(cause(&l, &b[0], &b[1]).unwrap().0, "Power mode");
        assert_eq!(cause(&l, &bench(6, 1.0), &bench(40, 1.0)), None);
        let refresh = Kind::Setting {
            label: "Refresh rate".into(),
            setting: Setting::Refresh { device: "x".into() },
            old: Value::Absent,
            new: Value::Absent,
            old_text: "a".into(),
            new_text: "b".into(),
        };
        l.add(9, "f", refresh).unwrap();
        assert_eq!(cause(&l, &bench(6, 1.0), &bench(40, 1.0)), None);
        assert_eq!(notable(&l, &b)[0].effect, "");
        assert_eq!(measured(&l, &b, 50, &Setting::PowerPlan), "not measured");
        // Graphics scheduling only works after a restart, and then shares the credit.
        let hags = Setting::machine(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode");
        let kind = Kind::Setting {
            label: "Scheduling".into(),
            setting: hags.clone(),
            old: Value::Absent,
            new: Value::Dword(2),
            old_text: "a".into(),
            new_text: "b".into(),
        };
        l.add(8, "f", kind).unwrap();
        assert_eq!(measured(&l, &b, 8, &hags), "not measured since a restart");
        let after = [bench(1, 71.0), Bench { boot: 9, ..bench(10, 83.4) }];
        assert_eq!(measured(&l, &after, 8, &hags), "memory bandwidth +17.5%, together with 1 other change");
    }
}
