//! Battery and sleep: the level and what used it, every sleep and what ended it, and how the
//! battery ages. It covers the Doctor until esc closes it.

use super::app::{App, DOCTOR, Finished, JobKind, Msg};
use super::fx;
use super::keys::Action;
use super::modal::{Modal, Preview, What};
use super::page::{Ink, Line, Page};
use super::pixel;
use super::screens::{rows, split};
use super::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::checks::sleep::{wake_devices, wake_timers};
use crate::core::config::Config;
use crate::core::elevate;
use crate::core::fmt::{count, dec, span};
use crate::core::model::{Area, Change, Finding, Severity};
use crate::core::scan::enabled;
use crate::core::sleep::{DAY, Forecast, HOUR, MANY, Session, Sleep, Who};
use crate::core::snapshot::Snapshot;
use crate::win::locale;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::collections::HashMap;

/// Data older than this is read again when the screen opens.
const FRESH: i64 = 300;

#[derive(Default)]
pub struct Nap {
    /// It covers the Doctor, unless something that was opened later does.
    pub open: bool,
    pub data: Option<Sleep>,
    findings: Vec<Finding>,
    pub loading: bool,
    /// Seven days instead of one.
    pub week: bool,
    pub sel: usize,
    /// Since when it is open.
    pub at: u64,
}

impl Nap {
    fn from(&self, d: &Sleep) -> i64 {
        d.taken - if self.week { 7 } else { 1 } * DAY
    }

    /// The sleeps in view, the newest first, with their place in the data.
    pub fn list(&self) -> Vec<usize> {
        let Some(d) = &self.data else { return vec![] };
        (0..d.sessions.len()).rev().filter(|i| d.sessions[*i].to > self.from(d)).collect()
    }
}

/// What the checks of this area say about the data. The battery check needs nothing else.
fn findings(d: &Sleep, cfg: &Config) -> Vec<Finding> {
    let snap = Snapshot { battery: d.battery.clone(), sleep: Some(d.clone()), ..Default::default() };
    let mut v: Vec<Finding> = enabled(cfg).into_iter().filter(|c| c.info().area == Area::Sleep).flat_map(|c| c.run(&snap, cfg)).collect();
    v.retain(|f| f.severity != Severity::Skipped);
    v.sort_by_key(|f| std::cmp::Reverse(f.severity));
    v
}

/// Everything here that Triage can switch: timers and devices that may wake the PC.
fn remedies(d: &Sleep) -> Vec<(bool, What)> {
    let set = |title: &str, change: Change, note: &str| What::Set { title: title.into(), area: Area::Sleep, change, note: note.into() };
    let mut v = Vec::new();
    if let Some(c) = wake_timers::change(d) {
        v.push((wake_timers::woke(d) >= MANY, set("Wake timers on battery", c, wake_timers::NOTE)));
    }
    for (name, n) in wake_devices::armed(d) {
        let note = if n > 0 { format!("It woke the PC {} for nothing this week.", count(n as u64, "time")) } else { String::new() };
        v.push((n >= MANY, set("Devices that wake the PC", wake_devices::change(name), &note)));
    }
    if !v.is_empty() {
        v.push((false, What::RestorePoint));
    }
    v
}

impl App {
    pub fn nap_shown(&self) -> bool {
        self.tab == DOCTOR && self.nap.open && !self.probe.open && self.limits.is_none()
    }

    pub fn open_sleep(&mut self) {
        if self.job.as_ref().is_some_and(|j| j.kind == JobKind::Bottleneck) {
            return self.say("The bottleneck finder runs. Let it finish first");
        }
        (self.probe.open, self.limits) = (false, None);
        (self.nap.open, self.nap.sel, self.nap.at) = (true, 0, self.now);
        self.go(DOCTOR);
        if self.nap.data.is_none()
            && let Some(s) = self.scan.as_ref().and_then(|s| s.snapshot.sleep.clone())
        {
            self.set_sleep(s);
        }
        if self.nap.data.as_ref().is_none_or(|d| self.clock - d.taken > FRESH) {
            self.read_sleep(false);
        }
    }

    /// Reads the data in the background: all of it, or only what a change can have switched.
    pub fn read_sleep(&mut self, switches: bool) {
        if self.nap.loading {
            return;
        }
        self.nap.loading = true;
        let old = self.nap.data.clone().filter(|_| switches);
        self.spawn(move |tx| {
            let s = old.map_or_else(Sleep::read, Sleep::switches);
            let _ = tx.send(Msg::Slept(Box::new(s)));
        });
    }

    pub fn set_sleep(&mut self, mut s: Sleep) {
        self.nap.loading = false;
        // The energy log needs an administrator, and an hour later it still says nearly the same.
        let old = self.nap.data.as_mut().and_then(|d| d.locked.take()).filter(|l| s.taken - l.at < HOUR);
        if s.locked.is_none()
            && let Some(l) = old
        {
            s.unlock(l);
        }
        self.nap.findings = findings(&s, &self.cfg);
        self.nap.data = Some(s);
        self.nap.sel = self.nap.sel.min(self.nap.list().len().saturating_sub(1));
    }

    /// Reads the energy log and the sleep study as administrator.
    pub fn unlock_sleep(&mut self) {
        let Some(mut d) = self.nap.data.clone().filter(|_| !self.nap.loading) else {
            return self.say("One moment: Triage is still reading");
        };
        let Some(ctl) = self.start(JobKind::Admin, "reading the energy log and the sleep study") else { return };
        let (cfg, paths, mut scan) = (self.cfg.clone(), self.paths.clone(), self.scan.clone());
        self.spawn(move |tx| {
            let mut end = Finished::default();
            match elevate::run(&cfg, vec![elevate::Action::Sleep], ctl, &mut |_| ()) {
                _ if ctl.cancelled() => end.error = Some("Stopped. Nothing was read".into()),
                Ok(r) => match r.sleep {
                    Some(l) => {
                        d.unlock(l);
                        if let Some(s) = &mut scan {
                            s.snapshot.sleep = Some(d.clone());
                            s.recheck(&cfg);
                            let _ = s.save(&paths);
                        }
                        (end.sleep, end.scan) = (Some(d), scan);
                    }
                    None => end.error = Some(r.lost.unwrap_or("Windows did not give the reports".into())),
                },
                Err(e) => end.error = Some(e),
            }
            let _ = tx.send(Msg::Done(Box::new(end)));
        });
    }

    /// Keys of this screen. Whether it was one of them.
    pub fn nap_key(&mut self, k: &KeyEvent) -> bool {
        if !self.nap_shown() || self.panel.0 {
            return false;
        }
        let page = self.page.max(1) as i32;
        match (k.code, self.keys.find(k)) {
            (KeyCode::Esc, _) => self.nap.open = false,
            (KeyCode::Up | KeyCode::Char('k'), _) => self.move_by(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.move_by(1),
            (KeyCode::PageUp, _) => self.move_by(-page),
            (KeyCode::PageDown, _) => self.move_by(page),
            (KeyCode::Home, _) => self.move_by(i32::MIN / 2),
            (KeyCode::End, _) => self.move_by(i32::MAX / 2),
            (KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right, _) => {
                (self.nap.week, self.nap.sel, self.nap.at) = (!self.nap.week, 0, self.now);
            }
            (KeyCode::Enter, _) => {
                if let Some(d) = &self.nap.data {
                    self.open(Modal::Page(Box::new(details(d))));
                }
            }
            (_, Some(Action::Admin)) => self.unlock_sleep(),
            (_, Some(Action::Fix)) => self.nap_fix(),
            _ => return false,
        }
        true
    }

    fn nap_fix(&mut self) {
        let Some(d) = &self.nap.data else { return };
        let rows = remedies(d);
        if rows.is_empty() {
            return self.say("No device may wake this PC, and no timer on battery, so there is nothing to switch off");
        }
        let notes = vec!["Devices you switch off can no longer wake the PC, timers not on battery. The power button always can.".into()];
        self.open(Modal::Preview(Preview { title: "WHAT MAY WAKE THE PC".into(), rows, notes, ..Default::default() }));
    }
}

/// Everything the timeline has no room for.
fn details(d: &Sleep) -> Page {
    let mut l = vec![Line::Head("DEVICES THAT CAN WAKE THIS PC".into())];
    for (name, on) in &d.devices {
        let n = d.blame(name);
        let more = if n > 0 { format!(" · {} for nothing this week", count(n as u64, "wake-up")) } else { String::new() };
        let ink = if *on && n >= MANY { Ink::Warn } else { Ink::Plain };
        l.push(Line::Fact(name.clone(), format!("{}{more}", if *on { "allowed" } else { "not allowed" }), ink, None));
    }
    if d.devices.is_empty() {
        l.push(Line::Text("Windows lists none.".into(), Ink::Dim));
    }
    l.extend([Line::Gap, Line::Head("TIMERS".into())]);
    if d.battery.is_some() {
        l.push(Line::Fact("On battery".into(), wake_timers::word(d).into(), Ink::Plain, None));
    }
    match &d.locked {
        None => l.push(Line::Text("Which timers are planned, only administrators can see: close this and press A.".into(), Ink::Dim)),
        Some(x) if !x.timers_read() => l.push(Line::Text("Which timers are planned could not be read.".into(), Ink::Dim)),
        Some(x) if x.timers.is_empty() => l.push(Line::Text("No timer is waiting to wake the PC.".into(), Ink::Dim)),
        Some(x) => l.extend(x.timers.iter().map(|t| Line::Text(t.clone(), Ink::Plain))),
    }
    if !d.last_wake.is_empty() {
        l.extend([Line::Gap, Line::Head("THE LAST WAKE-UP, IN WINDOWS' OWN WORDS".into())]);
        l.extend(d.last_wake.iter().map(|t| Line::Text(t.clone(), Ink::Plain)));
    }
    if let Some(x) = &d.locked {
        let uses = d.uses(d.taken - DAY, d.taken);
        if !uses.is_empty() {
            l.extend([Line::Gap, Line::Head("WHAT USED THE BATTERY IN 24 HOURS, ESTIMATED BY WINDOWS".into())]);
            for (name, mwh) in uses.iter().take(12) {
                let part = d.percent(*mwh).map_or("n/a".into(), |p| format!("{}% of a full charge", dec(p as f64, 1)));
                l.push(Line::Fact(name.clone(), part, Ink::Plain, None));
            }
        }
        let busy = d.busy(d.taken - 7 * DAY, d.taken);
        if !busy.is_empty() {
            l.extend([Line::Gap, Line::Head("BUSY WHILE THE PC SLEPT, IN 7 DAYS".into())]);
            l.extend(busy.iter().take(12).map(|(n, m)| Line::Fact(n.clone(), span((m * 60.0) as u64), Ink::Plain, None)));
        }
        if !x.gaps.is_empty() {
            l.extend([Line::Gap, Line::Head("NOT READ".into())]);
            l.extend(x.gaps.iter().map(|g| Line::Text(g.clone(), Ink::Warn)));
        }
    }
    Page::new("BATTERY AND SLEEP", "read-only", l)
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let Some(d) = &app.nap.data else {
        let inner = ui.panel(r, "BATTERY AND SLEEP", "");
        return ui.empty(inner, &pixel::BATTERY, &["Reading what Windows wrote down about battery and sleep…", "It takes a few seconds."]);
    };
    let battery = d.battery.is_some();
    let top = if battery { r.height * 11 / 20 } else { 7 };
    let (top, rest) = rows(r, top, wide as u16);
    timeline(ui, top, d);
    let mut panels = vec![top];
    if battery {
        let (a, b) = split(rest, rest.width * 3 / 5);
        wakes(ui, a, d);
        health(ui, b, d);
        panels.extend([a, b]);
    } else {
        wakes(ui, rest, d);
        panels.push(rest);
    }
    if ui.app.still() || ui.app.poke > app.nap.at + 50 {
        return;
    }
    for (i, p) in panels.into_iter().enumerate() {
        let age = app.now.saturating_sub(app.nap.at);
        let t = ui.t();
        if !fx::reveal(ui.buf, t, p, age.checked_sub(i as u64 * fx::RIPPLE)) {
            ui.animate();
        }
    }
}

/// The level, the sleeps under it and the wake-ups under those, all on the same time axis.
fn timeline(ui: &mut Ui, r: Rect, d: &Sleep) {
    let t = ui.t();
    let app = ui.app;
    let (from, to) = (app.nap.from(d), d.taken);
    let now = d.levels.last().map(|l| format!("{:.0}% · {}", l.pct, if l.plugged { "plugged in" } else { "on battery" }));
    let info = if app.nap.loading { "reading…".into() } else { now.unwrap_or("no battery".into()) };
    let inner = ui.panel(r, if app.nap.week { "LAST 7 DAYS" } else { "LAST 24 HOURS" }, &info);
    let x0 = inner.x + 6;
    let w = inner.right().saturating_sub(x0 + 1).max(1);
    let time = |c: u16| from + (to - from) * (2 * c as i64 + 1) / (2 * w as i64);
    let col = |at: i64| x0 + (((at - from) * w as i64 / (to - from).max(1)).clamp(0, w as i64 - 1)) as u16;
    let uses = d.uses(from, to);
    let inks = [t.amber, t.pink, t.blue, t.bright];
    let ink = |app: &str| uses.iter().position(|u| u.0 == app).and_then(|i| inks.get(i)).copied().unwrap_or(t.soft);
    let h = inner.height.saturating_sub(4);
    if d.battery.is_none() {
        ui.text_in(inner.x + 1, inner.y, inner.width - 2, "This PC has no battery, so this shows only when it slept.", fg(t.soft));
    } else {
        // The hungriest app of each hour.
        let mut top: HashMap<i64, (&str, f32)> = HashMap::new();
        for u in d.locked.iter().flat_map(|l| &l.uses) {
            let e = top.entry(u.at).or_insert((&u.app, u.mwh));
            if u.mwh > e.1 {
                *e = (&u.app, u.mwh);
            }
        }
        for (part, y) in [("100%", inner.y), ("50%", inner.y + h / 2), ("0%", inner.y + h.saturating_sub(1))] {
            ui.right(x0 - 1, y, part, fg(t.dim));
        }
        for c in 0..w {
            let at = time(c);
            let Some((pct, sure)) = d.level(at) else { continue };
            let ink = match top.get(&(at.div_euclid(HOUR) * HOUR)) {
                _ if !sure => t.faint,
                _ if d.charging(at) => t.green,
                _ if d.asleep(at) => t.violet,
                Some((app, _)) => ink(app),
                None => t.amber,
            };
            for k in 0..((pct / 100.0 * (h * 2) as f32).round() as u16).max(1) {
                pixel::dot(ui.buf, x0 + c, (inner.y + h) * 2 - 1 - k, ink);
            }
        }
    }
    let y = inner.y + h;
    ui.text(inner.x + 1, y, "sleep", fg(t.dim));
    for c in 0..w {
        let (a, b) = (from + (to - from) * c as i64 / w as i64, from + (to - from) * (c as i64 + 1) / w as i64);
        if d.sessions.iter().any(|s| s.from < b && s.to > a) {
            pixel::dot(ui.buf, x0 + c, y * 2, t.violet);
            pixel::dot(ui.buf, x0 + c, y * 2 + 1, t.violet);
        }
    }
    ui.text(inner.x + 1, y + 1, "woke", fg(t.dim));
    let list = app.nap.list();
    let mut marks: Vec<usize> = list.clone();
    marks.sort_by_key(|i| d.needless(*i));
    for i in marks {
        ui.text(col(d.sessions[i].to), y + 1, "▲", fg(if d.needless(i) { t.pink } else { t.dim }));
    }
    if let Some(i) = list.get(app.nap.sel) {
        ui.text(col(d.sessions[*i].to), y + 1, "▲", bold(t.accent));
    }
    // Whole hours or days, as many as fit.
    let step = if app.nap.week { 24 } else { 6 };
    let mut free = x0;
    let mut at = from.div_euclid(HOUR) * HOUR + HOUR;
    while at < to {
        if locale::local(at).wHour.is_multiple_of(step) {
            let text = if app.nap.week { locale::day(at) } else { app.time(at) };
            let x = col(at);
            if x >= free && x + width(&text) < inner.right() {
                free = ui.text(x, y + 2, &text, fg(t.dim)) + 2;
            }
        }
        at += HOUR;
    }
    if d.battery.is_none() {
        return;
    }
    let mut legend: Vec<(String, Color)> = Vec::new();
    // Parts of what all apps used, because days of use are more than one full charge.
    let all: f32 = uses.iter().map(|u| u.1).sum();
    for ((name, mwh), ink) in uses.iter().zip(inks) {
        legend.push((format!("{name} {:.0}%", mwh / all.max(1.0) * 100.0), ink));
    }
    if uses.is_empty() {
        legend.push(("on battery".into(), t.amber));
    }
    legend.extend([("asleep".into(), t.violet), ("charging".into(), t.green)]);
    let more = if d.locked.is_none() {
        format!("{} shows which apps used it", app.keys.label(Action::Admin))
    } else {
        "% of what apps used (estimate)".into()
    };
    let mut x = inner.x + 1;
    for (text, ink) in legend {
        // What the percentages mean comes before the last names.
        let room = if inner.width >= 100 { width(&more) + 2 } else { 0 };
        if x + width(&text) + 2 + room >= inner.right() {
            break;
        }
        ui.text(x, y + 3, "■", fg(ink));
        x = ui.text(x + 2, y + 3, text, fg(t.soft)) + 2;
    }
    if x + width(&more) < inner.right() {
        ui.right(inner.right() - 1, y + 3, more, fg(t.dim));
    }
}

/// How long a sleep was.
fn slept(s: &Session) -> String {
    match s.to - s.from {
        n if n < 90 * 60 => format!("{} min", (n / 60).max(1)),
        n => format!("{} h", dec(n as f64 / 3600.0, 1)),
    }
}

/// What stands out, and every wake-up with its name.
fn wakes(ui: &mut Ui, r: Rect, d: &Sleep) {
    let t = ui.t();
    let app = ui.app;
    let list = app.nap.list();
    let inner = ui.panel(r, "WHAT STANDS OUT", &count(list.len() as u64, "wake-up"));
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    let mut y = inner.y;
    // The list always keeps some lines.
    let most = (inner.height / 3).max(1) as usize;
    for f in app.nap.findings.iter().take(most) {
        let (icon, ink) = ui.icon(f.severity);
        ui.text(x, y, icon, fg(ink));
        ui.text_in(x + 2, y, w.saturating_sub(2), &f.title, fg(if f.to_fix() { t.bright } else { t.text }));
        y += 1;
    }
    let left = inner.bottom().saturating_sub(y);
    if left > 5 {
        y += 1;
    }
    let left = inner.bottom().saturating_sub(y);
    if list.is_empty() {
        ui.text_in(x, y, w, "Windows recorded no sleep in this time.", fg(t.dim));
        return;
    }
    let first = window(list.len(), app.nap.sel, left as usize);
    for (k, i) in list.iter().enumerate().skip(first).take(left as usize) {
        let s = &d.sessions[*i];
        let line = Rect { x: inner.x, y: y + (k - first) as u16, width: inner.width, height: 1 };
        ui.hit(line, Hit::Row(k));
        let on = k == app.nap.sel;
        if on {
            ui.select(line);
            ui.text(line.x, line.y, "▌", fg(t.accent));
        }
        let ink = if d.needless(*i) { t.pink } else { t.dim };
        ui.text(x, line.y, "▲", fg(ink));
        let when = if app.nap.week { format!("{} {}", locale::day(s.to), app.time(s.to)) } else { app.time(s.to) };
        let x2 = ui.text(x + 2, line.y, &when, fg(t.soft)).max(x + 2 + if app.nap.week { 15 } else { 9 });
        let end = format!("slept {}", slept(s));
        let room = (x + w).saturating_sub(x2 + width(&end) + 2);
        ui.text_in(x2 + 1, line.y, room, &who(s), fg(if on { t.bright } else { t.text }));
        ui.right(x + w, line.y, end, fg(t.dim));
    }
}

fn who(s: &Session) -> String {
    if s.who == Who::Unknown { format!("{} (n/a)", s.by) } else { s.by.clone() }
}

/// How much a full charge holds, over time, and where that leads.
fn health(ui: &mut Ui, r: Rect, d: &Sleep) {
    let t = ui.t();
    let Some(b) = &d.battery else { return };
    let inner = ui.panel(r, "BATTERY HEALTH", "");
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    if b.design_mwh == 0 || b.full_mwh == 0 {
        ui.text_in(x, inner.y, w, "n/a: the battery does not report its capacity.", fg(t.dim));
        return;
    }
    let of = |mwh: u32| mwh as f32 / b.design_mwh as f32;
    let share = of(b.full_mwh).min(1.0);
    let c = if share < 0.8 { t.amber } else { t.green };
    let x2 = ui.text(x, inner.y, format!("{:.0}%", share * 100.0), bold(c));
    let mut more = if inner.width > 34 { " of its capacity when new" } else { " of what it held new" }.to_string();
    if b.cycles > 0 && inner.width > 45 {
        more += &format!(" · {}", count(b.cycles as u64, "cycle"));
    }
    ui.text_in(x2, inner.y, (x + w).saturating_sub(x2), &more, fg(t.soft));
    let text = wrap(&d.forecast_text(), w);
    let y = inner.bottom().saturating_sub(text.len() as u16);
    for (i, l) in text.iter().enumerate() {
        ui.text(x, y + i as u16, l, fg(t.soft));
    }
    let h = y.saturating_sub(inner.y + 1);
    let (Some(first), Some(last)) = (d.capacity.first(), d.capacity.last()) else { return };
    if h < 2 || last.0 <= first.0 {
        return;
    }
    // The estimate is drawn on, but never longer than the past it comes from.
    let goal = if let Forecast::At(g) = d.forecast() { Some(g) } else { None };
    let end = goal.map_or(last.0, |g| g.min(last.0 + (last.0 - first.0)));
    let low = d.capacity.iter().map(|c| of(c.1)).fold(0.75, f32::min) - 0.03;
    let high = d.capacity.iter().map(|c| of(c.1)).fold(1.0, f32::max);
    let (gx, gw) = (x + 5, w.saturating_sub(5).max(1));
    let row =
        |v: f32| (inner.y + 1 + h) * 2 - 1 - ((v - low) / (high - low) * (h * 2 - 1) as f32).round().clamp(0.0, (h * 2 - 1) as f32) as u16;
    let line = row(0.8);
    for px in (0..gw).step_by(2) {
        pixel::dot(ui.buf, gx + px, line, t.dim);
    }
    ui.text(x, line / 2, "80%", fg(t.dim));
    for px in 0..gw {
        let at = first.0 + (end - first.0) * px as i64 / (gw as i64 - 1).max(1);
        if at <= last.0 {
            let i = d.capacity.partition_point(|c| c.0 <= at).max(1);
            let (p, n) = (d.capacity[i - 1], d.capacity.get(i).copied().unwrap_or(*last));
            let part = if n.0 > p.0 { (at - p.0) as f32 / (n.0 - p.0) as f32 } else { 0.0 };
            pixel::dot(ui.buf, gx + px, row(of(p.1) + (of(n.1) - of(p.1)) * part), c);
        } else if let Some(g) = goal.filter(|_| px % 2 == 0) {
            let part = (at - last.0) as f32 / (g - last.0).max(1) as f32;
            pixel::dot(ui.buf, gx + px, row(of(last.1) + (0.8 - of(last.1)) * part), t.amber);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn offers_only_what_may_wake_now() {
        let d = sample::troubled().sleep.unwrap();
        let v = remedies(&d);
        let ticked: Vec<_> = v
            .iter()
            .filter(|r| r.0)
            .filter_map(|r| if let What::Set { change, .. } = &r.1 { Some(change.label.as_str()) } else { None })
            .collect();
        assert_eq!(ticked, ["Waking by Example Wi-Fi 6E"]);
        assert!(v.len() > 3 && matches!(v.last(), Some((false, What::RestorePoint))));
        let off = Sleep { devices: vec![("Mouse".into(), false)], timers: Some(("x".into(), 0)), ..d };
        assert!(remedies(&off).is_empty());
    }

    #[test]
    fn findings_come_from_the_checks() {
        let d = sample::troubled().sleep.unwrap();
        let f = findings(&d, &Config::default());
        assert!(f[0].severity == Severity::Warn && f.iter().any(|f| f.title.contains("of a full charge")));
    }
}
