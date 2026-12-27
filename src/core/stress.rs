//! The stress lab: puts load on chosen parts, checks every result, and stops itself before
//! anything gets dangerous.

use super::bench::{BLOCK, DiskTest, Rng, work};
use super::bottleneck::{HEAT, POWER};
use super::paths::Paths;
use super::sampler::Sampler;
use super::snapshot::{GB, Hold, SysSample};
use crate::win::{disks, gpubench, power};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    CpuAll,
    CpuOne,
    Memory,
    Disk,
    Gpu,
}

impl Load {
    pub const ALL: [Load; 5] = [Load::CpuAll, Load::CpuOne, Load::Memory, Load::Disk, Load::Gpu];

    pub fn title(self) -> &'static str {
        match self {
            Load::CpuAll => "Processor, all cores",
            Load::CpuOne => "Processor, one core",
            Load::Memory => "Memory",
            Load::Disk => "Drive",
            Load::Gpu => "Graphics card",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Load::CpuAll => "the most heat and power",
            Load::CpuOne => "the highest clock speed",
            Load::Memory => "fills up to 4 GB and reads it back",
            Load::Disk => "a 512 MB file, deleted at the end",
            Load::Gpu => "a small calculation, again and again",
        }
    }
}

pub const MINUTES: [u32; 3] = [1, 5, 15];
/// Where parts are close to the temperature at which they protect themselves.
pub const CPU_C: f32 = 97.0;
pub const GPU_C: f32 = 90.0;
pub const DRIVE_C: f32 = 78.0;
const BATTERY_PCT: u8 = 20;
/// NVML: the card's own emergency brake for heat.
pub const HW_THERMAL: u64 = 0x40;
const FILE: u64 = 512 << 20;
/// The file is written again this often. Every write wears a drive a little, reading does not.
const REWRITE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu_mhz: f32,
    pub cpu_c: Option<f32>,
    pub cpu_w: Option<f32>,
    pub hold: Option<Hold>,
    pub gpu_mhz: Option<f32>,
    pub gpu_c: Option<f32>,
    pub gpu_w: Option<f32>,
    pub gpu_reasons: u64,
    pub drive_c: Option<f32>,
}

impl Reading {
    pub(super) fn of(s: &SysSample, drive_c: Option<f32>) -> Self {
        let n = s.nvidia.as_ref();
        Reading {
            cpu_mhz: s.mhz,
            cpu_c: s.temp_c,
            cpu_w: s.cpu_w,
            hold: s.hold(),
            gpu_mhz: s.gpu_clock.map(|c| c.0),
            gpu_c: n.map(|n| n.temp_c as f32).filter(|c| *c > 0.0).or(s.gpu_temp),
            gpu_w: n.and_then(|n| n.watts),
            gpu_reasons: n.and_then(|n| n.reasons).unwrap_or(0),
            drive_c,
        }
    }

    /// Why the test must end now.
    pub(super) fn danger(&self) -> Option<String> {
        let hot = |what: &str, c: Option<f32>, most: f32| {
            c.filter(|c| *c >= most).map(|c| format!("The {what} reached {c:.0} °C, which is close to its limit"))
        };
        hot("PC's heat sensor", self.cpu_c, CPU_C)
            .or_else(|| hot("graphics card", self.gpu_c, GPU_C))
            .or_else(|| hot("drive", self.drive_c, DRIVE_C))
            .or_else(|| (self.gpu_reasons & HW_THERMAL != 0).then(|| "The graphics card pulled its emergency brake because of heat".into()))
    }
}

/// Running on a nearly empty battery.
fn low(plugged: bool, pct: u8) -> Option<String> {
    // 255 stands for "no battery".
    (!plugged && pct < BATTERY_PCT).then(|| format!("The battery is below {BATTERY_PCT}%. Plug the PC in first"))
}

pub(super) fn battery() -> Option<String> {
    let s = power::status();
    low(s.ACLineStatus != 0, s.BatteryLifePercent)
}

#[derive(Default)]
pub struct Shared {
    stop: AtomicBool,
    /// The program's window shows that it still answers, in milliseconds since the start.
    beat: AtomicU64,
    pub rounds: [AtomicU64; 5],
    pub errors: [AtomicU64; 5],
    /// What could not run at all, and why.
    pub failed: Mutex<Vec<(Load, String)>>,
    pub readings: Mutex<Vec<Reading>>,
    end: Mutex<Option<String>>,
    /// The loads end by themselves then, should the guard hang in a driver.
    until: OnceLock<Instant>,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Relaxed) || self.until.get().is_some_and(|t| Instant::now() > *t)
    }
    /// The loads that could not run or gave up.
    pub fn lost(&self, l: Load) -> bool {
        self.failed.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|f| f.0 == l)
    }
    /// Whether every part was really checked, so that no errors means something.
    pub fn complete(&self, loads: &[Load]) -> bool {
        loads.iter().all(|l| !self.lost(*l) && self.rounds[*l as usize].load(Relaxed) > 0)
    }
    fn round(&self, l: Load, ok: bool) {
        self.rounds[l as usize].fetch_add(1, Relaxed);
        self.errors[l as usize].fetch_add(!ok as u64, Relaxed);
    }
    fn fail(&self, l: Load, why: impl Into<String>) {
        self.failed.lock().unwrap_or_else(|e| e.into_inner()).push((l, why.into()));
    }
    pub fn finish(&self, why: &str) {
        self.end.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| why.into());
        self.stop.store(true, Relaxed);
    }
    /// Why it ended, once it did.
    pub fn ended(&self) -> Option<String> {
        self.end.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn wrong(&self) -> u64 {
        self.errors.iter().map(|e| e.load(Relaxed)).sum()
    }
}

/// A running test. It ends when this is dropped.
pub struct Stress {
    pub shared: Arc<Shared>,
    pub loads: Vec<Load>,
    pub time: Duration,
    pub start: Instant,
}

pub const DONE: &str = "It ran for the whole time";
pub const KEY: &str = "You stopped it";

impl Stress {
    /// `end` is called when everything has stopped.
    pub fn start(loads: Vec<Load>, time: Duration, paths: &Paths, end: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        if let Some(why) = battery() {
            return Err(why);
        }
        let s = Stress { shared: Arc::default(), loads, time, start: Instant::now() };
        let (shared, loads, paths) = (s.shared.clone(), s.loads.clone(), paths.clone());
        std::thread::spawn(move || {
            guard(&shared, &loads, time, &paths);
            end();
        });
        Ok(s)
    }

    pub fn stop(&self) {
        self.shared.finish(KEY);
    }

    /// Says that the window still answers.
    pub fn beat(&self) {
        self.shared.beat.store(self.start.elapsed().as_millis() as u64, Relaxed);
    }
}

impl Drop for Stress {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How long the PC has worked since it started, without the time it slept.
pub(super) fn awake() -> Duration {
    let mut t = 0u64;
    // SAFETY: writes one number.
    unsafe {
        let _ = windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime(&mut t);
    }
    Duration::from_nanos(t * 100)
}

/// While a test runs, the PC does not go to sleep by itself.
pub(super) fn no_sleep(on: bool) {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    // SAFETY: only sets a flag of this thread, which Windows drops with it.
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
}

/// Whether the PC or the window hangs. `late` is how much longer a short nap took than planned, and
/// `slept` how much of that the PC was asleep.
pub(super) fn hangs(late: Duration, slept: Duration, since_beat: Duration) -> Option<&'static str> {
    if slept > Duration::from_secs(1) {
        Some("The PC went to sleep")
    } else if late > Duration::from_secs(2) {
        Some("Windows answered too slowly")
    } else if since_beat > Duration::from_secs(20) {
        Some("Triage's window stopped answering")
    } else {
        None
    }
}

fn priority(up: bool) {
    use windows::Win32::System::Threading::*;
    // The loads give way to everything else, so the PC stays usable and the guard always gets its turn.
    let p = if up { THREAD_PRIORITY_ABOVE_NORMAL } else { THREAD_PRIORITY_BELOW_NORMAL };
    // SAFETY: the pseudo handle of this thread.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), p);
    }
}

/// Starts the loads, watches over them and ends them.
fn guard(s: &Shared, loads: &[Load], time: Duration, paths: &Paths) {
    priority(true);
    no_sleep(true);
    let _ = s.until.set(Instant::now() + time + Duration::from_secs(3));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let start = Instant::now();
    std::thread::scope(|scope| {
        for l in loads.iter().copied() {
            let run = move || {
                priority(false);
                match l {
                    Load::CpuAll => std::thread::scope(|x| {
                        (0..threads).for_each(|_| {
                            x.spawn(|| {
                                priority(false);
                                compute(s, l)
                            });
                        })
                    }),
                    Load::CpuOne => compute(s, l),
                    Load::Memory => memory(s, threads.min(8)),
                    Load::Disk => {
                        if let Err(e) = drive(s, paths) {
                            s.fail(l, e);
                        }
                    }
                    Load::Gpu => {
                        if gpubench::stress(&|| s.stopped(), &|ok| s.round(l, ok)).is_none() && !s.stopped() {
                            // A card that worked and then does not is as bad as a wrong result.
                            let worked = s.rounds[l as usize].load(Relaxed) > 0;
                            s.errors[l as usize].fetch_add(worked as u64, Relaxed);
                            s.fail(l, if worked { "the graphics driver stopped answering" } else { "no graphics card that can calculate" });
                        }
                    }
                }
            };
            scope.spawn(run);
        }
        let mut sampler = Sampler::new(true);
        let mut looked = Instant::now();
        while !s.stopped() {
            let (nap, up) = (Instant::now(), awake());
            std::thread::sleep(Duration::from_millis(100));
            let late = nap.elapsed().saturating_sub(Duration::from_millis(100));
            let silent = start.elapsed().saturating_sub(Duration::from_millis(s.beat.load(Relaxed)));
            let slept = nap.elapsed().saturating_sub(awake().saturating_sub(up));
            if let Some(why) = hangs(late, slept, silent).map(String::from).or_else(battery) {
                s.finish(&why);
            } else if start.elapsed() >= time {
                s.finish(DONE);
            } else if loads.iter().all(|l| s.lost(*l)) {
                s.finish("Nothing was left to test");
            } else if looked.elapsed() >= Duration::from_secs(1) {
                looked = Instant::now();
                let r = Reading::of(&sampler.sample(false).sys, disks::system_temp());
                s.readings.lock().unwrap_or_else(|e| e.into_inner()).push(r);
                if let Some(why) = r.danger() {
                    s.finish(&why);
                }
            }
        }
    });
    no_sleep(false);
}

/// A fixed calculation: sorting, square roots and long rows of multiplications.
fn sum() -> u64 {
    let (mut r, mut buf, mut out) = (Rng(77), [0u32; 2048], 0.0);
    (0..20).for_each(|_| out += work(&mut r, &mut buf));
    let mut v: [f32; 512] = std::array::from_fn(|i| i as f32);
    for _ in 0..4000 {
        v.iter_mut().for_each(|x| *x = *x * 0.999 + 0.5);
    }
    out.to_bits() ^ black_box(v).iter().fold(0u64, |a, x| a.rotate_left(5) ^ x.to_bits() as u64)
}

fn compute(s: &Shared, l: Load) {
    let first = sum();
    while !s.stopped() {
        s.round(l, black_box(sum()) == first);
    }
}

/// Bytes of memory that nothing uses.
pub(super) fn free_memory() -> u64 {
    let mut m = windows::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: the length field is set as the call requires.
    unsafe {
        let _ = windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut m);
    }
    m.ullAvailPhys
}

/// Writes a pattern to a part of the memory that is free, and reads it back. Each round flips every bit.
fn memory(s: &Shared, threads: usize) {
    let words = (free_memory() / 4).min(4 * GB) as usize / 8 / threads;
    std::thread::scope(|scope| {
        for t in 0..threads {
            scope.spawn(move || {
                priority(false);
                let mut v: Vec<u64> = Vec::new();
                if v.try_reserve_exact(words).is_err() {
                    return s.fail(Load::Memory, "Windows gave no memory for the test");
                }
                let mut r = Rng(t as u64 + 1);
                while !s.stopped() {
                    let seed = r.next();
                    for flip in [0, u64::MAX] {
                        let at = |i: usize| (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed ^ flip;
                        v.clear();
                        while v.len() < words {
                            if s.stopped() {
                                return;
                            }
                            let from = v.len();
                            v.extend((from..(from + (1 << 17)).min(words)).map(at));
                        }
                        let mut ok = true;
                        for (k, part) in black_box(&v).chunks(1 << 17).enumerate() {
                            if s.stopped() {
                                return;
                            }
                            ok &= part.iter().enumerate().all(|(i, x)| *x == at((k << 17) + i));
                        }
                        s.round(Load::Memory, ok);
                    }
                }
            });
        }
    });
}

fn drive(s: &Shared, paths: &Paths) -> Result<(), String> {
    use std::os::windows::fs::FileExt;
    let mut d = DiskTest::new(paths, FILE)?;
    let range = d.skip..d.skip + BLOCK;
    let want = d.raw[range.clone()].to_vec();
    let mut written: Option<Instant> = None;
    while !s.stopped() {
        let write = written.is_none_or(|w| w.elapsed() >= REWRITE);
        for i in 0..FILE / BLOCK as u64 {
            if s.stopped() {
                return Ok(());
            }
            let block = &mut d.raw[range.clone()];
            // Its number in front tells blocks apart that the drive mixed up.
            let number = i.to_le_bytes();
            if write {
                block.copy_from_slice(&want);
                block[..8].copy_from_slice(&number);
            }
            let at = i * BLOCK as u64;
            let n = if write { d.file.seek_write(block, at) } else { d.file.seek_read(block, at) };
            let n = n.map_err(|e| format!("the drive reported an error: {e}")).inspect_err(|_| {
                s.errors[Load::Disk as usize].fetch_add(1, Relaxed);
            })?;
            if !write {
                s.round(Load::Disk, n == BLOCK && block[..8] == number && block[8..] == want[8..]);
            }
        }
        if write {
            written = Some(Instant::now());
        }
    }
    Ok(())
}

/// What the readings of a test say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Average, lowest and highest.
    pub cpu_mhz: Option<(f32, f32, f32)>,
    pub cpu_c: Option<(f32, f32, f32)>,
    pub cpu_w: Option<(f32, f32, f32)>,
    pub gpu_mhz: Option<(f32, f32, f32)>,
    pub gpu_c: Option<(f32, f32, f32)>,
    pub gpu_w: Option<(f32, f32, f32)>,
    pub drive_c: Option<(f32, f32, f32)>,
    /// Percent of the time the processor and the card were held back by heat, and by power.
    pub cpu_held: (u32, u32),
    pub gpu_held: (u32, u32),
}

pub fn summary(v: &[Reading]) -> Summary {
    let all = |f: &dyn Fn(&Reading) -> Option<f32>| {
        let x: Vec<f32> = v.iter().filter_map(f).filter(|x| *x > 0.0).collect();
        let (low, high) = (x.iter().copied().reduce(f32::min)?, x.iter().copied().reduce(f32::max)?);
        Some((x.iter().sum::<f32>() / x.len() as f32, low, high))
    };
    let share = |f: &dyn Fn(&Reading) -> bool| (v.iter().filter(|r| f(r)).count() * 100 / v.len().max(1)) as u32;
    Summary {
        cpu_mhz: all(&|r| Some(r.cpu_mhz)),
        cpu_c: all(&|r| r.cpu_c),
        cpu_w: all(&|r| r.cpu_w),
        gpu_mhz: all(&|r| r.gpu_mhz),
        gpu_c: all(&|r| r.gpu_c),
        gpu_w: all(&|r| r.gpu_w),
        drive_c: all(&|r| r.drive_c),
        cpu_held: (share(&|r| r.hold == Some(Hold::Heat)), share(&|r| r.hold == Some(Hold::Power))),
        gpu_held: (share(&|r| r.gpu_reasons & HEAT != 0), share(&|r| r.gpu_reasons & HEAT == 0 && r.gpu_reasons & POWER != 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn stops_before_it_gets_dangerous() {
        let cool = Reading { cpu_c: Some(80.0), gpu_c: Some(75.0), drive_c: Some(50.0), ..Default::default() };
        assert_eq!(cool.danger(), None);
        assert_eq!(Reading::default().danger(), None, "no sensor, no guess");
        for r in [
            Reading { cpu_c: Some(98.0), ..cool },
            Reading { gpu_c: Some(90.0), ..cool },
            Reading { drive_c: Some(80.0), ..cool },
            Reading { gpu_reasons: HW_THERMAL, ..cool },
        ] {
            assert!(r.danger().is_some(), "{r:?}");
        }
        assert!(low(false, 19).is_some() && low(false, 20).is_none() && low(true, 5).is_none() && low(false, 255).is_none());
        let s = Duration::from_secs;
        assert!(hangs(s(3), s(0), s(0)).is_some() && hangs(s(0), s(0), s(21)).is_some() && hangs(s(1), s(0), s(5)).is_none());
        assert_eq!(hangs(s(60), s(59), s(60)), Some("The PC went to sleep"));
    }

    #[test]
    fn sums_up_the_readings() {
        let r = |mhz, hold, reasons| Reading { cpu_mhz: mhz, hold, gpu_reasons: reasons, ..Default::default() };
        let s = summary(&[
            r(4000.0, None, HEAT | POWER),
            r(3000.0, Some(Hold::Heat), POWER),
            r(3500.0, Some(Hold::Power), 0),
            r(3500.0, None, 0),
        ]);
        assert_eq!(s.cpu_mhz, Some((3500.0, 3000.0, 4000.0)));
        assert_eq!((s.cpu_held, s.gpu_held, s.cpu_c), ((25, 25), (25, 25), None));
        assert_eq!(summary(&[]), Summary::default());
    }

    /// The real loads for a moment each, one after the other, with the results they check.
    #[test]
    fn every_load_works_and_stops_at_once() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().into(), data: t.path().join("data") };
        for l in [Load::CpuOne, Load::Memory, Load::Disk] {
            let (tx, rx) = std::sync::mpsc::channel();
            let Ok(s) = Stress::start(vec![l], Duration::from_secs(60), &paths, move || tx.send(()).unwrap()) else { return };
            let start = Instant::now();
            while s.shared.rounds[l as usize].load(Relaxed) == 0
                && s.shared.failed.lock().unwrap().is_empty()
                && start.elapsed() < Duration::from_secs(40)
            {
                std::thread::sleep(Duration::from_millis(20));
                s.beat();
            }
            let at = Instant::now();
            s.stop();
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(at.elapsed() < Duration::from_secs(5), "{l:?} took {:?} to stop", at.elapsed());
            assert!(s.shared.complete(&[l]), "{l:?}: {:?}", s.shared.failed);
            assert_eq!((s.shared.wrong(), s.shared.ended().as_deref()), (0, Some(KEY)), "{l:?}");
        }
        assert_eq!(std::fs::read_dir(&paths.data).map_or(0, |d| d.count()), 0, "the test file is gone");
    }
}
