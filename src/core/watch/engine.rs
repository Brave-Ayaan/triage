//! The rules, and what becomes of what they find. Everything Windows says comes in through `Now`,
//! everything the watcher does goes out through `Hands`, so all of it is tested without a PC.

use super::ring::{Ring, Sample};
use super::store::{self, Act, Alert, Answers, State};
use super::{Mode, Rule, mode};
use crate::core::changes::{Kind, Log};
use crate::core::config::Config;
use crate::core::fmt::{count, dec, size};
use crate::core::model::Change;
use crate::core::paths::Paths;
use crate::core::prelude::{file_name, same_exe};
use crate::core::scene;
use crate::core::settings::{Setting, Value};
use crate::core::snapshot::{GB, HOT_C, Hold, MB, SysSample, Volume};
use crate::core::stress::DRIVE_C;
use crate::win::gpu::{PREFS, parse_pref, with_high_performance};
use crate::win::power::{self, MODE_EFFICIENCY};
use crate::win::procs::Proc;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// At most this many notifications in this many seconds.
const TOASTS: (usize, i64) = (3, 600);
/// One automatic fix of a rule in this many seconds.
const FIX_EVERY: i64 = 3600;
/// A problem has to be gone this long before it is news again.
const NEWS_AFTER: i64 = 3600;
/// How long a condition may be missing without starting over. Longer than a tick on battery.
const GRACE: i64 = 45;
/// Triage writes a change down before it makes it, so a young line is not looked at yet.
const YOUNG: i64 = 15;
/// Names of new startup entries it remembers.
const KNOWN: usize = 2000;

pub struct Screen {
    pub device: String,
    pub title: String,
    pub rates: Vec<u32>,
}

/// A game from the user's list that runs now.
#[derive(Clone, Default)]
pub struct GameUse {
    pub name: String,
    pub path: String,
    /// It draws on the built-in chip, although there is a dedicated one.
    pub small: bool,
    /// Bytes on the dedicated card, borrowed from the PC, and the size of the card.
    pub vram: Option<(u64, u64, u64)>,
}

/// What Windows says at one tick. `None` means nobody looked, not that there is nothing.
#[derive(Default)]
pub struct Now {
    pub time: i64,
    /// Since the tick before.
    pub seconds: f32,
    pub on_ac: bool,
    pub battery: Option<f32>,
    /// Seconds since the last key or movement of the mouse.
    pub idle: u64,
    /// Something keeps the screen on, such as a film.
    pub awake: bool,
    /// A full-screen program, a presentation, or nobody there.
    pub busy: bool,
    pub focused: u32,
    pub limit: f32,
    pub zone: (bool, bool),
    pub temp: Option<f32>,
    /// The graphics card, while it works. Asking one that sleeps would wake it.
    pub gpu_temp: Option<f32>,
    pub drive_temp: Option<f32>,
    pub free: u64,
    /// Percent of the graphics cards that each process uses, as in Task Manager.
    pub gpu: Vec<(u32, f32)>,
    pub procs: Vec<Proc>,
    pub screens: Option<Vec<Screen>>,
    pub space: Option<Vec<Volume>>,
    /// Everything that starts with Windows: what names it for good, and what people call it.
    pub starts: Option<Vec<(String, String)>>,
    /// Display driver crashes since the tick before.
    pub crashes: u32,
    pub game: Option<GameUse>,
    /// Programs Triage exempted from power throttling that Windows slows all the same.
    pub slowed: Vec<String>,
}

pub trait Hands {
    fn read(&self, s: &Setting) -> Result<Value, String>;
    /// Through `guard::fix`, which asks once more whether this is allowed.
    fn fix(&mut self, rule: Rule, title: &str, c: &Change) -> Result<u32, String>;
    /// Takes back a fix of the watcher.
    fn undo(&mut self, id: u32) -> Result<(), String>;
    fn toast(&mut self, a: &Alert);
}

struct Found {
    rule: Rule,
    key: String,
    title: String,
    text: String,
    change: Option<Change>,
    /// How the changes log names the fix.
    fix: String,
}

impl Found {
    fn new(rule: Rule, key: impl Into<String>, title: impl Into<String>, text: impl Into<String>) -> Self {
        Found { rule, key: key.into(), title: title.into(), text: text.into(), change: None, fix: rule.name().into() }
    }
}

/// What a process had used at the tick before.
struct Before {
    created: i64,
    cpu: u64,
    io: u64,
    written: u64,
}

/// What happens once, instead of lasting. The next one is news.
fn once(r: Rule) -> bool {
    matches!(r, Rule::Startup | Rule::Driver | Rule::Drain)
}

/// What gets too hot at which temperature. A laptop's card slows itself down from about 87 °C on.
fn temps(now: &Now) -> [(&'static str, Option<f32>, f32); 3] {
    [("PC", now.temp, HOT_C), ("graphics card", now.gpu_temp, 85.0), ("drive", now.drive_temp, DRIVE_C)]
}

/// This far below its limit, a part is cool again.
const COOLER: f32 = 12.0;

/// Memory and handles of a process, every ten minutes.
type Growth = Vec<(u64, u32)>;

pub struct Engine {
    paths: Paths,
    threads: u32,
    pub state: State,
    pub ring: Ring,
    answers: Answers,
    answers_size: Option<u64>,
    before: HashMap<u32, Before>,
    /// When a condition was first and last true.
    since: HashMap<String, (i64, i64)>,
    /// The readings of the last tick and the programs that use most, for whoever asks.
    pub readings: Vec<String>,
    waiting: Vec<Alert>,
    /// Found during a pause, for afterwards.
    kept: Vec<Found>,
    /// The refresh rate was not looked at, because of a game or a full-screen program.
    skipped: bool,
    grown: HashMap<(u32, i64), Growth>,
    grown_at: i64,
    /// Time and battery at the tick before, if it ran on battery.
    drained: Option<(i64, f32)>,
    resting: Option<(i64, f32)>,
    tick: i64,
    /// Processor time and bytes written of pinned programs, since when.
    pins: HashMap<String, (i64, u64, u64)>,
    /// Settings differ, or just changed: look again at the next tick.
    pub unsure: bool,
    /// Something in `state` has to be written down.
    pub dirty: bool,
}

/// How a program is called in every message: the name of its file.
pub fn program(name: &str) -> &str {
    name.strip_suffix(".exe").or(name.strip_suffix(".EXE")).unwrap_or(name)
}

/// Parts of Windows whose work nobody can stop, and the watcher itself.
fn not_a_program(name: &str) -> bool {
    const NAMES: [&str; 9] =
        ["System", "Registry", "Memory Compression", "MemCompression", "Secure System", "Interrupts", "dwm", "csrss", "triage"];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(program(name)))
}

/// The PC in one line. What Windows does not say is left out.
fn readings(now: &Now, cpu: Option<f32>) -> String {
    let mut v: Vec<String> = cpu.map(|c| format!("processor {}%", dec(c as f64, 0))).into_iter().collect();
    if now.limit < 97.0 {
        v.push(format!("held at {}% of its speed", dec(now.limit as f64, 0)));
    }
    v.push(format!("{} memory free", size(now.free)));
    v.extend(temps(now).iter().filter_map(|(n, t, _)| Some(format!("{n} {}°C", dec((*t)? as f64, 0)))));
    v.join(" · ")
}

fn words(s: &Setting, v: &Value) -> String {
    let on = |b: bool| if b { "on" } else { "off" }.to_string();
    match (s, v) {
        (Setting::Refresh { .. }, v) => format!("{v} Hz"),
        (Setting::ModeOn { .. }, Value::Text(m)) => power::mode_name(m).into(),
        (Setting::PowerPlan, Value::Text(p)) => power::plan_name(p),
        (Setting::Animations | Setting::Processor { .. }, Value::Dword(n)) => on(*n > 0),
        (Setting::Reg { path, .. }, v) if path == PREFS => match parse_pref(v.text().unwrap_or_default()) {
            2 => "high performance",
            1 => "power saving",
            _ => "Windows decides",
        }
        .into(),
        (_, v) => v.to_string(),
    }
}

fn rule_of(s: &Setting) -> Rule {
    match s {
        Setting::Refresh { .. } => Rule::Refresh,
        Setting::PowerPlan | Setting::ModeOn { .. } => Rule::Mode,
        _ => Rule::Scene,
    }
}

impl Engine {
    pub fn new(paths: Paths, threads: u32) -> Self {
        let state = store::state(&paths);
        Engine {
            paths,
            threads: threads.max(1),
            state,
            ring: Ring::default(),
            answers: Answers::default(),
            answers_size: None,
            before: HashMap::new(),
            since: HashMap::new(),
            readings: vec![],
            waiting: vec![],
            kept: vec![],
            skipped: false,
            grown: HashMap::new(),
            grown_at: 0,
            drained: None,
            resting: None,
            tick: 0,
            pins: HashMap::new(),
            unsure: true,
            dirty: false,
        }
    }

    pub fn paused(&self, now: i64) -> bool {
        self.answers.paused > now
    }

    /// Alerts that wait for the end of a game or for the next free place.
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub fn step(&mut self, cfg: &Config, now: &Now, hands: &mut dyn Hands) {
        // Asleep, or a clock that was changed: "for five minutes" starts over.
        if now.time < self.tick || now.time - self.tick > 120 {
            self.since.clear();
            self.pins.clear();
            self.grown.clear();
            self.resting = None;
        }
        self.age(now);
        // Gone for longer than a gap may be, so it would start over anyway.
        self.since.retain(|_, s| now.time - s.1 <= GRACE);
        self.tick = now.time;
        self.listen(hands);
        self.warm_up(cfg, now, hands);
        let mut found = Vec::new();
        self.programs(cfg, now, &mut found);
        self.drain(now, &mut found);
        self.parts(now, hands, &mut found);
        self.growth(now, &mut found);
        self.settings(cfg, now, hands, &mut found);
        if let Some(list) = &now.starts {
            self.news(list, &mut found);
        }
        if self.paused(now.time) {
            // What lasts is found again after the pause.
            self.kept.extend(found.into_iter().filter(|f| once(f.rule)));
        } else {
            for f in std::mem::take(&mut self.kept).into_iter().chain(found) {
                self.meet(cfg, now, f, hands);
            }
        }
        self.deliver(now, hands);
    }

    /// A problem grows old only while somebody looks whether it is still there: not while the watcher
    /// or the PC is off, on battery for a rate that is only compared on mains power, and so on.
    fn age(&mut self, now: &Now) {
        let (first, passed) = (self.tick == 0, now.time - self.tick);
        let gap = !(0..=120).contains(&passed);
        let blind = |r: Rule| match r {
            _ if gap || self.answers.paused > now.time => true,
            Rule::Refresh => !now.on_ac || now.busy || now.game.is_some(),
            Rule::Game | Rule::Vram => now.game.is_none(),
            _ => false,
        };
        for (k, t) in &mut self.state.open {
            let rule = k.split('/').next().and_then(Rule::find);
            if rule.is_some_and(|r| !once(r) && blind(r)) {
                *t = if first { now.time } else { *t + passed };
            }
        }
    }

    /// Whether `is` has been true for `secs` seconds, short gaps aside.
    fn held(&mut self, key: &str, is: bool, now: i64, secs: i64) -> bool {
        let gone = self.since.get(key).is_none_or(|s| now - s.1 > GRACE);
        if is && gone {
            self.since.insert(key.into(), (now, now));
        } else if !is && gone {
            self.since.remove(key);
        }
        let Some(s) = self.since.get_mut(key) else { return false };
        if is {
            s.1 = now;
        }
        is && now - s.0 >= secs
    }

    /// Reads what the user answered since the last tick.
    fn listen(&mut self, hands: &dyn Hands) {
        let size = store::answers_size(&self.paths);
        if self.answers_size == Some(size) {
            return;
        }
        self.answers_size = Some(size);
        self.answers = store::answers(&self.paths);
        for (_, rule, key) in self.answers.ignored.clone().into_iter().filter(|a| a.0 >= self.state.answered) {
            if !matches!(rule, Rule::Refresh | Rule::Mode | Rule::Scene) {
                continue;
            }
            for (s, v) in self.state.base.iter_mut().filter(|b| b.0.to_string() == key) {
                if let Ok(now) = hands.read(s) {
                    *v = now;
                }
            }
        }
        if self.state.answered != self.answers.lines {
            (self.state.answered, self.dirty) = (self.answers.lines, true);
        }
    }

    /// Processor and drive use since the last tick, for the ring, and the rules about programs.
    fn programs(&mut self, cfg: &Config, now: &Now, out: &mut Vec<Found>) {
        #[derive(Default)]
        struct Use {
            cpu: u64,
            io: u64,
            written: u64,
            memory: u64,
            gpu: f32,
        }
        let first = self.before.is_empty();
        let mut all: HashMap<&str, Use> = HashMap::new();
        let mut started = Vec::new();
        let mut next = HashMap::with_capacity(now.procs.len());
        for p in &now.procs {
            let io = p.read_bytes + p.write_bytes;
            let old = self.before.get(&p.pid).filter(|b| b.created == p.created);
            if old.is_none() && !first && !started.contains(&program(&p.name)) {
                started.push(program(&p.name));
            }
            // What a new process used before the first look at it is part of this tick too.
            let (cpu, was, written) = match old {
                Some(b) => (b.cpu, b.io, b.written),
                None if first => (p.cpu_time, io, p.write_bytes),
                None => (0, 0, 0),
            };
            let u = all.entry(program(&p.name)).or_default();
            u.cpu += p.cpu_time.saturating_sub(cpu);
            u.io += io.saturating_sub(was);
            u.written += p.write_bytes.saturating_sub(written);
            u.memory += p.private;
            u.gpu += now.gpu.iter().filter(|g| g.0 == p.pid).map(|g| g.1).sum::<f32>();
            next.insert(p.pid, Before { created: p.created, cpu: p.cpu_time, io, written: p.write_bytes });
        }
        self.before = next;
        let secs = now.seconds.max(0.1);
        let threads = self.threads as f32;
        let percent = |t: u64| t as f32 / 1e5 / secs / threads;
        let mut top: Vec<(String, f32)> = all.iter().map(|(n, u)| (n.to_string(), percent(u.cpu))).collect();
        let io = all.values().map(|u| u.io).sum::<u64>() as f32 / secs;
        let io_top = all.iter().max_by_key(|u| u.1.io).map(|(n, u)| (n.to_string(), u.io as f32 / secs));
        let focused = now.procs.iter().find(|p| p.pid == now.focused).map(|p| program(&p.name));

        // Three quarters of one core, or 5% of the whole chip, like the check.
        let limit = (75.0 / self.threads as f32).min(5.0);
        let busy: Vec<(String, f32)> = top
            .iter()
            .filter(|t| t.1 >= limit && !not_a_program(&t.0) && Some(t.0.as_str()) != focused)
            .filter(|t| !cfg.games.list.iter().any(|g| same_exe(&t.0, g)))
            .cloned()
            .collect();
        if let Some(f) = focused {
            self.since.remove(&format!("busy/{f}"));
        }
        let minutes = cfg.watcher.busy_minutes;
        for (name, cpu) in busy {
            if self.held(&format!("busy/{name}"), true, now.time, minutes as i64 * 60) {
                let title = format!("{name} keeps the processor busy");
                let text = format!("{}% of the processor for {minutes} minutes, without being in front.", dec(cpu as f64, 0));
                out.push(Found::new(Rule::Busy, &name, title, text));
            }
        }
        // A finding wakes up in bursts, so five minutes are added up.
        for p in self.answers.pins.clone() {
            let name = program(&p.program).to_string();
            let u = all.iter().filter(|x| x.0.eq_ignore_ascii_case(&name)).fold((0, 0), |a, x| (a.0 + x.1.cpu, a.1 + x.1.written));
            let sum = self.pins.entry(name.clone()).or_insert((now.time, 0, 0));
            (sum.1, sum.2) = (sum.1 + u.0, sum.2 + u.1);
            let took = (now.time - sum.0) as f32;
            if took < 300.0 {
                continue;
            }
            let cpu = sum.1 as f32 / 1e5 / took / self.threads as f32;
            let disk = sum.2 as f32 / 1_048_576.0 / took * 3600.0;
            self.pins.remove(&name);
            if p.cpu >= 0.1 && cpu >= p.cpu * 0.7 || p.disk >= 50.0 && disk >= p.disk * 0.7 {
                let text = format!(
                    "{name} used {}% of the processor and wrote {} an hour in the last 5 minutes. You pinned: {}",
                    dec(cpu as f64, 1),
                    size((disk * 1_048_576.0) as u64),
                    p.title
                );
                out.push(Found::new(Rule::Pinned, &name, format!("{name} is back at it"), text));
            }
        }
        for exe in &now.slowed {
            let name = program(file_name(exe)).to_string();
            if self.held(&format!("slow/{exe}"), true, now.time, 60) {
                let title = format!("{name} runs in efficiency mode");
                let text = "You exempted it from power throttling. If the program did not choose this itself, exempt it again in Triage, which needs an administrator.";
                out.push(Found::new(Rule::Exempt, exe, title, text));
            }
        }

        top.sort_by(|a, b| b.1.total_cmp(&a.1));
        let cpu = top.iter().map(|t| t.1).sum::<f32>().min(100.0);
        top.truncate(3);
        let mut most: Vec<_> = all.iter().filter(|a| !first && !not_a_program(a.0)).map(|(n, u)| (*n, percent(u.cpu), u)).collect();
        most.sort_by(|a, b| b.1.max(b.2.gpu).total_cmp(&a.1.max(a.2.gpu)).then(b.2.memory.cmp(&a.2.memory)).then(a.0.cmp(b.0)));
        self.readings = vec![readings(now, (!first).then_some(cpu))];
        self.readings.extend(most.iter().take(8).map(|(n, cpu, u)| {
            let gpu = if u.gpu >= 0.5 { format!(", {}% graphics", dec(u.gpu.min(100.0) as f64, 0)) } else { String::new() };
            format!("{n}: {}% processor{gpu}, {} memory", dec(*cpu as f64, 1), size(u.memory))
        }));
        let started = started.into_iter().map(String::from).collect();
        // The first tick has nothing to compare with.
        if !first {
            let hold = self.hold(now);
            self.ring.push(Sample {
                time: now.time,
                cpu,
                top,
                io,
                io_top,
                free: now.free,
                limit: now.limit,
                hold,
                temp: now.temp.into_iter().chain(now.gpu_temp).reduce(f32::max),
                started,
            });
        }
        let held = cpu >= 40.0 && now.on_ac && self.hold(now).is_some();
        if self.held("throttle", held, now.time, 180) {
            let why = if self.hold(now) == Some(Hold::Heat) { "It is too hot." } else { "A power limit, not heat, is the likely reason." };
            let title = "The processor is held back";
            out.push(Found::new(
                Rule::Throttle,
                "",
                title,
                format!("Firmware keeps it at {}% of its speed. {why}{}", dec(now.limit as f64, 0), self.busiest()),
            ));
        }
    }

    fn hold(&self, now: &Now) -> Option<Hold> {
        SysSample { limit_pct: now.limit, zone: now.zone, temp_c: now.temp, ..Default::default() }.hold()
    }

    /// The program that uses most, for a message about heat.
    fn busiest(&self) -> String {
        self.readings.get(1).map_or(String::new(), |p| format!(" Most is used by {p}."))
    }

    /// Lets the PC run at full speed again once it is cool, or for good when the user chose a mode.
    fn warm_up(&mut self, cfg: &Config, now: &Now, hands: &mut dyn Hands) {
        let Some((_, ac)) = self.state.cooling else { return };
        let mine = hands.read(&Setting::ModeOn { ac }).is_ok_and(|v| v.text() == Some(MODE_EFFICIENCY));
        let cool = temps(now)[..2].iter().all(|(_, t, limit)| t.is_none_or(|t| t < limit - COOLER));
        let cool = self.held("cool", cool, now.time, 120);
        if !mine || cool || mode(cfg, Rule::Heat) != Mode::Fix {
            self.stop_cooling(hands);
            if mine && cool {
                // It may help again. After an answer of the user it waits an hour.
                self.state.fixes.remove(Rule::Heat.id());
            }
        }
    }

    /// Takes the lower power mode back, unless somebody chose another one since.
    pub fn stop_cooling(&mut self, hands: &mut dyn Hands) {
        let Some((id, ac)) = self.state.cooling.take() else { return };
        let setting = Setting::ModeOn { ac };
        if hands.read(&setting).is_ok_and(|v| v.text() == Some(MODE_EFFICIENCY)) {
            let _ = hands.undo(id);
        }
        // What is there now is how the user wants it, so the rule for the power mode stays quiet.
        if let Ok(v) = hands.read(&setting) {
            self.set_base(&setting, v);
        }
        self.state.seen = self.state.seen.max(id);
        self.dirty = true;
    }

    /// Heat, drives, the display driver and the game that runs.
    fn parts(&mut self, now: &Now, hands: &dyn Hands, out: &mut Vec<Found>) {
        let hot = temps(now).into_iter().find_map(|(n, t, limit)| t.filter(|t| *t >= limit).map(|t| (n, t)));
        if self.held("heat", hot.is_some(), now.time, 180)
            && let Some((name, t)) = hot
        {
            let text = format!(
                "{}°C for several minutes. Check that the fans turn and nothing blocks the vents.{}",
                dec(t as f64, 0),
                self.busiest()
            );
            let mut f = Found::new(Rule::Heat, "", format!("The {name} stays very hot"), text);
            f.fix = "Cooling down".into();
            let setting = Setting::ModeOn { ac: now.on_ac };
            // The drive does not get cooler from a slower processor.
            if name != "drive"
                && self.state.cooling.is_none()
                && let Ok(old) = hands.read(&setting)
                && old.text() != Some(MODE_EFFICIENCY)
            {
                let new = Value::Text(MODE_EFFICIENCY.into());
                let label = format!("Power mode ({})", if now.on_ac { "plugged in" } else { "on battery" });
                f.change = Some(Change { label, new_text: words(&setting, &new), old_text: words(&setting, &old), setting, new });
            }
            out.push(f);
        }
        for v in now.space.iter().flatten().filter(|v| v.total > 4 * GB || v.system) {
            if crate::checks::storage::free_space::level(v).is_some() {
                let title = format!("Drive {}: is nearly full", v.letter);
                out.push(Found::new(
                    Rule::Disk,
                    v.letter,
                    title,
                    format!("{} free of {}. The Cleaner shows what can go.", size(v.free), size(v.total)),
                ));
            }
        }
        if now.crashes > 0 {
            let text = "Windows had to restart it. If this happens often, the check in Triage lists the usual causes.";
            out.push(Found::new(Rule::Driver, "", "The display driver crashed", text));
        }
        let Some(g) = &now.game else { return };
        let full = g.vram.is_some_and(|(own, shared, total)| crate::checks::gpu::vram_pressure::spills(own, shared, total));
        if self.held(&format!("vram/{}", g.name), full, now.time, 20) {
            let (_, shared, total) = g.vram.unwrap_or_default();
            let text =
                format!("All {} are in use, and {} went to the PC's slower memory. Lower the texture quality.", size(total), size(shared));
            out.push(Found::new(Rule::Vram, &g.name, format!("{} filled the graphics memory", g.name), text));
        }
    }

    /// Battery that goes while the PC sleeps or nobody uses it.
    fn drain(&mut self, now: &Now, out: &mut Vec<Found>) {
        let Some(level) = now.battery.filter(|_| !now.on_ac) else {
            (self.drained, self.resting) = (None, None);
            return;
        };
        let before = self.drained.replace((now.time, level));
        // The watcher ran at both ends and not in between, so the PC was asleep.
        if let Some((t, l)) = before
            && now.time - t >= 3600
        {
            let hours = (now.time - t) as f32 / 3600.0;
            let (lost, rate) = (l - level, (l - level) / hours);
            if lost >= 5.0 && rate >= 3.0 {
                let text = format!(
                    "{}% in {} hours of sleep, {}% an hour. Something may have kept it awake.",
                    dec(lost as f64, 0),
                    dec(hours as f64, 1),
                    dec(rate as f64, 1)
                );
                out.push(Found::new(Rule::Drain, "sleep", "The battery drained while the PC slept", text));
            }
        }
        if now.idle < 600 || now.awake {
            self.resting = None;
            return;
        }
        let (t, l) = *self.resting.get_or_insert((now.time, level));
        let hours = (now.time - t) as f32 / 3600.0;
        if hours >= 0.5 {
            let rate = (l - level) / hours;
            self.resting = Some((now.time, level));
            if rate >= 15.0 {
                let text = format!("{}% an hour although nobody used the PC (estimate).", dec(rate as f64, 0));
                out.push(Found::new(Rule::Drain, "idle", "The battery drains fast while idle", text));
            }
        }
    }

    /// Every ten minutes: whose memory or handles only ever rise.
    fn growth(&mut self, now: &Now, out: &mut Vec<Found>) {
        if now.time - self.grown_at < 600 && now.time >= self.grown_at {
            return;
        }
        self.grown_at = now.time;
        const STEPS: usize = 6;
        let mut old = std::mem::take(&mut self.grown);
        for p in now.procs.iter().filter(|p| (p.private > 200 * MB || p.handles > 5000) && !not_a_program(&p.name)) {
            let mut v = old.remove(&(p.pid, p.created)).unwrap_or_default();
            v.push((p.private, p.handles));
            if v.len() > STEPS + 1 {
                v.remove(0);
            }
            let rises = |f: &dyn Fn(&(u64, u32)) -> u64| v.windows(2).filter(|w| f(&w[1]) > f(&w[0])).count() + 1 >= STEPS;
            let (a, b) = (v[0], v[v.len() - 1]);
            let memory = b.0 >= a.0 + 300 * MB && b.0 as f64 >= a.0 as f64 * 1.3 && rises(&|x| x.0);
            let handles = b.1 >= a.1 + 3000 && b.1 as f64 >= a.1 as f64 * 1.5 && rises(&|x| x.1 as u64);
            if v.len() > STEPS && (memory || handles) {
                let name = program(&p.name);
                let what = if memory {
                    format!("Its memory rose from {} to {} in an hour.", size(a.0), size(b.0))
                } else {
                    format!("It holds {} more handles than an hour ago.", crate::core::fmt::thousands((b.1 - a.1) as u64))
                };
                let text = format!("{what} Save your work in it and restart it.");
                out.push(Found::new(Rule::Leak, name, format!("{name} keeps growing"), text));
            }
            self.grown.insert((p.pid, p.created), v);
        }
    }

    /// Follows what the user and Triage chose, and finds what something else changed.
    fn settings(&mut self, cfg: &Config, now: &Now, hands: &dyn Hands, out: &mut Vec<Found>) {
        if let Some(g) = now.game.as_ref()
            && self.held(&format!("small/{}", g.name), g.small, now.time, 30)
            && let setting = Setting::user(PREFS, &g.path)
            && let Ok(old) = hands.read(&setting)
        {
            let old_words = words(&setting, &old);
            // Whoever chose "power saving" for a game meant it.
            let title = format!("{} runs on the slow built-in graphics", g.name);
            match parse_pref(old.text().unwrap_or_default()) {
                1 => {}
                2 => out.push(Found::new(
                    Rule::Game,
                    &g.name,
                    title,
                    "Windows was told to use the fast card, but does not. Check the game's own settings.",
                )),
                _ => {
                    let new = Value::Text(with_high_performance(old.text().unwrap_or_default()));
                    let label = format!("Graphics card for {}", g.name);
                    let change = Change { label, new_text: words(&setting, &new), old_text: old_words, setting, new };
                    let f = Found::new(Rule::Game, &g.name, title, "The fast card is not used. A change works from its next start on.");
                    out.push(Found { change: Some(change), ..f });
                }
            }
        }
        // Games in exclusive full screen bring a mode of their own.
        let own_mode = now.busy || now.game.is_some();
        self.unsure |= !own_mode && std::mem::take(&mut self.skipped);
        let Some(screens) = &now.screens else { return };
        self.unsure = false;
        self.skipped = own_mode;
        let log = Log::open(self.paths.changes(), String::new());
        if !self.follow(&log, now.time, hands) {
            self.unsure = true;
            return;
        }
        // What to compare: rates only on mains power, because Windows lowers them on battery on purpose.
        let mut list: Vec<(Setting, String)> = Vec::new();
        for s in screens.iter().filter(|_| now.on_ac && !own_mode) {
            list.push((Setting::Refresh { device: s.device.clone() }, format!("Refresh rate of {}", s.title)));
        }
        list.push((Setting::PowerPlan, "Power plan".into()));
        // While it cools the PC down, the mode is the watcher's own.
        if self.state.cooling.is_none() {
            list.push((Setting::ModeOn { ac: true }, "Power mode (plugged in)".into()));
            list.push((Setting::ModeOn { ac: false }, "Power mode (on battery)".into()));
        }
        let on = scene::active(&log);
        let of_scene = |s: &Setting| {
            let ids = on.as_ref().map(|o| &o.1)?;
            let is = |i: &&u32| matches!(log.get(**i).map(|r| &r.kind), Some(Kind::Setting { setting, .. }) if setting == s);
            ids.iter().find(is)?;
            on.as_ref().map(|o| o.0.as_str())
        };
        for id in on.iter().flat_map(|o| &o.1) {
            if let Some(Kind::Setting { setting, label, .. }) = log.get(*id).map(|r| &r.kind)
                && rule_of(setting) == Rule::Scene
                && !list.iter().any(|l| l.0 == *setting)
            {
                list.push((setting.clone(), label.clone()));
            }
        }
        for (setting, label) in list {
            let Ok(is) = hands.read(&setting) else { continue };
            let rates = screens.iter().find(|s| matches!(&setting, Setting::Refresh { device } if *device == s.device)).map(|s| &s.rates);
            let want = self.state.base.iter().find(|b| b.0 == setting).map(|b| b.1.clone());
            let want = match want {
                None => self.set_base(&setting, is.clone()),
                // Nobody looks after this one, so it is how the user has it.
                Some(b) if b != is && mode(cfg, rule_of(&setting)) == Mode::Off => self.set_base(&setting, is.clone()),
                Some(Value::Dword(hz)) if rates.is_some() => {
                    let missing = rates.is_some_and(|r| !r.iter().any(|x| x.abs_diff(hz) <= 1));
                    let more = is.num() > Some(hz) && !missing;
                    // A higher rate is the new choice once Windows' own "keep this?" is over, which
                    // takes 15 seconds. A rate the screen does not have belonged to another screen, or
                    // the driver is being replaced: that takes minutes.
                    let settled = self.held(&format!("more/{setting}"), more, now.time, 30)
                        | self.held(&format!("other/{setting}"), missing, now.time, 900);
                    if settled {
                        self.set_base(&setting, is.clone())
                    } else if more || missing {
                        self.unsure = true;
                        continue;
                    } else {
                        Value::Dword(hz)
                    }
                }
                Some(b) => b,
            };
            let near = matches!((is.num(), want.num(), rates), (Some(a), Some(b), Some(_)) if a.abs_diff(b) <= 1);
            // Other choices for the same game share this value.
            let same = matches!(&setting, Setting::Reg { path, .. } if path == PREFS)
                && parse_pref(is.text().unwrap_or_default()) == parse_pref(want.text().unwrap_or_default());
            let differs = is != want && !near && !same;
            let key = setting.to_string();
            let held = self.held(&format!("set/{key}"), differs, now.time, 20);
            self.unsure |= differs && !held;
            if !held {
                continue;
            }
            let (old_text, new_text) = (words(&setting, &is), words(&setting, &want));
            let rule = rule_of(&setting);
            let title = format!("{label}: {old_text} instead of {new_text}");
            let scene_name = of_scene(&setting);
            let text = match scene_name {
                Some(n) => format!("The scene \"{n}\" set it. If you changed it yourself, press Ignore."),
                None => "Something changed it. If that was you, press Ignore.".into(),
            };
            let mut f = Found::new(rule, key, title, text);
            if let Some(n) = scene_name {
                f.fix = scene::title(n);
            }
            if setting.needs_admin() {
                f.text = format!("{} Putting it back needs an administrator: switch to the scene again in Triage.", f.text);
            } else {
                f.change = Some(Change { label, setting, new: want, new_text, old_text });
            }
            out.push(f);
        }
    }

    fn set_base(&mut self, s: &Setting, v: Value) -> Value {
        self.state.base.retain(|b| b.0 != *s);
        self.state.base.push((s.clone(), v.clone()));
        self.dirty = true;
        v
    }

    /// Takes over what Triage changed since the last look. False while a change is too young.
    fn follow(&mut self, log: &Log, now: i64, hands: &dyn Hands) -> bool {
        let last = log.records.iter().map(|r| r.id).max().unwrap_or(0);
        let start = self.state.seen;
        if last == start {
            return true;
        }
        if start == 0 && self.state.base.is_empty() {
            // The first look: how it is now is how the user wants it.
            (self.state.seen, self.dirty) = (last, true);
            return true;
        }
        let new: Vec<_> = log.records.iter().filter(|r| r.id > start).collect();
        if new.iter().any(|r| (0..YOUNG).contains(&(now - r.time))) {
            return false;
        }
        let of = |id: u32| match log.get(id).map(|r| &r.kind) {
            Some(Kind::Setting { setting, .. }) => Some(setting.clone()),
            _ => None,
        };
        let touched: Vec<Setting> = new
            .iter()
            .filter_map(|r| match &r.kind {
                Kind::Undone { of: id } | Kind::Failed { of: id, .. } => of(*id),
                _ => of(r.id),
            })
            .collect();
        for s in touched {
            // The newest change counts. When it was taken back, whatever is there now does.
            let newest = log.active().into_iter().find(|i| of(*i).as_ref() == Some(&s)).filter(|i| *i > start);
            let value = match newest.and_then(|i| log.get(i)).map(|r| &r.kind) {
                Some(Kind::Setting { new, .. }) => new.clone(),
                _ => match hands.read(&s) {
                    Ok(v) => v,
                    Err(_) => continue,
                },
            };
            self.set_base(&s, value);
        }
        (self.state.seen, self.dirty) = (last, true);
        true
    }

    /// Something new that starts with Windows.
    fn news(&mut self, list: &[(String, String)], out: &mut Vec<Found>) {
        let Some(known) = &mut self.state.known else {
            self.state.known = Some(list.iter().take(KNOWN).map(|s| s.0.clone()).collect());
            self.dirty = true;
            return;
        };
        // One that goes and comes back is no news, so nothing is ever taken off this list.
        let new: BTreeMap<&String, &String> = list.iter().filter(|s| !known.contains(&s.0)).map(|s| (&s.0, &s.1)).collect();
        if new.is_empty() {
            return;
        }
        for k in new.keys() {
            if known.len() < KNOWN {
                known.insert(k.to_string());
            }
        }
        self.dirty = true;
        let text = "It was added since the last look. The Startup screen can turn it off, with undo.";
        if new.len() > 3 {
            let names: BTreeSet<&str> = new.values().map(|s| s.as_str()).collect();
            let title = format!("{} start with Windows now", count(new.len() as u64, "new thing"));
            let names = names.into_iter().collect::<Vec<_>>().join(", ");
            out.push(Found::new(Rule::Startup, format!("{}{names}", store::SEVERAL), title, names));
            return;
        }
        out.extend(new.into_iter().map(|(k, name)| Found::new(Rule::Startup, k, format!("{name} starts with Windows now"), text)));
    }

    /// Decides what happens to one finding: nothing, a word to the user, or a fix.
    fn meet(&mut self, cfg: &Config, now: &Now, f: Found, hands: &mut dyn Hands) {
        let how = mode(cfg, f.rule);
        let entry = format!("{}/{}", f.rule.id(), f.key);
        if how == Mode::Off || self.answers.never.contains(&(f.rule, f.key.clone())) {
            return;
        }
        let last = self.state.open.get(&entry).copied();
        let told = last.is_some_and(|t| (0..NEWS_AFTER).contains(&(now.time - t)));
        let ignored = f.rule == Rule::Game && self.answers.ignored.iter().any(|i| i.1 == f.rule && i.2 == f.key);
        let free = self.state.fixes.get(f.rule.id()).is_none_or(|t| !(0..FIX_EVERY).contains(&(now.time - t)));
        // A damaged settings file does not say any more what may be fixed.
        let fix = how == Mode::Fix && free && !ignored && !cfg.broken && f.rule.can_fix() && f.change.is_some();
        if told && !fix {
            // Not worth a write to the drive at every tick.
            if last.is_some_and(|t| now.time - t >= 600) {
                (self.dirty, _) = (true, self.state.open.insert(entry, now.time));
            }
            return;
        }
        let hot = f.title.clone();
        let mut a = Alert::new(now.time, Some(f.rule), &f.key, f.title, f.text);
        a.before = self.ring.explain(now.time, 30).into_iter().map(store::clean).collect();
        a.change = f.change.filter(|_| f.rule.can_fix());
        if let Some(c) = a.change.as_ref().filter(|_| fix) {
            self.state.fixes.insert(f.rule.id().into(), now.time);
            self.dirty = true;
            // Written down first: should the fix bring the watcher down, it must not run again and again.
            let _ = store::save_state(&self.paths, &self.state);
            match hands.fix(f.rule, &f.fix, c) {
                Ok(id) => {
                    a.title = format!("{} set back to {}", c.label, c.new_text);
                    a.text = format!("It was {}. The watcher put it back by itself.", c.old_text);
                    if f.rule == Rule::Game {
                        a.title = format!("{}: {}", c.label, c.new_text);
                        a.text = "Takes effect at its next start.".into();
                    }
                    if let (Rule::Heat, Setting::ModeOn { ac }) = (f.rule, &c.setting) {
                        self.state.cooling = Some((id, *ac));
                        a.title = format!("{hot}. Cooling down");
                        a.text = format!("Power mode is {} now, and goes back by itself when it is cool.{}", c.new_text, self.busiest());
                    }
                    a.fixed = Some(id);
                }
                Err(e) => a.text = format!("{} The watcher could not fix it: {e}.", a.text),
            }
        }
        if a.fixed.is_none() || matches!(f.rule, Rule::Game | Rule::Heat) {
            self.state.open.insert(entry, now.time);
            self.dirty = true;
        }
        // The user knows about the problem, and nothing came of this try.
        if told && a.fixed.is_none() {
            return;
        }
        let a = a.link();
        let _ = store::add_alert(&self.paths, &a);
        // A long game may heat up again and again. The list shows every time, a message only the first.
        if !(told && f.rule == Rule::Heat) {
            self.waiting.push(a);
        }
    }

    /// Shows what waits, unless a game or a full-screen program would be disturbed. Heat cannot wait.
    fn deliver(&mut self, now: &Now, hands: &mut dyn Hands) {
        let (most, within) = TOASTS;
        let quiet = now.busy || now.game.is_some();
        let urgent = |a: &Alert| matches!(a.rule, Some(Rule::Heat | Rule::Throttle));
        if self.paused(now.time) || !self.waiting.iter().any(|a| !quiet || urgent(a)) {
            return;
        }
        self.state.toasts.retain(|t| (0..within).contains(&(now.time - t)));
        if self.state.toasts.len() >= most {
            return;
        }
        self.state.toasts.push(now.time);
        self.dirty = true;
        let (list, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting).into_iter().partition(|a| !quiet || urgent(a));
        self.waiting = rest;
        if let [one] = list.as_slice() {
            return hands.toast(one);
        }
        let mut names: Vec<&str> = list.iter().map(|a| a.title.as_str()).collect();
        names.dedup();
        let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
        let text = format!("{}{more}", names.iter().take(3).copied().collect::<Vec<_>>().join(" · "));
        let title = format!("Triage noticed {}", count(list.len() as u64, "thing"));
        let all = Alert::new(now.time, None, "", title, text).link();
        let _ = store::add_alert(&self.paths, &all);
        hands.toast(&all);
    }

    /// Drops what is too old to matter, so the file stays small.
    pub fn tidy(&mut self, now: i64) {
        self.state.open.retain(|_, t| (0..NEWS_AFTER).contains(&(now - *t)));
        store::trim(&self.paths);
    }
}

/// Carries out "ignore" and "don't tell me again".
pub fn answer(paths: &Paths, a: &Alert, act: Act) -> Result<&'static str, String> {
    let Some(rule) = a.rule else { return Err("this message stands for several others".into()) };
    match act {
        Act::Ignore => store::answer(paths, store::Say::Ignore(rule, a.key.clone())).map(|_| "Ignored. It stays as it is now"),
        Act::Never => store::answer(paths, store::Say::Never(rule, a.key.clone())).map(|_| "The watcher will not mention this again"),
        _ => Err("this button does something else".into()),
    }
}

/// The preview of the fix behind an alert, with today's value. Triage shows it before anything changes.
pub fn preview(a: &Alert, cfg: &Config, read: &dyn Fn(&Setting) -> Result<Value, String>) -> Result<(String, Change), String> {
    let (Some(rule), Some(c)) = (a.rule, &a.change) else { return Err("there is nothing to change for this one".into()) };
    super::guard::check(rule, c, cfg)?;
    let is = read(&c.setting)?;
    let c = &super::guard::now(c, &is);
    if is == c.new {
        return Err(format!("{} is {} already", c.label, c.new_text));
    }
    Ok((rule.name().into(), Change { old_text: words(&c.setting, &is), ..c.clone() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ops::{self, Job};
    use crate::core::scan::Control;
    use crate::core::settings::MockSystem;
    use crate::core::watch::guard;
    use crate::core::watch::store::Say;
    use crate::testutil::TempDir;
    use crate::win::power::{BALANCED, MODE_BALANCED, MODE_PERFORMANCE};

    /// A PC made of plain values, which writes down what the watcher does to it.
    struct Pc {
        sys: MockSystem,
        cfg: Config,
        paths: Paths,
        toasts: Vec<Alert>,
        fixes: Vec<String>,
    }

    impl Hands for Pc {
        fn read(&self, s: &Setting) -> Result<Value, String> {
            use crate::core::settings::System;
            self.sys.read(s)
        }
        fn fix(&mut self, rule: Rule, title: &str, c: &Change) -> Result<u32, String> {
            self.fixes.push(format!("{title}: {}", c.new_text));
            guard::fix(rule, title, c, &self.cfg, &self.paths, &mut self.sys)
        }
        fn undo(&mut self, id: u32) -> Result<(), String> {
            guard::undo(id, &self.cfg, &self.paths, &mut self.sys)
        }
        fn toast(&mut self, a: &Alert) {
            self.toasts.push(a.clone());
        }
    }

    struct Test {
        _dir: TempDir,
        pc: Pc,
        e: Engine,
        t: i64,
    }

    const GAME: &str = r"C:\Games\demo.exe";

    fn screen() -> Setting {
        Setting::Refresh { device: "d1".into() }
    }

    fn mode_on() -> Setting {
        Setting::ModeOn { ac: true }
    }

    impl Test {
        fn new() -> Self {
            let dir = TempDir::new();
            let paths = Paths { config: dir.path().join("c"), data: dir.path().join("d") };
            let mut cfg = Config::default();
            cfg.watcher.mode = "fix".into();
            cfg.games.list = vec!["demo".into()];
            let mut sys = MockSystem::default();
            for (k, v) in [
                (screen(), Value::Dword(165)),
                (Setting::PowerPlan, Value::Text(BALANCED.into())),
                (mode_on(), Value::Text(MODE_BALANCED.into())),
                (Setting::ModeOn { ac: false }, Value::Text(MODE_BALANCED.into())),
            ] {
                sys.values.insert(k, v);
            }
            let e = Engine::new(paths.clone(), 10);
            // The clock of the log is the real one, so the test starts there and goes on from there.
            let t = crate::win::now() + 100;
            Test { _dir: dir, pc: Pc { sys, cfg, paths, toasts: vec![], fixes: vec![] }, e, t }
        }

        fn now(&self) -> Now {
            let s = Screen { device: "d1".into(), title: "Screen".into(), rates: vec![60, 120, 165] };
            Now {
                time: self.t,
                seconds: 10.0,
                on_ac: true,
                limit: 100.0,
                free: 8 * GB,
                procs: vec![Proc { pid: 1, name: "calm.exe".into(), created: 1, ..Default::default() }],
                screens: Some(vec![s]),
                ..Default::default()
            }
        }

        /// Ticks for this many seconds, with the same news every time.
        fn run(&mut self, secs: i64, each: impl Fn(&mut Now, i64)) {
            for i in 0..=secs / 10 {
                self.t += 10;
                let mut n = self.now();
                each(&mut n, i);
                let cfg = self.pc.cfg.clone();
                self.e.step(&cfg, &n, &mut self.pc);
            }
        }

        fn titles(&self) -> Vec<&str> {
            self.pc.toasts.iter().map(|a| a.title.as_str()).collect()
        }

        fn rule(&mut self, r: Rule, how: &str) {
            self.pc.cfg.watcher.rules.insert(r.id().into(), how.into());
        }

        fn set(&mut self, s: Setting, v: Value) {
            self.pc.sys.values.insert(s, v);
        }
    }

    #[test]
    fn a_dropped_refresh_rate_is_told_or_fixed_or_ignored() {
        for (how, toasts, hz) in [("off", 0, 60), ("tell", 1, 60), ("fix", 1, 165)] {
            let mut t = Test::new();
            t.rule(Rule::Refresh, how);
            t.run(20, |_, _| ());
            t.set(screen(), Value::Dword(60));
            t.run(10, |_, _| ());
            assert!(t.pc.toasts.is_empty() && (t.e.unsure || how == "off"), "a moment is too short");
            t.run(60, |_, _| ());
            assert_eq!((t.pc.toasts.len(), t.pc.sys.values[&screen()].clone()), (toasts, Value::Dword(hz)), "{how}");
            match how {
                "tell" => {
                    let a = &t.pc.toasts[0];
                    assert_eq!(a.title, "Refresh rate of Screen: 60 Hz instead of 165 Hz");
                    assert_eq!(a.change.as_ref().unwrap().new, Value::Dword(165));
                    assert!(!a.before.is_empty());
                }
                "fix" => {
                    assert_eq!(t.titles(), ["Refresh rate of Screen set back to 165 Hz"]);
                    let log = Log::open(t.pc.paths.changes(), "s".into());
                    assert!(log.get(t.pc.toasts[0].fixed.unwrap()).unwrap().by_watcher());
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_rate_is_no_loss_on_battery_above_the_choice_or_on_another_screen() {
        let mut t = Test::new();
        t.run(20, |_, _| ());
        t.set(screen(), Value::Dword(60));
        t.run(60, |n, _| n.on_ac = false);
        assert!(t.pc.toasts.is_empty(), "Windows does this on battery");
        // The user went up from 120: that is the new choice.
        t.set(screen(), Value::Dword(120));
        t.run(10, |_, _| ());
        t.e.state.base.iter_mut().filter(|b| b.0 == screen()).for_each(|b| b.1 = Value::Dword(120));
        t.set(screen(), Value::Dword(165));
        t.run(60, |_, _| ());
        t.set(screen(), Value::Dword(164));
        t.run(60, |_, _| ());
        assert!(t.pc.toasts.is_empty(), "rounding");
        t.set(screen(), Value::Dword(75));
        t.run(60, |n, _| n.screens.as_mut().unwrap()[0].rates = vec![60, 75]);
        assert!(t.pc.toasts.is_empty(), "another screen that never had 165 Hz");
    }

    #[test]
    fn a_changed_power_mode_and_plan() {
        let mut t = Test::new();
        t.rule(Rule::Mode, "fix");
        t.run(20, |_, _| ());
        t.set(mode_on(), Value::Text(MODE_PERFORMANCE.into()));
        t.run(60, |_, _| ());
        assert_eq!(t.titles(), ["Power mode (plugged in) set back to Balanced"]);
        assert_eq!(t.pc.sys.values[&mode_on()], Value::Text(MODE_BALANCED.into()));
        // Within the hour the same rule only tells.
        t.set(mode_on(), Value::Text(MODE_PERFORMANCE.into()));
        t.run(60, |_, _| ());
        assert_eq!((t.pc.fixes.len(), t.pc.toasts.len()), (1, 2));
        assert_eq!(t.pc.sys.values[&mode_on()], Value::Text(MODE_PERFORMANCE.into()));
        assert!(t.pc.toasts[1].change.is_some() && t.pc.toasts[1].fixed.is_none());
        // Ignore: this is how the user wants it now, and going back would be news.
        let a = t.pc.toasts[1].clone();
        answer(&t.pc.paths, &a, Act::Ignore).unwrap();
        t.run(7200, |_, _| ());
        assert_eq!(t.pc.toasts.len(), 2);
        t.set(mode_on(), Value::Text(MODE_BALANCED.into()));
        t.run(60, |_, _| ());
        assert_eq!(t.titles()[2], "Power mode (plugged in) set back to Best performance");
    }

    #[test]
    fn what_triage_changes_is_the_new_choice() {
        let mut t = Test::new();
        t.rule(Rule::Refresh, "fix");
        t.run(20, |_, _| ());
        let mut log = Log::open(t.pc.paths.changes(), "s".into());
        let c = Change {
            label: "Refresh rate".into(),
            setting: screen(),
            new: Value::Dword(60),
            new_text: "60 Hz".into(),
            old_text: "165 Hz".into(),
        };
        let job = Job { sets: vec![(scene::title("battery"), c)], ..Default::default() };
        let (paths, cfg) = (t.pc.paths.clone(), t.pc.cfg.clone());
        ops::apply(&mut t.pc.sys, &paths, &cfg, &mut log, &job, Control::new(), &mut |_| ());
        // A line this young may still wait for its change.
        t.t = crate::win::now() - 9;
        t.e.tick = 0;
        t.run(0, |_, _| ());
        assert!(t.e.unsure);
        t.t += 60;
        t.run(100, |_, _| ());
        assert!(t.pc.toasts.is_empty() && t.pc.fixes.is_empty(), "{:?}", t.titles());
        t.set(screen(), Value::Dword(165));
        t.run(30, |_, _| ());
        assert!(t.pc.toasts.is_empty(), "faster than the scene is no loss");
        // Taking it back is a choice too.
        let ids = log.active();
        t.set(screen(), Value::Dword(60));
        ops::undo(&mut t.pc.sys, &paths, &cfg, &mut log, &ids, Control::new(), &mut |_| ());
        t.t += 60;
        t.run(100, |_, _| ());
        assert!(t.pc.toasts.is_empty() && t.pc.sys.values[&screen()] == Value::Dword(165));
    }

    #[test]
    fn a_scene_that_comes_undone_is_put_back_under_its_name() {
        let mut t = Test::new();
        t.rule(Rule::Scene, "fix");
        t.set(Setting::Animations, Value::Dword(1));
        t.run(20, |_, _| ());
        let set = |setting: Setting, label: &str| Change {
            label: label.into(),
            setting,
            new: Value::Dword(0),
            new_text: "off".into(),
            old_text: "on".into(),
        };
        let boost = Setting::Processor { plan: "p".into(), id: "b".into(), ac: true };
        let mut log = Log::open(t.pc.paths.changes(), "s".into());
        for c in [set(Setting::Animations, "Window animations"), set(boost.clone(), "Processor boost")] {
            fix_line(&mut log, &c);
            t.set(c.setting, c.new);
        }
        t.t += 60;
        t.run(60, |_, _| ());
        assert!(t.pc.toasts.is_empty());
        t.set(Setting::Animations, Value::Dword(1));
        t.run(60, |_, _| ());
        assert_eq!(t.pc.fixes, ["Scene: quiet: off"]);
        assert_eq!(t.pc.sys.values[&Setting::Animations], Value::Dword(0));
        // What needs an administrator is only told.
        t.t += 4000;
        t.set(boost, Value::Dword(2));
        t.run(60, |_, _| ());
        let last = t.pc.toasts.last().unwrap();
        assert!(last.change.is_none() && last.text.contains("administrator") && t.pc.fixes.len() == 1, "{last:?}");
    }

    fn fix_line(log: &mut Log, c: &Change) {
        let kind = Kind::Setting {
            label: c.label.clone(),
            setting: c.setting.clone(),
            old: Value::Dword(1),
            new: c.new.clone(),
            old_text: c.old_text.clone(),
            new_text: c.new_text.clone(),
        };
        log.add(crate::win::now(), &scene::title("quiet"), kind).unwrap();
    }

    fn game(small: bool) -> Option<GameUse> {
        Some(GameUse { name: "demo".into(), path: GAME.into(), small, vram: Some((8 * GB, 2 * GB, 8 * GB)) })
    }

    #[test]
    fn a_game_on_the_slow_chip_and_alerts_that_wait_for_its_end() {
        let mut t = Test::new();
        t.rule(Rule::Game, "fix");
        t.run(100, |n, _| n.game = game(true));
        assert_eq!(t.pc.fixes, ["A game on the slow graphics: high performance"]);
        assert!(t.pc.toasts.is_empty() && t.e.waiting() == 2, "quiet while it runs");
        t.run(20, |_, _| ());
        assert_eq!(t.titles(), ["Triage noticed 2 things"]);
        let all = &t.pc.toasts[0];
        assert!(all.text.contains("filled the graphics memory") && all.text.contains("high performance"), "{}", all.text);
        assert_eq!(all.links.len(), 1);
        // Whoever chose the small chip for a game meant it.
        let mut t = Test::new();
        t.set(Setting::user(PREFS, GAME), Value::Text("GpuPreference=1;".into()));
        t.run(100, |n, _| (n.game = game(true), n.game.as_mut().unwrap().vram = None).0);
        t.run(20, |_, _| ());
        assert!(t.pc.toasts.is_empty() && t.pc.fixes.is_empty());
    }

    #[test]
    fn full_screen_programs_are_not_disturbed() {
        let mut t = Test::new();
        t.run(300, |n, _| (n.crashes, n.busy) = (1, true));
        assert!(t.pc.toasts.is_empty());
        // Heat happens in games, so it does not wait for their end. The rest still does.
        t.run(300, |n, _| (n.temp, n.busy) = (Some(95.0), true));
        assert_eq!(t.titles(), ["The PC stays very hot"]);
        t.run(0, |_, _| ());
        assert_eq!(t.titles().len(), 2);
    }

    /// Hot for minutes: the power mode goes down, the user hears of it even in a game, and it comes back.
    #[test]
    fn it_cools_the_pc_down_and_lets_go_again() {
        let mode = |t: &Test| t.pc.sys.values[&mode_on()].text().unwrap().to_string();
        let hot = |n: &mut Now, _| (n.gpu_temp, n.busy) = (Some(88.0), true);
        let mut t = Test::new();
        t.run(300, hot);
        assert_eq!((mode(&t), t.pc.toasts.len()), (MODE_BALANCED.into(), 1), "without its rule it only tells");
        assert!(t.pc.toasts[0].text.contains("88°C") && t.pc.toasts[0].change.is_some());

        let mut t = Test::new();
        t.rule(Rule::Heat, "fix");
        t.run(170, hot);
        assert_eq!(mode(&t), MODE_BALANCED);
        t.run(60, hot);
        assert_eq!((mode(&t), t.titles()), (MODE_EFFICIENCY.into(), vec!["The graphics card stays very hot. Cooling down"]));
        t.run(300, |n, _| n.gpu_temp = Some(80.0));
        assert_eq!(mode(&t), MODE_EFFICIENCY, "not cool yet");
        t.run(130, |n, _| n.gpu_temp = Some(60.0));
        assert_eq!(mode(&t), MODE_BALANCED);
        t.run(300, |_, _| ());
        t.run(240, hot);
        assert_eq!((mode(&t), t.pc.toasts.len()), (MODE_EFFICIENCY.into(), 1), "again, without a second message");

        // The user wants full speed all the same: nobody argues, and the mode counts as chosen.
        t.set(mode_on(), Value::Text(MODE_PERFORMANCE.into()));
        t.run(600, hot);
        assert_eq!((mode(&t), t.pc.toasts.len(), t.e.state.cooling), (MODE_PERFORMANCE.into(), 1, None));

        // The watcher ends in the middle of it.
        let mut t = Test::new();
        t.rule(Rule::Heat, "fix");
        t.run(240, hot);
        assert_eq!(mode(&t), MODE_EFFICIENCY);
        t.e.stop_cooling(&mut t.pc);
        assert_eq!(mode(&t), MODE_BALANCED);
    }

    #[test]
    fn it_says_what_the_programs_use() {
        let mut t = Test::new();
        t.run(20, |n, i| {
            (n.gpu, n.drive_temp) = (vec![(2, 41.0)], Some(44.0));
            n.procs.push(Proc {
                pid: 2,
                name: "game.exe".into(),
                created: 2,
                cpu_time: i as u64 * 100_000_000,
                private: 2 * GB,
                ..Default::default()
            });
        });
        assert_eq!(t.e.readings[0], "processor 10% · 8.0 GB memory free · drive 44°C");
        assert_eq!(t.e.readings[1], "game: 10.0% processor, 41% graphics, 2.0 GB memory");
        assert!(t.e.readings[2].starts_with("calm: 0.0%"));
    }

    #[test]
    fn heat_and_limits_have_to_last() {
        let mut t = Test::new();
        t.run(170, |n, _| n.temp = Some(95.0));
        t.run(60, |_, _| ());
        assert!(t.pc.toasts.is_empty());
        let load = |n: &mut Now, i: i64| {
            n.procs[0].cpu_time = (n.time as u64) * 10_000_000 * 6;
            // One good reading in between does not start it over.
            n.limit = if i % 7 == 3 { 100.0 } else { 60.0 };
        };
        t.run(170, load);
        assert!(t.pc.toasts.is_empty());
        t.run(60, load);
        assert_eq!(t.titles(), ["The processor is held back"]);
        t.run(3000, load);
        assert_eq!(t.pc.toasts.iter().filter(|a| a.rule == Some(Rule::Throttle)).count(), 1, "one that stays is told once");
    }

    #[test]
    fn a_busy_background_program_but_not_the_one_in_use() {
        let load = |focused: u32| {
            move |n: &mut Now, _: i64| {
                n.procs = vec![
                    Proc { pid: 7, name: "Updater.exe".into(), created: 1, cpu_time: n.time as u64 * 10_000_000, ..Default::default() },
                    Proc { pid: 8, name: "System".into(), created: 1, cpu_time: n.time as u64 * 20_000_000, ..Default::default() },
                ];
                n.focused = focused;
            }
        };
        let mut t = Test::new();
        t.run(900, load(7));
        assert!(t.pc.toasts.is_empty());
        t.run(590, load(0));
        assert!(t.pc.toasts.is_empty());
        t.run(60, load(0));
        assert_eq!(t.titles(), ["Updater keeps the processor busy"]);
        assert!(t.pc.toasts[0].before[0].contains("Updater 10%"), "{:?}", t.pc.toasts[0].before);
        // "Don't tell me again" is about this program only.
        let a = t.pc.toasts[0].clone();
        answer(&t.pc.paths, &a, Act::Never).unwrap();
        t.run(60, |_, _| ());
        t.t += 5000;
        t.run(900, load(0));
        assert_eq!(t.pc.toasts.len(), 1);
    }

    #[test]
    fn a_program_that_grows_for_an_hour() {
        let mut t = Test::new();
        let grow = |step: u64| {
            move |n: &mut Now, i: i64| {
                n.procs[0].private = 500 * MB + i as u64 * step;
                // This one goes up and down.
                let waves = 500 * MB + (i as u64 / 60 % 2) * 600 * MB;
                n.procs.push(Proc { pid: 2, name: "waves.exe".into(), created: 1, private: waves, ..Default::default() });
            }
        };
        t.run(4200, grow(100_000));
        assert!(t.pc.toasts.is_empty(), "38 MB an hour is nothing");
        let mut t = Test::new();
        t.run(4200, grow(3 * MB));
        assert_eq!(t.titles(), ["calm keeps growing"]);
        assert!(t.pc.toasts[0].text.contains("rose from"));
    }

    #[test]
    fn drives_crashes_and_new_startup_entries() {
        let mut t = Test::new();
        let v = |free: u64| Volume { letter: 'C', total: 500 * GB, free, system: true, ..Default::default() };
        t.run(0, |n, _| n.space = Some(vec![v(400 * GB)]));
        assert!(t.pc.toasts.is_empty());
        t.run(0, |n, _| n.space = Some(vec![v(5 * GB)]));
        t.run(0, |n, _| n.crashes = 1);
        let list = |names: &[&str]| Some(names.iter().map(|s| (s.to_lowercase(), s.to_string())).collect());
        t.run(0, |n, _| n.starts = list(&["A", "B"]));
        assert_eq!(t.titles(), ["Drive C: is nearly full", "The display driver crashed"], "the first look is no news");
        t.run(0, |n, _| n.starts = list(&["A"]));
        t.run(0, |n, _| n.starts = list(&["A", "B", "C"]));
        assert_eq!(t.titles()[2], "C starts with Windows now");
        t.t += 700;
        t.run(0, |n, _| n.starts = list(&["A", "D", "E", "F", "G"]));
        assert_eq!(t.titles()[3], "4 new things start with Windows now");
    }

    #[test]
    fn battery_that_goes_by_itself() {
        let mut t = Test::new();
        let on = |level: f32, idle: u64| move |n: &mut Now, _: i64| (n.on_ac, n.battery, n.idle) = (false, Some(level), idle);
        t.run(0, on(90.0, 0));
        t.t += 8 * 3600;
        t.run(0, on(84.0, 0));
        assert!(t.pc.toasts.is_empty(), "under 1% an hour");
        t.t += 2 * 3600;
        t.run(0, on(64.0, 0));
        assert_eq!(t.titles(), ["The battery drained while the PC slept"]);
        t.run(1900, |n, i| on(64.0 - i as f32 * 0.06, 700)(n, i));
        assert_eq!(t.titles()[1], "The battery drains fast while idle");
        let mut t = Test::new();
        t.run(3000, |n, i| (on(90.0 - i as f32 * 0.06, 700)(n, i), n.awake = true).1);
        assert!(t.pc.toasts.is_empty(), "a film is no idling");
        let mut t = Test::new();
        t.run(0, on(90.0, 0));
        t.t += 2 * 3600;
        t.run(0, |n, _| n.battery = Some(50.0));
        assert!(t.pc.toasts.is_empty(), "plugged in again: nobody can tell what happened");
    }

    #[test]
    fn a_pinned_finding_and_an_exempt_program() {
        let mut t = Test::new();
        let pin = store::Pin { program: "calm.exe".into(), title: "checks a file all the time".into(), cpu: 2.0, disk: 0.0 };
        store::answer(&t.pc.paths, Say::Pin(pin)).unwrap();
        t.run(400, |_, _| ());
        assert!(t.pc.toasts.is_empty());
        t.run(700, |n, i| n.procs[0].cpu_time = i as u64 * 10 * 10_000_000 / 4);
        assert_eq!(t.titles(), ["calm is back at it"]);
        t.run(80, |n, _| n.slowed = vec![r"C:\x\Render.exe".into()]);
        assert_eq!(t.titles()[1], "Render runs in efficiency mode");
        assert!(t.pc.toasts[1].change.is_none());
    }

    #[test]
    fn three_notifications_in_ten_minutes_then_one_for_the_rest() {
        let mut t = Test::new();
        let v = |letter| Volume { letter, total: 500 * GB, free: GB, ..Default::default() };
        for l in ['D', 'E', 'F', 'G', 'H'] {
            t.run(0, |n, _| n.space = Some(vec![v(l)]));
        }
        assert_eq!((t.pc.toasts.len(), t.e.waiting()), (3, 2));
        t.run(500, |_, _| ());
        assert_eq!(t.pc.toasts.len(), 3);
        t.run(100, |_, _| ());
        assert_eq!(t.titles()[3..], ["Triage noticed 2 things"]);
        // The limit survives a restart of the watcher.
        store::save_state(&t.pc.paths, &t.e.state).unwrap();
        assert_eq!(Engine::new(t.pc.paths.clone(), 4).state.toasts, t.e.state.toasts);
    }

    #[test]
    fn a_pause_is_really_quiet() {
        let mut t = Test::new();
        t.rule(Rule::Refresh, "fix");
        t.run(20, |_, _| ());
        store::answer(&t.pc.paths, Say::Pause(t.t + 3600)).unwrap();
        t.set(screen(), Value::Dword(60));
        t.run(600, |n, _| n.temp = Some(99.0));
        assert!(t.pc.toasts.is_empty() && t.pc.fixes.is_empty() && t.e.paused(t.t));
        t.run(3600, |_, _| ());
        assert_eq!(t.pc.fixes.len(), 1);
    }

    #[test]
    fn a_rate_changes_what_the_user_wants_only_when_it_stays() {
        let mut t = Test::new();
        t.run(20, |_, _| ());
        t.e.state.base.iter_mut().filter(|b| b.0 == screen()).for_each(|b| b.1 = Value::Dword(60));
        let base = |t: &Test| t.e.state.base.iter().find(|b| b.0 == screen()).unwrap().1.clone();
        // Windows takes a rate back that nobody confirms.
        t.run(10, |_, _| ());
        t.set(screen(), Value::Dword(60));
        t.run(60, |_, _| ());
        assert_eq!((base(&t), t.pc.toasts.len()), (Value::Dword(60), 0));
        t.set(screen(), Value::Dword(165));
        t.run(60, |_, _| ());
        assert_eq!(base(&t), Value::Dword(165));
        // While a driver is replaced, the screen has one rate for a while.
        t.set(screen(), Value::Dword(60));
        t.run(300, |n, _| n.screens.as_mut().unwrap()[0].rates = vec![60]);
        assert_eq!((base(&t), t.pc.toasts.len()), (Value::Dword(165), 0));
        // A game brings its own rate. After it the rate counts again.
        t.run(300, |n, _| n.busy = true);
        assert!(t.pc.toasts.is_empty());
        t.run(60, |_, _| ());
        assert_eq!(t.titles(), ["Refresh rate of Screen: 60 Hz instead of 165 Hz"]);
        // Told once, however long it lasts, and also after a night.
        for _ in 0..3 {
            t.t += 9 * 3600;
            t.run(5000, |n, i| n.on_ac = i > 400);
        }
        assert_eq!(t.pc.toasts.len(), 1);
        // The switch to "fix" is for this one too.
        t.rule(Rule::Refresh, "fix");
        t.run(60, |_, _| ());
        assert_eq!(t.pc.sys.values[&screen()], Value::Dword(165));
        // Nothing is made good that happened while the rule was off.
        t.rule(Rule::Refresh, "off");
        t.set(screen(), Value::Dword(60));
        t.run(60, |_, _| ());
        t.rule(Rule::Refresh, "fix");
        t.t += 4000;
        t.run(60, |_, _| ());
        assert_eq!((base(&t), t.pc.fixes.len()), (Value::Dword(60), 1));
    }

    #[test]
    fn what_happens_in_a_pause_is_told_after_it() {
        let mut t = Test::new();
        let list = |names: &[&str]| Some(names.iter().map(|s| (s.to_lowercase(), s.to_string())).collect());
        t.run(0, |n, _| n.starts = list(&["A"]));
        store::answer(&t.pc.paths, Say::Pause(t.t + 100)).unwrap();
        t.run(0, |n, _| (n.starts, n.crashes) = (list(&["A", "B"]), 1));
        assert!(t.pc.toasts.is_empty());
        t.run(200, |_, _| ());
        assert_eq!(t.titles(), ["Triage noticed 2 things"]);
        assert!(t.pc.toasts[0].text.contains("B starts with Windows now"));
    }

    #[test]
    fn the_preview_shows_todays_value_and_checks_the_change_again() {
        let mut t = Test::new();
        t.run(20, |_, _| ());
        t.set(screen(), Value::Dword(60));
        t.run(60, |_, _| ());
        let mut a = t.pc.toasts[0].clone();
        t.set(screen(), Value::Dword(120));
        let read = |s: &Setting| Ok(t.pc.sys.values.get(s).cloned().unwrap_or(Value::Absent));
        assert_eq!(preview(&a, &t.pc.cfg, &read).unwrap().1.old_text, "120 Hz");
        assert!(preview(&a, &t.pc.cfg, &|_| Ok(Value::Dword(165))).is_err(), "it is back already");
        // Somebody who can write to the data folder still gets no other change in here.
        a.change.as_mut().unwrap().setting = Setting::user(r"Software\Microsoft\Windows\CurrentVersion\Run", "x");
        assert!(preview(&a, &t.pc.cfg, &read).is_err());
    }
}
