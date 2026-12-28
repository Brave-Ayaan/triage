//! Every key that does something, in one table: the help screen, the footer and remapping all
//! read it.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Scan,
    QuickScan,
    Fix,
    Clean,
    Bench,
    Mark,
    Bottleneck,
    Investigate,
    Sleep,
    Stress,
    Learn,
    Scenes,
    Monitor,
    Tune,
    Press,
    Undo,
    Changes,
    Baseline,
    Watcher,
    Widget,
    Export,
    EndApp,
    FreeRam,
    WhatIsThis,
    Pause,
    NextGpu,
    SortLeft,
    SortRight,
    Filter,
    AllSafe,
    None,
    Details,
    Activity,
    OpenSource,
    Online,
    Admin,
    Help,
    Quit,
}

/// (action, name in the settings file, default key, group, description)
pub const KEYS: &[(Action, &str, &str, &str, &str)] = &[
    (Action::Scan, "scan", "s", "Doctor", "full scan"),
    (Action::QuickScan, "quick_scan", "S", "Doctor", "quick scan, without the 60-second watch"),
    (Action::Fix, "fix", "f", "Doctor", "fix the selected finding, or all safe ones"),
    (Action::Online, "online", "t", "Doctor", "run the [online] network checks"),
    (Action::Admin, "admin", "A", "Doctor", "rerun checks that need administrator rights"),
    (Action::OpenSource, "open_source", "o", "Doctor", "open the link of a finding"),
    (Action::Bottleneck, "bottleneck", "B", "Doctor", "find what limits a game: card, processor, heat, power"),
    (Action::Investigate, "investigate", "I", "Doctor", "watch what runs, and find the line that wastes work"),
    (Action::Sleep, "sleep", "Z", "Doctor", "battery and sleep: what used it, what woke the PC"),
    (Action::Details, "details", "d", "Doctor", "show or hide technical details"),
    (Action::Export, "export", "e", "Doctor", "export the report. On tabs 1 and 2: arrange the panels"),
    (Action::Clean, "clean", "c", "Cleaner", "quick clean, or clean what is ticked. Copies on tab 6"),
    (Action::AllSafe, "all_safe", "a", "Cleaner", "tick all safe items. On the Disk tab: add up the drive again"),
    (Action::None, "none", "n", "Cleaner", "tick nothing"),
    (Action::EndApp, "end_app", "k", "Dashboard", "end the selected app (also on X-RAY)"),
    (Action::FreeRam, "free_ram", "R", "Dashboard", "free memory: ask apps to close (also on X-RAY)"),
    (Action::WhatIsThis, "what_is_this", "i", "Dashboard", "what is this, why does it run, how to stop it (also on X-RAY)"),
    (Action::Pause, "pause", "p", "X-RAY", "stop the picture, or go on"),
    (Action::NextGpu, "next_gpu", "g", "X-RAY", "show the other graphics chip"),
    (Action::SortLeft, "sort_left", "<", "Dashboard", "sort by the column to the left"),
    (Action::SortRight, "sort_right", ">", "Dashboard", "sort by the column to the right"),
    (Action::Stress, "stress", "T", "X-RAY", "stress lab: load on purpose, checked"),
    (Action::Learn, "learn", "L", "X-RAY", "explain my PC: a tour of its parts"),
    (Action::Scenes, "scenes", "M", "Everywhere", "scenes: switch settings together"),
    (Action::Monitor, "monitor", "m", "Everywhere", "monitor: load, heat and power at a glance"),
    (Action::Activity, "activity", "w", "Everywhere", "what Triage is doing, opened or closed"),
    (Action::Tune, "tune", "P", "Everywhere", "auto-tuner: tries processor settings, keeps what helps"),
    (Action::Press, "press", "F", "Everywhere", "folder press: compresses big folders you do not use"),
    (Action::Bench, "bench", "b", "Everywhere", "run the benchmark"),
    (Action::Mark, "mark", "K", "Everywhere", "deep benchmark: Triage Mark"),
    (Action::Undo, "undo", "u", "Everywhere", "undo the last change"),
    (Action::Changes, "changes", "U", "Everywhere", "changes and undo"),
    (Action::Baseline, "baseline", "v", "Everywhere", "what changed since the healthy baseline"),
    (Action::Watcher, "watcher", "W", "Everywhere", "the watcher: what it saw, and what it may do"),
    (Action::Widget, "widget", "D", "Everywhere", "desktop widgets: choose them, one by one"),
    (Action::Filter, "filter", "/", "Everywhere", "filter the list"),
    (Action::Help, "help", "?", "Everywhere", "all keys"),
    (Action::Quit, "quit", "q", "Everywhere", "quit"),
];

/// Keys that cannot be changed.
pub const FIXED: &[(&str, &str)] = &[
    ("1-9, 0", "switch tabs (0 is the Disk tab)"),
    ("arrows, h j k l", "move (on the Dashboard and X-RAY, k ends an app)"),
    ("page up/down", "move a page, or scroll a long text"),
    ("home, end", "first or last line"),
    ("tab", "next part, area or view (tabs 2, 3 and 0)"),
    ("enter", "open. On Triage Mark: start, or open a part"),
    ("esc", "back, or cancel"),
    ("space", "tick, switch or pause"),
    ("h", "heat map (on X-RAY), history (on the Benchmark tab)"),
    ("x", "3D view or 2D view (on X-RAY)"),
    ("arrows, + -, r, a", "3D view: turn, zoom, reset, turn by itself"),
    ("page up/down", "3D view: light the parts of another app"),
    ("f, s, x", "changes list: undo fix, undo session, free space"),
    ("x", "where did my space go? (on the Disk tab)"),
    ("r, x, p", "investigation: measure again, show on X-RAY, tell me if it comes back"),
    ("shift+arrows", "arranging panels: change the size. Enter places"),
    ("a, x, s, l, r", "arranging panels: add, remove, save, layouts, reset"),
    ("enter, space, tab", "Triage Mark: quick run, full run, next page"),
    ("tab", "battery and sleep: one day or seven"),
    ("ctrl and + - 0", "own window: larger, smaller or normal letters"),
    ("f11", "own window: full screen"),
    ("ctrl+c", "stop what is running and quit"),
];

#[derive(Clone)]
pub struct Keys(Vec<(Action, String)>);

impl Keys {
    /// The defaults with the user's changes. What cannot work keeps its default and is returned as
    /// a problem.
    pub fn new(user: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut v: Vec<_> = KEYS.iter().map(|k| (k.0, k.2.to_string())).collect();
        let mut bad = Vec::new();
        for (name, key) in user {
            match (KEYS.iter().position(|k| k.1 == name), usable(key)) {
                (None, _) => bad.push(format!("[keys] {name}: there is no such action. Press ? and d to see the names")),
                (Some(i), Some(k)) if k != "k" || KEYS[i].0 == Action::EndApp => v[i].1 = k,
                _ => bad.push(format!("[keys] {name}: {key:?} is not a key that can be used here")),
            }
        }
        // Two actions may swap their keys, so this looks at the finished list.
        while let Some(i) = (0..v.len()).find(|i| v[*i].1 != KEYS[*i].2 && v.iter().filter(|o| o.1 == v[*i].1).count() > 1) {
            bad.push(format!("[keys] {}: {:?} already does something else", KEYS[i].1, v[i].1));
            v[i].1 = KEYS[i].2.into();
        }
        (Keys(v), bad)
    }

    pub fn find(&self, e: &KeyEvent) -> Option<Action> {
        let name = name(e);
        self.0.iter().find(|k| k.1 == name).map(|k| k.0)
    }

    /// A text with the user's own keys. Texts are written with the default ones: "press s", "undo with u".
    pub fn own(&self, s: &str) -> String {
        let (mut out, mut rest) = (String::new(), s);
        while let Some(at) = ["ress ", "undo with "].iter().filter_map(|w| Some(rest.find(w)? + w.len())).min() {
            out += &rest[..at];
            rest = &rest[at..];
            let mut c = rest.chars();
            let (Some(key), next) = (c.next(), c.next()) else { break };
            if next.is_some_and(char::is_alphanumeric) {
                continue;
            }
            if let Some(i) = KEYS.iter().position(|k| k.2.chars().eq([key])) {
                out += &self.0[i].1;
                rest = &rest[key.len_utf8()..];
            }
        }
        out + rest
    }

    /// The key to show for an action.
    pub fn label(&self, a: Action) -> &str {
        self.0.iter().find(|k| k.0 == a).map_or("", |k| &k.1)
    }
}

/// The name of a key as `name` writes it, or nothing if no key press gives it or Triage needs it.
fn usable(key: &str) -> Option<String> {
    let key = key.trim();
    let (with, last) = match key.rsplit_once('+') {
        Some((m, l)) if !l.is_empty() => (format!("{}+", m.trim().to_lowercase()), l.trim()),
        _ => (String::new(), key),
    };
    if !matches!(with.as_str(), "" | "ctrl+" | "alt+") {
        return None;
    }
    let small = last.to_lowercase();
    let last = match last.chars().count() {
        1 if with.is_empty() => last.to_string(),
        1 => small,
        _ if matches!(small.as_str(), "delete" | "insert") => small,
        _ if small.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n)) => small,
        _ => return None,
    };
    let fixed = with.is_empty() && last.len() == 1 && "0123456789hjl".contains(&last);
    let out = with + &last;
    (!fixed && out != "ctrl+c").then_some(out)
}

/// "s", "S", "ctrl+s", "f5", "delete".
fn name(e: &KeyEvent) -> String {
    let key = match e.code {
        KeyCode::Char(c) => c.to_string(),
        KeyCode::F(n) => format!("f{n}"),
        k => format!("{k:?}").to_lowercase(),
    };
    let mut out = String::new();
    // Ctrl+Alt is AltGr, which many keyboards need for plain characters.
    if e.modifiers.contains(KeyModifiers::CONTROL) != e.modifiers.contains(KeyModifiers::ALT) {
        out += if e.modifiers.contains(KeyModifiers::CONTROL) { "ctrl+" } else { "alt+" };
    }
    out + &key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_name_the_users_keys() {
        let user = [("scan", "f5"), ("undo", "U"), ("changes", "u")].map(|(a, b)| (a.to_string(), b.to_string()));
        let k = Keys::new(&BTreeMap::from(user)).0;
        assert_eq!(k.own("Scan first: press s. Then undo with u"), "Scan first: press f5. Then undo with U");
        assert_eq!(k.own("press space or press 3, then press"), "press space or press 3, then press");
        assert_eq!(Keys::new(&BTreeMap::new()).0.own("Press A, press s"), "Press A, press s");
    }

    #[test]
    fn keys_can_be_remapped() {
        let user = [("scan", "ctrl+r"), ("nonsense", "x")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let (k, bad) = Keys::new(&user);
        assert!(bad.len() == 1 && bad[0].contains("nonsense"));
        let press = |c, m| k.find(&KeyEvent::new(KeyCode::Char(c), m));
        assert_eq!(press('r', KeyModifiers::CONTROL), Some(Action::Scan));
        assert_eq!(press('s', KeyModifiers::NONE), None);
        assert_eq!(press('S', KeyModifiers::SHIFT), Some(Action::QuickScan));
        assert_eq!(press('/', KeyModifiers::CONTROL | KeyModifiers::ALT), Some(Action::Filter));
        assert_eq!(k.label(Action::Scan), "ctrl+r");
    }

    #[test]
    fn keys_that_cannot_work_keep_their_default() {
        let with = |l: &[(&str, &str)]| Keys::new(&l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
        for (name, key) in [
            ("quit", "c"),
            ("scan", "enter"),
            ("scan", "3"),
            ("scan", "space"),
            ("scan", "ctrl+shift+r"),
            ("scan", "ctrl+c"),
            ("scan", "k"),
        ] {
            let (k, bad) = with(&[(name, key)]);
            assert_eq!(bad.len(), 1, "{name} = {key}");
            assert_eq!((k.label(Action::Quit), k.label(Action::Scan)), ("q", "s"));
        }
        let (k, bad) = with(&[("scan", "Ctrl+R"), ("bench", "F5"), ("undo", "+"), ("quit", "c"), ("clean", "q")]);
        assert_eq!(bad, Vec::<String>::new());
        assert_eq!([Action::Scan, Action::Bench, Action::Undo, Action::Quit].map(|a| k.label(a).to_string()), ["ctrl+r", "f5", "+", "c"]);
    }

    /// `m` was the key of the scenes before the monitor came.
    #[test]
    fn the_monitor_and_the_scenes_follow_the_user() {
        let with = |l: &[(&str, &str)]| {
            let (k, bad) = Keys::new(&l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
            ([Action::Monitor, Action::Scenes, Action::Scan].map(|a| k.label(a).to_string()).join(" "), bad.len())
        };
        assert_eq!(with(&[]), ("m M s".into(), 0));
        assert_eq!(with(&[("scenes", "m"), ("monitor", "M")]), ("M m s".into(), 0));
        assert_eq!(with(&[("scenes", "f7"), ("scan", "M")]), ("m f7 M".into(), 0));
        // Each of these is reported and keeps its default.
        assert_eq!(with(&[("scan", "M")]), ("m M s".into(), 1));
        assert_eq!(with(&[("scenes", "m")]), ("m M s".into(), 1));
    }

    #[test]
    fn default_keys_are_unique() {
        for (i, a) in KEYS.iter().enumerate() {
            assert!(KEYS[i + 1..].iter().all(|b| a.1 != b.1 && a.2 != b.2 && a.0 != b.0), "{}", a.1);
        }
    }
}
