//! The widgets on the desktop: what there is, and how the user wants each of them.

use super::config::Config;
use toml::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gadget {
    Medi,
    Cpu,
    Gpu,
    Ram,
    Vram,
    Cores,
    Temps,
    Disk,
    Storage,
    Network,
    Power,
    Programs,
    Watcher,
    Alerts,
    Clock,
}

pub struct Info {
    pub gadget: Gadget,
    /// The name in the settings file and on the command line.
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// The first one is the default.
    pub looks: &'static [&'static str],
    /// Shown until the user says otherwise.
    pub on: bool,
}

const METER: &[&str] = &["graph", "bar", "number"];
const LIST: &[&str] = &["short", "long"];

pub const ALL: [Info; 15] = {
    const fn g(
        gadget: Gadget,
        id: &'static str,
        title: &'static str,
        about: &'static str,
        looks: &'static [&'static str],
        on: bool,
    ) -> Info {
        Info { gadget, id, title, about, looks, on }
    }
    [
        g(Gadget::Medi, "medi", "MEDI", "the robot. Calm only blinks", &["calm", "lively", "still"], true),
        g(Gadget::Cpu, "cpu", "CPU", "processor use, speed and heat", METER, true),
        g(Gadget::Gpu, "gpu", "GPU", "graphics use and heat", METER, true),
        g(Gadget::Ram, "ram", "RAM", "memory in use", METER, true),
        g(Gadget::Vram, "vram", "GPU MEMORY", "the graphics card's own memory", METER, false),
        g(Gadget::Cores, "cores", "CORES", "one column for every core", &["columns"], false),
        g(Gadget::Temps, "temps", "HEAT", "PC, graphics card and drive", &["bars", "list"], false),
        g(Gadget::Disk, "disk", "DISK", "how busy the drives are", METER, false),
        g(Gadget::Storage, "storage", "STORAGE", "free space on every drive", &["bars", "list"], false),
        g(Gadget::Network, "network", "NETWORK", "data down and up", &["graph", "number"], false),
        g(Gadget::Power, "power", "POWER", "battery and watts", &["bar", "number"], false),
        g(Gadget::Programs, "programs", "BUSIEST", "the programs that use most", LIST, true),
        g(Gadget::Watcher, "watcher", "WATCHER", "what the watcher looks for", &["list", "short"], true),
        g(Gadget::Alerts, "alerts", "ALERTS", "what the watcher found lately", LIST, false),
        g(Gadget::Clock, "clock", "CLOCK", "time, date, and how long the PC is on", &["big", "small"], false),
    ]
};

pub const SIZES: [(&str, f32); 4] = [("small", 0.85), ("normal", 1.0), ("large", 1.3), ("huge", 1.7)];
/// "load" is green, amber or red, by how busy it is.
pub const COLORS: [&str; 8] = ["load", "theme", "pink", "amber", "green", "violet", "blue", "white"];
/// How much of the wallpaper a widget hides. Never quite nothing, or the mouse would fall through.
pub const BACKS: [(&str, u8); 4] = [("solid", 255), ("glass", 222), ("clear", 120), ("none", 1)];
pub const SECONDS: [u32; 4] = [1, 2, 5, 10];

/// One thing about a widget the user can choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opt {
    Look,
    Size,
    Color,
    Back,
}

impl Opt {
    pub fn key(self) -> &'static str {
        ["look", "size", "color", "background"][self as usize]
    }

    fn list(self, g: Option<Gadget>) -> Vec<&'static str> {
        match self {
            Opt::Look => g.map_or(vec![], |g| g.info().looks.to_vec()),
            Opt::Size => SIZES.iter().map(|s| s.0).collect(),
            Opt::Color => COLORS.to_vec(),
            Opt::Back => BACKS.iter().map(|b| b.0).collect(),
        }
    }
}

impl Gadget {
    pub fn info(self) -> &'static Info {
        &ALL[self as usize]
    }
    pub fn find(id: &str) -> Option<Gadget> {
        ALL.iter().find(|i| i.id == id).map(|i| i.gadget)
    }
    /// Its part of the settings file.
    pub fn section(self) -> String {
        format!("widgets.{}", self.info().id)
    }
    /// The user wants it, if widgets are on at all.
    pub fn wanted(self, cfg: &Config) -> bool {
        cfg.widgets.get(self.info().id).and_then(|o| o.on).unwrap_or(self.info().on)
    }
}

/// What is on the desktop now.
pub fn shown(cfg: &Config) -> Vec<Gadget> {
    ALL.iter().map(|i| i.gadget).filter(|g| cfg.widget.on && g.wanted(cfg)).collect()
}

/// The user's own word, or nothing when it is missing or means nothing.
fn own(cfg: &Config, g: Option<Gadget>, o: Opt) -> Option<&'static str> {
    let w = &cfg.widget;
    let said = match (g, o) {
        (Some(g), _) => {
            let x = cfg.widgets.get(g.info().id)?;
            [&x.look, &x.size, &x.color, &x.background][o as usize]
        }
        (None, Opt::Look) => return None,
        (None, Opt::Size) => &w.size,
        (None, Opt::Color) => &w.color,
        (None, Opt::Back) => &w.background,
    };
    o.list(g).into_iter().find(|x| x == said)
}

/// What counts for a widget, or for all of them: its own word, the one for all, the default.
pub fn choice(cfg: &Config, g: Option<Gadget>, o: Opt) -> &'static str {
    let usual = ["", "normal", "load", "glass"][o as usize];
    let first = || g.filter(|_| o == Opt::Look).map(|g| g.info().looks[0]);
    own(cfg, g, o).or_else(first).or_else(|| own(cfg, None, o)).unwrap_or(usual)
}

/// Whether a widget goes with the choice for all of them.
pub fn follows(cfg: &Config, g: Option<Gadget>, o: Opt) -> bool {
    g.is_some() && o != Opt::Look && own(cfg, g, o).is_none()
}

/// The next choice. Behind the last one a widget goes with all the others again.
pub fn next(cfg: &Config, g: Option<Gadget>, o: Opt) -> &'static str {
    let mut list = o.list(g);
    let at = if g.is_some() && o != Opt::Look {
        list.insert(0, "");
        own(cfg, g, o).unwrap_or("")
    } else {
        choice(cfg, g, o)
    };
    list[(list.iter().position(|x| *x == at).map_or(0, |i| i + 1)) % list.len()]
}

pub fn scale(cfg: &Config, g: Gadget) -> f32 {
    let s = choice(cfg, Some(g), Opt::Size);
    SIZES.iter().find(|x| x.0 == s).map_or(1.0, |x| x.1)
}

pub fn back(cfg: &Config, g: Gadget) -> u8 {
    let s = choice(cfg, Some(g), Opt::Back);
    BACKS.iter().find(|x| x.0 == s).map_or(255, |x| x.1)
}

/// The names below `[widgets]` that mean nothing.
pub fn unknown(widgets: &toml::Table) -> Vec<String> {
    let mut out = vec![];
    for (id, w) in widgets {
        let (Some(g), Some(w)) = (Gadget::find(id), w.as_table()) else {
            out.push(format!("widgets.{id}"));
            continue;
        };
        let good = |k: &str, v: &Value| match k {
            "on" => v.is_bool(),
            _ => {
                let o = [Opt::Look, Opt::Size, Opt::Color, Opt::Back].into_iter().find(|o| o.key() == k);
                o.is_some_and(|o| v.as_str().is_some_and(|v| v.is_empty() || o.list(Some(g)).contains(&v)))
            }
        };
        out.extend(w.iter().filter(|(k, v)| !good(k, v)).map(|(k, _)| format!("widgets.{id}.{k}")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::layered;

    #[test]
    fn a_widget_goes_with_all_until_it_has_its_own_word() {
        assert!(ALL.iter().enumerate().all(|(n, i)| i.gadget as usize == n && !i.looks.is_empty()));
        assert!(shown(&Config::default()).is_empty(), "off until the user turns them on");
        let c = layered(&[
            "[widget]\non = true\nsize = 'large'\n[widgets.cpu]\non = false\nsize = 'huge'\nlook = 'nonsense'\n[widgets.clock]\non = true",
        ])
        .unwrap();
        let on = shown(&c);
        assert!(!on.contains(&Gadget::Cpu) && on.contains(&Gadget::Clock) && on.contains(&Gadget::Gpu));
        assert_eq!((scale(&c, Gadget::Cpu), scale(&c, Gadget::Gpu)), (1.7, 1.3));
        assert_eq!(choice(&c, Some(Gadget::Cpu), Opt::Look), "graph");
        assert!(follows(&c, Some(Gadget::Gpu), Opt::Size) && !follows(&c, Some(Gadget::Cpu), Opt::Size));
        // Round and round: its own sizes, then the one for all again.
        assert_eq!((next(&c, Some(Gadget::Cpu), Opt::Size), next(&c, Some(Gadget::Gpu), Opt::Size)), ("", "small"));
        assert_eq!((next(&c, None, Opt::Size), next(&c, None, Opt::Back)), ("huge", "clear"));
        assert_eq!(next(&c, Some(Gadget::Cpu), Opt::Look), "bar");
        let t = "[cpu]\non = 1\nlook = 'bar'\nsize = ''\n[gpu]\ncolour = 'pink'\n[toaster]\non = true".parse().unwrap();
        assert_eq!(unknown(&t), ["widgets.cpu.on", "widgets.gpu.colour", "widgets.toaster"]);
    }
}
