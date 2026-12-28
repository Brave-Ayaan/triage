//! Windows on top of a screen: the fix preview, changes and undo, help, export, questions.

use super::app::{App, sentence};
use super::keys::{Action, FIXED, KEYS};
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::cleaner::{self, Item, Method};
use crate::core::changes::State;
use crate::core::fmt::{count, size};
use crate::core::model::{Area, Change, Finding, Fix};
use crate::core::ops;
use crate::core::report;
use crate::win::{locale, shell};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Color;

pub enum Modal {
    Preview(Preview),
    /// The files of the selected line of a preview, and the first one shown.
    Files(Box<Preview>, usize),
    /// The selected row.
    Changes(usize),
    /// The first line shown.
    Help(usize),
    Confirm(Confirm),
    Info(String, Vec<String>),
    Export {
        html: bool,
        redact: bool,
        /// For the investigation: with the lines of files it found, or without.
        lines: Option<bool>,
    },
    Welcome,
    /// The selected theme, shown at once and saved with enter.
    Themes(usize),
    /// The selected layout, shown at once and saved with enter.
    Layouts(usize),
    /// A panel to add while they are arranged.
    Widgets(usize),
    /// The widgets on the desktop. The first row is all of them.
    Gadgets(usize),
    Page(Box<super::page::Page>),
    Type(Typing),
    Lab(super::lab::Lab),
    /// The selected scene.
    Scenes(usize),
    Investigate(super::investigate::Start),
    Ram(Box<super::freeram::View>),
}

/// One line the user types.
pub struct Typing {
    pub title: &'static str,
    pub help: String,
    pub text: String,
    /// Takes the text, or says what is wrong with it.
    pub done: fn(&mut App, &str) -> Result<(), String>,
}

pub struct Confirm {
    pub title: String,
    pub lines: Vec<String>,
    /// The label of the pink button.
    pub yes: &'static str,
    pub then: Then,
    /// Something else to do instead, with the key r.
    pub other: Option<(&'static str, Then)>,
}

pub enum Then {
    Quit,
    /// Stops the running job.
    Stop,
    /// The new refresh rate stays.
    Keep,
    Undo(Vec<u32>),
    /// A quick scan in the background.
    Check,
    /// Turns off a program that starts with Windows.
    Startup(Box<crate::core::snapshot::StartupItem>),
    EndApp(String, Vec<(u32, i64)>),
    /// Cleaned files are kept for fewer days, which ends the undo of some.
    KeepDays(u32),
    /// The PC as it is now becomes the healthy baseline.
    Baseline,
    FreeUndo,
    RemoveAll,
    /// Turns the watcher on or off.
    Watcher(crate::core::watch::Mode),
    /// Compresses the chosen folders.
    Press,
    ShowPress,
}

pub enum What {
    Set { title: String, area: Area, change: Change, note: String },
    Clean { rule: &'static str, items: Vec<Item> },
    RestorePoint,
    Measure,
}

#[derive(Default)]
pub struct Preview {
    pub title: String,
    pub rows: Vec<(bool, What)>,
    pub sel: usize,
    /// Changes to undo first, because another scene is on.
    pub leave: Vec<u32>,
    /// More to know before saying yes.
    pub notes: Vec<String>,
}

impl Preview {
    pub fn fixes(list: &[Finding], n: usize) -> Self {
        let mut rows = Vec::new();
        for f in list {
            let Fix::OneClick { changes, note, .. } = &f.fix else { continue };
            for c in changes {
                rows.push((true, What::Set { title: f.title.clone(), area: f.area, change: c.clone(), note: note.clone() }));
            }
        }
        // Most settings do not change a benchmark, so only those that can are measured by default.
        let real = rows.iter().any(|r| matches!(&r.1, What::Set { change, .. } if change.setting.affects_speed()));
        if list.iter().any(|f| matches!(&f.fix, Fix::OneClick { changes, .. } if changes.iter().any(|c| c.setting.needs_admin()))) {
            rows.push((true, What::RestorePoint));
        }
        rows.push((real, What::Measure));
        Preview { title: format!("APPLY {}", count(n as u64, "fix").to_uppercase()), rows, ..Default::default() }
    }

    pub fn clean(cleans: Vec<(&'static str, Vec<Item>)>, quick: bool) -> Self {
        let rows = cleans.into_iter().map(|(rule, items)| (true, What::Clean { rule, items })).collect();
        Preview { title: if quick { "QUICK CLEAN" } else { "CLEAN WHAT IS TICKED" }.into(), rows, ..Default::default() }
    }

    fn job(&self) -> (ops::Job, bool) {
        let (mut job, mut measure) = (ops::Job { leave: self.leave.clone(), ..Default::default() }, false);
        for (_, w) in self.rows.iter().filter(|r| r.0) {
            match w {
                What::Set { title, change, .. } => job.sets.push((title.clone(), change.clone())),
                What::Clean { rule, items } => job.cleans.push((rule, items.clone())),
                What::RestorePoint => job.restore_point = true,
                What::Measure => measure = true,
            }
        }
        (job, measure)
    }

    fn areas(&self) -> Vec<Area> {
        let area = |w: &What| match w {
            What::Set { area, .. } => Some(*area),
            What::Clean { .. } => Some(Area::Storage),
            _ => None,
        };
        self.rows.iter().filter(|r| r.0).filter_map(|r| area(&r.1)).collect()
    }
}

impl Then {
    /// Cannot be undone, so it needs a key of its own instead of enter.
    pub fn for_good(&self) -> bool {
        matches!(self, Then::EndApp(..) | Then::KeepDays(_) | Then::FreeUndo | Then::RemoveAll)
    }
}

/// The rows of the changes window, newest first.
pub fn change_ids(app: &App) -> Vec<u32> {
    app.log.changes().iter().rev().map(|c| c.0.id).collect()
}

fn rows(app: &App) -> usize {
    match &app.modal {
        Some(Modal::Preview(p)) => p.rows.len(),
        Some(Modal::Files(p, _)) => files(p).len(),
        Some(Modal::Changes(_)) => app.log.changes().len(),
        Some(Modal::Export { .. }) => 3,
        Some(Modal::Themes(_)) => app.themes.len(),
        Some(Modal::Layouts(_)) => app.layouts.len(),
        Some(Modal::Widgets(_)) => app.addable().len(),
        Some(Modal::Gadgets(_)) => super::gadgets::ROWS,
        Some(Modal::Lab(_)) => 6,
        Some(Modal::Investigate(_)) => 4,
        Some(Modal::Scenes(_)) => crate::core::scene::all(&app.cfg).len(),
        _ => 0,
    }
}

pub fn scroll(app: &mut App, d: i32) {
    if let Some(Modal::Help(top)) = &mut app.modal {
        *top = (*top as i32 + d).clamp(0, app.most.get() as i32) as usize;
        return;
    }
    if let Some(Modal::Page(p)) = &mut app.modal {
        return p.move_by(d);
    }
    if let Some(Modal::Ram(v)) = &mut app.modal {
        return v.move_by(d);
    }
    let last = rows(app).saturating_sub(1) as i32;
    if let Some(
        Modal::Preview(Preview { sel, .. })
        | Modal::Changes(sel)
        | Modal::Themes(sel)
        | Modal::Layouts(sel)
        | Modal::Widgets(sel)
        | Modal::Gadgets(sel)
        | Modal::Scenes(sel)
        | Modal::Files(_, sel)
        | Modal::Investigate(super::investigate::Start { sel, .. })
        | Modal::Lab(super::lab::Lab { sel, .. }),
    ) = &mut app.modal
    {
        *sel = (*sel as i32 + d).clamp(0, last.max(0)) as usize;
    }
    show_theme(app);
}

/// What the selected line of a preview would clean.
fn files(p: &Preview) -> &[Item] {
    match p.rows.get(p.sel) {
        Some((_, What::Clean { items, .. })) => items,
        _ => &[],
    }
}

/// The selected theme colours the whole app while the list is open.
fn show_theme(app: &mut App) {
    if let Some(Modal::Themes(i)) = app.modal
        && let Some(name) = app.themes.get(i).cloned()
    {
        app.try_theme(&name);
    }
    if let Some(Modal::Layouts(i)) = app.modal {
        app.try_layout(i);
    }
}

pub fn click(app: &mut App, i: usize) {
    match &mut app.modal {
        Some(Modal::Preview(p)) => {
            // The row may be gone since it was drawn.
            if let Some(r) = p.rows.get_mut(i) {
                r.0 ^= true;
                p.sel = i;
            }
        }
        Some(Modal::Changes(sel) | Modal::Scenes(sel) | Modal::Widgets(sel)) => *sel = i,
        Some(Modal::Gadgets(_)) => super::gadgets::click(app, i),
        Some(Modal::Page(p)) => p.sel = i,
        Some(Modal::Lab(l)) => {
            l.sel = i;
            super::lab::key(app, KeyCode::Char(' '));
        }
        Some(Modal::Themes(sel) | Modal::Layouts(sel)) => {
            *sel = i;
            show_theme(app);
        }
        Some(Modal::Investigate(s)) => {
            s.sel = i;
            super::investigate::key(app, KeyCode::Char(' '));
        }
        Some(Modal::Ram(v)) => {
            v.sel = i;
            super::freeram::key(app, KeyCode::Char(' '));
        }
        Some(Modal::Export { html, redact, lines }) => match i {
            3 => *lines = lines.map(|l| !l),
            2 => *redact = !*redact,
            _ => *html = i == 0,
        },
        _ => {}
    }
}

/// A window must have been on the screen this long before a key confirms it.
const READ: u64 = 350;

pub fn key(app: &mut App, k: KeyEvent) {
    let action = app.keys.find(&k);
    // Every letter belongs to the text, so this comes before the other keys.
    if let Some(Modal::Type(t)) = &mut app.modal {
        match k.code {
            KeyCode::Esc => app.close(),
            KeyCode::Backspace => drop(t.text.pop()),
            KeyCode::Char(c) if t.text.chars().count() < 40 && !c.is_control() => t.text.push(c),
            KeyCode::Enter if !app.held && app.now >= app.modal_at + READ => {
                let (text, done) = (t.text.trim().to_string(), t.done);
                match done(app, &text) {
                    Ok(()) => app.close(),
                    Err(e) => app.say(e),
                }
            }
            _ => {}
        }
        return;
    }
    // A held enter, or one meant for the screen below, must not confirm anything.
    if matches!(k.code, KeyCode::Enter | KeyCode::Char('y' | ' ')) && (app.held || app.now < app.modal_at + READ) {
        return;
    }
    match k.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            if matches!(app.modal, Some(Modal::Themes(_) | Modal::Layouts(_))) {
                app.apply_look();
            }
            if let Some(Modal::Files(p, _)) = app.modal.take_if(|m| matches!(m, Modal::Files(..))) {
                app.modal = Some(Modal::Preview(*p));
                return;
            }
            return app.close();
        }
        KeyCode::Up | KeyCode::Char('k') => return scroll(app, -1),
        KeyCode::Down | KeyCode::Char('j') => return scroll(app, 1),
        KeyCode::PageUp => return scroll(app, -10),
        KeyCode::PageDown => return scroll(app, 10),
        _ => {}
    }
    match app.modal.as_mut().expect("only called with a window open") {
        Modal::Files(..) | Modal::Type(_) => {}
        Modal::Lab(_) => super::lab::key(app, k.code),
        Modal::Investigate(_) => super::investigate::key(app, k.code),
        Modal::Scenes(_) => super::scenes::key(app, k.code),
        Modal::Gadgets(_) => super::gadgets::key(app, k.code),
        Modal::Ram(_) => super::freeram::key(app, k.code),
        Modal::Page(_) => super::page::key(app, k.code),
        Modal::Preview(p) => match k.code {
            KeyCode::Right | KeyCode::Char('l') if !files(p).is_empty() => {
                if let Some(Modal::Preview(p)) = app.modal.take() {
                    app.modal = Some(Modal::Files(Box::new(p), 0));
                }
            }
            KeyCode::Char(' ') => {
                if let Some(r) = p.rows.get_mut(p.sel) {
                    r.0 = !r.0;
                }
            }
            KeyCode::Enter => {
                let ((job, measure), areas) = (p.job(), p.areas());
                if job.sets.is_empty() && job.cleans.is_empty() {
                    return app.say("Everything is unticked, so there is nothing to do");
                }
                app.close();
                app.will_touch(areas);
                app.start_apply(job, measure);
            }
            _ => {}
        },
        Modal::Changes(sel) => {
            let sel = *sel;
            let ids = change_ids(app);
            let Some(id) = ids.get(sel).copied() else { return };
            let undo = match k.code {
                KeyCode::Enter | KeyCode::Char(' ') => vec![id],
                KeyCode::Char('f') => app.log.same_fix(id),
                KeyCode::Char('s') => app.log.get(id).map(|r| app.log.same_session(&r.session)).unwrap_or_default(),
                KeyCode::Char('x') => {
                    let bytes: u64 = ops::waiting(&app.log).iter().map(|w| w.2).sum();
                    if bytes == 0 {
                        return app.say("The undo area is empty");
                    }
                    return app.open(Modal::Confirm(free_undo(bytes)));
                }
                _ => return,
            };
            app.close();
            // One line was chosen by itself. More than that is named first.
            if undo.len() > 1 { app.ask_undo(undo) } else { app.start_undo(undo) }
        }
        Modal::Confirm(c) => {
            if k.code == if c.then.for_good() { KeyCode::Char('y') } else { KeyCode::Enter }
                && let Some(Modal::Confirm(c)) = app.modal.take()
            {
                app.confirmed(c.then);
            } else if k.code == KeyCode::Char('r')
                && matches!(&app.modal, Some(Modal::Confirm(c)) if c.other.is_some())
                && let Some(Modal::Confirm(Confirm { other: Some((_, then)), .. })) = app.modal.take()
            {
                app.confirmed(then);
            }
        }
        Modal::Export { html, redact, lines } => match k.code {
            KeyCode::Char('l') => *lines = lines.map(|l| !l),
            KeyCode::Char(' ') => *redact = !*redact,
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => *html = !*html,
            KeyCode::Enter => {
                let (h, r, l) = (*html, *redact, *lines);
                app.close();
                match export(app, h, r, l) {
                    Ok(f) => app.say(format!("Saved {f}")),
                    Err(e) => app.say(e),
                }
            }
            _ => {}
        },
        Modal::Themes(i) => {
            if k.code == KeyCode::Enter
                && let Some(name) = app.themes.get(*i).cloned()
            {
                app.close();
                app.set_config("look", "theme", name);
            }
        }
        Modal::Layouts(i) => {
            if k.code == KeyCode::Enter
                && let Some(name) = app.layouts.get(*i).cloned()
            {
                app.close();
                app.use_layout(&name);
            }
        }
        Modal::Widgets(i) => {
            let i = *i;
            if k.code == KeyCode::Enter {
                app.add_widget(i);
            }
        }
        Modal::Help(_) if action == Some(Action::Help) => app.close(),
        Modal::Help(_) => {}
        Modal::Info(..) | Modal::Welcome => {
            if k.code == KeyCode::Enter || k.code == KeyCode::Char(' ') {
                app.close();
            }
        }
    }
}

pub fn free_undo(bytes: u64) -> Confirm {
    Confirm {
        title: "EMPTY THE UNDO AREA?".into(),
        lines: vec![format!("This frees {} for good.", size(bytes)), "The cleaned files in it can no longer be restored.".into()],
        yes: "free the space",
        then: Then::FreeUndo,
        other: None,
    }
}

fn export(app: &App, html: bool, redact: bool, lines: Option<bool>) -> Result<String, String> {
    use crate::core::investigate::export as out;
    let (text, kind) = if let Some(lines) = lines {
        let r = app.probe.report.as_ref().ok_or("there is no investigation to export")?;
        let r = if redact { out::clean(r, lines, &report::Secrets::here())? } else { r.clone() };
        (if html { out::html(&r, lines) } else { out::markdown(&r, lines) }, "investigation")
    } else {
        let s = app.scan.as_ref().ok_or("there is no scan to export")?;
        (if html { report::html(s, !redact) } else { report::markdown(s, !redact) }, "report")
    };
    let dir = shell::downloads().ok_or("your Downloads folder was not found")?;
    let t = locale::local(app.clock);
    let name = format!("triage-{kind}-{}-{:02}-{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let file = dir.join(name).with_extension(if html { "html" } else { "md" });
    std::fs::write(&file, text).map_err(|e| format!("Could not save the report: {e}"))?;
    Ok(file.display().to_string())
}

/// (key, text), with headings as ("", text).
fn help_lines(app: &App) -> Vec<(String, String)> {
    let mut v = vec![(String::new(), "MOVING".to_string())];
    v.extend(FIXED.iter().map(|(k, d)| (k.to_string(), d.to_string())));
    for g in ["Everywhere", "Dashboard", "X-RAY", "Doctor", "Cleaner"] {
        v.push((String::new(), g.to_uppercase()));
        let own = KEYS.iter().filter(|k| k.3 == g);
        v.extend(own.map(|k| (app.keys.label(k.0).to_string(), if app.details { format!("{} [{}]", k.4, k.1) } else { k.4.to_string() })));
    }
    v
}

/// The size a window wants, before it is fitted to the screen.
fn wanted(app: &App, m: &Modal, screen: u16) -> (u16, u16) {
    let lines = |l: &[String], w: u16| l.iter().map(|l| wrap(l, w - 6).len() as u16).sum::<u16>();
    match m {
        Modal::Preview(p) => {
            let groups = headings(p).iter().flatten().count() as u16;
            let total = p.rows.iter().any(|r| matches!(r.1, What::Clean { .. })) as u16 * 2;
            let set = |r: &(bool, What)| match &r.1 {
                What::Set { change: c, .. } => width(&c.label) + width(&c.old_text) + width(&c.new_text) + 18,
                _ => 0,
            };
            let w = p.rows.iter().map(set).max().unwrap_or(0).clamp(76, 110);
            (w, p.rows.len() as u16 + groups * 2 + total + 12 + lines(&p.notes, w))
        }
        Modal::Files(p, _) => (100, files(p).len().min(200) as u16 + 8),
        Modal::Changes(_) => (110, app.log.changes().len().clamp(4, 22) as u16 + 7),
        Modal::Help(_) => (72, help_lines(app).len() as u16 + 4),
        Modal::Confirm(c) => (62, lines(&c.lines, 62) + 6),
        Modal::Info(_, l) => (76, lines(l, 76) + 6),
        Modal::Export { lines, .. } => (62, 13 + lines.is_some() as u16),
        Modal::Investigate(_) => (76, 20),
        Modal::Ram(v) => (92, v.rows.len().clamp(3, 14) as u16 + 16),
        Modal::Welcome => (76, 23),
        Modal::Themes(_) => (58, app.themes.len() as u16 + 5),
        Modal::Layouts(_) => (72, app.layouts.len() as u16 + 5),
        Modal::Widgets(_) => (72, app.addable().len() as u16 + 5),
        Modal::Gadgets(_) => (84, super::gadgets::ROWS as u16 + 5),
        Modal::Page(p) => p.wanted(screen),
        Modal::Lab(_) => (72, 17),
        Modal::Scenes(_) => (78, rows(app) as u16 + 10),
        Modal::Type(t) => (62, lines(std::slice::from_ref(&t.help), 62) + 8),
    }
}

pub fn rect(app: &App, m: &Modal, screen: Rect) -> Rect {
    let (w, h) = wanted(app, m, screen.width);
    let (w, h) = (w.min(screen.width - 4), h.min(screen.height - 4));
    Rect { x: (screen.width - w) / 2, y: 2 + (screen.height - 3 - h) / 2, width: w, height: h }
}

/// Which rows start a new group, and what it is called.
fn headings(p: &Preview) -> Vec<Option<String>> {
    let name = |w: &What| match w {
        What::Set { area, .. } => area.title().to_string(),
        What::Clean { rule, .. } => format!("CLEAN · {}", cleaner::rule(rule).map_or("", |r| r.info().category.title())),
        What::RestorePoint | What::Measure => "ALSO".into(),
    };
    let mut last = String::new();
    p.rows
        .iter()
        .map(|r| {
            let n = name(&r.1);
            (n != last).then(|| {
                last = n.clone();
                n
            })
        })
        .collect()
}

pub fn draw(ui: &mut Ui, m: &Modal, r: Rect) {
    let t = ui.t();
    // The dithered shadow falls to the right and below.
    for p in (Rect { x: r.x + 1, y: r.y + 1, ..r }).intersection(ui.buf.area).positions() {
        if p.x == r.right() || p.y == r.bottom() {
            ui.buf[p].set_symbol("▓").set_fg(t.surface).set_bg(t.bg);
        }
    }
    let (title, info) = match m {
        Modal::Preview(p) => (p.title.as_str(), "nothing changes until you confirm"),
        Modal::Files(p, _) => ("FILES", if files(p).len() == 1 { "this goes" } else { "all of these go" }),
        Modal::Changes(_) => ("CHANGES & UNDO", "everything Triage ever changed here"),
        Modal::Help(_) => ("KEYS", ""),
        Modal::Confirm(c) => (c.title.as_str(), ""),
        Modal::Info(title, _) => (title.as_str(), ""),
        Modal::Export { .. } => ("EXPORT THE REPORT", "saved on this PC only"),
        Modal::Welcome => ("WELCOME TO TRIAGE", "the honest pc doctor"),
        Modal::Themes(_) => ("THEMES", "shown as you move"),
        Modal::Layouts(_) => ("LAYOUTS", "for the Dashboard and X-RAY"),
        Modal::Widgets(_) => ("ADD A PANEL", ""),
        Modal::Gadgets(_) => ("DESKTOP WIDGETS", "space shows or hides one"),
        Modal::Page(p) => (p.title.as_str(), p.info),
        Modal::Type(t) => (t.title, ""),
        Modal::Investigate(_) => ("INVESTIGATE", "changes nothing"),
        Modal::Ram(_) => ("FREE MEMORY", "you choose, and each app may ask you to save"),
        Modal::Lab(_) => ("STRESS LAB", "load on purpose, every result checked"),
        Modal::Scenes(_) => ("SCENES", "settings that change together"),
    };
    let area = ui.panel_in(r, title, info, t.accent, bold(t.bright), t.strip);
    let body = Rect { x: area.x + 2, width: area.width.saturating_sub(4), ..area };
    match m {
        Modal::Preview(p) => preview(ui, p, body),
        Modal::Files(p, top) => {
            let (list, room) = (files(p), body.height.saturating_sub(4) as usize);
            let top = (*top).min(list.len().saturating_sub(room));
            for (y, i) in (body.y + 1..).zip(list.iter().skip(top).take(room)) {
                let x = body.right() - 10;
                // The end of a path says more than its start.
                let path = i.path.display().to_string();
                let long = path.chars().count().saturating_sub(x.saturating_sub(body.x + 2) as usize);
                let path = if long > 0 { format!("…{}", path.chars().skip(long + 1).collect::<String>()) } else { path };
                ui.text_in(body.x, y, x.saturating_sub(body.x + 1), &path, fg(t.text));
                ui.right(body.right(), y, size(i.bytes), fg(t.soft));
            }
            let x = ui.button(body.x, body.bottom() - 2, "esc  back", false, Hit::Esc);
            if list.len() > room {
                ui.text(x, body.bottom() - 2, format!("{} of {}", top + room, list.len()), fg(t.dim));
            }
        }
        Modal::Changes(sel) => changes(ui, *sel, body),
        Modal::Help(top) => help(ui, *top, body),
        Modal::Confirm(c) => {
            paragraphs(ui, &c.lines, body);
            let (key, hit) = if c.then.for_good() { ("y", Hit::Yes) } else { ("enter", Hit::Enter) };
            let mut x = ui.button(body.x, body.bottom() - 2, &format!("{key}  {}", c.yes), true, hit);
            if let Some((what, _)) = &c.other {
                x = ui.button(x, body.bottom() - 2, &format!("r  {what}"), false, Hit::Other);
            }
            ui.button(x, body.bottom() - 2, "esc  cancel", false, Hit::Esc);
        }
        Modal::Info(_, lines) => {
            paragraphs(ui, lines, body);
            ui.button(body.x, body.bottom() - 2, "enter  close", false, Hit::Enter);
        }
        Modal::Export { html, redact, lines } => export_form(ui, *html, *redact, *lines, body),
        Modal::Welcome => welcome(ui, body),
        Modal::Themes(sel) => themes(ui, *sel, body),
        Modal::Layouts(sel) => super::layout::layouts(ui, *sel, body),
        Modal::Widgets(sel) => super::layout::widgets(ui, *sel, body),
        Modal::Gadgets(sel) => super::gadgets::draw(ui, *sel, body),
        Modal::Page(p) => super::page::draw(ui, p, body),
        Modal::Lab(l) => super::lab::draw(ui, l, body),
        Modal::Ram(v) => super::freeram::draw(ui, v, body),
        Modal::Investigate(s) => super::investigate::ask(ui, s, body),
        Modal::Scenes(sel) => super::scenes::draw(ui, *sel, body),
        Modal::Type(p) => {
            paragraphs(ui, std::slice::from_ref(&p.help), body);
            let line = Rect { y: body.bottom() - 4, height: 1, ..body };
            ui.select(line);
            let x = ui.text(line.x + 1, line.y, &p.text, bold(t.bright));
            ui.text(x, line.y, "█", fg(t.accent));
            let x = ui.button(body.x, body.bottom() - 2, "enter  save", true, Hit::Enter);
            ui.button(x, body.bottom() - 2, "esc  cancel", false, Hit::Esc);
        }
    }
}

fn themes(ui: &mut Ui, sel: usize, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let room = r.height.saturating_sub(3);
    let top = window(app.themes.len(), sel, room as usize);
    for (i, name) in app.themes.iter().enumerate().skip(top).take(room as usize) {
        let y = r.y + (i - top) as u16;
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        if i == sel {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        ui.text_in(r.x + 1, y, 20, name, if i == sel { bold(t.bright) } else { fg(t.text) });
        // Its colours on its own background.
        let Ok(c) = super::theme::Theme::load(name, &app.paths.themes()) else { continue };
        let mut x = r.x + 22;
        for ink in [c.text, c.soft, c.accent, c.pink, c.amber, c.green, c.violet, c.blue] {
            x = ui.text(x, y, " ■ ", fg(ink).bg(c.bg));
        }
    }
    let x = ui.button(r.x, r.bottom() - 2, "enter  USE IT", true, Hit::Enter);
    ui.button(x, r.bottom() - 2, "esc  keep the old one", false, Hit::Esc);
}

fn paragraphs(ui: &mut Ui, lines: &[String], r: Rect) {
    for (y, l) in (r.y + 1..).zip(lines.iter().flat_map(|l| wrap(l, r.width))) {
        if y + 3 > r.bottom() {
            break;
        }
        ui.text(r.x, y, &l, fg(ui.t().text));
    }
}

fn preview(ui: &mut Ui, p: &Preview, r: Rect) {
    let t = ui.t();
    let heads = headings(p);
    // Each row with its heading lines above it. Scrolls when the screen is small.
    let mut lines: Vec<(Option<usize>, Option<&str>)> = Vec::new();
    for (i, h) in heads.iter().enumerate() {
        if let Some(h) = h {
            if i > 0 {
                lines.push((None, None));
            }
            lines.push((None, Some(h)));
        }
        lines.push((Some(i), None));
    }
    let bytes: u64 = p.job().0.bytes();
    let cleans = p.rows.iter().any(|x| matches!(x.1, What::Clean { .. }));
    let note = undo_text(ui.app, p);
    let note: Vec<String> = note.iter().flat_map(|n| wrap(n, r.width)).collect();
    let foot = note.len() as u16 + 5 + cleans as u16 * 2;
    let room = r.height.saturating_sub(foot + 1) as usize;
    let at = lines.iter().position(|l| l.0 == Some(p.sel)).unwrap_or(0);
    let top = window(lines.len(), at, room);
    let mut y = r.y + 1;
    for (row, head) in lines.iter().skip(top).take(room) {
        if let Some(h) = head {
            ui.text(r.x, y, h, bold(t.dim));
        }
        if let Some(i) = row {
            preview_row(ui, p, *i, Rect { y, height: 1, ..r });
        }
        y += 1;
    }
    let below = lines.len().saturating_sub(top + room);
    if below > 0 || top > 0 {
        let s = if below > 0 { format!("↓ {below} more lines") } else { format!("↑ {top} more lines") };
        ui.right(r.right(), y, s, bold(t.amber));
        y += (!cleans) as u16;
    }
    if cleans {
        ui.text(r.x + 4, y, "─".repeat(r.width as usize - 4), fg(t.border));
        ui.text(r.x + 4, y + 1, "total", fg(t.soft));
        ui.right(r.right(), y + 1, size(bytes), bold(t.green));
        y += 2;
    }
    y += 1;
    ui.text(r.x, y, "UNDO", bold(t.dim));
    for n in &note {
        y += 1;
        let c = if n.contains("cannot be undone") { t.pink } else { t.dim };
        ui.text(r.x, y, n, fg(c));
    }
    let y = r.bottom() - 2;
    let x = ui.button(r.x, y, "enter  APPLY", true, Hit::Enter);
    let x = ui.button(x, y, "esc  cancel", false, Hit::Esc);
    ui.text_in(x, y, r.right().saturating_sub(x), if cleans { "space tick · → shows the files" } else { "space tick" }, fg(t.dim));
}

fn preview_row(ui: &mut Ui, p: &Preview, i: usize, r: Rect) {
    let t = ui.t();
    let (on, what) = &p.rows[i];
    let line = Rect { x: r.x - 1, width: r.width + 2, ..r };
    ui.hit(line, Hit::Item(i));
    if i == p.sel {
        ui.select(line);
        ui.text(r.x, r.y, "▶", fg(t.accent));
    }
    let ink = |c: Color| fg(if *on { c } else { t.faint });
    let (x, y) = (r.x + 4, r.y);
    let mark = |s| if *on { s } else { "·" };
    match what {
        What::Set { change: c, .. } => {
            ui.text(r.x + 2, y, mark("~"), ink(t.amber));
            // All rows share the columns, which are as wide as their longest text needs.
            let widest = |f: fn(&Change) -> &str| {
                let v = p.rows.iter().filter_map(|r| if let What::Set { change, .. } = &r.1 { Some(width(f(change))) } else { None });
                v.max().unwrap_or(0)
            };
            let name = widest(|c| &c.label).min(r.width / 2);
            ui.text_in(x, y, name, &c.label, ink(t.text));
            let room = r.width - name - 8;
            let half = widest(|c| &c.old_text).min(room.saturating_sub(widest(|c| &c.new_text)).max(room / 2));
            let x = ui.text_in(x + name + 1, y, half, &c.old_text, ink(t.pink));
            let x = ui.text(x, y, " → ", fg(t.dim));
            ui.text_in(x, y, r.right().saturating_sub(x), &c.new_text, if *on { bold(t.green) } else { fg(t.faint) });
        }
        What::Clean { rule, items } => {
            let Some(info) = cleaner::rule(rule).map(|r| r.info()) else { return };
            let files: u64 = items.iter().map(|i| i.files).sum();
            let bytes: u64 = items.iter().map(|i| i.bytes).sum();
            ui.text(r.x + 2, y, mark("-"), ink(t.pink));
            ui.text_in(x, y, r.width * 3 / 5 - 8, info.name, ink(t.text));
            ui.right(r.right() - 20, y, count(files, "file"), fg(t.dim));
            ui.right(r.right(), y, size(bytes), ink(t.bright));
        }
        What::RestorePoint | What::Measure => {
            ui.text(r.x + 2, y, mark("+"), ink(t.green));
            let s = if matches!(what, What::Measure) {
                "Benchmark before and after (about 2 min)"
            } else {
                "Create a System Restore point first"
            };
            ui.text_in(x, y, r.width - 4, s, ink(t.text));
        }
    }
}

/// How to reverse exactly what is ticked, and the trade-off of the selected row.
fn undo_text(app: &App, p: &Preview) -> Vec<String> {
    let (job, _) = p.job();
    let mut s = String::new();
    if !job.sets.is_empty() {
        let scene = matches!(p.rows.first(), Some((_, What::Set { title, .. })) if title.starts_with("Scene: "));
        s += &match scene {
            true => format!("One step: open the scenes ({}) and leave it. ", app.keys.label(Action::Scenes)),
            false => format!("Settings: one click in Changes ({}). ", app.keys.label(Action::Changes)),
        };
    }
    let method = |id: &str| cleaner::rule(id).map(|r| (r.info().method, r.info().name));
    let gone: Vec<_> = job.cleans.iter().filter_map(|c| method(c.0)).filter(|m| m.0 != Method::Move).map(|m| m.1).collect();
    if job.cleans.len() > gone.len() {
        let d = app.cfg.cleaner.undo_days;
        s += &format!("Files: kept in the undo area for {d} days, then removed. The space comes back then, or when you empty it.");
        if job.cleans.iter().filter_map(|c| cleaner::rule(c.0)).any(|r| r.info().admin && r.info().method == Method::Move) {
            s += " Files only administrators can touch are removed when Triage next has those rights.";
        }
    }
    if s.is_empty() && gone.is_empty() {
        s = "Nothing is ticked.".into();
    }
    let mut v = vec![s];
    v.extend(p.notes.iter().cloned());
    if !gone.is_empty() {
        v.push(format!("{}: cannot be undone.", gone.join(", ")));
    }
    if job.needs_admin() && !app.admin {
        v.push("Windows will ask for administrator approval.".into());
    }
    if let Some((_, What::Set { note, .. })) = p.rows.get(p.sel)
        && !note.is_empty()
    {
        v.push(format!("Good to know: {note}"));
    }
    v.retain(|l| !l.is_empty());
    v
}

fn changes(ui: &mut Ui, sel: usize, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let list: Vec<_> = app.log.changes().into_iter().rev().collect();
    let body = Rect { y: r.y + 1, height: r.height.saturating_sub(5), ..r };
    if list.is_empty() {
        ui.empty(
            body,
            &super::pixel::CHECK,
            &["Triage has not changed anything on this PC", "Every fix and clean will be listed here, with undo"],
        );
    }
    let top = window(list.len(), sel, body.height as usize);
    let room = r.width - 34;
    let w = list.iter().map(|(rec, _)| width(rec.label())).max().unwrap_or(0).min(room * 3 / 5);
    for (i, (rec, state)) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (i - top) as u16;
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        if i == sel {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        let live = *state == State::Active;
        ui.text(r.x + 1, y, format!("{} {}", locale::day(rec.time), app.time(rec.time)), fg(t.dim));
        ui.text_in(r.x + 18, y, w, rec.label(), if live { fg(t.text) } else { fg(t.dim) });
        ui.text_in(r.x + 19 + w, y, room - w, &rec.detail(), if live { fg(t.green) } else { fg(t.faint) });
        let word = match state {
            State::Active => ("can undo", t.soft),
            State::Undone => ("undone", t.faint),
            State::Failed => ("did not work", t.pink),
            State::Final => ("permanent", t.faint),
        };
        ui.right(r.right(), y, word.0, fg(word.1));
    }
    let waiting: u64 = ops::waiting(&app.log).iter().map(|w| w.2).sum();
    let y = r.bottom() - 3;
    if waiting > 0 {
        ui.text_in(r.x, y, r.width, &format!("{} wait in the undo area. Press x to free the space for good.", size(waiting)), fg(t.dim));
    }
    let mut x = r.x;
    for (k, d) in [("enter", "undo this"), ("f", "undo the whole fix"), ("s", "undo that session"), ("esc", "close")] {
        if x + width(k) + width(d) + 4 > r.right() {
            break;
        }
        x = ui.key(x, y + 1, k, t.soft) + 1;
        x = ui.text(x, y + 1, d, fg(t.dim)) + 2;
    }
}

fn help(ui: &mut Ui, top: usize, r: Rect) {
    let t = ui.t();
    // Long texts go on in the next line, under an empty key.
    let l: Vec<(String, String)> = help_lines(ui.app)
        .into_iter()
        .flat_map(|(k, d)| {
            let lines = if k.is_empty() { vec![d] } else { wrap(&sentence(&d), r.width.saturating_sub(21)) };
            let more = if k.is_empty() { "" } else { " " };
            lines.into_iter().enumerate().map(move |(i, d)| (if i == 0 { k.clone() } else { more.into() }, d)).collect::<Vec<_>>()
        })
        .collect();
    let room = r.height.saturating_sub(2) as usize;
    let most = l.len().saturating_sub(room);
    ui.app.most.set(most);
    let top = top.min(most);
    for (i, (k, d)) in l.iter().skip(top).take(room).enumerate() {
        let y = r.y + 1 + i as u16;
        if k.is_empty() {
            ui.text(r.x, y, d, bold(t.dim));
        } else {
            let x = if k == " " { r.x } else { ui.text(r.x + 1, y, format!(" {k} "), bold(t.ink).bg(t.soft)) };
            let x = x.max(r.x + 20);
            ui.text_in(x, y, r.right().saturating_sub(x), d, fg(t.text));
        }
    }
    if l.len() > room {
        ui.right(r.right(), r.bottom() - 1, if top < most { "↓ more" } else { "↑ more" }, fg(t.dim));
    }
}

fn export_form(ui: &mut Ui, html: bool, redact: bool, lines: Option<bool>, r: Rect) {
    let t = ui.t();
    let mut y = r.y + 1;
    let mark = |on| if on { "■" } else { " " };
    for (i, (on, s)) in
        [(html, "HTML page, opens in any browser"), (!html, "Markdown text, for forums and issue pages")].into_iter().enumerate()
    {
        ui.hit(Rect { y, height: 1, ..r }, Hit::Item(i));
        ui.text(r.x, y, format!("({})", mark(on)), fg(if on { t.accent } else { t.dim }));
        ui.text_in(r.x + 4, y, r.width - 4, s, fg(if on { t.bright } else { t.dim }));
        y += 1;
    }
    y += 1;
    ui.hit(Rect { y, height: 1, ..r }, Hit::Item(2));
    ui.text(r.x, y, format!("[{}]", mark(redact)), fg(t.accent));
    ui.text_in(r.x + 4, y, r.width - 4, "Remove identifying info", fg(t.bright));
    for l in wrap("Computer name, user name, serial numbers, IP and MAC addresses.", r.width - 4) {
        y += 1;
        ui.text(r.x + 4, y, l, fg(t.dim));
    }
    if let Some(on) = lines {
        y += 1;
        ui.hit(Rect { y, height: 1, ..r }, Hit::Item(3));
        ui.text(r.x, y, format!("[{}]", mark(on)), fg(t.accent));
        let x = ui.text_in(r.x + 4, y, r.width - 4, "Include the lines of files it found", fg(t.bright));
        ui.text_in(x + 2, y, r.right().saturating_sub(x + 2), "key l", fg(t.dim));
    }
    ui.text_in(r.x, y + 2, r.width, "The file goes to your Downloads folder.", fg(t.dim));
    let y = r.bottom() - 2;
    let x = ui.button(r.x, y, "enter  SAVE", true, Hit::Enter);
    let x = ui.button(x, y, "esc  cancel", false, Hit::Esc);
    ui.text_in(x, y, r.right().saturating_sub(x), "←→  space", fg(t.dim));
}

fn welcome(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let mut y = r.y + 1;
    let blocks: [(&str, Color, &[&str]); 2] = [
        (
            "WHAT IT DOES",
            t.green,
            &[
                "Finds what slows this PC down and explains it in plain words",
                "Shows every change first (or you let the watcher fix), with undo",
                "Measures before and after, so you see what really helped",
            ],
        ),
        (
            "WHAT IT NEVER DOES",
            t.pink,
            &[
                "No registry cleaning, RAM boosters or other tricks",
                "Never weakens Windows security, never installs drivers",
                "Sends nothing. Runs only while open, unless you add the watcher",
            ],
        ),
    ];
    for (title, c, lines) in blocks {
        ui.text(r.x, y, title, bold(t.dim));
        for l in lines {
            y += 1;
            ui.text(r.x + 1, y, if c == t.green { "✓" } else { "✗" }, fg(c));
            ui.text_in(r.x + 4, y, r.width - 4, l, fg(t.text));
        }
        y += 2;
    }
    ui.text(r.x, y, "THE MAIN KEYS", bold(t.dim));
    for (k, d) in [
        ("s", "scan this PC (reads only, changes nothing)"),
        ("1-9", "switch tabs"),
        ("arrows", "move, and enter to open"),
        ("?", "every key"),
    ] {
        y += 1;
        if y + 2 >= r.bottom() {
            break;
        }
        ui.key(r.x + 1, y, k, if k == "s" { t.accent } else { t.soft });
        ui.text_in(r.x + 12, y, r.width - 12, d, fg(t.text));
    }
    ui.button(r.x, r.bottom() - 2, "enter  start", true, Hit::Enter);
}
