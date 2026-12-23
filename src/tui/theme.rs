//! Colours, and how they fall back on terminals that have fewer of them.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use serde::Deserialize;
use std::path::Path;

/// A theme file: any colour it leaves out comes from zinc.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub bg: Color,
    pub panel: Color,
    pub strip: Color,
    pub surface: Color,
    pub border: Color,
    pub faint: Color,
    pub dim: Color,
    pub soft: Color,
    pub text: Color,
    pub bright: Color,
    pub pink: Color,
    pub amber: Color,
    pub green: Color,
    pub violet: Color,
    pub blue: Color,
    pub ink: Color,
}

impl Default for Theme {
    fn default() -> Self {
        let c = Color::Rgb;
        Theme {
            bg: c(0x0E, 0x0E, 0x10),
            panel: c(0x13, 0x13, 0x16),
            strip: c(0x18, 0x18, 0x1B),
            surface: c(0x27, 0x27, 0x2A),
            border: c(0x3F, 0x3F, 0x46),
            faint: c(0x52, 0x52, 0x5B),
            dim: c(0x71, 0x71, 0x7A),
            soft: c(0xA1, 0xA1, 0xAA),
            text: c(0xE5, 0xE7, 0xEB),
            bright: c(0xFA, 0xFA, 0xFA),
            pink: c(0xDF, 0x8C, 0xA3),
            amber: c(0xD6, 0xB2, 0x6E),
            green: c(0x8D, 0xBF, 0x9A),
            violet: c(0x9C, 0x8F, 0xC8),
            blue: c(0x7F, 0xB2, 0xD9),
            ink: c(0x0E, 0x0E, 0x10),
        }
    }
}

pub const BUILT_IN: [(&str, &str); 3] = [
    ("zinc", include_str!("themes/zinc.toml")),
    ("light", include_str!("themes/light.toml")),
    ("terminal", include_str!("themes/terminal.toml")),
];

impl Theme {
    /// A built-in theme, or `<name>.toml` from the user's themes folder.
    pub fn load(name: &str, folder: &Path) -> Result<Theme, String> {
        let text = match BUILT_IN.iter().find(|t| t.0 == name) {
            Some(t) => t.1.to_string(),
            None if name.contains(['/', '\\', ':']) || name.contains("..") => return Err(format!("{name} is not a theme name")),
            None => std::fs::read_to_string(folder.join(format!("{name}.toml"))).map_err(|_| format!("there is no theme called {name}"))?,
        };
        toml::from_str(&text).map_err(|e| format!("theme {name}: {}", e.message()))
    }

    /// Built-in names, then the user's own.
    pub fn names(folder: &Path) -> Vec<String> {
        let mut v: Vec<String> = BUILT_IN.iter().map(|t| t.0.to_string()).collect();
        let mut own: Vec<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(String::from))
            .collect();
        own.sort();
        v.extend(own);
        v
    }

    /// Lets the terminal's own background show through.
    pub fn transparent(mut self) -> Theme {
        (self.bg, self.panel) = (Color::Reset, Color::Reset);
        self
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Depth {
    True,
    C256,
    C16,
    /// `NO_COLOR` is set.
    None,
}

impl Depth {
    pub fn detect(var: impl Fn(&str) -> Option<String>, ansi: bool) -> Depth {
        let term = var("TERM").unwrap_or_default();
        let color = var("COLORTERM").unwrap_or_default();
        if var("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            Depth::None
        } else if !ansi {
            Depth::C16
        } else if color.contains("truecolor") || color.contains("24bit") || var("WT_SESSION").is_some() || term.is_empty() {
            // The Windows 10 and 11 console itself shows 24-bit colour and sets no TERM.
            Depth::True
        } else if term.contains("256") {
            Depth::C256
        } else {
            Depth::C16
        }
    }
}

/// The 16 colours as most terminals draw them.
const ANSI: [(Color, [i32; 3]); 16] = [
    (Color::Black, [0, 0, 0]),
    (Color::Red, [170, 0, 0]),
    (Color::Green, [0, 160, 0]),
    (Color::Yellow, [170, 130, 0]),
    (Color::Blue, [0, 0, 170]),
    (Color::Magenta, [170, 0, 170]),
    (Color::Cyan, [0, 160, 170]),
    (Color::Gray, [180, 180, 180]),
    (Color::DarkGray, [90, 90, 90]),
    (Color::LightRed, [255, 85, 85]),
    (Color::LightGreen, [85, 255, 85]),
    (Color::LightYellow, [255, 230, 85]),
    (Color::LightBlue, [85, 120, 255]),
    (Color::LightMagenta, [230, 130, 170]),
    (Color::LightCyan, [85, 255, 255]),
    (Color::White, [255, 255, 255]),
];

fn distance(a: [i32; 3], b: [i32; 3]) -> i32 {
    a.iter().zip(b).map(|(x, y)| (x - y).pow(2)).sum()
}

fn convert(c: Color, d: Depth) -> Color {
    let Color::Rgb(r, g, b) = c else { return if d == Depth::None { Color::Reset } else { c } };
    let rgb = [r as i32, g as i32, b as i32];
    match d {
        Depth::True => c,
        Depth::None => Color::Reset,
        Depth::C16 => ANSI.iter().min_by_key(|a| distance(a.1, rgb)).map_or(c, |a| a.0),
        Depth::C256 => {
            const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
            let near = |v: i32| (0..6).min_by_key(|i| (STEPS[*i as usize] - v).abs()).unwrap_or(0);
            let cube = rgb.map(near);
            let gray = ((rgb.iter().sum::<i32>() / 3 - 8 + 5) / 10).clamp(0, 23);
            let g = 8 + gray * 10;
            if distance([g; 3], rgb) < distance(cube.map(|i| STEPS[i as usize]), rgb) {
                Color::Indexed(232 + gray as u8)
            } else {
                Color::Indexed((16 + 36 * cube[0] + 6 * cube[1] + cube[2]) as u8)
            }
        }
    }
}

/// Characters every console font has, for hosts without font fallback.
const BASIC: [(&str, &str); 14] = [
    ("✓", "√"),
    ("✗", "×"),
    ("▶", "►"),
    ("▸", "►"),
    ("▾", "▼"),
    ("╭", "┌"),
    ("╮", "┐"),
    ("╰", "└"),
    ("╯", "┘"),
    ("┊", "│"),
    ("›", ">"),
    ("‹", "<"),
    ("…", "."),
    ("–", "-"),
];

/// The last step before drawing: fewer colours, simpler characters, scanlines.
pub fn finish(buf: &mut Buffer, t: &Theme, depth: Depth, basic: bool, crt: bool) {
    let area = buf.area;
    for (i, cell) in buf.content.iter_mut().enumerate() {
        if basic && let Some(b) = BASIC.iter().find(|b| b.0 == cell.symbol()) {
            cell.set_symbol(b.1);
        }
        if crt && (i / area.width as usize) % 2 == 1 {
            for c in [&mut cell.fg, &mut cell.bg] {
                if let Color::Rgb(r, g, b) = *c {
                    let dark = |v: u8| (v as u16 * 4 / 5) as u8;
                    *c = Color::Rgb(dark(r), dark(g), dark(b));
                }
            }
        }
        if depth == Depth::None {
            // Without colour, labels show as reversed text and pixel art as solid blocks.
            let plain = [t.bg, t.panel, t.strip, t.surface, Color::Reset].contains(&cell.bg);
            if !plain && matches!(cell.symbol(), "▀" | "▄" | "█") {
                cell.set_symbol("█");
            } else if !plain {
                cell.modifier |= Modifier::REVERSED;
            } else if cell.bg == t.surface && cell.symbol() != " " {
                cell.modifier |= Modifier::BOLD;
            }
        }
        cell.fg = convert(cell.fg, depth);
        cell.bg = convert(cell.bg, depth);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_load_and_zinc_is_the_default() {
        for t in BUILT_IN {
            Theme::load(t.0, Path::new("")).unwrap();
        }
        assert_eq!(Theme::load("zinc", Path::new("")).unwrap(), Theme::default());
        assert!(Theme::load(r"..\secret", Path::new("")).is_err());
    }

    #[test]
    fn users_can_add_themes() {
        let t = crate::testutil::TempDir::new();
        std::fs::write(t.path().join("mine.toml"), "pink = '#FF0000'").unwrap();
        assert_eq!(Theme::load("mine", t.path()).unwrap().pink, Color::Rgb(255, 0, 0));
        assert_eq!(Theme::names(t.path()), ["zinc", "light", "terminal", "mine"]);
        std::fs::write(t.path().join("bad.toml"), "pnik = '#FF0000'").unwrap();
        assert!(Theme::load("bad", t.path()).is_err());
    }

    #[test]
    fn detects_colour_depth() {
        let with = |v: &'static [(&str, &str)]| move |n: &str| v.iter().find(|x| x.0 == n).map(|x| x.1.to_string());
        assert_eq!(Depth::detect(with(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]), true), Depth::None);
        assert_eq!(Depth::detect(with(&[]), true), Depth::True);
        assert_eq!(Depth::detect(with(&[("TERM", "xterm-256color")]), true), Depth::C256);
        assert_eq!(Depth::detect(with(&[("TERM", "xterm")]), true), Depth::C16);
        assert_eq!(Depth::detect(with(&[]), false), Depth::C16);
    }

    #[test]
    fn the_three_inks_stay_apart_on_every_terminal() {
        let t = Theme::default();
        for d in [Depth::C256, Depth::C16] {
            let c: Vec<_> = [t.pink, t.amber, t.green, t.bright, t.bg].iter().map(|c| convert(*c, d)).collect();
            for i in 0..c.len() {
                assert!(!c[i + 1..].contains(&c[i]), "{d:?} {c:?}");
            }
        }
    }
}
