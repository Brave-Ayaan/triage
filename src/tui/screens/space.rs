//! What changed on a drive: the answer, the folders that grew and shrank, a map of both, and the
//! free space over time.

use super::disk::{Part, treemap};
use super::{rows, split};
use crate::core::fmt::size;
use crate::core::space::{View, What, join};
use crate::tui::app::DISK;
use crate::tui::fx::mix;
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::ui::{Hit, Ui, bold, fg, width, window, wrap};
use crate::win::locale;
use ratatui::layout::Rect;
use ratatui::style::Color;

/// "+14.0 GB"
fn signed(d: i64) -> String {
    format!("{}{}", if d < 0 { "-" } else { "+" }, size(d.unsigned_abs()))
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let letter = app.drive_letter().unwrap_or('C');
    let title = format!("WHERE DID THE SPACE GO? · {letter}:");
    let Some(v) = app.space.view.as_ref().filter(|v| v.drive == letter) else {
        let inner = ui.panel(r, &title, "");
        let lines = if app.mapping.is_some() {
            ["Adding up every folder", "Reading only. The next time, this shows what changed since"]
        } else {
            ["Comparing folder sizes", "Nothing to show yet? Press a to add them up"]
        };
        return ui.empty(inner, &pixel::SSD, &lines);
    };
    let Some((_, d)) = &v.old else {
        let (top, rest) = rows(r, r.height.saturating_sub(if wide { 11 } else { 7 }), 0);
        let inner = ui.panel(top, &title, "");
        let first = format!("The first folder sizes were noted {}", when(ui, v.new.time));
        ui.empty(inner, &pixel::SSD, &[&first, "Every scan notes them. From the next one on, this shows what grew"]);
        return chart(ui, rest, v, None);
    };
    let t = ui.t();
    let mut text = vec![];
    for (i, s) in app.space.answer.iter().enumerate() {
        text.extend(wrap(s, r.width.saturating_sub(4)).into_iter().map(|l| (l, if i == 0 { bold(t.bright) } else { fg(t.soft) })));
    }
    // The list below needs at least a few lines.
    text.truncate((r.height / 3) as usize);
    let (top, rest) = rows(r, text.len() as u16 + 2, 0);
    let mark = if v.baseline == Some(d.since) { ", the healthy baseline" } else { "" };
    let info = format!("{} compared with {}{mark}", when(ui, d.until), when(ui, d.since));
    let inner = ui.panel(top, &title, &info);
    for (i, (l, st)) in text.into_iter().enumerate() {
        ui.text(inner.x + 1, inner.y + i as u16, l, st);
    }
    if app.mapping.as_ref().is_some_and(|m| m.0 == letter) {
        ui.spinner(inner.right() - 3, inner.y);
    }
    let low = if wide { 11 } else { 5 };
    if !wide {
        let (list, graph) = rows(rest, rest.height.saturating_sub(low), 0);
        table(ui, list, v);
        return chart(ui, graph, v, Some(d.since));
    }
    let (left, right) = split(rest, rest.width * 9 / 20);
    table(ui, left, v);
    let (above, graph) = rows(right, right.height.saturating_sub(low), 0);
    map(ui, above, v);
    chart(ui, graph, v, Some(d.since));
}

fn when(ui: &Ui, t: i64) -> String {
    ui.app.when(t)
}

/// Pink for more, green for less, amber for a folder that only moved.
fn ink(ui: &Ui, what: &What, delta: i64) -> Color {
    let t = ui.t();
    match what {
        What::Moved(_) => t.amber,
        _ if delta > 0 => t.pink,
        _ => t.green,
    }
}

fn table(ui: &mut Ui, r: Rect, v: &View) {
    let (app, t) = (ui.app, ui.t());
    let Some(d) = app.space_diff() else { return };
    let inner = ui.panel(r, "WHAT CHANGED", &format!("{} and more", size(d.least as u64)));
    let body = Rect { height: inner.height.saturating_sub(1), ..inner };
    if d.list.is_empty() {
        return ui.empty(body, &pixel::CHECK, &["No folder changed much", "tab compares with another day"]);
    }
    let end = inner.right() - 1;
    let sel = app.sel[DISK].min(d.list.len() - 1);
    let top = window(d.list.len(), sel, body.height as usize);
    for (i, c) in d.list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (i - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(i));
        let on = i == sel;
        if on {
            ui.select(line);
            ui.text(inner.x, y, "▌", fg(t.accent));
        }
        let color = ink(ui, &c.what, c.delta);
        ui.text(
            inner.x + 2,
            y,
            if matches!(c.what, What::Moved(_)) {
                "■"
            } else if c.delta > 0 {
                "▲"
            } else {
                "▼"
            },
            fg(color),
        );
        let note = match (&c.what, app.space_rule(i)) {
            (What::Moved(_), _) => "moved",
            (_, Some(_)) => "Cleaner ›",
            (What::New, _) => "new",
            (What::Gone, _) => "gone",
            _ => "",
        };
        let amount = if matches!(c.what, What::Moved(_)) { "0 B".into() } else { signed(c.delta) };
        ui.right(end, y, amount, if on { bold(t.bright) } else { fg(color) });
        ui.right(end - 10, y, note, fg(if note.starts_with('C') { t.accent } else { t.dim }));
        let room = (end - 10 - width(note) - 1).saturating_sub(inner.x + 4) as usize;
        let name = match (&c.path[..], c.rest) {
            ("", _) => format!(r"{}:\ files", v.drive),
            (p, true) => format!(r"{p}\ files"),
            (p, false) => p.to_string(),
        };
        // The end of a long path says more than its start.
        let n = name.chars().count();
        let name = if n > room { format!("…{}", name.chars().skip(n + 1 - room).collect::<String>()) } else { name };
        ui.text(inner.x + 4, y, name, if on { bold(t.bright) } else { fg(t.text) });
    }
    let y = inner.bottom() - 1;
    let more = d.list.len().saturating_sub(top + body.height as usize);
    if more > 0 {
        ui.right(end, y, format!("↓ {more} more"), fg(t.dim));
    }
    let hint = match app.space_rule(sel) {
        Some(r) => format!("enter opens the Cleaner at {}", r.name),
        None => "enter opens it in Explorer".into(),
    };
    ui.text_in(inner.x + 2, y, inner.width.saturating_sub(14), &hint, fg(t.dim));
}

/// The folder on the way to the selected change, with everything in it that changed.
fn map(ui: &mut Ui, r: Rect, v: &View) {
    let app = ui.app;
    let (Some((old, d)), sel) = (&v.old, app.space_change().map(|c| c.path.clone()).unwrap_or_default()) else { return };
    let names: Vec<&str> = sel.split('\\').filter(|n| !n.is_empty()).collect();
    let depth = app.space.zoom.min(names.len());
    let here = names[..depth].join(r"\");
    let info = if names.is_empty() { "" } else { "left and right zoom" };
    let inner = ui.panel(r, &format!(r"MAP · {}:\{here}", v.drive), info);
    let (a, b) = (old.root.at(&here), v.new.root.at(&here));
    let kids =
        |d: Option<&'_ crate::core::space::Dir>| d.map(|d| d.2.iter().map(|k| (k.0.clone(), k.1)).collect::<Vec<_>>()).unwrap_or_default();
    let (was, now) = (kids(a), kids(b));
    let mut all: Vec<(String, u64, i64)> = vec![];
    for (n, bytes) in &now {
        all.push((n.clone(), *bytes, *bytes as i64 - a.and_then(|a| a.kid(n)).map_or(0, |k| k.1) as i64));
    }
    for (n, bytes) in was.iter().filter(|k| b.is_none_or(|b| b.kid(&k.0).is_none())) {
        all.push((n.clone(), *bytes, -(*bytes as i64)));
    }
    let own = |d: Option<&crate::core::space::Dir>| d.map_or(0, |d| d.1.saturating_sub(d.2.iter().map(|k| k.1).sum()));
    all.push(("Files and small folders".into(), own(b), own(b) as i64 - own(a) as i64));
    all.retain(|x| x.1 > 0);
    let parts: Vec<Part> = all
        .iter()
        .map(|(n, bytes, delta)| {
            let path = join(&here, n);
            let line = |f: &dyn Fn(&str) -> bool| d.list.iter().position(|c| f(&c.path));
            let same = d.list.iter().find(|c| c.path == path);
            // Every change below this block, for a click.
            let below = line(&|p| p == path).or_else(|| line(&|p| p.starts_with(&format!(r"{path}\"))));
            let gone = *delta == -(*bytes as i64);
            let left = d.list.iter().any(|c| matches!(&c.what, What::Moved(f) if *f == path));
            let what = same.map_or(&What::Grown, |c| &c.what);
            let tag = match what {
                What::Moved(_) => Some("moved here".to_string()),
                _ if left => Some("moved away".to_string()),
                _ if delta.abs() < d.least => None,
                What::New => Some(format!("{} new", signed(*delta))),
                _ if gone => Some(format!("{} gone", signed(*delta))),
                _ => Some(signed(*delta)),
            };
            let color = if left { ui.t().amber } else { ink(ui, what, *delta) };
            Part {
                bytes: *bytes,
                name: n,
                kind: None,
                free: gone,
                on: !names.is_empty() && (path == sel || sel.starts_with(&format!(r"{path}\"))),
                hit: below,
                tag: tag.map(|s| (s, color)),
            }
        })
        .collect();
    treemap(ui, inner, parts);
}

/// The free space as a line of pixels. Every column is the same stretch of time.
fn chart(ui: &mut Ui, r: Rect, v: &View, since: Option<i64>) {
    let t = ui.t();
    let inner = ui.panel(r, "FREE SPACE OVER TIME", &format!("{} free of {}", size(v.new.free), crate::core::fmt::whole(v.new.total)));
    let (Some(first), Some(last)) = (v.free.first(), v.free.last()) else { return };
    if v.free.len() < 2 || last.0 <= first.0 || inner.height < 3 {
        return ui.empty(inner, &[], &["One reading so far", "every scan adds one"]);
    }
    let (low, high) = v.free.iter().fold((u64::MAX, 0), |(a, b), p| (a.min(p.1), b.max(p.1)));
    // A drive that hardly changed must not look like a mountain range.
    let range = (high - low).max(v.new.total / 50).max(1) as f64;
    let (x, w, h) = (inner.x + 11, inner.width.saturating_sub(13), (inner.height - 1) * 2);
    ui.right(x - 1, inner.y, size(high), fg(t.dim));
    if inner.height > 3 || h > 2 {
        ui.right(x - 1, inner.bottom() - 2, size(low), fg(t.dim));
    }
    let column = |time: i64| ((time - first.0) as f64 / (last.0 - first.0) as f64 * (w - 1) as f64).round() as u16;
    let level = |free: u64| inner.y * 2 + h - 1 - (((free - low) as f64 / range) * (h - 1) as f64).round() as u16;
    if let Some(s) = since.filter(|s| (first.0..=last.0).contains(s)) {
        (0..h).for_each(|y| pixel::dot(ui.buf, x + column(s), inner.y * 2 + y, mix(t.surface, t.amber, 0.35)));
    }
    for p in v.free.windows(2) {
        let (a, b) = (level(p[0].1), level(p[1].1));
        // Nobody measured in between, so the line stays flat and steps at the next reading.
        (column(p[0].0)..column(p[1].0)).for_each(|c| pixel::dot(ui.buf, x + c, a, t.blue));
        (a.min(b)..=a.max(b)).for_each(|y| pixel::dot(ui.buf, x + column(p[1].0), y, t.blue));
    }
    v.free.iter().for_each(|p| pixel::dot(ui.buf, x + column(p.0), level(p.1), t.bright));
    let y = inner.bottom() - 1;
    let end = ui.text(x, y, locale::day(first.0), fg(t.dim));
    let day = locale::day(last.0);
    if end + width(&day) + 1 < x + w {
        ui.right(x + w, y, day, fg(t.dim));
    }
}

/// The key caps of this view.
pub fn footer(a: &crate::tui::app::App) -> Vec<crate::tui::Cap> {
    let fixed = |k: &str, d, h| (k.to_string(), d, h);
    let rule = a.space_rule(a.sel[DISK]).is_some();
    vec![
        fixed("enter", if rule { "open in Cleaner" } else { "show in Explorer" }, Some(Hit::Enter)),
        fixed("x", "all folders", Some(Hit::Since)),
        fixed("tab", "other day", None),
        fixed("left/right", "zoom", None),
        crate::tui::cap(a, Action::AllSafe, "read again"),
        crate::tui::cap(a, Action::SortRight, "next drive"),
        crate::tui::cap(a, Action::Help, "help"),
    ]
}
