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
    Undo,
    Changes,
    Export,
    EndApp,
    WhatIsThis,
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
pub const KEYS: [(Action, &str, &str, &str, &str); 22] = [
    (Action::Scan, "scan", "s", "Doctor", "full scan"),
    (Action::QuickScan, "quick_scan", "S", "Doctor", "quick scan, without the 60-second watch"),
    (Action::Fix, "fix", "f", "Doctor", "fix the selected finding, or all safe ones"),
    (Action::Online, "online", "t", "Doctor", "run the [online] network checks"),
    (Action::Admin, "admin", "A", "Doctor", "rerun checks that need administrator rights"),
    (Action::OpenSource, "open_source", "o", "Doctor", "open the link of a finding"),
    (Action::Details, "details", "d", "Doctor", "show or hide technical details"),
    (Action::Export, "export", "e", "Doctor", "export the report"),
    (Action::Clean, "clean", "c", "Cleaner", "quick clean, or clean what is ticked"),
    (Action::AllSafe, "all_safe", "a", "Cleaner", "tick all safe items"),
    (Action::None, "none", "n", "Cleaner", "tick nothing"),
    (Action::EndApp, "end_app", "k", "Dashboard", "end the selected app"),
    (Action::WhatIsThis, "what_is_this", "i", "Dashboard", "what is this?"),
    (Action::SortLeft, "sort_left", "<", "Dashboard", "sort by the column to the left"),
    (Action::SortRight, "sort_right", ">", "Dashboard", "sort by the column to the right"),
    (Action::Activity, "activity", "w", "Everywhere", "what Triage is doing, opened or closed"),
    (Action::Bench, "bench", "b", "Everywhere", "run the benchmark"),
    (Action::Undo, "undo", "u", "Everywhere", "undo the last change"),
    (Action::Changes, "changes", "U", "Everywhere", "changes and undo"),
    (Action::Filter, "filter", "/", "Everywhere", "filter the list"),
    (Action::Help, "help", "?", "Everywhere", "all keys"),
    (Action::Quit, "quit", "q", "Everywhere", "quit"),
];

/// Keys that cannot be changed.
pub const FIXED: [(&str, &str); 6] = [
    ("1-9", "switch tabs"),
    ("arrows, h j k l", "move (on the Dashboard, k ends an app)"),
    ("tab", "switch between panes"),
    ("enter", "open"),
    ("esc", "back, or cancel"),
    ("space", "tick, switch or pause"),
];

#[derive(Clone)]
pub struct Keys(Vec<(Action, String)>);

impl Keys {
    /// The defaults with the user's changes. Unknown names are returned as problems.
    pub fn new(user: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut v: Vec<_> = KEYS.iter().map(|k| (k.0, k.2.to_string())).collect();
        let mut bad = Vec::new();
        for (name, key) in user {
            match KEYS.iter().position(|k| k.1 == name) {
                Some(i) if !key.is_empty() => v[i].1 = key.clone(),
                _ => bad.push(name.clone()),
            }
        }
        (Keys(v), bad)
    }

    pub fn find(&self, e: &KeyEvent) -> Option<Action> {
        let name = name(e);
        self.0.iter().find(|k| k.1 == name).map(|k| k.0)
    }

    /// The key to show for an action.
    pub fn label(&self, a: Action) -> &str {
        self.0.iter().find(|k| k.0 == a).map_or("", |k| &k.1)
    }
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
    fn keys_can_be_remapped() {
        let user = [("scan", "ctrl+r"), ("nonsense", "x")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let (k, bad) = Keys::new(&user);
        assert_eq!(bad, ["nonsense"]);
        let press = |c, m| k.find(&KeyEvent::new(KeyCode::Char(c), m));
        assert_eq!(press('r', KeyModifiers::CONTROL), Some(Action::Scan));
        assert_eq!(press('s', KeyModifiers::NONE), None);
        assert_eq!(press('S', KeyModifiers::SHIFT), Some(Action::QuickScan));
        assert_eq!(press('/', KeyModifiers::CONTROL | KeyModifiers::ALT), Some(Action::Filter));
        assert_eq!(k.label(Action::Scan), "ctrl+r");
    }

    #[test]
    fn default_keys_are_unique() {
        for (i, a) in KEYS.iter().enumerate() {
            assert!(KEYS[i + 1..].iter().all(|b| a.1 != b.1 && a.2 != b.2 && a.0 != b.0), "{}", a.1);
        }
    }
}
