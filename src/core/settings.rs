//! Every setting Triage can read or change, behind one trait so fixes can be tested on a mock.

use super::investigate::edit;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hive {
    /// HKEY_CURRENT_USER
    User,
    /// HKEY_LOCAL_MACHINE (writing needs admin)
    Machine,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Setting {
    Reg {
        hive: Hive,
        path: String,
        name: String,
    },
    /// Service start type: 2 automatic, 3 manual, 4 disabled.
    Service {
        name: String,
    },
    /// Scheduled task on (1) or off (0), by full path.
    Task {
        path: String,
    },
    /// Refresh rate in Hz of a display device such as `\\.\DISPLAY1`.
    Refresh {
        device: String,
    },
    /// Active power plan, by GUID.
    PowerPlan,
    /// The plugged-in power mode, as older versions of Triage logged it.
    PowerMode,
    /// Windows power mode slider for one power source, by overlay GUID.
    ModeOn {
        ac: bool,
    },
    /// One processor setting of a power plan, by GUID, for one power source.
    Processor {
        plan: String,
        id: String,
        ac: bool,
    },
    /// Whether timers may wake the PC on battery, in one power plan: 0 no, 1 yes, 2 only important ones.
    WakeTimers {
        plan: String,
    },
    /// Whether a device may wake the PC (1) or not (0), by the name Windows lists it under.
    WakeDevice {
        name: String,
    },
    /// A program Windows may not slow down to save power: 1, or not set. Only administrators can
    /// see Windows' own list, so this reads what Triage itself changed.
    FullSpeed {
        exe: String,
    },
    /// One line of a settings file of the user, as text without its line break. Only the number in
    /// it can change.
    Line {
        file: String,
        line: u32,
    },
    /// Window animations, through SystemParametersInfo: 1 on, 0 off.
    Animations,
    /// IPv4 DNS servers of a network adapter, by interface GUID. Empty text means automatic.
    Dns {
        adapter: String,
    },
}

impl Setting {
    pub fn user(path: &str, name: &str) -> Self {
        Setting::Reg { hive: Hive::User, path: path.into(), name: name.into() }
    }
    pub fn machine(path: &str, name: &str) -> Self {
        Setting::Reg { hive: Hive::Machine, path: path.into(), name: name.into() }
    }
    /// Whether changing this can show up in the benchmark. Everything else is never credited for a
    /// better result: a refresh rate does not make memory faster.
    pub fn affects_speed(&self) -> bool {
        match self {
            _ if self.is_power() => true,
            Setting::Processor { .. } => true,
            Setting::Reg { path, .. } => path.contains("GraphicsDrivers") || path.contains(r"Control\Power"),
            _ => false,
        }
    }
    /// Whether this is the power plan or mode, which a benchmark notes down with its result.
    pub fn is_power(&self) -> bool {
        matches!(self, Setting::PowerPlan | Setting::PowerMode | Setting::ModeOn { .. })
    }
    /// Whether the new value does nothing until Windows restarts.
    pub fn needs_restart(&self) -> bool {
        matches!(self, Setting::Reg { path, name, .. } if path.contains("GraphicsDrivers") || name == "PnPCapabilities")
    }
    pub fn needs_admin(&self) -> bool {
        matches!(
            self,
            Setting::Reg { hive: Hive::Machine, .. }
                | Setting::Service { .. }
                | Setting::Task { .. }
                | Setting::Dns { .. }
                | Setting::Processor { .. }
                | Setting::FullSpeed { .. }
                | Setting::WakeTimers { .. }
                | Setting::WakeDevice { .. }
        )
    }
}

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Setting::Reg { hive, path, name } => {
                let h = if *hive == Hive::User { "HKCU" } else { "HKLM" };
                write!(f, "{h}\\{path}\\{name}")
            }
            Setting::Service { name } => write!(f, "service {name}"),
            Setting::Task { path } => write!(f, "task {path}"),
            Setting::Refresh { device } => write!(f, "refresh rate of {device}"),
            Setting::PowerPlan => write!(f, "power plan"),
            Setting::PowerMode => write!(f, "power mode"),
            Setting::ModeOn { ac } => write!(f, "power mode {}", if *ac { "when plugged in" } else { "on battery" }),
            Setting::Processor { id, ac, .. } => {
                write!(f, "processor setting {id} {}", if *ac { "when plugged in" } else { "on battery" })
            }
            Setting::WakeTimers { .. } => write!(f, "wake timers on battery"),
            Setting::WakeDevice { name } => write!(f, "waking by {name}"),
            Setting::FullSpeed { exe } => write!(f, "power throttling of {exe}"),
            Setting::Animations => write!(f, "window animations"),
            Setting::Line { file, line } => write!(f, "line {line} of {file}"),
            Setting::Dns { adapter } => write!(f, "DNS of adapter {adapter}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    /// The registry value does not exist. Writing this deletes the value, which is how undo
    /// restores a setting that was never set.
    Absent,
    Dword(u32),
    Text(String),
    Bin(Vec<u8>),
    /// Any other registry type, kept as it is so undo restores it exactly.
    Raw {
        kind: u32,
        data: Vec<u8>,
    },
}

impl Value {
    pub fn num(&self) -> Option<u32> {
        match self {
            Value::Dword(n) => Some(*n),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Absent => write!(f, "not set"),
            Value::Dword(n) => write!(f, "{n}"),
            Value::Text(s) if s.is_empty() => write!(f, "automatic"),
            Value::Text(s) => write!(f, "{s}"),
            Value::Bin(b) | Value::Raw { data: b, .. } => b.iter().try_for_each(|x| write!(f, "{x:02x}")),
        }
    }
}

pub trait System {
    fn read(&self, s: &Setting) -> Result<Value, String>;
    fn write(&mut self, s: &Setting, v: &Value) -> Result<(), String>;
    /// Makes a value that was put back last. Only some settings need more than the write.
    fn keep(&mut self, _: &Setting) -> Result<(), String> {
        Ok(())
    }
    /// Makes a System Restore point.
    fn restore_point(&mut self) -> Result<(), String>;
}

/// The real Windows settings.
pub struct RealSystem;

impl System for RealSystem {
    fn read(&self, s: &Setting) -> Result<Value, String> {
        use crate::win;
        match s {
            Setting::Reg { hive, path, name } => win::reg::read_exact(*hive, path, name),
            Setting::Service { name } => win::services::start_type(name).map(Value::Dword),
            Setting::Task { path } => win::tasks::enabled(path).map(|b| Value::Dword(b as u32)),
            Setting::Refresh { device } => win::display::refresh(device).map(Value::Dword),
            Setting::PowerPlan => win::power::plan().map(|p| Value::Text(p.0)),
            Setting::PowerMode => win::power::mode(true).map(Value::Text),
            Setting::ModeOn { ac } => win::power::mode(*ac).map(Value::Text),
            Setting::Processor { plan, id, ac } => win::power::processor(plan, id, *ac).map(Value::Dword),
            Setting::WakeTimers { plan } => win::power::wake_timers(plan).map(Value::Dword),
            Setting::WakeDevice { name } => win::sleep::may_wake(name).map(|b| Value::Dword(b as u32)),
            // Windows does not tell, so this is what Triage set last.
            Setting::FullSpeed { .. } => Ok(super::collect::last_set(s).unwrap_or(Value::Absent)),
            Setting::Animations => win::display::animations().map(|b| Value::Dword(b as u32)),
            Setting::Line { file, line } => edit::read(file.as_ref(), *line).map(Value::Text),
            Setting::Dns { adapter } => {
                let key = format!(r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{adapter}");
                let get = |n| win::reg::read(Hive::Machine, &key, n).map(|v| v.text().unwrap_or("").to_string());
                // A server chosen for one network in Settings wins over the adapter's own.
                if !get("ProfileNameServer")?.is_empty() {
                    return Err("a DNS server was chosen for this network in Settings. Change it there: Network & internet, \
                                then the network, then DNS server assignment"
                        .into());
                }
                get("NameServer").map(Value::Text)
            }
        }
    }

    fn write(&mut self, s: &Setting, v: &Value) -> Result<(), String> {
        use crate::win;
        let bad = || format!("{v} is not a valid value for {s}");
        match s {
            Setting::Reg { hive, path, name } => win::reg::write(*hive, path, name, v),
            Setting::Service { name } => win::services::set_start_type(name, v.num().ok_or_else(bad)?),
            Setting::Task { path } => win::tasks::set_enabled(path, v.num().ok_or_else(bad)? != 0),
            Setting::Refresh { device } => win::display::set_refresh(device, v.num().ok_or_else(bad)?),
            Setting::PowerPlan => win::power::set_plan(v.text().ok_or_else(bad)?),
            Setting::PowerMode => win::power::set_mode(true, v.text().ok_or_else(bad)?),
            Setting::ModeOn { ac } => win::power::set_mode(*ac, v.text().ok_or_else(bad)?),
            Setting::Processor { plan, id, ac } => win::power::set_processor(plan, id, *ac, v.num().ok_or_else(bad)?),
            Setting::WakeTimers { plan } => win::power::set_wake_timers(plan, v.num().ok_or_else(bad)?),
            Setting::WakeDevice { name } => win::sleep::set_wake(name, v.num().ok_or_else(bad)? != 0),
            Setting::FullSpeed { exe } => win::power::set_full_speed(exe, v.num() == Some(1)),
            Setting::Animations => win::display::set_animations(v.num().ok_or_else(bad)? != 0),
            Setting::Line { file, line } => edit::write(file.as_ref(), *line, v.text().ok_or_else(bad)?),
            Setting::Dns { adapter } => win::net::set_dns(adapter, v.text().ok_or_else(bad)?),
        }
    }

    fn keep(&mut self, s: &Setting) -> Result<(), String> {
        match s {
            Setting::Refresh { device } => crate::win::display::keep_refresh(device),
            _ => Ok(()),
        }
    }

    fn restore_point(&mut self) -> Result<(), String> {
        crate::win::shell::restore_point("Before changes by Triage")
    }
}

/// An in-memory system for tests, with System Restore switched off. Unset registry values read as `Absent`, like the real one.
#[cfg(test)]
#[derive(Default, Clone, Debug, PartialEq)]
pub struct MockSystem {
    pub values: HashMap<Setting, Value>,
    /// Writes to these settings fail.
    pub broken: Vec<Setting>,
}

#[cfg(test)]
impl System for MockSystem {
    fn read(&self, s: &Setting) -> Result<Value, String> {
        Ok(self.values.get(s).cloned().unwrap_or(Value::Absent))
    }
    fn write(&mut self, s: &Setting, v: &Value) -> Result<(), String> {
        if self.broken.contains(s) {
            return Err("access denied".into());
        }
        if *v == Value::Absent {
            self.values.remove(s);
        } else {
            self.values.insert(s.clone(), v.clone());
        }
        Ok(())
    }
    fn restore_point(&mut self) -> Result<(), String> {
        Err("System Restore is off".into())
    }
}
