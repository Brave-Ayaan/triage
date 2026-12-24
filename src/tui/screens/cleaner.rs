//! What can go, what is ticked, and what the selected line is.

use super::{rows, split};
use crate::cleaner::{Found, Method};
use crate::core::fmt::{ago, size, split as size_parts};
use crate::core::ops;
use crate::tui::app::{CLEAN, CleanRow, JobKind, Tick, sentence};
use crate::tui::fx::Smooth;
use crate::tui::keys::Action;
use crate::tui::pixel::{self, Mood};
use crate::tui::ui::{Hit, Ui, bold, fg, window, wrap};
use crate::win::locale::decimal;
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let busy = ui.app.job.as_ref().is_some_and(|j| j.kind == JobKind::Clean);
    if !wide {
        if busy {
            let (a, b) = rows(r, r.height - 8, 0);
            tree(ui, a, false);
            return panel(ui, b, false);
        }
        return tree(ui, r, false);
    }
    let (left, right) = split(r, r.width * 3 / 5);
    tree(ui, left, true);
    let (top, bottom) = rows(right, right.height - 14, 0);
    about(ui, top);
    panel(ui, bottom, true);
}

fn tree(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let info = if app.typing_filter || !app.filter.is_empty() {
        format!("filter: {}{}", app.filter, if app.typing_filter { "█" } else { "" })
    } else if app.found.is_some() {
        format!("sizes measured {}", app.when(app.measured))
    } else {
        String::new()
    };
    let inner = ui.panel(r, "WHAT CAN GO", &info);
    let foot = if wide { 5 } else { 2 };
    let body = Rect { y: inner.y + wide as u16, height: inner.height - foot - wide as u16, ..inner };
    let Some(found) = &app.found else {
        if !app.measuring && app.tx.is_some() {
            return ui.empty(body, &pixel::SSD, &["Measuring was stopped", "Press 4 to start again"]);
        }
        ui.empty(body, &pixel::SSD, &["Measuring what can go", "Reading only. Nothing is deleted. Esc stops it"]);
        if body.height > 8 {
            ui.spinner(inner.x + inner.width / 2, body.bottom() - 2);
        }
        return;
    };
    let list = app.clean_rows();
    if list.is_empty() {
        let lines: [&str; 2] = if app.filter.is_empty() {
            ["Nothing to clean. This PC is tidy", ""]
        } else {
            ["Nothing matches the filter", "press esc to clear it"]
        };
        ui.empty(body, &pixel::CHECK, &lines);
    }
    let end = inner.right() - 2;
    let top = window(list.len(), app.sel[CLEAN], body.height as usize);
    for (i, row) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (i - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(i));
        let on = i == app.sel[CLEAN];
        if on {
            ui.select(line);
            ui.text(inner.x, y, "▌", fg(t.accent));
        }
        let tick = app.tick_of(*row);
        let x = inner.x + 1;
        let mark = |ui: &mut Ui, x: u16| {
            ui.text(x, y, "[ ]", fg(t.dim));
            let s = match tick {
                Tick::None => " ",
                Tick::Some => "▪",
                Tick::All => "■",
            };
            ui.text(x + 1, y, s, fg(t.accent));
        };
        let ink = if tick == Tick::None { t.dim } else { t.text };
        match *row {
            CleanRow::Category(c) => {
                ui.text(x, y, if app.closed.contains(&c) { "▸" } else { "▾" }, fg(t.dim));
                mark(ui, x + 2);
                ui.text(x + 6, y, c.title(), bold(t.soft));
                let bytes = found.iter().filter(|f| f.info().category == c).map(|f| f.bytes()).sum();
                ui.right(end, y, size(bytes), bold(t.bright));
            }
            CleanRow::Rule(k) => {
                let f = &found[k];
                let info = f.info();
                mark(ui, x + 5);
                let label = if wide { end - 20 } else { end - 15 };
                let n = f.items.len();
                let name = if n > 1 { format!("{} · {n} items", info.name) } else { info.name.to_string() };
                ui.text_in(x + 9, y, label.saturating_sub(x + 10), &name, if on { bold(t.bright) } else { fg(ink) });
                let (word, c) = if info.safe { ("safe", t.green) } else { ("check", t.amber) };
                ui.text(label, y, word, fg(c));
                ui.right(end, y, size(f.bytes()), fg(ink));
            }
            CleanRow::Item(k, i) => {
                let item = &found[k].items[i];
                mark(ui, x + 9);
                let when = if item.touched > 0 { ago(item.touched, app.clock) } else { String::new() };
                let label = end - 24;
                ui.text_in(x + 13, y, label.saturating_sub(x + 14), &item.label, if on { bold(t.bright) } else { fg(ink) });
                ui.text_in(label, y, 14, &when, fg(t.dim));
                ui.right(end, y, size(item.bytes), fg(ink));
            }
        }
    }
    if top + (body.height as usize) < list.len() {
        ui.right(end, body.bottom(), format!("↓ {} more", list.len() - top - body.height as usize), fg(t.dim));
    }
    let y = inner.bottom() - foot + 1;
    let bytes = app.ticked_bytes();
    let all: u64 = found.iter().map(|f| f.bytes()).sum();
    let days = app.cfg.cleaner.undo_days;
    let ticked = |f: &&Found| f.items.iter().any(|i| app.ticked.contains(&(f.rule, i.path.clone())));
    let gone: Vec<_> = found.iter().filter(|f| f.info().method != Method::Move).filter(ticked).map(|f| f.info().name).collect();
    if !wide {
        let undo = match gone.len() {
            0 => format!("undo for {days} days"),
            n => format!("undo {days} days, {n} for good"),
        };
        let x = ui.text(inner.x + 1, y, "TICKED ", bold(t.dim));
        let x = ui.text(x, y, size(bytes), bold(t.accent));
        ui.text_in(x, y, end.saturating_sub(x), &format!(" of {} · {undo}", size(all)), fg(t.dim));
        return;
    }
    ui.text(inner.x + 1, y - 1, "─".repeat(inner.width as usize - 2), fg(t.border));
    ui.text(inner.x + 2, y + 1, "TICKED", bold(t.dim));
    let (number, unit) = size_parts(bytes);
    let (whole, part) = number.split_once(decimal()).unwrap_or((&number, ""));
    let x = ui.big(inner.x + 10, y, whole, t.accent);
    let part = if part.is_empty() { format!(" {unit}") } else { format!("{}{part} {unit}", decimal()) };
    let x = ui.text(x + 1, y + 2, part, bold(t.accent)) + 1;
    let w = end.saturating_sub(x);
    ui.text_in(x, y + 1, w, &format!("of {} found", size(all)), fg(t.text));
    let undo = match gone.as_slice() {
        [] => format!("goes to the undo area for {days} days"),
        [one] => format!("undo for {days} days, not for {one}"),
        _ => format!("undo for {days} days, not for {} of them", gone.len()),
    };
    ui.text_in(x, y + 2, w, &undo, fg(t.dim));
    ui.text_in(x, y + 3, w, "check-first items are never ticked for you", fg(t.dim));
}

/// What the selected line is, what happens when it goes, and what takes the most space in it.
fn about(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let row = app.clean_rows().get(app.sel[CLEAN]).copied();
    let (Some(found), Some(row)) = (&app.found, row) else {
        let inner = ui.panel(r, "ABOUT THIS LINE", "");
        return ui.empty(inner, &pixel::SSD, &["Pick a line on the left", "and read here what it is"]);
    };
    let mut lines = Vec::new();
    // Name, size, and whether it is the selected one.
    let mut parts: Vec<(&str, u64, bool)>;
    let (name, bytes, color) = match row {
        CleanRow::Category(c) => {
            let kinds: Vec<_> = found.iter().filter(|f| f.info().category == c).collect();
            let sum = |safe| kinds.iter().filter(|f| f.info().safe == safe).map(|f| f.bytes()).sum::<u64>();
            lines.push((format!("{} comes back by itself when needed", size(sum(true))), t.green));
            lines.push((format!("{} to look at first", size(sum(false))), t.amber));
            parts = kinds.iter().map(|f| (f.info().name, f.bytes(), false)).collect();
            (c.title(), sum(true) + sum(false), t.accent)
        }
        CleanRow::Rule(k) | CleanRow::Item(k, _) => {
            let (f, info) = (&found[k], found[k].info());
            lines.push((info.explain.to_string(), t.text));
            lines.push((info.effect.to_string(), t.soft));
            lines.push(match info.method {
                Method::Move => (format!("Can be undone for {} days", app.cfg.cleaner.undo_days), t.green),
                _ => ("Cannot be undone".to_string(), t.amber),
            });
            let on = |i| matches!(row, CleanRow::Item(_, n) if n == i);
            parts = f.items.iter().enumerate().map(|(i, x)| (x.label.as_str(), x.bytes, on(i))).collect();
            (info.name, f.bytes(), if info.safe { t.green } else { t.amber })
        }
    };
    let inner = ui.panel(r, "ABOUT THIS LINE", &size(bytes));
    let (x, w, end) = (inner.x + 2, inner.width.saturating_sub(4), inner.bottom());
    ui.text_in(x, inner.y + 1, w, name, bold(t.bright));
    let mut y = inner.y + 2;
    for (s, c) in &lines {
        for l in wrap(s, w) {
            if y < end {
                ui.text(x, y, l, fg(*c));
            }
            y += 1;
        }
    }
    y += 1;
    if y + 1 >= end || parts.is_empty() {
        return;
    }
    ui.text(x, y, "BIGGEST", bold(t.dim));
    parts.sort_by_key(|p| std::cmp::Reverse(p.1));
    let most = parts[0].1.max(1) as f32;
    let (label, bar) = (w / 2, (w - w / 2).saturating_sub(11));
    for (name, bytes, on) in parts.into_iter().take((end - y - 1) as usize) {
        y += 1;
        ui.text_in(x, y, label, name, if on { bold(t.bright) } else { fg(t.soft) });
        ui.bar(x + label + 1, y, bar, bytes as f32 / most, color);
        ui.right(x + w, y, size(bytes), fg(t.text));
    }
}

fn panel(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let key = app.keys.label(Action::Clean);
    if let Some(j) = app.job.as_ref().filter(|j| j.kind == JobKind::Clean) {
        let inner = ui.panel(r, "CLEANING", &format!("{key} again to pause"));
        ui.comet(r, t.accent);
        let (x, w) = (inner.x + 2, inner.width - 4);
        let y = inner.y + wide as u16;
        let part = ui.glide(app.part);
        ui.progress(x, y, w, part, t.accent);
        let line = format!("{:.0}%  ·  {} of {} items  ·  {} so far", j.part * 100.0, j.done.len(), j.steps, size(j.bytes.0 + j.bytes.1));
        ui.text_in(x, y + 1, w, &line, fg(t.soft));
        let list = w - if wide { 15 } else { 0 };
        let room = inner.bottom().saturating_sub(y + 3) as usize;
        let from = j.done.len().saturating_sub(room.saturating_sub(1));
        let mut y = y + 3;
        for o in &j.done[from..] {
            ui.text(x, y, if o.ok { "✓" } else { "✗" }, fg(if o.ok { t.green } else { t.pink }));
            ui.text_in(x + 2, y, list.saturating_sub(10), &o.label, fg(t.soft));
            ui.right(x + list, y, size(o.bytes), fg(t.dim));
            y += 1;
        }
        if y < inner.bottom() {
            ui.text(x, y, "▸", fg(t.accent));
            ui.text_in(x + 2, y, list.saturating_sub(10), &sentence(&j.stage), fg(t.bright));
            ui.right(x + list, y, size(j.bytes.1), fg(t.accent));
        }
        if wide {
            ui.medi(inner.right() - 17, inner.bottom() - 7, Mood::Clean, &[]);
        }
        return;
    }
    if let Some(crate::tui::app::Cleaned { done, bytes, back, at }) = &app.cleaned {
        let ok = done.iter().filter(|o| o.ok).count();
        let inner = ui.panel(r, "CLEANED", &format!("{ok} of {} items", done.len()));
        let x = inner.x + 2;
        // The result ticks up to its final number.
        let mut n = Smooth::default();
        n.set(1.0, *at);
        let part = ui.glide(n);
        let (number, unit) = size_parts((*bytes as f64 * part as f64) as u64);
        let end = ui.big(x, inner.y + 1, &number, t.green);
        ui.text(end + 1, inner.y + 3, unit, bold(t.green));
        let k = |a| app.keys.label(a);
        let days = app.cfg.cleaner.undo_days;
        let undo = k(Action::Undo);
        let lines = match back {
            0 => vec!["This was for good.".to_string(), "The space is free now.".into()],
            _ => vec![
                if back < bytes { format!("{undo}  puts {} back", size(*back)) } else { format!("{undo}  puts everything back") },
                format!("The space is free in {days} days,"),
                format!("or at once: {} then x", k(Action::Changes)),
            ],
        };
        for (i, l) in lines.iter().enumerate() {
            ui.text_in(x, inner.y + 6 + i as u16, inner.width - 22, l, fg(if i == 0 { t.text } else { t.dim }));
        }
        return ui.medi(inner.right() - 18, inner.bottom() - 7, Mood::Happy, &[]);
    }
    let inner = ui.panel(r, "HOW IT WORKS", "");
    let x = inner.x + 2;
    let waiting: u64 = ops::waiting(&app.log).iter().map(|w| w.2).sum();
    let days = app.cfg.cleaner.undo_days;
    let mut lines = vec![
        ("safe", t.green, "comes back by itself when needed".to_string()),
        ("check", t.amber, "look first, only you can know".into()),
        ("undo", t.soft, format!("cleaned files wait {days} days")),
    ];
    if waiting > 0 {
        lines.push(("wait", t.soft, format!("{} in the undo area now", size(waiting))));
    }
    for (i, (w, c, s)) in lines.into_iter().enumerate() {
        let y = inner.y + 1 + i as u16;
        ui.text(x, y, w, bold(c));
        ui.text_in(x + 7, y, inner.width.saturating_sub(9), &s, fg(t.soft));
    }
    ui.medi(inner.right() - 18, inner.bottom() - 7, Mood::Idle, &["tick, then press", &format!("{key} to clean")]);
}
