//! Settings, layered: built-in defaults, then personal defaults (if built in), then the user's file.

use super::paths::Paths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use toml::{Table, Value};

/// The commented file written on first run.
pub const TEMPLATE: &str = include_str!("config.toml");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub look: Look,
    pub scan: Scan,
    pub cleaner: Cleaner,
    pub checks: Checks,
    pub games: Games,
    pub reminder: Reminder,
    /// Action name to key.
    pub keys: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: String,
    pub icons: String,
    pub clock: String,
    pub transparent: bool,
    pub rounded: bool,
    pub mascot: bool,
    pub reduce_motion: bool,
    pub splash: bool,
    pub crt: bool,
    pub screenshot_mode: bool,
    pub mouse: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            theme: "zinc".into(),
            icons: "auto".into(),
            clock: "auto".into(),
            transparent: false,
            rounded: false,
            mascot: true,
            reduce_motion: false,
            splash: false,
            crt: false,
            screenshot_mode: false,
            mouse: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scan {
    pub watch_seconds: u32,
}
impl Default for Scan {
    fn default() -> Self {
        Scan { watch_seconds: 60 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cleaner {
    pub protected: Vec<String>,
    pub extra_folders: Vec<String>,
    pub older_than_days: u32,
    pub undo_days: u32,
    pub rules_off: Vec<String>,
}
impl Default for Cleaner {
    fn default() -> Self {
        Cleaner { protected: vec![], extra_folders: vec![], older_than_days: 30, undo_days: 7, rules_off: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Checks {
    pub off: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Games {
    pub list: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Reminder {
    pub monthly: bool,
}

/// Lets an extension adjust the finished settings, for example to add games it found in a file.
pub struct ConfigHook(pub fn(&mut Config));
inventory::collect!(ConfigHook);

/// Tables merge key by key. For `protected`, lists add up: a layer can never remove protection.
fn merge(base: &mut Table, over: Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(Value::Table(b)), Value::Table(o)) => merge(b, o),
            (Some(Value::Array(b)), Value::Array(o)) if k == "protected" => b.extend(o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// Builds the settings from the layers, lowest first. A layer that does not parse is an error.
pub fn layered(layers: &[&str]) -> Result<Config, String> {
    let mut t = Table::new();
    for l in layers {
        merge(&mut t, l.parse::<Table>().map_err(|e| e.message().to_string())?);
    }
    t.try_into().map_err(|e: toml::de::Error| e.message().to_string())
}

#[cfg(personal)]
const PERSONAL: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/personal/defaults.toml"));
#[cfg(not(personal))]
const PERSONAL: &str = "";

/// Loads the settings and creates the user's file on first run. A broken file never stops the
/// app: the other layers are used and the problem is returned to show the user.
pub fn load(paths: &Paths) -> (Config, Option<String>) {
    let file = paths.config_file();
    let user = std::fs::read_to_string(&file).unwrap_or_default();
    let (mut cfg, problem) = match layered(&[PERSONAL, &user]) {
        Ok(c) => (c, None),
        Err(e) => {
            let msg = format!("{} has a mistake, so your settings are not applied: {e}", file.display());
            (layered(&[PERSONAL]).unwrap_or_default(), Some(msg))
        }
    };
    for h in inventory::iter::<ConfigHook> {
        (h.0)(&mut cfg);
    }
    cfg.scan.watch_seconds = cfg.scan.watch_seconds.clamp(5, 600);
    (cfg, problem)
}

pub fn create_file(paths: &Paths) -> Result<(), String> {
    let file = paths.config_file();
    if file.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&paths.config)
        .and_then(|_| std::fs::write(&file, TEMPLATE))
        .map_err(|e| format!("could not create {}: {e}", file.display()))
}

/// Changes one value in the text of a settings file, keeping comments and order.
pub fn set_in(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let header = format!("[{section}]");
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        return format!("{}\n\n{header}\n{key} = {value}\n", text.trim_end());
    };
    let end = lines[start + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |n| start + 1 + n);
    let is = |l: &str, commented: bool| {
        let l = l.trim_start();
        let l = if commented { l.strip_prefix('#').map(str::trim_start) } else { Some(l) };
        l.and_then(|l| l.strip_prefix(key)).is_some_and(|r| r.trim_start().starts_with('='))
    };
    // The live line wins over the commented example.
    let at = (start + 1..end).find(|i| is(&lines[*i], false)).or_else(|| (start + 1..end).find(|i| is(&lines[*i], true)));
    match at {
        Some(i) => {
            let note = lines[i].rfind("  # ").map(|n| lines[i][n..].to_string()).unwrap_or_default();
            // A list over several lines: drop the rest of the old value.
            if !lines[i].trim_start().starts_with('#') && lines[i].contains('[') && !lines[i].contains(']') {
                let close = lines[i..].iter().position(|l| l.contains(']')).map_or(i, |n| i + n);
                lines.drain(i + 1..=close);
            }
            lines[i] = format!("{key} = {value}{note}");
        }
        None => lines.insert(start + 1, format!("{key} = {value}")),
    }
    lines.join("\n") + "\n"
}

/// Changes one value in the user's file.
pub fn save(paths: &Paths, section: &str, key: &str, value: impl Into<Value>) -> Result<(), String> {
    create_file(paths)?;
    let file = paths.config_file();
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let new = set_in(&text, section, key, &value.into().to_string());
    layered(&[&new]).map_err(|e| format!("{} has a mistake: {e}", file.display()))?;
    std::fs::write(&file, new).map_err(|e| format!("could not save {}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uncommenting every line of the template must give exactly the built-in defaults.
    #[test]
    fn template_matches_the_defaults() {
        let on: String = TEMPLATE
            .lines()
            .map(|l| match l.strip_prefix("# ") {
                Some(r) if r.split_once(" = ").is_some_and(|(k, _)| k.chars().all(|c| c.is_lowercase() || c == '_')) => r,
                _ => l,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut c = layered(&[&on]).unwrap();
        assert_eq!(c.keys.remove("scan").as_deref(), Some("s"));
        assert_eq!(c, Config::default());
        assert_eq!(layered(&[TEMPLATE]).unwrap(), Config::default());
    }

    #[test]
    fn later_layers_win_but_protection_adds_up() {
        let a = "[look]\ntheme='light'\nclock='12'\n[cleaner]\nprotected=['a']\nextra_folders=['x']";
        let b = "[look]\ntheme='terminal'\n[cleaner]\nprotected=['b']\nextra_folders=['y']";
        let c = layered(&[a, b]).unwrap();
        assert_eq!((c.look.theme.as_str(), c.look.clock.as_str()), ("terminal", "12"));
        assert_eq!(c.cleaner.protected, ["a", "b"]);
        assert_eq!(c.cleaner.extra_folders, ["y"]);
        assert!(c.look.mascot);
    }

    #[test]
    fn a_broken_file_does_not_stop_the_app() {
        let t = crate::testutil::TempDir::new();
        t.file("config.toml", 5);
        let p = Paths { config: t.path().into(), data: t.path().into() };
        let (_, problem) = load(&p);
        assert!(problem.unwrap().contains("config.toml"));
    }

    #[test]
    fn saving_keeps_comments() {
        let t = set_in(TEMPLATE, "look", "theme", "\"light\"");
        assert!(t.contains("\ntheme = \"light\"  # zinc, light"));
        assert_eq!(t.lines().count(), TEMPLATE.lines().count());
        let t = set_in(&t, "look", "theme", "\"zinc\"");
        assert_eq!(layered(&[&t]).unwrap(), Config::default());
        let t = set_in("[games]\nlist = [\n 'a',\n]\n", "games", "list", "[]");
        assert_eq!(t, "[games]\nlist = []\n");
        assert!(layered(&[&set_in("", "scan", "watch_seconds", "9")]).unwrap().scan.watch_seconds == 9);
    }
}
