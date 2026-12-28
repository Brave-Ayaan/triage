//! The state of the app and everything that changes it. No drawing, no terminal, so it can be
//! tested on its own. Long work runs on other threads and reports back as `Msg`.

use super::fx::{OPEN, Smooth};
use super::keys::{Action, Keys};
use super::modal::{Confirm, Modal, Preview, Then, What};
use super::pixel::Mood;
use super::theme::{Depth, Theme};
use super::tour::Tour;
use super::ui::Hit;
use crate::cleaner::{self, Category, Found, Method};
use crate::core::bench::{self, Bench, Part};
use crate::core::bottleneck::{self, Session};
use crate::core::changes::{self, Log, State};
use crate::core::config::{self, Config};
use crate::core::diskmap::{Kind, Map, Sizes};
use crate::core::fix::Outcome;
use crate::core::fmt::{count, size};
use crate::core::history::{History, percent};
use crate::core::layout::{self, Layout};
use crate::core::model::{Area, Change, Finding, Fix, Severity, checks};
use crate::core::ops::{self, Progress};
use crate::core::paths::{Paths, append_line};
use crate::core::prepare::{self, Tell};
use crate::core::sampler::{AppRow, Sample, group};
use crate::core::scan::{self, Control, Scan};
use crate::core::scene;
use crate::core::settings::{RealSystem, Setting};
use crate::core::snapshot::{Snapshot, StartupItem, SysSample};
use crate::core::space;
use crate::core::stress::Stress;
use crate::core::{collect, elevate, energy};
use crate::tui::screens::{xray, xray3d};
use crate::win::{self, locale, shell};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Sender;

/// Long and short names: first the keys 1 to 9 and 0, then the tabs that have a letter.
pub const TABS: [(&str, &str); 13] = [
    ("DASH", "DASH"),
    ("X-RAY", "XRAY"),
    ("DOCTOR", "DOC"),
    ("CLEAN", "CLEAN"),
    ("STARTUP", "BOOT"),
    ("HARDWARE", "HW"),
    ("BENCH", "BNCH"),
    ("HISTORY", "HIST"),
    ("SETTINGS", "SET"),
    ("DISK", "DISK"),
    ("WIDGETS", "WIDG"),
    ("TUNER", "TUNE"),
    ("FOLDERS", "FOLD"),
];
pub const DASH: usize = 0;
pub const XRAY: usize = 1;
pub const DOCTOR: usize = 2;
pub const CLEAN: usize = 3;
pub const STARTUP: usize = 4;
pub const HARDWARE: usize = 5;
pub const BENCH: usize = 6;
pub const HISTORY: usize = 7;
pub const SETTINGS: usize = 8;
pub const DISK: usize = 9;
pub const WIDGETS: usize = 10;
pub const TUNER: usize = 11;
pub const FOLDERS: usize = 12;

/// How long an event stays on the message line before tips return.
const EVENT_MS: u64 = 6000;
/// The shortest time between two messages that the user did not cause.
const HOLD_MS: u64 = 3000;
/// The mouse must rest this long on something before it is explained.
const REST_MS: u64 = 600;
/// Medi falls asleep after this long without a key or click.
const NAP_MS: u64 = 60_000;
pub const DAY: i64 = 86_400;
/// How long the user has to say that the picture is fine after a change of the refresh rate.
const KEEP_MS: u64 = 15_000;
/// A preview shows values read at most this long ago.
const CURRENT_MS: u64 = 60_000;

pub enum Msg {
    Input(Event),
    /// The answer to the Windows prompt.
    Admin(Result<(), String>),
    Sample(Box<Sample>),
    /// Hardware and settings, read once at the start and after changes.
    /// What was read, and the number of the reading.
    Facts(u32, Box<Snapshot>),
    Scan(scan::Event),
    /// What Triage prepares in the background, and how that ended.
    Prep(Tell),
    Prepared(Result<(), String>),
    ScanDone(Option<Box<Scan>>),
    /// The PC read again, with the number of the request.
    Refreshed(u32, Box<Scan>),
    Bench(Part, f32),
    Limits(Box<Session>),
    Probing(crate::core::investigate::Step),
    Tune(crate::core::tune::News),
    /// The search for unused folders: where it is, and its result.
    Looking(String, f32),
    Looked(Option<Box<crate::core::shrink::Look>>),
    /// Battery and sleep, read in the background.
    Slept(Box<crate::core::sleep::Sleep>),
    Stage(String, f32),
    Step(Progress),
    Done(Box<Finished>),
    /// `None` when it was stopped.
    Measured(u32, Option<Vec<Found>>),
    Map(char, Option<Box<Map>>),
    Space(super::space::Event),
    /// Something in the background could not be saved.
    Failed(String),
    /// The sizes of a drive so far.
    Mapping(char, Sizes),
    /// A page made in the background, with the number of the request.
    Page(u32, Box<Result<super::page::Page, String>>),
    /// The watcher was turned on or off, or that failed.
    Watcher(crate::core::watch::Mode, Result<(), String>),
    /// What switching to this scene changes.
    Scene(String, scene::Plan),
    /// The list of apps for "free memory", with the number of the request, and what became of them.
    RamList(u32, Vec<crate::core::freeram::Item>),
    Ram(u32, crate::core::freeram::Step),
    /// The stress test has stopped.
    Stressed,
    /// Seconds the PC was awake, by day.
    Awake(BTreeMap<i64, i64>),
}

/// The end of a job other than a scan.
#[derive(Default)]
pub struct Finished {
    pub outcomes: Vec<Outcome>,
    pub bench: Option<Bench>,
    pub limits: Option<Session>,
    pub probe: Option<crate::core::investigate::Report>,
    pub sleep: Option<crate::core::sleep::Sleep>,
    pub mark: Option<Result<crate::core::mark::Mark, String>>,
    pub tune: Option<Result<crate::core::tune::Report, String>>,
    pub scan: Option<Scan>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum JobKind {
    Scan,
    Clean,
    Apply,
    Undo,
    Bench,
    Mark,
    Tune,
    Shrink,
    Bottleneck,
    Investigate,
    Admin,
    Online,
    /// Emptying the undo area.
    Free,
    /// Removing everything Triage keeps.
    Remove,
}

impl JobKind {
    pub fn name(self) -> &'static str {
        match self {
            JobKind::Scan => "scan",
            JobKind::Clean => "cleaning",
            JobKind::Apply => "applying a change",
            JobKind::Undo => "undoing a change",
            JobKind::Bench => "benchmark",
            JobKind::Mark => "Triage Mark",
            JobKind::Tune => "auto-tuner",
            JobKind::Shrink => "folder press",
            JobKind::Bottleneck => "bottleneck finder",
            JobKind::Investigate => "investigation",
            JobKind::Admin => "administrator checks",
            JobKind::Online => "network checks",
            JobKind::Free => "emptying the undo area",
            JobKind::Remove => "removing Triage's data",
        }
    }

    /// The tab that shows it, where esc stops it and space pauses it. Others have none.
    pub fn home(self) -> Option<usize> {
        match self {
            JobKind::Scan | JobKind::Bottleneck | JobKind::Investigate => Some(DOCTOR),
            JobKind::Clean => Some(CLEAN),
            JobKind::Bench | JobKind::Mark => Some(BENCH),
            JobKind::Tune => Some(TUNER),
            JobKind::Shrink => Some(FOLDERS),
            _ => None,
        }
    }

    /// What it is for, and what it touches.
    pub fn aim(self) -> &'static str {
        match self {
            JobKind::Scan => "Reads settings, hardware and running programs to find what slows this PC down. It changes nothing.",
            JobKind::Clean => "Moves the files you ticked to the undo area. Windows' own tools remove the rest.",
            JobKind::Apply => "Writes the settings you approved. Each old value is saved first, so you can undo it.",
            JobKind::Undo => "Puts the old settings and files back.",
            JobKind::Bench => "Measures processor, memory, disk and graphics speed. It writes one test file and deletes it again.",
            JobKind::Mark => {
                "Measures the speed of every part with work whose result is known. It writes one temporary file and deletes it."
            }
            JobKind::Shrink => {
                "Compresses the folders you chose with what Windows has for that. Nothing in them changes, and undo unpacks them."
            }
            JobKind::Tune => "Tries processor settings of Windows one by one and measures each. All of them go back at the end.",
            JobKind::Bottleneck => "Measures graphics card and processor once a second while you play. It changes nothing.",
            JobKind::Investigate => {
                "Watches every program, then looks for the setting, script line or function behind what it does. It changes nothing."
            }
            JobKind::Admin => {
                "Reads boot times, battery use, sleep and other logs that only administrators can see. It may watch the system timer for 10 s. It changes nothing."
            }
            JobKind::Online => "Asks a few DNS servers how fast they answer. Nothing about this PC is sent.",
            JobKind::Free => "Deletes cleaned files for good, so their space is free.",
            JobKind::Remove => "Deletes Triage's settings, history and undo area.",
        }
    }
}

/// The result of the last clean.
pub struct Cleaned {
    pub done: Vec<Outcome>,
    pub bytes: u64,
    /// How much of it undo brings back. Windows' own tools remove things for good.
    pub back: u64,
    pub at: u64,
}

pub struct Job {
    pub kind: JobKind,
    pub ctl: &'static Control,
    pub started: u64,
    pub part: f32,
    pub stage: String,
    pub done: Vec<Outcome>,
    pub steps: usize,
    /// Bytes handled in finished steps, in the current one, and in total.
    pub bytes: (u64, u64, u64),
    /// Since when it is paused, and how long it was before that.
    pub idle: (Option<u64>, u64),
}

impl Job {
    /// How long it has worked, without pauses.
    pub fn spent(&self, now: u64) -> u64 {
        now.saturating_sub(self.started + self.idle.1 + self.idle.0.map_or(0, |s| now - s))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CheckState {
    Running,
    Done(Severity),
}

#[derive(Default)]
pub struct ScanView {
    pub states: HashMap<&'static str, CheckState>,
    pub samples: Vec<SysSample>,
    /// (sample index, app, unix time) of the highest CPU spike.
    pub spike: Option<(usize, String, i64)>,
    pub running: Option<&'static str>,
    pub quick: bool,
    /// What happened so far, oldest first.
    pub steps: Vec<StepLine>,
    /// The program that uses the processor most right now, and how much, in percent.
    pub busiest: Option<(String, f32)>,
}

/// One line of what a scan does.
pub struct StepLine {
    pub name: String,
    pub at: u64,
    pub took: Option<u64>,
    pub note: String,
}

impl ScanView {
    pub fn tell(&mut self, t: Tell, now: u64) {
        // What runs is over with its result, or when the next step begins.
        let last = self.steps.last_mut().filter(|s| s.took.is_none());
        if let Some(l) = last {
            l.took = Some(now.saturating_sub(l.at));
            if let Tell::Note(n) = &t {
                l.note = n.clone();
            }
        }
        if let Tell::Step(name) = t {
            self.steps.push(StepLine { name, at: now, took: None, note: String::new() });
        }
    }
}

/// What Triage reads in the background so that a scan need not wait for it.
#[derive(Default)]
pub struct Prep {
    /// The step that runs, and since when.
    pub now: Option<(String, u64)>,
    ctl: Option<&'static Control>,
    /// When to try next, and how often it was tried.
    next: u64,
    tries: u8,
    pub ready: bool,
}

#[cfg(test)]
impl Prep {
    pub fn pretend(&mut self) -> &'static Control {
        self.ctl.insert(Control::new())
    }
}

#[derive(Default)]
pub struct Message {
    pub text: String,
    pub at: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DashRow {
    App(usize),
    Child(usize, usize),
    More(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CleanRow {
    Category(Category),
    Rule(usize),
    Item(usize, usize),
}

/// Where the Disk tab is.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Kinds,
    /// The largest folders of one kind.
    In(Kind),
    /// Inside a folder, as positions in the tree.
    Folder(Vec<usize>),
}

pub struct DiskRow {
    pub name: String,
    pub bytes: u64,
    /// `None` is space nobody can explain, or that is free.
    pub kind: Option<Kind>,
    pub to: Option<Place>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tick {
    None,
    Some,
    All,
}

pub struct App {
    pub paths: Paths,
    pub cfg: Config,
    /// The panels of the Dashboard and X-RAY, the names of all layouts, and what is wrong with the chosen one.
    pub layout: Layout,
    pub layouts: Vec<String>,
    pub layout_problem: Option<String>,
    /// The user arranges the panels.
    pub edit: Option<super::layout::Edit>,
    /// Where panels can be arranged. Only drawing knows it.
    pub canvas: std::cell::Cell<Option<(layout::Surface, Rect)>>,
    /// The panel under a pressed mouse button, where that was, and where the panel is.
    pub grab: Option<(usize, (u16, u16), Rect)>,
    pub theme: Theme,
    pub depth: Depth,
    pub nerd: bool,
    pub basic: bool,
    pub keys: Keys,
    pub log: Log,
    /// Milliseconds since the start, and the wall clock. Only `run` moves them.
    pub now: u64,
    pub clock: i64,
    pub tab: usize,
    pub tab_at: u64,
    /// The tab before this one, for the gliding highlight.
    pub tab_from: usize,
    pub sel: [usize; TABS.len()],
    /// The user moved the selection on this tab, so its explanation goes on the message line.
    pub touched: bool,
    pub hover: Option<Hit>,
    hover_at: u64,
    pub hits: Vec<(Rect, Hit)>,
    pub page: usize,
    pub details: bool,
    pub filter: String,
    pub typing_filter: bool,
    pub message: Message,
    pub event: Option<(String, u64)>,
    /// A new text waits until the one on the message line was there long enough.
    pending: bool,
    /// What happened, with its unix time, newest last.
    pub activity: VecDeque<(i64, String)>,
    /// Whether the panel under the message line is open, and since when.
    pub panel: (bool, u64),
    /// Something changed, so the screen has to be drawn again.
    pub dirty: bool,
    pub quit: bool,
    /// The user wants to quit as soon as the running step has ended.
    quitting: bool,
    /// Administrator steps need no further prompt.
    pub admin: bool,
    pub prep: Prep,
    /// The Windows prompt is open.
    pub asking: bool,
    /// When Triage last offered a check.
    pub offered: i64,
    pub splash: Option<u64>,

    pub live: VecDeque<SysSample>,
    /// When the newest of them came.
    pub live_at: u64,
    /// How far the text on the screen can scroll. Only drawing knows it.
    pub most: std::cell::Cell<usize>,
    /// The highlight of the selected row, which slides.
    pub cursor: std::cell::Cell<super::ui::Cursor>,
    pub apps: Vec<AppRow>,
    pub xray: xray::State,
    pub monitor: super::monitor::Monitor,
    pub tune: super::tune::View,
    pub press: super::press::View,
    pub procs: usize,
    /// The use of each logical processor.
    pub cores: Vec<Smooth>,
    pub down_bps: f32,
    pub up_bps: f32,
    pub free: u64,
    pub uptime_s: u64,
    /// When the window lost the focus.
    pub away: Option<u64>,
    /// Triage has a window of its own, which can show more than a terminal.
    pub window: bool,
    /// Medi in the picture that is being drawn, for the window.
    pub robots: std::cell::RefCell<Vec<super::canvas::Robot>>,
    /// When the user last pressed or clicked something.
    pub poke: u64,
    /// The key that is down, and when it was pressed or last repeated.
    down: Option<(KeyCode, u64)>,
    /// The key press being handled is only a repeat of a held key.
    pub held: bool,
    /// Where the last click was, and when the button there turned into another one.
    clicked: Option<(u16, u16)>,
    swapped: Option<u64>,
    /// When a test ended that the user was stopping.
    ended: Option<u64>,
    /// The PC is being read again after a change, so lists may still show the old state.
    stale: bool,
    /// The number of the newest reading that was asked for. Older ones come too late.
    pub reading: u32,
    /// When the findings were last read from the PC, and whether a fix preview waits for that.
    current: Option<u64>,
    fix_after: bool,
    /// The window cannot show anything useful, so keys do nothing either.
    pub small: bool,
    /// What is wrong with the keys in the settings file.
    pub key_problems: Vec<String>,
    /// Changes of the refresh rate that go back at this time, unless the user keeps them.
    pub keep: Option<(Vec<u32>, u64)>,
    /// First line shown of a finding's details.
    pub scroll: usize,
    /// CPU, GPU, memory, disk in percent, and the network in bytes per second.
    pub values: [Smooth; 5],
    /// Progress of the running job.
    pub part: Smooth,
    pub sort: usize,
    pub open_apps: HashSet<String>,
    pub all_children: HashSet<String>,

    pub facts: Option<Snapshot>,
    /// The facts were read since the start, not taken from the last scan.
    fresh: bool,
    pub scan: Option<Scan>,
    pub view: ScanView,
    pub report_at: u64,
    /// The bottleneck finder, on the Doctor tab until esc closes it.
    pub limits: Option<Session>,
    /// The investigation, on the Doctor tab until esc closes it.
    pub probe: super::investigate::Probe,
    /// Battery and sleep, on the Doctor tab until esc closes it.
    pub nap: super::sleep::Nap,
    /// Triage Mark, on the Benchmark tab until esc closes it.
    pub mark: super::mark::View,
    pub area: Option<usize>,
    pub finding: usize,
    pub flash: Option<(Vec<Area>, u64)>,
    /// The areas the running fix touches.
    touching: Vec<Area>,

    pub found: Option<Vec<Found>>,
    pub found_new: Vec<Found>,
    pub measured: i64,
    pub measuring: bool,
    pub measure_ctl: (u32, &'static Control),
    pub tour: Option<Tour>,
    /// A running stress test.
    pub stress: Option<Stress>,
    pub meter: energy::Meter,
    pub awake: BTreeMap<i64, i64>,
    /// What each app used in the last minute: (when, [cpu, disk, gpu]).
    pub past: HashMap<String, VecDeque<(u64, [f32; 3])>>,
    /// When each app was last seen in front, in unix seconds. Only this session knows.
    pub front: HashMap<String, i64>,
    /// The "free memory" window, while a question about one of its apps is open.
    pub ram: Option<Box<super::freeram::View>>,
    /// Counts pages made in the background. Only the newest one opens.
    pub page_no: u32,
    pub map_ctl: &'static Control,
    clean_after: bool,
    pub ticked: HashSet<(&'static str, PathBuf)>,
    /// What the user ticked and unticked. It outlives a new measurement.
    choices: HashMap<(&'static str, PathBuf), bool>,
    pub closed: HashSet<Category>,
    pub opened: HashSet<&'static str>,
    pub maps: HashMap<char, Map>,
    /// The drive that is being added up, and its sizes so far.
    pub mapping: Option<(char, Sizes)>,
    /// What the Disk tab lists.
    pub place: Place,
    pub drive: usize,
    pub space: super::space::State,
    pub cleaned: Option<Cleaned>,

    pub history: History,
    pub job: Option<Job>,
    pub modal: Option<Modal>,
    pub modal_at: u64,
    pub closing: Option<(Modal, u64)>,
    pub themes: Vec<String>,

    pub tx: Option<Sender<Msg>>,
    /// Tells the sampler thread whether anyone is looking.
    pub sampling: Arc<AtomicBool>,
    /// Whether it should also read what X-RAY shows.
    pub detail: Arc<AtomicBool>,
    /// Milliseconds between two samples.
    pub interval: Arc<AtomicU32>,
}

impl App {
    pub fn new(paths: Paths, cfg: Config, tx: Option<Sender<Msg>>) -> Self {
        let log = Log::open(paths.changes(), scan::new_session());
        let (keys, bad) = Keys::new(&cfg.keys);
        let scan = Scan::load(&paths);
        let mut a = App {
            layout: Layout::default(),
            layouts: layout::names(&paths.layouts()),
            layout_problem: None,
            edit: None,
            canvas: Default::default(),
            grab: None,
            theme: Theme::default(),
            depth: Depth::True,
            nerd: false,
            basic: false,
            keys,
            log,
            now: 1,
            clock: win::now(),
            tab: 0,
            tab_at: 0,
            tab_from: 0,
            sel: [0; TABS.len()],
            touched: false,
            hover: None,
            hover_at: 0,
            hits: vec![],
            page: 10,
            details: false,
            filter: String::new(),
            typing_filter: false,
            message: Message::default(),
            event: None,
            pending: false,
            activity: VecDeque::new(),
            panel: (false, 0),
            dirty: true,
            quit: false,
            quitting: false,
            admin: false,
            prep: Prep::default(),
            asking: false,
            offered: std::fs::read_to_string(paths.offered()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0),
            splash: None,
            live: VecDeque::new(),
            live_at: 0,
            most: Default::default(),
            cursor: Default::default(),
            apps: vec![],
            xray: Default::default(),
            monitor: Default::default(),
            tune: Default::default(),
            press: Default::default(),
            procs: 0,
            cores: vec![],
            down_bps: 0.0,
            up_bps: 0.0,
            free: 0,
            uptime_s: 0,
            away: None,
            window: false,
            robots: Default::default(),
            poke: 0,
            down: None,
            held: false,
            clicked: None,
            swapped: None,
            ended: None,
            stale: false,
            reading: 0,
            current: None,
            fix_after: false,
            small: false,
            key_problems: bad,
            keep: None,
            scroll: 0,
            values: [Smooth::default(); 5],
            part: Smooth::default(),
            sort: 2,
            open_apps: HashSet::new(),
            all_children: HashSet::new(),
            fresh: false,
            facts: scan.as_ref().map(|s| s.snapshot.clone()),
            scan,
            view: ScanView::default(),
            report_at: 0,
            limits: None,
            probe: Default::default(),
            nap: Default::default(),
            mark: Default::default(),
            area: None,
            finding: 0,
            flash: None,
            touching: vec![],
            found: None,
            found_new: vec![],
            measured: 0,
            measuring: false,
            measure_ctl: (0, Control::new()),
            tour: None,
            stress: None,
            meter: energy::Meter::load(&paths),
            awake: BTreeMap::new(),
            past: HashMap::new(),
            front: HashMap::new(),
            ram: None,
            page_no: 0,
            map_ctl: Control::new(),
            clean_after: false,
            ticked: HashSet::new(),
            choices: HashMap::new(),
            closed: HashSet::new(),
            opened: HashSet::new(),
            maps: HashMap::new(),
            mapping: None,
            space: Default::default(),
            place: Place::Kinds,
            drive: 0,
            cleaned: None,
            history: History::load(&paths),
            job: None,
            modal: None,
            modal_at: 0,
            closing: None,
            themes: Theme::names(&paths.themes()),
            tx,
            sampling: Arc::new(AtomicBool::new(true)),
            detail: Arc::new(AtomicBool::new(false)),
            interval: Arc::new(AtomicU32::new(cfg.dash.refresh_ms)),
            paths,
            cfg,
        };
        a.apply_look();
        a
    }

    /// Applies the look settings after they changed.
    pub fn apply_look(&mut self) {
        self.try_theme(&self.cfg.look.theme.clone());
        self.load_layout();
        self.interval.store(self.cfg.dash.refresh_ms, Relaxed);
        self.nerd = match self.cfg.look.icons.as_str() {
            // The window has its own letters, without them.
            _ if self.window => false,
            "nerd" => true,
            "plain" => false,
            // WezTerm ships the icons with every font. Elsewhere nobody can tell.
            _ => std::env::var("TERM_PROGRAM").is_ok_and(|t| t == "WezTerm"),
        };
    }

    /// Shows a theme without saving it.
    pub fn try_theme(&mut self, name: &str) {
        match Theme::load(name, &self.paths.themes()) {
            Ok(t) => {
                let t = t.personal(&self.cfg.look.accent, &self.cfg.look.robot);
                self.theme = if self.cfg.look.transparent { t.transparent() } else { t };
            }
            Err(e) => {
                self.theme = Theme::default();
                self.say(e);
            }
        }
    }

    pub fn still(&self) -> bool {
        self.cfg.look.reduce_motion || self.depth == Depth::None
    }

    /// What Medi does, how far in its movement, and when to draw it again.
    pub fn robot(&self, m: Mood) -> (Mood, u64, Option<u64>) {
        const EACH: u64 = 33;
        if self.still() {
            return (m, 0, None);
        }
        if let Some(at) = self.away {
            return (m, at, None);
        }
        if matches!(m, Mood::Idle | Mood::Worried | Mood::Happy) && self.now.saturating_sub(self.poke) > NAP_MS {
            return (Mood::Asleep, 0, None);
        }
        (m, self.now, Some(self.now + EACH))
    }

    pub fn show_mascot(&self, screen: Rect) -> bool {
        self.cfg.look.mascot && screen.width >= 100
    }

    pub fn time(&self, unix: i64) -> String {
        locale::time(unix, &self.cfg.look.clock)
    }

    /// Shows an event on the message line.
    pub fn say(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.note(self.keys.own(&s));
        self.event = Some((s, self.now));
    }

    /// Adds a line to the activity list.
    pub fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        if self.activity.back().is_some_and(|l| l.1 == s) {
            return;
        }
        self.activity.push_back((self.clock, s));
        if self.activity.len() > 200 {
            self.activity.pop_front();
        }
    }

    // ---------------------------------------------------------------- background work

    pub fn spawn(&self, f: impl FnOnce(Sender<Msg>) + Send + 'static) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || f(tx));
        }
    }

    pub fn start(&mut self, kind: JobKind, stage: &str) -> Option<&'static Control> {
        if self.job.is_some() {
            self.say("Something is still running. Wait for it, or press esc to cancel it");
            return None;
        }
        self.quiet_drive(kind);
        // It would slow down what is measured. A scan waits for it instead.
        if !matches!(kind, JobKind::Scan | JobKind::Admin)
            && let Some(c) = self.prep.ctl
        {
            c.cancel.store(true, Relaxed);
        }
        let ctl = Control::new();
        self.note(format!("Started: {}", kind.name()));
        self.part = Smooth::default();
        self.job = Some(Job {
            kind,
            ctl,
            started: self.now,
            part: 0.0,
            stage: stage.into(),
            done: vec![],
            steps: 0,
            bytes: (0, 0, 0),
            idle: (None, 0),
        });
        Some(ctl)
    }

    /// The helper may have started, or ended, with the last step.
    fn see_admin(&mut self) {
        if self.tx.is_some() {
            self.admin = elevate::active();
        }
    }

    /// Shows the Windows prompt. Everything after it uses the same helper until Triage closes.
    pub fn ask_admin(&mut self) {
        self.admin = elevate::active();
        if self.admin || self.asking {
            return;
        }
        self.asking = true;
        self.say("Windows asks for administrator rights once. Without them, some checks stay locked");
        self.spawn(|tx| {
            let _ = tx.send(Msg::Admin(elevate::connect()));
        });
    }

    /// Reads what takes Windows long, once, while nothing else runs.
    fn prepare(&mut self) {
        let p = &mut self.prep;
        let idle = self.job.is_none() && self.stress.is_none() && !self.measuring && self.splash.is_none();
        if self.tx.is_none() || !self.admin || p.ready || p.ctl.is_some() || p.tries >= 5 || self.now < p.next || !idle {
            return;
        }
        if prepare::ready() {
            p.ready = true;
            return;
        }
        let ctl = Control::new();
        (p.ctl, p.tries) = (Some(ctl), p.tries + 1);
        self.say("Preparing and gathering data in the background, so that scans start faster");
        let cfg = self.cfg.clone();
        self.spawn(move |tx| {
            let r = prepare::reports(&cfg, true, &|| ctl.cancelled(), &mut |t| drop(tx.send(Msg::Prep(t))));
            let _ = tx.send(Msg::Prepared(r.map(drop)));
        });
    }

    fn prepared(&mut self, r: Result<(), String>) {
        (self.prep.now, self.prep.ctl, self.prep.next) = (None, None, self.now + 5_000);
        if r.is_ok() {
            self.prep.ready = true;
            self.note("Ready: the battery and sleep reports are read");
        }
    }

    /// Whether the running scan still gathers what its checks need.
    pub fn preparing(&self) -> bool {
        self.scanning() && self.view.states.is_empty() && self.view.samples.is_empty() && self.found_new.is_empty()
    }

    fn admin_answer(&mut self, r: Result<(), String>) {
        self.asking = false;
        match r {
            Ok(()) => {
                self.admin = true;
                self.say("Administrator rights are on until you close Triage");
                self.recover_tune(false);
                // Old cleaned files that only administrators can delete are due now.
                let (paths, cfg) = (self.paths.clone(), self.cfg.clone());
                self.spawn(move |_| ops::tidy(&paths, &cfg));
                // Sizes that were locked can be read now. Never under the user's ticks.
                if self.found.as_ref().is_some_and(|f| f.iter().any(|f| f.locked)) && !self.touched && self.modal.is_none() {
                    self.measure();
                }
            }
            Err(e) => {
                self.say(format!("{} · press A to ask Windows again", sentence(&e)));
            }
        }
    }

    /// Reads the PC when a screen needs more than the last scan knows.
    pub fn need_facts(&mut self) {
        if !self.fresh && !self.stale && self.tx.is_some() {
            self.stale = true;
            self.load_facts();
        }
    }

    pub fn load_facts(&self) {
        let n = self.reading;
        self.spawn(move |tx| {
            let _ = tx.send(Msg::Facts(n, Box::new(collect::snapshot())));
        });
    }

    pub fn start_scan(&mut self, quick: bool) {
        self.scan_in_background(quick);
        if self.scanning() {
            (self.area, self.limits, self.probe.open, self.nap.open) = (None, None, false, false);
            self.go(DOCTOR);
        }
    }

    fn scan_in_background(&mut self, quick: bool) {
        let Some(ctl) = self.start(JobKind::Scan, "starting") else { return };
        self.view = ScanView { quick, ..Default::default() };
        self.found_new.clear();
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            // A scan that was stopped is over for the user, and a new one may run already.
            let send = |m| {
                if !ctl.cancelled() {
                    let _ = tx.send(m);
                }
            };
            let s = scan::run(&cfg, &paths, quick, ctl, &mut |e| send(Msg::Scan(e)));
            send(Msg::ScanDone(s.map(Box::new)));
        });
    }

    pub fn start_bench(&mut self) {
        let Some(ctl) = self.start(JobKind::Bench, "starting") else { return };
        self.mark.open = false;
        self.go(BENCH);
        let paths = self.paths.clone();
        self.spawn(move |tx| {
            let b = bench::run(&paths, &bench::FULL, ctl, &mut |p, f| {
                let _ = tx.send(Msg::Bench(p, f));
            });
            let error = b.as_ref().and_then(|b| append_line(&paths.benches(), b).err());
            let _ = tx.send(Msg::Done(Box::new(Finished { bench: b, error, ..Default::default() })));
        });
    }

    fn start_bottleneck(&mut self) {
        let Some(ctl) = self.start(JobKind::Bottleneck, "measuring what limits the speed") else { return };
        self.probe.open = false;
        self.limits = Some(Session { seconds: bottleneck::SECONDS, ..Default::default() });
        self.go(DOCTOR);
        self.say("Switch to your game now. Triage measures for a minute");
        self.spawn(move |tx| {
            let s = bottleneck::run(bottleneck::SECONDS, ctl, &mut |s| {
                let _ = tx.send(Msg::Limits(Box::new(s.clone())));
            });
            let _ = tx.send(Msg::Done(Box::new(Finished { limits: Some(s), ..Default::default() })));
        });
    }

    /// Applies what the preview showed, with a benchmark on both sides if wanted.
    pub fn start_apply(&mut self, job: ops::Job, measure: bool) {
        let kind = match () {
            _ if !job.sets.is_empty() => JobKind::Apply,
            _ if !job.packs.is_empty() => JobKind::Shrink,
            _ => JobKind::Clean,
        };
        let Some(ctl) = self.start(kind, "starting") else { return };
        if let Some(j) = &mut self.job {
            j.steps = job.steps();
            j.bytes.2 = job.bytes();
        }
        self.cleaned = None;
        let (cfg, paths, session) = (self.cfg.clone(), self.paths.clone(), self.log.session.clone());
        self.spawn(move |tx| {
            let run = |what: &str| {
                bench::run(&paths, &bench::FULL, ctl, &mut |p, f| {
                    let _ = tx.send(Msg::Stage(format!("{what} · {}", p.title()), f));
                })
                .inspect(|b| {
                    let _ = append_line(&paths.benches(), b);
                })
            };
            let mut end = Finished::default();
            if measure && run("measuring before").is_none() {
                let _ = tx.send(Msg::Done(Box::new(end)));
                return;
            }
            let mut log = Log::open(paths.changes(), session);
            // The refresh rate comes last, so the question whether the picture is fine follows at once.
            let mut job = job;
            let screens = job.sets.extract_if(.., |s| matches!(s.1.setting, Setting::Refresh { .. })).collect();
            let screens = ops::Job { sets: screens, ..Default::default() };
            let mut apply = |job: &ops::Job| {
                ops::apply(&mut RealSystem, &paths, &cfg, &mut log, job, ctl, &mut |p| {
                    let _ = tx.send(Msg::Step(p));
                })
            };
            end.outcomes = apply(&job);
            let safe = !job.restore_point || end.outcomes.first().is_some_and(|o| o.ok);
            if measure && safe {
                end.bench = run("measuring after");
            }
            if safe && !screens.sets.is_empty() {
                end.outcomes.extend(apply(&screens));
            }
            let _ = tx.send(Msg::Done(Box::new(end)));
        });
    }

    /// The watcher adds changes of its own while Triage is open.
    fn reload_log(&mut self) {
        self.log = Log::open(self.paths.changes(), self.log.session.clone());
    }

    pub fn start_undo(&mut self, ids: Vec<u32>) {
        if ids.is_empty() {
            return self.say("There is nothing to undo");
        }
        let Some(ctl) = self.start(JobKind::Undo, "undoing") else { return };
        if let Some(j) = &mut self.job {
            j.steps = ids.len();
        }
        let (cfg, paths, session) = (self.cfg.clone(), self.paths.clone(), self.log.session.clone());
        self.spawn(move |tx| {
            let mut log = Log::open(paths.changes(), session);
            let outcomes = ops::undo(&mut RealSystem, &paths, &cfg, &mut log, &ids, ctl, &mut |p| {
                let _ = tx.send(Msg::Step(p));
            });
            let _ = tx.send(Msg::Done(Box::new(Finished { outcomes, ..Default::default() })));
        });
    }

    /// Empties the undo area, or removes everything Triage keeps.
    fn start_free(&mut self, all: bool) {
        let Some(ctl) = self.start(if all { JobKind::Remove } else { JobKind::Free }, "emptying the undo area") else { return };
        let (cfg, paths, session) = (self.cfg.clone(), self.paths.clone(), self.log.session.clone());
        if let Some(j) = &mut self.job {
            j.steps = ops::waiting(&self.log).len();
        }
        self.spawn(move |tx| {
            let mut log = Log::open(paths.changes(), session);
            let mut end = Finished::default();
            if all {
                end.error = ops::remove_everything(&paths, &cfg, &mut log).err();
            } else {
                end.outcomes = ops::free_now(&paths, &cfg, &mut log, ctl, &mut |p| {
                    let _ = tx.send(Msg::Step(p));
                });
            }
            let _ = tx.send(Msg::Done(Box::new(end)));
        });
    }

    /// While the PC is read again, a job must not start from what was true before.
    fn wait_for_reading(&mut self) -> bool {
        if self.stale {
            self.say("One moment: Triage is still reading the last change");
        }
        self.stale
    }

    fn start_admin(&mut self) {
        if self.wait_for_reading() {
            return;
        }
        let Some(mut s) = self.scan.clone().filter(|_| elevate::active()) else { return self.ask_admin() };
        let Some(ctl) = self.start(JobKind::Admin, "reading what only administrators can see (about 30 s)") else { return };
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let mut end = Finished::default();
            // The reports first, because Triage may be reading them already.
            let sleep = prepare::reports(&cfg, false, &|| ctl.cancelled(), &mut |t| {
                if let Tell::Step(s) = t {
                    let _ = tx.send(Msg::Stage(format!("gathering data · {s}"), 0.2));
                }
            });
            let _ = tx.send(Msg::Stage("reading what only administrators can see (about 10 s)".into(), 0.6));
            match elevate::run(&cfg, vec![elevate::Action::Read { timers: true }], ctl, &mut |_| ()) {
                _ if ctl.cancelled() => end.error = Some("Stopped. Nothing was read".into()),
                Ok(r) => {
                    // The rest may be from last week, and all of it will count as read now.
                    s.refresh(&cfg);
                    if let Some(a) = r.readings {
                        a.merge(&mut s.snapshot);
                    }
                    if let Ok(l) = sleep {
                        s.snapshot.sleep.get_or_insert_with(crate::core::sleep::Sleep::read).unlock(l);
                    }
                    s.recheck(&cfg);
                    end.error = s.save(&paths).err();
                    end.scan = Some(s);
                }
                Err(e) => end.error = Some(e),
            }
            let _ = tx.send(Msg::Done(Box::new(end)));
        });
    }

    fn start_online(&mut self) {
        if self.wait_for_reading() {
            return;
        }
        let Some(mut s) = self.scan.clone() else { return self.say("Scan first: press s") };
        let Some(ctl) = self.start(JobKind::Online, "asking DNS servers [online]") else { return };
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            s.refresh(&cfg);
            scan::go_online(&mut s, &cfg, ctl);
            let error = s.save(&paths).err();
            let _ = tx.send(Msg::Done(Box::new(Finished { scan: Some(s), error, ..Default::default() })));
        });
    }

    /// Measures what can be cleaned. Quick, so it does not block other jobs.
    pub fn measure(&mut self) {
        if self.measuring {
            return;
        }
        self.measuring = true;
        let (n, ctl) = (self.measure_ctl.0 + 1, Control::new());
        self.measure_ctl = (n, ctl);
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let f = cleaner::scan(&cfg, &paths, Some(&ctl.cancel), &mut |_| ());
            let _ = tx.send(Msg::Measured(n, (!ctl.cancelled()).then_some(f)));
        });
    }

    /// Measures again after the rules for it changed.
    fn forget_found(&mut self) {
        self.measure_ctl.1.cancel.store(true, Relaxed);
        self.measure_ctl.0 += 1;
        (self.measuring, self.found) = (false, None);
        if self.tab == CLEAN {
            self.measure();
        }
    }

    /// Shows the saved map of a drive, or adds it up. `again` always adds it up.
    pub fn map_drive(&mut self, again: bool) {
        let Some(v) = self.drive_letter() else { return };
        if !again
            && !self.maps.contains_key(&v)
            && self.tx.is_some()
            && let Some(m) = Map::load(&self.paths, v)
        {
            self.maps.insert(v, m);
        }
        if self.mapping.is_some() || (self.maps.contains_key(&v) && !again) {
            return;
        }
        self.add_up(v);
    }

    /// Adds up a drive in the background.
    pub fn add_up(&mut self, v: char) {
        if self.measuring_now() {
            return self.say("Reading a drive would disturb what runs now. Press a when it is done");
        }
        self.mapping = Some((v, Default::default()));
        self.note(format!("Started: adding up the folders on {v}:"));
        let paths = self.paths.clone();
        let ctl = Control::new();
        self.map_ctl = ctl;
        self.spawn(move |tx| {
            let mut last = std::time::Instant::now();
            let map = space::read(&paths, v, ctl, &mut |s| {
                if last.elapsed().as_millis() > 400 {
                    last = std::time::Instant::now();
                    let _ = tx.send(Msg::Mapping(v, *s));
                }
            });
            let map = map.map(|(m, saved)| {
                if let Err(e) = saved {
                    let _ = tx.send(Msg::Failed(e));
                }
                Box::new(m)
            });
            let _ = tx.send(Msg::Map(v, map));
        });
    }

    pub fn drive_letter(&self) -> Option<char> {
        self.drives().get(self.drive).copied()
    }

    pub fn map(&self) -> Option<&Map> {
        self.maps.get(&self.drive_letter()?)
    }

    pub fn disk_rows(&self) -> Vec<DiskRow> {
        let Some(m) = self.map() else { return vec![] };
        let mut v: Vec<DiskRow> = match &self.place {
            Place::Kinds => {
                let row = |k: Kind| DiskRow { name: k.title().into(), bytes: m.root.by[k as usize], kind: Some(k), to: Some(Place::In(k)) };
                let mut v: Vec<_> = Kind::ALL.into_iter().map(row).filter(|r| r.bytes > 0).collect();
                if m.unknown() > 0 {
                    v.push(DiskRow { name: "Hidden by Windows".into(), bytes: m.unknown(), kind: None, to: None });
                }
                v
            }
            Place::In(k) => m
                .of(*k)
                .into_iter()
                .map(|(p, bytes)| DiskRow { name: m.names(&p).join(r"\"), bytes, kind: Some(*k), to: Some(Place::Folder(p)) })
                .collect(),
            Place::Folder(p) => {
                let Some(f) = m.at(p) else { return vec![] };
                let mut v: Vec<_> = f
                    .kids
                    .iter()
                    .enumerate()
                    .map(|(i, c)| DiskRow {
                        name: c.name.clone(),
                        bytes: c.bytes(),
                        kind: Some(c.kind()),
                        to: (!c.kids.is_empty()).then(|| Place::Folder([&p[..], &[i]].concat())),
                    })
                    .collect();
                let rest = f.bytes().saturating_sub(v.iter().map(|r| r.bytes).sum());
                if rest > 0 {
                    v.push(DiskRow { name: "Files and small folders".into(), bytes: rest, kind: Some(Kind::Other), to: None });
                }
                v
            }
        };
        v.sort_by_key(|r| std::cmp::Reverse(r.bytes));
        v.retain(|r| self.matches(&r.name));
        v
    }

    pub fn disk_go(&mut self, to: Place) {
        self.place = to;
        self.filter.clear();
        self.sel[DISK] = 0;
        self.touched = false;
    }

    fn disk_up(&mut self) {
        let to = match &self.place {
            Place::Folder(p) if !p.is_empty() => Place::Folder(p[..p.len() - 1].to_vec()),
            _ => Place::Kinds,
        };
        self.disk_go(to);
    }

    fn next_drive(&mut self, d: i32) {
        let n = self.drives().len().max(1) as i32;
        self.drive = (self.drive as i32 + d).rem_euclid(n) as usize;
        self.disk_go(Place::Kinds);
        self.map_drive(false);
        self.space.pick = Default::default();
        if self.space.on {
            self.load_space();
        }
    }

    /// The path of the selected folder on the Disk tab, or of the folder that is open.
    pub fn disk_path(&self) -> Option<PathBuf> {
        if self.space.on {
            return self.space_path();
        }
        let m = self.map()?;
        let row = self.disk_rows().into_iter().nth(self.sel[DISK]);
        let open = match &self.place {
            Place::Folder(p) => m.names(p).join(r"\"),
            _ => String::new(),
        };
        let part = match (row, &self.place) {
            (Some(DiskRow { to: Some(Place::Folder(p)), .. }), _) => m.names(&p).join(r"\"),
            (Some(DiskRow { kind: Some(_), name, .. }), Place::Folder(_)) if name != "Files and small folders" => format!(r"{open}\{name}"),
            _ => open,
        };
        Some(PathBuf::from(format!(r"{}:\{}", self.drive_letter()?, part.trim_start_matches('\\'))))
    }

    pub fn drives(&self) -> Vec<char> {
        self.facts.iter().flat_map(|f| f.volumes.iter().map(|v| v.letter)).collect()
    }

    /// New facts about the PC. The selection on the Startup tab stays on the same program.
    fn set_facts(&mut self, f: Snapshot) {
        let at = self.startup_items().get(self.sel[STARTUP]).map(|x| x.setting.clone());
        self.facts = Some(f);
        (self.fresh, self.stale) = (true, false);
        if self.tab == DISK {
            self.map_drive(false);
        }
        let new = self.startup_items().iter().position(|x| Some(&x.setting) == at.as_ref());
        let last = self.startup_items().len().saturating_sub(1);
        self.sel[STARTUP] = new.unwrap_or(self.sel[STARTUP]).min(last);
    }

    /// Reads the PC again after something changed, keeping slow measurements.
    fn refresh(&mut self) {
        self.stale = self.tx.is_some();
        self.reading += 1;
        let (cfg, n) = (self.cfg.clone(), self.reading);
        match self.scan.clone() {
            Some(mut s) => self.spawn(move |tx| {
                s.refresh(&cfg);
                let _ = tx.send(Msg::Refreshed(n, Box::new(s)));
            }),
            None => self.load_facts(),
        }
    }

    // ---------------------------------------------------------------- messages

    pub fn update(&mut self, m: Msg) {
        // Moving the mouse and releasing a key change nothing by themselves, and the event loop waits
        // for the final size of a window.
        self.dirty |= !matches!(&m, Msg::Input(Event::Mouse(MouseEvent { kind: MouseEventKind::Moved, .. })))
            && !matches!(&m, Msg::Input(Event::Key(k)) if k.kind == KeyEventKind::Release)
            && !matches!(&m, Msg::Input(Event::Resize(..)));
        match m {
            Msg::Input(Event::Key(k)) if k.kind == KeyEventKind::Release => self.down = None,
            Msg::Input(Event::Key(k)) => {
                // Windows repeats a held key as if it were pressed again and again.
                self.held = self.down.is_some_and(|(c, at)| c == k.code && self.now - at < 1100);
                self.down = Some((k.code, self.now));
                self.poke = self.now;
                self.key(k);
                self.held = false;
            }
            Msg::Admin(r) => self.admin_answer(r),
            Msg::Input(Event::Mouse(e)) => self.mouse(e),
            Msg::Input(Event::FocusLost) => (self.away, self.down) = (Some(self.now), None),
            Msg::Input(Event::FocusGained) => (self.away, self.poke) = (None, self.now),
            Msg::Input(_) => {}
            Msg::Sample(s) => self.sample(*s),
            // Something newer may have arrived first.
            Msg::Facts(n, f) if n == self.reading && (self.stale || !self.fresh) => self.set_facts(*f),
            Msg::Facts(..) => {}
            Msg::Scan(e) => self.scan_event(e),
            Msg::Prep(t) => {
                if let Tell::Step(s) = t {
                    self.note(format!("Preparing: {s}"));
                    self.prep.now = Some((s, self.now));
                }
            }
            Msg::Prepared(r) => self.prepared(r),
            Msg::ScanDone(s) => self.scan_done(s.map(|s| *s)),
            Msg::Refreshed(n, _) if n != self.reading => {}
            Msg::Refreshed(_, s) => {
                self.set_facts(s.snapshot.clone());
                self.set_scan(*s);
                let (s, paths) = (self.scan.clone(), self.paths.clone());
                self.spawn(move |_| drop(s.map(|s| s.save(&paths))));
                if std::mem::take(&mut self.fix_after) && self.modal.is_none() {
                    self.fix();
                }
            }
            Msg::Bench(p, f) => self.stage(format!("measuring {}", p.title()), f),
            Msg::Limits(s) => {
                self.stage("measuring what limits the speed".into(), s.moments.len() as f32 / s.seconds.max(1) as f32);
                self.limits = Some(*s);
            }
            Msg::Probing(s) => self.probe_step(s),
            Msg::Tune(n) => self.tune_news(n),
            Msg::Looking(at, part) => self.looking(at, part),
            Msg::Looked(l) => self.looked(l),
            Msg::Slept(s) => self.set_sleep(*s),
            Msg::Stage(s, f) => self.stage(s, f),
            Msg::Step(p) => self.step(p),
            Msg::Done(d) => self.done(*d),
            Msg::Measured(n, _) if n != self.measure_ctl.0 => {}
            Msg::Measured(_, None) => (self.measuring, self.clean_after) = (false, false),
            Msg::Measured(_, Some(f)) => {
                self.measuring = false;
                self.set_found(f);
                self.space_goal();
                // Never in place of a window the user is looking at.
                if std::mem::take(&mut self.clean_after) && self.modal.is_none() {
                    self.open_clean(false);
                }
            }
            Msg::Page(n, p) => self.show_page(n, *p),
            Msg::Watcher(m, r) => self.watcher_done(m, r),
            Msg::Awake(v) => self.awake = v,
            Msg::Stressed => self.stressed(),
            Msg::RamList(n, v) => self.show_ram(n, v),
            Msg::Ram(n, s) => self.ram_step(n, s),
            Msg::Scene(name, plan) => self.scene_ready(&name, plan),
            Msg::Space(e) => self.space_event(e),
            Msg::Failed(e) => self.say(sentence(&e)),
            Msg::Mapping(c, s) => self.mapping = Some((c, s)),
            Msg::Map(c, m) => {
                self.mapping = None;
                let shown = self.drive_letter() == Some(c);
                if let Some(m) = m {
                    self.note(format!("Added up {c}: {} in folders", size(m.root.bytes())));
                    self.maps.insert(c, *m);
                    if shown && self.space.on {
                        self.load_space();
                    }
                    if shown {
                        self.sel[DISK] = 0;
                        self.place = Place::Kinds;
                    }
                } else if !self.map_ctl.cancelled() {
                    self.say(format!("{c}: could not be read to the end"));
                }
                // The user may have switched to another drive meanwhile. One that was stopped stays stopped.
                if self.tab == DISK && !shown {
                    self.map_drive(false);
                }
                self.next_space();
            }
        }
    }

    /// New findings. The selection stays on the same one.
    fn set_scan(&mut self, s: Scan) {
        let key = |f: &Finding| (f.check.clone(), f.severity, f.title.clone());
        let old = self.area_findings().get(self.finding).map(|f| key(f));
        self.scan = Some(s);
        self.current = Some(self.now);
        if let Some(old) = old {
            let v = self.area_findings();
            let same = |f: &&Finding| key(f) == old;
            let at = v.iter().position(same).or_else(|| v.iter().position(|f| f.check == old.0));
            self.finding = at.unwrap_or(self.finding.min(v.len().saturating_sub(1)));
        }
    }

    pub fn stage(&mut self, s: String, f: f32) {
        let Some(j) = &mut self.job else { return };
        // The part before the dot names the stage, the rest its detail.
        let new = s.split(" · ").next() != j.stage.split(" · ").next();
        (j.stage, j.part) = (s.clone(), f);
        self.part.set(f, self.now);
        if new {
            self.note(sentence(s.split(" · ").next().unwrap_or_default()));
        }
    }

    /// Infinite until it is known, so that every share is zero.
    pub fn ram_total(&self) -> f32 {
        match self.facts.as_ref().map_or(0, |f| f.ram.total) {
            0 => f32::INFINITY,
            n => n as f32,
        }
    }

    pub fn sample(&mut self, s: Sample) {
        let total = self.ram_total();
        let v = [s.sys.cpu, s.sys.gpu, s.sys.mem_used as f32 * 100.0 / total, s.sys.disk];
        for (st, v) in self.values.iter_mut().zip(v) {
            st.set(v.min(100.0).round(), self.now);
        }
        self.values[4].set(s.sys.net_bps, self.now);
        self.cores.resize(s.cores.len(), Smooth::default());
        for (st, v) in self.cores.iter_mut().zip(&s.cores) {
            st.set(*v, self.now);
        }
        (self.down_bps, self.up_bps, self.free, self.uptime_s) = (s.down_bps, s.up_bps, s.free, s.uptime_s);
        // Triage reads nothing while another tab is open. Old readings would look like recent ones.
        if self.now.saturating_sub(self.live_at) > self.cfg.dash.refresh_ms as u64 * 2 + 2_000 {
            self.live.clear();
            self.monitor.log.clear();
            self.past.clear();
            if self.xray.paused.is_none() {
                self.xray.clear();
            }
        }
        // A stress test is no normal day.
        if let Some(d) = energy::draw(std::iter::once(&s.sys), self.laptop())
            .filter(|d| self.stress.is_none() && self.facts.is_some() && (d.battery || s.board.is_some()))
        {
            self.meter.add(locale::day_number(self.clock), d.watts, self.now.saturating_sub(self.live_at) as f64 / 1000.0);
            self.save_meter(false);
        }
        self.live_at = self.now;
        self.live.push_back(s.sys.clone());
        self.monitor.sample(&s, self.now);
        self.tour_sample(&s.sys);
        if self.live.len() > 240 {
            self.live.pop_front();
        }
        let key = self.dash_key();
        self.procs = s.procs.len();
        self.apps = group(&s.procs);
        if let Some(p) = s.procs.iter().find(|p| p.pid == s.focus) {
            self.front.insert(p.app.clone(), self.clock);
        }
        self.past.retain(|n, _| self.apps.iter().any(|a| a.name == *n));
        for a in &self.apps {
            let v = self.past.entry(a.name.clone()).or_default();
            v.push_back((self.now, [a.cpu, a.disk_bps, a.gpu]));
            while v.front().is_some_and(|x| x.0 + 60_000 < self.now) {
                v.pop_front();
            }
        }
        let on = self.xray.order.get(self.sel[XRAY]).cloned();
        if self.xray.paused.is_none() {
            self.xray.sample(&s, &self.apps, total, self.now);
        }
        // The selection stays on the app. Without a choice of the user's it stays at the top.
        let at = self.xray.order.iter().position(|n| Some(n) == on.as_ref()).filter(|_| self.touched);
        self.sel[XRAY] = at.unwrap_or(0);
        self.sort_apps();
        self.select_dash(key);
    }

    fn laptop(&self) -> bool {
        self.facts.as_ref().is_some_and(|f| f.pc.laptop)
    }

    fn heat_map(&mut self) {
        self.xray.hot ^= true;
        self.dirty = true;
        let none =
            [xray::Part::Cpu, xray::Part::Gpu, xray::Part::Drive, xray::Part::Battery].iter().all(|p| xray::warm(self, *p).is_none());
        if self.xray.hot && none {
            self.say("This PC shows no temperatures to Windows, so every part stays grey");
        }
    }

    /// What the PC drew in the last minute.
    pub fn power_draw(&self) -> Option<energy::Draw> {
        energy::draw(self.live.iter().skip(self.live.len().saturating_sub(60)), self.laptop())
    }

    pub fn save_meter(&mut self, now: bool) {
        if let Err(e) = self.meter.save(&self.paths, now) {
            self.say(e);
        }
    }

    fn scan_event(&mut self, e: scan::Event) {
        match e {
            scan::Event::Stage(s, f) => self.stage(s, f),
            scan::Event::Running(id) => {
                self.view.states.insert(id, CheckState::Running);
                self.view.running = Some(id);
            }
            scan::Event::Checked(id, f) => {
                let worst = f.iter().map(|f| f.severity).max().unwrap_or(Severity::Skipped);
                self.view.states.insert(id, CheckState::Done(worst));
                for f in f.iter().filter(|f| f.to_fix()) {
                    self.note(format!("Found: {}", f.title));
                }
            }
            scan::Event::Say(t) => self.view.tell(t, self.now),
            scan::Event::Found(f) => self.found_new.push(f),
            scan::Event::Sample(s) => {
                let v = &mut self.view;
                v.running = None;
                let top = group(&s.procs).into_iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu));
                v.busiest = top.map(|a| (a.name, a.cpu));
                let peak = v.samples.iter().map(|x| x.cpu).fold(0.0, f32::max);
                if s.sys.cpu > 60.0 && s.sys.cpu > peak {
                    v.spike = v.busiest.as_ref().map(|a| (v.samples.len(), a.0.clone(), win::now()));
                }
                v.samples.push(s.sys);
            }
        }
    }

    fn scan_done(&mut self, s: Option<Scan>) {
        self.over();
        self.job = None;
        self.quit |= self.quitting;
        self.see_admin();
        let Some(s) = s else { return self.say("Scan cancelled. Nothing was changed") };
        if let Err(e) = scan::record(&s, &self.paths) {
            self.say(e);
        } else {
            self.event = None;
            self.note("The scan is done");
        }
        self.reading += 1;
        self.set_facts(s.snapshot.clone());
        self.report_at = self.now;
        self.touched = false;
        // Start on the first area that needs attention.
        self.sel[DOCTOR] = Area::ALL.iter().position(|a| s.findings.iter().any(|f| f.area == *a && f.to_fix())).unwrap_or(0);
        self.set_scan(s);
        self.history = History::load(&self.paths);
        if self.tab != DOCTOR {
            self.say(self.summary());
        }
        if !self.found_new.is_empty() {
            let f = std::mem::take(&mut self.found_new);
            self.set_found(f);
        }
        self.note_space();
    }

    pub fn set_found(&mut self, f: Vec<Found>) {
        self.found = Some(f.into_iter().filter(|f| !f.items.is_empty()).collect());
        self.measured = self.clock;
        self.ticked.clear();
        for f in self.found.iter().flatten() {
            let on = |p: &PathBuf| self.choices.get(&(f.rule, p.clone())).copied().unwrap_or(f.info().safe);
            self.ticked.extend(f.items.iter().filter(|i| on(&i.path)).map(|i| (f.rule, i.path.clone())));
        }
    }

    /// A test ends. Someone who was stopping it may press once more, and that key is not for what shows next.
    pub fn over(&mut self) {
        if self.stress.is_some() || self.job.as_ref().is_some_and(|j| matches!(j.kind, JobKind::Mark | JobKind::Tune) || j.ctl.cancelled())
        {
            self.ended = Some(self.now);
        }
    }

    /// The areas of the newest picture.
    pub fn set_hits(&mut self, new: Vec<(Rect, Hit)>) {
        if let Some(p) = self.clicked
            && hit(&self.hits, p) != hit(&new, p)
        {
            self.swapped = Some(self.now);
        }
        self.hits = new;
    }

    fn step(&mut self, p: Progress) {
        let Some(j) = &mut self.job else { return };
        let line = match &p {
            Progress::Done(o) if o.bytes > 0 => Some(format!("{}: {}", o.label, size(o.bytes))),
            Progress::Done(o) => Some(format!("{}: {}", o.label, o.message)),
            _ => None,
        };
        match p {
            Progress::Now(s) => j.stage = s,
            Progress::Bytes(b) => j.bytes.1 = b,
            Progress::Done(o) => {
                // Of a folder it counts what was gone through, not what that freed.
                let did = if j.kind == JobKind::Shrink { j.bytes.1 } else { o.bytes };
                j.bytes = (j.bytes.0 + did, 0, j.bytes.2);
                j.done.push(o);
            }
        }
        j.part =
            if j.bytes.2 > 0 { (j.bytes.0 + j.bytes.1) as f32 / j.bytes.2 as f32 } else { j.done.len() as f32 / j.steps.max(1) as f32 };
        self.part.set(j.part, self.now);
        if let Some(l) = line {
            self.note(l);
        }
    }

    fn done(&mut self, d: Finished) {
        self.over();
        let Some(j) = self.job.take() else { return };
        self.see_admin();
        let before = self.log.records.iter().map(|r| r.id).max().unwrap_or(0);
        if self.quitting && j.kind == JobKind::Apply {
            self.log = Log::open(self.paths.changes(), self.log.session.clone());
            let screens = ops::new_refresh(&self.log, before);
            if !screens.is_empty() {
                return self.start_undo(screens);
            }
        }
        if self.quitting || (j.kind == JobKind::Remove && d.error.is_none()) {
            self.quit = true;
            return;
        }
        // The list of changes may be open: its selection stays on the same line.
        let line = match self.modal {
            Some(Modal::Changes(i)) => super::modal::change_ids(self).get(i).copied(),
            _ => None,
        };
        self.log = Log::open(self.paths.changes(), self.log.session.clone());
        if let Some(at) = line.and_then(|id| super::modal::change_ids(self).iter().position(|x| *x == id)) {
            self.modal = Some(Modal::Changes(at));
        }
        // The screens show it at once. Reading the PC again only confirms it.
        let written = self.log.written(before);
        if let Some(mut f) = self.facts.clone().filter(|_| !written.is_empty()) {
            let fresh = self.fresh;
            for (s, v) in &written {
                f.set(s, v);
                self.scan.iter_mut().for_each(|x| x.snapshot.set(s, v));
            }
            // Keeps the selection on the same line.
            self.set_facts(f);
            self.fresh = fresh;
        }
        self.history = History::load(&self.paths);
        if let Some(e) = d.error {
            // A result that could not be saved is still shown until Triage closes.
            self.history.marks.extend(d.mark.and_then(Result::ok));
            return self.say(sentence(&e));
        }
        if let Some(s) = d.sleep {
            self.admin = elevate::active();
            self.set_sleep(s);
            // Only this part of the scan is new, so it does not count as read now.
            self.scan = d.scan.or(self.scan.take());
            let all = self.nap.data.as_ref().and_then(|d| d.locked.as_ref()).is_none_or(|l| l.gaps.is_empty());
            return self.say(if all {
                "The energy log and the sleep study are read"
            } else {
                "Not everything could be read. Enter shows what is missing"
            });
        }
        if let Some(r) = d.mark {
            return self.mark_done(r);
        }
        if let Some(r) = d.tune {
            return self.tune_done(r);
        }
        if let Some(s) = d.scan {
            // Whatever is still being read is older than this.
            self.reading += 1;
            self.set_facts(s.snapshot.clone());
            self.set_scan(s);
            self.report_at = self.now;
            return self.say(if j.kind == JobKind::Online { "Network checks done" } else { "Administrator checks done" });
        }
        if let Some(s) = d.limits {
            self.say(s.answer().0.title());
            self.limits = Some(s);
            return;
        }
        if let Some(r) = d.probe {
            return self.probe_done(r, j.ctl.cancelled());
        }
        if j.kind == JobKind::Bench {
            match &d.bench {
                Some(b) => {
                    self.say(self.bench_message(b));
                    // The dust detector compares it with older runs.
                    self.refresh();
                }
                None => self.say("Benchmark cancelled"),
            }
            return;
        }
        let bad = d.outcomes.iter().filter(|o| !o.ok).count();
        let bytes: u64 = d.outcomes.iter().map(|o| o.bytes).sum();
        let good = d.outcomes.len() - bad;
        let new: Vec<_> = self.log.changes().into_iter().filter(|(r, s)| r.id > before && *s == State::Active).map(|c| c.0).collect();
        let back: u64 = new.iter().map(|r| if let changes::Kind::Files { bytes, .. } = r.kind { bytes } else { 0 }).sum();
        let screens = ops::new_refresh(&self.log, before);
        if j.kind == JobKind::Shrink {
            self.pressed(before);
        }
        let cleaned = if j.ctl.cancelled() { "Stopped after cleaning" } else { "Cleaned" };
        let mut what = match j.kind {
            JobKind::Undo => format!("Undid {}", count(good as u64, "change")),
            JobKind::Clean if back == 0 => format!("{cleaned} {} for good", size(bytes)),
            JobKind::Clean if back < bytes => format!("{cleaned} {} · undo with u brings {} of it back", size(bytes), size(back)),
            JobKind::Clean => format!("{cleaned} {} · undo with u", size(bytes)),
            JobKind::Free => format!("Freed {} for good", size(bytes)),
            JobKind::Shrink => format!("Compressed {} · {} freed · undo with u", count(good as u64, "folder"), size(bytes)),
            _ if good == 1 => format!(
                "{} · undo with u",
                sentence(&d.outcomes.iter().find(|o| o.ok).map_or(String::new(), |o| format!("{}: {}", o.label, o.message)))
            ),
            _ => format!("{} applied · undo with u", count(good as u64, "change")),
        };
        if self.probe_shown() && j.kind == JobKind::Apply {
            what += ". Restart the program, then press r to measure again";
        }
        // It was measured before and after.
        if let Some(b) = &d.bench {
            what += self.bench_message(b).trim_start_matches("Benchmark done");
        }
        if good > 0 {
            self.say(what);
            self.flash = Some((std::mem::take(&mut self.touching), self.now));
        } else if d.outcomes.is_empty() {
            self.say("Cancelled. Nothing was changed");
        }
        self.cleaned = match j.kind {
            JobKind::Clean if good > 0 => Some(Cleaned { done: d.outcomes.clone(), bytes, back, at: self.now }),
            _ => None,
        };
        let failed: Vec<String> = d.outcomes.iter().filter(|o| !o.ok).map(|o| format!("✗ {}: {}", o.label, o.message)).collect();
        if bad > 0 {
            let lines = failed.clone();
            let title = if good > 0 { "SOME STEPS DID NOT WORK" } else { "THAT DID NOT WORK" };
            self.open(Modal::Info(title.into(), lines));
        }
        if j.kind == JobKind::Apply && !screens.is_empty() {
            self.keep = Some((screens, self.now + KEEP_MS));
            // This window takes the place of the one above.
            let ask = format!("Without an answer it goes back after {} seconds, in case you cannot see this.", KEEP_MS / 1000);
            let more = (bad > 0).then(|| "These steps did not work:".to_string());
            self.open(Modal::Confirm(Confirm {
                title: "KEEP THIS REFRESH RATE?".into(),
                lines: std::iter::once(ask).chain(more).chain(failed).collect(),
                yes: "keep it",
                then: Then::Keep,
                other: None,
            }));
        }
        // Also stops a measurement that began before this.
        self.forget_found();
        self.refresh();
        if self.nap.data.is_some() {
            self.read_sleep(true);
        }
    }

    pub fn bench_message(&self, b: &Bench) -> String {
        let Some(old) = self.history.benches.iter().rev().find(|x| x.time < b.time) else {
            return "Benchmark done · this is the first result, so there is nothing to compare yet".into();
        };
        let c = crate::core::history::versus(&self.log, old, b);
        let mut s = format!("Benchmark done · overall {} vs {}", percent(c.overall), locale::day(old.time));
        if let Some(l) = c.largest() {
            s += &format!(" · {} {}", l.0.title().to_lowercase(), percent(l.3));
        }
        s
    }

    // ---------------------------------------------------------------- the message line

    /// Decides what the message line says. Runs before every frame.
    pub fn tick(&mut self) {
        if self.closing.as_ref().is_some_and(|c| self.now - c.1 >= OPEN || self.still()) {
            self.closing = None;
        }
        if self.flash.as_ref().is_some_and(|f| self.now - f.1 > 1000) {
            self.flash = None;
        }
        let asked = matches!(&self.modal, Some(Modal::Confirm(c)) if matches!(c.then, Then::Keep));
        if self.job.is_none()
            && let Some((ids, _)) = self.keep.take_if(|k| self.now >= k.1 || !asked)
        {
            if asked {
                self.close();
            }
            self.start_undo(ids);
        }
        self.prepare();
        let quiet = self.quiet();
        self.tick_press(quiet);
        if self.offer_due() && self.modal.is_none() {
            self.offer();
        }
        if let Some(s) = &self.stress {
            s.beat();
        }
        let new = self.lab_message().unwrap_or_else(|| self.keys.own(&self.wanted_message()));
        // What the user does shows at once. Anything else stays long enough to be read.
        let own = self.event.as_ref().is_some_and(|e| self.now - e.1 < EVENT_MS) || self.now.saturating_sub(self.poke) < 300;
        let ready = own || self.message.at == 0 || self.now.saturating_sub(self.message.at) >= HOLD_MS;
        self.pending = new != self.message.text && !ready;
        if new != self.message.text && ready {
            self.message = Message { text: new, at: self.now };
        }
        let xray = self.tab == XRAY && self.xray.paused.is_none();
        self.detail.store(xray || self.monitor.open || self.dash_detail(), Relaxed);
        let seen = self.tab == DASH || xray || self.monitor.open;
        self.sampling.store(seen && self.splash.is_none(), Relaxed);
    }

    /// When the message line next has something else to say by itself.
    pub fn next_change(&self) -> Option<u64> {
        let event = self.event.as_ref().map(|e| e.1 + EVENT_MS);
        let hover = self.hover.map(|_| self.hover_at + REST_MS);
        let held = self.pending.then_some(self.message.at + HOLD_MS);
        let keep = self.keep.as_ref().map(|k| k.1);
        [event, hover, held, keep].into_iter().flatten().filter(|t| *t > self.now).min()
    }

    /// The last check is old, nothing is going on, and the user was not asked today.
    fn offer_due(&self) -> bool {
        let days = self.cfg.start.check_days as i64;
        let last = self.scan.as_ref().map_or(0, |s| s.snapshot.taken);
        self.tx.is_some() && days > 0 && self.clock >= (last + days * DAY).max(self.offered + DAY) && self.quiet()
    }

    /// Nothing is going on, so a question disturbs nobody.
    fn quiet(&self) -> bool {
        self.now.saturating_sub(self.poke) > 2_500
            && self.job.is_none()
            && self.stress.is_none()
            && self.modal.is_none()
            && !self.monitor.open
            && self.tab != TUNER
            && self.edit.is_none()
            && self.splash.is_none()
            && !self.typing_filter
            && !self.asking
    }

    /// Asks whether to run a check now. Nothing runs without a yes.
    pub fn offer(&mut self) {
        self.offered = self.clock;
        let _ = std::fs::create_dir_all(&self.paths.data).and_then(|_| std::fs::write(self.paths.offered(), self.clock.to_string()));
        let last = match &self.scan {
            Some(s) => format!("The last check was {}.", crate::core::fmt::ago(s.snapshot.taken, self.clock)),
            None => "This PC was never checked.".into(),
        };
        self.open(Modal::Confirm(Confirm {
            title: "RUN A QUICK CHECK NOW?".into(),
            lines: vec![
                format!("{last} A quick check takes a few seconds, runs in the background and changes nothing."),
                "Triage asks once a day at most. Settings has a switch for how often.".into(),
            ],
            yes: "check now",
            then: Then::Check,
            other: None,
        }));
    }

    /// Stops what is running and quits when it has ended. A second request quits at once.
    fn stop_and_quit(&mut self) {
        // Nobody confirmed that the new refresh rate works, so the old one comes back first.
        if self.job.is_none()
            && !self.quitting
            && let Some((ids, _)) = self.keep.take()
        {
            self.start_undo(ids);
            self.quitting = true;
            return;
        }
        match &self.job {
            Some(j) if !self.quitting && j.kind != JobKind::Scan => {
                j.ctl.cancel.store(true, Relaxed);
                j.ctl.pause.store(false, Relaxed);
                self.quitting = true;
                self.say("Stopping… Press ctrl+c again to quit at once");
            }
            _ => self.quit = true,
        }
    }

    pub fn toggle_panel(&mut self) {
        self.panel = (!self.panel.0, self.now);
    }

    fn wanted_message(&self) -> String {
        if let Some((e, at)) = &self.event
            && self.now - at < EVENT_MS
        {
            return e.clone();
        }
        if let Some(j) = &self.job {
            if self.preparing() {
                return sentence(&j.stage);
            }
            // While cleaning, the stage is the name of a rule.
            let moves = |r: &&dyn cleaner::CleanRule| r.info().name == j.stage && r.info().method == Method::Move;
            if j.kind == JobKind::Clean && cleaner::rules().iter().any(moves) {
                return format!("Moving {} to the undo area", j.stage);
            }
            return sentence(j.stage.split(" · ").next().unwrap_or_default());
        }
        if let Some(t) = self.hover.filter(|_| self.now >= self.hover_at + REST_MS).and_then(|h| self.hover_tip(h)) {
            return t;
        }
        if let Some(m) = self.edit_message() {
            return m;
        }
        if self.tab == XRAY {
            return xray::message(self);
        }
        let worst = self.scan.iter().flat_map(|s| &s.findings).find(|f| f.severity == Severity::Problem);
        if let Some(p) = worst.filter(|_| !self.touched && self.tab <= DOCTOR && self.area.is_none()) {
            return format!("{} · {}", p.title, p.impact);
        }
        if let Some(t) = self.tip().filter(|_| self.touched || self.tab != DASH) {
            return t;
        }
        self.summary()
    }

    pub fn summary(&self) -> String {
        let Some(s) = &self.scan else { return "Press s to find out what slows this PC down. It changes nothing".into() };
        let n = s.count(Severity::Warn) + s.count(Severity::Problem);
        let at = self.when(s.snapshot.taken);
        match n {
            0 => format!("Last scan {at} · nothing to fix"),
            1 => format!("Last scan {at} · 1 thing worth fixing · press 3 to see it"),
            _ => format!("Last scan {at} · {n} things worth fixing · press 3 to see them"),
        }
    }

    /// The time for today, otherwise the day.
    pub fn when(&self, t: i64) -> String {
        if locale::day(t) == locale::day(self.clock) { self.time(t) } else { locale::day(t) }
    }

    fn hover_tip(&self, h: Hit) -> Option<String> {
        match h {
            Hit::Row(i) if self.modal.is_none() && !self.probe_shown() && !self.nap_shown() => self.row_tip(i),
            Hit::Do(a) => super::keys::KEYS.iter().find(|k| k.0 == a).map(|k| sentence(k.4)),
            _ => None,
        }
    }

    fn tip(&self) -> Option<String> {
        if self.probe_shown() || self.nap_shown() {
            return None;
        }
        self.row_tip(if self.tab == DOCTOR && self.area.is_some() { self.finding } else { self.sel[self.tab] })
    }

    /// The explanation of a row, tile or card.
    fn row_tip(&self, i: usize) -> Option<String> {
        match self.tab {
            DASH => match self.dash_rows().get(i)? {
                DashRow::App(a) | DashRow::More(a, _) => {
                    let a = &self.apps[*a];
                    let own = if a.path.is_empty() { "part of Windows".into() } else { a.path.clone() };
                    Some(format!("{} · {} · {own}", a.name, count(a.procs.len() as u64, "process")))
                }
                DashRow::Child(a, c) => {
                    let p = self.apps[*a].procs.get(*c)?;
                    Some(format!("{} · process {}", p.title.clone().unwrap_or(p.exe.clone()), p.pid))
                }
            },
            DOCTOR if self.area.is_some() => {
                let f = self.area_findings();
                f.get(i).map(|f| f.what.clone())
            }
            DOCTOR => {
                let a = Area::ALL.get(i)?;
                let s = self.scan.as_ref()?;
                let f = s.findings.iter().filter(|f| f.area == *a).max_by_key(|f| f.severity)?;
                Some(if f.to_fix() {
                    format!("{}: {}", area_name(*a), f.title)
                } else {
                    format!("{}: press enter to see what was checked", area_name(*a))
                })
            }
            CLEAN => match self.clean_rows().get(i)? {
                CleanRow::Category(c) => {
                    let n = self.found.iter().flatten().filter(|f| f.info().category == *c).count();
                    Some(format!(
                        "{}: {}",
                        sentence(&c.title().to_lowercase()),
                        count(n as u64, "kind of file").replace("kind of files", "kinds of files")
                    ))
                }
                CleanRow::Rule(r) => {
                    let i = self.found.as_ref()?.get(*r)?.info();
                    Some(format!("{} {}", i.explain, i.effect))
                }
                CleanRow::Item(r, i) => Some(self.found.as_ref()?.get(*r)?.items.get(*i)?.path.display().to_string()),
            },
            STARTUP => {
                let x = self.startup_items().get(i).copied()?;
                Some(match (x.on, x.cost) {
                    (true, Some(c)) => format!(
                        "{} used {} s of processor time at the last start · press space to turn it off (undo with u)",
                        x.name,
                        crate::core::fmt::dec(c as f64, 1)
                    ),
                    (true, None) => format!("{} starts with Windows · press space to turn it off (undo with u)", x.name),
                    _ => format!("{} does not start with Windows · press space to turn it on", x.name),
                })
            }
            DISK if self.space.on => self.space_tip(i),
            DISK => {
                let r = self.disk_rows().into_iter().nth(i)?;
                Some(match (&self.place, r.kind) {
                    (Place::Kinds, Some(k)) => format!("{}: {}", k.title(), k.about()),
                    (_, None) => "Space no folder accounts for: places only administrators can read, and the drive's own tables".into(),
                    _ => format!("{} · {}", r.name, size(r.bytes)),
                })
            }
            HARDWARE => Some("This is a read-only spec sheet · press c to copy it as text for support requests".into()),
            BENCH if self.mark.open => Some(self.mark_tip()),
            BENCH => match self.history.benches.last() {
                Some(b) => Some(self.bench_message(b)),
                None => Some("Press b to measure this PC. It takes about a minute".into()),
            },
            WIDGETS | TUNER | FOLDERS => None,
            HISTORY => Some("How this PC did over time. Everything here stays on this PC".into()),
            _ => super::screens::settings::options().get(i).map(|o| o.help.to_string()),
        }
    }

    // ---------------------------------------------------------------- lists

    pub fn sort_apps(&mut self) {
        let k = self.sort;
        self.apps.sort_by(|a, b| {
            let v = |r: &AppRow| match k {
                0 => r.procs.len() as f64,
                1 => r.cpu as f64,
                2 => r.mem as f64,
                3 => r.gpu as f64,
                _ => r.disk_bps as f64,
            };
            v(b).total_cmp(&v(a)).then_with(|| a.name.cmp(&b.name))
        });
    }

    fn matches(&self, s: &str) -> bool {
        self.filter.is_empty() || s.to_lowercase().contains(&self.filter.to_lowercase())
    }

    pub fn dash_rows(&self) -> Vec<DashRow> {
        let mut v = Vec::new();
        for (i, a) in self.apps.iter().enumerate().filter(|(_, a)| self.matches(&a.name)) {
            v.push(DashRow::App(i));
            if self.open_apps.contains(&a.name) {
                let all = a.procs.len() <= 4 || self.all_children.contains(&a.name);
                let n = if all { a.procs.len() } else { 3 };
                v.extend((0..n).map(|c| DashRow::Child(i, c)));
                if !all {
                    v.push(DashRow::More(i, a.procs.len() - n));
                }
            }
        }
        v
    }

    /// Identifies the selected row across samples: app name and process id.
    fn dash_key(&self) -> Option<(String, u32)> {
        match *self.dash_rows().get(self.sel[DASH])? {
            DashRow::App(a) => Some((self.apps[a].name.clone(), 0)),
            DashRow::Child(a, c) => Some((self.apps[a].name.clone(), self.apps[a].procs[c].pid)),
            DashRow::More(a, _) => Some((self.apps[a].name.clone(), u32::MAX)),
        }
    }

    /// Keeps the selection on the same app when the order changes. Without a choice of the
    /// user's it stays at the top.
    fn select_dash(&mut self, key: Option<(String, u32)>) {
        let rows = self.dash_rows();
        let same = |r: &DashRow| {
            let Some((name, pid)) = &key else { return false };
            match *r {
                DashRow::App(a) => self.apps[a].name == *name && *pid == 0,
                DashRow::Child(a, c) => self.apps[a].name == *name && self.apps[a].procs[c].pid == *pid,
                DashRow::More(a, _) => self.apps[a].name == *name && *pid == u32::MAX,
            }
        };
        let at = if self.touched { rows.iter().position(same) } else { Some(0) };
        self.sel[DASH] = at.unwrap_or(self.sel[DASH]).min(rows.len().saturating_sub(1));
    }

    pub fn area_findings(&self) -> Vec<&Finding> {
        let (Some(a), Some(s)) = (self.area, &self.scan) else { return vec![] };
        let mut v: Vec<_> = s.findings.iter().filter(|f| f.area == Area::ALL[a] && self.matches(&f.title)).collect();
        v.sort_by_key(|f| std::cmp::Reverse(f.severity));
        v
    }

    pub fn clean_rows(&self) -> Vec<CleanRow> {
        let mut v = Vec::new();
        let found = self.found.as_deref().unwrap_or_default();
        for c in Category::ALL {
            let rules: Vec<_> =
                (0..found.len()).filter(|i| found[*i].info().category == c && self.matches(found[*i].info().name)).collect();
            if rules.is_empty() {
                continue;
            }
            v.push(CleanRow::Category(c));
            if self.closed.contains(&c) {
                continue;
            }
            for r in rules {
                v.push(CleanRow::Rule(r));
                if self.opened.contains(found[r].rule) {
                    v.extend((0..found[r].items.len()).map(|i| CleanRow::Item(r, i)));
                }
            }
        }
        v
    }

    pub fn tick_of(&self, r: CleanRow) -> Tick {
        let found = self.found.as_deref().unwrap_or_default();
        let (mut on, mut all, mut extra) = (0, 0, 0);
        let items = self.row_items(r);
        // A category stands for its safe rules. The others are ticked one by one.
        let whole = matches!(r, CleanRow::Category(_)) && items.iter().any(|i| found[i.0].info().safe);
        for i in items {
            let ticked = self.ticked.contains(&(found[i.0].rule, found[i.0].items[i.1].path.clone())) as usize;
            if whole && !found[i.0].info().safe {
                extra += ticked;
            } else {
                all += 1;
                on += ticked;
            }
        }
        match on {
            0 if extra == 0 => Tick::None,
            n if n == all => Tick::All,
            _ => Tick::Some,
        }
    }

    /// (rule, item) pairs under a row.
    fn row_items(&self, r: CleanRow) -> Vec<(usize, usize)> {
        let found = self.found.as_deref().unwrap_or_default();
        let rules: Vec<usize> = match r {
            CleanRow::Item(r, i) => return vec![(r, i)],
            CleanRow::Rule(r) => vec![r],
            // Rules a filter hides are left alone.
            CleanRow::Category(c) => {
                (0..found.len()).filter(|i| found[*i].info().category == c && self.matches(found[*i].info().name)).collect()
            }
        };
        rules.into_iter().flat_map(|r| (0..found[r].items.len()).map(move |i| (r, i))).collect()
    }

    fn toggle_tick(&mut self, r: CleanRow) {
        let items = self.row_items(r);
        let safe = |i: &(usize, usize)| self.found.as_ref().is_some_and(|f| f[i.0].info().safe);
        let category = matches!(r, CleanRow::Category(_));
        let on = if category && !items.iter().any(safe) { false } else { self.tick_of(r) != Tick::All };
        if category && !on && self.tick_of(r) == Tick::None {
            return self.say("These need a look first, so tick them one by one");
        }
        for (r2, i) in items {
            let Some(f) = self.found.as_ref().map(|f| &f[r2]) else { return };
            // Ticking a whole category never ticks its "check first" rules.
            if on && category && !f.info().safe {
                continue;
            }
            let key = (f.rule, f.items[i].path.clone());
            self.choices.insert(key.clone(), on);
            if on {
                self.ticked.insert(key);
            } else {
                self.ticked.remove(&key);
            }
        }
    }

    fn tick_nothing(&mut self) {
        let all = self.found.iter().flatten().flat_map(|f| f.items.iter().map(|i| ((f.rule, i.path.clone()), false)));
        self.choices.extend(all);
        self.ticked.clear();
    }

    fn tick_safe(&mut self) {
        let safe = self.found.iter().flatten().filter(|f| f.info().safe && self.matches(f.info().name));
        let keys: Vec<_> = safe.flat_map(|f| f.items.iter().map(|i| (f.rule, i.path.clone()))).collect();
        self.choices.extend(keys.iter().cloned().map(|k| (k, true)));
        self.ticked.extend(keys);
    }

    pub fn ticked_bytes(&self) -> u64 {
        let on = |f: &&Found, p: &PathBuf| self.ticked.contains(&(f.rule, p.clone()));
        self.found.iter().flatten().map(|f| f.items.iter().filter(|i| on(&f, &i.path)).map(|i| i.bytes).sum::<u64>()).sum()
    }

    pub fn startup_items(&self) -> Vec<&crate::core::snapshot::StartupItem> {
        let mut v: Vec<_> = self.facts.iter().flat_map(|f| &f.startup).filter(|x| self.matches(&x.name)).collect();
        v.sort_by(|a, b| {
            b.on.cmp(&a.on)
                .then(b.cost.unwrap_or(-1.0).total_cmp(&a.cost.unwrap_or(-1.0)))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        v
    }

    fn rows(&self) -> usize {
        match self.tab {
            XRAY => self.xray.order.len(),
            DASH => self.dash_rows().len(),
            DOCTOR if self.probe.open => self.probe.report.as_ref().map_or(0, |r| r.findings.len()),
            DOCTOR if self.nap_shown() => self.nap.list().len(),
            DOCTOR if self.area.is_some() => self.area_findings().len(),
            DOCTOR if self.scan.is_some() => Area::ALL.len(),
            CLEAN => self.clean_rows().len(),
            STARTUP => self.startup_items().len(),
            DISK if self.space.on => self.space_diff().map_or(0, |d| d.list.len()),
            DISK => self.disk_rows().len(),
            SETTINGS => super::screens::settings::options().len(),
            WIDGETS => super::gadgets::ROWS,
            _ => 0,
        }
    }

    // ---------------------------------------------------------------- input

    fn scanning(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Scan)
    }

    /// Looking at the findings of one area. The area stays chosen while other tabs are open.
    fn inside(&self) -> bool {
        self.tab == DOCTOR && (self.area.is_some() || self.probe.open || self.nap.open)
    }

    /// The key that opens a tab.
    pub fn tab_key(&self, tab: usize) -> String {
        match tab {
            WIDGETS => self.keys.label(Action::Widget).into(),
            TUNER => self.keys.label(Action::Tune).into(),
            FOLDERS => self.keys.label(Action::Press).into(),
            _ => ((tab + 1) % 10).to_string(),
        }
    }

    /// Esc on a tab with a letter leads back to the tab before it.
    pub fn leave(&mut self) {
        self.go(if self.tab_from < WIDGETS { self.tab_from } else { DASH });
    }

    pub fn go(&mut self, tab: usize) {
        self.monitor.open = false;
        if tab != self.tab {
            (self.tab_from, self.tab) = (self.tab, tab);
            self.tab_at = self.now;
            self.touched = false;
            self.hover = None;
            self.tour = None;
            (self.edit, self.grab) = (None, None);
            self.clean_after = false;
            self.filter.clear();
            self.typing_filter = false;
        }
        if tab == XRAY && self.xray.gpu == 0 {
            self.xray.gpu = xray::first_gpu(self);
        }
        if matches!(tab, XRAY | CLEAN | DISK | STARTUP | HARDWARE) {
            self.need_facts();
        }
        if tab == CLEAN && self.found.is_none() {
            self.measure();
        }
        if tab == DISK {
            self.map_drive(false);
            if self.space.on {
                self.load_space();
            }
        }
        if tab == TUNER {
            self.show_tune();
        }
        if tab == FOLDERS {
            self.show_press();
        }
        if tab == HISTORY {
            self.spawn(|tx| {
                let _ = tx.send(Msg::Awake(energy::awake()));
            });
        }
    }

    pub fn open(&mut self, m: Modal) {
        self.modal = Some(m);
        self.modal_at = self.now;
        self.closing = None;
        self.hover = None;
    }

    pub fn close(&mut self) {
        self.closing = self.modal.take().map(|m| (m, self.now));
        self.back_to_ram();
    }

    pub fn key(&mut self, k: KeyEvent) {
        if k.modifiers == KeyModifiers::CONTROL && k.code == KeyCode::Char('c') {
            return self.stop_and_quit();
        }
        if self.stop_stress() || self.stop_mark() {
            return;
        }
        if self.ended.is_some_and(|at| self.now < at + LATE) {
            // Whoever still taps a key that leaves has not seen yet that the test is over.
            if k.code == KeyCode::Esc || self.keys.find(&k) == Some(Action::Quit) {
                self.ended = Some(self.now);
            }
            return;
        }
        // One press of esc goes back one step, however long the key is down.
        if self.held && k.code == KeyCode::Esc {
            return;
        }
        // Nothing can be seen, so nothing may happen.
        if self.small {
            if self.keys.find(&k) == Some(Action::Quit) && !self.held {
                self.stop_and_quit();
            }
            return;
        }
        if self.splash.take().is_some() {
            return;
        }
        self.closing = None;
        // Doing something else means the user no longer waits for the "quick clean" preview.
        (self.clean_after, self.fix_after) = (false, false);
        if self.modal.is_some() {
            return super::modal::key(self, k);
        }
        if self.typing_filter {
            match k.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.typing_filter = false;
                }
                KeyCode::Enter | KeyCode::Up | KeyCode::Down => self.typing_filter = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            self.set_sel(0);
            return;
        }
        if self.monitor_key(&k) {
            return;
        }
        if self.edit.is_some() {
            return self.edit_key(&k);
        }
        if self.tune_key(&k) || self.press_key(&k) || super::gadgets::key(self, &k) {
            return;
        }
        if self.tour_key(k.code) || self.probe_key(&k) || self.nap_key(&k) || self.mark_key(&k) {
            return;
        }
        let action = self.keys.find(&k);
        // The user's own keys go first; "a" has no work of its own here.
        if self.tab == XRAY && action.is_none_or(|a| a == Action::AllSafe) && xray3d::key(self, k.code) {
            return;
        }
        let dash = matches!(self.tab, DASH | XRAY);
        match (k.code, action) {
            // On the Dashboard and X-RAY k ends an app; on the other tabs it moves up.
            (KeyCode::Char('k'), Some(Action::EndApp)) if !dash => self.move_by(-1),
            (KeyCode::Char('h'), None) if self.tab == BENCH => self.go(HISTORY),
            (KeyCode::Char('h'), None) if self.tab == XRAY && !self.xray.zoom => self.heat_map(),
            (KeyCode::Char('x'), None) if self.tab == DISK => self.toggle_space(),
            (_, Some(a)) => self.act(a),
            (KeyCode::Char(c @ '0'..='9'), _) => {
                let n = (c as usize - '0' as usize + 9) % 10;
                if n == DOCTOR && self.tab == DOCTOR && !self.limits_shown() {
                    self.area = None;
                }
                self.go(n);
            }
            (KeyCode::Esc, _) => self.back(),
            (KeyCode::Char(' '), _) => self.space(),
            _ if self.limits_shown() => {}
            (KeyCode::Up | KeyCode::Char('k'), _) => self.vertical(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.vertical(1),
            (KeyCode::Left | KeyCode::Char('h'), _) => self.horizontal(-1),
            (KeyCode::Right | KeyCode::Char('l'), _) => self.horizontal(1),
            (KeyCode::PageUp, _) if self.tab == DOCTOR && self.area.is_some() => self.scroll = self.scroll.saturating_sub(5),
            (KeyCode::PageDown, _) if self.tab == DOCTOR && self.area.is_some() => self.scroll = (self.scroll + 5).min(self.most.get()),
            (KeyCode::PageUp, _) => self.move_by(-(self.page as i32)),
            (KeyCode::PageDown, _) => self.move_by(self.page as i32),
            (KeyCode::Home, _) => self.move_by(i32::MIN / 2),
            (KeyCode::End, _) => self.move_by(i32::MAX / 2),
            (KeyCode::Tab, _) => self.pane(1),
            (KeyCode::BackTab, _) => self.pane(-1),
            (KeyCode::Enter, _) => self.enter(),
            _ => {}
        }
    }

    fn set_sel(&mut self, i: usize) {
        let i = i.min(self.rows().saturating_sub(1));
        if self.probe_shown() {
            self.probe.sel = i
        } else if self.nap_shown() {
            self.nap.sel = i
        } else if self.tab == DOCTOR && self.area.is_some() {
            self.finding = i
        } else {
            self.sel[self.tab] = i
        }
        self.touched = true;
        self.xray.glow_at = self.now;
        self.scroll = 0;
        self.event = None;
    }

    pub fn move_by(&mut self, d: i32) {
        // The list is not on the screen while a measurement runs, and "measure again" needs its place.
        if self.probe_shown() && self.probing() {
            return;
        }
        let at = match self.tab {
            DOCTOR if self.probe.open => self.probe.sel,
            DOCTOR if self.nap_shown() => self.nap.sel,
            DOCTOR if self.area.is_some() => self.finding,
            t => self.sel[t],
        };
        self.set_sel((at as i32).saturating_add(d).max(0) as usize);
    }

    fn vertical(&mut self, d: i32) {
        // The report card is a grid of two rows, and the second is shorter.
        let (at, top) = (self.sel[DOCTOR], super::screens::TOP);
        if self.tab != DOCTOR || self.area.is_some() {
            self.move_by(d);
        } else if d > 0 && at < top {
            self.set_sel(at + top);
        } else if d < 0 && at >= top {
            self.set_sel(at - top);
        }
    }

    fn horizontal(&mut self, d: i32) {
        match self.tab {
            DOCTOR if self.area.is_none() => self.move_by(d),
            DOCTOR => self.pane(d),
            SETTINGS => super::screens::settings::change(self, d),
            DASH | CLEAN => self.expand(d > 0),
            XRAY => self.pane(d),
            DISK if self.space.on => self.space_zoom(d),
            DISK if d > 0 => self.enter(),
            DISK => self.disk_up(),
            _ => {}
        }
    }

    /// Tab key: the next part on X-RAY, the next area in the Doctor, the other drive in the Cleaner.
    fn pane(&mut self, d: i32) {
        match (self.tab, self.area) {
            (XRAY, _) => {
                let list = xray::parts(self);
                let at = self.xray.part.and_then(|p| list.iter().position(|x| *x == p));
                let n = list.len() as i32;
                let to = at.map_or(if d > 0 { 0 } else { n - 1 }, |i| (i as i32 + d).rem_euclid(n));
                self.xray.part = Some(list[to as usize]);
            }
            (DOCTOR, Some(a)) => {
                self.area = Some((a as i32 + d).rem_euclid(Area::ALL.len() as i32) as usize);
                self.finding = 0;
                self.tab_at = self.now;
            }
            (DOCTOR, None) => self.move_by(d),
            (DISK, _) if self.space.on => self.space_other(d),
            (DISK, _) => {
                let to = if self.place == Place::Kinds { Place::Folder(vec![]) } else { Place::Kinds };
                self.disk_go(to);
            }
            _ => {}
        }
    }

    fn expand(&mut self, open: bool) {
        match self.tab {
            DASH => {
                let Some(r) = self.dash_rows().get(self.sel[DASH]).copied() else { return };
                let (DashRow::App(a) | DashRow::Child(a, _) | DashRow::More(a, _)) = r;
                let name = self.apps[a].name.clone();
                if matches!(r, DashRow::More(..)) && open {
                    self.all_children.insert(name);
                } else if open {
                    self.open_apps.insert(name);
                } else {
                    self.open_apps.remove(&name);
                    self.all_children.remove(&name);
                    let at = self.dash_rows().iter().position(|x| *x == DashRow::App(a));
                    self.set_sel(at.unwrap_or(0));
                }
            }
            CLEAN => match self.clean_rows().get(self.sel[CLEAN]).copied() {
                Some(CleanRow::Category(c)) if open => {
                    self.closed.remove(&c);
                }
                Some(CleanRow::Category(c)) => {
                    self.closed.insert(c);
                }
                Some(CleanRow::Rule(r) | CleanRow::Item(r, _)) => {
                    let Some(id) = self.found.as_ref().map(|f| f[r].rule) else { return };
                    if open {
                        self.opened.insert(id);
                    } else {
                        self.opened.remove(id);
                        let at = self.clean_rows().iter().position(|x| *x == CleanRow::Rule(r));
                        self.set_sel(at.unwrap_or(0));
                    }
                }
                None => {}
            },
            _ => {}
        }
        self.touched = true;
    }

    fn enter(&mut self) {
        match self.tab {
            DASH => match self.dash_rows().get(self.sel[DASH]).copied() {
                Some(DashRow::App(a)) => {
                    let open = !self.open_apps.contains(&self.apps[a].name);
                    self.expand(open);
                }
                Some(DashRow::More(..)) => self.expand(true),
                Some(DashRow::Child(..)) => self.what_is_this(),
                None => {}
            },
            XRAY => {
                self.xray.part.get_or_insert(xray::Part::Cpu);
                self.xray.zoom = !self.xray.zoom;
            }
            DOCTOR if self.scanning() => {}
            DOCTOR if self.scan.is_none() => self.start_scan(false),
            DOCTOR if self.area.is_none() => {
                self.area = Some(self.sel[DOCTOR]);
                self.finding = 0;
                self.tab_at = self.now;
                self.touched = false;
            }
            DOCTOR => self.act(Action::Fix),
            CLEAN => {
                let open = match self.clean_rows().get(self.sel[CLEAN]) {
                    Some(CleanRow::Category(c)) => self.closed.contains(c),
                    Some(CleanRow::Rule(r) | CleanRow::Item(r, _)) => {
                        self.found.as_ref().is_some_and(|f| !self.opened.contains(f[*r].rule))
                    }
                    None => return,
                };
                self.expand(open);
            }
            STARTUP => {
                let Some(x) = self.startup_items().get(self.sel[STARTUP]).copied().cloned() else { return };
                let cost = x.cost.map_or("not measured".into(), |c| format!("{} s of processor time", crate::core::fmt::dec(c as f64, 1)));
                let disk = if x.disk > 0 { format!(", {} read or written", size(x.disk)) } else { String::new() };
                let delay = x.delay.map_or(String::new(), |d| format!(", {} s slower than usual", crate::core::fmt::dec(d as f64, 1)));
                let lines = vec![
                    format!("Publisher: {}", x.publisher),
                    format!("Starts from: {}", x.place),
                    format!("Command: {}", x.command),
                    format!("At the last start: {cost}{disk}{delay}"),
                    String::new(),
                    "Turning it off never uninstalls it.".into(),
                ];
                self.open(Modal::Info(x.name.to_uppercase(), lines));
            }
            SETTINGS => super::screens::settings::press(self),
            DISK if self.space.on => self.space_enter(),
            DISK => {
                if let Some(to) = self.disk_rows().into_iter().nth(self.sel[DISK]).and_then(|r| r.to) {
                    self.disk_go(to);
                }
            }
            _ => {}
        }
    }

    /// The bottleneck finder or the investigation covers the Doctor, so keys for the Doctor's lists do nothing.
    fn limits_shown(&self) -> bool {
        self.tab == DOCTOR && (self.limits.is_some() || self.probe.open || self.nap.open)
    }

    fn back(&mut self) {
        // The panel says that esc stops what runs, so it does.
        if self.panel.0 && self.job.as_ref().is_some_and(|j| j.kind.home() == Some(self.tab)) {
            self.toggle_panel();
        }
        if self.panel.0 {
            self.toggle_panel();
        } else if !self.filter.is_empty() {
            self.filter.clear();
        } else if self.tab == XRAY && self.xray.zoom {
            self.xray.zoom = false;
        } else if self.tab == XRAY && self.xray.solid.on {
            self.xray.solid.on = false;
        } else if self.tab == DISK && self.space.on {
            self.toggle_space();
        } else if self.tab == DISK && self.place != Place::Kinds {
            self.disk_up();
        } else if self.limits_shown() {
            if self.job.as_ref().is_some_and(|j| j.kind == JobKind::Bottleneck) {
                self.stop();
            } else {
                self.limits = None;
            }
        } else if self.tab == DOCTOR && self.area.is_some() && !self.scanning() {
            self.area = None;
            self.touched = false;
        } else if self.tab == XRAY && self.job.is_none() {
            // Nothing is chosen any more: no bright outline, and no lit parts.
            (self.xray.part, self.touched) = (None, false);
        } else if let Some(kind) = self.job.as_ref().map(|j| j.kind) {
            match kind {
                _ if kind.home().is_some_and(|t| t != self.tab) => {
                    let tab = kind.home().unwrap_or(DASH);
                    self.say(format!("The {} goes on. To stop it, press {} and then esc", kind.name(), self.tab_key(tab)));
                }
                JobKind::Clean | JobKind::Apply => self.open(Modal::Confirm(Confirm {
                    title: "STOP HERE?".into(),
                    lines: vec!["The step that runs now ends first. What is already done stays done, and undo lists it.".into()],
                    yes: "stop",
                    then: Then::Stop,
                    other: None,
                })),
                _ => self.stop(),
            }
        } else if self.measuring && self.tab == CLEAN {
            self.measure_ctl.1.cancel.store(true, Relaxed);
            self.say("Stopped measuring");
        } else if self.mapping.is_some() && self.tab == DISK {
            self.map_ctl.cancel.store(true, Relaxed);
            self.space.queue.clear();
            self.say("Stopped adding up the drive");
        }
    }

    pub fn stop(&mut self) {
        let Some(j) = &self.job else { return };
        j.ctl.cancel.store(true, Relaxed);
        // It only reads, so nobody has to wait until it notices.
        if j.kind == JobKind::Scan {
            return self.scan_done(None);
        }
        self.say(match j.kind {
            JobKind::Remove => "This cannot be stopped halfway. It ends by itself in a moment",
            JobKind::Clean | JobKind::Apply | JobKind::Undo | JobKind::Free => "Stopping after the step that runs now",
            _ => "Stopping…",
        });
    }

    fn space(&mut self) {
        if self
            .job
            .as_ref()
            .is_some_and(|j| matches!(j.kind, JobKind::Scan | JobKind::Bench | JobKind::Bottleneck) && j.kind.home() == Some(self.tab))
        {
            return self.pause();
        }
        match self.tab {
            CLEAN => {
                if let Some(r) = self.clean_rows().get(self.sel[CLEAN]).copied() {
                    self.toggle_tick(r);
                }
            }
            STARTUP => self.toggle_startup(),
            SETTINGS => super::screens::settings::press(self),
            DASH | DISK => self.enter(),
            DOCTOR if !self.limits_shown() => self.enter(),
            _ => {}
        }
    }

    fn pause(&mut self) {
        let Some(j) = &mut self.job else { return };
        if elevate::busy() && !j.ctl.pause.load(Relaxed) {
            return self.say("Administrator steps cannot pause. Esc stops them after the current one");
        }
        let paused = !j.ctl.pause.fetch_xor(true, Relaxed);
        j.idle = match j.idle {
            (Some(s), n) => (None, n + self.now - s),
            (None, n) => (Some(self.now), n),
        };
        self.say(if paused { "Paused. Press the same key to go on" } else { "Going on" });
    }

    fn toggle_startup(&mut self) {
        if self.held {
            return;
        }
        // What Triage changed itself is known at once, but not what the last scan missed.
        if self.stale && !self.fresh {
            return self.say("One moment: Triage is still reading the list");
        }
        let Some(x) = self.startup_items().get(self.sel[STARTUP]).copied().cloned() else { return };
        if x.on && x.guards() {
            return self.say(format!("{} protects this PC, so Triage leaves it on. Its own settings can change that", x.name));
        }
        let service = "It is a background service. It will only start when something asks for it, and parts of its program may stop working until then.";
        if x.setting.needs_admin() {
            let note = if x.on && x.service() { service } else { "" };
            let what = What::Set { title: "startup".into(), area: Area::Startup, change: startup_change(&x), note: note.into() };
            let title = format!("TURN {} {}", if x.on { "OFF" } else { "ON" }, x.name.to_uppercase());
            return self.open(Modal::Preview(Preview {
                title,
                rows: vec![(true, what), (false, What::RestorePoint)],
                ..Default::default()
            }));
        }
        if x.on && (x.service() || x.updater()) {
            let what = if x.service() {
                service
            } else {
                "Its only job is to run by itself, for example to install updates. That stops until you turn it on again."
            };
            let lines = vec![what.into(), "You can undo this at any time.".into()];
            let title = format!("TURN OFF {}?", x.name.to_uppercase());
            return self.open(Modal::Confirm(Confirm { title, lines, yes: "turn it off", then: Then::Startup(Box::new(x)), other: None }));
        }
        self.switch_startup(x);
    }

    fn switch_startup(&mut self, x: StartupItem) {
        self.start_apply(ops::Job { sets: vec![("startup".into(), startup_change(&x))], ..Default::default() }, false);
    }

    /// Keys while a view hides the tab under it: what works everywhere, and nothing that would act on a
    /// list nobody sees. Whether the key is done.
    pub fn view_key(&mut self, k: &KeyEvent) -> bool {
        use Action::*;
        match self.keys.find(k) {
            Some(a @ (Help | Quit | Undo | Changes | Watcher | Widget | Monitor | Activity | Scenes | Tune | Press)) => self.act(a),
            _ => return !matches!(k.code, KeyCode::Char('0'..='9')),
        }
        true
    }

    pub fn act(&mut self, a: Action) {
        match a {
            Action::Scan => self.start_scan(false),
            Action::QuickScan => self.start_scan(true),
            Action::Bottleneck => self.start_bottleneck(),
            Action::Investigate => self.open_investigate(),
            Action::Sleep => self.open_sleep(),
            Action::Fix if self.probe_shown() && !self.probing() => self.probe_fix(),
            Action::Fix | Action::OpenSource | Action::Filter if self.limits_shown() => {}
            Action::Fix => self.fix(),
            Action::Clean if self.tab == HARDWARE => self.copy_hardware(),
            Action::Clean if self.job.as_ref().is_some_and(|j| j.kind == JobKind::Clean) => self.pause(),
            Action::Clean if self.tab == CLEAN => self.open_clean(true),
            Action::Clean if self.found.is_some() => self.open_clean(false),
            Action::Clean => {
                self.clean_after = true;
                self.say("Looking for what can go");
                self.measure();
            }
            Action::Bench => self.start_bench(),
            Action::Mark => self.open_mark(),
            Action::Undo => {
                self.reload_log();
                let ids = self.log.active().first().map(|id| self.log.same_job(*id)).unwrap_or_default();
                self.ask_undo(ids);
            }
            Action::Changes => {
                self.reload_log();
                self.open(Modal::Changes(0))
            }
            Action::Baseline => self.show_baseline(),
            Action::Watcher => self.show_watcher(),
            Action::Widget => self.go(WIDGETS),
            Action::Stress => self.open_lab(),
            Action::Learn => self.start_tour(),
            Action::Scenes => self.open_scenes(),
            Action::Monitor => (self.monitor.open, self.hover) = (true, None),
            Action::Tune => self.go(TUNER),
            Action::Press => self.go(FOLDERS),
            Action::Export if matches!(self.tab, DASH | XRAY) => _ = self.start_edit(),
            Action::Export if self.scan.is_some() => self.open(Modal::Export { html: true, redact: true, lines: None }),
            Action::Export => self.say("Scan first: press s. Then there is something to export"),
            Action::EndApp => self.end_app(),
            Action::FreeRam => self.open_ram(),
            Action::WhatIsThis => self.what_is_this(),
            Action::Pause if self.tab == XRAY => {
                self.xray.paused = if self.xray.paused.is_some() { None } else { Some(self.now) };
                self.xray.solid.turntable(false, self.now);
                if self.xray.paused.is_none() {
                    self.xray.resume();
                }
            }
            Action::NextGpu if self.tab == XRAY => {
                let n = self.facts.as_ref().map_or(0, |f| f.gpus.len());
                self.xray.gpu = (self.xray.gpu + 1) % n.max(1);
            }
            Action::SortLeft | Action::SortRight if self.tab == DASH => {
                let key = self.dash_key();
                self.sort = (self.sort + if a == Action::SortRight { 1 } else { 4 }) % 5;
                self.sort_apps();
                self.select_dash(key);
            }
            Action::Filter if self.tab == DISK && self.space.on => {}
            Action::Filter if matches!(self.tab, DASH | CLEAN | DISK | STARTUP) || self.inside() => self.typing_filter = true,
            Action::AllSafe if self.tab == DISK => self.map_drive(true),
            Action::SortLeft if self.tab == DISK => self.next_drive(-1),
            Action::SortRight if self.tab == DISK => self.next_drive(1),
            Action::AllSafe if self.tab == CLEAN => self.tick_safe(),
            Action::None if self.tab == CLEAN => self.tick_nothing(),
            Action::Activity => self.toggle_panel(),
            Action::Details => self.details = !self.details,
            Action::OpenSource => self.open_source(),
            Action::Online => self.start_online(),
            Action::Admin => self.start_admin(),
            Action::Help => self.open(Modal::Help(0)),
            // The key may still be down from stopping a test or closing a window.
            Action::Quit if self.held => {}
            Action::Quit if self.job.is_some() => self.open(Modal::Confirm(Confirm {
                title: "STILL WORKING".into(),
                lines: vec!["Quitting stops what is running. What is already done stays done and can be undone.".into()],
                yes: "quit",
                then: Then::Quit,
                other: None,
            })),
            Action::Quit => self.stop_and_quit(),
            _ => {}
        }
    }

    fn copy_hardware(&mut self) {
        let Some(f) = &self.facts else { return self.say("Still reading the hardware") };
        let s = Scan { quick: true, snapshot: f.clone(), findings: vec![] };
        let hide = ["Computer name", "Serial number"];
        let text: Vec<_> =
            crate::core::report::hardware(&s).iter().filter(|x| !hide.contains(&x.0)).map(|(k, v)| format!("{k}: {v}")).collect();
        match shell::copy_text(&text.join("\r\n")) {
            Ok(()) => self.say("Copied, without computer name and serial number"),
            Err(e) => self.say(format!("Could not copy: {e}")),
        }
    }

    pub fn open_source(&mut self) {
        if self.tab == SETTINGS {
            let _ = config::create_file(&self.paths);
            return win::power::open_link(&self.paths.config_file().display().to_string());
        }
        if self.tab == DISK {
            return match self.disk_path().filter(|p| p.is_dir()) {
                Some(p) => win::power::open_link(&p.display().to_string()),
                None if self.space.on => self.say("There is no such folder any more"),
                None => self.say("This is no single folder. Press enter to look inside"),
            };
        }
        if self.tab == CLEAN {
            let rule = match self.clean_rows().get(self.sel[CLEAN]) {
                Some(CleanRow::Rule(r) | CleanRow::Item(r, _)) => self.found.as_ref().map(|f| f[*r].info()),
                _ => None,
            };
            return match rule {
                Some(r) => win::power::open_link(r.source),
                None => self.say("Select a line first, then press o to read about it"),
            };
        }
        let link = self.area_findings().get(self.finding).filter(|_| self.inside()).map(|f| match &f.fix {
            Fix::Guided { link: Some(l), .. } => l.clone(),
            _ => source(&f.check).to_string(),
        });
        match link {
            Some(l) => {
                win::power::open_link(&l);
                self.say(format!("Opened {l}"));
            }
            None => self.say("Open an area first, then press o for the link of a finding"),
        }
    }

    /// Name, path, and (process id, start time) of every selected process.
    #[allow(clippy::type_complexity)]
    pub fn selected_procs(&self) -> Option<(String, String, Vec<(u32, i64)>)> {
        if self.tab == XRAY {
            let a = xray::selected(self)?;
            return Some((a.name.clone(), a.path.clone(), a.procs.iter().map(|p| (p.pid, p.created)).collect()));
        }
        let r = *self.dash_rows().get(self.sel[DASH]).filter(|_| self.tab == DASH)?;
        let (DashRow::App(a) | DashRow::Child(a, _) | DashRow::More(a, _)) = r;
        let app = &self.apps[a];
        let list = match r {
            DashRow::Child(_, c) => app.procs.get(c).into_iter().collect(),
            _ => app.procs.iter().collect::<Vec<_>>(),
        };
        Some((app.name.clone(), app.path.clone(), list.iter().map(|p| (p.pid, p.created)).collect()))
    }

    fn end_app(&mut self) {
        let Some((name, path, procs)) = self.selected_procs() else { return };
        self.ask_end_app(name, &path, procs);
    }

    pub fn ask_end_app(&mut self, name: String, path: &str, procs: Vec<(u32, i64)>) {
        let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
        if path.is_empty() || (path.to_lowercase().starts_with(&windows) && !path.to_lowercase().ends_with("explorer.exe")) {
            return self.say(format!("{name} belongs to Windows. Ending it could freeze or restart the PC"));
        }
        let lines = vec![
            format!("This closes {} of {name} at once.", count(procs.len() as u64, "process")),
            "Work you have not saved in it is lost.".into(),
        ];
        self.open(Modal::Confirm(Confirm {
            title: format!("END {}?", name.to_uppercase()),
            lines,
            yes: "end it",
            then: Then::EndApp(name, procs),
            other: None,
        }));
    }

    /// Names what would be undone, and asks. The newest change may be weeks old.
    pub fn ask_undo(&mut self, ids: Vec<u32>) {
        if self.held {
            return;
        }
        let list: Vec<_> = ids.iter().filter_map(|i| self.log.get(*i)).collect();
        let Some(first) = list.first() else { return self.say("There is nothing to undo") };
        let mut lines = vec![format!("Changed {} at {}:", locale::day(first.time), self.time(first.time))];
        lines.extend(list.iter().take(6).map(|r| format!("{}: {}", r.label(), r.detail())));
        if list.len() > 6 {
            lines.push(format!("and {} more", list.len() - 6));
        }
        let title = format!("UNDO {}?", count(list.len() as u64, "change").to_uppercase());
        self.open(Modal::Confirm(Confirm { title, lines, yes: "undo", then: Then::Undo(ids), other: None }));
    }

    /// Opens the preview for the selected finding, or for everything that is safe to fix.
    fn fix(&mut self) {
        if self.tab != DOCTOR || self.scanning() {
            return;
        }
        // The findings may come from a scan last week. The preview shows today's values.
        let old = self.current.is_none_or(|at| self.now.saturating_sub(at) > CURRENT_MS);
        if old && self.scan.is_some() && self.tx.is_some() {
            if !self.fix_after {
                self.fix_after = true;
                self.say("Reading the current values");
                self.refresh();
            }
            return;
        }
        let Some(s) = &self.scan else { return self.say("Scan first: press s") };
        let list: Vec<Finding> = match self.area {
            Some(_) => self.area_findings().get(self.finding).map(|f| (*f).clone()).into_iter().collect(),
            None => s.findings.iter().filter(|f| f.to_fix() && matches!(f.fix, Fix::OneClick { optional: false, .. })).cloned().collect(),
        };
        let one = self.area.is_some();
        match list.first().map(|f| &f.fix) {
            Some(Fix::OneClick { .. }) => {
                let p = Preview::fixes(&list, if one { 1 } else { list.len() });
                self.open(Modal::Preview(p));
            }
            Some(Fix::Guided { .. }) => self.say("Only you can do this one. Follow the steps under HOW TO FIX"),
            _ if one => self.say("There is nothing to fix here"),
            _ => self.say("Nothing left that one click can fix. Open an area to see the guided steps"),
        }
    }

    /// The preview for cleaning: what is ticked, or everything safe.
    fn open_clean(&mut self, ticked: bool) {
        let mut cleans = Vec::new();
        for f in self.found.iter().flatten() {
            // A quick clean is everything safe, without what the user unticked.
            let on = |p: &PathBuf| (ticked || f.info().safe) && self.ticked.contains(&(f.rule, p.clone()));
            let items: Vec<_> = f.items.iter().filter(|i| on(&i.path)).cloned().collect();
            if !items.is_empty() {
                cleans.push((f.rule, items));
            }
        }
        if cleans.is_empty() {
            return self.say(if ticked { "Nothing is ticked. Press a for everything safe" } else { "There is nothing to clean" });
        }
        self.open(Modal::Preview(Preview::clean(cleans, !ticked)));
    }

    /// Remembers which areas a fix touches, to highlight them when it is done.
    pub fn will_touch(&mut self, areas: Vec<Area>) {
        self.touching = areas;
    }

    pub fn confirmed(&mut self, t: Then) {
        match t {
            Then::Startup(x) => self.switch_startup(*x),
            Then::Quit => self.stop_and_quit(),
            Then::Stop => self.stop(),
            Then::Keep => {
                let ids = self.keep.take().map(|k| k.0).unwrap_or_default();
                match ops::keep_refresh(&self.log, &ids) {
                    Ok(()) => self.say("Kept the new refresh rate"),
                    Err(e) => self.say(format!("The refresh rate stays until you sign out. It could not be saved: {e}")),
                }
            }
            Then::Undo(ids) => self.start_undo(ids),
            Then::Check => self.scan_in_background(true),
            Then::EndApp(name, procs) => {
                self.ram_ending(&procs);
                let bad = procs.iter().filter_map(|p| win::procs::end(p.0, p.1).err()).next();
                self.say(match bad {
                    None => format!("Ended {name}"),
                    Some(e) => format!("Could not end all of {name}: {e}"),
                });
                self.back_to_ram();
            }
            Then::Baseline => self.save_baseline(),
            Then::KeepDays(n) => self.set_config("cleaner", "undo_days", n as i64),
            Then::FreeUndo => self.start_free(false),
            Then::RemoveAll => self.start_free(true),
            Then::Watcher(m) => self.start_watcher(m),
            Then::Press => {
                self.start_press();
                if self.job.is_some() {
                    self.go(FOLDERS);
                }
            }
            Then::ShowPress => self.go(FOLDERS),
        }
    }

    /// A temperature in the unit the user chose.
    pub fn degrees(&self, c: f32) -> String {
        crate::core::fmt::degrees(c, &self.cfg.look.temperature)
    }

    /// Saves one setting and applies it at once.
    pub fn set_config(&mut self, section: &str, key: &str, v: impl Into<toml::Value>) {
        if let Err(e) = config::save(&self.paths, section, key, v) {
            return self.say(e);
        }
        self.reload_config();
        if section == "cleaner" && key != "undo_days" {
            self.forget_found();
        }
    }

    pub fn reload_config(&mut self) {
        let (cfg, problem) = config::load(&self.paths);
        self.cfg = cfg;
        self.apply_look();
        if let Some(p) = problem {
            self.say(p);
        }
    }

    fn mouse(&mut self, e: MouseEvent) {
        if self.small {
            return;
        }
        let at = |h: &[(Rect, Hit)]| hit(h, (e.column, e.row));
        if self.modal.is_none() && self.edit_mouse(&e) {
            return;
        }
        match e.kind {
            MouseEventKind::Moved => {
                let new = at(&self.hits);
                if new != self.hover {
                    (self.hover, self.hover_at, self.dirty) = (new, self.now, true);
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let d = if e.kind == MouseEventKind::ScrollDown { 3 } else { -3 };
                match self.modal {
                    Some(_) => super::modal::scroll(self, d),
                    None if self.monitor.open || self.tab == TUNER => {}
                    None if self.tab == FOLDERS => self.press_scroll(d),
                    None => self.move_by(d),
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.poke = self.now;
                let again = self.clicked == Some((e.column, e.row));
                self.clicked = Some((e.column, e.row));
                if self.stop_stress() || self.stop_mark() {
                    return;
                }
                // A second click was meant for the button that was here a moment ago.
                if again && self.swapped.is_some_and(|t| self.now < t + LATE) {
                    return;
                }
                if self.splash.take().is_some() {
                    return;
                }
                let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
                match at(&self.hits) {
                    Some(Hit::Strip | Hit::Tab(_)) if self.modal.is_some() => {}
                    Some(Hit::Strip) => self.toggle_panel(),
                    Some(Hit::Tab(n)) => self.go(n),
                    Some(Hit::Do(a)) => self.act(a),
                    Some(Hit::Row(i)) => {
                        let same =
                            self.touched && i == if self.area.is_some() && self.tab == DOCTOR { self.finding } else { self.sel[self.tab] };
                        self.set_sel(i);
                        // A second click opens, like a double click. In the area view it would start a fix.
                        if same && self.tab == CLEAN {
                            self.space();
                        } else if same && !self.inside() && !matches!(self.tab, STARTUP | XRAY) {
                            self.enter();
                        }
                    }
                    Some(Hit::Part(i)) => {
                        let p = xray::Part::ALL.get(i).copied();
                        // A second click zooms in.
                        self.xray.zoom = self.xray.part == p;
                        self.xray.part = p;
                    }
                    Some(Hit::Item(i)) if self.modal.is_none() => super::gadgets::click(self, i),
                    Some(Hit::Item(i)) => super::modal::click(self, i),
                    Some(Hit::Yes) => self.key(key(KeyCode::Char('y'))),
                    Some(Hit::Enter) => self.key(key(KeyCode::Enter)),
                    Some(Hit::Esc) => self.key(key(KeyCode::Esc)),
                    Some(Hit::Model) => xray3d::mouse(self, e.kind, e.column, e.row),
                    Some(Hit::Heat) => self.key(key(KeyCode::Char('h'))),
                    // The letters may belong to other actions, by the user's own keys.
                    Some(Hit::Since) => self.toggle_space(),
                    Some(Hit::Solid) => _ = xray3d::key(self, KeyCode::Char('x')),
                    Some(Hit::Beat) => self.show_beat(),
                    Some(Hit::View(i)) if self.tab == FOLDERS => self.press_click(i),
                    Some(Hit::View(i)) => self.tune_click(i),
                    Some(Hit::Other) if self.modal.is_none() => self.measure_again(),
                    Some(Hit::Other) => self.key(key(KeyCode::Char('r'))),
                    Some(Hit::Key(i)) => {
                        if let Some(Modal::Page(p)) = &self.modal
                            && let Some(k) = p.keys.get(i).map(|k| k.0)
                        {
                            self.key(key(KeyCode::Char(k)));
                        }
                    }
                    Some(Hit::Space) => self.key(key(KeyCode::Char(' '))),
                    Some(Hit::Panel(_) | Hit::Edit(_)) | None => {}
                }
            }
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => xray3d::mouse(self, e.kind, e.column, e.row),
            _ => {}
        }
    }
}

/// After the screen changed by itself, keys and clicks meant for the old one still arrive for this long.
const LATE: u64 = 700;

/// What is at this place, the topmost first.
fn hit(h: &[(Rect, Hit)], at: (u16, u16)) -> Option<Hit> {
    h.iter().rev().find(|(r, _)| r.contains(at.into())).map(|h| h.1)
}

pub const START_TABS: [&str; 7] = ["dash", "xray", "doctor", "clean", "disk", "startup", "hardware"];

/// The tab to open first, from its name in the settings file.
pub fn start_tab(name: &str) -> usize {
    match name {
        "xray" => XRAY,
        "doctor" => DOCTOR,
        "clean" => CLEAN,
        "disk" => DISK,
        "startup" => STARTUP,
        "hardware" => HARDWARE,
        _ => DASH,
    }
}

pub fn startup_change(x: &StartupItem) -> Change {
    let word = |b: bool| match b {
        true => "on",
        // A service that is off can still be started by its program.
        false if x.service() => "only when needed",
        false => "off",
    };
    Change {
        label: format!("Start {} with Windows", x.name),
        setting: x.setting.clone(),
        new: if x.on { x.off_value.clone() } else { x.on_value.clone() },
        new_text: word(!x.on).into(),
        old_text: word(x.on).into(),
    }
}

/// The documentation link of a check.
pub fn source(check: &str) -> &'static str {
    checks().into_iter().find(|c| c.info().id == check).map_or("", |c| c.info().source)
}

/// Upper-cases the first letter.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// "CPU", "Thermals & power".
fn area_name(a: Area) -> String {
    match a {
        Area::Cpu | Area::Gpu => a.title().into(),
        _ => sentence(&a.title().to_lowercase()),
    }
}
