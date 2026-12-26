//! The panel under the message line: what runs now, why, and what happened before.

use super::fx;
use super::ui::{Hit, Ui, bold, fg, wrap};
use crate::core::fmt::{count, size, span};
use ratatui::layout::Rect;
use ratatui::style::Color;

const HEIGHT: u16 = 15;

/// Slides down from the top bar.
pub fn draw(ui: &mut Ui, area: Rect) {
    let app = ui.app;
    let (open, at) = app.panel;
    let done = if app.still() { 1.0 } else { fx::part(app.now.saturating_sub(at), fx::OPEN) };
    if !open && (done >= 1.0 || at == 0) {
        return;
    }
    if done < 1.0 {
        ui.animate();
    }
    let full = HEIGHT.min(area.height.saturating_sub(4));
    let h = (full as f32 * if open { done } else { 1.0 - done }).round() as u16;
    if h < 2 {
        return;
    }
    let t = ui.t();
    let r = Rect { x: 0, y: 1, width: area.width, height: h };
    ui.hits.retain(|(hit, _)| hit.y == 0 || hit.y >= r.bottom());
    ui.hit(r, Hit::Strip);
    let key = app.keys.label(super::keys::Action::Activity);
    let inner = ui.panel_in(r, "WHAT TRIAGE IS DOING", &format!("{key} or a click closes this"), t.accent, bold(t.bright), t.strip);
    let left = Rect { x: inner.x + 1, width: (inner.width * 11 / 20).saturating_sub(2), ..inner };
    now(ui, left);
    let x = left.right() + 2;
    log(ui, Rect { x, width: inner.right().saturating_sub(x + 1), ..inner }, true);
}

/// Other things that go on beside a job.
fn beside(ui: &Ui) -> Vec<(&'static str, String, Color)> {
    let (app, t) = (ui.app, ui.t());
    let mut v = Vec::new();
    v.push(match (app.admin, app.asking) {
        (true, _) => ("admin", "on until you close Triage".into(), t.green),
        (_, true) => ("admin", "Windows is asking you now".into(), t.amber),
        _ => ("admin", format!("off · {} asks Windows", app.keys.label(super::keys::Action::Admin)), t.dim),
    });
    if let Some((s, at)) = &app.prep.now {
        v.push(("prepare", format!("{s} · {} s (reads only)", app.now.saturating_sub(*at) / 1000), t.amber));
    } else if app.prep.ready {
        v.push(("prepare", "battery and sleep reports are ready".into(), t.green));
    }
    if app.measuring {
        v.push(("cleaner", "measuring what can go (reads only)".into(), t.amber));
    }
    if let Some((c, s)) = &app.mapping {
        v.push(("disk", format!("adding up {c}: {} so far (reads only)", size(s.iter().sum())), t.amber));
    }
    if app.sampling.load(std::sync::atomic::Ordering::Relaxed) {
        v.push(("live", format!("one reading every {} s", crate::core::fmt::dec(app.cfg.dash.refresh_ms as f64 / 1000.0, 1)), t.soft));
    } else {
        v.push(("live", "paused, only the Dashboard needs it".into(), t.dim));
    }
    v
}

fn now(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    if app.prep.now.is_some() {
        // The seconds count on.
        ui.wake(app.now + 1000);
    }
    let mut y = r.y;
    let line = |ui: &mut Ui, y: u16, s: &str, c: Color| {
        if y < r.bottom() {
            ui.text_in(r.x, y, r.width, s, fg(c));
        }
    };
    match &app.job {
        Some(j) => {
            line(ui, y, &super::app::sentence(j.kind.name()), t.bright);
            let s = (app.now - j.started) / 1000;
            if r.width > 30 {
                ui.right(
                    r.right(),
                    y,
                    match j.kind.home() {
                        Some(t) if t == app.tab => format!("{} · esc stops it", span(s)),
                        Some(t) => format!("{} · {} and esc stops it", span(s), super::app::tab_key(t)),
                        None => span(s),
                    },
                    fg(t.dim),
                );
            }
            for l in wrap(j.kind.aim(), r.width).into_iter().take(2) {
                y += 1;
                line(ui, y, &l, t.soft);
            }
            y += 1;
            let part = ui.glide(app.part);
            if y < r.bottom() {
                ui.progress(r.x, y, r.width.saturating_sub(6), part, t.accent);
                ui.right(r.right(), y, format!("{:.0}%", (part * 100.0).min(100.0)), bold(t.bright));
            }
            y += 1;
            line(ui, y, &super::app::sentence(&j.stage), t.text);
            y += 1;
            let mut more = vec![];
            if j.steps > 0 {
                more.push(format!("{} of {}", j.done.len(), count(j.steps as u64, "step")));
            }
            if j.bytes.2 > 0 {
                more.push(format!("{} of {}", size(j.bytes.0 + j.bytes.1), size(j.bytes.2)));
            }
            line(ui, y, &more.join(" · "), t.dim);
        }
        None => {
            line(ui, y, "Nothing is running", t.bright);
            line(ui, y + 1, &app.summary(), t.soft);
            y += 2;
        }
    }
    y += 1;
    for (name, s, c) in beside(ui) {
        y += 1;
        if y < r.bottom() {
            ui.text(r.x, y, name, fg(t.dim));
            ui.text_in(r.x + 9, y, r.width.saturating_sub(9), &s, fg(c));
        }
    }
}

/// The latest activity, newest first.
pub fn log(ui: &mut Ui, r: Rect, head: bool) {
    let (app, t) = (ui.app, ui.t());
    let mut y = r.y;
    if head {
        ui.text(r.x, y, "BEFORE", bold(t.dim));
        y += 1;
    }
    if app.activity.is_empty() {
        ui.text_in(r.x, y, r.width, "Nothing yet", fg(t.dim));
    }
    for (i, (at, s)) in app.activity.iter().rev().take(r.bottom().saturating_sub(y) as usize).enumerate() {
        let y = y + i as u16;
        let x = ui.text(r.x, y, app.time(*at), fg(t.faint)) + 1;
        ui.text_in(x, y, r.right().saturating_sub(x), s, fg(if i == 0 { t.text } else { t.soft }));
    }
}
