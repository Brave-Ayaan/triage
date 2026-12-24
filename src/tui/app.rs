//! The state of the app and everything that changes it. No drawing, no terminal, so it can be
//! tested on its own. Long work runs on other threads and reports back as `Msg`.

use super::fx::{OPEN, Smooth};
use super::keys::{Action, Keys};
use super::modal::{Confirm, Modal, Preview, Then};
use super::pixel::Mood;
use super::theme::{Depth, Theme};
use super::ui::Hit;
use crate::cleaner::{self, Category, Found, Method};
use crate::core::bench::{self, Bench, Part};
use crate::core::changes::Log;
use crate::core::config::{self, Config};
use crate::core::diskmap::{self, Kind, Map, Sizes};
use crate::core::fix::Outcome;
use crate::core::fmt::{count, size};
use crate::core::history::{History, percent};
use crate::core::model::{Area, Change, Finding, Fix, Severity, checks};
use crate::core::ops::{self, Progress};
use crate::core::paths::{Paths, append_line};
use crate::core::sampler::{AppRow, Sample, group};
use crate::core::scan::{self, Control, Scan};
use crate::core::settings::RealSystem;
use crate::core::snapshot::{Snapshot, StartupItem, SysSample};
use crate::core::{collect, elevate};
use crate::win::{self, locale, shell};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Sender;

pub const TABS: [(&str, &str); 9] = [
    ("DASH", "DASH"),
    ("DOCTOR", "DOC"),
    ("CLEAN", "CLEAN"),
    ("DISK", "DISK"),
    ("STARTUP", "BOOT"),
    ("HARDWARE", "HW"),
    ("BENCH", "BENCH"),
    ("HISTORY", "HIST"),
    ("SETTINGS", "SET"),
];
pub const DASH: usize = 0;
pub const DOCTOR: usize = 1;
pub const CLEAN: usize = 2;
pub const DISK: usize = 3;
pub const STARTUP: usize = 4;
pub const HARDWARE: usize = 5;
pub const BENCH: usize = 6;
pub const HISTORY: usize = 7;
pub const SETTINGS: usize = 8;

/// How long an event stays on the message line before tips return.
const EVENT_MS: u64 = 6000;
/// The shortest time between two messages that the user did not cause.
const HOLD_MS: u64 = 3000;
/// The mouse must rest this long on something before it is explained.
const REST_MS: u64 = 600;
/// Medi falls asleep after this long without a key or click.
const NAP_MS: u64 = 60_000;
const DAY: i64 = 86_400;

pub enum Msg {
    Input(Event),
    /// The answer to the Windows prompt.
    Admin(Result<(), String>),
    Sample(Box<Sample>),
    /// Hardware and settings, read once at the start and after changes.
    Facts(Box<Snapshot>),
    Scan(scan::Event),
    ScanDone(Option<Box<Scan>>),
    Refreshed(Box<Scan>),
    Bench(Part, f32),
    Stage(String, f32),
    Step(Progress),
    Done(Box<Finished>),
    Measured(Vec<Found>),
    Map(char, Option<Box<Map>>),
    /// The sizes of a drive so far.
    Mapping(char, Sizes),
}

/// The end of a job other than a scan.
#[derive(Default)]
pub struct Finished {
    pub outcomes: Vec<Outcome>,
    pub bench: Option<Bench>,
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
            JobKind::Admin => "administrator checks",
            JobKind::Online => "network checks",
            JobKind::Free => "emptying the undo area",
            JobKind::Remove => "removing Triage's data",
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
            JobKind::Admin => "Reads boot times and other logs that only administrators can see. It changes nothing.",
            JobKind::Online => "Asks a few DNS servers how fast they answer. Nothing about this PC is sent.",
            JobKind::Free => "Deletes cleaned files for good, so their space is free.",
            JobKind::Remove => "Deletes Triage's settings, history and undo area.",
        }
    }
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
    pub sel: [usize; 9],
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
    /// The Windows prompt is open.
    pub asking: bool,
    /// When Triage last offered a check.
    offered: i64,
    pub splash: Option<u64>,

    pub live: VecDeque<SysSample>,
    pub apps: Vec<AppRow>,
    pub procs: usize,
    /// Memory Windows compressed instead of writing it to disk.
    pub compressed: u64,
    /// The use of each logical processor.
    pub cores: Vec<Smooth>,
    pub down_bps: f32,
    pub up_bps: f32,
    pub free: u64,
    pub uptime_s: u64,
    /// When the window lost the focus.
    pub away: Option<u64>,
    /// When the user last pressed or clicked something.
    pub poke: u64,
    /// The key that is down, and when it was pressed or last repeated.
    down: Option<(KeyCode, u64)>,
    /// The key press being handled is only a repeat of a held key.
    pub held: bool,
    /// The PC is being read again after a change, so lists may still show the old state.
    stale: bool,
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
    pub area: Option<usize>,
    pub finding: usize,
    pub flash: Option<(Vec<Area>, u64)>,

    pub found: Option<Vec<Found>>,
    pub found_new: Vec<Found>,
    pub measured: i64,
    pub measuring: bool,
    clean_after: bool,
    pub ticked: HashSet<(&'static str, PathBuf)>,
    pub closed: HashSet<Category>,
    pub opened: HashSet<&'static str>,
    pub maps: HashMap<char, Map>,
    /// The drive that is being added up, and its sizes so far.
    pub mapping: Option<(char, Sizes)>,
    /// What the Disk tab lists.
    pub place: Place,
    pub drive: usize,
    /// Result lines of the last clean, and its freed bytes for the ticking number.
    pub cleaned: Option<(Vec<Outcome>, u64, u64)>,

    pub history: History,
    pub job: Option<Job>,
    pub modal: Option<Modal>,
    pub modal_at: u64,
    pub closing: Option<(Modal, u64)>,
    pub themes: Vec<String>,

    pub tx: Option<Sender<Msg>>,
    /// Tells the sampler thread whether anyone is looking.
    pub sampling: Arc<AtomicBool>,
    /// Milliseconds between two samples.
    pub interval: Arc<AtomicU32>,
}

impl App {
    pub fn new(paths: Paths, cfg: Config, tx: Option<Sender<Msg>>) -> Self {
        let log = Log::open(paths.changes(), scan::new_session());
        let (keys, bad) = Keys::new(&cfg.keys);
        let scan = Scan::load(&paths);
        let mut a = App {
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
            sel: [0; 9],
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
            asking: false,
            offered: std::fs::read_to_string(paths.offered()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0),
            splash: None,
            live: VecDeque::new(),
            apps: vec![],
            procs: 0,
            compressed: 0,
            cores: vec![],
            down_bps: 0.0,
            up_bps: 0.0,
            free: 0,
            uptime_s: 0,
            away: None,
            poke: 0,
            down: None,
            held: false,
            stale: false,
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
            area: None,
            finding: 0,
            flash: None,
            found: None,
            found_new: vec![],
            measured: 0,
            measuring: false,
            clean_after: false,
            ticked: HashSet::new(),
            closed: HashSet::new(),
            opened: HashSet::new(),
            maps: HashMap::new(),
            mapping: None,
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
            interval: Arc::new(AtomicU32::new(cfg.dash.refresh_ms)),
            paths,
            cfg,
        };
        a.apply_look();
        if let Some(b) = bad.first() {
            a.say(format!("There is no action called {b}. Press ? to see the names for [keys]"));
        }
        a
    }

    /// Applies the look settings after they changed.
    pub fn apply_look(&mut self) {
        self.try_theme(&self.cfg.look.theme.clone());
        self.interval.store(self.cfg.dash.refresh_ms, Relaxed);
        self.nerd = match self.cfg.look.icons.as_str() {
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
        if m == Mood::Idle && self.now.saturating_sub(self.poke) > NAP_MS {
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
        self.note(s.clone());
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

    fn spawn(&self, f: impl FnOnce(Sender<Msg>) + Send + 'static) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || f(tx));
        }
    }

    fn start(&mut self, kind: JobKind, stage: &str) -> Option<&'static Control> {
        if self.job.is_some() {
            self.say("Something is still running. Wait for it, or press esc to cancel it");
            return None;
        }
        let ctl = Control::new();
        self.note(format!("Started: {}", kind.name()));
        self.part = Smooth::default();
        self.job = Some(Job { kind, ctl, started: self.now, part: 0.0, stage: stage.into(), done: vec![], steps: 0, bytes: (0, 0, 0) });
        Some(ctl)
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

    fn admin_answer(&mut self, r: Result<(), String>) {
        self.asking = false;
        match r {
            Ok(()) => {
                self.admin = true;
                self.say("Administrator rights are on until you close Triage");
                // Old cleaned files that only administrators can delete are due now.
                let (paths, cfg) = (self.paths.clone(), self.cfg.clone());
                self.spawn(move |_| ops::tidy(&paths, &cfg));
                // Sizes that were locked can be read now. Never under the user's ticks.
                if self.found.as_ref().is_some_and(|f| f.iter().any(|f| f.locked)) && !self.touched && self.modal.is_none() {
                    self.measure();
                }
            }
            Err(e) => {
                let key = self.keys.label(Action::Admin).to_string();
                self.say(format!("{} · press {key} to ask Windows again", sentence(&e)));
            }
        }
    }

    /// Reads the PC when a screen needs more than the last scan knows.
    fn need_facts(&mut self) {
        if !self.fresh && !self.stale && self.tx.is_some() {
            self.stale = true;
            self.load_facts();
        }
    }

    pub fn load_facts(&self) {
        self.spawn(|tx| {
            let _ = tx.send(Msg::Facts(Box::new(collect::snapshot())));
        });
    }

    pub fn start_scan(&mut self, quick: bool) {
        self.scan_in_background(quick);
        if self.scanning() {
            self.area = None;
            self.go(DOCTOR);
        }
    }

    fn scan_in_background(&mut self, quick: bool) {
        let Some(ctl) = self.start(JobKind::Scan, "starting") else { return };
        self.view = ScanView::default();
        self.found_new.clear();
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let s = scan::run(&cfg, &paths, quick, ctl, &mut |e| {
                let _ = tx.send(Msg::Scan(e));
            });
            let _ = tx.send(Msg::ScanDone(s.map(Box::new)));
        });
    }

    pub fn start_bench(&mut self) {
        let Some(ctl) = self.start(JobKind::Bench, "starting") else { return };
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

    /// Applies what the preview showed, with a benchmark on both sides if wanted.
    pub fn start_apply(&mut self, job: ops::Job, measure: bool) {
        let kind = if job.sets.is_empty() { JobKind::Clean } else { JobKind::Apply };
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
            end.outcomes = ops::apply(&mut RealSystem, &paths, &cfg, &mut log, &job, ctl, &mut |p| {
                let _ = tx.send(Msg::Step(p));
            });
            if measure {
                end.bench = run("measuring after");
            }
            let _ = tx.send(Msg::Done(Box::new(end)));
        });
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

    fn start_admin(&mut self) {
        let Some(mut s) = self.scan.clone().filter(|_| elevate::active()) else { return self.ask_admin() };
        let Some(ctl) = self.start(JobKind::Admin, "reading what only administrators can see") else { return };
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let mut end = Finished::default();
            match elevate::run(&cfg, vec![elevate::Action::Read], ctl, &mut |_| ()) {
                Ok(r) => {
                    if let Some(a) = r.readings {
                        a.merge(&mut s.snapshot);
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
        let Some(mut s) = self.scan.clone() else { return self.say("Scan first: press s") };
        let Some(ctl) = self.start(JobKind::Online, "asking DNS servers [online]") else { return };
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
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
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let _ = tx.send(Msg::Measured(cleaner::scan(&cfg, &paths, None, &mut |_| ())));
        });
    }

    /// Shows the saved map of a drive, or adds it up. `again` always adds it up.
    fn map_drive(&mut self, again: bool) {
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
        self.mapping = Some((v, Default::default()));
        self.note(format!("Started: adding up the folders on {v}:"));
        let paths = self.paths.clone();
        self.spawn(move |tx| {
            let root = PathBuf::from(format!(r"{v}:\"));
            let mut last = std::time::Instant::now();
            let map = diskmap::measure(&root, Control::new(), &mut |s| {
                if last.elapsed().as_millis() > 400 {
                    last = std::time::Instant::now();
                    let _ = tx.send(Msg::Mapping(v, *s));
                }
            });
            if let Some(m) = &map {
                let _ = m.save(&paths, v);
            }
            let _ = tx.send(Msg::Map(v, map.map(Box::new)));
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

    fn disk_go(&mut self, to: Place) {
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
    }

    /// The path of the selected folder on the Disk tab, or of the folder that is open.
    pub fn disk_path(&self) -> Option<PathBuf> {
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
        if self.tab == CLEAN || self.tab == DISK {
            self.map_drive(false);
        }
        let new = self.startup_items().iter().position(|x| Some(&x.setting) == at.as_ref());
        let last = self.startup_items().len().saturating_sub(1);
        self.sel[STARTUP] = new.unwrap_or(self.sel[STARTUP]).min(last);
    }

    /// Reads the PC again after something changed, keeping slow measurements.
    fn refresh(&mut self) {
        self.stale = self.tx.is_some();
        let cfg = self.cfg.clone();
        match self.scan.clone() {
            Some(mut s) => {
                let paths = self.paths.clone();
                self.spawn(move |tx| {
                    s.refresh(&cfg);
                    let _ = s.save(&paths);
                    let _ = tx.send(Msg::Refreshed(Box::new(s)));
                });
            }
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
                self.held = self.down.is_some_and(|(c, at)| c == k.code && self.now - at < 700);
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
            Msg::Facts(f) => self.set_facts(*f),
            Msg::Scan(e) => self.scan_event(e),
            Msg::ScanDone(s) => self.scan_done(s.map(|s| *s)),
            Msg::Refreshed(s) => {
                self.set_facts(s.snapshot.clone());
                self.scan = Some(*s);
            }
            Msg::Bench(p, f) => self.stage(format!("measuring {}", p.title()), f),
            Msg::Stage(s, f) => self.stage(s, f),
            Msg::Step(p) => self.step(p),
            Msg::Done(d) => self.done(*d),
            Msg::Measured(f) => {
                self.measuring = false;
                self.set_found(f);
                // Never in place of a window the user is looking at.
                if std::mem::take(&mut self.clean_after) && self.modal.is_none() {
                    self.open_clean(false);
                }
            }
            Msg::Mapping(c, s) => self.mapping = Some((c, s)),
            Msg::Map(c, m) => {
                self.mapping = None;
                if let Some(m) = m {
                    self.note(format!("Added up {c}: {} in folders", size(m.root.bytes())));
                    self.maps.insert(c, *m);
                    self.sel[DISK] = 0;
                    self.place = Place::Kinds;
                }
                // The user may have switched to another drive meanwhile.
                if matches!(self.tab, CLEAN | DISK) {
                    self.map_drive(false);
                }
            }
        }
    }

    fn stage(&mut self, s: String, f: f32) {
        let Some(j) = &mut self.job else { return };
        // The part before the dot names the stage, the rest its detail.
        let new = s.split(" · ").next() != j.stage.split(" · ").next();
        (j.stage, j.part) = (s.clone(), f);
        self.part.set(f, self.now);
        if new {
            self.note(sentence(s.split(" · ").next().unwrap_or_default()));
        }
    }

    pub fn sample(&mut self, s: Sample) {
        let total = self.facts.as_ref().map_or(0, |f| f.ram.total).max(1) as f32;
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
        self.live.push_back(s.sys);
        if self.live.len() > 240 {
            self.live.pop_front();
        }
        let key = self.dash_key();
        self.procs = s.procs.len();
        self.compressed = s.procs.iter().find(|p| p.exe == "Memory Compression").map_or(0, |p| p.mem);
        self.apps = group(&s.procs);
        self.sort_apps();
        self.select_dash(key);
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
            scan::Event::Found(f) => self.found_new.push(f),
            scan::Event::Sample(s) => {
                let v = &mut self.view;
                let peak = v.samples.iter().map(|x| x.cpu).fold(0.0, f32::max);
                if s.sys.cpu > 60.0 && s.sys.cpu > peak {
                    let top = group(&s.procs).into_iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu));
                    v.spike = top.map(|a| (v.samples.len(), a.name, win::now()));
                }
                v.samples.push(s.sys);
            }
        }
    }

    fn scan_done(&mut self, s: Option<Scan>) {
        self.job = None;
        self.quit |= self.quitting;
        let Some(s) = s else { return self.say("Scan cancelled. Nothing was changed") };
        if let Err(e) = scan::record(&s, &self.paths) {
            self.say(e);
        } else {
            self.event = None;
            self.note("The scan is done");
        }
        self.set_facts(s.snapshot.clone());
        self.report_at = self.now;
        self.touched = false;
        // Start on the first area that needs attention.
        self.sel[DOCTOR] = Area::ALL.iter().position(|a| s.findings.iter().any(|f| f.area == *a && f.to_fix())).unwrap_or(0);
        self.scan = Some(s);
        self.history = History::load(&self.paths);
        if self.tab != DOCTOR {
            self.say(self.summary());
        }
        if !self.found_new.is_empty() {
            let f = std::mem::take(&mut self.found_new);
            self.set_found(f);
        }
    }

    pub fn set_found(&mut self, f: Vec<Found>) {
        self.found = Some(f.into_iter().filter(|f| !f.items.is_empty()).collect());
        self.measured = self.clock;
        self.tick_safe(true);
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
                j.bytes = (j.bytes.0 + o.bytes, 0, j.bytes.2);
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
        let Some(j) = self.job.take() else { return };
        self.admin |= elevate::active() && self.tx.is_some();
        if self.quitting || (j.kind == JobKind::Remove && d.error.is_none()) {
            self.quit = true;
            return;
        }
        self.log = Log::open(self.paths.changes(), self.log.session.clone());
        self.history = History::load(&self.paths);
        if let Some(e) = d.error {
            return self.say(sentence(&e));
        }
        if let Some(s) = d.scan {
            self.set_facts(s.snapshot.clone());
            self.scan = Some(s);
            self.report_at = self.now;
            return self.say(if j.kind == JobKind::Online { "Network checks done" } else { "Administrator checks done" });
        }
        if j.kind == JobKind::Bench {
            match &d.bench {
                Some(b) => self.say(self.bench_message(b)),
                None => self.say("Benchmark cancelled"),
            }
            return;
        }
        let bad = d.outcomes.iter().filter(|o| !o.ok).count();
        let bytes: u64 = d.outcomes.iter().map(|o| o.bytes).sum();
        let good = d.outcomes.len() - bad;
        let undo = self.keys.label(Action::Undo).to_string();
        let what = match j.kind {
            JobKind::Undo => format!("Undid {}", count(good as u64, "change")),
            JobKind::Clean => format!("Cleaned {} · undo with {undo}", size(bytes)),
            JobKind::Free => format!("Freed {} for good", size(bytes)),
            _ if good == 1 => format!(
                "{} · undo with {undo}",
                sentence(&d.outcomes.iter().find(|o| o.ok).map_or(String::new(), |o| format!("{}: {}", o.label, o.message)))
            ),
            _ => format!("{} applied · undo with {undo}", count(good as u64, "change")),
        };
        if good > 0 {
            self.say(what);
            let areas = self.flash.take().map(|f| f.0).unwrap_or_default();
            self.flash = Some((areas, self.now));
        } else if d.outcomes.is_empty() {
            self.say("Cancelled. Nothing was changed");
        }
        if j.kind == JobKind::Clean {
            self.cleaned = Some((d.outcomes.clone(), bytes, self.now));
        }
        if bad > 0 {
            let lines = d.outcomes.iter().filter(|o| !o.ok).map(|o| format!("✗ {}: {}", o.label, o.message)).collect();
            let title = if good > 0 { "SOME STEPS DID NOT WORK" } else { "THAT DID NOT WORK" };
            self.open(Modal::Info(title.into(), lines));
        }
        self.found = None;
        if self.tab == CLEAN {
            self.measure();
        }
        self.refresh();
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
        if self.offer_due() {
            self.offer();
        }
        let new = self.wanted_message();
        // What the user does shows at once. Anything else stays long enough to be read.
        let own = self.event.as_ref().is_some_and(|e| self.now - e.1 < EVENT_MS) || self.now.saturating_sub(self.poke) < 300;
        let ready = own || self.message.at == 0 || self.now.saturating_sub(self.message.at) >= HOLD_MS;
        self.pending = new != self.message.text && !ready;
        if new != self.message.text && ready {
            self.message = Message { text: new, at: self.now };
        }
        let looking = self.tab == DASH && self.splash.is_none();
        self.sampling.store(looking, Relaxed);
    }

    /// When the message line next has something else to say by itself.
    pub fn next_change(&self) -> Option<u64> {
        let event = self.event.as_ref().map(|e| e.1 + EVENT_MS);
        let hover = self.hover.map(|_| self.hover_at + REST_MS);
        let held = self.pending.then_some(self.message.at + HOLD_MS);
        [event, hover, held].into_iter().flatten().filter(|t| *t > self.now).min()
    }

    /// The last check is old, nothing is going on, and the user was not asked today.
    fn offer_due(&self) -> bool {
        let days = self.cfg.start.check_days as i64;
        let last = self.scan.as_ref().map_or(0, |s| s.snapshot.taken);
        self.tx.is_some()
            && days > 0
            && self.clock >= (last + days * DAY).max(self.offered + DAY)
            && self.now.saturating_sub(self.poke) > 2_500
            && self.job.is_none()
            && self.modal.is_none()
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
        }));
    }

    /// Stops what is running and quits when it has ended. A second request quits at once.
    fn stop_and_quit(&mut self) {
        match &self.job {
            Some(j) if !self.quitting => {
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
            1 => format!("Last scan {at} · 1 thing worth fixing · press 2 to see it"),
            _ => format!("Last scan {at} · {n} things worth fixing · press 2 to see them"),
        }
    }

    /// The time for today, otherwise the day.
    pub fn when(&self, t: i64) -> String {
        if locale::day(t) == locale::day(self.clock) { self.time(t) } else { locale::day(t) }
    }

    fn hover_tip(&self, h: Hit) -> Option<String> {
        match h {
            Hit::Row(i) if self.modal.is_none() => self.row_tip(i),
            Hit::Do(a) => super::keys::KEYS.iter().find(|k| k.0 == a).map(|k| sentence(k.4)),
            _ => None,
        }
    }

    fn tip(&self) -> Option<String> {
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
            DISK => {
                let r = self.disk_rows().into_iter().nth(i)?;
                Some(match (&self.place, r.kind) {
                    (Place::Kinds, Some(k)) => format!("{}: {}", k.title(), k.about()),
                    (_, None) => "Space no folder accounts for: places only administrators can read, and the drive's own tables".into(),
                    _ => format!("{} · {}", r.name, size(r.bytes)),
                })
            }
            HARDWARE => Some("This is a read-only spec sheet · c copies it as text for support requests".into()),
            BENCH => match self.history.benches.last() {
                Some(b) => Some(self.bench_message(b)),
                None => Some("Press b to measure this PC. It takes about a minute".into()),
            },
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
        let (mut on, mut all) = (0, 0);
        for i in self.row_items(r) {
            all += 1;
            on += self.ticked.contains(&(found[i.0].rule, found[i.0].items[i.1].path.clone())) as usize;
        }
        match on {
            0 => Tick::None,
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
            CleanRow::Category(c) => (0..found.len()).filter(|i| found[*i].info().category == c).collect(),
        };
        rules.into_iter().flat_map(|r| (0..found[r].items.len()).map(move |i| (r, i))).collect()
    }

    fn toggle_tick(&mut self, r: CleanRow) {
        let on = self.tick_of(r) != Tick::All;
        for (r2, i) in self.row_items(r) {
            let Some(f) = self.found.as_ref().map(|f| &f[r2]) else { return };
            // Ticking a whole category never ticks its "check first" rules.
            if on && matches!(r, CleanRow::Category(_)) && !f.info().safe {
                continue;
            }
            let key = (f.rule, f.items[i].path.clone());
            if on {
                self.ticked.insert(key);
            } else {
                self.ticked.remove(&key);
            }
        }
    }

    fn tick_safe(&mut self, reset: bool) {
        if reset {
            self.ticked.clear();
        }
        let safe = self.found.iter().flatten().filter(|f| f.info().safe && self.matches(f.info().name));
        let keys: Vec<_> = safe.flat_map(|f| f.items.iter().map(|i| (f.rule, i.path.clone()))).collect();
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
            DASH => self.dash_rows().len(),
            DOCTOR if self.area.is_some() => self.area_findings().len(),
            DOCTOR if self.scan.is_some() => Area::ALL.len(),
            CLEAN => self.clean_rows().len(),
            STARTUP => self.startup_items().len(),
            DISK => self.disk_rows().len(),
            SETTINGS => super::screens::settings::options().len(),
            _ => 0,
        }
    }

    // ---------------------------------------------------------------- input

    fn scanning(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Scan)
    }

    pub fn go(&mut self, tab: usize) {
        if tab != self.tab {
            (self.tab_from, self.tab) = (self.tab, tab);
            self.tab_at = self.now;
            self.touched = false;
            self.hover = None;
            self.clean_after = false;
            self.filter.clear();
            self.typing_filter = false;
        }
        if matches!(tab, CLEAN | DISK | STARTUP | HARDWARE) {
            self.need_facts();
        }
        if tab == CLEAN && self.found.is_none() {
            self.measure();
        }
        if matches!(tab, CLEAN | DISK) {
            self.map_drive(false);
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
    }

    pub fn key(&mut self, k: KeyEvent) {
        if k.modifiers == KeyModifiers::CONTROL && k.code == KeyCode::Char('c') {
            return self.stop_and_quit();
        }
        if self.splash.take().is_some() {
            return;
        }
        // Doing something else means the user no longer waits for the "quick clean" preview.
        self.clean_after = false;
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
        let action = self.keys.find(&k);
        let dash = self.tab == DASH;
        match (k.code, action) {
            // On the Dashboard k ends an app; on the other tabs it moves up.
            (KeyCode::Char('k'), Some(Action::EndApp)) if !dash => self.move_by(-1),
            (KeyCode::Char('h'), None) if self.tab == BENCH => self.go(HISTORY),
            (_, Some(a)) => self.act(a),
            (KeyCode::Char(c @ '1'..='9'), _) => {
                let n = c as usize - '1' as usize;
                if n == DOCTOR && self.tab == DOCTOR {
                    self.area = None;
                }
                self.go(n);
            }
            (KeyCode::Up | KeyCode::Char('k'), _) => self.vertical(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.vertical(1),
            (KeyCode::Left | KeyCode::Char('h'), _) => self.horizontal(-1),
            (KeyCode::Right | KeyCode::Char('l'), _) => self.horizontal(1),
            (KeyCode::PageUp, _) if self.tab == DOCTOR && self.area.is_some() => self.scroll = self.scroll.saturating_sub(5),
            (KeyCode::PageDown, _) if self.tab == DOCTOR && self.area.is_some() => self.scroll += 5,
            (KeyCode::PageUp, _) => self.move_by(-(self.page as i32)),
            (KeyCode::PageDown, _) => self.move_by(self.page as i32),
            (KeyCode::Home, _) => self.move_by(i32::MIN / 2),
            (KeyCode::End, _) => self.move_by(i32::MAX / 2),
            (KeyCode::Tab, _) => self.pane(1),
            (KeyCode::BackTab, _) => self.pane(-1),
            (KeyCode::Enter, _) => self.enter(),
            (KeyCode::Esc, _) => self.back(),
            (KeyCode::Char(' '), _) => self.space(),
            _ => {}
        }
    }

    fn set_sel(&mut self, i: usize) {
        let i = i.min(self.rows().saturating_sub(1));
        if self.tab == DOCTOR && self.area.is_some() {
            self.finding = i
        } else {
            self.sel[self.tab] = i
        }
        self.touched = true;
        self.scroll = 0;
        self.event = None;
    }

    fn move_by(&mut self, d: i32) {
        let at = if self.tab == DOCTOR && self.area.is_some() { self.finding } else { self.sel[self.tab] };
        self.set_sel((at as i32).saturating_add(d).max(0) as usize);
    }

    fn vertical(&mut self, d: i32) {
        // The report card is a grid of four columns.
        let grid = self.tab == DOCTOR && self.area.is_none();
        let to = self.sel[DOCTOR] as i32 + d * 4;
        if !grid {
            self.move_by(d);
        } else if (0..8).contains(&to) {
            self.set_sel(to as usize);
        }
    }

    fn horizontal(&mut self, d: i32) {
        match self.tab {
            DOCTOR if self.area.is_none() => self.move_by(d),
            DOCTOR => self.pane(d),
            SETTINGS => super::screens::settings::change(self, d),
            DASH | CLEAN => self.expand(d > 0),
            DISK if d > 0 => self.enter(),
            DISK => self.disk_up(),
            _ => {}
        }
    }

    /// Tab key: the other drive in the Cleaner, the next area in the Doctor.
    fn pane(&mut self, d: i32) {
        match (self.tab, self.area) {
            (DOCTOR, Some(a)) => {
                self.area = Some((a as i32 + d).rem_euclid(8) as usize);
                self.finding = 0;
                self.tab_at = self.now;
            }
            (DOCTOR, None) => self.move_by(d),
            (CLEAN, _) => self.next_drive(d),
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
            DISK => {
                if let Some(to) = self.disk_rows().into_iter().nth(self.sel[DISK]).and_then(|r| r.to) {
                    self.disk_go(to);
                }
            }
            _ => {}
        }
    }

    fn back(&mut self) {
        if self.panel.0 {
            self.toggle_panel();
        } else if !self.filter.is_empty() {
            self.filter.clear();
        } else if let Some(j) = &self.job {
            j.ctl.cancel.store(true, Relaxed);
            self.say("Stopping…");
        } else if self.tab == DISK {
            self.disk_up();
        } else if self.tab == DOCTOR && self.area.is_some() {
            self.area = None;
            self.touched = false;
        }
    }

    fn space(&mut self) {
        if self.job.as_ref().is_some_and(|j| matches!(j.kind, JobKind::Scan | JobKind::Bench)) {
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
            DASH | DOCTOR | DISK => self.enter(),
            _ => {}
        }
    }

    fn pause(&mut self) {
        let Some(j) = &self.job else { return };
        let paused = !j.ctl.pause.fetch_xor(true, Relaxed);
        self.say(if paused { "Paused. Press the same key to go on" } else { "Going on" });
    }

    fn toggle_startup(&mut self) {
        if self.held {
            return;
        }
        if self.stale {
            return self.say("One moment: Triage is still reading the last change");
        }
        let Some(x) = self.startup_items().get(self.sel[STARTUP]).copied().cloned() else { return };
        if x.on && x.guards() {
            return self.say(format!("{} protects this PC, so Triage leaves it on. Its own settings can change that", x.name));
        }
        if x.on && (x.service() || x.updater()) {
            let what = if x.service() {
                "It is a background service. It will only start when something asks for it, and parts of its program may stop working until then."
            } else {
                "Its only job is to run by itself, for example to install updates. That stops until you turn it on again."
            };
            let lines = vec![what.into(), "You can undo this at any time.".into()];
            let title = format!("TURN OFF {}?", x.name.to_uppercase());
            return self.open(Modal::Confirm(Confirm { title, lines, yes: "turn it off", then: Then::Startup(Box::new(x)) }));
        }
        self.switch_startup(x);
    }

    fn switch_startup(&mut self, x: StartupItem) {
        let word = |b: bool| if b { "on" } else { "off" }.to_string();
        let change = Change {
            label: format!("Start {} with Windows", x.name),
            setting: x.setting.clone(),
            new: if x.on { x.off_value.clone() } else { x.on_value.clone() },
            new_text: word(!x.on),
            old_text: word(x.on),
        };
        self.start_apply(ops::Job { sets: vec![("startup".into(), change)], ..Default::default() }, false);
    }

    pub fn act(&mut self, a: Action) {
        match a {
            Action::Scan => self.start_scan(false),
            Action::QuickScan => self.start_scan(true),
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
            Action::Undo => {
                let ids = self.log.active().first().map(|id| self.log.same_job(*id)).unwrap_or_default();
                self.start_undo(ids);
            }
            Action::Changes => self.open(Modal::Changes(0)),
            Action::Export if self.scan.is_some() => self.open(Modal::Export { html: true, redact: true }),
            Action::Export => self.say("Scan first: press s. Then there is something to export"),
            Action::EndApp => self.end_app(),
            Action::WhatIsThis => self.what_is_this(),
            Action::SortLeft | Action::SortRight if self.tab == DASH => {
                let key = self.dash_key();
                self.sort = (self.sort + if a == Action::SortRight { 1 } else { 4 }) % 5;
                self.sort_apps();
                self.select_dash(key);
            }
            Action::Filter if matches!(self.tab, DASH | CLEAN | DISK | STARTUP) || self.area.is_some() => self.typing_filter = true,
            Action::AllSafe if self.tab == DISK => self.map_drive(true),
            Action::SortLeft if self.tab == DISK => self.next_drive(-1),
            Action::SortRight if self.tab == DISK => self.next_drive(1),
            Action::AllSafe if self.tab == CLEAN => self.tick_safe(false),
            Action::None if self.tab == CLEAN => self.ticked.clear(),
            Action::Activity => self.toggle_panel(),
            Action::Details => self.details = !self.details,
            Action::OpenSource => self.open_source(),
            Action::Online => self.start_online(),
            Action::Admin => self.start_admin(),
            Action::Help => self.open(Modal::Help(0)),
            Action::Quit if self.job.is_some() => self.open(Modal::Confirm(Confirm {
                title: "STILL WORKING".into(),
                lines: vec!["Quitting stops what is running. What is already done stays done and can be undone.".into()],
                yes: "quit",
                then: Then::Quit,
            })),
            Action::Quit => self.quit = true,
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

    fn open_source(&mut self) {
        if self.tab == SETTINGS {
            let _ = config::create_file(&self.paths);
            return win::power::open_link(&self.paths.config_file().display().to_string());
        }
        if self.tab == DISK {
            return match self.disk_path().filter(|p| p.is_dir()) {
                Some(p) => win::power::open_link(&p.display().to_string()),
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
        let link = self.area_findings().get(self.finding).map(|f| match &f.fix {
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
    fn selected_procs(&self) -> Option<(String, String, Vec<(u32, i64)>)> {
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
        }));
    }

    fn what_is_this(&mut self) {
        let Some((name, path, procs)) = self.selected_procs() else { return };
        let publisher = win::procs::describe(&path).1;
        let mut lines = vec![
            format!("Made by: {}", if publisher.is_empty() { "not stated" } else { &publisher }),
            format!("File: {}", if path.is_empty() { "hidden by Windows" } else { &path }),
            count(procs.len() as u64, "process").to_string(),
            String::new(),
        ];
        lines.push(
            if path.is_empty() || crate::core::sampler::part_of_windows(&name) {
                "This is a part of Windows. It is supposed to run, and you should not end it."
            } else if publisher.contains("Microsoft") {
                "This is a Microsoft program."
            } else {
                "This is a program that was installed on this PC. If you do not know it, look up the name and maker before removing it."
            }
            .into(),
        );
        self.open(Modal::Info(name.to_uppercase(), lines));
    }

    /// Opens the preview for the selected finding, or for everything that is safe to fix.
    fn fix(&mut self) {
        if self.tab != DOCTOR || self.scanning() {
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
            let on = |p: &PathBuf| if ticked { self.ticked.contains(&(f.rule, p.clone())) } else { f.info().safe };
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
        self.flash = Some((areas, u64::MAX / 2));
    }

    pub fn confirmed(&mut self, t: Then) {
        match t {
            Then::Startup(x) => self.switch_startup(*x),
            Then::Quit => self.stop_and_quit(),
            Then::Check => self.scan_in_background(true),
            Then::EndApp(name, procs) => {
                let bad = procs.iter().filter_map(|p| win::procs::end(p.0, p.1).err()).next();
                self.say(match bad {
                    None => format!("Ended {name}"),
                    Some(e) => format!("Could not end all of {name}: {e}"),
                });
            }
            Then::FreeUndo => self.start_free(false),
            Then::RemoveAll => self.start_free(true),
        }
    }

    /// A temperature in the unit the user chose.
    pub fn degrees(&self, c: f32) -> String {
        if self.cfg.look.temperature == "f" { format!("{:.0}°F", c * 1.8 + 32.0) } else { format!("{c:.0}°C") }
    }

    /// Saves one setting and applies it at once.
    pub fn set_config(&mut self, section: &str, key: &str, v: impl Into<toml::Value>) {
        if let Err(e) = config::save(&self.paths, section, key, v) {
            return self.say(e);
        }
        let (cfg, problem) = config::load(&self.paths);
        self.cfg = cfg;
        self.apply_look();
        if let Some(p) = problem {
            self.say(p);
        }
    }

    fn mouse(&mut self, e: MouseEvent) {
        let at = |h: &[(Rect, Hit)]| h.iter().rev().find(|(r, _)| r.contains((e.column, e.row).into())).map(|h| h.1);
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
                    None => self.move_by(d),
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.poke = self.now;
                if self.splash.take().is_some() {
                    return;
                }
                let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
                match at(&self.hits) {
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
                        } else if same && self.area.is_none() && self.tab != STARTUP {
                            self.enter();
                        }
                    }
                    Some(Hit::Item(i)) => super::modal::click(self, i),
                    Some(Hit::Yes) => self.key(key(KeyCode::Char('y'))),
                    Some(Hit::Enter) => self.key(key(KeyCode::Enter)),
                    Some(Hit::Esc) => self.key(key(KeyCode::Esc)),
                    Some(Hit::Space) => self.key(key(KeyCode::Char(' '))),
                    None => {}
                }
            }
            _ => {}
        }
    }
}

pub const START_TABS: [&str; 6] = ["dash", "doctor", "clean", "disk", "startup", "hardware"];

/// The tab to open first, from its name in the settings file.
pub fn start_tab(name: &str) -> usize {
    match name {
        "doctor" => DOCTOR,
        "clean" => CLEAN,
        "disk" => DISK,
        "startup" => STARTUP,
        "hardware" => HARDWARE,
        _ => DASH,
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
