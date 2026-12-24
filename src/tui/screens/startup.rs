//! How long the last boot took, and what starts with Windows.

use super::rows;
use crate::core::fmt::dec;
use crate::core::snapshot::{Boot, Reading};
use crate::tui::app::STARTUP;
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::ui::{Hit, Ui, bold, fg, window};
use crate::win::locale;
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let (top, rest) = rows(r, if wide { 13 } else { 3 }, wide as u16);
    boot(ui, top, wide);
    items(ui, rest, wide);
}

fn seconds(v: f32) -> String {
    dec(v as f64, 1)
}

/// The change against a boot about a month earlier.
fn earlier(b: &Boot) -> Option<(f32, String)> {
    let old = b.history.iter().rev().find(|h| b.at - h.0 > 20 * 86_400).or_else(|| b.history.first().filter(|h| h.0 < b.at))?;
    // Both without the firmware time, which older boots do not have.
    Some((b.history.last()?.1 - old.1, format!("vs {}", locale::day(old.0))))
}

fn boot(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let b = match app.facts.as_ref().map(|f| &f.boot) {
        Some(Reading::Ok(b)) => b,
        other => {
            let inner = ui.panel(r, "LAST BOOT", "");
            let lines: [&str; 2] = match other {
                None => ["Reading the boot log", ""],
                Some(Reading::NeedsAdmin) => {
                    ["Windows only shows boot times to administrators", "Open Triage as administrator, or scan and press A in the Doctor"]
                }
                _ => ["Windows has not recorded a boot time", ""],
            };
            return ui.empty(inner, if wide { &pixel::CHIP } else { &[] }, &lines);
        }
    };
    let day = if locale::day(b.at) == locale::day(app.clock) { "today".into() } else { locale::day(b.at) };
    let when = format!("{day} {} · from boot event logs", app.time(b.at));
    let inner = ui.panel(r, "LAST BOOT", &when);
    let change = earlier(b).map(|(d, since)| {
        let (m, c) = if d < 0.0 { ("▼", t.green) } else { ("▲", t.amber) };
        (format!("{m} {} s {since}", seconds(d.abs())), c)
    });
    if !wide {
        let x = ui.text(inner.x + 1, inner.y, format!("{} s", seconds(b.total())), bold(t.bright));
        let x = ui.text(x, inner.y, " until the desktop  ", fg(t.dim));
        if let Some((s, c)) = change {
            ui.text(x, inner.y, s, fg(c));
        }
        return;
    }
    let x = inner.x + 2;
    let end = ui.big(x, inner.y, &seconds(b.total()), t.bright);
    ui.text(end + 1, inner.y + 2, "s", bold(t.soft));
    ui.text(x, inner.y + 4, "until the desktop", fg(t.soft));
    if let Some((s, c)) = change {
        ui.text(x, inner.y + 5, s, fg(c));
    }
    let left = inner.x + 40;
    let w = inner.right().saturating_sub(left + 9);
    let step =
        [1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 30.0, 60.0].into_iter().find(|s| s * 5.0 >= b.phases.iter().map(|p| p.1).sum()).unwrap_or(120.0);
    let scale = w as f32 / (step * 5.0);
    let ink = [t.faint, t.soft, t.dim, t.pink];
    let mut at = 0.0;
    for (i, (name, s)) in b.phases.iter().enumerate().take(4) {
        let y = inner.y + 1 + i as u16 * 2;
        ui.right(left - 1, y, name, fg(t.soft));
        let from = left + (at * scale).round() as u16;
        at += s;
        let to = (left + (at * scale).round() as u16).max(from + 1);
        ui.text(from, y, "█".repeat((to - from) as usize), fg(ink[i]));
        ui.text(to + 1, y, format!("{} s", seconds(*s)), fg(t.dim));
    }
    for i in 0..=5u16 {
        let s = i as f32 * step;
        let x = left + (s * scale).round() as u16;
        ui.text(x, inner.y + 8, "┊", fg(t.faint));
        ui.text(x, inner.y + 9, format!("{s:.0}s"), fg(t.dim));
    }
}

fn items(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let list = app.startup_items();
    let on = list.iter().filter(|x| x.on).count();
    let mut info = format!("{on} on · {} off", list.len() - on);
    if app.typing_filter || !app.filter.is_empty() {
        info = format!("filter: {}{}", app.filter, if app.typing_filter { "█" } else { "" });
    }
    let inner = ui.panel(r, "STARTS WITH WINDOWS", &info);
    let bar = if wide { 20 } else { 10 };
    let name = inner.x + 6;
    // Wide screens get more room for names.
    let extra = inner.width.saturating_sub(116) / 3;
    let (place, cost_x, maker) =
        if wide { (name + 33 + extra, name + 55 + extra * 2, name + 85 + extra * 2) } else { (name + 27, name + 49, inner.right()) };
    ui.text(name, inner.y, "APP", bold(t.dim));
    ui.text(place, inner.y, "WHERE", bold(t.dim));
    ui.text(cost_x, inner.y, "CPU TIME AT START", bold(t.dim));
    if wide {
        ui.text(maker, inner.y, "PUBLISHER", bold(t.dim));
    }
    let head = 1 + wide as u16;
    let foot = if wide { 3 } else { 1 };
    let body = Rect { y: inner.y + head, height: inner.height.saturating_sub(head + foot), ..inner };
    if list.is_empty() {
        let s: &[&str] = match (&app.facts, app.filter.is_empty()) {
            (None, _) => &["Reading what starts with Windows"],
            (_, true) => &["Nothing starts with Windows here"],
            _ => &["Nothing matches the filter", "press esc to clear it"],
        };
        ui.empty(body, &[], s);
    }
    let max = list.iter().filter_map(|x| x.cost).fold(0.1, f32::max);
    let sel = app.sel[STARTUP];
    let top = window(list.len(), sel, body.height as usize);
    for (i, x) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (i - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(i));
        if i == sel {
            ui.tint(line, t.surface);
            ui.text(inner.x, y, "▌", fg(t.accent));
        }
        let pill = if x.on { bold(t.ink).bg(t.green) } else { fg(t.dim).bg(t.surface) };
        ui.text(inner.x + 1, y, if x.on { " ON " } else { " OFF" }, pill);
        let st = match (i == sel, x.on) {
            (true, _) => bold(t.bright),
            (_, true) => fg(t.text),
            _ => fg(t.dim),
        };
        ui.text_in(name, y, place - name - 1, &x.name, st);
        ui.text_in(place, y, cost_x - place - 1, &x.place, fg(t.dim));
        let c = x.cost.filter(|_| x.on).unwrap_or(0.0);
        let n = ((c / max * bar as f32).round() as usize).max((c > 0.0) as usize);
        let ink = match c {
            1.0.. => t.pink,
            0.5.. => t.amber,
            _ => t.soft,
        };
        let end = ui.text(cost_x, y, "▄".repeat(n), fg(ink));
        ui.text(end, y, "·".repeat(bar - n), fg(t.border));
        let word = match (x.on, x.cost) {
            (false, _) => "off".into(),
            (_, Some(c)) => format!("{} s", seconds(c)),
            _ => "–".into(),
        };
        ui.text(cost_x + bar as u16 + 2, y, word, fg(if x.on { t.text } else { t.faint }));
        if wide {
            ui.text_in(maker, y, inner.right().saturating_sub(maker + 1), &x.publisher, fg(t.dim));
        }
    }
    let hidden = list.len().saturating_sub(top + body.height as usize);
    if hidden > 0 {
        ui.right(inner.right() - 1, body.bottom(), format!("↓ {hidden} more"), fg(t.dim));
    }
    let y = inner.bottom() - 1 - wide as u16;
    let undo = app.keys.label(Action::Changes);
    let s = format!("Turning an item off never uninstalls it. Every switch can be undone ({undo}).");
    ui.text_in(inner.x + 2, y, inner.width - 4, &s, fg(t.dim));
}
