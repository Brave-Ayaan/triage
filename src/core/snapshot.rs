//! Everything Triage knows about the PC, as plain data. Checks read only this.

use super::settings::{Setting, Value};
use serde::{Deserialize, Serialize};

pub const GB: u64 = 1 << 30;
pub const MB: u64 = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Reading<T> {
    Ok(T),
    NeedsAdmin,
    #[default]
    Unavailable,
}

impl<T> Reading<T> {
    pub fn ok(&self) -> Option<&T> {
        match self {
            Reading::Ok(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    /// Unix seconds.
    pub taken: i64,
    pub elevated: bool,
    pub pc: Pc,
    pub cpu: Cpu,
    pub gpus: Vec<Gpu>,
    pub displays: Vec<Display>,
    pub ram: Ram,
    pub volumes: Vec<Volume>,
    pub disks: Vec<Disk>,
    pub trim_on: Option<bool>,
    pub power: Power,
    pub battery: Option<Battery>,
    /// Usually only administrators can read this.
    pub boot: Reading<Boot>,
    pub startup: Vec<StartupItem>,
    pub apps: Vec<InstalledApp>,
    pub adapters: Vec<Adapter>,
    pub temps: Vec<(String, f32)>,
    pub pending_reboot: bool,
    /// Names of installed Store packages.
    pub store: Vec<String>,
    /// Per-app graphics choices: exe path and the text Windows keeps, such as "GpuPreference=2;".
    pub gpu_choices: Vec<(String, String)>,
    pub settings: Vec<(Setting, Value)>,
    pub watch: Option<Watch>,
    pub online: Option<Online>,
    /// Programs that asked for a faster system timer, and its period in milliseconds. Only
    /// administrators can ask, so it is read on request.
    #[serde(default)]
    pub timers: Option<Vec<(String, f32)>>,
    /// Why the last attempt to read them failed.
    #[serde(default)]
    pub timer_error: String,
    /// Display driver crashes of the last 30 days: (when, what Windows recorded).
    #[serde(default)]
    pub driver_crashes: Vec<(i64, String)>,
    /// The log they come from could not be read.
    #[serde(default)]
    pub no_crash_log: bool,
    /// Running programs that can draw over games, by the ids of the overlay check.
    #[serde(default)]
    pub overlays: Vec<String>,
    /// Times firmware slowed the processor down in the last week: (when, seconds).
    #[serde(default)]
    pub firmware_limits: Vec<(i64, u32)>,
    /// Benchmarks that also noted temperatures, oldest first.
    #[serde(default)]
    pub benches: Vec<super::bench::Bench>,
    /// Battery levels, sleep and wake-ups of the last week.
    #[serde(default)]
    pub sleep: Option<super::sleep::Sleep>,
    /// Bytes the cleaner could free: (safe, everything).
    pub cleanable: Option<(u64, u64)>,
}

impl Snapshot {
    pub fn get(&self, s: &Setting) -> Option<&Value> {
        self.settings.iter().find(|(k, _)| k == s).map(|(_, v)| v)
    }
    /// Notes a value that was just written, so nobody waits for the PC to be read again.
    pub fn set(&mut self, s: &Setting, v: &Value) {
        self.settings.iter_mut().filter(|x| x.0 == *s).for_each(|x| x.1 = v.clone());
        for i in self.startup.iter_mut().filter(|i| i.setting == *s) {
            i.on = *v == i.on_value || *v == Value::Absent;
        }
    }
    /// A DWORD setting, or `default` when Windows has no explicit value for it.
    /// `None` only when it was not read at all.
    pub fn num(&self, s: &Setting, default: u32) -> Option<u32> {
        self.get(s).map(|v| v.num().unwrap_or(default))
    }
    pub fn dedicated_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().find(|g| g.dedicated)
    }
    pub fn hybrid(&self) -> bool {
        self.dedicated_gpu().is_some() && self.gpus.iter().any(|g| !g.dedicated)
    }
    pub fn system_volume(&self) -> Option<&Volume> {
        self.volumes.iter().find(|v| v.system)
    }
    pub fn system_disk(&self) -> Option<&Disk> {
        let v = self.system_volume()?;
        self.disks.iter().find(|d| Some(d.index) == v.disk)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Pc {
    pub name: String,
    pub maker: String,
    pub model: String,
    pub bios: String,
    pub bios_date: String,
    pub serial: String,
    pub os: String,
    pub build: u32,
    pub uptime_s: u64,
    pub laptop: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cpu {
    pub name: String,
    pub cores: u32,
    pub fast_cores: u32,
    pub threads: u32,
    pub base_mhz: u32,
    pub cache_mb: u32,
    /// For each logical processor, whether it belongs to a fast core.
    #[serde(default)]
    pub fast: Vec<bool>,
    /// For each logical processor, the number of its physical core.
    #[serde(default)]
    pub core: Vec<u16>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub dedicated: bool,
    pub vram: u64,
    pub driver: String,
    /// Unix seconds.
    pub driver_date: i64,
    pub luid: u64,
    /// Hardware scheduling: whether the driver offers it, and whether it is on. `None` when unknown.
    #[serde(default)]
    pub scheduling: Option<(bool, bool)>,
    /// When its driver was last installed. 0 when unknown.
    #[serde(default)]
    pub changed: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Display {
    pub device: String,
    pub adapter: String,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub max_hz: u32,
    /// Every rate it offers at this resolution, lowest first.
    #[serde(default)]
    pub rates: Vec<u32>,
    pub scale: u32,
    #[serde(default)]
    pub built_in: bool,
}

impl Display {
    pub fn title(&self) -> String {
        if self.built_in { "the built-in display".into() } else { format!("display {}", self.device.trim_start_matches(r"\\.\DISPLAY")) }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Ram {
    pub total: u64,
    pub used: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub modules: Vec<Module>,
    pub slots: u32,
    pub page_files: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Module {
    pub size: u64,
    pub kind: String,
    pub rated: u32,
    pub configured: u32,
    pub slot: String,
    pub soldered: bool,
    /// The memory channel, when the firmware names it. Empty otherwise.
    #[serde(default)]
    pub channel: String,
}

impl Ram {
    /// "2 × 16 GB", or "8 + 16 GB" when the modules differ.
    pub fn sizes(&self) -> String {
        use super::fmt::whole;
        let m = &self.modules;
        match m.first() {
            Some(x) if m.iter().all(|y| y.size == x.size) => format!("{} × {}", m.len(), whole(x.size)),
            _ => {
                let all: Vec<_> = m.iter().map(|x| (x.size / GB).to_string()).collect();
                format!("{} GB", all.join(" + "))
            }
        }
    }
    /// How many channels the memory uses. `None` when the PC does not name them all.
    pub fn channels(&self) -> Option<usize> {
        let mut v: Vec<_> = self.modules.iter().map(|m| m.channel.as_str()).collect();
        v.sort();
        v.dedup();
        (!v.is_empty() && !v.contains(&"")).then_some(v.len())
    }
}

impl Module {
    /// The speed it runs at. Older firmware gives this one in MHz and the rated one in transfers,
    /// which are twice as many.
    pub fn speed(&self) -> u32 {
        if (self.configured * 2).abs_diff(self.rated) * 100 <= self.rated * 3 { self.rated } else { self.configured }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Volume {
    pub letter: char,
    pub total: u64,
    pub free: u64,
    pub disk: Option<u32>,
    pub system: bool,
    /// On a USB drive that may be unplugged.
    #[serde(default)]
    pub external: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Disk {
    pub index: u32,
    pub model: String,
    pub bus: String,
    pub ssd: Option<bool>,
    pub size: u64,
    pub health: Option<DiskHealth>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DiskHealth {
    pub temp_c: f32,
    /// Percent of rated life used.
    pub used_pct: u32,
    pub written_tb: f32,
    pub spare_pct: u32,
    /// The drive itself reports a fault: too little spare space, errors, or read-only.
    pub critical: bool,
    /// Above the temperature at which the drive warns.
    #[serde(default)]
    pub hot: bool,
    /// The drive warns when its spare blocks fall below this percentage.
    #[serde(default)]
    pub spare_min: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Power {
    pub on_ac: bool,
    pub battery: bool,
    pub percent: Option<u32>,
    pub plan: String,
    pub plan_name: String,
    /// Overlay GUIDs for plugged in and battery. Empty when Windows has no power mode slider.
    pub mode_ac: String,
    pub mode_dc: String,
    /// Positive while charging, negative while discharging. `None` when Windows does not know.
    pub rate_mw: Option<i32>,
}

impl Power {
    /// The power mode of the current power source.
    pub fn mode(&self) -> &str {
        if self.on_ac { &self.mode_ac } else { &self.mode_dc }
    }
    /// Whether Windows saves power now, so that a slow processor or card is meant to be slow. It only
    /// follows the mode under Balanced: under other plans an old value may still be there.
    pub fn saving(&self) -> bool {
        use crate::win::power::*;
        let balanced = self.plan == BALANCED;
        self.plan == POWER_SAVER
            || balanced && self.mode() == MODE_EFFICIENCY
            || !self.on_ac && !(balanced && self.mode() == MODE_PERFORMANCE)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub cycles: u32,
    /// The capacities are only comparable with each other, not milliwatt-hours.
    #[serde(default)]
    pub relative: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Boot {
    pub at: i64,
    /// (phase, seconds), in order.
    pub phases: Vec<(String, f32)>,
    /// Older boots: (unix seconds, total seconds), oldest first.
    pub history: Vec<(i64, f32)>,
}

impl Boot {
    /// What Windows still does after the desktop is there, until the PC is idle.
    pub const AFTER: &'static str = "background";

    /// Seconds until the desktop appears.
    pub fn total(&self) -> f32 {
        self.phases.iter().filter(|p| p.0 != Self::AFTER).map(|p| p.1).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartupItem {
    pub name: String,
    pub publisher: String,
    /// Plain words: "Run key (you)", "scheduled task", ...
    pub place: String,
    pub command: String,
    pub on: bool,
    /// Seconds of processor time it used at the last start, when Windows recorded them. Programs
    /// start side by side, so this is not time added to the start.
    pub cost: Option<f32>,
    /// Bytes it read and wrote at the last start.
    #[serde(default)]
    pub disk: u64,
    /// Seconds Windows says this program was slower than usual at the last start.
    #[serde(default)]
    pub delay: Option<f32>,
    /// What to write to turn it on or off.
    pub setting: Setting,
    pub on_value: Value,
    pub off_value: Value,
}

impl StartupItem {
    /// Part of what protects this PC. Triage never switches such a thing off.
    // shortcut: a list of names, because Windows only tells registered antivirus programs apart
    // through WMI. Add a name when one is missing.
    pub fn guards(&self) -> bool {
        const NAMES: [&str; 24] = [
            "securityhealth",
            "windows defender",
            "windows security",
            "antivirus",
            "anti-virus",
            "firewall",
            "avast",
            "avira",
            "bitdefender",
            "eset",
            "kaspersky",
            "mcafee",
            "norton",
            "symantec",
            "malwarebytes",
            "sophos",
            "trend micro",
            "f-secure",
            "webroot",
            "crowdstrike",
            "sentinelone",
            "g data",
            "panda security",
            "avg technologies",
        ];
        let all = format!("{} {} {}", self.name, self.publisher, self.command).to_lowercase();
        // Whole words only: "eset" is also part of "reset".
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        NAMES.iter().any(|n| all.match_indices(n).any(|(i, _)| edge(all[..i].chars().next_back())))
    }
    pub fn service(&self) -> bool {
        self.place == "service"
    }
    /// Its only job is to run by itself: it would do nothing at all when switched off.
    pub fn updater(&self) -> bool {
        self.place == "scheduled task" || self.name.to_lowercase().contains("update")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
    #[serde(default)]
    pub version: String,
    pub publisher: String,
    pub size: u64,
    pub last_used: Option<i64>,
    pub installed: Option<i64>,
    pub location: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Adapter {
    pub guid: String,
    pub name: String,
    pub desc: String,
    pub wifi: bool,
    pub up: bool,
    pub link_mbps: u64,
    pub dns: Vec<String>,
    /// The driver's registry key under HKLM, and whether Windows may power the adapter down.
    pub driver_key: String,
    pub power_saving: Option<bool>,
    /// The driver's PnPCapabilities value. The power setting is two bits of it.
    #[serde(default)]
    pub power_caps: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Nvidia {
    pub temp_c: u32,
    pub vram_used: u64,
    pub vram_total: u64,
    /// What the card draws.
    #[serde(default)]
    pub watts: Option<f32>,
    /// NVML clocks-event-reasons bit mask. `None` when the driver did not say.
    pub reasons: Option<u64>,
    /// Performance state: 0 is the fastest, 15 the slowest.
    #[serde(default)]
    pub state: Option<u32>,
    /// PCI Express generation and lanes now, and the most this card and PC can do together.
    #[serde(default)]
    pub link: Option<(u32, u32)>,
    #[serde(default)]
    pub link_max: Option<(u32, u32)>,
}

/// The PCI Express link of a graphics card or drive.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PciLink {
    pub name: String,
    pub gpu: bool,
    /// Generation and lanes, now and at most.
    pub speed: u32,
    pub width: u32,
    pub max_speed: u32,
    pub max_width: u32,
    /// Read while the device worked. An idle link slows down on purpose.
    pub loaded: bool,
    /// The driver told the link of this moment. Otherwise it is the one Windows saw when the device started.
    #[serde(default)]
    pub live: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SysSample {
    /// Windows' performance counters did not answer: the numbers below are not measurements.
    #[serde(default)]
    pub blind: bool,
    pub cpu: f32,
    /// The busiest graphics chip.
    pub gpu: f32,
    /// The dedicated card alone, or the only chip.
    #[serde(default)]
    pub card: f32,
    /// The same, without its video and copy engines: only what draws and computes.
    #[serde(default)]
    pub card_3d: f32,
    pub disk: f32,
    pub net: f32,
    pub mhz: f32,
    /// Clock speed as a percentage of the rated speed.
    pub perf_pct: Option<f32>,
    /// How far firmware lets the CPU go, in percent (100 = no limit).
    pub limit_pct: f32,
    pub dpc: f32,
    pub interrupt: f32,
    pub pages_in: f32,
    pub read_bps: f32,
    pub write_bps: f32,
    pub net_bps: f32,
    pub mem_used: u64,
    /// Memory Windows compressed instead of writing it to the drive.
    #[serde(default)]
    pub compressed: u64,
    pub commit: u64,
    pub temp_c: Option<f32>,
    pub vram_used: u64,
    /// The dedicated card's temperature, and its power as a share of its limit in percent.
    pub gpu_temp: Option<f32>,
    pub gpu_power: Option<f32>,
    /// Megahertz of the dedicated card now, and at most.
    #[serde(default)]
    pub gpu_clock: Option<(f32, f32)>,
    /// Memory of the PC the dedicated card uses, because its own is full or by the program's choice.
    #[serde(default)]
    pub vram_shared: u64,
    pub nvidia: Option<Nvidia>,
    /// Battery rate, read every few seconds of a watch.
    #[serde(default)]
    pub rate_mw: Option<i32>,
    /// The lowest speed limit of a single logical processor in percent, and how many have one.
    #[serde(default)]
    pub limit_low: Option<f32>,
    #[serde(default)]
    pub limited: u16,
    /// Windows' own code for the limits. Microsoft does not say what the bits mean.
    #[serde(default)]
    pub limit_flags: u32,
    /// A thermal zone slows devices down: because of heat, and because of electrical current.
    #[serde(default)]
    pub zone: (bool, bool),
    /// Watts of the whole processor.
    #[serde(default)]
    pub cpu_w: Option<f32>,
    /// Watts of the whole PC, measured while it runs on battery.
    #[serde(default)]
    pub battery_w: Option<f32>,
    /// The busiest logical processor: percent, and its number.
    #[serde(default)]
    pub top_core: (f32, u16),
    /// Milliseconds between two ticks of the system timer now, and at rest.
    #[serde(default)]
    pub timer: Option<(f32, f32)>,
}

/// The heat sensor of a PC that is very hot.
pub const HOT_C: f32 = 90.0;

/// What holds the processor back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Heat,
    Power,
}

impl SysSample {
    /// Highest speed the slowest processor may reach, in percent of the rated speed.
    pub fn limit(&self) -> f32 {
        [Some(self.limit_pct), self.limit_low].into_iter().flatten().filter(|l| *l > 0.0).fold(100.0, f32::min)
    }
    /// Why the processor is held back now. Windows names a reason only for thermal zones, so
    /// without one this goes by the temperature, and everything that is not heat counts as power.
    pub fn hold(&self) -> Option<Hold> {
        // A zone can belong to the battery or the case. It only matters when the processor is limited.
        if self.limit() >= 97.0 {
            return None;
        }
        match self.zone {
            (true, _) => Some(Hold::Heat),
            (_, true) => Some(Hold::Power),
            _ if self.temp_c.is_some_and(|t| t >= HOT_C) => Some(Hold::Heat),
            _ => Some(Hold::Power),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppWatch {
    pub name: String,
    pub path: String,
    pub procs: u32,
    pub cpu: f32,
    pub cpu_peak: f32,
    pub gpu: f32,
    #[serde(default)]
    pub gpu_3d: f32,
    pub disk_bps: f32,
    /// Bytes moved by apps with open internet connections. An estimate.
    pub net_bps: f32,
    pub mem: Vec<u64>,
    pub eco: bool,
    pub windowed: bool,
    /// The user worked in it at some point during the watch.
    #[serde(default)]
    pub focused: bool,
    /// LUID of the graphics adapter it used most.
    pub gpu_luid: u64,
    /// The user started it: it has a window, or a program with a window started it.
    #[serde(default)]
    pub yours: bool,
    /// Where Windows prefers to run its threads: average percent of each logical processor.
    #[serde(default)]
    pub cores: Vec<f32>,
    /// The most memory it had on the dedicated card, and the most it borrowed from the PC for it.
    #[serde(default)]
    pub vram: (u64, u64),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Watch {
    pub seconds: u32,
    pub samples: Vec<SysSample>,
    pub apps: Vec<AppWatch>,
    #[serde(default)]
    pub links: Vec<PciLink>,
}

impl Watch {
    pub fn avg(&self, f: impl Fn(&SysSample) -> f32) -> f32 {
        self.samples.iter().map(f).sum::<f32>() / self.samples.len().max(1) as f32
    }
    /// Programs that worked without a window and without the user starting them. What draws the
    /// desktop does not count.
    pub fn background(&self) -> impl Iterator<Item = &AppWatch> {
        let desktop = |a: &AppWatch| {
            ["Desktop Window Manager", "triage"].contains(&a.name.as_str()) || a.path.to_lowercase().ends_with(r"\explorer.exe")
        };
        self.apps.iter().filter(move |a| !a.yours && !a.windowed && !a.focused && !desktop(a))
    }
    /// Percent of the processor those programs used.
    pub fn tax(&self) -> f32 {
        self.background().map(|a| a.cpu).sum()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Online {
    /// (resolver name, address, median ms or none without an answer), current resolver first.
    pub dns: Vec<(String, String, Option<f32>)>,
    pub latency_ms: Option<f32>,
    pub jitter_ms: f32,
    pub lost: u32,
    pub sent: u32,
}

impl Online {
    /// The name of the entry for the server this PC uses. Missing when it has no IPv4 one.
    pub const MINE: &'static str = "your DNS";
}
