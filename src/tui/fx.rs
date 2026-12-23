//! Stepped, dithered effects. Each one is a function of time, so it can be drawn at any moment
//! and tested frame by frame.

use super::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

/// One animation step, about 12 per second.
pub const TICK: u64 = 83;
/// Report-card tiles start this far apart.
pub const RIPPLE: u64 = 80;
pub const REVEAL: u64 = 4 * TICK;
/// Opening a window: two dim steps, then the wipe.
pub const DIM: u64 = 60;
pub const OPEN: u64 = DIM + 100;

/// Fills a panel in along a diagonal: ░ ▒ ▓ and then the real content. `age` is the time since
/// it started, or `None` before that. True when it is finished.
pub fn reveal(buf: &mut Buffer, t: &Theme, r: Rect, age: Option<u64>) -> bool {
    const BAND: i32 = 2;
    let r = r.intersection(buf.area);
    let frame = age.map_or(0, |a| (a / TICK + 1).min(4)) as i32;
    if frame == 4 {
        return true;
    }
    let length = r.width as i32 + 2 * r.height as i32;
    let front = frame * (length + 3 * BAND) / 4;
    for (y, row) in r.rows().enumerate() {
        for x in 0..r.width {
            let at = x as i32 + 2 * y as i32;
            let shade = match (front - at).div_euclid(BAND) {
                3.. => continue,
                2 => "▓",
                1 => "▒",
                0 => "░",
                _ => " ",
            };
            let c = &mut buf[(r.x + x, row.y)];
            c.set_symbol(shade).set_fg(t.border).set_bg(t.bg);
            c.modifier = Modifier::empty();
        }
    }
    false
}

/// Takes the colour out of everything behind a window.
pub fn dim(buf: &mut Buffer, t: &Theme, r: Rect, full: bool) {
    for p in r.intersection(buf.area).positions() {
        let c = &mut buf[p];
        if !full {
            if ![t.surface, t.border].contains(&c.fg) {
                c.fg = t.faint;
            }
            if c.bg != t.bg {
                c.bg = t.panel;
            }
            continue;
        }
        if c.symbol() == " " && (p.x + p.y) % 2 == 0 {
            c.set_symbol("░");
            c.fg = t.strip;
        } else {
            c.fg = t.border;
        }
        c.bg = t.bg;
        c.modifier = Modifier::empty();
    }
}

/// A value that ticks to a new reading in three visible steps.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stepped {
    from: f32,
    to: f32,
    at: u64,
}

impl Stepped {
    pub fn set(&mut self, v: f32, now: u64) {
        if v != self.to {
            *self = Stepped { from: self.get(now).0, to: v, at: now };
        }
    }
    /// The value to show, and when it next changes.
    pub fn get(&self, now: u64) -> (f32, Option<u64>) {
        let step = (now.saturating_sub(self.at)) / TICK;
        if step >= 2 || self.at == 0 {
            return (self.to, None);
        }
        let part = (step + 1) as f32 / 3.0;
        (self.from + (self.to - self.from) * part, Some(self.at + (step + 1) * TICK))
    }
}

/// How many characters are typed after some time, at about 60 per second in 83 ms steps.
pub fn typed(age: u64) -> usize {
    ((age / TICK + 1) * 5) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_take_three_steps() {
        let mut v = Stepped::default();
        v.set(30.0, 100);
        assert_eq!(v.get(100), (10.0, Some(183)));
        assert_eq!(v.get(190), (20.0, Some(266)));
        assert_eq!(v.get(266), (30.0, None));
    }

    #[test]
    fn reveal_ends_with_the_real_content() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 20, 5);
        let hidden = |age| {
            let mut b = Buffer::empty(area);
            b.content.iter_mut().for_each(|c| {
                c.set_symbol("x");
            });
            reveal(&mut b, &t, area, age);
            b.content.iter().filter(|c| c.symbol() != "x").count()
        };
        assert_eq!(hidden(None), 100);
        let v: Vec<_> = [0, 83, 166, 249].map(|a| hidden(Some(a))).into();
        assert!(v.windows(2).all(|w| w[0] > w[1]), "{v:?}");
        assert_eq!(v[3], 0);
    }

    #[test]
    fn dimming_keeps_the_text() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 4, 1);
        let mut b = Buffer::with_lines(["ab  "]);
        dim(&mut b, &t, area, true);
        assert_eq!(b.content.iter().map(|c| c.symbol()).collect::<String>(), "ab░ ");
        assert_eq!(b[(0, 0)].fg, t.border);
    }
}
