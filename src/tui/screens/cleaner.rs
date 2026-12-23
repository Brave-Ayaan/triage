//! What can go, what is ticked, and what fills the drive.

use super::{facts, rows, split};
use crate::core::diskmap::Kind;
use crate::core::fmt::{ago, size, split as size_parts, whole};
use crate::core::ops;
use crate::tui::app::{CLEAN, CleanRow, JobKind, Tick, sentence};
use crate::tui::fx::Stepped;
use crate::tui::keys::Action;
use crate::tui::pixel::{self, Mood};
use crate::tui::ui::{Hit, Ui, bold, fg, width, window};
use crate::win::locale::decimal;
use ratatui::layout::Rect;
use ratatui::style::Color;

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
    map(ui, top);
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
        ui.empty(body, &pixel::SSD, &["Measuring what can go", "Reading only. Nothing is deleted"]);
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
            ui.tint(line, t.surface);
            ui.text(inner.x, y, "▌", fg(t.pink));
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
            ui.text(x + 1, y, s, fg(t.pink));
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
    if !wide {
        let x = ui.text(inner.x + 1, y, "TICKED ", bold(t.dim));
        let x = ui.text(x, y, size(bytes), bold(t.pink));
        ui.text_in(x, y, end.saturating_sub(x), &format!(" of {} · undo for {days} days", size(all)), fg(t.dim));
        return;
    }
    ui.text(inner.x + 1, y - 1, "─".repeat(inner.width as usize - 2), fg(t.border));
    ui.text(inner.x + 2, y + 1, "TICKED", bold(t.dim));
    let (number, unit) = size_parts(bytes);
    let (whole, part) = number.split_once(decimal()).unwrap_or((&number, ""));
    let x = ui.big(inner.x + 10, y, whole, t.pink);
    let part = if part.is_empty() { format!(" {unit}") } else { format!("{}{part} {unit}", decimal()) };
    let x = ui.text(x + 1, y + 2, part, bold(t.pink)) + 1;
    let w = end.saturating_sub(x);
    ui.text_in(x, y + 1, w, &format!("of {} found", size(all)), fg(t.text));
    ui.text_in(x, y + 2, w, &format!("goes to the undo area for {days} days"), fg(t.dim));
    ui.text_in(x, y + 3, w, "check-first items are never ticked for you", fg(t.faint));
}

/// Splits an area into blocks as large as their share, as square as possible. `items` go from
/// large to small.
fn blocks(r: Rect, items: &[(f64, usize)]) -> Vec<(usize, Rect)> {
    // In pixels, since a cell is twice as high as it is wide.
    let (mut x, mut y, mut w, mut h) = (0.0, 0.0, r.width as f64, r.height as f64 * 2.0);
    let scale = w * h / items.iter().map(|i| i.0).sum::<f64>().max(1.0);
    let mut out = Vec::new();
    let mut rest = items;
    while !rest.is_empty() {
        let side = w.min(h).max(0.001);
        // The worst shape in a row of the first n blocks along the shorter side.
        let worst = |n: usize| {
            let sum: f64 = rest[..n].iter().map(|i| i.0 * scale).sum();
            let shape = |a: f64| (side * side * a / (sum * sum)).max(sum * sum / (side * side * a));
            rest[..n].iter().map(|i| shape((i.0 * scale).max(0.001))).fold(0.0, f64::max)
        };
        let mut n = 1;
        while n < rest.len() && worst(n + 1) <= worst(n) {
            n += 1;
        }
        let thick = rest[..n].iter().map(|i| i.0 * scale).sum::<f64>() / side;
        let mut at = 0.0;
        for (v, id) in &rest[..n] {
            let len = v * scale / thick.max(0.001);
            let (a, b, c, d) = if w >= h { (x, y + at, x + thick, y + at + len) } else { (x + at, y, x + at + len, y + thick) };
            // Neighbours round the same edge, so there are no gaps.
            let (left, right) = (a.round() as u16, (c.round() as u16).min(r.width));
            let (top, bottom) = ((b / 2.0).round() as u16, ((d / 2.0).round() as u16).min(r.height));
            out.push((*id, Rect::new(r.x + left, r.y + top, right.saturating_sub(left), bottom.saturating_sub(top))));
            at += len;
        }
        if w >= h {
            (x, w) = (x + thick, w - thick);
        } else {
            (y, h) = (y + thick, h - thick);
        }
        rest = &rest[n..];
    }
    out
}

fn map(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let drives = app.drives();
    let Some(letter) = drives.get(app.drive).copied() else {
        let inner = ui.panel(r, "DRIVES", "");
        return ui.empty(inner, &pixel::SSD, &["Reading the drives"]);
    };
    let v = facts(app).and_then(|f| f.volumes.iter().find(|v| v.letter == letter)).cloned().unwrap_or_default();
    let more = if drives.len() > 1 { "tab next drive" } else { "" };
    let title = format!("{letter}:  ·  {}  ·  {} FREE", whole(v.total), size(v.free));
    let inner = ui.panel(r, &title, more);
    let Some((sizes, done)) = app.maps.get(&letter) else {
        return ui.empty(inner, &pixel::SSD, &["Press tab to measure this drive"]);
    };
    let known: u64 = sizes.iter().sum();
    let mut parts: Vec<(f64, usize)> = sizes.iter().enumerate().map(|(i, b)| (*b as f64, i)).collect();
    // What Windows does not let anyone read, or what is not measured yet.
    parts[6].0 += (v.total - v.free.min(v.total)).saturating_sub(known) as f64;
    let all = v.total.max(1) as f64;
    parts.retain(|p| p.0 / all > 0.004);
    if v.free > 0 {
        parts.push((v.free as f64, 7));
    }
    parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let ink = [t.pink, t.amber, t.soft, t.faint, t.green, t.violet, t.dim];
    for (i, b) in blocks(inner, &parts) {
        let free = i == 7;
        for p in b.intersection(inner).positions() {
            let edge = p.x + 1 == b.right() || p.y + 1 == b.bottom();
            let (s, c) = match (free, edge) {
                (true, _) => ("░", t.border),
                (_, true) => ("▓", ink[i]),
                _ => ("█", ink[i]),
            };
            ui.text(p.x, p.y, s, fg(c));
        }
        let bytes = parts.iter().find(|p| p.1 == i).map_or(0.0, |p| p.0) as u64;
        let name = if free { "free" } else { Kind::ALL[i].title() };
        label(ui, b, name, &size(bytes), if free { None } else { Some(ink[i]) });
    }
    if !done {
        ui.text(inner.x, inner.bottom() - 1, " measuring… ", fg(t.amber).bg(t.panel));
    }
}

fn label(ui: &mut Ui, r: Rect, name: &str, size: &str, on: Option<Color>) {
    let t = ui.t();
    if r.width < width(name) + 3 || r.height < 2 {
        return;
    }
    let bg = on.unwrap_or(t.panel);
    let ink = if on.is_some() { t.ink } else { t.soft };
    ui.text(r.x + 1, r.y, name, bold(ink).bg(bg));
    if r.height > 2 && r.width >= width(size) + 3 {
        ui.text(r.x + 1, r.y + 1, size, fg(if on.is_some() { ink } else { t.dim }).bg(bg));
    }
}

fn panel(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let key = app.keys.label(Action::Clean);
    if let Some(j) = app.job.as_ref().filter(|j| j.kind == JobKind::Clean) {
        let inner = ui.panel(r, "CLEANING", &format!("{key} again to pause"));
        let (x, w) = (inner.x + 2, inner.width - 4);
        let y = inner.y + wide as u16;
        ui.progress(x, y, w, j.part, t.pink);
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
            ui.text(x, y, "▸", fg(t.pink));
            ui.text_in(x + 2, y, list.saturating_sub(10), &sentence(&j.stage), fg(t.bright));
            ui.right(x + list, y, size(j.bytes.1), fg(t.pink));
        }
        if wide {
            dust(ui, inner);
            ui.medi(inner.right() - 17, inner.bottom() - 7, Mood::Clean, &[]);
        }
        return;
    }
    if let Some((done, bytes, at)) = &app.cleaned {
        let ok = done.iter().filter(|o| o.ok).count();
        let inner = ui.panel(r, "CLEANED", &format!("{ok} of {} items", done.len()));
        let x = inner.x + 2;
        // The result ticks up to its final number.
        let mut n = Stepped::default();
        n.set(1.0, *at);
        let (part, next) = if app.still() { (1.0, None) } else { n.get(app.now) };
        next.into_iter().for_each(|w| ui.wake(w));
        let (number, unit) = size_parts((*bytes as f64 * part as f64) as u64);
        let end = ui.big(x, inner.y + 1, &number, t.green);
        ui.text(end + 1, inner.y + 3, unit, bold(t.green));
        let k = |a| app.keys.label(a);
        let days = app.cfg.cleaner.undo_days;
        let lines = [
            format!("{}  puts everything back", k(Action::Undo)),
            format!("The space is free in {days} days,"),
            format!("or at once: {} then x", k(Action::Changes)),
        ];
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

/// Two frames of dust in front of the broom.
fn dust(ui: &mut Ui, r: Rect) {
    if !ui.app.show_mascot(ui.buf.area) {
        return;
    }
    let (f, _) = ui.app.mascot_frame(Mood::Clean);
    let c = ui.t().faint;
    let (x, y) = (r.right() - 23, r.bottom() * 2 - 5);
    for (dx, dy) in [[(2, 0), (0, 2), (3, 2), (1, 3)], [(1, 1), (0, 3), (4, 1), (3, 3)]][f] {
        pixel::dot(ui.buf, x + dx, y + dy, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_fill_the_area_in_proportion() {
        let many = [(412.0, 0), (312.0, 7), (168.0, 1), (52.0, 2), (41.0, 3), (37.0, 4), (22.0, 5)];
        for (w, h) in [(45, 16), (1, 1), (2, 1), (120, 3), (5, 40)] {
            let r = Rect::new(3, 2, w, h);
            for items in [&many[..], &[(1e9, 1), (1.0, 0)], &[(5.0, 3)]] {
                let out = blocks(r, items);
                assert_eq!(out.len(), items.len());
                assert_eq!(out.iter().map(|b| b.1.area()).sum::<u32>(), r.area(), "{w}x{h} {out:?}");
                assert!(out.iter().all(|b| b.1.is_empty() || b.1.intersection(r) == b.1));
            }
        }
        let games = blocks(Rect::new(0, 0, 45, 16), &many)[0].1.area() as f64;
        assert!((games / 720.0 - 412.0 / 1044.0).abs() < 0.05);
    }
}
