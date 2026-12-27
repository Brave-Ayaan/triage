//! Turns a picture made of cells into pixels, for the window. Lines, blocks and dots are drawn here
//! and not by a font, so they meet without gaps at every size.

use super::fx;
use super::pixel::{self, Mood};
use super::theme::Theme;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use std::collections::HashMap;

type Rgb = [u8; 3];

/// Draws one sign in white on black: the sign, bold or not, and for how many cells. One byte for each pixel.
pub type Raster<'a> = &'a mut dyn FnMut(&str, bool, u16) -> Vec<u8>;

/// Medi somewhere on the screen. The cells hold him in a few pixels, the window can show more.
pub struct Robot {
    /// The cell at the top left of `pixel::medi_alone`. It can lie outside.
    pub x: i32,
    pub y: i32,
    pub mood: Mood,
    pub ms: u64,
    /// Cells he is drawn on, the colour behind him, and how the cell looked with him in it.
    pub cells: Vec<(u16, u16, Color, Cell)>,
    /// How far he is dimmed, behind a window.
    pub dim: f32,
}

impl Robot {
    /// Where he can be, for the sprite's top left corner.
    pub fn area(x: u16, y: u16, all: Rect) -> Rect {
        Rect::new(x.saturating_sub(3), y.saturating_sub(2), 22, 9).intersection(all)
    }

    /// The same as `fx::dim` did to the cells.
    pub fn dim(&mut self, t: &Theme, part: f32) {
        self.dim = part;
        for (_, _, back, cell) in &mut self.cells {
            *back = fx::mix(*back, t.bg, part);
            fx::dim_cell(cell, t, part);
        }
    }
}

/// What a cell shows with colours that are only names.
struct Names {
    text: Rgb,
    back: Rgb,
}

impl Names {
    fn rgb(&self, c: Color, back: bool) -> Rgb {
        match c {
            Color::Rgb(r, g, b) => [r, g, b],
            Color::Reset if back => self.back,
            Color::Reset => self.text,
            c => super::theme::plain_rgb(c),
        }
    }
}

pub struct Canvas {
    /// Pixels: blue, green, red, and one that means nothing.
    pub px: Vec<[u8; 4]>,
    pub size: (usize, usize),
    pub cell: (usize, usize),
    shown: Buffer,
    signs: HashMap<(String, bool), Vec<u8>>,
    /// Cells with Medi in them. The buffer does not know what he looks like here.
    robots: Vec<(u16, u16)>,
    crt: bool,
}

/// Left, top, right and bottom in pixels.
pub type Dirty = (usize, usize, usize, usize);

fn mix(a: Rgb, b: Rgb, part: u8) -> Rgb {
    std::array::from_fn(|i| ((a[i] as u32 * (255 - part as u32) + b[i] as u32 * part as u32 + 127) / 255) as u8)
}

fn wide(c: &Cell) -> u16 {
    super::ui::width(c.symbol()).clamp(1, 2)
}

impl Canvas {
    pub fn new(size: (usize, usize), cell: (usize, usize)) -> Self {
        Canvas {
            px: vec![[0; 4]; size.0 * size.1],
            size,
            cell,
            shown: Buffer::default(),
            signs: HashMap::new(),
            robots: vec![],
            crt: false,
        }
    }

    pub fn cells(&self) -> (u16, u16) {
        ((self.size.0 / self.cell.0).max(1) as u16, (self.size.1 / self.cell.1).max(1) as u16)
    }

    #[cfg(test)]
    pub fn robots(&self) -> usize {
        self.robots.len()
    }

    /// Draws what changed. The area that did, or `None`.
    pub fn show(&mut self, next: &Buffer, robots: &[Robot], t: &Theme, crt: bool, raster: Raster) -> Option<Dirty> {
        let names = Names {
            text: Names { text: [230; 3], back: [0; 3] }.rgb(t.text, false),
            back: Names { text: [230; 3], back: [14, 14, 16] }.rgb(t.bg, true),
        };
        let all = self.shown.area != next.area || std::mem::replace(&mut self.crt, crt) != crt;
        if all {
            self.shown = next.clone();
        }
        let mut stale = std::mem::take(&mut self.robots);
        let mut dirty: Option<Dirty> = None;
        let mut touch = |d: Dirty| {
            dirty = Some(dirty.map_or(d, |o| (o.0.min(d.0), o.1.min(d.1), o.2.max(d.2), o.3.max(d.3))));
        };
        // A robot cell that something else was drawn on belongs to that.
        let mut alive = vec![];
        for (i, r) in robots.iter().enumerate() {
            alive.extend(r.cells.iter().filter(|c| next[(c.0, c.1)] == c.3).map(|c| (i, c)));
        }
        self.robots = alive.iter().map(|(_, c)| (c.0, c.1)).collect();
        // They are painted below, on top of whatever is there.
        stale.retain(|s| !self.robots.contains(s));
        let area = next.area;
        for y in 0..area.height {
            let mut x = 0;
            while x < area.width {
                let c = &next[(x, y)];
                let w = wide(c).min(area.width - x);
                let was = |x| &self.shown[(x, y)];
                let changed = all
                    || (0..w).any(|i| was(x + i) != &next[(x + i, y)])
                    || x > 0 && wide(was(x - 1)) == 2
                    || !stale.is_empty() && stale.contains(&(x, y));
                if changed {
                    touch(self.draw(x, y, w, area, c, &names, raster));
                }
                x += w;
            }
        }
        // The sharp ones: a few pixels for each of his, over the colour that was behind him.
        const FINE: usize = 4;
        let pictures: Vec<_> = robots.iter().map(|r| pixel::medi_alone(t, r.mood, r.ms, FINE as u16)).collect();
        for (i, (cx, cy, back, _)) in alive {
            let (r, (w, h, medi)) = (&robots[i], &pictures[i]);
            let (cw, ch) = self.cell;
            let (back, gray) = (names.rgb(*back, true), names.rgb(t.border, false));
            let dim = r.dim * fx::DIM;
            let from = ((*cx as i32 - r.x) as usize * cw, (*cy as i32 - r.y) as usize * ch);
            for py in 0..ch {
                for px in 0..cw {
                    let at = |p: usize, cell: usize, n: usize| (p * FINE / cell).min(n - 1);
                    let (sx, sy) = (at(from.0 + px, cw, *w), at((from.1 + py) * 2, ch, *h));
                    let [r, g, b, a] = medi[sy * w + sx];
                    let a = a as f32 / 255.0;
                    let over =
                        |c: u8, i: usize| (c as f32 * (1.0 - dim) + gray[i] as f32 * a * dim + back[i] as f32 * (1.0 - a)).round() as u8;
                    self.put(*cx as usize * cw + px, *cy as usize * ch + py, [over(r, 0), over(g, 1), over(b, 2)]);
                }
            }
            touch((*cx as usize * cw, *cy as usize * ch, (*cx as usize + 1) * cw, (*cy as usize + 1) * ch));
        }
        self.shown.clone_from(next);
        dirty
    }

    fn put(&mut self, x: usize, y: usize, [r, g, b]: Rgb) {
        if x < self.size.0 && y < self.size.1 {
            // Lines of an old screen: finer than a cell, as they were.
            let lit = |c: u8| if self.crt && y % 3 == 2 { (c as u16 * 7 / 10) as u8 } else { c };
            self.px[y * self.size.0 + x] = [lit(b), lit(g), lit(r), 255];
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, x: u16, y: u16, w: u16, area: Rect, c: &Cell, names: &Names, raster: Raster) -> Dirty {
        let (cw, ch) = self.cell;
        let (mut fg, mut bg) = (names.rgb(c.fg, false), names.rgb(c.bg, true));
        if c.modifier.contains(Modifier::REVERSED) {
            (fg, bg) = (bg, fg);
        }
        let (left, top) = (x as usize * cw, y as usize * ch);
        // What is left over at the edges of the window takes the colour of the last cell.
        let right = if x + w == area.width { self.size.0 } else { left + w as usize * cw };
        let bottom = if y + 1 == area.height { self.size.1 } else { top + ch };
        for py in top..bottom {
            for px in left..right {
                self.put(px, py, bg);
            }
        }
        let s = c.symbol();
        let mut one = s.chars();
        let single = one.next().filter(|_| one.next().is_none());
        if single.is_some_and(|c| c == ' ') || s.is_empty() {
        } else if let Some(shape) = single.and_then(|c| shape(c, cw, ch)) {
            for py in 0..ch {
                for px in 0..cw {
                    let part = shape(px, py);
                    if part > 0 {
                        self.put(left + px, top + py, mix(bg, fg, part));
                    }
                }
            }
        } else {
            let bold = c.modifier.contains(Modifier::BOLD);
            let mask = self.signs.entry((s.to_string(), bold)).or_insert_with(|| raster(s, bold, w)).clone();
            let mw = cw * w as usize;
            for (i, part) in mask.iter().enumerate().filter(|m| *m.1 > 0) {
                self.put(left + i % mw, top + i / mw, mix(bg, fg, *part));
            }
        }
        if c.modifier.contains(Modifier::UNDERLINED) {
            for px in left..left + w as usize * cw {
                self.put(px, top + ch - 2, fg);
            }
        }
        (left, top, right, bottom)
    }
}

/// How much of a pixel of the cell a sign covers, from 0 to 255.
type Shape = Box<dyn Fn(usize, usize) -> u8>;

/// Signs that must reach the edge of their cell. The others come from the font.
fn shape(c: char, cw: usize, ch: usize) -> Option<Shape> {
    let on = |b: bool| if b { 255 } else { 0 };
    let part = move |n: usize, of: usize| (of * n + 4) / 8;
    let n = c as usize;
    Some(match c {
        '▀' => Box::new(move |_, y| on(y < part(4, ch))),
        '\u{2581}'..='\u{2588}' => Box::new(move |_, y| on(y >= part(0x2588 - n, ch).min(ch - 1))),
        '\u{2589}'..='\u{258F}' => Box::new(move |x, _| on(x < part(0x2590 - n, cw).max(1))),
        '▐' => Box::new(move |x, _| on(x >= part(4, cw))),
        '▕' => Box::new(move |x, _| on(x >= cw - part(1, cw).max(1))),
        '░' | '▒' | '▓' => Box::new(move |_, _| [64, 128, 191][n - 0x2591]),
        '\u{2800}'..='\u{28FF}' => {
            // Dots that touch make a smooth line of a graph.
            Box::new(move |x, y| {
                let bit = [[0, 3], [1, 4], [2, 5], [6, 7]][(y * 4 / ch).min(3)][(x * 2 / cw).min(1)];
                on((n - 0x2800) >> bit & 1 == 1)
            })
        }
        '╭' | '╮' | '╯' | '╰' => {
            let (right, down) = (matches!(c, '╭' | '╰'), matches!(c, '╭' | '╮'));
            let t = thin(ch) as f32;
            // The middle of the lines this corner joins.
            let (mx, my) = ((cw - thin(ch)) / 2, (ch - thin(ch)) / 2);
            let (mx, my) = (mx as f32 + t / 2.0, my as f32 + t / 2.0);
            // Half a pixel less than the shortest way out, so that the last pixel is straight.
            let r = mx.min(cw as f32 - mx).min(my).min(ch as f32 - my) - 0.5;
            Box::new(move |x, y| {
                // Turned so that it always goes right and down.
                let dx = (x as f32 + 0.5 - mx) * if right { 1.0 } else { -1.0 };
                let dy = (y as f32 + 0.5 - my) * if down { 1.0 } else { -1.0 };
                let far = match (dx > r, dy > r) {
                    (true, true) => return 0,
                    (true, false) => dy.abs(),
                    (false, true) => dx.abs(),
                    _ => ((dx - r).hypot(dy - r) - r).abs(),
                };
                ((t / 2.0 + 0.5 - far).clamp(0.0, 1.0) * 255.0) as u8
            })
        }
        _ => {
            // Up, right, down, left: 0 nothing, 1 thin, 2 thick, 3 double.
            let arms: [u8; 4] = match c {
                '─' => [0, 1, 0, 1],
                '━' => [0, 2, 0, 2],
                '│' => [1, 0, 1, 0],
                '┃' => [2, 0, 2, 0],
                '┌' => [0, 1, 1, 0],
                '┐' => [0, 0, 1, 1],
                '└' => [1, 1, 0, 0],
                '┘' => [1, 0, 0, 1],
                '┬' => [0, 1, 1, 1],
                '┴' => [1, 1, 0, 1],
                '├' => [1, 1, 1, 0],
                '┤' => [1, 0, 1, 1],
                '┼' => [1, 1, 1, 1],
                '┏' => [0, 2, 2, 0],
                '┓' => [0, 0, 2, 2],
                '┗' => [2, 2, 0, 0],
                '┛' => [2, 0, 0, 2],
                '╿' => [2, 0, 1, 0],
                '═' => [0, 3, 0, 3],
                '║' => [3, 0, 3, 0],
                '╔' => [0, 3, 3, 0],
                '╗' => [0, 0, 3, 3],
                '╚' => [3, 3, 0, 0],
                '╝' => [3, 0, 0, 3],
                _ => return None,
            };
            Box::new(move |x, y| {
                let t = thin(ch);
                let double = arms.contains(&3);
                let gap = if double { t.max(cw / 5) } else { 0 };
                // A line through the middle: how far a pixel is from it, and whether it is on it.
                let in_line = |p: usize, of: usize, kind: u8| {
                    let thick = if kind == 2 { t * 2 + 1 } else { t };
                    let from = (of - thick) / 2;
                    match kind {
                        3 => {
                            (from.saturating_sub(gap)..from.saturating_sub(gap) + t).contains(&p)
                                || (from + gap..from + gap + t).contains(&p)
                        }
                        _ => (from..from + thick).contains(&p),
                    }
                };
                let (mx, my) = ((cw - t) / 2, (ch - t) / 2);
                if double {
                    // The outer line turns outside, the inner one inside.
                    let (h, v) = (arms[1].max(arms[3]) > 0, arms[0].max(arms[2]) > 0);
                    if !(h && v) {
                        return on(if h { in_line(y, ch, 3) } else { in_line(x, cw, 3) });
                    }
                    let dx = (x as i32 - mx as i32) * if arms[1] > 0 { 1 } else { -1 };
                    let dy = (y as i32 - my as i32) * if arms[2] > 0 { 1 } else { -1 };
                    let line = |g: i32| {
                        // Seen from the other side, a line starts at its other edge.
                        let from = |arm: usize| if arms[arm] == 0 { g - t as i32 + 1 } else { g };
                        let (x, y) = (from(1), from(2));
                        (x..x + t as i32).contains(&dx) && dy >= y || (y..y + t as i32).contains(&dy) && dx >= x
                    };
                    return on(line(-(gap as i32)) || line(gap as i32));
                }
                let most = |a: usize, b: usize| arms[a].max(arms[b]);
                let reach = |m: usize, kind: u8| if kind == 2 { (m.saturating_sub(t.div_ceil(2)), m + t + t / 2 + 1) } else { (m, m + t) };
                let ((l, r), (u, d)) = (reach(mx, most(0, 2)), reach(my, most(1, 3)));
                on(arms[0] > 0 && in_line(x, cw, arms[0]) && y < d
                    || arms[2] > 0 && in_line(x, cw, arms[2]) && y >= u
                    || arms[1] > 0 && in_line(y, ch, arms[1]) && x >= l
                    || arms[3] > 0 && in_line(y, ch, arms[3]) && x < r)
            })
        }
    })
}

/// Pixels of a thin line in a cell of this height.
fn thin(ch: usize) -> usize {
    ((ch as f32 / 17.0).round() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    #[test]
    fn lines_meet_at_every_size() {
        for (cw, ch) in [(7, 15), (9, 19), (13, 28), (14, 29), (18, 38)] {
            let at = |c: char, x: usize, y: usize| shape(c, cw, ch).unwrap()(x, y);
            let edge = |c: char, side: usize| -> Vec<u8> {
                match side {
                    0 => (0..cw).map(|x| at(c, x, 0)).collect(),
                    1 => (0..ch).map(|y| at(c, cw - 1, y)).collect(),
                    2 => (0..cw).map(|x| at(c, x, ch - 1)).collect(),
                    _ => (0..ch).map(|y| at(c, 0, y)).collect(),
                }
            };
            for (a, side, b) in [
                ('┌', 1, '─'),
                ('┌', 2, '│'),
                ('┐', 3, '─'),
                ('┘', 0, '│'),
                ('┘', 3, '─'),
                ('└', 1, '─'),
                ('┬', 2, '│'),
                ('┼', 0, '│'),
                ('╭', 1, '─'),
                ('╭', 2, '│'),
                ('╮', 3, '─'),
                ('╯', 0, '│'),
                ('╰', 1, '─'),
                ('┏', 1, '━'),
                ('┏', 2, '┃'),
                ('┛', 0, '┃'),
                ('╔', 1, '═'),
                ('╔', 2, '║'),
                ('╝', 0, '║'),
                ('╝', 3, '═'),
                ('╗', 3, '═'),
                ('╚', 0, '║'),
            ] {
                assert_eq!(edge(a, side), edge(b, (side + 2) % 4), "{a} to {b} at {cw}x{ch}");
            }
            let full = |c| (0..ch).flat_map(|y| (0..cw).map(move |x| (x, y))).filter(|p| at(c, p.0, p.1) > 0).count();
            assert_eq!(full('▀') + full('▄'), cw * ch, "two halves are a whole at {cw}x{ch}");
            assert_eq!((full('█'), full('⣿')), (cw * ch, cw * ch));
        }
    }

    #[test]
    fn draws_only_what_changed() {
        let area = Rect::new(0, 0, 10, 3);
        let mut c = Canvas::new((95, 60), (9, 19));
        assert_eq!(c.cells(), (10, 3));
        let mut b = Buffer::empty(area);
        let t = Theme::default();
        let mut asked = 0;
        let mut font = |_: &str, _: bool, w: u16| {
            asked += 1;
            vec![255; 9 * w as usize * 19]
        };
        assert_eq!(c.show(&b, &[], &t, false, &mut font), Some((0, 0, 95, 60)), "the edges too");
        assert_eq!(c.show(&b, &[], &t, false, &mut font), None);
        b.set_string(2, 1, "aa", Style::new().fg(Color::Rgb(1, 2, 3)));
        assert_eq!(c.show(&b, &[], &t, false, &mut font), Some((18, 19, 36, 38)));
        assert_eq!(c.px[20 * 95 + 20], [3, 2, 1, 255]);
        // A wide sign takes both cells, and gives both back.
        b.set_string(4, 1, "日", Style::new().fg(Color::Rgb(9, 9, 9)));
        assert_eq!(c.show(&b, &[], &t, false, &mut font), Some((36, 19, 54, 38)));
        b.set_string(4, 1, "  ", Style::new());
        assert_eq!(c.show(&b, &[], &t, false, &mut font), Some((36, 19, 54, 38)));
        assert_eq!(c.show(&b, &[], &t, true, &mut font), Some((0, 0, 95, 60)), "the lines of an old screen are everywhere");
        assert_eq!(asked, 2, "each sign is drawn once");
    }
}
