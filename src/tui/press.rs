//! The folder press: big folders nobody uses, and what compressing them would free.

use super::app::{App, DAY, JobKind, Msg};
use super::fx::{Smooth, mix};
use super::modal::{Confirm, Modal, Then};
use super::pixel::dot;
use super::screens::rows;
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::core::changes::Kind;
use crate::core::fmt::{ago, count, size};
use crate::core::ops;
use crate::core::scan::Control;
use crate::core::shrink::{self, Look};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::path::PathBuf;

/// The steps for how long a folder must be untouched.
const DAYS: [u32; 6] = [14, 30, 60, 90, 180, 365];
/// How often Triage looks by itself, and how often it notes which programs run.
const WEEK: i64 = 7 * DAY;
const NOTE_MS: u64 = 600_000;
/// Less than this is not worth a question.
const WORTH: u64 = 500 << 20;

#[derive(Default)]
pub struct View {
    pub open: bool,
    pub look: Option<Look>,
    /// A search is running: where it is, and whether the user started it.
    looking: Option<(&'static Control, String, bool)>,
    part: Smooth,
    /// Folders the user took out of the choice.
    off: HashSet<PathBuf>,
    sel: usize,
    /// The search that Triage starts by itself ran since the start.
    auto: bool,
    /// Its result waits for a quiet moment.
    pub ask: bool,
    noted: Option<u64>,
}

impl App {
    fn pressing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Shrink)
    }

    pub fn open_press(&mut self) {
        self.go(self.tab);
        (self.press.open, self.tab_at) = (true, self.now);
        if self.press.look.is_none() {
            self.press.look = Look::load(&self.paths);
        }
    }

    /// Looks for folders in the background. Changes nothing.
    fn look_for_folders(&mut self, asked: bool) {
        if self.press.looking.is_some() {
            return;
        }
        if self.cfg.broken {
            return self.say("config.toml has a mistake, so your protected folders are unknown. Repair it first");
        }
        let ctl = Control::new();
        self.press.looking = Some((ctl, "your drives".into(), asked));
        self.press.part.jump(0.0);
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            if !asked {
                crate::win::press::stay_back();
            }
            shrink::note_running(&paths, crate::win::now());
            let guard = crate::cleaner::guard(&cfg, &paths);
            let mut last = std::time::Instant::now();
            let l = shrink::look(
                &guard,
                &shrink::roots(),
                &cfg.shrink.never(),
                &shrink::signs(&paths),
                cfg.shrink.days,
                ctl,
                &mut |d, part| {
                    if last.elapsed().as_millis() > 60 {
                        last = std::time::Instant::now();
                        let _ = tx.send(Msg::Looking(d.display().to_string(), part));
                    }
                },
            );
            let _ = tx.send(Msg::Looked((!ctl.cancelled()).then(|| Box::new(l))));
        });
    }

    pub fn looking(&mut self, at: String, part: f32) {
        if let Some(l) = &mut self.press.looking {
            l.1 = at;
            self.press.part.set(part, self.now);
        }
    }

    pub fn looked(&mut self, l: Option<Box<Look>>) {
        let asked = self.press.looking.take().is_none_or(|l| l.2);
        let Some(l) = l else { return self.say("Stopped looking for folders") };
        let saved = l.save(&self.paths);
        self.press.ask = !asked && l.total() >= WORTH;
        if asked {
            self.say(match (l.folders.len(), saved) {
                (_, Err(e)) => e,
                (0, _) => format!("No big folder was left untouched for {} days", l.days),
                (n, _) => format!("{} nobody uses · about {} to gain", count(n as u64, "folder"), size(l.total())),
            });
        }
        self.press.look = Some(*l);
        self.press.off.clear();
        self.press.sel = 0;
    }

    /// What Triage does by itself: noting which programs run, a search once a week, and the question.
    pub fn tick_press(&mut self, quiet: bool) {
        if self.tx.is_none() {
            return;
        }
        if self.press.noted.is_none_or(|t| self.now >= t + NOTE_MS) {
            self.press.noted = Some(self.now);
            let paths = self.paths.clone();
            self.spawn(move |_| shrink::note_running(&paths, crate::win::now()));
        }
        if !quiet || !self.cfg.shrink.ask || self.cfg.broken || self.scan.is_none() || self.press.open || self.tune.open {
            return;
        }
        if self.press.ask {
            self.press.ask = false;
            self.ask_press();
        } else if !self.press.auto {
            self.press.auto = true;
            self.press.look = Look::load(&self.paths);
            if self.press.look.as_ref().is_none_or(|l| self.clock >= l.time + WEEK) {
                self.look_for_folders(false);
            }
        }
    }

    /// The question. Nothing is compressed without a yes.
    pub fn ask_press(&mut self) {
        let Some(l) = self.press.look.as_ref().filter(|l| !l.folders.is_empty()) else { return };
        let n = l.folders.len();
        let mut lines = vec![format!(
            "{} not used for {} days or more. Compressing {} frees about {}:",
            if n == 1 { "One big folder was".into() } else { format!("{n} big folders were") },
            l.days,
            if n == 1 { "it" } else { "them" },
            size(l.total())
        )];
        let one = |f: &shrink::Folder| format!("  {} · last used {} · about {}", f.name(), ago(f.used, self.clock), size(f.save));
        lines.extend(l.folders.iter().take(5).map(one));
        if n > 5 {
            lines.push(format!("  and {} more", n - 5));
        }
        lines.push(
            "Everything in them works as before, and undo (u) unpacks them. Triage asks once a week at most. Settings turns it off.".into(),
        );
        self.open(Modal::Confirm(Confirm {
            title: "COMPRESS WHAT YOU DO NOT USE?".into(),
            lines,
            yes: "compress",
            then: Then::Press,
            other: Some(("show me", Then::ShowPress)),
        }));
    }

    pub fn start_press(&mut self) {
        let Some(l) = &self.press.look else { return };
        let packs: Vec<_> = l.folders.iter().filter(|f| !self.press.off.contains(&f.path)).map(|f| (f.path.clone(), f.fit)).collect();
        if packs.is_empty() {
            return self.say("No folder is chosen. Space chooses one");
        }
        self.start_apply(ops::Job { packs, ..Default::default() }, false);
    }

    /// Takes what was compressed after change `before` off the list.
    pub fn pressed(&mut self, before: u32) {
        let new = |r: &&crate::core::changes::Record| r.id > before;
        let done: Vec<_> = self
            .log
            .changes()
            .iter()
            .map(|c| c.0)
            .filter(new)
            .filter_map(|r| if let Kind::Packed { dir, .. } = &r.kind { Some(dir.clone()) } else { None })
            .collect();
        if let Some(l) = &mut self.press.look {
            l.folders.retain(|f| !done.contains(&f.path));
            let _ = l.save(&self.paths);
        }
        self.press.sel = 0;
    }

    /// Keys of this screen. Whether it was one of them.
    pub fn press_key(&mut self, k: &KeyEvent) -> bool {
        if !self.press.open || self.panel.0 {
            return false;
        }
        let n = self.press.look.as_ref().map_or(0, |l| l.folders.len());
        let sel = self.press.sel.min(n.saturating_sub(1));
        let idle = self.job.is_none() && self.press.looking.is_none();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.press.sel = sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.press.sel = (sel + 1).min(n.saturating_sub(1)),
            _ if self.held => {}
            KeyCode::Esc => match &self.press.looking {
                Some(l) => l.0.cancel.store(true, std::sync::atomic::Ordering::Relaxed),
                None if self.pressing() => self.open(Modal::Confirm(Confirm {
                    title: "STOP COMPRESSING?".into(),
                    lines: vec![
                        "What is compressed so far stays that way and works. Undo (u) unpacks it. The file at hand is finished first."
                            .into(),
                    ],
                    yes: "stop",
                    then: Then::Stop,
                    other: None,
                })),
                None => self.press.open = false,
            },
            KeyCode::Char(' ') if n > 0 && idle => self.press_toggle(sel),
            KeyCode::Char('a') if n > 0 && idle => {
                let all: Vec<_> = self.press.look.iter().flat_map(|l| &l.folders).map(|f| f.path.clone()).collect();
                if self.press.off.is_empty() { self.press.off.extend(all) } else { self.press.off.clear() }
            }
            KeyCode::Enter if !idle => {}
            KeyCode::Enter if n == 0 => self.look_for_folders(true),
            KeyCode::Enter => self.confirm_press(),
            KeyCode::Char('r') if idle => self.look_for_folders(true),
            KeyCode::Char('n') if n > 0 && idle => self.never_press(sel),
            KeyCode::Char('s') if idle => {
                let to = if self.cfg.shrink.strong() { "balanced" } else { "strong" };
                self.set_config("shrink", "strength", to);
                self.say(if self.cfg.shrink.strong() {
                    "Strong: smaller, but a program in it starts a bit slower"
                } else {
                    "Balanced: hardly any difference when files are read"
                });
            }
            KeyCode::Left | KeyCode::Right if idle => {
                let at = DAYS.iter().position(|d| *d >= self.cfg.shrink.days).unwrap_or(DAYS.len() - 1);
                let to = if k.code == KeyCode::Left { at.saturating_sub(1) } else { (at + 1).min(DAYS.len() - 1) };
                self.set_config("shrink", "days", DAYS[to] as i64);
                self.say(format!("Untouched for {} days. Press r to look again", self.cfg.shrink.days));
            }
            _ => return self.view_key(k),
        }
        true
    }

    fn press_toggle(&mut self, i: usize) {
        let Some(p) = self.press.look.as_ref().and_then(|l| l.folders.get(i)).map(|f| f.path.clone()) else { return };
        if !self.press.off.remove(&p) {
            self.press.off.insert(p);
        }
    }

    pub fn press_click(&mut self, i: u16) {
        if self.job.is_none() && self.press.looking.is_none() {
            self.press.sel = i as usize;
            self.press_toggle(i as usize);
        }
    }

    pub fn press_scroll(&mut self, d: i32) {
        let n = self.press.look.as_ref().map_or(0, |l| l.folders.len());
        self.press.sel = (self.press.sel as i32 + d).clamp(0, n.saturating_sub(1) as i32) as usize;
    }

    fn chosen(&self) -> (usize, u64, u64) {
        let list = self.press.look.iter().flat_map(|l| &l.folders).filter(|f| !self.press.off.contains(&f.path));
        list.fold((0, 0, 0), |s, f| (s.0 + 1, s.1 + f.bytes, s.2 + f.save))
    }

    fn confirm_press(&mut self) {
        let (n, bytes, save) = self.chosen();
        if n == 0 {
            return self.say("No folder is chosen. Space chooses one");
        }
        let how = if self.cfg.shrink.strong() { "strong: smaller, but slower to read" } else { "balanced: hardly slower to read" };
        self.open(Modal::Confirm(Confirm {
            title: format!("COMPRESS {}?", count(n as u64, "FOLDER").to_uppercase()),
            lines: vec![
                format!("{} become about {}. Strength {how}.", size(bytes), size(bytes.saturating_sub(save))),
                "The files keep their names, dates and contents, and programs run as before. Undo (u) unpacks them.".into(),
                "An update of a program stores its new files the normal way again.".into(),
            ],
            yes: "compress",
            then: Then::Press,
            other: None,
        }));
    }

    fn never_press(&mut self, i: usize) {
        let Some(f) = self.press.look.as_ref().and_then(|l| l.folders.get(i)).cloned() else { return };
        let mut never = self.cfg.shrink.never.clone();
        never.push(f.path.display().to_string());
        self.set_config("shrink", "never", never.clone());
        if self.cfg.shrink.never != never {
            return;
        }
        if let Some(l) = &mut self.press.look {
            l.folders.remove(i);
            let _ = l.save(&self.paths);
        }
        self.say(format!("Triage leaves {} alone from now on", f.name()));
    }

    pub fn press_busy(&self) -> bool {
        self.press.looking.is_some() || self.pressing()
    }
}

/// Two jaws that squeeze a block, drawn in half cells. `shut` from 0 to 1.
fn jaws(ui: &mut Ui, r: Rect, shut: f32) {
    let t = ui.t();
    let (w, h) = (r.width, r.height * 2);
    let deep = 3 + ((w / 2 - 8) as f32 * shut) as u16;
    for y in 0..h {
        for x in 0..w {
            let side = x.min(w - 1 - x);
            let edge = y == 0 || y == h - 1;
            let c = if side < deep {
                // Warning stripes on the face, a plain arm behind it.
                match side + 3 >= deep {
                    true => Some(if (x + y) / 2 % 2 == 0 { t.amber } else { t.ink }),
                    false => (y == h / 2 || y + 1 == h / 2).then_some(t.faint),
                }
            } else if edge {
                None
            } else {
                // The tighter, the brighter.
                let grain = (x as u32 * 7 + y as u32 * 13) % 5;
                Some(mix(mix(t.surface, t.accent, 0.35 + 0.12 * grain as f32), t.bright, shut * 0.35))
            };
            if let Some(c) = c {
                dot(ui.buf, r.x + x, r.y * 2 + y, c);
            }
        }
    }
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let (app, t) = (ui.app, ui.t());
    let days = app.cfg.shrink.days;
    let (top, rest) = rows(r, 8, 0);
    let info = format!("untouched for {days} days · {}", if app.cfg.shrink.strong() { "strong" } else { "balanced" });
    let i = ui.panel(top, "FOLDER PRESS", &info);
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let (n, bytes, save) = app.chosen();
    let running = app.job.as_ref().filter(|_| app.pressing());
    let art = 34;
    let left = w - art - 2;
    let beat = 1400;
    let shut = match running {
        // Squeezes and lets go, faster on the way in.
        Some(_) if !app.still() => {
            ui.animate();
            let p = (app.now % beat) as f32 / beat as f32;
            if p < 0.35 { super::fx::ease(p / 0.35) } else { 1.0 - super::fx::ease((p - 0.35) / 0.65) }
        }
        Some(_) => 1.0,
        None => 0.0,
    };
    jaws(ui, Rect { x: x + w - art, y: i.y, width: art, height: 4 }, shut);
    if let Some(j) = running {
        ui.text_in(x, i.y, left, "COMPRESSING", bold(t.bright));
        ui.text_in(x, i.y + 1, left, &j.stage, fg(t.soft));
        let part = ui.glide(app.part);
        ui.bar(x, i.y + 3, left.min(50), part, t.accent);
        let freed: u64 = j.done.iter().map(|o| o.bytes).sum();
        ui.text_in(
            x,
            i.y + 5,
            w,
            &format!("{:.0}%  ·  {} of {}  ·  {} freed so far", j.part * 100.0, j.done.len(), j.steps, size(freed)),
            fg(t.soft),
        );
    } else if let Some((_, at, _)) = &app.press.looking {
        ui.text_in(x, i.y, left, "LOOKING AT YOUR FOLDERS", bold(t.bright));
        ui.text_in(x, i.y + 1, left, at, fg(t.dim));
        let part = ui.glide(app.press.part);
        ui.bar(x, i.y + 3, left.min(50), part, t.amber);
        ui.text_in(x, i.y + 5, w, "Nothing changes. Dates and samples only, and no file counts as opened by this.", fg(t.dim));
    } else if n > 0 {
        let (v, unit) = crate::core::fmt::split(save);
        let e = ui.big(x, i.y, &v, t.green);
        ui.text(e + 1, i.y + 2, unit, bold(t.green));
        ui.text_in(e + 5, i.y + 2, (x + left).saturating_sub(e + 5), "to gain, about", fg(t.dim));
        let bar = left.saturating_sub(18).min(40);
        let part = bytes.saturating_sub(save) as f32 / bytes.max(1) as f32;
        for (k, (name, part, size_, ink)) in
            [("now", 1.0, bytes, t.amber), ("after", part, bytes.saturating_sub(save), t.green)].into_iter().enumerate()
        {
            let y = i.y + 4 + k as u16;
            ui.text(x, y, name, fg(t.dim));
            ui.bar(x + 6, y, bar, part, ink);
            ui.text(x + 7 + bar, y, size(size_), fg(t.text));
        }
    } else {
        ui.text_in(x, i.y, left, "SQUEEZES FOLDERS YOU DO NOT USE", bold(t.bright));
        for (k, l) in wrap("Windows can store program files compressed. They open and run as before and take less room.", left)
            .iter()
            .take(3)
            .enumerate()
        {
            ui.text(x, i.y + 1 + k as u16, l, fg(t.soft));
        }
        ui.text_in(x, i.y + 5, w, "Triage finds big folders untouched for a while. You choose, and undo unpacks them.", fg(t.dim));
    }
    list(ui, rest, wide);
}

fn list(ui: &mut Ui, r: Rect, wide: bool) {
    let (app, t) = (ui.app, ui.t());
    let packed: Vec<u64> = app
        .log
        .changes()
        .iter()
        .filter(|c| c.1 == crate::core::changes::State::Active)
        .filter_map(|c| if let Kind::Packed { bytes, .. } = c.0.kind { Some(bytes) } else { None })
        .collect();
    let so_far = if packed.is_empty() {
        app.press.look.as_ref().map_or(String::new(), |l| format!("looked {}", ago(l.time, app.clock)))
    } else {
        format!("{} compressed · {} saved so far", count(packed.len() as u64, "folder"), size(packed.iter().sum()))
    };
    let i = ui.panel(r, "NOBODY USES THESE", &so_far);
    let folders = app.press.look.as_ref().map_or(&[][..], |l| &l.folders);
    let (x, end, by) = (i.x + 1, i.right() - 1, i.bottom() - 1);
    let busy = app.press_busy();
    if folders.is_empty() {
        let (a, b) = match &app.press.look {
            _ if app.press.looking.is_some() => ("Folders show up here when the search is done".into(), String::new()),
            Some(l) if l.denied > 0 => (
                format!("Every big folder was used in the last {} days", l.days),
                format!("{} more can only be changed by an administrator, so Triage leaves them", count(l.denied as u64, "folder")),
            ),
            Some(l) => {
                (format!("Every big folder was used in the last {} days", l.days), "Arrow keys change how long untouched means".into())
            }
            None => ("Triage has not looked yet".into(), "It takes from a few seconds to some minutes".into()),
        };
        ui.center(i, i.y + i.height / 3, &a, fg(t.text));
        ui.center(i, i.y + i.height / 3 + 1, &b, fg(t.dim));
        if !busy {
            ui.button(x, by, "enter  LOOK NOW", true, Hit::Enter);
        }
        return;
    }
    let body = Rect { height: i.height.saturating_sub(4), ..i };
    let (when, big) = (end - 22, end - 11);
    ui.text(x + 4, i.y, "folder", fg(t.dim));
    ui.right(when, i.y, "last used", fg(t.dim));
    ui.right(big, i.y, "size", fg(t.dim));
    ui.right(end, i.y, "to gain", fg(t.dim));
    let sel = app.press.sel.min(folders.len() - 1);
    let top = window(folders.len(), sel, body.height as usize);
    let most = folders.iter().map(|f| f.save).max().unwrap_or(1).max(1);
    for (k, f) in folders.iter().enumerate().skip(top).take(body.height as usize) {
        let line = Rect { y: body.y + 1 + (k - top) as u16, height: 1, ..body };
        let y = line.y;
        ui.hit(line, Hit::View(k as u16));
        if k == sel {
            ui.select(line);
            ui.text(i.x, y, "▌", fg(t.accent));
        }
        let on = !app.press.off.contains(&f.path);
        ui.text(x, y, "[ ]", fg(t.dim));
        ui.text(x + 1, y, if on { "■" } else { " " }, fg(t.accent));
        let ink = if on { t.text } else { t.dim };
        let bar = if wide { 18 } else { 0 };
        let ago = ago(f.used, app.clock);
        let room = (when - 14).saturating_sub(x + 5 + bar);
        ui.text_in(x + 4, y, room, &f.name(), if k == sel { bold(t.bright) } else { fg(ink) });
        if wide {
            ui.bar(when - 14 - bar, y, bar - 3, f.save as f32 / most as f32, if on { t.green } else { t.faint });
        }
        ui.right(when, y, ago, fg(ink));
        ui.right(big, y, size(f.bytes), fg(ink));
        ui.right(end, y, size(f.save), if on { bold(t.green) } else { fg(t.dim) });
    }
    ui.text_in(x, by - 1, end - x, &folders[sel].path.display().to_string(), fg(t.dim));
    if !busy {
        let n = app.chosen().0;
        let label = format!("enter  COMPRESS {n}");
        let e = ui.button(x, by, &label, true, Hit::Enter);
        let note = format!("untouched for {} days or more", app.press.look.as_ref().map_or(0, |l| l.days));
        if end > e + 2 + width(&note) {
            ui.text(e + 1, by, note, fg(t.dim));
        }
    }
}
