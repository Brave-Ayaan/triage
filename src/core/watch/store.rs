//! What the watcher keeps in the data folder. Only the watcher writes `state.json`, `beat.json` and
//! `alerts.jsonl`. Everyone else answers by adding lines to `answers.jsonl`.

use super::Rule;
use crate::core::model::Change;
use crate::core::paths::{Paths, append_line, load_lines, read_lines, replace_file};
use crate::core::settings::{Setting, Value};
use crate::win;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const DAY: i64 = 86_400;
/// How long an alert stays in the list, and its buttons work.
const KEEP_DAYS: i64 = 30;
const KEEP: usize = 300;

fn file(paths: &Paths, name: &str) -> PathBuf {
    paths.data.join("watch").join(name)
}

/// What a button of a notification does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    Open,
    Fix,
    Ignore,
    Never,
    Undo,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Open => "Open in Triage",
            Act::Fix => "Fix",
            Act::Ignore => "Ignore",
            Act::Never => "Don't tell me again",
            Act::Undo => "Undo",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub time: i64,
    /// `None` for the one message that stands for several.
    pub rule: Option<Rule>,
    /// What it is about: a setting, a program, a drive.
    pub key: String,
    pub title: String,
    pub text: String,
    /// What happened in the 30 seconds before.
    pub before: Vec<String>,
    /// What the button Fix would change. The user always sees it first.
    pub change: Option<Change>,
    /// The number in the changes log, when the watcher fixed it by itself.
    pub fixed: Option<u32>,
    /// One random name for every button. A `triage:` link carries nothing else.
    pub links: Vec<(Act, String)>,
}

/// Starts the key of an alert about several things at once, which nobody can mean with "never again".
pub const SEVERAL: char = '*';

/// Names of programs can hold characters that steer a terminal.
pub fn clean(s: String) -> String {
    if s.contains(char::is_control) { s.replace(char::is_control, " ") } else { s }
}

impl Alert {
    pub fn new(time: i64, rule: Option<Rule>, key: &str, title: String, text: String) -> Self {
        let (key, before, title, text) = (key.to_string(), vec![], clean(title), clean(text));
        Alert { time, rule, key, title, text, before, change: None, fixed: None, links: vec![] }
    }

    /// Gives every button that makes sense its name.
    pub fn link(mut self) -> Self {
        let acts: &[Act] = match (self.rule, self.fixed, &self.change) {
            (None, ..) => &[Act::Open],
            (_, Some(_), _) => &[Act::Open, Act::Undo],
            (_, _, Some(_)) => &[Act::Open, Act::Fix, Act::Ignore, Act::Never],
            _ if self.key.starts_with(SEVERAL) => &[Act::Open, Act::Ignore],
            _ => &[Act::Open, Act::Ignore, Act::Never],
        };
        self.links = acts.iter().map(|a| (*a, new_id())).collect();
        self
    }

    pub fn id(&self) -> &str {
        self.links.first().map_or("", |l| &l.1)
    }
}

const ID: usize = 32;

/// 128 random bits. A web page that opens `triage:` links would have to guess one.
fn new_id() -> String {
    let mut s = win::security::random_token();
    s.truncate(ID);
    s
}

pub fn good_id(s: &str) -> bool {
    s.len() == ID && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The id in a `triage:` link. Anything else, however it is dressed up, is no link.
pub fn parse_link(uri: &str) -> Option<&str> {
    let (scheme, id) = uri.split_at_checked(super::control::SCHEME.len() + 1)?;
    let ours = scheme.strip_suffix(':').is_some_and(|s| s.eq_ignore_ascii_case(super::control::SCHEME));
    (ours && good_id(id)).then_some(id)
}

/// The alert and the button a link stands for.
pub fn look_up(paths: &Paths, uri: &str) -> Option<(Alert, Act)> {
    let id = parse_link(uri)?;
    alerts(paths).into_iter().find_map(|a| {
        let act = a.links.iter().find(|l| l.1 == id)?.0;
        Some((a, act))
    })
}

/// Whoever watches its time knows when to read again.
pub fn alerts_file(paths: &Paths) -> PathBuf {
    file(paths, "alerts.jsonl")
}

/// Oldest first.
pub fn alerts(paths: &Paths) -> Vec<Alert> {
    let old = win::now() - KEEP_DAYS * DAY;
    let mut v: Vec<Alert> = read_lines(&file(paths, "alerts.jsonl"));
    v.retain(|a| a.time > old);
    v
}

pub fn add_alert(paths: &Paths, a: &Alert) -> Result<(), String> {
    append_line(&file(paths, "alerts.jsonl"), a)
}

/// Drops what is old. Only the watcher calls this, so nobody else writes the file meanwhile.
pub fn trim(paths: &Paths) {
    let f = file(paths, "alerts.jsonl");
    // Damaged lines would be lost, so such a file stays as it is.
    let Ok(all) = load_lines::<Alert>(&f) else { return };
    let mut keep = alerts(paths);
    keep.drain(..keep.len().saturating_sub(KEEP));
    if all.damaged.is_empty() && keep.len() < all.good.len() {
        let text: String = keep.iter().filter_map(|a| serde_json::to_string(a).ok()).map(|l| l + "\n").collect();
        let _ = replace_file(&f, text);
    }
}

/// What a finding of Investigate cost when the user pinned it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// Name of the program file.
    pub program: String,
    pub title: String,
    /// Percent of the whole processor.
    pub cpu: f32,
    /// MB an hour.
    pub disk: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Say {
    /// Fine as it is. For a setting, its value now is the right one from here on.
    Ignore(Rule, String),
    Never(Rule, String),
    /// Takes back every "never" of a rule.
    Again(Rule),
    /// Quiet until this time.
    Pause(i64),
    Pin(Pin),
    Unpin(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Answer {
    time: i64,
    say: Say,
}

/// All answers so far, put together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answers {
    /// How many lines were read. The watcher acts once on every new "ignore".
    pub lines: usize,
    pub ignored: Vec<(usize, Rule, String)>,
    pub never: BTreeSet<(Rule, String)>,
    pub paused: i64,
    pub pins: Vec<Pin>,
}

pub fn answer(paths: &Paths, say: Say) -> Result<(), String> {
    append_line(&file(paths, "answers.jsonl"), &Answer { time: win::now(), say })
}

/// How long the file of answers is, to notice new ones without reading it.
pub fn answers_size(paths: &Paths) -> u64 {
    std::fs::metadata(file(paths, "answers.jsonl")).map_or(0, |m| m.len())
}

pub fn answers(paths: &Paths) -> Answers {
    let mut out = Answers::default();
    for (i, a) in read_lines::<Answer>(&file(paths, "answers.jsonl")).into_iter().enumerate() {
        out.lines = i + 1;
        match a.say {
            Say::Ignore(r, k) => out.ignored.push((i, r, k)),
            Say::Never(r, k) => drop(out.never.insert((r, k))),
            Say::Again(r) => out.never.retain(|n| n.0 != r),
            Say::Pause(t) => out.paused = t,
            Say::Pin(p) => {
                out.pins.retain(|x| x.program != p.program);
                out.pins.push(p);
            }
            Say::Unpin(p) => out.pins.retain(|x| x.program != p),
        }
    }
    out
}

/// What the watcher must still know after a restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// How the user wants each setting: as it was when the watcher first saw it, or as Triage or an
    /// answer set it since.
    pub base: Vec<(Setting, Value)>,
    /// The newest line of the changes log that is in `base`.
    pub seen: u32,
    /// Answers it acted on.
    pub answered: usize,
    /// Everything that starts with Windows. `None` before the first look.
    pub known: Option<BTreeSet<String>>,
    /// When each problem was last there, so one that stays is told once.
    pub open: BTreeMap<String, i64>,
    /// When notifications were shown lately.
    pub toasts: Vec<i64>,
    /// When each rule last fixed something.
    pub fixes: BTreeMap<String, i64>,
    /// The change that lowered the power mode because of heat, and whether it is the one for mains power.
    pub cooling: Option<(u32, bool)>,
}

fn load<T: DeserializeOwned>(paths: &Paths, name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file(paths, name)).ok()?).ok()
}

fn save(paths: &Paths, name: &str, v: &impl Serialize) -> Result<(), String> {
    let f = file(paths, name);
    std::fs::create_dir_all(f.parent().unwrap_or(&f)).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    replace_file(&f, text).map_err(|e| format!("could not write {}: {e}", f.display()))
}

pub fn state(paths: &Paths) -> State {
    load(paths, "state.json").unwrap_or_default()
}

/// What was right before the watcher was off says nothing about today. A power mode it lowered still
/// has to go back.
pub fn forget(paths: &Paths) -> Result<(), String> {
    let s = state(paths);
    if s == (State { cooling: s.cooling, ..Default::default() }) {
        return Ok(());
    }
    save_state(paths, &State { answered: s.answered, cooling: s.cooling, ..Default::default() })
}

pub fn save_state(paths: &Paths, s: &State) -> Result<(), String> {
    save(paths, "state.json", s)
}

/// The sign of life, written about once a minute.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    pub pid: u32,
    /// Creation time of the process: with the pid it names one process for good.
    pub created: i64,
    pub started: i64,
    pub time: i64,
    /// It ended in an orderly way.
    pub stopped: bool,
}

pub fn beat(paths: &Paths) -> Option<Beat> {
    load(paths, "beat.json")
}

pub fn save_beat(paths: &Paths, b: &Beat) -> Result<(), String> {
    save(paths, "beat.json", b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn paths(t: &TempDir) -> Paths {
        Paths { config: t.path().join("c"), data: t.path().join("d") }
    }

    #[test]
    fn a_link_is_an_id_that_is_looked_up_and_nothing_else() {
        let t = TempDir::new();
        let p = paths(&t);
        let c = Change {
            label: "x".into(),
            setting: Setting::PowerPlan,
            new: Value::Text("a".into()),
            new_text: "a".into(),
            old_text: "b".into(),
        };
        let mut a = Alert::new(win::now(), Some(Rule::Refresh), "k", "t".into(), "x".into());
        a.change = Some(c);
        let a = a.link();
        assert_eq!(a.links.iter().map(|l| l.0).collect::<Vec<_>>(), [Act::Open, Act::Fix, Act::Ignore, Act::Never]);
        add_alert(&p, &a).unwrap();
        for (act, id) in &a.links {
            assert_eq!(look_up(&p, &format!("triage:{id}")), Some((a.clone(), *act)));
            assert_eq!(look_up(&p, &format!("TRIAGE:{id}")), Some((a.clone(), *act)), "browsers may change the case of a scheme");
        }
        let id = a.id();
        let bad = [
            String::new(),
            "triage:".into(),
            "triage".into(),
            id.into(),
            format!("triage:{}", "0".repeat(32)),
            format!("triage://{id}"),
            format!("triage:{id}/"),
            format!("triage:{id} --yes"),
            format!("triage:{}", id.to_uppercase()),
            format!("triage:{}\"", &id[..31]),
            format!("triage:{}", &id[..31]),
            format!("other:{id}"),
            format!("triage:{}", "a".repeat(100_000)),
            "triage:..\\..\\calc.exe".into(),
            "é".repeat(20),
        ];
        for b in bad.iter().filter(|b| **b != format!("triage:{id}")) {
            assert!(look_up(&p, b).is_none(), "{b:.60}");
        }
    }

    #[test]
    fn buttons_fit_the_alert_and_never_share_an_id() {
        let a = Alert::new(1, Some(Rule::Busy), "k", "t".into(), "x".into()).link();
        assert_eq!(a.links.iter().map(|l| l.0).collect::<Vec<_>>(), [Act::Open, Act::Ignore, Act::Never]);
        let mut f = Alert::new(1, Some(Rule::Refresh), "k", "t".into(), "x".into());
        f.fixed = Some(3);
        let f = f.link();
        assert_eq!(f.links[1].0, Act::Undo);
        let ids: BTreeSet<_> = a.links.iter().chain(&f.links).map(|l| &l.1).collect();
        assert!(ids.len() == 5 && ids.iter().all(|i| good_id(i)));
    }

    #[test]
    fn answers_add_up() {
        let t = TempDir::new();
        let p = paths(&t);
        assert_eq!(answers(&p), Answers::default());
        let pin = Pin { program: "a.exe".into(), title: "t".into(), cpu: 2.0, disk: 0.0 };
        for s in [
            Say::Ignore(Rule::Mode, "m".into()),
            Say::Never(Rule::Busy, "a".into()),
            Say::Never(Rule::Leak, "a".into()),
            Say::Again(Rule::Leak),
            Say::Pin(pin.clone()),
            Say::Pin(Pin { cpu: 3.0, ..pin.clone() }),
            Say::Pin(Pin { program: "b.exe".into(), ..pin }),
            Say::Unpin("b.exe".into()),
            Say::Pause(77),
        ] {
            answer(&p, s).unwrap();
        }
        let a = answers(&p);
        assert_eq!((a.lines, a.paused, a.pins.len(), a.pins[0].cpu), (9, 77, 1, 3.0));
        assert_eq!(a.ignored, [(0, Rule::Mode, "m".into())]);
        assert_eq!(a.never.into_iter().collect::<Vec<_>>(), [(Rule::Busy, "a".into())]);
    }

    #[test]
    fn old_alerts_go_and_a_damaged_file_is_left_alone() {
        let t = TempDir::new();
        let p = paths(&t);
        let new = |time| Alert::new(time, Some(Rule::Disk), "C", "t".into(), "x".into()).link();
        add_alert(&p, &new(5)).unwrap();
        (0..KEEP + 5).for_each(|_| add_alert(&p, &new(win::now())).unwrap());
        assert_eq!(alerts(&p).len(), KEEP + 5);
        trim(&p);
        assert_eq!(alerts(&p).len(), KEEP);
        std::fs::write(file(&p, "alerts.jsonl"), "{\"broken\"").unwrap();
        trim(&p);
        assert_eq!(std::fs::read(file(&p, "alerts.jsonl")).unwrap(), b"{\"broken\"");
        // A state that cannot be read is an empty one, not a crash.
        std::fs::write(file(&p, "state.json"), "nonsense").unwrap();
        assert_eq!(state(&p), State::default());
    }
}
