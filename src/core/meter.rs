//! Readings for the widgets. Unlike `sampler` it only asks for what a widget shows, because the
//! widgets run all day.

use super::gadget::Gadget;
use super::sampler::{display_name, package_watts, parse_engine, parse_luid, per_core, ram};
use crate::win::{battery, disks, gpu, net, pdh::Query, power, procs};
use std::collections::HashMap;
use std::time::Instant;

use Gadget::*;
/// Each counter with the widgets that need it. Medi wants to know when the PC is hot.
const COUNTERS: [(&str, &[Gadget]); 11] = [
    (r"\Processor Information(_Total)\% Processor Time", &[Cpu]),
    (r"\Processor Information(_Total)\% Processor Performance", &[Cpu]),
    (r"\Processor Information(_Total)\Processor Frequency", &[Cpu]),
    (r"\Processor Information(*)\% Processor Time", &[Cores]),
    (r"\Thermal Zone Information(*)\Temperature", &[Cpu, Temps, Medi]),
    (r"\GPU Engine(*)\Utilization Percentage", &[Gpu, Programs]),
    (r"\GPU Adapter Memory(*)\Dedicated Usage", &[Vram]),
    (r"\PhysicalDisk(*)\% Idle Time", &[Disk]),
    (r"\PhysicalDisk(_Total)\Disk Read Bytes/sec", &[Disk]),
    (r"\PhysicalDisk(_Total)\Disk Write Bytes/sec", &[Disk]),
    (r"\Energy Meter(*)\Power", &[Power]),
];
/// What changes slowly, or takes long to ask, is read this often.
const SLOW: u64 = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu: Option<f32>,
    pub mhz: f32,
    pub cores: Vec<f32>,
    /// Degrees Celsius of the PC, the graphics card and the drive with Windows.
    pub temps: [Option<f32>; 3],
    pub gpu: Option<f32>,
    /// Used and all of it, in bytes.
    pub ram: (u64, u64),
    pub vram: (u64, u64),
    pub disk: Option<f32>,
    /// Bytes a second: read, written, down, up.
    pub disk_bps: (f32, f32),
    pub net_bps: (f32, f32),
    /// Drive, free and all bytes.
    pub drives: Vec<(char, u64, u64)>,
    /// Percent, and whether it is plugged in.
    pub battery: Option<(u8, bool)>,
    /// Watts of the whole PC on battery, of the processor when plugged in.
    pub watts: Option<f32>,
    /// Name, percent of the processor or the graphics, whichever is more, and memory.
    pub programs: Vec<(String, f32, u64)>,
}

pub struct Meter {
    shown: Vec<Gadget>,
    q: Option<Query>,
    /// The dedicated graphics card, or the only chip: its number, memory and sensor.
    card: Option<(u64, u64, Option<gpu::Sensor>)>,
    last: Instant,
    net: Vec<(u64, u64, u64, u64)>,
    /// Processor time of every process at the last look.
    used: HashMap<(u32, i64), u64>,
    names: HashMap<String, String>,
    slowly: Option<Instant>,
    drive_c: Option<f32>,
    drives: Vec<(char, u64, u64)>,
    drain: Option<f32>,
}

impl Meter {
    pub fn new(shown: &[Gadget]) -> Self {
        let has = |list: &[Gadget]| list.iter().any(|g| shown.contains(g));
        // An empty path stays a gap, so every counter keeps its number.
        let paths = COUNTERS.map(|c| if has(c.1) { c.0 } else { "" });
        let q = paths.iter().any(|p| !p.is_empty()).then(|| Query::new(&paths)).flatten();
        if let Some(q) = &q {
            q.collect();
        }
        let card = has(&[Gpu, Vram, Temps]).then(gpu::list).and_then(|l| {
            let c = l.iter().find(|g| g.dedicated).or(l.first())?;
            Some((c.luid, c.vram, gpu::Sensor::open(c.luid).filter(|_| has(&[Gpu, Temps]))))
        });
        Meter {
            q,
            card,
            last: Instant::now(),
            net: if has(&[Network]) { net::totals() } else { vec![] },
            used: if has(&[Programs]) {
                procs::list(false).iter().map(|p| ((p.pid, p.created), p.cpu_time)).collect()
            } else {
                HashMap::new()
            },
            names: HashMap::new(),
            slowly: None,
            drive_c: None,
            drives: vec![],
            drain: None,
            shown: shown.to_vec(),
        }
    }

    pub fn read(&mut self) -> Reading {
        let has = |list: &[Gadget]| list.iter().any(|g| self.shown.contains(g));
        let dt = self.last.elapsed().as_secs_f32().max(0.05);
        self.last = Instant::now();
        let slow = self.slowly.is_none_or(|t| t.elapsed().as_secs() >= SLOW);
        if slow {
            self.slowly = Some(Instant::now());
        }
        let mut r = Reading::default();
        let mut drawn: HashMap<u32, f32> = HashMap::new();
        let on_ac = power::status().ACLineStatus != 0;
        if let Some(q) = &self.q {
            q.collect();
            let v = |i| q.value(i).map(|v| v as f32);
            r.cpu = v(0).map(|c| c.clamp(0.0, 100.0));
            r.mhz = v(2).unwrap_or(0.0) * v(1).filter(|p| *p > 0.0).map_or(1.0, |p| p / 100.0);
            r.cores = per_core(q.array(3)).into_iter().map(|c| c.clamp(0.0, 100.0)).collect();
            // Whole kelvins. Some firmware reports a fixed dummy value.
            let hottest = q.array(4).iter().map(|x| x.1 as f32 - 273.15).fold(0.0f32, f32::max);
            r.temps[0] = (30.0..115.0).contains(&hottest).then_some(hottest);
            if has(&[Gpu, Programs]) {
                // Like Task Manager: the busiest engine, with what all programs use of it.
                let all = q.array(5);
                let mut engines: HashMap<(u64, &str), f32> = HashMap::new();
                for (n, v) in all.iter().filter(|x| x.1 > 0.0) {
                    if let Some((pid, luid, engine, _)) = parse_engine(n) {
                        let most = drawn.entry(pid).or_default();
                        *most = most.max(*v as f32);
                        *engines.entry((luid, engine)).or_default() += *v as f32;
                    }
                }
                r.gpu = (!all.is_empty()).then(|| engines.into_values().fold(0.0, f32::max).min(100.0));
            }
            if let Some((luid, total, _)) = &self.card {
                let mine = q.array(6).into_iter().filter(|x| parse_luid(&x.0) == Some(*luid));
                r.vram = (mine.map(|x| x.1 as u64).sum(), *total);
            }
            if has(&[Disk]) {
                // The busiest drive. The average over all would hide one that is full of work.
                let idle = q.array(7).iter().filter(|x| x.0 != "_Total").map(|x| x.1 as f32).reduce(f32::min);
                r.disk = idle.map(|i| (100.0 - i).clamp(0.0, 100.0));
                r.disk_bps = (v(8).unwrap_or(0.0), v(9).unwrap_or(0.0));
            }
            if on_ac {
                let rails: Vec<(String, f32)> = q.array(10).into_iter().map(|(n, mw)| (n, mw as f32 / 1000.0)).collect();
                r.watts = package_watts(&rails);
            }
        }
        if let Some((_, _, Some(s))) = &self.card
            // On battery, asking an idle card would wake it.
            && (on_ac || r.gpu.is_some_and(|g| g > 2.0))
        {
            r.temps[1] = s.read().0;
        }
        if has(&[Ram]) {
            let m = ram();
            r.ram = (m.used, m.total);
        }
        if has(&[Network]) {
            let now = net::totals();
            let (down, up) = super::sampler::moved(&self.net, &now);
            (self.net, r.net_bps) = (now, (down as f32 / dt, up as f32 / dt));
        }
        if slow {
            if has(&[Temps]) {
                self.drive_c = disks::system_temp();
            }
            if has(&[Storage]) {
                let all = ('A'..='Z').filter(|c| disks::fixed(*c));
                self.drives = all.filter_map(|c| disks::space(&format!("{c}:\\")).map(|s| (c, s.0, s.1))).collect();
            }
            if has(&[Power]) {
                let rate = if on_ac { None } else { battery::read().and_then(|b| b.1) };
                self.drain = rate.filter(|r| *r < -500).map(|r| r.unsigned_abs() as f32 / 1000.0);
            }
        }
        (r.temps[2], r.drives) = (self.drive_c, self.drives.clone());
        if has(&[Power]) {
            let s = power::status();
            r.battery = (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, on_ac));
            if !on_ac {
                r.watts = self.drain;
            }
        }
        if has(&[Programs]) {
            r.programs = self.programs(dt, &drawn);
        }
        r
    }

    /// The eight programs that use most. The processes of one count together.
    fn programs(&mut self, dt: f32, drawn: &HashMap<u32, f32>) -> Vec<(String, f32, u64)> {
        let list = procs::list(false);
        let cores = procs::processors() as f32;
        // Name of the file, one process of it, processor, graphics and memory.
        let mut all: HashMap<&str, (u32, f32, f32, u64)> = HashMap::new();
        for p in list.iter().filter(|p| p.pid > 4) {
            // One that was not there last time did all its work since then.
            let before = self.used.get(&(p.pid, p.created)).copied().unwrap_or(0);
            let a = all.entry(&p.name).or_insert((p.pid, 0.0, 0.0, 0));
            a.1 += p.cpu_time.saturating_sub(before) as f32 / 1e5 / dt / cores;
            a.2 = a.2.max(drawn.get(&p.pid).copied().unwrap_or(0.0));
            a.3 += p.mem;
        }
        let mut top: Vec<_> = all.into_iter().map(|(n, a)| (n, (a.0, a.1.max(a.2), a.3))).collect();
        top.sort_by(|a, b| b.1.1.total_cmp(&a.1.1).then(b.1.2.cmp(&a.1.2)));
        // Asking for a name means opening the program, so only those on the list are asked.
        let names = &mut self.names;
        let name = |(exe, (pid, most, mem)): (&str, (u32, f32, u64))| {
            let n = names.entry(exe.into()).or_insert_with(|| display_name(pid, exe)).clone();
            (n, most.min(100.0), mem)
        };
        let out = top.into_iter().take(8).map(name).collect();
        self.used = list.iter().map(|p| ((p.pid, p.created), p.cpu_time)).collect();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::gadget::ALL;
    use super::*;

    /// The real PC, only looked at: every widget gets its numbers, and nobody else's.
    #[test]
    fn only_what_is_shown_is_read() {
        let wait = || std::thread::sleep(std::time::Duration::from_millis(300));
        let mut m = Meter::new(&[Clock, Alerts, Watcher]);
        assert!(m.q.is_none() && m.card.is_none());
        assert_eq!(m.read(), Reading::default());
        let mut m = Meter::new(&[Ram, Programs]);
        wait();
        let r = m.read();
        assert!(r.ram.0 > 0 && r.ram.0 < r.ram.1 && r.cpu.is_none() && r.net_bps == (0.0, 0.0) && r.cores.is_empty());
        assert!(r.programs.len() == 8 && r.programs.windows(2).all(|p| p[0].1 >= p[1].1), "{:?}", r.programs);
        let mut m = Meter::new(&ALL.iter().map(|i| i.gadget).collect::<Vec<_>>());
        wait();
        let r = m.read();
        assert!(r.cpu.is_some() && !r.cores.is_empty() && !r.drives.is_empty(), "{r:?}");
    }

    /// `cargo test --release what_reading_costs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_reading_costs() {
        let time = |name: &str, list: &[Gadget]| {
            let t = Instant::now();
            let mut m = Meter::new(list);
            let first = t.elapsed();
            m.read();
            let t = Instant::now();
            (0..50).for_each(|_| _ = m.read());
            println!("{name:10} start {:6.1} ms, each {:7.3} ms", first.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 20.0);
        };
        ALL.iter().for_each(|i| time(i.id, &[i.gadget]));
        time("usual", &ALL.iter().filter(|i| i.on).map(|i| i.gadget).collect::<Vec<_>>());
        time("all", &ALL.iter().map(|i| i.gadget).collect::<Vec<_>>());
    }
}
