//! The "free memory" window: apps to close, asked politely, and what that really gave.

use super::app::{App, DASH, Msg, XRAY};
use super::fx::Smooth;
use super::modal::Modal;
use super::ui::{Hit, Ui, bold, fg, window, wrap};
use crate::core::fmt::{size, span};
use crate::core::freeram::{self, Item, RealDesk, Step, Window};
use crate::core::sampler::{self, Ram};
use crate::win::procs;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Open,
    Asked,
    /// Why it is still there.
    Stays(String),
    Closed,
}

pub struct Row {
    pub item: Item,
    pub ticked: bool,
    pub state: State,
}

pub struct View {
    id: u32,
    pub rows: Vec<Row>,
    pub sel: usize,
    /// Memory before the first app was asked.
    pub before: Option<Ram>,
    pub ram: Ram,
    /// Memory was measured after the last one closed.
    pub settled: bool,
    /// Memory in use, in percent.
    bar: Smooth,
    /// The window is gone, so nothing needs to be watched.
    gone: Arc<AtomicBool>,
}

impl Drop for View {
    fn drop(&mut self) {
        self.gone.store(true, Relaxed);
    }
}

impl View {
    pub fn new(id: u32, items: Vec<Item>, ram: Ram) -> Self {
        let rows = items.into_iter().map(|item| Row { item, ticked: false, state: State::Open }).collect();
        let mut v =
            View { id, rows, sel: 0, before: None, ram, settled: false, bar: Smooth::default(), gone: Arc::new(AtomicBool::new(false)) };
        v.bar.jump(v.percent());
        v
    }

    fn percent(&self) -> f32 {
        self.ram.used as f32 * 100.0 / self.ram.total.max(1) as f32
    }

    fn measure(&mut self, r: Ram, now: u64) {
        self.ram = r;
        let p = self.percent();
        self.bar.set(p, now);
    }

    pub fn move_by(&mut self, d: i32) {
        self.sel = (self.sel as i32 + d).clamp(0, self.rows.len().saturating_sub(1) as i32) as usize;
    }

    /// What closing gave, once something closed.
    fn result(&self) -> Option<Vec<String>> {
        let before = self.before?;
        let closed = self.rows.iter().filter(|r| r.state == State::Closed).count();
        if closed == 0 {
            return None;
        }
        if !self.settled {
            return Some(vec!["Measuring what that gave".into()]);
        }
        let first = if self.ram.used < before.used {
            format!(
                "Actually freed: {}, measured before and after. Other programs change that number too.",
                size(before.used - self.ram.used)
            )
        } else {
            "Actually freed: nothing. Other programs took at least as much meanwhile.".into()
        };
        let cache = format!(
            "Windows now fills free memory with a cache of files and programs, {} at the moment. That is good: apps open faster, and \
             get the memory back when they need it.",
            size(self.ram.cache)
        );
        Some(vec![first, cache])
    }
}

impl App {
    /// Looks at the running apps in the background, then opens the window.
    pub fn open_ram(&mut self) {
        if !matches!(self.tab, DASH | XRAY) {
            return;
        }
        if self.apps.is_empty() {
            return self.say("Taking the first reading. Try again in a moment");
        }
        self.page_no += 1;
        let (n, apps, used, front) = (self.page_no, self.apps.clone(), self.front.clone(), procs::focused());
        self.say("Looking at the apps that use the most memory");
        self.spawn(move |tx| {
            let _ = tx.send(Msg::RamList(n, freeram::list(&apps, &used, front)));
        });
    }

    pub fn show_ram(&mut self, n: u32, items: Vec<Item>) {
        if n != self.page_no || self.modal.is_some() || !matches!(self.tab, DASH | XRAY) {
            return;
        }
        if items.is_empty() {
            return self.say("No app uses enough memory to be worth closing");
        }
        self.open(Modal::Ram(Box::new(View::new(n, items, sampler::ram()))));
    }

    /// Back from the question about one of its apps.
    pub fn back_to_ram(&mut self) {
        if let Some(v) = self.ram.take() {
            self.open(Modal::Ram(v));
        }
    }

    fn ram_view(&mut self) -> Option<&mut View> {
        match &mut self.modal {
            Some(Modal::Ram(v)) => Some(v),
            _ => self.ram.as_deref_mut(),
        }
    }

    pub fn ram_step(&mut self, id: u32, s: Step) {
        let now = self.now;
        let Some(v) = self.ram_view().filter(|v| v.id == id) else { return };
        match s {
            Step::Closed(i, r) => {
                let Some(row) = v.rows.get_mut(i).filter(|r| r.state != State::Closed) else { return };
                (row.state, row.ticked) = (State::Closed, false);
                let name = row.item.name.clone();
                v.settled = false;
                v.measure(r, now);
                self.note(format!("{name} closed"));
            }
            Step::Stays(i, why) => {
                if let Some(row) = v.rows.get_mut(i).filter(|r| r.state != State::Closed) {
                    row.state = State::Stays(why);
                }
            }
            Step::Settled(r) => {
                v.settled = true;
                v.measure(r, now);
            }
        }
    }

    /// Watches the given rows in the background, after asking them if wanted.
    fn watch_ram(&mut self, which: Vec<usize>, ask: bool) {
        let tx = self.tx.clone();
        let Some(v) = self.ram_view() else { return };
        v.before.get_or_insert_with(sampler::ram);
        let (id, gone) = (v.id, v.gone.clone());
        let list: Vec<_> = which.into_iter().map(|i| (i, v.rows[i].item.procs.clone())).collect();
        let Some(tx) = tx else { return };
        std::thread::spawn(move || {
            freeram::close_all(&RealDesk, &list, ask, &mut |s| !gone.load(Relaxed) && s.is_none_or(|s| tx.send(Msg::Ram(id, s)).is_ok()));
        });
    }

    /// The user said yes to ending an app of the list, so its memory counts too.
    pub fn ram_ending(&mut self, procs: &[(u32, i64)]) {
        let at = self.ram_view().and_then(|v| v.rows.iter().position(|r| r.item.procs == procs));
        if let Some(i) = at {
            self.watch_ram(vec![i], false);
        }
    }
}

pub fn key(app: &mut App, code: KeyCode) {
    let Some(Modal::Ram(v)) = &mut app.modal else { return };
    let Some(r) = v.rows.get_mut(v.sel) else { return };
    let name = r.item.name.clone();
    match code {
        KeyCode::Char(' ') => match (&r.state, r.item.window) {
            (State::Closed, _) => app.say(format!("{name} is closed")),
            (State::Asked, _) => app.say(format!("{name} was asked already")),
            (_, Window::Own) => r.ticked ^= true,
            _ => app.say(format!("{name} cannot be asked to close. x ends it, after a question")),
        },
        KeyCode::Char('x') => match (&r.state, r.item.window) {
            (State::Closed, _) => app.say(format!("{name} is closed")),
            (State::Open, Window::Own) => app.say(format!("Ask {name} to close first: tick it with space, then enter")),
            (State::Asked, _) => app.say(format!("{name} has 10 seconds to close by itself")),
            _ => {
                let (path, procs) = (r.item.path.clone(), r.item.procs.clone());
                let Some(Modal::Ram(v)) = app.modal.take() else { return };
                app.ask_end_app(name, &path, procs);
                // Not asked, because it belongs to Windows after all.
                if app.modal.is_none() { app.modal = Some(Modal::Ram(v)) } else { app.ram = Some(v) }
            }
        },
        KeyCode::Enter => {
            let which: Vec<usize> = (0..v.rows.len()).filter(|i| v.rows[*i].ticked).collect();
            if which.is_empty() {
                return app.say("Nothing is ticked. Tick an app with space first");
            }
            for i in &which {
                (v.rows[*i].ticked, v.rows[*i].state) = (false, State::Asked);
            }
            app.watch_ram(which, true);
        }
        _ => {}
    }
}

pub fn draw(ui: &mut Ui, v: &View, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let part = ui.glide(v.bar);
    let text = format!("{} of {} in use", size((part as f64 / 100.0 * v.ram.total as f64) as u64), size(v.ram.total));
    ui.text(r.x, r.y + 1, "MEMORY", bold(t.dim));
    ui.right(r.right(), r.y + 1, &text, bold(t.bright));
    ui.bar(r.x + 8, r.y + 1, r.width.saturating_sub(34), part / 100.0, t.accent);

    // Right edge of the memory column, then the two columns of facts.
    let used = r.right().saturating_sub(13);
    let risk = used.saturating_sub(18);
    let mem = risk - 2;
    let y = r.y + 3;
    ui.text(r.x + 5, y, "APP", bold(t.dim));
    ui.right(mem, y, "MEMORY", bold(t.dim));
    ui.text(risk, y, "UNSAVED WORK?", bold(t.dim));
    ui.text(used, y, "LAST USED", bold(t.dim));

    let y = r.bottom() - 2;
    let intro = vec![
        "Each app is asked as with its X, so it can ask you to save. Nothing is forced.".to_string(),
        "Last used: when Triage last saw it in front. Not listed: Triage, its terminal, Windows, and what Triage may not look into.".into(),
    ];
    let waiting = v.rows.iter().any(|r| r.state == State::Asked);
    let more = v.result().unwrap_or(if waiting {
        vec!["Asked. Each app has 10 seconds, or as long as you need to answer it.".into()]
    } else {
        intro
    });
    let mut foot: Vec<(String, _)> = Vec::new();
    if let Some(s) = v.rows.get(v.sel) {
        foot.extend(wrap(&about(s), r.width).into_iter().map(|l| (l, t.text)));
    }
    for (i, l) in more.iter().enumerate() {
        let ink = if v.settled && i == 0 && v.result().is_some() { t.green } else { t.dim };
        foot.extend(wrap(l, r.width).into_iter().map(|l| (l, ink)));
    }
    let list = Rect { y: r.y + 4, height: (y - 1).saturating_sub(r.y + 5 + foot.len() as u16), ..r };
    let top = window(v.rows.len(), v.sel, list.height as usize);
    for (y, (i, row)) in (list.y..list.bottom()).zip(v.rows.iter().enumerate().skip(top)) {
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        let on = i == v.sel;
        if on {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        let closed = row.state == State::Closed;
        let mark = match row.item.window {
            _ if closed => " ✓ ",
            Window::Own if row.ticked => "[■]",
            Window::Own => "[ ]",
            _ => " · ",
        };
        ui.text(r.x + 1, y, mark, fg(if closed { t.green } else { t.accent }));
        let ink = match () {
            _ if closed => fg(t.faint),
            _ if on => bold(t.bright),
            _ => fg(t.text),
        };
        ui.text_in(r.x + 5, y, mem.saturating_sub(r.x + 14), &row.item.name, ink);
        ui.right(mem, y, size(row.item.mem), fg(if closed { t.faint } else { t.text }));
        let (text, ink) = match &row.state {
            State::Closed => ("closed", t.green),
            State::Asked => ("asked to close", t.amber),
            State::Stays(_) => ("still running", t.amber),
            State::Open => match (row.item.document, row.item.window) {
                (Some(true), _) => ("document open", t.amber),
                (_, Window::Own | Window::Store) => ("has a window", t.amber),
                (None, _) => ("n/a", t.dim),
                _ => ("none seen", t.dim),
            },
        };
        ui.text(risk, y, text, fg(ink));
        let ago = row.item.used.map(|u| (a.clock - u).max(0) as u64);
        let ago = ago.map_or("n/a".into(), |s| if s < 60 { "just now".into() } else { format!("{} ago", span(s)) });
        ui.text_in(used, y, 13, &ago, fg(t.dim));
    }
    let below = v.rows.len().saturating_sub(top + list.height as usize);
    if below > 0 || top > 0 {
        let s = if below > 0 { format!("↓ {below} more") } else { format!("↑ {top} more") };
        ui.right(r.right(), list.bottom(), s, bold(t.amber));
    }
    for (y, (l, ink)) in (list.bottom() + 1..).zip(foot) {
        ui.text(r.x, y, l, fg(ink));
    }
    let main = v.rows.iter().any(|r| r.ticked);
    let x = ui.button(r.x, y, "enter  CLOSE TICKED", main, Hit::Enter);
    let x = ui.button(x, y, if v.before.is_some() { "esc  done" } else { "esc  cancel" }, false, Hit::Esc);
    ui.text_in(x, y, r.right().saturating_sub(x), "space tick · x end", fg(t.dim));
}

/// One sentence about the selected app.
fn about(r: &Row) -> String {
    let n = &r.item.name;
    match (&r.state, r.item.window, r.item.document) {
        (State::Closed, ..) => format!("{n} is closed."),
        (State::Asked, ..) => format!("{n} was asked to close. It may ask you to save first."),
        (State::Stays(why), ..) => format!("{n}: {why}. x ends it, and then unsaved work is lost."),
        (_, Window::None, _) => format!("{n} has no window, so it cannot be asked to close. x ends it, without saving anything."),
        (_, Window::Store, _) => {
            format!("{n} is a Store app. Windows holds its window, so close that yourself. x ends it, without saving.")
        }
        (_, _, Some(true)) => format!("{n} has a document open. It may have unsaved work."),
        (_, _, Some(false)) => format!("{n} has a window, and Triage saw no document open. Some work may still be unsaved."),
        (_, _, None) => format!("{n} has a window, and Windows does not show its files. It may have unsaved work."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::snapshot::GB;

    #[test]
    fn the_result_is_what_was_measured() {
        let ram = |used| Ram { used: used * GB, cache: 7 * GB, total: 32 * GB };
        let mut v = View::new(1, vec![Item::default(), Item::default()], ram(20));
        assert!(v.result().is_none() && v.rows.iter().all(|r| !r.ticked));
        v.before = Some(ram(20));
        assert!(v.result().is_none(), "nothing closed yet");
        v.rows[0].state = State::Closed;
        assert!(v.result().unwrap()[0].starts_with("Measuring"));
        (v.settled, v.ram) = (true, ram(18));
        let r = v.result().unwrap();
        assert!(r[0].contains(&size(2 * GB)) && r[0].contains("Other programs") && r[1].contains("cache"), "{r:?}");
        v.ram = ram(21);
        assert!(v.result().unwrap()[0].contains("nothing"));
    }
}
