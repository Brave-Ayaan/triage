//! Investigate: the window before the start, the ranked list with its details, the fixes, measuring
//! again, and the beat on the X-RAY board.

use super::app::{App, DASH, DOCTOR, Finished, JobKind, Msg, XRAY, startup_change};
use super::fx::mix;
use super::keys::Action;
use super::modal::{Modal, Preview, What};
use super::page::{Ink, Line, Page};
use super::screens::xray::Part;
use super::screens::{rows, split};
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::core::detective::{main_one, startup_of};
use crate::core::fmt::{count, dec, thousands};
use crate::core::investigate::findings::{self, Found, Kind};
use crate::core::investigate::{self, Confidence, Report, Step, THINKING, edit, export};
use crate::core::model::{Area, Change};
use crate::core::settings::{Setting, System, Value};
use crate::core::snapshot::StartupItem;
use crate::win::procs;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use std::sync::atomic::Ordering::Relaxed;

/// Seconds, and how the window calls them. The last one ends when the user says so.
const LENGTHS: [(u32, &str); 4] = [(60, "1 minute"), (120, "2 minutes"), (300, "5 minutes"), (OPEN, "until I stop it")];
const OPEN: u32 = 600;
/// Seconds for measuring one program again.
const AGAIN: u32 = 30;

/// The window before the start.
#[derive(Clone, Default)]
pub struct Start {
    /// The program that was selected, and its main process.
    pub app: Option<(String, u32)>,
    pub whole: bool,
    pub length: usize,
    pub deep: bool,
    pub online: bool,
    pub sel: usize,
}

/// The running investigation, and the last result.
#[derive(Default)]
pub struct Probe {
    /// It covers the Doctor.
    pub open: bool,
    pub report: Option<Report>,
    pub sel: usize,
    /// What the running one looks at, and for how long.
    pub about: String,
    pub seconds: u32,
    pub deep: bool,
    online: bool,
    /// 0 asks for an administrator, 1 watches, then one for each entry of `THINKING`.
    pub step: usize,
    pub seen: usize,
    /// The user wants what was found so far.
    keep: bool,
    /// Measuring the selected finding again.
    again: bool,
    /// Since when the selected finding beats on the X-RAY board.
    pub pulse: Option<u64>,
}

impl Probe {
    pub fn found(&self) -> Option<&Found> {
        self.report.as_ref()?.findings.get(self.sel)
    }
}

/// The parts of the PC a finding keeps busy.
pub fn parts(f: &Found) -> Vec<Part> {
    let c = &f.cost;
    let uses = [
        (Part::Cpu, c.cpu >= 0.05 || c.wakes >= 30.0 || c.starts > 0.0 || matches!(f.kind, Kind::Resolution | Kind::Task)),
        (Part::Gpu, c.gpu >= 0.5),
        (Part::Ram, c.growth >= 1.0 || matches!(f.kind, Kind::Leak | Kind::Paging | Kind::Swarm)),
        (Part::Drive, c.disk >= 20.0 || matches!(f.kind, Kind::Rewrite | Kind::Paging)),
        (Part::Net, c.net.is_some_and(|n| n >= 5.0)),
        (Part::Battery, f.kind == Kind::Awake),
        (Part::Vrm, f.kind == Kind::Awake),
    ];
    uses.into_iter().filter(|u| u.1).map(|u| u.0).collect()
}

/// How bright a beat is, and when that changes. Faster beats than this only shine: quick flashes
/// are no good for anyone.
fn glow(period: f64, age: u64) -> (f32, Option<u64>) {
    const FAST: f64 = 0.4;
    if period < FAST {
        return (1.0, None);
    }
    let period = (period * 1000.0) as u64;
    let (at, fade) = (age % period, (period * 3 / 4).min(700));
    if at < fade { (1.0 - 0.85 * at as f32 / fade as f32, Some(33)) } else { (0.15, Some(period - at)) }
}

/// The rows of the preview, and what to know first.
type Remedies = (Vec<(bool, What)>, Vec<String>);

/// What Triage can change about a finding, and what the user should know first.
fn remedies(f: &Found, startup: &[StartupItem], sys: &dyn System) -> Remedies {
    let mut rows = Vec::new();
    let mut notes = Vec::new();
    let set = |area, change: Change, note: &str| What::Set { title: f.title.clone(), area, change, note: note.into() };
    let change = f.edit.as_ref().map(edit::change);
    if let Some(Err(e)) = &change {
        notes.push(format!("The settings file: {e}."));
    }
    if let Some(Ok(c)) = change {
        rows.push((true, set(Area::Cpu, c, "")));
        notes.push(format!(
            "Changes only this number in the file. Undo writes the old line back. {} may have to be restarted before it notices.",
            f.app
        ));
        if f.confidence < Confidence::Certain {
            notes.push(format!("That this line causes it is {}, not certain. Measure again afterwards.", f.confidence.word()));
        }
    }
    let on = |s: &Setting| matches!(sys.read(s), Ok(Value::Dword(1)));
    if let Some(path) = &f.task {
        let setting = Setting::Task { path: path.clone() };
        if on(&setting) {
            let change =
                Change { label: format!("Task {}", f.app), setting, new: Value::Dword(0), new_text: "off".into(), old_text: "on".into() };
            rows.push((true, set(Area::Startup, change, "What it does no longer happens by itself.")));
        }
    }
    let full = Setting::FullSpeed { exe: f.exe.clone() };
    if f.kind == Kind::Background && !f.exe.is_empty() && on(&full) {
        let change = Change {
            label: format!("Power throttling of {}", f.app),
            setting: full,
            new: Value::Absent,
            new_text: "Windows decides".into(),
            old_text: "never slowed down".into(),
        };
        rows.push((true, set(Area::Cpu, change, "Windows may then slow it down in the background.")));
    }
    if let Some(x) = starter(f, startup) {
        let note = if x.service() { "It then only starts when something asks for it." } else { "You can still open it yourself." };
        rows.push((rows.is_empty(), set(Area::Startup, startup_change(x), note)));
    }
    if rows.iter().any(|r| matches!(&r.1, What::Set { change, .. } if change.setting.needs_admin())) {
        rows.push((false, What::RestorePoint));
    }
    (rows, notes)
}

/// The entry that starts the program with Windows. Windows' own programs start much more than one thing.
fn starter<'a>(f: &Found, startup: &'a [StartupItem]) -> Option<&'a StartupItem> {
    if f.exe.is_empty() || findings::part_of_windows(&f.exe) {
        return None;
    }
    startup_of(startup, &f.exe, None).filter(|x| x.on && !x.guards())
}

impl App {
    /// The investigation covers the Doctor.
    pub fn probe_shown(&self) -> bool {
        self.tab == DOCTOR && self.probe.open
    }

    pub fn probing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Investigate)
    }

    pub fn open_investigate(&mut self) {
        if self.probing() {
            self.probe.open = true;
            return self.go(DOCTOR);
        }
        if self.job.is_some() || self.stress.is_some() {
            return self.say("Something is running. Let it finish first");
        }
        let app = self.selected_procs().filter(|_| matches!(self.tab, DASH | XRAY)).and_then(|(name, _, procs)| {
            let all = procs::list(false);
            let mine: Vec<_> = all.iter().filter(|p| procs.contains(&(p.pid, p.created))).collect();
            Some((name, main_one(&mine)?))
        });
        self.open(Modal::Investigate(Start { whole: app.is_none() || !self.touched, app, length: 1, ..Default::default() }));
    }

    fn start_investigation(&mut self, s: &Start) {
        self.close();
        let app = s.app.clone().filter(|_| !s.whole);
        let online = s.online.then(|| self.paths.data.join("symbols"));
        let ask = investigate::Ask { seconds: LENGTHS[s.length].0, app: app.as_ref().map(|a| a.1), deep: s.deep, online };
        self.investigate(ask, app.map_or("the whole PC".into(), |a| a.0), false);
    }

    fn investigate(&mut self, ask: investigate::Ask, about: String, again: bool) {
        let Some(ctl) = self.start(JobKind::Investigate, "watching everything that runs") else { return };
        self.need_facts();
        self.limits = None;
        let p = &mut self.probe;
        (p.open, p.about, p.seconds, p.deep, p.again) = (true, about, ask.seconds, ask.deep, again);
        p.online = ask.online.is_some();
        (p.step, p.seen, p.keep, p.pulse) = (1 - ask.deep as usize, 0, false, None);
        self.go(DOCTOR);
        self.spawn(move |tx| {
            let r = investigate::run(&ask, ctl, &mut |s| {
                let _ = tx.send(Msg::Probing(s));
            });
            let _ = tx.send(Msg::Done(Box::new(Finished { probe: Some(r), ..Default::default() })));
        });
    }

    pub fn probe_step(&mut self, s: Step) {
        let (step, text, part) = match s {
            Step::Asking => (0, "waiting for your answer to the Windows prompt".to_string(), 0.0),
            Step::Watching(f, n) => {
                self.probe.seen = n;
                (1, format!("watching every program · {}", count(n as u64, "process")), f * 0.95)
            }
            Step::Thinking(i) => (2 + i, format!("looking at {}", THINKING[i]), 0.95 + 0.015 * i as f32),
        };
        self.probe.step = step;
        self.stage(text, part);
    }

    pub fn probe_done(&mut self, r: Report, cancelled: bool) {
        self.admin = crate::core::elevate::active();
        self.dirty = true;
        let p = &mut self.probe;
        if cancelled && !p.keep {
            p.open = p.report.is_some();
            return self.say("Stopped. What was measured is gone");
        }
        if std::mem::take(&mut p.again) {
            let Some((old, f)) = p.report.as_ref().zip(p.found()) else { return };
            let page = compare(old, f, &r);
            return self.open(Modal::Page(Box::new(page)));
        }
        let n = r.findings.len() as u64;
        let refused = r.survey.gaps.iter().find(|g| p.deep && r.trace.is_none() && g.starts_with("The deep trace")).cloned();
        (p.report, p.sel, p.open, self.scroll) = (Some(r), 0, true, 0);
        self.report_at = self.now;
        if let Some(why) = refused {
            let more = "What you see comes from the look without it: programs and rhythms, but no functions.";
            self.open(Modal::Info("WITHOUT THE DEEP TRACE".into(), vec![why, more.into()]));
        }
        self.say(if n == 0 {
            "Investigation done. Nothing stood out".into()
        } else {
            format!("Investigation done: {}", count(n, "finding"))
        });
    }

    /// Keys of the investigation. Whether it was one of them.
    pub fn probe_key(&mut self, k: &KeyEvent) -> bool {
        if self.tab == XRAY && k.code == KeyCode::Esc && !self.xray.zoom && self.probe.pulse.take().is_some() {
            self.probe.open = true;
            self.go(DOCTOR);
            return true;
        }
        if !self.probe_shown() || self.panel.0 {
            return false;
        }
        if self.probing() {
            match k.code {
                // The key that started it may still be down.
                KeyCode::Enter if self.held => {}
                KeyCode::Enter if self.probe.step == 1 => {
                    self.probe.keep = true;
                    self.job.iter().for_each(|j| j.ctl.cancel.store(true, Relaxed));
                    self.say("Working out what it saw so far");
                }
                KeyCode::Enter => {}
                KeyCode::Esc => {
                    self.probe.keep = false;
                    // Whatever it is doing, nobody waits for the answer any more.
                    self.job.iter().for_each(|j| j.ctl.drop.store(true, Relaxed));
                    self.stop();
                }
                _ => return false,
            }
            return true;
        }
        let page = self.page.max(1) as i32;
        match (k.code, self.keys.find(k)) {
            (KeyCode::Esc, _) => self.probe.open = false,
            (KeyCode::Up | KeyCode::Char('k'), _) => self.move_by(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.move_by(1),
            (KeyCode::PageUp, _) => self.scroll = self.scroll.saturating_sub(5),
            (KeyCode::PageDown, _) => self.scroll = (self.scroll + 5).min(self.most.get()),
            (KeyCode::Home, _) => self.move_by(-page * 1000),
            (KeyCode::End, _) => self.move_by(page * 1000),
            (KeyCode::Enter, _) | (_, Some(Action::Fix)) => self.probe_fix(),
            (_, Some(Action::Export)) => self.open(Modal::Export { html: true, redact: true, lines: Some(false) }),
            (KeyCode::Char('r'), None) => self.measure_again(),
            (KeyCode::Char('x'), None) => self.show_beat(),
            (KeyCode::Char('p'), _) => self.pin_found(),
            _ => return false,
        }
        true
    }

    pub fn probe_fix(&mut self) {
        let Some(f) = self.probe.found() else { return };
        let startup = self.facts.as_ref().map(|s| s.startup.as_slice()).unwrap_or_default();
        match remedies(f, startup, &crate::core::settings::RealSystem) {
            (rows, notes) if rows.is_empty() => self.say(match notes.into_iter().next() {
                Some(n) => n,
                None => "There is nothing here that Triage can switch. WHAT HELPS says what you can do".into(),
            }),
            (rows, notes) => {
                let title = format!("FIX {}", f.app.to_uppercase());
                self.open(Modal::Preview(Preview { title, rows, notes, ..Default::default() }));
            }
        }
    }

    /// A short measurement of the program behind the selected finding.
    pub fn measure_again(&mut self) {
        let Some(f) = self.probe.found() else { return };
        let app = match f.pid {
            0 => None,
            _ => {
                let all = procs::list(false);
                let same = |p: &&procs::Proc| {
                    if f.exe.is_empty() { p.pid == f.pid } else { procs::path(p.pid).is_some_and(|x| x.eq_ignore_ascii_case(&f.exe)) }
                };
                let mine: Vec<_> = all.iter().filter(same).collect();
                let Some(pid) = main_one(&mine) else {
                    let text = format!("{} is not running. Start it, then press r", f.app);
                    return self.say(text);
                };
                Some(pid)
            }
        };
        let about = f.app.clone();
        self.investigate(investigate::Ask { seconds: AGAIN, app, ..Default::default() }, about, true);
    }

    pub fn show_beat(&mut self) {
        if self.probe.found().is_none() {
            return;
        }
        self.probe.pulse = Some(self.now);
        (self.xray.zoom, self.xray.paused, self.xray.hot) = (false, None, false);
        self.tour = None;
        self.go(XRAY);
    }

    /// The finding that beats on the board, how bright it is now, and in how many ms that changes.
    pub fn beat(&self) -> Option<(&Found, f32, Option<u64>)> {
        let (from, f) = (self.probe.pulse?, self.probe.found()?);
        // In a window behind others it only shines.
        let period = f.cadence.map(|c| c.period).filter(|_| !self.still() && self.away.is_none());
        let (lit, next) = period.map_or((1.0, None), |p| glow(p, self.now.saturating_sub(from)));
        Some((f, lit, next))
    }
}

/// Before and after, for one program or the whole PC.
fn compare(old: &Report, f: &Found, new: &Report) -> Page {
    let (a, b) = (findings::cost_of(&old.recording, f), findings::cost_of(&new.recording, f));
    let mut l = vec![Line::Head(format!("{} · BEFORE → NOW", f.app.to_uppercase()))];
    let Some((a, b)) = a.zip(b) else {
        l.push(Line::Text("It closed before the measurement was over, so there is nothing to compare.".into(), Ink::Warn));
        return Page::new("MEASURED AGAIN", "", l);
    };
    let mut row = |name: &str, a: f32, b: f32, unit: &str, digits: usize, least: f32| {
        // Less than a fifth may be chance in so short a time.
        let (ink, word) = match b - a {
            d if d.abs() < least || d.abs() < a.max(b) * 0.2 => (Ink::Plain, "about the same".to_string()),
            d => {
                let part = if a > 0.0 { format!("{}% ", dec((d.abs() / a * 100.0) as f64, 0)) } else { String::new() };
                if d < 0.0 { (Ink::Good, format!("{part}less")) } else { (Ink::Warn, format!("{part}more")) }
            }
        };
        let n = |v: f32| if digits == 0 { thousands(v.round() as u64) } else { dec(v as f64, digits) };
        l.push(Line::Fact(name.into(), format!("{} → {} {unit} · {word}", n(a), n(b)), ink, None));
    };
    row("Processor", a.cpu, b.cpu, "%", 2, 0.05);
    row("Wakeups", a.wakes, b.wakes, "a minute", 0, 20.0);
    row("Drive", a.disk, b.disk, "MB an hour", 0, 10.0);
    if let (Some(x), Some(y)) = (a.watts, b.watts) {
        row("Power, estimate", x, y, "W", 1, 0.1);
    }
    if let Some(c) = f.cadence {
        // The same thread is sure. A program that was started again has new threads, so then the same
        // kind of work counts, and of those the rhythm that is closest.
        let beats = || new.findings.iter().filter(|n| n.app == f.app).filter_map(|n| Some((n, n.cadence?)));
        let far = |n: &crate::core::investigate::cadence::Cadence| (n.period / c.period).ln().abs();
        let near = |a: &(&Found, _), b: &(&Found, _)| far(&a.1).total_cmp(&far(&b.1));
        let same = beats().find(|n| f.thread.is_some() && n.0.thread == f.thread && n.0.pid == f.pid);
        let same = same.or(beats().filter(|n| n.0.kind == f.kind && n.0.what == f.what).min_by(near));
        let now = same.map_or("not found any more".into(), |n| n.1.text());
        l.push(Line::Fact("Rhythm".into(), format!("{} → {now}", c.text()), Ink::Plain, None));
    }
    l.extend([
        Line::Gap,
        Line::Text(
            format!(
                "Before: {} s. Now: {} s. If you changed a settings file and nothing moved, restart the program and measure once more.",
                dec(old.recording.seconds as f64, 0),
                dec(new.recording.seconds as f64, 0)
            ),
            Ink::Dim,
        ),
    ]);
    Page::new("MEASURED AGAIN", "what the change did", l)
}

pub fn key(app: &mut App, code: KeyCode) {
    let Some(Modal::Investigate(s)) = &mut app.modal else { return };
    let turn = |s: &mut Start, d: i32| match s.sel {
        0 if s.app.is_some() => s.whole ^= true,
        1 => s.length = (s.length as i32 + d).rem_euclid(LENGTHS.len() as i32) as usize,
        2 => s.deep ^= true,
        3 => s.online ^= true,
        _ => {}
    };
    match code {
        KeyCode::Left => turn(s, -1),
        KeyCode::Right | KeyCode::Char(' ') => turn(s, 1),
        KeyCode::Char('l') if app.probe.report.is_some() => {
            app.close();
            app.probe.open = true;
            app.go(DOCTOR);
        }
        KeyCode::Enter => {
            let s = s.clone();
            app.start_investigation(&s);
        }
        _ => {}
    }
}

/// The window before the start.
pub fn ask(ui: &mut Ui, s: &Start, r: Rect) {
    let t = ui.t();
    let tick = |b| if b { "[■]" } else { "[ ]" }.to_string();
    let what = match &s.app {
        _ if s.whole => "the whole PC".to_string(),
        Some((n, _)) => n.clone(),
        None => String::new(),
    };
    let list = [
        ("What", if s.app.is_some() { format!("‹ {what} ›") } else { what }, ""),
        ("How long", format!("‹ {} ›", LENGTHS[s.length].1), ""),
        ("Deep trace", tick(s.deep), "functions, lines of code. Needs an administrator once"),
        ("[online]", tick(s.online), "names of Windows' functions, from Microsoft"),
    ];
    for (i, (name, value, help)) in list.into_iter().enumerate() {
        let line = Rect { x: r.x - 1, y: r.y + 1 + i as u16, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        let on = i == s.sel;
        if on {
            ui.select(line);
            ui.text(line.x, line.y, "▌", fg(t.accent));
        }
        ui.text(r.x + 1, line.y, name, if on { bold(t.bright) } else { fg(t.soft) });
        let x = ui.text_in(r.x + 13, line.y, r.width.saturating_sub(13), &value, fg(if on { t.bright } else { t.text }));
        ui.text_in(x + 1, line.y, r.right().saturating_sub(x + 1), help, fg(t.dim));
    }
    let mut text = vec![
        "It watches every program and service: processor, memory, drive, graphics, network and wakeups. Then it looks for the number, script line or function behind each rhythm, in the programs' own files.",
        if s.online { "It changes nothing." } else { "It changes nothing. Nothing leaves this PC." },
    ];
    if s.deep {
        text.push("The deep trace records Windows' own events for this time. The recording is deleted after it was read.");
    }
    if s.online {
        text.push("[online] asks Microsoft's symbol server by file name and build number of Microsoft's modules. Never what is in a file.");
    }
    if LENGTHS[s.length].0 == OPEN {
        text.push("Do what makes the PC slow, then press enter. It stops by itself after 10 minutes.");
    }
    let mut y = r.y + 6;
    let end = r.bottom().saturating_sub(2);
    for l in text.iter().flat_map(|s| wrap(s, r.width)) {
        if y + 1 < end {
            ui.text(r.x, y, &l, fg(t.soft));
            y += 1;
        }
    }
    let x = ui.button(r.x, end, "enter  START", true, Hit::Enter);
    let x = ui.button(x, end, "esc  cancel", false, Hit::Esc);
    let more = if ui.app.probe.report.is_some() { "l  last result" } else { "←→  change" };
    ui.text_in(x, end, r.right().saturating_sub(x), more, fg(t.dim));
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    if ui.app.probing() {
        return running(ui, r);
    }
    let app = ui.app;
    let Some(rep) = &app.probe.report else { return };
    let (top, body) = rows(r, if wide { 6 } else { 4 }, 0);
    summary(ui, top, rep);
    if rep.findings.is_empty() {
        let inner = ui.panel(body, "FINDINGS", "");
        return ui.empty(inner, &super::pixel::CHECK, &["Nothing stood out", "What runs is quiet"]);
    }
    let (a, b) = if wide { split(body, body.width * 44 / 100) } else { rows(body, (body.height / 2).max(6), 0) };
    list(ui, a, rep);
    if let Some(f) = app.probe.found() {
        detail(ui, b, f);
    }
}

fn running(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let p = &app.probe;
    let part = app.job.as_ref().map_or(0.0, |j| j.part);
    let at = ((part / 0.95).min(1.0) * p.seconds as f32) as u32;
    let clock = |s: u32| format!("{}:{:02}", s / 60, s % 60);
    let info = if p.seconds == OPEN { clock(at) } else { format!("{} / {}", clock(at), clock(p.seconds)) };
    let (top, low) = rows(r, 6, 0);
    let i = ui.panel(top, &format!("INVESTIGATING {}", p.about.to_uppercase()), &info);
    ui.comet(top, t.amber);
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    ui.spinner(x, i.y);
    let text = match p.step {
        0 => "Windows asks you for an administrator".to_string(),
        1 if p.seconds == OPEN => "Do now what makes the PC slow. Press enter when it happened".into(),
        1 => "Use the PC as always, or leave it alone".into(),
        n => format!("Looking at {}", THINKING.get(n - 2).unwrap_or(&"")),
    };
    ui.text_in(x + 3, i.y, w.saturating_sub(3), &text, bold(t.bright));
    let part = ui.glide(app.part);
    ui.progress(x, i.y + 1, w, part, t.amber);
    ui.text_in(
        x,
        i.y + 2,
        w,
        if p.online {
            "It changes nothing. Only names and build numbers of modules go to Microsoft."
        } else {
            "It changes nothing, and nothing leaves this PC."
        },
        fg(t.soft),
    );

    let i = ui.panel(low, "STEPS", &if p.seen > 0 { count(p.seen as u64, "process") } else { String::new() });
    let watch = if p.deep {
        "every program, five times a second or more, and Windows' own events"
    } else {
        "every program, five times a second or more"
    };
    let list = [
        ("Ask", "Windows asks once for an administrator"),
        ("Watch", watch),
        ("Trace", "who ran which function, who woke whom, which file was read"),
        ("Survey", "tasks, services, startup, and what keeps the PC awake"),
        ("Follow", "each rhythm to a settings line, script line or function"),
    ];
    let gap = 1 + (i.height >= 12) as u16;
    for (k, (name, text)) in
        list.into_iter().enumerate().filter(|(k, _)| p.deep || !matches!(k, 0 | 2)).enumerate().map(|(n, (k, v))| ((n, k), v))
    {
        let (n, k) = k;
        let y = i.y + (gap - 1) + n as u16 * gap;
        if y >= i.bottom().saturating_sub(2) {
            break;
        }
        match k.cmp(&p.step) {
            std::cmp::Ordering::Less => drop(ui.text(i.x + 2, y, "✓", bold(t.green))),
            std::cmp::Ordering::Equal => ui.spinner(i.x + 1, y),
            _ => drop(ui.text(i.x + 2, y, "·", fg(t.faint))),
        }
        let st = if k == p.step { bold(t.bright) } else { fg(if k < p.step { t.soft } else { t.dim }) };
        ui.text(i.x + 5, y, name, st);
        ui.text_in(i.x + 13, y, i.width.saturating_sub(14), text, fg(if k == p.step { t.text } else { t.dim }));
    }
    let y = i.bottom() - 1;
    let x = if p.step == 1 { ui.button(i.x + 1, y, "enter  show what it has", true, Hit::Enter) } else { i.x + 1 };
    ui.button(x, y, "esc  drop it", false, Hit::Esc);
}

fn summary(ui: &mut Ui, r: Rect, rep: &Report) {
    let t = ui.t();
    let app = ui.app;
    let info =
        format!("{} · {} s{}", app.when(rep.at), dec(rep.recording.seconds as f64, 0), if rep.trace.is_some() { " · deep" } else { "" });
    let title = rep.app.as_ref().map_or("INVESTIGATION".into(), |a| format!("INVESTIGATION OF {}", a.to_uppercase()));
    let i = ui.panel(r, &title, &info);
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let mut y = i.y;
    for l in wrap(&rep.summary, w).iter().take(2) {
        ui.text(x, y, l, bold(t.bright));
        y += 1;
    }
    let all = rep.recording.total.wakes;
    if y + 1 >= i.bottom() || all <= 0.0 {
        return;
    }
    // Who wakes it, as one bar with its names below.
    let ink = [t.pink, t.amber, t.blue, t.green, t.soft];
    let (mut at, mut name) = (0.0f32, x);
    for c in 0..w {
        ui.text(x + c, y, "░", fg(t.faint));
    }
    for (k, (n, v)) in rep.wakers.iter().enumerate().take(ink.len()) {
        let from = (at * w as f32).round() as u16;
        at = (at + v / all).min(1.0);
        for c in from..(at * w as f32).round() as u16 {
            ui.text(x + c, y, "█", fg(ink[k]));
        }
        let text = format!("{n} {}%", dec((v / all * 100.0) as f64, 0));
        if name + width(&text) + 4 <= x + w {
            ui.text(name, y + 1, "■", fg(ink[k]));
            name = ui.text(name + 2, y + 1, &text, fg(t.text)) + 3;
        }
    }
}

fn ink(ui: &Ui, f: &Found) -> Color {
    let t = ui.t();
    match f.score {
        s if s >= 1.0 => t.pink,
        s if s >= 0.2 => t.amber,
        _ => t.soft,
    }
}

/// The end of a path says more than its start.
fn tail(s: &str, w: u16) -> String {
    let long = s.chars().count().saturating_sub(w as usize);
    if long > 0 { format!("…{}", s.chars().skip(long + 1).collect::<String>()) } else { s.into() }
}

fn list(ui: &mut Ui, r: Rect, rep: &Report) {
    let t = ui.t();
    let sel = ui.app.probe.sel;
    let i = ui.panel(r, "FINDINGS", &format!("{} of {} · by cost", sel + 1, rep.findings.len()));
    let room = (i.height / 2).max(1) as usize;
    let top = window(rep.findings.len(), sel, room);
    for (k, f) in rep.findings.iter().enumerate().skip(top).take(room) {
        let y = i.y + (k - top) as u16 * 2;
        let both = Rect { y, height: 2.min(i.bottom() - y), ..i };
        ui.hit(both, Hit::Row(k));
        let on = k == sel;
        if on {
            ui.select(both);
            for y in y..both.bottom() {
                ui.text(i.x, y, "▌", fg(t.accent));
            }
        }
        let c = ink(ui, f);
        ui.text(i.x + 2, y, "■", fg(c));
        ui.text_in(i.x + 4, y, i.width.saturating_sub(5), &f.title, if on { bold(t.bright) } else { fg(t.text) });
        if both.height > 1 {
            // The two costs that say most.
            let cost = f.cost.words().into_iter().take(2).collect::<Vec<_>>().join(" · ");
            let w = i.width.saturating_sub(5);
            let cost = if width(&cost) > w / 2 { f.cost.words().into_iter().next().unwrap_or_default() } else { cost };
            ui.right(i.right() - 1, y + 1, &cost, fg(c));
            ui.text(i.x + 4, y + 1, tail(&export::spot(f), w.saturating_sub(width(&cost) + 1)), fg(t.dim));
        }
    }
}

fn detail(ui: &mut Ui, r: Rect, f: &Found) {
    let (app, t) = (ui.app, ui.t());
    let c = ink(ui, f);
    let i = ui.panel_in(r, &f.title.to_uppercase(), "", t.border, bold(c), t.panel);
    let (x, w) = (i.x + 2, i.width.saturating_sub(4));
    let mut l: Vec<(String, Style, bool)> = Vec::new();
    let mut put = |s: &str, st: Style| l.extend(wrap(s, w).into_iter().map(|s| (s, st, false)));
    let head = bold(t.dim);
    let spot = export::spot(f);
    put(&spot, bold(t.bright));
    put(&export::cost(f), fg(c));
    put(" ", head);
    put(&f.explain, fg(t.text));
    if let Some(p) = &f.place {
        put(" ", head);
        put("WHERE", head);
        put(&p.reason, fg(t.soft));
        if !p.excerpt.is_empty() {
            let line = format!("{} │ {}", p.line.unwrap_or(0), p.excerpt.trim());
            l.push((super::ui::cut(&line, w), fg(t.bright), true));
        }
    }
    let mut put = |s: &str, st: Style| l.extend(wrap(s, w).into_iter().map(|s| (s, st, false)));
    put(" ", head);
    put(&format!("HOW TRIAGE KNOWS · {}", f.confidence.word()), head);
    f.chain.iter().for_each(|c| put(&format!("· {c}"), fg(t.soft)));
    if !f.others.is_empty() {
        put(" ", head);
        put("ALSO POSSIBLE", head);
        f.others.iter().for_each(|p| put(&format!("· {}: {}", p.label, p.reason), fg(t.soft)));
    }
    put(" ", head);
    put("WHAT HELPS", head);
    put(&f.help, fg(t.text));
    if let Some(s) = &f.saving {
        put(s, fg(t.green));
    }
    if let Some(e) = &f.edit {
        put(&format!("The fix writes {} → {} in line {}.", e.what.0, e.what.1, e.line), fg(t.green));
    }
    let room = i.height.saturating_sub(2) as usize;
    app.most.set(l.len().saturating_sub(room));
    let skip = app.scroll.min(app.most.get());
    for (y, (s, st, code)) in (i.y..).zip(l.iter().skip(skip).take(room)) {
        if *code {
            ui.tint(Rect { x: x - 1, y, width: w + 2, height: 1 }, t.surface);
        }
        ui.text(x, y, s, *st);
    }
    let y = i.bottom() - 1;
    let startup = app.facts.as_ref().map(|s| s.startup.as_slice()).unwrap_or_default();
    let mut at = x - 1;
    if f.edit.is_some() || f.task.is_some() || starter(f, startup).is_some() {
        at = ui.button(at, y, &format!("{}  preview the fix", app.keys.label(Action::Fix)), true, Hit::Do(Action::Fix));
    }
    for (k, what, hit) in [("r", "measure again", Hit::Other), ("x", "on the board", Hit::Beat)] {
        if at + width(what) + 4 < i.right() {
            let from = at;
            at = ui.key(at, y, k, t.soft) + 1;
            at = ui.text(at, y, what, fg(t.dim)) + 2;
            ui.hit(Rect { x: from, y, width: at - from, height: 1 }, hit);
        }
    }
    if l.len() > room && at + 11 < i.right() {
        ui.right(x + w, y, if skip + room < l.len() { "↓ page down" } else { "↑ page up" }, fg(t.dim));
    }
}

/// The finding that beats on the board, in the place of the legend.
pub fn legend(ui: &mut Ui, r: Rect) -> bool {
    let t = ui.t();
    let app = ui.app;
    let Some((f, lit, _)) = app.beat() else { return false };
    let i = ui.panel(r, "INVESTIGATION", "");
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    ui.text(x, i.y, "●", fg(mix(t.faint, t.accent, lit)));
    let rhythm = match f.cadence {
        Some(c) if c.period < 0.4 => format!("beats {}, too fast to show", c.text()),
        Some(c) => format!("beats {}", c.text()),
        None => "no steady rhythm".into(),
    };
    let text = wrap(&f.title, w).into_iter().map(|s| (s, bold(t.bright)));
    let text = text.chain(wrap(&export::cost(f), w).into_iter().map(|s| (s, fg(t.text))));
    ui.text_in(x + 2, i.y, w.saturating_sub(2), &rhythm, fg(t.accent));
    for (y, (s, st)) in (i.y + 1..i.bottom() - 1).zip(text) {
        ui.text(x, y, &s, st);
    }
    let end = ui.key(x, i.bottom() - 1, "esc", t.soft) + 1;
    let end = ui.text(end, i.bottom() - 1, "back to the list", fg(t.dim));
    ui.hit(Rect { x, y: i.bottom() - 1, width: end - x, height: 1 }, Hit::Esc);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::investigate::findings::tests::{beat, item, recording};
    use crate::core::settings::MockSystem;
    use crate::testutil::TempDir;

    fn found() -> (Report, Found) {
        let mut i = item("Bar", 2);
        (i.cpu, i.wakes, i.watts, i.beats) = (0.8, 1900.0, Some(0.4), vec![beat(2.0, 0.7)]);
        let recording = recording(vec![i]);
        let findings = findings::find(&recording, &Default::default(), None, false);
        let f = findings[0].clone();
        (Report { recording, findings, ..Default::default() }, f)
    }

    fn changes(r: &Remedies) -> Vec<(bool, String)> {
        let label = |w: &What| if let What::Set { change, .. } = w { change.setting.to_string() } else { "point".into() };
        r.0.iter().map(|x| (x.0, label(&x.1))).collect()
    }

    #[test]
    fn a_finding_gets_the_fixes_that_fit() {
        let (_, mut f) = found();
        let mut sys = MockSystem::default();
        let mut startup = crate::core::sample::typical().startup;
        startup.truncate(1);
        assert!(remedies(&f, &startup, &sys).0.is_empty(), "nothing fits");
        // The program starts with Windows.
        startup[0].command = format!("\"{}\" --quiet", f.exe);
        startup[0].on = true;
        assert_eq!(changes(&remedies(&f, &startup, &sys)).len(), 1 + startup[0].setting.needs_admin() as usize);
        // A line of its settings file comes first, and only that one is ticked.
        let t = TempDir::new();
        let file = t.path().join("bar.yaml");
        std::fs::write(&file, "every: 2000\n").unwrap();
        let old = "every: 2000".to_string();
        f.edit = Some(findings::Edit { file, line: 1, new: "every: 10000".into(), old, what: Default::default() });
        f.confidence = Confidence::Possible;
        let r = remedies(&f, &startup, &sys);
        assert!(r.0[0].0 && !r.0[1].0 && r.1.iter().any(|n| n.contains("possible, not certain")));
        // A scheduled task, which only an administrator can switch.
        f.edit = None;
        f.task = Some(r"\Vendor".into());
        assert!(remedies(&f, &[], &sys).0.is_empty(), "it is off already");
        sys.values.insert(Setting::Task { path: r"\Vendor".into() }, Value::Dword(1));
        assert_eq!(changes(&remedies(&f, &[], &sys)), [(true, r"task \Vendor".into()), (false, "point".into())]);
    }

    #[test]
    fn before_and_after_are_told_plainly() {
        let (old, f) = found();
        let mut new = old.clone();
        (new.recording.items[0].cpu, new.recording.items[0].wakes) = (0.2, 1850.0);
        new.findings[0].cadence = Some(beat(10.0, 0.7).cadence);
        let p = compare(&old, &f, &new).plain().join("\n");
        assert!(p.contains("0.8 → 0.2 % · 75% less") || p.contains("0.80 → 0.20 % · 75% less"), "{p}");
        assert!(p.contains("1,900 → 1,850 a minute · about the same") && p.contains("every 2.00 s ±0.02 → every 10.00 s"), "{p}");
        // Another rhythm of the same program is not the one that was changed.
        let mut other = new.findings[0].clone();
        (other.kind, other.thread, other.cadence) = (Kind::Leak, Some(77), Some(beat(5.0, 0.1).cadence));
        new.findings = vec![other];
        assert!(compare(&old, &f, &new).plain().join(" ").contains("not found any more"));
        new.recording.items.clear();
        assert!(compare(&old, &f, &new).plain().join(" ").contains("closed before"));
    }

    #[test]
    fn beats_never_flash_quickly() {
        assert_eq!(glow(0.1, 50), (1.0, None));
        for period in [0.4, 0.5, 2.0, 60.0] {
            let v: Vec<f32> = (0..(period * 2000.0) as u64).map(|t| glow(period, t).0).collect();
            let jumps = v.windows(2).filter(|w| w[1] - w[0] > 0.5).count();
            assert_eq!(jumps, 1, "one new beat in two rounds of {period} s");
        }
    }
}
