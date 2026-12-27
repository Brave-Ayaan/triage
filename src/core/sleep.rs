//! Battery and sleep: levels, what used them, sleep and wake-ups, and how the battery ages. All of it
//! is what Windows wrote down by itself. Nothing here measures anything.

use super::fmt::count;
use super::prepare::Tell;
use super::snapshot::Battery;
use crate::win::events::{self, field, number, parse_iso};
use crate::win::{self, locale};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

pub const HOUR: i64 = 3600;
pub const DAY: i64 = 86_400;
/// How far back all of this looks.
const WEEK: i64 = 7 * DAY;
/// A wake-up after which the PC slept again this soon helped nobody.
const SOON: i64 = 10 * 60;
/// This many wake-ups for nothing are worth a word.
pub const MANY: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sleep {
    pub taken: i64,
    /// `None` on a PC without a battery.
    pub battery: Option<Battery>,
    /// Battery levels, oldest first.
    pub levels: Vec<Level>,
    /// How much a full charge held: (when, mWh), oldest first.
    pub capacity: Vec<(i64, u32)>,
    pub sessions: Vec<Session>,
    /// Devices that can wake the PC, and whether they may.
    pub devices: Vec<(String, bool)>,
    /// The power plan in use, and whether timers may wake the PC on battery: 0 no, 1 yes, 2 important ones.
    pub timers: Option<(String, u32)>,
    /// What `powercfg /lastwake` says, in the language of the PC.
    pub last_wake: Vec<String>,
    /// Only administrators can read this, so it is there when the user asked for it.
    pub locked: Option<Locked>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub at: i64,
    pub pct: f32,
    pub plugged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Who {
    /// A key, the lid, the power button.
    Person,
    /// A timer, a program, Windows.
    Itself,
    /// A device. Whether a person used it, only what happened afterwards tells.
    Device,
    Unknown,
}

/// One sleep, and what ended it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub from: i64,
    pub to: i64,
    pub who: Who,
    pub by: String,
}

/// What an app used in one hour on battery, as Windows estimates it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Use {
    /// The start of the hour.
    pub at: i64,
    pub app: String,
    pub mwh: f32,
}

/// What kept the PC working during one sleep, as a share of that sleep.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Busy {
    pub from: i64,
    pub to: i64,
    pub name: String,
    pub share: f32,
}

/// What only administrators can read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Locked {
    pub uses: Vec<Use>,
    pub busy: Vec<Busy>,
    /// Timers that will wake the PC, in Windows' own words.
    pub timers: Vec<String>,
    pub levels: Vec<Level>,
    pub capacity: Vec<(i64, u32)>,
    /// When it was read.
    pub at: i64,
    /// What could not be read, and why.
    pub gaps: Vec<String>,
}

/// When a battery holds only 80% of what it did when new.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Forecast {
    /// Too few readings, or too short a time.
    Unknown,
    /// It already does.
    Past,
    /// It lost nothing that could be measured so far.
    Flat,
    /// It would need more than ten years.
    Steady,
    At(i64),
}

impl Sleep {
    /// Reads what needs no administrator. Takes a second or two.
    pub fn read() -> Self {
        let now = win::now();
        let mut s = Sleep { taken: now, battery: win::battery::read().map(|b| b.0), ..Default::default() };
        let from = |p: &str, ids: &str| format!("(Provider[@Name='Microsoft-Windows-{p}'] and ({ids}))");
        let week = "TimeCreated[timediff(@SystemTime) <= 604800000]";
        let power = from("Kernel-Power", "EventID=105 or EventID=506 or EventID=507 or EventID=566");
        let wakes = from("Power-Troubleshooter", "EventID=1");
        let mut list = events::query("System", &format!("*[System[({power} or {wakes}) and {week}]]"), 6000).unwrap_or_default();
        list.reverse();
        s.sessions = sessions(&list);
        if s.battery.is_some() {
            s.levels = levels(&list);
            // The charger is plugged in far less often, so these reach back much further than a week.
            let mut old = events::query("System", &format!("*[System[{}]]", from("Kernel-Power", "EventID=105")), 2000).unwrap_or_default();
            old.reverse();
            s.capacity = by_day(old.iter().chain(&list).filter_map(|x| Some((events::time(x)?, reading(x)?.1))).collect());
            s.add_history(HISTORY_WAIT);
            let p = win::power::read();
            s.levels.extend(p.percent.map(|n| Level { at: now, pct: n as f32, plugged: p.on_ac }));
        }
        s.last_wake = win::sleep::lines("/lastwake");
        s.switches()
    }

    /// Adds Windows' own battery report, when it is there within this time.
    pub fn add_history(&mut self, wait: std::time::Duration) {
        if let Some((levels, capacity)) = history(wait) {
            self.add_report(levels, capacity);
        }
    }

    /// A new reading, with what only administrators can read kept from the old one.
    pub fn renew(self) -> Self {
        let mut s = Sleep::read();
        if let Some(l) = self.locked {
            s.unlock(l);
        }
        s
    }

    /// The same data with the current state of everything that can be switched. Quick.
    pub fn switches(mut self) -> Self {
        self.devices = win::sleep::devices();
        self.timers = win::power::plan().ok().and_then(|p| win::power::wake_timers(&p.0).ok().map(|n| (p.0, n)));
        self
    }

    pub fn unlock(&mut self, l: Locked) {
        self.add_report(l.levels.clone(), l.capacity.clone());
        self.locked = Some(l);
    }

    fn add_report(&mut self, levels: Vec<Level>, capacity: Vec<(i64, u32)>) {
        self.levels.extend(levels);
        self.levels.sort_by_key(|l| l.at);
        self.levels.dedup_by_key(|l| l.at);
        self.capacity = by_day(std::mem::take(&mut self.capacity).into_iter().chain(capacity).collect());
    }

    /// Energy by app between two moments, the largest first.
    pub fn uses(&self, from: i64, to: i64) -> Vec<(String, f32)> {
        let mut by: HashMap<&str, f32> = HashMap::new();
        for u in self.locked.iter().flat_map(|l| &l.uses).filter(|u| u.at + HOUR > from && u.at < to) {
            *by.entry(&u.app).or_default() += u.mwh;
        }
        let mut v: Vec<_> = by.into_iter().map(|(a, n)| (a.to_string(), n)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }

    /// An amount of energy as percent of a full battery. `None` when the battery does not say in mWh.
    pub fn percent(&self, mwh: f32) -> Option<f32> {
        let b = self.battery.as_ref().filter(|b| !b.relative && b.full_mwh > 0)?;
        Some(mwh / b.full_mwh as f32 * 100.0)
    }

    /// The level at a moment, and whether both readings around it are close enough to trust the line
    /// between them. `None` before the first and after the last one.
    pub fn level(&self, at: i64) -> Option<(f32, bool)> {
        let i = self.levels.partition_point(|l| l.at <= at);
        let a = self.levels.get(i.checked_sub(1)?)?;
        let Some(b) = self.levels.get(i) else { return (a.at == at).then_some((a.pct, true)) };
        let part = (at - a.at) as f32 / (b.at - a.at).max(1) as f32;
        Some((a.pct + (b.pct - a.pct) * part, b.at - a.at <= 2 * HOUR || self.asleep(at)))
    }

    /// Whether the PC was charging, or the battery did not shrink, around a moment.
    pub fn charging(&self, at: i64) -> bool {
        let i = self.levels.partition_point(|l| l.at <= at);
        let (a, b) = (i.checked_sub(1).and_then(|i| self.levels.get(i)), self.levels.get(i));
        a.zip(b).map_or(a.is_some_and(|a| a.plugged), |(a, b)| b.pct > a.pct || b.pct == a.pct && a.plugged)
    }

    /// Whether the charger was in, by the last reading before a moment.
    pub fn plugged(&self, at: i64) -> bool {
        self.levels.iter().rev().find(|l| l.at < at).is_some_and(|l| l.plugged)
    }

    pub fn asleep(&self, at: i64) -> bool {
        self.sessions.iter().any(|s| s.from <= at && at < s.to)
    }

    /// Whether nobody wanted this wake-up.
    pub fn needless(&self, i: usize) -> bool {
        let s = &self.sessions[i];
        match s.who {
            Who::Person | Who::Unknown => false,
            Who::Itself => true,
            Who::Device => self.sessions.get(i + 1).is_some_and(|n| n.from - s.to < SOON),
        }
    }

    /// The needless wake-ups between two moments by what caused them, the most frequent first.
    pub fn causes(&self, from: i64, to: i64) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for (_, s) in self.sessions.iter().enumerate().filter(|(i, s)| (from..to).contains(&s.to) && self.needless(*i)) {
            match out.iter_mut().find(|o| o.0 == s.by) {
                Some(o) => o.1 += 1,
                None => out.push((s.by.clone(), 1)),
            }
        }
        out.sort_by_key(|o| std::cmp::Reverse(o.1));
        out
    }

    /// How often a device woke the PC for nothing in the last week. When the event names something that
    /// fits several devices, none of them is blamed.
    pub fn blame(&self, device: &str) -> usize {
        let d = device.to_lowercase();
        let same = |s: &Session| {
            let by = s.by.to_lowercase();
            let fits = |d: &str| d.contains(&by) || by.contains(d);
            let one = || self.devices.iter().filter(|x| fits(&x.0.to_lowercase())).count() < 2;
            s.who == Who::Device && !by.is_empty() && (by == d || fits(&d) && one())
        };
        (0..self.sessions.len()).filter(|i| same(&self.sessions[*i]) && self.needless(*i)).count()
    }

    /// What kept the PC working while it slept between two moments: minutes by name, most first.
    /// Only sleeps that the event log also knows count.
    pub fn busy(&self, from: i64, to: i64) -> Vec<(String, f32)> {
        let mut out: Vec<(String, f32)> = Vec::new();
        let slept = |b: &&Busy| b.to > from && b.from < to && self.asleep((b.from + b.to) / 2);
        for b in self.locked.iter().flat_map(|l| &l.busy).filter(slept) {
            let minutes = (b.to - b.from) as f32 / 60.0 * b.share;
            match out.iter_mut().find(|o| o.0 == b.name) {
                Some(o) => o.1 += minutes,
                None => out.push((b.name.clone(), minutes)),
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out
    }

    /// Estimates when a full charge falls to 80% of the design, from a straight line through the past.
    pub fn forecast(&self) -> Forecast {
        let Some(design) = self.battery.as_ref().map(|b| b.design_mwh as f64).filter(|d| *d > 0.0) else { return Forecast::Unknown };
        let (Some(first), Some(last)) = (self.capacity.first(), self.capacity.last()) else { return Forecast::Unknown };
        if last.1 as f64 <= design * 0.8 {
            return Forecast::Past;
        }
        if self.capacity.len() < 4 || last.0 - first.0 < 30 * DAY {
            return Forecast::Unknown;
        }
        // A new battery starts a new line.
        let new = self.capacity.windows(2).rposition(|w| w[1].1 as f64 > w[0].1 as f64 + design * 0.15).map_or(0, |i| i + 1);
        let kept = &self.capacity[new..];
        if kept.len() < 4 || last.0 - kept[0].0 < 30 * DAY {
            return Forecast::Unknown;
        }
        let points: Vec<(f64, f64)> = kept.iter().map(|c| ((c.0 - last.0) as f64 / DAY as f64, c.1 as f64 / design)).collect();
        let n = points.len() as f64;
        let mean = |f: fn(&(f64, f64)) -> f64| points.iter().map(f).sum::<f64>() / n;
        let (x, y) = (mean(|p| p.0), mean(|p| p.1));
        let slope = points.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f64>() / points.iter().map(|p| (p.0 - x).powi(2)).sum::<f64>();
        let days = (0.8 - (y - slope * x)) / slope;
        match days {
            _ if slope >= 0.0 => Forecast::Flat,
            _ if days > 3650.0 => Forecast::Steady,
            // The line may already be there although the last reading is not.
            d => Forecast::At(last.0 + d.max(1.0) as i64 * DAY),
        }
    }

    /// The forecast in words. Always an estimate.
    pub fn forecast_text(&self) -> String {
        match self.forecast() {
            Forecast::Unknown => "80%: n/a, Windows kept too few readings for an estimate".into(),
            Forecast::Past => "Below 80% of its capacity when new".into(),
            Forecast::Flat => "No loss measured so far, so no estimate".into(),
            Forecast::Steady => "Estimate: stays above 80% for years at this pace".into(),
            Forecast::At(t) => {
                let days = (t - self.taken).max(DAY) / DAY;
                let far = if days < 60 { format!("{days} days") } else { format!("{} months", days / 30) };
                format!("Estimate: 80% in about {far}, if it goes on like this")
            }
        }
    }
}

/// The last night until `now`: from 22:00 to 7:00, in local time. In the evening it is still the one before.
pub fn night(now: i64) -> (i64, i64) {
    let t = locale::local(now);
    let hour = t.wHour as i64;
    let midnight = now - hour * HOUR - t.wMinute as i64 * 60 - t.wSecond as i64;
    // On the day the clocks change, that is an hour off.
    let midnight = match locale::local(midnight).wHour {
        23 => midnight + HOUR,
        1 => midnight - HOUR,
        _ => midnight,
    };
    match hour {
        ..7 => (midnight - 2 * HOUR, now),
        _ => (midnight - 2 * HOUR, midnight + 7 * HOUR),
    }
}

/// The last reading of each day.
fn by_day(mut v: Vec<(i64, u32)>) -> Vec<(i64, u32)> {
    v.retain(|x| x.1 > 0);
    v.sort_by_key(|x| x.0);
    let mut out: Vec<(i64, u32)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some(l) if l.0 / DAY == x.0 / DAY => *l = x,
            _ => out.push(x),
        }
    }
    out
}

fn id(xml: &str) -> u32 {
    let n = xml.split("<EventID").nth(1).and_then(|x| x.split_once('>')).and_then(|x| x.1.split('<').next());
    n.and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// What an event says about the battery: charge, full charge, and whether the charger was in.
fn reading(xml: &str) -> Option<(u32, u32, Option<bool>)> {
    let (left, full, plugged) = match id(xml) {
        105 => ("RemainingCapacity", "FullChargeCapacity", "AcOnline"),
        506 => ("BatteryRemainingCapacityOnEnter", "BatteryFullChargeCapacityOnEnter", ""),
        507 => ("BatteryRemainingCapacityOnExit", "BatteryFullChargeCapacityOnExit", "PowerStateAc"),
        566 => ("PreviousEnergyCapacityAtEnd", "PreviousFullEnergyCapacityAtEnd", "PowerStateAc"),
        _ => return None,
    };
    let n = |k| number(xml, k).map(|v| v as u32).filter(|v| *v > 0 && *v < u32::MAX);
    Some((number(xml, left)? as u32, n(full)?, field(xml, plugged).map(|v| v == "true" || v == "1")))
}

fn levels(list: &[String]) -> Vec<Level> {
    let mut plugged = false;
    let mut out: Vec<Level> = Vec::new();
    for x in list {
        let (Some(at), Some((left, full, ac))) = (events::time(x), reading(x)) else { continue };
        plugged = ac.unwrap_or(plugged);
        let l = Level { at, pct: (left as f32 / full as f32 * 100.0).min(100.0), plugged };
        match out.last_mut() {
            Some(o) if o.at == at => *o = l,
            _ => out.push(l),
        }
    }
    out
}

/// Why modern standby ended, by the numbers in Windows' own event manifest.
fn reason(n: u32) -> (Who, String) {
    use Who::*;
    let (who, text) = match n {
        0 => (Unknown, "not recorded"),
        1 => (Person, "power button"),
        2 => (Person, "remote connection"),
        3 | 7 | 8 | 30 => (Itself, "a program turned the screen on"),
        4 | 36..=39 | 54 => (Person, "you"),
        5 | 6 | 28 => (Person, "charger plugged in or out"),
        9 | 24 | 27 | 40 | 41 | 43 => (Itself, "a signal from Windows"),
        10 => (Person, "you signed in"),
        14 => (Person, "sleep button"),
        15 => (Person, "the lid"),
        16 | 49 => (Itself, "battery change"),
        18 => (Itself, "graphics driver"),
        22 => (Person, "you came near"),
        25 => (Unknown, "back from hibernation"),
        31 => (Person, "keyboard"),
        32 => (Person, "mouse"),
        33 => (Person, "touchpad"),
        34 => (Person, "pen"),
        42 => (Person, "your voice"),
        44 => (Person, "fingerprint reader"),
        n => return (Unknown, format!("reason {n} of Windows")),
    };
    (who, text.into())
}

/// What ended a sleep or hibernation, from event 1 of Power-Troubleshooter.
fn waker(xml: &str) -> (Who, String) {
    let text = field(xml, "WakeSourceText").unwrap_or_default().trim().to_string();
    let named = |text: String, other: &str| if text.is_empty() { other.to_string() } else { text };
    match number(xml, "WakeSourceType").unwrap_or(0.0) as u32 {
        1 => (Who::Person, "power button".into()),
        2 => (Who::Person, "sleep button".into()),
        // The PC did not wake for anybody: it only wrote its memory to the drive.
        3 => (Who::Unknown, "going from sleep to hibernation".into()),
        4 => (Who::Itself, "Windows expected you".into()),
        5 => (Who::Device, named(text, "a device without a name")),
        6..=8 => {
            // The sentence around the task is translated, its path is not.
            let task = |s: &str| s.split_once(r"NT TASK\")?.1.split('\'').next()?.rsplit('\\').next().map(String::from);
            let context = field(xml, "WakeTimerContext").unwrap_or_default();
            let owner = field(xml, "WakeTimerOwner").unwrap_or_default();
            let owner = owner.rsplit('\\').next().unwrap_or("").to_string();
            let name = task(&context).or_else(|| task(&text)).unwrap_or(owner);
            (Who::Itself, if name.is_empty() { "a timer".into() } else { format!("timer of {name}") })
        }
        _ => (Who::Unknown, "not recorded".into()),
    }
}

/// Sleeps from events, oldest first. Less than a minute is only a dark screen.
fn sessions(list: &[String]) -> Vec<Session> {
    let (mut out, mut deep) = (Vec::new(), Vec::new());
    let mut open = None;
    for x in list {
        let Some(at) = events::time(x) else { continue };
        match id(x) {
            506 => open = Some(at),
            507 => {
                let (who, by) = reason(number(x, "Reason").unwrap_or(0.0) as u32);
                out.extend(open.take().map(|from| Session { from, to: at, who, by }));
            }
            1 => {
                let t = |k| field(x, k).and_then(|t| parse_iso(&t));
                let (who, by) = waker(x);
                deep.extend(t("SleepTime").zip(t("WakeTime")).map(|(from, to)| Session { from, to, who, by }));
            }
            _ => {}
        }
    }
    // A PC with modern standby can go on to hibernation during it. That is one sleep, not two.
    for d in deep {
        match out.iter_mut().find(|s: &&mut Session| s.from <= d.to && d.from <= s.to) {
            Some(s) if s.who == Who::Unknown && d.who != Who::Unknown => (s.who, s.by) = (d.who, d.by),
            Some(_) => {}
            None => out.push(d),
        }
    }
    out.retain(|s| s.to - s.from >= 60);
    out.sort_by_key(|s| s.from);
    out
}

/// Where a report may be written for a moment.
fn temp() -> Result<std::path::PathBuf, String> {
    // Another program could prepare a trap in the user's own folder for a process with more rights.
    if win::security::elevated() { super::fix::private_temp() } else { Ok(std::env::temp_dir()) }
}

type History = (Vec<Level>, Vec<(i64, u32)>);

/// Most PCs write the report in less. Without administrator rights, others refuse only after half a minute or more.
const HISTORY_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// The battery report, read once in the background while Triage runs, so nobody waits for a slow
/// one. What came after it is in the event log. `None`: refused, or not there yet.
fn history(wait: std::time::Duration) -> Option<History> {
    static ASKED: std::sync::Once = std::sync::Once::new();
    static GOT: std::sync::OnceLock<Option<History>> = std::sync::OnceLock::new();
    let end = std::time::Instant::now() + wait;
    let mut first = false;
    ASKED.call_once(|| {
        first = true;
        std::thread::spawn(|| {
            let x = temp().and_then(|dir| battery_report(&dir, &mut || true)).ok();
            GOT.set(x.map(|x| (report_levels(&x), report_capacity(&x))))
        });
    });
    // Only the first one waits: later ones know that it is slow.
    while first && GOT.get().is_none() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    GOT.get().cloned().flatten()
}

fn battery_report(dir: &Path, go: &mut dyn FnMut() -> bool) -> Result<String, String> {
    // A scan and the timeline may ask at the same time.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("triage-battery-{}-{n}.xml", std::process::id());
    win::sleep::report(dir, &name, &["/batteryreport", "/duration", "7", "/xml"], go)
}

/// The gaps that mean nobody knows whether a timer waits.
pub(super) const STOPPED: &str = "Everything after this: stopped before the end";
const TIMERS: &str = "Wake timers";

impl Locked {
    /// Whether nobody stopped the reading.
    pub fn whole(&self) -> bool {
        !self.gaps.iter().any(|g| g == STOPPED)
    }

    /// Whether the list of wake timers was read. An empty one then means that there are none.
    pub fn timers_read(&self) -> bool {
        !self.gaps.iter().any(|g| g == STOPPED || g.starts_with(TIMERS))
    }
}

/// Everything only administrators can read. `go` hears what happens, and is asked all the time whether to go on.
pub fn locked(dir: &Path, go: &mut dyn FnMut(Option<Tell>) -> bool) -> Locked {
    let step = |s: &str| Some(Tell::Step(s.into()));
    let bad = |e: &str| Some(Tell::Note(format!("skipped: {e}")));
    let mut l = Locked { at: win::now(), ..Default::default() };
    let since = l.at - WEEK;
    let mut gap = |what: &str, e: String| l.gaps.push(format!("{what}: {e}"));
    if win::battery::read().is_some() {
        go(step("Battery use by app"));
        match win::sleep::report(dir, "srum.csv", &["/srumutil", "/csv"], &mut || go(None)).and_then(|t| energy_log(&t, since)) {
            Ok(v) => {
                let apps: std::collections::HashSet<&str> = v.iter().map(|u| u.app.as_str()).collect();
                go(Some(Tell::Note(count(apps.len() as u64, "app"))));
                l.uses = v;
            }
            Err(e) => {
                go(bad(&e));
                gap("Energy by app", e)
            }
        }
        if !go(None) {
            l.gaps.push(STOPPED.into());
            return l;
        }
        go(step("Battery history"));
        match battery_report(dir, &mut || go(None)) {
            Ok(x) => {
                (l.levels, l.capacity) = (report_levels(&x), report_capacity(&x));
                go(Some(Tell::Note(count(l.levels.len() as u64, "reading"))));
            }
            Err(e) => {
                go(bad(&e));
                gap("Battery report", e)
            }
        }
    }
    if !go(None) {
        l.gaps.push(STOPPED.into());
        return l;
    }
    go(step("What kept the PC busy in its sleep"));
    match win::sleep::report(dir, "sleep.xml", &["/sleepstudy", "/duration", "7", "/xml"], &mut || go(None)) {
        Ok(x) => {
            l.busy = sleep_study(&x);
            go(Some(Tell::Note(count(l.busy.len() as u64, "reason"))));
        }
        Err(e) => {
            go(bad(&e));
            gap("Sleep study", e)
        }
    }
    if !go(step("Timers that wake the PC")) {
        l.gaps.push(STOPPED.into());
        return l;
    }
    // Every timer names who set it in brackets: "[PROCESS] ...". Without one there is no such line.
    match win::sleep::ask("/waketimers") {
        Some(v) => {
            l.timers = v.into_iter().filter(|t| t.contains('[')).collect();
            go(Some(Tell::Note(count(l.timers.len() as u64, "timer"))));
        }
        None => {
            go(bad("Windows gave no answer"));
            l.gaps.push(format!("{TIMERS}: Windows gave no answer"))
        }
    }
    l
}

/// The value of an attribute of one XML tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let whole = rest[..i].ends_with(|c: char| c.is_ascii_whitespace());
        rest = &rest[i + name.len()..];
        if whole && let Some(v) = rest.trim_start().strip_prefix('=') {
            return v.trim_start().strip_prefix('"')?.split('"').next();
        }
    }
    None
}

/// The insides of every tag with this name.
fn tags<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let open = format!("<{name}");
    let v: Vec<&str> = xml.split(open.as_str()).skip(1).filter(|t| t.starts_with(|c: char| c.is_ascii_whitespace())).collect();
    v.into_iter().map(|t| t.split('>').next().unwrap_or(t))
}

fn report_levels(xml: &str) -> Vec<Level> {
    let one = |t: &str| {
        let n = |k| attr(t, k)?.parse::<f32>().ok();
        let full = n("FullChargeCapacity").filter(|f| *f > 0.0)?;
        let pct = (n("ChargeCapacity")? / full * 100.0).clamp(0.0, 100.0);
        Some(Level { at: parse_iso(attr(t, "Timestamp")?)?, pct, plugged: attr(t, "Ac")? == "1" })
    };
    tags(xml, "UsageEntry").filter_map(one).collect()
}

fn report_capacity(xml: &str) -> Vec<(i64, u32)> {
    let one = |t: &str| Some((parse_iso(attr(t, "EndDate")?)?, attr(t, "FullChargeCapacity")?.parse().ok()?));
    tags(xml, "HistoryEntry").filter_map(one).collect()
}

/// The components Windows' sleep study blames for work during a sleep.
fn sleep_study(xml: &str) -> Vec<Busy> {
    let mut out = Vec::new();
    for s in xml.split("<ScenarioInstance").skip(1).filter(|s| s.starts_with(|c: char| c.is_ascii_whitespace())) {
        let head = s.split('>').next().unwrap_or(s);
        let time = |k| attr(head, k).and_then(parse_iso);
        let Some((from, to)) = time("EntryTimestamp").zip(time("ExitTimestamp")).filter(|(a, b)| a < b) else { continue };
        for t in tags(s, "TopBlocker") {
            let share = ["ScenarioActiveTimePercent", "ActiveTimePercent"].iter().find_map(|k| attr(t, k)?.parse::<f32>().ok());
            let Some((name, share)) = attr(t, "Name").zip(share.filter(|p| (0.0..=100.0).contains(p))) else { continue };
            out.push(Busy { from, to, name: plain(name), share: share / 100.0 });
        }
    }
    out
}

fn plain(s: &str) -> String {
    let marks = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
    marks.iter().fold(s.to_string(), |t, m| t.replace(m.0, m.1))
}

/// The cells of one line of a CSV file.
fn cells(line: &str) -> Vec<String> {
    let (mut out, mut quoted) = (vec![String::new()], false);
    for c in line.chars() {
        match c {
            '"' => quoted ^= true,
            ',' if !quoted => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out.iter().map(|c| c.trim().to_string()).collect()
}

/// `powercfg /srumutil`: one line for each app and interval, in millijoules. The columns are found by
/// their names, because their number changes with the version of Windows.
fn energy_log(csv: &str, since: i64) -> Result<Vec<Use>, String> {
    const STRANGE: &str = "Windows wrote it in a form Triage does not know";
    let mut lines = csv.trim_start_matches('\u{feff}').lines().filter(|l| !l.trim().is_empty());
    let head: Vec<String> = cells(lines.next().ok_or("the log is empty")?).iter().map(|c| c.to_lowercase()).collect();
    let col = |n: &str| head.iter().position(|c| c == n).ok_or(STRANGE);
    let (app, at, battery, total) = (col("appid")?, col("timestamp")?, col("onbattery")?, col("totalenergyconsumption")?);
    let mut by: HashMap<(i64, String), f64> = HashMap::new();
    let (mut seen, mut read) = (0, 0);
    for l in lines {
        seen += 1;
        let c = cells(l);
        let get = |i: usize| c.get(i).map_or("", String::as_str);
        let Some((t, mj)) = parse_iso(get(at)).zip(get(total).parse::<f64>().ok()) else { continue };
        read += 1;
        if t >= since && mj > 0.0 && matches!(get(battery).to_lowercase().as_str(), "true" | "1") {
            // The time is the end of the interval.
            *by.entry(((t - 1).div_euclid(HOUR) * HOUR, app_name(get(app)))).or_default() += mj / 3600.0;
        }
    }
    if seen > 0 && read == 0 {
        return Err(STRANGE.into());
    }
    let mut v: Vec<Use> = by.into_iter().map(|((at, app), n)| Use { at, app, mwh: n as f32 }).collect();
    v.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.app.cmp(&b.app)));
    Ok(v)
}

/// The log names a program by its path, a Store app by its package and a service as "!!host!..!name".
/// Only the name is kept, never the folder.
fn app_name(id: &str) -> String {
    let id = id.trim_matches('!');
    let last = if id.contains('\\') { id.rsplit('\\').next() } else { id.rsplit('!').next() }.unwrap_or("");
    let stem = last.get(..last.len().saturating_sub(4)).filter(|_| last.to_lowercase().ends_with(".exe"));
    let name = match (stem, last.split_once('_')) {
        (Some(s), _) => s,
        // "Maker.App_1234abcd"
        (None, Some((name, _))) => name.rsplit('.').next().unwrap_or(name),
        _ => last,
    };
    if name.is_empty() {
        return "not named".into();
    }
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const NOW: i64 = 1_798_035_240;

    fn stamp(t: i64) -> String {
        let s = locale::local(t);
        format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}", s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute, s.wSecond)
    }

    fn event(id: u32, at: i64, data: &[(&str, &str)]) -> String {
        let data: String = data.iter().map(|(k, v)| format!("<Data Name='{k}'>{v}</Data>")).collect();
        format!(
            "<Event><System><EventID>{id}</EventID><TimeCreated SystemTime='{}.1Z'/></System><EventData>{data}</EventData></Event>",
            stamp(at)
        )
    }

    #[test]
    fn modern_standby_becomes_sessions_and_levels() {
        let enter = |t| event(506, t, &[("BatteryRemainingCapacityOnEnter", "40000"), ("BatteryFullChargeCapacityOnEnter", "50000")]);
        let exit = |t, why: &str| {
            let left = [("BatteryRemainingCapacityOnExit", "35000"), ("BatteryFullChargeCapacityOnExit", "50000")];
            event(507, t, &[&[("Reason", why), ("PowerStateAc", "false")][..], &left].concat())
        };
        let list = [
            event(105, NOW - 10, &[("AcOnline", "true"), ("RemainingCapacity", "50000"), ("FullChargeCapacity", "50000")]),
            enter(NOW),
            // Hibernation during standby, with the one name the event log has.
            event(
                1,
                NOW + 7000,
                &[("SleepTime", &(stamp(NOW + 600) + ".5Z")), ("WakeTime", &(stamp(NOW + 6900) + "Z")), ("WakeSourceType", "0")],
            ),
            exit(NOW + 7200, "31"),
            enter(NOW + 7300),
            exit(NOW + 7320, "32"),
            enter(NOW + 8000),
            // It went off in between, so the first start has no end.
            enter(NOW + 9000),
            exit(NOW + 9900, "27"),
        ];
        let s = sessions(&list);
        let got: Vec<_> = s.iter().map(|s| (s.to - s.from, s.who, s.by.as_str())).collect();
        assert_eq!(got, [(7200, Who::Person, "keyboard"), (900, Who::Itself, "a signal from Windows")]);
        let l = levels(&list);
        assert_eq!((l[0].pct, l[0].plugged, l[1].pct, l[1].plugged, l[2].pct, l[2].plugged), (100.0, true, 80.0, true, 70.0, false));
        // An old version of the event without the battery.
        assert!(levels(&[event(105, NOW, &[("AcOnline", "true")])]).is_empty());
    }

    fn nap(at: i64, kind: &str, more: &[(&str, &str)]) -> String {
        let (a, b) = (stamp(at), stamp(at + 1200));
        event(1, at + 1201, &[&[("SleepTime", a.as_str()), ("WakeTime", b.as_str()), ("WakeSourceType", kind)][..], more].concat())
    }

    #[test]
    fn classic_sleep_names_what_woke_it() {
        let wifi = [("WakeSourceText", "Example Wi-Fi 6E")];
        let german = [("WakeTimerOwner", r"\Device\X\svchost.exe"), ("WakeTimerContext", r"Windows führt 'NT TASK\Maker\Backup' aus.")];
        let list = [
            nap(NOW, "5", &wifi),
            nap(NOW + 1500, "5", &wifi),
            nap(NOW + 3000, "6", &german),
            nap(NOW + 9000, "6", &german[..1]),
            nap(NOW + 20_000, "5", &wifi),
        ];
        let s = Sleep { sessions: sessions(&list), ..Default::default() };
        let by: Vec<_> = s.sessions.iter().map(|s| s.by.as_str()).collect();
        assert_eq!(by, ["Example Wi-Fi 6E", "Example Wi-Fi 6E", "timer of Backup", "timer of svchost.exe", "Example Wi-Fi 6E"]);
        // After the last one somebody used the PC.
        assert_eq!(
            s.causes(NOW, NOW + DAY),
            [("Example Wi-Fi 6E".into(), 2), ("timer of Backup".into(), 1), ("timer of svchost.exe".into(), 1)]
        );
        assert_eq!((s.blame("Example Wi-Fi 6E (001)"), s.blame("Mouse")), (2, 0));
    }

    #[test]
    fn energy_log_by_app_and_hour() {
        let t = stamp(NOW).replacen('T', ":", 1);
        let csv = format!(
            "\u{feff}AppId, UserId, TimeStamp, OnBattery, CPUEnergyConsumption, TotalEnergyConsumption\r\n\
             \"\\Device\\HarddiskVolume3\\Apps\\Chat, App\\chat.exe\", 1, {t}.0000, TRUE, 1, 3600000\r\n\
             \\Device\\X\\CHAT.EXE, 1, {t}.0000, FALSE, 1, 9\r\n\
             Maker.Photos_8wek, 1, {t}.0000, 1, 1, 7200000\r\n\
             !!svchost.exe!1999/01/01!x!Something, 1, {t}.0000, true, 1, 36000\r\n\
             old.exe, 1, 2001-01-01:00:00:00.0000, true, 1, 36000\r\n"
        );
        let v = energy_log(&csv, NOW - DAY).unwrap();
        let got: Vec<_> = v.iter().map(|u| (u.app.as_str(), u.mwh)).collect();
        assert_eq!(got, [("Chat", 1000.0), ("Photos", 2000.0), ("Something", 10.0)]);
        assert!(v.iter().all(|u| u.at <= NOW && NOW - u.at <= HOUR));
        let battery = Battery { design_mwh: 60_000, full_mwh: 50_000, cycles: 0, relative: false };
        let mut s = Sleep { battery: Some(battery), locked: Some(Locked { uses: v, ..Default::default() }), ..Default::default() };
        assert_eq!(s.uses(NOW - DAY, NOW)[0], ("Photos".into(), 2000.0));
        assert_eq!(s.percent(2000.0), Some(4.0));
        s.battery.as_mut().unwrap().relative = true;
        assert_eq!(s.percent(2000.0), None);
        for bad in ["", "a,b\n1,2", "AppId,TimeStamp,OnBattery,TotalEnergyConsumption\nx,12.24.2026,1,5"] {
            assert!(energy_log(bad, 0).is_err(), "{bad}");
        }
    }

    #[test]
    fn reports_are_read_by_their_attributes() {
        let xml = r#"<BatteryReport xmlns="http://schemas.microsoft.com/battery/2012"><RecentUsage>
            <UsageEntry
              Timestamp="2026-12-22T08:00:00Z" LocalTimestamp="2026-12-22T10:00:00" Ac="0" ChargeCapacity="25000"
              FullChargeCapacity="50000" EntryType="Active" /><UsageEntry Timestamp="x" Ac="1"/></RecentUsage><History>
            <HistoryEntry StartDate="2026-12-01T00:00:00Z" LocalEndDate="2026-12-08T02:00:00" EndDate="2026-12-08T00:00:00Z"
              DesignCapacity="60000" FullChargeCapacity="51000" /></History></BatteryReport>"#;
        let at = parse_iso("2026-12-22T08:00:00").unwrap();
        assert_eq!(report_levels(xml), [Level { at, pct: 50.0, plugged: false }]);
        assert_eq!(report_capacity(xml), [(parse_iso("2026-12-08T00:00:00").unwrap(), 51_000)]);
        let study = r#"<SleepStudy><ScenarioInstances><ScenarioInstance
              EntryTimestamp="2026-12-22T00:00:00Z" ExitTimestamp="2026-12-22T01:00:00Z" ExitReason="1"><TopBlockers>
              <TopBlocker Name="Wi-Fi &amp; more" Id="1" ActiveTimePercent="invalid" ScenarioActiveTimePercent="25"></TopBlocker>
              <TopBlocker Name="Broken" Id="2" ActiveTimePercent="invalid"></TopBlocker>
            </TopBlockers></ScenarioInstance></ScenarioInstances></SleepStudy>"#;
        let from = parse_iso("2026-12-22T00:00:00").unwrap();
        let busy = sleep_study(study);
        assert_eq!(busy, [Busy { from, to: from + 3600, name: "Wi-Fi & more".into(), share: 0.25 }]);
        let mut s = Sleep { locked: Some(Locked { busy, ..Default::default() }), ..Default::default() };
        assert!(s.busy(from, from + DAY).is_empty(), "no sleep is known at that time");
        s.sessions.push(Session { from, to: from + 3600, who: Who::Person, by: "x".into() });
        assert_eq!(s.busy(from, from + DAY), [("Wi-Fi & more".into(), 15.0)]);
        assert!(report_levels("<broken").is_empty() && sleep_study("").is_empty());
    }

    #[test]
    fn forecasts_only_from_enough_readings() {
        let battery = Battery { design_mwh: 100_000, full_mwh: 90_000, cycles: 0, relative: false };
        let line = |n: i64, loss: i64| (0..n).map(|d| (NOW - (n - 1 - d) * 10 * DAY, (95_000 - d * loss) as u32)).collect::<Vec<_>>();
        let of = |capacity| Sleep { taken: NOW, battery: Some(battery.clone()), capacity, ..Default::default() }.forecast();
        // It loses 0.5% every 10 days and stands at 90%.
        let Forecast::At(t) = of(line(11, 500)) else { panic!() };
        assert!((195..=205).contains(&((t - NOW) / DAY)), "{}", (t - NOW) / DAY);
        assert_eq!((of(line(3, 500)), of(line(11, 0)), of(line(11, 2000))), (Forecast::Unknown, Forecast::Flat, Forecast::Past));
        assert_eq!(Sleep::default().forecast(), Forecast::Unknown);
    }

    #[test]
    fn lines_between_readings_and_nights() {
        let l = |h: i64, pct| Level { at: NOW + h * HOUR, pct, plugged: false };
        let s = Sleep { levels: vec![l(0, 80.0), l(2, 60.0), l(10, 70.0)], ..Default::default() };
        assert_eq!((s.level(NOW - 1), s.level(NOW + HOUR), s.level(NOW + 6 * HOUR)), (None, Some((70.0, true)), Some((65.0, false))));
        assert!(!s.charging(NOW) && s.charging(NOW + 3 * HOUR));
        // The made-up now is 14:14.
        let (a, b) = night(NOW);
        assert_eq!((locale::local(a).wHour, locale::local(b).wHour, b - a), (22, 7, 9 * HOUR));
        let late = b - 4 * HOUR;
        assert_eq!(night(late), (a, late));
    }

    /// Reads the real PC. Nothing is changed.
    #[test]
    fn reads_this_pc() {
        let t = std::time::Instant::now();
        let s = Sleep::read();
        println!("{} levels, {} sleeps, {} days of capacity in {:?}", s.levels.len(), s.sessions.len(), s.capacity.len(), t.elapsed());
        assert!(s.levels.iter().all(|l| (0.0..=100.0).contains(&l.pct)) && s.sessions.iter().all(|x| x.from < x.to));
        let t = std::time::Instant::now();
        let _ = s.switches();
        println!("switches {:?}", t.elapsed());
    }
}
