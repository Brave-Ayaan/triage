//! How this PC did over time, and which changes helped.

use super::{columns, rows, split};
use crate::core::energy;
use crate::core::fmt::{dec, split as size_parts};
use crate::core::history::notable;
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::ui::{Ui, bold, cut, fg, width};
use crate::win::locale;
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let s = &app.history.scans;
    // A quick scan finds less, so its health is only compared with other quick scans.
    let quick = s.last().is_some_and(|l| l.quick);
    let health: Vec<_> = s.iter().filter(|x| x.quick == quick).map(|x| (x.time, x.health as f64)).collect();
    let boot: Vec<_> = s.iter().filter_map(|x| Some((x.time, x.boot_s? as f64))).collect();
    let free: Vec<_> = s.iter().filter(|x| x.free > 0).map(|x| (x.time, x.free as f64)).collect();
    let (top, rest) = rows(r, if wide { (r.height / 2).clamp(15, 22) } else { 9 }, 0);
    let points: Vec<_> = super::bench::comparable(app);
    let c = columns(top, 5, wide as u16);
    let tax: Vec<_> = s.iter().filter_map(|x| Some((x.time, x.tax? as f64))).collect();
    chart(ui, c[4], wide, "CPU TAX", &tax, &|v| (dec(v, 1), "%".into()), false);
    chart(ui, c[0], wide, if quick { "HEALTH (QUICK)" } else { "HEALTH" }, &health, &|v| (dec(v, 0), String::new()), true);
    chart(ui, c[3], wide, "BENCHMARK", &points, &|v| (dec(v, 0), String::new()), true);
    chart(ui, c[1], wide, "BOOT TIME", &boot, &|v| (dec(v, 1), "s".into()), false);
    let bytes = |v: f64| {
        let (n, u) = size_parts(v.max(0.0) as u64);
        (n, u.to_string())
    };
    chart(ui, c[2], wide, "FREE SPACE", &free, &bytes, true);
    let (l, right) = split(rest, if wide { rest.width / 5 + 1 } else { 24 });
    // Today is not over, so its cost would look like a saving.
    let today = locale::day_number(app.clock);
    let days = app.meter.per_day(&app.awake).into_iter().filter(|d| d.0 != today);
    let cost: Vec<_> = days.map(|(d, kwh)| (app.clock - (today - d) * 86_400, kwh)).collect();
    chart(ui, l, wide && l.height > 7, COST, &cost, &|v| energy::split(v, &app.cfg.power), false);
    changes(ui, right, wide);
}

const COST: &str = "COST/DAY, ESTIMATE";

type Text<'a> = &'a dyn Fn(f64) -> (String, String);

fn chart(ui: &mut Ui, r: Rect, wide: bool, title: &str, v: &[(i64, f64)], text: Text, up_is_good: bool) {
    let t = ui.t();
    let inner = ui.panel(r, title, "");
    let body = Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner };
    let Some(last) = v.last() else {
        use crate::core::snapshot::Reading;
        let locked = ui.app.facts.as_ref().is_some_and(|f| matches!(f.boot, Reading::NeedsAdmin));
        let why = match title {
            COST if ui.app.meter.days.is_empty() => ["No reading yet", "keep X-RAY open"],
            COST => ["n/a yet", "a full day adds it"],
            "BENCHMARK" => ["No result yet", "press b to measure"],
            _ if ui.app.history.scans.is_empty() => ["No scans yet", "press s to start"],
            "CPU TAX" => ["No reading yet", "a full scan adds it"],
            "BOOT TIME" if locked => ["Not readable yet", "press A for rights"],
            _ => ["No reading yet", "a scan adds it"],
        };
        return ui.empty(inner, &[], &why);
    };
    let (n, unit) = text(last.1);
    let first = v[0].1;
    let d = last.1 - first;
    let (word, ink) = match d {
        _ if v.len() < 2 || text(d.abs()).0.trim_matches(['0', '.', ',']).is_empty() => ("no change".to_string(), t.dim),
        _ => {
            let good = (d > 0.0) == up_is_good;
            let (n, u) = text(d.abs());
            (
                format!("{} {n}{}{u}", if d > 0.0 { "▲" } else { "▼" }, if u.is_empty() { "" } else { " " }),
                if good { t.green } else { t.amber },
            )
        }
    };
    // Without room for both, the number matters more than its unit.
    let fit = |room: u16| {
        if width(&word) > room {
            word.rsplit_once(' ').filter(|_| !unit.is_empty() && word.starts_with(['▲', '▼'])).map_or(word.as_str(), |w| w.0)
        } else {
            &word
        }
    };
    let since = format!("since {}", locale::day(v[0].0));
    if wide {
        let e = ui.big(body.x + 1, body.y, &n, t.bright) + 1;
        ui.text(e, body.y + 2, &unit, bold(t.soft));
        let room = body.right().saturating_sub(e + 1);
        if width(fit(room)) <= room {
            ui.right(body.right() - 1, body.y, fit(room), fg(ink));
        } else {
            ui.text(body.x + 1, body.y + 3, &word, fg(ink));
        }
        if v.len() > 1 && e + width(&since) < body.right() {
            ui.right(body.right() - 1, body.y + 1, since, fg(t.dim));
        }
        columns_chart(ui, Rect { x: body.x + 1, y: body.y + 4, width: body.width - 2, height: body.height - 4 }, v, 0.0);
    } else {
        let e = ui.text(body.x, body.y, format!("{n} {unit}"), bold(t.bright));
        ui.right(body.right(), body.y, cut(fit(body.right().saturating_sub(e + 1)), body.right().saturating_sub(e + 1)), fg(ink));
        columns_chart(ui, Rect { y: body.y + 1, height: body.height - 1, ..body }, v, 0.0);
    }
}

/// Pixel columns with the first and last day below. `floor` cuts off that share of the scale, so
/// small differences between similar values stay visible.
pub fn columns_chart(ui: &mut Ui, r: Rect, v: &[(i64, f64)], floor: f64) {
    let t = ui.t();
    if v.is_empty() || r.height < 3 || r.width < 3 {
        return;
    }
    let room = ((r.width + 1) / 3) as usize;
    let shown = &v[v.len().saturating_sub(room)..];
    let max = shown.iter().map(|x| x.1).fold(0.0, f64::max).max(0.001);
    let low = shown.iter().map(|x| x.1).fold(max, f64::min).min(max * floor);
    let low = if floor == 0.0 { 0.0 } else { low };
    let h = (r.height - 1) * 2;
    for (i, (_, y)) in shown.iter().enumerate() {
        let x = r.x + i as u16 * 3;
        let n = (((y - low) / (max - low).max(0.001) * (h as f64 * 0.8)).round() as u16).clamp(1, h);
        let c = if i + 1 == shown.len() { t.green } else { t.faint };
        for k in 0..n {
            pixel::dot(ui.buf, x, r.y * 2 + h - 1 - k, c);
            pixel::dot(ui.buf, x + 1, r.y * 2 + h - 1 - k, c);
        }
    }
    let y = r.bottom() - 1;
    let first = locale::day(shown[0].0);
    let e = ui.text(r.x, y, &first, fg(t.dim));
    let last = locale::day(shown[shown.len() - 1].0);
    let end = (r.x + shown.len() as u16 * 3 - 1).max(r.x + width(&last));
    if shown.len() > 1 && end > e + width(&last) {
        ui.right(end, y, last, fg(t.dim));
    }
}

fn changes(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let list = notable(&app.log, &app.history.benches);
    let inner = ui.panel(r, "WHAT TRIAGE CHANGED", &format!("{} opens changes and undo", app.keys.label(Action::Changes)));
    let body = Rect { x: inner.x + 2, y: inner.y + wide as u16, width: inner.width - 4, height: inner.height - 1 - wide as u16 };
    if list.is_empty() {
        return ui.empty(inner, &pixel::CHECK, &["Nothing yet", "Fixes and cleans show up here with what they did"]);
    }
    let effect = body.x + body.width * 62 / 100;
    for (i, n) in list.iter().take(body.height as usize).enumerate() {
        let y = body.y + i as u16;
        ui.text(body.x, y, locale::day(n.time), fg(t.dim));
        ui.text_in(body.x + 11, y, effect.saturating_sub(body.x + 12), &n.what, fg(t.text));
        let ink = match n.effect.as_str() {
            e if e.contains("+") || e.contains("freed") => t.green,
            e if e.contains(" -") => t.pink,
            _ => t.dim,
        };
        ui.text_in(effect, y, body.right().saturating_sub(effect), &n.effect, fg(ink));
    }
    if list.len() > body.height as usize {
        ui.text(body.x, body.bottom(), format!("and {} more", list.len() - body.height as usize), fg(t.dim));
    }
}
