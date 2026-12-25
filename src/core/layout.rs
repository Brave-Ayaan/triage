//! Layouts: which panels the Dashboard and X-RAY's right column show, and where. This file has the
//! grid, the files and the rules. `tui/layout.rs` draws them and lets the user move panels.
//!
//! A panel stands on a grid, so one layout fits windows of every size. Where a panel would get less room
//! than it needs, all panels stack in their order instead.

use super::config::Config;
use super::paths::replace_file;
use super::scene;
use ratatui::layout::Rect;
use serde::Deserialize;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Dash,
    /// The right column of X-RAY.
    Side,
}

impl Surface {
    /// Columns and rows of its grid. A step is about two characters wide and one or two lines high.
    pub fn grid(self) -> (u16, u16) {
        match self {
            Surface::Dash => (60, 24),
            Surface::Side => (12, 28),
        }
    }
    fn key(self) -> &'static str {
        match self {
            Surface::Dash => "dashboard",
            Surface::Side => "xray",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Widget {
    Cpu,
    Gpu,
    Ram,
    Disk,
    Network,
    Cores,
    Apps,
    Findings,
    Shortcuts,
    Activity,
    Medi,
    Busiest,
    Traces,
    Power,
    Cost,
    Pulse,
    PartCpu,
    PartGpu,
    PartRam,
    PartDrive,
    PartNet,
    PartBattery,
    PartPower,
    PartFan,
}

pub struct Info {
    pub widget: Widget,
    /// Its name in a layout file.
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// The smallest useful size in characters, and the size a new one gets.
    pub least: (u16, u16),
    want: (u16, u16),
    /// A list, which uses all the room it gets.
    grows: bool,
    /// Where it can stand. A list with a selection belongs to one screen.
    on: &'static [Surface],
}

const BOTH: &[Surface] = &[Surface::Dash, Surface::Side];

pub const WIDGETS: &[Info] = {
    #[allow(clippy::too_many_arguments)]
    const fn w(
        widget: Widget,
        id: &'static str,
        title: &'static str,
        about: &'static str,
        least: (u16, u16),
        want: (u16, u16),
        grows: bool,
        on: &'static [Surface],
    ) -> Info {
        Info { widget, id, title, about, least, want, grows, on }
    }
    const TILE: (u16, u16) = (15, 7);
    const WIDE: (u16, u16) = (23, 10);
    const PART: (u16, u16) = (26, 4);
    const LINE: (u16, u16) = (32, 4);
    &[
        w(Widget::Cpu, "cpu", "CPU", "processor use, speed and temperature", TILE, WIDE, false, BOTH),
        w(Widget::Gpu, "gpu", "GPU", "graphics card use and memory", TILE, WIDE, false, BOTH),
        w(Widget::Ram, "ram", "RAM", "memory in use", TILE, WIDE, false, BOTH),
        w(Widget::Disk, "disk", "DISK", "how busy the drive is, and free space", TILE, WIDE, false, BOTH),
        w(Widget::Network, "network", "NETWORK", "data down and up", TILE, WIDE, false, BOTH),
        w(Widget::Cores, "cores", "PROCESSOR CORES", "one column for every core", (28, 6), (60, 8), false, BOTH),
        w(Widget::Apps, "apps", "APPS", "what every app uses", (52, 7), (76, 14), true, &[Surface::Dash]),
        w(Widget::Findings, "findings", "TOP FINDINGS", "what the last scan found", (24, 5), (38, 6), false, BOTH),
        w(Widget::Shortcuts, "shortcuts", "SHORTCUTS", "the main keys", (24, 5), (38, 8), false, BOTH),
        w(Widget::Activity, "activity", "ACTIVITY", "what Triage did lately", (24, 5), (38, 8), true, BOTH),
        w(Widget::Medi, "medi", "MEDI", "the robot medic, if Settings shows it", (36, 7), (38, 8), false, &[Surface::Dash]),
        w(Widget::Busiest, "busiest", "BUSIEST NOW", "the apps that take most of the PC", (24, 5), (32, 14), true, &[Surface::Side]),
        w(Widget::Traces, "traces", "TRACES", "what the colours on the board mean", (24, 10), (32, 10), false, &[Surface::Side]),
        w(Widget::Power, "power", "POWER", "the watts the PC draws", PART, LINE, false, BOTH),
        w(Widget::Cost, "cost", "ELECTRICITY COST", "per hour, day and month", (30, 5), (32, 5), false, BOTH),
        w(Widget::Pulse, "pulse", "PULSE", "the load as one line", (20, 4), (40, 5), false, BOTH),
        w(Widget::PartCpu, "xray-cpu", "X-RAY: CPU", "the processor in one line", PART, LINE, false, BOTH),
        w(Widget::PartGpu, "xray-gpu", "X-RAY: GPU", "the graphics chip in one line", PART, LINE, false, BOTH),
        w(Widget::PartRam, "xray-ram", "X-RAY: RAM", "the memory in one line", PART, LINE, false, BOTH),
        w(Widget::PartDrive, "xray-drive", "X-RAY: DRIVE", "the drive in one line", PART, LINE, false, BOTH),
        w(Widget::PartNet, "xray-net", "X-RAY: NETWORK", "speeds and connections", PART, LINE, false, BOTH),
        w(Widget::PartBattery, "xray-battery", "X-RAY: BATTERY", "charge and watts", PART, LINE, false, BOTH),
        w(Widget::PartPower, "xray-power", "X-RAY: POWER", "the watts the processor gets", PART, LINE, false, BOTH),
        w(Widget::PartFan, "xray-fan", "X-RAY: FAN", "fan speed and the hottest part", PART, LINE, false, BOTH),
    ]
};

impl Widget {
    pub fn info(self) -> &'static Info {
        // The table is in the order of the enum; a test looks at that.
        &WIDGETS[self as usize]
    }
    pub fn fits(self, r: Rect) -> bool {
        let (w, h) = self.info().least;
        r.width >= w && r.height >= h
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Panel {
    pub show: Widget,
    /// In steps of the grid.
    pub at: Rect,
}

/// `None` for a screen that stays as it comes.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Layout {
    pub dash: Option<Vec<Panel>>,
    pub side: Option<Vec<Panel>>,
}

impl Layout {
    pub fn list(&self, s: Surface) -> Option<&Vec<Panel>> {
        match s {
            Surface::Dash => self.dash.as_ref(),
            Surface::Side => self.side.as_ref(),
        }
    }
    pub fn set(&mut self, s: Surface, v: Vec<Panel>) {
        match s {
            Surface::Dash => self.dash = Some(v),
            Surface::Side => self.side = Some(v),
        }
    }
}

// ------------------------------------------------------------------- the grid

/// Panels next to each other have one free column between them.
const GAP: u16 = 1;

/// The place of some steps of the grid on the screen.
pub fn to_screen(area: Rect, s: Surface, c: Rect) -> Rect {
    let (cols, rows) = s.grid();
    let at = |n: u16, room: u16, of: u16| ((n as u32 * room as u32 + of as u32 / 2) / of as u32) as u16;
    let (x, right) = (at(c.x, area.width + GAP, cols), at(c.right(), area.width + GAP, cols));
    let (y, bottom) = (at(c.y, area.height, rows), at(c.bottom(), area.height, rows));
    Rect::new(area.x + x, area.y + y, (right - x).saturating_sub(GAP), bottom - y)
}

/// The steps nearest to a place on the screen. Panels that do not overlap there do not overlap here.
pub fn to_grid(area: Rect, s: Surface, r: Rect) -> Rect {
    let (cols, rows) = s.grid();
    let at = |n: u16, room: u16, of: u16| ((n as u32 * of as u32 + room as u32 / 2) / room.max(1) as u32).min(of as u32) as u16;
    let (x, right) = (at(r.x - area.x, area.width + GAP, cols), at(r.right() + GAP - area.x, area.width + GAP, cols));
    let (y, bottom) = (at(r.y - area.y, area.height, rows), at(r.bottom() - area.y, area.height, rows));
    Rect::new(x, y, right - x, bottom - y)
}

/// Panels on the screen, listed from top to bottom, as a layout. Rounding to steps can cost a panel a line
/// that it needs; it takes that from the panels below. One that has no room left then is dropped.
pub fn from_screen(shown: Vec<(Widget, Rect)>, s: Surface, area: Rect) -> Vec<Panel> {
    let mut v: Vec<Panel> = shown.into_iter().map(|(show, r)| Panel { show, at: to_grid(area, s, r) }).collect();
    for i in 0..v.len() {
        while !v[i].show.fits(to_screen(area, s, v[i].at)) && v[i].at.bottom() < s.grid().1 {
            v[i].at.height += 1;
            while let Some(k) = collision(&v, i) {
                (v[k].at.y, v[k].at.height) = (v[k].at.y + 1, v[k].at.height.saturating_sub(1));
            }
        }
    }
    v.retain(|p| p.show.fits(to_screen(area, s, p.at)));
    v
}

/// The first other panel that a panel lies on.
pub fn collision(list: &[Panel], i: usize) -> Option<usize> {
    (0..list.len()).find(|k| *k != i && list[*k].at.intersects(list[i].at))
}

/// Whether every panel gets the room it needs in this area.
pub fn all_fit(list: &[Panel], s: Surface, area: Rect) -> bool {
    list.iter().all(|p| p.show.fits(to_screen(area, s, p.at)))
}

/// A free place for a new panel: the size it wants, or else the smallest it can have.
pub fn free_place(list: &[Panel], show: Widget, s: Surface, area: Rect) -> Option<Rect> {
    let (cols, rows) = s.grid();
    let steps = |(w, h): (u16, u16)| {
        let w = ((w + GAP) * cols).div_ceil(area.width + GAP).clamp(1, cols);
        (w, (h * rows).div_ceil(area.height.max(1)).clamp(1, rows))
    };
    let (want, least) = (steps(show.info().want), steps(show.info().least));
    // A place between two steps can cost a character, so one step more is tried last.
    let sizes = [want, least, ((least.0 + 1).min(cols), (least.1 + 1).min(rows))];
    sizes.into_iter().find_map(|(w, h)| {
        let all = (0..=rows - h).flat_map(|y| (0..=cols - w).map(move |x| Rect::new(x, y, w, h)));
        let mut free = all.filter(|c| !list.iter().any(|p| p.at.intersects(*c)));
        free.find(|c| show.fits(to_screen(area, s, *c)))
    })
}

/// Where the panels go in this area.
pub struct Placed {
    pub at: Vec<(Widget, Rect)>,
    /// They stand as the layout says, not stacked.
    pub grid: bool,
    /// So many found no room.
    pub hidden: usize,
}

pub fn place(list: &[Panel], s: Surface, area: Rect) -> Placed {
    if all_fit(list, s, area) {
        return Placed { at: list.iter().map(|p| (p.show, to_screen(area, s, p.at))).collect(), grid: true, hidden: 0 };
    }
    stack(list, area)
}

/// The panels in their order: small ones next to each other while they fit, a list always by itself.
fn stack(list: &[Panel], area: Rect) -> Placed {
    let gap = (area.width >= 100) as u16;
    // Panels of one row, and the height it needs.
    let mut rows: Vec<(Vec<Widget>, u16)> = Vec::new();
    for w in list.iter().map(|p| p.show).filter(|w| w.info().least.0 <= area.width) {
        let i = w.info();
        let room = |r: &[Widget]| r.iter().map(|w| w.info().least.0 + gap).sum::<u16>() + i.least.0 <= area.width;
        match rows.last_mut().filter(|r| !i.grows && !r.0[0].info().grows && room(&r.0)) {
            Some(r) => (_, r.1) = (r.0.push(w), r.1.max(i.least.1)),
            None => rows.push((vec![w], i.least.1)),
        }
    }
    let mut left = area.height;
    rows.retain(|r| {
        let fits = r.1 <= left;
        left -= if fits { r.1 } else { 0 };
        fits
    });
    // What is left goes to the lists, or to all when there is none.
    let lists = rows.iter().filter(|r| r.0[0].info().grows).count();
    let share = |i: u16, of: usize| left / of as u16 + (i < left % of as u16) as u16;
    let (mut at, mut y, mut nth) = (Vec::new(), area.y, 0);
    let all = rows.len();
    for (row, h) in &rows {
        let mut h = *h;
        if lists == 0 || row[0].info().grows {
            h += share(nth, if lists == 0 { all } else { lists });
            nth += 1;
        }
        let n = row.len() as u16;
        let free = area.width - row.iter().map(|w| w.info().least.0).sum::<u16>() - gap * (n - 1);
        let mut x = area.x;
        for (i, w) in row.iter().enumerate() {
            let width = w.info().least.0 + free / n + ((i as u16) < free % n) as u16;
            at.push((*w, Rect::new(x, y, width, h)));
            x += width + gap;
        }
        y += h;
    }
    Placed { hidden: list.len() - at.len(), at, grid: false }
}

// ------------------------------------------------------------------ the files

pub const DEFAULT: &str = "default";
const SHIPPED: [(&str, &str); 2] = [("minimal", include_str!("layouts/minimal.toml")), ("gamer", include_str!("layouts/gamer.toml"))];
/// Far more than any layout needs. A file is read at once, so a huge one must not be.
const MOST: u64 = 64 * 1024;

pub fn is_shipped(name: &str) -> bool {
    name == DEFAULT || SHIPPED.iter().any(|s| s.0 == name)
}

/// Whether a name can be a layout of the user's. It becomes a file name, so it holds no path and is none
/// of the names Windows keeps for devices.
pub fn good_name(name: &str) -> bool {
    let port = |p: &str| name.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    let device = matches!(name, "con" | "prn" | "aux" | "nul") || port("com") || port("lpt");
    scene::good_name(name) && !device
}

/// The shipped names, then the user's own.
pub fn names(folder: &Path) -> Vec<String> {
    let mut own: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(String::from))
        .filter(|n| good_name(n) && !is_shipped(n))
        .collect();
    own.sort();
    [DEFAULT].into_iter().chain(SHIPPED.iter().map(|s| s.0)).map(String::from).chain(own).collect()
}

pub fn load(name: &str, folder: &Path) -> Result<Layout, String> {
    if name == DEFAULT {
        return Ok(Layout::default());
    }
    if let Some(s) = SHIPPED.iter().find(|s| s.0 == name) {
        return parse(s.1);
    }
    if !good_name(name) {
        return Err(format!("{:?} is not a name for a layout", short(name)));
    }
    let bad = |e: String| format!("the layout {name} cannot be used: {e}");
    let f = std::fs::File::open(folder.join(format!("{name}.toml"))).map_err(|_| format!("there is no layout called {name}"))?;
    let mut text = String::new();
    f.take(MOST + 1).read_to_string(&mut text).map_err(|e| bad(e.to_string()))?;
    if text.len() as u64 > MOST {
        return Err(bad("the file is too large".into()));
    }
    parse(&text).map_err(bad)
}

/// The layout from the settings. A broken one never stops the start: the usual screens and what is wrong.
pub fn chosen(cfg: &Config, folder: &Path) -> (Layout, Option<String>) {
    match load(&cfg.dash.layout, folder) {
        Ok(l) => (l, None),
        Err(e) => (Layout::default(), Some(format!("The Default layout is shown, because {e}"))),
    }
}

pub fn save(name: &str, l: &Layout, folder: &Path) -> Result<(), String> {
    if !good_name(name) || is_shipped(name) {
        return Err("Use up to 16 small letters, digits or -, and no name of a shipped layout".into());
    }
    std::fs::create_dir_all(folder)
        .and_then(|_| replace_file(&folder.join(format!("{name}.toml")), write(l)))
        .map_err(|e| format!("could not save the layout: {e}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    dashboard: Option<Vec<Line>>,
    xray: Option<Vec<Line>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    show: String,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

/// A text from a file, fit for one line on the screen.
fn short(s: &str) -> String {
    s.chars().take(80).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

pub fn parse(text: &str) -> Result<Layout, String> {
    let f: File = toml::from_str(text).map_err(|e| short(e.message()))?;
    let read = |s: Surface, v: Option<Vec<Line>>| v.map(|v| panels(s, v).map_err(|e| format!("{}: {e}", s.key()))).transpose();
    Ok(Layout { dash: read(Surface::Dash, f.dashboard)?, side: read(Surface::Side, f.xray)? })
}

fn panels(s: Surface, v: Vec<Line>) -> Result<Vec<Panel>, String> {
    let (cols, rows) = s.grid();
    let mut out: Vec<Panel> = Vec::new();
    for l in v {
        let Some(i) = WIDGETS.iter().find(|i| i.id == l.show) else {
            return Err(format!("there is no panel called {:?}", short(&l.show)));
        };
        if !i.on.contains(&s) {
            return Err(format!("{} cannot stand here", i.id));
        }
        // Compared one by one, because a sum of two large numbers would not fit.
        if l.w == 0 || l.h == 0 || l.x >= cols || l.y >= rows || l.w > cols - l.x || l.h > rows - l.y {
            return Err(format!("{} is outside the {cols} × {rows} steps", i.id));
        }
        if out.iter().any(|p| p.show == i.widget) {
            return Err(format!("{} is there twice", i.id));
        }
        out.push(Panel { show: i.widget, at: Rect::new(l.x, l.y, l.w, l.h) });
        if let Some(k) = collision(&out, out.len() - 1) {
            return Err(format!("{} and {} overlap", out[k].show.info().id, i.id));
        }
    }
    Ok(out)
}

pub fn write(l: &Layout) -> String {
    let mut out = String::from(
        "# A layout of Triage. Press e on the Dashboard or X-RAY to change it with keys or the mouse.\n\
         # x and y are the place, w and h the size, in steps: the Dashboard has 60 × 24, X-RAY's right column 12 × 28.\n\
         # In a window that is too small, the panels stack in the order of this file.\n",
    );
    for s in BOTH {
        let Some(v) = l.list(*s) else { continue };
        out += &format!("\n{} = [\n", s.key());
        for Panel { show, at } in v {
            let id = format!("\"{}\",", show.info().id);
            out += &format!("  {{ show = {id:15} x = {:2}, y = {:2}, w = {:2}, h = {:2} }},\n", at.x, at.y, at.width, at.height);
        }
        out += "]\n";
    }
    out
}

/// The widgets that can still be added here.
pub fn addable(list: &[Panel], s: Surface) -> Vec<&'static Info> {
    WIDGETS.iter().filter(|i| i.on.contains(&s) && !list.iter().any(|p| p.show == i.widget)).collect()
}

/// "4 panels on the Dashboard, 2 on X-RAY".
pub fn words(l: &Layout) -> String {
    let n = |v: &Option<Vec<Panel>>| v.as_ref().map(|v| super::fmt::count(v.len() as u64, "panel"));
    match (n(&l.dash), n(&l.side)) {
        (None, None) => "both screens as they come".into(),
        (Some(d), None) => format!("{d} on the Dashboard"),
        (None, Some(x)) => format!("{x} on X-RAY"),
        (Some(d), Some(x)) => format!("{d} on the Dashboard, {x} on X-RAY"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn dash(text: &str) -> Result<Layout, String> {
        parse(&format!("dashboard = [{text}]"))
    }

    #[test]
    fn the_table_is_in_order() {
        for (n, i) in WIDGETS.iter().enumerate() {
            assert_eq!(i.widget as usize, n, "{}", i.id);
            assert!(i.want.0 >= i.least.0 && i.want.1 >= i.least.1 && !i.on.is_empty(), "{}", i.id);
            assert!(WIDGETS[n + 1..].iter().all(|o| o.id != i.id));
            // It can always stand alone in the smallest window where panels are arranged.
            let area = Rect::new(0, 0, 98, 26);
            assert!(!i.on.contains(&Surface::Dash) || free_place(&[], i.widget, Surface::Dash, area).is_some(), "{}", i.id);
            let area = Rect::new(0, 0, 32, 28);
            assert!(!i.on.contains(&Surface::Side) || free_place(&[], i.widget, Surface::Side, area).is_some(), "{}", i.id);
        }
    }

    #[test]
    fn a_file_is_read_and_written() {
        let l = dash("{ show = 'cpu', x = 0, y = 0, w = 20, h = 8 }, { show = 'apps', x = 0, y = 8, w = 60, h = 16 }").unwrap();
        assert_eq!(l.dash.as_ref().unwrap()[1], Panel { show: Widget::Apps, at: Rect::new(0, 8, 60, 16) });
        assert!(l.side.is_none(), "what is not there stays as it comes");
        assert_eq!(parse(&write(&l)).unwrap(), l);
        assert_eq!(parse("").unwrap(), Layout::default());
        for (name, _) in SHIPPED {
            let l = load(name, Path::new("nowhere")).unwrap();
            assert_eq!(parse(&write(&l)).unwrap(), l, "{name}");
            assert!(good_name(name) && l.dash.is_some() && l.side.is_some());
        }
        assert_eq!(load(DEFAULT, Path::new("nowhere")).unwrap(), Layout::default());
    }

    #[test]
    fn bad_files_are_refused() {
        let one = |s: &str| dash(&format!("{{ show = 'cpu', {s} }}")).unwrap_err();
        for s in [
            "x = 0, y = 0, w = 0, h = 1",
            "x = 60, y = 0, w = 1, h = 1",
            "x = 0, y = 24, w = 1, h = 1",
            "x = 1, y = 0, w = 60, h = 1",
            "x = 1, y = 1, w = 65535, h = 65535",
            "x = 65535, y = 0, w = 1, h = 1",
        ] {
            assert!(one(s).contains("outside"), "{s}: {}", one(s));
        }
        for s in
            ["x = -1, y = 0, w = 1, h = 1", "x = 70000, y = 0, w = 1, h = 1", "x = 0, y = 0, w = 1", "x = 0, y = 0, w = 1, h = 1, z = 1"]
        {
            one(s);
        }
        let two = |a: &str, b: &str| {
            dash(&format!("{{ show = '{a}', x = 0, y = 0, w = 9, h = 9 }}, {{ show = '{b}', x = 8, y = 8, w = 9, h = 9 }}")).unwrap_err()
        };
        assert_eq!(two("cpu", "ram"), "dashboard: cpu and ram overlap");
        assert!(two("cpu", "cpu").contains("twice") && two("cpu", "busiest").contains("cannot stand here"));
        // A name from a file cannot send commands to the terminal.
        let e = dash("{ show = \"\\u001b[2J\", x = 0, y = 0, w = 1, h = 1 }").unwrap_err();
        assert!(e.contains("no panel") && !e.contains('\u{1b}'));
        let e = parse("\"\\u001b[2J\" = 1").unwrap_err();
        assert!(!e.contains(char::is_control), "{e:?}");
        assert!(parse("dashboard = [").is_err() && parse("dashboard = 5").is_err() && parse("other = []").is_err());
    }

    #[test]
    fn a_name_stays_in_the_folder() {
        for n in
            ["", "..", "../x", r"..\x", r"C:\x", "a/b", "a.b", "A", "con", "nul", "com1", "lpt9", "-x", "off", "a b", "seventeen-letters"]
        {
            assert!(!good_name(n), "{n}");
            assert!(save(n, &Layout::default(), Path::new("nowhere")).is_err() && load(n, Path::new("nowhere")).is_err());
        }
        assert!(["work", "a-1", "com", "com10", "console"].iter().all(|n| good_name(n)));
        let t = TempDir::new();
        let dir = t.path().join("layouts");
        assert_eq!(names(&dir), ["default", "minimal", "gamer"], "no folder yet");
        assert!(save("minimal", &Layout::default(), &dir).is_err());
        save("work", &load("gamer", &dir).unwrap(), &dir).unwrap();
        for f in ["Big One.toml", "gamer.toml", "note.txt", "nul.x.toml"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        assert_eq!(names(&dir), ["default", "minimal", "gamer", "work"]);
        assert_eq!(load("work", &dir), load("gamer", &dir));
        std::fs::write(dir.join("huge.toml"), " ".repeat(MOST as usize + 1)).unwrap();
        assert!(load("huge", &dir).unwrap_err().contains("too large"));
        std::fs::write(dir.join("bytes.toml"), [0xff, 0xfe]).unwrap();
        let mut cfg = Config::default();
        for n in ["huge", "bytes", "gone", "../../x"] {
            cfg.dash.layout = n.into();
            let (l, e) = chosen(&cfg, &dir);
            assert!(l == Layout::default() && e.is_some(), "{n}");
        }
    }

    #[test]
    fn the_grid_keeps_panels_apart() {
        let s = Surface::Dash;
        for (w, h) in [(98, 26), (118, 32), (131, 37), (198, 46), (300, 90)] {
            let area = Rect::new(1, 3, w, h);
            assert_eq!(to_screen(area, s, Rect::new(0, 0, 60, 24)), area);
            let (a, b) = (to_screen(area, s, Rect::new(7, 0, 13, 9)), to_screen(area, s, Rect::new(20, 9, 40, 15)));
            assert_eq!((a.right() + GAP, a.bottom()), (b.x, b.y), "neighbours touch, with one column between");
            assert_eq!((b.right(), b.bottom()), (area.right(), area.bottom()));
            for c in [Rect::new(7, 3, 13, 9), Rect::new(0, 0, 60, 24), Rect::new(59, 23, 1, 1)] {
                assert_eq!(to_grid(area, s, to_screen(area, s, c)), c, "{w} {h}");
            }
        }
    }

    #[test]
    fn new_panels_go_to_free_places() {
        let (s, area) = (Surface::Dash, Rect::new(1, 3, 118, 32));
        let mut list = vec![Panel { show: Widget::Apps, at: Rect::new(0, 0, 60, 16) }];
        let at = free_place(&list, Widget::Cores, s, area).unwrap();
        list.push(Panel { show: Widget::Cores, at });
        assert!(at.y >= 16 && collision(&list, 1).is_none() && all_fit(&list, s, area));
        // Until there is no more room.
        let mut n = 0;
        while let Some((i, at)) = addable(&list, s).iter().find_map(|i| Some((i.widget, free_place(&list, i.widget, s, area)?))) {
            list.push(Panel { show: i, at });
            assert!(collision(&list, list.len() - 1).is_none() && all_fit(&list, s, area));
            n += 1;
        }
        assert!(n >= 2, "{n}");
        list[0].at.height = 17;
        assert!(collision(&list, 0).is_some());
        assert!(addable(&list, s).iter().all(|i| i.widget != Widget::Apps && i.widget != Widget::Busiest));
    }

    #[test]
    fn small_windows_stack_in_order() {
        let p = |show, x, y, w, h| Panel { show, at: Rect::new(x, y, w, h) };
        use Widget::*;
        let list = [p(Ram, 0, 0, 20, 8), p(Cpu, 20, 0, 20, 8), p(Apps, 0, 8, 40, 16), p(Findings, 40, 0, 20, 12), p(Cost, 40, 12, 20, 12)];
        let big = place(&list, Surface::Dash, Rect::new(0, 0, 160, 50));
        assert!(big.grid && big.hidden == 0);
        let area = Rect::new(0, 2, 78, 21);
        let small = place(&list, Surface::Dash, area);
        assert!(!small.grid);
        let order: Vec<Widget> = small.at.iter().map(|a| a.0).collect();
        assert_eq!((order, small.hidden), (vec![Ram, Cpu, Apps, Findings, Cost], 0));
        // The two tiles share a row, the list has one of its own and all the room that is left.
        assert_eq!(small.at[0].1, Rect::new(0, 2, 39, 7));
        assert_eq!((small.at[1].1, small.at[2].1), (Rect::new(39, 2, 39, 7), Rect::new(0, 9, 78, 9)));
        assert_eq!(small.at[4].1.bottom(), area.bottom());
        // Whatever the size: inside, apart, and never less than a panel needs.
        for (w, h) in (0..200).step_by(7).flat_map(|w| (0..60).step_by(5).map(move |h| (w, h))) {
            let area = Rect::new(3, 1, w, h);
            let v = place(&list, Surface::Dash, area);
            assert_eq!(v.at.len() + v.hidden, 5);
            for (i, (k, r)) in v.at.iter().enumerate() {
                assert!(k.fits(*r) && area.union(*r) == area && v.at[..i].iter().all(|o| !o.1.intersects(*r)), "{w} {h} {r:?}");
            }
        }
    }
}
