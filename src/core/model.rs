//! What a check is, what it finds, and how findings become a health score.

use super::config::Config;
use super::settings::{Setting, Value};
use super::snapshot::Snapshot;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, PartialOrd, Ord, Hash)]
pub enum Area {
    Cpu,
    Gpu,
    Memory,
    Storage,
    Thermals,
    Startup,
    Network,
    Windows,
    Sleep,
}

impl Area {
    pub const ALL: [Area; 9] =
        [Area::Cpu, Area::Gpu, Area::Memory, Area::Storage, Area::Thermals, Area::Startup, Area::Network, Area::Windows, Area::Sleep];

    pub fn title(self) -> &'static str {
        match self {
            Area::Cpu => "CPU",
            Area::Gpu => "GPU",
            Area::Memory => "MEMORY",
            Area::Storage => "STORAGE",
            Area::Thermals => "THERMALS & POWER",
            Area::Startup => "STARTUP & BOOT",
            Area::Network => "NETWORK",
            Area::Windows => "WINDOWS SETTINGS",
            Area::Sleep => "BATTERY & SLEEP",
        }
    }
}

/// Ordered from best to worst, so `max()` gives an area's overall status.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, PartialOrd, Ord)]
pub enum Severity {
    /// The check could not run here (no such hardware, or Windows does not expose it).
    Skipped,
    Fine,
    Info,
    Warn,
    Problem,
}

/// One setting to change. The old value is read when the preview opens, never guessed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub label: String,
    pub setting: Setting,
    pub new: Value,
    /// Plain words for the new value, for example "180 Hz".
    pub new_text: String,
    /// Plain words for the current value, for example "60 Hz".
    pub old_text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Fix {
    #[default]
    None,
    OneClick {
        changes: Vec<Change>,
        /// The trade-off, or what the user will notice.
        note: String,
        /// Optional tweaks are matters of taste: "fix all safe" leaves them alone.
        optional: bool,
    },
    Guided {
        steps: Vec<String>,
        note: String,
        /// A `ms-settings:` page or an official web page, opened only when asked.
        link: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    pub label: String,
    pub fraction: f32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub check: String,
    pub area: Area,
    pub severity: Severity,
    pub title: String,
    /// Estimated or measured effect, shown under the title.
    pub impact: String,
    pub what: String,
    pub why: String,
    pub evidence: Vec<(String, String)>,
    pub meter: Option<Meter>,
    pub fix: Fix,
    /// The check would say more if it ran with admin rights.
    pub needs_admin: bool,
}

impl Finding {
    pub fn new(info: &Info, severity: Severity, title: impl Into<String>) -> Self {
        Finding {
            check: info.id.into(),
            area: info.area,
            severity,
            title: title.into(),
            impact: String::new(),
            what: info.explain.into(),
            why: info.why.into(),
            evidence: Vec::new(),
            meter: None,
            fix: Fix::None,
            needs_admin: false,
        }
    }
    pub fn fine(info: &Info, title: impl Into<String>) -> Vec<Self> {
        vec![Self::new(info, Severity::Fine, title)]
    }
    pub fn skipped(info: &Info, reason: impl Into<String>) -> Vec<Self> {
        vec![Self::new(info, Severity::Skipped, info.name).what(reason)]
    }
    pub fn admin(info: &Info) -> Vec<Self> {
        let mut f = Self::new(info, Severity::Skipped, info.name)
            .what("Windows only shows this to administrators. Press A to rerun this check elevated.");
        f.needs_admin = true;
        vec![f]
    }
    pub fn what(mut self, s: impl Into<String>) -> Self {
        self.what = s.into();
        self
    }
    pub fn impact(mut self, s: impl Into<String>) -> Self {
        self.impact = s.into();
        self
    }
    pub fn ev(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.evidence.push((k.into(), v.into()));
        self
    }
    pub fn meter(mut self, label: &str, fraction: f32, text: impl Into<String>) -> Self {
        self.meter = Some(Meter { label: label.into(), fraction: fraction.clamp(0.0, 1.0), text: text.into() });
        self
    }
    pub fn guided(mut self, steps: &[&str], note: &str, link: Option<&str>) -> Self {
        self.fix = Fix::Guided { steps: steps.iter().map(|s| s.to_string()).collect(), note: note.into(), link: link.map(Into::into) };
        self
    }
    pub fn one_click(mut self, changes: Vec<Change>, note: &str) -> Self {
        self.fix = Fix::OneClick { changes, note: note.into(), optional: false };
        self
    }
    /// A toggle the user may like either way.
    pub fn toggle(mut self, change: Change, note: &str) -> Self {
        self.fix = Fix::OneClick { changes: vec![change], note: note.into(), optional: true };
        self
    }
    pub fn to_fix(&self) -> bool {
        self.severity >= Severity::Warn
    }
}

/// The fixed description of a check. `CHECKS.md` is generated from this.
pub struct Info {
    pub id: &'static str,
    pub area: Area,
    pub name: &'static str,
    /// What it looks at, in plain words.
    pub explain: &'static str,
    /// Why it slows a PC down.
    pub why: &'static str,
    /// What the fix does, or "" when there is none.
    pub fix: &'static str,
    /// Documentation the check is based on.
    pub source: &'static str,
}

pub trait Check: Sync {
    fn info(&self) -> &Info;
    /// Settings this check wants read into the snapshot.
    fn reads(&self) -> Vec<Setting> {
        Vec::new()
    }
    /// True when the check needs the 60-second watch.
    fn watches(&self) -> bool {
        false
    }
    /// True for checks that use the network. They only run when the user starts them.
    fn online(&self) -> bool {
        false
    }
    fn run(&self, snap: &Snapshot, cfg: &Config) -> Vec<Finding>;
}

/// The usual way to write a check: its description plus a function.
pub struct Simple {
    info: Info,
    run: fn(&Info, &Snapshot, &Config) -> Vec<Finding>,
    reads: fn() -> Vec<Setting>,
    watches: bool,
    online: bool,
}

impl Simple {
    pub const fn new(info: Info, run: fn(&Info, &Snapshot, &Config) -> Vec<Finding>) -> Self {
        Simple { info, run, reads: Vec::new, watches: false, online: false }
    }
    pub const fn reads(mut self, f: fn() -> Vec<Setting>) -> Self {
        self.reads = f;
        self
    }
    pub const fn watches(mut self) -> Self {
        self.watches = true;
        self
    }
    pub const fn online(mut self) -> Self {
        self.online = true;
        self
    }
}

impl Check for Simple {
    fn info(&self) -> &Info {
        &self.info
    }
    fn reads(&self) -> Vec<Setting> {
        (self.reads)()
    }
    fn watches(&self) -> bool {
        self.watches
    }
    fn online(&self) -> bool {
        self.online
    }
    fn run(&self, snap: &Snapshot, cfg: &Config) -> Vec<Finding> {
        if self.watches {
            let Some(w) = &snap.watch else {
                return Finding::skipped(&self.info, "This needs the 60-second watch. Press s for a full scan.");
            };
            if !w.samples.is_empty() && w.samples.iter().all(|s| s.blind) {
                let text = "Not measured: Windows' performance counters do not answer on this PC. Running \"lodctr /R\" as administrator repairs them.";
                return Finding::skipped(&self.info, text);
            }
        }
        if self.online && snap.online.is_none() {
            let how = "[online] Only runs when you press t. It then asks your DNS server, Cloudflare, Google and Quad9 for a few well-known names, and connects to Cloudflare (1.1.1.1). Nothing about your PC is sent.";
            return Finding::skipped(&self.info, how);
        }
        let mut all = (self.run)(&self.info, snap, cfg);
        if self.online {
            all.iter_mut().for_each(|f| f.evidence.push(("measured".into(), "[online], when you asked for it".into())));
        }
        all
    }
}

/// A setting, and what to say when it is off.
pub type Needs = (fn() -> Setting, &'static str);

/// A Windows on/off setting that is a matter of taste: explained, and switchable both ways.
pub struct Toggle {
    pub info: Info,
    pub settings: fn() -> Vec<Setting>,
    pub on: u32,
    pub off: u32,
    /// What Windows does when the value is not set.
    pub default_on: bool,
    /// Another setting without which this one does nothing: skipped with this text when it is 0.
    pub needs: Option<Needs>,
    /// Which state Triage has nothing to say about.
    pub quiet_when: bool,
    /// What switching it changes for the user.
    pub note: &'static str,
}

impl Check for Toggle {
    fn info(&self) -> &Info {
        &self.info
    }
    fn reads(&self) -> Vec<Setting> {
        (self.settings)().into_iter().chain(self.needs.map(|n| n.0())).collect()
    }
    fn run(&self, snap: &Snapshot, _: &Config) -> Vec<Finding> {
        if let Some((base, text)) = self.needs
            && snap.get(&base()).and_then(Value::num) == Some(0)
        {
            return Finding::skipped(&self.info, text);
        }
        let default = if self.default_on { self.on } else { self.off };
        let settings = (self.settings)();
        let values: Option<Vec<u32>> = settings.iter().map(|s| snap.num(s, default)).collect();
        let Some(values) = values else {
            return Finding::skipped(&self.info, "Windows did not let Triage read this setting.");
        };
        // Several values behind one switch count as on while any of them is on.
        let is_on = values.contains(&self.on);
        let word = |b: bool| if b { "on" } else { "off" };
        let new = if is_on { self.off } else { self.on };
        let many = settings.len() > 1;
        let changes = settings
            .iter()
            .zip(&values)
            .enumerate()
            .filter(|(_, (_, v))| **v != new)
            .map(|(n, (s, _))| Change {
                // Windows gives these values no names of their own.
                label: if many { format!("{} ({} of {})", self.info.name, n + 1, settings.len()) } else { self.info.name.into() },
                setting: s.clone(),
                new: Value::Dword(new),
                new_text: word(!is_on).into(),
                old_text: word(is_on).into(),
            })
            .collect();
        let severity = if is_on == self.quiet_when { Severity::Fine } else { Severity::Info };
        let title = format!("{}: {}", self.info.name, word(is_on));
        let mut f = Finding::new(&self.info, severity, title).ev("now", word(is_on));
        f.fix = Fix::OneClick { changes, note: self.note.into(), optional: true };
        vec![f]
    }
}

pub struct CheckEntry(pub &'static dyn Check);
inventory::collect!(CheckEntry);

/// All registered checks, in a stable order: by area, then by id.
pub fn checks() -> Vec<&'static dyn Check> {
    let mut v: Vec<_> = inventory::iter::<CheckEntry>.into_iter().map(|e| e.0).collect();
    v.sort_by_key(|c| (c.info().area, c.info().id));
    v
}

pub const PROBLEM_WEIGHT: u32 = 15;
pub const WARN_WEIGHT: u32 = 8;

/// 100 minus 15 per problem and 8 per thing worth fixing, never below 0.
pub fn health(findings: &[Finding]) -> u8 {
    let lost: u32 = findings
        .iter()
        .map(|f| match f.severity {
            Severity::Problem => PROBLEM_WEIGHT,
            Severity::Warn => WARN_WEIGHT,
            _ => 0,
        })
        .sum();
    100u32.saturating_sub(lost) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn health_formula() {
        let info = checks()[0].info();
        let f = |s| Finding::new(info, s, "x");
        assert_eq!(health(&[]), 100);
        assert_eq!(health(&[f(Severity::Warn), f(Severity::Warn), f(Severity::Info)]), 84);
        assert_eq!(health(&vec![f(Severity::Problem); 9]), 0);
    }

    #[test]
    fn every_check_is_documented_and_unique() {
        let all = checks();
        let mut ids: Vec<_> = all.iter().map(|c| c.info().id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(n, ids.len(), "duplicate check id");
        for c in all {
            let i = c.info();
            assert!(i.source.starts_with("https://"), "{} needs a source", i.id);
            assert!(!i.explain.is_empty() && !i.why.is_empty(), "{} needs text", i.id);
        }
    }

    /// CHECKS.md must not say "nothing to change" for a check that offers something.
    #[test]
    fn every_fix_is_described() {
        for s in [sample::healthy(), sample::typical(), sample::troubled()] {
            for c in checks() {
                let offers = c.run(&s, &Config::default()).iter().any(|f| f.fix != Fix::None);
                assert!(!offers || !c.info().fix.is_empty(), "{} has a fix but does not describe it", c.info().id);
            }
        }
    }

    #[test]
    fn broken_counters_are_not_a_quiet_pc() {
        let mut s = sample::troubled();
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.blind = true);
        for c in checks().iter().filter(|c| c.watches()) {
            assert!(c.run(&s, &Config::default()).iter().all(|f| f.severity == Severity::Skipped), "{}", c.info().id);
        }
    }

    /// With nothing readable, no check may panic or claim there is something to fix.
    #[test]
    fn empty_snapshot_is_quiet() {
        for c in checks() {
            for f in c.run(&Snapshot::default(), &Config::default()) {
                assert!(!f.to_fix(), "{} raised {:?} from no data", c.info().id, f.title);
            }
        }
    }
}
