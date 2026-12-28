//! A short benchmark. Every part repeats and keeps its best round, because the best round is
//! the one other programs disturbed least, so results repeat well.

use super::fmt::{dec, thousands};
use super::paths::Paths;
use super::scan::Control;
use crate::win;
use serde::{Deserialize, Serialize};
use std::hint::black_box;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Part {
    CpuSingle,
    CpuMulti,
    MemBandwidth,
    MemLatency,
    DiskSeqRead,
    DiskSeqWrite,
    DiskRandRead,
    DiskRandWrite,
    Gpu,
}

impl Part {
    pub const ALL: [Part; 9] = [
        Part::CpuSingle,
        Part::CpuMulti,
        Part::MemBandwidth,
        Part::MemLatency,
        Part::DiskSeqRead,
        Part::DiskSeqWrite,
        Part::DiskRandRead,
        Part::DiskRandWrite,
        Part::Gpu,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Part::CpuSingle => "CPU single-thread",
            Part::CpuMulti => "CPU multi-thread",
            Part::MemBandwidth => "Memory bandwidth",
            Part::MemLatency => "Memory latency",
            Part::DiskSeqRead => "Disk read",
            Part::DiskSeqWrite => "Disk write",
            Part::DiskRandRead => "Disk random read",
            Part::DiskRandWrite => "Disk random write",
            Part::Gpu => "GPU (light)",
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            Part::CpuSingle | Part::CpuMulti | Part::Gpu => "points",
            Part::MemBandwidth => "GB/s",
            Part::MemLatency => "ns",
            _ => "MB/s",
        }
    }
    /// "CPU", "memory", "disk" or "GPU", for summaries.
    pub fn group(self) -> &'static str {
        match self {
            Part::CpuSingle | Part::CpuMulti => "CPU",
            Part::MemBandwidth | Part::MemLatency => "memory",
            Part::Gpu => "GPU",
            _ => "disk",
        }
    }
    pub fn lower_is_better(self) -> bool {
        self == Part::MemLatency
    }
    /// What a mid-range PC of 2024 gets. It only sets the scale of the score.
    fn reference(self) -> f64 {
        match self {
            Part::CpuSingle => 1000.0,
            Part::CpuMulti => 8000.0,
            Part::MemBandwidth => 40.0,
            Part::MemLatency => 100.0,
            Part::DiskSeqRead => 3000.0,
            Part::DiskSeqWrite => 2000.0,
            Part::DiskRandRead => 60.0,
            Part::DiskRandWrite => 120.0,
            Part::Gpu => 1000.0,
        }
    }
    /// Changes smaller than this are normal variation between runs, measured by repeating the
    /// benchmark without changing anything (see PERF.md).
    pub fn noise(self) -> f64 {
        match self.group() {
            "disk" => 0.15,
            _ if self == Part::MemLatency => 0.06,
            _ => 0.02,
        }
    }
    pub fn text(self, v: f64) -> String {
        if v >= 1000.0 { thousands(v.round() as u64) } else { dec(v, if v < 100.0 { 1 } else { 0 }) }
    }
}

/// How hot the PC got at the end of the two heavy parts, and how fast it still ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Heat {
    pub cpu_c: Option<f32>,
    pub cpu_mhz: Option<f32>,
    pub gpu_c: Option<f32>,
    pub gpu_mhz: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bench {
    pub time: i64,
    pub parts: Vec<(Part, f64)>,
    pub on_ac: bool,
    pub plan: String,
    pub mode: String,
    pub temp_c: Option<f32>,
    /// Which way the graphics part was measured. Results of different ways cannot be compared.
    #[serde(default)]
    pub gpu_way: u32,
    /// When Windows started, to know which changes had taken effect.
    #[serde(default)]
    pub boot: i64,
    /// Parts without a result, and why.
    #[serde(default)]
    pub skipped: Vec<(Part, String)>,
    #[serde(default)]
    pub heat: Option<Heat>,
}

/// 1: long batches. 0: short ones, which mostly measured the waiting on fast cards.
pub const GPU_WAY: u32 = 1;

impl Bench {
    pub fn get(&self, p: Part) -> Option<f64> {
        self.parts.iter().find(|x| x.0 == p).map(|x| x.1)
    }
    /// 1000 is the reference PC. A geometric mean, so no part can dominate.
    pub fn score(&self) -> f64 {
        1000.0 * mean(self.parts.iter().map(|(p, v)| ratio(*p, p.reference(), *v)))
    }
    /// Whether the scores of two runs stand for the same work.
    pub fn same_parts(&self, o: &Bench) -> bool {
        self.gpu_way == o.gpu_way && self.parts.len() == o.parts.len() && self.parts.iter().all(|p| o.get(p.0).is_some())
    }
    /// "Not measured: disk read, disk write (the disk test needs more free space)"
    pub fn missing(&self) -> Option<String> {
        let why = &self.skipped.first()?.1;
        let names: Vec<_> = self.skipped.iter().map(|s| s.0.title().to_string()).collect();
        Some(format!("Not measured: {} ({why})", names.join(", ")))
    }
    /// "plugged in · Balanced · 46°C start"
    pub fn state(&self) -> String {
        let mut s = format!("{} · {}", if self.on_ac { "plugged in" } else { "on battery" }, self.mode);
        if let Some(t) = self.temp_c {
            s += &format!(" · {t:.0}°C start");
        }
        if let Some(t) = self.heat.and_then(|h| h.cpu_c) {
            s += &format!(", {t:.0}°C under load");
        }
        s
    }
}

pub(super) fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let logs: Vec<f64> = v.filter(|x| *x > 0.0 && x.is_finite()).map(f64::ln).collect();
    if logs.is_empty() { 1.0 } else { (logs.iter().sum::<f64>() / logs.len() as f64).exp() }
}

/// How many times better `after` is.
fn ratio(p: Part, before: f64, after: f64) -> f64 {
    if p.lower_is_better() { before / after } else { after / before }
}

pub struct Comparison {
    /// (part, before, after, change as a fraction, positive is better)
    pub rows: Vec<(Part, f64, f64, f64)>,
    /// The mean change. Parts within their noise count as unchanged.
    pub overall: f64,
    /// Why the two runs should not be compared.
    pub differs: Vec<String>,
}

/// `power_meant`: the user changed the power plan or mode between the runs, so that difference is
/// what is being measured.
pub fn compare(before: &Bench, after: &Bench, power_meant: bool) -> Comparison {
    let rows: Vec<_> = Part::ALL
        .into_iter()
        .filter(|p| *p != Part::Gpu || before.gpu_way == after.gpu_way)
        .filter_map(|p| Some((p, before.get(p)?, after.get(p)?)))
        .map(|(p, b, a)| (p, b, a, ratio(p, b, a) - 1.0))
        .collect();
    let overall = mean(rows.iter().map(|r| if r.3.abs() >= r.0.noise() { r.3 + 1.0 } else { 1.0 })) - 1.0;
    let mut differs = Vec::new();
    if before.on_ac != after.on_ac {
        differs.push("one run was on battery".to_string());
    }
    if !power_meant && before.mode != after.mode {
        differs.push(format!("power mode {} vs {}", before.mode, after.mode));
    } else if !power_meant && before.plan != after.plan {
        differs.push("a different power plan".into());
    }
    if before.gpu_way != after.gpu_way {
        differs.push("the older run measured graphics differently, so that part is left out".into());
    }
    if let (Some(a), Some(b)) = (before.temp_c, after.temp_c)
        && (a - b).abs() > 20.0
    {
        differs.push("very different start temperatures".into());
    }
    Comparison { rows, overall, differs }
}

impl Comparison {
    pub fn largest(&self) -> Option<&(Part, f64, f64, f64)> {
        self.rows.iter().filter(|r| r.3.abs() >= r.0.noise()).max_by(|a, b| a.3.abs().total_cmp(&b.3.abs()))
    }
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// One unit of mixed work: random numbers, sorting, floating point. Fits in the fastest cache.
pub fn work(r: &mut Rng, buf: &mut [u32; 2048]) -> f64 {
    buf.iter_mut().for_each(|x| *x = r.next() as u32);
    buf.sort_unstable();
    buf.iter().fold(0.0, |a, x| a + (*x as f64).sqrt() * 1.000_1)
}

/// Units of work per second on `threads` threads.
pub(super) fn cpu(threads: usize, time: Duration, ctl: &Control) -> f64 {
    let total: f64 = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..threads)
            .map(|i| {
                s.spawn(move || {
                    let (mut r, mut buf, mut n) = (Rng(0x9E37_79B9 + i as u64), [0u32; 2048], 0u64);
                    let start = Instant::now();
                    while start.elapsed() < time && !ctl.cancelled() {
                        black_box(work(&mut r, &mut buf));
                        n += 1;
                    }
                    n as f64 / start.elapsed().as_secs_f64()
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(0.0)).sum()
    });
    total / 25.0
}

/// GB/s read by all threads from buffers far larger than any cache.
fn bandwidth(threads: usize, time: Duration, ctl: &Control) -> f64 {
    let each = (512 << 20) / threads / 8;
    let data: Vec<Vec<u64>> = (0..threads).map(|i| vec![i as u64 + 1; each]).collect();
    std::thread::scope(|s| {
        let jobs: Vec<_> = data
            .iter()
            .map(|d| {
                s.spawn(move || {
                    let (start, mut bytes) = (Instant::now(), 0u64);
                    while start.elapsed() < time && !ctl.cancelled() {
                        for part in d.chunks(1 << 17) {
                            black_box(part.iter().fold(0u64, |a, x| a.wrapping_add(*x)));
                            bytes += part.len() as u64 * 8;
                        }
                    }
                    bytes as f64 / start.elapsed().as_secs_f64() / 1e9
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(0.0)).sum()
    })
}

/// A single random cycle through 128 MB, so the CPU cannot guess the next address.
fn chain() -> Vec<u32> {
    let n = (128 << 20) / 64;
    let mut order: Vec<u32> = (0..n as u32).collect();
    let mut r = Rng(7);
    for i in (1..n).rev() {
        order.swap(i, (r.next() % (i as u64 + 1)) as usize);
    }
    // One entry per 64-byte cache line.
    let mut next = vec![0u32; n * 16];
    for w in 0..n {
        next[order[w] as usize * 16] = order[(w + 1) % n];
    }
    next
}

fn latency(next: &[u32], time: Duration, ctl: &Control) -> f64 {
    let (start, mut at, mut n) = (Instant::now(), 0u32, 0u64);
    while start.elapsed() < time && !ctl.cancelled() {
        for _ in 0..20_000 {
            at = next[at as usize * 16];
        }
        n += 20_000;
    }
    black_box(at);
    start.elapsed().as_nanos() as f64 / n.max(1) as f64
}

/// Reads or writes blocks past every cache, and returns MB/s.
pub struct DiskTest {
    pub file: std::fs::File,
    size: u64,
    /// Unbuffered access needs memory aligned to the drive's sector size.
    pub raw: Vec<u8>,
    pub skip: usize,
}

pub const BLOCK: usize = 8 << 20;

/// The test must not fill the drive.
fn room(free: u64, size: u64) -> Result<(), String> {
    if free >= size * 4 { Ok(()) } else { Err(format!("the disk test needs {} of free space", super::fmt::size(size * 4))) }
}

impl DiskTest {
    pub fn new(paths: &Paths, size: u64) -> Result<Self, String> {
        use std::os::windows::fs::OpenOptionsExt;
        const NO_BUFFERING: u32 = 0x2000_0000;
        const WRITE_THROUGH: u32 = 0x8000_0000;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let err = |e: std::io::Error| format!("the disk test could not start: {e}");
        std::fs::create_dir_all(&paths.data).map_err(err)?;
        let free = win::disks::space(&paths.data.display().to_string()).map_or(u64::MAX, |s| s.0);
        room(free, size)?;
        // Windows deletes the file when it closes, even after a crash.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(NO_BUFFERING | WRITE_THROUGH | DELETE_ON_CLOSE)
            .open(paths.data.join(format!("bench-{}.tmp", win::now())))
            .map_err(err)?;
        let mut raw = vec![0u8; BLOCK + 4096];
        let skip = raw.as_ptr().align_offset(4096);
        let mut r = Rng(99);
        // Random data, so drives that compress cannot cheat.
        raw.chunks_mut(8).for_each(|c| c.copy_from_slice(&r.next().to_le_bytes()[..c.len()]));
        Ok(DiskTest { file, size, raw, skip })
    }

    fn sequential(&mut self, write: bool, ctl: &Control) -> Option<f64> {
        use std::os::windows::fs::FileExt;
        let blocks = self.size / BLOCK as u64;
        if blocks == 0 {
            return None;
        }
        let start = Instant::now();
        let block = &mut self.raw[self.skip..self.skip + BLOCK];
        for i in 0..blocks {
            let at = i * BLOCK as u64;
            if ctl.cancelled() {
                return None;
            }
            let n = if write { self.file.seek_write(block, at) } else { self.file.seek_read(block, at) }.ok()?;
            // A short block would count as a very fast one.
            (n == block.len()).then_some(())?;
        }
        Some(self.size as f64 / 1e6 / start.elapsed().as_secs_f64())
    }

    fn random(&mut self, write: bool, time: Duration, ctl: &Control) -> Option<f64> {
        use std::os::windows::fs::FileExt;
        let mut r = Rng(5);
        let block = &mut self.raw[self.skip..self.skip + 4096];
        let (start, mut n) = (Instant::now(), 0u64);
        while start.elapsed() < time {
            let at = r.next() % (self.size / 4096) * 4096;
            if ctl.cancelled() {
                return None;
            }
            let done = if write { self.file.seek_write(block, at) } else { self.file.seek_read(block, at) }.ok()?;
            (done == block.len()).then_some(())?;
            n += 1;
        }
        Some(n as f64 * 4096.0 / 1e6 / start.elapsed().as_secs_f64())
    }
}

/// How much work each round does. Tests use a tiny one.
pub struct Size {
    pub rounds: u32,
    pub round: Duration,
    pub file: u64,
}

pub const FULL: Size = Size { rounds: 6, round: Duration::from_millis(1000), file: 512 << 20 };

/// Runs every part. `each` gets the part that starts and the progress from 0 to 1.
/// `None` when cancelled. Parts that cannot run here are left out.
pub fn run(paths: &Paths, size: &Size, ctl: &'static Control, each: &mut dyn FnMut(Part, f32)) -> Option<Bench> {
    let power = win::power::read();
    let mode = if power.on_ac { &power.mode_ac } else { &power.mode_dc };
    let mut b = Bench {
        time: win::now(),
        parts: vec![],
        on_ac: power.on_ac,
        mode: if mode.is_empty() { power.plan_name.clone() } else { win::power::mode_name(mode).into() },
        plan: power.plan.clone(),
        temp_c: start_temperature(),
        gpu_way: GPU_WAY,
        // SAFETY: no arguments.
        boot: win::now() - (unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000) as i64,
        skipped: vec![],
        heat: None,
    };
    let mut heat = Heat::default();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut disk = Err(String::new());
    let mut chase = Vec::new();
    for (i, p) in Part::ALL.into_iter().enumerate() {
        each(p, i as f32 / Part::ALL.len() as f32);
        if p == Part::MemLatency {
            chase = chain();
        }
        if p == Part::DiskSeqRead {
            chase = Vec::new();
            disk = DiskTest::new(paths, size.file);
            // The file must be complete before it can be read.
            if disk.as_mut().is_ok_and(|d| d.sequential(true, ctl).is_none()) {
                disk = Err("the test file could not be written".into());
            }
        }
        let mut best: Option<f64> = None;
        let gauge = matches!(p, Part::CpuMulti | Part::Gpu).then(Gauge::start);
        for n in 0..size.rounds {
            let v = match p {
                Part::CpuSingle => Some(cpu(1, size.round, ctl)),
                Part::CpuMulti => Some(cpu(threads, size.round, ctl)),
                Part::MemBandwidth => Some(bandwidth(threads.min(16), size.round, ctl)),
                Part::MemLatency => Some(latency(&chase, size.round / 2, ctl)),
                Part::DiskSeqRead => disk.as_mut().ok().and_then(|d| d.sequential(false, ctl)),
                Part::DiskSeqWrite => disk.as_mut().ok().and_then(|d| d.sequential(true, ctl)),
                Part::DiskRandRead => disk.as_mut().ok().and_then(|d| d.random(false, size.round / 2, ctl)),
                Part::DiskRandWrite => disk.as_mut().ok().and_then(|d| d.random(true, size.round / 2, ctl)),
                // Starting the GPU takes longer than a round, so it measures in one go.
                Part::Gpu if n == 0 => win::gpubench::run(size.round * size.rounds, &|| ctl.cancelled()),
                Part::Gpu => None,
            };
            if !ctl.go() {
                return None;
            }
            if let Some(v) = v.filter(|v| v.is_finite() && *v > 0.0) {
                let better = |a: f64, b: f64| if p.lower_is_better() { a.min(b) } else { a.max(b) };
                best = Some(best.map_or(v, |b| better(b, v)));
            }
            each(p, (i as f32 + (n + 1) as f32 / size.rounds as f32) / Part::ALL.len() as f32);
        }
        match (gauge.map(Gauge::end), p) {
            (Some((c, mhz, _, _)), Part::CpuMulti) => (heat.cpu_c, heat.cpu_mhz) = (c, mhz),
            (Some((_, _, c, mhz)), _) => (heat.gpu_c, heat.gpu_mhz) = (c, mhz),
            _ => {}
        }
        match (best, &disk) {
            (Some(v), _) => b.parts.push((p, v)),
            (None, Err(e)) if p.group() == "disk" => b.skipped.push((p, e.clone())),
            (None, _) => b.skipped.push((p, "it gave no result".into())),
        }
    }
    b.heat = (heat != Heat::default()).then_some(heat);
    Some(b)
}

/// Reads temperatures and clocks while a part runs. The last three readings count, because the
/// heat needs time to arrive.
struct Gauge(std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<Vec<super::snapshot::SysSample>>);

/// Temperature and megahertz of the processor side, and of the graphics card.
type Reading = (Option<f32>, Option<f32>, Option<f32>, Option<f32>);

impl Gauge {
    fn start() -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let end = stop.clone();
        let job = std::thread::spawn(move || {
            let (mut sampler, mut out) = (super::sampler::Sampler::new(true), Vec::new());
            while !end.load(std::sync::atomic::Ordering::Relaxed) {
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(100));
                    if end.load(std::sync::atomic::Ordering::Relaxed) {
                        return out;
                    }
                }
                out.push(sampler.sample(false).sys);
            }
            out
        });
        Gauge(stop, job)
    }

    fn end(self) -> Reading {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        let all = self.1.join().unwrap_or_default();
        let v = &all[all.len().saturating_sub(3)..];
        let mean = |f: &dyn Fn(&super::snapshot::SysSample) -> Option<f32>| {
            let x: Vec<f32> = v.iter().filter(|s| !s.blind).filter_map(f).filter(|x| *x > 0.0).collect();
            (!x.is_empty()).then(|| x.iter().sum::<f32>() / x.len() as f32)
        };
        let gpu = mean(&|s| s.nvidia.as_ref().map(|n| n.temp_c as f32).or(s.gpu_temp));
        (mean(&|s| s.temp_c), mean(&|s| Some(s.mhz)), gpu, mean(&|s| Some(s.gpu_clock?.0)))
    }
}

fn start_temperature() -> Option<f32> {
    let s = super::sampler::Sampler::new(false).sample(false).sys;
    s.temp_c.or(s.gpu_temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(bw: f64, lat: f64, ac: bool) -> Bench {
        Bench {
            time: 0,
            parts: vec![(Part::MemBandwidth, bw), (Part::MemLatency, lat), (Part::CpuSingle, 1000.0)],
            on_ac: ac,
            plan: "p".into(),
            mode: "Balanced".into(),
            temp_c: Some(46.0),
            gpu_way: GPU_WAY,
            boot: 0,
            skipped: vec![],
            heat: None,
        }
    }

    #[test]
    fn compares_runs() {
        let c = compare(&bench(71.0, 112.0, true), &bench(83.4, 98.0, true), false);
        assert!((c.rows[1].3 - 0.1746).abs() < 0.001, "{:?}", c.rows);
        assert!(c.rows[2].3 > 0.14, "lower latency is better");
        assert_eq!(c.largest().unwrap().0, Part::MemBandwidth);
        assert!(c.overall > 0.1 && c.overall < 0.12);
        assert!(c.differs.is_empty());
        assert_eq!(compare(&bench(1.0, 1.0, true), &bench(1.0, 1.0, false), false).differs.len(), 1);
        let fast = Bench { mode: "Best performance".into(), ..bench(1.0, 1.0, true) };
        assert_eq!(compare(&fast, &bench(1.0, 1.0, true), false).differs.len(), 1);
        assert!(compare(&fast, &bench(1.0, 1.0, true), true).differs.is_empty(), "the mode is what was changed");
        assert!(compare(&bench(71.0, 1.0, true), &bench(71.5, 1.0, true), false).largest().is_none(), "noise");
        let disk = |v| Bench { parts: vec![(Part::DiskSeqRead, v)], ..bench(1.0, 1.0, true) };
        let c = compare(&disk(3000.0), &disk(2700.0), false);
        assert!(c.largest().is_none() && c.overall == 0.0, "10% is normal for a drive");
    }

    #[test]
    fn score_is_1000_on_the_reference() {
        let mut b = bench(1.0, 1.0, true);
        b.parts = Part::ALL.iter().map(|p| (*p, p.reference())).collect();
        assert!((b.score() - 1000.0).abs() < 1e-6);
        // Without its slow drive a PC would look faster, so such a score is not compared.
        let mut part = b.clone();
        part.parts.retain(|p| p.0.group() != "disk");
        part.skipped = vec![(Part::DiskSeqRead, "no space".into())];
        assert!(b.same_parts(&b) && !b.same_parts(&part) && !part.same_parts(&b));
        assert_eq!(part.missing().unwrap(), "Not measured: Disk read (no space)");
    }

    #[test]
    fn runs_every_part_and_leaves_no_file() {
        let t = crate::testutil::TempDir::new();
        let p = Paths { config: t.path().into(), data: t.path().join("d") };
        let size = Size { rounds: 1, round: Duration::from_millis(20), file: 16 << 20 };
        let b = run(&p, &size, Control::new(), &mut |_, _| ()).unwrap();
        // The GPU part may be missing on a build server without one.
        assert!(b.parts.len() >= 8 && b.parts.len() + b.skipped.len() == 9, "{b:?}");
        assert_eq!(std::fs::read_dir(p.data).unwrap().count(), 0);
        let ctl = Control::new();
        ctl.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(run(&p_of(&t), &size, ctl, &mut |_, _| ()).is_none());
    }

    fn p_of(t: &crate::testutil::TempDir) -> Paths {
        Paths { config: t.path().into(), data: t.path().join("e") }
    }

    #[test]
    fn a_full_drive_is_left_alone() {
        assert!(room(600 << 20, 512 << 20).is_err() && room(3 << 30, 512 << 20).is_ok());
    }
}
