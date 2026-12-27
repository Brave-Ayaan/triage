//! Movement. Each effect is a function of time, so it can be drawn at any moment and tested
//! frame by frame.

use super::theme::Theme;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

/// Report-card tiles start this far apart, and each takes this long to appear.
pub const RIPPLE: u64 = 45;
pub const REVEAL: u64 = 380;
/// Opening or closing a window.
pub const OPEN: u64 = 220;
/// A tab's highlight gliding to the next tab.
pub const GLIDE: u64 = 260;
/// The light that uncovers a tab.
pub const SWEEP: u64 = 340;
/// A graph flowing on to its next reading.
pub const FLOW: u64 = 700;
/// The highlight moving to another row.
pub const MOVE: u64 = 150;
/// Little lights over a finished scan.
pub const SPARKLE: u64 = 1700;
/// A new text on the message line.
pub const FADE: u64 = 220;

/// Fast at first, then gentle: 0 to 1.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// How far an effect of a given length is, eased.
pub fn part(age: u64, length: u64) -> f32 {
    ease(age as f32 / length as f32)
}

/// Slow, fast, slow: 0 to 1.
pub fn swing(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How bright the edge of a light is, from 0 at both sides to 1 in its middle.
fn edge(seen: f32) -> f32 {
    1.0 - (2.0 * seen - 1.0).abs()
}

/// A band of light runs over a new screen, and its text appears behind it. The panels are there from
/// the first picture, so nothing flashes. `back` runs from right to left.
pub fn sweep(buf: &mut Buffer, t: &Theme, r: Rect, age: u64, back: bool) {
    const EDGE: f32 = 26.0;
    let r = r.intersection(buf.area);
    let front = part(age, SWEEP) * (r.width as f32 + r.height as f32 + EDGE);
    for p in r.positions() {
        let x = if back { r.right() - 1 - p.x } else { p.x - r.x };
        let seen = (front - x as f32 - (p.y - r.y) as f32) / EDGE;
        if seen >= 1.0 {
            continue;
        }
        let seen = seen.max(0.0);
        let c = &mut buf[p];
        // Never fully hidden: `theme::finish` lights up text that has the colour of its ground.
        c.fg = mix(c.bg, c.fg, seen.max(0.15));
        c.bg = mix(c.bg, t.accent, edge(seen) * 0.16);
    }
}

/// Small lights that come and go in the empty cells of an area.
pub fn sparkle(buf: &mut Buffer, r: Rect, age: u64, ink: Color) {
    const LIFE: u64 = 700;
    let r = r.intersection(buf.area);
    if r.is_empty() {
        return;
    }
    for k in 0..26u64 {
        let seed = (k + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 20;
        let born = seed % (SPARKLE - LIFE);
        let light = age.checked_sub(born).map_or(0.0, |a| edge((a as f32 / LIFE as f32).min(1.0)));
        if light < 0.1 {
            continue;
        }
        let p = (r.x + (seed / 1009 % r.width as u64) as u16, r.y + (seed / 7919 % r.height as u64) as u16);
        // Not between two words.
        let free = |x: u16| buf.cell((x, p.1)).is_none_or(|c| c.symbol() == " ");
        if free(p.0) && free(p.0.saturating_sub(1)) && free(p.0 + 1) {
            let c = &mut buf[p];
            c.fg = mix(c.bg, ink, light);
            c.set_symbol("▪");
        }
    }
}

/// A colour between two others. Colours of the terminal's own palette cannot be mixed, so those
/// change halfway.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    match (a, b) {
        (Color::Rgb(r, g, b), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
            Color::Rgb(m(r, r2), m(g, g2), m(b, b2))
        }
        _ if t < 0.5 => a,
        _ => b,
    }
}

/// Uncovers a panel along a soft diagonal edge. `age` is the time since it started, or `None`
/// before that. True when it is finished.
pub fn reveal(buf: &mut Buffer, t: &Theme, r: Rect, age: Option<u64>) -> bool {
    const EDGE: f32 = 10.0;
    let r = r.intersection(buf.area);
    let done = age.map_or(0.0, |a| part(a, REVEAL));
    if done >= 1.0 {
        return true;
    }
    let front = done * (r.width as f32 + 2.0 * r.height as f32 + EDGE);
    for p in r.positions() {
        let at = (p.x - r.x) as f32 + 2.0 * (p.y - r.y) as f32;
        let seen = (front - at) / EDGE;
        if seen >= 1.0 {
            continue;
        }
        let c = &mut buf[p];
        if seen <= 0.0 {
            c.reset();
            c.bg = t.bg;
        } else {
            c.fg = mix(t.bg, c.fg, seen);
            c.bg = mix(mix(t.bg, c.bg, seen), t.accent, edge(seen) * 0.3);
        }
    }
    false
}

/// Takes the colour out of everything behind a window, by a share from 0 to 1.
pub fn dim(buf: &mut Buffer, t: &Theme, r: Rect, part: f32) {
    for p in r.intersection(buf.area).positions() {
        dim_cell(&mut buf[p], t, part);
    }
}

pub fn dim_cell(c: &mut Cell, t: &Theme, part: f32) {
    // Half blocks are pictures: both colours are ink there, unless one is the ground.
    let ink = matches!(c.symbol(), "▀" | "▄") && ![t.bg, t.panel, t.surface].contains(&c.bg);
    c.fg = mix(c.fg, t.border, part * DIM);
    c.bg = if ink { mix(c.bg, t.border, part * DIM) } else { mix(c.bg, t.bg, part) };
    if part > 0.5 {
        c.modifier = Modifier::empty();
    }
}

/// How much of its colour the ink loses.
pub const DIM: f32 = 0.8;

/// A value that glides to each new reading.
#[derive(Clone, Copy, Debug, Default)]
pub struct Smooth {
    from: f32,
    to: f32,
    at: u64,
}

impl Smooth {
    const LENGTH: u64 = 480;

    pub fn set(&mut self, v: f32, now: u64) {
        if v != self.to {
            *self = Smooth { from: self.get(now).0, to: v, at: now };
        }
    }
    /// The value to show, and whether it still moves.
    pub fn get(&self, now: u64) -> (f32, bool) {
        self.get_in(now, Self::LENGTH)
    }
    /// The same with another length.
    pub fn get_in(&self, now: u64, length: u64) -> (f32, bool) {
        let age = now.saturating_sub(self.at);
        if age >= length || self.at == 0 {
            return (self.to, false);
        }
        (self.from + (self.to - self.from) * part(age, length), true)
    }
    /// A value without the way there.
    pub fn jump(&mut self, v: f32) {
        *self = Smooth { from: v, to: v, at: 0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_glide_and_then_rest() {
        let mut v = Smooth::default();
        v.set(30.0, 100);
        let seen: Vec<f32> = (0..=48).map(|i| v.get(100 + i * 10).0).collect();
        assert!(seen.windows(2).all(|w| w[0] <= w[1] && w[1] - w[0] < 2.5), "{seen:?}");
        assert_eq!((v.get(100), v.get(580)), ((0.0, true), (30.0, false)));
        // A new value in the middle starts from what is on the screen.
        let before = v.get(200).0;
        v.set(0.0, 200);
        assert_eq!(v.get(200).0, before);
    }

    #[test]
    fn reveal_ends_with_the_real_content() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 20, 5);
        let hidden = |age| {
            let mut b = Buffer::empty(area);
            b.content.iter_mut().for_each(|c| {
                c.set_symbol("x").set_fg(t.text).set_bg(t.panel);
            });
            reveal(&mut b, &t, area, age);
            b.content.iter().filter(|c| c.fg != t.text).count()
        };
        assert_eq!(hidden(None), 100);
        let v: Vec<_> = [0, 20, 50, 90, REVEAL].map(|a| hidden(Some(a))).into();
        assert!(v.windows(2).all(|w| w[0] >= w[1]) && v[1] > v[3], "{v:?}");
        assert_eq!(v[4], 0);
    }

    /// Both ends of a sweep: faint text on the real panels, then the untouched picture.
    #[test]
    fn a_sweep_never_blanks_the_panels() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 40, 6);
        let mut new = Buffer::empty(area);
        new.content.iter_mut().for_each(|c| {
            c.set_symbol("x").set_fg(t.text).set_bg(t.panel);
        });
        let at = |age, back| {
            let mut b = new.clone();
            sweep(&mut b, &t, area, age, back);
            b
        };
        let faint = mix(t.panel, t.text, 0.15);
        for back in [false, true] {
            assert!(at(0, back).content.iter().all(|c| c.fg == faint && c.bg == t.panel && c.symbol() == "x"));
            assert!(at(SWEEP, back) == new);
        }
        assert_eq!((at(90, false)[(0, 0)].fg, at(90, false)[(39, 5)].fg), (t.text, faint));
        assert_eq!((at(90, true)[(0, 5)].fg, at(90, true)[(39, 0)].fg), (faint, t.text));
    }

    #[test]
    fn sparkles_only_use_empty_cells_and_end() {
        let area = Rect::new(0, 0, 30, 4);
        let mut b = Buffer::filled(area, ratatui::buffer::Cell::new("x"));
        sparkle(&mut b, area, 600, Color::Red);
        assert!(b.content.iter().all(|c| c.symbol() == "x"));
        let lit = |age| {
            let mut b = Buffer::empty(area);
            sparkle(&mut b, area, age, Color::Red);
            b.content.iter().filter(|c| c.symbol() == "▪").count()
        };
        assert!(lit(600) > 3 && lit(SPARKLE) == 0);
    }

    #[test]
    fn dimming_keeps_the_text() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 4, 1);
        let mut b = Buffer::with_lines(["ab  "]);
        b.set_style(area, ratatui::style::Style::new().fg(t.text).bg(t.panel));
        dim(&mut b, &t, area, 1.0);
        assert_eq!(b.content.iter().map(|c| c.symbol()).collect::<String>(), "ab  ");
        assert_eq!(b[(0, 0)].bg, t.bg);
        assert_ne!(b[(0, 0)].fg, t.text);
    }
}
