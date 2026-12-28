//! Pixel art on a half-block grid: every cell is two square pixels.

use super::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

/// Paints one pixel. `py` counts half rows from the top of the screen.
pub fn dot(buf: &mut Buffer, x: u16, py: u16, c: Color) {
    let Some(cell) = buf.cell_mut((x, py / 2)) else { return };
    let (up, down) = match cell.symbol() {
        "▀" => (cell.fg, cell.bg),
        "▄" => (cell.bg, cell.fg),
        "█" => (cell.fg, cell.fg),
        _ => (cell.bg, cell.bg),
    };
    let (up, down, bg) = if py.is_multiple_of(2) { (c, down, down) } else { (up, c, up) };
    cell.modifier = Modifier::empty();
    // The terminal's own background has no colour that could be painted with.
    if up == Color::Reset && down == Color::Reset {
        cell.set_symbol(" ").set_bg(bg);
    } else if up == Color::Reset {
        cell.set_symbol("▄").set_fg(down).set_bg(up);
    } else if down == Color::Reset {
        cell.set_symbol("▀").set_fg(up).set_bg(down);
    } else if up == down {
        cell.set_symbol("█").set_fg(up);
    } else if py.is_multiple_of(2) {
        cell.set_symbol("▀").set_fg(up).set_bg(bg);
    } else {
        cell.set_symbol("▄").set_fg(down).set_bg(bg);
    }
}

/// Draws rows of letters, one per pixel. "." is see-through.
pub fn sprite(buf: &mut Buffer, t: &Theme, x: u16, py: u16, rows: &[&str]) {
    for (j, row) in rows.iter().enumerate() {
        for (i, ch) in row.bytes().enumerate() {
            let c = match ch {
                b's' => t.soft,
                b'w' => t.bright,
                b'p' => t.accent,
                b'a' => t.amber,
                b'g' => t.green,
                b'd' => t.faint,
                b'k' => t.ink,
                b'm' => t.dim,
                b'l' => t.blue,
                b'h' => match t.amber {
                    // The broom handle is amber, one shade darker.
                    Color::Rgb(r, g, b) => Color::Rgb((r as u16 * 15 / 16) as u8, (g as u16 * 9 / 10) as u8, (b as u16 * 31 / 32) as u8),
                    c => c,
                },
                _ => continue,
            };
            dot(buf, x + i as u16, py + j as u16, c);
        }
    }
}

/// The 3x5 font.
pub fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        '0' => [7, 5, 5, 5, 7],
        '1' => [6, 2, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 2, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        'T' => [7, 2, 2, 2, 2],
        'R' => [6, 5, 6, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'A' => [2, 5, 7, 5, 5],
        'G' => [7, 4, 5, 5, 7],
        'E' => [7, 4, 6, 4, 7],
        '+' => [0, 2, 7, 2, 0],
        '-' => [0, 0, 7, 0, 0],
        ':' => [0, 2, 0, 2, 0],
        '%' => [5, 1, 2, 4, 5],
        '.' | ',' => [0, 0, 0, 0, 2],
        _ => [0; 5],
    }
}

/// Columns `big` needs for a text.
pub fn big_width(s: &str) -> u16 {
    s.chars().count() as u16 * 4 - 1
}

/// Big digits, three cells high, sitting on the bottom of the third row.
pub fn big(buf: &mut Buffer, x: u16, y: u16, s: &str, c: Color) {
    huge(buf, x, y * 2 + 1, s, 1, c);
}

/// Columns `huge` needs for a number of letters.
pub fn huge_width(letters: u16, scale: u16) -> u16 {
    let gap = (scale - 1).max(1);
    letters * (3 * scale + gap) - gap
}

/// The same letters with dots of `scale` x `scale` pixels, 5 x `scale` pixels high from pixel row `py`.
pub fn huge(buf: &mut Buffer, x: u16, py: u16, s: &str, scale: u16, c: Color) {
    for (i, ch) in (0u16..).zip(s.chars()) {
        let x = x + i * (huge_width(2, scale) - 3 * scale);
        for (row, bits) in (0u16..).zip(glyph(ch)) {
            for p in (0..3 * scale * scale).filter(|p| bits >> (2 - p % (3 * scale) / scale) & 1 == 1) {
                dot(buf, x + p % (3 * scale), py + row * scale + p / (3 * scale), c);
            }
        }
    }
}

pub const CHECK: [&str; 6] = ["......g..", ".....gg..", "g...gg...", "gg.gg....", ".ggg.....", "..g......"];
pub const WARN: [&str; 6] = ["..aa", "..aa", "..aa", "..aa", "....", "..aa"];
pub const CROSS: [&str; 6] = ["pp...pp", ".pp.pp.", "..ppp..", "..ppp..", ".pp.pp.", "pp...pp"];
pub const DASH: [&str; 6] = [".......", ".......", "ddddddd", "ddddddd", ".......", "......."];

pub const CHIP: [&str; 9] =
    [".s.s.s.s.", "sssssssss", ".s.....s.", "ss.sss.ss", ".s.sps.s.", "ss.sss.ss", ".s.....s.", "sssssssss", ".s.s.s.s."];
pub const CARD: [&str; 8] = ["sssssssss", "s.......s", "s.ss.ss.s", "s.spsps.s", "s.ss.ss.s", "s.......s", "sssssssss", ".s.s.s..."];
pub const RAM: [&str; 6] = [".........", "sssssssss", "s.s.s.s.s", "s.s.s.s.s", "sssssssss", ".s.s.s.s."];
pub const SSD: [&str; 7] = ["sssssssss", "s.......s", "s..sss..s", "s..sps..s", "s..sss..s", "s.......s", "sssssssss"];
pub const SCREEN: [&str; 7] = ["sssssssss", "s.......s", "s.......s", "s.......s", "sssssssss", "...sss...", "..sssss.."];
pub const BATTERY: [&str; 5] = [".........", "ssssssss.", "s......ss", "s......ss", "ssssssss."];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Idle,
    Scan,
    Worried,
    Happy,
    Clean,
    /// The PC works hard.
    Hot,
    Asleep,
    /// At rest, with closed eyes.
    Blink,
}

/// The colour a pixel shows now.
fn under(buf: &Buffer, x: u16, py: u16) -> Option<Color> {
    let c = buf.cell((x, py / 2))?;
    Some(match (c.symbol(), py.is_multiple_of(2)) {
        ("█", _) | ("▀", true) | ("▄", false) => c.fg,
        _ => c.bg,
    })
}

/// Medi, the robot medic, is made of rectangles with exact positions, 16 x 14 pixels in all.
/// Pixels that a rectangle covers in part are mixed, so slow movements look smooth.
struct Pen<'a> {
    buf: &'a mut Buffer,
    x: f32,
    y: f32,
    /// Pixels of the buffer for each of Medi's.
    k: f32,
}

impl Pen<'_> {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let (x0, y0) = ((self.x + x) * self.k, (self.y + y) * self.k);
        let (x1, y1) = (x0 + w * self.k, y0 + h * self.k);
        if x0 < 0.0 || y0 < 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        for py in y0 as u16..y1.ceil() as u16 {
            for px in x0 as u16..x1.ceil() as u16 {
                let over = |a: f32, b: f32, p: u16| (b.min(p as f32 + 1.0) - a.max(p as f32)).clamp(0.0, 1.0);
                let part = over(x0, x1, px) * over(y0, y1, py);
                let Some(old) = under(self.buf, px, py).filter(|_| part > 0.02) else { continue };
                // A mix of the terminal's own palette is not possible: more than half counts.
                dot(self.buf, px, py, if part > 0.98 { c } else { super::fx::mix(old, c, part) });
            }
        }
    }
}

/// Repeats from 0 to 1.
fn cycle(s: f32, period: f32) -> f32 {
    (s / period).fract()
}
fn swing(s: f32, period: f32) -> f32 {
    (cycle(s, period) * std::f32::consts::TAU).sin()
}
/// The same "random" number from 0 to 1 for the same `n`.
fn dice(n: u32) -> f32 {
    (n.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0
}

/// Where Medi looks, from -1 to 1: a new spot every few seconds, reached quickly.
fn glance(s: f32) -> f32 {
    const EACH: f32 = 2.6;
    let n = (s / EACH) as u32;
    let to = |n: u32| match dice(n) {
        d if d < 0.5 => 0.0,
        d if d < 0.75 => -1.0,
        _ => 1.0,
    };
    let part = super::fx::ease(cycle(s, EACH) * EACH / 0.3);
    if n == 0 { to(1) * part } else { to(n) + (to(n + 1) - to(n)) * part }
}

/// How open the eyes are: a quick blink every 3 to 5 seconds, sometimes a double one.
fn lids(s: f32) -> f32 {
    let n = (s / 4.0) as u32;
    let at = cycle(s, 4.0) * 4.0 - 1.0 - dice(n + 7) * 2.0;
    let blink = |at: f32| if (0.0..0.2).contains(&at) { ((at - 0.1).abs() / 0.1).min(1.0) } else { 1.0 };
    blink(at).min(if dice(n + 3) > 0.7 { blink(at - 0.3) } else { 1.0 })
}

/// Draws Medi with the top left corner at pixel (`x`, `py`). `ms` 0 is a pose at rest.
pub fn medi(buf: &mut Buffer, t: &Theme, x: u16, py: u16, mood: Mood, ms: u64) {
    draw(Pen { buf, x: x as f32, y: py as f32, k: 1.0 }, t, mood, ms);
}

fn draw(mut p: Pen, t: &Theme, mood: Mood, ms: u64) {
    let s = ms as f32 / 1000.0;
    let mix = super::fx::mix;
    let shell = t.robot;
    let shade = mix(shell, t.ink, 0.35);

    // The body breathes, the head follows a moment later, the antenna last.
    let (deep, period) = match mood {
        Mood::Hot => (0.55, 0.7),
        Mood::Worried => (0.3, 1.1),
        Mood::Asleep => (0.7, 4.5),
        _ => (0.5, 3.4),
    };
    let breath =
        |late: f32| if ms == 0 { 0.0 } else { deep * (0.5 - 0.5 * ((cycle(s - late * period, period)) * std::f32::consts::TAU).cos()) };
    let s = s.max(0.0);
    let hop = if mood == Mood::Happy { (swing(s, 0.9).abs() * 2.0).min(1.9) } else { 0.0 };
    let shiver = if mood == Mood::Worried { swing(s, 0.16) * 0.18 } else { 0.0 };
    let lean = if mood == Mood::Clean { swing(s, 1.3) * 0.5 } else { shiver };
    let (body, head, tip) = (breath(0.05) * 0.5 - hop, breath(0.12) - hop, breath(0.25) * 1.2 - hop);

    // Feet stay on the ground unless Medi hops.
    let step = if mood == Mood::Clean { swing(s, 1.3) * 0.4 } else { 0.0 };
    for (fx, lift) in [(4.0, step.max(0.0)), (10.0, (-step).max(0.0))] {
        p.rect(fx, 13.0 - hop - lift, 2.0, 1.0, shade);
    }

    // Arms: (left height, right height) of the hands, 0 is hanging down.
    let wave = if mood == Mood::Idle && cycle(s, 14.0) > 0.86 && ms > 0 { cycle(s, 14.0) } else { 0.0 };
    let (left, right) = match mood {
        Mood::Happy => (5.5 + swing(s, 0.45), 5.5 - swing(s, 0.45)),
        Mood::Scan => (0.0, 3.0 + swing(s, 2.4)),
        Mood::Clean => (2.0, 2.0),
        Mood::Worried => (4.2 + swing(s, 0.5) * 0.3, 4.2 - swing(s, 0.5) * 0.3),
        _ if wave > 0.0 => (0.0, 5.0 + swing(s, 0.4)),
        _ => (swing(s, 3.4) * 0.2, -swing(s, 3.4) * 0.2),
    };
    for (side, up) in [(2.0, left), (13.0, right)] {
        let y = 9.6 + body;
        let hand = y + 1.6 - up;
        p.rect(side, hand.min(y), 1.0, (hand - y).abs() + 1.0, shell);
        p.rect(side, hand + (up <= 1.0) as u8 as f32 * 0.6, 1.0, 1.0, shade);
    }

    // Body with a cross on its chest.
    p.rect(3.0 + lean * 0.3, 8.0 + body, 10.0, 1.0, shell);
    p.rect(4.0 + lean * 0.3, 9.0 + body, 8.0, 4.0 - body, mix(shell, t.ink, 0.12));
    p.rect(5.0 + lean * 0.3, 9.0 + body, 6.0, 3.6 - body, t.faint);
    let heart = match mood {
        Mood::Hot => 0.75 + 0.25 * swing(s, 0.7),
        Mood::Asleep => 0.45,
        _ => 0.88 + 0.12 * swing(s, 1.7),
    };
    let cross = mix(t.faint, t.pink, if ms == 0 { 1.0 } else { heart });
    p.rect(7.0 + lean * 0.3, 9.2 + body, 2.0, 3.0, cross);
    p.rect(6.0 + lean * 0.3, 10.2 + body, 4.0, 1.0, cross);

    // Antenna with a light.
    let hx = lean;
    let (light, beat) = match mood {
        Mood::Scan => (t.amber, 0.7),
        Mood::Clean => (t.accent, 1.0),
        Mood::Hot => (t.pink, 0.35),
        Mood::Happy => (t.green, 0.9),
        Mood::Asleep => (t.faint, 4.5),
        _ => (t.accent, 3.0),
    };
    let glow = if ms == 0 { 1.0 } else { 0.72 + 0.28 * swing(s, beat) };
    p.rect(7.5 + hx * 0.8, 1.0 + tip, 1.0, 1.4 + head - tip, shade);
    p.rect(7.0 + hx * 0.7, tip.max(-hop), 2.0, 1.0, mix(t.faint, light, glow));

    // Head: shell, screen, and a highlight along the top.
    p.rect(3.0 + hx, 2.0 + head, 10.0, 1.0, mix(shell, t.bright, 0.35));
    p.rect(2.0 + hx, 3.0 + head, 12.0, 5.0, shell);
    p.rect(3.0 + hx, 3.0 + head, 10.0, 5.0, t.ink);

    // Eyes.
    let ink = t.screen();
    let eye = if mood == Mood::Hot { mix(ink, t.amber, 0.5) } else { ink };
    let (look, open) = match mood {
        Mood::Scan => (swing(s, 2.4) * 1.7, 1.0),
        Mood::Clean => (swing(s, 1.3) * 0.9, lids(s)),
        Mood::Asleep | Mood::Blink => (0.0, 0.0),
        _ if ms == 0 => (0.0, 1.0),
        _ => (glance(s) * 1.1, lids(s)),
    };
    for (ex, side) in [(5.0, -1.0f32), (9.0, 1.0)] {
        let (x, y) = (ex + hx + look, 4.0 + head);
        match mood {
            Mood::Happy => {
                // Two little arches.
                p.rect(x, y, 2.0, 0.8, eye);
                p.rect(x - 0.4, y + 0.7, 0.8, 1.0, eye);
                p.rect(x + 1.6, y + 0.7, 0.8, 1.0, eye);
            }
            Mood::Asleep => p.rect(x, y + 1.3, 2.0, 0.6, mix(t.ink, eye, 0.6)),
            _ => {
                let h = (2.0 * open).max(0.35);
                p.rect(x, y + 1.0 - h / 2.0, 2.0, h, eye);
                if mood == Mood::Worried {
                    p.rect(x + side * 0.5, y - 0.7, 2.0, 0.6, mix(t.ink, eye, 0.55));
                }
            }
        }
    }

    // Mouth.
    let my = 7.0 + head;
    match mood {
        Mood::Worried => p.rect(6.3 + hx, my, 3.4, 0.7, t.pink),
        Mood::Hot => p.rect(7.0 + hx, my - 0.1, 2.0, 0.6 + 0.4 * swing(s, 0.7).max(0.0), t.amber),
        Mood::Scan => p.rect(7.2 + hx, my, 1.6, 0.8, t.green),
        Mood::Asleep => p.rect(7.2 + hx, my, 1.4, 0.6, mix(t.ink, t.green, 0.5)),
        Mood::Happy => {
            p.rect(6.0 + hx, my - 0.6, 1.0, 0.7, t.green);
            p.rect(9.0 + hx, my - 0.6, 1.0, 0.7, t.green);
            p.rect(6.5 + hx, my, 3.0, 0.9, t.green);
        }
        _ => p.rect(6.0 + hx, my, 4.0, 0.8, t.green),
    }

    // Tools and signs.
    match mood {
        Mood::Scan => {
            // A soft line runs down the screen while a magnifier searches.
            let y = 3.0 + cycle(s, 1.6) * 4.6 + head;
            p.rect(3.0 + hx, y, 10.0, 0.5, mix(t.ink, t.amber, 0.45));
            let (gx, gy) = (14.0 + swing(s, 2.4) * 0.5, 6.6 - swing(s, 2.4));
            p.rect(gx, gy, 3.0, 3.0, t.bright);
            p.rect(gx + 0.8, gy + 0.8, 1.4, 1.4, t.blue);
        }
        Mood::Clean => {
            let sweep = swing(s, 1.3);
            for k in 0..6 {
                p.rect(13.6 + sweep * k as f32 * 0.28, 7.0 + k as f32, 0.9, 1.0, mix(t.amber, t.ink, 0.15));
            }
            p.rect(12.6 + sweep * 1.7, 12.6, 3.2, 1.4, t.amber);
            for n in 0..4u32 {
                let life = cycle(s + n as f32 * 0.33, 1.3);
                let (dx, dy) = (4.0 * life + dice(n) * 1.5, 3.2 * life * (1.0 - life) * (1.0 + dice(n + 9)));
                p.rect(9.5 - dx, 13.0 - dy, 0.8, 0.8, mix(t.dim, t.panel, life));
            }
        }
        Mood::Worried | Mood::Hot => {
            let fall = cycle(s, 1.5);
            p.rect(13.4, 2.0 + 4.5 * fall * fall, 0.9, 1.3, mix(t.blue, t.panel, (fall - 0.7).max(0.0) * 3.0));
            if mood == Mood::Hot {
                for n in 0..3u32 {
                    let life = cycle(s + n as f32 * 0.4, 1.2);
                    p.rect(3.5 + n as f32 * 3.7 + swing(s + n as f32, 0.9) * 0.5, 1.4 - 1.4 * life, 1.0, 1.0, mix(t.soft, t.panel, life));
                }
            }
        }
        Mood::Asleep if ms > 0 => {}
        _ => {}
    }
}

/// Medi without anything around: width, height, and each pixel as red, green, blue (already times
/// opacity) and opacity, for a place that is no terminal. `k` pixels stand for one of his.
pub fn medi_alone(t: &Theme, mood: Mood, ms: u64, k: u16) -> (usize, usize, Vec<[u8; 4]>) {
    let area = ratatui::layout::Rect::new(0, 0, 22 * k, 9 * k);
    let on = |c: Color| {
        let mut b = Buffer::empty(area);
        b.set_style(area, ratatui::style::Style::new().bg(c));
        draw(Pen { buf: &mut b, x: 3.0, y: 4.0, k: k as f32 }, t, mood, ms);
        let rgb = |x, y| if let Some(Color::Rgb(r, g, b)) = under(&b, x, y) { [r, g, b] } else { [0; 3] };
        (0..area.height * 2).flat_map(|y| (0..area.width).map(move |x| (x, y))).map(|(x, y)| rgb(x, y)).collect::<Vec<_>>()
    };
    // What differs between black and white behind it is what shows through.
    let (black, white) = (on(Color::Rgb(0, 0, 0)), on(Color::Rgb(255, 255, 255)));
    let one = |(b, w): (&[u8; 3], &[u8; 3])| {
        let a = 255 - (0..3).map(|i| w[i].saturating_sub(b[i])).max().unwrap_or(0);
        [b[0].min(a), b[1].min(a), b[2].min(a), a]
    };
    (area.width as usize, area.height as usize * 2, black.iter().zip(&white).map(one).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn two_pixels_share_a_cell() {
        let mut b = Buffer::empty(Rect::new(0, 0, 2, 1));
        dot(&mut b, 0, 0, Color::Red);
        assert_eq!((b[(0, 0)].symbol(), b[(0, 0)].fg), ("▀", Color::Red));
        dot(&mut b, 0, 1, Color::Blue);
        assert_eq!((b[(0, 0)].symbol(), b[(0, 0)].fg, b[(0, 0)].bg), ("▄", Color::Blue, Color::Red));
        dot(&mut b, 0, 1, Color::Red);
        assert_eq!((b[(0, 0)].symbol(), b[(0, 0)].fg), ("█", Color::Red));
        dot(&mut b, 9, 9, Color::Red); // Outside: ignored.
    }

    /// Every mood moves, a little at a time, and stays inside its own area.
    #[test]
    fn medi_moves_smoothly() {
        let t = Theme::default();
        let area = Rect::new(0, 0, 24, 12);
        let draw = |m, ms| {
            let mut b = Buffer::empty(area);
            b.set_style(area, ratatui::style::Style::new().bg(t.panel));
            medi(&mut b, &t, 3, 6, m, ms);
            b
        };
        for m in [Mood::Idle, Mood::Scan, Mood::Worried, Mood::Happy, Mood::Clean, Mood::Hot] {
            let changed = |a: u64, b: u64| draw(m, a).content.iter().zip(&draw(m, b).content).filter(|(x, y)| x != y).count();
            assert!((0..20).any(|i| changed(1000 + i * 70, 1033 + i * 70) > 0), "{m:?} stands still");
            for i in 0..900 {
                let b = draw(m, 1 + i * 33);
                assert!(area.positions().all(|p| (2..21).contains(&p.x) && p.y >= 1 && p.y < 11 || b[p].symbol() == " "), "{m:?} {i}");
            }
        }
    }
}
