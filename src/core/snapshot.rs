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
    pub boot: Reading<Boot>,
    /// Firmware and Windows phases, readable without admin.
    pub startup: Vec<StartupItem>,
    pub apps: Vec<InstalledApp>,
    pub adapters: Vec<Adapter>,
    pub wifi: Option<Wifi>,
    pub temps: Vec<(String, f32)>,
    pub pending_reboot: bool,
    /// Per-app graphics choices: exe path and 0 auto, 1 power saving, 2 high performance.
    pub gpu_prefs: Vec<(String, u32)>,
    /// The dedicated card's temperature, and its power as a share of its limit in percent.
    pub gpu_temp: Option<f32>,
    pub gpu_power: Option<f32>,
    pub nvidia: Option<Nvidia>,
    pub settings: Vec<(Setting, Value)>,
    pub watch: Option<Watch>,
    pub online: Option<Online>,
    /// Bytes the cleaner could free: (safe, everything).
    pub cleanable: Option<(u64, u64)>,
}

impl Snapshot {
    pub fn get(&self, s: &Setting) -> Option<&Value> {
        self.settings.iter().find(|(k, _)| k == s).map(|(_, v)| v)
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Display {
    pub device: String,
    pub adapter: String,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub max_hz: u32,
    pub scale: u32,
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Volume {
    pub letter: char,
    pub total: u64,
    pub free: u64,
    pub disk: Option<u32>,
    pub system: bool,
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
    /// The drive itself raised a critical warning.
    pub critical: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Power {
    pub on_ac: bool,
    pub battery: bool,
    pub percent: u32,
    pub plan: String,
    pub plan_name: String,
    /// Overlay GUIDs for plugged in and battery. Empty when Windows has no power mode slider.
    pub mode_ac: String,
    pub mode_dc: String,
    /// Positive while charging, negative while discharging.
    pub rate_mw: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Battery {
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub cycles: u32,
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
    pub fn total(&self) -> f32 {
        self.phases.iter().map(|p| p.1).sum()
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
    /// Measured seconds at the last boot, when Windows recorded them.
    pub cost: Option<f32>,
    /// What to write to turn it on or off.
    pub setting: Setting,
    pub on_value: Value,
    pub off_value: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Wifi {
    pub ssid: String,
    pub band_ghz: f32,
    pub dbm: i32,
    pub standard: String,
    pub link_mbps: u32,
    /// Other bands of the same network in range: (GHz, dBm).
    pub other_bands: Vec<(f32, i32)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Nvidia {
    pub temp_c: u32,
    pub vram_used: u64,
    pub vram_total: u64,
    /// NVML clocks-event-reasons bit mask.
    pub reasons: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SysSample {
    pub cpu: f32,
    pub gpu: f32,
    pub disk: f32,
    pub net: f32,
    pub mhz: f32,
    /// Clock speed as a percentage of the rated speed.
    pub perf_pct: f32,
    /// How far firmware lets the CPU go, in percent (100 = no limit).
    pub limit_pct: f32,
    pub dpc: f32,
    pub interrupt: f32,
    pub pages_in: f32,
    pub read_bps: f32,
    pub write_bps: f32,
    pub net_bps: f32,
    pub mem_used: u64,
    pub commit: u64,
    pub temp_c: Option<f32>,
    pub vram_used: u64,
    /// The dedicated card's temperature, and its power as a share of its limit in percent.
    pub gpu_temp: Option<f32>,
    pub gpu_power: Option<f32>,
    pub nvidia: Option<Nvidia>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppWatch {
    pub name: String,
    pub path: String,
    pub procs: u32,
    pub cpu: f32,
    pub cpu_peak: f32,
    pub gpu: f32,
    pub disk_bps: f32,
    /// Bytes moved by apps with open internet connections. An estimate.
    pub net_bps: f32,
    pub mem: Vec<u64>,
    pub eco: bool,
    pub windowed: bool,
    /// LUID of the graphics adapter it used most.
    pub gpu_luid: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Watch {
    pub seconds: u32,
    pub samples: Vec<SysSample>,
    pub apps: Vec<AppWatch>,
}

impl Watch {
    pub fn avg(&self, f: impl Fn(&SysSample) -> f32) -> f32 {
        self.samples.iter().map(f).sum::<f32>() / self.samples.len().max(1) as f32
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Online {
    /// (resolver name, address, median ms), current resolver first.
    pub dns: Vec<(String, String, f32)>,
    pub latency_ms: Option<f32>,
    pub jitter_ms: f32,
    pub lost: u32,
    pub sent: u32,
}
