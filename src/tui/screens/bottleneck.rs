//! The bottleneck finder: the verdict over time as a stepped line, and the numbers behind it.

use super::{rows, split};
use crate::core::bottleneck::{Moment, Session, Verdict};
use crate::tui::app::JobKind;
use crate::tui::theme::Theme;
use crate::tui::ui::{Ui, bold, fg, wrap};
use ratatui::layout::Rect;
use ratatui::style::Color;

fn ink(t: &Theme, v: Verdict) -> Color {
    match v {
        Verdict::Gpu | Verdict::Cap => t.green,
        Verdict::Heat | Verdict::Vram | Verdict::Chip => t.pink,
        Verdict::Power => t.amber,
        Verdict::Cpu => t.blue,
        Verdict::Idle | Verdict::Mixed => t.soft,
    }
}

fn clock(n: usize) -> String {
    format!("{}:{:02}", n / 60, n % 60)
}

pub fn draw(ui: &mut Ui, r: Rect, s: &Session) {
    let (top, rest) = rows(r, 6, 0);
    // Two graphs below the lanes when there is room.
    let graphs = rest.height >= 24;
    let (mid, low) = rows(rest, lanes(s).len() as u16 + if graphs { 9 } else { 3 }, 0);
    answer(ui, top, s);
    timeline(ui, mid, s, graphs);
    let (a, b) = split(low, low.width * 58 / 100);
    evidence(ui, a, s);
    helps(ui, b, s);
}

fn answer(ui: &mut Ui, r: Rect, s: &Session) {
    let (app, t) = (ui.app, ui.t());
    let running = app.job.as_ref().filter(|j| j.kind == JobKind::Bottleneck);
    let info = format!("{} / {}", clock(s.moments.len()), clock(s.seconds));
    let inner = ui.panel(r, "WHAT LIMITS THE SPEED?", &info);
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    let (v, share) = s.answer();
    let mut y = inner.y;
    if running.is_some() {
        ui.comet(r, t.amber);
        ui.spinner(x, y);
        let text = match v {
            Verdict::Idle => "Switch to your game or program now. Triage goes on measuring behind it.".to_string(),
            v => format!("So far: {} ({:.0}% of the time)", v.title().to_lowercase(), share * 100.0),
        };
        ui.text_in(x + 3, y, w.saturating_sub(3), &text, bold(t.bright));
        let part = ui.glide(app.part);
        ui.progress(x, y + 1, w, part, t.amber);
        ui.text_in(x, y + 2, w, "Read-only, changes nothing. A verdict needs at least 5 seconds of work.", fg(t.soft));
        return;
    }
    let who = s.app().map_or(String::new(), |a| format!(" · {a}"));
    let end = if v == Verdict::Idle { String::new() } else { format!(" · {:.0}% of the time{who}", share * 100.0) };
    let at = ui.text_in(x, y, w, v.title(), bold(ink(t, v)));
    ui.text_in(at, y, (x + w).saturating_sub(at), &end, fg(t.soft));
    y += 1 + (inner.height > 4) as u16;
    for l in wrap(v.means(), w).iter().take(inner.bottom().saturating_sub(y) as usize) {
        ui.text(x, y, l, fg(t.text));
        y += 1;
    }
}

/// The other chip only gets a lane when it matters: most PCs have one.
fn lanes(s: &Session) -> Vec<Verdict> {
    let used = |v| s.moments.iter().any(|m| m.verdict == v);
    Verdict::LANES.into_iter().filter(|v| *v != Verdict::Chip || used(*v)).collect()
}

fn timeline(ui: &mut Ui, r: Rect, s: &Session, graphs: bool) {
    let t = ui.t();
    let inner = ui.panel(r, "SECOND BY SECOND", "one step a second");
    let x = inner.x + 12;
    let w = inner.width.saturating_sub(13);
    let total = s.seconds.max(s.moments.len()).max(1);
    let col = |at: usize| (at * w as usize / total) as u16;
    let lanes = lanes(s);
    for (k, v) in lanes.iter().copied().enumerate() {
        let y = inner.y + k as u16;
        let used = s.moments.iter().any(|m| m.verdict == v);
        ui.text(inner.x + 1, y, v.word(), if used { bold(ink(t, v)) } else { fg(t.dim) });
        for c in 0..w {
            ui.text(x + c, y, "·", fg(t.faint));
        }
        for (i, _) in s.moments.iter().enumerate().filter(|(_, m)| m.verdict == v) {
            for c in col(i)..col(i + 1).max(col(i) + 1).min(w) {
                ui.text(x + c, y, "█", fg(ink(t, v)));
            }
        }
    }
    let mut y = inner.y + lanes.len() as u16;
    if graphs {
        let filled = col(s.moments.len());
        type Get = fn(&Moment) -> f32;
        let get: [(&str, Get); 2] = [("card", |m| m.card), ("thread", |m| m.core.0)];
        for (name, get) in get {
            let v: Vec<f32> = (0..filled).filter_map(|c| s.moments.get(c as usize * total / w.max(1) as usize)).map(get).collect();
            ui.text(inner.x + 1, y + 1, name, bold(t.soft));
            ui.text(inner.x + 1, y + 2, format!("{:.0}%", s.moments.last().map_or(0.0, get)), fg(t.text));
            ui.graph(Rect::new(x, y + 1, w, 2), &v, w - v.len() as u16, &|_| t.soft);
            y += 3;
        }
    }
    ui.text(x, y, "0:00", fg(t.dim));
    ui.right(x + w, y, clock(total), fg(t.dim));
}

fn evidence(ui: &mut Ui, r: Rect, s: &Session) {
    let t = ui.t();
    let inner = ui.panel(r, "EVIDENCE", "seconds with work only");
    // The panel above names the program already.
    let list: Vec<_> = s.evidence().into_iter().skip(1).collect();
    if list.is_empty() {
        return ui.center(inner, inner.y + inner.height / 2, "nothing was drawing yet", fg(t.dim));
    }
    for (i, (k, v)) in list.iter().take(inner.height as usize).enumerate() {
        let y = inner.y + i as u16;
        ui.text_in(inner.x + 1, y, 17, k, fg(t.dim));
        ui.text_in(inner.x + 19, y, inner.width.saturating_sub(20), v, fg(t.text));
    }
}

fn helps(ui: &mut Ui, r: Rect, s: &Session) {
    let t = ui.t();
    let inner = ui.panel(r, "WHAT USUALLY HELPS", "");
    let (v, _) = s.answer();
    let bottom = inner.bottom();
    let mut y = inner.y;
    let note = "Nobody can say how many frames it brings.";
    let tips = if s.finished && v != Verdict::Idle { v.helps() } else { &[] };
    if tips.is_empty() {
        ui.text_in(inner.x + 1, y, inner.width - 2, "Tips follow with the verdict.", fg(t.dim));
        return;
    }
    for tip in tips {
        for (i, l) in wrap(tip, inner.width.saturating_sub(4)).iter().enumerate() {
            if y >= bottom {
                return;
            }
            if i == 0 {
                ui.text(inner.x + 1, y, "■", fg(t.accent));
            }
            ui.text(inner.x + 3, y, l, fg(t.text));
            y += 1;
        }
    }
    for l in wrap(note, inner.width.saturating_sub(2)) {
        if y + 1 < bottom {
            ui.text(inner.x + 1, y + 1, l, fg(t.dim));
            y += 1;
        }
    }
}
