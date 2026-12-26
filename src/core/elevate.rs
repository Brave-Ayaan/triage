//! The elevated helper: how a few approved steps run as administrator.
//!
//! Windows asks once. After that one helper process waits on a private pipe until Triage closes,
//! and carries out the steps the user approves in Triage. The helper trusts nothing it is told:
//!
//! - it only talks to the process that started it, which must run from the same program file, and
//!   it ends when that process does;
//! - settings must be on the fixed list in [`allowed`], with values of the expected shape;
//! - for cleaning, only a rule id and paths are accepted, the rule runs again here, and only
//!   things it finds itself are moved;
//! - files are only restored to places those rules clean;
//! - the elevated undo area is a folder only administrators can write to.

use super::collect::{self, AdminReadings};
use super::config::Config;
use super::delete::{self, Guard, UndoArea};
use super::diskmap::{self, Sizes, Start};
use super::fix;
use super::investigate::trace::{self, Traced};
use super::paths::{admin_root, env_dir};
use super::prepare::Tell;
use super::scan::Control;
use super::settings::{Hive, RealSystem, Setting, System, Value};
use super::sleep;
use crate::cleaner::{self, Ctx, Item, Method};
use crate::win::pipe::{self, Wire};
use crate::win::{self, Owned, security};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Set {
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
    /// Read what only administrators can see. `timers` also watches the system timer for 10 s.
    Read {
        timers: bool,
    },
    /// What these cleaner rules find. Reads only.
    Measure {
        rules: Vec<String>,
    },
    /// How much is in these folders. Reads names and sizes only.
    Sizes(Vec<Start>),
    /// Record Windows' own events until the time is over or Triage says stop. Changes nothing.
    Trace {
        seconds: u32,
    },
    /// Reads what Windows knows about battery use and sleep: its energy log, sleep study and battery
    /// report. Changes nothing.
    Sleep,
    /// Part of "remove everything": deletes the elevated folder.
    RemoveAll,
}

impl Action {
    fn changes(&self) -> bool {
        !matches!(self, Action::Read { .. } | Action::Measure { .. } | Action::Sizes(_) | Action::Trace { .. } | Action::Sleep)
    }
}

#[derive(Serialize, Deserialize)]
enum Ask {
    Work(Request),
    /// Stop as soon as possible.
    Cancel,
}

#[derive(Default, Serialize, Deserialize)]
struct Request {
    actions: Vec<Action>,
    /// The user's protected paths, so the helper respects them too.
    protected: Vec<String>,
    undo_days: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Done {
    pub ok: bool,
    pub message: String,
    pub count: u32,
    pub bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    /// Step `.0` starts.
    Now(usize),
    /// Bytes handled so far in the running step.
    Bytes(u64),
    /// The result of the next step, sent at once so nothing is lost if the helper stops.
    Done(Done),
    Readings(Box<AdminReadings>),
    Found(HashMap<String, Vec<Item>>),
    Sizes(Vec<Sizes>),
    Traced(Box<Traced>),
    Tell(Tell),
    Sleep(Box<sleep::Locked>),
    /// An expired undo batch was emptied.
    Purged(String),
    End,
}

#[derive(Debug, Default)]
pub struct Results {
    pub done: Vec<Done>,
    pub readings: Option<AdminReadings>,
    pub found: HashMap<String, Vec<Item>>,
    pub sizes: Vec<Sizes>,
    pub traced: Option<Traced>,
    pub sleep: Option<sleep::Locked>,
    pub purged: Vec<String>,
    /// Why the steps without a result have none.
    pub lost: Option<String>,
}

impl Results {
    fn add(&mut self, r: Reply) {
        match r {
            Reply::Done(d) => self.done.push(d),
            Reply::Readings(a) => self.readings = Some(*a),
            Reply::Found(f) => self.found = f,
            Reply::Sizes(s) => self.sizes = s,
            Reply::Traced(t) => self.traced = Some(*t),
            Reply::Sleep(s) => self.sleep = Some(*s),
            Reply::Purged(b) => self.purged.push(b),
            Reply::Now(_) | Reply::Bytes(_) | Reply::Tell(_) | Reply::End => {}
        }
    }
}

/// DNS servers in a setting. Windows accepts commas, spaces and empty parts.
pub fn dns_list(t: &str) -> impl Iterator<Item = &str> {
    t.split([',', ' ', ';']).filter(|x| !x.is_empty())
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
                // Flags for one network adapter. Any number may have been there before.
                (p, "PnPCapabilities") if p.strip_prefix(NET_CLASS).is_some_and(digits) => small(u32::MAX),
                (p, n) if matches!(p.strip_prefix(APPROVED), Some("run" | "run32" | "startupfolder")) => {
                    !n.is_empty()
                        && !n.to_lowercase().starts_with("securityhealth")
                        && matches!(v, Value::Absent | Value::Bin(_))
                        && !matches!(v, Value::Bin(b) if b.len() != 12)
                }
                _ => false,
            }
        }
        // Automatic, manual or disabled, and only services that are not part of Windows.
        Setting::Service { name } => v.num().is_some_and(|n| (2..=4).contains(&n)) && third_party_service(name),
        Setting::Task { path } => {
            v.num().is_some_and(|n| n <= 1) && path.starts_with('\\') && !path.to_lowercase().starts_with(r"\microsoft\")
        }
        Setting::Dns { adapter } => {
            win::power::parse_guid(adapter).is_some()
                && v.text().is_some_and(|t| dns_list(t).all(|x| x.parse::<std::net::Ipv4Addr>().is_ok()))
        }
        Setting::Processor { plan, id, .. } => {
            let max = match id.as_str() {
                win::power::BOOST => 6,
                // Megahertz.
                win::power::MAX_MHZ | win::power::MAX_MHZ_FAST => 20_000,
                _ => 100,
            };
            win::power::parse_guid(plan).is_some() && win::power::PROCESSOR.iter().any(|p| p.0 == id) && v.num().is_some_and(|n| n <= max)
        }
        Setting::WakeTimers { plan } => win::power::parse_guid(plan).is_some() && v.num().is_some_and(|n| n <= 2),
        // Only what Windows itself lists as switchable, by its exact name.
        Setting::WakeDevice { name } => v.num().is_some_and(|n| n <= 1) && win::sleep::may_wake(name).is_ok(),
        // A program file on this PC that is not part of Windows.
        Setting::FullSpeed { exe } => {
            let p = Path::new(exe);
            matches!(v, Value::Absent | Value::Dword(1))
                && exe.to_lowercase().ends_with(".exe")
                && !exe.contains(['"', '/', '*', '?'])
                && !exe.split('\\').any(|x| x == "..")
                && exe.as_bytes().get(1) == Some(&b':')
                && p.is_absolute()
                && !delete::inside(p, &env_dir("SystemRoot"))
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

/// Places the elevated rules clean. Files are never put back anywhere else.
fn may_restore(p: &Path) -> bool {
    let win = env_dir("SystemRoot");
    let ours = ["Temp", "Minidump", "LiveKernelReports", "MEMORY.DMP"].map(|x| win.join(x));
    let programs = [env_dir("ProgramFiles"), env_dir("ProgramFiles(x86)")];
    ours.iter().chain(&programs).any(|d| delete::inside(p, d))
}

fn admin_area() -> Result<UndoArea, String> {
    security::admin_dir(&admin_root(), true)?;
    let root = admin_root().join("undo");
    security::admin_dir(&root, false)?;
    Ok(UndoArea { root, others: vec![] })
}

fn act(a: &Action, sys: &mut dyn System, area: &UndoArea, guard: &Guard, go: &mut dyn FnMut(Option<Reply>) -> bool) -> Done {
    let ok = |m: &str| Done { ok: true, message: m.into(), ..Default::default() };
    let done = |x: Result<(), String>| match x {
        Ok(()) => ok("done"),
        Err(message) => Done { message, ..Default::default() },
    };
    // Default settings on purpose: nothing from the user's files steers the helper.
    let rules = || (Ctx::real(&Config::default(), None), area, guard);
    match a {
        Action::Set { setting, value } if allowed(setting, value) => done(sys.write(setting, value)),
        Action::Set { .. } => done(Err("Triage may not change this setting".into())),
        Action::Clean { rule, batch, paths } => {
            let Some(rule) = cleaner::rule(rule).filter(|r| r.info().admin) else {
                return done(Err("unknown cleaner rule".into()));
            };
            if rule.info().method != Method::Move {
                return done(fix::run_command(rule.info().method));
            }
            let (ctx, area, guard) = rules();
            let items: Vec<_> = cleaner::find(rule, &ctx, guard, area).into_iter().filter(|i| paths.contains(&i.path)).collect();
            if items.is_empty() {
                return done(Err("nothing moved: these files are gone or in use since the preview".into()));
            }
            let (count, bytes, bad) = fix::move_items(area, guard, rule.info(), batch, &items, &mut |b| go(Some(Reply::Bytes(b))));
            Done { ok: count > 0, message: fix::move_message(count, &bad), count, bytes }
        }
        Action::Restore { batch } if !area.origins(batch).iter().all(|p| may_restore(p)) => {
            done(Err("its undo record names a place Triage never cleans".into()))
        }
        Action::Restore { batch } => match area.restore(batch) {
            (n, bad) if bad.is_empty() && n > 0 => ok("restored"),
            (_, bad) => done(Err(bad.first().cloned().unwrap_or(fix::MISSING.into()))),
        },
        Action::Purge { batch } => {
            let bytes = area.size(batch);
            Done { bytes, ..done(area.purge(batch)) }
        }
        Action::RestorePoint => match sys.restore_point() {
            Ok(()) => ok("ready (Windows reuses one made in the last 24 hours)"),
            e => done(e),
        },
        Action::Read { timers } => {
            let mut r = collect::admin_readings();
            if *timers {
                match fix::private_temp().and_then(|dir| win::power::timer_users(&dir, &mut || go(None))) {
                    Ok(v) => r.timers = Some(v),
                    Err(e) => r.timer_error = e,
                }
            }
            go(Some(Reply::Readings(Box::new(r))));
            ok("read")
        }
        Action::Measure { rules: ids } => {
            let (ctx, area, guard) = rules();
            let find = |id: &String| {
                let r = cleaner::rule(id).filter(|r| r.info().admin && r.info().method == Method::Move)?;
                Some((id.clone(), cleaner::find(r, &ctx, guard, area)))
            };
            let found = ids.iter().take_while(|_| go(None)).filter_map(find).collect();
            go(Some(Reply::Found(found)));
            ok("read")
        }
        Action::Sizes(list) if !list.iter().all(|s| diskmap::local(&s.path)) => done(Err("only folders on this PC can be measured".into())),
        Action::Sizes(list) => {
            let all = diskmap::sizes(list.clone(), &mut || go(None));
            go(Some(Reply::Sizes(all)));
            ok("read")
        }
        Action::Trace { seconds } => {
            let r = fix::private_temp().and_then(|dir| trace::record(&dir, (*seconds).clamp(5, 1800), &mut || go(None)));
            done(r.map(|t| {
                go(Some(Reply::Traced(Box::new(t))));
            }))
        }
        Action::Sleep => {
            let r = fix::private_temp().map(|dir| sleep::locked(&dir, &mut |t| go(t.map(Reply::Tell))));
            done(r.map(|s| {
                go(Some(Reply::Sleep(Box::new(s))));
            }))
        }
        Action::RemoveAll => done(delete::remove_own(&[admin_root()], &admin_root())),
    }
}

/// Runs the steps in order. Without the restore point the user asked for, nothing changes.
/// `go` passes replies on and returns false when the user wants to stop.
fn work(q: &Request, sys: &mut dyn System, area: &UndoArea, now: i64, go: &mut dyn FnMut(Option<Reply>) -> bool) {
    let guard = Guard::new(&q.protected, &[]);
    let mut stopped = None;
    for (i, a) in q.actions.iter().enumerate() {
        if !go(Some(Reply::Now(i))) {
            stopped.get_or_insert("stopped before this step");
        }
        let d = match stopped {
            Some(m) => Done { message: m.into(), ..Default::default() },
            None => act(a, sys, area, &guard, go),
        };
        if matches!(a, Action::RestorePoint) && !d.ok {
            stopped.get_or_insert("not done, because there is no restore point");
        }
        go(Some(Reply::Done(d)));
    }
    // After the steps, and never a batch that was just asked for: an undo must win over the clean-up.
    if q.actions.iter().any(|a| a.changes() && *a != Action::RemoveAll) {
        for b in area.expired(q.undo_days, now) {
            let wanted = q.actions.iter().any(|a| matches!(a, Action::Restore { batch } if *batch == b));
            if !wanted && area.purge(&b).is_ok() {
                go(Some(Reply::Purged(b)));
            }
        }
    }
    go(Some(Reply::End));
}

/// Answers requests until the other end closes.
fn serve(wire: &mut Wire, sys: &mut dyn System, area: &UndoArea) {
    while let Ok(m) = wire.recv::<Ask>() {
        let Ask::Work(q) = m else { continue };
        let mut on = true;
        work(&q, sys, area, win::now(), &mut |r| {
            if let Some(r) = r {
                on &= wire.send(&r).is_ok();
            }
            // Anything that arrives now, and a closed connection, both mean: stop.
            on &= matches!(wire.poll::<Ask>(), Ok(None));
            on
        });
    }
}

/// `triage apply-elevated <token> <process id>`: the helper process.
pub fn helper(token: &str, parent: u32) -> Result<(), String> {
    if !security::elevated() {
        return Err("this command is started by Triage itself, through the Windows prompt".into());
    }
    if token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("not a valid request".into());
    }
    let (mut wire, pid) = Wire::connect(token)?;
    security::enable_reading();
    let me = std::env::current_exe().ok().and_then(|p| delete::real_path(&p).ok());
    let other = win::procs::path(pid).and_then(|p| delete::real_path(Path::new(&p)).ok());
    if pid != parent || other.is_none() || other != me {
        return Err("this was not started by Triage".into());
    }
    let area = match admin_area() {
        Ok(a) => a,
        Err(e) => {
            // The reason must reach the user, so it answers the first request.
            let _ = wire.recv::<Ask>();
            wire.send(&Reply::Done(Done { message: e, ..Default::default() }))?;
            wire.delivered();
            return Ok(());
        }
    };
    if let Ok(dir) = fix::private_temp() {
        win::etw::clean(&dir);
    }
    serve(&mut wire, &mut RealSystem, &area);
    Ok(())
}

struct Link {
    wire: Wire,
    _child: Owned,
}
// SAFETY: a process handle may be used from any thread.
unsafe impl Send for Link {}

static LINK: Mutex<Option<Link>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

/// Whether administrator steps run right now. They can be stopped, not paused.
pub fn busy() -> bool {
    BUSY.load(Relaxed)
}

/// Whether administrator steps can run without another Windows prompt.
pub fn active() -> bool {
    ACTIVE.load(Relaxed) || security::elevated()
}

/// Shows the Windows prompt and connects to the helper. Does nothing when it is there already.
pub fn connect() -> Result<(), String> {
    if security::elevated() {
        return Ok(());
    }
    let mut link = LINK.lock().unwrap_or_else(PoisonError::into_inner);
    open(&mut link)
}

fn open(link: &mut Option<Link>) -> Result<(), String> {
    if link.is_some() {
        return Ok(());
    }
    let token = security::random_token();
    let wire = Wire::create(&token)?;
    let child = win::shell::start_elevated(&format!("apply-elevated {token} {}", std::process::id()))?;
    pipe::wake_when_gone(&child, &token);
    // SAFETY: the process handle is open.
    let pid = unsafe { windows::Win32::System::Threading::GetProcessId(child.0) };
    wire.accept(pid)?;
    *link = Some(Link { wire, _child: child });
    ACTIVE.store(true, Relaxed);
    Ok(())
}

/// How long the helper may take to stop reading.
const GIVE_UP: Duration = Duration::from_secs(5);

/// The connection, once nothing else uses it. `None` when the user stops waiting first.
fn hold(stop: &dyn Fn() -> bool) -> Option<MutexGuard<'static, Option<Link>>> {
    loop {
        match LINK.try_lock() {
            Ok(l) => return Some(l),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) if stop() => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Sends one request and collects the replies.
fn talk(wire: &mut Wire, q: Request, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(&Reply)) -> Results {
    let mut r = Results::default();
    let mut asked: Option<Instant> = None;
    let reads = !q.actions.iter().any(Action::changes);
    let mut sent = wire.send(&Ask::Work(q));
    while r.lost.is_none() {
        match sent.and_then(|_| wire.poll::<Reply>()) {
            Ok(Some(Reply::End)) => break,
            Ok(Some(m)) => {
                each(&m);
                r.add(m);
            }
            Ok(None) => {
                match asked {
                    None if stop() => {
                        asked = Some(Instant::now());
                        let _ = wire.send(&Ask::Cancel);
                    }
                    // Nothing is half done, so nobody has to wait for a helper that hangs in Windows.
                    Some(at) if reads && at.elapsed() > GIVE_UP => r.lost = Some("the helper did not stop in time".into()),
                    _ => {}
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => r.lost = Some(e),
        }
        sent = Ok(());
    }
    r
}

/// Runs steps as administrator and waits for them. Called off the UI thread. An error means that
/// nothing was started. Steps without a result in `done` may or may not have happened.
pub fn run(cfg: &Config, actions: Vec<Action>, ctl: &Control, each: &mut dyn FnMut(&Reply)) -> Result<Results, String> {
    run_until(cfg, actions, false, &|| ctl.cancelled(), each)
}

/// The battery and sleep reports. In the background it stops as soon as something else needs the helper.
pub fn reports(cfg: &Config, background: bool, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(Tell)) -> Result<sleep::Locked, String> {
    let r = run_until(cfg, vec![Action::Sleep], background, stop, &mut |r| {
        if let Reply::Tell(t) = r {
            tell(t.clone());
        }
    })?;
    let why = r.lost.or(r.done.into_iter().find(|d| !d.ok).map(|d| d.message));
    r.sleep.ok_or(why.unwrap_or("Windows did not give the reports".into()))
}

/// How many wait for the helper, apart from work in the background.
static WAITING: AtomicU32 = AtomicU32::new(0);

fn run_until(
    cfg: &Config,
    actions: Vec<Action>,
    background: bool,
    stop: &dyn Fn() -> bool,
    each: &mut dyn FnMut(&Reply),
) -> Result<Results, String> {
    let stop = &|| stop() || background && WAITING.load(Relaxed) > 0;
    if cfg.broken && actions.iter().any(Action::changes) {
        return Err("config.toml has a mistake, so your protected folders are unknown. Repair it first".into());
    }
    let last = actions.contains(&Action::RemoveAll);
    let q = Request { actions, protected: cfg.cleaner.protected.clone(), undo_days: cfg.cleaner.undo_days };
    if security::elevated() {
        // Already administrator: no helper needed.
        let area = admin_area()?;
        let mut r = Results::default();
        work(&q, &mut RealSystem, &area, win::now(), &mut |m| {
            if let Some(m) = m {
                each(&m);
                r.add(m);
            }
            !stop()
        });
        return Ok(r);
    }
    WAITING.fetch_add(!background as u32, Relaxed);
    let link = hold(stop);
    WAITING.fetch_sub(!background as u32, Relaxed);
    let mut link = link.ok_or("stopped before it began")?;
    if background && link.is_none() {
        // Only what the user does may show the Windows prompt.
        return Err("there is no helper".into());
    }
    open(&mut link)?;
    let l = link.as_mut().ok_or("the helper is not there")?;
    BUSY.store(!background, Relaxed);
    let r = talk(&mut l.wire, q, stop, each);
    BUSY.store(false, Relaxed);
    // The helper checked its folder when it started. Without the folder a new one has to begin.
    if r.lost.is_some() || last {
        *link = None;
        ACTIVE.store(false, Relaxed);
    }
    Ok(r)
}

/// What the elevated cleaner rules find, when there is a helper. Never asks for one.
pub fn measure(cfg: &Config, rules: &[&str], cancel: Option<&AtomicBool>) -> HashMap<String, Vec<Item>> {
    if rules.is_empty() || !ACTIVE.load(Relaxed) {
        return HashMap::new();
    }
    let a = Action::Measure { rules: rules.iter().map(|r| r.to_string()).collect() };
    run_until(cfg, vec![a], false, &|| cancel.is_some_and(|c| c.load(Relaxed)), &mut |_| ()).map(|r| r.found).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;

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
        assert!(!allowed(&Setting::machine(run, "SecurityHealth"), &Value::Bin(vec![3; 12])));
        assert!(!allowed(&Setting::machine(r"Software\Microsoft\Windows\CurrentVersion\Run", "App"), &Value::Text("evil.exe".into())));
        assert!(!allowed(&Setting::machine(r"SOFTWARE\Policies\Microsoft\Windows Defender", "DisableAntiSpyware"), &Value::Dword(1)));
        let task = |p: &str| Setting::Task { path: p.into() };
        assert!(allowed(&task(r"\Acme Updater"), &Value::Dword(0)));
        assert!(!allowed(&task(r"\Microsoft\Windows\WindowsUpdate\Scheduled Start"), &Value::Dword(0)));
        let dns = Setting::Dns { adapter: "{4d36e972-e325-11ce-bfc1-08002be10318}".into() };
        for t in ["1.1.1.1,1.0.0.1", "", "1.1.1.1, 8.8.8.8", "1.1.1.1,"] {
            assert!(allowed(&dns, &Value::Text(t.into())), "{t}");
        }
        assert!(!allowed(&dns, &Value::Text("1.1.1.1 & calc".into())));
        let cpu = |id: &str| Setting::Processor { plan: win::power::BALANCED.into(), id: id.into(), ac: true };
        assert!(allowed(&cpu(win::power::MAX_STATE), &Value::Dword(100)) && allowed(&cpu(win::power::BOOST), &Value::Dword(1)));
        assert!(!allowed(&cpu(win::power::MAX_STATE), &Value::Dword(101)) && !allowed(&cpu(win::power::BOOST), &Value::Absent));
        assert!(!allowed(&cpu("7516b95f-f776-4464-8c53-06167f40cc99"), &Value::Dword(1)), "only processor settings");
        let timers = |plan: &str, n| allowed(&Setting::WakeTimers { plan: plan.into() }, &Value::Dword(n));
        assert!(timers(win::power::BALANCED, 0) && !timers(win::power::BALANCED, 3) && !timers("x & calc", 0));
        for name in ["", "NONE", "/all", "no such device\" & calc"] {
            assert!(!allowed(&Setting::WakeDevice { name: name.into() }, &Value::Dword(0)), "{name}");
        }
        let app = |p: &str| allowed(&Setting::FullSpeed { exe: p.into() }, &Value::Dword(1));
        assert!(app(r"C:\Apps\Editor\editor.exe"));
        assert!(!app(r"C:\Apps\a.exe /x") && !app(r"C:\Apps\..\Windows\a.exe") && !app(r"\server\a.exe") && !app("a.exe"));
        assert!(!app(&win::shell::system_exe("cmd.exe").to_string_lossy()));
        for s in ["WinDefend", "mpssvc", "wuauserv", "NoSuchService"] {
            assert!(!allowed(&Setting::Service { name: s.into() }, &Value::Dword(3)), "{s}");
        }
    }

    #[test]
    fn helper_refuses_without_admin_rights() {
        if !security::elevated() {
            assert!(helper(&"a".repeat(64), 4).unwrap_err().contains("started by Triage"));
        }
    }

    #[test]
    fn restores_only_where_rules_clean() {
        let win = env_dir("SystemRoot");
        assert!(may_restore(&win.join(r"Temp\a.tmp")) && may_restore(&env_dir("ProgramFiles").join(r"Old\a.dll")));
        assert!(!may_restore(&win.join(r"System32\evil.dll")) && !may_restore(Path::new(r"C:\Users\x\a")));
    }

    fn area(t: &TempDir) -> UndoArea {
        UndoArea { root: t.path().join("undo"), others: vec![] }
    }

    fn all(q: &Request, sys: &mut dyn System, area: &UndoArea, now: i64) -> Results {
        let mut r = Results::default();
        work(q, sys, area, now, &mut |m| {
            m.into_iter().for_each(|m| r.add(m));
            true
        });
        r
    }

    fn hw(value: u32) -> Action {
        Action::Set {
            setting: Setting::machine(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode"),
            value: Value::Dword(value),
        }
    }

    #[test]
    fn one_bad_step_does_not_stop_the_others() {
        let t = TempDir::new();
        let mut sys = MockSystem::default();
        let evil = Action::Set { setting: Setting::machine(r"SOFTWARE\X", "y"), value: Value::Dword(1) };
        let q = Request {
            actions: vec![evil, hw(2), Action::Clean { rule: "temp_files".into(), batch: "1-1-1".into(), paths: vec![] }],
            ..Default::default()
        };
        let r = all(&q, &mut sys, &area(&t), 0);
        assert_eq!(r.done.iter().map(|d| d.ok).collect::<Vec<_>>(), [false, true, false], "{:?}", r.done);
        assert_eq!(sys.values.len(), 1);
    }

    #[test]
    fn nothing_happens_without_the_restore_point() {
        let t = TempDir::new();
        let mut sys = MockSystem::default();
        let r = all(&Request { actions: vec![Action::RestorePoint, hw(2), hw(1)], ..Default::default() }, &mut sys, &area(&t), 0);
        assert!(r.done.len() == 3 && r.done.iter().all(|d| !d.ok) && sys.values.is_empty());
        assert!(r.done[2].message.contains("no restore point"));
    }

    /// Every elevated rule runs in the helper and finds only what it finds itself.
    #[test]
    fn elevated_rules_take_no_foreign_paths() {
        let t = TempDir::new();
        let (a, mine) = (area(&t), t.file("mine.txt", 9));
        for r in cleaner::rules().iter().map(|r| r.info()).filter(|i| i.admin && i.method == Method::Move) {
            let clean = Action::Clean { rule: r.id.into(), batch: "1-1-1".into(), paths: vec![mine.clone()] };
            let d = all(&Request { actions: vec![clean], ..Default::default() }, &mut MockSystem::default(), &a, 0).done;
            assert!(!d[0].ok && d[0].message.contains("nothing moved"), "{}: {d:?}", r.id);
        }
        assert!(mine.exists());
    }

    /// An undo that arrives after the last day still wins over the clean-up.
    #[test]
    fn expired_batches_go_after_the_work() {
        let t = TempDir::new();
        let a = area(&t);
        for (batch, name) in [("1000-1-0", "old"), ("1000-1-1", "wanted")] {
            let f = t.file(&format!(r"cache\{name}"), 3);
            a.take(&Guard::default(), batch, &t.path().join("cache"), &f, 3).unwrap();
        }
        let q = |actions| Request { actions, undo_days: 7, ..Default::default() };
        let late = 1000 + 30 * 86_400;
        assert!(all(&q(vec![Action::Measure { rules: vec![] }]), &mut MockSystem::default(), &a, late).purged.is_empty());
        let r = all(&q(vec![Action::Restore { batch: "1000-1-1".into() }]), &mut MockSystem::default(), &a, late);
        assert_eq!(r.purged, ["1000-1-0"]);
        // The test folder is not one of the places files may go back to, so it stays in the undo area.
        assert!(!r.done[0].ok && a.size("1000-1-1") == 3);
    }

    /// The real pipe, with this process on both ends and a mock system behind it.
    #[test]
    fn talks_to_the_helper() {
        let t = TempDir::new();
        let token = security::random_token();
        let mut wire = Wire::create(&token).unwrap();
        let a = area(&t);
        let h = std::thread::spawn(move || {
            let mut sys = MockSystem::default();
            serve(&mut Wire::connect(&token).unwrap().0, &mut sys, &a);
            sys
        });
        wire.accept(std::process::id()).unwrap();
        let q = |actions| Request { actions, ..Default::default() };
        for n in [1, 2] {
            let r = talk(&mut wire, q(vec![hw(n)]), &|| false, &mut |_| ());
            assert!(r.done[0].ok && r.lost.is_none(), "{r:?}");
        }
        drop(wire);
        assert_eq!(h.join().unwrap().values.values().collect::<Vec<_>>(), [&Value::Dword(2)]);
    }

    /// A report of Windows that hangs must not hold the scan. A step that changes something is waited for.
    #[test]
    fn a_helper_that_hangs_is_given_up() {
        let start = |actions: Vec<Action>, wait: u64| {
            let token = security::random_token();
            let mut wire = Wire::create(&token).unwrap();
            let h = std::thread::spawn(move || {
                let mut w = Wire::connect(&token).unwrap().0;
                let _: Ask = w.recv().unwrap();
                std::thread::sleep(Duration::from_secs(wait));
                let _ = w.send(&Reply::Done(Done { ok: true, ..Default::default() }));
                let _ = w.send(&Reply::End);
                w.delivered();
            });
            wire.accept(std::process::id()).unwrap();
            let at = Instant::now();
            let r = talk(&mut wire, Request { actions, ..Default::default() }, &|| true, &mut |_| ());
            let took = at.elapsed();
            drop(wire);
            h.join().unwrap();
            (r, took)
        };
        let (r, took) = start(vec![Action::Sleep], GIVE_UP.as_secs() + 3);
        assert!(r.lost.is_some() && took < GIVE_UP + Duration::from_secs(2), "{took:?}");
        let (r, _) = start(vec![hw(1)], GIVE_UP.as_secs() + 1);
        assert!(r.lost.is_none() && r.done[0].ok, "{r:?}");
    }

    /// Something else may use the helper for a long time, and stopping works all the same.
    #[test]
    fn waiting_for_the_helper_can_be_stopped() {
        let _busy = LINK.lock().unwrap_or_else(PoisonError::into_inner);
        std::thread::spawn(|| assert!(hold(&|| true).is_none())).join().unwrap();
    }

    /// What prepares a scan must never make a fix wait.
    #[test]
    fn work_in_the_background_gives_way() {
        WAITING.fetch_add(1, Relaxed);
        let r = run_until(&Config::default(), vec![Action::Sleep], true, &|| false, &mut |_| ());
        WAITING.fetch_sub(1, Relaxed);
        // On a PC that runs the tests as administrator there is no helper to wait for.
        assert!(r.is_err() || security::elevated());
    }

    #[test]
    fn a_helper_that_dies_leaves_what_it_finished() {
        let token = security::random_token();
        let mut wire = Wire::create(&token).unwrap();
        let h = std::thread::spawn(move || {
            let mut w = Wire::connect(&token).unwrap().0;
            let _: Ask = w.recv().unwrap();
            w.send(&Reply::Done(Done { ok: true, ..Default::default() })).unwrap();
            // Closing at once would drop what the other end has not read yet.
            std::thread::sleep(Duration::from_millis(200));
        });
        wire.accept(std::process::id()).unwrap();
        let r = talk(&mut wire, Request { actions: vec![hw(1), hw(2)], ..Default::default() }, &|| false, &mut |_| ());
        assert!(r.done.len() == 1 && r.lost.is_some());
        h.join().unwrap();
    }
}
