//! The watcher: the only part of Triage that runs in the background. It is off until the user turns
//! it on, runs as a normal user, and only ever tells, unless a rule may fix something by itself.

pub mod control;
pub mod engine;
pub mod guard;
pub mod live;
pub mod ring;
pub mod store;

use super::config::Config;
use serde::{Deserialize, Serialize};

/// What the watcher looks for. The names are the ones in the settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Refresh,
    Mode,
    Scene,
    Game,
    Exempt,
    Throttle,
    Heat,
    Busy,
    Leak,
    Disk,
    Startup,
    Driver,
    Drain,
    Vram,
    Pinned,
}

impl Rule {
    pub const ALL: [Rule; 15] = [
        Rule::Refresh,
        Rule::Mode,
        Rule::Scene,
        Rule::Game,
        Rule::Exempt,
        Rule::Throttle,
        Rule::Heat,
        Rule::Busy,
        Rule::Leak,
        Rule::Disk,
        Rule::Startup,
        Rule::Driver,
        Rule::Drain,
        Rule::Vram,
        Rule::Pinned,
    ];

    /// The name in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            Rule::Refresh => "refresh",
            Rule::Mode => "mode",
            Rule::Scene => "scene",
            Rule::Game => "game",
            Rule::Exempt => "exempt",
            Rule::Throttle => "throttle",
            Rule::Heat => "heat",
            Rule::Busy => "busy",
            Rule::Leak => "leak",
            Rule::Disk => "disk",
            Rule::Startup => "startup",
            Rule::Driver => "driver",
            Rule::Drain => "drain",
            Rule::Vram => "vram",
            Rule::Pinned => "pinned",
        }
    }

    pub fn find(id: &str) -> Option<Rule> {
        Rule::ALL.into_iter().find(|r| r.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Rule::Refresh => "Refresh rate drops",
            Rule::Mode => "Power mode or plan changes",
            Rule::Scene => "A scene comes undone",
            Rule::Game => "A game on the slow graphics",
            Rule::Exempt => "An exempt program is slowed",
            Rule::Throttle => "The processor is held back",
            Rule::Heat => "High temperature",
            Rule::Busy => "A busy background program",
            Rule::Leak => "A program that keeps growing",
            Rule::Disk => "A drive is nearly full",
            Rule::Startup => "Something new at startup",
            Rule::Driver => "Display driver crash",
            Rule::Drain => "Battery drain while idle",
            Rule::Vram => "Graphics memory runs over",
            Rule::Pinned => "A pinned finding is back",
        }
    }

    /// When it speaks up, in plain words.
    pub fn about(self) -> &'static str {
        match self {
            Rule::Refresh => "plugged in, and a screen runs below the rate you or your scene chose",
            Rule::Mode => "it is no longer what you, your scene or Triage set last",
            Rule::Scene => "another program changed a setting of the scene that is on",
            Rule::Game => "a game from your list draws on the built-in graphics of a PC with two chips",
            Rule::Exempt => {
                "a program you exempted from power throttling runs in efficiency mode. Only tells: the fix needs an administrator"
            }
            Rule::Throttle => "busy, plugged in, and firmware keeps the processor below full speed for 3 minutes, where Windows says so",
            Rule::Heat => "3 minutes at 90 °C (PC), 85 °C (graphics card) or 78 °C (drive). A fix lowers the power mode until it is cool",
            Rule::Busy => "a program that is not in front keeps the processor busy for the time set in Settings",
            Rule::Leak => "memory (by 300 MB and 30%) or handles (by 3000 and half) of a program rise for an hour without coming back",
            Rule::Disk => "the same limits as the Free space check",
            Rule::Startup => "a program, service or task that starts with Windows was added",
            Rule::Driver => "Windows wrote down that the display driver stopped (event 4101)",
            Rule::Drain => "over 3% an hour asleep, or over 15% an hour while nobody uses the PC and no film runs (our own limits)",
            Rule::Vram => "a listed game filled the card's memory and borrows from the PC",
            Rule::Pinned => "a finding of Investigate you pinned costs as much as it did then",
        }
    }

    /// Whether the user may let it act alone: only what is safe, needs no administrator, and can be
    /// undone. `guard::check` decides again for every single change.
    pub fn can_fix(self) -> bool {
        matches!(self, Rule::Refresh | Rule::Mode | Rule::Scene | Rule::Game | Rule::Heat)
    }

    /// The check of the Doctor that explains it.
    pub fn check(self) -> Option<&'static str> {
        match self {
            Rule::Refresh => Some("refresh_rate"),
            Rule::Mode => Some("power_mode"),
            Rule::Game => Some("app_preference"),
            Rule::Throttle => Some("throttling"),
            Rule::Heat => Some("sustained_heat"),
            Rule::Busy => Some("background_hogs"),
            Rule::Disk => Some("free_space"),
            Rule::Driver => Some("driver_crashes"),
            Rule::Vram => Some("vram_pressure"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Off,
    Tell,
    Fix,
}

impl Mode {
    pub const NAMES: [&str; 3] = ["off", "tell", "fix"];

    pub fn parse(s: &str) -> Option<Mode> {
        Some([Mode::Off, Mode::Tell, Mode::Fix][Mode::NAMES.iter().position(|n| *n == s)?])
    }

    pub fn words(self) -> &'static str {
        ["off", "tell me", "tell me and fix"][self as usize]
    }
}

/// The switch for the whole watcher. A word nobody knows means off.
pub fn whole(cfg: &Config) -> Mode {
    Mode::parse(&cfg.watcher.mode).unwrap_or(Mode::Off)
}

/// What the settings file says for one rule. Without a word, or with a wrong one, it only tells.
pub fn chosen(cfg: &Config, rule: Rule) -> Mode {
    cfg.watcher.rules.get(rule.id()).and_then(|s| Mode::parse(s)).unwrap_or(Mode::Tell)
}

/// What the watcher really does for a rule: never more than the switch for the whole watcher allows,
/// and never a fix for a rule that may not have one.
pub fn mode(cfg: &Config, rule: Rule) -> Mode {
    let most = if rule.can_fix() { Mode::Fix } else { Mode::Tell };
    whole(cfg).min(chosen(cfg, rule)).min(most)
}

/// "12 min ago".
pub fn since(then: i64, now: i64) -> String {
    match (now - then).max(0) as u64 {
        0..60 => "just now".into(),
        s => format!("{} ago", super::fmt::span(s).trim_end_matches(" 0 min")),
    }
}

/// The names in `[watcher.rules]` that mean nothing.
pub fn unknown_rules(rules: &toml::Table) -> Vec<String> {
    let good = |k: &str, v: &toml::Value| Rule::find(k).is_some() && v.as_str().is_some_and(|v| Mode::parse(v).is_some());
    rules.iter().filter(|(k, v)| !good(k, v)).map(|(k, _)| format!("watcher.rules.{k}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_of_a_rule_is_the_lowest_that_applies() {
        let mut cfg = Config::default();
        assert_eq!(whole(&cfg), Mode::Off, "off until the user turns it on");
        for all in Mode::NAMES {
            for one in Mode::NAMES {
                cfg.watcher.mode = all.into();
                for r in Rule::ALL {
                    cfg.watcher.rules.insert(r.id().into(), one.into());
                    let want = match (all, one) {
                        ("off", _) | (_, "off") => Mode::Off,
                        ("fix", "fix") if r.can_fix() => Mode::Fix,
                        _ => Mode::Tell,
                    };
                    assert_eq!(mode(&cfg, r), want, "{all} {one} {r:?}");
                }
            }
        }
        cfg.watcher.rules.clear();
        assert!(Rule::ALL.iter().all(|r| mode(&cfg, *r) == Mode::Tell), "nothing is fixed until its rule says so");
        cfg.watcher.rules.insert("busy".into(), "kill".into());
        assert_eq!(mode(&cfg, Rule::Busy), Mode::Tell);
        cfg.watcher.mode = "yes".into();
        assert_eq!(whole(&cfg), Mode::Off);
    }

    #[test]
    fn names_are_unique_and_lead_to_real_checks() {
        for r in Rule::ALL {
            assert_eq!(Rule::find(r.id()), Some(r));
            assert_eq!(serde_json::to_value(r).unwrap(), r.id());
            if let Some(c) = r.check() {
                assert!(crate::core::model::checks().iter().any(|x| x.info().id == c), "{c}");
            }
        }
        let t: toml::Table = "refresh = 'fix'\nbusy = 'kill'\nnope = 'tell'".parse().unwrap();
        assert_eq!(unknown_rules(&t), ["watcher.rules.busy", "watcher.rules.nope"]);
    }
}
