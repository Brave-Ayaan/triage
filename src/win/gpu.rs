//! Graphics adapters (DXGI and the display driver's registry key) and NVIDIA sensors (NVML).

use super::{reg, system_dll, unwide};
use crate::core::settings::{Hive, Value};
use crate::core::snapshot::{GB, Gpu, Nvidia};
use std::ffi::c_void;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::core::PCSTR;

const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// Dedicated or integrated, from the name and its own memory. Used when Windows does not say.
pub fn is_dedicated(name: &str, vram: u64) -> bool {
    let n = name.to_lowercase();
    if n.contains("nvidia") {
        return true;
    }
    if n.contains("intel") {
        // Arc cards have their own memory; Arc-branded integrated graphics do not.
        return n.contains("arc") && vram >= 3 * GB;
    }
    if n.contains("adreno") {
        return false;
    }
    // AMD integrated graphics are plain "Radeon Graphics" or an "M" part without its own memory.
    // Those since 2023 have a number: "Radeon 780M Graphics", "Radeon 8060S Graphics".
    let part = n.strip_suffix(" graphics").and_then(|n| n.rsplit(' ').next()).unwrap_or("");
    let built_in = part.strip_suffix(['m', 's']).is_some_and(|d| d.len() >= 3 && d.chars().all(|c| c.is_ascii_digit()));
    vram >= 3 * GB && !n.ends_with("radeon(tm) graphics") && !built_in
}

/// `HH-DD-YYYY` or `M-D-YYYY` as Windows stores driver dates.
fn driver_date(s: &str) -> i64 {
    let p: Vec<i64> = s.split('-').filter_map(|x| x.parse().ok()).collect();
    if p.len() == 3 { super::events::days(p[2], p[0], p[1]) * 86_400 } else { 0 }
}

pub fn list() -> Vec<Gpu> {
    let mut out: Vec<Gpu> = Vec::new();
    // SAFETY: plain COM calls on interfaces owned by the windows crate.
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        for i in 0.. {
            let Ok(d) = f.EnumAdapters1(i).and_then(|a| a.GetDesc1()) else { break };
            const SOFTWARE: u32 = 2;
            if d.Flags & SOFTWARE != 0 {
                continue;
            }
            let name = unwide(&d.Description);
            let vram = d.DedicatedVideoMemory as u64;
            let luid = (d.AdapterLuid.HighPart as u64) << 32 | d.AdapterLuid.LowPart as u64;
            let card = Sensor::open(luid);
            // Bit 4 marks the dedicated chip of a PC with two, bit 5 the integrated one.
            let kind = card.as_ref().and_then(|c| c.bits(KMTQAITYPE_ADAPTERTYPE)).map_or(0, |b| b >> 4 & 3);
            out.push(Gpu {
                dedicated: if kind == 0 { is_dedicated(&name, vram) } else { kind & 1 == 1 },
                vram,
                luid,
                scheduling: card.and_then(|c| c.bits(KMTQAITYPE_WDDM_2_7_CAPS)).map(|b| (b & 1 != 0, b & 2 != 0)),
                name,
                ..Default::default()
            });
        }
    }
    for k in reg::subkeys(Hive::Machine, CLASS) {
        let key = format!(r"{CLASS}\{k}");
        let desc = reg::text(Hive::Machine, &key, "DriverDesc");
        for g in out.iter_mut().filter(|g| g.name == desc) {
            g.driver = reg::text(Hive::Machine, &key, "DriverVersion");
            g.driver_date = driver_date(&reg::text(Hive::Machine, &key, "DriverDate"));
        }
    }
    out
}

/// Per-app graphics preferences: exe path and the text Windows stores for it.
pub fn preferences() -> Vec<(String, String)> {
    reg::values(Hive::User, PREFS)
        .into_iter()
        .filter(|(n, _)| n.contains('\\'))
        .filter_map(|(n, v)| match v {
            Value::Text(s) => Some((n, s)),
            _ => None,
        })
        .collect()
}

pub const PREFS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

/// The same text with "high performance" chosen. Other parts, such as the choices for windowed
/// games, stay as they are.
pub fn with_high_performance(old: &str) -> String {
    let rest: String = old.split(';').filter(|p| !p.is_empty() && !p.starts_with("GpuPreference=")).map(|p| format!("{p};")).collect();
    rest + "GpuPreference=2;"
}

pub fn parse_pref(s: &str) -> u32 {
    s.split(';').find_map(|p| p.strip_prefix("GpuPreference=")?.parse().ok()).unwrap_or(0)
}

/// Temperature and power of a card from its Windows driver, for every maker (Windows 10 2004 or later).
pub struct Sensor(u32);

impl Sensor {
    pub fn open(luid: u64) -> Option<Self> {
        let luid = LUID { LowPart: luid as u32, HighPart: (luid >> 32) as i32 };
        let mut a = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: luid, hAdapter: Default::default() };
        // SAFETY: a plain in/out structure.
        unsafe { D3DKMTOpenAdapterFromLuid(&mut a).is_ok().then_some(Sensor(a.hAdapter)) }
    }

    /// A question whose answer is one set of flags.
    fn bits(&self, what: KMTQUERYADAPTERINFOTYPE) -> Option<u32> {
        let mut v = 0u32;
        let mut q =
            D3DKMT_QUERYADAPTERINFO { hAdapter: self.0, Type: what, pPrivateDriverData: (&raw mut v).cast(), PrivateDriverDataSize: 4 };
        // SAFETY: both callers ask for a type whose answer is a 32-bit union.
        unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok().then_some(v)
    }

    /// Degrees Celsius and percent of the card's power limit. Not every driver reports both.
    pub fn read(&self) -> (Option<f32>, Option<f32>) {
        let Some(d) = self.perf() else { return (None, None) };
        let tenths = |v: u32, max: f32| Some(v as f32 / 10.0).filter(|v| *v > 0.0 && *v < max);
        (tenths(d.Temperature, 130.0), tenths(d.Power, 300.0))
    }

    /// Megahertz of the engine that draws, now and at most. Every maker's driver can report it.
    /// A card that just woke up can give impossible values, which are left out.
    pub fn clock(&self) -> Option<(f32, f32)> {
        let mut d = D3DKMT_NODE_PERFDATA::default();
        let mut q = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: KMTQAITYPE_NODEPERFDATA,
            pPrivateDriverData: (&raw mut d).cast(),
            PrivateDriverDataSize: size_of_val(&d) as u32,
        };
        // SAFETY: the buffer and its size match the query type. Node 0 is the first engine.
        let ok = unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok();
        let mhz = |hz: u64| hz as f32 / 1e6;
        Some((mhz(d.Frequency), mhz(d.MaxFrequency))).filter(|c| ok && c.0 > 0.0 && c.0 <= c.1 * 1.2 && c.1 < 10_000.0)
    }

    /// Revolutions a minute. Laptops do not report their fans here.
    pub fn fan(&self) -> Option<u32> {
        self.perf().map(|d| d.FanRPM).filter(|n| (1..20_000).contains(n))
    }

    fn perf(&self) -> Option<D3DKMT_ADAPTER_PERFDATA> {
        let mut d = D3DKMT_ADAPTER_PERFDATA::default();
        let mut q = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&raw mut d).cast(),
            PrivateDriverDataSize: size_of_val(&d) as u32,
        };
        // SAFETY: the buffer and its size match the query type.
        unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok().then_some(d)
    }
}

impl Drop for Sensor {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed once.
        unsafe {
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0 });
        }
    }
}

type Fun<A> = unsafe extern "C" fn(*mut c_void, *mut A) -> i32;

/// NVIDIA's management library, which ships with the driver. Read-only calls.
pub struct Nvml {
    device: *mut c_void,
    dll: HMODULE,
}

// SAFETY: NVML is documented as thread-safe; the handle is an opaque driver token.
unsafe impl Send for Nvml {}

impl Nvml {
    pub fn load() -> Option<Self> {
        let dll = system_dll("nvml.dll")?;
        let mut n = Nvml { device: std::ptr::null_mut(), dll };
        // SAFETY: signatures follow nvml.h; the device handle is only used after success.
        unsafe {
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(n.sym(c"nvmlInit_v2")?);
            let get: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(n.sym(c"nvmlDeviceGetHandleByIndex_v2")?);
            (init() == 0 && get(0, &mut n.device) == 0).then_some(n)
        }
    }

    fn sym(&self, name: &std::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
        // SAFETY: NUL-terminated name and a loaded module.
        unsafe { GetProcAddress(self.dll, PCSTR(name.as_ptr().cast())) }
    }

    fn get<A: Default>(&self, name: &std::ffi::CStr) -> Option<A> {
        let mut v = A::default();
        // SAFETY: every caller below passes the output type nvml.h declares for that function.
        unsafe {
            let f: Fun<A> = std::mem::transmute(self.sym(name)?);
            (f(self.device, &mut v) == 0).then_some(v)
        }
    }

    pub fn read(&self) -> Nvidia {
        // nvmlMemory_t: total, free, used.
        let mem = self.get::<[u64; 3]>(c"nvmlDeviceGetMemoryInfo").unwrap_or_default();
        let mut temp = 0u32;
        if let Some(f) = self.sym(c"nvmlDeviceGetTemperature") {
            // SAFETY: nvmlDeviceGetTemperature(device, sensor 0 = GPU, out).
            unsafe {
                let f: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32 = std::mem::transmute(f);
                f(self.device, 0, &mut temp);
            }
        }
        let link = |speed, width| Some((self.get::<u32>(speed)?, self.get::<u32>(width)?));
        Nvidia {
            temp_c: temp,
            vram_total: mem[0],
            vram_used: mem[2],
            // Milliwatts. Laptop cards may refuse to say.
            watts: self.get::<u32>(c"nvmlDeviceGetPowerUsage").map(|mw| mw as f32 / 1000.0).filter(|w| *w < 2000.0),
            reasons: self.get(c"nvmlDeviceGetCurrentClocksThrottleReasons"),
            // 32 stands for "unknown".
            state: self.get(c"nvmlDeviceGetPerformanceState").filter(|s| *s < 32),
            link: link(c"nvmlDeviceGetCurrPcieLinkGeneration", c"nvmlDeviceGetCurrPcieLinkWidth"),
            link_max: link(c"nvmlDeviceGetMaxPcieLinkGeneration", c"nvmlDeviceGetMaxPcieLinkWidth"),
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        if let Some(f) = self.sym(c"nvmlShutdown") {
            // SAFETY: nvmlShutdown takes no arguments.
            unsafe { f() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_dedicated_from_integrated() {
        assert!(is_dedicated("NVIDIA GeForce RTX 4060", 8 * GB));
        assert!(is_dedicated("AMD Radeon RX 7600", 8 * GB));
        assert!(is_dedicated("Intel(R) Arc(TM) A770 Graphics", 16 * GB));
        assert!(!is_dedicated("Intel(R) Arc(TM) 140V GPU", GB / 8));
        assert!(!is_dedicated("Intel(R) Graphics", GB / 8));
        assert!(!is_dedicated("Qualcomm(R) Adreno(TM) X1-85 GPU", 8 * GB));
        assert!(!is_dedicated("AMD Radeon(TM) Graphics", 4 * GB));
        assert!(!is_dedicated("AMD Radeon(TM) 780M Graphics", 4 * GB));
        assert!(!is_dedicated("AMD Radeon(TM) 8060S Graphics", 16 * GB));
        assert!(is_dedicated("AMD Radeon RX 7600S", 8 * GB));
    }

    #[test]
    fn parses_preferences_and_dates() {
        assert_eq!(parse_pref("GpuPreference=2;"), 2);
        assert_eq!(parse_pref("SwapEffectUpgradeEnable=1;GpuPreference=1;"), 1);
        assert_eq!(parse_pref(""), 0);
        assert_eq!(with_high_performance(""), "GpuPreference=2;");
        assert_eq!(with_high_performance("SwapEffectUpgradeEnable=1;GpuPreference=0;"), "SwapEffectUpgradeEnable=1;GpuPreference=2;");
        assert_eq!(driver_date("1-2-1970"), 86_400);
    }
}
