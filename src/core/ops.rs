//! Carries out what the user approved, for the TUI and the CLI alike. Steps that need
//! administrator rights are bundled, so Windows asks only once.

use super::changes::{Kind, Log};
use super::config::Config;
use super::delete::{self, new_batch, remove_own};
use super::elevate::{self, Action};
use super::fix::{self, Outcome, Undo};
use super::model::Change;
use super::paths::{Paths, admin_root};
use super::scan::Control;
use super::settings::System;
use crate::cleaner::{self, Item, Method};
use crate::win;
use std::os::windows::process::CommandExt;

/// What the user approved in a preview.
#[derive(Clone, Default)]
pub struct Job {
    /// (finding title, change)
    pub sets: Vec<(String, Change)>,
    pub cleans: Vec<(&'static str, Vec<Item>)>,
    /// Create a System Restore point first. If that fails, nothing changes.
    pub restore_point: bool,
}

impl Job {
    pub fn steps(&self) -> usize {
        self.sets.len() + self.cleans.len() + self.restore_point as usize
    }
    pub fn bytes(&self) -> u64 {
        self.cleans.iter().flat_map(|c| &c.1).map(|i| i.bytes).sum()
    }
    pub fn needs_admin(&self) -> bool {
        self.restore_point
            || self.sets.iter().any(|s| s.1.setting.needs_admin())
            || self.cleans.iter().any(|c| cleaner::rule(c.0).is_some_and(|r| r.info().admin))
    }
}

pub enum Progress {
    /// A step starts.
    Now(String),
    /// Bytes handled so far in this step.
    Bytes(u64),
    Done(Outcome),
}

pub fn apply(
    sys: &mut dyn System,
    paths: &Paths,
    cfg: &Config,
    log: &mut Log,
    job: &Job,
    ctl: &Control,
    each: &mut dyn FnMut(Progress),
) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    let mut finish = |o: Outcome, each: &mut dyn FnMut(Progress)| {
        each(Progress::Done(o.clone()));
        out.push(o);
    };
    let (admin_sets, sets): (Vec<_>, Vec<_>) = job.sets.iter().cloned().partition(|s| s.1.setting.needs_admin());
    let rule = |id: &str| cleaner::rule(id).expect("rule ids come from the registry").info();
    let (admin_cleans, cleans): (Vec<_>, Vec<_>) = job.cleans.iter().partition(|c| rule(c.0).admin);

    if job.restore_point || !admin_sets.is_empty() || !admin_cleans.is_empty() {
        each(Progress::Now("waiting for administrator approval".into()));
        let mut extra = Vec::new();
        if job.restore_point {
            extra.push(Action::RestorePoint);
        }
        for (id, items) in &admin_cleans {
            let paths = items.iter().map(|i| i.path.clone()).collect();
            extra.push(Action::Clean { rule: id.to_string(), batch: new_batch(win::now()), paths });
        }
        let (outs, r) = elevate::apply_settings(paths, cfg, log, &admin_sets, extra.clone());
        let mut stop = false;
        for (i, a) in extra.iter().enumerate() {
            let label = match a {
                Action::Clean { rule: id, .. } => rule(id).name,
                _ => "System Restore point",
            };
            let Some(d) = r.done.get(i) else {
                finish(Outcome::err(label, "not done: Windows did not get your approval"), each);
                stop |= matches!(a, Action::RestorePoint);
                continue;
            };
            if let (Action::Clean { rule: id, batch, .. }, true) = (a, d.ok) {
                let kind = if rule(id).method != Method::Move {
                    Some(Kind::Permanent { label: label.into(), bytes: d.bytes })
                } else {
                    (d.count > 0).then(|| Kind::Files {
                        label: label.into(),
                        batch: batch.clone(),
                        count: d.count,
                        bytes: d.bytes,
                        elevated: true,
                    })
                };
                if let Some(k) = kind {
                    let _ = log.add(win::now(), "clean", k);
                }
            }
            stop |= matches!(a, Action::RestorePoint) && !d.ok;
            finish(Outcome { label: label.into(), ok: d.ok, message: d.message.clone(), bytes: d.bytes }, each);
        }
        outs.into_iter().for_each(|o| finish(o, each));
        if stop {
            return out;
        }
    }
    for (title, c) in &sets {
        if !ctl.go() {
            return out;
        }
        each(Progress::Now(c.label.clone()));
        let o = fix::apply(sys, log, title, c, win::now());
        finish(o, each);
    }
    let (guard, area) = (cleaner::guard(cfg, paths), cleaner::area(paths));
    for (id, items) in cleans {
        if !ctl.go() {
            return out;
        }
        let info = rule(id);
        each(Progress::Now(info.name.into()));
        let o = fix::clean(&area, &guard, log, info, items, win::now(), &mut |b| {
            each(Progress::Bytes(b));
            ctl.go()
        });
        finish(o, each);
    }
    out
}

/// Undoes changes. Give the ids newest first, as `Log` returns them.
pub fn undo(sys: &mut dyn System, paths: &Paths, cfg: &Config, log: &mut Log, ids: &[u32], each: &mut dyn FnMut(Progress)) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    let mut admin = Vec::new();
    let area = cleaner::area(paths);
    let active = log.active();
    for id in ids {
        let step = log.get(*id).filter(|_| active.contains(id)).and_then(fix::undo_step);
        let action = match step {
            Some(Undo::Set(setting, value)) if setting.needs_admin() => Action::Set { label: String::new(), setting, value },
            Some(Undo::Restore { batch, elevated: true }) => Action::Restore { batch },
            _ => {
                let o = fix::undo(sys, &area, log, *id, win::now());
                each(Progress::Done(o.clone()));
                out.push(o);
                continue;
            }
        };
        admin.push((*id, action));
    }
    if admin.is_empty() {
        return out;
    }
    each(Progress::Now("waiting for administrator approval".into()));
    let r = elevate::run(paths, cfg, admin.iter().map(|a| a.1.clone()).collect());
    for (i, (id, _)) in admin.iter().enumerate() {
        let label = log.get(*id).map(|r| r.label().to_string()).unwrap_or_default();
        let d = r.as_ref().map(|r| r.done.get(i).cloned().unwrap_or_default());
        let o = match d {
            Ok(d) if d.ok => {
                let _ = log.add(win::now(), "undo", Kind::Undone { of: *id });
                Outcome::ok(&label, "put back", 0)
            }
            Ok(d) => Outcome::err(&label, d.message),
            Err(e) => Outcome::err(&label, e.clone()),
        };
        each(Progress::Done(o.clone()));
        out.push(o);
    }
    out
}

/// Batches of files that could still be restored: (batch, elevated, bytes).
pub fn waiting(log: &Log) -> Vec<(String, bool, u64)> {
    let active = log.active();
    log.records
        .iter()
        .filter(|r| active.contains(&r.id))
        .filter_map(|r| match &r.kind {
            Kind::Files { batch, elevated, bytes, .. } => Some((batch.clone(), *elevated, *bytes)),
            _ => None,
        })
        .collect()
}

/// Empties the undo area now, so its space is really free.
pub fn free_now(paths: &Paths, cfg: &Config, log: &mut Log) -> Vec<Outcome> {
    let area = cleaner::area(paths);
    let (admin, mine): (Vec<_>, Vec<_>) = waiting(log).into_iter().partition(|w| w.1);
    let mut out: Vec<_> = mine.iter().map(|w| fix::purge(&area, log, &w.0, win::now())).collect();
    if !admin.is_empty() {
        match elevate::run(paths, cfg, admin.iter().map(|w| Action::Purge { batch: w.0.clone() }).collect()) {
            Ok(r) => {
                for (w, d) in admin.iter().zip(&r.done) {
                    if d.ok {
                        fix::note_purged(log, &w.0, win::now());
                    }
                    out.push(Outcome { label: "undo area".into(), ok: d.ok, message: d.message.clone(), bytes: d.bytes });
                }
            }
            Err(e) => out.push(Outcome::err("undo area", e)),
        }
    }
    out
}

const TASK: &str = "Triage monthly reminder";
const NO_WINDOW: u32 = 0x0800_0000;

fn schtasks(args: &[&str]) -> Result<(), String> {
    let o = std::process::Command::new(win::shell::system_exe("schtasks.exe"))
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err("Windows did not accept the reminder task".into()) }
}

/// The monthly reminder is a Task Scheduler entry, so nothing of Triage runs in between.
pub fn set_reminder(on: bool) -> Result<(), String> {
    if !on {
        // Already gone counts as done.
        let _ = schtasks(&["/Delete", "/TN", TASK, "/F"]);
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let run = format!("\"{}\" remind", exe.display());
    schtasks(&["/Create", "/TN", TASK, "/TR", &run, "/SC", "MONTHLY", "/D", "1", "/ST", "12:00", "/F"])
}

/// Removes every trace of Triage except the exe itself. Undo what you want back first.
pub fn remove_everything(paths: &Paths, cfg: &Config, log: &mut Log) -> Result<(), String> {
    if cfg.reminder.monthly {
        set_reminder(false)?;
    }
    if admin_root().is_dir() {
        elevate::run(paths, cfg, vec![Action::RemoveAll])?;
    }
    let area = cleaner::area(paths);
    for (batch, elevated, _) in waiting(log) {
        if !elevated {
            area.purge(&batch)?;
        }
    }
    area.drop_empty_roots();
    for dir in [&paths.data, &paths.config] {
        remove_own(std::slice::from_ref(dir), dir)?;
    }
    Ok(())
}

/// Housekeeping: empties expired undo batches and deletes plan files a crash may have left.
pub fn tidy(paths: &Paths, cfg: &Config) {
    let mut log = Log::open(paths.changes(), String::new());
    fix::purge_expired(&cleaner::area(paths), &mut log, cfg.cleaner.undo_days, win::now());
    let plans = paths.data.join("plans");
    if plans.is_dir() {
        let _ = delete::remove_own(std::slice::from_ref(&paths.data), &plans);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::settings::{MockSystem, Setting, Value};
    use crate::testutil::{TempDir, age};

    fn setup() -> (TempDir, Paths, Config) {
        let t = TempDir::new();
        let p = Paths { config: t.path().join("config"), data: t.path().join("data") };
        (t, p, Config::default())
    }

    /// Clean and change, then undo the whole session: everything is exactly as before.
    #[test]
    fn a_session_can_be_applied_and_undone() {
        let (t, p, cfg) = setup();
        let mut log = Log::open(p.changes(), "s".into());
        let old = t.file(r"home\AppData\Local\Temp\old.tmp", 100);
        age(&old, 3);
        let ctx = crate::cleaner::Ctx::test(t.path());
        let items = cleaner::find(cleaner::rule("temp_files").unwrap(), &ctx, &cleaner::guard(&cfg, &p), &cleaner::area(&p));
        assert_eq!(items.len(), 1);
        let change = Change {
            label: "Power plan".into(),
            setting: Setting::PowerPlan,
            new: Value::Text("b".into()),
            new_text: "b".into(),
            old_text: "a".into(),
        };
        let job = Job { sets: vec![("plan".into(), change)], cleans: vec![("temp_files", items)], restore_point: false };
        assert!(!job.needs_admin() && job.steps() == 2 && job.bytes() == 100);
        let mut sys = MockSystem::default();
        sys.write(&Setting::PowerPlan, &Value::Text("a".into())).unwrap();
        let before = sys.clone();
        let mut done = 0;
        let o = apply(&mut sys, &p, &cfg, &mut log, &job, Control::new(), &mut |e| done += matches!(e, Progress::Done(_)) as u32);
        assert!(o.iter().all(|o| o.ok), "{o:?}");
        assert!(done == 2 && !old.exists() && sys != before);
        assert_eq!(waiting(&log).len(), 1);
        let ids = log.same_session("s");
        assert!(undo(&mut sys, &p, &cfg, &mut log, &ids, &mut |_| ()).iter().all(|o| o.ok));
        assert!(old.exists());
        assert_eq!(sys, before);
        assert!(waiting(&log).is_empty());
    }

    #[test]
    fn a_cancelled_job_changes_nothing() {
        let (_t, p, cfg) = setup();
        let mut log = Log::open(p.changes(), "s".into());
        let change = Change {
            label: "x".into(),
            setting: Setting::PowerPlan,
            new: Value::Text("b".into()),
            new_text: "b".into(),
            old_text: "a".into(),
        };
        let ctl = Control::new();
        ctl.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut sys = MockSystem::default();
        let job = Job { sets: vec![("x".into(), change)], ..Default::default() };
        assert!(apply(&mut sys, &p, &cfg, &mut log, &job, ctl, &mut |_| ()).is_empty());
        assert_eq!(sys, MockSystem::default());
    }

    #[test]
    fn tidy_only_touches_plans() {
        let (t, p, cfg) = setup();
        t.file(r"data\plans\x.json", 5);
        let keep = t.file(r"data\changes.jsonl", 5);
        tidy(&p, &cfg);
        assert!(keep.exists() && !p.data.join("plans").exists());
    }
}
