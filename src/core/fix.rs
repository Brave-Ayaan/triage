//! Applies and undoes changes. One engine for every fix, because every fix is a list of settings.

use super::changes::{Kind, Log, Record};
use super::delete::{self, Guard, UndoArea};
use super::model::Change;
use super::settings::{Setting, System, Value};
use crate::cleaner::{Item, Method, RuleInfo};
use crate::win;
use std::path::PathBuf;

/// The result of one step, ready to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub label: String,
    pub ok: bool,
    /// What went wrong and what to do, or a short confirmation.
    pub message: String,
    pub bytes: u64,
}

impl Outcome {
    pub fn ok(label: &str, message: impl Into<String>, bytes: u64) -> Self {
        Outcome { label: label.into(), ok: true, message: message.into(), bytes }
    }
    pub fn err(label: &str, message: impl Into<String>) -> Self {
        Outcome { label: label.into(), ok: false, message: message.into(), bytes: 0 }
    }
}

/// Logs a setting change. Called before writing, so a crash can never lose the old value.
pub fn log_setting(sys: &dyn System, log: &mut Log, fix: &str, c: &Change, now: i64) -> Result<u32, String> {
    let old = sys.read(&c.setting)?;
    log.add(
        now,
        fix,
        Kind::Setting {
            label: c.label.clone(),
            setting: c.setting.clone(),
            old,
            new: c.new.clone(),
            old_text: c.old_text.clone(),
            new_text: c.new_text.clone(),
        },
    )
}

/// Changes one setting that needs no admin rights.
pub fn apply(sys: &mut dyn System, log: &mut Log, fix: &str, c: &Change, now: i64) -> Outcome {
    let id = match log_setting(sys, log, fix, c, now) {
        Ok(id) => id,
        Err(e) => return Outcome::err(&c.label, format!("could not start: {e}")),
    };
    match sys.write(&c.setting, &c.new) {
        Ok(()) => Outcome::ok(&c.label, format!("{} → {}", c.old_text, c.new_text), 0),
        Err(e) => {
            let _ = log.add(now, fix, Kind::Failed { of: id, error: e.clone() });
            Outcome::err(&c.label, e)
        }
    }
}

/// What undoing a record takes.
pub enum Undo {
    Set(Setting, Value),
    Restore { batch: String, elevated: bool },
}

pub fn undo_step(r: &Record) -> Option<Undo> {
    match &r.kind {
        Kind::Setting { setting, old, .. } => Some(Undo::Set(setting.clone(), old.clone())),
        Kind::Files { batch, elevated, .. } => Some(Undo::Restore { batch: batch.clone(), elevated: *elevated }),
        _ => None,
    }
}

/// Reverses one record that needs no admin rights.
pub fn undo(sys: &mut dyn System, area: &UndoArea, log: &mut Log, id: u32, now: i64) -> Outcome {
    let Some(r) = log.get(id).cloned() else { return Outcome::err("undo", format!("there is no change {id}")) };
    let label = r.label().to_string();
    if !log.active().contains(&id) {
        return Outcome::err(&label, "it was already undone, or cannot be undone");
    }
    let result = match undo_step(&r) {
        Some(Undo::Set(s, old)) => sys.write(&s, &old).map(|_| "put back".to_string()),
        Some(Undo::Restore { batch, .. }) => match area.restore(&batch) {
            (0, bad) if bad.is_empty() => Err("the files are no longer in the undo area".into()),
            (n, bad) if bad.is_empty() => Ok(format!("{} restored", super::fmt::count(n as u64, "item"))),
            (n, bad) => Err(format!("{n} restored, {} left in the undo area. First problem: {}", bad.len(), bad[0])),
        },
        None => Err("this cannot be undone".into()),
    };
    match result {
        Ok(m) => {
            let _ = log.add(now, &r.fix, Kind::Undone { of: id });
            Outcome::ok(&label, m, 0)
        }
        Err(e) => Outcome::err(&label, e),
    }
}

/// Moves one rule's items to the undo area. Returns (count, bytes, problems).
pub fn move_items(
    area: &UndoArea,
    guard: &Guard,
    batch: &str,
    items: &[(PathBuf, PathBuf, u64)],
    step: &mut dyn FnMut(u64) -> bool,
) -> (u32, u64, Vec<String>) {
    let (mut n, mut bytes, mut bad) = (0, 0, Vec::new());
    for (within, path, size) in items {
        match area.take(guard, batch, within, path, *size) {
            Ok(_) => {
                n += 1;
                bytes += size;
            }
            Err(e) => bad.push(format!("{}: {e}", path.display())),
        }
        if !step(bytes) {
            break;
        }
    }
    (n, bytes, bad)
}

pub fn move_message(n: u32, bad: &[String]) -> String {
    match bad.len() {
        0 => format!("{} moved to the undo area", super::fmt::count(n as u64, "item")),
        b => format!("{} moved, {b} skipped (usually because they are in use)", super::fmt::count(n as u64, "item")),
    }
}

/// Runs Windows' own cleanup tools. These are permanent.
pub fn run_command(m: Method) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut c = match m {
        Method::Move => return Err("this rule moves files".into()),
        Method::RecycleBin => return delete::empty_recycle_bin(),
        Method::Dism => {
            let mut c = Command::new(win::shell::system_exe("dism.exe"));
            c.args(["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/Quiet", "/NoRestart"]);
            c
        }
        Method::DeliveryOptimization => {
            let mut c = Command::new(win::shell::system_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
            c.args(["-NoProfile", "-NonInteractive", "-Command", "Delete-DeliveryOptimizationCache -Force"]);
            c
        }
    };
    let s = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| e.to_string())?;
    if s.success() { Ok(()) } else { Err(format!("Windows' cleanup tool stopped with {s}")) }
}

/// Cleans one rule that needs no admin rights, and logs it.
pub fn clean(
    area: &UndoArea,
    guard: &Guard,
    log: &mut Log,
    info: &RuleInfo,
    items: &[Item],
    now: i64,
    step: &mut dyn FnMut(u64) -> bool,
) -> Outcome {
    let fix = "clean";
    if info.method != Method::Move {
        let bytes = items.iter().map(|i| i.bytes).sum();
        return match run_command(info.method) {
            Ok(()) => {
                let _ = log.add(now, fix, Kind::Permanent { label: info.name.into(), bytes });
                Outcome::ok(info.name, "done, permanently", bytes)
            }
            Err(e) => Outcome::err(info.name, e),
        };
    }
    let batch = delete::new_batch(now);
    let list: Vec<_> = items.iter().map(|i| (i.within.clone(), i.path.clone(), i.bytes)).collect();
    // The files wait in the undo area, whose manifest is written before each move. The log line
    // follows with the final numbers.
    let (n, bytes, bad) = move_items(area, guard, &batch, &list, step);
    if n > 0 {
        let kind = Kind::Files { label: info.name.into(), batch, count: n, bytes, elevated: false };
        if let Err(e) = log.add(now, fix, kind) {
            return Outcome { label: info.name.into(), ok: false, message: e, bytes };
        }
    }
    let ok = n > 0 || bad.is_empty();
    let message = if ok { move_message(n, &bad) } else { format!("nothing moved. {}", bad[0]) };
    Outcome { label: info.name.into(), ok, message, bytes }
}

/// Empties undo batches older than the limit. Runs when Triage opens or cleans, since nothing of it
/// runs in the background.
pub fn purge_expired(area: &UndoArea, log: &mut Log, days: u32, now: i64) {
    let known = |b: &str| log.records.iter().any(|r| matches!(&r.kind, Kind::Files { batch, .. } if batch == b));
    // A batch this log does not know is from a crash or from another copy of Triage: wait longer.
    let old = area.expired(days.max(30), now);
    let gone: Vec<_> = area.expired(days, now).into_iter().filter(|b| known(b) || old.contains(b)).collect();
    for b in gone {
        purge(area, log, &b, now);
    }
}

/// Deletes one batch for good and notes it in the log.
pub fn purge(area: &UndoArea, log: &mut Log, batch: &str, now: i64) -> Outcome {
    let bytes = area.size(batch);
    if let Err(e) = area.purge(batch) {
        return Outcome::err("undo area", e);
    }
    note_purged(log, batch, now);
    Outcome::ok("undo area", "space freed", bytes)
}

pub fn note_purged(log: &mut Log, batch: &str, now: i64) {
    let of = log.records.iter().find(|r| matches!(&r.kind, Kind::Files { batch: b, .. } if b == batch)).map(|r| r.id);
    if let Some(of) = of {
        let _ = log.add(now, "undo area", Kind::Purged { of });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::{self, Ctx};
    use crate::core::config::Config;
    use crate::core::model::{Fix, checks};
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;

    fn log(t: &TempDir) -> Log {
        Log::open(t.path().join("changes.jsonl"), "s".into())
    }

    fn change(new: u32) -> Change {
        Change { label: "x".into(), setting: Setting::PowerPlan, new: Value::Dword(new), new_text: "b".into(), old_text: "a".into() }
    }

    #[test]
    fn apply_then_undo_restores_even_a_missing_value() {
        let t = TempDir::new();
        let (mut sys, mut l) = (MockSystem::default(), log(&t));
        let before = sys.clone();
        assert!(apply(&mut sys, &mut l, "f", &change(1), 1).ok);
        assert!(apply(&mut sys, &mut l, "f", &change(2), 2).ok);
        assert_eq!(sys.values[&Setting::PowerPlan], Value::Dword(2));
        let area = UndoArea { root: t.path().join("undo"), other_drives: false };
        for id in l.active() {
            assert!(undo(&mut sys, &area, &mut l, id, 3).ok);
        }
        assert_eq!(sys, before);
        assert!(!undo(&mut sys, &area, &mut l, 1, 4).ok, "only once");
    }

    #[test]
    fn a_failed_write_is_logged_and_not_undoable() {
        let t = TempDir::new();
        let mut sys = MockSystem { broken: vec![Setting::PowerPlan], ..Default::default() };
        let mut l = log(&t);
        let o = apply(&mut sys, &mut l, "f", &change(1), 1);
        assert!(!o.ok && o.message.contains("denied"));
        assert!(l.active().is_empty());
    }

    /// Runs every one-click fix any check can offer on the sample PC, then undoes it.
    #[test]
    fn every_fix_applies_and_undoes() {
        let t = TempDir::new();
        let (plugged, cfg) = (crate::core::sample::troubled(), Config::default());
        let mut battery = plugged.clone();
        battery.power.on_ac = false;
        battery.pc.build = 19045; // Windows 10 has one switch that 11 lacks.
        let mut tried = Vec::new();
        for (c, snap) in checks().into_iter().flat_map(|c| [(c, &plugged), (c, &battery)]) {
            for f in c.run(snap, &cfg) {
                let Fix::OneClick { changes, .. } = f.fix else { continue };
                assert!(!changes.is_empty(), "{} offers an empty fix", f.check);
                let mut sys = MockSystem::default();
                for (s, v) in &snap.settings {
                    sys.write(s, v).unwrap();
                }
                for ch in &changes {
                    // Give settings that always exist on a real PC a starting value.
                    if !sys.values.contains_key(&ch.setting) && !matches!(ch.setting, Setting::Reg { .. }) {
                        sys.write(&ch.setting, &Value::Text("start".into())).unwrap();
                    }
                }
                let before = sys.clone();
                let mut l = Log::open(t.path().join(format!("{}.jsonl", tried.len())), "s".into());
                for ch in &changes {
                    assert!(ch.old_text != ch.new_text, "{}: {} does nothing", f.check, ch.label);
                    assert!(apply(&mut sys, &mut l, &f.title, ch, 1).ok);
                    assert_eq!(sys.read(&ch.setting).unwrap(), ch.new);
                }
                assert_ne!(sys, before, "{} changed nothing", f.check);
                let area = UndoArea { root: t.path().join("undo"), other_drives: false };
                for id in l.active() {
                    assert!(undo(&mut sys, &area, &mut l, id, 2).ok);
                }
                assert_eq!(sys, before, "undo of {} is not exact", f.check);
                tried.push(f.check);
            }
        }
        // Every check whose documentation promises a one-click fix must have been tried.
        for c in checks().iter().filter(|c| c.info().fix.starts_with("One click")) {
            assert!(tried.iter().any(|x| x == c.info().id), "{} was not exercised", c.info().id);
        }
    }

    #[test]
    fn clean_logs_and_restores() {
        let t = TempDir::new();
        let f = t.file(r"home\AppData\Local\Temp\a.tmp", 2048);
        let ctx = Ctx::test(t.path());
        let area = UndoArea { root: t.path().join("undo"), other_drives: false };
        let r = cleaner::rule("temp_files").unwrap();
        // The rule leaves files from the last day alone.
        crate::testutil::age(&f, 3);
        let items = r.find(&ctx);
        let mut l = log(&t);
        let o = clean(&area, &Guard::default(), &mut l, r.info(), &items, 5, &mut |_| true);
        assert!(o.ok && o.bytes == 2048 && !f.exists(), "{o:?}");
        let id = l.active()[0];
        assert!(undo(&mut MockSystem::default(), &area, &mut l, id, 6).ok);
        assert!(f.exists());
        // Clean again, let it expire, and undo is no longer offered.
        clean(&area, &Guard::default(), &mut l, r.info(), &items, 7, &mut |_| true);
        purge_expired(&area, &mut l, 7, 8 + 8 * 86_400);
        assert!(l.active().is_empty());
    }
}
