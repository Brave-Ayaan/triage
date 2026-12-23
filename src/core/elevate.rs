//! The elevated helper: how a few approved steps run as administrator.
//!
//! The running app writes a plan file, then starts `triage apply-elevated <plan> <token>` through
//! the Windows prompt (UAC). The helper trusts nothing it is given:
//!
//! - the plan must carry the token from the command line, be new, not be a link, and belong to
//!   the user of the app that wrote it, which must still be running from the same program file;
//! - it is read once and deleted, so it cannot be used twice;
//! - settings must be on the fixed list in [`allowed`], with values of the expected shape;
//! - for cleaning, only a rule id and paths are accepted, the rule runs again here, and only
//!   things it finds itself are moved;
//! - results and the elevated undo area live in a folder only administrators can write to.

use super::changes::{Kind, Log};
use super::collect::{self, AdminReadings};
use super::config::Config;
use super::delete::{self, Guard, UndoArea};
use super::fix::{self, Outcome};
use super::paths::{Paths, admin_root};
use super::settings::{Hive, RealSystem, Setting, System, Value};
use crate::cleaner::{self, Ctx, Method};
use crate::win::{self, security};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_AGE_S: i64 = 300;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Set {
        label: String,
        setting: Setting,
        value: Value,
    },
    Clean {
        rule: String,
        batch: String,
        paths: Vec<PathBuf>,
    },
    Restore {
        batch: String,
    },
    Purge {
        batch: String,
    },
    RestorePoint,
    /// Read what only administrators can see.
    Read,
    /// Part of "remove everything": deletes the elevated folder.
    RemoveAll,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub token: String,
    pub created: i64,
    pub parent: u32,
    /// The user's protected paths, so the helper respects them too.
    pub protected: Vec<String>,
    pub undo_days: u32,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Done {
    pub ok: bool,
    pub message: String,
    pub count: u32,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Results {
    pub done: Vec<Done>,
    pub readings: Option<AdminReadings>,
    /// Old undo batches the helper emptied.
    pub purged: Vec<String>,
}

/// The only settings the helper will write, and only with these values.
pub fn allowed(s: &Setting, v: &Value) -> bool {
    const APPROVED: &str = r"software\microsoft\windows\currentversion\explorer\startupapproved\";
    const NET_CLASS: &str = r"system\currentcontrolset\control\class\{4d36e972-e325-11ce-bfc1-08002be10318}\";
    let small = |max: u32| matches!(v, Value::Absent) || v.num().is_some_and(|n| n <= max);
    match s {
        Setting::Reg { hive: Hive::Machine, path, name } => {
            let p = path.to_lowercase();
            let digits = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_digit());
            match (p.as_str(), name.as_str()) {
                (r"system\currentcontrolset\control\graphicsdrivers", "HwSchMode") => small(2),
                (r"system\currentcontrolset\control\session manager\power", "HiberbootEnabled") => small(1),
                (p, "PnPCapabilities") if p.strip_prefix(NET_CLASS).is_some_and(digits) => small(0xffff),
                (p, n) if matches!(p.strip_prefix(APPROVED), Some("run" | "run32" | "startupfolder")) => {
                    !n.is_empty() && matches!(v, Value::Absent | Value::Bin(_)) && !matches!(v, Value::Bin(b) if b.len() != 12)
                }
                _ => false,
            }
        }
        Setting::Service { name } => {
            // Only automatic or manual, and only services that are not part of Windows.
            v.num().is_some_and(|n| n == 2 || n == 3) && third_party_service(name)
        }
        Setting::Task { path } => {
            v.num().is_some_and(|n| n <= 1) && path.starts_with('\\') && !path.to_lowercase().starts_with(r"\microsoft\")
        }
        Setting::Dns { adapter } => {
            win::power::parse_guid(adapter).is_some()
                && v.text().is_some_and(|t| t.is_empty() || t.split([',', ' ']).all(|x| x.parse::<std::net::Ipv4Addr>().is_ok()))
        }
        _ => false,
    }
}

fn third_party_service(name: &str) -> bool {
    win::services::list().iter().find(|s| s.name == name).is_some_and(|s| {
        let exe = collect::exe_of(&s.exe);
        collect::third_party(&exe, &win::procs::describe(&exe).1)
    })
}

/// Checks a plan's own fields. `parent_user`, `owner` and `parent_ok` come from Windows.
fn validate(p: &Plan, token: &str, now: i64, owner: Option<&str>, parent_user: Option<&str>, parent_ok: bool) -> Result<(), String> {
    let bad = |m: &str| Err(format!("plan refused: {m}"));
    if token.len() != 64 || p.token != token {
        return bad("wrong token");
    }
    if !(0..=MAX_AGE_S).contains(&(now - p.created)) {
        return bad("it is too old. Please try again");
    }
    if owner.is_none() || owner != parent_user {
        return bad("it was not written by the user running Triage");
    }
    if !parent_ok {
        return bad("Triage is no longer running");
    }
    for a in &p.actions {
        if let Action::Set { setting, value, .. } = a
            && !allowed(setting, value)
        {
            return bad(&format!("{setting} may not be changed by Triage"));
        }
    }
    Ok(())
}

/// Opens, checks and deletes the plan file.
fn read_plan(path: &Path, token: &str) -> Result<Plan, String> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const READ_AND_DELETE: u32 = 0x8000_0000 | 0x0001_0000;
    // No sharing: nobody can change the file while it is checked, and it disappears afterwards.
    let mut f = std::fs::OpenOptions::new()
        .access_mode(READ_AND_DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
        .map_err(|e| format!("plan refused: {e}"))?;
    let m = f.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > MAX_BYTES {
        return Err("plan refused: not a normal plan file".into());
    }
    let owner = security::owner(windows::Win32::Foundation::HANDLE(f.as_raw_handle()));
    let mut text = String::new();
    f.read_to_string(&mut text).map_err(|e| e.to_string())?;
    let p: Plan = serde_json::from_str(&text).map_err(|_| "plan refused: it is damaged")?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let same_exe = win::procs::path(p.parent)
        .and_then(|x| delete::real_path(Path::new(&x)).ok())
        .is_some_and(|x| Some(x) == delete::real_path(&me).ok());
    let started = security::process_started(p.parent).map(|t| win::filetime_to_unix(t as u64));
    let parent_ok = same_exe && started.is_some_and(|t| t <= p.created);
    let user = security::process_user(p.parent);
    validate(&p, token, win::now(), owner.as_deref(), user.as_deref(), parent_ok)?;
    Ok(p)
}

fn admin_area() -> Result<UndoArea, String> {
    security::admin_dir(&admin_root(), true)?;
    let root = admin_root().join("undo");
    security::admin_dir(&root, false)?;
    Ok(UndoArea { root, other_drives: false })
}

fn act(a: &Action, sys: &mut dyn System, area: &UndoArea, guard: &Guard, r: &mut Results) -> Done {
    let ok = |m: &str| Done { ok: true, message: m.into(), ..Default::default() };
    let done = |x: Result<(), String>| match x {
        Ok(()) => ok("done"),
        Err(message) => Done { message, ..Default::default() },
    };
    match a {
        Action::Set { setting, value, .. } => done(sys.write(setting, value)),
        Action::Clean { rule, batch, paths } => {
            let Some(rule) = cleaner::rule(rule).filter(|r| r.info().admin) else {
                return done(Err("unknown cleaner rule".into()));
            };
            if rule.info().method != Method::Move {
                return done(fix::run_command(rule.info().method));
            }
            // Default settings on purpose: nothing from the user's files steers the helper.
            let ctx = Ctx::real(&Config::default(), vec![], None);
            let items: Vec<_> = cleaner::find(rule, &ctx, guard, area)
                .into_iter()
                .filter(|i| paths.contains(&i.path))
                .map(|i| (i.within, i.path, i.bytes))
                .collect();
            let (count, bytes, bad) = fix::move_items(area, guard, batch, &items, &mut |_| true);
            Done { ok: count > 0 || bad.is_empty(), message: fix::move_message(count, &bad), count, bytes }
        }
        Action::Restore { batch } => match area.restore(batch) {
            (n, bad) if bad.is_empty() && n > 0 => ok("restored"),
            (_, bad) => done(Err(bad.first().cloned().unwrap_or("the files are no longer in the undo area".into()))),
        },
        Action::Purge { batch } => {
            let bytes = area.size(batch);
            Done { bytes, ..done(area.purge(batch)) }
        }
        Action::RestorePoint => done(win::shell::restore_point("Before changes by Triage")),
        Action::Read => {
            r.readings = Some(collect::admin_readings());
            ok("read")
        }
        Action::RemoveAll => done(delete::remove_own(&[admin_root()], &area.root)),
    }
}

/// Runs the steps in order. Without the restore point the user asked for, nothing changes.
fn act_all(actions: &[Action], sys: &mut dyn System, area: &UndoArea, guard: &Guard, r: &mut Results) {
    let mut stopped = false;
    for a in actions {
        let d = match a {
            _ if stopped => Done { message: "not done, because there is no restore point".into(), ..Default::default() },
            Action::Set { setting, value, .. } if !allowed(setting, value) => {
                Done { message: "Triage may not change this setting".into(), ..Default::default() }
            }
            _ => act(a, sys, area, guard, r),
        };
        stopped |= matches!(a, Action::RestorePoint) && !d.ok;
        r.done.push(d);
    }
}

/// `triage apply-elevated <plan> <token>`: the helper process.
pub fn helper(plan: &Path, token: &str) -> Result<(), String> {
    if !security::elevated() {
        return Err("this command is started by Triage itself, through the Windows prompt".into());
    }
    let p = read_plan(plan, token)?;
    let area = admin_area()?;
    let guard = Guard::new(&p.protected, &[]);
    let mut r = Results::default();
    for b in area.expired(p.undo_days, win::now()) {
        if area.purge(&b).is_ok() {
            r.purged.push(b);
        }
    }
    act_all(&p.actions, &mut RealSystem, &area, &guard, &mut r);
    let text = serde_json::to_string(&r).map_err(|e| e.to_string())?;
    // `create_new` cannot be redirected: only administrators can write in this folder.
    std::fs::write(result_file(token), text).map_err(|e| e.to_string())
}

fn result_file(token: &str) -> PathBuf {
    admin_root().join(format!("result-{}.json", &token[..16]))
}

/// Runs steps as administrator and waits for them. Called off the UI thread.
pub fn run(paths: &Paths, cfg: &Config, actions: Vec<Action>) -> Result<Results, String> {
    let plan = Plan {
        token: security::random_token(),
        created: win::now(),
        parent: std::process::id(),
        protected: cfg.cleaner.protected.clone(),
        undo_days: cfg.cleaner.undo_days,
        actions,
    };
    if security::elevated() {
        // Already administrator: no helper needed.
        let area = admin_area()?;
        let guard = Guard::new(&plan.protected, &[]);
        let mut r = Results::default();
        act_all(&plan.actions, &mut RealSystem, &area, &guard, &mut r);
        return Ok(r);
    }
    let dir = paths.data.join("plans");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.json", &plan.token[..16]));
    let text = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    let started = win::shell::run_elevated(&format!("apply-elevated \"{}\" {}", file.display(), plan.token));
    let _ = delete::remove_own(&[dir], &file);
    if started? != 0 {
        return Err("the elevated step was refused or failed, so nothing changed".into());
    }
    let result = result_file(&plan.token);
    if !security::admin_owned(&result) {
        return Err("the elevated step left no trustworthy result".into());
    }
    let text = std::fs::read_to_string(&result).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// Applies settings that need admin rights and logs them, old values first.
pub fn apply_settings(
    paths: &Paths,
    cfg: &Config,
    log: &mut Log,
    list: &[(String, super::model::Change)],
    extra: Vec<Action>,
) -> (Vec<Outcome>, Results) {
    let now = win::now();
    let (mut ids, mut actions, mut out) = (Vec::new(), extra.clone(), Vec::new());
    for (title, c) in list {
        match fix::log_setting(&RealSystem, log, title, c, now) {
            Ok(id) => {
                ids.push((id, title, c));
                actions.push(Action::Set { label: c.label.clone(), setting: c.setting.clone(), value: c.new.clone() });
            }
            Err(e) => out.push(Outcome::err(&c.label, e)),
        }
    }
    let r = run(paths, cfg, actions);
    for (i, (id, title, c)) in ids.iter().enumerate() {
        let d = match &r {
            Ok(r) => r.done.get(extra.len() + i).cloned().unwrap_or_default(),
            Err(e) => Done { message: e.clone(), ..Default::default() },
        };
        out.push(if d.ok {
            Outcome::ok(&c.label, format!("{} → {}", c.old_text, c.new_text), 0)
        } else {
            let _ = log.add(now, title, Kind::Failed { of: *id, error: d.message.clone() });
            Outcome::err(&c.label, d.message)
        });
    }
    let r = r.unwrap_or_default();
    for b in &r.purged {
        fix::note_purged(log, b, now);
    }
    (out, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(actions: Vec<Action>) -> Plan {
        Plan { token: "a".repeat(64), created: 1000, parent: 1, protected: vec![], undo_days: 7, actions }
    }

    #[test]
    fn plans_are_checked() {
        let (t, me) = ("a".repeat(64), Some("S-1"));
        let p = plan(vec![]);
        assert!(validate(&p, &t, 1010, me, me, true).is_ok());
        assert!(validate(&p, &"b".repeat(64), 1010, me, me, true).unwrap_err().contains("token"));
        assert!(validate(&p, "", 1010, me, me, true).is_err());
        assert!(validate(&p, &t, 1000 + MAX_AGE_S + 1, me, me, true).unwrap_err().contains("old"));
        assert!(validate(&p, &t, 999, me, me, true).is_err(), "from the future");
        assert!(validate(&p, &t, 1010, Some("S-2"), me, true).unwrap_err().contains("user"));
        assert!(validate(&p, &t, 1010, None, None, true).is_err());
        assert!(validate(&p, &t, 1010, me, me, false).unwrap_err().contains("running"));
        let set = |setting, value| Action::Set { label: String::new(), setting, value };
        let evil = set(Setting::machine(r"SOFTWARE\Policies\Microsoft\Windows Defender", "DisableAntiSpyware"), Value::Dword(1));
        assert!(validate(&plan(vec![evil]), &t, 1010, me, me, true).unwrap_err().contains("may not"));
    }

    #[test]
    fn only_listed_settings_are_allowed() {
        let gfx = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
        assert!(allowed(&Setting::machine(gfx, "HwSchMode"), &Value::Dword(2)));
        assert!(allowed(&Setting::machine(gfx, "HwSchMode"), &Value::Absent));
        assert!(!allowed(&Setting::machine(gfx, "HwSchMode"), &Value::Text("x".into())));
        assert!(!allowed(&Setting::machine(gfx, "TdrLevel"), &Value::Dword(0)));
        assert!(!allowed(&Setting::user(gfx, "HwSchMode"), &Value::Dword(2)), "user settings need no helper");
        let net = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
        assert!(allowed(&Setting::machine(&format!(r"{net}\0003"), "PnPCapabilities"), &Value::Dword(24)));
        assert!(!allowed(&Setting::machine(&format!(r"{net}\0003\x"), "PnPCapabilities"), &Value::Dword(24)));
        let run = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
        assert!(allowed(&Setting::machine(run, "App"), &Value::Bin(vec![3; 12])));
        assert!(!allowed(&Setting::machine(run, "App"), &Value::Text("evil.exe".into())));
        assert!(!allowed(&Setting::machine(r"Software\Microsoft\Windows\CurrentVersion\Run", "App"), &Value::Text("evil.exe".into())));
        let task = |p: &str| Setting::Task { path: p.into() };
        assert!(allowed(&task(r"\Acme Updater"), &Value::Dword(0)));
        assert!(!allowed(&task(r"\Microsoft\Windows\WindowsUpdate\Scheduled Start"), &Value::Dword(0)));
        let dns = Setting::Dns { adapter: "{4d36e972-e325-11ce-bfc1-08002be10318}".into() };
        assert!(allowed(&dns, &Value::Text("1.1.1.1,1.0.0.1".into())));
        assert!(allowed(&dns, &Value::Text(String::new())));
        assert!(!allowed(&dns, &Value::Text("1.1.1.1 & calc".into())));
        for s in ["WinDefend", "mpssvc", "wuauserv", "NoSuchService"] {
            assert!(!allowed(&Setting::Service { name: s.into() }, &Value::Dword(3)), "{s}");
        }
    }

    #[test]
    fn helper_refuses_without_admin_rights() {
        if !security::elevated() {
            assert!(helper(Path::new("x"), "y").is_err());
        }
    }

    /// The real file checks, with this test process as the "app".
    #[test]
    fn plan_files_are_single_use() {
        let t = crate::testutil::TempDir::new();
        let f = t.path().join("p.json");
        let mut p = plan(vec![Action::Read]);
        (p.parent, p.created) = (std::process::id(), win::now());
        std::fs::write(&f, serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(read_plan(&f, &p.token).unwrap().actions, [Action::Read]);
        assert!(!f.exists(), "the plan is gone after one read");
        assert!(read_plan(&f, &p.token).is_err());
        // A plan written by a process that is not this program.
        p.parent = 4;
        std::fs::write(&f, serde_json::to_string(&p).unwrap()).unwrap();
        assert!(read_plan(&f, &p.token).is_err());
        assert!(!f.exists());
    }
}
