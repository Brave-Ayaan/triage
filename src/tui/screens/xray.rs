//! X-RAY: what every part of the PC does right now. This file has the state, the maths, the list for
//! small windows and the close-up of one part. `board.rs` draws the board.

use super::dashboard::{gb, icon, speed};
use super::{board, xray3d};
use super::{facts, split};
use crate::checks::gpu::vram_pressure::spills;
use crate::core::energy;
use crate::core::fmt::{dec, size};
use crate::core::prelude::short_name;
use crate::core::sampler::{AppRow, Board, Sample, part_of_windows};
use crate::core::snapshot::{GB, Hold, MB, SysSample};
use crate::tui::app::{App, XRAY};
use crate::tui::fx::mix;
use crate::tui::pixel;
use crate::tui::theme::Theme;
use crate::tui::ui::{Hit, Ui, bold, cut, fg, squeeze, width, window, wrap};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Cpu,
    Gpu,
    Ram,
    Drive,
    Net,
    Battery,
    Vrm,
    Fan,
}

impl Part {
    pub const ALL: [Part; 8] = [Part::Cpu, Part::Gpu, Part::Ram, Part::Drive, Part::Net, Part::Battery, Part::Vrm, Part::Fan];
}

/// Everything on the board moves this often: 30 pictures a second.
const STEP: u64 = 33;
/// How long an outline takes to light up.
pub const GLOW: u64 = 170;
/// Seconds of history for the close-ups.
const PAST: usize = 120;

/// A position that moves on by itself, in cells. A new speed never makes it jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flow {
    from: f32,
    at: u64,
    pub speed: f32,
}

impl Flow {
    pub fn set(&mut self, speed: f32, now: u64) {
        *self = Flow { from: self.pos(now), at: now, speed };
    }
    pub fn pos(&self, now: u64) -> f32 {
        self.from + self.speed * now.saturating_sub(self.at) as f32 / 1000.0
    }
    /// When it is a visible bit further.
    fn next(&self, now: u64) -> Option<u64> {
        (self.speed > 0.0).then(|| (now + 1).next_multiple_of(STEP))
    }
}

/// What travels along the traces of the board.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trace {
    Battery,
    Charger,
    Memory,
    Pcie,
    Storage,
    Network,
}

#[derive(Default)]
pub struct State {
    /// The part with the bright outline.
    pub part: Option<Part>,
    pub zoom: bool,
    /// Every part in the colour of its temperature.
    pub hot: bool,
    /// Which graphics chip is shown.
    pub gpu: usize,
    /// When the user paused.
    pub paused: Option<u64>,
    pub board: Option<Board>,
    /// Use of each logical processor in percent, newest last.
    pub heat: VecDeque<Vec<u8>>,
    /// Bytes a second down and up, newest last.
    pub net: VecDeque<(f32, f32)>,
    /// Smoothed impact by app, and the names in that order.
    score: HashMap<String, f32>,
    pub order: Vec<String>,
    flows: [Flow; 6],
    pub fan: Flow,
    /// The 3D view.
    pub solid: xray3d::View,
    /// When the selected app changed.
    pub glow_at: u64,
}

impl State {
    pub fn sample(&mut self, s: &Sample, apps: &[AppRow], total: f32, now: u64) {
        self.board = s.board.clone();
        self.heat.push_back(s.cores.iter().map(|c| *c as u8).collect());
        self.net.push_back((s.down_bps, s.up_bps));
        while self.heat.len() > PAST {
            self.heat.pop_front();
        }
        while self.net.len() > PAST {
            self.net.pop_front();
        }
        // Smoothed, so the list does not change its order with every short burst of work.
        self.score.retain(|n, _| apps.iter().any(|a| a.name == *n));
        for a in apps.iter().filter(|a| a.name != "Memory compression") {
            let new = impact(a, total);
            self.score.entry(a.name.clone()).and_modify(|v| *v += (new - *v) * 0.25).or_insert(new);
        }
        let mut v: Vec<(&String, &f32)> = self.score.iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
        self.order = v.into_iter().take(30).map(|x| x.0.clone()).collect();
        let b = s.board.clone().unwrap_or_default();
        let battery = b.battery.and_then(|p| p.rate_mw).map_or(0.0, |r| r.abs() as f32 / 1000.0);
        let plugged = b.battery.is_none_or(|p| p.plugged);
        let speeds = [
            watt_speed(battery),
            if plugged { b.cpu_w.map_or(0.0, watt_speed) } else { 0.0 },
            load_speed(s.sys.cpu),
            load_speed(s.sys.card),
            byte_speed(s.sys.read_bps + s.sys.write_bps),
            byte_speed(s.down_bps + s.up_bps),
        ];
        self.flows.iter_mut().zip(speeds).for_each(|(f, v)| f.set(v, now));
        self.fan.set(fan_speed(hottest(&s.sys).map(|h| h.1)), now);
    }

    /// The time between was not measured, so the graphs start again.
    pub fn resume(&mut self) {
        self.heat.clear();
        self.net.clear();
    }

    /// Forgets the past, because nothing was read for a while.
    pub fn clear(&mut self) {
        self.heat.clear();
        self.net.clear();
        self.board = None;
    }

    pub fn flow(&self, t: Trace) -> Flow {
        self.flows[t as usize]
    }

    /// The time the picture shows: it stands still while paused.
    pub fn now(&self, now: u64) -> u64 {
        self.paused.unwrap_or(now) / STEP * STEP
    }

    pub fn next_step(&self, now: u64) -> Option<u64> {
        // The picture shows the last step, so the next one is counted from there.
        let now = self.now(now);
        let all = self.flows.iter().chain([&self.fan]);
        all.filter(|_| self.paused.is_none()).filter_map(|f| f.next(now)).min()
    }
}

/// Dots move 1 to 12 cells a second. Data rates span a wide range, so each step is a tenfold.
pub fn byte_speed(bps: f32) -> f32 {
    if bps < 1e3 { 0.0 } else { 1.0 + 11.0 * ((bps / 1e3).log10() / 6.0).min(1.0) }
}
pub fn watt_speed(w: f32) -> f32 {
    if w < 0.1 { 0.0 } else { 1.0 + 11.0 * (w / 120.0).min(1.0) }
}
pub fn load_speed(pct: f32) -> f32 {
    if pct < 0.5 { 0.0 } else { 1.0 + 11.0 * (pct / 100.0).min(1.0) }
}
/// Pictures of the fan a second. Windows does not know the real speed, so it follows the heat.
pub fn fan_speed(temp: Option<f32>) -> f32 {
    temp.map_or(2.0, |t| 1.0 + 11.0 * ((t - 40.0) / 50.0).clamp(0.0, 1.0))
}

/// The hottest part Windows knows the temperature of.
pub fn hottest(s: &SysSample) -> Option<(&'static str, f32)> {
    let v = [("CPU", s.temp_c), ("GPU", s.gpu_temp)];
    v.into_iter().filter_map(|(n, t)| Some((n, t?))).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// How much of the PC an app takes, for the order of the list: processor time counts most, then
/// graphics and disk, then memory, which only hurts once it runs out.
pub fn impact(a: &AppRow, ram_total: f32) -> f32 {
    let disk = (a.disk_bps / (200.0 * MB as f32)).min(1.0) * 100.0;
    let net = (a.net_bps / (12.0 * MB as f32)).min(1.0) * 100.0;
    a.cpu + a.gpu * 0.5 + disk * 0.5 + a.mem as f32 / ram_total * 100.0 * 0.25 + net * 0.1
}

/// The parts an app uses noticeably.
pub fn lights(a: &AppRow) -> Vec<Part> {
    let uses = [
        (Part::Cpu, a.cpu >= 0.5),
        (Part::Gpu, a.gpu >= 0.5 || a.vram.0 >= 256 * MB),
        (Part::Ram, a.mem >= 100 * MB),
        (Part::Drive, a.disk_bps >= 50e3),
        (Part::Net, a.net_bps >= 1e3),
    ];
    uses.into_iter().filter(|u| u.1).map(|u| u.0).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use {
    /// The app with this place among the largest.
    App(usize),
    Others,
    Windows,
    Compressed,
    Cache,
    Free,
    /// Free and cache together, when Windows does not tell them apart.
    Available,
}

/// Where the memory is, adding up to exactly `total`. `chosen` always gets a part of its own.
pub fn ram_map(total: u64, s: &SysSample, b: &Board, apps: &[AppRow], chosen: Option<&str>) -> Vec<(String, u64, Use)> {
    let used = s.mem_used.min(total);
    let mut left = used - s.compressed.min(used);
    let mut take = |n: u64| {
        let n = n.min(left);
        left -= n;
        n
    };
    let mut own: Vec<&AppRow> = apps.iter().filter(|a| !part_of_windows(&a.name) && a.name != "Windows services").collect();
    own.sort_by_key(|a| (Some(a.name.as_str()) != chosen, std::cmp::Reverse(a.mem)));
    let mut out: Vec<(String, u64, Use)> = Vec::new();
    for a in own.iter().take(2 + chosen.is_some() as usize) {
        out.push((a.name.clone(), take(a.mem), Use::App(0)));
    }
    // The largest first, whichever is chosen.
    out.sort_by_key(|x| std::cmp::Reverse(x.1));
    out.iter_mut().enumerate().for_each(|(i, x)| x.2 = Use::App(i));
    let others = own.iter().skip(out.len()).map(|a| a.mem).sum();
    out.push(("other apps".into(), take(others), Use::Others));
    out.push(("Windows".into(), take(u64::MAX), Use::Windows));
    out.push(("compressed".into(), s.compressed.min(used), Use::Compressed));
    let open = total - used;
    match b.free.filter(|_| b.cache.is_some()) {
        Some(f) => {
            out.push(("cache".into(), open - f.min(open), Use::Cache));
            out.push(("free".into(), f.min(open), Use::Free));
        }
        None => out.push(("available".into(), open, Use::Available)),
    }
    out
}

pub fn use_color(t: &Theme, u: Use) -> Color {
    match u {
        Use::App(0) => t.pink,
        Use::App(1) => t.amber,
        Use::App(_) => t.green,
        Use::Others => t.violet,
        Use::Windows => t.soft,
        Use::Compressed => t.blue,
        Use::Cache => t.faint,
        Use::Free | Use::Available => t.border,
    }
}

/// The colour of a part by its load, in six steps from dark to hot.
pub fn heat(t: &Theme, pct: f32) -> Color {
    match pct {
        ..12.0 => t.surface,
        ..30.0 => t.border,
        ..50.0 => t.faint,
        ..70.0 => t.soft,
        ..80.0 => t.amber,
        _ => t.pink,
    }
}

/// The temperature of a part, and how much of its usual range that is, from 0 to 100. Only four parts
/// have a sensor Windows can read, and not on every PC.
pub fn warm(a: &App, p: Part) -> Option<(f32, f32)> {
    let (b, s) = (a.xray.board.as_ref()?, a.live.back()?);
    // What is normal differs: a battery suffers at temperatures that a processor never notices.
    let (c, low, high) = match p {
        Part::Cpu => (s.temp_c?, 30.0, 95.0),
        Part::Gpu => (sensors(a).0?, 30.0, 90.0),
        Part::Drive => (b.drive_c?, 25.0, 80.0),
        Part::Battery => (b.battery_c?, 20.0, 50.0),
        _ => return None,
    };
    Some((c, ((c - low) / (high - low) * 100.0).clamp(0.0, 100.0)))
}

/// One core as it is drawn: its load, and its logical processors.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub load: f32,
    pub ids: Vec<usize>,
}

/// The physical cores: performance cores, then efficiency cores. All are in the first list when the
/// processor has one kind only.
pub fn cells(loads: &[f32], fast: &[bool], core: &[u16]) -> (Vec<Cell>, Vec<Cell>) {
    let (mut big, mut small): (Vec<Cell>, Vec<Cell>) = Default::default();
    let mut last = None;
    for (i, v) in loads.iter().enumerate() {
        let id = core.get(i).copied().unwrap_or(i as u16);
        let list = if fast.get(i).copied().unwrap_or(true) { &mut big } else { &mut small };
        match list.last_mut().filter(|_| last == Some(id)) {
            // Two threads share a core: it is as busy as the busier one.
            Some(c) => (c.load, _) = (c.load.max(*v), c.ids.push(i)),
            None => list.push(Cell { load: *v, ids: vec![i] }),
        }
        last = Some(id);
    }
    if big.is_empty() { (small, big) } else { (big, small) }
}

pub const ENGINES: [(&str, &str); 5] =
    [("3d", "3D"), ("videodecode", "DECODE"), ("videoencode", "ENCODE"), ("copy", "COPY"), ("compute", "COMPUTE")];

/// The place of a counter's engine name in `ENGINES`.
fn engine_at(name: &str) -> Option<usize> {
    let n = name.to_lowercase().replace([' ', '_'], "");
    ENGINES.iter().position(|e| n.starts_with(e.0))
}

/// The use of each engine of one graphics chip. `None` for an engine it does not have.
pub fn engines(b: &Board, luid: u64) -> [Option<f32>; 5] {
    let mut out = [None; 5];
    for (_, name, v) in b.engines.iter().filter(|e| e.0 == luid) {
        if let Some(i) = engine_at(name) {
            out[i] = Some(out[i].unwrap_or(0.0f32).max(*v));
        }
    }
    out
}

/// "14% · 6.2G · GPU 4%": what an app uses, most important first.
pub fn uses(a: &AppRow) -> String {
    let m = |b: f32| format!("{}M", speed(b));
    let v = [
        (a.cpu >= 0.1).then(|| if a.cpu < 1.0 { format!("{}%", dec(a.cpu as f64, 1)) } else { format!("{:.0}%", a.cpu) }),
        (a.mem >= 200 * MB).then(|| format!("{}G", gb(a.mem))),
        (a.gpu >= 1.0).then(|| format!("GPU {:.0}%", a.gpu)),
        (a.disk_bps >= 1e5).then(|| format!("disk {}", m(a.disk_bps))),
        (a.net_bps >= 1e5).then(|| format!("net {}", m(a.net_bps))),
    ];
    let v: Vec<String> = v.into_iter().flatten().collect();
    if v.is_empty() { "almost nothing".into() } else { v.join(" · ") }
}

/// The answer to "why is it loud?", from the hottest part and who keeps it busy.
pub fn message(a: &App) -> String {
    if a.xray.paused.is_some() {
        return "X-RAY is paused. Press p to go on".into();
    }
    let Some(s) = a.live.back() else { return "Taking the first reading".into() };
    let of = |f: fn(&AppRow) -> f32| {
        let top = a.apps.iter().max_by(|x, y| f(x).total_cmp(&f(y)));
        let all: f32 = a.apps.iter().map(f).sum();
        top.filter(|t| f(t) > 1.0).map(|t| format!(" · {} is {:.0}% of that load", t.name, f(t) / all * 100.0)).unwrap_or_default()
    };
    match hottest(s) {
        Some((n, t)) if t >= 70.0 => {
            let who = if n == "CPU" { of(|a| a.cpu) } else { of(|a| a.gpu) };
            format!("If the fan is loud, it is because the {n} is at {}{who}", a.degrees(t))
        }
        Some((n, t)) => format!("Nothing is hot. The warmest part is the {n} at {}", a.degrees(t)),
        None => format!("Windows does not report temperatures on this PC{}", of(|a| a.cpu)),
    }
}

/// Whether the board fits. It needs a window of about 110 by 32.
pub fn fits(r: Rect) -> bool {
    r.width >= 108 && r.height >= 28
}

/// The parts this PC has, in the order of the Tab key.
pub fn parts(a: &App) -> Vec<Part> {
    let battery = a.xray.board.as_ref().is_none_or(|b| b.battery.is_some());
    Part::ALL.into_iter().filter(|p| *p != Part::Battery || battery).collect()
}

/// Which chip to show first: the dedicated card.
pub fn first_gpu(a: &App) -> usize {
    facts(a).and_then(|f| f.gpus.iter().position(|g| g.dedicated)).unwrap_or(0)
}

/// The selected app, if the user selected one.
pub fn chosen(a: &App) -> Option<&AppRow> {
    if a.touched { selected(a) } else { None }
}

pub fn selected(a: &App) -> Option<&AppRow> {
    let name = a.xray.order.get(a.sel[XRAY])?;
    a.apps.iter().find(|x| x.name == *name)
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let a = ui.app;
    ui.fill(r, ui.t().bg);
    if a.live.is_empty() || a.xray.board.is_none() {
        let r = ui.panel(r, "X-RAY", "");
        return ui.empty(r, &pixel::CHIP, &["Taking the first reading"]);
    }
    if a.xray.zoom {
        return zoom(ui, r, a.xray.part.unwrap_or(Part::Cpu));
    }
    if xray3d::shown(a) {
        return xray3d::draw(ui, r);
    }
    if fits(r) {
        let side = 32 + (r.width - 108) / 8;
        let (left, right) = split(r, r.width - side - 1);
        board::draw(ui, left);
        return board::side(ui, right);
    }
    if a.edit.is_some() {
        return crate::tui::layout::too_small(ui, r);
    }
    list(ui, r, wide);
}

/// Temperature and power of the shown graphics chip. Windows' readings belong to the dedicated card.
pub fn sensors(a: &App) -> (Option<f32>, Option<f32>) {
    let list = facts(a).map(|f| f.gpus.as_slice()).unwrap_or_default();
    let own = list.len() < 2 || list.get(a.xray.gpu).is_some_and(|g| g.dedicated);
    a.live.back().filter(|_| own).map_or((None, None), |s| (s.gpu_temp, s.gpu_power))
}

/// The numbers of a part in one line, and its load from 0 to 1 when it has one.
pub fn line(a: &App, p: Part) -> (&'static str, String, Option<f32>) {
    let (b, x) = (a.xray.board.clone().unwrap_or_default(), SysSample::default());
    let s = a.live.back().unwrap_or(&x);
    let f = facts(a);
    let deg = |t: Option<f32>| t.map_or("temp n/a".into(), |t| a.degrees(t));
    let na = |w: Option<f32>| w.map_or("n/a".into(), |w| format!("{w:.0} W"));
    match p {
        Part::Cpu => ("CPU", format!("{:.0}% · {} GHz · {}", s.cpu, dec(s.mhz as f64 / 1000.0, 1), deg(s.temp_c)), Some(s.cpu / 100.0)),
        Part::Gpu => {
            let g = f.and_then(|f| f.gpus.get(a.xray.gpu));
            let luid = g.map_or(0, |g| g.luid);
            let e = engines(&b, luid).into_iter().flatten().fold(0.0, f32::max);
            let v = b.vram.iter().find(|v| v.0 == luid).map_or(0, |v| v.1 + if g.is_some_and(|g| !g.dedicated) { v.2 } else { 0 });
            ("GPU", format!("{e:.0}% · {} GB in use · {}", gb(v), deg(sensors(a).0)), Some(e / 100.0))
        }
        Part::Ram => {
            let total = f.map_or(0, |f| f.ram.total);
            if total == 0 {
                return ("RAM", format!("{} GB in use", gb(s.mem_used)), None);
            }
            let text = format!("{} GB in use · {} GB available", gb(s.mem_used), gb(total.saturating_sub(s.mem_used)));
            ("RAM", text, Some(s.mem_used as f32 / total as f32))
        }
        Part::Drive => {
            let text = format!("read {} · write {} MB/s · {} free", speed(s.read_bps), speed(s.write_bps), size(a.free));
            let ssd = f.and_then(|f| f.system_disk()).is_none_or(|d| d.ssd != Some(false));
            (if ssd { "SSD" } else { "DRIVE" }, text, Some(s.disk / 100.0))
        }
        Part::Net => {
            let n: u32 = a.apps.iter().map(|x| x.conns).sum();
            (net_name(a), format!("▼ {} · ▲ {} MB/s · {n} connections", speed(a.down_bps), speed(a.up_bps)), None)
        }
        Part::Battery => match b.battery {
            Some(p) => ("BATTERY", format!("{}% · {}", p.pct, rate_text(p.rate_mw, p.plugged, p.pct)), Some(p.pct as f32 / 100.0)),
            None => ("BATTERY", "none".into(), None),
        },
        Part::Vrm => ("POWER", format!("{} to the CPU", na(b.cpu_w)), b.cpu_w.map(|w| w / 120.0)),
        Part::Fan => {
            let rpm = b.fan_rpm.map_or("rpm n/a".into(), |r| format!("{r} rpm (GPU)"));
            let hot = hottest(s).map_or("temperatures n/a".into(), |h| format!("hottest: {} {}", h.0, a.degrees(h.1)));
            ("FAN", format!("{rpm} · {hot}"), None)
        }
    }
}

pub fn net_name(a: &App) -> &'static str {
    let wifi = facts(a).is_none_or(|f| f.adapters.iter().any(|x| x.wifi && x.up) || !f.adapters.iter().any(|x| x.up));
    if wifi { "WI-FI" } else { "NETWORK" }
}

/// Many laptops stop charging early to spare the battery, so no current does not mean full.
pub fn rate_text(mw: Option<i32>, plugged: bool, pct: u8) -> String {
    match mw {
        Some(0) if plugged && pct >= 95 => "full, on the charger".into(),
        Some(0) if plugged => "not charging".into(),
        Some(0) => "0 W".into(),
        Some(r) => format!("{}{} W", if r > 0 { "+" } else { "-" }, dec(r.abs() as f64 / 1000.0, 0)),
        None => "W n/a".into(),
    }
}

/// The same parts as plain rows, for windows too small for the board.
fn list(ui: &mut Ui, r: Rect, wide: bool) {
    let (a, t) = (ui.app, ui.t());
    let parts = parts(a);
    let (top, below) = super::rows(r, parts.len() as u16 + 3, 0);
    let inner = ui.panel(top, if a.xray.hot { "X-RAY · HEAT MAP" } else { "X-RAY" }, "live");
    let beat = a.beat();
    if let Some(next) = beat.and_then(|b| b.2) {
        ui.wake(a.now + next);
    }
    let lit = beat.map_or(1.0, |b| b.1);
    let glow = beat.map(|b| crate::tui::investigate::parts(b.0)).or(chosen(a).map(lights)).unwrap_or_default();
    for (i, p) in parts.iter().enumerate() {
        let y = inner.y + i as u16;
        let (name, text, load) = line(a, *p);
        let on = a.xray.part == Some(*p);
        let row = Rect { y, height: 1, ..inner };
        if on {
            ui.select(row);
        }
        if glow.contains(p) {
            ui.text(inner.x, y, "▌", fg(mix(t.faint, t.accent, lit)));
        }
        ui.text(inner.x + 2, y, name, bold(if on { t.bright } else { t.soft }));
        if a.xray.hot {
            let w = warm(a, *p);
            let c = w.map_or(t.faint, |w| heat(t, w.1.max(12.0)));
            ui.text(inner.x + 11, y, if w.is_some() { "██████" } else { "░░░░░░" }, fg(c));
            let text = w.map_or("n/a".into(), |w| a.degrees(w.0));
            ui.text(inner.x + 19, y, &text, fg(if w.is_some() { t.text } else { t.dim }));
        } else {
            if let Some(v) = load {
                ui.mini(inner.x + 11, y, v);
            }
            ui.text_in(inner.x + 19, y, inner.width.saturating_sub(20), &text, fg(t.text));
        }
        ui.hit(row, Hit::Part(*p as usize));
    }
    // The legend of the board has no room here.
    let (text, ink) = match beat {
        Some((f, ..)) => (format!("esc back · {}", f.title), t.accent),
        None => ("Make the window at least 110 × 32 for the board view".into(), t.dim),
    };
    ui.text_in(inner.x + 2, inner.bottom() - 1, inner.width - 3, &text, fg(ink));
    busiest(ui, below, if wide { 2 } else { 1 });
}

/// The apps that take most of the PC. `lines` rows for each.
pub fn busiest(ui: &mut Ui, r: Rect, lines: u16) {
    if ui.app.stress.is_some() {
        return crate::tui::lab::panel(ui, r);
    }
    if ui.app.tour.is_some() {
        return crate::tui::tour::panel(ui, r);
    }
    let (a, t) = (ui.app, ui.t());
    let inner = ui.panel(r, "BUSIEST NOW", "by impact");
    let n = (inner.height / lines) as usize;
    let top = window(a.xray.order.len(), a.sel[XRAY], n.max(1));
    for (k, name) in a.xray.order.iter().enumerate().skip(top).take(n) {
        let Some(app) = a.apps.iter().find(|x| x.name == *name) else { continue };
        let y = inner.y + (k - top) as u16 * lines;
        let row = Rect { y, height: lines, ..inner };
        let on = k == a.sel[XRAY];
        if on {
            ui.select(row);
            for y in y..y + lines {
                ui.text(inner.x, y, "▌", fg(t.accent));
            }
        }
        let x = if a.nerd { ui.text(inner.x + 1, y, icon(name), fg(t.dim)) + 1 } else { inner.x + 2 };
        let busy = app.cpu >= 10.0 || app.gpu >= 40.0;
        let c = if busy {
            t.pink
        } else if app.cpu >= 3.0 {
            t.amber
        } else {
            t.dim
        };
        ui.hit(row, Hit::Row(k));
        if lines > 1 {
            ui.text_in(x, y, inner.right().saturating_sub(x), name, bold(if on { t.bright } else { t.text }));
            ui.text_in(x, y + 1, inner.right().saturating_sub(x), &uses(app), fg(c));
        } else {
            ui.text_in(x, y, 26, name, bold(if on { t.bright } else { t.text }));
            ui.text_in(inner.x + 30, y, inner.width.saturating_sub(31), &uses(app), fg(c));
        }
    }
}

/// A line of a close-up: a name and its value.
fn fact(ui: &mut Ui, r: Rect, y: &mut u16, name: &str, value: &str) {
    if *y >= r.bottom() {
        return;
    }
    let t = ui.t();
    ui.text_in(r.x, *y, 18, name, fg(t.dim));
    ui.text_in(r.x + 19, *y, r.width.saturating_sub(19), value, fg(t.text));
    *y += 1;
}

/// A heading and a list of apps with a value each.
fn who(ui: &mut Ui, r: Rect, y: u16, title: &str, rows: &[(String, String)]) {
    let t = ui.t();
    if y + 1 >= r.bottom() {
        return;
    }
    ui.text_in(r.x, y, r.width, title, bold(t.dim));
    if rows.is_empty() {
        ui.text_in(r.x, y + 1, r.width, "nobody right now", fg(t.faint));
    }
    for (i, (n, v)) in rows.iter().enumerate().take((r.bottom() - y - 1) as usize) {
        let y = y + 1 + i as u16;
        let v = cut(v, r.width * 3 / 5);
        ui.text_in(r.x, y, r.width.saturating_sub(width(&v) + 1), n, fg(t.text));
        ui.right(r.right(), y, v, fg(t.soft));
    }
}

/// The apps with the highest value, as rows for `who`.
fn top(a: &App, by: impl Fn(&AppRow) -> f32, least: f32, text: impl Fn(&AppRow) -> String) -> Vec<(String, String)> {
    let mut v: Vec<&AppRow> = a.apps.iter().filter(|x| by(x) >= least).collect();
    v.sort_by(|x, y| by(y).total_cmp(&by(x)));
    v.into_iter().map(|x| (x.name.clone(), text(x))).collect()
}

fn zoom(ui: &mut Ui, r: Rect, p: Part) {
    let (a, t) = (ui.app, ui.t());
    let (name, text, _) = line(a, p);
    let inner = ui.panel_in(r, name, &format!("{text} · esc goes back"), t.bright, bold(t.bright), t.panel);
    if inner.width < 20 || inner.height < 6 {
        return;
    }
    let pad = Rect { x: inner.x + 1, y: inner.y + 1, width: inner.width - 2, height: inner.height - 1 };
    let (l, right) = split(pad, pad.width * 11 / 20);
    let right = Rect { x: right.x + 1, width: right.width.saturating_sub(1), ..right };
    let (b, s) = (a.xray.board.clone().unwrap_or_default(), a.live.back().cloned().unwrap_or_default());
    let mut y = right.y;
    let na = || "n/a".to_string();
    match p {
        Part::Cpu => {
            waterfall(ui, l);
            let f = facts(a);
            fact(ui, right, &mut y, "Model", &f.map_or(na(), |f| short_name(&f.cpu.name)));
            fact(ui, right, &mut y, "Speed", &format!("{} GHz on average", dec(s.mhz as f64 / 1000.0, 1)));
            let most = b.mhz.iter().copied().fold(0.0, f32::max);
            fact(ui, right, &mut y, "Fastest core", &if most > 0.0 { format!("{} GHz", dec(most as f64 / 1000.0, 1)) } else { na() });
            fact(ui, right, &mut y, "Power", &b.cpu_w.map_or(na(), |w| format!("{} W", dec(w as f64, 1))));
            fact(ui, right, &mut y, "Temperature", &s.temp_c.map_or(na(), |v| a.degrees(v)));
            fact(ui, right, &mut y, "Speed limit", &limit_text(&b, &s));
            let list = top(
                a,
                |x| x.cpu,
                0.1,
                |x| {
                    let mut c: Vec<(usize, f32)> = x.cores().into_iter().collect();
                    c.sort_by(|a, b| b.1.total_cmp(&a.1));
                    let c: Vec<String> = c.iter().take(4).map(|c| c.0.to_string()).collect();
                    let on = if c.is_empty() { String::new() } else { format!(" · cores {}", c.join(" ")) };
                    format!("{}%{on}", dec(x.cpu as f64, 1))
                },
            );
            who(ui, right, y + 1, "WHO WORKS, AND ON WHICH CORES (ESTIMATE)", &list);
        }
        Part::Gpu => {
            let list = facts(a).map(|f| f.gpus.as_slice()).unwrap_or_default();
            let g = list.get(a.xray.gpu);
            let luid = g.map_or(0, |g| g.luid);
            let all = engines(&b, luid);
            ui.text_in(l.x, l.y, l.width, &g.map_or(na(), |g| g.name.clone()), bold(t.bright));
            for (i, (e, v)) in ENGINES.iter().zip(all).enumerate() {
                let y = l.y + 2 + i as u16 * 2;
                ui.text(l.x, y, e.1, fg(t.soft));
                ui.bar(l.x + 9, y, l.width.saturating_sub(16), v.unwrap_or(0.0) / 100.0, heat_bar(t, v.unwrap_or(0.0)));
                ui.right(l.right(), y, v.map_or(na(), |v| format!("{v:.0}%")), fg(t.text));
            }
            let mem = b.vram.iter().find(|v| v.0 == luid).copied().unwrap_or_default();
            fact(ui, right, &mut y, "Own memory", &format!("{} of {} GB", gb(mem.1), g.map_or(na(), |g| gb(g.vram))));
            fact(ui, right, &mut y, "Borrowed from RAM", &format!("{} GB", gb(mem.2)));
            fact(ui, right, &mut y, "Temperature", &sensors(a).0.map_or(na(), |v| a.degrees(v)));
            fact(ui, right, &mut y, "Power", &sensors(a).1.map_or(na(), |v| format!("{v:.0}% of its limit")));
            let clock = a.live.back().filter(|_| g.is_some_and(|g| g.dedicated) || list.len() < 2).and_then(|s| s.gpu_clock);
            fact(ui, right, &mut y, "Clock", &clock.map_or(na(), |c| format!("{:.0} of {:.0} MHz", c.0, c.1)));
            if g.is_some_and(|g| spills(mem.1, mem.2, g.vram)) {
                fact(ui, right, &mut y, "Memory is full", "the rest is in the slower RAM");
            }
            if list.len() > 1 {
                fact(
                    ui,
                    right,
                    &mut y,
                    "Other chips",
                    &format!("press {} for the next one", a.keys.label(crate::tui::keys::Action::NextGpu)),
                );
            }
            let used = |x: &AppRow| x.gpu + x.vram.0 as f32 / GB as f32;
            let list = top(a, used, 0.1, |x| {
                let e = engine_at(x.engine()).filter(|_| x.gpu >= 0.5).map_or("", |i| ENGINES[i].1);
                let spill: u64 = x.procs.iter().map(|p| p.spill).sum();
                let more = if spill >= 100 * MB { format!(" +{} RAM", gb(spill)) } else { String::new() };
                format!("{:.0}% {e} · {} GB{more}", x.gpu, gb(x.vram.0))
            });
            who(ui, right, y + 1, "WHO USES IT", &list);
        }
        Part::Ram => {
            let total = facts(a).map_or(0, |f| f.ram.total);
            let map = ram_map(total, &s, &b, &a.apps, chosen(a).map(|x| x.name.as_str()));
            for (i, (n, v, u)) in map.iter().enumerate() {
                let y = l.y + i as u16 * 2;
                if y >= l.bottom() {
                    break;
                }
                ui.text_in(l.x, y, 20, n, fg(t.text));
                ui.bar(l.x + 21, y, l.width.saturating_sub(31), *v as f32 / total.max(1) as f32, use_color(t, *u));
                ui.right(l.right(), y, format!("{} GB", gb(*v)), fg(t.soft));
            }
            fact(ui, right, &mut y, "In use", &format!("{} of {} GB", gb(s.mem_used), gb(total)));
            fact(ui, right, &mut y, "Really available", &format!("{} GB", gb(total.saturating_sub(s.mem_used))));
            fact(ui, right, &mut y, "Promised to apps", &format!("{} GB", gb(s.commit)));
            ui.text_in(right.x, y, right.width, "Cache is given back the moment an app needs it.", fg(t.dim));
            ui.text_in(right.x, y + 1, right.width, "Windows includes drivers and memory that apps share.", fg(t.dim));
            who(ui, right, y + 3, "LARGEST APPS", &top(a, |x| x.mem as f32, 5e7, |x| format!("{} GB", gb(x.mem))));
        }
        Part::Drive => {
            let past: Vec<f32> = a.live.iter().map(|s| s.disk).collect();
            ui.text_in(l.x, l.y, l.width, "HOW BUSY THE DRIVE IS", bold(t.dim));
            ui.graph(Rect { y: l.y + 1, height: l.height.saturating_sub(2).min(14), ..l }, &past, 0, &|v| heat_bar(t, v));
            fact(ui, right, &mut y, "Reading", &format!("{} MB/s", speed(s.read_bps)));
            fact(ui, right, &mut y, "Writing", &format!("{} MB/s", speed(s.write_bps)));
            fact(ui, right, &mut y, "Free on this drive", &size(a.free));
            let list =
                top(a, |x| x.disk_bps, 1e4, |x| format!("reads {} · writes {} MB/s", speed(x.disk_bps - x.write_bps), speed(x.write_bps)));
            who(ui, right, y + 1, "WHO USES IT", &list);
        }
        Part::Net => {
            let h = (l.height.saturating_sub(3) / 2).min(12);
            let most = a.xray.net.iter().map(|n| n.0.max(n.1)).fold(MB as f32 / 10.0, f32::max);
            for (i, (name, c)) in [("▼ DOWN", t.green), ("▲ UP", t.amber)].into_iter().enumerate() {
                let y = l.y + i as u16 * (h + 2);
                let v: Vec<f32> = a.xray.net.iter().map(|n| [n.0, n.1][i] / most * 100.0).collect();
                ui.text(l.x, y, name, bold(c));
                ui.right(l.right(), y, format!("{} MB/s", speed([a.down_bps, a.up_bps][i])), fg(t.text));
                ui.graph(Rect { y: y + 1, height: h, ..l }, &v, 0, &|_| c);
            }
            let list = top(
                a,
                |x| x.conns as f32 + x.net_bps / 1e3,
                1.0,
                |x| {
                    let n = if x.conns == 1 { "1 connection".into() } else { format!("{} connections", x.conns) };
                    format!("{n} · {} MB/s", speed(x.net_bps))
                },
            );
            who(ui, right, y, "CONNECTIONS BY APP (SPEEDS ARE ESTIMATES)", &list);
        }
        Part::Battery => {
            let Some(p) = b.battery else { return };
            ui.big(l.x, l.y, &p.pct.to_string(), t.bright);
            ui.text(l.x + pixel::big_width(&p.pct.to_string()) + 1, l.y + 2, "%", bold(t.soft));
            ui.bar(l.x, l.y + 4, l.width, p.pct as f32 / 100.0, t.green);
            fact(ui, right, &mut y, "Charger", if p.plugged { "plugged in" } else { "not plugged in" });
            fact(
                ui,
                right,
                &mut y,
                if p.plugged { "Into the battery" } else { "Out of the battery" },
                &rate_text(p.rate_mw, p.plugged, p.pct),
            );
            if let Some(c) = facts(a).and_then(|f| f.battery.as_ref()).filter(|c| !c.relative && c.design_mwh > 0) {
                let wh = |m: u32| format!("{} Wh", m / 1000);
                fact(ui, right, &mut y, "Holds when full", &format!("{} of {} when new", wh(c.full_mwh), wh(c.design_mwh)));
                let left = p.rate_mw.filter(|r| *r < -500).map(|r| c.full_mwh as f32 * p.pct as f32 / 100.0 / r.abs() as f32);
                if let Some(h) = left {
                    fact(ui, right, &mut y, "Lasts at this rate", &format!("{} hours (estimate)", dec(h as f64, 1)));
                }
            }
        }
        Part::Vrm => {
            ui.text_in(l.x, l.y, l.width, "WATTS NOW", bold(t.dim));
            if b.rails.is_empty() {
                ui.text_in(l.x, l.y + 1, l.width, "n/a: this PC has no power meter that Windows can read", fg(t.dim));
            }
            let words = |n: &str| match n.rsplit('_').next().unwrap_or(n) {
                "PKG" => "whole processor".into(),
                "PP0" => "cores".into(),
                "PP1" => "built-in graphics".into(),
                "DRAM" => "memory".into(),
                _ => n.to_string(),
            };
            for (i, (n, w)) in b.rails.iter().filter(|r| r.0 != "_Total").enumerate() {
                let y = l.y + 1 + i as u16;
                if y >= l.bottom() {
                    break;
                }
                ui.text_in(l.x, y, 24, &words(n), fg(t.text));
                ui.bar(l.x + 25, y, l.width.saturating_sub(34), w / 120.0, t.amber);
                ui.right(l.right(), y, format!("{} W", dec(*w as f64, 1)), fg(t.soft));
            }
            let low = Rect { y: l.y + b.rails.len().max(1) as u16 + 2, ..l }.intersection(l);
            let mut y = low.y;
            let Some(d) = a.power_draw() else {
                ui.text_in(low.x, low.y, low.width, "WHAT IT COSTS", bold(t.dim));
                ui.text_in(low.x, low.y + 1, low.width, "n/a: the processor and the battery do not say what they draw", fg(t.dim));
                return;
            };
            let c = &a.cfg.power;
            let hour = |w: f32| w as f64 / 1000.0;
            ui.text_in(low.x, y, low.width, if d.battery { "WHAT IT COSTS" } else { "WHAT IT COSTS (ESTIMATE)" }, bold(t.dim));
            y += 1;
            fact(ui, low, &mut y, "The PC draws", &format!("{} W", dec(d.watts as f64, 0)));
            fact(ui, low, &mut y, "An hour", &energy::cost(hour(d.watts), c));
            fact(ui, low, &mut y, "A day like this", &energy::cost(hour(d.watts) * 24.0, c));
            fact(ui, low, &mut y, "A month like this", &energy::cost(hour(d.watts) * 24.0 * 30.0, c));
            let mut notes = wrap(&d.source(), low.width);
            if c.price <= 0.0 {
                notes.extend(wrap("Settings takes your price per kWh.", low.width));
            }
            for s in notes {
                if y < low.bottom() {
                    ui.text_in(low.x, y, low.width, &s, fg(t.dim));
                    y += 1;
                }
            }
            // Only NVIDIA cards say what they draw. Work on another chip is no part of that.
            let gpus = facts(a).map(|f| f.gpus.as_slice()).unwrap_or_default();
            let card = gpus.iter().find(|g| gpus.len() > 1 && g.name.to_lowercase().contains("nvidia")).map(|g| g.luid);
            let gpu = |x: &AppRow| match card {
                Some(id) => x.procs.iter().filter(|p| p.gpu_luid == id).map(|p| p.gpu).sum(),
                None => x.gpu,
            };
            let all = a.apps.iter().fold((0.0, 0.0), |s, x| (s.0 + x.cpu, s.1 + gpu(x)));
            let of = |x: &AppRow| d.of((x.cpu, gpu(x)), all);
            let list = top(a, of, 0.05, |x| format!("{} W · {} a day", dec(of(x) as f64, 1), energy::cost(hour(of(x)) * 24.0, c)));
            who(ui, right, right.y, "WHO USES THE CPU AND GPU POWER (ESTIMATE)", &list);
        }
        Part::Fan => {
            for (i, (n, v)) in [("CPU", s.temp_c), ("GPU", s.gpu_temp)].into_iter().enumerate() {
                let y = l.y + i as u16 * 2;
                ui.text(l.x, y, n, bold(t.soft));
                ui.bar(l.x + 6, y, l.width.saturating_sub(14), v.unwrap_or(0.0) / 100.0, board::warmth(t, v));
                ui.right(l.right(), y, v.map_or(na(), |v| a.degrees(v)), fg(t.text));
            }
            fact(ui, right, &mut y, "Fan speed", &b.fan_rpm.map_or(na(), |r| format!("{r} rpm (graphics card)")));
            let slows = match b.zone {
                (true, _) => "Windows slows devices down: heat",
                (_, true) => "Windows slows devices down: current",
                _ => "nothing is slowed down",
            };
            fact(ui, right, &mut y, "Cooling", slows);
            ui.text_in(right.x, y + 1, right.width, "The picture turns faster when parts are hotter.", fg(t.dim));
            ui.text_in(right.x, y + 2, right.width, "Laptops do not tell Windows its real speed.", fg(t.dim));
        }
    }
}

/// How far the processor may go, in words.
pub fn limit_text(b: &Board, s: &SysSample) -> String {
    let n = b.limits.iter().filter(|l| **l > 0.0 && **l < 99.5).count();
    let low = b.limits.iter().copied().filter(|l| *l > 0.0).fold(100.0, f32::min).min(s.limit_pct);
    let flags = b.flags.iter().fold(0, |a, f| a | f);
    let held = SysSample { limit_low: Some(low), zone: b.zone, ..s.clone() }.hold();
    let why = match (held, b.zone) {
        (None, _) => return "none".into(),
        (Some(Hold::Heat), (true, _)) => "heat",
        (Some(Hold::Heat), _) => "heat (estimate)",
        (_, (_, true)) => "current",
        _ => "power (estimate)",
    };
    format!("{why}: {n} of {} threads, down to {low:.0}%, code {flags:#x}", b.limits.len())
}

fn heat_bar(t: &Theme, v: f32) -> Color {
    match v {
        ..60.0 => t.soft,
        60.0..85.0 => t.amber,
        _ => t.pink,
    }
}

/// The last two minutes of every logical processor, newest at the top.
fn waterfall(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let n = a.xray.heat.back().map_or(0, |h| h.len());
    if n == 0 || r.height < 4 {
        return;
    }
    let fast = facts(a).map(|f| f.cpu.fast.clone()).unwrap_or_default();
    let mixed = fast.iter().any(|f| *f) && fast.iter().any(|f| !*f);
    let each = (r.width as usize / n).clamp(1, 4) as u16;
    ui.text_in(r.x, r.y, r.width, "EVERY THREAD, NEWEST AT THE TOP", bold(t.dim));
    let area = Rect { y: r.y + 1, height: r.height - 2, ..r };
    for c in 0..(n as u16).min(r.width / each) {
        let i = c as usize;
        if each >= 3 || i.is_multiple_of(5) {
            let color = if mixed && fast.get(i) == Some(&false) { t.faint } else { t.soft };
            ui.text_in(r.x + c * each, r.bottom() - 1, each.max(2), &i.to_string(), fg(color));
        }
        let ink = if each > 1 { each - 1 } else { 1 };
        for k in 0..area.height * 2 {
            let Some(v) = a.xray.heat.iter().rev().nth(k as usize).and_then(|h| h.get(i)) else { break };
            let color = heat(t, *v as f32);
            (0..ink).for_each(|dx| pixel::dot(ui.buf, r.x + c * each + dx, area.y * 2 + k, color));
        }
    }
    if mixed {
        ui.right(r.right(), r.y, "bright: fast cores", fg(t.faint));
    }
}

/// The newest values of a series, squeezed into a width.
pub fn recent(v: impl Iterator<Item = f32>, w: u16) -> Vec<f32> {
    let v: Vec<f32> = v.collect();
    let n = v.len().min(w as usize * 2);
    squeeze(&v[v.len() - n..], w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, cpu: f32, mem_gb: f32) -> AppRow {
        AppRow { name: name.into(), cpu, mem: (mem_gb * GB as f32) as u64, ..Default::default() }
    }

    #[test]
    fn impact_puts_work_before_memory() {
        let total = 32.0 * GB as f32;
        let score = |a: AppRow| impact(&a, total);
        // An idle app with much memory is felt less than one that keeps the processor busy.
        assert!(score(app("busy", 10.0, 0.2)) > score(app("big", 0.0, 8.0)));
        assert!(score(app("big", 0.0, 8.0)) > score(app("small", 0.0, 1.0)));
        let disk = AppRow { disk_bps: 100.0 * MB as f32, ..app("disk", 0.0, 0.0) };
        assert!((score(disk) - 25.0).abs() < 0.1);
        let net = AppRow { net_bps: 1e9, ..app("net", 0.0, 0.0) };
        assert!((score(net) - 10.0).abs() < 0.1, "has an upper end");
        assert_eq!(impact(&app("x", 5.0, 4.0), f32::INFINITY), 5.0, "memory size not known yet");
    }

    #[test]
    fn memory_adds_up() {
        let s = SysSample { mem_used: 17 * GB, compressed: GB, ..Default::default() };
        let b = Board { free: Some(4 * GB), cache: Some(9 * GB), ..Default::default() };
        let apps = [app("A", 0.0, 6.0), app("B", 0.0, 2.0), app("C", 0.0, 1.0), app("D", 0.0, 0.5), app("Windows", 0.0, 1.0)];
        let get = |v: &[(String, u64, Use)], n: &str| v.iter().find(|x| x.0 == n).map(|x| dec(x.1 as f64 / GB as f64, 1));
        let v = ram_map(32 * GB, &s, &b, &apps, None);
        assert_eq!(v.iter().map(|x| x.1).sum::<u64>(), 32 * GB);
        let want = [("A", "6.0"), ("B", "2.0"), ("other apps", "1.5"), ("Windows", "6.5"), ("compressed", "1.0"), ("free", "4.0")];
        want.iter().for_each(|(n, g)| assert_eq!(get(&v, n).as_deref(), Some(*g), "{n}"));
        assert_eq!(get(&v, "cache").as_deref(), Some("11.0"));
        // A selected small app gets its own part.
        let v = ram_map(32 * GB, &s, &b, &apps, Some("D"));
        assert_eq!((get(&v, "D").as_deref(), get(&v, "other apps").as_deref()), (Some("0.5"), Some("1.0")));
        assert_eq!(v.iter().map(|x| x.1).sum::<u64>(), 32 * GB);
        // Readings that do not fit together never add up to more than there is.
        let v = ram_map(8 * GB, &SysSample { mem_used: 3 * GB, ..s }, &Board::default(), &apps, None);
        assert_eq!((v.iter().map(|x| x.1).sum::<u64>(), v.last().unwrap().2), (8 * GB, Use::Available));
    }

    #[test]
    fn dots_follow_the_rates() {
        assert_eq!((byte_speed(0.0), watt_speed(0.0), load_speed(0.0)), (0.0, 0.0, 0.0));
        let v: Vec<f32> = [2e3, 1e5, 1e7, 1e9, 1e11].map(byte_speed).into();
        assert!(v.windows(2).all(|w| w[0] <= w[1]) && v[0] >= 1.0 && v[4] == 12.0, "{v:?}");
        assert!(watt_speed(15.0) < watt_speed(60.0) && watt_speed(500.0) == 12.0);
        assert_eq!((fan_speed(Some(30.0)), fan_speed(Some(95.0)), fan_speed(None)), (1.0, 12.0, 2.0));
        // A new speed goes on from where the dot is.
        let mut f = Flow::default();
        f.set(4.0, 1000);
        assert_eq!((f.pos(1500), f.next(1500)), (2.0, Some(1518)));
        f.set(8.0, 1500);
        assert_eq!((f.pos(1500), f.pos(2000)), (2.0, 6.0));
        f.set(0.0, 2000);
        assert_eq!((f.pos(9000), f.next(9000)), (6.0, None));
    }

    #[test]
    fn a_selected_app_lights_what_it_uses() {
        assert_eq!(lights(&app("idle", 0.1, 0.01)), []);
        let a = AppRow { disk_bps: 2e6, net_bps: 5e5, gpu: 4.0, ..app("all", 12.0, 2.0) };
        assert_eq!(lights(&a), [Part::Cpu, Part::Gpu, Part::Ram, Part::Drive, Part::Net]);
        assert_eq!(lights(&app("memory only", 0.0, 1.0)), [Part::Ram]);
        assert_eq!((uses(&a), uses(&app("i", 0.0, 0.0))), ("12% · 2.0G · GPU 4% · disk 1.9M · net 0.5M".into(), "almost nothing".into()));
    }

    #[test]
    fn cores_are_grouped_by_kind() {
        // Two fast cores with two threads each, then three slow ones.
        let (big, small) =
            cells(&[90.0, 10.0, 5.0, 7.0, 1.0, 2.0, 3.0], &[true, true, true, true, false, false, false], &[0, 0, 1, 1, 2, 3, 4]);
        assert_eq!(big, [Cell { load: 90.0, ids: vec![0, 1] }, Cell { load: 7.0, ids: vec![2, 3] }]);
        assert_eq!(small.len(), 3);
        // One kind only, and nothing known about the cores.
        for fast in [vec![true; 4], vec![false; 4], vec![]] {
            let (big, small) = cells(&[1.0; 4], &fast, &[]);
            assert_eq!((big.len(), small.len()), (4, 0));
        }
    }

    #[test]
    fn engines_of_every_maker() {
        let e = |n: &str, v| (7u64, n.to_string(), v);
        let b = Board {
            engines: vec![e("3D", 20.0), e("VideoDecode", 38.0), e("Compute 0", 2.0), e("Compute_1", 5.0), e("VR", 9.0)],
            ..Default::default()
        };
        assert_eq!(engines(&b, 7), [Some(20.0), Some(38.0), None, None, Some(5.0)]);
        assert_eq!(engines(&b, 8), [None; 5]);
    }

    #[test]
    fn small_windows_get_the_list() {
        assert!(fits(Rect::new(1, 3, 108, 28)) && !fits(Rect::new(1, 3, 107, 28)) && !fits(Rect::new(1, 3, 108, 27)));
    }
}
