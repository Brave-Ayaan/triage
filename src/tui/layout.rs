//! Draws the panels of the Dashboard and of X-RAY's right column where the layout says, and lets the user
//! arrange them with the mouse or the keys. The grid, the files and the rules are in `core/layout.rs`.

use super::app::{App, DASH, XRAY};
use super::fx::mix;
use super::keys::Action;
use super::modal::{Modal, Typing};
use super::screens::{board, dashboard, xray};
use super::ui::{Hit, Ui, bold, fg, window, wrap};
use crate::core::energy;
use crate::core::fmt::{count, dec};
use crate::core::layout::{self, Info, Layout, Panel, Surface, Widget};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::cell::Cell;

/// The panels while the user arranges them. Nothing is saved before the key s.
pub struct Edit {
    surface: Surface,
    list: Vec<Panel>,
    sel: usize,
    /// Where the selected panel was before it was moved. `None` once it is placed.
    from: Option<Rect>,
    drag: Option<Drag>,
    /// The screen the grid covers. Only drawing knows it.
    area: Cell<Rect>,
}

/// What the mouse holds.
#[derive(Clone, Copy)]
struct Drag {
    /// Where it was pressed.
    at: (u16, u16),
    /// The panel then.
    was: Rect,
    grip: Grip,
}

/// The edges that follow. None of them moves the whole panel.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Grip {
    left: bool,
    right: bool,
    bottom: bool,
}

/// One coordinate after a move, kept between 0 and `most`.
fn shift(v: u16, d: i32, most: u16) -> u16 {
    (v as i32 + d).clamp(0, most as i32) as u16
}

/// A panel after some steps, inside the grid and at least one step large.
fn moved(r: Rect, (dx, dy): (i32, i32), g: Grip, (cols, rows): (u16, u16)) -> Rect {
    if g == Grip::default() {
        return Rect { x: shift(r.x, dx, cols - r.width), y: shift(r.y, dy, rows - r.height), ..r };
    }
    let left = if g.left { shift(r.x, dx, r.right() - 1) } else { r.x };
    let right = if g.right { shift(r.right(), dx, cols).max(left + 1) } else { r.right() };
    let bottom = if g.bottom { shift(r.bottom(), dy, rows).max(r.y + 1) } else { r.bottom() };
    Rect::new(left, r.y, right - left, bottom - r.y)
}

impl Edit {
    /// What keeps the selected panel from staying where it is.
    fn trouble(&self) -> Option<String> {
        let p = self.list.get(self.sel)?;
        if let Some(k) = layout::collision(&self.list, self.sel) {
            return Some(format!("{} is in the way", self.list[k].show.info().title));
        }
        let fits = p.show.fits(layout::to_screen(self.area.get(), self.surface, p.at));
        (!fits).then(|| format!("{} needs more room than this", p.show.info().title))
    }

    fn put(&mut self, at: Rect) {
        let Some(p) = self.list.get_mut(self.sel) else { return };
        self.from = Some(self.from.unwrap_or(p.at)).filter(|f| *f != at);
        p.at = at;
    }

    /// Lets go of the selected panel. One that cannot stay here stays in the user's hand.
    fn place(&mut self) -> Result<(), String> {
        match self.trouble().filter(|_| self.from.is_some()) {
            Some(e) => Err(e),
            None => {
                self.from = None;
                Ok(())
            }
        }
    }

    fn back(&mut self) {
        if let (Some(f), Some(p)) = (self.from.take(), self.list.get_mut(self.sel)) {
            p.at = f;
        }
    }

    fn message(&self) -> String {
        let Some(p) = self.list.get(self.sel) else { return "No panels here. Press a to add one".into() };
        let what = format!("{} · {} × {} steps", p.show.info().title, p.at.width, p.at.height);
        match (self.trouble(), self.from) {
            (Some(e), _) => format!("{e}. Move on, or press esc to leave"),
            (_, Some(_)) => format!("{what} · enter places it here"),
            _ => format!("{what} · tab goes to the next panel, r resets the layout"),
        }
    }
}

impl App {
    /// The text of the message line while panels are arranged.
    pub fn edit_message(&self) -> Option<String> {
        self.edit.as_ref().map(Edit::message)
    }

    /// Whether the Dashboard shows something that needs X-RAY's readings.
    pub fn dash_detail(&self) -> bool {
        let list = self.edit.as_ref().map(|e| &e.list).or(self.layout.list(Surface::Dash));
        self.tab == DASH && list.is_some_and(|l| l.iter().any(|p| part(p.show).is_some() || matches!(p.show, Widget::Power | Widget::Cost)))
    }

    /// Starts to arrange the panels of the screen that is open. Says why when it cannot.
    pub fn start_edit(&mut self) -> bool {
        let surface = if self.tab == XRAY { Surface::Side } else { Surface::Dash };
        if self.tab == XRAY && (self.xray.zoom || self.tour.is_some()) {
            self.say("Go back to the whole board first, with esc");
            return false;
        }
        let Some(area) = self.canvas.get().filter(|c| c.0 == surface).map(|c| c.1) else {
            self.say("Make the window larger to arrange the panels: they are stacked now, because there is little room");
            return false;
        };
        let list = match self.layout.list(surface) {
            Some(l) => l.clone(),
            None => layout::from_screen(usual(self, surface, area, true), surface, area),
        };
        self.xray.hot = false;
        self.event = None;
        self.edit = Some(Edit { surface, list, sel: 0, from: None, drag: None, area: Cell::new(area) });
        true
    }

    pub fn edit_key(&mut self, k: &KeyEvent) {
        let help = self.keys.find(k) == Some(Action::Help);
        let Some(e) = &mut self.edit else { return };
        self.event = None;
        let by = match k.code {
            KeyCode::Left => (-1, 0),
            KeyCode::Right => (1, 0),
            KeyCode::Up => (0, -1),
            KeyCode::Down => (0, 1),
            _ => (0, 0),
        };
        if by != (0, 0) {
            let Some(p) = e.list.get(e.sel).copied() else { return };
            let size = k.modifiers.contains(KeyModifiers::SHIFT);
            let grip = Grip { right: size, bottom: size, left: false };
            let at = moved(p.at, by, grip, e.surface.grid());
            let smaller = at.width < p.at.width || at.height < p.at.height;
            if smaller && !p.show.fits(layout::to_screen(e.area.get(), e.surface, at)) {
                return self.say(format!("{} needs at least this much room", p.show.info().title));
            }
            return e.put(at);
        }
        match k.code {
            KeyCode::Esc => {
                self.edit = None;
                self.say("The layout stays as it was");
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                if e.sel < e.list.len() {
                    e.list.remove(e.sel);
                    (e.from, e.drag) = (None, None);
                    e.sel = e.sel.min(e.list.len().saturating_sub(1));
                }
            }
            KeyCode::Char('r') => self.reset_layout(),
            _ if help => self.open(Modal::Help(0)),
            // The rest starts from a panel that has its place.
            _ => {
                let from = e.from.is_some();
                if let Err(t) = e.place() {
                    return self.say(format!("{t}. Move the panel to a free place first"));
                }
                match k.code {
                    KeyCode::Tab | KeyCode::BackTab if !e.list.is_empty() => {
                        let n = e.list.len();
                        e.sel = (e.sel + if k.code == KeyCode::Tab { 1 } else { n - 1 }) % n;
                    }
                    KeyCode::Char('a') => self.open(Modal::Widgets(0)),
                    KeyCode::Char('l') => self.pick_layout(),
                    KeyCode::Char('s') => self.save_edit(),
                    KeyCode::Enter if from => {}
                    _ => self.say("You are arranging the panels: s saves, esc leaves without saving"),
                }
            }
        }
    }

    /// The mouse on panels. Returns whether that is all the event does.
    pub fn edit_mouse(&mut self, e: &MouseEvent) -> bool {
        let hit = self.hits.iter().rev().find(|(r, _)| r.contains((e.column, e.row).into())).copied();
        match e.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.grab = None;
                let Some(edit) = &mut self.edit else {
                    // Only a drag that follows starts anything.
                    self.grab = match hit {
                        Some((r, Hit::Panel(i))) => Some((i, (e.column, e.row), r)),
                        _ => None,
                    };
                    return false;
                };
                self.poke = self.now;
                self.event = None;
                match hit {
                    Some((r, Hit::Panel(i))) => {
                        if i != edit.sel && edit.place().is_err() {
                            edit.back();
                        }
                        edit.sel = i;
                        edit.take((e.column, e.row), r);
                    }
                    Some((_, Hit::Edit(c))) => self.edit_key(&KeyEvent::new(c, KeyModifiers::NONE)),
                    Some((_, Hit::Strip | Hit::Do(Action::Help))) => return false,
                    Some((_, Hit::Tab(_))) => self.say("You are arranging the panels: s saves, esc leaves without saving"),
                    _ => {}
                }
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                self.poke = self.now;
                if let Some((i, at, r)) = self.grab.take()
                    && self.start_edit()
                    && let Some(edit) = self.edit.as_mut().filter(|x| i < x.list.len())
                {
                    edit.sel = i;
                    edit.take(at, r);
                }
                // Without an open edit the drag belongs to whatever is below, such as the 3D model.
                let Some(edit) = &mut self.edit else { return false };
                let Some(d) = edit.drag else { return true };
                let ((cols, rows), area) = (edit.surface.grid(), edit.area.get());
                let steps = |to: u16, from: u16, of: u16, room: u16| {
                    ((to as i32 - from as i32) as f32 * of as f32 / room.max(1) as f32).round() as i32
                };
                let by = (steps(e.column, d.at.0, cols, area.width + 1), steps(e.row, d.at.1, rows, area.height));
                edit.put(moved(d.was, by, d.grip, (cols, rows)));
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.grab = None;
                if let Some(edit) = self.edit.as_mut().filter(|x| x.drag.is_some()) {
                    edit.drag = None;
                    if let Err(t) = edit.place() {
                        edit.back();
                        self.say(format!("{t}, so the panel went back"));
                    }
                }
                self.edit.is_some()
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => self.edit.is_some(),
            _ => false,
        }
    }

    fn save_edit(&mut self) {
        let name = self.cfg.dash.layout.clone();
        // A file that could not be read is not overwritten.
        if !layout::is_shipped(&name) && self.layout_problem.is_none() {
            if let Err(e) = self.save_layout(&name) {
                self.say(e);
            }
            return;
        }
        self.open(Modal::Type(Typing {
            title: "SAVE THE LAYOUT",
            help: "The shipped layouts stay as they are, so yours needs a name in small letters, such as work.".into(),
            text: String::new(),
            done: |a, name| {
                if layout::names(&a.paths.layouts()).iter().any(|n| n == name) {
                    return Err("There is a layout with this name already".into());
                }
                a.save_layout(name)
            },
        }));
    }

    fn save_layout(&mut self, name: &str) -> Result<(), String> {
        let Some(e) = &self.edit else { return Ok(()) };
        let mut l = self.layout.clone();
        l.set(e.surface, e.list.clone());
        layout::save(name, &l, &self.paths.layouts())?;
        self.edit = None;
        self.use_layout(name);
        Ok(())
    }

    /// Switches to a layout and remembers it.
    pub fn use_layout(&mut self, name: &str) {
        self.edit = None;
        self.layouts = layout::names(&self.paths.layouts());
        self.set_config("dash", "layout", name);
        if self.cfg.dash.layout == name && self.layout_problem.is_none() {
            self.say(format!("The layout is {name}"));
        }
    }

    pub fn reset_layout(&mut self) {
        self.use_layout(layout::DEFAULT);
        // Also when the settings file cannot be written.
        (self.layout, self.layout_problem) = (Layout::default(), None);
    }

    pub fn load_layout(&mut self) {
        (self.layout, self.layout_problem) = layout::chosen(&self.cfg, &self.paths.layouts());
        if let Some(e) = self.layout_problem.clone() {
            self.say(e);
        }
    }

    pub fn pick_layout(&mut self) {
        self.layouts = layout::names(&self.paths.layouts());
        let at = self.layouts.iter().position(|n| *n == self.cfg.dash.layout).unwrap_or(0);
        self.open(Modal::Layouts(at));
    }

    /// The selected layout shows at once while the list is open.
    pub fn try_layout(&mut self, i: usize) {
        let Some(name) = self.layouts.get(i) else { return };
        match layout::load(name, &self.paths.layouts()) {
            Ok(l) => self.layout = l,
            Err(e) => {
                self.layout = Layout::default();
                self.say(e);
            }
        }
    }

    pub fn addable(&self) -> Vec<&'static Info> {
        self.edit.as_ref().map(|e| layout::addable(&e.list, e.surface)).unwrap_or_default()
    }

    pub fn add_widget(&mut self, i: usize) {
        let Some(show) = self.addable().get(i).map(|i| i.widget) else { return };
        let Some(e) = &mut self.edit else { return };
        match layout::free_place(&e.list, show, e.surface, e.area.get()) {
            Some(at) => {
                e.list.push(Panel { show, at });
                e.sel = e.list.len() - 1;
                self.close();
            }
            None => self.say(format!("There is no free place for {}. Make a panel smaller or remove one", show.info().title)),
        }
    }
}

impl Edit {
    /// The mouse takes the selected panel, which is at `r` on the screen. The title moves it, the other
    /// edges change its size.
    fn take(&mut self, at: (u16, u16), r: Rect) {
        let Some(p) = self.list.get(self.sel) else { return };
        let below = at.1 > r.y;
        let grip = Grip { left: below && at.0 == r.x, right: below && at.0 + 1 >= r.right(), bottom: at.1 + 1 >= r.bottom() };
        self.drag = Some(Drag { at, was: p.at, grip });
    }
}

// -------------------------------------------------------------------- drawing

/// Which panels a screen shows when no layout says otherwise, and where.
fn usual(a: &App, s: Surface, r: Rect, wide: bool) -> Vec<(Widget, Rect)> {
    match s {
        Surface::Dash => dashboard::places(a, r, wide),
        Surface::Side => board::side_places(r),
    }
}

/// `grid` is false where the window is too small for panels next to each other.
pub fn draw(ui: &mut Ui, s: Surface, r: Rect, grid: bool) {
    let a = ui.app;
    let picking = matches!(a.modal, Some(Modal::Layouts(_)));
    if let Some(e) = a.edit.as_ref().filter(|e| e.surface == s && !picking) {
        return edit(ui, e, r, grid);
    }
    // These explain themselves in the usual column.
    let told = s == Surface::Side && (a.xray.hot || a.stress.is_some() || a.beat().is_some());
    let own = a.layout.list(s).filter(|_| !told);
    let p = match own {
        Some(l) => layout::place(l, s, r),
        None => layout::Placed { at: usual(a, s, r, grid), grid, hidden: 0 },
    };
    a.canvas.set(p.grid.then_some((s, r)));
    for (i, (w, r)) in p.at.iter().enumerate() {
        if p.grid && !told {
            ui.hit(*r, Hit::Panel(i));
        }
        widget(ui, *w, *r, grid);
    }
    let t = ui.t();
    if p.at.is_empty() && p.hidden == 0 {
        let key = a.keys.label(Action::Export);
        ui.center(r, r.y + r.height / 2, &format!("This layout is empty. {key} adds panels"), fg(t.dim));
    }
    if p.hidden > 0 {
        let s = format!(" {} in a larger window ", count(p.hidden as u64, "more panel"));
        ui.right(r.right().saturating_sub(2), r.bottom() - 1, s, fg(t.dim));
    }
}

/// Instead of the panels while they are arranged and the window has no room for them.
pub fn too_small(ui: &mut Ui, r: Rect) {
    ui.empty(r, &[], &["Make the window larger to go on arranging", "esc leaves without saving"]);
}

/// The panels on their grid, the selected one on top.
fn edit(ui: &mut Ui, e: &Edit, r: Rect, grid: bool) {
    let t = ui.t();
    if !grid {
        return too_small(ui, r);
    }
    e.area.set(r);
    let (cols, rows) = e.surface.grid();
    for (x, y) in (0..cols).step_by(cols as usize / 12).flat_map(|x| (0..rows).map(move |y| (x, y))) {
        let at = layout::to_screen(r, e.surface, Rect::new(x, y, 1, 1));
        ui.text(at.x, at.y, "·", fg(t.border));
    }
    let clicks = ui.hits.len();
    let order = (0..e.list.len()).filter(|i| *i != e.sel).chain((e.sel < e.list.len()).then_some(e.sel));
    let at: Vec<(usize, Rect)> = order.map(|i| (i, layout::to_screen(r, e.surface, e.list[i].at))).collect();
    for (i, at) in &at {
        let show = e.list[*i].show;
        if show == Widget::Medi {
            // It has no border of its own to take hold of.
            ui.panel(*at, "MEDI", "");
        }
        widget(ui, show, *at, true);
        let ink = match *i == e.sel {
            true if e.trouble().is_some() => t.pink,
            true if e.from.is_some() => t.amber,
            true => t.accent,
            false => mix(t.border, t.soft, 0.3),
        };
        let edge = |p: &ratatui::layout::Position| p.x == at.x || p.x + 1 == at.right() || p.y == at.y || p.y + 1 == at.bottom();
        for p in at.intersection(ui.buf.area).positions().filter(edge) {
            ui.buf[p].set_fg(ink);
        }
        if at.width > 1 && at.height > 1 {
            ui.text(at.right() - 1, at.bottom() - 1, "◢", fg(ink));
        }
    }
    // Rows and buttons inside the panels do nothing now.
    ui.hits.truncate(clicks);
    at.iter().for_each(|(i, at)| ui.hit(*at, Hit::Panel(*i)));
}

/// The part of X-RAY a small panel shows.
fn part(w: Widget) -> Option<xray::Part> {
    use xray::Part::*;
    Some(match w {
        Widget::PartCpu => Cpu,
        Widget::PartGpu => Gpu,
        Widget::PartRam => Ram,
        Widget::PartDrive => Drive,
        Widget::PartNet => Net,
        Widget::PartBattery => Battery,
        Widget::PartPower => Vrm,
        Widget::PartFan => Fan,
        _ => return None,
    })
}

fn widget(ui: &mut Ui, w: Widget, r: Rect, wide: bool) {
    // One line of cores is what the Dashboard shows in a small window.
    if w == Widget::Cores && r.height == 1 {
        return dashboard::core_line(ui, r);
    }
    if !w.fits(r) {
        // Only while the user makes it smaller.
        ui.panel(r, w.info().title, "");
        return;
    }
    if let Some(p) = part(w) {
        return mini(ui, r, p);
    }
    match w {
        Widget::Cpu | Widget::Gpu | Widget::Ram | Widget::Disk | Widget::Network => {
            dashboard::tile(ui, w as usize, r, r.width >= 18 && r.height >= 8)
        }
        Widget::Cores => dashboard::cores(ui, r),
        // The compact list has shorter headings, but wider columns.
        Widget::Apps => dashboard::apps(ui, r, wide || r.width < 70),
        Widget::Findings => dashboard::findings(ui, r),
        Widget::Shortcuts => dashboard::shortcuts(ui, r),
        Widget::Activity => dashboard::activity(ui, r),
        Widget::Medi => dashboard::medi(ui, r),
        Widget::Busiest => xray::busiest(ui, r, 2),
        Widget::Traces => board::legend(ui, r),
        Widget::Power => power(ui, r),
        Widget::Cost => cost(ui, r),
        _ => pulse(ui, r),
    }
}

/// One part of the X-RAY board: its numbers, and a bar when it has a load.
fn mini(ui: &mut Ui, r: Rect, p: xray::Part) {
    let (a, t) = (ui.app, ui.t());
    let (name, text, load) = xray::line(a, p);
    // X-RAY's readings stand still while it is paused.
    let i = ui.panel(r, name, if a.xray.paused.is_some() { "paused" } else { "" });
    if a.xray.board.is_none() {
        return ui.center(i, i.y + i.height / 2, "reading…", fg(t.dim));
    }
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let room = i.height - load.is_some() as u16;
    let lines = wrap(&text, w);
    if room == 1 {
        ui.text_in(x, i.y, w, &text, fg(t.text));
    } else {
        (i.y..i.y + room).zip(&lines).for_each(|(y, l)| _ = ui.text_in(x, y, w, l, fg(t.text)));
    }
    if let Some(v) = load {
        ui.bar(x, i.bottom() - 1, w, v, dashboard::heat(ui, v * 100.0));
    }
}

const NO_METER: &str = "n/a: the processor and the battery do not say what they draw";

/// What the whole PC draws.
fn power(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let d = a.power_draw();
    let i = ui.panel(r, "POWER", if d.is_some_and(|d| !d.battery) { "estimate" } else { "" });
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let watts = |v: f32| format!("{} W", dec(v as f64, 0));
    let Some(d) = d else {
        (i.y..i.bottom()).zip(wrap(NO_METER, w)).for_each(|(y, l)| _ = ui.text_in(x, y, w, &l, fg(t.dim)));
        return;
    };
    let at = ui.text(x, i.y, watts(d.watts), bold(t.bright));
    ui.text_in(at + 1, i.y, i.right().saturating_sub(at + 1), if d.battery { "from the battery" } else { "for the whole PC" }, fg(t.dim));
    let mut parts: Vec<String> =
        [("CPU", d.cpu), ("GPU", d.gpu)].iter().filter_map(|(n, v)| v.map(|v| format!("{n} {}", watts(v)))).collect();
    if d.rest > 0.0 {
        parts.push(format!("rest {}", watts(d.rest)));
    }
    ui.text_in(x, i.y + 1, w, &parts.join(" · "), fg(t.soft));
}

/// What running the PC like this costs.
fn cost(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let d = a.power_draw();
    let i = ui.panel(r, "ELECTRICITY COST", if d.is_some_and(|d| !d.battery) { "estimate" } else { "" });
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let Some(d) = d else {
        (i.y..i.bottom()).zip(wrap(NO_METER, w)).for_each(|(y, l)| _ = ui.text_in(x, y, w, &l, fg(t.dim)));
        return;
    };
    let hour = d.watts as f64 / 1000.0;
    for (y, (name, hours)) in (i.y..).zip([("An hour", 1.0), ("A day like this", 24.0), ("A month like this", 720.0)]) {
        ui.text(x, y, name, fg(t.dim));
        ui.right(i.right().saturating_sub(1), y, energy::cost(hour * hours, &a.cfg.power), fg(t.text));
    }
}

/// The Monitor's pulse line.
fn pulse(ui: &mut Ui, r: Rect) {
    let a = ui.app;
    let i =
        ui.panel(r, "PULSE", &a.live.back().map_or(String::new(), |s| if s.blind { "n/a".into() } else { format!("CPU {:.0}%", s.cpu) }));
    super::monitor::pulse(ui, Rect { x: i.x + 1, width: i.width.saturating_sub(2), ..i });
}

// -------------------------------------------------------------------- windows

/// The list of layouts, shown as you move.
pub fn layouts(ui: &mut Ui, sel: usize, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let room = r.height.saturating_sub(3) as usize;
    let top = window(a.layouts.len(), sel, room);
    for (i, name) in a.layouts.iter().enumerate().skip(top).take(room) {
        let about = match name.as_str() {
            layout::DEFAULT => "everything Triage shows at first",
            "minimal" => "processor, memory, drive and apps",
            "gamer" => "graphics card first, with heat and watts",
            _ => "your own",
        };
        row(ui, r, (i - top) as u16, i, i == sel, name, about);
    }
    let x = ui.button(r.x, r.bottom() - 2, "enter  USE IT", true, Hit::Enter);
    ui.button(x, r.bottom() - 2, "esc  keep the old one", false, Hit::Esc);
    if sel < a.layouts.len() && i32::from(r.width) > 60 {
        ui.right(r.right(), r.bottom() - 2, layout::words(&a.layout), fg(t.dim));
    }
}

/// The panels that can be added.
pub fn widgets(ui: &mut Ui, sel: usize, r: Rect) {
    let list = ui.app.addable();
    let room = r.height.saturating_sub(3) as usize;
    let top = window(list.len(), sel, room);
    for (i, w) in list.iter().enumerate().skip(top).take(room) {
        row(ui, r, (i - top) as u16, i, i == sel, w.title, w.about);
    }
    let x = ui.button(r.x, r.bottom() - 2, "enter  ADD", true, Hit::Enter);
    ui.button(x, r.bottom() - 2, "esc  cancel", false, Hit::Esc);
}

fn row(ui: &mut Ui, r: Rect, line: u16, i: usize, on: bool, name: &str, about: &str) {
    let t = ui.t();
    let line = Rect { x: r.x - 1, y: r.y + line, width: r.width + 2, height: 1 };
    ui.hit(line, Hit::Item(i));
    if on {
        ui.select(line);
        ui.text(r.x - 1, line.y, "▌", fg(t.accent));
    }
    ui.text_in(r.x + 1, line.y, 18, name, if on { bold(t.bright) } else { fg(t.text) });
    ui.text_in(r.x + 20, line.y, r.width.saturating_sub(20), about, fg(t.soft));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_move_and_grow_inside_the_grid() {
        let (g, r) = ((60, 24), Rect::new(10, 5, 20, 8));
        let go = |by, grip| moved(r, by, grip, g);
        assert_eq!(go((3, -2), Grip::default()), Rect::new(13, 3, 20, 8));
        assert_eq!(go((-99, 99), Grip::default()), Rect::new(0, 16, 20, 8));
        let grip = |left, right, bottom| Grip { left, right, bottom };
        assert_eq!(go((5, 5), grip(false, true, false)), Rect::new(10, 5, 25, 8), "only that edge");
        assert_eq!(go((99, 99), grip(false, true, true)), Rect::new(10, 5, 50, 19));
        assert_eq!(go((-99, -99), grip(false, true, true)), Rect::new(10, 5, 1, 1));
        assert_eq!(go((-4, 0), grip(true, false, false)), Rect::new(6, 5, 24, 8), "the right edge stays");
        assert_eq!(go((99, 0), grip(true, false, false)), Rect::new(29, 5, 1, 8));
    }
}
