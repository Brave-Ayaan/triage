//! The recording: every process, ten times a second. Everything is kept as plain numbers, and looked
//! at only when the recording is over, so that Triage itself stays out of the picture.

use super::cadence::{self, Cadence};
use super::configs::{is_config, private};
use super::scripts::is_script;
use super::trace::Traced;
use crate::core::energy::{self, Draw};
use crate::core::sampler::Sampler;
use crate::core::scan::Control;
use crate::core::snapshot::SysSample;
use crate::win::procs::{self, Proc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Seconds between two looks at all processes.
pub const STEP: f64 = 0.1;

/// What kind of activity has a rhythm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Wake,
    /// It wakes, and reads or writes files each time.
    WakeAndFiles,
    Files,
    /// Starts another program.
    Start,
    Rewrite,
    Network,
    Registry,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Beat {
    pub cadence: Cadence,
    pub what: What,
    pub thread: Option<u32>,
    /// Share of the whole processor this thread uses, in percent.
    pub cpu: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    /// It has no window.
    #[default]
    Hidden,
    /// All its windows are minimised.
    Minimised,
    /// It has a window, but another one was in use.
    Background,
    /// Its window was in use for some of the time.
    Foreground,
}

/// A file that was written again and again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rewrite {
    pub path: PathBuf,
    pub times: u32,
    pub size: u64,
}

/// One process, and what it did.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub pid: u32,
    pub parent: u32,
    pub created: i64,
    /// The program it belongs to, as people know it.
    pub app: String,
    pub exe: String,
    pub path: String,
    pub services: Vec<String>,
    /// Percent of the whole processor.
    pub cpu: f32,
    pub cpu_peak: f32,
    /// The share of one core its busiest thread used, in percent, and that thread.
    pub thread_top: (f32, u32),
    /// How often its threads ran again, a minute.
    pub wakes: f32,
    pub mem: u64,
    /// What grew all the time, for an hour: bytes, handles and threads. 0 when it did not.
    pub growth: (f64, f64, f64),
    pub handles: u32,
    pub threads: u32,
    /// Bytes a second.
    pub read: f32,
    pub write: f32,
    pub net: Option<f32>,
    /// Reads, writes and other requests to drivers, a second.
    pub ops: f32,
    /// Pages of memory asked for, a second.
    pub faults: f32,
    pub gpu: f32,
    /// Pictures it finished, a second. Only with the deep trace.
    pub pictures: f32,
    pub conns: u32,
    pub seen: Seen,
    /// Windows holds it back to save power.
    pub eco: bool,
    /// Its priority class, and that of its drive work, as Windows calls them.
    pub priority: String,
    pub io_priority: String,
    pub watts: Option<f32>,
    pub beats: Vec<Beat>,
    pub rewrites: Vec<Rewrite>,
    /// It was there for this share of the recording.
    pub present: f32,
    /// It plays or records sound right now.
    pub audio: bool,
}

/// The PC as a whole.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Total {
    pub cpu: f32,
    pub wakes: f32,
    pub dpc: f32,
    pub interrupt: f32,
    /// Pages a second read back from the drive.
    pub pages_in: f32,
    /// Milliseconds between two ticks of the timer now, and at rest.
    pub timer: Option<(f32, f32)>,
    pub watts: Option<f32>,
    pub processes: u32,
    /// Logical processors.
    pub cores: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Recording {
    pub seconds: f32,
    /// Unix seconds.
    pub began: i64,
    pub items: Vec<Item>,
    pub total: Total,
    /// What Triage itself used meanwhile, in percent of the processor. It is in no other number.
    pub own_cpu: f32,
    /// How many looks there were. Fewer than expected means the PC was too busy.
    pub looks: u32,
    /// Programs that were started during the recording: (who, what, times, rhythm).
    pub starts: Vec<(u32, String, u32, Option<Cadence>)>,
}

#[derive(Default)]
struct Line {
    last: (u64, u32),
    cpu: u64,
    wakes: u64,
    when: Vec<u32>,
}

struct Log {
    first: Proc,
    last: Proc,
    from: usize,
    threads: HashMap<(u32, i64), Line>,
    io: Vec<u32>,
    /// Processor time at the start of each second.
    marks: Vec<u64>,
    /// (second, private bytes, handles, threads)
    size: Vec<Size>,
}

#[derive(Default, Clone)]
struct Extra {
    gpu: f32,
    n: u32,
    focus: u32,
    window: u32,
    small: u32,
    conns: u32,
    net: f32,
    app: String,
    path: String,
    eco: bool,
}

pub struct Watcher {
    begin: Instant,
    began: i64,
    times: Vec<f64>,
    logs: HashMap<(u32, i64), Log>,
    extra: HashMap<(u32, i64), Extra>,
    sys: Vec<SysSample>,
    sampler: Sampler,
    second: Instant,
    cores: f64,
    files: HashMap<PathBuf, (u32, SystemTime, Vec<f64>, u64)>,
    looked: bool,
    starts: Vec<(f64, u32, String)>,
    own: Option<u64>,
}

impl Watcher {
    pub fn new() -> Self {
        let mut sampler = Sampler::new(true);
        sampler.sample(false);
        Watcher {
            begin: Instant::now(),
            began: crate::win::now(),
            times: vec![],
            logs: HashMap::new(),
            extra: HashMap::new(),
            sys: vec![],
            sampler,
            second: Instant::now(),
            cores: procs::processors() as f64,
            files: HashMap::new(),
            looked: false,
            starts: vec![],
            own: None,
        }
    }

    pub fn seconds(&self) -> f64 {
        self.begin.elapsed().as_secs_f64()
    }

    /// One look at everything.
    pub fn look(&mut self) {
        let now = self.seconds();
        self.take(procs::list(true), now);
        if self.second.elapsed() >= Duration::from_secs(1) {
            self.second = Instant::now();
            self.each_second(now);
        }
    }

    /// Notes what changed since the last look.
    fn take(&mut self, list: Vec<Proc>, now: f64) {
        let n = self.times.len();
        self.times.push(now);
        let me = std::process::id();
        for p in list {
            let key = (p.pid, p.created);
            if p.pid == me {
                self.own.get_or_insert(p.cpu_time);
            }
            let fresh = !self.logs.contains_key(&key);
            if fresh && n > 0 {
                self.starts.push((now, p.parent, p.name.clone()));
            }
            let g = self.logs.entry(key).or_insert_with(|| Log {
                // What started during the recording did all its work in it.
                first: if n == 0 { p.clone() } else { Proc { name: p.name.clone(), ..Default::default() } },
                last: p.clone(),
                from: n,
                threads: HashMap::new(),
                io: vec![],
                marks: vec![],
                size: vec![],
            });
            if !fresh && p.ops() != g.last.ops() {
                g.io.push(n as u32);
            }
            for t in &p.threads {
                match g.threads.get_mut(&(t.id, t.created)) {
                    Some(l) => {
                        let more = t.switches.wrapping_sub(l.last.1);
                        if more > 0 {
                            l.when.push(n as u32);
                            l.wakes += more as u64;
                            l.cpu += t.time.saturating_sub(l.last.0);
                            l.last = (t.time, t.switches);
                        }
                    }
                    None => {
                        g.threads.insert((t.id, t.created), Line { last: (t.time, t.switches), ..Default::default() });
                    }
                }
            }
            if now >= g.marks.len() as f64 {
                g.marks.resize(now as usize + 1, p.cpu_time);
            }
            if g.size.last().is_none_or(|s| now - s.0 >= 2.0) {
                g.size.push((now, p.private, p.handles, p.threads.len() as u32));
            }
            g.last = p;
        }
    }

    fn each_second(&mut self, now: f64) {
        let s = self.sampler.sample(false);
        let small = procs::minimised();
        for r in s.procs {
            let e = self.extra.entry((r.pid, r.created)).or_default();
            e.n += 1;
            e.gpu += r.gpu;
            e.net += r.net_bps;
            e.focus += (r.pid == s.focus) as u32;
            e.window += r.title.is_some() as u32;
            e.small += small.contains(&r.pid) as u32;
            e.conns = e.conns.max(r.conns);
            e.eco = r.eco;
            if e.app.is_empty() {
                (e.app, e.path) = (r.app, r.path);
            }
        }
        self.sys.push(s.sys);
        // Which files change is only known after a while. From then on they are looked at each second.
        if !self.looked && now >= 12.0 {
            self.looked = true;
            self.find_files(now);
        }
        for (p, f) in &mut self.files {
            if let Ok(m) = std::fs::metadata(p)
                && let Ok(t) = m.modified()
                && t != f.1
            {
                (f.1, f.3) = (t, m.len());
                f.2.push(now);
            }
        }
    }

    /// Files in the folders of the programs that write, changed since the recording began.
    fn find_files(&mut self, now: f64) {
        let since = SystemTime::now() - Duration::from_secs_f64(now);
        let mut writers: Vec<(&(u32, i64), u64)> =
            self.logs.iter().map(|(k, g)| (k, g.last.write_bytes - g.first.write_bytes.min(g.last.write_bytes))).collect();
        writers.retain(|w| w.1 > 0);
        writers.sort_by_key(|w| std::cmp::Reverse(w.1));
        for (key, _) in writers.into_iter().take(25) {
            let Some(e) = self.extra.get(key).filter(|e| !e.path.is_empty()) else { continue };
            for d in folders(Path::new(&e.path), &e.app) {
                for (p, m) in walk(&d, 3, 3000) {
                    if let Ok(t) = m.modified()
                        && t >= since
                        && self.files.len() < 200
                    {
                        self.files.entry(p).or_insert((key.0, t, vec![], m.len()));
                    }
                }
            }
        }
    }

    pub fn finish(self) -> Recording {
        let seconds = self.times.last().copied().unwrap_or(0.0).max(0.1);
        let end = self.times.len();
        let laptop = crate::win::power::status().BatteryFlag & 128 == 0;
        let draw: Option<Draw> = energy::draw(self.sys.iter(), laptop);
        let mean = |f: fn(&SysSample) -> f32| self.sys.iter().map(f).sum::<f32>() / self.sys.len().max(1) as f32;
        let services = crate::win::services::running();
        let audio = crate::win::audio::active();
        let me = std::process::id();
        let cores = self.cores;
        let pct = |t: u64, over: f64| (t as f64 / 1e5 / over.max(0.1) / cores) as f32;
        let mut own_cpu = 0.0;
        let exe = std::env::current_exe().unwrap_or_default();
        let mut items: Vec<Item> = Vec::new();
        for (key, g) in &self.logs {
            let e = self.extra.get(key).cloned().unwrap_or_default();
            let since = |f: fn(&Proc) -> u64| f(&g.last).saturating_sub(f(&g.first));
            let used = since(|p| p.cpu_time);
            if key.0 == me {
                own_cpu += pct(g.last.cpu_time.saturating_sub(self.own.unwrap_or(0)), seconds);
                continue;
            }
            // Triage's own helper, which records the deep trace.
            if !e.path.is_empty() && Path::new(&e.path) == exe {
                own_cpu += pct(used, seconds);
                continue;
            }
            let n = e.n.max(1);
            let peak = g.marks.windows(2).map(|w| pct(w[1].saturating_sub(w[0]), 1.0)).fold(0.0, f32::max);
            let top = g.threads.iter().max_by_key(|t| t.1.cpu);
            let rate = |b: u64| (b as f64 / seconds) as f32;
            items.push(Item {
                pid: key.0,
                parent: g.last.parent,
                created: key.1,
                app: if e.app.is_empty() { g.last.name.trim_end_matches(".exe").into() } else { e.app },
                exe: g.last.name.clone(),
                path: e.path,
                services: services.iter().filter(|s| s.0 == key.0).map(|s| s.1.clone()).collect(),
                cpu: pct(used, seconds),
                cpu_peak: peak.min(100.0),
                thread_top: top.map_or((0.0, 0), |(id, l)| ((l.cpu as f64 / 1e5 / seconds) as f32, id.0)),
                wakes: (g.threads.values().map(|l| l.wakes).sum::<u64>() as f64 * 60.0 / seconds) as f32,
                mem: g.last.mem,
                growth: growth(&g.size),
                handles: g.last.handles,
                threads: g.last.threads.len() as u32,
                read: rate(since(|p| p.read_bytes)),
                write: rate(since(|p| p.write_bytes)),
                net: (e.conns > 0).then_some(e.net / n as f32),
                ops: rate(since(|p| p.ops())),
                faults: rate(since(|p| p.faults as u64)),
                gpu: e.gpu / n as f32,
                pictures: 0.0,
                conns: e.conns,
                seen: match (e.focus, e.window, e.small) {
                    (1.., ..) => Seen::Foreground,
                    (_, w, s) if w > 0 && s >= w => Seen::Minimised,
                    (_, 1.., _) => Seen::Background,
                    // A minimised window may have no title of its own.
                    (_, _, 1..) => Seen::Minimised,
                    _ => Seen::Hidden,
                },
                eco: e.eco,
                watts: None,
                beats: vec![],
                rewrites: vec![],
                priority: String::new(),
                io_priority: String::new(),
                present: (end - g.from) as f32 / end.max(1) as f32,
                audio: audio.contains(&key.0),
            });
        }
        let all = (items.iter().map(|i| i.cpu).sum::<f32>() + own_cpu, items.iter().map(|i| i.gpu).sum::<f32>());
        for i in &mut items {
            i.watts = draw.as_ref().map(|d| d.of((i.cpu, i.gpu), all));
        }
        items.sort_by(|a, b| b.cost().total_cmp(&a.cost()));
        // What does next to nothing needs no closer look.
        for i in items.iter_mut().take(150).filter(|i| i.wakes >= 6.0 || i.cpu >= 0.02) {
            i.beats = self.beats(&self.logs[&(i.pid, i.created)], seconds);
            (i.priority, i.io_priority) = procs::priorities(i.pid);
        }
        for (path, f) in self.files {
            // The first change was seen when the file was found.
            if f.2.len() >= 3
                && let Some(i) = items.iter_mut().find(|i| i.pid == f.0)
            {
                if let Some(c) = cadence::find(&f.2, 1.0).filter(|_| f.2.len() >= 5) {
                    i.beats.push(Beat { cadence: c, what: What::Rewrite, thread: None, cpu: 0.0 });
                }
                i.rewrites.push(Rewrite { path, times: f.2.len() as u32, size: f.3 });
            }
        }
        let mut by: HashMap<(u32, String), Vec<f64>> = HashMap::new();
        for (t, parent, name) in self.starts {
            by.entry((parent, name)).or_default().push(t);
        }
        let mut starts: Vec<_> =
            by.into_iter().map(|((p, n), t)| (p, n, t.len() as u32, cadence::find(&t, STEP), spread(&t, seconds))).collect();
        starts.retain(|s| s.0 != me && s.2 >= 3 && (s.3.is_some() || s.4));
        let mut starts: Vec<_> = starts.into_iter().map(|s| (s.0, s.1, s.2, s.3)).collect();
        starts.sort_by_key(|s| std::cmp::Reverse(s.2));
        let total = Total {
            cpu: (mean(|s| s.cpu) - own_cpu).max(0.0),
            wakes: items.iter().map(|i| i.wakes).sum(),
            dpc: mean(|s| s.dpc),
            interrupt: mean(|s| s.interrupt),
            pages_in: mean(|s| s.pages_in),
            timer: procs::timer(),
            watts: draw.map(|d| d.watts),
            cores: self.cores as u32,
            processes: items.iter().filter(|i| i.present > 0.0).count() as u32,
        };
        Recording { seconds: seconds as f32, began: self.began, items, total, own_cpu, looks: end as u32, starts }
    }

    /// The rhythms of a process, the one that uses most first.
    fn beats(&self, g: &Log, seconds: f64) -> Vec<Beat> {
        let at = |v: &[u32]| -> Vec<f64> { v.iter().map(|i| self.times[*i as usize]).collect() };
        let mut out: Vec<Beat> = Vec::new();
        // A busy PC makes the looks slower than planned.
        let step = (seconds / self.times.len().max(1) as f64).max(STEP);
        // Active at more than half of all looks, a rhythm may be faster than Triage can look.
        let blurred = |n: usize, c: Option<Cadence>| n as f64 > self.times.len() as f64 * 0.55 && c.is_none_or(|c| c.period < step * 4.5);
        let mut list: Vec<(&(u32, i64), &Line)> = g.threads.iter().filter(|t| t.1.when.len() >= 5).collect();
        list.sort_by_key(|t| std::cmp::Reverse((t.1.cpu, t.1.wakes)));
        for (id, l) in list.into_iter().take(10) {
            let cpu = (l.cpu as f64 / 1e5 / seconds / self.cores) as f32;
            let mut c = cadence::find(&cadence::onsets(&at(&l.when), step * 1.5), step);
            // Only how often is known then, not when.
            if blurred(l.when.len(), c) {
                let each = seconds / l.wakes as f64;
                c = (each < step * 2.0).then_some(Cadence { period: each, spread: each, beats: l.wakes as u32, sure: 0.3 });
            }
            let Some(c) = c else { continue };
            let with_files = l.when.iter().filter(|w| g.io.binary_search(w).is_ok()).count() * 10 >= l.when.len() * 8;
            // Programs that read and write all the time do so at every beat of anything.
            let always = g.io.len() * 2 > self.times.len();
            let what = if with_files && !always { What::WakeAndFiles } else { What::Wake };
            match out.iter_mut().find(|b| (b.cadence.period - c.period).abs() < c.period * 0.01) {
                Some(b) => b.cpu += cpu,
                None => out.push(Beat { cadence: c, what, thread: Some(id.0), cpu }),
            }
        }
        if let Some(c) = cadence::find(&cadence::onsets(&at(&g.io), step * 1.5), step)
            && !blurred(g.io.len(), Some(c))
            && !out.iter().any(|b| (b.cadence.period - c.period).abs() < c.period * 0.01)
        {
            out.push(Beat { cadence: c, what: What::Files, thread: None, cpu: 0.0 });
        }
        out
    }
}

impl Recording {
    /// Adds what only the deep trace can count.
    pub fn deepen(&mut self, t: &Traced) {
        for p in &t.list {
            let Some(i) = self.items.iter_mut().find(|i| i.pid == p.pid) else { continue };
            i.net = Some((p.net.0 + p.net.1) as f32 / t.seconds.max(1.0)).filter(|n| *n > 0.0).or(i.net);
            i.pictures = p.pictures as f32 / t.seconds.max(1.0);
            let times: Vec<f64> = p.net_times.iter().map(|x| *x as f64).collect();
            if let Some(c) = cadence::find(&cadence::onsets(&times, 0.2), 0.05) {
                i.beats.push(Beat { cadence: c, what: What::Network, thread: None, cpu: 0.0 });
            }
        }
    }
}

impl Item {
    /// One number to compare what programs cost. Percent of the processor counts most.
    /// A wakeup counts as 50 millionths of a second of one core out of ten, besides the work it does.
    // shortcut: fixed weights; measure the watts of each kind of work if the order ever looks wrong.
    pub fn cost(&self) -> f32 {
        let mb = 1_048_576.0;
        self.cpu
            + self.wakes / 120_000.0
            + (self.read + self.write) / mb / 4.0
            + self.gpu / 5.0
            + (self.growth.0 / mb as f64 / 500.0).min(3.0) as f32
    }
    pub fn background(&self) -> bool {
        self.seen != Seen::Foreground
    }
}

type Size = (f64, u64, u32, u32);

/// What grew from one quarter of the recording to the next, for an hour. Programs that just started
/// grow anyway, so the first tenth does not count.
fn growth(v: &[Size]) -> (f64, f64, f64) {
    let v = &v[v.len() / 10..];
    let one = |f: &dyn Fn(&Size) -> f64, least: f64| {
        if v.len() < 12 {
            return 0.0;
        }
        // The lowest value of each quarter: memory that is given back does not count as growth.
        let low: Vec<f64> = v.chunks(v.len().div_ceil(4)).map(|c| c.iter().map(f).fold(f64::MAX, f64::min)).collect();
        let more = low[low.len() - 1] - low[0];
        let steady = low.windows(2).all(|w| w[1] - w[0] > more * 0.1);
        let time = (v[v.len() - 1].0 - v[0].0) * (low.len() - 1) as f64 / low.len() as f64;
        if steady && more >= least { more / time * 3600.0 } else { 0.0 }
    };
    (one(&|s| s.1 as f64, 2_000_000.0), one(&|s| s.2 as f64, 12.0), one(&|s| s.3 as f64, 4.0))
}

/// Whether something happened in several parts of the recording. One start of a browser starts many
/// helpers at once, and that is not "again and again".
fn spread(t: &[f64], seconds: f64) -> bool {
    let mut parts: Vec<u32> = t.iter().map(|t| (t / seconds.max(0.1) * 10.0) as u32).collect();
    parts.dedup();
    parts.len() >= 3
}

/// Folders a program is likely to keep its files in, by its own name and the names of its folders.
pub fn folders(exe: &Path, app: &str) -> Vec<PathBuf> {
    let clean = |s: &str| s.to_lowercase().replace([' ', '-', '_', '.'], "");
    let windows = crate::core::paths::env_dir("SystemRoot");
    if crate::core::delete::inside(exe, &windows) || exe.as_os_str().is_empty() {
        return vec![];
    }
    // These hold the files of many programs.
    const GENERAL: [&str; 25] = [
        "bin",
        "app",
        "x64",
        "arm64",
        "release",
        "debug",
        "target",
        "program",
        "programs",
        "current",
        "application",
        "win32",
        "dist",
        "users",
        "appdata",
        "local",
        "roaming",
        "documents",
        "desktop",
        "downloads",
        "tools",
        "microsoft",
        "windowsapps",
        "packages",
        "code",
    ];
    let mut names: Vec<String> = exe.file_stem().map(|s| clean(&s.to_string_lossy())).into_iter().chain([clean(app)]).collect();
    let home = crate::core::paths::env_dir("USERPROFILE");
    let user = home.file_name().map(|n| clean(&n.to_string_lossy())).unwrap_or_default();
    let own = |n: &String| n.len() > 2 && !GENERAL.contains(&n.as_str()) && !n.starts_with("programfiles") && *n != user;
    let mut around = exe.ancestors().skip(1).take(3).filter_map(|p| p.file_name()).map(|n| clean(&n.to_string_lossy())).filter(own);
    names.extend(around.next());
    names.retain(own);
    // Further out is often the maker, with a folder for each of its programs.
    let makers: Vec<String> = around.collect();
    let mut out: Vec<PathBuf> = exe.parent().map(Path::to_path_buf).into_iter().collect();
    let places = [crate::core::paths::env_dir("APPDATA"), crate::core::paths::env_dir("LOCALAPPDATA"), home.join(".config"), home];
    let below = |d: &Path, names: &[String]| -> Vec<PathBuf> {
        let hits = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| {
            let n = clean(&e.file_name().to_string_lossy());
            e.file_type().is_ok_and(|t| t.is_dir()) && names.contains(&n)
        });
        hits.map(|e| e.path()).filter(|p| !private(p)).collect()
    };
    for d in places {
        out.extend(below(&d, &names));
        out.extend(below(&d, &makers).iter().flat_map(|m| below(m, &names)));
    }
    out.dedup();
    out
}

/// Files below a folder, without private ones and links.
pub fn walk(dir: &Path, deep: u8, most: usize) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut out = Vec::new();
    let mut left = vec![(dir.to_path_buf(), deep)];
    let mut seen = 0;
    while let Some((d, deep)) = left.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > most {
                return out;
            }
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if private(&p) || m.is_symlink() {
                continue;
            }
            if m.is_dir() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if deep > 1 && !["node_modules", ".git", "cache", "gpucache", "code cache"].contains(&name.as_str()) {
                    left.push((p, deep - 1));
                }
            } else {
                out.push((p, m));
            }
        }
    }
    out
}

/// Settings files and scripts below a folder.
pub fn readable(dir: &Path) -> Vec<PathBuf> {
    walk(dir, 3, 4000).into_iter().map(|x| x.0).filter(|p| is_config(p) || is_script(p)).take(300).collect()
}

/// Records until the time is over or the user stops it. `emit` gets the share that is done and what
/// Triage saw last.
pub fn run(seconds: u32, ctl: &Control, emit: &mut dyn FnMut(f32, usize)) -> Recording {
    let mut w = Watcher::new();
    let mut next = 0.0;
    let mut told = 0.0;
    while w.seconds() < seconds as f64 && !ctl.cancelled() {
        w.look();
        next = f64::max(next + STEP, w.seconds());
        if w.seconds() >= told {
            told += 1.0;
            emit((w.seconds() / seconds as f64) as f32, w.logs.len());
        }
        std::thread::sleep(Duration::from_secs_f64((next - w.seconds()).clamp(0.005, STEP)));
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::procs::Thread;

    /// A made-up PC, watched for `seconds`: (wakes this step, cpu, writes, private bytes) of one process.
    fn play(seconds: f64, f: impl Fn(usize) -> (bool, u64, bool, u64)) -> Item {
        let mut w = Watcher::new();
        let mut p = Proc { pid: 900_000, created: 1, name: "toy.exe".into(), handles: 50, ..Default::default() };
        let mut t = Thread { id: 1, ..Default::default() };
        for i in 0..(seconds / STEP) as usize {
            let (wake, cpu, write, private) = f(i);
            t.switches += wake as u32;
            t.time += cpu;
            p.cpu_time += cpu;
            p.write_ops += write as u64;
            p.private = private;
            p.threads = vec![t];
            w.take(vec![p.clone()], i as f64 * STEP);
        }
        w.finish().items.remove(0)
    }

    #[test]
    fn a_timer_is_found_with_its_period_and_files() {
        let i = play(120.0, |i| (i % 20 == 3, if i % 20 == 3 { 50_000 } else { 0 }, i % 20 == 3, 9));
        assert_eq!((i.beats.len(), i.beats[0].what), (1, What::WakeAndFiles));
        assert!((i.beats[0].cadence.period - 2.0).abs() < 0.02 && (i.wakes - 30.0).abs() < 1.0, "{i:?}");
        assert_eq!(i.growth, (0.0, 0.0, 0.0));
    }

    #[test]
    fn a_reused_thread_number_is_a_new_thread() {
        let mut w = Watcher::new();
        for i in 0..100u32 {
            // Every second a new thread with the same number, which begins to count from 1 again.
            let t = Thread { id: 1, created: i as i64 / 10, time: 0, switches: i % 10 + 1 };
            let p = Proc { pid: 900_000, created: 1, name: "toy.exe".into(), threads: vec![t], ..Default::default() };
            w.take(vec![p], i as f64 * STEP);
        }
        let i = w.finish().items.remove(0);
        assert!(i.wakes < 700.0, "{}", i.wakes);
    }

    #[test]
    fn fast_rhythms_are_not_told_too_slow() {
        // 150 ms, seen by looks every 100 ms.
        let beat = |i: usize| (i * 2 / 3) != ((i + 1) * 2 / 3);
        let i = play(60.0, |i| (beat(i), 1000, false, 9));
        assert!((i.beats[0].cadence.period - 0.15).abs() < 0.01, "{:?}", i.beats);
        assert!(spread(&[1.0, 20.0, 50.0], 60.0) && !spread(&[1.0, 1.1, 1.2, 1.3], 60.0));
    }

    #[test]
    fn growth_must_be_steady() {
        let leak = play(120.0, |i| (true, 1, false, 10_000_000 + i as u64 * 10_000));
        assert!((leak.growth.0 / 3.6e8 - 1.0).abs() < 0.1, "{:?}", leak.growth);
        let wave = play(120.0, |i| (true, 1, false, 10_000_000 + (i as u64 % 300) * 50_000));
        assert_eq!(wave.growth.0, 0.0);
        let once = play(120.0, |i| (true, 1, false, if i > 300 { 90_000_000 } else { 10_000_000 }));
        assert_eq!(once.growth.0, 0.0, "one step is no leak");
    }

    #[test]
    fn finds_folders_by_name() {
        let exe = Path::new(r"C:\No\Such\bin\toy.exe");
        assert_eq!(folders(exe, "Toy")[0], Path::new(r"C:\No\Such\bin"));
        assert!(folders(&crate::core::paths::env_dir("SystemRoot").join(r"System32\svchost.exe"), "Windows").is_empty());
    }

    /// The real thing, for a moment, with a program that wakes at a known rhythm: this test itself is
    /// left out of the list, so ping does it, once a second and to this PC only. A shell is no good
    /// clock: on a slow PC it wakes many times for one round of its loop.
    #[test]
    fn sees_a_real_timer() {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new(crate::win::shell::system_exe("ping.exe"))
            .args(["-t", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let r = run(14, Control::new(), &mut |_, _| ());
        let _ = c.kill();
        let _ = c.wait();
        let i = r.items.iter().find(|i| i.pid == c.id()).expect("ping is in the list");
        let b = i.beats.iter().find(|b| (0.97..1.10).contains(&b.cadence.period));
        // A busy test machine may blur it, but the numbers around it must be right.
        assert!(b.is_some() || r.looks < 110, "{:?}, {} looks", i.beats, r.looks);
        assert!(r.own_cpu <= 100.0 && r.total.wakes > 10.0 && i.wakes > 20.0, "{} {}", r.own_cpu, i.wakes);
    }
}
