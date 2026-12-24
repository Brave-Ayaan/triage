//! Made-up PCs for tests and screenshots: one healthy, one with everything wrong.

use super::settings::{Setting, Value};
use super::snapshot::*;

pub const NOW: i64 = 1_798_035_240;
const DAY: i64 = 86_400;

fn app(name: &str, procs: u32, cpu: f32, gb: f32) -> AppWatch {
    AppWatch {
        name: name.into(),
        path: format!(r"C:\Apps\{name}\{name}.exe"),
        procs,
        cpu,
        cpu_peak: cpu * 2.0,
        mem: vec![(gb * GB as f32) as u64; 60],
        windowed: true,
        focused: true,
        yours: true,
        // Threads 0 to 11 are the fast cores.
        cores: vec![cpu; 12],
        ..Default::default()
    }
}

/// The processor settings of the Balanced plan as Windows ships them.
fn processor() -> impl Iterator<Item = (Setting, Value)> {
    let of = |ac: bool| {
        let v = if ac { [2, 100, 100, 0, 0, 5, 50, 25] } else { [2, 100, 100, 0, 0, 5, 10, 50] };
        crate::win::power::PROCESSOR
            .iter()
            .zip(v)
            .map(move |(p, n)| (Setting::Processor { plan: crate::win::power::BALANCED.into(), id: p.0.into(), ac }, Value::Dword(n)))
    };
    of(true).chain(of(false))
}

fn item(name: &str, publisher: &str, place: &str, on: bool, cost: Option<f32>) -> StartupItem {
    StartupItem {
        name: name.into(),
        publisher: publisher.into(),
        place: place.into(),
        command: format!(r"C:\Apps\{name}\{name}.exe"),
        on,
        cost,
        disk: cost.map_or(0, |c| (c * 9.0) as u64 * MB),
        delay: None,
        setting: Setting::user(r"Software\Test\Run", name),
        on_value: Value::Bin(vec![2; 12]),
        off_value: Value::Bin(vec![3; 12]),
    }
}

fn module(slot: &str, configured: u32) -> Module {
    Module {
        size: 16 * GB,
        kind: "DDR5".into(),
        rated: 5600,
        configured,
        slot: slot.into(),
        soldered: false,
        channel: slot[slot.len() - 1..].into(),
    }
}

pub fn healthy() -> Snapshot {
    let samples = (0..60)
        .map(|i| SysSample {
            cpu: if (40..44).contains(&i) { 62.0 } else { 14.0 + (i % 7) as f32 },
            gpu: 8.0,
            card: 8.0,
            card_3d: 8.0,
            disk: 3.0,
            net: 2.0,
            mhz: 4800.0,
            perf_pct: Some(160.0),
            limit_pct: 100.0,
            timer: Some((15.6, 15.6)),
            dpc: 0.3,
            interrupt: 0.2,
            pages_in: 12.0,
            temp_c: Some(61.0),
            mem_used: 14 * GB,
            commit: 20 * GB,
            nvidia: Some(Nvidia { temp_c: 47, vram_used: GB, vram_total: 8 * GB, reasons: Some(1), ..Default::default() }),
            ..Default::default()
        })
        .collect();
    Snapshot {
        taken: NOW,
        pc: Pc {
            name: "DEMO-PC".into(),
            maker: "Contoso".into(),
            model: "Book 16".into(),
            bios: "1.12".into(),
            bios_date: "08/14/2026".into(),
            serial: "SN-12345".into(),
            os: "Windows 11 Home 25H2".into(),
            build: 26200,
            uptime_s: 98_000,
            laptop: true,
        },
        cpu: Cpu {
            name: "Example Core 9 185X".into(),
            cores: 16,
            fast_cores: 6,
            threads: 22,
            base_mhz: 2300,
            cache_mb: 24,
            fast: (0..22).map(|i| i < 12).collect(),
            core: (0..22).map(|i| if i < 12 { i / 2 } else { i - 6 }).collect(),
        },
        gpus: vec![
            Gpu {
                name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
                dedicated: true,
                vram: 8 * GB,
                driver: "32.0.15.8097".into(),
                driver_date: NOW - 21 * DAY,
                luid: 2,
                scheduling: Some((true, true)),
                changed: NOW - 20 * DAY,
            },
            Gpu {
                name: "Intel(R) Graphics".into(),
                vram: GB / 8,
                driver: "32.0.101.8626".into(),
                driver_date: NOW - 60 * DAY,
                luid: 1,
                ..Default::default()
            },
        ],
        displays: vec![Display {
            rates: vec![60, 165],
            device: r"\\.\DISPLAY1".into(),
            adapter: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            width: 1920,
            height: 1200,
            hz: 165,
            max_hz: 165,
            scale: 150,
            built_in: true,
        }],
        ram: Ram {
            total: 32 * GB,
            used: 14 * GB,
            commit: 20 * GB,
            commit_limit: 48 * GB,
            modules: vec![module("DIMM A", 5600), module("DIMM B", 5600)],
            slots: 2,
            page_files: vec![r"C:\pagefile.sys".into()],
        },
        volumes: vec![Volume { letter: 'C', total: 1000 * GB, free: 287 * GB, disk: Some(0), system: true, external: false }],
        disks: vec![Disk {
            index: 0,
            model: "Example NVMe 1TB".into(),
            bus: "NVMe".into(),
            ssd: Some(true),
            size: 1000 * GB,
            health: Some(DiskHealth {
                temp_c: 41.0,
                used_pct: 2,
                written_tb: 18.0,
                spare_pct: 100,
                critical: false,
                hot: false,
                spare_min: 10,
            }),
        }],
        trim_on: Some(true),
        power: Power {
            on_ac: true,
            battery: true,
            percent: Some(80),
            plan: crate::win::power::BALANCED.into(),
            plan_name: "Balanced".into(),
            mode_ac: crate::win::power::MODE_BALANCED.into(),
            mode_dc: crate::win::power::MODE_BALANCED.into(),
            rate_mw: Some(36_000),
        },
        battery: Some(Battery { design_mwh: 70_000, full_mwh: 65_100, cycles: 131, relative: false }),
        boot: Reading::Ok(Boot {
            at: NOW - 19_980,
            phases: vec![("firmware".into(), 3.1), ("Windows".into(), 4.3), ("sign-in".into(), 1.6), (Boot::AFTER.into(), 5.2)],
            history: vec![(NOW - 30 * DAY, 13.4), (NOW - 14 * DAY, 12.0), (NOW - 19_980, 11.1)],
        }),
        startup: vec![
            item("Chat", "Chat Inc.", "Run key (you)", true, Some(1.4)),
            item("Game Store", "Example Games", "Run key (you)", true, Some(1.1)),
            item("Cloud Drive", "Example Cloud", "Run key (you)", true, Some(0.9)),
            item("Laptop Control", "Contoso", "packaged app task", true, Some(0.8)),
            item("Graphics App", "Example", "service", true, Some(0.6)),
            item("Music", "Music AB", "Startup folder", true, Some(0.2)),
            item("Meetings", "Example", "packaged app task", false, None),
            item("PDF Updater", "PDF Corp", "scheduled task", false, None),
        ],
        apps: vec![InstalledApp {
            name: "Chat".into(),
            publisher: "Chat Inc.".into(),
            size: 300 * MB,
            last_used: Some(NOW - DAY),
            ..Default::default()
        }],
        adapters: vec![Adapter {
            guid: "{6e282f5d-bc22-43ca-bb97-976998b75b51}".into(),
            name: "Wi-Fi".into(),
            desc: "Example Wi-Fi 6E".into(),
            wifi: true,
            up: true,
            link_mbps: 1201,
            dns: vec!["192.168.1.1".into()],
            driver_key: r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}\0002".into(),
            power_saving: Some(false),
            power_caps: 24,
        }],
        temps: vec![("System drive".into(), 41.0)],
        settings: {
            // The plan of the PC that runs the tests does not matter.
            let all = crate::core::model::checks().into_iter().flat_map(|c| c.reads());
            all.filter(|s| !matches!(s, Setting::Processor { .. })).map(|s| (s, Value::Absent)).chain(processor()).collect()
        },
        watch: Some(Watch {
            seconds: 60,
            links: vec![],
            samples,
            apps: vec![
                app("Browser", 26, 4.0, 5.3),
                app("Code Editor", 4, 1.2, 1.1),
                app("Chat", 7, 0.8, 0.9),
                app("Terminal", 3, 0.3, 0.4),
            ],
        }),
        online: Some(Online {
            dns: vec![("your DNS".into(), "192.168.1.1".into(), Some(11.0)), ("Cloudflare".into(), "1.1.1.1".into(), Some(9.0))],
            latency_ms: Some(14.0),
            jitter_ms: 2.0,
            lost: 0,
            sent: 10,
        }),
        cleanable: Some((3 * GB, 5 * GB)),
        ..Default::default()
    }
}

/// The two findings of the design mockups: slow RAM, and a slow display on battery power.
pub fn typical() -> Snapshot {
    let mut s = healthy();
    s.ram.modules = vec![module("DIMM A", 4800), module("DIMM B", 4800)];
    s.displays[0].hz = 60;
    s
}

/// Everything wrong at once, so each fix has something to do.
pub fn troubled() -> Snapshot {
    let mut s = typical();
    s.power.plan = crate::win::power::POWER_SAVER.into();
    s.power.plan_name = "Power saver".into();
    s.power.mode_ac = crate::win::power::MODE_EFFICIENCY.into();
    s.pending_reboot = true;
    s.trim_on = Some(false);
    s.volumes[0].free = 20 * GB;
    s.disks[0].health.as_mut().unwrap().critical = true;
    s.battery.as_mut().unwrap().full_mwh = 38_000;
    s.gpus[0].driver_date = NOW - 500 * DAY;
    s.gpu_choices = vec![(r"C:\Games\Demo\demo.exe".into(), "GpuPreference=1;".into())];
    (s.adapters[0].power_saving, s.adapters[0].power_caps) = (Some(true), 0);
    s.online.as_mut().unwrap().dns[0].2 = Some(80.0);
    s.startup[0].cost = Some(4.0);
    let dvr = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
    for (set, v) in [
        (Setting::user(dvr, "HistoricalCaptureEnabled"), 1),
        (Setting::machine(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode"), 1),
    ] {
        s.settings.retain(|(k, _)| *k != set);
        s.settings.push((set, Value::Dword(v)));
    }
    s.settings.retain(|(k, _)| *k != Setting::Animations);
    s.settings.push((Setting::Animations, Value::Dword(1)));
    s.overlays = vec!["Xbox Game Bar".into(), "Steam".into()];
    s.driver_crashes = vec![(NOW - DAY, "stopped responding and recovered".into()); 3];
    let cap = |id: &str, ac| Setting::Processor { plan: crate::win::power::POWER_SAVER.into(), id: id.into(), ac };
    s.settings
        .extend([(cap(crate::win::power::MAX_STATE, true), Value::Dword(80)), (cap(crate::win::power::BOOST, true), Value::Dword(0))]);
    let w = s.watch.as_mut().unwrap();
    let hog = |name: &str| AppWatch { windowed: false, focused: false, yours: false, ..app(name, 1, 0.5, 0.3) };
    w.apps.push(AppWatch { cpu: 18.0, ..hog("Updater") });
    w.apps.push(AppWatch { eco: true, ..app("Slow Editor", 1, 2.0, 0.2) });
    w.apps.push(AppWatch { cores: (0..22).map(|i| if i < 12 { 0.0 } else { 9.0 }).collect(), ..app("Renderer", 1, 4.0, 0.2) });
    w.apps.push(AppWatch { disk_bps: 40e6, net_bps: 5e6, ..hog("Sync") });
    w.apps.push(AppWatch { gpu: 12.0, gpu_luid: 2, ..hog("Wallpaper") });
    // In a game folder, so nobody has to list it.
    w.apps.push(AppWatch {
        path: r"C:\Program Files (x86)\Steam\steamapps\common\Game\Game.exe".into(),
        gpu: 45.0,
        gpu_3d: 45.0,
        gpu_luid: 1,
        ..app("Game", 1, 9.0, 2.0)
    });
    w.apps.push(AppWatch { mem: (0..60).map(|i| GB + i * 20 * MB).collect(), ..hog("Leaky") });
    s
}

/// Finds one check's findings on a PC.
pub fn run(id: &str, s: &Snapshot) -> Vec<super::model::Finding> {
    let c = super::model::checks().into_iter().find(|c| c.info().id == id).expect(id);
    c.run(s, &Default::default())
}
