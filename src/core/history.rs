//! What changed over time, and what it did.

use super::bench::{Bench, compare};
use super::changes::{Kind, Log, State};
use super::fmt::{dec, size};
use super::paths::{Paths, read_lines};
use super::scan::ScanLine;

pub struct History {
    pub scans: Vec<ScanLine>,
    pub benches: Vec<Bench>,
}

impl History {
    pub fn load(paths: &Paths) -> Self {
        History { scans: read_lines(&paths.scans()), benches: read_lines(&paths.benches()) }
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
                let effect = if setting.affects_speed() { measured(benches, r.time) } else { String::new() };
                (format!("{label}: {new_text}"), effect)
            }
            Kind::Files { label, bytes, .. } | Kind::Permanent { label, bytes } => {
                (format!("Cleaned {label}"), format!("{} freed", size(*bytes)))
            }
            _ => continue,
        };
        out.push(Notable { time: r.time, what, effect });
    }
    out.reverse();
    out
}

/// The clearest difference between the last run before a moment and the first one after it.
fn measured(benches: &[Bench], at: i64) -> String {
    let before = benches.iter().rev().find(|b| b.time <= at);
    let after = benches.iter().find(|b| b.time > at);
    let (Some(b), Some(a)) = (before, after) else { return "not measured".into() };
    let c = compare(b, a);
    if !c.differs.is_empty() {
        return "runs not comparable".into();
    }
    c.largest().map_or("no measurable change".into(), |l| format!("{} {}", l.0.title().to_lowercase(), percent(l.3)))
}

/// "+17.5%"
pub fn percent(v: f64) -> String {
    format!("{}{}%", if v >= 0.0 { "+" } else { "-" }, dec((v * 100.0).abs(), 1))
}

/// The most recent change that took effect between two benchmark runs, as the likely cause.
pub fn cause(log: &Log, from: i64, to: i64) -> Option<(String, i64)> {
    log.changes()
        .into_iter()
        .rev()
        .find(|(r, s)| {
            *s == State::Active
                && matches!(&r.kind, Kind::Setting { setting, .. } if setting.affects_speed())
                && (from..=to).contains(&r.time)
        })
        .map(|(r, _)| (r.label().to_string(), r.time))
}

/// The scan that best stands for "last week": the newest one at least five days older.
pub fn last_week(scans: &[ScanLine], now: i64) -> Option<&ScanLine> {
    scans.iter().rev().find(|s| now - s.time > 5 * 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bench::Part;
    use crate::core::settings::{Setting, Value};

    fn bench(time: i64, v: f64) -> Bench {
        Bench { time, parts: vec![(Part::MemBandwidth, v)], on_ac: true, plan: "".into(), mode: "".into(), temp_c: None, gpu_way: 1 }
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
        l.add(20, "f", Kind::Permanent { label: "Recycle Bin".into(), bytes: 2 << 30 }).unwrap();
        let undone = l.add(30, "f", set("Other")).unwrap();
        l.add(31, "f", Kind::Undone { of: undone }).unwrap();
        let b = [bench(1, 71.0), bench(10, 83.4)];
        let n = notable(&l, &b);
        assert_eq!(n.len(), 2);
        assert_eq!((n[0].what.as_str(), n[0].effect.as_str()), ("Cleaned Recycle Bin", "2.0 GB freed"));
        assert_eq!((n[1].what.as_str(), n[1].effect.as_str()), ("Power mode: b", "memory bandwidth +17.5%"));
        assert_eq!(cause(&l, 1, 10).unwrap().0, "Power mode");
        assert_eq!(cause(&l, 6, 40), None);
        let refresh = Kind::Setting {
            label: "Refresh rate".into(),
            setting: Setting::Refresh { device: "x".into() },
            old: Value::Absent,
            new: Value::Absent,
            old_text: "a".into(),
            new_text: "b".into(),
        };
        l.add(9, "f", refresh).unwrap();
        assert_eq!(cause(&l, 6, 40), None);
        assert_eq!(notable(&l, &b)[0].effect, "");
        assert_eq!(measured(&b, 50), "not measured");
    }
}
