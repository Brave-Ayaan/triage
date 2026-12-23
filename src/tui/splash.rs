//! The start screen: logo, tagline, and a boot log that finishes in under a second.

use super::fx;
use super::pixel::{self, Mood};
use super::ui::{Ui, bold, fg};
use ratatui::layout::Rect;

/// Then the app opens by itself.
pub const LENGTH: u64 = 1400;
const LOGO: &str = "TRIAGE";

pub fn draw(ui: &mut Ui, area: Rect, age: u64) {
    let t = ui.t();
    let (w, h) = (69, 27.min(area.height));
    let wide = area.width >= 100;
    let x = if wide { area.width / 5 } else { (area.width - w) / 2 };
    let y = (area.height - h) / 2 + if wide { 3 } else { 1 };
    // The logo dithers in, left to right: 4 frames per column.
    let front = (age / fx::TICK) as i32 * 14 - 8;
    for (n, c) in LOGO.chars().enumerate() {
        for (row, bits) in pixel::glyph(c).into_iter().enumerate() {
            for col in (0..3u16).filter(|col| bits >> (2 - col) & 1 == 1) {
                for (dx, dy) in (0..9).map(|i| (i % 3, i / 3)) {
                    let px = n as u16 * 12 + col * 3 + dx;
                    let py = row as u16 * 3 + dy;
                    let on = match front - px as i32 {
                        12.. => true,
                        6.. => (px + py).is_multiple_of(2),
                        0.. => px.is_multiple_of(2) && py.is_multiple_of(2),
                        _ => false,
                    };
                    if on {
                        pixel::dot(ui.buf, x + px, y * 2 + py, t.bright);
                    }
                }
            }
        }
    }
    let line = (age.saturating_sub(250) / fx::TICK * 12).min(w as u64) as u16;
    for i in 0..line {
        pixel::dot(ui.buf, x + i, y * 2 + 19, t.pink);
    }
    ui.medi(x + w + 7, y - 1, Mood::Idle, &[]);
    let row = y + 11;
    let tag: String = "the honest pc doctor".chars().take(fx::typed(age.saturating_sub(200))).collect();
    ui.text(x, row, tag, bold(t.soft));
    ui.right(x + w, row, concat!("v", env!("CARGO_PKG_VERSION")), fg(t.faint));
    let checks = crate::core::model::checks().len();
    let rules = crate::cleaner::rules().len();
    let log = [
        (350, "reading hardware".to_string()),
        (550, format!("loading {checks} checks · {rules} cleaner rules")),
        (750, "warming up the sampler".to_string()),
    ];
    for (i, (at, s)) in log.iter().enumerate().filter(|(_, l)| age >= l.0) {
        let y = row + 2 + i as u16;
        let done = age >= at + 200;
        ui.text(x, y, if done { "[ok]" } else { "[..]" }, fg(if done { t.green } else { t.amber }));
        let shown: String = s.chars().take(fx::typed((age - at) * 2)).collect();
        let end = ui.text(x + 5, y, shown, fg(t.soft));
        if !done {
            ui.text(end, y, "█", fg(t.amber));
        }
    }
    ui.text(x, row + 7, "press any key to skip", fg(t.faint));
    ui.wake(ui.app.now + fx::TICK / 2);
}
