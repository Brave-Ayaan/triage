//! Before and after, the overall result, and the score over time.

use super::{rows, split};
use crate::core::bench::{Bench, Comparison};
use crate::core::fmt::dec;
use crate::core::history::{cause, percent, versus};
use crate::tui::app::{App, JobKind};
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::ui::{Ui, bold, fg, wrap};
use crate::win::locale;
use ratatui::layout::Rect;

/// The newest run and the one before it.
fn pair(app: &App) -> Option<(Option<&Bench>, &Bench)> {
    let b = &app.history.benches;
    Some((b.len().checked_sub(2).map(|i| &b[i]), b.last()?))
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let busy = app.job.as_ref().is_some_and(|j| j.kind == JobKind::Bench);
    let Some((old, new)) = pair(app) else {
        let inner = ui.panel(r, "BENCHMARK", "");
        if busy {
            return running(ui, Rect { y: inner.y + inner.height / 3, ..inner });
        }
        let k = app.keys.label(Action::Bench);
        let line = format!("Press {k} to measure this PC. It takes about a minute.");
        return ui.empty(
            inner,
            &pixel::CHIP,
            &[
                "No benchmark yet",
                &line,
                "It writes one 512 MB test file and deletes it again.",
                "Close games and big programs first for a fair result.",
            ],
        );
    };
    let c = old.map(|o| versus(&app.log, o, new));
    if !wide {
        let (a, b) = rows(r, 4, 0);
        if busy {
            let inner = ui.panel(a, "MEASURING", "");
            ui.comet(a, ui.t().amber);
            running(ui, inner);
        } else {
            short(ui, a, old, new, c.as_ref());
        }
        return parts(ui, b, old, new, c.as_ref(), false);
    }
    let (left, right) = split(r, r.width - 42 - r.width.saturating_sub(118) / 4);
    parts(ui, left, old, new, c.as_ref(), true);
    let (top, bottom) = rows(right, 14, 0);
    if busy {
        let inner = ui.panel(top, "MEASURING", "");
        ui.comet(top, ui.t().amber);
        running(ui, Rect { y: inner.y + 1, ..inner });
    } else {
        result(ui, top, old, new, c.as_ref());
    }
    scores(ui, bottom);
}

fn running(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let Some(j) = &ui.app.job else { return };
    let (x, w) = (r.x + 2, r.width.saturating_sub(4));
    let part = ui.glide(ui.app.part);
    ui.progress(x, r.y, w, part, t.amber);
    ui.text_in(x, r.y + 1, w, &format!("{:.0}%  ·  {}", j.part * 100.0, j.stage), fg(t.soft));
    if r.height > 6 {
        ui.text_in(x, r.y + 3, w, "Leave the PC alone for a fair result.", fg(t.dim));
    }
}

fn parts(ui: &mut Ui, r: Rect, old: Option<&Bench>, new: &Bench, c: Option<&Comparison>, wide: bool) {
    let t = ui.t();
    let same = old.is_some_and(|o| o.on_ac == new.on_ac && o.mode == new.mode);
    let info = if same { format!("both {}", new.state()) } else { new.state() };
    let title = if old.is_some() { "BEFORE → AFTER" } else { "RESULT PER PART" };
    let inner = ui.panel(r, title, &info);
    let n = new.parts.len() as u16;
    let head = (inner.height > n * 3 + 2) as u16;
    let room = (inner.height - 1 - head) / n.max(1);
    // On a small screen every part keeps one line, and the old value shows as the change.
    let both = old.is_some() && room >= 2;
    let step = room.clamp(1, 4);
    let x = inner.x + 22;
    let full = inner.right().saturating_sub(x + 19);
    for (i, (p, v)) in new.parts.iter().enumerate() {
        let y = inner.y + head + i as u16 * step;
        if y >= inner.bottom() - 1 {
            break;
        }
        ui.text_in(inner.x + 2, y, 19, p.title(), fg(t.text));
        let row = c.and_then(|c| c.rows.iter().find(|r| r.0 == *p));
        let max = row.map_or(*v, |r| r.1.max(r.2));
        let len = |v: f64| ((v / max * full as f64).round() as u16).max(1);
        let mut y = y;
        if let Some((_, b, ..)) = row.filter(|_| both) {
            let end = ui.text(x, y, "█".repeat(len(*b) as usize), fg(t.faint));
            ui.text(end + 1, y, p.text(*b), fg(t.dim));
            y += 1;
        }
        let d = row.map_or(0.0, |r| r.3);
        let ink = match d {
            _ if d >= p.noise() => t.green,
            _ if d <= -p.noise() => t.pink,
            _ => t.soft,
        };
        let end = ui.text(x, y, "█".repeat(len(*v) as usize), fg(ink));
        let label =
            if row.is_none() || wide { format!("{} {}", p.text(*v), if row.is_none() { p.unit() } else { "" }) } else { p.text(*v) };
        ui.text(end + 1, y, label, fg(t.bright));
        if row.is_some() {
            ui.right(inner.right() - 2, y, percent(d), if d.abs() >= p.noise() { bold(ink) } else { fg(t.dim) });
        }
    }
    let y = inner.bottom() - 1;
    let day = |t| locale::day(t);
    if let Some(m) = new.missing() {
        ui.text_in(inner.x + 2, y, inner.width - 4, &m, fg(t.amber));
    } else if let Some(o) = old {
        ui.text(inner.x + 2, y, "■", fg(t.faint));
        let e = ui.text(inner.x + 4, y, format!("before ({})", day(o.time)), fg(t.dim));
        ui.text(e + 3, y, "■", fg(t.soft));
        let e = ui.text(e + 5, y, format!("after ({})", day(new.time)), fg(t.dim));
        ui.text_in(e + 3, y, inner.right().saturating_sub(e + 4), "noise: 2%, latency 6%, disk 15%", fg(t.dim));
    } else {
        ui.text_in(inner.x + 2, y, inner.width - 4, "Run it again after a change to see what the change did.", fg(t.dim));
    }
}

/// "+4.8" as a big number, or the score of a first run.
fn headline(ui: &Ui, new: &Bench, c: Option<&Comparison>) -> (String, &'static str, ratatui::style::Color) {
    let t = ui.t();
    match c {
        Some(c) => {
            let p = percent(c.overall);
            let ink = match c.overall {
                x if x > 0.0 => t.green,
                x if x < 0.0 => t.pink,
                _ => t.bright,
            };
            (p.trim_end_matches('%').into(), "%", ink)
        }
        None => (dec(new.score(), 0), "points", t.bright),
    }
}

fn best(app: &App, new: &Bench) -> &'static str {
    let s = new.score();
    match app.history.benches.iter().filter(|b| b.time != new.time && b.same_parts(new)).map(|b| b.score()).max_by(f64::total_cmp) {
        None => "first result on record",
        Some(m) if s > m => "overall · best result on record",
        _ => "overall",
    }
}

fn result(ui: &mut Ui, r: Rect, old: Option<&Bench>, new: &Bench, c: Option<&Comparison>) {
    let t = ui.t();
    let app = ui.app;
    let info = old.map_or(locale::day(new.time), |o| format!("vs {}", locale::day(o.time)));
    let inner = ui.panel(r, "RESULT", &info);
    let (x, w) = (inner.x + 2, inner.width - 4);
    let (number, unit, ink) = headline(ui, new, c);
    let end = ui.big(x, inner.y, &number, ink);
    ui.text(end + 1, inner.y + 2, unit, bold(ink));
    ui.text(x, inner.y + 4, best(app, new), fg(t.soft));
    let (Some(c), Some(o)) = (c, old) else {
        for (i, l) in wrap("1000 points is a mid-range PC of 2024. Run it again after a fix to see the difference.", w).iter().enumerate() {
            ui.text(x, inner.y + 6 + i as u16, l, fg(t.dim));
        }
        return;
    };
    let largest = c.largest().map_or(("nothing beyond noise".to_string(), t.soft), |l| {
        (format!("{} {}", l.0.title().to_lowercase(), percent(l.3)), if l.3 > 0.0 { t.green } else { t.pink })
    });
    let why = match (c.largest(), cause(&app.log, o, new)) {
        (None, _) => ("–".to_string(), t.dim),
        (_, Some((what, at))) => (format!("{what} · {}", locale::day(at)), t.bright),
        _ => ("nothing Triage changed".into(), t.soft),
    };
    let known = o.temp_c.is_some() && new.temp_c.is_some();
    let same = if c.differs.is_empty() {
        (if known { "comparable ✓" } else { "comparable (temperature unknown)" }.to_string(), t.soft)
    } else {
        (c.differs.join(", "), t.amber)
    };
    for (i, (k, (v, c))) in [("largest", largest), ("likely why", why), ("conditions", same)].into_iter().enumerate() {
        let y = inner.y + 6 + i as u16;
        ui.text(x, y, k, fg(t.dim));
        ui.text_in(x + 12, y, w.saturating_sub(12), &v, fg(c));
    }
    let mut quiet: Vec<&str> = Vec::new();
    for p in c.rows.iter().filter(|r| r.3.abs() < r.0.noise()) {
        // A group is only quiet when none of its parts moved.
        let loud = c.rows.iter().any(|r| r.0.group() == p.0.group() && r.3.abs() >= r.0.noise());
        if !loud && !quiet.contains(&p.0.group()) {
            quiet.push(p.0.group());
        }
    }
    let line =
        if c.differs.is_empty() { format!("within noise: {}", quiet.join(", ")) } else { "Not a fair comparison: run it again.".into() };
    if !quiet.is_empty() || !c.differs.is_empty() {
        ui.text_in(x, inner.y + 10, w, &line, fg(if c.differs.is_empty() { t.dim } else { t.amber }));
    }
}

fn short(ui: &mut Ui, r: Rect, old: Option<&Bench>, new: &Bench, c: Option<&Comparison>) {
    let t = ui.t();
    let info = old.map_or(locale::day(new.time), |o| format!("vs {}", locale::day(o.time)));
    let inner = ui.panel(r, "RESULT", &info);
    let (number, unit, ink) = headline(ui, new, c);
    let e = ui.text(inner.x + 1, inner.y, format!("{number} {unit}"), bold(ink));
    ui.text(e + 2, inner.y, best(ui.app, new), fg(t.soft));
    let line = match c {
        Some(c) if !c.differs.is_empty() => format!("not a fair comparison: {}", c.differs.join(", ")),
        Some(c) => {
            c.largest().map_or("all parts within noise".into(), |l| format!("largest: {} {}", l.0.title().to_lowercase(), percent(l.3)))
        }
        None => "Run it again after a change to see what the change did.".into(),
    };
    ui.text_in(inner.x + 1, inner.y + 1, inner.width - 2, &line, fg(t.dim));
}

/// (time, score) of the runs with the same parts as the newest one. A run without the disk parts has
/// a score that means something else.
pub fn comparable(app: &App) -> Vec<(i64, f64)> {
    let all = &app.history.benches;
    all.iter().filter(|b| all.last().is_some_and(|l| l.same_parts(b))).map(|b| (b.time, b.score())).collect()
}

fn scores(ui: &mut Ui, r: Rect) {
    let v = comparable(ui.app);
    let inner = ui.panel(r, "SCORE HISTORY", &v.last().map_or(String::new(), |l| format!("{:.0} points", l.1)));
    super::history::columns_chart(ui, Rect { x: inner.x + 2, width: inner.width - 4, ..inner }, &v, 0.6);
}
