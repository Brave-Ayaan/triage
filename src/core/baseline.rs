//! "What changed since it was fast?": a snapshot of a healthy PC, and the difference to now.

use super::bench::{Bench, compare};
use super::fmt::{dec, size};
use super::history::{History, percent};
use super::model::checks;
use super::paths::{Paths, replace_file};
use super::settings::{Setting, Value};
use super::snapshot::Snapshot;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Baseline {
    /// Unix seconds.
    pub taken: i64,
    pub startup: Vec<Start>,
    /// (name, whether it starts with Windows) of services that are not part of Windows.
    pub services: Vec<(String, bool)>,
    /// (path, on) of scheduled tasks that are not part of Windows.
    pub tasks: Vec<(String, bool)>,
    /// (name, version)
    pub apps: Vec<(String, String)>,
    pub drivers: Vec<(String, String)>,
    pub settings: Vec<(Setting, Value)>,
    pub plan: String,
    /// Power mode when plugged in, and on battery.
    pub modes: (String, String),
    /// Percent of the processor used by programs nobody opened, from the last full scan.
    pub tax: Option<f32>,
    pub free: u64,
    pub boot: Option<f32>,
    pub bench: Option<Bench>,
    pub mark: Option<super::mark::Mark>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub name: String,
    pub setting: Setting,
    pub on: bool,
    pub cost: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Speed,
    Startup,
    Settings,
    Drivers,
    Services,
    Apps,
    Space,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Speed => "SPEED",
            Group::Startup => "STARTS WITH WINDOWS",
            Group::Settings => "SETTINGS",
            Group::Drivers => "DRIVERS",
            Group::Services => "SERVICES AND TASKS",
            Group::Apps => "APPS",
            Group::Space => "SPACE",
        }
    }
}

/// Where the change can be looked at or turned back.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    None,
    Startup(Setting),
    Check(&'static str),
    Bench,
    Disk,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Difference {
    pub group: Group,
    pub what: String,
    pub old: String,
    pub new: String,
    /// Likely effect on speed, 0 to 100. Only used for the order: it is a judgement, not a measurement.
    pub weight: u32,
    /// It can only make the PC slower (true) or faster (false). `None` when nobody can tell.
    pub worse: Option<bool>,
    pub link: Link,
}

/// Services of a single sign-in end in a number that is new every time: "CDPUserSvc_1a2b3c".
fn stable(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((n, id)) if (4..=8).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit()) => n,
        _ => name,
    }
}

fn known<T: Clone>(mut v: Vec<(String, T)>) -> Vec<(String, T)> {
    v.sort_by_key(|x| x.0.to_lowercase());
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

impl Baseline {
    /// Reads the PC. Changes nothing.
    pub fn read(s: &Snapshot, paths: &Paths) -> Self {
        use crate::win::{pci, services, tasks};
        let outside = |exe: &str| super::collect::third_party(&super::collect::exe_of(exe), "");
        let listed = |set: Setting| s.startup.iter().any(|i| i.setting == set);
        // A service leaves the startup list when it is switched to manual, so it is noted here too.
        let services = services::list().into_iter().filter(|x| outside(&x.exe));
        let services = services.map(|x| (stable(&x.title).to_string(), x.start == 2));
        let tasks = tasks::all().into_iter().filter(|t| !listed(Setting::Task { path: t.0.clone() }));
        Self::of(s, &History::load(paths), services.collect(), tasks.collect(), pci::drivers())
    }

    pub fn of(
        s: &Snapshot,
        h: &History,
        services: Vec<(String, bool)>,
        tasks: Vec<(String, bool)>,
        drivers: Vec<(String, String)>,
    ) -> Self {
        Baseline {
            taken: s.taken,
            startup: s.startup.iter().map(|i| Start { name: i.name.clone(), setting: i.setting.clone(), on: i.on, cost: i.cost }).collect(),
            services: known(services),
            tasks: known(tasks),
            apps: known(s.apps.iter().map(|a| (a.name.clone(), a.version.clone())).collect()),
            drivers: known(drivers),
            settings: s.settings.clone(),
            plan: s.power.plan_name.clone(),
            modes: (s.power.mode_ac.clone(), s.power.mode_dc.clone()),
            tax: h.scans.iter().rev().find_map(|x| x.tax),
            free: s.system_volume().map_or(0, |v| v.free),
            boot: s.boot.ok().map(|b| b.total()).or(h.scans.iter().rev().find_map(|x| x.boot_s)),
            bench: h.benches.last().cloned(),
            mark: h.marks.iter().rev().find(|m| m.wrong.is_empty()).cloned(),
        }
    }

    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        let _ = std::fs::create_dir_all(&paths.data);
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        replace_file(&paths.baseline(), &text).map_err(|e| format!("the baseline could not be saved: {e}"))
    }

    /// `Ok(None)` when none was saved.
    pub fn load(paths: &Paths) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(paths.baseline()) {
            Ok(t) => serde_json::from_str(&t).map(Some).map_err(|_| "the saved baseline is damaged. Save a new one".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("the baseline could not be read: {e}")),
        }
    }
}

/// Items of `new` that `old` lacks, items that are gone, and items with another value.
#[allow(clippy::type_complexity)]
fn sides<'a, T: PartialEq>(
    old: &'a [(String, T)],
    new: &'a [(String, T)],
) -> (Vec<&'a (String, T)>, Vec<&'a (String, T)>, Vec<(&'a str, &'a T, &'a T)>) {
    let find = |v: &'a [(String, T)], n: &str| v.iter().find(|x| x.0 == n);
    (
        new.iter().filter(|x| find(old, &x.0).is_none()).collect(),
        old.iter().filter(|x| find(new, &x.0).is_none()).collect(),
        old.iter().filter_map(|o| find(new, &o.0).filter(|n| n.1 != o.1).map(|n| (o.0.as_str(), &o.1, &n.1))).collect(),
    )
}

fn on(b: bool) -> String {
    if b { "on" } else { "off" }.into()
}

fn seconds(v: Option<f32>) -> String {
    v.map_or("n/a".into(), |v| format!("{} s of CPU at the start", dec(v as f64, 1)))
}

/// Every change, the ones that most likely matter first.
pub fn diff(old: &Baseline, new: &Baseline) -> Vec<Difference> {
    let mut out = Vec::new();
    let mut add = |group, what: String, old: String, new: String, weight: f32, worse, link| {
        out.push(Difference { group, what, old, new, weight: weight.clamp(1.0, 100.0) as u32, worse, link })
    };

    // The same run on both sides says nothing.
    if let (Some(a), Some(b)) = (&old.bench, &new.bench)
        && a.time != b.time
    {
        let c = compare(a, b, false);
        for (p, x, y, d) in c.rows.iter().filter(|r| r.3.abs() >= r.0.noise()) {
            // Runs in different conditions differ for their own reasons.
            let (note, weight) =
                if c.differs.is_empty() { (String::new(), 60.0 + d.abs() as f32 * 200.0) } else { (format!(" ({})", c.differs[0]), 20.0) };
            let worse = c.differs.is_empty().then_some(*d < 0.0);
            add(
                Group::Speed,
                format!("{}, benchmark: {}{note}", p.title(), percent(*d)),
                p.text(*x),
                p.text(*y),
                weight,
                worse,
                Link::Bench,
            );
        }
    }
    if let (Some(a), Some(b)) = (old.boot, new.boot)
        && (a - b).abs() >= 2.0
    {
        let what = if b > a { "Windows starts slower" } else { "Windows starts faster" };
        let s = |v: f32| format!("{} s", dec(v as f64, 1));
        add(Group::Speed, what.into(), s(a), s(b), 50.0 + (b - a).abs() * 2.0, Some(b > a), Link::Check("boot_time"));
    }
    if let (Some(a), Some(b)) = (old.tax, new.tax)
        && (a - b).abs() >= 1.0
    {
        let what = if b > a { "More background CPU use" } else { "Less background CPU use" };
        let s = |v: f32| format!("{}%", dec(v as f64, 1));
        add(Group::Speed, what.into(), s(a), s(b), 50.0 + (b - a).abs() * 4.0, Some(b > a), Link::Check("background_tax"));
    }

    // Services are in both lists, because one that is switched to manual leaves the startup list.
    let service = |b: &Baseline, n: &str| b.startup.iter().any(|x| matches!(x.setting, Setting::Service { .. }) && stable(&x.name) == n);
    let still = |b: &Baseline, x: &Start| {
        let there = matches!(x.setting, Setting::Service { .. }) && b.services.iter().any(|s| s.0 == stable(&x.name));
        if there { Some("off") } else { None }
    };
    for n in &new.startup {
        let link = Link::Startup(n.setting.clone());
        let cost = n.cost.unwrap_or(0.0);
        match old.startup.iter().find(|o| o.setting == n.setting) {
            None if n.on => add(
                Group::Startup,
                n.name.clone(),
                still(old, n).unwrap_or("not there").into(),
                seconds(n.cost),
                45.0 + cost * 8.0,
                Some(true),
                link,
            ),
            Some(o) if o.on != n.on => add(Group::Startup, n.name.clone(), on(o.on), on(n.on), 40.0 + cost * 8.0, Some(n.on), link),
            _ => {}
        }
    }
    for o in old.startup.iter().filter(|o| o.on && !new.startup.iter().any(|n| n.setting == o.setting)) {
        add(Group::Startup, o.name.clone(), "on".into(), still(new, o).unwrap_or("gone").into(), 10.0, Some(false), Link::None);
    }

    let all: Vec<_> = checks().into_iter().map(|c| (c.info(), c.reads())).collect();
    for (s, was) in &old.settings {
        let Some((_, now)) = new.settings.iter().find(|n| n.0 == *s).filter(|n| n.1 != *was) else { continue };
        let owner = all.iter().find(|c| c.1.contains(s)).map(|c| c.0);
        let name = owner.map_or(s.to_string(), |i| i.name.to_string());
        let weight = if s.affects_speed() { 70.0 } else { 25.0 };
        add(Group::Settings, name, was.to_string(), now.to_string(), weight, None, owner.map_or(Link::None, |i| Link::Check(i.id)));
    }
    if old.plan != new.plan {
        add(Group::Settings, "Power plan".into(), old.plan.clone(), new.plan.clone(), 70.0, None, Link::Check("power_mode"));
    }
    for (a, b, when) in [(&old.modes.0, &new.modes.0, "plugged in"), (&old.modes.1, &new.modes.1, "on battery")] {
        if a != b {
            let n = |g: &str| crate::win::power::mode_name(g).to_string();
            add(Group::Settings, format!("Power mode {when}"), n(a), n(b), 70.0, None, Link::Check("power_mode"));
        }
    }

    // A baseline of an older Triage, or a list Windows did not give, is not "everything is new".
    let both = |a: usize, b: usize| a > 0 && b > 0;
    if both(old.drivers.len(), new.drivers.len()) {
        let (more, _, other) = sides(&old.drivers, &new.drivers);
        for (n, a, b) in other {
            add(Group::Drivers, n.into(), a.clone(), b.clone(), 40.0, None, Link::None);
        }
        for (n, v) in more {
            add(Group::Drivers, n.clone(), "not there".into(), v.clone(), 15.0, None, Link::None);
        }
    }
    for (list, was, what) in [(&new.services, &old.services, "service"), (&new.tasks, &old.tasks, "scheduled task")] {
        let (more, less, other) = sides(was, list);
        // Told above.
        let told = |n: &str| what == "service" && (service(old, n) || service(new, n));
        for (n, v) in more.into_iter().filter(|x| !told(&x.0)) {
            add(
                Group::Services,
                format!("New {what}: {n}"),
                "not there".into(),
                on(*v),
                if *v { 30.0 } else { 5.0 },
                v.then_some(true),
                Link::None,
            );
        }
        for (n, a, b) in other.into_iter().filter(|x| !told(x.0)) {
            add(Group::Services, format!("{n} ({what})"), on(*a), on(*b), 25.0, Some(*b), Link::None);
        }
        for (n, _) in less.into_iter().filter(|x| !told(&x.0)) {
            add(Group::Services, format!("{n} ({what})"), "there".into(), "gone".into(), 4.0, None, Link::None);
        }
    }
    if both(old.apps.len(), new.apps.len()) {
        let (more, less, other) = sides(&old.apps, &new.apps);
        let v = |s: &str| if s.is_empty() { "there".to_string() } else { s.to_string() };
        for (n, x) in more {
            add(Group::Apps, n.clone(), "not there".into(), v(x), 12.0, None, Link::None);
        }
        for (n, a, b) in other {
            add(Group::Apps, n.into(), v(a), v(b), 3.0, None, Link::None);
        }
        for (n, x) in less {
            add(Group::Apps, n.clone(), v(x), "gone".into(), 2.0, None, Link::None);
        }
    }
    let gone = old.free.abs_diff(new.free);
    if old.free > 0 && new.free > 0 && gone >= 1 << 30 {
        let what = format!("{} {}", size(gone), if new.free < old.free { "less free space" } else { "more free space" });
        // A drive only gets slow when it is nearly full.
        let weight = if new.free < 20 << 30 { 55.0 } else { 14.0 };
        add(Group::Space, what, size(old.free), size(new.free), weight, None, Link::Disk);
    }
    out.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| (a.group, &a.what).cmp(&(b.group, &b.what))));
    out
}

/// The differences by group. The group with the change that matters most comes first.
pub fn grouped(list: &[Difference]) -> Vec<(Group, Vec<&Difference>)> {
    let mut v: Vec<(Group, Vec<&Difference>)> = Vec::new();
    for d in list {
        match v.iter_mut().find(|g| g.0 == d.group) {
            Some(g) => g.1.push(d),
            None => v.push((d.group, vec![d])),
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bench::Part;
    use crate::core::sample;
    use crate::core::scan::ScanLine;
    use crate::testutil::TempDir;

    fn base() -> (Baseline, Snapshot) {
        let s = sample::healthy();
        let line = ScanLine { time: 1, quick: false, health: 90, problems: 0, to_fix: 0, boot_s: Some(9.0), free: 1, tax: Some(2.0) };
        let h = History { scans: vec![line], benches: vec![], marks: vec![] };
        let b = Baseline::of(&s, &h, vec![("Helper".into(), true)], vec![(r"\Sync".into(), true)], vec![("Card".into(), "1.0".into())]);
        (b, s)
    }

    #[test]
    fn the_same_pc_has_no_differences() {
        let (b, _) = base();
        assert_eq!(diff(&b, &b), []);
    }

    #[test]
    fn every_kind_of_change_is_listed_and_ranked() {
        let (old, _) = base();
        let mut new = old.clone();
        new.startup[0].on = false;
        new.startup.push(Start { name: "Launcher".into(), setting: Setting::user("Run", "L"), on: true, cost: Some(3.0) });
        new.services.push(("Vendor Service".into(), true));
        new.tasks[0].1 = false;
        new.drivers[0].1 = "2.0".into();
        new.apps.push(("Toolbar".into(), "5".into()));
        new.tax = Some(6.5);
        new.boot = Some(19.0);
        new.free -= 90 << 30;
        new.plan = "Power saver".into();
        let d = diff(&old, &new);
        let at = |s: &str| d.iter().position(|x| x.what.contains(s)).unwrap_or_else(|| panic!("{s} missing in {d:#?}"));
        assert!(at("starts slower") < at("Launcher") && at("Launcher") < at("Card") && at("Card") < at("Toolbar"));
        assert!(at("More background") < at("Vendor Service") && at("Power plan") < at("Vendor Service"));
        assert_eq!(d[at("Launcher")].link, Link::Startup(Setting::user("Run", "L")));
        assert_eq!((d[at("Launcher")].worse, d[at("Chat")].worse, d[at("Card")].worse), (Some(true), Some(false), None));
        assert_eq!(d[at("less free space")].link, Link::Disk);
        assert_eq!(d.len(), 10);
        assert_eq!(grouped(&d).iter().map(|g| g.1.len()).sum::<usize>(), d.len());
        assert_eq!(grouped(&d)[0].0, d[0].group);
    }

    #[test]
    fn a_service_that_was_switched_is_told_once() {
        let (mut auto, _) = base();
        let start = |on| Start { name: "Helper".into(), setting: Setting::Service { name: "helper".into() }, on, cost: None };
        let mut manual = auto.clone();
        auto.startup.push(start(true));
        manual.services[0].1 = false;
        let told = |a: &Baseline, b: &Baseline| diff(a, b).into_iter().map(|d| (d.old, d.new)).collect::<Vec<_>>();
        assert_eq!(told(&auto, &manual), [("on".into(), "off".into())]);
        assert_eq!(told(&manual, &auto).len(), 1);
        assert_eq!(told(&manual, &auto)[0].0, "off");
        // A baseline of an older Triage has it in the startup list only.
        let old = Baseline { services: vec![], ..auto.clone() };
        assert_eq!(told(&old, &auto), []);
    }

    #[test]
    fn missing_lists_are_not_changes() {
        let (new, _) = base();
        let old = Baseline { drivers: vec![], apps: vec![], tax: None, boot: None, free: 0, ..new.clone() };
        assert_eq!(diff(&old, &new), []);
    }

    #[test]
    fn a_benchmark_counts_only_beyond_its_noise() {
        let run = |time, v| Bench {
            time,
            parts: vec![(Part::CpuSingle, v), (Part::MemBandwidth, 100.0)],
            on_ac: true,
            plan: "p".into(),
            mode: "m".into(),
            temp_c: None,
            gpu_way: 1,
            boot: 0,
            skipped: vec![],
            heat: None,
        };
        let (mut old, _) = base();
        let mut new = old.clone();
        (old.bench, new.bench) = (Some(run(1, 1000.0)), Some(run(2, 800.0)));
        let d = diff(&old, &new);
        assert!(d.len() == 1 && d[0].worse == Some(true) && d[0].what.contains("-20"), "{d:?}");
        new.bench.as_mut().unwrap().on_ac = false;
        assert_eq!(diff(&old, &new)[0].worse, None, "on battery it says nothing about the PC");
    }

    #[test]
    fn it_is_saved_and_read_back() {
        let t = TempDir::new();
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        assert_eq!(Baseline::load(&p), Ok(None));
        let (b, _) = base();
        b.save(&p).unwrap();
        assert_eq!(Baseline::load(&p), Ok(Some(b)));
        std::fs::write(p.baseline(), "{").unwrap();
        assert!(Baseline::load(&p).is_err());
        assert_eq!((stable("Sync_1a2b3c"), stable("My_Service"), stable("Plain")), ("Sync", "My_Service", "Plain"));
    }
}
