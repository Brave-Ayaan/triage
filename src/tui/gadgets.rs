//! The tab of the widgets on the desktop: a switch for each, and how it looks.

use super::app::{App, WIDGETS, sentence};
use super::screens::split;
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use super::widget::{self, Card, Facts, Row, tone};
use crate::core::gadget::{self, ALL, Gadget, Opt, SECONDS};
use crate::core::meter::Reading;
use crate::core::snapshot::GB;
use crate::core::watch::control::Life;
use crate::core::watch::{Mode, whole};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use std::collections::{HashMap, VecDeque};

/// The first row stands for all of them.
pub const ROWS: usize = ALL.len() + 1;

fn of(sel: usize) -> Option<Gadget> {
    sel.checked_sub(1).and_then(|i| ALL.get(i)).map(|i| i.gadget)
}

const OPTS: [(char, &str, Opt); 4] =
    [('l', "Look", Opt::Look), ('s', "Size", Opt::Size), ('c', "Colour", Opt::Color), ('b', "Background", Opt::Back)];

/// What can be chosen for a row: key, name and value.
fn options(app: &App, g: Option<Gadget>) -> Vec<(char, &'static str, String)> {
    let mut v = vec![];
    for (key, name, o) in OPTS {
        let useless = match g {
            None => o == Opt::Look,
            Some(Gadget::Medi) => matches!(o, Opt::Color | Opt::Back),
            Some(g) => o == Opt::Look && g.info().looks.len() < 2,
        };
        if !useless {
            let word = gadget::choice(&app.cfg, g, o);
            v.push((key, name, if gadget::follows(&app.cfg, g, o) { format!("{word} (as all)") } else { word.into() }));
        }
    }
    if g.is_none() {
        let w = &app.cfg.widget;
        v.push(('t', "New numbers", format!("every {} s", w.seconds)));
        v.push(('m', "Mouse moves them", if w.locked { "no" } else { "yes" }.into()));
        v.push(('r', "Put in order", String::new()));
    }
    v
}

impl App {
    /// Makes the desktop follow what was just saved.
    fn widgets_changed(&mut self) {
        if let Err(e) = widget::follow(&self.paths, &self.cfg) {
            self.say(sentence(&e));
        }
    }

    /// All widgets on the desktop, on or off.
    pub fn toggle_widget(&mut self) {
        let on = !self.cfg.widget.on;
        self.set_config("widget", "on", on);
        // When nothing was saved, the reason is on the screen.
        if self.cfg.widget.on == on {
            self.widgets_changed();
            self.say(if on { "The widgets are on your desktop, below your windows" } else { "The widgets leave the desktop" });
        }
    }

    fn toggle_gadget(&mut self, g: Gadget) {
        // While all are hidden, choosing one means that it should be seen.
        let on = !(self.cfg.widget.on && g.wanted(&self.cfg));
        self.set_config(&g.section(), "on", on);
        if on && !self.cfg.widget.on {
            self.set_config("widget", "on", true);
        }
        self.widgets_changed();
    }
}

/// Behind the rows come the switches, and then the keys of the options.
const SWITCH: usize = 100;
const KEY: usize = 200;

pub fn click(app: &mut App, i: usize) {
    if i >= KEY {
        return change(app, KeyCode::Char((i - KEY) as u8 as char));
    }
    app.sel[WIDGETS] = i % SWITCH;
    if i >= SWITCH {
        change(app, KeyCode::Char(' '));
    }
}

/// Keys of this tab. Whether it was one of them.
pub fn key(app: &mut App, k: &KeyEvent) -> bool {
    if app.tab != WIDGETS || app.panel.0 {
        return false;
    }
    match k.code {
        // Moving works as in every list.
        KeyCode::Char('j' | 'k') => return false,
        KeyCode::Esc => app.leave(),
        KeyCode::Enter | KeyCode::Char(' ') if app.held => {}
        KeyCode::Char(c) if c != ' ' && !options(app, of(app.sel[WIDGETS])).iter().any(|o| o.0 == c) => return app.view_key(k),
        KeyCode::Enter | KeyCode::Char(_) if !app.held => change(app, k.code),
        KeyCode::Char(_) => {}
        _ => return false,
    }
    true
}

fn change(app: &mut App, code: KeyCode) {
    let g = of(app.sel[WIDGETS]);
    match code {
        KeyCode::Enter | KeyCode::Char(' ') => match g {
            Some(g) => app.toggle_gadget(g),
            None => app.toggle_widget(),
        },
        KeyCode::Char(c) if options(app, g).iter().any(|o| o.0 == c) => {
            let section = g.map_or("widget".into(), |g| g.section());
            match OPTS.iter().find(|o| o.0 == c) {
                Some((_, _, o)) => app.set_config(&section, o.key(), gadget::next(&app.cfg, g, *o)),
                None if c == 't' => {
                    let now = app.cfg.widget.seconds;
                    let next = SECONDS.into_iter().find(|s| *s > now).unwrap_or(SECONDS[0]);
                    app.set_config("widget", "seconds", next as i64);
                }
                None if c == 'm' => app.set_config("widget", "locked", !app.cfg.widget.locked),
                None => match widget::tidy(&app.paths) {
                    Ok(()) => app.say("All widgets are back in a column at the right"),
                    Err(e) => app.say(sentence(&e)),
                },
            }
            app.widgets_changed();
        }
        _ => {}
    }
}

/// A made-up PC, so the example shows something also where Windows tells nothing.
pub fn example(g: Gadget) -> (Reading, HashMap<Gadget, VecDeque<f32>>) {
    let two = |a: &str, p: f32, m: u64| (a.to_string(), p, m * GB / 10);
    let reading = Reading {
        cpu: Some(38.0),
        mhz: 3400.0,
        cores: [70, 32, 18, 55, 8, 12, 91, 24].map(|c| c as f32).to_vec(),
        temps: [Some(61.0), Some(74.0), Some(43.0)],
        gpu: Some(78.0),
        ram: (14 * GB, 32 * GB),
        vram: (6 * GB, 8 * GB),
        disk: Some(12.0),
        disk_bps: (3.4e6, 9.1e5),
        net_bps: (1.9e6, 1.2e5),
        drives: vec![('C', 310 * GB, 954 * GB), ('D', 90 * GB, 1024 * GB)],
        battery: Some((83, false)),
        watts: Some(14.0),
        programs: vec![two("Browser", 12.0, 19), two("Code Editor", 7.0, 11), two("Chat", 2.0, 9), two("Music", 1.0, 3)],
    };
    let wave = |i: i32| 38.0 + 24.0 * (i as f32 * 0.35).sin() + 14.0 * (i as f32 * 0.9).cos();
    let much = if g == Gadget::Network { 1e5 } else { 1.0 };
    (reading, HashMap::from([(g, (0..72).map(|i| wave(i) * much).collect())]))
}

fn example_card(app: &App, g: Gadget) -> Card {
    let (reading, past) = example(g);
    let life = if whole(&app.cfg) == Mode::Off { Life::Off } else { Life::Running };
    widget::card(g, &Facts { cfg: &app.cfg, reading: &reading, past: &past, alerts: &[], life, now: app.clock, uptime: 200_000 })
}

pub fn draw(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let sel = a.sel[WIDGETS];
    let (r, side) = split(r, (r.width * 2 / 5).min(48));
    let on = ALL.iter().filter(|i| i.gadget.wanted(&a.cfg)).count();
    let i = ui.panel(r, "DESKTOP WIDGETS", &format!("{on} of {}{}", ALL.len(), if a.cfg.widget.on { "" } else { ", hidden" }));
    let r = Rect { x: i.x + 1, width: i.width.saturating_sub(2), ..i };
    let left = r.width;
    let room = r.height as usize;
    let top = window(ROWS, sel, room);
    let all_on = a.cfg.widget.on;
    for i in (0..ROWS).skip(top).take(room) {
        let line = Rect { x: r.x - 1, y: r.y + (i - top) as u16, width: left + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        if i == sel {
            ui.select(line);
            ui.text(r.x - 1, line.y, "▌", fg(t.accent));
        }
        let (name, on) = of(i).map_or(("ALL WIDGETS", all_on), |g| (g.info().title, g.wanted(&a.cfg)));
        let live = all_on && on;
        let ink = if i == sel { bold(t.bright) } else { fg(if live { t.text } else { t.dim }) };
        ui.text_in(r.x + 1, line.y, left - 7, name, ink);
        // Chosen, but hidden with all the others.
        let st = match (on, all_on) {
            (true, true) => bold(t.ink).bg(t.green),
            (true, false) => fg(t.soft).bg(t.surface),
            _ => fg(t.dim).bg(if i == sel { t.border } else { t.surface }),
        };
        ui.hit(Rect { x: r.x + left - 5, width: 5, ..line }, Hit::Item(SWITCH + i));
        ui.right(r.x + left, line.y, if on { " ON " } else { " OFF" }, st);
    }

    let g = of(sel);
    let i = ui.panel(side, g.map_or("ALL WIDGETS", |g| g.info().title), "");
    let (x, full) = (i.x + 1, i.width.saturating_sub(2));
    let w = full.min(64);
    let mut y = i.y;
    let bottom = i.bottom().saturating_sub(2);
    let about = match g {
        None => "Between your wallpaper and your windows. Drag them, double-click opens Triage, right-click for more.",
        Some(g) => g.info().about,
    };
    for l in wrap(&sentence(about), w) {
        ui.text(x, y, l, fg(t.soft));
        y += 1;
    }
    y += 1;
    for (key, name, value) in options(a, g) {
        if y >= bottom {
            break;
        }
        ui.hit(Rect { x, y, width: w, height: 1 }, Hit::Item(KEY + key as usize));
        ui.key(x, y, &key.to_string(), t.soft);
        ui.text_in(x + 5, y, w - 5, name, fg(t.text));
        ui.right(x + w, y, value, fg(t.accent));
        y += 1;
    }
    y += 1;
    match g {
        Some(Gadget::Medi) => {}
        Some(g) if y + 4 <= bottom => show(ui, g, &example_card(a, g), Rect { x, y, width: w, height: bottom - y }),
        None if y + 2 <= bottom => {
            let text = "Only what is on gets read. While covered, they rest. The watcher starts them with Windows.";
            for l in wrap(text, w) {
                if y < bottom {
                    ui.text(x, y, l, fg(t.dim));
                }
                y += 1;
            }
            gallery(ui, Rect { x, y: y + 1, width: full, height: bottom.saturating_sub(y + 1) });
        }
        _ => {}
    }
    let on = g.map_or(all_on, |g| all_on && g.wanted(&a.cfg));
    ui.button(x, i.bottom() - 1, if on { "space  HIDE" } else { "space  SHOW" }, true, Hit::Space);
}

/// Examples of all that are chosen, side by side, as many as fit.
fn gallery(ui: &mut Ui, r: Rect) {
    let a = ui.app;
    let (across, gap) = ((r.width + 2) / 34, 2);
    if across == 0 {
        return;
    }
    let w = (r.width - gap * (across - 1)) / across;
    let mut ends = vec![r.y; across as usize];
    for g in ALL.iter().map(|i| i.gadget).filter(|g| *g != Gadget::Medi && g.wanted(&a.cfg)) {
        let c = example_card(a, g);
        let h = tall(&c);
        // The shortest column takes the next one.
        let (i, end) = ends.iter_mut().enumerate().min_by_key(|e| *e.1).expect("at least one column");
        if *end + h <= r.bottom() {
            show(ui, g, &c, Rect { x: r.x + i as u16 * (w + gap), y: *end, width: w, height: h });
            *end += h;
        }
    }
}

fn high(r: &Row) -> u16 {
    if matches!(r, Row::Big { .. } | Row::Columns(_)) { 3 } else { 1 }
}

/// With its frame.
fn tall(c: &Card) -> u16 {
    c.rows.iter().map(high).sum::<u16>() + 2
}

/// The card in letters, close to what the desktop shows.
fn show(ui: &mut Ui, g: Gadget, c: &Card, r: Rect) {
    let t = ui.app.theme.clone();
    let color = gadget::choice(&ui.app.cfg, Some(g), Opt::Color);
    let own = t.clone().personal(color, "");
    let tone = |v: u8| tone(&own, color == "load", v);
    let b = ui.panel_in(Rect { height: tall(c).min(r.height), ..r }, c.title, &c.note, own.accent, bold(own.accent), t.panel);
    let (x, w) = (b.x + 1, b.width.saturating_sub(2));
    let mut y = b.y;
    for row in &c.rows {
        if y + high(row) > b.bottom() {
            break;
        }
        match row {
            Row::Big { text, tone: v, note, past, .. } => {
                let end = if text.is_empty() { x } else { ui.big(x, y, text, tone(*v)) + 2 };
                if past.is_empty() {
                    ui.text(end, y + 2, note, fg(t.dim));
                } else {
                    let past: Vec<f32> = past.iter().map(|p| *p as f32).collect();
                    let area = Rect { x: end, y, width: (x + w).saturating_sub(end), height: 3 };
                    ui.graph(area, &past, 0, &|v| tone(v as u8));
                }
            }
            Row::Bar { name, part, tone: v, value } => {
                let from = ui.text(x, y, name, fg(t.soft)).max(if name.is_empty() { x } else { x + 6 });
                ui.bar(from, y, (x + w).saturating_sub(from + 9), *part as f32 / 100.0, tone(*v));
                ui.right(x + w, y, value, fg(t.text));
            }
            Row::Columns(v) => {
                for (i, v) in (0..w / 2).zip(v) {
                    ui.column(x + i * 2, y + 2, 3, *v as f32 / 100.0, tone(*v));
                }
            }
            Row::Line { left, right, ink, dot } => {
                let from = if *dot { ui.text(x, y, "▪ ", fg(ink.color(&t))) } else { x };
                ui.text_in(from, y, (x + w).saturating_sub(from + width(right) + 1), left, fg(if *dot { ink.color(&t) } else { t.soft }));
                ui.right(x + w, y, right, fg(if *dot { t.dim } else { ink.color(&t) }));
            }
        }
        y += high(row);
    }
}
