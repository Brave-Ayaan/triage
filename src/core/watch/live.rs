//! The watcher at work: sleeps, looks around every few seconds, and hands what it sees to the rules.
//! Heavy work, such as asking for every scheduled task or showing a notification, happens in a
//! child process that ends right after, so this one stays small.

use super::control::{NO_WINDOW, names};
use super::engine::{Engine, GameUse, Hands, Now, Screen};
use super::store::{self, Alert, Beat, Say};
use super::{Mode, Rule, guard, whole};
use crate::core::changes::{Kind, Log};
use crate::core::collect;
use crate::core::config::{self, Config};
use crate::core::model::Change;
use crate::core::paths::Paths;
use crate::core::prelude::{file_name, same_exe};
use crate::core::sampler::{parse_engine, parse_luid};
use crate::core::settings::{RealSystem, Setting, System, Value};
use crate::win::listen::{Ears, Health, Pick, Tray, Woke};
use crate::win::{self, ask, listen, pdh, procs};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

/// Seconds between two looks, plugged in and on battery.
const TICK: (u64, u64) = (10, 30);
/// A sign of life, and the least a look at the settings happens without any event.
const BEAT: i64 = 120;
const SETTINGS: i64 = 600;
const DRIVES: i64 = 300;
/// How often it looks for new startup entries without any event. Scheduled tasks give none.
const INVENTORY: i64 = 6 * 3600;

/// What the child process finds out.
#[derive(Default, Serialize, Deserialize)]
pub struct Inventory {
    pub starts: Vec<(String, String)>,
    /// (id, dedicated, bytes) of every graphics chip.
    pub chips: Vec<(u64, bool, u64)>,
}

/// Services for one session have a new name at every sign-in: "Name_5f2a1".
fn lasting(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((n, id)) if id.len() >= 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) => n,
        _ => name,
    }
}

/// "Updater_1.2.33" is the same program after an update: every version reads as "#".
fn versionless(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for part in name.split_inclusive(|c: char| !c.is_ascii_digit() && c != '.') {
        let n = part.trim_end_matches(|c: char| !c.is_ascii_digit());
        let version = n.contains('.') && n.split('.').all(|x| !x.is_empty());
        out += if version { "#" } else { n };
        out += &part[n.len()..];
    }
    out
}

/// Runs in the child process.
pub fn inventory() -> Inventory {
    let own = super::control::task_name().unwrap_or_default();
    let mine = |n: &str| n == crate::core::ops::TASK || n == own;
    let starts = collect::startup().into_iter().filter(|s| s.on && !mine(&s.name));
    Inventory {
        starts: starts.map(|s| (versionless(lasting(&s.setting.to_string())).to_lowercase(), s.name)).collect(),
        chips: win::gpu::list().iter().map(|g| (g.luid, g.dedicated, g.vram)).collect(),
    }
}

fn child(args: &[&str]) -> Result<Command, String> {
    // In tests this program is the test runner, which would run every test again.
    if cfg!(test) {
        return Err("no child processes in tests".into());
    }
    let mut c = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    c.args(args).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(c)
}

/// Opens Triage in a window of the terminal the user chose in Windows, at an alert if there is one.
pub fn open_app(alert: Option<&str>) -> Result<(), String> {
    const NEW_CONSOLE: u32 = 0x10;
    if cfg!(test) {
        return Err("no child processes in tests".into());
    }
    let mut c = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    if let Some(id) = alert {
        c.args(["watch", "open", id]);
    }
    c.creation_flags(NEW_CONSOLE).spawn().map(drop).map_err(|e| e.to_string())
}

/// What the watcher does for real. `trying` shows it on the terminal instead.
struct Do<'a> {
    cfg: &'a Config,
    paths: &'a Paths,
    trying: bool,
    children: &'a mut Vec<Child>,
}

impl Hands for Do<'_> {
    fn read(&self, s: &Setting) -> Result<Value, String> {
        RealSystem.read(s)
    }
    fn fix(&mut self, rule: Rule, title: &str, c: &Change) -> Result<u32, String> {
        if self.trying {
            return Err("this is only a try".into());
        }
        guard::fix(rule, title, c, self.cfg, self.paths, &mut RealSystem)
    }
    fn undo(&mut self, id: u32) -> Result<(), String> {
        if self.trying {
            return Err("this is only a try".into());
        }
        guard::undo(id, self.cfg, self.paths, &mut RealSystem)
    }
    fn toast(&mut self, a: &Alert) {
        if self.trying {
            println!("{}\n  {}\n  before: {}", a.title, a.text, a.before.join("; "));
        } else if let Ok(c) = child(&["watch", "show", a.id()]).and_then(|mut c| c.spawn().map_err(|e| e.to_string())) {
            self.children.push(c);
        }
    }
}

/// Counters that cost next to nothing. Missing ones read as "n/a".
const COUNTERS: [&str; 4] = [
    r"\Processor Information(_Total)\% Performance Limit",
    r"\Thermal Zone Information(*)\Temperature",
    r"\Thermal Zone Information(*)\Throttle Reasons",
    r"\Thermal Zone Information(*)\% Passive Limit",
];
const GRAPHICS: [&str; 3] =
    [r"\GPU Engine(*)\Utilization Percentage", r"\GPU Adapter Memory(*)\Dedicated Usage", r"\GPU Adapter Memory(*)\Shared Usage"];

/// Comes before the readings of this moment.
const NOW: &str = "Right now:";
/// How long whoever asked has to read the answer.
const READ: Duration = Duration::from_millis(300);

struct Watch {
    paths: Paths,
    cfg: Config,
    cfg_time: Option<SystemTime>,
    trying: bool,
    engine: Engine,
    counters: Option<pdh::Query>,
    graphics: Option<pdh::Query>,
    /// The graphics chips by their id, as far as they can be asked for a temperature.
    cards: Vec<(u64, win::gpu::Sensor)>,
    drive_temp: Option<f32>,
    chips: Vec<(u64, bool, u64)>,
    exempt: Vec<String>,
    asked: Option<(Receiver<Inventory>, Instant, Child)>,
    children: Vec<Child>,
    last: Option<Instant>,
    looked: i64,
    drives: i64,
    listed: i64,
    crash: i64,
    settings: bool,
    startup: bool,
    log: bool,
}

impl Watch {
    fn reload(&mut self) {
        let time = std::fs::metadata(self.paths.config_file()).and_then(|m| m.modified()).ok();
        if time != self.cfg_time {
            self.cfg_time = time;
            let mode = self.cfg.watcher.mode.clone();
            let new = config::load(&self.paths).0;
            // Somebody may be in the middle of writing it.
            if new.broken {
                (self.cfg.broken, self.cfg_time) = (true, None);
                return;
            }
            self.cfg = new;
            if self.trying {
                self.cfg.watcher.mode = mode;
            }
        }
    }

    /// One look around.
    fn tick(&mut self) {
        self.reload();
        self.children.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        let time = win::now();
        let seconds = self.last.replace(Instant::now()).map_or(0.0, |l| l.elapsed().as_secs_f32());
        let power = win::power::status();
        let on_ac = power.ACLineStatus != 0;
        let battery = (power.BatteryFlag & 128 == 0 && power.BatteryLifePercent <= 100).then_some(power.BatteryLifePercent as f32);
        let mut now = Now {
            time,
            seconds,
            on_ac,
            battery,
            idle: listen::idle(),
            awake: win::power::kept_awake().is_some_and(|k| k.1),
            busy: listen::disturbs(),
            focused: procs::focused(),
            limit: 100.0,
            free: listen::free_memory(),
            procs: procs::list(false),
            ..Default::default()
        };
        if let Some(q) = &self.counters {
            q.collect();
            now.limit = q.value(0).unwrap_or(100.0) as f32;
            // Whole kelvins. Some firmware reports a fixed dummy value.
            let hottest = q.array(1).iter().map(|x| x.1 as f32 - 273.15).fold(0.0f32, f32::max);
            now.temp = (30.0..115.0).contains(&hottest).then_some(hottest);
            let limits = q.array(3);
            // A zone at its full limit slows nothing down, whatever its reason says.
            let slowed = |n: &String| limits.iter().any(|l| l.0 == *n && l.1 > 0.0 && l.1 < 100.0);
            let why = q.array(2).iter().filter(|x| slowed(&x.0)).fold(0, |a, x| a | x.1 as u32);
            now.zone = (why & 1 != 0, why & 2 != 0);
        }
        self.graphics(&mut now);
        now.game = self.game(&now.procs);
        if self.settings || self.engine.unsure || time - self.looked >= SETTINGS {
            (self.settings, self.looked) = (false, time);
            let list = win::display::list();
            now.screens = Some(list.into_iter().map(|d| Screen { title: d.title(), device: d.device, rates: d.rates }).collect());
            self.exempt = self.exempted();
        }
        let is = |p: &procs::Proc, exe: &str| same_exe(&p.name, file_name(exe));
        let slow = |exe: &String| {
            let mut mine = now.procs.iter().filter(|p| is(p, exe));
            mine.any(|p| procs::eco(p.pid) && procs::path(p.pid).is_some_and(|x| x.eq_ignore_ascii_case(exe)))
        };
        now.slowed = self.exempt.iter().filter(|e| slow(e)).cloned().collect();
        if time - self.drives >= DRIVES {
            self.drives = time;
            now.space = Some(win::disks::volumes());
            self.drive_temp = win::disks::system_temp();
        }
        now.drive_temp = self.drive_temp;
        if std::mem::take(&mut self.log) {
            // The line that woke it up may also be a new service.
            self.startup = true;
            let filter = "*[System[Provider[@Name='Display'] and EventID=4101]]";
            let list = win::events::query("System", filter, 20).unwrap_or_default();
            let new: Vec<i64> = list.iter().filter_map(|x| win::events::time(x)).filter(|t| *t > self.crash).collect();
            now.crashes = new.len() as u32;
            self.crash = new.into_iter().max().unwrap_or(self.crash);
        }
        // Installers write several entries, so it looks a moment later, and not again and again.
        if time - self.listed >= INVENTORY || self.startup && time - self.listed >= 60 {
            (self.listed, self.startup) = (time, false);
            self.ask();
        }
        if let Some((r, since, c)) = &mut self.asked {
            match r.try_recv() {
                Ok(i) => {
                    (self.asked, self.chips) = (None, i.chips);
                    self.cards = self.chips.iter().filter_map(|c| Some((c.0, win::gpu::Sensor::open(c.0)?))).collect();
                    now.starts = Some(i.starts);
                }
                Err(TryRecvError::Empty) if since.elapsed() < Duration::from_secs(120) => {}
                // It failed, or hangs.
                Err(_) => {
                    let _ = c.kill();
                    self.asked = None;
                }
            }
        }
        let mut hands = Do { cfg: &self.cfg, paths: &self.paths, trying: self.trying, children: &mut self.children };
        self.engine.step(&self.cfg, &now, &mut hands);
        if std::mem::take(&mut self.engine.dirty) {
            let _ = store::save_state(&self.paths, &self.engine.state);
        }
    }

    /// Lets a child process make the list of what starts with Windows.
    fn ask(&mut self) {
        if self.asked.is_some() {
            return;
        }
        let Some(mut c) = child(&["watch", "list"]).ok().and_then(|mut c| c.stdout(Stdio::piped()).spawn().ok()) else { return };
        let Some(mut text) = c.stdout.take() else { return };
        let (tx, rx) = channel();
        self.asked = Some((rx, Instant::now(), c));
        let wait = move || {
            let mut b = Vec::new();
            if text.read_to_end(&mut b).is_ok()
                && let Ok(i) = serde_json::from_slice(&b)
            {
                let _ = tx.send(i);
            }
        };
        let _ = std::thread::Builder::new().stack_size(128 * 1024).spawn(wait);
    }

    /// Programs Triage took out of power throttling.
    fn exempted(&self) -> Vec<String> {
        let log = Log::open(self.paths.changes(), String::new());
        let one = |i: &u32| match &log.get(*i)?.kind {
            Kind::Setting { setting: Setting::FullSpeed { exe }, new: Value::Dword(1), .. } => Some(exe.clone()),
            _ => None,
        };
        log.active().iter().filter_map(one).collect()
    }

    /// How much each program uses the graphics, and how warm the chips are that work.
    fn graphics(&self, now: &mut Now) {
        let Some(q) = &self.graphics else { return };
        q.collect();
        let mut engines: HashMap<(u64, String), f32> = HashMap::new();
        let mut programs: HashMap<u32, f32> = HashMap::new();
        for (n, v) in q.array(0).into_iter().filter(|x| x.1 > 0.0) {
            let Some((pid, luid, engine, _)) = parse_engine(&n) else { continue };
            *engines.entry((luid, engine.into())).or_default() += v as f32;
            let most = programs.entry(pid).or_default();
            *most = most.max(v as f32);
        }
        now.gpu = programs.into_iter().collect();
        let works = |luid| engines.iter().any(|e| e.0.0 == luid && *e.1 >= 3.0);
        now.gpu_temp = self.cards.iter().filter(|c| works(c.0)).filter_map(|c| c.1.read().0).reduce(f32::max);
    }

    /// The listed game that runs, and which chip it uses.
    fn game(&self, all: &[procs::Proc]) -> Option<GameUse> {
        let list = &self.cfg.games.list;
        let p = all.iter().find(|p| list.iter().any(|g| same_exe(&p.name, g)))?;
        let name = super::engine::program(&p.name).to_string();
        let mut out = GameUse { name, path: procs::path(p.pid).unwrap_or_default(), ..Default::default() };
        let both = self.chips.iter().any(|c| c.1) && self.chips.iter().any(|c| !c.1);
        let card = self.chips.iter().find(|c| c.1);
        // A chip that is on neither list may be new, and says nothing.
        let dedicated = |luid| self.chips.iter().find(|c| c.0 == luid).map(|c| c.1);
        let Some(q) = &self.graphics else { return Some(out) };
        if both && !out.path.is_empty() {
            let (mut small, mut large) = (0.0, 0.0);
            for (n, v) in q.array(0) {
                if let Some((pid, luid, _, kind)) = parse_engine(&n)
                    && pid == p.pid
                    && kind == "3D"
                {
                    match dedicated(luid) {
                        Some(true) => large += v,
                        Some(false) => small += v,
                        None => {}
                    }
                }
            }
            out.small = small >= 5.0 && small > large;
        }
        if let Some((luid, _, total)) = card {
            let sum = |i: usize| q.array(i).iter().filter(|x| parse_luid(&x.0) == Some(*luid)).map(|x| x.1 as u64).sum();
            out.vram = Some((sum(1), sum(2), *total));
        }
        Some(out)
    }

    fn tray(&self) -> Option<Tray> {
        if !self.cfg.watcher.tray || self.trying {
            return None;
        }
        let now = win::now();
        let all = store::alerts(&self.paths);
        let day: Vec<&Alert> = all.iter().filter(|a| a.rule.is_some() && now - a.time < 86_400).collect();
        let bad = |a: &&Alert| matches!(a.rule, Some(Rule::Heat | Rule::Driver | Rule::Disk));
        let health = match day.len() {
            0 => Health::Calm,
            _ if day.iter().any(bad) => Health::Bad,
            _ => Health::Told,
        };
        let tip = match day.len() {
            _ if self.engine.paused(now) => "Triage watcher: paused".into(),
            0 => "Triage watcher: nothing in the last day".into(),
            n => format!("Triage watcher: {} in the last day", crate::core::fmt::count(n as u64, "alert")),
        };
        // The part about the PC and the program that uses most. The rest is one click away.
        let tip = self.engine.readings.iter().take(2).fold(tip, |a, l| format!("{a}\n{l}"));
        Some(Tray { health, tip, recent: day.iter().rev().take(5).map(|a| a.title.clone()).collect() })
    }

    /// What `triage lag` and the window of the watcher get: lines of plain text.
    fn lag(&self) -> String {
        let mut lines = self.engine.ring.explain(win::now(), 30);
        lines.push(NOW.into());
        lines.extend(self.engine.readings.iter().cloned());
        lines.iter_mut().for_each(|l| *l = l.chars().take(300).collect());
        lines.truncate(20);
        lines.join("\n")
    }
}

/// Runs until somebody turns the watcher off or the user signs out. `trying` is a look at what it
/// would say: it registers nothing, shows nothing outside the terminal and changes nothing.
pub fn run(paths: Paths, trying: Option<Duration>) -> Result<(), String> {
    let (mut cfg, _) = config::load(&paths);
    if trying.is_some() {
        cfg.watcher.mode = "tell".into();
    }
    if whole(&cfg) == Mode::Off {
        return Ok(());
    }
    let n = names(&paths);
    let Some(_only) = listen::only_one(&n.lock) else { return Err("the watcher runs already".into()) };
    let mut ears = Ears::new(&n.stop)?;
    // Without it everything but `triage lag` still works.
    let mut server = ask::Server::new(&n.pipe).ok();
    let (time, me) = (win::now(), std::process::id());
    let created = procs::list(false).iter().find(|p| p.pid == me).map_or(0, |p| p.created);
    let mut beat = Beat { pid: me, created, started: time, time, stopped: false };
    store::save_beat(&paths, &beat)?;
    let mut w = Watch {
        engine: Engine::new(paths.clone(), procs::processors()),
        paths: paths.clone(),
        cfg,
        cfg_time: None,
        trying: trying.is_some(),
        counters: pdh::Query::new(&COUNTERS),
        graphics: pdh::Query::new(&GRAPHICS),
        cards: vec![],
        drive_temp: None,
        chips: vec![],
        exempt: vec![],
        asked: None,
        children: vec![],
        last: None,
        looked: 0,
        drives: 0,
        listed: 0,
        crash: time,
        settings: true,
        startup: false,
        log: false,
    };
    let start = Instant::now();
    let mut due = Instant::now();
    let (mut ticks, mut tidied) = (0u32, 0);
    let mut close: Option<Instant> = None;
    let end = 'watch: loop {
        let left = close.unwrap_or(due).min(due).saturating_duration_since(Instant::now());
        let woke = ears.wait(left.as_millis() as u32, server.as_ref().map(|s| s.event()));
        for x in &woke {
            match x {
                Woke::Stop => break 'watch Ok(()),
                Woke::Settings => w.settings = true,
                Woke::Startup => w.startup = true,
                Woke::Log => w.log = true,
                Woke::Tray(Pick::Alert(i)) => {
                    let all = store::alerts(&paths);
                    let newest = all.iter().rev().filter(|a| a.rule.is_some()).nth(*i);
                    let _ = open_app(newest.map(|a| a.id()));
                }
                Woke::Tray(Pick::Open) => drop(open_app(None)),
                Woke::Tray(Pick::Pause) => drop(store::answer(&paths, Say::Pause(win::now() + 3600))),
                // Removes the task and everything else. That needs COM, and ends this process too.
                Woke::Tray(Pick::Off) => drop(child(&["watch", "off"]).map(|mut c| c.spawn())),
                Woke::Pipe => {}
            }
        }
        // Whoever asks wants to know about now. Twice a second is often enough for anybody.
        let old = w.last.is_none_or(|l| l.elapsed() >= Duration::from_secs(2));
        let asked = woke.contains(&Woke::Pipe);
        if Instant::now() >= due || asked && old {
            w.tick();
            ticks += 1;
            if whole(&w.cfg) == Mode::Off {
                break Ok(());
            }
            let on_ac = win::power::status().ACLineStatus != 0;
            due = Instant::now() + Duration::from_secs(if on_ac { TICK.0 } else { TICK.1 });
            ears.tray(w.tray());
        }
        // Only then does the reader know that this was all.
        if close.is_some_and(|c| Instant::now() >= c) {
            close = None;
            if let Some(s) = &mut server {
                s.close_old();
            }
        }
        if asked && let Some(s) = &mut server {
            close = Some(Instant::now() + READ);
            // An end that is used up would wake the loop for ever.
            if s.answer(&w.lag()).is_err() {
                // The old end has to go first, because only one may have the name.
                drop(server.take());
                server = ask::Server::new(&n.pipe).ok();
            }
        }
        let now = win::now();
        if (now - beat.time).abs() >= BEAT {
            beat.time = now;
            let _ = store::save_beat(&paths, &beat);
        }
        if (now - tidied).abs() >= 86_400 {
            tidied = now;
            w.engine.tidy(now);
        }
        // Starting needs memory that is never used again.
        if ticks == 3 {
            ticks += 1;
            listen::trim_memory();
        }
        if trying.is_some_and(|t| start.elapsed() >= t) {
            break Ok(());
        }
    };
    if trying.is_some() {
        let (set, own) = listen::own_memory();
        println!("{}", w.engine.readings.join("\n"));
        println!("{} KB working set, {} KB private, {} looks", set / 1024, own / 1024, ticks);
    }
    // Nobody is left to do it later.
    let mut hands = Do { cfg: &w.cfg, paths: &paths, trying: w.trying, children: &mut w.children };
    w.engine.stop_cooling(&mut hands);
    beat.stopped = true;
    let _ = store::save_state(&paths, &w.engine.state);
    let _ = store::save_beat(&paths, &beat);
    end
}

/// The last 30 seconds, as the watcher saw them.
pub fn lag(paths: &Paths) -> Result<Vec<String>, String> {
    let n = names(paths);
    if !listen::exists(&n.lock) {
        return Err("The watcher is off, so nobody remembers the last seconds. Turn it on with triage watch on.".into());
    }
    let text = ask::ask(&n.pipe)?;
    // From another process, so nothing in it may steer the terminal.
    Ok(text.lines().map(|l| l.chars().filter(|c| !c.is_control()).collect()).collect())
}

/// What the watcher measured last: the PC in one line, then the programs that use most.
pub fn readings(paths: &Paths) -> Vec<String> {
    lag(paths).map_or(vec![], |l| l.into_iter().skip_while(|l| l != NOW).skip(1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn names_of_services_for_one_session_are_cut() {
        assert_eq!(lasting("service UserSvc_5f2a1"), "service UserSvc");
        assert_eq!(lasting("service My_Tool"), "service My_Tool");
        assert_eq!(lasting(r"task \Updater"), r"task \Updater");
        assert_eq!(versionless(r"task \Updater 1.2.33 (x64)"), r"task \Updater # (x64)");
        assert_eq!(versionless("run Tool2 v.3 and 4."), "run Tool2 v.3 and 4.");
    }

    /// The real loop in a folder of its own, looking at the real PC and changing nothing.
    #[test]
    fn it_runs_answers_and_stops_when_asked() {
        let t = TempDir::new();
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let q = p.clone();
        assert!(lag(&p).is_err());
        let h = std::thread::spawn(move || run(q, Some(Duration::from_secs(60))));
        let start = Instant::now();
        let answer = loop {
            assert!(start.elapsed() < Duration::from_secs(40));
            std::thread::sleep(Duration::from_millis(300));
            if let Ok(l) = lag(&p) {
                break l;
            }
        };
        assert!(!answer.is_empty());
        assert!(run(p.clone(), Some(Duration::from_secs(1))).is_err(), "only one at a time");
        crate::core::watch::control::stop(&p).unwrap();
        h.join().unwrap().unwrap();
        let b = store::beat(&p).unwrap();
        assert!(b.stopped && b.pid == std::process::id() && start.elapsed() < Duration::from_secs(55));
        assert!(!store::state(&p).base.is_empty());
        assert!(!p.config.exists() && !p.changes().exists(), "it only looked");
    }
}
