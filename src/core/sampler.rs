//! One reading of the whole system: totals plus every process. Runs once a second while needed.

use super::snapshot::{AppWatch, SysSample, Watch};
use crate::win::{
    gpu::{self, Nvml, Sensor},
    net,
    pdh::Query,
    power, procs,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const COUNTERS: [&str; 14] = [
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
];

#[derive(Clone, Debug, Default)]
pub struct ProcRow {
    pub pid: u32,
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
    pub disk_bps: f32,
    pub net_bps: f32,
    pub eco: bool,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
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
}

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
    prev: HashMap<(u32, i64), (u64, u64, u64)>,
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

/// `pid_1234_luid_0x00000000_0x0000D1F4_phys_0_eng_0_engtype_3D` to (pid, luid, engine, is 3D).
fn parse_engine(s: &str) -> Option<(u32, u64, String, bool)> {
    let p: Vec<&str> = s.split('_').collect();
    let hex = |i: usize| u64::from_str_radix(p.get(i)?.trim_start_matches("0x"), 16).ok();
    (p.first() == Some(&"pid")).then_some(())?;
    Some((p.get(1)?.parse().ok()?, hex(3)? << 32 | hex(4)?, p.get(5..9)?.join("_"), p.get(10) == Some(&"3D")))
}

/// Processor instances are called "0,5" (group, number), with totals in between.
fn core_loads(all: Vec<(String, f64)>) -> Vec<f32> {
    let mut v: Vec<((u32, u32), f32)> = all
        .into_iter()
        .filter_map(|(n, pct)| {
            let (g, i) = n.split_once(',')?;
            Some(((g.parse().ok()?, i.parse().ok()?), (pct as f32).clamp(0.0, 100.0)))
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
            nvml_tried: !deep,
            sensor: card.and_then(|g| Sensor::open(g.luid)),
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
        s.prev = procs::list().iter().map(|p| ((p.pid, p.created), (p.cpu_time, p.disk_bytes, p.other_bytes))).collect();
        s
    }

    /// Readings from the card itself. Skipped on battery while it is idle, because asking would wake it.
    fn card(&mut self, s: &mut SysSample) {
        if power::status().ACLineStatus == 0 && s.card <= 2.0 {
            return;
        }
        if let Some(x) = &self.sensor {
            (s.gpu_temp, s.gpu_power) = x.read();
        }
        if !self.nvml_tried {
            self.nvml_tried = true;
            self.nvml = Nvml::load();
        }
        s.nvidia = self.nvml.as_ref().map(Nvml::read);
    }

    pub fn sample(&mut self) -> Sample {
        let dt = self.last.elapsed().as_secs_f32().max(0.05);
        self.last = Instant::now();
        let mut s = SysSample::default();
        // Per process: its busiest engine, the adapter that is on, and its 3D use.
        let mut by_pid: HashMap<u32, (f32, u64, f32)> = HashMap::new();
        let mut cores = vec![];
        if let Some(q) = &self.q {
            q.collect();
            let v = |i| q.value(i).unwrap_or(0.0) as f32;
            s.cpu = v(0).clamp(0.0, 100.0);
            s.perf_pct = q.value(1).map(|x| x as f32).filter(|x| *x > 0.0);
            s.mhz = v(2) * s.perf_pct.map_or(1.0, |p| p / 100.0);
            cores = core_loads(q.array(13));
            s.blind = q.value(0).is_none();
            s.limit_pct = q.value(3).unwrap_or(100.0) as f32;
            s.dpc = v(4);
            s.interrupt = v(5);
            // The busiest drive. The average over all drives would hide one that is full of work.
            let idle = q.array(6).iter().filter(|x| x.0 != "_Total").map(|x| x.1 as f32).fold(100.0f32, f32::min);
            s.disk = (100.0 - idle).clamp(0.0, 100.0);
            (s.read_bps, s.write_bps) = (v(7), v(8));
            s.pages_in = v(9);
            let mut engines: HashMap<(u64, String), f32> = HashMap::new();
            for (name, pct) in q.array(10) {
                if pct <= 0.0 {
                    continue;
                }
                if let Some((pid, luid, eng, draws)) = parse_engine(&name) {
                    *engines.entry((luid, eng)).or_default() += pct as f32;
                    let e = by_pid.entry(pid).or_default();
                    // Like Task Manager: an app's use is its busiest engine.
                    if pct as f32 > e.0 {
                        (e.0, e.1) = (pct as f32, luid);
                    }
                    if draws {
                        e.2 = e.2.max(pct as f32);
                    }
                }
            }
            s.gpu = engines.values().fold(0.0f32, |a, b| a.max(*b)).min(100.0);
            let mine = engines.iter().filter(|e| e.0.0 == self.card);
            s.card = mine.fold(0.0f32, |a, b| a.max(*b.1)).min(100.0);
            // Instances are named "luid_0x00000000_0x0000ABCD_phys_0".
            let id = format!("luid_0x{:08x}_0x{:08x}_", self.card >> 32, self.card as u32);
            s.vram_used = q.array(11).iter().filter(|x| x.0.to_lowercase().starts_with(&id)).map(|x| x.1 as u64).sum();
            // Thermal zones report whole kelvins; some firmware reports a fixed dummy value.
            let hottest = q.array(12).iter().map(|x| x.1 as f32 - 273.15).fold(0.0f32, f32::max);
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
        self.card(&mut s);
        (s.mem_used, s.commit) = memory();
        // Opening the battery takes a moment, so a watch asks every ten seconds.
        if self.deep && self.ticks.is_multiple_of(10) {
            s.rate_mw = crate::win::battery::read().and_then(|b| b.1);
        }

        let online = net::connected_pids();
        let titles = procs::window_titles();
        // Loading a driver library above can take a while, so this has its own clock.
        let dt = self.listed.elapsed().as_secs_f32().max(0.05);
        self.listed = Instant::now();
        let list = procs::list();
        self.ticks += 1;
        let refresh = self.ticks % 10 == 1;
        let mut out = Vec::with_capacity(list.len());
        let mut prev = HashMap::with_capacity(list.len());
        for p in list {
            let key = (p.pid, p.created);
            let now = (p.cpu_time, p.disk_bytes, p.other_bytes);
            let (cpu, disk_bps, other_bps) = rates(&self.prev, key, now, dt, self.cores);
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
            let gpu = by_pid.get(&p.pid).copied().unwrap_or_default();
            out.push(ProcRow {
                pid: p.pid,
                created: p.created,
                app: k.app.clone(),
                path: k.path.clone(),
                cpu,
                mem: p.mem,
                gpu: gpu.0.min(100.0),
                gpu_3d: gpu.2.min(100.0),
                gpu_luid: gpu.1,
                disk_bps,
                net_bps: if online.contains(&p.pid) { other_bps } else { 0.0 },
                eco: k.eco,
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
        Sample { focus: procs::focused(), sys: s, cores, down_bps, up_bps, free, uptime_s, procs: out }
    }
}

/// Processor time in 100 ns, disk bytes and other bytes a process has used so far.
type Work = (u64, u64, u64);

/// What a process did since the last reading: percent of the processor, and bytes a second. The start
/// time is part of the key, because Windows gives the number of an ended process to a new one.
fn rates(prev: &HashMap<(u32, i64), Work>, key: (u32, i64), now: Work, dt: f32, cores: f32) -> (f32, f32, f32) {
    // A process that was not there last time did all its work since then.
    let old = prev.get(&key).copied().unwrap_or_default();
    let cpu = (now.0.saturating_sub(old.0) as f32 / 1e5 / dt / cores).min(100.0);
    (cpu, now.1.saturating_sub(old.1) as f32 / dt, now.2.saturating_sub(old.2) as f32 / dt)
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

/// (physical memory in use, committed memory) in bytes.
pub fn memory() -> (u64, u64) {
    use windows::Win32::System::ProcessStatus::*;
    let mut i = PERFORMANCE_INFORMATION::default();
    // SAFETY: `i` is passed with its own size.
    unsafe {
        let _ = GetPerformanceInfo(&mut i, size_of::<PERFORMANCE_INFORMATION>() as u32);
    }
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
    pub net_bps: f32,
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
        a.net_bps += p.net_bps;
        a.procs.push(p.clone());
    }
    let mut v: Vec<AppRow> = map.into_values().collect();
    for a in &mut v {
        a.procs.sort_by_key(|p| std::cmp::Reverse(p.mem));
    }
    v.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.name.cmp(&b.name)));
    v
}

/// Bytes received and sent since `old`, counting only adapters that were there both times: a new
/// connection brings its whole history with it.
fn moved(old: &[(u64, u64, u64, u64)], new: &[(u64, u64, u64, u64)]) -> (u64, u64) {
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
        let prev = HashMap::from([((7, 100), (10_000_000, 1000, 500))]);
        // One second of work in one second on four cores is a quarter.
        assert_eq!(rates(&prev, (7, 100), (20_000_000, 3000, 500), 1.0, 4.0), (25.0, 2000.0, 0.0));
        // The same number with another start time is a new process.
        assert_eq!(rates(&prev, (7, 200), (10_000_000, 400, 0), 2.0, 1.0), (50.0, 200.0, 0.0));
        // Counters that fall count as nothing.
        assert_eq!(rates(&prev, (7, 100), (0, 0, 0), 1.0, 1.0), (0.0, 0.0, 0.0));
    }

    #[test]
    fn parses_gpu_engine_names() {
        let e = parse_engine("pid_42_luid_0x00000001_0x0000D1F4_phys_0_eng_3_engtype_3D").unwrap();
        assert_eq!(e, (42, 0x1_0000_D1F4, "phys_0_eng_3".into(), true));
        assert!(parse_engine("_Total").is_none());
        let c = [("0,10", 3.0), ("0,_Total", 9.0), ("0,2", 1.0), ("_Total", 9.0), ("1,0", 4.0)];
        assert_eq!(core_loads(c.map(|(n, v)| (n.into(), v)).into()), [1.0, 3.0, 4.0]);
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
    fn a_new_adapter_is_not_traffic() {
        let old = [(1, 100, 10, 0)];
        assert_eq!(moved(&old, &[(1, 150, 15, 0), (2, 9_000_000, 7_000_000, 0)]), (50, 5));
        assert_eq!(moved(&old, &[]), (0, 0));
    }

    #[test]
    fn samples_the_real_system() {
        let mut s = Sampler::new(false);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let x = s.sample();
        assert!(x.sys.mem_used > 0 && x.procs.len() > 5);
        assert!((0.0..=100.0).contains(&x.sys.cpu));
        assert!(x.cores.is_empty() || x.cores.len() >= std::thread::available_parallelism().unwrap().get());
    }
}
