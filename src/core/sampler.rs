//! One reading of the whole system: totals plus every process. Runs once a second while needed.

use super::snapshot::{AppWatch, SysSample, Watch};
use crate::win::{
    battery, disks,
    gpu::{self, Nvml, Sensor},
    net,
    pdh::Query,
    power, procs,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const COUNTERS: [&str; 15] = [
    r"\Processor Information(_Total)\% Processor Time",
    r"\Processor Information(_Total)\% Processor Performance",
    r"\Processor Information(_Total)\Processor Frequency",
    r"\Processor Information(_Total)\% Performance Limit",
    r"\Processor Information(_Total)\% DPC Time",
    r"\Processor Information(_Total)\% Interrupt Time",
    r"\PhysicalDisk(*)\% Idle Time",
    r"\PhysicalDisk(_Total)\Disk Read Bytes/sec",
    r"\PhysicalDisk(_Total)\Disk Write Bytes/sec",
    r"\Memory\Pages Input/sec",
    r"\GPU Engine(*)\Utilization Percentage",
    r"\GPU Adapter Memory(*)\Dedicated Usage",
    r"\Thermal Zone Information(*)\Temperature",
    r"\Processor Information(*)\% Processor Time",
    r"\Energy Meter(*)\Power",
];

/// Only read for X-RAY and scans. Each one can be missing.
const BOARD: [&str; 14] = [
    r"\Processor Information(*)\% Performance Limit",
    r"\Processor Information(*)\Performance Limit Flags",
    r"\Processor Information(*)\Actual Frequency",
    r"\Energy Meter(*)\Power",
    r"\Memory\Free & Zero Page List Bytes",
    r"\Memory\Standby Cache Reserve Bytes",
    r"\Memory\Standby Cache Normal Priority Bytes",
    r"\Memory\Standby Cache Core Bytes",
    r"\GPU Adapter Memory(*)\Dedicated Usage",
    r"\GPU Adapter Memory(*)\Shared Usage",
    r"\GPU Process Memory(*)\Dedicated Usage",
    r"\GPU Process Memory(*)\Shared Usage",
    r"\Thermal Zone Information(*)\Throttle Reasons",
    r"\Thermal Zone Information(*)\% Passive Limit",
];

/// What the parts of the PC do, in more detail than the totals. `None` and empty lists stand for
/// numbers Windows does not have on this PC.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// Highest speed each logical processor may reach now, in percent of its rated speed.
    pub limits: Vec<f32>,
    /// Windows' reasons for a limit. Microsoft does not say what the bits mean.
    pub flags: Vec<u32>,
    pub mhz: Vec<f32>,
    /// Watts of the whole processor, and of its parts by name.
    pub cpu_w: Option<f32>,
    pub rails: Vec<(String, f32)>,
    /// Memory that holds nothing, and memory that only holds copies of files.
    pub free: Option<u64>,
    pub cache: Option<u64>,
    /// Use of each kind of engine in percent, by graphics chip.
    pub engines: Vec<(u64, String, f32)>,
    /// Memory in use by graphics chip: its own, and borrowed from the PC.
    pub vram: Vec<(u64, u64, u64)>,
    /// Memory each process borrowed from the PC for the dedicated card.
    pub spill: HashMap<u32, u64>,
    /// Revolutions a minute of the graphics card's fan.
    pub fan_rpm: Option<u32>,
    /// A thermal zone slows devices down: because of heat, and because of electrical current.
    pub zone: (bool, bool),
    pub battery: Option<Power>,
    /// Degrees Celsius of the system drive and the battery, where they tell.
    pub drive_c: Option<f32>,
    pub battery_c: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power {
    pub pct: u8,
    pub plugged: bool,
    /// Milliwatts into the battery, negative while it empties.
    pub rate_mw: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct ProcRow {
    pub pid: u32,
    pub parent: u32,
    pub created: i64,
    /// The app it belongs to: the program's own description, or its file name.
    pub app: String,
    pub exe: String,
    pub path: String,
    pub cpu: f32,
    pub mem: u64,
    pub gpu: f32,
    /// Only the engine that draws: playing a video does not count here.
    pub gpu_3d: f32,
    pub gpu_luid: u64,
    /// Its busiest engine, such as "3D" or "VideoDecode".
    pub engine: String,
    pub disk_bps: f32,
    /// The part of it that is written.
    pub write_bps: f32,
    pub net_bps: f32,
    /// Open connections and sockets to other machines.
    pub conns: u32,
    pub eco: bool,
    pub title: Option<String>,
    /// Graphics memory: the card's own, and borrowed from the PC. Only with `Board`.
    pub vram: (u64, u64),
    /// Memory it borrowed from the PC for the dedicated card.
    pub spill: u64,
    /// Where its busy threads are meant to run: (logical processor, percent of one processor).
    /// Only with `Board`.
    pub cores: Vec<(usize, f32)>,
    /// Its busiest thread, in the same form.
    pub thread: Option<(usize, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// The graphics chip `sys.card` is about.
    pub card: u64,
    pub sys: SysSample,
    /// Use of each logical processor in percent.
    pub cores: Vec<f32>,
    pub down_bps: f32,
    pub up_bps: f32,
    /// Free bytes on the Windows drive.
    pub free: u64,
    pub uptime_s: u64,
    /// The process whose window has the keyboard.
    pub focus: u32,
    pub procs: Vec<ProcRow>,
    pub board: Option<Board>,
}

/// Processor time in 100 ns, and bytes read, written and moved elsewhere, since a process started.
pub type Work = [u64; 4];

struct Known {
    app: String,
    path: String,
    eco: bool,
}

pub struct Sampler {
    q: Option<Query>,
    nvml: Option<Nvml>,
    nvml_tried: bool,
    sensor: Option<Sensor>,
    /// Counters for `Board`, open only while somebody wants them.
    board: Option<Query>,
    /// Processor time of every thread at the last `Board`.
    threads: HashMap<u32, u64>,
    /// When they were read.
    threaded: Instant,
    /// Degrees of the system drive and the battery, read every ten seconds.
    slow: (Option<f32>, Option<f32>),
    /// Watts out of the battery, while the PC runs on it.
    drain: Option<f32>,
    battery: Option<Power>,
    prev: HashMap<(u32, i64), Work>,
    known: HashMap<(u32, i64), Known>,
    names: HashMap<String, String>,
    last: Instant,
    last_net: Vec<(u64, u64, u64, u64)>,
    /// The dedicated graphics card, or the only chip.
    card: u64,
    deep: bool,
    cores: f32,
    ticks: u32,
    /// When the processes were listed.
    listed: Instant,
}

/// `luid_0x00000000_0x0000D1F4_...` to the number of the graphics chip.
pub fn parse_luid(s: &str) -> Option<u64> {
    let mut p = s.split('_').skip_while(|p| !p.eq_ignore_ascii_case("luid")).skip(1);
    let mut hex = || u64::from_str_radix(p.next()?.trim_start_matches("0x"), 16).ok();
    Some(hex()? << 32 | hex()?)
}

fn parse_pid(s: &str) -> Option<u32> {
    s.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

/// `pid_1234_luid_0x00000000_0x0000D1F4_phys_0_eng_0_engtype_3D` to (pid, luid, engine, its kind).
pub fn parse_engine(s: &str) -> Option<(u32, u64, &str, &str)> {
    let (id, kind) = s.split_once("_engtype_")?;
    Some((parse_pid(id)?, parse_luid(id)?, &id[id.find("phys_")?..], kind))
}

/// Processor instances are called "0,5" (group, number), with totals in between.
pub fn per_core(all: Vec<(String, f64)>) -> Vec<f32> {
    let mut v: Vec<((u32, u32), f32)> = all
        .into_iter()
        .filter_map(|(n, x)| {
            let (g, i) = n.split_once(',')?;
            Some(((g.parse().ok()?, i.parse().ok()?), x as f32))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

impl Sampler {
    /// `deep` also loads NVIDIA's library for its throttle reasons. That costs 20 MB for as long
    /// as the program runs, so only scans ask for it.
    pub fn new(deep: bool) -> Self {
        let gpus = gpu::list();
        let card = gpus.iter().find(|g| g.dedicated).or(gpus.first());
        let q = Query::new(&COUNTERS);
        if let Some(q) = &q {
            q.collect();
        }
        let mut s = Sampler {
            q,
            nvml: None,
            nvml_tried: false,
            sensor: card.and_then(|g| Sensor::open(g.luid)),
            board: None,
            threads: HashMap::new(),
            threaded: Instant::now(),
            battery: None,
            drain: None,
            slow: (None, None),
            prev: HashMap::new(),
            known: HashMap::new(),
            names: HashMap::new(),
            last: Instant::now(),
            last_net: net::totals(),
            card: card.map_or(0, |g| g.luid),
            deep,
            cores: procs::processors() as f32,
            ticks: 0,
            listed: Instant::now(),
        };
        s.listed = Instant::now();
        s.prev = procs::list(false).iter().map(|p| ((p.pid, p.created), p.work())).collect();
        s
    }

    /// The detailed readings, and graphics memory by process.
    #[allow(clippy::type_complexity)]
    fn board(&mut self, engines: &[(u64, String, f32)]) -> Option<(Board, HashMap<u32, (u64, u64)>)> {
        let fresh = self.board.is_none();
        if fresh {
            // Speeds need two readings. Waiting a moment is better than a second without numbers.
            self.board = Query::new(&BOARD);
            self.board.as_ref()?.collect();
            self.threads = procs::list(true).into_iter().flat_map(|p| p.threads).map(|t| (t.id, t.time)).collect();
            self.threaded = Instant::now();
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        if fresh || self.ticks.is_multiple_of(10) {
            self.slow = (disks::system_temp(), battery::temperature());
        }
        if self.battery.is_none() || self.ticks.is_multiple_of(10) {
            let s = power::status();
            let none = s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100;
            self.battery = (!none).then(|| Power {
                pct: s.BatteryLifePercent,
                plugged: s.ACLineStatus == 1,
                rate_mw: battery::read().and_then(|b| b.1),
            });
        }
        let q = self.board.as_ref()?;
        q.collect();
        let sum = |i: &[usize]| i.iter().map(|i| q.value(*i).map(|v| v as u64)).sum::<Option<u64>>();
        let rails: Vec<(String, f32)> = q.array(3).into_iter().map(|(n, mw)| (n, mw as f32 / 1000.0)).collect();
        // A zone at its full limit slows nothing down, whatever its reason says.
        let limits: HashMap<String, f64> = q.array(13).into_iter().collect();
        let slowed = |n: &String| limits.get(n).is_some_and(|l| *l > 0.0 && *l < 100.0);
        let reasons = q.array(12).iter().filter(|x| slowed(&x.0)).fold(0, |a, x| a | x.1 as u32);
        let shared: HashMap<String, f64> = q.array(9).into_iter().collect();
        let mut vram: Vec<(u64, u64, u64)> = Vec::new();
        for (n, own) in q.array(8) {
            let Some(luid) = parse_luid(&n) else { continue };
            let more = shared.get(&n).copied().unwrap_or(0.0) as u64;
            match vram.iter_mut().find(|v| v.0 == luid) {
                Some(v) => (v.1, v.2) = (v.1 + own as u64, v.2 + more),
                None => vram.push((luid, own as u64, more)),
            }
        }
        let mut by_pid: HashMap<u32, (u64, u64)> = HashMap::new();
        // Programs on the built-in chip have memory of their own there, which is not the card's.
        for (n, x) in q.array(10).into_iter().filter(|x| parse_luid(&x.0) == Some(self.card)) {
            parse_pid(&n).into_iter().for_each(|p| by_pid.entry(p).or_default().0 += x as u64);
        }
        let mut spill: HashMap<u32, u64> = HashMap::new();
        for (n, x) in q.array(11) {
            let Some(p) = parse_pid(&n) else { continue };
            by_pid.entry(p).or_default().1 += x as u64;
            if parse_luid(&n) == Some(self.card) {
                *spill.entry(p).or_default() += x as u64;
            }
        }
        let b = Board {
            limits: per_core(q.array(0)),
            flags: per_core(q.array(1)).into_iter().map(|f| f as u32).collect(),
            mhz: per_core(q.array(2)),
            cpu_w: package_watts(&rails),
            rails,
            free: sum(&[4]),
            cache: sum(&[5, 6, 7]),
            engines: engines.to_vec(),
            vram,
            spill,
            // On battery, asking would wake a sleeping card.
            fan_rpm: self.sensor.as_ref().filter(|_| power::status().ACLineStatus != 0).and_then(Sensor::fan),
            zone: (reasons & 1 != 0, reasons & 2 != 0),
            battery: self.battery,
            drive_c: self.slow.0,
            battery_c: self.slow.1,
        };
        Some((b, by_pid))
    }

    /// Readings from the card itself. Skipped on battery while it is idle, because asking would wake it.
    fn card(&mut self, s: &mut SysSample, detail: bool) {
        if power::status().ACLineStatus == 0 && s.card <= 2.0 {
            return;
        }
        if let Some(x) = &self.sensor {
            (s.gpu_temp, s.gpu_power) = x.read();
            s.gpu_clock = x.clock();
        }
        // Opening NVIDIA's library costs memory, so only X-RAY and measurements do it.
        if !self.nvml_tried && (detail || self.deep) {
            self.nvml_tried = true;
            self.nvml = Nvml::load();
        }
        s.nvidia = self.nvml.as_ref().map(Nvml::read);
    }

    /// `detail` also reads what `Board` holds.
    pub fn sample(&mut self, detail: bool) -> Sample {
        let dt = self.last.elapsed().as_secs_f32().max(0.05);
        self.last = Instant::now();
        let mut s = SysSample::default();
        // Per process: its busiest engine, the adapter that is on, its 3D use, and the engine's kind.
        let mut by_pid: HashMap<u32, (f32, u64, f32, String)> = HashMap::new();
        let mut kinds: Vec<(u64, String, f32)> = Vec::new();
        let mut cores = vec![];
        if let Some(q) = &self.q {
            q.collect();
            let v = |i| q.value(i).unwrap_or(0.0) as f32;
            s.cpu = v(0).clamp(0.0, 100.0);
            s.perf_pct = q.value(1).map(|x| x as f32).filter(|x| *x > 0.0);
            s.mhz = v(2) * s.perf_pct.map_or(1.0, |p| p / 100.0);
            cores = per_core(q.array(13)).into_iter().map(|v| v.clamp(0.0, 100.0)).collect();
            s.blind = q.value(0).is_none();
            s.limit_pct = q.value(3).unwrap_or(100.0) as f32;
            s.dpc = v(4);
            s.interrupt = v(5);
            // The busiest drive. The average over all drives would hide one that is full of work.
            let idle = q.array(6).iter().filter(|x| x.0 != "_Total").map(|x| x.1 as f32).fold(100.0f32, f32::min);
            s.disk = (100.0 - idle).clamp(0.0, 100.0);
            (s.read_bps, s.write_bps) = (v(7), v(8));
            s.pages_in = v(9);
            let all = q.array(10);
            let mut engines: HashMap<(u64, &str), (f32, &str)> = HashMap::new();
            for (name, pct) in &all {
                let pct = *pct as f32;
                let Some((pid, luid, eng, kind)) = parse_engine(name) else { continue };
                if pct <= 0.0 && !detail {
                    continue;
                }
                let e = engines.entry((luid, eng)).or_insert((0.0, kind));
                e.0 += pct;
                if pct <= 0.0 {
                    continue;
                }
                let e = by_pid.entry(pid).or_default();
                // Like Task Manager: an app's use is its busiest engine.
                if pct > e.0 {
                    (e.0, e.1, e.3) = (pct, luid, kind.to_string());
                }
                if kind == "3D" {
                    e.2 = e.2.max(pct);
                }
            }
            s.gpu = engines.values().fold(0.0f32, |a, b| a.max(b.0)).min(100.0);
            let mine = engines.iter().filter(|e| e.0.0 == self.card);
            let most = |all: &mut dyn Iterator<Item = f32>| all.fold(0.0f32, f32::max).min(100.0);
            s.card = most(&mut mine.clone().map(|e| e.1.0));
            s.card_3d = most(&mut mine.filter(|e| draws(e.1.1)).map(|e| e.1.0));
            // A chip can have several engines of one kind. The busiest one counts.
            for ((luid, _), (pct, kind)) in engines.into_iter().filter(|_| detail) {
                match kinds.iter_mut().find(|k| k.0 == luid && k.1 == kind) {
                    Some(k) => k.2 = k.2.max(pct.min(100.0)),
                    None => kinds.push((luid, kind.to_string(), pct.min(100.0))),
                }
            }
            kinds.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            s.vram_used = q.array(11).iter().filter(|x| parse_luid(&x.0) == Some(self.card)).map(|x| x.1 as u64).sum();
            // Thermal zones report whole kelvins; some firmware reports a fixed dummy value.
            let hottest = q.array(12).iter().map(|x| x.1 as f32 - 273.15).fold(0.0f32, f32::max);
            let rails: Vec<(String, f32)> = q.array(14).into_iter().map(|(n, mw)| (n, mw as f32 / 1000.0)).collect();
            s.cpu_w = package_watts(&rails);
            s.temp_c = (30.0..115.0).contains(&hottest).then_some(hottest);
        } else {
            s.blind = true;
        }
        let now = net::totals();
        let (down, up) = moved(&self.last_net, &now);
        let (down_bps, up_bps) = (down as f32 / dt, up as f32 / dt);
        let link = now.iter().map(|a| a.3).max().unwrap_or(0);
        s.net_bps = down_bps + up_bps;
        self.last_net = now;
        s.net = if link > 0 { (s.net_bps * 8.0 / link as f32 * 100.0).min(100.0) } else { 0.0 };
        self.card(&mut s, detail);
        (s.mem_used, s.commit) = memory();
        // Opening the battery takes a moment, so a watch asks every ten seconds.
        if self.deep && self.ticks.is_multiple_of(10) {
            s.rate_mw = battery::read().and_then(|b| b.1);
        }
        if power::status().ACLineStatus != 0 {
            self.drain = None;
        } else if self.drain.is_none() || self.ticks.is_multiple_of(10) {
            self.drain = battery::read().and_then(|b| b.1).filter(|r| *r < -500).map(|r| r.unsigned_abs() as f32 / 1000.0);
        }
        s.battery_w = self.drain;
        if !detail {
            (self.board, self.battery) = (None, None);
        }
        let (board, vram) = detail.then(|| self.board(&kinds)).flatten().unzip();
        let vram = vram.unwrap_or_default();
        if let Some(b) = &board {
            let low = b.limits.iter().copied().filter(|l| *l > 0.0);
            s.limited = low.clone().filter(|l| *l < 97.0).count() as u16;
            s.limit_low = low.reduce(f32::min);
            s.limit_flags = b.flags.iter().fold(0, |a, f| a | f);
            s.vram_shared = b.vram.iter().find(|v| v.0 == self.card).map_or(0, |v| v.2);
            (s.zone, s.timer) = (b.zone, procs::timer());
            let top = cores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
            s.top_core = top.map_or((0.0, 0), |(i, v)| (*v, i as u16));
        }

        let online = net::connections();
        let titles = procs::window_titles();
        // Loading a driver library above can take a while, so this has its own clock.
        let dt = self.listed.elapsed().as_secs_f32().max(0.05);
        self.listed = Instant::now();
        let list = procs::list(detail);
        let since = self.threaded.elapsed().as_secs_f32().max(0.05);
        self.threaded = Instant::now();
        let old = if detail { std::mem::take(&mut self.threads) } else { HashMap::new() };
        self.ticks += 1;
        let refresh = self.ticks % 10 == 1;
        let mut out = Vec::with_capacity(list.len());
        let mut prev = HashMap::with_capacity(list.len());
        for p in list {
            let key = (p.pid, p.created);
            let now = p.work();
            let (cpu, [read_bps, write_bps, other_bps]) = rates(&self.prev, key, now, dt, self.cores);
            let threads: Vec<(u32, u64)> = p.threads.iter().map(|t| (t.id, t.time)).collect();
            let busy = busy_threads(&old, &threads, since);
            let thread = busy.first().and_then(|(id, pct)| Some((procs::ideal_core(*id)?, *pct)));
            let mut runs: Vec<(usize, f32)> = Vec::new();
            for (core, pct) in busy.into_iter().filter_map(|(id, pct)| Some((procs::ideal_core(id)?, pct))) {
                match runs.iter_mut().find(|r| r.0 == core) {
                    Some(r) => r.1 += pct,
                    None => runs.push((core, pct)),
                }
            }
            self.threads.extend(threads);
            prev.insert(key, now);
            if p.name == "Memory Compression" {
                s.compressed = p.mem;
            }
            let names = &mut self.names;
            let k = self.known.entry(key).or_insert_with(|| {
                let path = procs::path(p.pid).unwrap_or_default();
                let app = if let Some(n) = windows_name(&p.name, &path) {
                    n.to_string()
                } else if path.is_empty() {
                    p.name.trim_end_matches(".exe").to_string()
                } else {
                    names.entry(path.clone()).or_insert_with(|| app_name(&path, &p.name)).clone()
                };
                Known { app, path, eco: procs::eco(p.pid) }
            });
            if refresh {
                k.eco = procs::eco(p.pid);
            }
            let gpu = by_pid.remove(&p.pid).unwrap_or_default();
            let conns = online.get(&p.pid).copied().unwrap_or(0);
            out.push(ProcRow {
                pid: p.pid,
                parent: p.parent,
                created: p.created,
                app: k.app.clone(),
                path: k.path.clone(),
                cpu,
                mem: p.mem,
                gpu: gpu.0.min(100.0),
                gpu_3d: gpu.2.min(100.0),
                gpu_luid: gpu.1,
                engine: gpu.3,
                disk_bps: read_bps + write_bps,
                write_bps,
                net_bps: if conns > 0 { other_bps } else { 0.0 },
                conns,
                eco: k.eco,
                vram: vram.get(&p.pid).copied().unwrap_or_default(),
                spill: board.as_ref().and_then(|b| b.spill.get(&p.pid)).copied().unwrap_or(0),
                cores: runs,
                thread,
                title: titles.get(&p.pid).cloned(),
                exe: p.name,
            });
        }
        self.known.retain(|k, _| prev.contains_key(k));
        self.prev = prev;
        let system = std::env::var("SystemDrive").unwrap_or("C:".into()) + "\\";
        let free = crate::win::disks::space(&system).map_or(0, |x| x.0);
        // SAFETY: no arguments.
        let uptime_s = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
        Sample { card: self.card, focus: procs::focused(), sys: s, cores, down_bps, up_bps, free, uptime_s, procs: out, board }
    }
}

/// Whether an engine of a graphics chip draws or computes, and does not play video or copy.
fn draws(kind: &str) -> bool {
    let k = kind.to_lowercase();
    k == "3d" || k.contains("compute") || k.contains("cuda")
}

/// Watts of all processor packages. The other meters are parts of these, or parts of the PC.
pub fn package_watts(rails: &[(String, f32)]) -> Option<f32> {
    let v: Vec<f32> = rails.iter().filter(|r| r.0.to_uppercase().ends_with("_PKG")).map(|r| r.1).collect();
    (!v.is_empty()).then(|| v.iter().sum())
}

/// The threads that worked since the last reading, in percent of one processor, busiest first.
/// Asking where a thread runs costs a call each, so only the busiest count.
fn busy_threads(old: &HashMap<u32, u64>, now: &[(u32, u64)], dt: f32) -> Vec<(u32, f32)> {
    let used = |(id, t): &(u32, u64)| Some((*id, t.saturating_sub(*old.get(id)?) as f32 / 1e5 / dt));
    let mut v: Vec<(u32, f32)> = now.iter().filter_map(used).filter(|t| t.1 >= 1.0).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.truncate(16);
    v
}

/// What a process did since the last reading: percent of the processor, and bytes read, written and
/// moved elsewhere a second. The start time is part of the key, because Windows gives the number of
/// an ended process to a new one.
fn rates(prev: &HashMap<(u32, i64), Work>, key: (u32, i64), now: Work, dt: f32, cores: f32) -> (f32, [f32; 3]) {
    // A process that was not there last time did all its work since then.
    let old = prev.get(&key).copied().unwrap_or_default();
    let more = |i: usize| now[i].saturating_sub(old[i]) as f32;
    ((more(0) / 1e5 / dt / cores).min(100.0), [1, 2, 3].map(|i| more(i) / dt))
}

/// What a program is called on the screen, by one of its processes.
pub fn display_name(pid: u32, exe: &str) -> String {
    let path = procs::path(pid).unwrap_or_default();
    match windows_name(exe, &path) {
        Some(n) => n.into(),
        None if path.is_empty() => exe.trim_end_matches(".exe").into(),
        None => app_name(&path, exe),
    }
}

fn app_name(path: &str, exe: &str) -> String {
    let d = procs::describe(path).0;
    // Some programs put a whole sentence or nothing useful in their description.
    if d.is_empty() || d.chars().count() > 48 { exe.trim_end_matches(".exe").to_string() } else { d }
}

/// Windows does not let normal users read these programs' own descriptions, and gives
/// administrators one in the language of the PC. Triage always uses the same names.
const PROTECTED: [(&str, &str); 15] = [
    ("dwm.exe", "Desktop Window Manager"),
    ("msmpeng.exe", "Microsoft Defender"),
    ("nissrv.exe", "Microsoft Defender"),
    ("mpdefendercoreservice.exe", "Microsoft Defender"),
    ("securityhealthservice.exe", "Windows Security"),
    ("system", "Windows"),
    ("registry", "Windows"),
    ("secure system", "Windows"),
    ("memory compression", "Memory compression"),
    ("csrss.exe", "Windows"),
    ("smss.exe", "Windows"),
    ("wininit.exe", "Windows"),
    ("services.exe", "Windows"),
    ("lsaiso.exe", "Windows"),
    ("svchost.exe", "Windows services"),
];

/// The fixed name of a protected program. Another program with the same file name does not get it.
fn windows_name(exe: &str, path: &str) -> Option<&'static str> {
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase() + "\\";
    let p = path.to_lowercase();
    let real = p.is_empty() || p.starts_with(&windows) || p.contains(r"\microsoft\windows defender\");
    PROTECTED.iter().find(|x| real && x.0.eq_ignore_ascii_case(exe)).map(|x| x.1)
}

/// Parts of Windows itself: nothing a user could or should close.
pub fn part_of_windows(app: &str) -> bool {
    matches!(app, "Windows" | "Desktop Window Manager" | "Memory compression")
}

fn performance() -> windows::Win32::System::ProcessStatus::PERFORMANCE_INFORMATION {
    use windows::Win32::System::ProcessStatus::*;
    let mut i = PERFORMANCE_INFORMATION::default();
    // SAFETY: `i` is passed with its own size.
    unsafe {
        let _ = GetPerformanceInfo(&mut i, size_of::<PERFORMANCE_INFORMATION>() as u32);
    }
    i
}

/// Physical memory in bytes: in use, in Windows' own cache, and all of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ram {
    pub used: u64,
    pub cache: u64,
    pub total: u64,
}

pub fn ram() -> Ram {
    let i = performance();
    let page = i.PageSize as u64;
    let used = i.PhysicalTotal.saturating_sub(i.PhysicalAvailable) as u64;
    Ram { used: used * page, cache: i.SystemCache as u64 * page, total: i.PhysicalTotal as u64 * page }
}

/// (physical memory in use, committed memory) in bytes.
pub fn memory() -> (u64, u64) {
    let i = performance();
    let page = i.PageSize as u64;
    ((i.PhysicalTotal - i.PhysicalAvailable) as u64 * page, i.CommitTotal as u64 * page)
}

/// Processes of one app, added up.
#[derive(Clone, Debug, Default)]
pub struct AppRow {
    pub name: String,
    pub path: String,
    pub procs: Vec<ProcRow>,
    pub cpu: f32,
    pub mem: u64,
    pub gpu: f32,
    pub gpu_3d: f32,
    pub disk_bps: f32,
    pub write_bps: f32,
    pub net_bps: f32,
    pub conns: u32,
    pub vram: (u64, u64),
}

impl AppRow {
    /// Percent of one processor by logical processor, for all its processes.
    pub fn cores(&self) -> HashMap<usize, f32> {
        let mut m = HashMap::new();
        self.procs.iter().flat_map(|p| &p.cores).for_each(|c| *m.entry(c.0).or_default() += c.1);
        m
    }

    /// Its busiest thread: (logical processor it prefers, percent of one processor).
    pub fn thread(&self) -> Option<(usize, f32)> {
        self.procs.iter().filter_map(|p| p.thread).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The graphics chip it draws on.
    pub fn chip(&self) -> u64 {
        self.procs.iter().max_by(|a, b| a.gpu_3d.total_cmp(&b.gpu_3d)).map_or(0, |p| p.gpu_luid)
    }

    /// The engine of the graphics chip it uses most.
    pub fn engine(&self) -> &str {
        self.procs.iter().max_by(|a, b| a.gpu.total_cmp(&b.gpu)).map_or("", |p| &p.engine)
    }
}

pub fn group(procs: &[ProcRow]) -> Vec<AppRow> {
    let mut map: HashMap<&str, AppRow> = HashMap::new();
    for p in procs {
        let a = map.entry(&p.app).or_insert_with(|| AppRow { name: p.app.clone(), ..Default::default() });
        if a.path.is_empty() {
            a.path = p.path.clone();
        }
        a.cpu += p.cpu;
        a.mem += p.mem;
        a.gpu = (a.gpu + p.gpu).min(100.0);
        a.gpu_3d = (a.gpu_3d + p.gpu_3d).min(100.0);
        a.disk_bps += p.disk_bps;
        a.write_bps += p.write_bps;
        a.net_bps += p.net_bps;
        a.conns += p.conns;
        (a.vram.0, a.vram.1) = (a.vram.0 + p.vram.0, a.vram.1 + p.vram.1);
        a.procs.push(p.clone());
    }
    let mut v: Vec<AppRow> = map.into_values().collect();
    for a in &mut v {
        a.procs.sort_by_key(|p| std::cmp::Reverse(p.mem));
    }
    v.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.name.cmp(&b.name)));
    v
}

/// Processes with a window, and everything they started. Explorer starts what opens with Windows as
/// well, so it does not count.
fn started_by_user(procs: &[ProcRow]) -> HashSet<u32> {
    let by_pid: HashMap<u32, &ProcRow> = procs.iter().map(|p| (p.pid, p)).collect();
    let mine = |p: &ProcRow| {
        let mut p = p;
        // Deep enough for a shell in an editor in a launcher, and it always ends.
        for _ in 0..8 {
            if p.title.is_some() && !p.exe.eq_ignore_ascii_case("explorer.exe") {
                return true;
            }
            match by_pid.get(&p.parent) {
                // The number of an ended parent may belong to a newer process now.
                Some(up) if up.created <= p.created && up.pid != p.pid => p = up,
                _ => return false,
            }
        }
        false
    };
    procs.iter().filter(|p| mine(p)).map(|p| p.pid).collect()
}

/// Bytes received and sent since `old`, counting only adapters that were there both times: a new
/// connection brings its whole history with it.
pub fn moved(old: &[(u64, u64, u64, u64)], new: &[(u64, u64, u64, u64)]) -> (u64, u64) {
    new.iter()
        .filter_map(|n| old.iter().find(|o| o.0 == n.0).map(|o| (n.1.saturating_sub(o.1), n.2.saturating_sub(o.2))))
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
}

/// Builds the watch result from samples, one second at a time.
#[derive(Default)]
pub struct Watcher {
    pub watch: Watch,
    apps: HashMap<String, AppWatch>,
}

impl Watcher {
    pub fn add(&mut self, s: &Sample) {
        let n = self.watch.samples.len() as f32;
        let mut seen = HashSet::new();
        let yours = started_by_user(&s.procs);
        for a in group(&s.procs) {
            seen.insert(a.name.clone());
            let w = self.apps.entry(a.name.clone()).or_insert_with(|| AppWatch {
                name: a.name.clone(),
                path: a.path.clone(),
                // One number per second of the watch: an app that came later had nothing before.
                mem: vec![0; n as usize],
                ..Default::default()
            });
            let avg = |old: f32, new: f32| (old * n + new) / (n + 1.0);
            w.procs = a.procs.len() as u32;
            (w.cpu, w.gpu, w.gpu_3d) = (avg(w.cpu, a.cpu), avg(w.gpu, a.gpu), avg(w.gpu_3d, a.gpu_3d));
            (w.disk_bps, w.net_bps) = (avg(w.disk_bps, a.disk_bps), avg(w.net_bps, a.net_bps));
            w.cpu_peak = w.cpu_peak.max(a.cpu);
            w.mem.push(a.mem);
            // Browsers slow down single helpers on purpose. Only a whole program counts.
            w.eco |= a.procs.iter().all(|p| p.eco);
            w.yours |= a.procs.iter().any(|p| yours.contains(&p.pid));
            let spill: u64 = a.procs.iter().map(|p| p.spill).sum();
            w.vram = (w.vram.0.max(a.vram.0), w.vram.1.max(spill));
            for (core, pct) in a.cores() {
                if w.cores.len() <= core {
                    w.cores.resize(core + 1, 0.0);
                }
                // Turned into an average at the end.
                w.cores[core] += pct;
            }
            w.windowed |= a.procs.iter().any(|p| p.title.is_some());
            w.focused |= a.procs.iter().any(|p| p.pid == s.focus);
            if let Some(p) = a.procs.iter().max_by(|x, y| x.gpu.total_cmp(&y.gpu)).filter(|p| p.gpu > 0.5) {
                w.gpu_luid = p.gpu_luid;
            }
        }
        // Apps that closed still count, with zero use from now on.
        for w in self.apps.values_mut().filter(|w| !seen.contains(&w.name)) {
            for v in [&mut w.cpu, &mut w.gpu, &mut w.gpu_3d, &mut w.disk_bps, &mut w.net_bps] {
                *v = *v * n / (n + 1.0);
            }
            w.mem.push(0);
        }
        self.watch.samples.push(s.sys.clone());
        self.watch.seconds += 1;
    }

    pub fn finish(mut self) -> Watch {
        let n = self.watch.samples.len().max(1) as f32;
        self.apps.values_mut().flat_map(|a| &mut a.cores).for_each(|c| *c /= n);
        self.watch.apps = self.apps.into_values().collect();
        self.watch.apps.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        self.watch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_follow_a_process_and_not_its_number() {
        let prev = HashMap::from([((7, 100), [10_000_000, 1000, 0, 500])]);
        // One second of work in one second on four cores is a quarter.
        assert_eq!(rates(&prev, (7, 100), [20_000_000, 3000, 10, 500], 1.0, 4.0), (25.0, [2000.0, 10.0, 0.0]));
        // The same number with another start time is a new process.
        assert_eq!(rates(&prev, (7, 200), [10_000_000, 400, 0, 0], 2.0, 1.0), (50.0, [200.0, 0.0, 0.0]));
        // Counters that fall count as nothing.
        assert_eq!(rates(&prev, (7, 100), [0; 4], 1.0, 1.0), (0.0, [0.0; 3]));
        let old = HashMap::from([(1, 0), (2, 5_000_000)]);
        // Half a second of work in one second. A thread without an old reading says nothing yet.
        assert_eq!(busy_threads(&old, &[(1, 5_000_000), (2, 5_000_000), (3, 9_000_000)], 1.0), [(1, 50.0)]);
    }

    #[test]
    fn parses_gpu_engine_names() {
        let e = parse_engine("pid_42_luid_0x00000001_0x0000D1F4_phys_0_eng_3_engtype_3D").unwrap();
        assert_eq!(e, (42, 0x1_0000_D1F4, "phys_0_eng_3", "3D"));
        assert!(parse_engine("_Total").is_none());
        assert_eq!(parse_luid("luid_0x00000000_0x0000ABCD_phys_0"), Some(0xABCD));
        let rails = [("RAPL_Package0_PKG", 38.0), ("RAPL_Package0_PP0", 30.0), ("_Total", 68.0)].map(|r| (r.0.to_string(), r.1));
        assert_eq!((package_watts(&rails), package_watts(&rails[1..])), (Some(38.0), None));
        let c = [("0,10", 3.0), ("0,_Total", 9.0), ("0,2", 1.0), ("_Total", 9.0), ("1,0", 4.0)];
        assert_eq!(per_core(c.map(|(n, v)| (n.into(), v)).into()), [1.0, 3.0, 4.0]);
        assert_eq!((windows_name("MsMpEng.exe", ""), windows_name("foo.exe", "")), (Some("Microsoft Defender"), None));
        let real = std::env::var("SystemRoot").unwrap() + r"\System32\dwm.exe";
        assert_eq!(windows_name("dwm.exe", &real), Some("Desktop Window Manager"), "also when its path is readable");
        assert_eq!(windows_name("dwm.exe", r"C:\Temp\dwm.exe"), None, "only borrows the name");
    }

    fn row(app: &str, cpu: f32, mem: u64) -> ProcRow {
        ProcRow { app: app.into(), cpu, mem, ..Default::default() }
    }

    #[test]
    fn groups_by_app() {
        let g = group(&[row("A", 1.0, 5), row("B", 9.0, 7), row("A", 2.0, 6)]);
        assert_eq!((g[0].name.as_str(), g[0].procs.len(), g[0].mem, g[0].cpu), ("A", 2, 11, 3.0));
    }

    #[test]
    fn watch_averages_include_quiet_seconds() {
        let mut w = Watcher::default();
        w.add(&Sample { procs: vec![row("A", 10.0, 5)], ..Default::default() });
        w.add(&Sample::default());
        w.add(&Sample { procs: vec![row("A", 2.0, 9), row("B", 3.0, 1)], ..Default::default() });
        let r = w.finish();
        let get = |n: &str| r.apps.iter().find(|a| a.name == n).unwrap().clone();
        assert_eq!((get("A").cpu, get("A").cpu_peak, get("B").cpu), (4.0, 10.0, 1.0));
        assert_eq!((get("A").mem, r.seconds), (vec![5, 0, 9], 3));
        assert_eq!(get("B").mem, [0, 0, 1]);
    }

    #[test]
    fn children_of_a_window_are_yours() {
        let p = |pid, parent, exe: &str, title: Option<&str>| ProcRow {
            pid,
            parent,
            created: pid as i64,
            exe: exe.into(),
            app: exe.into(),
            title: title.map(Into::into),
            cores: vec![(1, 50.0)],
            ..Default::default()
        };
        let all = [
            p(1, 0, "explorer.exe", Some("Documents")),
            p(2, 1, "updater.exe", None),
            p(3, 1, "editor.exe", Some("notes")),
            p(4, 3, "shell.exe", None),
            p(5, 4, "build.exe", None),
            // Its parent has ended, and the number now belongs to a newer program.
            p(6, 9, "late.exe", None),
            p(9, 1, "new.exe", Some("x")),
        ];
        assert_eq!(started_by_user(&all), HashSet::from([3, 4, 5, 9]));
        let mut w = Watcher::default();
        w.add(&Sample { procs: all.to_vec(), ..Default::default() });
        w.add(&Sample::default());
        let r = w.finish();
        assert!(r.apps.iter().find(|a| a.name == "build.exe").unwrap().cores == [0.0, 25.0]);
        assert!(r.background().all(|a| ["updater.exe", "late.exe"].contains(&a.name.as_str())));
    }

    #[test]
    fn a_new_adapter_is_not_traffic() {
        let old = [(1, 100, 10, 0)];
        assert_eq!(moved(&old, &[(1, 150, 15, 0), (2, 9_000_000, 7_000_000, 0)]), (50, 5));
        assert_eq!(moved(&old, &[]), (0, 0));
    }

    #[test]
    fn samples_the_real_system() {
        let mut s = Sampler::new(false);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let x = s.sample(false);
        assert!(x.board.is_none());
        // With details nothing may fail, whatever this PC can report.
        let b = s.sample(true).board.unwrap();
        assert!(b.limits.len() == b.flags.len() && b.cpu_w.is_none_or(|w| (0.0..2000.0).contains(&w)));
        assert!(x.sys.mem_used > 0 && x.procs.len() > 5);
        assert!((0.0..=100.0).contains(&x.sys.cpu));
        assert!(x.cores.is_empty() || x.cores.len() >= std::thread::available_parallelism().unwrap().get());
    }
}
