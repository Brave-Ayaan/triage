//! Applies and undoes changes. One engine for every fix, because every fix is a list of settings.

use super::changes::{Kind, Log, Record};
use super::delete::{self, Guard, UndoArea};
use super::investigate::edit;
use super::model::Change;
use super::settings::{Setting, System, Value};
use crate::cleaner::{Item, Method, RuleInfo};
use crate::win;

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

/// Adds a line to the log after something happened. If that fails the user is told, because the
/// list of changes is then out of date.
pub fn note(log: &mut Log, fix: &str, kind: Kind, o: &mut Outcome) {
    noted(log.add(win::now(), fix, kind), o);
}

pub fn noted<T>(r: Result<T, String>, o: &mut Outcome) {
    if let Err(e) = r {
        o.message = format!("{}. The list of changes could not be updated: {e}", o.message);
    }
}

/// Changes one setting that needs no admin rights.
pub fn apply(sys: &mut dyn System, log: &mut Log, fix: &str, c: &Change, now: i64) -> Outcome {
    if sys.read(&c.setting).is_ok_and(|v| v == c.new) {
        return Outcome::ok(&c.label, format!("already {}", c.new_text), 0);
    }
    // The line may have another number than the one in the preview.
    if let (Setting::Line { .. }, Ok(Value::Text(old)), Value::Text(new)) = (&c.setting, sys.read(&c.setting), &c.new)
        && edit::numbers(&old, new).is_none_or(|n| n.0 != c.old_text)
    {
        return Outcome::err(&c.label, "the file changed since the preview, so it was left alone");
    }
    let id = match log_setting(sys, log, fix, c, now) {
        Ok(id) => id,
        Err(e) => return Outcome::err(&c.label, format!("could not start: {e}")),
    };
    match sys.write(&c.setting, &c.new) {
        Ok(()) => Outcome::ok(&c.label, format!("{} → {}", c.old_text, c.new_text), 0),
        Err(e) => {
            let mut o = Outcome::err(&c.label, &e);
            noted(log.add(now, fix, Kind::Failed { of: id, error: e }), &mut o);
            o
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

/// Whether undoing a record would do harm: a newer change of the same setting is still active, or
/// something else changed it since. `Ok(Some(why))` means there is nothing left to write.
pub fn undo_check(sys: &dyn System, log: &Log, r: &Record) -> Result<Option<String>, String> {
    let Kind::Setting { setting, old, new, .. } = &r.kind else { return Ok(None) };
    if let Some(n) = log.newer_same(r.id).first() {
        return Err(format!("change {n} set the same thing later. Undo that one first"));
    }
    // A scene ends as a whole. What the user set by hand meanwhile must not keep it on for good.
    let scene = r.fix.starts_with(super::scene::TITLE);
    let now = match sys.read(setting) {
        Err(e) if scene => return Ok(Some(format!("left as it is, because it cannot be read now: {e}"))),
        r => r?,
    };
    if now != *new && now != *old {
        return if scene {
            Ok(Some(format!("left at {now}, because it was changed again since")))
        } else {
            Err(format!("it was changed again since, to {now}, so Triage left it alone"))
        };
    }
    Ok((now == *old && now != *new).then(|| "was already back".into()))
}

/// Reverses one record that needs no admin rights.
pub fn undo(sys: &mut dyn System, area: &UndoArea, log: &mut Log, id: u32, now: i64) -> Outcome {
    let Some(r) = log.get(id).cloned() else { return Outcome::err("undo", format!("there is no change {id}")) };
    let label = r.label().to_string();
    if !log.active().contains(&id) {
        return Outcome::err(&label, "it was already undone, or cannot be undone");
    }
    let result = match undo_step(&r) {
        Some(Undo::Set(s, old)) => match undo_check(sys, log, &r) {
            Ok(Some(why)) => Ok(why),
            Ok(None) => sys.write(&s, &old).map(|_| match sys.keep(&s) {
                Ok(()) => "put back".to_string(),
                Err(e) => format!("put back until you sign out. It could not be saved: {e}"),
            }),
            Err(e) => Err(e),
        },
        Some(Undo::Restore { batch, .. }) => match area.restore(&batch) {
            (0, bad) if bad.is_empty() => Err(MISSING.into()),
            (n, bad) if bad.is_empty() => Ok(format!("{} restored", super::fmt::count(n as u64, "item"))),
            (n, bad) => Err(format!("{n} restored, {} left in the undo area. First problem: {}", bad.len(), bad[0])),
        },
        None => Err("this cannot be undone".into()),
    };
    match result {
        Ok(m) => {
            let mut o = Outcome::ok(&label, m, 0);
            noted(log.add(now, &r.fix, Kind::Undone { of: id }), &mut o);
            o
        }
        Err(e) => Outcome::err(&label, e),
    }
}

/// Shown when a batch cannot be found.
pub const MISSING: &str =
    "the files are not in the undo area. If they were on an external drive, connect it and try again. They may also be back already";

/// Moves one rule's items to the undo area. Returns (count, bytes, problems).
pub fn move_items(
    area: &UndoArea,
    guard: &Guard,
    info: &RuleInfo,
    batch: &str,
    items: &[Item],
    step: &mut dyn FnMut(u64) -> bool,
) -> (u32, u64, Vec<String>) {
    let (mut n, mut bytes, mut bad) = (0, 0, Vec::new());
    for i in items {
        if !step(bytes) {
            break;
        }
        match i.recheck(info).and_then(|now| area.take(guard, batch, &i.within, &i.path, now).map(|_| now)) {
            Ok(now) => {
                n += 1;
                bytes += now;
            }
            Err(e) => bad.push(format!("{}: {e}", i.path.display())),
        }
    }
    step(bytes);
    (n, bytes, bad)
}

pub fn move_message(n: u32, bad: &[String]) -> String {
    match bad.len() {
        0 => format!("{} moved to the undo area", super::fmt::count(n as u64, "item")),
        b => format!("{} moved, {b} skipped. First: {}", super::fmt::count(n as u64, "item"), bad[0]),
    }
}

/// Runs Windows' own cleanup tools. These are permanent.
pub fn run_command(m: Method) -> Result<(), String> {
    use std::process::Stdio;
    let mut c = match m {
        Method::Move => return Err("this rule moves files".into()),
        Method::RecycleBin => return delete::empty_recycle_bin(),
        Method::Dism => {
            let mut c = win::shell::clean_command("dism.exe");
            c.args(["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/Quiet", "/NoRestart"]);
            let dir = private_temp()?;
            c.env("TEMP", &dir).env("TMP", &dir);
            c
        }
        Method::DeliveryOptimization => {
            let mut c = win::shell::clean_command(r"WindowsPowerShell\v1.0\powershell.exe");
            // PowerShell looks for modules in the user's own folder first. Here it may only look in
            // System32, or any program could plant a module that then runs as administrator.
            c.env("PSModulePath", win::shell::system_exe(r"WindowsPowerShell\v1.0\Modules"));
            c.args(["-NoProfile", "-NonInteractive", "-Command", r"DeliveryOptimization\Delete-DeliveryOptimizationCache -Force"]);
            let dir = private_temp()?;
            c.env("TEMP", &dir).env("TMP", &dir);
            c
        }
    };
    let s = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| e.to_string())?;
    // 3010: done, and a restart finishes it.
    if s.success() || s.code() == Some(3010) { Ok(()) } else { Err(format!("Windows' cleanup tool stopped with {s}")) }
}

/// A temp folder for tools that run as administrator. Nobody else can write to it.
pub fn private_temp() -> Result<std::path::PathBuf, String> {
    let dir = super::paths::admin_root().join("tmp");
    win::security::admin_dir(&super::paths::admin_root(), true)?;
    win::security::admin_dir(&dir, false)?;
    Ok(dir)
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
                let mut o = Outcome::ok(info.name, "done, permanently", bytes);
                noted(log.add(now, fix, Kind::Permanent { label: info.name.into(), bytes }), &mut o);
                o
            }
            Err(e) => Outcome::err(info.name, e),
        };
    }
    let batch = delete::new_batch(now);
    // Logged before the first move, so undo works even if Triage stops in the middle.
    let id = match announce(log, info, &batch, items, false, now) {
        Ok(id) => id,
        Err(e) => return Outcome::err(info.name, e),
    };
    let (n, bytes, bad) = move_items(area, guard, info, &batch, items, step);
    let ok = n > 0 || bad.is_empty();
    let message = if ok { move_message(n, &bad) } else { format!("nothing moved. {}", bad[0]) };
    let mut o = Outcome { label: info.name.into(), ok, message, bytes };
    settle(log, id, n, bytes, now, &mut o);
    o
}

/// Writes down which files are about to move.
pub fn announce(log: &mut Log, info: &RuleInfo, batch: &str, items: &[Item], elevated: bool, now: i64) -> Result<u32, String> {
    let bytes = items.iter().map(|i| i.bytes).sum();
    let kind = Kind::Files { label: info.name.into(), batch: batch.into(), count: items.len() as u32, bytes, elevated };
    log.add(now, "clean", kind)
}

/// Corrects the numbers once the move is over.
pub fn settle(log: &mut Log, of: u32, count: u32, bytes: u64, now: i64, o: &mut Outcome) {
    let kind = if count == 0 { Kind::Failed { of, error: "nothing moved".into() } } else { Kind::Moved { of, count, bytes } };
    noted(log.add(now, "clean", kind), o);
}

/// Empties undo batches older than the limit. Runs when Triage opens or cleans, since the
/// watcher, the only part in the background, never deletes.
pub fn purge_expired(area: &UndoArea, log: &mut Log, days: u32, now: i64) {
    let known = |log: &Log, b: &str| log.records.iter().any(|r| matches!(&r.kind, Kind::Files { batch, .. } if batch == b));
    // Files a crash left without a log line get one, so they can be undone like any other.
    for (batch, count, bytes) in area.batches() {
        if !known(log, &batch) {
            let label = "Files from an interrupted clean".into();
            let _ = log.add(now, "clean", Kind::Files { label, batch, count, bytes, elevated: false });
        }
    }
    // Unknown batches on other drives belong to another copy of Triage, so they are left alone.
    let gone: Vec<_> = area.expired(days, now).into_iter().filter(|b| known(log, b)).collect();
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
    let mut o = Outcome::ok("undo area", "space freed", bytes);
    noted(note_purged(log, batch, now), &mut o);
    o
}

pub fn note_purged(log: &mut Log, batch: &str, now: i64) -> Result<(), String> {
    let of = log.records.iter().find(|r| matches!(&r.kind, Kind::Files { batch: b, .. } if b == batch)).map(|r| r.id);
    if let Some(of) = of {
        log.add(now, "undo area", Kind::Purged { of })?;
    }
    Ok(())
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
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
        for id in l.active() {
            assert!(undo(&mut sys, &area, &mut l, id, 3).ok);
        }
        assert_eq!(sys, before);
        assert!(!undo(&mut sys, &area, &mut l, 1, 4).ok, "only once");
    }

    #[test]
    fn undo_never_writes_a_wrong_value() {
        let t = TempDir::new();
        let (mut sys, mut l) = (MockSystem::default(), log(&t));
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
        sys.write(&Setting::PowerPlan, &Value::Dword(1)).unwrap();
        apply(&mut sys, &mut l, "f", &change(0), 1);
        apply(&mut sys, &mut l, "f", &change(1), 2);
        assert!(undo(&mut sys, &area, &mut l, 1, 3).message.contains("change 2"));
        assert!(undo(&mut sys, &area, &mut l, 2, 3).ok && undo(&mut sys, &area, &mut l, 1, 3).ok);
        assert_eq!(sys.values[&Setting::PowerPlan], Value::Dword(1));
        // The user picked something else after the fix.
        apply(&mut sys, &mut l, "f", &change(5), 4);
        let id = l.active()[0];
        sys.write(&Setting::PowerPlan, &Value::Dword(77)).unwrap();
        assert!(!undo(&mut sys, &area, &mut l, id, 5).ok);
        assert_eq!(sys.values[&Setting::PowerPlan], Value::Dword(77));
        // Already back to the old value: nothing to write, and it counts as undone.
        sys.write(&Setting::PowerPlan, &Value::Dword(1)).unwrap();
        assert!(undo(&mut sys, &area, &mut l, id, 6).ok && l.active().is_empty());
    }

    /// Triage dies in the middle of a clean: everything that moved can still be undone.
    #[test]
    fn an_interrupted_clean_can_be_undone() {
        let t = TempDir::new();
        let files: Vec<_> = ["a", "b"].iter().map(|n| t.file(&format!(r"home\AppData\Local\Temp\{n}.tmp"), 9)).collect();
        files.iter().for_each(|f| crate::testutil::age(f, 3));
        let r = cleaner::rule("temp_files").unwrap();
        let items = r.find(&Ctx::test(t.path()));
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
        let dead = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            clean(&area, &Guard::default(), &mut log(&t), r.info(), &items, 5, &mut |b| if b > 0 { panic!("killed") } else { true })
        }));
        assert!(dead.is_err() && files.iter().filter(|f| f.exists()).count() == 1);
        let mut l = log(&t);
        let id = l.active()[0];
        assert!(undo(&mut MockSystem::default(), &area, &mut l, id, 6).ok);
        assert!(files.iter().all(|f| f.exists()));
        // Without its log line the batch is found again.
        clean(&area, &Guard::default(), &mut log(&t), r.info(), &items, 5, &mut |_| true);
        std::fs::remove_file(t.path().join("changes.jsonl")).unwrap();
        let mut l = log(&t);
        purge_expired(&area, &mut l, 7, 6);
        let id = l.active()[0];
        assert!(undo(&mut MockSystem::default(), &area, &mut l, id, 6).ok && files.iter().all(|f| f.exists()));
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
                    if !sys.values.contains_key(&ch.setting) && !matches!(ch.setting, Setting::Reg { .. } | Setting::FullSpeed { .. }) {
                        sys.write(&ch.setting, &Value::Text("start".into())).unwrap();
                    }
                }
                let before = sys.clone();
                let mut l = Log::open(t.path().join(format!("{}.jsonl", tried.len())), "s".into());
                for ch in &changes {
                    assert!(ch.old_text != ch.new_text, "{}: {} does nothing", f.check, ch.label);
                    // The helper must accept both directions. Whether a service, adapter or device is there depends on the PC.
                    if ch.setting.needs_admin()
                        && !matches!(ch.setting, Setting::Service { .. } | Setting::Dns { .. } | Setting::WakeDevice { .. })
                    {
                        for v in [&ch.new, &before.values.get(&ch.setting).cloned().unwrap_or(Value::Absent)] {
                            assert!(crate::core::elevate::allowed(&ch.setting, v), "{}: {} = {v}", f.check, ch.setting);
                        }
                    }
                    assert!(apply(&mut sys, &mut l, &f.title, ch, 1).ok);
                    assert_eq!(sys.read(&ch.setting).unwrap(), ch.new);
                }
                assert_ne!(sys, before, "{} changed nothing", f.check);
                let area = UndoArea { root: t.path().join("undo"), others: vec![] };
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
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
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
