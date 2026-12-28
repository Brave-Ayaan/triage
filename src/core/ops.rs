//! Carries out what the user approved, for the TUI and the CLI alike. Steps that need
//! administrator rights are bundled, so Windows asks only once.

use super::changes::{Kind, Log};
use super::config::Config;
use super::delete::{new_batch, remove_own};
use super::elevate::{self, Action, Reply, Results};
use super::fix::{self, Outcome, Undo};
use super::model::Change;
use super::paths::{Paths, admin_root};
use super::scan::Control;
use super::settings::{Setting, System, Value};
use super::shrink;
use crate::cleaner::{self, Item, Method};
use crate::win;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

/// What the user approved in a preview.
#[derive(Clone, Default)]
pub struct Job {
    /// (finding title, change)
    pub sets: Vec<(String, Change)>,
    pub cleans: Vec<(&'static str, Vec<Item>)>,
    /// Folders to compress, with the size of what will be tried.
    pub packs: Vec<(PathBuf, u64)>,
    /// Changes to undo before anything else, newest first: the scene that is on.
    pub leave: Vec<u32>,
    /// Create a System Restore point first. If that fails, nothing changes.
    pub restore_point: bool,
}

impl Job {
    pub fn steps(&self) -> usize {
        self.leave.len() + self.sets.len() + self.cleans.len() + self.packs.len() + self.restore_point as usize
    }
    pub fn bytes(&self) -> u64 {
        self.cleans.iter().flat_map(|c| &c.1).map(|i| i.bytes).chain(self.packs.iter().map(|p| p.1)).sum()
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

/// A problem with the settings that makes changing anything unsafe.
const BROKEN: &str = "config.toml has a mistake, so your protected folders are unknown. Repair it first";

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
    if cfg.broken {
        finish(Outcome::err("nothing changed", BROKEN), each);
        return out;
    }
    if !job.leave.is_empty() {
        for o in undo(sys, paths, cfg, log, &job.leave, ctl, &mut |p| {
            if let Progress::Now(_) = p {
                each(p)
            }
        }) {
            finish(o, each);
        }
    }
    let rule = |id: &str| cleaner::rule(id).expect("rule ids come from the registry").info();
    if job.needs_admin() {
        if !ctl.go() {
            return out;
        }
        let ok = apply_admin(sys, cfg, log, job, ctl, &mut |p| match p {
            Progress::Done(o) => finish(o, each),
            p => each(p),
        });
        if !ok {
            return out;
        }
    }
    for (title, c) in job.sets.iter().filter(|s| !s.1.setting.needs_admin()) {
        if !ctl.go() {
            return out;
        }
        each(Progress::Now(c.label.clone()));
        let o = fix::apply(sys, log, title, c, win::now());
        finish(o, each);
    }
    let (guard, area) = (cleaner::guard(cfg, paths), cleaner::area(paths));
    for (id, items) in job.cleans.iter().filter(|c| !rule(c.0).admin) {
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
    for (dir, _) in &job.packs {
        if !ctl.go() {
            return out;
        }
        each(Progress::Now(dir.display().to_string()));
        let never = cfg.shrink.never();
        let o = shrink::pack(log, &guard, &never, dir, cfg.shrink.strong(), win::now(), ctl, &mut |b| each(Progress::Bytes(b)));
        finish(o, each);
    }
    out
}

/// The part of a job that needs administrator rights. False when the rest must not start.
///
/// Everything is logged before the helper starts, so it can be undone even if Triage or the helper
/// stops halfway.
/// What became of a setting whose step did not report success: whether it changed all the same, and
/// whether nobody knows. `cut`: the helper started, and ended before it answered.
fn after_failure(sys: &dyn System, setting: &Setting, value: &Value, cut: bool) -> (bool, bool) {
    // Windows does not tell normal users about this one, so `read` answers from Triage's own log,
    // where the step is already noted. That says nothing about what happened.
    if matches!(setting, Setting::FullSpeed { .. }) {
        return (false, cut);
    }
    match sys.read(setting) {
        Ok(v) => (v == *value, false),
        Err(_) => (false, cut),
    }
}

fn apply_admin(sys: &mut dyn System, cfg: &Config, log: &mut Log, job: &Job, ctl: &Control, each: &mut dyn FnMut(Progress)) -> bool {
    let now = win::now();
    let mut steps: Vec<(String, Action, Option<u32>)> = Vec::new();
    if job.restore_point {
        steps.push(("System Restore point".into(), Action::RestorePoint, None));
    }
    for (id, items) in &job.cleans {
        let info = cleaner::rule(id).expect("rule ids come from the registry").info();
        if !info.admin {
            continue;
        }
        let batch = new_batch(now);
        let of = match info.method {
            Method::Move => match fix::announce(log, info, &batch, items, true, now) {
                Ok(id) => Some(id),
                Err(e) => {
                    each(Progress::Done(Outcome::err(info.name, e)));
                    continue;
                }
            },
            _ => None,
        };
        let paths = items.iter().map(|i| i.path.clone()).collect();
        steps.push((info.name.into(), Action::Clean { rule: id.to_string(), batch, paths }, of));
    }
    let mut texts = vec![String::new(); steps.len()];
    for (title, c) in job.sets.iter().filter(|s| s.1.setting.needs_admin()) {
        let old = sys.read(&c.setting);
        let logged = match &old {
            // What cannot be put back is not changed.
            Ok(old) if !elevate::allowed(&c.setting, old) => Err(format!("its current value ({old}) could not be restored, so it stays")),
            Ok(_) => fix::log_setting(sys, log, title, c, now),
            Err(e) => Err(e.clone()),
        };
        match logged {
            Ok(of) => {
                steps.push((c.label.clone(), Action::Set { setting: c.setting.clone(), value: c.new.clone() }, Some(of)));
                texts.push(format!("{} → {}", c.old_text, c.new_text));
            }
            Err(e) => each(Progress::Done(Outcome::err(&c.label, e))),
        }
    }
    if steps.is_empty() {
        return true;
    }
    each(Progress::Now(if elevate::active() { "administrator steps" } else { "waiting for the Windows prompt" }.into()));
    let names: Vec<String> = steps.iter().map(|s| s.0.clone()).collect();
    let r = elevate::run(cfg, steps.iter().map(|s| s.1.clone()).collect(), ctl, &mut |m| match m {
        Reply::Now(i) => each(Progress::Now(names.get(*i).cloned().unwrap_or_default())),
        Reply::Bytes(b) => each(Progress::Bytes(*b)),
        _ => {}
    });
    let started = r.is_ok();
    let (r, lost) = match r {
        Ok(r) => {
            let l = r.lost.clone().unwrap_or("it did not run".into());
            (r, l)
        }
        Err(e) => (Default::default(), e),
    };
    let mut go_on = true;
    for (i, (label, action, of)) in steps.into_iter().enumerate() {
        let d = r.done.get(i);
        let mut o = match d {
            Some(d) => Outcome { label, ok: d.ok, message: d.message.clone(), bytes: d.bytes },
            None => Outcome::err(&label, &lost),
        };
        match (&action, of) {
            (Action::Set { setting, value }, Some(of)) => {
                // Only what really did not change is struck off the undo list.
                let (changed, unknown) = after_failure(sys, setting, value, started && d.is_none());
                if o.ok || changed {
                    o = Outcome::ok(&o.label, texts[i].clone(), 0);
                } else if !unknown {
                    fix::note(log, "fix", Kind::Failed { of, error: o.message.clone() }, &mut o);
                }
            }
            // Without an answer the files may have moved: the record stays, and undo looks for them.
            (Action::Clean { .. }, Some(of)) => {
                if let Some(d) = d.cloned().or((!started).then(Default::default)) {
                    fix::settle(log, of, d.count, d.bytes, now, &mut o);
                }
            }
            (Action::Clean { .. }, None) if o.ok => {
                let kind = Kind::Permanent { label: o.label.clone(), bytes: o.bytes };
                fix::note(log, "clean", kind, &mut o);
            }
            (Action::RestorePoint, _) if !o.ok => go_on = false,
            _ => {}
        }
        each(Progress::Done(o));
    }
    for b in &r.purged {
        // Nothing the user asked for just now, so a problem has no line to appear on.
        let _ = fix::note_purged(log, b, now);
    }
    go_on
}

/// The newest changes after `id` that set a refresh rate, which the user has to confirm.
pub fn new_refresh(log: &Log, id: u32) -> Vec<u32> {
    let refresh =
        |i: &u32| matches!(log.get(*i).map(|r| &r.kind), Some(Kind::Setting { setting: super::settings::Setting::Refresh { .. }, .. }));
    log.active().into_iter().filter(|i| *i > id).filter(refresh).collect()
}

/// Makes the refresh rates these changes set permanent.
pub fn keep_refresh(log: &Log, ids: &[u32]) -> Result<(), String> {
    ids.iter().filter_map(|i| log.get(*i)).try_for_each(|r| match &r.kind {
        Kind::Setting { setting: super::settings::Setting::Refresh { device }, .. } => crate::win::display::keep_refresh(device),
        _ => Ok(()),
    })
}

/// Undoes changes. Give the ids newest first, as `Log` returns them.
#[allow(clippy::too_many_arguments)] // One more than `apply`, for the same parts.
pub fn undo(
    sys: &mut dyn System,
    paths: &Paths,
    cfg: &Config,
    log: &mut Log,
    ids: &[u32],
    ctl: &Control,
    each: &mut dyn FnMut(Progress),
) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    let mut admin: Vec<(u32, Action)> = Vec::new();
    let area = cleaner::area(paths);
    let active = log.active();
    for id in ids {
        if !ctl.go() {
            break;
        }
        let step = log.get(*id).filter(|_| active.contains(id)).cloned();
        let label = step.as_ref().map(|r| r.label().to_string()).unwrap_or_default();
        each(Progress::Now(label.clone()));
        // The watcher only put back what an older change had set. When both go, that one knows the
        // value from before, and the one that came in between must not return.
        if step.as_ref().is_some_and(|r| log.repeats(r, ids)) {
            let mut o = Outcome::ok(&label, "goes back with the change it repeated", 0);
            fix::note(log, "undo", Kind::Undone { of: *id }, &mut o);
            each(Progress::Done(o.clone()));
            out.push(o);
            continue;
        }
        if let Some(Kind::Packed { dir, .. }) = step.as_ref().map(|r| &r.kind) {
            let r = shrink::unpack(&cleaner::guard(cfg, paths), dir, ctl, &mut |b| each(Progress::Bytes(b)));
            let o = match r {
                Ok(m) => {
                    let mut o = Outcome::ok(&label, m, 0);
                    fix::note(log, "undo", Kind::Undone { of: *id }, &mut o);
                    o
                }
                Err(e) => Outcome::err(&label, e),
            };
            each(Progress::Done(o.clone()));
            out.push(o);
            continue;
        }
        let action = match step.as_ref().and_then(fix::undo_step) {
            Some(Undo::Set(setting, value)) if setting.needs_admin() => {
                // Newer changes of the same setting that go in this same request are fine.
                let newer = log.newer_same(*id);
                let chained = !newer.is_empty() && newer.iter().all(|n| admin.iter().any(|a| a.0 == *n));
                let o = match step.as_ref().map(|r| fix::undo_check(sys, log, r)) {
                    Some(Ok(Some(why))) if !chained => {
                        let mut o = Outcome::ok(&label, why, 0);
                        fix::note(log, "undo", Kind::Undone { of: *id }, &mut o);
                        Some(o)
                    }
                    Some(Err(e)) if !chained => Some(Outcome::err(&label, e)),
                    _ => None,
                };
                if let Some(o) = o {
                    each(Progress::Done(o.clone()));
                    out.push(o);
                    continue;
                }
                Action::Set { setting, value }
            }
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
    if admin.is_empty() || !ctl.go() {
        return out;
    }
    each(Progress::Now(if elevate::active() { "administrator steps" } else { "waiting for the Windows prompt" }.into()));
    // Putting something back must work with a damaged settings file too. How long other files are
    // kept is unknown then, so nothing else is emptied.
    let mut cfg = cfg.clone();
    if std::mem::take(&mut cfg.broken) {
        cfg.cleaner.undo_days = u32::MAX;
    }
    let r = elevate::run(&cfg, admin.iter().map(|a| a.1.clone()).collect(), ctl, &mut |_| ());
    let (r, lost) = match r {
        Ok(r) => {
            let l = r.lost.clone().unwrap_or("it did not run".into());
            (r, l)
        }
        Err(e) => (Default::default(), e),
    };
    for (i, (id, action)) in admin.iter().enumerate() {
        let label = log.get(*id).map(|r| r.label().to_string()).unwrap_or_default();
        let back = || matches!(action, Action::Set { setting, value } if sys.read(setting).is_ok_and(|v| v == *value));
        let mut o = match r.done.get(i) {
            Some(d) if d.ok => Outcome::ok(&label, "put back", 0),
            _ if back() => Outcome::ok(&label, "put back", 0),
            Some(d) => Outcome::err(&label, &d.message),
            None => Outcome::err(&label, &lost),
        };
        if o.ok {
            fix::note(log, "undo", Kind::Undone { of: *id }, &mut o);
        }
        each(Progress::Done(o.clone()));
        out.push(o);
    }
    for b in &r.purged {
        let _ = fix::note_purged(log, b, win::now());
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
pub fn free_now(paths: &Paths, cfg: &Config, log: &mut Log, ctl: &Control, each: &mut dyn FnMut(Progress)) -> Vec<Outcome> {
    let area = cleaner::area(paths);
    let (admin, mine): (Vec<_>, Vec<_>) = waiting(log).into_iter().partition(|w| w.1);
    let mut out = Vec::new();
    for w in &mine {
        if !ctl.go() {
            return out;
        }
        each(Progress::Now("emptying the undo area".into()));
        let o = fix::purge(&area, log, &w.0, win::now());
        each(Progress::Done(o.clone()));
        out.push(o);
    }
    if !admin.is_empty() && ctl.go() {
        let actions = admin.iter().map(|w| Action::Purge { batch: w.0.clone() }).collect();
        let r = elevate::run(cfg, actions, ctl, &mut |_| ()).unwrap_or_else(|e| Results { lost: Some(e), ..Default::default() });
        for (i, w) in admin.iter().enumerate() {
            let o = match r.done.get(i) {
                Some(d) => {
                    let mut o = Outcome { label: "undo area".into(), ok: d.ok, message: d.message.clone(), bytes: d.bytes };
                    if d.ok {
                        fix::noted(fix::note_purged(log, &w.0, win::now()), &mut o);
                    }
                    o
                }
                None => Outcome::err("undo area", r.lost.as_deref().unwrap_or("it did not run")),
            };
            each(Progress::Done(o.clone()));
            out.push(o);
        }
    }
    out
}

pub const TASK: &str = "Triage monthly reminder";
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
        let gone = schtasks(&["/Delete", "/TN", TASK, "/F"]).is_ok() || schtasks(&["/Query", "/TN", TASK]).is_err();
        return if gone { Ok(()) } else { Err(format!("Windows kept the task \"{TASK}\". Delete it in Task Scheduler")) };
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let run = format!("\"{}\" remind", exe.display());
    schtasks(&["/Create", "/TN", TASK, "/TR", &run, "/SC", "MONTHLY", "/D", "1", "/ST", "12:00", "/F"])
}

/// Makes the task match the settings file, which people also edit by hand. When
/// the reminder is off, the task of another copy of Triage stays.
pub fn sync_reminder(cfg: &Config) {
    if cfg.broken {
        return;
    }
    let o = std::process::Command::new(win::shell::system_exe("schtasks.exe"))
        .args(["/Query", "/TN", TASK, "/XML"])
        .creation_flags(NO_WINDOW)
        .output();
    let (Ok(o), Ok(exe)) = (o, std::env::current_exe()) else { return };
    let task = win::console_text(&o.stdout).replace("&amp;", "&").to_lowercase();
    let ours = o.status.success() && task.contains(&exe.display().to_string().to_lowercase());
    // A copy that was moved has a task that starts nothing, so it is written again.
    if ours != cfg.reminder.monthly {
        let _ = set_reminder(cfg.reminder.monthly);
    }
}

/// Removes every trace of Triage except the exe itself. Undo what you want back first.
pub fn remove_everything(paths: &Paths, cfg: &Config, log: &mut Log) -> Result<(), String> {
    crate::tui::widget::stop(paths)?;
    let mut desk = super::watch::control::RealDesk(paths);
    remove_all(paths, log, &cleaner::area(paths), &mut desk, &mut || remove_shared(cfg))
}

fn remove_all(
    paths: &Paths,
    log: &Log,
    area: &super::delete::UndoArea,
    desk: &mut dyn super::watch::control::Desk,
    shared: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    // First: a watcher that still runs would write its files again.
    super::watch::control::off(desk, paths)?;
    shared()?;
    remove_files(paths, log, area)
}

/// The reminder and the administrators' folder.
fn remove_shared(cfg: &Config) -> Result<(), String> {
    // Always: the settings may be damaged, or edited after the task was made.
    set_reminder(false)?;
    if admin_root().is_dir() {
        // Nothing here depends on the settings, so a damaged file must not block it.
        let cfg = Config { broken: false, ..cfg.clone() };
        let r = elevate::run(&cfg, vec![Action::RemoveAll], Control::new(), &mut |_| ())?;
        match r.done.first() {
            Some(d) if d.ok => {}
            Some(d) => return Err(d.message.clone()),
            None => return Err(r.lost.unwrap_or("the elevated step did not run".into())),
        }
    }
    Ok(())
}

/// The part of it in the user's own folders. The reminder and the administrators' folder belong to
/// the whole PC, so tests may only run this.
fn remove_files(paths: &Paths, log: &Log, area: &super::delete::UndoArea) -> Result<(), String> {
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

/// Undo folders on other drives that `remove_everything` leaves, because another copy's files are in them.
pub fn leftovers(paths: &Paths) -> Vec<std::path::PathBuf> {
    cleaner::area(paths).roots().into_iter().filter(|r| *r != paths.undo()).collect()
}

/// Empties the expired batches only administrators can touch, if that needs no prompt.
fn tidy_admin(cfg: &Config, log: &mut Log) {
    let now = win::now();
    let old = |b: &str| super::delete::batch_time(b).is_some_and(|t| now - t > cfg.cleaner.undo_days as i64 * 86_400);
    let batches: Vec<_> = waiting(log).into_iter().filter(|w| w.1 && old(&w.0)).map(|w| w.0).collect();
    if batches.is_empty() || !elevate::active() {
        return;
    }
    let actions = batches.iter().map(|b| Action::Purge { batch: b.clone() }).collect();
    let Ok(r) = elevate::run(cfg, actions, Control::new(), &mut |_| ()) else { return };
    for (b, d) in batches.iter().zip(&r.done) {
        if d.ok {
            let _ = fix::note_purged(log, b, now);
        }
    }
}

/// Housekeeping: empties expired undo batches and deletes files a crash may have left. With a
/// damaged settings file nobody knows how long the user wanted to keep them, so nothing goes.
pub fn tidy(paths: &Paths, cfg: &Config) {
    if cfg.broken {
        return;
    }
    let mut log = Log::open(paths.changes(), String::new());
    if log.problem.is_none() {
        fix::purge_expired(&cleaner::area(paths), &mut log, cfg.cleaner.undo_days, win::now());
        tidy_admin(cfg, &mut log);
    }
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    for e in std::fs::read_dir(&paths.data).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < day_ago);
        if n == "plans" || n.starts_with("bench-") && n.ends_with(".tmp") && old {
            let _ = remove_own(std::slice::from_ref(&paths.data), &e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::settings::MockSystem;
    use crate::testutil::{TempDir, age};

    fn setup() -> (TempDir, Paths, Config) {
        let t = TempDir::new();
        let p = Paths { config: t.path().join("config"), data: t.path().join("data") };
        (t, p, Config::default())
    }

    /// Windows does not say which programs are exempt, so a refused step must not count as done.
    #[test]
    fn a_refused_step_is_not_taken_for_a_change() {
        let mut sys = MockSystem::default();
        let one = Value::Dword(1);
        let exempt = Setting::FullSpeed { exe: r"C:\a.exe".into() };
        // As `read` answers while the step is in the log.
        sys.write(&exempt, &one).unwrap();
        assert_eq!(after_failure(&sys, &exempt, &one, false), (false, false), "declined, or refused by Windows");
        assert_eq!(after_failure(&sys, &exempt, &one, true), (false, true), "it may have happened");
        sys.write(&Setting::PowerPlan, &one).unwrap();
        assert_eq!(after_failure(&sys, &Setting::PowerPlan, &one, true), (true, false));
        assert_eq!(after_failure(&sys, &Setting::PowerPlan, &Value::Dword(2), true), (false, false));
    }

    #[test]
    fn removing_triage_leaves_nothing_of_its_own() {
        let (t, p, _) = setup();
        for f in [r"config\config.toml", r"data\scans.jsonl", r"other\keep.txt"] {
            std::fs::create_dir_all(t.path().join(f).parent().unwrap()).unwrap();
            std::fs::write(t.path().join(f), "").unwrap();
        }
        let area = crate::core::delete::UndoArea { root: p.undo(), others: vec![] };
        remove_files(&p, &Log::open(p.changes(), String::new()), &area).unwrap();
        assert!(!p.config.exists() && !p.data.exists() && t.path().join(r"other\keep.txt").exists());
    }

    #[test]
    fn removing_everything_ends_the_watcher_first_and_takes_its_files() {
        use crate::core::watch::control::mock::Desktop;
        let (_t, p, _) = setup();
        crate::core::config::save(&p, "watcher", "mode", "tell").unwrap();
        crate::core::watch::store::save_beat(&p, &Default::default()).unwrap();
        let log = Log::open(p.changes(), "s".into());
        // A watcher that does not end would write its files again, so they stay until it has.
        // Of this folder alone: the usual one also looks at the other drives of the PC.
        let area = crate::core::delete::UndoArea { root: p.undo(), others: vec![] };
        let mut desk = Desktop { fails: Some("stop"), ..Default::default() };
        assert!(remove_all(&p, &log, &area, &mut desk, &mut || panic!("too early")).is_err());
        assert!(p.data.exists());
        let (mut desk, mut shared) = (Desktop::default(), 0);
        remove_all(&p, &log, &area, &mut desk, &mut || {
            shared += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!((desk.steps, shared), (vec!["unregister", "remove task", "stop"], 1));
        assert!(!p.data.exists() && !p.config.exists());
    }

    #[test]
    fn a_folder_is_compressed_and_undone() {
        let (t, p, mut cfg) = setup();
        let f = t.file(r"games\old\data.pak", 3_000_000);
        let (mut sys, mut log) = (MockSystem::default(), Log::open(p.changes(), "s".into()));
        let dir = f.parent().unwrap().to_path_buf();
        let job = Job { packs: vec![(dir.clone(), 3_000_000)], ..Default::default() };
        assert!(!job.needs_admin() && job.steps() == 1 && job.bytes() == 3_000_000);
        let pressed = || crate::win::press::Open::new(&f).unwrap().pressed();
        // What the user protected in the settings stays as it is.
        cfg.cleaner.protected = vec![t.path().join("games").display().to_string()];
        let out = apply(&mut sys, &p, &cfg, &mut log, &job, Control::new(), &mut |_| ());
        assert!(!out[0].ok && !pressed() && log.records.is_empty());
        cfg.cleaner.protected.clear();
        let out = apply(&mut sys, &p, &cfg, &mut log, &job, Control::new(), &mut |_| ());
        assert!(out.len() == 1 && out[0].ok && out[0].bytes > 2_000_000 && pressed(), "{out:?}");
        let mut log = Log::open(p.changes(), "s2".into());
        assert!(crate::core::history::notable(&log, &[])[0].what == r"Compressed games\old" && waiting(&log).is_empty());
        let ids = log.active();
        let out = undo(&mut sys, &p, &cfg, &mut log, &ids, Control::new(), &mut |_| ());
        assert!(out[0].ok && !pressed() && log.active().is_empty(), "{out:?}");
        assert_eq!(std::fs::read(&f).unwrap(), vec![b'x'; 3_000_000]);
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
        let job = Job { sets: vec![("plan".into(), change)], cleans: vec![("temp_files", items)], ..Default::default() };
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
        assert!(undo(&mut sys, &p, &cfg, &mut log, &ids, Control::new(), &mut |_| ()).iter().all(|o| o.ok));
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

    /// A settings file nobody can read must not cost the user their undo files, or let a clean run.
    #[test]
    fn a_damaged_settings_file_stops_everything() {
        let (t, p, _) = setup();
        t.file(r"config\config.toml", 0);
        std::fs::write(p.config_file(), "[cleaner\nundo_days = 90").unwrap();
        let (cfg, problem) = crate::core::config::load(&p);
        assert!(cfg.broken && problem.is_some());
        let f = t.file(r"cache\a", 3);
        cleaner::area(&p).take(&Default::default(), "1000-1-0", &t.path().join("cache"), &f, 3).unwrap();
        tidy(&p, &cfg);
        assert_eq!(cleaner::area(&p).size("1000-1-0"), 3);
        let old = t.file(r"home\AppData\Local\Temp\old.tmp", 100);
        age(&old, 3);
        let items = cleaner::rule("temp_files").unwrap().find(&crate::cleaner::Ctx::test(t.path()));
        let mut log = Log::open(p.changes(), "s".into());
        let job = Job { cleans: vec![("temp_files", items)], ..Default::default() };
        let o = apply(&mut MockSystem::default(), &p, &cfg, &mut log, &job, Control::new(), &mut |_| ());
        assert!(!o[0].ok && old.exists());
    }
}
