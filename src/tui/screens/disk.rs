//! What fills a drive: kinds of files, the folders behind them, and a map of both.

use super::{rows, split};
use crate::core::diskmap::Kind;
use crate::core::fmt::{ago, dec, size, whole};
use crate::tui::app::{DISK, DiskRow, Place};
use crate::tui::fx::mix;
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::theme::Theme;
use crate::tui::ui::{Hit, Ui, bold, cut, fg, width, window};
use ratatui::layout::Rect;
use ratatui::style::Color;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let list = app.disk_rows();
    let (top, rest) = rows(r, if wide { 6 } else { 4 }, 0);
    bar(ui, top);
    if !wide {
        return table(ui, rest, &list, false);
    }
    let (left, right) = split(rest, rest.width * 9 / 20);
    table(ui, left, &list, true);
    let inner = ui.panel(right, "MAP", "bigger area, more space");
    let parts: Vec<Part> = list
        .iter()
        .enumerate()
        .map(|(i, x)| Part {
            bytes: x.bytes,
            name: x.name.rsplit('\\').next().unwrap_or_default(),
            kind: x.kind,
            free: false,
            on: i == app.sel[DISK],
            hit: Some(i),
            tag: None,
        })
        .collect();
    treemap(ui, inner, parts);
}

/// The ink of a kind, mixed from the theme so every theme has all of them.
pub fn ink(t: &Theme, k: Option<Kind>) -> Color {
    let Some(k) = k else { return t.faint };
    match k {
        Kind::Games => t.pink,
        Kind::Dev => t.green,
        Kind::Productivity => t.amber,
        Kind::Photos => t.violet,
        Kind::Music => mix(t.violet, t.pink, 0.5),
        Kind::Documents => t.blue,
        Kind::Downloads => mix(t.blue, t.green, 0.5),
        Kind::Chat => mix(t.pink, t.amber, 0.5),
        Kind::Browsers => mix(t.amber, t.green, 0.5),
        Kind::Cloud => mix(t.blue, t.bright, 0.45),
        Kind::Machines => mix(t.green, t.dim, 0.5),
        Kind::Models => mix(t.pink, t.dim, 0.4),
        Kind::Archives => mix(t.amber, t.dim, 0.5),
        Kind::Apps => t.soft,
        Kind::Windows => mix(t.blue, t.dim, 0.5),
        Kind::System => mix(t.violet, t.dim, 0.6),
        Kind::Other => t.dim,
    }
}

/// The whole drive in one line, with its numbers.
fn bar(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let Some(letter) = app.drive_letter() else {
        ui.panel(r, "DRIVES", "");
        return;
    };
    let volume = app.facts.iter().flat_map(|f| &f.volumes).find(|v| v.letter == letter);
    let (total, free) = app.map().map_or_else(|| volume.map_or((0, 0), |v| (v.total, v.free)), |m| (m.total, m.free));
    let used = total.saturating_sub(free);
    let state = match (&app.mapping, app.map()) {
        (Some((c, s)), _) if *c == letter => format!("adding up… {}", size(s.iter().sum())),
        (_, Some(m)) => format!("added up {} · {} reads it again", ago(m.taken, app.clock), app.keys.label(Action::AllSafe)),
        _ => "waiting".into(),
    };
    let title = format!("DRIVE {letter}:  {} of {}", app.drive + 1, app.drives().len());
    let inner = ui.panel(r, &title, &state);
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    let y = inner.y + (inner.height > 2) as u16;
    let pct = used as f64 * 100.0 / total.max(1) as f64;
    let c = if pct > 90.0 { t.pink } else { t.bright };
    let end = ui.text(x, y - (inner.height > 2) as u16, format!("{} used", size(used)), bold(c));
    ui.text(end, y - (inner.height > 2) as u16, format!(" of {} · {} free · {}% full", whole(total), size(free), dec(pct, 0)), fg(t.soft));
    // Every kind takes its share of the line.
    let sizes = app.map().map(|m| m.root.by).or(app.mapping.as_ref().filter(|m| m.0 == letter).map(|m| m.1)).unwrap_or_default();
    let mut parts: Vec<(u64, Option<Kind>)> = Kind::ALL.into_iter().map(|k| (sizes[k as usize], Some(k))).collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.0));
    parts.push((used.saturating_sub(sizes.iter().sum()), None));
    let y = y + 1;
    let all = total.max(1).max(sizes.iter().sum()) as f64;
    let mut at = 0.0;
    for p in 0..w {
        ui.text(x + p, y, "░", fg(t.border));
    }
    for (bytes, k) in parts {
        let from = at;
        at += bytes as f64 / all * w as f64;
        for p in from.round() as u16..(at.round() as u16).min(w) {
            ui.text(x + p, y, "█", fg(ink(t, k)));
        }
    }
    if app.mapping.as_ref().is_some_and(|m| m.0 == letter) {
        ui.spinner(inner.right() - 3, inner.y);
    }
}

fn table(ui: &mut Ui, r: Rect, list: &[DiskRow], wide: bool) {
    let (app, t) = (ui.app, ui.t());
    let drive = app.drive_letter().unwrap_or('C');
    let title = match &app.place {
        Place::Kinds => "WHAT IT IS USED FOR".to_string(),
        Place::In(k) => format!("{} · LARGEST FOLDERS", k.title().to_uppercase()),
        Place::Folder(p) => {
            let names = app.map().map(|m| m.names(p).join(r"\")).unwrap_or_default();
            // The end of a long path says more than its start.
            let room = r.width.saturating_sub(24) as usize;
            let n = names.chars().count();
            if n > room { format!("…{}", names.chars().skip(n - room).collect::<String>()) } else { format!(r"{drive}:\{names}") }
        }
    };
    let info = if app.typing_filter || !app.filter.is_empty() { format!("filter: {}", app.filter) } else { String::new() };
    let inner = ui.panel(r, &title, &info);
    let body = Rect { y: inner.y + wide as u16, height: inner.height.saturating_sub(1 + wide as u16), ..inner };
    if list.is_empty() {
        let lines = if app.map().is_some() {
            ["Nothing here is large enough to show", "press esc to go back"]
        } else {
            ["Adding up every folder", "Reading only. This takes a minute the first time"]
        };
        return ui.empty(body, &pixel::SSD, &lines);
    }
    let sum = list.iter().map(|x| x.bytes).sum::<u64>().max(1) as f32;
    let most = list.first().map_or(1, |x| x.bytes).max(1) as f32;
    let end = inner.right() - 1;
    let bars = if inner.width > 44 { 12 } else { 0 };
    let sel = app.sel[DISK].min(list.len() - 1);
    let top = window(list.len(), sel, body.height as usize);
    for (i, x) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (i - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(i));
        let on = i == sel;
        if on {
            ui.select(line);
            ui.text(inner.x, y, "▌", fg(t.accent));
        }
        let c = ink(t, x.kind);
        ui.text(inner.x + 2, y, "■", fg(c));
        let numbers = end - 16 - if bars > 0 { bars + 1 } else { 0 };
        let room = numbers.saturating_sub(inner.x + 5);
        let n = x.name.chars().count();
        let name = if matches!(app.place, Place::In(_)) && n > room as usize {
            format!("…{}", x.name.chars().skip(n + 1 - room as usize).collect::<String>())
        } else {
            cut(&x.name, room)
        };
        ui.text(inner.x + 4, y, name, if on { bold(t.bright) } else { fg(t.text) });
        if bars > 0 {
            ui.bar(numbers, y, bars, x.bytes as f32 / most, c);
        }
        ui.right(end - 6, y, size(x.bytes), if on { bold(t.bright) } else { fg(t.soft) });
        ui.right(end, y, format!("{:.0}%", x.bytes as f32 * 100.0 / sum), fg(t.dim));
        if x.to.is_some() && on {
            ui.text(end + (end + 1 < inner.right()) as u16, y, "›", fg(t.accent));
        }
    }
    let y = inner.bottom() - 1;
    let more = list.len().saturating_sub(top + body.height as usize);
    if more > 0 {
        ui.right(end, y, format!("↓ {more} more"), fg(t.dim));
    }
    let hint = match &app.place {
        Place::Kinds => app.map().filter(|m| m.locked > 0).map_or("enter shows the folders behind a kind".to_string(), |m| {
            format!("{} folders are locked · {} asks for rights", m.locked, app.keys.label(Action::Admin))
        }),
        Place::In(_) => "enter looks inside a folder".into(),
        Place::Folder(_) => "enter opens · esc goes up".into(),
    };
    ui.text_in(inner.x + 2, y, inner.width.saturating_sub(14), &hint, fg(t.dim));
}

pub struct Part<'a> {
    pub bytes: u64,
    pub name: &'a str,
    pub kind: Option<Kind>,
    pub free: bool,
    pub on: bool,
    pub hit: Option<usize>,
    /// How it changed, for its outline.
    pub tag: Option<(String, Color)>,
}

pub fn treemap(ui: &mut Ui, r: Rect, mut parts: Vec<Part>) {
    let t = ui.t();
    let all = parts.iter().map(|p| p.bytes).sum::<u64>().max(1);
    // Too small to see, let alone to read.
    parts.retain(|p| p.bytes as f64 / all as f64 > 0.004);
    parts.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    let sizes: Vec<(f64, usize)> = parts.iter().enumerate().map(|(i, p)| (p.bytes as f64, i)).collect();
    let mut drawn = blocks(r, &sizes);
    // Blocks too small for their name get it on the last line.
    if r.height > 6 && drawn.iter().any(|(i, b)| !named(*b, &parts[*i])) {
        drawn = blocks(Rect { height: r.height - 1, ..r }, &sizes);
        let mut x = r.x + 1;
        for (i, _) in drawn.iter().filter(|(i, b)| !named(*b, &parts[*i])) {
            let p = &parts[*i];
            let tag = p.tag.as_ref().map(|g| format!(" {}", g.0)).unwrap_or_default();
            if x + 4 + width(p.name) + width(&tag) > r.right() {
                break;
            }
            x = ui.text(x, r.bottom() - 1, "■ ", fg(p.tag.as_ref().map_or(ink(t, p.kind), |g| g.1)));
            x = ui.text(x, r.bottom() - 1, format!("{}{tag}", p.name), fg(t.soft)) + 2;
        }
    }
    for (i, b) in drawn {
        let p = &parts[i];
        let base = ink(t, p.kind);
        let fill = if p.free {
            t.panel
        } else if p.on {
            mix(base, t.bright, 0.35)
        } else {
            mix(t.panel, base, 0.72)
        };
        let edge = if p.free { t.border } else { mix(t.panel, base, 0.4) };
        for c in b.intersection(r).positions() {
            let last = c.x + 1 == b.right() && b.width > 2 || c.y + 1 == b.bottom() && b.height > 2;
            match (p.free, last) {
                (true, _) => ui.text(c.x, c.y, "░", fg(t.border)),
                // The right and lower edges are half a cell of the darker shade.
                (_, true) if c.y + 1 == b.bottom() && b.height > 2 => {
                    ui.text(c.x, c.y, "▄", fg(edge).bg(if c.x + 1 == b.right() { edge } else { fill }))
                }
                (_, true) => ui.text(c.x, c.y, "▐", fg(edge).bg(fill)),
                _ => ui.text(c.x, c.y, "█", fg(fill)),
            };
        }
        if let Some((_, c)) = &p.tag {
            outline(ui, b.intersection(r), *c);
        }
        if let Some(h) = p.hit {
            ui.hit(b, Hit::Row(h));
        }
        label(ui, b, p, if p.free { None } else { Some(fill) });
    }
}

/// A line of pixels around a block.
fn outline(ui: &mut Ui, r: Rect, c: Color) {
    for p in r.positions() {
        if p.y == r.y {
            pixel::dot(ui.buf, p.x, p.y * 2, c);
        }
        if p.y + 1 == r.bottom() {
            pixel::dot(ui.buf, p.x, p.y * 2 + 1, c);
        }
        if p.x == r.x || p.x + 1 == r.right() {
            ui.text(p.x, p.y, "█", fg(c));
        }
    }
}

/// There is room for its name inside the block.
fn named(r: Rect, p: &Part) -> bool {
    r.width >= 7 && r.height >= 2 && (r.width >= width(p.name) + 2 || r.width >= 10)
}

fn label(ui: &mut Ui, r: Rect, p: &Part, on: Option<Color>) {
    let t = ui.t();
    if !named(r, p) {
        return;
    }
    let bg = on.unwrap_or(t.panel);
    let ink = match on {
        None => t.soft,
        // The dark blocks without a kind need light letters.
        _ if p.kind.is_none() && !p.on => t.bright,
        _ => t.ink,
    };
    if let Some((tag, c)) = &p.tag {
        // Inside the outline. How much it changed matters more than its whole size.
        let lines = [(p.name, bold(ink).bg(bg)), (tag, bold(t.ink).bg(*c)), (&size(p.bytes), fg(ink).bg(bg))];
        for (i, (s, st)) in lines.into_iter().enumerate().take(r.height.saturating_sub(1).max(1) as usize) {
            ui.text_in(r.x + 2, r.y + (r.height > 2) as u16 + i as u16, r.width.saturating_sub(4), s, st);
        }
        return;
    }
    ui.text_in(r.x + 1, r.y, r.width - 2, p.name, bold(ink).bg(bg));
    let s = size(p.bytes);
    if r.height > 2 && r.width >= width(&s) + 3 {
        ui.text(r.x + 1, r.y + 1, s, fg(ink).bg(bg));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_fill_the_area_in_proportion() {
        let many = [(362.0, 0), (287.0, 7), (74.0, 1), (58.0, 2), (34.0, 3), (31.0, 4), (22.0, 5)];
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
        assert!((games / 720.0 - 362.0 / 868.0).abs() < 0.05);
    }
}
