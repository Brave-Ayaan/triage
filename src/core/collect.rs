//! Fills a snapshot from the real PC. Read-only.

use super::model;
use super::paths::env_dir;
use super::settings::{Hive, RealSystem, Setting, System, Value};
use super::snapshot::*;
use crate::win::{self, reg};
use serde::{Deserialize, Serialize};
use std::path::Path;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const PACKAGED: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

/// Everything except the watch, the network checks and the cleaner sizes.
pub fn snapshot() -> Snapshot {
    let (mut pc, mut ram) = win::firmware::parse(&win::firmware::raw());
    pc.name = win::net::computer_name();
    os(&mut pc);
    memory(&mut ram);
    let mut power = win::power::read();
    let battery = win::battery::read().map(|(b, rate)| {
        power.rate_mw = rate;
        b
    });
    pc.laptop |= battery.is_some();
    let elevated = win::security::elevated();
    let crashes = driver_crashes();
    let mut s = Snapshot {
        taken: win::now(),
        elevated,
        pc,
        cpu: cpu(),
        gpus: gpus(),
        displays: win::display::list(),
        ram,
        volumes: win::disks::volumes(),
        disks: win::disks::list(),
        trim_on: reg::dword(Hive::Machine, r"SYSTEM\CurrentControlSet\Control\FileSystem", "DisableDeleteNotification")
            .map(|v| v == 0)
            .or(Some(true)),
        power,
        battery,
        boot: Reading::NeedsAdmin,
        startup: startup(),
        apps: installed_apps(),
        adapters: win::net::adapters(),
        pending_reboot: pending_reboot(),
        gpu_choices: win::gpu::preferences(),
        store: store_apps(),
        settings: settings(),
        firmware_limits: firmware_limits(),
        benches: super::history::History::load(&super::paths::Paths::find()).benches.into_iter().filter(|b| b.heat.is_some()).collect(),
        no_crash_log: crashes.is_err(),
        driver_crashes: crashes.unwrap_or_default(),
        overlays: crate::checks::gpu::overlays::running(&win::procs::list(false).into_iter().map(|p| p.name).collect::<Vec<_>>()),
        ..Default::default()
    };
    if let Some(d) = s.system_disk().and_then(|d| d.health.clone()) {
        s.temps.push(("System drive".into(), d.temp_c));
    }
    if elevated {
        admin_readings().merge(&mut s);
    } else if let Some(r) = quick_boot() {
        r.merge(&mut s);
    }
    s
}

/// Reads the settings every check asked for.
fn settings() -> Vec<(Setting, Value)> {
    let mut v: Vec<(Setting, Value)> = Vec::new();
    for s in model::checks().iter().flat_map(|c| c.reads()) {
        if !v.iter().any(|(k, _)| *k == s)
            && let Ok(x) = RealSystem.read(&s)
        {
            v.push((s, x));
        }
    }
    // Which programs are exempt from power throttling is only known for those Triage exempted.
    let log = super::changes::Log::open(super::paths::Paths::find().changes(), String::new());
    v.extend(log.active().iter().filter_map(|id| match &log.get(*id)?.kind {
        super::changes::Kind::Setting { setting: s @ Setting::FullSpeed { .. }, new, .. } => Some((s.clone(), new.clone())),
        _ => None,
    }));
    v
}

fn os(pc: &mut Pc) {
    const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    pc.build = reg::text(Hive::Machine, NT, "CurrentBuildNumber").parse().unwrap_or(0);
    let mut name = reg::text(Hive::Machine, NT, "ProductName");
    if pc.build >= 22_000 {
        // Windows 11 still calls itself 10 here.
        name = name.replace("Windows 10", "Windows 11");
    }
    let version = reg::text(Hive::Machine, NT, "DisplayVersion");
    pc.os = format!("{name} {version}").trim().to_string();
    // SAFETY: no arguments.
    pc.uptime_s = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
}

fn memory(ram: &mut Ram) {
    use windows::Win32::System::ProcessStatus::*;
    let mut i = PERFORMANCE_INFORMATION::default();
    // SAFETY: `i` is passed with its own size.
    unsafe {
        let _ = GetPerformanceInfo(&mut i, size_of::<PERFORMANCE_INFORMATION>() as u32);
    }
    let page = i.PageSize as u64;
    ram.total = i.PhysicalTotal as u64 * page;
    ram.used = (i.PhysicalTotal - i.PhysicalAvailable) as u64 * page;
    ram.commit = i.CommitTotal as u64 * page;
    ram.commit_limit = i.CommitLimit as u64 * page;
    let key = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
    ram.page_files = reg::text(Hive::Machine, key, "ExistingPageFiles")
        .lines()
        .map(|l| l.trim_start_matches(r"\??\").to_string())
        .filter(|l| !l.is_empty())
        .collect();
}

fn cpu() -> Cpu {
    use windows::Win32::System::SystemInformation::*;
    const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let mut c = Cpu {
        name: reg::text(Hive::Machine, KEY, "ProcessorNameString").trim().into(),
        base_mhz: reg::dword(Hive::Machine, KEY, "~MHz").unwrap_or(0),
        threads: win::procs::processors(),
        ..Default::default()
    };
    let mut classes = Vec::new();
    // (group, number, speed class, physical core) of every logical processor.
    let mut logical = Vec::new();
    // SAFETY: the buffer is aligned and sized by the first call; entries are walked by their own
    // Size field and only inside the returned length.
    unsafe {
        let mut n = 0;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut n);
        let mut buf = win::aligned(n as usize);
        let p = buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
        if GetLogicalProcessorInformationEx(RelationAll, Some(p), &mut n).is_ok() {
            let mut at = 0;
            while at < n as usize {
                // Entries can be shorter than the Rust type, so there is never a reference to a whole one.
                let e = p.byte_add(at);
                if (*e).Relationship == RelationProcessorCore {
                    let core = &raw const (*e).Anonymous.Processor;
                    classes.push((*core).EfficiencyClass);
                    // A core always belongs to exactly one group.
                    let m = (*core).GroupMask[0];
                    let class = (*core).EfficiencyClass;
                    logical.extend((0..64).filter(|b| m.Mask as u64 >> b & 1 == 1).map(|b| (m.Group, b, class, classes.len() as u16 - 1)));
                } else if (*e).Relationship == RelationCache && (*e).Anonymous.Cache.Level == 3 {
                    c.cache_mb += (*e).Anonymous.Cache.CacheSize / MB as u32;
                }
                at += ((*e).Size as usize).max(8);
            }
        }
    }
    c.cores = classes.len() as u32;
    let top = classes.iter().max().copied().unwrap_or(0);
    logical.sort();
    c.core = logical.iter().map(|l| l.3).collect();
    c.fast = logical.iter().map(|l| l.2 == top).collect();
    c.fast_cores = classes.iter().filter(|x| **x == top).count() as u32;
    c
}

fn pending_reboot() -> bool {
    let has = |path: &str, key: &str| reg::subkeys(Hive::Machine, path).iter().any(|k| k == key);
    has(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update", "RebootRequired")
        || has(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing", "RebootPending")
}

/// The program at the start of a command line: quoted, or up to ".exe".
pub fn exe_of(command: &str) -> String {
    let c = super::paths::expand(command.trim());
    if let Some(r) = c.strip_prefix('"') {
        return r.split('"').next().unwrap_or("").into();
    }
    // ASCII only: other letters can change their length, and the position would be wrong.
    match c.to_ascii_lowercase().find(".exe") {
        Some(i) => c.get(..i + 4).unwrap_or(&c).into(),
        None => c.split(' ').next().unwrap_or("").into(),
    }
}

/// Windows programs that start others. Their own name says nothing about what starts.
fn host(exe: &str) -> bool {
    let name = file_name(exe);
    ["rundll32.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "wscript.exe", "cscript.exe", "mshta.exe", "conhost.exe", "regsvr32.exe"]
        .contains(&name.as_str())
}

/// Task Manager's own on/off flag: an even first byte means on.
fn approved_on(v: &Value) -> bool {
    !matches!(v, Value::Bin(b) if b.first().is_some_and(|x| x & 1 == 1))
}

fn approved_value(on: bool) -> Value {
    let mut b = vec![0u8; 12];
    b[0] = if on { 2 } else { 3 };
    Value::Bin(b)
}

/// The services whose start Triage changed.
fn switched() -> Vec<String> {
    use super::changes::{Kind, Log};
    let log = Log::open(super::paths::Paths::find().changes(), String::new());
    let mine = log.active().into_iter().filter_map(|id| match &log.get(id)?.kind {
        Kind::Setting { setting: Setting::Service { name }, .. } => Some(name.clone()),
        _ => None,
    });
    mine.collect()
}

/// The value of the newest change Triage made to this setting that is still in place.
pub fn last_set(s: &Setting) -> Option<super::settings::Value> {
    use super::changes::{Kind, Log};
    let log = Log::open(super::paths::Paths::find().changes(), String::new());
    log.active().into_iter().find_map(|id| match &log.get(id)?.kind {
        Kind::Setting { setting, new, .. } if setting == s => Some(new.clone()),
        _ => None,
    })
}

fn gpus() -> Vec<Gpu> {
    let (mut v, changes) = (win::gpu::list(), win::pci::driver_changes());
    for g in &mut v {
        g.changed = changes.iter().find(|c| c.0 == g.name).map_or(0, |c| c.1);
    }
    v
}

/// Stop codes that come from the display driver.
const DRIVER_STOPS: [(&str, &str); 4] = [
    ("0x00000116", "blue screen: the driver did not recover (0x116)"),
    ("0x00000117", "the driver stopped answering (0x117)"),
    ("0x00000119", "blue screen: graphics scheduler (0x119)"),
    ("0x000000ea", "blue screen: the driver got stuck (0xEA)"),
];

/// "Display driver stopped responding and has recovered" (event 4101), and blue screens the display
/// driver caused (event 1001 names the stop code).
fn driver_crashes() -> Result<Vec<(i64, String)>, win::events::EventError> {
    let month = "TimeCreated[timediff(@SystemTime) <= 2592000000]";
    let read = |from: &str| win::events::query("System", &format!("*[System[{from} and {month}]]"), 100);
    let mut v: Vec<(i64, String)> = read("Provider[@Name='Display'] and EventID=4101")?
        .iter()
        .filter_map(|x| Some((win::events::time(x)?, "stopped responding and recovered".into())))
        .collect();
    for x in read("Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001")? {
        let low = x.to_lowercase();
        if let (Some(t), Some(s)) = (win::events::time(&x), DRIVER_STOPS.iter().find(|s| low.contains(s.0))) {
            v.push((t, s.1.into()));
        }
    }
    v.sort_by_key(|x| -x.0);
    Ok(v)
}

/// Event 37: "the speed of processor n is being limited by system firmware". One line per moment,
/// because every processor writes its own.
fn firmware_limits() -> Vec<(i64, u32)> {
    let filter = "*[System[Provider[@Name='Microsoft-Windows-Kernel-Processor-Power'] and EventID=37 and TimeCreated[timediff(@SystemTime) <= 604800000]]]";
    let mut v: Vec<(i64, u32)> = Vec::new();
    for x in win::events::query("System", filter, 2000).unwrap_or_default() {
        let (Some(t), s) = (win::events::time(&x), win::events::number(&x, "CapDurationInSeconds").unwrap_or(0.0) as u32) else { continue };
        match v.last_mut() {
            Some(l) if l.0 - t < 5 => l.1 = l.1.max(s),
            _ => v.push((t, s)),
        }
    }
    v
}

pub fn startup() -> Vec<StartupItem> {
    let mut out = Vec::new();
    let mut add = |name: &str, command: String, place: &str, hive: Hive, list: &str| {
        let path = format!(r"{APPROVED}\{list}");
        let exe = exe_of(&command);
        let (title, publisher) = win::procs::describe(&exe);
        let state = reg::read(hive, &path, name).unwrap_or(Value::Absent);
        out.push(StartupItem {
            name: if title.is_empty() || host(&exe) { name.trim_end_matches(".lnk").into() } else { title },
            publisher,
            place: place.into(),
            command,
            on: approved_on(&state),
            cost: None,
            disk: 0,
            delay: None,
            setting: Setting::Reg { hive, path, name: name.into() },
            on_value: approved_value(true),
            off_value: approved_value(false),
        });
    };
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    for (hive, path, place, list) in [
        (Hive::User, run, "Run key (you)", "Run"),
        (Hive::Machine, run, "Run key (all users)", "Run"),
        (Hive::Machine, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run key (all users)", "Run32"),
    ] {
        for (name, v) in reg::values(hive, path) {
            if let Some(cmd) = v.text().filter(|c| !c.is_empty()) {
                add(&name, cmd.into(), place, hive, list);
            }
        }
    }
    for (hive, dir) in [(Hive::User, env_dir("APPDATA")), (Hive::Machine, env_dir("ProgramData"))] {
        let dir = dir.join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != "desktop.ini" {
                let target = win::shell::shortcut_target(&e.path()).unwrap_or_else(|| e.path().display().to_string());
                add(&n, format!("\"{target}\""), "Startup folder", hive, "StartupFolder");
            }
        }
    }
    for t in win::tasks::list() {
        let publisher = win::procs::describe(&super::paths::expand(&t.exe)).1;
        out.push(StartupItem {
            name: t.name,
            publisher: if publisher.is_empty() { t.author } else { publisher },
            place: "scheduled task".into(),
            command: t.exe,
            on: t.on,
            cost: None,
            disk: 0,
            delay: None,
            setting: Setting::Task { path: t.path },
            on_value: Value::Dword(1),
            off_value: Value::Dword(0),
        });
    }
    const AUTO: u32 = 2;
    const MANUAL: u32 = 3;
    // A service Triage switched off must stay in the list, or nobody finds the switch again.
    let ours = switched();
    for s in win::services::list().into_iter().filter(|s| s.start == AUTO || ours.contains(&s.name)) {
        let exe = exe_of(&s.exe);
        let publisher = win::procs::describe(&exe).1;
        if !third_party(&exe, &publisher) {
            continue;
        }
        out.push(StartupItem {
            name: s.title,
            publisher,
            place: if s.start == AUTO { "service" } else { "service, starts only when needed" }.into(),
            command: exe,
            on: s.start == AUTO,
            cost: None,
            disk: 0,
            delay: None,
            setting: Setting::Service { name: s.name },
            on_value: Value::Dword(AUTO),
            off_value: Value::Dword(MANUAL),
        });
    }
    for pkg in reg::subkeys(Hive::User, PACKAGED) {
        for task in reg::subkeys(Hive::User, &format!(r"{PACKAGED}\{pkg}")) {
            let path = format!(r"{PACKAGED}\{pkg}\{task}");
            let Some(state) = reg::dword(Hive::User, &path, "State") else { continue };
            // StartupTaskState: 0 off, 1 off by the user, 2 on. Policy states are left alone.
            if state > 2 {
                continue;
            }
            let full = pkg.split('_').next().unwrap_or(&pkg);
            let (publisher, name) = full.split_once('.').unwrap_or(("", full));
            out.push(StartupItem {
                name: spaced(name),
                publisher: spaced(publisher),
                place: "packaged app task".into(),
                command: pkg.clone(),
                on: state == 2,
                cost: None,
                disk: 0,
                delay: None,
                setting: Setting::user(&path, "State"),
                on_value: Value::Dword(2),
                off_value: Value::Dword(1),
            });
        }
    }
    out.sort_by_key(|i| (!i.on, i.name.to_lowercase()));
    out
}

/// "WindowsTerminal" to "Windows Terminal". Publisher ids of hex digits become "".
fn spaced(s: &str) -> String {
    if s.len() > 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    let mut out = String::new();
    let mut prev = ' ';
    for c in s.chars() {
        if c.is_uppercase() && prev.is_lowercase() {
            out.push(' ');
        }
        out.push(if c == '.' { ' ' } else { c });
        prev = c;
    }
    out
}

/// Services that belong to Windows or Microsoft are never listed as switchable.
pub fn third_party(exe: &str, publisher: &str) -> bool {
    let e = exe.to_lowercase();
    let win = env_dir("SystemRoot").to_string_lossy().to_lowercase();
    !e.is_empty()
        && !publisher.to_lowercase().contains("microsoft")
        && !e.contains(r"\microsoft\")
        && !e.contains("windows defender")
        && (!e.starts_with(&win) || e.contains(r"\driverstore\"))
        && Path::new(exe).is_absolute()
}

/// Programs in the list Windows shows under "Installed apps".
pub fn installed_apps() -> Vec<InstalledApp> {
    uninstall_entries(false)
}

/// Names of installed Store packages, such as "Contoso.PhotoApp".
fn store_apps() -> Vec<String> {
    let path = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let mut v: Vec<String> = reg::subkeys(Hive::User, path).iter().filter_map(|k| k.split('_').next()).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// Everything that may own a folder: installed programs, parts of programs that Windows hides
/// from its list, and whatever has a Start menu entry (portable programs often do).
pub fn all_apps() -> Vec<InstalledApp> {
    let mut out = uninstall_entries(true);
    for root in ["APPDATA", "ProgramData"].map(env_dir) {
        super::delete::walk(&root.join(r"Microsoft\Windows\Start Menu\Programs"), &mut |p, _| {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
                let name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                out.push(InstalledApp { name, ..Default::default() });
            }
            true
        });
    }
    out
}

/// Program files of everything that runs now, starts with Windows, or is a service or task.
pub fn programs_in_use() -> Vec<std::path::PathBuf> {
    let running = win::procs::list(false).into_iter().filter_map(|p| win::procs::path(p.pid));
    let starting = startup().into_iter().map(|i| exe_of(&i.command));
    let services = win::services::list().into_iter().map(|s| exe_of(&s.exe));
    let mut v: Vec<_> = running.chain(starting).chain(services).filter(|p| Path::new(p).is_absolute()).map(Into::into).collect();
    v.sort();
    v.dedup();
    v
}

fn uninstall_entries(hidden: bool) -> Vec<InstalledApp> {
    let used = last_used();
    let base = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out: Vec<InstalledApp> = Vec::new();
    for (h, p) in
        [(Hive::Machine, base), (Hive::Machine, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"), (Hive::User, base)]
    {
        for k in reg::subkeys(h, p) {
            let key = format!(r"{p}\{k}");
            let name = reg::text(h, &key, "DisplayName");
            if name.is_empty() || !hidden && reg::dword(h, &key, "SystemComponent") == Some(1) || out.iter().any(|a| a.name == name) {
                continue;
            }
            let mut location = reg::text(h, &key, "InstallLocation").trim_matches('"').trim_end_matches('\\').to_string();
            if location.is_empty() {
                let icon = reg::text(h, &key, "DisplayIcon");
                let icon = exe_of(icon.split(',').next().unwrap_or(""));
                location = Path::new(&icon).parent().map(|p| p.display().to_string()).unwrap_or_default();
            }
            let date = reg::text(h, &key, "InstallDate");
            let n = |a, b| date.get(a..b).and_then(|s: &str| s.parse().ok());
            out.push(InstalledApp {
                version: reg::text(h, &key, "DisplayVersion"),
                publisher: reg::text(h, &key, "Publisher"),
                size: reg::dword(h, &key, "EstimatedSize").unwrap_or(0) as u64 * 1024,
                last_used: match_use(&used, &name, &location),
                installed: n(0, 4).zip(n(4, 6)).zip(n(6, 8)).map(|((y, m), d)| win::events::days(y, m, d) * 86_400),
                name,
                location,
            });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

fn match_use(used: &[(String, i64)], name: &str, location: &str) -> Option<i64> {
    let (n, l) = (name.to_lowercase(), location.trim_end_matches('\\').to_lowercase() + "\\");
    used.iter().filter(|(p, _)| l.len() > 3 && p.starts_with(&l) || p.contains(&format!(r"\{n}.lnk"))).map(|(_, t)| *t).max()
}

/// Programs started from Explorer and when, which Windows records for the Start menu
/// (UserAssist: ROT13 names, a file time at byte 60).
pub fn last_used() -> Vec<(String, i64)> {
    let base = r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist";
    let known =
        [("{6d809377-6af0-444b-8957-a3773f02200e}", "ProgramW6432"), ("{7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e}", "ProgramFiles(x86)")];
    let mut out = Vec::new();
    for g in reg::subkeys(Hive::User, base) {
        for (n, v) in reg::values(Hive::User, &format!(r"{base}\{g}\Count")) {
            let Value::Bin(b) = v else { continue };
            let Some(t) = b.get(60..68).map(|x| u64::from_le_bytes(x.try_into().unwrap())).filter(|t| *t > 0) else {
                continue;
            };
            let mut path = rot13(&n).to_lowercase();
            for (id, var) in known {
                path = path.replace(id, &env_dir(var).to_string_lossy().to_lowercase());
            }
            out.push((path, win::filetime_to_unix(t)));
        }
    }
    out
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
            'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
            _ => c,
        })
        .collect()
}

/// What only administrators can read.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AdminReadings {
    pub boot: Option<Boot>,
    /// Programs that asked for a faster timer. Only measured when the user asked.
    pub timers: Option<Vec<(String, f32)>>,
    /// Why that did not work.
    #[serde(default)]
    pub timer_error: String,
    pub costs: Vec<Cost>,
}

/// What one program did at the last start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    /// Name or path.
    pub program: String,
    /// Seconds of processor time.
    pub cpu: f32,
    pub disk: u64,
    /// Seconds slower than usual, when Windows noticed that.
    pub delay: Option<f32>,
}

const DIAG: &str = "Microsoft-Windows-Diagnostics-Performance/Operational";

fn firmware_seconds() -> Option<f32> {
    reg::dword(Hive::Machine, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "FwPOSTTime")
        .filter(|ms| (1..300_000).contains(ms))
        .map(|ms| ms as f32 / 1000.0)
}

/// One boot event (id 100) as phases. Windows logs milliseconds.
fn boot_phases(xml: &str, firmware: Option<f32>) -> Option<Boot> {
    let s = |n| win::events::number(xml, n).map(|v| v as f32 / 1000.0);
    let main = s("MainPathBootTime")?;
    let signin = s("BootUserProfileProcessingTime").unwrap_or(0.0) + s("BootExplorerInitTime").unwrap_or(0.0);
    let signin = signin.min(main);
    let mut phases = Vec::new();
    if let Some(f) = firmware {
        phases.push(("firmware".to_string(), f));
    }
    phases.push(("Windows".into(), main - signin));
    phases.push(("sign-in".into(), signin));
    phases.push((Boot::AFTER.into(), s("BootPostBootTime").unwrap_or(0.0)));
    Some(Boot { at: win::events::time(xml)?, phases, history: vec![] })
}

/// Processor time and disk use at the last boot, from the file Task Manager's "startup impact" uses.
fn startup_info(xml: &str) -> Vec<Cost> {
    xml.split("<Process ")
        .skip(1)
        .filter_map(|p| {
            let name = p.split("Name=\"").nth(1)?.split('"').next()?;
            let number = |tag: &str| p.split(tag).nth(1)?.split('>').nth(1)?.split('<').next()?.trim().parse::<f64>().ok();
            let cpu = number("<CpuUsage")? as f32 / 1e6;
            Some(Cost { program: name.to_string(), cpu, disk: number("<DiskUsage").unwrap_or(0.0) as u64, delay: None })
        })
        .collect()
}

pub fn admin_readings() -> AdminReadings {
    let mut r = AdminReadings::default();
    let boots = win::events::query(DIAG, "*[System[EventID=100]]", 60).unwrap_or_default();
    if let Some(mut b) = boots.first().and_then(|x| boot_phases(x, firmware_seconds())) {
        // Older boots have no firmware time, so the history compares the Windows part only.
        b.history = boots.iter().rev().filter_map(|x| boot_phases(x, None)).map(|b| (b.at, b.total())).collect();
        r.boot = Some(b);
    }
    // The event is written when the start is over, so the start began that much earlier.
    let since = r.boot.as_ref().map(|b| b.at - b.phases.iter().map(|p| p.1).sum::<f32>() as i64 - 60);
    let dir = env_dir("SystemRoot").join(r"System32\WDI\LogFiles\StartupInfo");
    let newest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")))
        // A file from before the last start says nothing about it.
        .filter(|e| since.is_none_or(|t| e.metadata().and_then(|m| m.modified()).is_ok_and(|m| win::unix(m) >= t)))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    if let Some(b) = newest.and_then(|e| std::fs::read(e.path()).ok()) {
        let wide: Vec<u16> = b.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        r.costs = startup_info(&String::from_utf16_lossy(&wide));
    }
    // Apps Windows itself flagged as slower than usual (id 101). Without a recorded start there is
    // nothing to tell this start's events from older ones.
    let Some(since) = since else { return r };
    for x in win::events::query(DIAG, "*[System[EventID=101]]", 40).unwrap_or_default() {
        if win::events::time(&x).unwrap_or(0) < since {
            break;
        }
        if let (Some(n), Some(ms)) = (win::events::field(&x, "Name"), win::events::number(&x, "DegradationTime")) {
            let delay = Some(ms as f32 / 1000.0).filter(|s| *s > 0.0);
            match r.costs.iter_mut().find(|c| same_program(&c.program, &n)) {
                // Newest first, so the first one found counts.
                Some(c) => c.delay = c.delay.or(delay),
                None => r.costs.push(Cost { program: n, delay, ..Default::default() }),
            }
        }
    }
    r
}

fn file_name(p: &str) -> String {
    p.rsplit('\\').next().unwrap_or(p).to_lowercase()
}

/// Compares whole paths when both sides have one, and file names otherwise.
fn same_program(a: &str, b: &str) -> bool {
    if a.contains('\\') && b.contains('\\') {
        return a.eq_ignore_ascii_case(b);
    }
    let (a, b) = (file_name(a), file_name(b));
    !a.is_empty() && a == b
}

/// `C:\Program Files\WindowsApps\Maker.App_1.2_x64__abc\App.exe` belongs to package `Maker.App_abc`.
fn package_of(path: &str) -> Option<String> {
    let folder = path.to_lowercase().split_once(r"\windowsapps\")?.1.split('\\').next()?.to_string();
    let (name, id) = (folder.split('_').next()?, folder.rsplit('_').next()?);
    Some(format!("{name}_{id}"))
}

impl AdminReadings {
    pub fn merge(&self, s: &mut Snapshot) {
        s.timers = self.timers.clone().or(s.timers.take());
        s.timer_error = self.timer_error.clone();
        s.boot = self.boot.clone().map_or(Reading::Unavailable, Reading::Ok);
        let exes: Vec<String> = s.startup.iter().filter(|i| i.on).map(|i| exe_of(&i.command)).collect();
        for i in &mut s.startup {
            (i.cost, i.disk, i.delay) = (None, 0, None);
            let exe = exe_of(&i.command);
            // Several items that start through the same program (rundll32, for example): nobody can
            // tell whose time it was, so none of them gets it.
            if !i.on || exes.iter().filter(|e| same_program(e, &exe)).count() > 1 {
                continue;
            }
            let mine =
                |c: &&Cost| same_program(&c.program, &exe) || package_of(&c.program).is_some_and(|p| p.eq_ignore_ascii_case(&i.command));
            for c in self.costs.iter().filter(mine) {
                if c.cpu > 0.0 {
                    i.cost = Some(i.cost.unwrap_or(0.0) + c.cpu);
                }
                i.disk += c.disk;
                i.delay = i.delay.or(c.delay);
            }
        }
    }
}

/// `None` keeps "needs admin". Reading the log fails the same way on every PC without rights,
/// but some organisations allow it, so it is tried once.
fn quick_boot() -> Option<AdminReadings> {
    match win::events::query(DIAG, "*[System[EventID=100]]", 1) {
        Err(win::events::EventError::Denied) => None,
        _ => Some(admin_readings()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_in_a_command() {
        assert_eq!(exe_of(r#""C:\A b\x.exe" --min"#), r"C:\A b\x.exe");
        assert_eq!(exe_of(r"C:\A b\x.exe -s"), r"C:\A b\x.exe");
        assert_eq!(exe_of("tool arg"), "tool");
        assert_eq!(exe_of("C:\\İİ\\x.EXE -s"), "C:\\İİ\\x.EXE");
        assert!(host(r"C:\Windows\System32\RunDll32.exe") && !host(r"C:\cmd.exe\tool.exe"));
        let used = [(r"c:\apps\foobar\x.exe".to_string(), 9)];
        assert_eq!(match_use(&used, "Foo", r"C:\Apps\Foo"), None, "another program's folder");
        assert_eq!(match_use(&used, "Foobar", r"C:\Apps\Foobar\"), Some(9));
    }

    #[test]
    fn task_manager_flags() {
        assert!(approved_on(&Value::Absent));
        assert!(approved_on(&approved_value(true)));
        assert!(!approved_on(&approved_value(false)));
        assert!(approved_on(&Value::Bin(vec![6])));
        assert!(!approved_on(&Value::Bin(vec![7])));
    }

    #[test]
    fn windows_services_are_not_third_party() {
        let win = env_dir("SystemRoot").join(r"System32\svchost.exe");
        assert!(!third_party(&win.to_string_lossy(), ""));
        assert!(!third_party(r"C:\ProgramData\Microsoft\Windows Defender\x.exe", "Microsoft Corporation"));
        assert!(!third_party("", ""));
        assert!(third_party(r"C:\Program Files\Acme\svc.exe", "Acme"));
    }

    #[test]
    fn boot_event_to_phases() {
        let d = |n: &str, v: u32| format!("<Data Name='{n}'>{v}</Data>");
        let xml = format!(
            "<TimeCreated SystemTime='2026-12-23T08:41:02.1Z'/>{}{}{}{}",
            d("MainPathBootTime", 5900),
            d("BootPostBootTime", 5200),
            d("BootUserProfileProcessingTime", 600),
            d("BootExplorerInitTime", 1000)
        );
        let b = boot_phases(&xml, Some(3.1)).unwrap();
        assert!((b.total() - 9.0).abs() < 0.01, "the desktop is there before the background work ends");
        let names: Vec<_> = b.phases.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(names, ["firmware", "Windows", "sign-in", Boot::AFTER]);
        assert!((b.phases[1].1 - 4.3).abs() < 0.01);
    }

    #[test]
    fn startup_costs_match_items() {
        let xml = r#"<StartupData><Process Name="C:\Apps\Chat.exe" PID="4"><StartTime>x</StartTime>
            <DiskUsage Units="bytes">5</DiskUsage><CpuUsage Units="us">1400000</CpuUsage></Process></StartupData>"#;
        let costs = startup_info(xml);
        assert_eq!(costs, [Cost { program: r"C:\Apps\Chat.exe".into(), cpu: 1.4, disk: 5, delay: None }]);
        let mut s = Snapshot::default();
        s.startup.push(StartupItem {
            name: "Chat".into(),
            publisher: String::new(),
            place: String::new(),
            command: r#""C:\Apps\chat.exe" --hidden"#.into(),
            on: true,
            cost: None,
            disk: 0,
            delay: None,
            setting: Setting::PowerPlan,
            on_value: Value::Absent,
            off_value: Value::Absent,
        });
        let r = AdminReadings { costs, ..Default::default() };
        r.merge(&mut s);
        assert_eq!(s.startup[0].cost, Some(1.4));
        // The same file name in another folder is another program.
        s.startup[0].command = r"C:\Other\chat.exe".into();
        r.merge(&mut s);
        assert_eq!(s.startup[0].cost, None);
        // Two items behind one program: the time belongs to neither.
        s.startup[0].command = r"C:\Apps\chat.exe".into();
        s.startup.push(s.startup[0].clone());
        r.merge(&mut s);
        assert_eq!((s.startup[0].cost, s.startup[1].cost), (None, None));
        assert_eq!(package_of(r"C:\Program Files\WindowsApps\Maker.App_1.2_x64__abc\App.exe").as_deref(), Some("maker.app_abc"));
        assert_eq!(s.boot, Reading::Unavailable);
    }

    #[test]
    fn names_and_rot13() {
        assert_eq!(spaced("WindowsTerminal"), "Windows Terminal");
        assert_eq!(spaced("5319275A"), "");
        assert_eq!(rot13("Uryyb"), "Hello");
        let used = [(r"c:\apps\foo\foo.exe".to_string(), 5), (r"x\bar.lnk".to_string(), 9)];
        assert_eq!(match_use(&used, "Foo", r"C:\Apps\Foo"), Some(5));
        assert_eq!(match_use(&used, "Bar", ""), Some(9));
        assert_eq!(match_use(&used, "Baz", ""), None);
    }

    /// Reads the real PC. Nothing is changed.
    #[test]
    fn reads_this_pc() {
        let s = snapshot();
        assert!(s.ram.total > GB && s.cpu.cores > 0 && !s.pc.os.is_empty());
        assert!(s.system_volume().is_some_and(|v| v.total > v.free));
    }
}
