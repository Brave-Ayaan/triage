//! The Doctor before, during and after a scan.

use super::{columns, rows, split};
use crate::core::fmt::{count, size};
use crate::core::model::{Area, Finding, Fix, PROBLEM_WEIGHT, Severity, WARN_WEIGHT};
use crate::core::scan::{Scan, enabled};
use crate::core::snapshot::{Hold, SysSample};
use crate::tui::app::{CheckState, JobKind, StepLine};
use crate::tui::fx::{self, Smooth};
use crate::tui::keys::Action;
use crate::tui::pixel::{self, Mood};
use crate::tui::ui::{Hit, Ui, bold, fg, width, window, wrap};
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    if app.job.as_ref().is_some_and(|j| j.kind == JobKind::Scan) {
        scanning(ui, r, wide);
    } else if let Some(s) = &app.scan {
        report(ui, r, wide, s);
    } else {
        welcome(ui, r);
    }
}

fn welcome(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let inner = ui.panel(r, "DOCTOR", "nothing scanned yet");
    let k = |a| ui.app.keys.label(a).to_string();
    let (s, q) = (k(Action::Scan), k(Action::QuickScan));
    let y = inner.y + inner.height.saturating_sub(12) / 2;
    ui.center(inner, y, &format!("A scan looks at {} areas and explains what it finds in plain words.", Area::ALL.len()), fg(t.text));
    ui.center(inner, y + 1, "It only reads. Nothing is changed.", fg(t.soft));
    for (i, (key, what, a)) in
        [(&s, "full scan, watches the PC for a minute", Action::Scan), (&q, "quick scan, a few seconds", Action::QuickScan)]
            .into_iter()
            .enumerate()
    {
        let y = y + 3 + i as u16;
        let x = inner.x + inner.width.saturating_sub(44) / 2;
        let end = ui.key(x, y, key, if i == 0 { t.accent } else { t.soft });
        let end = ui.text(end + 1, y, what, fg(t.text));
        ui.hit(Rect::new(x, y, end - x, 1), Hit::Do(a));
    }
    if inner.height >= 16 {
        ui.medi(inner.x + inner.width / 2 - 8, y + 6, Mood::Idle, &[]);
    }
}

fn scanning(ui: &mut Ui, r: Rect, wide: bool) {
    if !wide {
        let (a, b) = rows(r, r.height - 5, 0);
        checks(ui, a);
        return progress(ui, b, false);
    }
    let (left, right) = split(r, r.width * 52 / 100 + 1);
    checks(ui, left);
    // The graphs have nothing to show before the watch, and a quick scan does not watch.
    let (top, bottom) = rows(right, right.height - 12, 0);
    if ui.app.view.samples.is_empty() {
        doing(ui, top);
    } else {
        watch(ui, top);
    }
    progress(ui, bottom, true);
}

fn checks(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let list: Vec<_> = enabled(&app.cfg).into_iter().filter(|c| !c.online()).collect();
    let states = &app.view.states;
    let done = |id| matches!(states.get(id), Some(CheckState::Done(_)));
    let n = list.iter().filter(|c| done(c.info().id)).count();
    let inner = ui.panel(r, "CHECKS", &format!("{n} / {}", list.len()));
    // Heading, checks and an empty line per area.
    let mut lines = Vec::new();
    for a in Area::ALL {
        let own: Vec<_> = list.iter().filter(|c| c.info().area == a).map(|c| c.info()).collect();
        if own.is_empty() {
            continue;
        }
        lines.push((a.title(), None, format!("{}/{}", own.iter().filter(|i| done(i.id)).count(), own.len())));
        lines.extend(own.iter().map(|i| (i.name, Some(i.id), String::new())));
        lines.push(("", None, String::new()));
    }
    lines.pop();
    // During the watch, the checks that wait for it.
    let watching = app.view.running.is_none() && !app.view.samples.is_empty();
    let waits: Vec<_> = list.iter().filter(|c| watching && c.watches() && !done(c.info().id)).map(|c| c.info().id).collect();
    let now = app.view.running.or(waits.first().copied());
    let at = now.and_then(|id| lines.iter().position(|l| l.1 == Some(id))).unwrap_or(0);
    let body = Rect { y: inner.y + 1, height: inner.height.saturating_sub(2), ..inner };
    let top = window(lines.len(), at, body.height as usize);
    for (i, (name, id, info)) in lines.iter().skip(top).take(body.height as usize).enumerate() {
        let y = body.y + i as u16;
        let Some(id) = id else {
            ui.text(inner.x + 2, y, name, bold(t.dim));
            ui.right(inner.right() - 2, y, info, fg(t.dim));
            continue;
        };
        let running = app.view.running == Some(*id) && !done(id);
        let (name_st, note) = match states.get(id) {
            _ if running => {
                ui.tint(Rect { y, height: 1, ..inner }, t.surface);
                ui.spinner(inner.x + 3, y);
                (bold(t.bright), ("checking", t.amber))
            }
            _ if waits.contains(id) => {
                ui.spinner(inner.x + 3, y);
                (fg(t.text), ("watching", t.amber))
            }
            Some(CheckState::Done(s)) => {
                let (i, c) = ui.icon(*s);
                ui.text(inner.x + 4, y, i, bold(c));
                match s {
                    Severity::Warn => (fg(t.text), ("worth fixing", t.amber)),
                    Severity::Problem => (fg(t.text), ("problem", t.pink)),
                    _ => (fg(t.soft), ("", t.dim)),
                }
            }
            _ => {
                ui.text(inner.x + 4, y, "·", fg(t.faint));
                (fg(t.dim), ("", t.dim))
            }
        };
        ui.text_in(inner.x + 6, y, inner.width.saturating_sub(22), name, name_st);
        ui.right(inner.right() - 2, y, note.0, fg(note.1));
        if app.details {
            ui.right(inner.right() - 2 - if note.0.is_empty() { 0 } else { width(note.0) + 1 }, y, id, fg(t.dim));
        }
    }
}

/// Every step so far with what came out of it, the latest at the bottom.
fn doing(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let steps = &app.view.steps;
    let inner = ui.panel(r, "WHAT TRIAGE IS DOING", &count(steps.iter().filter(|s| s.took.is_some()).count() as u64, "step"));
    let (x, w) = (inner.x + 6, inner.width.saturating_sub(8));
    // A step, and its result below it when both do not fit in one line.
    let mut lines: Vec<(Option<&StepLine>, String)> = vec![];
    for s in steps {
        let time = s.took.unwrap_or(app.now.saturating_sub(s.at)) / 1000;
        let time = if time > 0 { format!("{time} s") } else { String::new() };
        if width(&s.name) + width(&s.note) + width(&time) + 5 <= w {
            let both = if s.note.is_empty() || time.is_empty() { "" } else { " · " };
            lines.push((Some(s), format!("{}{both}{time}", s.note)));
        } else {
            lines.push((Some(s), time));
            lines.extend(wrap(&s.note, w).into_iter().map(|l| (None, l)));
        }
    }
    let body = Rect { y: inner.y + 1, height: inner.height.saturating_sub(2), ..inner };
    let skip = lines.len().saturating_sub(body.height as usize);
    for (y, (step, note)) in (body.y..).zip(lines.iter().skip(skip)) {
        let Some(s) = step else {
            ui.text_in(x, y, w, note, fg(t.dim));
            continue;
        };
        let on = s.took.is_none();
        if on {
            ui.tint(Rect { y, height: 1, ..inner }, t.surface);
            ui.spinner(inner.x + 3, y);
        } else {
            let bad = s.note.starts_with("skipped");
            ui.text(inner.x + 4, y, if bad { "!" } else { "✓" }, bold(if bad { t.amber } else { t.green }));
        }
        ui.text_in(x, y, w, &s.name, if on { bold(t.bright) } else { fg(t.soft) });
        ui.right(inner.right() - 2, y, note, fg(if on { t.amber } else { t.dim }));
    }
}

fn watch(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let s = &app.view.samples;
    let total = app.cfg.scan.watch_seconds as usize;
    let clock = |n: usize| format!("{}:{:02}", n / 60, n % 60);
    let inner = ui.panel_in(r, "LIVE WATCH", "", t.border, bold(t.bright), t.panel);
    ui.right(
        r.right() - 1,
        r.y,
        format!(" {} / {} ", clock(s.len().min(total)), clock(total)),
        fg(if s.is_empty() { t.dim } else { t.amber }),
    );
    let each = (inner.height / 4).max(3);
    type Get = fn(&SysSample) -> f32;
    let parts: [(&str, Get); 4] = [("CPU", |s| s.cpu), ("GPU", |s| s.gpu), ("DISK", |s| s.disk), ("NET", |s| s.net)];
    let x = inner.x + 8;
    let w = inner.width.saturating_sub(10);
    for (i, (name, get)) in parts.into_iter().enumerate() {
        let y = inner.y + i as u16 * each;
        ui.text(inner.x + 1, y, name, bold(t.soft));
        let now = s.last().map_or(0.0, get);
        ui.text(inner.x + 2, y + 1, format!("{now:>3.0}%"), fg(if s.is_empty() { t.faint } else { t.bright }));
        // The width stands for the whole watch: each column shows the highest reading in its share.
        let total = total.max(s.len()).max(1);
        let col = |at: usize| (at * w as usize / total) as u16;
        let filled = col(s.len());
        let v: Vec<f32> = (0..filled as usize)
            .map(|c| {
                let from = c * total / w as usize;
                let to = ((c + 1) * total / w as usize).clamp(from + 1, s.len().max(from + 1));
                s.get(from..to).unwrap_or_default().iter().map(get).fold(0.0, f32::max)
            })
            .collect();
        let mut h = 3.min(each);
        if i == 0 {
            // When and why the processor was held back.
            h -= 1;
            for c in 0..filled {
                let from = c as usize * total / w as usize;
                let to = ((c as usize + 1) * total / w as usize).clamp(from + 1, s.len().max(from + 1));
                let hold = s.get(from..to).unwrap_or_default().iter().filter_map(SysSample::hold).max_by_key(|h| *h == Hold::Heat);
                let ink = match hold {
                    None => t.faint,
                    Some(Hold::Heat) => t.pink,
                    Some(Hold::Power) => t.amber,
                };
                ui.text(x + c, y + h, "▄", fg(ink));
            }
            let seen: Vec<Hold> = s.iter().filter_map(SysSample::hold).collect();
            let mut at = inner.right() - 1;
            for (kind, text, ink) in [(Hold::Power, "■ power limit", t.amber), (Hold::Heat, "■ heat limit", t.pink)] {
                if seen.contains(&kind) {
                    at = at.saturating_sub(width(text) + 1);
                    ui.text(at, r.bottom() - 1, text, fg(ink));
                }
            }
        }
        ui.graph(Rect::new(x, y, w, h), &v, w - filled, &|v| if v > 80.0 { t.pink } else { t.soft });
        if i == 0
            && let Some((at, name, time)) = &app.view.spike
        {
            let at = x + col(*at);
            let label = format!("▲ {name} spike {}", app.time(*time));
            if each <= 3 {
                // No free line below the graph, so it goes into the frame.
                ui.text_in(r.x + 14, r.y, r.width.saturating_sub(30), &format!(" {label} "), fg(t.pink));
                continue;
            }
            let x = at.min(inner.right().saturating_sub(width(&label) + 1)).max(x);
            ui.text_in(x, y + 3, inner.right() - x, &label, fg(t.pink));
        }
    }
}

fn progress(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let Some(j) = &app.job else { return };
    let inner = ui.panel(r, "PROGRESS", "");
    ui.comet(r, t.amber);
    let y = inner.y + wide as u16;
    let (x, w) = (inner.x + 1, inner.width - 2);
    let part = ui.glide(app.part);
    ui.progress(x, y, w, part, t.amber);
    let spent = j.spent(app.now) as f32 / 1000.0;
    let left = match app.view.samples.len() as f32 {
        _ if app.view.quick => 5.0,
        // The watch is nearly all of a scan, and its length is known.
        0.0 => app.cfg.scan.watch_seconds as f32 + 10.0,
        n => app.cfg.scan.watch_seconds as f32 - n,
    }
    .max(1.0);
    let left = if left > 90.0 {
        format!("about {:.0} min left", (left / 60.0).ceil())
    } else if left > 45.0 {
        "about 1 min left".into()
    } else {
        format!("about {:.0} s left", (left / 5.0).ceil() * 5.0)
    };
    let line = if app.preparing() {
        let text = format!("Prepping and gathering data · {spent:.0} s so far");
        if w > 70 { text + " · changes nothing" } else { text }
    } else {
        format!("{:.0}% · {} · read-only, changes nothing", j.part * 100.0, left.replace("about ", "~"))
    };
    ui.text_in(x, y + 1, w, &line, fg(t.soft));
    if wide && inner.height >= 10 {
        let area = app.view.running.and_then(|id| enabled(&app.cfg).into_iter().find(|c| c.info().id == id));
        let busy = app.view.busiest.as_ref().filter(|_| app.view.running.is_none() && !app.view.samples.is_empty());
        if let Some((name, cpu)) = busy {
            let name = crate::tui::ui::cut(name, 20);
            return ui.medi(inner.right() - 18, inner.bottom() - 7, Mood::Scan, &["busiest right now:", &name, &format!("{cpu:.0}% CPU")]);
        }
        let what = match area.map(|c| c.info().area) {
            _ if !app.view.samples.is_empty() && app.view.running.is_none() => "how busy your PC is",
            Some(Area::Cpu) => "your processor",
            Some(Area::Gpu) => "your graphics setup",
            Some(Area::Memory) => "your memory",
            Some(Area::Storage) => "your drives",
            Some(Area::Thermals) => "heat and power",
            Some(Area::Startup) => "what starts up",
            Some(Area::Network) => "your network",
            Some(Area::Windows) => "Windows settings",
            Some(Area::Sleep) => "battery and sleep",
            None => "your PC",
        };
        ui.medi(inner.right() - 18, inner.bottom() - 7, Mood::Scan, &["hmm… let me look at", what]);
    }
}

/// Tiles in the first row of the report card. The second has the rest.
pub const TOP: usize = 5;

fn report(ui: &mut Ui, r: Rect, wide: bool, s: &Scan) {
    let (top, rest) = rows(r, if wide { 9 } else { 5 }, wide as u16);
    banner(ui, top, wide, s);
    let app = ui.app;
    let age = app.now.saturating_sub(app.report_at);
    if app.report_at > 0 && !app.still() && app.poke <= app.report_at && age < fx::SPARKLE {
        let ink = if s.findings.iter().any(Finding::to_fix) { app.theme.amber } else { app.theme.green };
        fx::sparkle(ui.buf, top, age, ink);
        ui.animate();
    }
    let (a, b) = rows(rest, rest.height / 2, 0);
    for (i, c) in columns(a, TOP as u16, wide as u16).into_iter().chain(columns(b, (Area::ALL.len() - TOP) as u16, wide as u16)).enumerate()
    {
        tile(ui, i, c, wide, s);
        // Tiles appear one after another.
        if ui.app.report_at > 0 && !ui.app.still() && ui.app.poke <= ui.app.report_at {
            let age = ui.app.now - ui.app.report_at;
            let t = ui.t();
            if !fx::reveal(ui.buf, t, c, age.checked_sub(i as u64 * fx::RIPPLE)) {
                ui.animate();
            }
        }
    }
}

fn banner(ui: &mut Ui, r: Rect, wide: bool, s: &Scan) {
    let t = ui.t();
    let app = ui.app;
    let (bad, warn) = (s.count(Severity::Problem), s.count(Severity::Warn));
    let n = bad + warn;
    let kind = if s.quick { "quick scan" } else { "scan" };
    let (fine, skipped, all) = s.tally();
    let checked = all - skipped;
    let info = format!("{} · {kind} · {checked} checks", app.when(s.snapshot.taken));
    let title = if s.quick { "QUICK SCAN COMPLETE" } else { "SCAN COMPLETE" };
    let inner = ui.panel(r, title, &info);
    let c = match (bad, warn) {
        (0, 0) => t.green,
        (0, _) => t.amber,
        _ => t.pink,
    };
    let what = match n {
        0 => "things to fix",
        1 => "thing worth fixing",
        _ => "things worth fixing",
    };
    let plural = if bad == 1 { "" } else { "s" };
    let sub = format!("{bad} problem{plural} · {fine} checks fine");
    let mut top: Vec<&Finding> = s.findings.iter().filter(|f| f.to_fix()).collect();
    top.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let clicks = top.iter().filter(|f| matches!(f.fix, Fix::OneClick { .. })).count();
    let how = match (n, clicks) {
        (0, _) if s.quick => {
            format!("Nothing found. A full scan ({}) also watches the PC for a while.", app.keys.label(Action::Scan))
        }
        (0, _) if skipped > 0 => format!("Nothing found. {} could not run.", count(skipped as u64, "check")),
        (0, _) => "Nothing slows this PC down. Nice.".to_string(),
        (_, 0) => "All guided: Triage shows you how, you make the change.".into(),
        (n, c) if n == c => format!("All can be fixed with one click: press {}.", app.keys.label(Action::Fix)),
        (n, c) => format!("{c} can be fixed with one click (press {}), {} guided.", app.keys.label(Action::Fix), n - c),
    };
    let health = s.health();
    // The score counts up once after a scan, with a few lights.
    let mut shown = Smooth::default();
    shown.set(health as f32, app.report_at);
    let shown = ui.glide(shown);
    let hc = match health {
        80.. => t.green,
        60.. => t.amber,
        _ => t.pink,
    };
    let formula = format!("100 - {bad} × {PROBLEM_WEIGHT} - {warn} × {WARN_WEIGHT}");
    if !wide {
        let x = ui.text(inner.x + 1, inner.y, n.to_string(), bold(c));
        ui.text(x + 1, inner.y, what, bold(t.bright));
        ui.right(inner.right() - 1, inner.y, format!("HEALTH {shown:.0}"), bold(hc));
        ui.bar(inner.right() - 32, inner.y, 20, shown / 100.0, hc);
        ui.text_in(inner.x + 1, inner.y + 1, inner.width - 2, &if app.details { formula } else { sub }, fg(t.dim));
        ui.text_in(inner.x + 1, inner.y + 2, inner.width - 2, &how, fg(t.soft));
        return;
    }
    let x = ui.big(inner.x + 2, inner.y, &n.to_string(), c) + 2;
    ui.text(x, inner.y + 1, what, bold(t.bright));
    ui.text(x, inner.y + 2, sub, fg(t.dim));
    let hx = inner.x + inner.width * 57 / 100;
    let room = hx - inner.x - 4;
    let worst = top.first().map(|f| if f.impact.is_empty() { f.title.clone() } else { format!("{}: {}", f.title, f.impact) });
    let text: Vec<String> = worst.iter().flat_map(|w| wrap(w, room)).take(2).chain(wrap(&how, room)).collect();
    for (i, l) in text.iter().take(3).enumerate() {
        ui.text(inner.x + 2, inner.y + 4 + i as u16, l, fg(t.soft));
    }
    ui.text(hx, inner.y + 1, "HEALTH", bold(t.dim));
    ui.bar(hx, inner.y + 2, 24, shown / 100.0, hc);
    ui.text(hx + 25, inner.y + 2, format!("{shown:.0}"), bold(t.bright));
    if app.details {
        ui.text(hx, inner.y + 3, formula, fg(t.dim));
    } else if let Some(old) = crate::core::history::last_week(&app.history.scans, s.snapshot.taken, s.quick) {
        let d = health as i32 - old.health as i32;
        let x = ui.text(hx, inner.y + 3, format!("{}: {}", crate::win::locale::day(old.time), old.health), fg(t.dim));
        let (m, c) = match d {
            0 => ("  no change".to_string(), t.dim),
            1.. => (format!("  ▲ +{d}"), t.green),
            _ => (format!("  ▼ {d}"), t.pink),
        };
        ui.text(x, inner.y + 3, m, fg(c));
    }
    // Never over the score, which ends 29 columns after its start.
    if hx + 29 <= inner.right() - 18 {
        // A hop must not cover the title.
        let edge = Rect { height: 1, ..r };
        let title: Vec<_> = edge.positions().map(|p| ui.buf[p].clone()).collect();
        ui.medi(inner.right() - 18, inner.y, if n == 0 { Mood::Happy } else { Mood::Worried }, &[]);
        edge.positions().zip(title).for_each(|(p, c)| ui.buf[p] = c);
    }
}

/// What an area's tile says: its status, a few lines, and the bottom line.
pub fn summary(s: &Scan, a: Area) -> (Severity, String, String) {
    let own: Vec<&Finding> = s.findings.iter().filter(|f| f.area == a).collect();
    let worst = own.iter().map(|f| f.severity).max().unwrap_or(Severity::Skipped);
    let mut fix: Vec<_> = own.iter().filter(|f| f.to_fix()).collect();
    fix.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let text = |l: Vec<&&Finding>| l.iter().map(|f| f.title.clone() + ".").collect::<Vec<_>>().join(" ");
    if fix.is_empty() {
        // The bottom line already says what can be cleaned.
        let fine = own.iter().filter(|f| f.severity == Severity::Fine && f.check != "cleanable").collect::<Vec<_>>();
        let tips = own.iter().filter(|f| f.severity == Severity::Info).count();
        let end = match (a, s.snapshot.cleanable, tips) {
            (Area::Storage, Some((_, all)), _) if all > 0 => format!("{} cleanable", size(all)),
            (_, _, 0) => "0 to fix".into(),
            (_, _, 1) => "1 tip".into(),
            (_, _, n) => format!("{n} tips"),
        };
        return (worst.min(Severity::Fine), text(fine), end);
    }
    let click = fix.iter().filter(|f| matches!(f.fix, Fix::OneClick { .. })).count();
    let how = match click {
        0 => "guided",
        n if n == fix.len() => "one click",
        _ => "mixed",
    };
    let end = format!("{} to fix · {how}", fix.len());
    (worst, text(fix), end)
}

fn tile(ui: &mut Ui, i: usize, r: Rect, wide: bool, s: &Scan) {
    let t = ui.t();
    let app = ui.app;
    let area = Area::ALL[i];
    let (sev, text, end) = summary(s, area);
    let on = app.sel[crate::tui::app::DOCTOR] == i;
    let flash = app.flash.as_ref().is_some_and(|f| f.1 <= app.now && f.0.contains(&area));
    let (word, art, c): (_, &[&str], _) = match sev {
        Severity::Skipped => ("NOT CHECKED", &pixel::DASH, t.dim),
        Severity::Fine | Severity::Info => ("FINE", &pixel::CHECK, t.green),
        Severity::Warn => ("WORTH FIXING", &pixel::WARN, t.amber),
        Severity::Problem => ("PROBLEM", &pixel::CROSS, t.pink),
    };
    let border = match sev {
        _ if flash => t.green,
        Severity::Warn | Severity::Problem => c,
        _ => t.border,
    };
    let fill = if on { t.surface } else { t.panel };
    let title = if wide { area.title() } else { area.title().split(' ').next().unwrap_or_default() };
    let inner = ui.panel_in(r, title, "", border, bold(t.bright), fill);
    let end = if wide { end.as_str() } else { end.split(" · ").next().unwrap_or_default() };
    ui.hit(r, Hit::Row(i));
    let (x, w) = (inner.x + 1, inner.width - 2);
    // At 120 x 30, the usual size of a new window, the picture would leave no room for words.
    let tall = wide && inner.height >= 8;
    let body = if tall {
        ui.sprite(x, inner.y, art);
        ui.text((x + 9).min(inner.right() - 1 - width(word)), inner.y + 1, word, bold(c));
        inner.y + 4
    } else {
        ui.text(x, inner.y, word, bold(c));
        inner.y + 1
    };
    let last = inner.bottom() - 1;
    let lines = wrap(&text, w);
    let room = last.saturating_sub(body + tall as u16) as usize;
    for (k, l) in lines.iter().take(room).enumerate() {
        let l = if k + 1 == room && lines.len() > room {
            format!("{}…", crate::tui::ui::cut(l, w - 1).trim_end_matches(['…', '.']))
        } else {
            l.clone()
        };
        ui.text(x, body + k as u16, l, fg(if sev >= Severity::Warn || on { t.text } else { t.soft }));
    }
    ui.text_in(x, last, w, end, fg(if sev >= Severity::Warn { c } else { t.dim }));
    if on {
        ui.text(r.x, r.y + r.height / 2, "▶", fg(t.accent));
    }
}
