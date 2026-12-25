//! Scenes: named sets of settings that are changed together and put back together.

use super::changes::{Kind, Log};
use super::config::Config;
use super::model::Change;
use super::prelude::same_exe;
use super::settings::{Setting, System, Value};
use super::snapshot::Snapshot;
use crate::win::gpu::{PREFS, with_high_performance};
use crate::win::power::{self, BALANCED, BOOST, MODE_BALANCED, MODE_EFFICIENCY, MODE_PERFORMANCE};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// What a scene sets. What it does not name stays as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Scene {
    /// "max", or a number of Hz.
    #[serde(deserialize_with = "text", skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    /// "efficiency", "balanced" or "performance", for mains and battery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Whether the processor may go above its base speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boost: Option<bool>,
    /// Listed games run on the dedicated card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub games_on_card: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animations: Option<bool>,
}

pub const FIELDS: [&str; 5] = ["refresh", "mode", "boost", "games_on_card", "animations"];

/// People write `refresh = 60` as well as `refresh = "60"`.
fn text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u32),
        Text(String),
    }
    Ok(Some(match Either::deserialize(d)? {
        Either::Number(n) => n.to_string(),
        Either::Text(s) => s,
    }))
}

const MODES: [(&str, &str); 3] = [("efficiency", MODE_EFFICIENCY), ("balanced", MODE_BALANCED), ("performance", MODE_PERFORMANCE)];

/// The scenes Triage comes with.
fn examples() -> BTreeMap<String, Scene> {
    let s = |refresh: &str, mode: &str| Scene { refresh: Some(refresh.into()), mode: Some(mode.into()), ..Default::default() };
    BTreeMap::from([
        ("game".into(), Scene { games_on_card: Some(true), ..s("max", "performance") }),
        ("battery".into(), s("60", "efficiency")),
        ("quiet".into(), Scene { boost: Some(false), mode: Some("efficiency".into()), ..Default::default() }),
    ])
}

/// The examples with the user's edits, and the user's own.
pub fn all(cfg: &Config) -> BTreeMap<String, Scene> {
    let mut out = examples();
    for (name, own) in cfg.scenes.clone() {
        let s = out.entry(name).or_default();
        *s = Scene {
            refresh: own.refresh.or(s.refresh.take()),
            mode: own.mode.or(s.mode.take()),
            boost: own.boost.or(s.boost),
            games_on_card: own.games_on_card.or(s.games_on_card),
            animations: own.animations.or(s.animations),
        };
    }
    out
}

/// Whether a name can stand in config.toml and on the command line.
pub fn good_name(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s != "off"
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
}

impl Scene {
    /// In plain words, one line for each part.
    pub fn words(&self) -> Vec<String> {
        let on = |b: bool| if b { "on" } else { "off" };
        let mut v = Vec::new();
        if let Some(r) = self.refresh.as_ref().filter(|r| !r.is_empty()) {
            v.push(if r == "max" { "highest refresh rate".into() } else { format!("{r} Hz") });
        }
        if let Some(m) = self.mode.as_ref().filter(|m| !m.is_empty()) {
            v.push(match m.as_str() {
                "efficiency" => "best efficiency".into(),
                "performance" => "best performance".into(),
                m => format!("power mode {m}"),
            });
        }
        v.extend(self.boost.map(|b| format!("processor boost {}", on(b))));
        v.extend(self.games_on_card.filter(|b| *b).map(|_| "listed games on the graphics card".into()));
        v.extend(self.animations.map(|b| format!("window animations {}", on(b))));
        v
    }
}

/// How the log names the changes of a scene.
pub const TITLE: &str = "Scene: ";
pub fn title(name: &str) -> String {
    format!("{TITLE}{name}")
}

/// The scene that is on, and its changes, newest first.
pub fn active(log: &Log) -> Option<(String, Vec<u32>)> {
    let name = |id: &u32| log.get(*id).and_then(|r| r.fix.strip_prefix(TITLE)).map(String::from);
    let ids: Vec<u32> = log.active().into_iter().filter(|i| name(i).is_some()).collect();
    Some((name(ids.first()?)?, ids))
}

#[derive(Default)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// What this PC cannot do, and why.
    pub notes: Vec<String>,
}

/// What switching to a scene changes on this PC. A scene that is on is left first, so everything
/// is compared with how the PC was before it.
pub fn plan(s: &Scene, facts: &Snapshot, programs: &[String], cfg: &Config, sys: &dyn System, log: &Log) -> Plan {
    let mut out = Plan::default();
    let left = active(log).map(|a| a.1).unwrap_or_default();
    // The oldest record of a setting holds the value from before any scene. It only comes back when
    // the scene's value is still there: what was set by hand since stays.
    let before = |x: &Setting| {
        let mine = |i: &&u32| matches!(log.get(**i).map(|r| &r.kind), Some(Kind::Setting { setting, .. }) if setting == x);
        let newest = log.get(*left.iter().find(mine)?)?;
        let Kind::Setting { old, new, .. } = &newest.kind else { return None };
        let now = sys.read(x).ok()?;
        if !log.newer_same(newest.id).is_empty() || now != *old && now != *new {
            return None;
        }
        left.iter().rev().find_map(|i| match &log.get(*i)?.kind {
            Kind::Setting { setting, old, .. } if setting == x => Some(old.clone()),
            _ => None,
        })
    };
    let set =
        |out: &mut Plan, label: String, setting: Setting, new: &dyn Fn(&Value) -> Value, words: &dyn Fn(&Value) -> String| match before(
            &setting,
        )
        .map_or_else(|| sys.read(&setting), Ok)
        {
            Ok(old) => {
                let new = new(&old);
                if new != old {
                    out.changes.push(Change { label, new_text: words(&new), old_text: words(&old), setting, new });
                }
            }
            Err(e) => out.notes.push(format!("{label}: n/a, {e}")),
        };
    let number = |n: u32| move |_: &Value| Value::Dword(n);
    let on = |v: &Value| if v.num() == Some(0) { "off" } else { "on" }.to_string();
    if let Some(m) = s.mode.as_deref().filter(|m| !m.is_empty()) {
        match MODES.iter().find(|x| x.0 == m) {
            None => out.notes.push(format!("Power mode: \"{m}\" is not efficiency, balanced or performance")),
            // Windows follows the mode only under Balanced.
            _ if facts.power.plan != BALANCED => {
                out.notes.push(format!("Power mode: n/a, the power plan \"{}\" does not follow it", facts.power.plan_name));
            }
            Some((_, guid)) => {
                for ac in [true, false].into_iter().filter(|ac| *ac || facts.power.battery) {
                    let label = format!("Power mode ({})", if ac { "plugged in" } else { "on battery" });
                    let words = |v: &Value| power::mode_name(v.text().unwrap_or_default()).to_string();
                    set(&mut out, label, Setting::ModeOn { ac }, &|_| Value::Text((*guid).into()), &words);
                }
            }
        }
    }
    if let Some(b) = s.boost {
        for ac in [true, false].into_iter().filter(|ac| *ac || facts.power.battery) {
            let label = format!("Processor boost ({})", if ac { "plugged in" } else { "on battery" });
            // Any boost mode above 0 is on, and stays the way it is.
            let new = move |old: &Value| match (b, old.num()) {
                (true, Some(0)) => Value::Dword(1),
                (false, _) => Value::Dword(0),
                _ => old.clone(),
            };
            set(&mut out, label, Setting::Processor { plan: facts.power.plan.clone(), id: BOOST.into(), ac }, &new, &on);
        }
    }
    if s.games_on_card == Some(true) {
        if !facts.hybrid() {
            out.notes.push("Games on the card: n/a, this PC has only one graphics chip".into());
        } else if cfg.games.list.is_empty() {
            out.notes.push("Games on the card: no games are listed in config.toml, under [games]".into());
        } else {
            for g in &cfg.games.list {
                let known = facts.gpu_choices.iter().map(|c| &c.0).chain(programs);
                let Some(path) = known.into_iter().find(|p| same_exe(p, g)) else {
                    out.notes.push(format!("{g}: Triage does not know where it is. Start it once, then try again"));
                    continue;
                };
                let words = |v: &Value| match crate::win::gpu::parse_pref(v.text().unwrap_or_default()) {
                    2 => "high performance",
                    1 => "power saving",
                    _ => "Windows decides",
                };
                let new = |old: &Value| Value::Text(with_high_performance(old.text().unwrap_or_default()));
                set(&mut out, format!("Graphics card for {g}"), Setting::user(PREFS, path), &new, &|v| words(v).into());
            }
        }
    }
    if let Some(b) = s.animations {
        set(&mut out, "Window animations".into(), Setting::Animations, &number(b as u32), &on);
    }
    // Last, so that the question whether the picture is there follows at once.
    if let Some(r) = s.refresh.as_deref().filter(|r| !r.is_empty()) {
        for d in &facts.displays {
            let hz = match r.parse::<u32>() {
                // 59 and 60 are the same rate with different rounding.
                Ok(n) => d.rates.iter().copied().filter(|x| x.abs_diff(n) <= 1).min_by_key(|x| x.abs_diff(n)),
                Err(_) if r == "max" => Some(d.max_hz).filter(|n| *n > 1),
                Err(_) => {
                    out.notes.push(format!("Refresh rate: \"{r}\" is not max or a number"));
                    break;
                }
            };
            let label = format!("Refresh rate of {}", d.title());
            match hz {
                Some(hz) => {
                    let new =
                        move |old: &Value| if old.num().is_some_and(|o| o.abs_diff(hz) <= 1) { old.clone() } else { Value::Dword(hz) };
                    set(&mut out, label, Setting::Refresh { device: d.device.clone() }, &new, &|v| format!("{v} Hz"));
                }
                None => out.notes.push(format!("{label}: n/a, it has no {r} Hz")),
            }
        }
    }
    out
}

/// The facts a plan needs, as they are now.
pub fn facts() -> Snapshot {
    Snapshot {
        power: power::read(),
        displays: crate::win::display::list(),
        gpus: crate::win::gpu::list(),
        gpu_choices: crate::win::gpu::preferences(),
        ..Default::default()
    }
}

/// How the PC is set now, as a scene.
pub fn current(facts: &Snapshot, sys: &dyn System) -> Scene {
    let ac = facts.power.on_ac;
    let read = |s: Setting| sys.read(&s).ok();
    Scene {
        refresh: facts.displays.first().map(|d| if d.hz == d.max_hz { "max".into() } else { d.hz.to_string() }),
        mode: MODES.iter().find(|m| m.1 == facts.power.mode()).map(|m| m.0.into()),
        boost: read(Setting::Processor { plan: facts.power.plan.clone(), id: BOOST.into(), ac }).and_then(|v| v.num()).map(|n| n > 0),
        games_on_card: None,
        animations: read(Setting::Animations).and_then(|v| v.num()).map(|n| n > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ops::{self, Job};
    use crate::core::paths::Paths;
    use crate::core::scan::Control;
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;

    fn pc() -> (Snapshot, MockSystem) {
        let mut s = crate::core::sample::healthy();
        s.displays[0].hz = 120;
        s.displays[0].max_hz = 165;
        s.displays[0].rates = vec![59, 120, 165];
        s.gpu_choices = vec![(r"C:\Games\Demo\demo.exe".into(), "SwapEffectUpgradeEnable=1;".into())];
        let mut m = MockSystem::default();
        let mut put = |k, v| m.values.insert(k, v);
        put(Setting::ModeOn { ac: true }, Value::Text(MODE_BALANCED.into()));
        put(Setting::ModeOn { ac: false }, Value::Text(MODE_BALANCED.into()));
        put(Setting::Refresh { device: s.displays[0].device.clone() }, Value::Dword(120));
        put(Setting::Animations, Value::Dword(1));
        put(Setting::user(PREFS, r"C:\Games\Demo\demo.exe"), Value::Text("SwapEffectUpgradeEnable=1;".into()));
        (s, m)
    }

    #[test]
    fn switching_scenes_and_leaving_restores_everything() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let mut cfg = Config::default();
        cfg.games.list = vec!["demo".into(), "other".into()];
        cfg.scenes.insert("battery".into(), Scene { animations: Some(false), ..Default::default() });
        let (s, mut sys) = pc();
        let at_first = sys.clone();
        let mut log = Log::open(paths.changes(), "s".into());
        let scenes = all(&cfg);
        assert_eq!(scenes["battery"].refresh.as_deref(), Some("60"), "an edit keeps the rest of the example");
        for name in ["game", "battery", "game", "battery"] {
            let p = plan(&scenes[name], &s, &[], &cfg, &sys, &log);
            let leave = active(&log).map(|a| a.1).unwrap_or_default();
            let sets = p.changes.into_iter().map(|c| (title(name), c)).collect();
            let done =
                ops::apply(&mut sys, &paths, &cfg, &mut log, &Job { sets, leave, ..Default::default() }, Control::new(), &mut |_| ());
            assert!(done.iter().all(|o| o.ok), "{done:?}");
            assert_eq!(active(&log).unwrap().0, name);
            let get = |k: &Setting| sys.values[k].to_string();
            let screen = Setting::Refresh { device: s.displays[0].device.clone() };
            let game = get(&Setting::user(PREFS, r"C:\Games\Demo\demo.exe"));
            if name == "game" {
                assert_eq!((get(&screen).as_str(), game.contains("GpuPreference=2")), ("165", true));
                assert_eq!(get(&Setting::ModeOn { ac: true }), MODE_PERFORMANCE);
                assert_eq!(p.notes.len(), 1, "the game nobody has seen: {:?}", p.notes);
            } else {
                assert_eq!((get(&screen).as_str(), game.contains("GpuPreference")), ("59", false), "nothing of the other scene stays");
                assert_eq!(get(&Setting::Animations), "0");
            }
        }
        let ids = active(&log).unwrap().1;
        ops::undo(&mut sys, &paths, &cfg, &mut log, &ids, Control::new(), &mut |_| ());
        assert_eq!(sys, at_first);
        assert!(active(&log).is_none());
    }

    #[test]
    fn what_was_set_by_hand_does_not_keep_a_scene_on() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let (s, mut sys) = pc();
        let (cfg, mut log) = (Config::default(), Log::open(paths.changes(), "s".into()));
        let scenes = all(&cfg);
        let sets: Vec<_> = plan(&scenes["game"], &s, &[], &cfg, &sys, &log).changes.into_iter().map(|c| (title("game"), c)).collect();
        ops::apply(&mut sys, &paths, &cfg, &mut log, &Job { sets, ..Default::default() }, Control::new(), &mut |_| ());
        let screen = Setting::Refresh { device: s.displays[0].device.clone() };
        sys.values.insert(screen.clone(), Value::Dword(144));
        let next = plan(&scenes["battery"], &s, &[], &cfg, &sys, &log);
        let hz = next.changes.iter().find(|c| c.setting == screen).unwrap();
        assert_eq!(hz.old_text, "144 Hz", "not the rate from before the scene");
        let ids = active(&log).unwrap().1;
        let done = ops::undo(&mut sys, &paths, &cfg, &mut log, &ids, Control::new(), &mut |_| ());
        assert!(done.iter().all(|o| o.ok) && done.iter().any(|o| o.message.starts_with("left at 144")), "{done:?}");
        assert!(active(&log).is_none() && sys.values[&screen] == Value::Dword(144));
    }

    #[test]
    fn what_a_pc_cannot_do_is_said() {
        let t = TempDir::new();
        let log = Log::open(t.path().join("c.jsonl"), "s".into());
        let (mut s, sys) = pc();
        let cfg = Config::default();
        s.power.plan = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c".into();
        s.displays[0].rates = vec![165];
        s.gpus.truncate(1);
        for scene in all(&cfg).values() {
            let p = plan(scene, &s, &[], &cfg, &sys, &log);
            assert!(!p.notes.is_empty() && p.changes.iter().all(|c| !matches!(c.setting, Setting::ModeOn { .. })));
        }
        let odd = Scene { refresh: Some("fast".into()), mode: Some("turbo".into()), ..Default::default() };
        let p = plan(&odd, &s, &[], &cfg, &sys, &log);
        assert_eq!((p.changes.len(), p.notes.len()), (0, 2));
        assert!(good_name("my-scene2") && !good_name("off") && !good_name("a b") && !good_name("") && !good_name("--x"));
    }
}
