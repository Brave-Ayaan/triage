//! A window with a list of facts, where a line can lead to the place that shows or changes it.

use super::app::{App, DOCTOR, STARTUP};
use super::modal::Modal;
use super::theme::Theme;
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::core::model::{Area, checks};
use crate::core::settings::Setting;
use crate::core::watch::Rule;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ink {
    Plain,
    Dim,
    Good,
    Warn,
    Bad,
}

impl Ink {
    pub fn color(self, t: &Theme) -> Color {
        match self {
            Ink::Plain => t.text,
            Ink::Dim => t.dim,
            Ink::Good => t.green,
            Ink::Warn => t.amber,
            Ink::Bad => t.pink,
        }
    }
}

pub enum Line {
    Gap,
    Head(String),
    /// A paragraph, wrapped to the width.
    Text(String, Ink),
    /// (what it is, what it says, and where enter goes)
    Fact(String, String, Ink, Option<Go>),
}

#[derive(Clone)]
pub enum Go {
    /// The program on the Startup tab.
    Startup(Setting),
    /// A check in the Doctor.
    Check(&'static str),
    Tab(usize),
    /// What grew on the drive since the healthy baseline.
    Space,
    /// Lines of the watcher's window: its switch, an alert, a rule, a pin, and a "never again".
    Watcher,
    Alert(String),
    Rule(Rule),
    Unpin(String),
    Again(Rule),
}

/// A page may be made on another thread, so what it does must be able to move there.
pub type Act = Arc<dyn Fn(&mut App) + Send + Sync>;

impl Go {
    fn label(&self) -> &'static str {
        match self {
            Go::Startup(_) => "show it in Startup",
            Go::Check(_) => "open the check",
            Go::Space => "show what grew",
            Go::Tab(_) => "open that tab",
            Go::Watcher => "change it in Settings",
            Go::Alert(_) => "open it",
            Go::Rule(_) => "off, tell or fix",
            Go::Unpin(_) => "take the pin off",
            Go::Again(_) => "tell me again",
        }
    }
}

pub struct Page {
    pub title: String,
    pub info: &'static str,
    pub lines: Vec<Line>,
    /// The selected line, always a fact while there is one.
    pub sel: usize,
    /// Keys for the whole page.
    pub keys: Vec<(char, &'static str, Act)>,
}

impl Page {
    pub fn new(title: impl Into<String>, info: &'static str, lines: Vec<Line>) -> Self {
        let sel = lines.iter().position(|l| matches!(l, Line::Fact(..))).unwrap_or(0);
        Page { title: title.into(), info, lines, sel, keys: vec![] }
    }

    /// Moves to the next line that is not a heading. At the ends it stays.
    pub fn move_by(&mut self, d: i32) {
        let ok = |l: &Line| matches!(l, Line::Fact(..) | Line::Text(..));
        let list: Vec<usize> = (0..self.lines.len()).filter(|i| ok(&self.lines[*i])).collect();
        let at = list.iter().position(|i| *i == self.sel).unwrap_or(0) as i32;
        let to = (at + d).clamp(0, list.len().saturating_sub(1) as i32);
        self.sel = list.get(to as usize).copied().unwrap_or(0);
    }

    pub fn go(&self) -> Option<&Go> {
        match self.lines.get(self.sel) {
            Some(Line::Fact(_, _, _, go)) => go.as_ref(),
            _ => None,
        }
    }

    /// The same page for the command line.
    pub fn plain(&self) -> Vec<String> {
        let left = self.label() as usize;
        let mut out = vec![self.title.clone()];
        out.extend(self.lines.iter().map(|l| match l {
            Line::Gap => String::new(),
            Line::Head(s) => s.clone(),
            Line::Text(s, _) => format!("  {s}"),
            Line::Fact(a, b, _, _) => format!("  {a}{}  {b}", " ".repeat(left.saturating_sub(width(a) as usize))),
        }));
        out
    }

    /// The size it wants on a screen of this width.
    pub fn wanted(&self, screen: u16) -> (u16, u16) {
        let w = 110.min(screen.saturating_sub(4));
        (w, self.rows(w.saturating_sub(6)).len() as u16 + 6)
    }

    fn label(&self) -> u16 {
        let l = |l: &Line| if let Line::Fact(a, _, _, _) = l { width(a) } else { 0 };
        self.lines.iter().map(l).max().unwrap_or(0)
    }

    /// Every line on the screen: which entry it belongs to, its label and its text.
    fn rows(&self, w: u16) -> Vec<(usize, String, String)> {
        let left = self.label().min(w * 2 / 5);
        let mut out = Vec::new();
        for (i, l) in self.lines.iter().enumerate() {
            match l {
                Line::Gap => out.push((i, String::new(), String::new())),
                Line::Head(s) => out.push((i, s.clone(), String::new())),
                Line::Text(s, _) => out.extend(wrap(s, w).into_iter().map(|s| (i, String::new(), s))),
                Line::Fact(a, b, _, _) => {
                    let parts = wrap(b, w.saturating_sub(left + 2));
                    out.extend(parts.into_iter().enumerate().map(|(k, s)| (i, if k == 0 { a.clone() } else { String::new() }, s)));
                }
            }
        }
        out
    }
}

pub fn draw(ui: &mut Ui, p: &Page, r: Rect) {
    let t = ui.t();
    let color = |i: Ink| i.color(t);
    let w = r.width.saturating_sub(2);
    let rows = p.rows(w);
    let left = p.label().min(w * 2 / 5);
    let room = r.height.saturating_sub(4) as usize;
    // The end of a long selected entry matters as much as its start.
    let last = rows.iter().rposition(|x| x.0 == p.sel).unwrap_or(0);
    let first = rows.iter().position(|x| x.0 == p.sel).unwrap_or(0);
    let top = window(rows.len(), last, room).min(first.saturating_sub((first > 0 && room > 3) as usize));
    for (y, (i, a, b)) in (r.y + 1..).zip(rows.iter().skip(top).take(room)) {
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        let on = *i == p.sel && matches!(p.lines[*i], Line::Fact(..));
        if on {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        match &p.lines[*i] {
            Line::Gap => {}
            Line::Head(_) => drop(ui.text_in(r.x, y, r.width, a, bold(t.dim))),
            Line::Text(_, ink) => drop(ui.text_in(r.x + 1, y, w, b, fg(color(*ink)))),
            Line::Fact(_, _, ink, go) => {
                ui.hit(line, Hit::Item(*i));
                ui.text_in(r.x + 1, y, left, a, if on { bold(t.bright) } else { fg(t.soft) });
                ui.text_in(r.x + 3 + left, y, w.saturating_sub(left + 2), b, fg(color(*ink)));
                if go.is_some() && !a.is_empty() {
                    ui.right(r.right() + 1, y, "▸", fg(if on { t.accent } else { t.faint }));
                }
            }
        }
    }
    let below = rows.len().saturating_sub(top + room);
    let y = r.bottom() - 2;
    let mut list: Vec<(String, &str, Hit)> = Vec::new();
    list.extend(p.go().map(|g| ("enter".into(), g.label(), Hit::Enter)));
    list.extend(p.keys.iter().enumerate().map(|(i, (k, what, _))| (k.to_string(), *what, Hit::Key(i))));
    list.push(("esc".into(), "close", Hit::Esc));
    let roomy = list.iter().map(|(k, what, _)| width(k) + width(what) + 9).sum::<u16>() <= r.width;
    let mut x = r.x;
    for (k, what, hit) in list {
        if roomy {
            x = ui.button(x, y, &format!("{k}  {what}"), hit == Hit::Enter, hit);
        } else if x + width(&k) + width(what) + 3 <= r.right() {
            ui.hit(Rect { x, y, width: width(&k) + width(what) + 3, height: 1 }, hit);
            x = ui.key(x, y, &k, t.soft) + 1;
            x = ui.text(x, y, what, fg(t.dim)) + 2;
        }
    }
    if below > 0 && x + 14 < r.right() {
        ui.right(r.right(), y, format!("↓ {below} more"), bold(t.amber));
    }
}

/// Keys of an open page. Moving and esc are handled for all windows alike.
pub fn key(app: &mut App, code: KeyCode) {
    let Some(Modal::Page(p)) = &app.modal else { return };
    if let KeyCode::Char(c) = code
        && let Some((_, _, f)) = p.keys.iter().find(|k| k.0 == c)
    {
        let f = f.clone();
        app.close();
        return f(app);
    }
    if code != KeyCode::Enter {
        return;
    }
    let Some(go) = p.go().cloned() else { return };
    app.close();
    match go {
        Go::Tab(n) => app.go(n),
        Go::Space => app.space_since_baseline(),
        Go::Startup(s) => {
            app.go(STARTUP);
            app.filter.clear();
            match app.startup_items().iter().position(|i| i.setting == s) {
                Some(i) => app.sel[STARTUP] = i,
                None => app.say("It is not in the list of startup programs any more"),
            }
        }
        Go::Check(id) => app.show_check(id),
        go => app.watcher_go(go),
    }
}

impl App {
    /// Opens a page that took a moment to make, unless the user went on to something else.
    pub fn show_page(&mut self, n: u32, p: Result<Page, String>) {
        match p {
            Ok(p) if n == self.page_no && self.modal.is_none() => self.open(Modal::Page(Box::new(p))),
            Ok(_) => {}
            Err(e) => self.say(super::app::sentence(&e)),
        }
    }

    /// Makes a page in the background.
    pub fn make_page(&mut self, f: impl FnOnce() -> Result<Page, String> + Send + 'static) {
        self.page_no += 1;
        let n = self.page_no;
        self.spawn(move |tx| {
            let _ = tx.send(super::app::Msg::Page(n, Box::new(f())));
        });
    }

    /// Opens a check in the Doctor.
    pub fn show_check(&mut self, id: &str) {
        self.go(DOCTOR);
        let Some(info) = checks().into_iter().map(|c| c.info()).find(|i| i.id == id) else { return };
        if self.scan.is_none() {
            return self.say(format!("{} is part of a scan: press s", info.name));
        }
        let area = Area::ALL.iter().position(|a| *a == info.area).unwrap_or(0);
        (self.area, self.probe.open, self.nap.open, self.limits) = (Some(area), false, false, None);
        self.sel[DOCTOR] = area;
        self.finding = self.area_findings().iter().position(|f| f.check == id).unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_skips_headings_and_long_text_wraps() {
        let fact = |a: &str| Line::Fact(a.into(), "word ".repeat(40), Ink::Plain, None);
        let mut p = Page::new("T", "", vec![Line::Head("A".into()), fact("one"), Line::Gap, Line::Head("B".into()), fact("two")]);
        assert_eq!(p.sel, 1);
        p.move_by(1);
        assert_eq!(p.sel, 4);
        p.move_by(5);
        assert_eq!(p.sel, 4);
        p.move_by(-9);
        assert_eq!(p.sel, 1);
        let rows = p.rows(60);
        assert!(rows.len() > 9 && rows.iter().all(|r| width(&r.2) <= 60), "{rows:?}");
        Page::new("T", "", vec![]).move_by(1);
    }
}
