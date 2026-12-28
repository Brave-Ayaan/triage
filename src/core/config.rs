//! Settings, layered: built-in defaults, then personal defaults (if built in), then the user's file.

use super::paths::Paths;
use super::scene::{self, Scene};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use toml::{Table, Value};

/// The commented file written on first run.
pub const TEMPLATE: &str = include_str!("config.toml");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub look: Look,
    pub dash: Dash,
    pub start: Start,
    pub scan: Scan,
    pub cleaner: Cleaner,
    pub shrink: Shrink,
    pub checks: Checks,
    pub games: Games,
    pub reminder: Reminder,
    pub power: Power,
    pub watcher: Watcher,
    pub widget: Widget,
    /// The widgets on the desktop by name, as far as the user changed them.
    pub widgets: BTreeMap<String, OneWidget>,
    /// The user's own scenes, and edits of the three examples.
    pub scenes: BTreeMap<String, Scene>,
    /// Action name to key.
    pub keys: BTreeMap<String, String>,
    /// The user's file exists but could not be used. Their protected paths and undo time are
    /// unknown then, so nothing may be cleaned, fixed or purged.
    #[serde(skip)]
    pub broken: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: String,
    pub accent: String,
    pub robot: String,
    pub borders: String,
    pub graph: String,
    pub bars: String,
    pub temperature: String,
    pub fps: u32,
    pub icons: String,
    pub clock: String,
    pub transparent: bool,
    pub mascot: bool,
    pub reduce_motion: bool,
    pub splash: bool,
    pub crt: bool,
    pub window: String,
    pub screenshot_mode: bool,
    pub mouse: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            theme: "zinc".into(),
            accent: "theme".into(),
            robot: "steel".into(),
            borders: "thin".into(),
            graph: "bars".into(),
            bars: "solid".into(),
            temperature: "c".into(),
            fps: 60,
            icons: "auto".into(),
            clock: "auto".into(),
            transparent: false,
            mascot: true,
            reduce_motion: false,
            splash: false,
            crt: false,
            window: "retro".into(),
            screenshot_mode: false,
            mouse: true,
        }
    }
}

/// What the Dashboard shows besides the tiles and the app list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dash {
    /// The name of a layout, for the Dashboard and X-RAY's right column.
    pub layout: String,
    pub cores: bool,
    pub shortcuts: bool,
    pub findings: bool,
    pub activity: bool,
    pub refresh_ms: u32,
}
impl Default for Dash {
    fn default() -> Self {
        Dash { layout: "default".into(), cores: true, shortcuts: true, findings: true, activity: true, refresh_ms: 1000 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    pub tab: String,
    /// Show the Windows prompt once when the app opens.
    pub admin: bool,
    /// Offer a quick check when the last one is this many days old. 0 never asks.
    pub check_days: u32,
}
impl Default for Start {
    fn default() -> Self {
        Start { tab: "dash".into(), admin: true, check_days: 7 }
    }
}

/// What electricity costs here. A price of 0 means the user has not said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    pub price: f64,
    pub currency: String,
}
impl Default for Power {
    fn default() -> Self {
        Power { price: 0.0, currency: "auto".into() }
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

/// The folder press, which compresses folders nobody uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shrink {
    pub ask: bool,
    pub days: u32,
    /// balanced or strong.
    pub strength: String,
    pub never: Vec<String>,
}
impl Default for Shrink {
    fn default() -> Self {
        Shrink { ask: true, days: 30, strength: "balanced".into(), never: vec![] }
    }
}
impl Shrink {
    pub fn strong(&self) -> bool {
        self.strength == "strong"
    }
    pub fn never(&self) -> Vec<PathBuf> {
        self.never.iter().filter(|n| !n.trim().is_empty()).map(|n| super::paths::full(n)).collect()
    }
}

/// The part of Triage that runs in the background, when the user wants it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watcher {
    /// off, tell or fix.
    pub mode: String,
    pub busy_minutes: u32,
    /// Name of a rule to off, tell or fix. What is missing only tells.
    pub rules: BTreeMap<String, String>,
}
impl Default for Watcher {
    fn default() -> Self {
        Watcher { mode: "off".into(), busy_minutes: 10, rules: BTreeMap::new() }
    }
}

/// All widgets on the desktop. `gadget` knows the words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widget {
    pub on: bool,
    pub size: String,
    pub color: String,
    pub background: String,
    /// Between two looks at the PC.
    pub seconds: u32,
    /// The mouse cannot move them.
    pub locked: bool,
}
impl Default for Widget {
    fn default() -> Self {
        Widget { on: false, size: "normal".into(), color: "load".into(), background: "glass".into(), seconds: 2, locked: false }
    }
}

/// One of them. An empty word goes with the choice for all.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OneWidget {
    pub on: Option<bool>,
    pub look: String,
    pub size: String,
    pub color: String,
    pub background: String,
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

fn parse(layer: &str) -> Result<Table, String> {
    let mut t = layer.parse::<Table>().map_err(|e| e.message().to_string())?;
    // Version 0.1 had a switch where there is a choice now.
    if let Some(Value::Table(look)) = t.get_mut("look")
        && look.remove("rounded") == Some(Value::Boolean(true))
    {
        look.entry("borders").or_insert("rounded".into());
    }
    Ok(t)
}

/// What the user wrote that no part of Triage reads. A typing mistake in `protected` must not look
/// like protection.
fn unknown(user: &Table) -> Vec<String> {
    let known = Table::try_from(Config::default()).unwrap_or_default();
    let mut out = Vec::new();
    for (k, v) in user {
        match (known.get(k), v) {
            // Names of keys are checked where they are used.
            (Some(Value::Table(_)), Value::Table(_)) if k == "keys" => {}
            (_, Value::Table(o)) if k == "widgets" => out.extend(super::gadget::unknown(o)),
            (_, Value::Table(o)) if k == "scenes" => {
                for (name, s) in o {
                    if !scene::good_name(name) {
                        out.push(format!("scenes.{name}"));
                    }
                    let parts = s.as_table().into_iter().flat_map(|s| s.keys());
                    out.extend(parts.filter(|x| !scene::FIELDS.contains(&x.as_str())).map(|x| format!("scenes.{name}.{x}")));
                }
            }
            (Some(Value::Table(d)), Value::Table(o)) => out.extend(o.keys().filter(|x| !d.contains_key(*x)).map(|x| format!("{k}.{x}"))),
            _ => out.push(k.clone()),
        }
    }
    // An icon next to the clock, which the widgets replaced.
    out.retain(|x| x != "watcher.tray");
    if let Some(rules) = user.get("watcher").and_then(|w| w.get("rules")).and_then(Value::as_table) {
        out.extend(super::watch::unknown_rules(rules));
    }
    let ids = |section: &str, key: &str| -> Vec<String> {
        let list = user.get(section).and_then(|s| s.get(key)).and_then(Value::as_array);
        list.into_iter().flatten().filter_map(|v| v.as_str().map(Into::into)).collect()
    };
    out.extend(ids("checks", "off").into_iter().filter(|i| !super::model::checks().iter().any(|c| c.info().id == i)));
    out.extend(ids("cleaner", "rules_off").into_iter().filter(|i| crate::cleaner::rule(i).is_none()));
    out
}

/// Builds the settings from the layers, lowest first. A layer that does not parse is an error.
pub fn layered(layers: &[&str]) -> Result<Config, String> {
    let mut t = Table::new();
    for l in layers {
        merge(&mut t, parse(l)?);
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
    let built_in = layered(&[PERSONAL]);
    let below = if built_in.is_ok() { PERSONAL } else { "" };
    let (mut cfg, mut problem) = match read_text(&file).and_then(|user| Ok((layered(&[below, &user])?, unknown(&parse(&user)?)))) {
        Ok((c, bad)) if bad.is_empty() => (c, None),
        Ok((c, bad)) => {
            let msg = format!("{} has names Triage does not know, so they do nothing: {}", file.display(), bad.join(", "));
            (c, Some(msg))
        }
        Err(e) => {
            let msg = format!("{} has a mistake, so cleaning and fixing are off until it is repaired: {e}", file.display());
            let mut c = layered(&[below]).unwrap_or_default();
            c.broken = true;
            (c, Some(msg))
        }
    };
    if let Err(e) = built_in {
        cfg.broken = true;
        problem =
            Some(format!("This copy of Triage was built with a mistake in personal/defaults.toml, so cleaning and fixing are off: {e}"));
    }
    for h in inventory::iter::<ConfigHook> {
        (h.0)(&mut cfg);
    }
    cfg.scan.watch_seconds = cfg.scan.watch_seconds.clamp(5, 600);
    if !(0.0..=100_000.0).contains(&cfg.power.price) {
        cfg.power.price = 0.0;
    }
    cfg.watcher.busy_minutes = cfg.watcher.busy_minutes.clamp(1, 240);
    cfg.widget.seconds = cfg.widget.seconds.clamp(1, 60);
    // Nobody can say after a few days that a folder is not needed.
    cfg.shrink.days = cfg.shrink.days.clamp(14, 3650);
    cfg.look.fps = cfg.look.fps.clamp(10, 144);
    cfg.dash.refresh_ms = cfg.dash.refresh_ms.clamp(250, 10_000);
    (cfg, problem)
}

/// The text of a settings file. Notepad can save UTF-16 or a byte order mark; both are fine.
/// Only a missing file counts as empty.
fn read_text(file: &std::path::Path) -> Result<String, String> {
    let b = match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        r => r.map_err(|e| e.to_string())?,
    };
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16(&b[2..].as_chunks().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    match b.as_slice() {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes).map_err(|e| e.to_string()),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes).map_err(|e| e.to_string()),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|e| e.to_string()),
        _ => String::from_utf8(b).map_err(|_| "it is not saved as UTF-8 text".into()),
    }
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
    let Some(start) = lines.iter().position(|l| l.split('#').next().unwrap_or(l).trim() == header) else {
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
    let text = read_text(&file)?;
    let mut new = set_in(&text, section, key, &value.into().to_string());
    layered(&[&new]).map_err(|e| format!("{} has a mistake: {e}", file.display()))?;
    if text.contains("\r\n") {
        // Some lines may still have theirs.
        new = new.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    super::paths::replace_file(&file, &new).map_err(|e| format!("could not save {}: {e}", file.display()))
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
                Some(r) if r.starts_with("[scenes.") => r,
                Some(r) if r.split_once(" = ").is_some_and(|(k, _)| k.chars().all(|c| c.is_lowercase() || c == '_')) => r,
                _ => l,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut c = layered(&[&on]).unwrap();
        assert_eq!(c.keys.remove("scan").as_deref(), Some("s"));
        // The examples in the file are the ones built in.
        assert_eq!(std::mem::take(&mut c.scenes), scene::all(&Config::default()));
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
        let (c, problem) = load(&p);
        assert!(c.broken && problem.unwrap().contains("config.toml"));
        // Notepad's UTF-16 is read, not taken for an empty file.
        let text = "[cleaner]\nundo_days = 90\nprotected = ['x']";
        let wide: Vec<u8> = [0xfeff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        std::fs::write(p.config_file(), wide).unwrap();
        let (c, problem) = load(&p);
        assert!(!c.broken && problem.is_none() && c.cleaner.undo_days == 90);
        std::fs::write(p.config_file(), b"[cleaner]\nundo_days = 90 # \xff").unwrap();
        assert!(load(&p).0.broken);
        std::fs::remove_file(p.config_file()).unwrap();
        assert!(!load(&p).0.broken);
    }

    #[test]
    fn saving_keeps_a_file_with_windows_lines_readable() {
        let t = crate::testutil::TempDir::new();
        let p = Paths { config: t.path().into(), data: t.path().into() };
        std::fs::write(p.config_file(), "[widget]\non = true\r\n").unwrap();
        for (section, key) in [("widgets.clock", "on"), ("widget", "on"), ("widgets.cpu", "on"), ("look", "mascot"), ("widget", "locked")] {
            save(&p, section, key, true).unwrap();
            save(&p, section, key, false).unwrap();
            assert_eq!(load(&p).1, None, "{section}");
        }
        assert!(!std::fs::read_to_string(p.config_file()).unwrap().contains("\r\r"));
    }

    #[test]
    fn the_personal_layer_is_valid() {
        layered(&[PERSONAL]).unwrap();
        assert_eq!(unknown(&parse(PERSONAL).unwrap()), Vec::<String>::new());
    }

    #[test]
    fn names_nobody_reads_are_reported() {
        let text = "undo_days = 3\n[clean]\na = 1\n[cleaner]\nprotect = ['x']\nrules_off = ['temp_files', 'nope']\n\
                    [checks]\noff = ['power_mode', 'zip']\n[keys]\nscan = 'x'";
        let mut bad = unknown(&parse(text).unwrap());
        bad.sort();
        assert_eq!(bad, ["clean", "cleaner.protect", "nope", "undo_days", "zip"]);
        assert_eq!(unknown(&parse(TEMPLATE).unwrap()), Vec::<String>::new());
        assert_eq!(layered(&["[look]\nrounded = true"]).unwrap().look.borders, "rounded");
    }

    #[test]
    fn saving_keeps_comments() {
        let t = set_in(TEMPLATE, "look", "theme", "\"light\"");
        assert!(t.contains("\ntheme = \"light\"  # one of"));
        assert_eq!(t.lines().count(), TEMPLATE.lines().count());
        let t = set_in(&t, "look", "theme", "\"zinc\"");
        assert_eq!(layered(&[&t]).unwrap(), Config::default());
        let t = set_in("[games]\nlist = [\n 'a',\n]\n", "games", "list", "[]");
        assert_eq!(t, "[games]\nlist = []\n");
        assert!(layered(&[&set_in("", "scan", "watch_seconds", "9")]).unwrap().scan.watch_seconds == 9);
    }
}
