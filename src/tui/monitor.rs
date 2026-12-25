//! Monitor mode: the PC as a hospital's patient monitor. The traces are functions of time and of
//! the readings so far, so a wave never changes its shape while it moves to the left.

use super::app::App;
use super::fx::{mix, swing};
use super::keys::Action;
use super::pixel::{self, Mood, dot, huge_width};
use super::screens::dashboard::{HIGH, gb};
use super::theme::Depth;
use super::ui::{Ui, bold, fg, width};
use crate::core::bottleneck::HEAT;
use crate::core::energy;
use crate::core::fmt::dec;
use crate::core::sampler::Sample;
use crate::core::snapshot::{HOT_C, Hold, SysSample};
use crate::core::stress::{CPU_C, GPU_C, HW_THERMAL};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::collections::VecDeque;

/// The traces move one pixel to the left in this time. Everything else that moves keeps the same beat.
const STEP: u64 = 50;
/// Each half of a blinking alarm.
const BLINK: u64 = 500;
/// One heartbeat, a pixel per step: the parts a doctor calls P, Q, R, S and T.
const BEAT: [f32; 24] = [
    0.0, 0.0, 0.0, 0.07, 0.14, 0.14, 0.07, 0.0, 0.0, -0.08, 0.45, 1.0, 0.35, -0.28, 0.0, 0.0, 0.0, 0.08, 0.16, 0.22, 0.22, 0.16, 0.08, 0.0,
];
/// Steps of one breath.
const BREATH: u64 = 64;

#[derive(Default)]
pub struct Monitor {
    pub open: bool,
    /// When each reading came, with the processor's and graphics' load in percent. NaN is unknown.
    pub log: VecDeque<(u64, [f32; 2])>,
    /// Revolutions a minute of the graphics card's fan.
    pub fan: Option<u32>,
}

impl Monitor {
    pub fn sample(&mut self, s: &Sample, now: u64) {
        self.log.push_back((now, if s.sys.blind { [f32::NAN; 2] } else { [s.sys.cpu, s.sys.gpu] }));
        self.fan = s.board.as_ref().and_then(|b| b.fan_rpm);
        if self.log.len() > 240 {
            self.log.pop_front();
        }
    }
}

impl App {
    /// The monitor hides the other screens, so only the keys that make sense on it do something.
    pub fn monitor_key(&mut self, k: &KeyEvent) -> bool {
        if !self.monitor.open {
            return false;
        }
        match (k.code, self.keys.find(k)) {
            // The key that opened it may still be down.
            _ if self.held => {}
            (KeyCode::Esc, _) | (_, Some(Action::Monitor)) => self.monitor.open = false,
            (_, Some(a @ (Action::Help | Action::Quit))) => self.act(a),
            _ => {}
        }
        true
    }
}

/// How bad it is, and what to call it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Alarm {
    /// Pink instead of amber.
    bad: bool,
    label: &'static str,
}

fn over(v: f32, amber: f32, pink: f32, label: &'static str) -> Option<Alarm> {
    (v >= amber).then_some(Alarm { bad: v >= pink, label })
}

/// The alarms of processor, graphics, memory, and of the two temperatures. The limits are the ones that
/// the Dashboard, the checks and the stress lab use. A chip that says it slows down because of heat knows
/// its own limit best.
fn alarms(s: &SysSample, ram: f32) -> [Option<Alarm>; 5] {
    // Where the Dashboard's colours reach pink. A full graphics card is normal in games.
    const FULL: f32 = 95.0;
    let reasons = s.nvidia.as_ref().and_then(|n| n.reasons).unwrap_or(0);
    let slowed = |yes: bool, bad: bool, label| yes.then_some(Alarm { bad, label });
    [
        over(s.cpu, HIGH[0], FULL, "CPU LOAD HIGH").filter(|_| !s.blind),
        over(s.gpu, HIGH[1], f32::MAX, "GPU LOAD HIGH").filter(|_| !s.blind),
        over(ram, HIGH[2], FULL, "RAM USE HIGH"),
        slowed(s.hold() == Some(Hold::Heat), true, "PC TOO HOT").or(over(s.temp_c.unwrap_or(0.0), HOT_C, CPU_C, "PC TEMP HIGH")),
        slowed(reasons & HW_THERMAL != 0, true, "GPU TOO HOT")
            .or(over(card_temp(s).unwrap_or(0.0), GPU_C, GPU_C, "GPU TEMP HIGH"))
            .or(slowed(reasons & HEAT != 0 && s.card >= 50.0, false, "GPU TOO HOT")),
    ]
}

fn card_temp(s: &SysSample) -> Option<f32> {
    s.gpu_temp.or(s.nvidia.as_ref().map(|n| n.temp_c as f32)).filter(|c| *c > 0.0)
}

/// One number of the monitor.
struct Readout {
    name: &'static str,
    unit: &'static str,
    /// `None` is a number this PC does not give.
    value: Option<String>,
    note: String,
    ink: Color,
    alarm: Option<Alarm>,
}

/// Processor, graphics, memory, temperature, watts, fan, and every alarm: there is one place for two temperatures.
fn readouts(app: &App) -> ([Readout; 6], Vec<Alarm>) {
    let t = &app.theme;
    let last = app.live.back();
    let s = last.cloned().unwrap_or_default();
    let total = app.ram_total();
    let ram = s.mem_used as f32 * 100.0 / total;
    let all = if last.is_some() { alarms(&s, ram) } else { [None; 5] };
    let [cpu, gpu, memory, zone, card] = all;
    let whole = |v: Option<f32>| v.filter(|_| last.is_some()).map(|v| format!("{v:.0}"));
    let ghz = |mhz: f32| if mhz > 0.0 { format!("{} GHz", dec(mhz as f64 / 1000.0, 1)) } else { String::new() };
    // The unit stands next to the name.
    let degrees = |c: f32| app.degrees(c).split('°').next().unwrap_or_default().to_string();
    // The PC's own sensor comes first, unless only the graphics card is hot or has a sensor.
    let hot = card.is_some() && zone.is_none_or(|z| card.is_some_and(|c| c.bad && !z.bad));
    let (temp, note, heat) = match (s.temp_c, card_temp(&s)) {
        (Some(z), Some(c)) if hot => (Some(c), format!("GPU · PC {}°", degrees(z)), card),
        (Some(z), Some(c)) => (Some(z), format!("PC · GPU {}°", degrees(c)), zone),
        (Some(z), None) => (Some(z), "PC sensor".into(), zone),
        (None, Some(c)) => (Some(c), "graphics card".into(), card.or(zone)),
        (None, None) => (None, String::new(), zone.or(card)),
    };
    let laptop = app.facts.as_ref().is_some_and(|f| f.pc.laptop);
    let draw = energy::draw(last.into_iter(), laptop);
    let watts = match &draw {
        Some(d) if d.battery => "PC, measured",
        Some(_) => "PC, estimate",
        None => "",
    };
    let r = |name, unit, value, note, ink, alarm| Readout { name, unit, value, note, ink, alarm };
    let ram_known = total.is_finite().then_some(ram);
    let fan = app.monitor.fan;
    let list = [
        r("CPU", "%", whole((!s.blind).then_some(s.cpu)), ghz(s.mhz), t.green, cpu),
        r("GPU", "%", whole((!s.blind).then_some(s.gpu)), s.gpu_clock.map_or(String::new(), |c| ghz(c.0)), t.blue, gpu),
        r("RAM", "%", whole(ram_known), ram_known.map_or(String::new(), |_| format!("{} GB used", gb(s.mem_used))), t.violet, memory),
        r("TEMP", if app.cfg.look.temperature == "f" { "°F" } else { "°C" }, temp.map(degrees), note, t.bright, heat),
        r("POWER", "W", whole(draw.map(|d| d.watts)), watts.into(), t.text, None),
        r("FAN", "rpm", fan.map(|f| f.to_string()), fan.map_or("", |_| "graphics card").into(), t.soft, None),
    ];
    (list, all.into_iter().flatten().collect())
}

/// The time the traces show, and when they move again. They step once a second with "reduce motion",
/// and while the window is in the background.
fn beat(app: &App) -> (u64, u64) {
    let step = if app.still() || app.away.is_some() { 1000 } else { STEP };
    let now = app.now / step * step;
    (now, now + step)
}

/// The load a wave gets that starts at `time`: the newest reading before it.
fn load(log: &VecDeque<(u64, [f32; 2])>, which: usize, time: u64) -> Option<f32> {
    log.iter().rev().find(|x| x.0 <= time).map(|x| x.1[which]).filter(|x| !x.is_nan())
}

/// Low loads get more room than high ones, so a resting PC still shows a pulse.
fn height(load: f32) -> f32 {
    (load / 100.0).clamp(0.0, 1.0).sqrt()
}

struct Wave {
    /// 0 is the processor, 1 the graphics chip.
    which: usize,
    ink: Color,
    steps: u64,
    /// Parts of the area above and below the resting line.
    up: f32,
    down: f32,
    shape: fn(u64) -> f32,
    filled: bool,
}

/// Paper with a grid and a scale, and one wave that moves over it from right to left.
fn trace(ui: &mut Ui, r: Rect, w: &Wave) {
    let r = r.intersection(ui.buf.area);
    if r.width < 12 || r.height < 2 {
        return;
    }
    let (app, t) = (ui.app, ui.t());
    let (top, tall) = (r.y * 2, (r.height * 2 - 1) as f32);
    let zero = top as f32 + tall * w.up / (w.up + w.down);
    let row = |v: f32| (zero - v * (zero - top as f32)).round().clamp(top as f32, top as f32 + tall) as u16;
    // Without colours nothing could be told from the wave.
    let paper = app.depth != Depth::None;
    let r = if paper { Rect { x: r.x + 4, width: r.width - 4, ..r } } else { r };
    let grid = mix(t.bg, t.surface, 0.55);
    if paper {
        for (v, name) in [(100.0, "100"), (25.0, " 25"), (0.0, "  0")] {
            let py = row(height(v));
            ui.text(r.x - 4, py / 2, name, fg(t.faint));
            (0..r.width).step_by(2).for_each(|x| dot(ui.buf, r.x + x, py, grid));
        }
        for x in (7..r.width).step_by(8) {
            (top..top + r.height * 2).step_by(2).for_each(|py| dot(ui.buf, r.x + x, py, grid));
        }
    }
    let (now, next) = beat(app);
    ui.wake(next);
    let from = app.monitor.log.front().map_or(u64::MAX, |x| x.0);
    let level = |back: u64| {
        let at = (now / STEP).checked_sub(back)?;
        let start = at / w.steps * w.steps * STEP;
        // A wave that began before the first reading rests. One without a known load is not drawn.
        let load = if start < from { 0.0 } else { load(&app.monitor.log, w.which, start)? };
        (at * STEP >= from).then(|| row(height(load) * (w.shape)(at % w.steps)))
    };
    let mut before = level(r.width as u64);
    for x in 0..r.width {
        let back = (r.width - 1 - x) as u64;
        let Some(y) = level(back) else {
            before = None;
            continue;
        };
        let old = before.replace(y).unwrap_or(y);
        // The past fades, and the newest pixels glow.
        let ink = if back < 2 { t.bright } else { mix(w.ink, t.bg, back as f32 / r.width as f32 * 0.45) };
        if w.filled && paper {
            (y + 1..=row(0.0)).for_each(|py| dot(ui.buf, r.x + x, py, mix(t.bg, w.ink, 0.18)));
        }
        // A line without gaps: from next to the last pixel to this one.
        let (a, b) = if old < y { (old + 1, y) } else { (y, y.max(old.saturating_sub(1))) };
        (a..=b).for_each(|py| dot(ui.buf, r.x + x, py, ink));
    }
}

/// The heartbeat of the processor, from any 12 x 2 cells up. It needs readings in `App::monitor`, which come
/// by themselves while the sampler runs.
pub fn pulse(ui: &mut Ui, r: Rect) {
    let ink = ui.t().green;
    trace(ui, r, &Wave { which: 0, ink, steps: BEAT.len() as u64, up: 0.78, down: 0.22, shape: |i| BEAT[i as usize], filled: false });
}

/// The breath of the graphics chip: in quickly, out slowly.
fn breath(ui: &mut Ui, r: Rect) {
    let shape = |i| match i as f32 / BREATH as f32 {
        p if p < 0.4 => swing(p / 0.4),
        p => swing((1.0 - p) / 0.6),
    };
    let ink = ui.t().blue;
    trace(ui, r, &Wave { which: 1, ink, steps: BREATH, up: 0.94, down: 0.06, shape, filled: true });
}

/// A number with its name, and the alarm in place of the name. The digits have `scale` pixels to a dot.
fn readout(ui: &mut Ui, r: Rect, v: &Readout, scale: u16, lit: bool) {
    let t = ui.t();
    let color = v.alarm.map(|a| if a.bad { t.pink } else { t.amber });
    let end = r.right() - 1;
    match (v.alarm, color) {
        (Some(a), Some(c)) => {
            let c = if lit { c } else { mix(c, t.bg, 0.45) };
            let pad = if width(a.label) + 2 < r.width { " " } else { "" };
            ui.text_in(r.x, r.y, r.width, &format!("{pad}{}{pad}", a.label), bold(t.ink).bg(c));
        }
        _ => {
            ui.text(r.x, r.y, v.name, bold(v.ink));
            ui.right(end, r.y, v.unit, fg(t.dim));
        }
    }
    let rows = (5 * scale).div_ceil(2);
    let ink = color.map_or(v.ink, |c| if lit { c } else { mix(c, t.bg, 0.6) });
    let y = r.y + 1 + (r.height.saturating_sub(2 + rows)) / 2;
    match &v.value {
        Some(s) => {
            let x = end.saturating_sub(huge_width(s.len() as u16, scale));
            pixel::huge(ui.buf, x, y * 2 + (scale % 2), s, scale, ink);
        }
        None => {
            let x = end.saturating_sub(huge_width(2, scale));
            pixel::huge(ui.buf, x, y * 2 + (scale % 2), "--", scale, t.border);
        }
    }
    let note = if v.value.is_none() && !ui.app.live.is_empty() { "n/a" } else { &v.note };
    if r.height >= rows + 2 && width(note) < r.width {
        ui.right(end, r.y + r.height - 1, note, fg(t.dim));
    }
}

/// A thin line with a name on it.
fn rule(ui: &mut Ui, r: Rect, name: &str, ink: Color) {
    let t = ui.t();
    ui.text(r.x, r.y, "─".repeat(r.width as usize), fg(t.border));
    if !name.is_empty() {
        ui.text(r.x + 1, r.y, format!(" {name} "), bold(ink));
    }
}

pub fn draw(ui: &mut Ui, area: Rect) {
    let (app, t) = (ui.app, ui.t());
    let (list, on) = readouts(app);
    let (now, next) = beat(app);
    ui.wake(next);
    // Without motion an alarm stays lit.
    let lit = app.still() || app.away.is_some() || (now / BLINK).is_multiple_of(2);

    let worried = !on.is_empty();
    header(ui, Rect { height: 1, ..area }, on, lit);
    let body = Rect { x: area.x + 1, y: area.y + 1, width: area.width - 2, height: area.height - 1 };

    // The numbers below: as large as three digits, and four for the fan, fit next to Medi.
    let medi = if app.cfg.look.mascot { 17 } else { 0 };
    let room = body.width - medi;
    let need = |s: u16| 3 * (huge_width(3, s) + 3) + huge_width(4, s) + 2;
    let most = if body.height >= 44 { 3 } else { 2 };
    let small = (1..=most).rev().find(|s| need(*s) <= room && body.height >= 12 * s + 3).unwrap_or(1);
    let low = ((5 * small).div_ceil(2) + 3).max(8);
    let spare = (room - need(small).min(room)) / 4;
    let bottom = Rect { y: body.bottom() - low, height: low, ..body };
    rule(ui, bottom, "", t.border);
    let mut x = bottom.x;
    for (i, v) in list[2..].iter().enumerate() {
        let w = huge_width(if i == 3 { 4 } else { 3 }, small) + 2 + spare;
        readout(ui, Rect::new(x, bottom.y + 1, w, low - 1), v, small, lit);
        x += w + 1;
        if i < 3 {
            (bottom.y + 1..bottom.bottom()).for_each(|y| _ = ui.text(x - 2, y, "│", fg(t.border)));
        }
    }
    if medi > 0 {
        let mood = if worried { Mood::Worried } else { Mood::Idle };
        let ms = if app.still() { 0 } else { app.away.unwrap_or(now) };
        pixel::medi(ui.buf, t, body.right() - 16, (bottom.bottom() - 7) * 2, mood, ms);
    }

    // The two traces above, each with its number.
    let above = body.height - low;
    let mut y = body.y;
    for (i, name) in ["PULSE · CPU LOAD", "BREATH · GPU LOAD"].into_iter().enumerate() {
        let h = if i == 0 { above.div_ceil(2) } else { above / 2 };
        let r = Rect { y, height: h, ..body };
        let large = ((h - 3) * 2 / 5).clamp(1, 4);
        let large = (1..=large).rev().find(|s| huge_width(3, *s) + 2 <= body.width * 3 / 10).unwrap_or(1);
        let side = (huge_width(3, large) + 2).max(16);
        rule(ui, Rect { height: 1, ..r }, name, list[i].ink);
        let wave = Rect::new(r.x, r.y + 1, r.width - side - 1, h - 1);
        if i == 0 {
            pulse(ui, wave)
        } else {
            breath(ui, wave)
        }
        readout(ui, Rect::new(r.right() - side, r.y + 1, side, h - 1), &list[i], large, lit);
        y += h;
    }
}

/// The name, every alarm with its label, and the time.
fn header(ui: &mut Ui, r: Rect, mut on: Vec<Alarm>, lit: bool) {
    let (app, t) = (ui.app, ui.t());
    ui.fill(r, t.strip);
    let x = ui.text(r.x + 1, r.y, "PC MONITOR", bold(t.bright)) + 3;
    let time = app.time(app.clock);
    ui.right(r.right() - 1, r.y, &time, fg(t.dim));
    let room = (r.right() - 2).saturating_sub(x + width(&time) + 1);
    on.sort_by_key(|a| !a.bad);
    let Some(first) = on.first() else {
        let s = if app.live.is_empty() { "reading…" } else { "no alarms" };
        ui.text(x, r.y, s, fg(if app.live.is_empty() { t.dim } else { t.green }));
        return;
    };
    let c = if first.bad { t.pink } else { t.amber };
    let s: Vec<&str> = on.iter().map(|a| a.label).collect();
    ui.text_in(x, r.y, room, &format!(" ! {} ", s.join(" · ")), bold(t.ink).bg(if lit { c } else { mix(c, t.bg, 0.45) }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::snapshot::Nvidia;

    #[test]
    fn alarms_start_at_the_limits_of_the_other_screens() {
        let of = |f: &dyn Fn(&mut SysSample), ram| {
            let mut s = SysSample { limit_pct: 100.0, ..Default::default() };
            f(&mut s);
            alarms(&s, ram).map(|a| a.map(|a| (a.label, a.bad)))
        };
        let none = [None; 5];
        assert_eq!(of(&|s| (s.cpu, s.gpu, s.temp_c, s.gpu_temp) = (79.0, 94.0, Some(89.0), Some(89.0)), 79.0), none);
        assert_eq!(of(&|_| {}, 0.0), none, "missing numbers are no alarm");
        assert_eq!(of(&|s| (s.cpu, s.blind) = (100.0, true), 0.0), none);
        assert_eq!(of(&|s| s.cpu = 80.0, 0.0)[0], Some(("CPU LOAD HIGH", false)));
        assert_eq!(of(&|s| s.cpu = 95.0, 0.0)[0], Some(("CPU LOAD HIGH", true)));
        assert_eq!(of(&|s| s.gpu = 100.0, 0.0)[1], Some(("GPU LOAD HIGH", false)));
        assert_eq!(of(&|_| {}, 80.0)[2], Some(("RAM USE HIGH", false)));
        assert_eq!(of(&|s| s.temp_c = Some(90.0), 0.0)[3], Some(("PC TEMP HIGH", false)));
        assert_eq!(of(&|s| s.temp_c = Some(97.0), 0.0)[3], Some(("PC TEMP HIGH", true)));
        assert_eq!(of(&|s| (s.limit_pct, s.zone.0) = (70.0, true), 0.0)[3], Some(("PC TOO HOT", true)));
        assert_eq!(of(&|s| s.gpu_temp = Some(90.0), 0.0)[4], Some(("GPU TEMP HIGH", true)));
        // A card with a lower limit of its own.
        let card = |reasons| Some(Nvidia { temp_c: 83, reasons: Some(reasons), ..Default::default() });
        assert_eq!(of(&|s| (s.card, s.nvidia) = (90.0, card(0x20)), 0.0)[4], Some(("GPU TOO HOT", false)));
        assert_eq!(of(&|s| (s.card, s.nvidia) = (90.0, card(HW_THERMAL)), 0.0)[4], Some(("GPU TOO HOT", true)));
        assert_eq!(of(&|s| (s.card, s.nvidia) = (90.0, card(0x04)), 0.0)[4], None);
    }

    #[test]
    fn a_wave_keeps_the_load_it_started_with() {
        let mut log: VecDeque<_> = [(1000, [20.0, 5.0]), (2000, [60.0, 9.0])].into();
        assert_eq!([999, 1000, 1999, 2000, 9000].map(|t| load(&log, 0, t)), [None, Some(20.0), Some(20.0), Some(60.0), Some(60.0)]);
        log.push_back((3000, [90.0, 1.0]));
        assert_eq!((load(&log, 0, 2500), load(&log, 1, 3000)), (Some(60.0), Some(1.0)));
        log.push_back((4000, [f32::NAN; 2]));
        assert_eq!(load(&log, 0, 4000), None);
        assert_eq!([0.0, 25.0, 100.0, 140.0].map(height), [0.0, 0.5, 1.0, 1.0]);
    }
}
