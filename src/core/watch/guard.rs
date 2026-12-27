//! The one place where the watcher changes something. What it may change alone is a short list of
//! exact settings, checked here for every change, right before the engine writes it. Nothing in the
//! settings file or in the watcher's own files can make that list longer.

use super::Rule;
use crate::core::changes::Log;
use crate::core::config::Config;
use crate::core::model::Change;
use crate::core::ops::{self, Job};
use crate::core::paths::Paths;
use crate::core::prelude::same_exe;
use crate::core::scan::Control;
use crate::core::settings::{Hive, Setting, System, Value};
use crate::win::gpu::{PREFS, parse_pref, with_high_performance};
use crate::win::power::{MODE_BALANCED, MODE_EFFICIENCY, MODE_PERFORMANCE, parse_guid};

/// The session of its changes in the log, which is how every list knows who made them.
pub const SESSION: &str = "watcher";

/// Whether the watcher may make this change by itself. Everything that is not named here is only
/// ever told: closing programs, cleaning files, whatever needs an administrator, security, updates,
/// drivers, and lines of settings files.
pub fn check(rule: Rule, c: &Change, cfg: &Config) -> Result<(), String> {
    let no = || Err(format!("the watcher may not change {} by itself", c.setting));
    // First of all, so that no line below can let one through.
    if !rule.can_fix() || c.setting.needs_admin() {
        return no();
    }
    let game = |path: &str| cfg.games.list.iter().any(|g| same_exe(path, g));
    let good = match (&c.setting, &c.new) {
        (Setting::Refresh { .. }, Value::Dword(hz)) => rule == Rule::Refresh && (20..=1000).contains(hz),
        (Setting::PowerPlan, Value::Text(plan)) => rule == Rule::Mode && parse_guid(plan).is_some(),
        (Setting::ModeOn { .. }, Value::Text(m)) => {
            rule == Rule::Mode && [MODE_EFFICIENCY, MODE_BALANCED, MODE_PERFORMANCE].contains(&m.as_str())
                || rule == Rule::Heat && m == MODE_EFFICIENCY
        }
        (Setting::Animations, Value::Dword(0 | 1)) => rule == Rule::Scene,
        // Only the choice "high performance", and only for a game the user listed.
        (Setting::Reg { hive: Hive::User, path, name }, Value::Text(v)) => {
            matches!(rule, Rule::Game | Rule::Scene)
                && path == PREFS
                && game(name)
                && parse_pref(v) == 2
                && *v == with_high_performance(v)
                && v.len() < 512
        }
        _ => false,
    };
    if good { Ok(()) } else { no() }
}

/// The same change on top of what is there now. Windows keeps several choices for a program in one
/// text, and only the graphics card is ours.
pub fn now(c: &Change, is: &Value) -> Change {
    match (&c.setting, is) {
        (Setting::Reg { path, .. }, Value::Text(old)) if path == PREFS => {
            Change { new: Value::Text(with_high_performance(old)), ..c.clone() }
        }
        _ => c.clone(),
    }
}

/// Makes one change through the normal engine, which writes the old value to the log first, so it
/// can be undone like any other. Returns the number of the change.
pub fn fix(rule: Rule, title: &str, c: &Change, cfg: &Config, paths: &Paths, sys: &mut dyn System) -> Result<u32, String> {
    if super::mode(cfg, rule) != super::Mode::Fix {
        return Err("this rule only tells".into());
    }
    if cfg.broken {
        return Err("the settings file is damaged".into());
    }
    check(rule, c, cfg)?;
    let c = &now(c, &sys.read(&c.setting)?);
    check(rule, c, cfg)?;
    let mut log = Log::open(paths.changes(), SESSION.into());
    let before = log.records.last().map_or(0, |r| r.id);
    // One setting, no cleaning, nothing to leave, no restore point: nothing here can need more rights.
    let job = Job { sets: vec![(title.into(), c.clone())], ..Default::default() };
    let done = ops::apply(sys, paths, cfg, &mut log, &job, Control::new(), &mut |_| ());
    match done.first() {
        Some(o) if o.ok => {
            // It worked at this rate before, so it may also stay after the next sign-in.
            let _ = sys.keep(&c.setting);
            let id = log.records.iter().rev().find(|r| r.id > before && r.by_watcher()).map(|r| r.id);
            id.ok_or_else(|| o.message.clone())
        }
        Some(o) => Err(o.message.clone()),
        None => Err("it did not run".into()),
    }
}

/// Takes back one change of the watcher.
pub fn undo(id: u32, cfg: &Config, paths: &Paths, sys: &mut dyn System) -> Result<(), String> {
    let mut log = Log::open(paths.changes(), SESSION.into());
    if !log.get(id).is_some_and(|r| r.by_watcher()) {
        return Err("this is no change of the watcher".into());
    }
    let done = ops::undo(sys, paths, cfg, &mut log, &[id], Control::new(), &mut |_| ());
    if done.first().is_some_and(|o| o.ok) { Ok(()) } else { Err("it could not be taken back".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;

    fn change(setting: Setting, new: Value) -> Change {
        Change { label: "x".into(), setting, new, new_text: "b".into(), old_text: "a".into() }
    }

    fn eager() -> Config {
        let mut cfg = Config::default();
        cfg.games.list = vec!["demo.exe".into()];
        cfg.watcher.mode = "fix".into();
        cfg.watcher.rules = Rule::ALL.iter().map(|r| (r.id().to_string(), "fix".to_string())).collect();
        cfg
    }

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    /// Everything the spec says is never automatic, with a settings file that asks for all of it.
    #[test]
    fn nothing_on_the_never_list_is_changed_whatever_the_settings_say() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let cfg = eager();
        let user = |p: &str, n: &str| Setting::user(p, n);
        let never = [
            change(Setting::machine(r"SOFTWARE\Policies\Microsoft\Windows Defender", "DisableAntiSpyware"), Value::Dword(1)),
            change(Setting::machine(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode"), Value::Dword(2)),
            change(Setting::Service { name: "wuauserv".into() }, Value::Dword(4)),
            change(Setting::Service { name: "WinDefend".into() }, Value::Dword(4)),
            change(Setting::Task { path: r"\Updater".into() }, Value::Dword(0)),
            change(Setting::Dns { adapter: "x".into() }, text("1.1.1.1")),
            change(Setting::Processor { plan: "p".into(), id: "i".into(), ac: true }, Value::Dword(1)),
            change(Setting::FullSpeed { exe: r"C:\a.exe".into() }, Value::Dword(1)),
            change(Setting::Line { file: r"C:\a.toml".into(), line: 3 }, text("fps = 1")),
            change(user(r"Software\Microsoft\Windows\CurrentVersion\Run", "x"), text("evil.exe")),
            change(user(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run", "x"), Value::Bin(vec![3])),
            change(user(PREFS, r"C:\Games\other.exe"), text("GpuPreference=2;")),
            change(user(PREFS, r"C:\Games\demo.exe"), text("GpuPreference=1;")),
            change(user(PREFS, r"C:\Games\demo.exe"), Value::Absent),
            change(user(PREFS, "DirectXUserGlobalSettings"), text("GpuPreference=2;")),
            change(Setting::Refresh { device: "d".into() }, Value::Dword(5)),
            change(Setting::Refresh { device: "d".into() }, Value::Absent),
            change(Setting::ModeOn { ac: true }, text("whatever")),
            change(Setting::PowerPlan, text("whatever")),
            change(Setting::PowerMode, text(MODE_BALANCED)),
        ];
        let mut sys = MockSystem::default();
        for c in &never {
            for r in Rule::ALL {
                assert!(check(r, c, &cfg).is_err(), "{r:?} {c:?}");
                assert!(fix(r, "x", c, &cfg, &paths, &mut sys).is_err());
            }
        }
        // Nor does a rule that only tells get to use a change that is fine for another one.
        let fine = change(Setting::Refresh { device: "d".into() }, Value::Dword(165));
        for r in Rule::ALL.into_iter().filter(|r| !r.can_fix()) {
            assert!(fix(r, "x", &fine, &cfg, &paths, &mut sys).is_err());
        }
        assert!(sys.values.is_empty() && !paths.changes().exists(), "not even a line in the log");
        assert!(check(Rule::Refresh, &fine, &cfg).is_ok());
        let slower = |m| change(Setting::ModeOn { ac: true }, text(m));
        assert!(check(Rule::Heat, &slower(MODE_EFFICIENCY), &cfg).is_ok() && check(Rule::Heat, &slower(MODE_PERFORMANCE), &cfg).is_err());
        assert!(check(Rule::Game, &change(user(PREFS, r"C:\Games\Demo.exe"), text("A=1;GpuPreference=2;")), &cfg).is_ok());
    }

    #[test]
    fn a_fix_goes_through_the_engine_and_can_be_undone() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let mut cfg = eager();
        let screen = Setting::Refresh { device: "d".into() };
        let mut sys = MockSystem::default();
        sys.values.insert(screen.clone(), Value::Dword(60));
        let c = change(screen.clone(), Value::Dword(165));
        let id = fix(Rule::Refresh, "Refresh rate", &c, &cfg, &paths, &mut sys).unwrap();
        assert_eq!(sys.values[&screen], Value::Dword(165));
        let mut log = Log::open(paths.changes(), "s".into());
        assert!(log.get(id).unwrap().by_watcher());
        ops::undo(&mut sys, &paths, &cfg, &mut log, &[id], Control::new(), &mut |_| ());
        assert_eq!(sys.values[&screen], Value::Dword(60));
        // The mode is asked again here, not only where the change was thought up.
        cfg.watcher.rules.insert("refresh".into(), "tell".into());
        assert!(fix(Rule::Refresh, "x", &c, &cfg, &paths, &mut sys).is_err());
        cfg = eager();
        cfg.broken = true;
        assert!(fix(Rule::Refresh, "x", &c, &cfg, &paths, &mut sys).is_err());
        assert_eq!(sys.values[&screen], Value::Dword(60));
    }

    /// The watcher put a scene's rate back. Leaving the scene still ends where it began.
    #[test]
    fn leaving_a_scene_the_watcher_repaired_restores_the_start() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let cfg = eager();
        let screen = Setting::Refresh { device: "d".into() };
        let mut sys = MockSystem::default();
        sys.values.insert(screen.clone(), Value::Dword(120));
        let c = change(screen.clone(), Value::Dword(165));
        let title = crate::core::scene::title("game");
        let job = Job { sets: vec![(title.clone(), c.clone())], ..Default::default() };
        let mut log = Log::open(paths.changes(), "s".into());
        ops::apply(&mut sys, &paths, &cfg, &mut log, &job, Control::new(), &mut |_| ());
        sys.values.insert(screen.clone(), Value::Dword(60));
        fix(Rule::Refresh, &title, &c, &cfg, &paths, &mut sys).unwrap();
        let mut log = Log::open(paths.changes(), "s".into());
        let ids = crate::core::scene::active(&log).unwrap().1;
        assert_eq!(ids.len(), 2);
        let done = ops::undo(&mut sys, &paths, &cfg, &mut log, &ids, Control::new(), &mut |_| ());
        assert!(done.iter().all(|o| o.ok), "{done:?}");
        assert_eq!(sys.values[&screen], Value::Dword(120));
        assert!(log.active().is_empty());
    }
}
