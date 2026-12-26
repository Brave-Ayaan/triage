//! Triage Mark: a deeper benchmark than `core::bench`. Every test calculates something whose result is
//! known, and a test with a wrong result gets no number. The score is explained in `docs/MARK.md`.

mod disk;
mod lz;
mod mem;
mod trace;

use super::bench::mean;
use super::fmt::{dec, thousands};
use super::scan::Control;
use super::snapshot::GB;
use super::stress::{Reading, awake, battery, free_memory, hangs, no_sleep};
pub use crate::win::gpu12::Fault;
use crate::win::gpu12::{Card, Work};
use crate::win::{self, cpusets, disks};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// A measured value, or why there is none.
type Outcome = Result<f64, Fault>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Test {
    TraceOne,
    TraceAll,
    Pack,
    Unpack,
    TraceFast,
    TraceSlow,
    MemRead,
    MemWrite,
    MemCopy,
    MemLatency,
    SeqRead1,
    SeqRead32,
    SeqWrite1,
    SeqWrite32,
    RandRead1,
    RandRead32,
    RandWrite1,
    RandWrite32,
    GpuCompute,
    GpuMemory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Processor,
    Memory,
    Drive,
    Graphics,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Processor, Group::Memory, Group::Drive, Group::Graphics];
    pub fn title(self) -> &'static str {
        match self {
            Group::Processor => "Processor",
            Group::Memory => "Memory",
            Group::Drive => "Drive",
            Group::Graphics => "Graphics",
        }
    }
}

use Test::*;

impl Test {
    pub const ALL: [Test; 20] = [
        TraceOne,
        TraceAll,
        Pack,
        Unpack,
        TraceFast,
        TraceSlow,
        MemRead,
        MemWrite,
        MemCopy,
        MemLatency,
        SeqRead1,
        SeqRead32,
        SeqWrite1,
        SeqWrite32,
        RandRead1,
        RandRead32,
        RandWrite1,
        RandWrite32,
        GpuCompute,
        GpuMemory,
    ];
    /// At most 22 letters, so it fits the small screen.
    pub fn title(self) -> &'static str {
        match self {
            TraceOne => "Path tracer, 1 thread",
            TraceAll => "Path tracer, all cores",
            Pack => "Compress",
            Unpack => "Decompress",
            TraceFast => "Only the fast cores",
            TraceSlow => "Only the slow cores",
            MemRead => "Memory read",
            MemWrite => "Memory write",
            MemCopy => "Memory copy",
            MemLatency => "Memory latency",
            SeqRead1 => "Read in order, 1",
            SeqRead32 => "Read in order, 32",
            SeqWrite1 => "Write in order, 1",
            SeqWrite32 => "Write in order, 32",
            RandRead1 => "Random read, 1",
            RandRead32 => "Random read, 32",
            RandWrite1 => "Random write, 1",
            RandWrite32 => "Random write, 32",
            GpuCompute => "Graphics calculation",
            GpuMemory => "Graphics memory",
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            TraceOne | TraceAll | TraceFast | TraceSlow => "Mrays/s",
            MemRead | MemWrite | MemCopy | GpuMemory => "GB/s",
            MemLatency => "ns",
            GpuCompute => "GFLOPS",
            _ => "MB/s",
        }
    }
    pub fn group(self) -> Group {
        match self {
            TraceOne | TraceAll | Pack | Unpack | TraceFast | TraceSlow => Group::Processor,
            MemRead | MemWrite | MemCopy | MemLatency => Group::Memory,
            GpuCompute | GpuMemory => Group::Graphics,
            _ => Group::Drive,
        }
    }
    /// The value that gives 1000 points: what a mid-range PC of 2024 reaches, worked out from published
    /// results as `docs/MARK.md` explains. A test keeps the two in step.
    pub fn reference(self) -> f64 {
        match self {
            TraceOne => 35.0,
            TraceAll | TraceFast | TraceSlow => 250.0,
            Pack => 250.0,
            Unpack => 520.0,
            MemRead => 65.0,
            MemWrite => 26.0,
            MemCopy => 21.0,
            MemLatency => 100.0,
            SeqRead1 => 4200.0,
            SeqRead32 => 5200.0,
            SeqWrite1 => 4800.0,
            SeqWrite32 => 5000.0,
            RandRead1 => 60.0,
            RandRead32 => 800.0,
            RandWrite1 => 200.0,
            RandWrite32 => 800.0,
            GpuCompute => 15_000.0,
            GpuMemory => 260.0,
        }
    }
    /// Not every processor has two kinds of cores, so these two are shown but not in the score.
    pub fn counts(self) -> bool {
        !matches!(self, TraceFast | TraceSlow)
    }
    /// 1000 is the reference PC, 2000 is twice as good.
    pub fn points(self, v: f64) -> f64 {
        1000.0 * self.ratio(self.reference(), v)
    }
    /// How many times better `after` is. For latency less is better.
    fn ratio(self, before: f64, after: f64) -> f64 {
        if self == MemLatency { before / after } else { after / before }
    }
    /// Smaller changes count as normal variation, with the limits of the quick benchmark or wider ones.
    pub fn noise(self) -> f64 {
        match self.group() {
            Group::Drive => 0.15,
            _ if self == MemLatency => 0.06,
            Group::Memory => 0.05,
            _ => 0.03,
        }
    }
    pub fn text(self, v: f64) -> String {
        if v >= 1000.0 { thousands(v.round() as u64) } else { dec(v, if v < 100.0 { 1 } else { 0 }) }
    }
}

/// Goes up when a test measures something else than before, so old and new runs are not compared.
pub const VERSION: u32 = 2;

/// Degrees Celsius. What the PC does not show stays empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Temps {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub drive: Option<f32>,
}

impl Temps {
    fn of(r: &Reading) -> Self {
        Temps { cpu: r.cpu_c, gpu: r.gpu_c, drive: r.drive_c }
    }
    fn most(self, o: Temps) -> Self {
        let max = |a: Option<f32>, b: Option<f32>| a.into_iter().chain(b).reduce(f32::max);
        Temps { cpu: max(self.cpu, o.cpu), gpu: max(self.gpu, o.gpu), drive: max(self.drive, o.drive) }
    }
}

/// One finished run, with the state of the PC it was made in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub time: i64,
    pub version: u32,
    pub full: bool,
    pub parts: Vec<(Test, f64)>,
    /// (block in KB, nanoseconds for one access)
    pub map: Vec<(u32, f32)>,
    /// Tests without a result, and why.
    pub skipped: Vec<(Test, String)>,
    /// Tests that calculated something wrong. A healthy PC has none.
    pub wrong: Vec<Test>,
    pub on_ac: bool,
    pub plan: String,
    pub mode: String,
    pub start: Temps,
    pub hottest: Temps,
    /// The graphics card that was measured.
    pub card: String,
}

/// The mean of each group first, then the mean of the groups, so eight drive tests weigh no more than
/// two graphics tests. Geometric means, so no single number can dominate.
fn weigh(v: &[(Test, f64)]) -> f64 {
    mean(Group::ALL.into_iter().filter_map(|g| group_mean(v, g)))
}

fn group_mean(v: &[(Test, f64)], g: Group) -> Option<f64> {
    // One thread and all cores count half each, however many tests there are for one thread.
    let half = |all: bool| {
        let own = || v.iter().filter(|x| x.0.counts() && x.0.group() == g && (x.0 == TraceAll) == all);
        own().next().map(|_| mean(own().map(|x| x.1)))
    };
    let halves = [half(false), half(true)];
    halves.iter().any(Option::is_some).then(|| mean(halves.into_iter().flatten()))
}

impl Mark {
    pub fn get(&self, t: Test) -> Option<f64> {
        self.parts.iter().find(|x| x.0 == t).map(|x| x.1)
    }
    fn points(&self) -> Vec<(Test, f64)> {
        self.parts.iter().map(|(t, v)| (*t, t.points(*v))).collect()
    }
    /// The Triage Mark score. `None` when nothing that counts was measured.
    pub fn score(&self) -> Option<f64> {
        self.parts.iter().any(|p| p.0.counts()).then(|| weigh(&self.points()))
    }
    pub fn group(&self, g: Group) -> Option<f64> {
        group_mean(&self.points(), g)
    }
    /// Whether the scores of two runs stand for the same work.
    fn same_tests(&self, o: &Mark) -> bool {
        let has = |a: &Mark, b: &Mark| a.parts.iter().filter(|p| p.0.counts()).all(|p| b.get(p.0).is_some());
        has(self, o) && has(o, self)
    }
    pub fn length(&self) -> &'static str {
        if self.full { "full" } else { "quick" }
    }
    /// Why the two runs should not be compared.
    pub fn differs(&self, o: &Mark) -> Vec<String> {
        let mut v = Vec::new();
        if self.version != o.version {
            v.push("the tests changed with a new version of Triage".to_string());
        }
        if self.full != o.full {
            v.push("one run was quick, the other full".into());
        }
        if self.on_ac != o.on_ac {
            v.push("one run was on battery".into());
        }
        if self.mode != o.mode {
            v.push(format!("power mode {} vs {}", self.mode, o.mode));
        } else if self.plan != o.plan {
            v.push("a different power plan".into());
        }
        if !self.card.is_empty() && !o.card.is_empty() && self.card != o.card {
            v.push("a different graphics card".into());
        }
        if !self.same_tests(o) {
            v.push("not the same tests have a result".into());
        }
        let far = |a: Option<f32>, b: Option<f32>| a.zip(b).is_some_and(|(a, b)| (a - b).abs() > 20.0);
        if far(self.start.cpu, o.start.cpu) || far(self.start.gpu, o.start.gpu) {
            v.push("very different start temperatures".into());
        }
        v
    }
    /// What has no result, one line for each reason: "Not measured: Graphics memory (why)". What the
    /// score misses comes first.
    pub fn missing(&self) -> Vec<String> {
        let (counts, rest): (Vec<_>, Vec<_>) = self.skipped.iter().partition(|s| s.0.counts());
        let mut why: Vec<&str> = Vec::new();
        for s in counts.iter().chain(&rest).filter(|s| !s.1.is_empty()) {
            if !why.contains(&s.1.as_str()) {
                why.push(&s.1);
            }
        }
        let line = |why: &str| {
            let tests: Vec<Test> = self.skipped.iter().filter(|s| s.1 == why).map(|s| s.0).collect();
            let names = if tests.len() > 3 {
                tests[0].group().title().to_lowercase()
            } else {
                tests.iter().map(|t| t.title()).collect::<Vec<_>>().join(", ")
            };
            format!("Not measured: {names} ({why})")
        };
        why.into_iter().map(line).collect()
    }
}

pub struct Comparison {
    /// (test, before, after, change as a fraction, positive is better)
    pub rows: Vec<(Test, f64, f64, f64)>,
    /// The change of the score. Tests within their noise count as unchanged.
    pub overall: f64,
    pub differs: Vec<String>,
}

pub fn compare(before: &Mark, after: &Mark) -> Comparison {
    let both = Test::ALL.into_iter().filter_map(|t| Some((t, before.get(t)?, after.get(t)?)));
    let rows: Vec<_> = both.map(|(t, b, a)| (t, b, a, t.ratio(b, a) - 1.0)).collect();
    let real: Vec<_> = rows.iter().map(|r| (r.0, if r.3.abs() >= r.0.noise() { r.3 + 1.0 } else { 1.0 })).collect();
    Comparison { overall: weigh(&real) - 1.0, differs: before.differs(after), rows }
}

/// How much each test does.
pub struct Size {
    pub full: bool,
    rounds: u32,
    round: Duration,
    /// Bytes that each of the two memory blocks has.
    memory: usize,
    map_mb: u32,
    file: u64,
}

pub const QUICK: Size = Size { full: false, rounds: 3, round: Duration::from_millis(400), memory: 512 << 20, map_mb: 128, file: 256 << 20 };
pub const FULL: Size = Size { full: true, rounds: 5, round: Duration::from_millis(1500), memory: 512 << 20, map_mb: 256, file: 1 << 30 };

impl Size {
    /// The most that is written: the file once, then once for each of the four write tests.
    pub fn writes(&self) -> u64 {
        self.file * 5
    }
    pub fn about(&self) -> &'static str {
        if self.full { "about 3 minutes" } else { "about 30 seconds" }
    }
}

pub const KEY: &str = "You stopped it";

/// Runs one job on `threads` threads until the time is over, and returns how many rounds a second
/// all of them did. `ids` gives each thread a processor of its own.
fn crew(threads: usize, ids: &[u32], time: Duration, ctl: &Control, job: &(dyn Fn() -> Box<dyn FnMut() -> bool> + Sync)) -> Outcome {
    // With a choice between all of them, Windows keeps 16 threads on 4 slow cores and lets the others sleep.
    let one = |k: usize| {
        if !ids.is_empty() && !cpusets::stay_on(&ids[k % ids.len()..][..1]) {
            return Err(Fault::No("Windows did not let it choose the cores".into()));
        }
        let mut job = job();
        let (start, mut n) = (Instant::now(), 0u64);
        while n == 0 || start.elapsed() < time {
            if ctl.cancelled() {
                return Err(Fault::Stopped);
            }
            if !job() {
                return Err(Fault::Wrong);
            }
            n += 1;
        }
        Ok(n as f64 / start.elapsed().as_secs_f64())
    };
    std::thread::scope(|s| {
        let jobs: Vec<_> = (0..threads).map(|k| s.spawn(move || one(k))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(Err(Fault::Stopped))).sum()
    })
}

/// The best of some rounds: the one other programs disturbed least.
fn best(rounds: u32, mut one: impl FnMut() -> Outcome) -> Outcome {
    (0..rounds).try_fold(0f64, |b, _| Ok(b.max(one()?)))
}

/// Millions of rays a second.
fn trace(threads: usize, ids: &[u32], s: &Size, ctl: &Control) -> Outcome {
    let job = || -> Box<dyn FnMut() -> bool> { Box::new(|| trace::picture() == trace::PICTURE) };
    Ok(best(s.rounds, || crew(threads, ids, s.round, ctl, &job))? * trace::PICTURE.1 as f64 / 1e6)
}

/// MB of the original data a second, on one thread.
fn packing(back: bool, s: &Size, ctl: &Control) -> Outcome {
    let job = || -> Box<dyn FnMut() -> bool> {
        let (data, mut out) = (lz::data(), Vec::new());
        if !back {
            return Box::new(move || {
                lz::pack(&data, &mut out);
                lz::sum(&out) == lz::PACKED
            });
        }
        let mut packed = Vec::new();
        lz::pack(&data, &mut packed);
        Box::new(move || lz::unpack(&packed, &mut out, lz::SIZE).is_some() && lz::sum(&out) == lz::PLAIN)
    };
    Ok(best(s.rounds, || crew(1, &[], s.round, ctl, &job))? * lz::SIZE as f64 / 1e6)
}

/// Watches heat, battery and sleep while the tests run, and stops them.
struct Guard {
    /// The drive the test file is on.
    drive: Option<String>,
    hottest: Mutex<Temps>,
    why: Mutex<Option<String>>,
    end: AtomicBool,
}

impl Guard {
    fn watch(&self, mut sampler: super::sampler::Sampler, on_ac: bool, ctl: &Control) {
        no_sleep(true);
        let mut looked = Instant::now();
        while !self.end.load(Relaxed) && !ctl.cancelled() {
            let (nap, up) = (Instant::now(), awake());
            std::thread::sleep(Duration::from_millis(100));
            let slept = nap.elapsed().saturating_sub(awake().saturating_sub(up));
            let mut why = hangs(Duration::ZERO, slept, Duration::ZERO).map(String::from).or_else(battery);
            if why.is_none() && (win::power::status().ACLineStatus != 0) != on_ac {
                why = Some("The power source changed".into());
            }
            if why.is_none() && looked.elapsed() >= Duration::from_secs(1) {
                looked = Instant::now();
                let r = Reading::of(&sampler.sample(false).sys, self.drive.as_deref().and_then(disks::temp));
                let mut h = self.hottest.lock().unwrap_or_else(|e| e.into_inner());
                *h = h.most(Temps::of(&r));
                why = r.danger();
            }
            if let Some(w) = why {
                *self.why.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
                ctl.cancel.store(true, Relaxed);
            }
        }
        no_sleep(false);
    }
}

/// Runs every test. The drive test makes its file in `folder`. `each` gets the name of the test that
/// starts and the progress from 0 to 1. The error says why it ended early.
pub fn run(folder: &Path, size: &Size, ctl: &Control, each: &mut dyn FnMut(&str, f32)) -> Result<Mark, String> {
    if let Some(why) = battery() {
        return Err(why);
    }
    let mut sampler = super::sampler::Sampler::new(true);
    let drive = disks::drive_of(folder);
    let first = Reading::of(&sampler.sample(false).sys, drive.as_deref().and_then(disks::temp));
    if let Some(why) = first.danger() {
        return Err(why);
    }
    let power = win::power::read();
    let mode = if power.on_ac { &power.mode_ac } else { &power.mode_dc };
    let mut m = Mark {
        time: win::now(),
        version: VERSION,
        full: size.full,
        on_ac: power.on_ac,
        mode: if mode.is_empty() { power.plan_name.clone() } else { win::power::mode_name(mode).into() },
        plan: power.plan.clone(),
        start: Temps::of(&first),
        ..Default::default()
    };
    let g = Guard { drive, hottest: Mutex::new(m.start), why: Mutex::default(), end: AtomicBool::new(false) };
    std::thread::scope(|s| {
        s.spawn(|| g.watch(sampler, power.on_ac, ctl));
        tests(&mut m, folder, size, ctl, each);
        g.end.store(true, Relaxed);
    });
    m.hottest = *g.hottest.lock().unwrap_or_else(|e| e.into_inner());
    if ctl.cancelled() {
        return Err(g.why.into_inner().unwrap_or_else(|e| e.into_inner()).unwrap_or(KEY.into()));
    }
    Ok(m)
}

fn tests(m: &mut Mark, folder: &Path, size: &Size, ctl: &Control, each: &mut dyn FnMut(&str, f32)) {
    // Also above 64, where the standard library counts one group of processors only.
    let threads = win::procs::processors() as usize;
    let kinds = cpusets::kinds();
    let nothing = || Err(Fault::Stopped);
    let (mut blocks, mut drive, mut card) = (nothing().map(|_: ()| None), nothing().map(|_: ()| None), nothing().map(|_: ()| None));
    for (i, t) in Test::ALL.into_iter().enumerate() {
        let part = |x: f32| (i as f32 + x) / Test::ALL.len() as f32;
        each(t.title(), part(0.0));
        // Each group gets ready with its first test, and gives everything back after its last one.
        match t {
            MemRead if free_memory() < 2 * GB => blocks = Err(Fault::No("less than 2 GB of memory is free".into())),
            MemRead => blocks = mem::Blocks::new(threads.min(16), size.memory).map(Some),
            MemLatency if blocks.is_ok() => blocks = Ok(None),
            SeqRead1 => drive = disk::Drive::new(folder, size.file, ctl).map(Some),
            GpuCompute => {
                // The file is compared as a whole once, because the timed reads only look at the numbers.
                if let Ok(Some(Err(f))) = drive.as_ref().map(|d| d.as_ref().map(|d: &disk::Drive| d.check(ctl))) {
                    drop_group(m, Group::Drive, f);
                }
                drive = Ok(None);
                card = Card::open().map(Some);
                if let Ok(Some(c)) = &card {
                    m.card = c.name.clone();
                }
            }
            _ => {}
        }
        let mut memory = |way| match &mut blocks {
            Ok(Some(b)) => best(size.rounds, || b.run(way, size.round, ctl)),
            Ok(None) => Err(Fault::Stopped),
            Err(e) => Err(e.clone()),
        };
        let file = |random, write, depth| match &drive {
            Ok(Some(d)) => d.run(disk::Way { random, write, depth }, size.rounds, size.round * 2, ctl),
            Ok(None) => Err(Fault::Stopped),
            Err(e) => Err(e.clone()),
        };
        let graphics = |w| match &card {
            Ok(Some(c)) => c.measure(w, size.rounds, size.round, &|| ctl.cancelled()),
            Ok(None) => Err(Fault::Stopped),
            Err(e) => Err(e.clone()),
        };
        let some = |k: usize| match &kinds {
            Some(ids) => trace(ids[k].len(), &ids[k], size, ctl),
            None => Err(Fault::No("this processor has one kind of core".into())),
        };
        let r = match t {
            TraceOne => trace(1, &[], size, ctl),
            TraceAll => trace(threads, &[], size, ctl),
            Pack => packing(false, size, ctl),
            Unpack => packing(true, size, ctl),
            TraceFast => some(0),
            TraceSlow => some(1),
            MemRead => memory(mem::Way::Read),
            MemWrite => memory(mem::Way::Write),
            MemCopy => memory(mem::Way::Copy),
            MemLatency => match &blocks {
                Err(e) => Err(e.clone()),
                Ok(_) => map(&mut m.map, size, ctl, &mut |x| each(t.title(), part(x))),
            },
            SeqRead1 => file(false, false, 1),
            SeqRead32 => file(false, false, 32),
            SeqWrite1 => file(false, true, 1),
            SeqWrite32 => file(false, true, 32),
            RandRead1 => file(true, false, 1),
            RandRead32 => file(true, false, 32),
            RandWrite1 => file(true, true, 1),
            RandWrite32 => file(true, true, 32),
            GpuCompute => graphics(Work::Compute),
            GpuMemory => graphics(Work::Memory),
        };
        if ctl.cancelled() {
            return;
        }
        match r {
            Ok(v) if v.is_finite() && v > 0.0 => m.parts.push((t, v)),
            Ok(_) | Err(Fault::Stopped) => m.skipped.push((t, "it gave no result".into())),
            Err(Fault::No(why)) => m.skipped.push((t, why)),
            Err(Fault::Wrong) => m.wrong.push(t),
        }
    }
}

/// Takes the results of a group back.
fn drop_group(m: &mut Mark, g: Group, f: Fault) {
    let own: Vec<Test> = m.parts.extract_if(.., |p| p.0.group() == g).map(|p| p.0).collect();
    match f {
        Fault::Wrong => m.wrong.extend(own),
        Fault::No(why) => m.skipped.extend(own.into_iter().map(|t| (t, why.clone()))),
        Fault::Stopped => {}
    }
}

/// Measures every block size. The result is the time for the largest one, which no cache holds.
fn map(out: &mut Vec<(u32, f32)>, size: &Size, ctl: &Control, each: &mut dyn FnMut(f32)) -> Outcome {
    let sizes = mem::sizes(size.map_mb);
    let mut v = mem::room(size.map_mb as usize * (1 << 20) / 4)?;
    let mut last = 0.0;
    for (i, kb) in sizes.iter().enumerate() {
        each(i as f32 / sizes.len() as f32);
        last = mem::latency(&mut v, *kb, size.rounds, size.round / 12, ctl)?;
        out.push((*kb, last as f32));
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn mark(k: f64) -> Mark {
        let parts = Test::ALL.map(|t| (t, if t == MemLatency { t.reference() / k } else { t.reference() * k })).to_vec();
        Mark { parts, version: VERSION, on_ac: true, mode: "Balanced".into(), card: "a".into(), ..Default::default() }
    }

    #[test]
    fn the_reference_pc_has_1000_points() {
        assert!((mark(1.0).score().unwrap() - 1000.0).abs() < 1e-6);
        assert!((mark(2.0).score().unwrap() - 2000.0).abs() < 1e-6, "twice as good, latency too");
        assert_eq!(Mark::default().score(), None, "nothing measured is not a score");
        let only = |p: Vec<(Test, f64)>| Mark { parts: p, ..mark(1.0) };
        assert_eq!(only(vec![(TraceFast, 99.0)]).score(), None);
    }

    #[test]
    fn every_group_weighs_the_same() {
        let twice = |g: Group| {
            let mut m = mark(1.0);
            m.parts.iter_mut().filter(|p| p.0.group() == g).for_each(|p| p.1 *= if p.0 == MemLatency { 0.5 } else { 2.0 });
            m
        };
        for g in Group::ALL {
            let m = twice(g);
            // One of four groups twice as good: the fourth root of 2.
            assert!((m.score().unwrap() - 1189.207).abs() < 0.01, "{g:?}");
            assert!((m.group(g).unwrap() - 2000.0).abs() < 1e-6);
        }
        // All cores together count as much as the three tests for one thread.
        let mut m = mark(1.0);
        m.parts.iter_mut().filter(|p| p.0 == TraceAll).for_each(|p| p.1 *= 4.0);
        assert!((m.group(Group::Processor).unwrap() - 2000.0).abs() < 1e-6);
        // The two tests of one kind of core change nothing.
        let mut m = mark(1.0);
        m.parts.iter_mut().filter(|p| !p.0.counts()).for_each(|p| p.1 = 1.0);
        assert!((m.score().unwrap() - 1000.0).abs() < 1e-6);
        // Without graphics the other three groups make the score.
        let mut m = twice(Group::Drive);
        m.parts.retain(|p| p.0.group() != Group::Graphics);
        assert!((m.score().unwrap() - 1000.0 * 2f64.powf(1.0 / 3.0)).abs() < 0.01);
        assert_eq!(m.group(Group::Graphics), None);
    }

    #[test]
    fn compares_runs() {
        let (a, mut b) = (mark(1.0), mark(1.0));
        let set = |m: &mut Mark, t: Test, v: f64| m.parts.iter_mut().find(|p| p.0 == t).unwrap().1 = v;
        set(&mut b, MemLatency, 80.0);
        set(&mut b, SeqRead1, SeqRead1.reference() * 1.1);
        let c = compare(&a, &b);
        let row = |t: Test| c.rows.iter().find(|r| r.0 == t).unwrap().3;
        assert!((row(MemLatency) - 0.25).abs() < 1e-9, "lower is better");
        assert!((row(SeqRead1) - 0.1).abs() < 1e-9);
        // One of four memory tests, one of four groups. 10% on a drive is noise.
        assert!((c.overall - (1.25f64.powf(1.0 / 16.0) - 1.0)).abs() < 1e-9);
        assert!(c.differs.is_empty() && compare(&a, &a).overall == 0.0);
    }

    #[test]
    fn says_why_runs_are_not_comparable() {
        let a = mark(1.0);
        let start = |c| Temps { cpu: Some(c), ..Default::default() };
        let one = |b: Mark, word: &str| {
            let d = a.differs(&b);
            assert!(d.len() == 1 && d[0].contains(word), "{d:?}");
        };
        one(Mark { full: true, ..a.clone() }, "quick");
        one(Mark { on_ac: false, ..a.clone() }, "battery");
        one(Mark { mode: "Best performance".into(), ..a.clone() }, "power mode");
        one(Mark { plan: "x".into(), ..a.clone() }, "plan");
        one(Mark { card: "b".into(), ..a.clone() }, "graphics card");
        one(Mark { version: 0, ..a.clone() }, "version");
        let mut b = a.clone();
        b.parts.retain(|p| p.0 != GpuMemory);
        one(b, "same tests");
        let (cool, hot) = (Mark { start: start(40.0), ..a.clone() }, Mark { start: start(75.0), ..a.clone() });
        assert_eq!(cool.differs(&hot), ["very different start temperatures"]);
        assert!(a.differs(&hot).is_empty(), "unknown is not different");
        // Which kinds of cores a processor has does not matter for the score.
        let mut b = a.clone();
        b.parts.retain(|p| p.0.counts());
        assert!(a.differs(&b).is_empty());
    }

    #[test]
    fn runs_every_test_and_leaves_no_file() {
        let t = TempDir::new();
        let size = Size { full: false, rounds: 1, round: Duration::from_millis(5), memory: 8 << 20, map_mb: 1, file: 8 << 20 };
        let mut seen = Vec::new();
        let m = run(t.path(), &size, Control::new(), &mut |n, p| seen.push((n.to_string(), p))).unwrap();
        assert!(m.wrong.is_empty(), "{m:?}");
        assert_eq!(m.parts.len() + m.skipped.len(), Test::ALL.len(), "{m:?}");
        // Only the graphics card and the second kind of core may be missing.
        assert!(m.skipped.iter().all(|s| s.0.group() == Group::Graphics || !s.0.counts()), "{m:?}");
        assert_eq!((m.map.len(), m.get(MemLatency).map(|v| v as f32)), (17, m.map.last().map(|x| x.1)));
        assert!(seen.windows(2).all(|w| w[0].1 <= w[1].1) && seen.last().unwrap().1 < 1.0);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
        let back: Mark = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back.time, m.time);
        // Stopped in the middle of the drive tests: no result, no file.
        let ctl = Control::new();
        let end = run(t.path(), &size, ctl, &mut |n, _| {
            if n == RandRead1.title() {
                ctl.cancel.store(true, Relaxed);
            }
        });
        assert_eq!((end, std::fs::read_dir(t.path()).unwrap().count()), (Err(KEY.into()), 0));
    }

    /// Every thread has its own processor: together they do more than any few of them could.
    #[test]
    fn threads_do_not_share_a_core() {
        let Some([fast, _]) = cpusets::kinds() else { return };
        static SEEN: Mutex<std::collections::BTreeSet<u32>> = Mutex::new(std::collections::BTreeSet::new());
        let job = || -> Box<dyn FnMut() -> bool> {
            Box::new(|| {
                // SAFETY: only asks for a number.
                let at = unsafe { windows::Win32::System::Threading::GetCurrentProcessorNumber() };
                SEEN.lock().unwrap().insert(at);
                true
            })
        };
        crew(fast.len(), &fast, Duration::from_millis(60), Control::new(), &job).unwrap();
        let n = SEEN.lock().unwrap().len();
        assert!(n >= fast.len(), "{n} of {}", fast.len());
    }

    #[test]
    fn a_wrong_result_never_gets_a_number() {
        let wrong = || -> Box<dyn FnMut() -> bool> { Box::new(|| false) };
        assert_eq!(crew(2, &[], Duration::from_millis(1), Control::new(), &wrong), Err(Fault::Wrong));
        let mut m = mark(1.0);
        drop_group(&mut m, Group::Drive, Fault::Wrong);
        assert!(m.wrong.len() == 8 && m.group(Group::Drive).is_none());
        let mut m = mark(1.0);
        drop_group(&mut m, Group::Drive, Fault::No("no room".into()));
        assert_eq!(m.missing(), ["Not measured: drive (no room)"]);
        // What the score misses is told before the tests most processors do not have.
        m.skipped.insert(0, (Test::TraceFast, "one kind of core".into()));
        m.skipped.push((Test::GpuCompute, "no card".into()));
        let v = m.missing();
        assert!(v.len() == 3 && v[0].contains("no room") && v[1].contains("no card") && v[2].contains("one kind"), "{v:?}");
    }

    /// The document lists the same tests and reference values as the code.
    #[test]
    fn the_document_is_current() {
        let doc = include_str!("../../../docs/MARK.md");
        for t in Test::ALL {
            let points = if t.counts() { format!("{} {}", t.reference(), t.unit()) } else { "not in the score".into() };
            assert!(doc.contains(&format!("| {} | {points} |", t.title())), "| {} | {points} |", t.title());
        }
    }
}
