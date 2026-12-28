//! The auto-tuner: tries Windows' own processor settings one after the other, measures speed, heat
//! and power against the settings from before, and keeps only what really helped.
//!
//! Nothing it tries stays. The settings from before are written to a file first and are back when a
//! run ends, however it ends; what won is applied afterwards, as a normal change that can be undone.

use super::bench;
use super::config::Config;
use super::elevate::{self, Action};
use super::model::Change;
use super::paths::{Paths, replace_file};
use super::sampler::Sampler;
use super::scan::Control;
use super::settings::{RealSystem, Setting, System, Value};
use super::snapshot::Power;
use super::stress::{self, Reading};
use crate::win::{disks, power, procs, security};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What counts as better.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    Fast,
    #[default]
    Both,
    Cool,
}

impl Goal {
    pub const ALL: [Goal; 3] = [Goal::Fast, Goal::Both, Goal::Cool];
    pub fn title(self) -> &'static str {
        ["Fastest", "Balanced", "Cool & quiet"][self as usize]
    }
    pub fn about(self) -> &'static str {
        match self {
            Goal::Fast => "keeps whatever is measurably faster, also when it gets warmer",
            Goal::Both => "keeps what is faster without more heat, or cooler without losing speed",
            Goal::Cool => "keeps what is cooler or uses less power, for up to 12% of the speed",
        }
    }
}

/// One measurement under full load, or the average of several.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Round {
    /// Work done in a second. All cores and one core count the same.
    pub speed: f64,
    pub temp: Option<f32>,
    pub watts: Option<f32>,
}

impl Round {
    fn mean(v: &[Round]) -> Round {
        let n = v.len().max(1) as f64;
        // A sensor that was silent once says nothing about the average.
        let all = |f: fn(&Round) -> Option<f32>| v.iter().map(f).sum::<Option<f32>>().map(|s| s / n as f32).filter(|_| !v.is_empty());
        Round { speed: v.iter().map(|r| r.speed).sum::<f64>() / n, temp: all(|r| r.temp), watts: all(|r| r.watts) }
    }
}

/// How much something changed, and how far off that number may be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shift {
    pub by: f64,
    pub off: f64,
}

impl Shift {
    fn of(v: &[f64]) -> Shift {
        let by = v.iter().sum::<f64>() / v.len().max(1) as f64;
        let most = v.iter().map(|x| (x - by).abs()).fold(0.0, f64::max);
        Shift { by, off: most }
    }
    /// Lower by at least this much, and by more than the numbers are off.
    fn down(&self, least: f64) -> bool {
        -self.by >= least.max(self.off * 1.5)
    }
    fn up(&self, least: f64) -> bool {
        self.by >= least.max(self.off * 1.5)
    }
}

/// The settings on trial compared with the ones before: percent of speed and power, and degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub speed: Shift,
    pub watts: Option<Shift>,
    pub heat: Option<Shift>,
}

/// Less than this is noise, on any PC: percent of speed, percent of power, and degrees.
pub const NOISE: (f64, f64, f64) = (2.0, 5.0, 2.0);

impl Diff {
    /// Each block is old, new, new, old: a PC that warms up all the time disturbs both the same.
    fn of(blocks: &[[Round; 4]]) -> Diff {
        let pair = |b: &[Round; 4]| (Round::mean(&[b[0], b[3]]), Round::mean(&[b[1], b[2]]));
        let each = |f: &dyn Fn(Round, Round) -> Option<f64>| -> Option<Shift> {
            let v: Option<Vec<f64>> = blocks.iter().map(pair).map(|(a, b)| f(a, b)).collect();
            v.filter(|v| !v.is_empty()).map(|v| Shift::of(&v))
        };
        let percent = |a: f64, b: f64| (a > 0.0).then(|| (b / a - 1.0) * 100.0);
        Diff {
            speed: each(&|a, b| percent(a.speed, b.speed)).unwrap_or_default(),
            watts: each(&|a, b| percent(a.watts? as f64, b.watts? as f64)),
            heat: each(&|a, b| Some((b.temp? - a.temp?) as f64)),
        }
    }

    /// Whether this is better for the goal. `lost` is the speed that what was kept so far has cost.
    fn wins(&self, goal: Goal, lost: f64) -> bool {
        let cooler = self.heat.is_some_and(|h| h.down(NOISE.2)) || self.watts.is_some_and(|w| w.down(NOISE.1));
        let hotter = self.heat.is_some_and(|h| h.by >= NOISE.2 + 1.0) || self.watts.is_some_and(|w| w.by >= NOISE.1 * 2.0);
        let faster = self.speed.up(NOISE.0);
        match goal {
            Goal::Fast => faster,
            Goal::Both => faster && !hotter || cooler && !hotter && self.speed.by > -NOISE.0 && self.speed.by + lost > -NOISE.0 * 1.5,
            Goal::Cool => cooler && !hotter && self.speed.by + lost > -12.0,
        }
    }

    /// After one block: even with some luck in the next one it cannot win.
    fn hopeless(&self, goal: Goal, lost: f64) -> bool {
        let lucky = |s: Shift, by: f64| Shift { by: s.by + by, off: 0.0 };
        let d = Diff { speed: lucky(self.speed, 3.0), watts: self.watts.map(|w| lucky(w, -4.0)), heat: self.heat.map(|h| lucky(h, -2.0)) };
        !d.wins(goal, lost)
    }
}

/// One setting with the values worth trying.
pub struct Knob {
    pub title: &'static str,
    pub setting: Setting,
    /// (value, plain words)
    pub tries: Vec<(Value, String)>,
    words: fn(&Value) -> String,
}

fn mode_words(v: &Value) -> String {
    power::mode_name(v.text().unwrap_or_default()).into()
}

fn boost_words(v: &Value) -> String {
    let n = v.num().unwrap_or(99) as usize;
    let names = [
        "off",
        "on",
        "aggressive",
        "efficient",
        "efficient, aggressive",
        "aggressive at guaranteed speed",
        "efficient at guaranteed speed",
    ];
    names.get(n).map_or(v.to_string(), |s| s.to_string())
}

fn saving_words(v: &Value) -> String {
    match v.num() {
        Some(0) => "0 (all for speed)".into(),
        Some(100) => "100 (all for saving)".into(),
        _ => v.to_string(),
    }
}

const SAVING: &str = "36687f9e-e3a5-4dbf-b1dc-15eb381c6863";

/// What can be tried on this PC while it is plugged in. Without administrator rights only the power mode.
pub fn knobs(p: &Power, sys: &dyn System, goal: Goal, admin: bool) -> Vec<Knob> {
    let mode = |v: &[&str]| v.iter().map(|m| Value::Text(m.to_string())).collect::<Vec<_>>();
    let nums = |v: &[u32]| v.iter().map(|n| Value::Dword(*n)).collect::<Vec<_>>();
    let on = |id: &str| Setting::Processor { plan: p.plan.clone(), id: id.into(), ac: true };
    let (modes, boost, saving): (&[&str], &[u32], &[u32]) = match goal {
        Goal::Fast => (&[power::MODE_PERFORMANCE, power::MODE_BALANCED], &[2, 1, 4], &[0, 20]),
        Goal::Both => (&[power::MODE_PERFORMANCE, power::MODE_BALANCED, power::MODE_EFFICIENCY], &[3, 4, 2], &[0, 25, 60]),
        Goal::Cool => (&[power::MODE_EFFICIENCY, power::MODE_BALANCED], &[3, 4, 0], &[50, 75, 100]),
    };
    type Words = fn(&Value) -> String;
    let all: [(&'static str, Setting, Vec<Value>, Words); 3] = [
        ("Power mode", Setting::ModeOn { ac: true }, mode(modes), mode_words),
        ("Processor boost", on(power::BOOST), nums(boost), boost_words),
        ("Energy preference", on(SAVING), nums(saving), saving_words),
    ];
    let usable = |s: &Setting| match s {
        // Windows only looks at the mode under its own plan.
        Setting::ModeOn { .. } => p.plan == power::BALANCED,
        // What the helper could not put back is not tried.
        _ => admin && sys.read(s).is_ok_and(|v| elevate::allowed(s, &v)),
    };
    let mut out = Vec::new();
    for (title, setting, values, words) in all.into_iter().filter(|k| usable(&k.1)) {
        let Ok(now) = sys.read(&setting) else { continue };
        // A mode Triage does not know may not come back the same way.
        if matches!(setting, Setting::ModeOn { .. }) && mode_words(&now) == "custom" {
            continue;
        }
        let tries = values.into_iter().filter(|v| *v != now).map(|v| (words(&v), v)).map(|(t, v)| (v, t)).collect();
        out.push(Knob { title, setting, tries, words });
    }
    out
}

/// One idea and what came of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    pub name: String,
    pub diff: Diff,
    pub kept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub time: i64,
    pub goal: Goal,
    pub seconds: u64,
    pub trials: Vec<Trial>,
    /// The settings from before against everything that was kept, measured again at the end.
    pub proof: Option<Diff>,
    pub before: Round,
    pub after: Round,
    /// What to change. Empty when nothing helped.
    pub changes: Vec<Change>,
}

impl Report {
    pub fn load(paths: &Paths) -> Option<Report> {
        serde_json::from_slice(&std::fs::read(paths.data.join("tune-last.json")).ok()?).ok()
    }
    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&paths.data)
            .and_then(|_| replace_file(&paths.data.join("tune-last.json"), text))
            .map_err(|e| format!("the result could not be saved: {e}"))
    }
    /// "11 °C cooler, 2% faster", or that nothing helped.
    pub fn headline(&self, degrees: &dyn Fn(f64) -> String) -> String {
        let Some(d) = self.proof.filter(|_| !self.changes.is_empty()) else {
            return "Nothing helped, so nothing was changed".into();
        };
        let mut v = Vec::new();
        if let Some(h) = d.heat.filter(|h| h.by.abs() >= 1.0) {
            v.push(format!("{} {}", degrees(h.by.abs()), if h.by < 0.0 { "cooler" } else { "warmer" }));
        }
        if d.speed.by.abs() >= 0.5 {
            v.push(format!("{:.0}% {}", d.speed.by.abs().max(1.0), if d.speed.by > 0.0 { "faster" } else { "slower" }));
        }
        if let Some(w) = d.watts.filter(|w| w.by.abs() >= 1.0) {
            v.push(format!("{:.0}% {} power", w.by.abs(), if w.by < 0.0 { "less" } else { "more" }));
        }
        v.join(", ")
    }
}

/// News for whoever watches a run.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// What is tried now, and how much of the run is done.
    Now(String, f32),
    /// A measurement, and whether it was one of the settings on trial.
    Point(Round, bool),
    Judged(Trial),
}

// ---------------------------------------------------------------- putting things back

/// The settings from before a run, on disk while it lasts.
#[derive(Serialize, Deserialize)]
struct Journal {
    pid: u32,
    created: i64,
    before: Vec<(Setting, Value)>,
}

fn journal(paths: &Paths) -> PathBuf {
    paths.data.join("tune-before.json")
}

fn read_journal(file: &Path) -> Option<Journal> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn alive(j: &Journal) -> bool {
    use windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    procs::open(j.pid, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|h| procs::started(&h)) == Some(j.created)
}

/// Whether a run goes on now, in any window of Triage. Nobody else may judge the settings meanwhile.
pub fn running(paths: &Paths) -> bool {
    read_journal(&journal(paths)).is_some_and(|j| alive(&j))
}

/// The settings a run that was cut off left behind, for example by a power failure.
pub fn left(paths: &Paths) -> Vec<Setting> {
    read_journal(&journal(paths)).filter(|j| !alive(j)).map_or(vec![], |j| j.before.into_iter().map(|b| b.0).collect())
}

/// Puts every setting back that is not as it was. The file goes when all of them are.
fn put_back(sys: &mut dyn System, file: &Path, before: &[(Setting, Value)]) -> Result<(), String> {
    let mut bad = None;
    for (s, v) in before {
        if sys.read(s).as_ref() != Ok(v)
            && let Err(e) = sys.write(s, v)
        {
            bad.get_or_insert(format!("{s} could not be put back to {v}: {e}. Triage tries again the next time it opens"));
        }
    }
    match bad {
        Some(e) => Err(e),
        None => std::fs::remove_file(file).map_err(|e| format!("everything is back, but {} could not be deleted: {e}", file.display())),
    }
}

/// Puts back what a run that was cut off left behind.
pub fn recover(sys: &mut dyn System, paths: &Paths) -> Result<(), String> {
    let file = journal(paths);
    match read_journal(&file) {
        Some(j) if !alive(&j) => put_back(sys, &file, &j.before),
        _ => Ok(()),
    }
}

/// Windows' settings, where the ones for administrators go through Triage's helper.
pub struct Helped(Config);

impl Helped {
    pub fn new(cfg: &Config) -> Self {
        let mut cfg = cfg.clone();
        // Putting something back must work with a damaged settings file too. How long cleaned files are
        // kept is unknown then, so none are emptied.
        if std::mem::take(&mut cfg.broken) {
            cfg.cleaner.undo_days = u32::MAX;
        }
        Helped(cfg)
    }
}

impl System for Helped {
    fn read(&self, s: &Setting) -> Result<Value, String> {
        RealSystem.read(s)
    }
    fn write(&mut self, s: &Setting, v: &Value) -> Result<(), String> {
        if !s.needs_admin() || security::elevated() {
            return RealSystem.write(s, v);
        }
        // Not the run's own switch: putting things back must not be stopped.
        let ctl = Control::default();
        let r = elevate::run(&self.0, vec![Action::Set { setting: s.clone(), value: v.clone() }], &ctl, &mut |_| ())?;
        match r.done.first() {
            Some(d) if d.ok => Ok(()),
            Some(d) => Err(d.message.clone()),
            None => Err(r.lost.unwrap_or("the helper did not answer".into())),
        }
    }
    fn restore_point(&mut self) -> Result<(), String> {
        Err("not here".into())
    }
}

// ---------------------------------------------------------------- the search

/// Blocks of four measurements for each idea, and for the proof at the end.
const BLOCKS: (usize, usize) = (2, 3);

/// Measurements a run takes at most.
fn rounds(knobs: &[Knob]) -> usize {
    (knobs.iter().map(|k| k.tries.len()).sum::<usize>() * BLOCKS.0 + BLOCKS.1) * 4
}

struct Search<'a> {
    sys: &'a mut dyn System,
    measure: &'a mut dyn FnMut() -> Result<Round, String>,
    ctl: &'a Control,
    tell: &'a mut dyn FnMut(News),
    done: usize,
    all: usize,
}

type Set = Vec<(Setting, Value)>;

impl Search<'_> {
    fn switch(&mut self, to: &Set) -> Result<(), String> {
        for (s, v) in to {
            if self.sys.read(s)? != *v {
                self.sys.write(s, v)?;
            }
        }
        Ok(())
    }

    fn round(&mut self, what: &str, set: &Set, on_trial: bool) -> Result<Round, String> {
        if self.ctl.cancelled() {
            return Err(STOPPED.into());
        }
        (self.tell)(News::Now(what.into(), self.done as f32 / self.all as f32));
        self.switch(set)?;
        let r = (self.measure)()?;
        // Windows or another program may have changed it back meanwhile.
        for (s, v) in set {
            if self.sys.read(s)? != *v {
                return Err(format!("Something else changed the {s} during the test"));
            }
        }
        self.done += 1;
        (self.tell)(News::Point(r, on_trial));
        Ok(r)
    }

    fn block(&mut self, what: &str, old: &Set, new: &Set) -> Result<[Round; 4], String> {
        Ok([self.round(what, old, false)?, self.round(what, new, true)?, self.round(what, new, true)?, self.round(what, old, false)?])
    }
}

pub const STOPPED: &str = "You stopped it";

/// Tries everything, and says what helped. The settings are the ones from before when it returns, or the
/// error says which are not.
pub fn run(
    sys: &mut dyn System,
    paths: &Paths,
    goal: Goal,
    knobs: &[Knob],
    measure: &mut dyn FnMut() -> Result<Round, String>,
    ctl: &Control,
    tell: &mut dyn FnMut(News),
) -> Result<Report, String> {
    use windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    if knobs.iter().all(|k| k.tries.is_empty()) {
        return Err("There is nothing to try on this PC".into());
    }
    let file = journal(paths);
    if file.exists() {
        return Err("Another run is going on, or was cut off. Put its settings back first".into());
    }
    let before: Set = knobs.iter().map(|k| Ok((k.setting.clone(), sys.read(&k.setting)?))).collect::<Result<_, String>>()?;
    let me = std::process::id();
    let created = procs::open(me, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|h| procs::started(&h)).unwrap_or(0);
    let text = serde_json::to_vec(&Journal { pid: me, created, before: before.clone() }).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&paths.data)
        .and_then(|_| replace_file(&file, text))
        .map_err(|e| format!("The settings from before could not be written down, so nothing was tried: {e}"))?;
    let start = Instant::now();
    let mut s = Search { sys: &mut *sys, measure, ctl, tell, done: 0, all: rounds(knobs) };
    let found = search(&mut s, goal, knobs, &before);
    let back = put_back(sys, &file, &before);
    let mut r = match (found, back) {
        (Ok(r), Ok(())) => r,
        (Err(e), Ok(())) => return Err(e),
        (_, Err(e)) => return Err(e),
    };
    r.time = crate::win::now();
    r.seconds = start.elapsed().as_secs();
    Ok(r)
}

fn search(s: &mut Search, goal: Goal, knobs: &[Knob], before: &Set) -> Result<Report, String> {
    let mut best = before.clone();
    let mut trials = Vec::new();
    let mut lost = 0.0;
    for (i, k) in knobs.iter().enumerate() {
        for (value, words) in &k.tries {
            let mut new = best.clone();
            new[i].1 = value.clone();
            let name = format!("{}: {words}", k.title);
            let end = s.done + BLOCKS.0 * 4;
            let mut blocks = vec![s.block(&name, &best, &new)?];
            while blocks.len() < BLOCKS.0 && !Diff::of(&blocks).hopeless(goal, lost) {
                blocks.push(s.block(&name, &best, &new)?);
            }
            // What was skipped counts as done.
            s.done = end;
            let diff = Diff::of(&blocks);
            let kept = blocks.len() == BLOCKS.0 && diff.wins(goal, lost);
            if kept {
                best = new;
                lost += diff.speed.by.min(0.0);
            }
            let t = Trial { name, diff, kept };
            (s.tell)(News::Judged(t.clone()));
            trials.push(t);
        }
    }
    let mut r =
        Report { time: 0, goal, seconds: 0, trials, proof: None, before: Round::default(), after: Round::default(), changes: vec![] };
    if best == *before {
        return Ok(r);
    }
    // The best of many tries is partly luck, so it has to win once more against the start.
    let blocks: Vec<[Round; 4]> = (0..BLOCKS.1).map(|_| s.block("Proof: before against after", before, &best)).collect::<Result<_, _>>()?;
    let proof = Diff::of(&blocks);
    r.before = Round::mean(&blocks.iter().flat_map(|b| [b[0], b[3]]).collect::<Vec<_>>());
    r.after = Round::mean(&blocks.iter().flat_map(|b| [b[1], b[2]]).collect::<Vec<_>>());
    r.proof = Some(proof);
    if proof.wins(goal, 0.0) {
        let changed = knobs.iter().zip(before.iter().zip(&best)).filter(|(_, (a, b))| a != b);
        r.changes = changed
            .map(|(k, (old, new))| Change {
                label: format!("{} when plugged in", k.title),
                setting: k.setting.clone(),
                new: new.1.clone(),
                new_text: (k.words)(&new.1),
                old_text: (k.words)(&old.1),
            })
            .collect();
    }
    Ok(r)
}

// ---------------------------------------------------------------- measuring for real

/// The parts of one measurement: warming up, all cores, one core.
const WARM: Duration = Duration::from_secs(3);
const ALL: Duration = Duration::from_secs(6);
const ONE: Duration = Duration::from_millis(2500);

/// Why a run cannot start or go on.
fn trouble(plugged: bool) -> Option<String> {
    (!plugged).then(|| "The PC runs on battery. Plug it in, and leave it plugged in".to_string())
}

/// Whether something is in the way right now. Reads for two seconds.
pub fn ready() -> Result<(), String> {
    if let Some(why) = trouble(power::status().ACLineStatus != 0) {
        return Err(why);
    }
    let mut s = Sampler::new(true);
    std::thread::sleep(Duration::from_secs(2));
    let s = s.sample(false).sys;
    if let Some(why) = Reading::of(&s, disks::system_temp()).danger() {
        return Err(why);
    }
    if !s.blind && s.cpu > 30.0 {
        return Err(format!("Other programs keep the processor at {:.0}%. Close them first, or the result would be luck", s.cpu));
    }
    Ok(())
}

/// The real measurement. Ends with an error when the user stops it, or when it gets dangerous.
pub fn measurer(ctl: &'static Control) -> impl FnMut() -> Result<Round, String> {
    let mut sampler = Sampler::new(true);
    move || {
        stress::no_sleep(true);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        load(threads, WARM, ctl, &mut sampler)?;
        let (all, temp, watts) = load(threads, ALL, ctl, &mut sampler)?;
        let (one, ..) = load(1, ONE, ctl, &mut sampler)?;
        stress::no_sleep(false);
        Ok(Round { speed: (all * one).sqrt(), temp, watts })
    }
}

/// Works for this long, and watches over it. Speed, temperature at the end, and average watts.
fn load(threads: usize, time: Duration, user: &'static Control, sampler: &mut Sampler) -> Result<(f64, Option<f32>, Option<f32>), String> {
    let own = Control::default();
    let done = AtomicBool::new(false);
    let mut readings: Vec<Reading> = Vec::new();
    let mut why = None;
    // The time since the last measurement is not part of this one.
    sampler.sample(false);
    let speed = std::thread::scope(|s| {
        let work = s.spawn(|| {
            let v = bench::cpu(threads, time, &own);
            done.store(true, Relaxed);
            v
        });
        let (mut looked, tick) = (Instant::now(), Duration::from_millis(100));
        while !done.load(Relaxed) {
            let (nap, up) = (Instant::now(), stress::awake());
            std::thread::sleep(tick);
            let slept = nap.elapsed().saturating_sub(stress::awake().saturating_sub(up));
            let mut bad = stress::hangs(nap.elapsed().saturating_sub(tick), slept, Duration::ZERO).map(String::from);
            if user.cancelled() {
                bad = Some(STOPPED.into());
            }
            if looked.elapsed() >= Duration::from_secs(1) {
                looked = Instant::now();
                let r = Reading::of(&sampler.sample(false).sys, None);
                readings.push(r);
                bad = bad.or(r.danger()).or(trouble(power::status().ACLineStatus != 0));
            }
            if bad.is_some() && why.is_none() {
                why = bad;
                own.cancel.store(true, Relaxed);
            }
        }
        work.join().unwrap_or(0.0)
    });
    if let Some(why) = why {
        return Err(why);
    }
    let mean = |v: Vec<f32>| (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32);
    let end = readings.len().saturating_sub(3);
    Ok((speed, mean(readings[end..].iter().filter_map(|r| r.cpu_c).collect()), mean(readings.iter().filter_map(|r| r.cpu_w).collect())))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn paths(t: &TempDir) -> Paths {
        Paths { config: t.path().join("c"), data: t.path().join("d") }
    }

    fn plan() -> Power {
        Power { plan: power::BALANCED.into(), ..Default::default() }
    }

    fn boost() -> Setting {
        Setting::Processor { plan: power::BALANCED.into(), id: power::BOOST.into(), ac: true }
    }
    fn saving() -> Setting {
        Setting::Processor { plan: power::BALANCED.into(), id: SAVING.into(), ac: true }
    }

    /// Settings that a made-up PC and the tuner share.
    #[derive(Clone)]
    struct Pc(Rc<RefCell<MockSystem>>);

    impl System for Pc {
        fn read(&self, s: &Setting) -> Result<Value, String> {
            self.0.borrow().read(s)
        }
        fn write(&mut self, s: &Setting, v: &Value) -> Result<(), String> {
            self.0.borrow_mut().write(s, v)
        }
        fn restore_point(&mut self) -> Result<(), String> {
            Err("no".into())
        }
    }

    fn pc() -> Pc {
        let mut m = MockSystem::default();
        m.values.insert(Setting::ModeOn { ac: true }, Value::Text(power::MODE_BALANCED.into()));
        m.values.insert(boost(), Value::Dword(2));
        m.values.insert(saving(), Value::Dword(33));
        Pc(Rc::new(RefCell::new(m)))
    }

    /// A PC that warms up slowly, with noise, where each setting does what `f` says: (speed, degrees, watts).
    fn made_up(pc: &Pc, noise: f64, f: impl Fn(&Pc) -> (f64, f32, f32)) -> impl FnMut() -> Result<Round, String> {
        let (pc, mut n) = (pc.clone(), 0u32);
        move || {
            n += 1;
            let wave = ((n * 7919 % 13) as f64 / 6.0 - 1.0) * noise;
            let (speed, temp, watts) = f(&pc);
            let warm = 6.0 * (1.0 - (-(n as f32) / 20.0).exp());
            Ok(Round { speed: speed * (1.0 + wave / 100.0), temp: Some(temp + warm), watts: Some(watts) })
        }
    }

    fn go(pc: &Pc, p: &Paths, goal: Goal, measure: &mut dyn FnMut() -> Result<Round, String>) -> Result<Report, String> {
        let k = knobs(&plan(), pc, goal, true);
        run(&mut pc.clone(), p, goal, &k, measure, &Control::default(), &mut |_| ())
    }

    #[test]
    fn it_finds_what_helps_and_puts_everything_back() {
        let t = TempDir::new();
        let (p, pc) = (paths(&t), pc());
        let start = pc.0.borrow().clone();
        // The efficient boost is cooler for free; saving energy costs a lot of speed.
        let world = |pc: &Pc| {
            let cool = pc.read(&boost()) == Ok(Value::Dword(3));
            let slow = pc.read(&saving()).ok().and_then(|v| v.num()).unwrap_or(0) as f64;
            (100.0 - slow / 5.0, if cool { 79.0 } else { 90.0 }, if cool { 40.0 } else { 55.0 })
        };
        let r = go(&pc, &p, Goal::Both, &mut made_up(&pc, 0.5, world)).unwrap();
        assert_eq!(*pc.0.borrow(), start, "a run changes nothing for good");
        assert!(!journal(&p).exists());
        let new: Vec<_> = r.changes.iter().map(|c| (c.setting.clone(), c.new.clone())).collect();
        assert_eq!(new, [(boost(), Value::Dword(3)), (saving(), Value::Dword(0))]);
        let d = r.proof.unwrap();
        assert!((d.heat.unwrap().by + 11.0).abs() < 1.0 && d.speed.by > 5.0, "{d:?}");
        assert!(r.headline(&|d| format!("{d:.0} °C")).starts_with("11 °C cooler, "), "{}", r.headline(&|d| format!("{d:.0} °C")));
        r.save(&p).unwrap();
        let old = Report::load(&p).unwrap();
        assert_eq!((old.changes, old.trials.len(), old.time), (r.changes, r.trials.len(), r.time));
    }

    #[test]
    fn noise_and_warming_up_are_no_reason_to_change_anything() {
        for goal in Goal::ALL {
            for noise in [0.0, 1.5, 6.0] {
                let t = TempDir::new();
                let (p, pc) = (paths(&t), pc());
                let r = go(&pc, &p, goal, &mut made_up(&pc, noise, |_| (100.0, 80.0, 50.0))).unwrap();
                assert!(r.changes.is_empty(), "{goal:?} {noise} {r:?}");
                assert!(r.headline(&|_| String::new()).starts_with("Nothing helped"));
            }
        }
    }

    #[test]
    fn each_goal_wants_something_else() {
        // The performance mode is 6% faster and 8 degrees hotter, the efficient one 9% slower and 10 cooler.
        let world = |pc: &Pc| match pc.read(&Setting::ModeOn { ac: true }) {
            Ok(Value::Text(m)) if m == power::MODE_PERFORMANCE => (106.0, 88.0, 65.0),
            Ok(Value::Text(m)) if m == power::MODE_EFFICIENCY => (91.0, 70.0, 35.0),
            _ => (100.0, 80.0, 50.0),
        };
        let want = [(Goal::Fast, Some(power::MODE_PERFORMANCE)), (Goal::Both, None), (Goal::Cool, Some(power::MODE_EFFICIENCY))];
        for (goal, mode) in want {
            let t = TempDir::new();
            let pc = pc();
            let r = go(&pc, &paths(&t), goal, &mut made_up(&pc, 0.4, world)).unwrap();
            assert_eq!(r.changes.first().and_then(|c| c.new.text()), mode, "{goal:?}");
        }
    }

    #[test]
    fn stopping_errors_and_danger_put_everything_back() {
        for end in 0..30 {
            let t = TempDir::new();
            let (p, pc) = (paths(&t), pc());
            let start = pc.0.borrow().clone();
            let mut n = 0;
            let r = go(&pc, &p, Goal::Both, &mut || {
                n += 1;
                assert!(running(&p), "the settings from before are on disk");
                if n > end { Err("too hot".into()) } else { Ok(Round { speed: 100.0 + n as f64, temp: None, watts: None }) }
            });
            assert_eq!(r, Err("too hot".into()));
            assert_eq!(*pc.0.borrow(), start);
            assert!(!running(&p) && left(&p).is_empty());
        }
        let (t, pc, ctl) = (TempDir::new(), pc(), Control::default());
        ctl.cancel.store(true, Relaxed);
        let k = knobs(&plan(), &pc, Goal::Fast, true);
        let r = run(&mut pc.clone(), &paths(&t), Goal::Fast, &k, &mut || panic!("measured"), &ctl, &mut |_| ());
        assert_eq!(r, Err(STOPPED.into()));
    }

    #[test]
    fn a_run_that_was_cut_off_is_repaired_the_next_time() {
        let t = TempDir::new();
        let (p, mut pc) = (paths(&t), pc());
        let start = pc.0.borrow().clone();
        let before = vec![(boost(), Value::Dword(2)), (saving(), Value::Dword(33))];
        // No process has this start time.
        let j = Journal { pid: std::process::id(), created: 1, before };
        std::fs::create_dir_all(&p.data).unwrap();
        std::fs::write(journal(&p), serde_json::to_vec(&j).unwrap()).unwrap();
        pc.write(&saving(), &Value::Dword(100)).unwrap();
        assert!(!running(&p));
        assert_eq!(left(&p), [boost(), saving()]);
        assert!(go(&pc, &p, Goal::Both, &mut || panic!("measured")).unwrap_err().contains("cut off"));
        // Without the rights for it the file stays, for the next try.
        pc.0.borrow_mut().broken.push(saving());
        assert!(recover(&mut pc, &p).unwrap_err().contains("could not be put back"));
        assert_eq!(left(&p).len(), 2);
        pc.0.borrow_mut().broken.clear();
        recover(&mut pc, &p).unwrap();
        assert_eq!((pc.0.borrow().clone(), left(&p).len()), (start, 0));
        recover(&mut pc, &p).unwrap();
    }

    #[test]
    fn something_else_that_changes_the_settings_ends_it() {
        let t = TempDir::new();
        let (p, pc) = (paths(&t), pc());
        let r = go(&pc, &p, Goal::Both, &mut || {
            pc.clone().write(&boost(), &Value::Dword(5)).unwrap();
            Ok(Round { speed: 1.0, ..Default::default() })
        });
        assert!(r.unwrap_err().contains("Something else changed"));
    }

    #[test]
    fn it_tries_only_what_can_be_put_back() {
        let pc = pc();
        let titles = |p: &Power, admin| knobs(p, &pc, Goal::Both, admin).iter().map(|k| k.title).collect::<Vec<_>>();
        assert_eq!(titles(&plan(), true).len(), 3);
        assert_eq!(titles(&plan(), false), ["Power mode"]);
        assert!(titles(&Power { plan: power::POWER_SAVER.into(), ..Default::default() }, true).is_empty(), "nothing readable there");
        for k in Goal::ALL.iter().flat_map(|g| knobs(&plan(), &pc, *g, true)) {
            let now = pc.read(&k.setting).unwrap();
            assert!(!k.tries.is_empty() && k.tries.iter().all(|t| t.0 != now));
            assert!(!k.setting.needs_admin() || k.tries.iter().all(|t| elevate::allowed(&k.setting, &t.0)));
        }
        pc.0.borrow_mut().values.insert(Setting::ModeOn { ac: true }, Value::Text("3af9b8d9-7c97-431d-ad78-34a8bfea439f".into()));
        assert_eq!(titles(&plan(), false), [""; 0], "a mode of the maker");
        let longest = |g: &Goal| (WARM + ALL + ONE) * rounds(&knobs(&plan(), &pc, *g, true)) as u32;
        assert!(Goal::ALL.iter().all(|g| longest(g) < Duration::from_secs(20 * 60)));
    }

    /// The load itself, for a moment and without touching a setting.
    #[test]
    fn the_real_load_measures_and_stops() {
        let mut s = Sampler::new(true);
        match load(1, Duration::from_millis(300), Control::new(), &mut s) {
            Ok(r) => assert!(r.0 > 0.0),
            Err(e) => assert!(!e.is_empty()),
        }
        let c = Control::new();
        c.cancel.store(true, Relaxed);
        let t = Instant::now();
        assert_eq!(load(1, Duration::from_secs(30), c, &mut s).unwrap_err(), STOPPED);
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(trouble(true).is_none() && trouble(false).is_some());
    }
}
