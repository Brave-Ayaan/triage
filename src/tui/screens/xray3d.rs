//! The 3D view of X-RAY: the open laptop as a model, with the live numbers of the board on it.
//! `soft3d.rs` draws it.

use super::board::{self, copper, pipe};
use super::xray::{Part, Trace, cells, chosen, heat, line, net_name, parts, selected, uses, warm};
use super::{facts, split};
use crate::core::snapshot::GB;
use crate::tui::app::App;
use crate::tui::fx::{self, Smooth, mix};
use crate::tui::pixel;
use crate::tui::soft3d::{Camera, Canvas, Paint, V3, add, scale};
use crate::tui::theme::{Depth, Theme};
use crate::tui::ui::{Hit, Ui, bold, cut, fg, inner, width};
use ratatui::crossterm::event::{KeyCode, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::cell::RefCell;

/// 12 pictures a second.
const STEP: u64 = 83;
/// How long the camera takes to a new place.
const GLIDE: u64 = 330;
/// Where the camera starts, in degrees.
const HOME: (f32, f32) = (-10.0, 50.0);
const PITCH: (f32, f32) = (12.0, 88.0);
/// Zoom steps: each makes the model a quarter larger.
const ZOOM: (f32, f32) = (-3.0, 7.0);
/// Degrees a second.
const TURNTABLE: f32 = 14.0;

/// The camera, as steps away from its first place, and the last picture.
#[derive(Default)]
pub struct View {
    pub on: bool,
    yaw: Smooth,
    pitch: Smooth,
    zoom: Smooth,
    turn: super::xray::Flow,
    /// Where the mouse holds the model, and whether it moved since.
    drag: Option<(u16, u16, bool)>,
    last: RefCell<Option<(Look, Canvas)>>,
    #[cfg(test)]
    pub drawn: std::cell::Cell<u32>,
}

impl View {
    /// Where the camera goes to, in the end.
    pub fn goal(&self) -> (f32, f32, f32) {
        let of = |s: &Smooth| s.get(u64::MAX).0;
        (of(&self.yaw), of(&self.pitch), of(&self.zoom))
    }

    fn orbit(&mut self, yaw: f32, pitch: f32, now: u64) {
        let (y, p, _) = self.goal();
        self.yaw.set(y + yaw, now);
        self.pitch.set((p + pitch).clamp(PITCH.0 - HOME.1, PITCH.1 - HOME.1), now);
    }

    fn zoom(&mut self, by: f32, now: u64) {
        let z = self.goal().2;
        self.zoom.set((z + by).clamp(ZOOM.0, ZOOM.1), now);
    }

    fn reset(&mut self, now: u64) {
        // The short way round, however often it turned.
        let yaw = self.yaw.get_in(now, GLIDE).0 + self.turn.pos(now);
        self.yaw.jump((yaw + 180.0).rem_euclid(360.0) - 180.0);
        self.turn = Default::default();
        self.yaw.set(0.0, now);
        self.pitch.set(0.0, now);
        self.zoom.set(0.0, now);
    }

    pub fn turntable(&mut self, on: bool, now: u64) {
        self.turn.set(if on { TURNTABLE } else { 0.0 }, now);
    }
    pub fn turning(&self) -> bool {
        self.turn.speed > 0.0
    }

    /// (yaw, pitch, zoom) and whether they still change.
    fn camera(&self, now: u64, still: bool) -> ((f32, f32, f32), bool) {
        // With reduced motion the camera is where it goes to at once.
        let at = if still { u64::MAX } else { now };
        let [y, p, z] = [self.yaw, self.pitch, self.zoom].map(|s| s.get_in(at, GLIDE));
        let turned = if still { 0.0 } else { self.turn.pos(now) };
        ((HOME.0 + y.0 + turned, HOME.1 + p.0, 1.25f32.powf(z.0)), y.1 || p.1 || z.1 || self.turning() && !still)
    }
}

/// Whether the 3D view is what X-RAY shows. The tour explains the flat board.
pub fn shown(a: &App) -> bool {
    a.xray.solid.on && !a.xray.zoom && a.tour.is_none()
}

/// The keys of the 3D view, and the one that switches it. Whether the key was one of them.
pub fn key(a: &mut App, k: KeyCode) -> bool {
    let (now, still) = (a.now, a.still());
    if k == KeyCode::Char('x') && a.tour.is_none() {
        if a.depth == Depth::None {
            a.say("The 3D view needs colours, and this terminal shows none");
            return true;
        }
        a.xray.solid.on = a.xray.zoom || !a.xray.solid.on;
        a.xray.zoom = false;
        return true;
    }
    if !shown(a) {
        return false;
    }
    let v = &mut a.xray.solid;
    match k {
        KeyCode::Left => v.orbit(-15.0, 0.0, now),
        KeyCode::Right => v.orbit(15.0, 0.0, now),
        KeyCode::Up => v.orbit(0.0, 8.0, now),
        KeyCode::Down => v.orbit(0.0, -8.0, now),
        KeyCode::Char('+' | '=') => v.zoom(1.0, now),
        KeyCode::Char('-' | '_') => v.zoom(-1.0, now),
        KeyCode::Char('r') => v.reset(now),
        KeyCode::Char('a') if still => a.say("Reduce motion is on, so the model only turns with the arrow keys"),
        KeyCode::Char('a') => v.turntable(!v.turning(), now),
        // The arrows are taken, so these pick an app.
        KeyCode::PageUp => a.move_by(-1),
        KeyCode::PageDown => a.move_by(1),
        _ => return false,
    }
    true
}

/// Dragging turns the model. A click without moving chooses the part under it, a second one opens it.
pub fn mouse(a: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    let shown = shown(a);
    let v = &mut a.xray.solid;
    match (kind, v.drag) {
        (MouseEventKind::Down(_), _) => v.drag = Some((x, y, false)),
        (MouseEventKind::Drag(_), Some((x0, y0, _))) if shown => {
            let (dx, dy) = (x as f32 - x0 as f32, y as f32 - y0 as f32);
            v.orbit(dx * 2.0, dy * 3.0, a.now);
            v.drag = Some((x, y, true));
        }
        (MouseEventKind::Up(_), Some((.., moved))) => {
            v.drag = None;
            if let Some(p) = part_at(a, x, y).filter(|_| !moved && shown) {
                a.xray.zoom = a.xray.part == Some(p);
                a.xray.part = Some(p);
            }
        }
        _ => {}
    }
}

fn part_at(a: &App, x: u16, y: u16) -> Option<Part> {
    let r = a.hits.iter().find(|h| h.1 == Hit::Model)?.0;
    let last = a.xray.solid.last.borrow();
    let (_, c) = last.as_ref().filter(|_| r.contains((x, y).into()))?;
    // A cell is two pixels: the upper one first.
    let of = |down: u16| Part::ALL.get((c.at(x - r.x, (y - r.y) * 2 + down) >> 8).checked_sub(1)? as usize).copied();
    of(0).or(of(1))
}

/// Everything the picture depends on. The same look is never drawn twice.
#[derive(Clone, PartialEq)]
struct Look {
    size: (u16, u16),
    camera: (f32, f32, f32),
    theme: Theme,
    /// The colours are temperatures, not loads.
    hot: bool,
    parts: Vec<(Part, Shine)>,
    /// Each core with its colour.
    cores: Vec<Color>,
    /// Memory in use from 0 to 1, of the PC and of the graphics card if it has its own.
    ram: f32,
    vram: Option<f32>,
    sticks: usize,
    /// The memory is a part of the board.
    soldered: bool,
    /// A drive with a disk that turns.
    disk: bool,
    antennas: bool,
    /// The light of the drive.
    blink: bool,
    /// From 0 to 1.
    charge: Option<(f32, bool)>,
    plugged: bool,
    temps: (Option<f32>, Option<f32>),
    /// Steps of the fan, and how far the dots of each trace are and what separates them.
    fan: f32,
    dots: [Option<(f32, f32)>; 6],
    charging: bool,
    /// Processor load of the last seconds, for the screen of the laptop.
    screen: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
struct Shine {
    /// The colour of its load or temperature. `None` when nothing is known.
    glow: Option<Color>,
    /// How far it glows onto the board, from 0 to 1.
    halo: f32,
    focus: bool,
    /// How far the selected app lights it.
    lit: f32,
}

const TRACES: [Trace; 6] = [Trace::Battery, Trace::Charger, Trace::Memory, Trace::Pcie, Trace::Storage, Trace::Network];

fn look(a: &App, size: (u16, u16), now: u64, lit: f32, glow: &[Part]) -> Look {
    let (x, t) = (&a.xray, &a.theme);
    let still = a.still();
    let f = facts(a);
    let s = a.live.back().cloned().unwrap_or_default();
    let b = x.board.clone().unwrap_or_default();
    // The picture stands still while paused; the camera does not.
    let ms = x.paused.unwrap_or(now) / STEP * STEP;
    let shine = |p: Part| {
        let pct = match p {
            _ if x.hot => warm(a, p).map(|w| w.1),
            Part::Battery | Part::Fan => None,
            Part::Net => Some(super::xray::byte_speed(a.down_bps + a.up_bps) / 12.0 * 100.0),
            _ => line(a, p).2.map(|v| v * 100.0),
        };
        Shine {
            // The coolest step is as dark as the board, so a cool part starts at the second one.
            glow: pct.map(|v| heat(t, v.max(12.0))),
            halo: pct.map_or(0.0, |v| if v < 50.0 { 0.0 } else { (v / 100.0).min(1.0) }),
            focus: x.part == Some(p),
            lit: if glow.contains(&p) { lit } else { 0.0 },
        }
    };
    let cpu = f.map(|f| f.cpu.clone()).unwrap_or_default();
    let loads: Vec<f32> = a.cores.iter().map(|c| c.get(u64::MAX).0).collect();
    let (big, small) = cells(&loads, &cpu.fast, &cpu.core);
    let gpu = f.and_then(|f| f.gpus.get(x.gpu));
    let used = gpu.and_then(|g| b.vram.iter().find(|v| v.0 == g.luid)).map_or(0, |v| v.1);
    let modules = f.map(|f| f.ram.modules.as_slice()).unwrap_or_default();
    let past = a.live.iter().rev().take(BARS * 4).map(|s| s.cpu as u8).collect::<Vec<_>>();
    let busy = s.read_bps + s.write_bps >= 1e4;
    Look {
        size,
        camera: x.solid.camera(now, still).0,
        theme: t.clone(),
        hot: x.hot,
        parts: parts(a).into_iter().map(|p| (p, shine(p))).collect(),
        cores: big.iter().chain(&small).map(|c| heat(t, c.load.max(12.0))).collect(),
        ram: f.filter(|f| f.ram.total > 0).map_or(0.0, |f| s.mem_used as f32 / f.ram.total as f32),
        vram: gpu.filter(|g| g.dedicated && g.vram >= GB).map(|g| used as f32 / g.vram as f32),
        sticks: if modules.is_empty() { 2 } else { modules.len().min(4) },
        soldered: !modules.is_empty() && modules.iter().all(|m| m.soldered),
        disk: f.and_then(|f| f.system_disk()).is_some_and(|d| d.ssd == Some(false)),
        antennas: net_name(a) == "WI-FI",
        blink: busy && (still || (ms / STEP / 4).is_multiple_of(2)),
        charge: b.battery.map(|p| (p.pct as f32 / 100.0, p.pct <= 20 && !p.plugged)),
        plugged: b.battery.is_none_or(|p| p.plugged),
        temps: (s.temp_c, super::xray::sensors(a).0),
        fan: if still { 0.0 } else { x.fan.pos(ms) % 4.0 },
        dots: TRACES.map(|k| {
            let flow = x.flow(k);
            // The board counts in cells. More data: faster dots, closer together.
            let every = (12.0 - flow.speed * 0.6).round() * 0.4;
            (flow.speed > 0.0).then(|| (if still { 0.0 } else { (flow.pos(ms) * 0.4) % every }, every))
        }),
        charging: b.battery.and_then(|b| b.rate_mw).is_some_and(|m| m > 0),
        screen: past.chunks(4).map(|c| c.iter().copied().max().unwrap_or(0)).rev().collect(),
    }
}

// ---------------------------------------------------------------- the model

/// Half of the width, and front to back. The hinge is at the back, at a negative z.
const HALF: f32 = 18.0;
const BACK: f32 = -11.5;
const FRONT: f32 = 11.5;
const WALL: f32 = 1.7;
/// The top of the board, on which everything stands.
const DECK: f32 = 0.5;
/// The lid: how long it is, and how far it leans back.
const LID: f32 = 14.0;
const LEAN: f32 = 8.0;

/// The graph on the screen: its columns, of 4 readings each.
const BARS: usize = 16;

/// Up along the open lid.
fn lid_up() -> V3 {
    let (s, c) = LEAN.to_radians().sin_cos();
    [0.0, c, -s]
}

/// The corners that must be in the picture.
fn corners() -> Vec<V3> {
    let mut v = Vec::new();
    for x in [-HALF, HALF] {
        let hinge = [x, WALL, BACK];
        v.extend([[x, 0.0, BACK], [x, 0.0, FRONT], [x, WALL, FRONT], hinge, add(hinge, scale(lid_up(), LID))]);
    }
    v
}

/// Where a part stands: its corner on the board and its size.
fn place(p: Part) -> (V3, V3) {
    let (x, z, w, h, d) = match p {
        Part::Gpu => (-14.0, -8.6, 7.0, 1.0, 7.0),
        Part::Cpu => (-3.2, -8.6, 7.0, 1.0, 7.0),
        Part::Vrm => (-3.2, -10.6, 7.0, 0.8, 1.2),
        Part::Fan => (7.6, -8.4, 8.4, 1.3, 8.4),
        Part::Drive => (-16.0, 0.9, 10.0, 0.7, 3.0),
        Part::Ram => (-3.6, 0.3, 11.0, 0.9, 4.4),
        Part::Net => (10.6, 1.0, 4.6, 0.7, 3.2),
        Part::Battery => (-14.5, 5.8, 29.0, 1.1, 4.6),
    };
    ([x, DECK, z], [w, h, d])
}

fn part_id(p: Part) -> u16 {
    (p as u16 + 1) << 8
}

struct Model<'a> {
    l: &'a Look,
    c: Canvas,
}

/// What shadows fade to. The terminal's own background is no colour to paint with.
fn ground(t: &Theme) -> Color {
    if t.bg == Color::Reset { t.strip } else { t.bg }
}

impl Model<'_> {
    fn shine(&self, p: Part) -> Shine {
        self.l.parts.iter().find(|x| x.0 == p).map_or(Shine { glow: None, halo: 0.0, focus: false, lit: 0.0 }, |x| x.1)
    }

    /// The four shades of a material, from its colour in full light.
    fn matte(&self, c: Color, id: u16) -> Paint {
        let t = &self.l.theme;
        let shades = [0.72, 0.5, 0.24, 0.0].map(|dark| mix(c, ground(t), dark));
        Paint { shades, light: None, outline: None, id }
    }
    /// One colour that shines by itself.
    fn bright(&self, c: Color, id: u16) -> Paint {
        Paint { shades: [c; 4], light: Some(1.0), outline: None, id }
    }

    /// The body of a part: grey plastic, with an outline that shows a choice.
    fn body(&self, p: Part) -> Paint {
        let (t, s) = (&self.l.theme, self.shine(p));
        // Only a chosen part needs an edge: its colour keeps it apart from the board.
        let edge = (s.focus || s.lit > 0.0).then(|| mix(if s.focus { t.bright } else { t.dim }, t.accent, s.lit));
        let c = mix(t.dim, t.accent, s.lit * 0.45);
        Paint { outline: edge, ..self.matte(if s.focus { mix(c, t.bright, 0.25) } else { c }, part_id(p)) }
    }

    /// A light around a hot part on the board, dithered.
    fn halo(&mut self, p: Part) {
        let s = self.shine(p);
        let Some(c) = s.glow.filter(|_| s.halo > 0.0) else { return };
        let (o, size) = place(p);
        for (wide, light) in [(1.5, 0.35), (0.8, 0.7)] {
            let ground = self.deck();
            let shades = [ground, mix(ground, c, 0.35), mix(ground, c, 0.6), mix(ground, c, 0.8)];
            let paint = Paint { shades, light: Some(light * s.halo), outline: None, id: 1 };
            let (x, z, y) = (o[0] - wide, o[2] - wide, DECK + 0.04 * light);
            self.flat([x, y, z], size[0] + wide * 2.0, size[2] + wide * 2.0, &paint);
        }
    }

    /// The colour of the board: a dark green, as boards are.
    fn deck(&self) -> Color {
        let t = &self.l.theme;
        mix(ground(t), t.green, 0.2)
    }

    /// A rectangle that lies flat, from its corner at the back left.
    fn flat(&mut self, o: V3, w: f32, d: f32, p: &Paint) {
        let at = |x: f32, z: f32| add(o, [x, 0.0, z]);
        self.c.face(&[at(0.0, 0.0), at(0.0, d), at(w, d), at(w, 0.0)], p);
    }

    /// A part as a box, and the place of its lid.
    fn part(&mut self, p: Part) -> (V3, V3) {
        let (o, size) = place(p);
        let paint = self.body(p);
        self.halo(p);
        self.c.cube(o, size, &paint, &paint);
        (add(o, [0.0, size[1] + 0.02, 0.0]), size)
    }

    /// The cap in the middle of a part that shines in the colour of its heat.
    fn cap(&mut self, p: Part, top: V3, size: V3, edge: f32) {
        let t = &self.l.theme;
        // Unknown is grey, not cold.
        let paint = self.bright(self.shine(p).glow.unwrap_or(t.faint), part_id(p) + 1);
        self.flat(add(top, [edge, 0.0, edge]), size[0] - 2.0 * edge, size[2] - 2.0 * edge, &paint);
    }

    fn chassis(&mut self) {
        let t = self.l.theme.clone();
        let shell = Paint { outline: Some(t.dim), ..self.matte(t.faint, 2) };
        let floor = self.matte(mix(t.bg, t.border, 0.7), 1);
        self.c.cube([-HALF, 0.0, BACK], [HALF * 2.0, 0.1, FRONT - BACK], &shell, &floor);
        let (w, d) = (0.7, FRONT - BACK);
        for (o, size) in [
            ([-HALF, 0.0, BACK], [w, WALL, d]),
            ([HALF - w, 0.0, BACK], [w, WALL, d]),
            ([-HALF + w, 0.0, BACK], [HALF * 2.0 - 2.0 * w, WALL, w]),
            ([-HALF + w, 0.0, FRONT - w], [HALF * 2.0 - 2.0 * w, WALL, w]),
        ] {
            self.c.cube(o, size, &shell, &shell);
        }
        // The board ends where the battery begins.
        let deck = self.deck();
        let side = self.matte(mix(deck, t.green, 0.3), 1);
        let top = self.bright(deck, 1);
        self.c.cube([-HALF + 1.2, 0.1, BACK + 1.0], [HALF * 2.0 - 2.4, DECK - 0.1, 16.2], &side, &top);
    }

    /// The lid with its screen. From behind only the frame is there, so it never hides the inside.
    fn lid(&mut self) {
        let t = self.l.theme.clone();
        let up = lid_up();
        let out = [0.0, -up[2], up[1]];
        let hinge = [-HALF, WALL, BACK];
        let at = |x: f32, y: f32, z: f32| add(add(hinge, [x, 0.0, 0.0]), add(scale(up, y), scale(out, z)));
        let (w, e) = (HALF * 2.0, 0.9);
        let frame = Paint { outline: Some(t.dim), ..self.matte(t.faint, 3) };
        for (x, y, wide, high) in [(0.0, 0.0, w, e), (0.0, LID - e, w, e), (0.0, e, e, LID - 2.0 * e), (w - e, e, e, LID - 2.0 * e)] {
            self.c.block(at(x, y, -0.6), [[wide, 0.0, 0.0], scale(up, high), scale(out, 0.6)], &frame, &frame);
        }
        let quad = |x0: f32, y0: f32, x1: f32, y1: f32, z: f32| [at(x0, y0, z), at(x1, y0, z), at(x1, y1, z), at(x0, y1, z)];
        let glass = Paint {
            shades: [t.bg, mix(t.bg, t.blue, 0.12), mix(t.bg, t.blue, 0.22), mix(t.bg, t.blue, 0.3)],
            light: Some(0.38),
            outline: None,
            id: 4,
        };
        self.c.face(&quad(e, e, w - e, LID - e, -0.3), &glass);
        // The load of the processor, as on any monitor.
        let ink = self.bright(mix(t.bg, t.blue, 0.75), 4);
        let (from, high) = (e + 1.4, LID - 2.0 * e - 3.0);
        let each = (w - 2.0 * from) / BARS as f32;
        let screen = &self.l.screen;
        for (i, v) in screen.iter().enumerate() {
            let x = from + (BARS - screen.len().min(BARS) + i) as f32 * each;
            let y = e + 1.2;
            self.c.face(&quad(x, y, x + each * 0.62, y + (*v as f32 / 100.0 * high).max(0.4), -0.25), &ink);
        }
    }

    /// Two copper pipes from the graphics chip over the processor to the fins. They cool down on the way.
    fn cooling(&mut self) {
        let (cpu, gpu) = self.l.temps;
        let t = self.l.theme.clone();
        let y = DECK + 1.35;
        for z in [-7.9, -2.3] {
            let way = [(-13.0, z), (-7.2, z), (-3.0, z), (3.6, z), (6.2, z), (8.6, -10.0), (15.6, -10.0)];
            for (i, w) in way.windows(2).enumerate() {
                let color = if i < 2 { pipe(&t, gpu, i as f32 * 0.3) } else { pipe(&t, cpu, (i as f32 - 2.0) / 4.0) };
                let paint = Paint { shades: [0.5, 0.3, 0.12, 0.0].map(|d| mix(color, t.bg, d)), light: None, outline: None, id: 5 };
                let at = |p: (f32, f32)| [p.0, if p.0 > 6.5 { y - 0.2 } else { y }, p.1 + if p.1 == -10.0 { (z + 5.1) * 0.1 } else { 0.0 }];
                self.c.pipe(at(w[0]), at(w[1]), 0.42, &paint);
            }
        }
        for i in 0..8 {
            let paint = self.matte(t.soft, part_id(Part::Fan) + 3);
            self.c.cube([8.2 + i as f32 * 0.95, DECK, -10.8], [0.5, 1.9, 1.6], &paint, &paint);
        }
    }

    fn fan(&mut self) {
        let t = self.l.theme.clone();
        let (o, size) = place(Part::Fan);
        let body = self.body(Part::Fan);
        let radius = size[0] / 2.0;
        let middle = add(o, [radius, 0.0, radius]);
        self.c.cylinder(middle, radius, size[1], &body, &body);
        let up = add(middle, [0.0, size[1], 0.0]);
        let hole = Paint { outline: None, ..self.bright(mix(t.bg, t.panel, 0.5), part_id(Part::Fan)) };
        self.c.cylinder(up, radius * 0.86, 0.02, &hole, &hole);
        let metal = self.bright(mix(t.soft, t.bg, 0.15), part_id(Part::Fan));
        const BLADES: usize = 6;
        for i in 0..BLADES {
            let turn = (i as f32 + self.l.fan / 4.0) / BLADES as f32 * std::f32::consts::TAU;
            // Against the angle, because the front is where z grows.
            let at = |r: f32, by: f32| add(up, [(turn + by).cos() * radius * r, 0.04, -(turn + by).sin() * radius * r]);
            self.c.face(&[at(0.2, 0.0), at(0.82, -0.25), at(0.82, 0.3), at(0.2, 0.6)], &metal);
        }
        self.c.cylinder(up, radius * 0.24, 0.3, &body, &self.bright(t.dim, part_id(Part::Fan)));
    }

    fn chips(&mut self) {
        let t = self.l.theme.clone();
        // The processor: its cores in the colour of their load.
        let (top, size) = self.part(Part::Cpu);
        if self.l.parts.iter().any(|p| p.0 == Part::Cpu && p.1.glow.is_none()) || self.l.cores.is_empty() || self.l.hot {
            self.cap(Part::Cpu, top, size, 1.2);
        } else {
            let n = self.l.cores.len();
            let across = (n as f32).sqrt().ceil();
            let rows = (n as f32 / across).ceil();
            let (dx, dz) = ((size[0] - 1.6) / across, (size[2] - 1.6) / rows);
            for (i, c) in self.l.cores.iter().enumerate() {
                let (x, z) = ((i % across as usize) as f32, (i / across as usize) as f32);
                let paint = self.bright(*c, part_id(Part::Cpu) + 1);
                self.flat(add(top, [0.8 + x * dx, 0.0, 0.8 + z * dz]), dx, dz, &paint);
            }
        }
        let (top, size) = self.part(Part::Gpu);
        self.cap(Part::Gpu, top, size, 1.5);
        // Its memory chips light up as they fill.
        if let Some(used) = self.l.vram {
            for i in 0..5 {
                let on = used * 5.0 > i as f32 + 0.1;
                let c = if !on || self.l.hot {
                    t.border
                } else if used > 0.9 {
                    t.pink
                } else {
                    t.amber
                };
                let paint = self.matte(c, part_id(Part::Gpu) + 2 + i);
                let (o, _) = place(Part::Gpu);
                self.c.cube([o[0] - 2.4, DECK, o[2] + i as f32 * 1.5], [1.5, 0.6, 1.0], &paint, &paint);
            }
        }
        // The converters before the processor.
        let (o, size) = place(Part::Vrm);
        self.halo(Part::Vrm);
        for i in 0..5 {
            let s = self.shine(Part::Vrm);
            let mut paint = self.matte(mix(s.glow.unwrap_or(t.faint), t.soft, 0.25), part_id(Part::Vrm) + i);
            if s.focus || s.lit > 0.0 {
                paint.outline = self.body(Part::Vrm).outline;
            }
            self.c.cube(add(o, [i as f32 * 1.45, 0.0, 0.0]), [1.0, size[1], size[2]], &paint, &paint);
        }
    }

    /// The memory: as many sticks as there are, their chips lit as far as they are full.
    fn memory(&mut self) {
        let t = self.l.theme.clone();
        let (o, size) = place(Part::Ram);
        let n = self.l.sticks;
        let body = self.body(Part::Ram);
        let deep = size[2] / n as f32;
        self.halo(Part::Ram);
        let chips = 5 * n;
        for s in 0..n {
            let at = add(o, [0.0, 0.0, s as f32 * deep]);
            if !self.l.soldered {
                let own = Paint { id: body.id + 16 * s as u16, ..body };
                self.c.cube(at, [size[0], 0.6, deep - 0.5], &own, &own);
            }
            for i in 0..5 {
                let full = self.l.ram * chips as f32 > (s * 5 + i) as f32 + 0.5;
                // In the colours of heat, a part without a sensor is grey.
                let on = self.shine(Part::Ram).glow.unwrap_or(t.faint);
                let c = if full { mix(on, t.accent, self.shine(Part::Ram).lit * 0.6) } else { t.border };
                let paint = Paint { light: Some(1.0), ..self.matte(c, part_id(Part::Ram) + 100 + i as u16) };
                let from = if self.l.soldered { 0.0 } else { 0.6 };
                self.c.cube(add(at, [0.7 + i as f32 * 2.0, from, 0.35]), [1.4, 0.3, (deep - 1.2).max(0.5)], &paint, &paint);
            }
        }
    }

    fn cards(&mut self) {
        let t = self.l.theme.clone();
        let (o, mut size) = place(Part::Drive);
        if self.l.disk {
            size[1] = 1.4;
        }
        let paint = self.body(Part::Drive);
        self.halo(Part::Drive);
        self.c.cube(o, size, &paint, &paint);
        let top = add(o, [0.0, size[1] + 0.02, 0.0]);
        self.cap(Part::Drive, add(top, [1.0, 0.0, 0.0]), [size[0] - 2.6, 0.0, size[2]], 0.7);
        let light = self.bright(if self.l.blink { t.amber } else { t.border }, part_id(Part::Drive) + 2);
        self.flat(add(top, [size[0] - 1.6, 0.0, 1.0]), 0.9, 0.9, &light);

        let (top, size) = self.part(Part::Net);
        self.cap(Part::Net, top, size, 0.8);
        if self.l.antennas {
            // Two wires to the lid, where the antennas are.
            let wire = self.bright(t.dim, 5);
            for k in [0.0, 0.7] {
                let way = [[13.6 - k, 1.2, 1.2], [16.6 - k * 0.6, 1.4, -1.5], [16.8 - k * 0.6, 1.8, BACK + 0.8]];
                way.windows(2).for_each(|w| self.c.line(w[0], w[1], &wire));
            }
        }
        if let Some((charge, low)) = self.l.charge {
            let (top, size) = self.part(Part::Battery);
            let s = self.shine(Part::Battery);
            let each = (size[0] - 1.6) / 4.0;
            for i in 0..4 {
                let c = if self.l.hot {
                    s.glow.unwrap_or(t.faint)
                } else if charge * 4.0 > i as f32 + 0.5 {
                    if low { t.pink } else { t.green }
                } else {
                    t.border
                };
                let paint = Paint { light: Some(0.8), ..self.matte(c, part_id(Part::Battery) + 1 + i) };
                self.flat(add(top, [1.0 + i as f32 * each, 0.0, 1.0]), each - 0.5, size[2] - 2.0, &paint);
            }
        }
        // The socket of the charger, in the right wall.
        let jack = self.bright(if self.l.plugged { t.green } else { t.dim }, 6);
        self.c.cube([HALF - 0.9, 0.7, -1.0], [1.1, 1.0, 1.6], &jack, &jack);
    }

    /// A line on the board with its dots.
    fn trace(&mut self, kind: Trace, way: &[(f32, f32)], back: bool) {
        let t = &self.l.theme;
        let color = match kind {
            Trace::Battery | Trace::Charger | Trace::Network => t.green,
            Trace::Memory => t.pink,
            Trace::Pcie | Trace::Storage => t.amber,
        };
        let flow = self.l.dots[kind as usize];
        let line = self.bright(mix(t.border, color, if flow.is_some() { 0.3 } else { 0.0 }), 1);
        let spot = self.bright(mix(color, t.bright, 0.35), 7);
        let at = |p: (f32, f32)| [p.0, DECK + 0.05, p.1];
        let mut gone = 0.0;
        let far = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        let long: f32 = way.windows(2).map(|w| far(w[0], w[1])).sum();
        for w in way.windows(2) {
            self.c.line(at(w[0]), at(w[1]), &line);
            let len = far(w[0], w[1]);
            if let Some((moved, every)) = flow {
                let mut s = if back { (long - moved).rem_euclid(every) } else { moved };
                while s < gone + len {
                    if s >= gone {
                        let k = (s - gone) / len;
                        let p = at((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k));
                        self.c.cube(add(p, [-0.35, 0.0, -0.35]), [0.7, 0.35, 0.7], &spot, &spot);
                    }
                    s += every;
                }
            }
            gone += len;
        }
    }

    fn traces(&mut self) {
        if self.l.charge.is_some() {
            self.trace(Trace::Battery, &[(-15.2, 5.8), (-15.2, -0.4), (-5.4, -0.4), (-5.4, -10.0), (-3.2, -10.0)], self.l.charging);
        }
        if self.l.plugged {
            self.trace(Trace::Charger, &[(16.6, -0.2), (5.6, -0.2), (5.6, -10.4), (3.8, -10.4)], false);
        }
        for (i, x) in [-1.6, 0.4, 2.4].into_iter().enumerate() {
            self.trace(Trace::Memory, &[(x, -1.6), (x, 0.4)], i % 2 == 1);
        }
        for z in [-6.2, -4.2] {
            self.trace(Trace::Pcie, &[(-7.0, z), (-3.2, z)], false);
        }
        self.trace(Trace::Storage, &[(-8.0, 0.9), (-8.0, -0.9), (-2.6, -0.9), (-2.6, -1.6)], false);
        self.trace(Trace::Network, &[(11.6, 1.0), (11.6, -0.9), (3.4, -0.9), (3.4, -1.6)], false);
    }
}

fn eye(l: &Look) -> Camera {
    Camera::fit(l.camera.0, l.camera.1, l.camera.2, l.size, &corners())
}

fn render(l: &Look) -> Canvas {
    let mut m = Model { l, c: Canvas::new(l.size.0, l.size.1, eye(l)) };
    m.chassis();
    m.lid();
    m.traces();
    m.chips();
    m.memory();
    m.cards();
    m.fan();
    m.cooling();
    m.c.outlines();
    m.c
}

// ---------------------------------------------------------------- the screen

pub fn draw(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let wide = r.width >= 108 && r.height >= 22;
    let (left, right) = if wide { split(r, r.width - 33 - (r.width - 108) / 8) } else { (r, r) };
    let what = if a.xray.hot { "3D · HEAT MAP" } else { "3D" };
    ui.panel_in(left, &format!("X-RAY · {what}"), if a.xray.paused.is_some() { "paused" } else { "live" }, t.border, bold(t.bright), t.bg);
    let i = inner(left);
    // The part, and in a small window the app, below the picture.
    let lines = 2 - wide as u16;
    let area = Rect { height: i.height.saturating_sub(lines), ..i };
    picture(ui, area);
    let y = area.bottom();
    let part = a.xray.part.map(|p| line(a, p));
    let (name, text) = part.map_or(("", "tab or a click: what a part does right now".into()), |p| (p.0, p.1));
    let x = if name.is_empty() { i.x + 1 } else { ui.text(i.x + 1, y, name, bold(t.bright)) + 1 };
    ui.text_in(x, y, i.right().saturating_sub(x + 1), &text, fg(if name.is_empty() { t.dim } else { t.text }));
    if wide {
        return board::side(ui, right);
    }
    let (name, text) = match (a.beat(), chosen(a).or(selected(a))) {
        (Some(b), _) => (b.0.title.clone(), "esc back".into()),
        (_, Some(app)) => (cut(&app.name, i.width / 3), uses(app)),
        _ => return,
    };
    let x = ui.text(i.x + 1, y + 1, name, bold(if a.touched { t.accent } else { t.soft })) + 1;
    ui.text_in(x, y + 1, i.right().saturating_sub(x + 24), &text, fg(t.dim));
    ui.right(i.right() - 1, y + 1, "pgup/pgdn another app", fg(t.dim));
}

fn picture(ui: &mut Ui, r: Rect) {
    let a = ui.app;
    if r.width < 10 || r.height < 5 {
        return;
    }
    let live = !a.still() && a.away.is_none();
    let now = a.away.unwrap_or(a.now) / STEP * STEP;
    let beat = a.beat();
    let app = chosen(a).filter(|_| beat.is_none());
    let lit = if a.still() { 1.0 } else { fx::part(now.saturating_sub(a.xray.glow_at), super::xray::GLOW) };
    let glow = beat.map(|b| crate::tui::investigate::parts(b.0)).or(app.map(super::xray::lights)).unwrap_or_default();
    let look = look(a, (r.width, r.height * 2), now, beat.map_or(lit, |b| b.1), &glow);
    let v = &a.xray.solid;
    let mut last = v.last.borrow_mut();
    if last.as_ref().is_none_or(|l| l.0 != look) {
        let c = render(&look);
        #[cfg(test)]
        v.drawn.set(v.drawn.get() + 1);
        *last = Some((look, c));
    }
    if let Some((look, c)) = last.as_ref() {
        for x in 0..c.w {
            for y in 0..c.h {
                if let Some(color) = c.color(x, y) {
                    pixel::dot(ui.buf, r.x + x, r.y * 2 + y, color);
                }
            }
        }
        labels(ui, r, look, r.height < 22);
    }
    ui.hit(r, Hit::Model);
    // Only what moves asks for the next picture.
    let moves = a.xray.paused.is_none() && (a.xray.fan.speed > 0.0 || TRACES.iter().any(|k| a.xray.flow(*k).speed > 0.0));
    let moves = moves || v.camera(now, a.still()).1 || app.is_some() && lit < 1.0;
    if live && moves {
        ui.wake(now + STEP);
    }
    if let Some(next) = beat.and_then(|b| b.2) {
        ui.wake(a.now + next);
    }
}

/// The names of the parts, on the model. The chosen part first; names that would cover another are left out.
/// In a small picture only what is chosen or lit has a name.
fn labels(ui: &mut Ui, r: Rect, l: &Look, few: bool) {
    let (a, t) = (ui.app, ui.t());
    let eye = eye(l);
    let mut taken: Vec<Rect> = Vec::new();
    let mut all: Vec<&(Part, Shine)> = l.parts.iter().filter(|p| p.1.focus || if few { p.1.lit > 0.0 } else { p.0 != Part::Vrm }).collect();
    all.sort_by_key(|p| !p.1.focus);
    for (p, s) in all {
        let (o, size) = place(*p);
        let mut name = line(a, *p).0.to_string();
        if let Some(w) = warm(a, *p).filter(|_| l.hot) {
            name = format!("{name} {}", a.degrees(w.0));
        }
        let w = width(&name) + 2;
        let Some((x, y)) = eye.pixel(add(o, [size[0] / 2.0, size[1], size[2] / 2.0])) else { continue };
        let (x, y) = (x - w as f32 / 2.0, y / 2.0);
        if x < 0.0 || y < 0.0 || x as u16 + w > r.width || y as u16 >= r.height {
            continue;
        }
        let at = Rect::new(r.x + x as u16, r.y + y as u16, w, 1);
        let near = Rect { x: at.x.saturating_sub(1), width: w + 2, ..at };
        if taken.iter().any(|q| q.intersects(near)) {
            continue;
        }
        taken.push(at);
        let ink = mix(if s.focus { t.bright } else { t.text }, t.accent, s.lit);
        ui.text(at.x, at.y, format!(" {name} "), bold(ink).bg(if s.focus { t.surface } else { t.bg }));
    }
}

/// What the colours mean and which keys work, under the list of apps.
pub fn legend(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let i = ui.panel(r, "3D VIEW", if a.xray.solid.turning() { "turning" } else { "" });
    for (k, v) in [20.0, 40.0, 60.0, 75.0, 90.0].into_iter().enumerate() {
        ui.text(i.x + 1 + k as u16 * 2, i.y, "██", fg(heat(t, v)));
    }
    let what = if a.xray.hot { "cool to hot" } else { "load: low to high" };
    ui.text_in(i.x + 13, i.y, i.width.saturating_sub(13), what, fg(t.soft));
    let grey = if a.xray.hot { "n/a: no sensor" } else { "no load to show" };
    let rows = [
        (t.faint, "██", grey),
        (t.green, "■", "power, network"),
        (t.pink, "■", "memory"),
        (t.amber, "■", "PCIe, drive"),
        (copper(t), "━━", "heat pipes"),
    ];
    for (k, (c, mark, text)) in rows.into_iter().enumerate() {
        ui.text(i.x + 1, i.y + 1 + k as u16, mark, fg(c));
        ui.text_in(i.x + 5, i.y + 1 + k as u16, i.width.saturating_sub(5), text, fg(t.soft));
    }
    ui.text_in(i.x + 1, i.bottom() - 2, i.width - 1, "drag or arrows turn it", fg(t.dim));
    ui.text_in(i.x + 1, i.bottom() - 1, i.width - 1, "pgup/pgdn picks an app", fg(t.dim));
}
