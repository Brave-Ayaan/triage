//! Colours, and how they fall back on terminals that have fewer of them.

use super::fx::mix;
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
    /// The selection, the main button and the active tab.
    pub accent: Color,
    /// Problems and things that go away.
    pub pink: Color,
    pub amber: Color,
    pub green: Color,
    pub violet: Color,
    pub blue: Color,
    pub ink: Color,
    /// Medi's shell.
    pub robot: Color,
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
            accent: c(0xDF, 0x8C, 0xA3),
            pink: c(0xDF, 0x8C, 0xA3),
            amber: c(0xD6, 0xB2, 0x6E),
            green: c(0x8D, 0xBF, 0x9A),
            violet: c(0x9C, 0x8F, 0xC8),
            blue: c(0x7F, 0xB2, 0xD9),
            ink: c(0x0E, 0x0E, 0x10),
            robot: c(0xA1, 0xA1, 0xAA),
        }
    }
}

const FILES: [(&str, &str); 3] = [
    ("zinc", include_str!("themes/zinc.toml")),
    ("light", include_str!("themes/light.toml")),
    ("terminal", include_str!("themes/terminal.toml")),
];

/// (name, background, text, [accent, problem, warning, good, violet, blue]). The greys between
/// background and text are mixed, so every theme has the same steps of contrast.
type Colors = (&'static str, u32, u32, [u32; 6]);
const MIXED: [Colors; 27] = [
    ("midnight", 0x000000, 0xD8DEE9, [0x7AA2F7, 0xF7768E, 0xE0AF68, 0x9ECE6A, 0xBB9AF7, 0x7DCFFF]),
    ("dracula", 0x282A36, 0xF8F8F2, [0xBD93F9, 0xFF6E6E, 0xF1C97B, 0x50FA7B, 0xBD93F9, 0x8BE9FD]),
    ("nord", 0x2E3440, 0xE5E9F0, [0x88C0D0, 0xE08891, 0xEBCB8B, 0xA3BE8C, 0xC7A4C1, 0x8FB4D8]),
    ("gruvbox", 0x282828, 0xEBDBB2, [0xFE8019, 0xFB6A57, 0xFABD2F, 0xB8BB26, 0xD3869B, 0x83A598]),
    ("gruvbox-light", 0xFBF1C7, 0x3C3836, [0xAF3A03, 0x9D0006, 0x8F5902, 0x66620B, 0x8F3F71, 0x076678]),
    ("catppuccin", 0x1E1E2E, 0xCDD6F4, [0xCBA6F7, 0xF38BA8, 0xF9E2AF, 0xA6E3A1, 0xB4BEFE, 0x89B4FA]),
    ("latte", 0xEFF1F5, 0x4C4F69, [0x8839EF, 0xC20B33, 0x9A5B05, 0x2F7A1E, 0x7287FD, 0x1E66F5]),
    ("tokyo-night", 0x1A1B26, 0xC0CAF5, [0x7AA2F7, 0xF7768E, 0xE0AF68, 0x9ECE6A, 0xBB9AF7, 0x7DCFFF]),
    ("one-dark", 0x282C34, 0xD7DAE0, [0x61AFEF, 0xE97780, 0xE5C07B, 0x98C379, 0xC678DD, 0x56B6C2]),
    ("solarized", 0x002B36, 0xC3CCCC, [0x2AA198, 0xF0625F, 0xD1A21A, 0xA5B70B, 0x8C90D9, 0x3E9FE0]),
    ("solarized-light", 0xFDF6E3, 0x4A5C63, [0x1F7A73, 0xBF2A28, 0x8A6500, 0x5F6E00, 0x5B60AE, 0x1F73B0]),
    ("monokai", 0x272822, 0xF8F8F2, [0xF92C7C, 0xFF6188, 0xE6DB74, 0xA6E22E, 0xAE81FF, 0x66D9EF]),
    ("rose-pine", 0x191724, 0xE0DEF4, [0xEBBCBA, 0xEB6F92, 0xF6C177, 0x9CCFD8, 0xC4A7E7, 0x6FB0CC]),
    ("everforest", 0x2D353B, 0xD3C6AA, [0xA7C080, 0xE67E80, 0xDBBC7F, 0x83C092, 0xD699B6, 0x7FBBB3]),
    ("kanagawa", 0x1F1F28, 0xDCD7BA, [0x7E9CD8, 0xE46876, 0xE6C384, 0x98BB6C, 0x957FB8, 0x7FB4CA]),
    ("ayu", 0x0B0E14, 0xCBCCC6, [0xFFB454, 0xF07178, 0xE6B450, 0xAAD94C, 0xD2A6FF, 0x59C2FF]),
    ("ocean", 0x0F1C2E, 0xC9DCEB, [0x3FC1C9, 0xF08A8A, 0xF2C572, 0x7FD1AE, 0x9DA9F0, 0x5DADEC]),
    ("forest", 0x101A14, 0xD5E3D3, [0x7DCB8B, 0xE58B7B, 0xDDBB66, 0x9BD770, 0xB5A6D9, 0x78B9C4]),
    ("sunset", 0x241623, 0xF7E1D7, [0xFF8C61, 0xFF6B81, 0xFFC46B, 0xA8D08D, 0xC98BDB, 0x7FA7E0]),
    ("sakura", 0x2A1E26, 0xF5DDE7, [0xFF9EBB, 0xF27B8D, 0xF0C987, 0xA9D3A5, 0xC9A7EB, 0x9CC4E4]),
    ("coffee", 0x231A15, 0xE9D9C5, [0xD69A5E, 0xE27A66, 0xE0B45C, 0xA3B86C, 0xBC9AC4, 0x8DB0BF]),
    ("ice", 0x0C141C, 0xE3F2FD, [0x9BE1FF, 0xFF8FA3, 0xF3D27A, 0x9CE5C8, 0xB8B5FF, 0x6EC1FF]),
    ("cyberpunk", 0x0A0A1A, 0xE6E6FA, [0xFF2E97, 0xFF5C5C, 0xFCEE0A, 0x00F5A0, 0xB967FF, 0x00E5FF]),
    ("vaporwave", 0x1D1135, 0xF0E4FF, [0xFF71CE, 0xFF6F91, 0xFFFB96, 0x05FFA1, 0xB967FF, 0x01CDFE]),
    ("matrix", 0x020A04, 0xA6F5B5, [0x00E54C, 0xE8FF5A, 0xB6F03C, 0x00E54C, 0x5FD38A, 0x4BE3A1]),
    ("amber", 0x120B02, 0xFFCC7A, [0xFFB000, 0xFF7A3D, 0xFFD45E, 0xE0C050, 0xD99A4E, 0xF0B66A]),
    ("contrast", 0x000000, 0xFFFFFF, [0xFFFF00, 0xFF8080, 0xFFD000, 0x40FF40, 0xE0A0FF, 0x60D0FF]),
];

fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn mixed(&(_, bg, text, c): &Colors) -> Theme {
    let (bg, text) = (rgb(bg), rgb(text));
    let [accent, pink, amber, green, violet, blue] = c.map(rgb);
    let at = |part: f32| mix(bg, text, part);
    let light = matches!(bg, Color::Rgb(r, ..) if r > 128);
    let end = if light { rgb(0x000000) } else { rgb(0xFFFFFF) };
    Theme {
        bg,
        panel: at(0.03),
        strip: at(0.06),
        surface: at(0.14),
        border: at(0.24),
        faint: at(0.44),
        // Grey on white needs more ink to be as easy to read.
        dim: at(if light { 0.7 } else { 0.6 }),
        soft: at(if light { 0.88 } else { 0.78 }),
        text,
        bright: mix(text, end, 0.6),
        accent,
        pink,
        amber,
        green,
        violet,
        blue,
        ink: if light { rgb(0xFFFFFF) } else { mix(bg, end, 0.02) },
        robot: at(0.7),
    }
}

/// The accent colours the settings offer, by the name of a theme colour.
pub const ACCENTS: [&str; 7] = ["theme", "pink", "amber", "green", "violet", "blue", "white"];
/// What Medi's shell can be made of.
pub const SHELLS: [&str; 7] = ["steel", "white", "rose", "gold", "mint", "violet", "sky"];

impl Theme {
    /// A built-in theme, or `<name>.toml` from the user's themes folder.
    pub fn load(name: &str, folder: &Path) -> Result<Theme, String> {
        if let Some(m) = MIXED.iter().find(|m| m.0 == name) {
            return Ok(mixed(m));
        }
        let text = match FILES.iter().find(|t| t.0 == name) {
            Some(t) => t.1.to_string(),
            None if name.contains(['/', '\\', ':']) || name.contains("..") => return Err(format!("{name} is not a theme name")),
            None => std::fs::read_to_string(folder.join(format!("{name}.toml"))).map_err(|_| format!("there is no theme called {name}"))?,
        };
        let bad = |e: toml::de::Error| format!("theme {name}: {}", e.message());
        let own: toml::Table = toml::from_str(&text).map_err(bad)?;
        let mut t: Theme = toml::from_str(&text).map_err(bad)?;
        // Themes made before these colours had names of their own.
        if !own.contains_key("accent") {
            t.accent = t.pink;
        }
        if !own.contains_key("robot") {
            t.robot = t.soft;
        }
        Ok(t)
    }

    fn named(&self, name: &str) -> Option<Color> {
        Some(match name {
            "pink" | "rose" => self.pink,
            "amber" | "gold" => self.amber,
            "green" | "mint" => self.green,
            "violet" => self.violet,
            "blue" | "sky" => self.blue,
            "white" => self.bright,
            _ => return None,
        })
    }

    /// The user's own accent and robot colour: a name from the lists above, or "#RRGGBB".
    pub fn personal(mut self, accent: &str, robot: &str) -> Theme {
        let pick = |t: &Theme, s: &str| t.named(s).or_else(|| s.starts_with('#').then(|| s.parse().ok()).flatten());
        self.accent = pick(&self, accent).unwrap_or(self.accent);
        self.robot = pick(&self, robot).unwrap_or(self.robot);
        self
    }

    /// Light on Medi's dark screen, whatever the theme.
    pub fn screen(&self) -> Color {
        if matches!(self.ink, Color::Rgb(r, ..) if r > 128) { self.text } else { self.bright }
    }

    /// Built-in names, then the user's own.
    pub fn names(folder: &Path) -> Vec<String> {
        let mut v: Vec<String> = FILES.iter().map(|t| t.0).chain(MIXED.iter().map(|m| m.0)).map(String::from).collect();
        let mut own: Vec<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(String::from))
            .filter(|n| !v.contains(n))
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

/// A colour that is only a name or a number, where no terminal knows better.
pub fn plain_rgb(c: Color) -> [u8; 3] {
    ANSI.iter().find(|a| a.0 == c).map_or([128; 3], |a| a.1.map(|v| v as u8))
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

/// The partner of a theme colour on terminals with 16 colours. The nearest colour is not enough: a
/// quiet green is nearest to grey, and "fine" would look like "noise".
fn partner(c: Color, t: &Theme) -> Option<Color> {
    use Color::*;
    let light = matches!(t.bg, Rgb(r, ..) if r > 128);
    let pairs = [
        (t.pink, LightRed, Red),
        (t.amber, LightYellow, Yellow),
        (t.green, LightGreen, Green),
        (t.violet, LightMagenta, Magenta),
        (t.blue, LightBlue, Blue),
        (t.bg, Black, White),
        (t.panel, Black, White),
        (t.strip, Black, White),
        (t.surface, DarkGray, Gray),
        (t.border, DarkGray, Gray),
        (t.faint, DarkGray, DarkGray),
        (t.dim, Gray, DarkGray),
        (t.soft, Gray, DarkGray),
        (t.text, White, Black),
        (t.bright, White, Black),
        (t.ink, Black, White),
    ];
    let of = |c: Color| pairs.iter().find(|p| p.0 == c).map(|p| if light { p.2 } else { p.1 });
    // An accent of its own takes the partner of the colour it looks most like.
    let near = || {
        let rgb = |c| if let Rgb(r, g, b) = c { [r as i32, g as i32, b as i32] } else { [0; 3] };
        pairs[..5].iter().min_by_key(|p| distance(rgb(p.0), rgb(t.accent))).and_then(|p| of(p.0))
    };
    of(c).or_else(|| (c == t.accent).then(near).flatten())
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
const BASIC: [(&str, &str); 38] = [
    ("◢", "┘"),
    ("┃", "║"),
    ("┏", "╔"),
    ("┓", "╗"),
    ("┗", "╚"),
    ("┛", "╝"),
    ("╿", "│"),
    ("▕", "│"),
    ("◯", "o"),
    ("◀", "◄"),
    ("▏", " "),
    ("▎", "▌"),
    ("▍", "▌"),
    ("▋", "▌"),
    ("▊", "█"),
    ("▉", "█"),
    ("▁", "_"),
    ("▂", "▄"),
    ("▃", "▄"),
    ("▅", "▄"),
    ("▆", "█"),
    ("▇", "█"),
    ("━", "═"),
    ("◐", "o"),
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
        let to = |c: Color| match c {
            Color::Rgb(..) if depth == Depth::C16 => partner(c, t).unwrap_or_else(|| convert(c, depth)),
            _ => convert(c, depth),
        };
        (cell.fg, cell.bg) = (to(cell.fg), to(cell.bg));
        // With so few colours, faint text can end up on its own colour.
        if cell.fg == cell.bg && cell.fg != Color::Reset && !cell.symbol().trim_matches(['▀', '▄', '█', ' ']).is_empty() {
            cell.fg = to(t.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_load_and_zinc_is_the_default() {
        // As the web's accessibility rules measure it.
        let light = |c: Color| {
            let Color::Rgb(r, g, b) = c else { return 0.0 };
            let f = |v: u8| if v < 11 { v as f32 / 3294.6 } else { ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4) };
            0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
        };
        let apart = |a, b| (light(a).max(light(b)) + 0.05) / (light(a).min(light(b)) + 0.05);
        for name in Theme::names(Path::new("")).iter().filter(|n| *n != "terminal") {
            let t = Theme::load(name, Path::new("")).unwrap();
            assert!(apart(t.text, t.surface) >= 4.5, "{name}: text on a selected row {}", apart(t.text, t.surface));
            assert!(apart(t.soft, t.panel) >= 4.5, "{name}: soft text {}", apart(t.soft, t.panel));
            assert!(apart(t.dim, t.panel) >= 3.0, "{name}: dim text {}", apart(t.dim, t.panel));
            for (n, c) in [("accent", t.accent), ("pink", t.pink), ("amber", t.amber), ("green", t.green)] {
                assert!(apart(c, t.panel) >= 3.0, "{name}: {n} {}", apart(c, t.panel));
                assert!(apart(c, t.ink) >= 3.0, "{name}: text on {n} {}", apart(c, t.ink));
            }
        }
        assert_eq!(Theme::load("zinc", Path::new("")).unwrap(), Theme::default());
        assert!(Theme::load(r"..\secret", Path::new("")).is_err());
    }

    #[test]
    fn users_can_add_themes() {
        let t = crate::testutil::TempDir::new();
        std::fs::write(t.path().join("mine.toml"), "pink = '#FF0000'").unwrap();
        let mine = Theme::load("mine", t.path()).unwrap();
        assert_eq!((mine.pink, mine.accent), (Color::Rgb(255, 0, 0), Color::Rgb(255, 0, 0)));
        assert_eq!(mine.clone().personal("#00ff00", "gold").accent, Color::Rgb(0, 255, 0));
        assert_eq!(mine.clone().personal("nonsense", "steel"), mine);
        assert!(Theme::names(t.path()).ends_with(&["mine".to_string()]));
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
        let c: Vec<_> = [t.pink, t.amber, t.green, t.bright, t.bg].iter().map(|c| convert(*c, Depth::C256)).collect();
        for i in 0..c.len() {
            assert!(!c[i + 1..].contains(&c[i]), "{c:?}");
        }
        for name in Theme::names(Path::new("")).iter().filter(|n| *n != "terminal") {
            let t = Theme::load(name, Path::new("")).unwrap();
            // Where a theme uses one colour for two things, so does the terminal.
            let mut c = vec![t.pink, t.amber, t.green, t.violet, t.blue, t.soft, t.surface, t.bg];
            c.sort_by_key(|c| format!("{c:?}"));
            c.dedup();
            let c: Vec<_> = c.iter().map(|c| partner(*c, &t).unwrap()).collect();
            for i in 0..c.len() {
                assert!(!c[i + 1..].contains(&c[i]), "{name}: {c:?}");
            }
        }
    }

    #[test]
    fn no_text_hides_on_its_own_colour() {
        let t = Theme::load("terminal", Path::new("")).unwrap();
        let mut b = Buffer::empty(ratatui::layout::Rect::new(0, 0, 3, 1));
        b.set_string(0, 0, "off", ratatui::style::Style::new().fg(t.faint).bg(t.surface));
        finish(&mut b, &t, Depth::True, false, false);
        assert!(b.content.iter().all(|c| c.fg != c.bg));
    }
}
