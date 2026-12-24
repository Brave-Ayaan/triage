//! Movement. Each effect is a function of time, so it can be drawn at any moment and tested
//! frame by frame.

use super::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

/// Report-card tiles start this far apart, and each takes this long to appear.
pub const RIPPLE: u64 = 45;
pub const REVEAL: u64 = 260;
/// Opening or closing a window.
pub const OPEN: u64 = 170;
/// A tab's highlight gliding to the next tab.
pub const GLIDE: u64 = 180;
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
            (c.fg, c.bg) = (mix(t.bg, c.fg, seen), mix(t.bg, c.bg, seen));
        }
    }
    false
}

/// Takes the colour out of everything behind a window, by a share from 0 to 1.
pub fn dim(buf: &mut Buffer, t: &Theme, r: Rect, part: f32) {
    for p in r.intersection(buf.area).positions() {
        let c = &mut buf[p];
        c.fg = mix(c.fg, t.border, part * 0.8);
        c.bg = mix(c.bg, t.bg, part);
        if part > 0.5 {
            c.modifier = Modifier::empty();
        }
    }
}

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
        let age = now.saturating_sub(self.at);
        if age >= Self::LENGTH || self.at == 0 {
            return (self.to, false);
        }
        (self.from + (self.to - self.from) * part(age, Self::LENGTH), true)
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
