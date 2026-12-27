//! The scan: read facts, measure the cleaner, watch for a minute, run every check.

use super::config::Config;
use super::fmt::{count, size};
use super::model::{Check, Finding, Severity, checks, health};
use super::paths::{Paths, append_line};
use super::prelude::short_name;
use super::prepare::{self, Tell};
use super::sampler::{Sample, Sampler, Watcher};
use super::sleep::Sleep;
use super::snapshot::{PciLink, Snapshot, SysSample};
use super::{collect, online};
use crate::{cleaner, win};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Lets another thread cancel or pause a long task.
#[derive(Default)]
pub struct Control {
    pub cancel: AtomicBool,
    /// Nobody wants what was found so far, so nothing has to be worked out from it.
    pub drop: AtomicBool,
    pub pause: AtomicBool,
}

impl Control {
    /// Lives until the process ends. One small allocation per task the user starts.
    pub fn new() -> &'static Self {
        Box::leak(Box::default())
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn dropped(&self) -> bool {
        self.drop.load(Relaxed)
    }
    /// Waits while paused. False when the task should stop.
    pub fn go(&self) -> bool {
        while self.pause.load(Relaxed) && !self.cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.cancelled()
    }
}

pub enum Event {
    /// What is happening now, and the total progress from 0 to 1.
    Stage(String, f32),
    Running(&'static str),
    Checked(&'static str, Vec<Finding>),
    Sample(Box<Sample>),
    /// One line of what happens, for the user to follow.
    Say(Tell),
    /// What one cleaner rule found.
    Found(cleaner::Found),
}

/// A finished scan, as kept in `last-scan.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scan {
    pub quick: bool,
    pub snapshot: Snapshot,
    pub findings: Vec<Finding>,
}

impl Scan {
    pub fn health(&self) -> u8 {
        health(&self.findings)
    }
    pub fn count(&self, s: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == s).count()
    }
    /// How many checks look fine, how many could not run, and how many there are. One check may
    /// have several findings.
    pub fn tally(&self) -> (usize, usize, usize) {
        let mut worst: std::collections::HashMap<&str, Severity> = Default::default();
        for f in &self.findings {
            let w = worst.entry(&f.check).or_insert(f.severity);
            *w = f.severity.max(*w);
        }
        let n = |s: fn(Severity) -> bool| worst.values().filter(|w| s(**w)).count();
        (n(|s| matches!(s, Severity::Fine | Severity::Info)), n(|s| s == Severity::Skipped), worst.len())
    }
    /// Runs the checks again on the facts it has, for example after admin readings came in.
    pub fn recheck(&mut self, cfg: &Config) {
        self.findings = enabled(cfg).iter().flat_map(|c| c.run(&self.snapshot, cfg)).collect();
    }
    /// Reads the PC again after a fix. The watch and other slow measurements are kept.
    pub fn refresh(&mut self, cfg: &Config) {
        let sleep = self.snapshot.sleep.take();
        let (new, sleep) = std::thread::scope(|s| {
            // The event log takes a moment, but "last night" must not come from days ago.
            let again = |s: Sleep| if crate::win::now() - s.taken < 600 { s.switches() } else { s.renew() };
            let sleep = s.spawn(move || sleep.map(again));
            (collect::snapshot(), sleep.join().unwrap_or_default())
        });
        let old = std::mem::replace(&mut self.snapshot, new);
        let s = &mut self.snapshot;
        (s.watch, s.online, s.cleanable, s.timers) = (old.watch, old.online, old.cleanable, old.timers);
        s.sleep = sleep;
        if s.boot.ok().is_none() {
            s.boot = old.boot;
        }
        // Boot costs only came from the admin reading.
        for i in s.startup.iter_mut().filter(|i| i.cost.is_none()) {
            if let Some(o) = old.startup.iter().find(|o| o.setting == i.setting) {
                (i.cost, i.disk, i.delay) = (o.cost, o.disk, o.delay);
            }
        }
        self.recheck(cfg);
    }
    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&paths.data)
            .and_then(|_| super::paths::replace_file(&paths.last_scan(), &text))
            .map_err(|e| format!("could not save the scan: {e}"))
    }
    pub fn load(paths: &Paths) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(paths.last_scan()).ok()?).ok()
    }
}

/// One line of scan history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanLine {
    pub time: i64,
    pub quick: bool,
    pub health: u8,
    pub problems: usize,
    pub to_fix: usize,
    pub boot_s: Option<f32>,
    pub free: u64,
    /// Percent of the processor used by programs nobody opened. Only a full scan measures it.
    #[serde(default)]
    pub tax: Option<f32>,
}

impl ScanLine {
    pub fn of(s: &Scan) -> Self {
        ScanLine {
            time: s.snapshot.taken,
            quick: s.quick,
            health: s.health(),
            problems: s.count(Severity::Problem),
            to_fix: s.count(Severity::Warn),
            boot_s: s.snapshot.boot.ok().map(|b| b.total()),
            free: s.snapshot.system_volume().map_or(0, |v| v.free),
            tax: s.snapshot.watch.as_ref().filter(|_| !s.quick).map(|w| w.tax()),
        }
    }
}

pub fn enabled(cfg: &Config) -> Vec<&'static dyn Check> {
    checks().into_iter().filter(|c| !cfg.checks.off.iter().any(|x| x == c.info().id)).collect()
}

/// A step before the first check, for the list of steps and the message line.
fn prepare(emit: &mut dyn FnMut(Event), part: f32, t: Tell) {
    if let Tell::Step(s) = &t {
        emit(Event::Stage(format!("preparing and gathering data · {}", s), part));
    }
    emit(Event::Say(t));
}

/// What the first reading found, so the user sees what the checks work with.
fn seen(s: &Snapshot, sleep: &Sleep) -> Vec<Tell> {
    let gpus = s.gpus.iter().map(|g| short_name(&g.name));
    let ram = (s.ram.total > 0).then(|| format!("{} RAM", size(s.ram.total)));
    let pc: Vec<String> = std::iter::once(short_name(&s.cpu.name)).chain(gpus).chain(ram).filter(|x| !x.is_empty()).collect();
    let mut v = vec![Tell::Note(pc.join(" · "))];
    let mut add = |name: &str, note: String| v.extend([Tell::Step(name.into()), Tell::Note(note)]);
    let free = s.system_volume().map_or(String::new(), |v| format!(" · {} free on Windows' drive", size(v.free)));
    add("Drives", format!("{}{free}", count(s.disks.len() as u64, "drive")));
    add("Programs", format!("{} installed · {} may start with Windows", s.apps.len() + s.store.len(), s.startup.len()));
    add("Network", count(s.adapters.len() as u64, "adapter"));
    add("Sleep in the last week", format!("{} ended", count(sleep.sessions.len() as u64, "sleep")));
    v
}

/// Runs a scan. `None` when it was cancelled. Changes nothing on the PC.
pub fn run(cfg: &Config, paths: &Paths, quick: bool, ctl: &'static Control, emit: &mut dyn FnMut(Event)) -> Option<Scan> {
    prepare(emit, 0.0, Tell::Step("Hardware and Windows settings".into()));
    // Both wait for Windows most of the time.
    let (mut snap, mut sleep) = std::thread::scope(|s| {
        let sleep = s.spawn(Sleep::read);
        (collect::snapshot(), sleep.join().unwrap_or_default())
    });
    for t in seen(&snap, &sleep) {
        prepare(emit, 0.01, t);
    }
    // Only when the user already allowed it. A scan never shows the Windows prompt.
    if super::elevate::active() {
        // First, because Triage may be reading them already.
        if !quick {
            match prepare::reports(cfg, false, &|| ctl.cancelled(), &mut |t| prepare(emit, 0.03, t)) {
                Ok(l) => sleep.unlock(l),
                Err(e) => prepare(emit, 0.03, Tell::Note(format!("skipped: {e}"))),
            }
        }
        prepare(emit, 0.04, Tell::Step("What only administrators can see".into()));
        let read = [super::elevate::Action::Read { timers: false }];
        let note = match super::elevate::run(cfg, read.into(), ctl, &mut |_| ()) {
            Ok(super::elevate::Results { readings: Some(a), .. }) => {
                a.merge(&mut snap);
                snap.boot.ok().map_or("read".into(), |b| format!("last start took {:.0} s", b.total()))
            }
            Ok(r) => format!("skipped: {}", r.lost.unwrap_or("Windows gave no answer".into())),
            Err(e) => format!("skipped: {e}"),
        };
        prepare(emit, 0.04, Tell::Note(note));
    }
    snap.sleep = Some(sleep);
    ctl.go().then_some(())?;
    // Quick scans jump from here to the checks.
    let (cleaned, watched) = if quick { (0.6, 0.6) } else { (0.3, 0.95) };
    if !quick {
        let total = cleaner::rules().len() as f32;
        let mut n = 0.0;
        let found = cleaner::scan(cfg, paths, Some(&ctl.cancel), &mut |f| {
            n += 1.0;
            let what = format!("measuring what can be cleaned · {}", f.info().name.to_lowercase());
            emit(Event::Stage(what, 0.05 + (cleaned - 0.05) * n / total));
            emit(Event::Say(Tell::Step(f.info().name.into())));
            emit(Event::Say(Tell::Note(match f.bytes() {
                0 if f.locked => "needs an administrator".into(),
                0 => "nothing to clean".into(),
                n => size(n),
            })));
            emit(Event::Found(f.clone()));
            ctl.go();
        });
        snap.cleanable = Some(cleaner::totals(&found));
        ctl.go().then_some(())?;
    }
    let all = enabled(cfg);
    let mut findings = Vec::new();
    let mut check = |c: &&'static dyn Check, snap: &Snapshot, emit: &mut dyn FnMut(Event)| {
        let id = c.info().id;
        emit(Event::Running(id));
        let f = c.run(snap, cfg);
        emit(Event::Checked(id, f.clone()));
        findings.extend(f);
    };
    for c in all.iter().filter(|c| quick || !c.watches()) {
        check(c, &snap, emit);
    }
    if !quick {
        snap.watch = Some(watch(cfg.scan.watch_seconds, ctl, cleaned, watched, emit)?);
        for c in all.iter().filter(|c| c.watches()) {
            check(c, &snap, emit);
        }
    }
    // The battery report may have come in the meantime.
    if let Some(s) = &mut snap.sleep
        && s.battery.is_some()
    {
        s.add_history(Default::default());
    }
    let mut s = Scan { quick, snapshot: snap, findings };
    // A stable order, whichever way the checks ran. Findings of one check stay together.
    s.recheck(cfg);
    emit(Event::Stage("done".into(), 1.0));
    ctl.go().then_some(s)
}

/// Notes how fast the PCI Express links run, once for each device while it works. What stayed idle
/// is read at the end and marked as such.
fn link_speeds(known: &mut Vec<PciLink>, s: &SysSample, last: bool) {
    let busy = |l: &PciLink| if l.gpu { s.card >= 50.0 } else { s.disk >= 20.0 };
    if !(last || s.card >= 50.0 || s.disk >= 20.0) {
        return;
    }
    let mut now = win::pci::links();
    // `disk` is the busiest drive. With several, nobody knows here which one that was.
    let one = now.iter().filter(|l| !l.gpu).count() == 1;
    for l in &mut now {
        l.loaded = busy(l) && (l.gpu || one);
        // Windows notes the link of a card when the card starts. NVIDIA's driver knows it now. Its idea of
        // the best link already counts a slow slot, so the best one stays Windows' answer.
        if let Some(link) = s.nvidia.as_ref().filter(|_| l.gpu && l.name.contains("NVIDIA")).and_then(|n| n.link) {
            (l.speed, l.width, l.live) = (link.0, link.1, true);
        }
    }
    note_links(known, now, last);
}

fn note_links(known: &mut Vec<PciLink>, now: Vec<PciLink>, last: bool) {
    for l in now {
        if (l.loaded || last) && !known.iter().any(|k| k.gpu == l.gpu && k.name == l.name) {
            known.push(l);
        }
    }
}

fn watch(seconds: u32, ctl: &Control, from: f32, to: f32, emit: &mut dyn FnMut(Event)) -> Option<super::snapshot::Watch> {
    let mut sampler = Sampler::new(true);
    let mut w = Watcher::default();
    let mut next = Instant::now() + Duration::from_secs(1);
    for i in 0..seconds {
        // Asked at least once each time, because a slow reading can take the whole second.
        while ctl.go() && Instant::now() < next {
            std::thread::sleep(Duration::from_millis(50));
        }
        if ctl.cancelled() {
            return None;
        }
        next = Instant::now() + Duration::from_secs(1);
        let s = sampler.sample(true);
        w.add(&s);
        link_speeds(&mut w.watch.links, &s.sys, i + 1 == seconds);
        emit(Event::Stage(format!("watching the system for {seconds} s"), from + (to - from) * (i + 1) as f32 / seconds as f32));
        emit(Event::Sample(Box::new(s)));
    }
    Some(w.finish())
}

/// Saves the scan and adds a line to the history.
pub fn record(s: &Scan, paths: &Paths) -> Result<(), String> {
    s.save(paths)?;
    append_line(&paths.scans(), &ScanLine::of(s))
}

/// The [online] checks. Only called when the user asks for them.
pub fn go_online(s: &mut Scan, cfg: &Config, ctl: &Control) {
    // Cancelled: the last result stays.
    if let Some(o) = online::measure(&s.snapshot.adapters, ctl) {
        s.snapshot.online = Some(o);
    }
    s.recheck(cfg);
}

pub fn new_session() -> String {
    format!("{}-{}", win::now(), std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    fn scan(s: Snapshot) -> Scan {
        let mut s = Scan { quick: false, snapshot: s, findings: vec![] };
        s.recheck(&crate::testutil::public_checks());
        s
    }

    /// A card that works first must not hide a drive that works later.
    #[test]
    fn every_device_is_noted_when_it_works() {
        let link = |name: &str, loaded| PciLink { name: name.into(), gpu: name == "Card", loaded, ..Default::default() };
        let mut known = vec![];
        note_links(&mut known, vec![link("Card", true), link("Drive", false)], false);
        note_links(&mut known, vec![link("Card", false), link("Drive", true)], false);
        note_links(&mut known, vec![link("Card", false), link("Drive", false), link("Other", false)], true);
        let got: Vec<_> = known.iter().map(|l| (l.name.as_str(), l.loaded)).collect();
        assert_eq!(got, [("Card", true), ("Drive", true), ("Other", false)]);
    }

    /// Stopping in the middle of the watch ends the scan at once, without a result.
    #[test]
    fn the_watch_stops_halfway() {
        let ctl = Control::new();
        let mut seen = 0;
        let r = watch(60, ctl, 0.0, 1.0, &mut |e| {
            if let Event::Sample(_) = e {
                seen += 1;
                ctl.cancel.store(true, Relaxed);
            }
        });
        assert!(r.is_none() && seen == 1);
    }

    #[test]
    fn a_cancelled_network_test_keeps_the_old_result() {
        let mut s = scan(sample::healthy());
        let before = serde_json::to_string(&s.snapshot.online).unwrap();
        let ctl = Control::new();
        ctl.cancel.store(true, Relaxed);
        go_online(&mut s, &crate::testutil::public_checks(), ctl);
        assert_eq!(serde_json::to_string(&s.snapshot.online).unwrap(), before);
    }

    #[test]
    fn saves_and_counts() {
        let t = crate::testutil::TempDir::new();
        let p = Paths { config: t.path().into(), data: t.path().join("data") };
        let s = scan(sample::typical());
        assert_eq!((s.count(Severity::Problem), s.count(Severity::Warn), s.health()), (0, 2, 84));
        record(&s, &p).unwrap();
        assert_eq!(Scan::load(&p).unwrap().findings, s.findings);
        let l: Vec<ScanLine> = crate::core::paths::read_lines(&p.scans());
        assert_eq!((l[0].health, l[0].to_fix, l[0].quick), (84, 2, false));
        assert_eq!(scan(sample::healthy()).health(), 100);
    }

    #[test]
    fn checks_can_be_switched_off() {
        let mut cfg = Config::default();
        cfg.checks.off = vec!["rated_speed".into()];
        assert_eq!(enabled(&cfg).len(), checks().len() - 1);
    }

    #[test]
    fn says_what_it_saw() {
        let v = seen(&sample::typical(), &Sleep::default());
        assert!(matches!(&v[0], Tell::Note(n) if n.contains("RAM")), "{v:?}");
        assert!(v[1..].chunks(2).all(|c| matches!(c, [Tell::Step(_), Tell::Note(n)] if !n.is_empty())), "{v:?}");
    }

    /// Read-only, on the real PC.
    #[test]
    fn a_quick_scan_runs_every_check_and_can_be_cancelled() {
        let t = crate::testutil::TempDir::new();
        let p = Paths { config: t.path().into(), data: t.path().into() };
        let (cfg, ctl) = (Config::default(), Control::new());
        let mut done = 0;
        let s = run(&cfg, &p, true, ctl, &mut |e| done += matches!(e, Event::Checked(..)) as usize).unwrap();
        assert_eq!(done, checks().len());
        assert!(s.findings.len() >= done);
        ctl.cancel.store(true, Relaxed);
        assert!(run(&cfg, &p, true, ctl, &mut |_| ()).is_none());
    }
}
