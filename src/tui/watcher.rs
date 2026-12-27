//! The watcher's window: whether it runs, what it saw and did, and what it may do.

use super::app::{App, SETTINGS, sentence};
use super::modal::{Confirm, Modal, Preview, Then, What};
use super::page::{Go, Ink, Line, Page};
use super::widget;
use crate::core::fmt::count;
use crate::core::model::{Area, checks};
use crate::core::settings::{RealSystem, System};
use crate::core::watch::control::{self, Life};
use crate::core::watch::live;
use crate::core::watch::store::{self, Act, Alert, Say};
use crate::core::watch::{Mode, Rule, chosen, engine, mode, since, whole};
use std::sync::Arc;

/// What the page says besides the settings. Read on another thread.
pub struct Facts {
    pub life: Life,
    pub started: i64,
    pub beat: i64,
    /// The program the task at sign-in starts, when it is not this one.
    pub other: Option<String>,
    pub alerts: Vec<Alert>,
    pub answers: store::Answers,
    /// The PC in one line, then the programs that use most.
    pub readings: Vec<String>,
}

fn read(paths: &crate::core::paths::Paths, cfg: &crate::core::config::Config) -> Facts {
    let b = store::beat(paths).unwrap_or_default();
    let me = std::env::current_exe().unwrap_or_default().display().to_string();
    let life = control::life(paths, cfg);
    let other = if life == Life::Off { None } else { control::task_program().filter(|p| !p.eq_ignore_ascii_case(&me)) };
    let readings = if life == Life::Running { live::readings(paths) } else { vec![] };
    Facts { readings, life, started: b.started, beat: b.time, other, alerts: store::alerts(paths), answers: store::answers(paths) }
}

/// Lines of the page for a made-up or real watcher.
pub fn page(cfg: &crate::core::config::Config, f: &Facts, now: i64) -> Page {
    let fact = |a: &str, b: String, i: Ink, go| Line::Fact(a.into(), b, i, go);
    let (text, ink) = match f.life {
        Life::Off => ("Off. Nothing of Triage runs in the background".to_string(), Ink::Dim),
        Life::Running => (format!("Running, started {}", since(f.started, now)), Ink::Good),
        Life::Stuck => (format!("It gives no sign of life since {}. Press s to start it again", since(f.beat, now)), Ink::Bad),
        Life::Crashed => (format!("It stopped by itself after {}. Press s to start it again", since(f.beat, now)), Ink::Bad),
        Life::Waiting => ("On, but not running. It starts when you sign in, or now with s".into(), Ink::Warn),
    };
    let mut l = vec![fact("Now", text, ink, None), fact("It may", sentence(whole(cfg).words()), Ink::Plain, Some(Go::Watcher))];
    if whole(cfg) == Mode::Fix && !Rule::ALL.iter().any(|r| mode(cfg, *r) == Mode::Fix) {
        let text = "Every rule below only tells so far. Press enter on one that may fix, until it says \"tell me and fix\"";
        l.push(fact("But", text.into(), Ink::Warn, Some(Go::Rule(Rule::Refresh))));
    }
    if let Some(p) = &f.other {
        l.push(fact("Task", format!("It starts another copy: {p}. Press s to use this one"), Ink::Warn, None));
    }
    if f.answers.paused > now {
        l.push(fact("Paused", format!("for {} more", count(((f.answers.paused - now) as u64).div_ceil(60), "minute")), Ink::Warn, None));
    }
    if !f.readings.is_empty() {
        l.extend([Line::Gap, Line::Head("RIGHT NOW".into())]);
        l.extend(f.readings.iter().map(|r| Line::Text(r.clone(), Ink::Plain)));
    }
    l.extend([Line::Gap, Line::Head("LATELY".into())]);
    let lately: Vec<&Alert> = f.alerts.iter().rev().filter(|a| a.rule.is_some()).take(8).collect();
    for a in &lately {
        let done = if a.fixed.is_some() { " · fixed by the watcher" } else { "" };
        l.push(fact(&since(a.time, now), format!("{}{done}", a.title), Ink::Plain, Some(Go::Alert(a.id().into()))));
    }
    if lately.is_empty() {
        l.push(Line::Text("Nothing in the last 30 days".into(), Ink::Dim));
    }
    l.extend([Line::Gap, Line::Head("WHAT IT LOOKS FOR".into())]);
    for r in Rule::ALL {
        let m = if r.can_fix() { chosen(cfg, r) } else { chosen(cfg, r).min(Mode::Tell) };
        let ink = [Ink::Dim, Ink::Plain, Ink::Good][m as usize];
        // The switch for all of it has the last word.
        let idle = if m == Mode::Fix && whole(cfg) == Mode::Tell { " (but the watcher only tells)" } else { "" };
        l.push(fact(r.name(), format!("{}{idle}: {}", m.words(), r.about()), ink, Some(Go::Rule(r))));
    }
    if !f.answers.pins.is_empty() {
        l.extend([Line::Gap, Line::Head("PINNED IN INVESTIGATE".into())]);
        l.extend(f.answers.pins.iter().map(|p| fact(&p.program, p.title.clone(), Ink::Plain, Some(Go::Unpin(p.program.clone())))));
    }
    if !f.answers.never.is_empty() {
        l.extend([Line::Gap, Line::Head("NEVER MENTIONED AGAIN".into())]);
        l.extend(f.answers.never.iter().map(|(r, k)| fact(r.name(), k.clone(), Ink::Dim, Some(Go::Again(*r)))));
    }
    let mut p = Page::new("THE WATCHER", "the part that watches in the background", l);
    if whole(cfg) != Mode::Off {
        p.keys.push(('s', "start again", Arc::new(|a| a.ask_watcher(whole(&a.cfg)))));
        p.keys.push(('p', "pause 1 hour", Arc::new(|a| a.answer_watcher(Say::Pause(a.clock + 3600), "Quiet for an hour"))));
    } else {
        p.keys.push(('s', "turn it on", Arc::new(|a| a.ask_watcher(Mode::Tell))));
    }
    p
}

/// One alert, with what happened before it and what can be done.
pub fn alert_page(a: &Alert, app: &App) -> Page {
    let mut l = vec![
        Line::Fact("When".into(), format!("{} ({})", since(a.time, app.clock), app.time(a.time)), Ink::Plain, None),
        Line::Fact("What".into(), a.text.clone(), Ink::Plain, None),
    ];
    if let Some(c) = a.rule.and_then(Rule::check) {
        l.push(Line::Fact("Doctor".into(), "The check that explains it".into(), Ink::Plain, Some(Go::Check(c))));
    }
    l.extend([Line::Gap, Line::Head("THE 30 SECONDS BEFORE".into())]);
    l.extend(a.before.iter().map(|b| Line::Text(b.clone(), Ink::Plain)));
    if a.before.is_empty() {
        l.push(Line::Text("Nothing was measured".into(), Ink::Dim));
    }
    let mut p = Page::new(a.title.to_uppercase(), "", l);
    for (act, _) in &a.links {
        let a = a.clone();
        let (key, word): (char, &'static str) = match act {
            Act::Open => continue,
            Act::Fix => ('f', "preview the fix"),
            Act::Ignore => ('i', "ignore"),
            Act::Never => ('n', "never again"),
            Act::Undo => ('u', "undo"),
        };
        let act = *act;
        p.keys.push((key, word, Arc::new(move |app| app.do_alert(&a, act))));
    }
    p
}

impl App {
    pub fn show_watcher(&mut self) {
        let (paths, cfg, now) = (self.paths.clone(), self.cfg.clone(), self.clock);
        self.make_page(move || Ok(page(&cfg, &read(&paths, &cfg), now)));
    }

    /// Opens the alert behind an id, at the question the user chose in the notification.
    pub fn show_alert(&mut self, id: &str) {
        match store::look_up(&self.paths, &format!("{}:{id}", control::SCHEME)) {
            Some((a, Act::Fix)) => self.do_alert(&a, Act::Fix),
            // The message that stands for several leads to all of them.
            Some((a, _)) if a.rule.is_none() => self.show_watcher(),
            Some((a, _)) => self.open(Modal::Page(Box::new(alert_page(&a, self)))),
            None => self.say("This alert is not in the list any more"),
        }
    }

    pub fn do_alert(&mut self, a: &Alert, act: Act) {
        match act {
            Act::Open => self.show_alert(a.id()),
            Act::Fix => match engine::preview(a, &self.cfg, &|s| RealSystem.read(s)) {
                Ok((title, change)) => {
                    let area = checks().iter().map(|c| c.info()).find(|i| Some(i.id) == a.rule.and_then(Rule::check));
                    let area = area.map_or(Area::Windows, |i| i.area);
                    let rows = vec![(true, What::Set { title, area, change, note: String::new() })];
                    self.open(Modal::Preview(Preview { title: "FIX WHAT THE WATCHER FOUND".into(), rows, ..Default::default() }));
                }
                Err(e) => self.say(sentence(&e)),
            },
            Act::Ignore | Act::Never => match engine::answer(&self.paths, a, act) {
                Ok(t) => self.say(t),
                Err(e) => self.say(sentence(&e)),
            },
            Act::Undo => match a.fixed {
                // The file of alerts only names a change. It has to be one of the watcher's.
                Some(id) if self.log.get(id).is_some_and(|r| r.by_watcher()) => self.start_undo(vec![id]),
                Some(_) => self.say("This change is not in the list any more"),
                None => self.say("Nothing was changed"),
            },
        }
    }

    fn answer_watcher(&mut self, s: Say, done: &str) {
        match store::answer(&self.paths, s) {
            Ok(()) => self.say(done),
            Err(e) => self.say(sentence(&e)),
        }
    }

    /// Enter on a line of the page.
    pub fn watcher_go(&mut self, go: Go) {
        match go {
            Go::Watcher => {
                self.go(SETTINGS);
                self.sel[SETTINGS] = super::screens::settings::options().iter().position(|o| o.key == ("watcher", "mode")).unwrap_or(0);
                return;
            }
            Go::Alert(id) => return self.show_alert(&id),
            Go::Rule(r) => {
                let most = if r.can_fix() { 3 } else { 2 };
                let m = Mode::NAMES[(chosen(&self.cfg, r) as usize + 1) % most];
                self.set_rule(r, m);
            }
            Go::Unpin(p) => self.answer_watcher(Say::Unpin(p), "Not pinned any more"),
            Go::Again(r) => self.answer_watcher(Say::Again(r), "The watcher tells about these again"),
            _ => {}
        }
        self.show_watcher();
    }

    fn set_rule(&mut self, r: Rule, m: &str) {
        self.set_config("watcher.rules", r.id(), m);
        if m == "fix" && whole(&self.cfg) != Mode::Fix {
            self.say("It fixes this only when the watcher is set to \"tell me and fix\"");
        }
    }

    /// Nothing starts in the background before the user has read what that means.
    pub fn ask_watcher(&mut self, m: Mode) {
        if m == Mode::Off {
            return self.confirmed(Then::Watcher(m));
        }
        let mut lines = vec![
            "A small part of Triage then runs in the background, from now on and after every sign-in.".to_string(),
            "It runs as you, without administrator rights, sends nothing anywhere, and writes only to Triage's data folder.".into(),
            "Windows gets a task, a name for the notifications and an entry for their buttons. \"Off\" removes all three.".into(),
        ];
        lines.push(
            match m {
                Mode::Fix => "It tells you what it finds. It fixes only the kinds you set to \"fix\" in its window (W), each with undo.",
                _ => "It tells you what it finds, and changes nothing.",
            }
            .into(),
        );
        let title = "TURN THE WATCHER ON?".into();
        self.open(Modal::Confirm(Confirm { title, lines, yes: "turn it on", then: Then::Watcher(m), other: None }));
    }

    pub fn start_watcher(&mut self, m: Mode) {
        self.say(if m == Mode::Off { "Turning the watcher off" } else { "Starting the watcher" });
        let paths = self.paths.clone();
        self.spawn(move |tx| {
            let r = control::on(&mut control::RealDesk(&paths), &paths, m);
            let _ = tx.send(super::app::Msg::Watcher(m, r));
        });
    }

    pub fn watcher_done(&mut self, m: Mode, r: Result<(), String>) {
        self.reload_config();
        match r {
            Ok(()) if m == Mode::Off => self.say("The watcher is off. Nothing of Triage runs in the background"),
            Ok(()) => self.say("The watcher is on. Press W to see what it does"),
            Err(e) => self.say(format!("The watcher could not be changed: {e}")),
        }
    }

    /// Medi on the desktop. The setting counts, and he follows it at once.
    pub fn toggle_widget(&mut self) {
        let on = !self.cfg.widget.on;
        self.set_config("widget", "on", on);
        if self.cfg.widget.on != on {
            // Nothing was saved, and the reason is on the screen.
            return;
        }
        if !on {
            widget::ask_to_stop(&self.paths);
            return self.say("Medi leaves the desktop");
        }
        match widget::start(&self.paths) {
            Ok(()) => self.say("Medi is on your desktop, below your windows. Drag him where you like"),
            Err(e) => self.say(e),
        }
    }

    /// Said once at the start, when the watcher should run and does not.
    pub fn check_watcher(&mut self) {
        // Without the watcher nothing starts him at sign-in.
        if self.cfg.widget.on {
            let _ = widget::start(&self.paths);
        }
        if whole(&self.cfg) != Mode::Off && matches!(control::life(&self.paths, &self.cfg), Life::Crashed | Life::Stuck) {
            self.say("The watcher stopped by itself: press W");
        }
    }

    /// "Tell me if this comes back" for the selected finding of an investigation.
    pub fn pin_found(&mut self) {
        let Some(f) = self.probe.found() else { return };
        let (cpu, disk) = (f.cost.cpu, f.cost.disk);
        if f.exe.is_empty() || cpu < 0.1 && disk < 50.0 {
            return self.say("This one costs too little for the watcher to see it again");
        }
        let program = crate::core::prelude::file_name(&f.exe).to_string();
        let pin = store::Pin { program, title: f.title.clone(), cpu, disk };
        let off = whole(&self.cfg) == Mode::Off;
        let text = if off { "Pinned, but the watcher is off: press W" } else { "Pinned. The watcher tells you if this comes back" };
        self.answer_watcher(Say::Pin(pin), text);
    }
}
