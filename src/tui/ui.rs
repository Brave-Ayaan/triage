//! Shared drawing helpers: panels, key caps, meters, graphs, and the areas the mouse can hit.

use super::app::App;
use super::fx::{self, Smooth};
use super::keys::Action;
use super::pixel;
use super::theme::Theme;
use crate::core::model::Severity;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

/// What a click or hover on an area means.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    /// The message line and the panel under it.
    Strip,
    Tab(usize),
    Do(Action),
    /// A row of the current screen's list.
    Row(usize),
    /// A part of the PC on X-RAY.
    Part(usize),
    /// A row in the open window.
    Item(usize),
    Enter,
    /// The button of a question that needs its own key.
    Yes,
    Esc,
    Space,
    /// The second choice in a question.
    Other,
}

pub struct Ui<'a> {
    pub app: &'a App,
    pub buf: &'a mut Buffer,
    pub hits: Vec<(Rect, Hit)>,
    /// When something on screen will next look different.
    pub wake: Option<u64>,
}

pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}
pub fn bold(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}
pub fn width(s: &str) -> u16 {
    Span::raw(s).width() as u16
}

/// Fits a series into a width, each column with the highest value of its share.
pub fn squeeze(v: &[f32], w: u16) -> Vec<f32> {
    let w = w as usize;
    if v.len() <= w || w == 0 {
        return v.to_vec();
    }
    (0..w).map(|c| v[c * v.len() / w..(c + 1) * v.len() / w].iter().copied().fold(0.0, f32::max)).collect()
}

/// Shortens a text to fit, ending in "…".
pub fn cut(s: &str, max: u16) -> String {
    if width(s) <= max {
        return s.into();
    }
    let mut out = String::new();
    let mut words = 0;
    for c in s.chars() {
        if c == ' ' {
            words = out.len();
        }
        if width(&out) + width(c.encode_utf8(&mut [0; 4])) + 1 > max {
            break;
        }
        out.push(c);
    }
    // Between words, unless a long word would leave half of the room empty.
    if width(&out[..words]) * 2 >= max {
        out.truncate(words);
    }
    if max > 0 {
        out = out.trim_end_matches([' ', '·', ',', ':']).to_string() + "…";
    }
    out
}

/// Breaks a text into lines at spaces.
pub fn wrap(s: &str, max: u16) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in s.split_whitespace() {
        let line = out.last_mut().expect("never empty");
        if line.is_empty() {
            *line = cut(word, max);
        } else if width(line) + 1 + width(word) <= max {
            line.push(' ');
            line.push_str(word);
        } else {
            out.push(cut(word, max));
        }
    }
    out
}

pub fn inner(r: Rect) -> Rect {
    Rect { x: r.x + 1, y: r.y + 1, width: r.width.saturating_sub(2), height: r.height.saturating_sub(2) }
}

/// The part of a list to show so that `sel` is visible.
pub fn window(len: usize, sel: usize, height: usize) -> usize {
    if len <= height { 0 } else { sel.saturating_sub(height / 2).min(len - height) }
}

/// Blocks that fill a cell from the left, and from below, in eighths.
const ACROSS: [&str; 9] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];
pub const UP: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

impl<'a> Ui<'a> {
    pub fn t(&self) -> &'a Theme {
        &self.app.theme
    }

    pub fn wake(&mut self, at: u64) {
        self.wake = Some(self.wake.map_or(at, |w| w.min(at)));
    }

    /// Something moves: draw again as soon as the frame rate allows.
    pub fn animate(&mut self) {
        self.wake(self.app.now + 1);
    }

    /// The value of a gliding number now.
    pub fn glide(&mut self, v: Smooth) -> f32 {
        if self.app.still() {
            return v.get(u64::MAX).0;
        }
        let (v, moving) = v.get(self.app.now);
        if moving {
            self.animate();
        }
        v
    }

    pub fn hit(&mut self, r: Rect, h: Hit) {
        self.hits.push((r, h));
    }

    /// Writes text and returns the column after it.
    pub fn text(&mut self, x: u16, y: u16, s: impl AsRef<str>, st: impl Into<Style>) -> u16 {
        if y >= self.buf.area.bottom() || x >= self.buf.area.right() {
            return x;
        }
        self.buf.set_string(x, y, s.as_ref(), st);
        x + width(s.as_ref())
    }
    /// Text that must not pass `max` columns.
    pub fn text_in(&mut self, x: u16, y: u16, max: u16, s: &str, st: impl Into<Style>) -> u16 {
        self.text(x, y, cut(s, max), st)
    }
    /// Text that ends before column `x`.
    pub fn right(&mut self, x: u16, y: u16, s: impl AsRef<str>, st: impl Into<Style>) {
        let w = width(s.as_ref());
        self.text(x.saturating_sub(w), y, s, st);
    }
    pub fn center(&mut self, r: Rect, y: u16, s: &str, st: impl Into<Style>) {
        let s = cut(s, r.width);
        self.text(r.x + (r.width - width(&s)) / 2, y, s, st);
    }

    pub fn fill(&mut self, r: Rect, c: Color) {
        for p in r.intersection(self.buf.area).positions() {
            self.buf[p].reset();
            self.buf[p].set_bg(c);
        }
    }
    /// Colours a row's background without touching its text.
    pub fn tint(&mut self, r: Rect, c: Color) {
        for p in r.intersection(self.buf.area).positions() {
            self.buf[p].set_bg(c);
        }
    }

    pub fn panel(&mut self, r: Rect, title: &str, info: &str) -> Rect {
        let t = self.t();
        self.panel_in(r, title, info, t.border, bold(t.bright), t.panel)
    }

    pub fn panel_in(&mut self, r: Rect, title: &str, info: &str, border: Color, title_st: Style, fill: Color) -> Rect {
        let r = r.intersection(self.buf.area);
        if r.width < 4 || r.height < 2 {
            return Rect::ZERO;
        }
        self.fill(r, fill);
        let [a, b, c, d, across, down] = match self.app.cfg.look.borders.as_str() {
            "rounded" => ["╭", "╮", "╰", "╯", "─", "│"],
            "double" => ["╔", "╗", "╚", "╝", "═", "║"],
            "thick" => ["┏", "┓", "┗", "┛", "━", "┃"],
            _ => ["┌", "┐", "└", "┘", "─", "│"],
        };
        let line = across.repeat(r.width as usize - 2);
        let (last_x, last_y) = (r.right() - 1, r.bottom() - 1);
        self.text(r.x, r.y, format!("{a}{line}{b}"), fg(border));
        self.text(r.x, last_y, format!("{c}{line}{d}"), fg(border));
        for y in r.y + 1..last_y {
            self.text(r.x, y, down, fg(border));
            self.text(last_x, y, down, fg(border));
        }
        let mut end = r.x + 1;
        if !title.is_empty() {
            let s = format!(" {} ", cut(title, r.width.saturating_sub(6)));
            end = self.text(r.x + 2, r.y, s, title_st);
        }
        let s = format!(" {info} ");
        // Info that does not fit next to the title is left out, never cut.
        if !info.is_empty() && end + width(&s) + 2 < last_x {
            self.right(last_x, r.y, s, fg(self.t().dim));
        }
        inner(r)
    }

    pub fn icon(&self, s: Severity) -> (&'static str, Color) {
        let t = self.t();
        match s {
            Severity::Skipped => ("·", t.faint),
            Severity::Fine => ("✓", t.green),
            Severity::Info => ("i", t.soft),
            Severity::Warn => ("!", t.amber),
            Severity::Problem => ("✗", t.pink),
        }
    }
    pub fn color(&self, s: Severity) -> Color {
        let t = self.t();
        match s {
            Severity::Warn => t.amber,
            Severity::Problem => t.pink,
            Severity::Fine => t.green,
            _ => t.dim,
        }
    }

    /// A small solid key label. Returns the column after it.
    pub fn key(&mut self, x: u16, y: u16, key: &str, bg: Color) -> u16 {
        let st = bold(self.t().ink).bg(bg);
        self.text(x, y, format!(" {key} "), st)
    }

    /// A button: wide key label with a caption.
    pub fn button(&mut self, x: u16, y: u16, label: &str, main: bool, hit: Hit) -> u16 {
        let t = self.t();
        let st = if main { bold(t.ink).bg(t.accent) } else { fg(t.text).bg(t.surface) };
        let end = self.text(x, y, format!("   {label}   "), st);
        self.hit(Rect::new(x, y, end - x, 1), hit);
        end + 3
    }

    /// A bar that ends at an eighth of a cell, in the style the user chose.
    pub fn bar(&mut self, x: u16, y: u16, w: u16, part: f32, c: Color) {
        let t = self.t();
        let part = part.clamp(0.0, 1.0);
        let style = self.app.cfg.look.bars.as_str();
        if style != "solid" {
            let n = (part * w as f32).round() as u16;
            let (on, off) = if style == "line" { ("━", "─") } else { ("●", "·") };
            for i in 0..w {
                let (s, col) = if i < n { (on, c) } else { (off, t.border) };
                self.text(x + i, y, s, fg(col));
            }
            return;
        }
        let eighths = (part * w as f32 * 8.0).round() as u16;
        for i in 0..w {
            let n = eighths.saturating_sub(i * 8).min(8);
            self.text(x + i, y, ACROSS[n as usize], fg(c).bg(t.surface));
        }
    }

    pub fn progress(&mut self, x: u16, y: u16, w: u16, part: f32, c: Color) {
        self.bar(x, y, w, part, c);
    }

    /// Six little squares that fill as a value rises.
    pub fn mini(&mut self, x: u16, y: u16, part: f32) {
        let t = self.t();
        let n = if part <= 0.02 { 0 } else { (part * 6.0).ceil().clamp(1.0, 6.0) as usize };
        let c = match n {
            0..=1 => t.soft,
            2..=3 => t.amber,
            _ => t.pink,
        };
        let x = self.text(x, y, "▪".repeat(n), fg(c));
        self.text(x, y, "·".repeat(6 - n), fg(t.border));
    }

    /// A graph of percentages, newest value at the right. `color` picks each column's ink.
    /// `future` columns at the right stay empty.
    pub fn graph(&mut self, r: Rect, values: &[f32], future: u16, color: &dyn Fn(f32) -> Color) {
        let t = self.t();
        let now = r.width.saturating_sub(future);
        if r.height == 0 || r.width == 0 {
            return;
        }
        // The small console fonts have no dots of this kind.
        let style = if self.app.basic { "pixels" } else { self.app.cfg.look.graph.as_str() };
        for x in 0..r.width {
            self.text(r.x + x, r.bottom() - 1, if x < now { "▁" } else { "·" }, fg(t.surface));
        }
        let each = if style == "dots" { 2 } else { 1 };
        let skip = values.len().saturating_sub((now * each) as usize);
        let shown = &values[skip..];
        let share = |v: f32| (v / 100.0).clamp(0.0, 1.0);
        match style {
            "dots" => {
                let h = r.height * 4;
                let from = now * 2 - shown.len() as u16;
                let level = |v: f32| h - 1 - (share(v) * (h - 1) as f32).round() as u16;
                let mut cells = vec![(0u8, 0.0f32); (r.width * r.height) as usize];
                for (i, v) in shown.iter().enumerate() {
                    // A line: each column reaches from the last value to this one.
                    let (a, b) = (level(shown[i.saturating_sub(1)]), level(*v));
                    let x = from + i as u16;
                    for py in a.min(b)..=a.max(b) {
                        let bit = [[0, 3], [1, 4], [2, 5], [6, 7]][(py % 4) as usize][(x % 2) as usize];
                        let c = &mut cells[(py / 4 * r.width + x / 2) as usize];
                        *c = (c.0 | 1 << bit, c.1.max(*v));
                    }
                }
                for (i, (bits, v)) in cells.into_iter().enumerate().filter(|c| c.1.0 > 0) {
                    let ch = char::from_u32(0x2800 + bits as u32).unwrap_or(' ');
                    self.text(r.x + i as u16 % r.width, r.y + i as u16 / r.width, ch.to_string(), fg(color(v)));
                }
            }
            "pixels" => {
                let h = r.height * 2;
                for (i, v) in shown.iter().enumerate() {
                    let x = r.x + now - shown.len() as u16 + i as u16;
                    for k in 0..((share(*v) * h as f32).round() as u16).max(1) {
                        pixel::dot(self.buf, x, r.y * 2 + h - 1 - k, color(*v));
                    }
                }
            }
            _ => {
                for (i, v) in shown.iter().enumerate() {
                    let x = r.x + now - shown.len() as u16 + i as u16;
                    self.column(x, r.bottom() - 1, r.height, share(*v), color(*v));
                }
            }
        }
    }

    /// A column that grows up from row `y`, in eighths of a cell, brighter towards its top.
    pub fn column(&mut self, x: u16, y: u16, h: u16, part: f32, c: Color) {
        let t = self.t();
        let eighths = ((part.clamp(0.0, 1.0) * h as f32 * 8.0).round() as u16).max(1);
        for k in 0..eighths.div_ceil(8) {
            let n = (eighths - k * 8).min(8);
            let light = 0.45 + 0.55 * (k + 1) as f32 / h as f32;
            self.text(x, y - k, UP[n as usize], fg(fx::mix(t.surface, c, light)));
        }
    }

    pub fn big(&mut self, x: u16, y: u16, s: &str, c: Color) -> u16 {
        pixel::big(self.buf, x, y, s, c);
        x + pixel::big_width(s)
    }
    pub fn sprite(&mut self, x: u16, y: u16, rows: &[&str]) {
        pixel::sprite(self.buf, self.app_theme(), x, y * 2, rows);
    }
    fn app_theme(&self) -> &'a Theme {
        &self.app.theme
    }

    /// Medi with an optional speech bubble to the left. `x`, `y` is the sprite's top left.
    pub fn medi(&mut self, x: u16, y: u16, mood: pixel::Mood, say: &[&str]) {
        if !self.app.show_mascot(self.buf.area) {
            return;
        }
        let (mood, ms, next) = self.app.robot(mood);
        next.into_iter().for_each(|n| self.wake(n));
        pixel::medi(self.buf, self.app_theme(), x, y * 2, mood, ms);
        let say = if mood == pixel::Mood::Asleep { &["z z z"][..] } else { say };
        let Some(w) = say.iter().map(|s| width(s)).max() else { return };
        let t = self.t();
        let (bx, by) = (x.saturating_sub(w + 6), y + 5u16.saturating_sub(say.len() as u16 + 2).min(2));
        let line = "─".repeat(w as usize + 2);
        self.text(bx, by, format!("╭{line}╮"), fg(t.faint));
        for (i, s) in say.iter().enumerate() {
            self.text(bx, by + 1 + i as u16, format!("│ {} │", " ".repeat(w as usize)), fg(t.faint));
            self.text(bx + 2, by + 1 + i as u16, s, fg(t.soft));
        }
        let end = by + 1 + say.len() as u16;
        self.text(bx, end, format!("╰{line}╯"), fg(t.faint));
        self.text(bx + w + 1, end, "┬", fg(t.faint));
        self.text(bx + w + 1, end + 1, "╰─", fg(t.faint));
    }

    /// A light that runs around a 2x2-pixel square.
    pub fn spinner(&mut self, x: u16, y: u16) {
        let t = self.t();
        let at = if self.app.still() { 0.0 } else { (self.app.now % 800) as f32 / 800.0 };
        if !self.app.still() {
            self.wake(self.app.now + 33);
        }
        for (i, (dx, dy)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
            // How long ago the light passed this corner, from 0 to 1.
            let ago = (at - i as f32 / 4.0).rem_euclid(1.0);
            pixel::dot(self.buf, x + dx, y * 2 + dy, fx::mix(t.amber, t.surface, ago));
        }
    }

    /// Centred text for an empty or loading list.
    pub fn empty(&mut self, r: Rect, art: &[&str], lines: &[&str]) {
        let t = self.t();
        let h = art.len() as u16 / 2 + 1 + lines.len() as u16;
        let mut y = r.y + r.height.saturating_sub(h) / 2;
        if r.height > h {
            let w = art.first().map_or(0, |a| a.len() as u16);
            self.sprite(r.x + r.width.saturating_sub(w) / 2, y, art);
            y += art.len() as u16 / 2 + 1;
        }
        for (i, l) in lines.iter().enumerate().take(r.height as usize) {
            self.center(r, y + i as u16, &self.app.keys.own(l), fg(if i == 0 { t.soft } else { t.dim }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_and_wraps() {
        assert_eq!(cut("Desktop Window Manager", 10), "Desktop…");
        assert_eq!(cut("Desktop Window Manager", 15), "Desktop Window…");
        assert_eq!(cut("a verylongword", 10), "a verylon…");
        assert_eq!(squeeze(&[1.0, 9.0, 2.0, 3.0, 4.0], 2), [9.0, 4.0]);
        assert_eq!(cut("日本語テキスト", 5), "日本…");
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("", 7), [""]);
        assert_eq!((window(5, 4, 10), window(100, 50, 10), window(100, 99, 10)), (0, 45, 90));
    }
}
