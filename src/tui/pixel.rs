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
    if up == down {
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
                b'p' => t.pink,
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
    for (i, ch) in s.chars().enumerate() {
        for (row, bits) in glyph(ch).into_iter().enumerate() {
            for col in 0..3u16 {
                if bits >> (2 - col) & 1 == 1 {
                    dot(buf, x + i as u16 * 4 + col, y * 2 + 1 + row as u16, c);
                }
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
}

/// Medi, the robot medic: 16 x 14 pixels, two frames per mood.
pub fn medi(m: Mood, frame: usize) -> [&'static str; 14] {
    const BODY: [&str; 6] =
        ["...ssssssssss...", "....sdddddds....", "..ssdddppdddss..", "..s.ddppppdd.s..", "....dddppddd....", "....ss....ss...."];
    let with = |head: [&'static str; 8], body: [&'static str; 6]| {
        let mut out = [""; 14];
        out[..8].copy_from_slice(&head);
        out[8..].copy_from_slice(&body);
        out
    };
    let shut = "..skkkkkkkkkks..";
    let idle = [
        ".......p........",
        ".......s........",
        "...ssssssssss...",
        shut,
        "..skkwwkkwwkks..",
        "..skkwwkkwwkks..",
        shut,
        "..skkkggggkkks..",
    ];
    match (m, frame % 2) {
        (Mood::Idle, 0) => with(idle, BODY),
        (Mood::Idle, _) => {
            let mut h = idle;
            h[4] = shut;
            with(h, BODY)
        }
        (Mood::Scan, 0) => with(
            [
                ".......a........",
                ".......s........",
                "...ssssssssss...",
                shut,
                "..skkkkwwkkwws..",
                "..skkkkwwkkwws..",
                shut,
                "..skkkkgggkkks.w",
            ],
            ["...ssssssssss.wlw", "....sddddddsssw.", "..ssdddppddd....", "..s.ddppppdd....", "....dddppddd....", "....ss....ss...."],
        ),
        (Mood::Scan, _) => with(
            [
                ".......a........",
                ".......s........",
                "...ssssssssss...",
                shut,
                "..swwkkwwkkkks..",
                "..swwkkwwkkkks.w",
                shut,
                "..skkkkgggkkkswl",
            ],
            ["...ssssssssss.w.", "....sddddddsss..", "..ssdddppddd....", "..s.ddppppdd....", "....dddppddd....", "....ss....ss...."],
        ),
        (Mood::Worried, n) => {
            let drop = if n == 0 {
                [".......p.....l..", ".......s....ll..", "...ssssssssss..."]
            } else {
                [".......p........", ".......s.....l..", "...ssssssssssll."]
            };
            with([drop[0], drop[1], drop[2], shut, "..skwkkkkkkwks..", "..skkwwkkwwkks..", shut, "..skkkppppkkks.."], BODY)
        }
        (Mood::Happy, n) => {
            let arms = if n == 0 {
                ["s......g......s.", ".s.....s.....s..", "..ssssssssssss.."]
            } else {
                [".......g........", "s......s......s.", ".sssssssssssss.."]
            };
            with(
                [arms[0], arms[1], arms[2], shut, "..skwkwkkwkwks..", shut, "..skkgkkkkgkks..", "..skkkggggkkks.."],
                ["...ssssssssss...", "....sdddddds....", "....dddppddd....", "....ddppppdd....", "....dddppddd....", "...ss......ss..."],
            )
        }
        (Mood::Clean, n) => {
            let head =
                [".......p........", ".......s........", "...ssssssssss...", shut, "..skkwwkkwwkks..", shut, shut, "..skkkggggkkks.."];
            with(
                head,
                if n == 0 {
                    ["...ssssssssss.h.", "....sddddddssh..", "..ssdddppddd.h..", "..s.ddppppdd.h..", "....dddppddd.aa.", "....ss....ssaaaa"]
                } else {
                    ["...ssssssssssh..", "....sddddddssh..", "..ssdddppddd..h.", "..s.ddppppdd..h.", "....dddppddd..aa", "....ss....ss.aaa"]
                },
            )
        }
    }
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

    #[test]
    fn mascot_frames_are_the_right_size_and_move() {
        for m in [Mood::Idle, Mood::Scan, Mood::Worried, Mood::Happy, Mood::Clean] {
            for f in 0..2 {
                // The magnifier sticks out by one pixel.
                assert!(medi(m, f).iter().all(|r| (16..=17).contains(&r.len())), "{m:?} {f}");
            }
            assert_ne!(medi(m, 0), medi(m, 1));
        }
    }
}
