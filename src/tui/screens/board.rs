//! The X-RAY board: an open laptop seen from below, with the live numbers inside each part.

use super::dashboard::{gb, speed};
use super::xray::{
    self, Cell, ENGINES, GLOW, Part, Trace, Use, cells, chosen, engines, heat, hottest, lights, net_name, parts, ram_map, recent, use_color,
};
use super::{facts, xray3d};
use crate::checks::gpu::vram_pressure::spills;
use crate::core::fmt::{dec, size};
use crate::core::layout::{Surface, Widget};
use crate::core::prelude::short_name;
use crate::core::sampler::AppRow;
use crate::core::snapshot::{GB, MB, SysSample};
use crate::tui::fx::{self, mix};
use crate::tui::pixel;
use crate::tui::theme::Theme;
use crate::tui::ui::{Hit, Ui, bold, cut, fg, inner, width};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// Where everything is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Places {
    battery: Rect,
    vrm: Rect,
    cpu: Rect,
    gpu: Rect,
    /// The memory chips of the graphics card.
    vram: Rect,
    fan: Rect,
    fins: Rect,
    dc: Rect,
    drive: Rect,
    ram: Rect,
    net: Rect,
}

/// Places the parts on a board of this size. They grow with it, so there are no large holes.
fn places(r: Rect) -> Places {
    let (w, h) = (r.width, r.height);
    let loose = (h >= 29) as u16;
    let left = (w * 27 / 100).clamp(21, 40);
    let gap = (w / 20).clamp(3, 10);
    let (cx, cw) = (r.x + left + gap, (w * 30 / 100).clamp(23, 50));
    let battery = Rect::new(r.x, r.y, left, 3);
    let gpu = Rect::new(r.x, r.y + 3 + loose, left, (h * 28 / 100).clamp(8, 14));
    let vram = Rect::new(r.x, gpu.bottom() + loose, left, 1);
    let cpu = Rect::new(cx, r.y + 3, cw, vram.y + 1 - r.y - 3);
    let vrm = Rect::new(cx, r.y, cw, 3);
    let fins = Rect::new(r.right() - 4, r.y + 1, 3, cpu.bottom() - r.y - 1);
    let fx = cpu.right() + 3;
    let space = fins.x - 1 - fx;
    // One cell is as wide as half of its height.
    let tall = (space / 2).min(cpu.bottom() - r.y - 2);
    let fan = Rect::new(fx + (space - tall * 2) / 2, r.y, tall * 2, tall);
    let dc = Rect::new(r.right() - 17, cpu.bottom(), 17, 1);
    let low = (h / 3).clamp(9, 14);
    let drive = Rect::new(r.x, r.bottom() - low - loose, left, low);
    let nw = (w * 18 / 100).clamp(14, 28);
    let net = Rect::new(r.right() - nw, drive.y, nw, low);
    let bars = 1 + (h >= 38) as u16;
    let need = 9 + 2 * bars;
    let ram = Rect::new(cx, r.bottom() - need - loose, net.x - 2 - cx, need);
    Places { battery, vrm, cpu, gpu, vram, fan, fins, dc, drive, ram, net }
}

pub fn copper(t: &Theme) -> Color {
    mix(t.amber, t.pink, 0.35)
}

/// The colour of a heat pipe: `along` goes from 0 at the chip to 1 at the fins. It is hot at the
/// chip and always cools down towards the fins. Grey when nobody knows the temperature.
pub fn pipe(t: &Theme, temp: Option<f32>, along: f32) -> Color {
    let Some(c) = temp else { return mix(t.faint, t.border, along) };
    let hot = ((c - 40.0) / 45.0).clamp(0.0, 1.0);
    let dark = mix(copper(t), t.bg, 0.45);
    let start = if hot < 0.5 { mix(dark, copper(t), hot * 2.0) } else { mix(copper(t), t.pink, hot * 2.0 - 1.0) };
    mix(start, dark, along)
}

/// The colour for a temperature.
pub fn warmth(t: &Theme, temp: Option<f32>) -> Color {
    match temp {
        None => t.dim,
        Some(c) if c >= 85.0 => t.pink,
        Some(c) if c >= 70.0 => t.amber,
        Some(_) => t.soft,
    }
}

/// The colour of the board itself.
fn board_color(t: &Theme) -> Color {
    mix(t.bg, t.panel, 0.8)
}

/// Watts and temperatures between the readings, for one drawing.
struct Now<'a> {
    s: SysSample,
    b: crate::core::sampler::Board,
    glow: Vec<Part>,
    app: Option<&'a AppRow>,
    /// How far the glow is, from 0 to 1.
    lit: f32,
    /// The time the picture shows. `None` when nothing may move.
    ms: Option<u64>,
}

/// The outline of a part and its see-through body.
fn body(ui: &mut Ui, n: &Now, r: Rect, p: Part, title: &str, info: &str) -> Rect {
    let t = ui.t();
    let focus = ui.app.xray.part == Some(p);
    let mut line = if focus { t.bright } else { t.faint };
    if n.glow.contains(&p) {
        line = mix(line, t.accent, n.lit);
    }
    let i = ui.panel_in(r, "", "", line, bold(t.soft), board_color(t));
    let ink = mix(board_color(t), t.surface, 0.8);
    for p in i.positions().filter(|p| (p.x - i.x).is_multiple_of(2)) {
        ui.buf[p].set_symbol("░").set_fg(ink);
    }
    ui.text_in(r.x + 1, r.y, r.width - 2, title, bold(if focus { t.bright } else { t.soft }));
    if width(title) + width(info) + 3 <= r.width {
        ui.right(r.right() - 1, r.y, info, bold(t.amber));
    }
    ui.hit(r, Hit::Part(p as usize));
    i
}

pub fn draw(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let ground = board_color(t);
    ui.panel_in(r, "", "", t.border, bold(t.dim), ground);
    let i = inner(r);
    // Faint texture, always at the same places.
    let ink = mix(ground, t.faint, 0.45);
    for p in i.positions().filter(|p| ((p.x as u32 * 73) ^ (p.y as u32 * 151)).is_multiple_of(43)) {
        ui.buf[p].set_symbol("·").set_fg(ink);
    }
    let r = Rect { x: i.x + 1, width: i.width - 2, ..i };
    let beat = a.beat();
    let app = chosen(a).filter(|_| beat.is_none());
    let age = a.now.saturating_sub(a.xray.glow_at);
    let lit = if a.still() { 1.0 } else { fx::part(age, GLOW) };
    if app.is_some() && lit < 1.0 {
        ui.animate();
    }
    if let Some(next) = beat.and_then(|b| b.2) {
        ui.wake(a.now + next);
    }
    let n = Now {
        s: a.live.back().cloned().unwrap_or_default(),
        b: a.xray.board.clone().unwrap_or_default(),
        glow: beat.map(|b| crate::tui::investigate::parts(b.0)).or(app.map(lights)).unwrap_or_default(),
        app,
        lit: beat.map_or(lit, |b| b.1),
        // Behind another window nobody watches, and a game may need the time.
        ms: (!a.still()).then(|| a.xray.now(a.away.unwrap_or(a.now))),
    };
    let p = places(r);
    let shown = parts(a);
    let battery = shown.contains(&Part::Battery);
    traces(ui, &n, &p, r, battery);
    pipes(ui, &n, &p);
    cooler(ui, &n, &p);
    if battery {
        cells_of_battery(ui, &n, p.battery);
    }
    converters(ui, &n, p.vrm);
    processor(ui, &n, p.cpu);
    graphics(ui, &n, &p);
    memory(ui, &n, p.ram);
    drive(ui, &n, p.drive);
    network(ui, &n, p.net);
    if a.xray.hot {
        heat_map(ui, &p, r, battery);
    }
    let what = if a.xray.hot { "HEAT MAP" } else { "X-RAY" };
    let live = format!(" {what} · {} ", if a.xray.paused.is_some() { "paused" } else { "live" });
    ui.text(i.x, i.bottom() - 1, "◯", fg(t.faint));
    ui.right(i.right() - 2, r.bottom(), live, fg(t.faint));
    if !a.still()
        && a.away.is_none()
        && let Some(at) = a.xray.next_step(a.now)
    {
        ui.wake(at);
    }
}

/// Paints every part in the colour of its temperature, with a dithered glow around the hot ones. Parts
/// without a sensor turn grey.
fn heat_map(ui: &mut Ui, p: &Places, area: Rect, battery: bool) {
    let (a, t) = (ui.app, ui.t());
    let ground = board_color(t);
    let mut all = vec![
        (Part::Cpu, p.cpu),
        (Part::Gpu, p.gpu),
        (Part::Gpu, p.vram),
        (Part::Drive, p.drive),
        (Part::Net, p.net),
        (Part::Ram, p.ram),
        (Part::Vrm, p.vrm),
    ];
    if battery {
        all.push((Part::Battery, p.battery));
    }
    let taken: Vec<Rect> = all.iter().map(|x| x.1).chain([p.fan, p.fins, p.dc]).collect();
    for (part, r) in all {
        // The card's sensor sits in its chip. Its memory does not tell.
        let warm = xray::warm(a, part).filter(|_| r != p.vram);
        // The coolest step is as dark as the board, so a cool part starts at the second one.
        let c = warm.map_or(mix(ground, t.faint, 0.6), |w| heat(t, w.1.max(12.0)));
        let glow = warm.map_or(0.0, |w| ((w.1 - 60.0) / 40.0 + 0.2).min(if w.1 < 60.0 { 0.0 } else { 1.0 }).clamp(0.0, 1.0));
        let near = |q: ratatui::layout::Position| {
            let dx = r.x.saturating_sub(q.x).max((q.x + 1).saturating_sub(r.right()));
            let dy = r.y.saturating_sub(q.y).max((q.y + 1).saturating_sub(r.bottom()));
            // A cell is twice as high as it is wide.
            dx.max(dy * 2)
        };
        let wide = Rect { x: r.x.saturating_sub(4), y: r.y.saturating_sub(2), width: r.width + 8, height: r.height + 4 }.intersection(area);
        for q in wide.positions() {
            let far = near(q);
            let cell = &mut ui.buf[q];
            if far == 0 {
                match cell.symbol() {
                    "░" | "·" => cell.set_fg(mix(ground, c, 0.55)),
                    "█" | "██" | "▀" | "▄" | "▌" => cell.set_fg(mix(ground, c, 0.8)).set_bg(ground),
                    "┌" | "┐" | "└" | "┘" | "─" | "│" | "▕" | "▏" | "╭" | "╮" | "╰" | "╯" | "╔" | "╗" | "╚" | "╝" | "═" | "║" | "┏"
                    | "┓" | "┗" | "┛" | "━" | "┃" => cell.set_fg(c),
                    _ => cell,
                };
            } else if glow > 0.0 && far <= 4 && matches!(cell.symbol(), " " | "·") && !taken.iter().any(|r| r.contains(q)) {
                let sign = if far <= 2 { "▒" } else { "░" };
                cell.set_symbol(sign).set_fg(mix(ground, c, glow * (0.7 - far as f32 * 0.12)));
            }
        }
        let text = warm.map_or("n/a".into(), |w| a.degrees(w.0));
        // The memory row holds a longer text, which has to go.
        let text = if r == p.vram { format!("{text:>11}") } else { format!(" {text}") };
        ui.right(r.right() - (part != Part::Ram && r != p.vram) as u16, r.y, text, bold(if warm.is_some() { t.bright } else { t.dim }));
    }
}

/// Draws a line along these corners, and its dots. `back` lets them travel the other way.
fn trace(ui: &mut Ui, n: &Now, points: &[(u16, u16)], kind: Trace, back: bool, area: Rect) {
    let t = ui.t();
    let mut path: Vec<(u16, u16)> = vec![points[0]];
    for w in points.windows(2) {
        let ((mut x, mut y), to) = (w[0], w[1]);
        while (x, y) != to {
            x = (x as i32 + (to.0 as i32 - x as i32).signum()) as u16;
            y = (y as i32 + (to.1 as i32 - y as i32).signum()) as u16;
            path.push((x, y));
        }
    }
    let flow = ui.app.xray.flow(kind);
    let color = match kind {
        Trace::Battery | Trace::Charger | Trace::Network => t.green,
        Trace::Memory => t.pink,
        Trace::Pcie | Trace::Storage => t.amber,
    };
    // More data or watts: faster dots, closer together.
    let every = (12.0 - flow.speed * 0.6).round();
    let moved = n.ms.map_or(0.0, |ms| flow.pos(ms));
    for (i, &(x, y)) in path.iter().enumerate() {
        if !area.contains((x, y).into()) {
            continue;
        }
        let next = path.get(i + 1).copied().unwrap_or((x, y));
        let last = if i > 0 { path[i - 1] } else { (x, y) };
        let sides = |f: fn(i32) -> bool| f(next.0 as i32 - x as i32) || f(last.0 as i32 - x as i32);
        let ends = |f: fn(i32) -> bool| f(next.1 as i32 - y as i32) || f(last.1 as i32 - y as i32);
        let (right, left, down, up) = (sides(|d| d > 0), sides(|d| d < 0), ends(|d| d > 0), ends(|d| d < 0));
        let line = match (left || right, up || down) {
            (true, false) => "─",
            (_, true) if right && down => "┌",
            (_, true) if left && down => "┐",
            (_, true) if right && up => "└",
            (_, true) if left && up => "┘",
            _ => "│",
        };
        if flow.speed <= 0.0 {
            ui.text(x, y, line, fg(t.border));
            continue;
        }
        // How far the last dot is past this cell. It leaves a tail, and lights the cell ahead.
        let i = if back { (path.len() - i) as f32 } else { i as f32 };
        let past = (moved - i).rem_euclid(every);
        let light = if past < 1.0 { 1.0 } else { (1.0 - (past - 1.0) / 4.0).max(0.0) * 0.6 };
        let light = light.max((past - (every - 1.0)).max(0.0) * 0.8);
        ui.text(x, y, if past < 1.0 { "■" } else { line }, fg(mix(t.border, color, light)));
    }
}

fn traces(ui: &mut Ui, n: &Now, p: &Places, r: Rect, battery: bool) {
    let (cpu, right) = (p.cpu, p.cpu.right() + 1);
    let plugged = n.b.battery.is_none_or(|b| b.plugged);
    let charging = n.b.battery.and_then(|b| b.rate_mw).is_some_and(|m| m > 0);
    if battery {
        trace(ui, n, &[(p.battery.right(), r.y + 1), (p.vrm.x, r.y + 1)], Trace::Battery, charging, r);
    }
    let charger = [(p.dc.right() - 1, p.dc.y + 1), (right, p.dc.y + 1), (right, r.y + 1), (cpu.right() - 1, r.y + 1)];
    if plugged {
        trace(ui, n, &charger, Trace::Charger, false, r);
    }
    for k in 1..=4 {
        let x = cpu.x + cpu.width * k / 5;
        trace(ui, n, &[(x, cpu.bottom()), (x, p.ram.y - 1)], Trace::Memory, k % 2 == 0, r);
    }
    for y in [p.gpu.y + 1, p.gpu.bottom() - 2] {
        trace(ui, n, &[(p.gpu.right(), y), (cpu.x - 1, y)], Trace::Pcie, false, r);
    }
    let (x, y) = (p.drive.x + 6, p.vram.y + 2);
    trace(ui, n, &[(x, p.drive.y - 1), (x, y), (cpu.x + 2, y), (cpu.x + 2, cpu.bottom())], Trace::Storage, false, r);
    let (x, y) = (p.net.x + 2, p.dc.y + 2);
    trace(ui, n, &[(x, p.net.y - 1), (x, y), (cpu.right() - 3, y), (cpu.right() - 3, cpu.bottom())], Trace::Network, false, r);
}

/// Two copper pipes: graphics chip, processor, fins.
fn pipes(ui: &mut Ui, n: &Now, p: &Places) {
    let t = ui.t();
    let mid = p.cpu.y * 2 + p.cpu.height;
    for py in [mid - 3, mid + 2] {
        for x in p.gpu.right()..p.cpu.x {
            let along = (x - p.gpu.right()) as f32 / (p.cpu.x - p.gpu.right()) as f32;
            pixel::dot(ui.buf, x, py, pipe(t, n.s.gpu_temp, along * 0.4));
        }
        for x in p.cpu.right()..p.fins.right() {
            let along = (x - p.cpu.right()) as f32 / (p.fins.right() - p.cpu.right()) as f32;
            pixel::dot(ui.buf, x, py, pipe(t, n.s.temp_c, along));
        }
    }
}

/// How much of a fan's pixel is a blade, from 0 to 1. `x`, `y` count from its middle, and the blades
/// look the same again after four quarters of a `turned` step.
fn blade(x: f32, y: f32, radius: f32, turned: f32) -> f32 {
    let far = (x * x + y * y).sqrt() / radius;
    let turn = y.atan2(x) / std::f32::consts::TAU * 7.0 - far * 1.3 - turned / 4.0;
    if far <= 0.3 || far >= 0.88 {
        return 0.0;
    }
    // Soft edges make the turning smooth.
    let at = turn.rem_euclid(1.0);
    ((0.27 - (at - 0.27).abs()) * 9.0 + 0.3).clamp(0.0, 1.0)
}

fn cooler(ui: &mut Ui, n: &Now, p: &Places) {
    let (a, t) = (ui.app, ui.t());
    for x in p.fins.x..p.fins.right() {
        for y in p.fins.y..p.fins.bottom() {
            ui.text(x, y, "┃", fg(mix(t.border, t.faint, (x - p.fins.x) as f32 / 3.0)));
        }
    }
    ui.text(p.fins.x - 1, p.fins.y - 1, "FINS", bold(t.dim));
    let focus = a.xray.part == Some(Part::Fan);
    let (ring, metal, ground) = (if focus { t.bright } else { t.faint }, t.soft, board_color(t));
    let radius = p.fan.height as f32;
    let turned = n.ms.map_or(0.0, |ms| a.xray.fan.pos(ms) % 4.0);
    for px in 0..p.fan.width {
        for py in 0..p.fan.height * 2 {
            let (x, y) = (px as f32 + 0.5 - radius, py as f32 + 0.5 - radius);
            let far = (x * x + y * y).sqrt() / radius;
            let metal_here = blade(x, y, radius, turned);
            let c = match far {
                1.0.. => continue,
                0.9.. => ring,
                ..0.2 => t.dim,
                ..0.3 => t.border,
                _ if metal_here > 0.0 => mix(ground, metal, metal_here),
                _ => {
                    // The pipes shine through between the blades.
                    let under = &ui.buf[(p.fan.x + px, p.fan.y + py / 2)];
                    if matches!(under.symbol(), "▀" | "▄") {
                        continue;
                    }
                    ground
                }
            };
            pixel::dot(ui.buf, p.fan.x + px, p.fan.y * 2 + py, c);
        }
    }
    ui.hit(p.fan, Hit::Part(Part::Fan as usize));
    let x = p.cpu.right() + 3;
    let room = p.fins.x.saturating_sub(x + 1);
    let rpm = n.b.fan_rpm.map_or("FAN · rpm n/a".into(), |r| format!("GPU FAN · {r} rpm"));
    ui.text_in(x, p.fan.bottom(), room, &rpm, fg(if focus { t.bright } else { t.dim }));
    let (text, c) = match hottest(&n.s) {
        Some((name, v)) => (format!("hottest: {name} {}", a.degrees(v)), if v >= 85.0 { t.pink } else { t.amber }),
        None => ("temperatures n/a".into(), t.dim),
    };
    ui.text_in(x, p.fan.bottom() + 1, room, &text, bold(c));
    // The socket of the charger, at the edge of the board.
    {
        let plugged = n.b.battery.is_none_or(|b| b.plugged);
        let text = if plugged { "plugged in ◀" } else { "on battery" };
        ui.right(p.dc.right() - 2, p.dc.y, text, fg(if plugged { t.green } else { t.dim }));
        for y in p.dc.y..p.dc.y + 2 {
            ui.text(p.dc.right() - 1, y, "█", fg(t.soft));
        }
    }
}

fn cells_of_battery(ui: &mut Ui, n: &Now, r: Rect) {
    let t = ui.t();
    let Some(b) = n.b.battery else { return };
    let i = body(ui, n, r, Part::Battery, "BATTERY", "");
    let full = (b.pct as u16 + 12) / 25;
    let c = if b.pct <= 20 && !b.plugged { t.pink } else { t.green };
    for k in 0..4 {
        ui.text(i.x + 1 + k * 2, i.y, "█", fg(if k < full { c } else { t.surface }));
    }
    let rate = match b.rate_mw {
        Some(0) if b.plugged && b.pct >= 95 => "full".into(),
        Some(0) => "0 W".into(),
        Some(m) => format!("{:+.0} W", m as f32 / 1000.0),
        None => "W n/a".into(),
    };
    let rate_color = if b.rate_mw.is_some_and(|m| m < 0) { t.amber } else { t.green };
    ui.right(i.right(), i.y, format!(" {rate}"), fg(rate_color));
    ui.text(i.x + 9, i.y, format!("{}%", b.pct), bold(t.bright));
}

fn converters(ui: &mut Ui, n: &Now, r: Rect) {
    let t = ui.t();
    let focus = ui.app.xray.part == Some(Part::Vrm);
    ui.text(r.x + 3, r.y, "VRM", bold(if focus { t.bright } else { t.soft }));
    let count = (r.width / 4).clamp(4, 9);
    let from = r.x + 3;
    let share = n.b.cpu_w.map(|w| (w / 60.0).min(1.0) * count as f32);
    for k in 0..count {
        let c = share.map_or(t.surface, |s| mix(t.surface, if k == 0 { t.pink } else { t.amber }, (s - k as f32).clamp(0.0, 1.0)));
        ui.text(from + k * 3, r.y + 1, "██", fg(c));
    }
    let text = n.b.cpu_w.map_or("watts n/a".into(), |w| format!("{w:.0} W to the CPU"));
    ui.text_in(r.x + 3, r.y + 2, r.width - 3, &text, fg(if n.b.cpu_w.is_some() { t.amber } else { t.dim }));
    ui.hit(r, Hit::Part(Part::Vrm as usize));
}

fn processor(ui: &mut Ui, n: &Now, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let temp = n.s.temp_c.map_or("temp n/a".into(), |v| a.degrees(v));
    let i = body(ui, n, r, Part::Cpu, "CPU", &temp);
    let count = a.xray.heat.back().map_or(0, Vec::len);
    let loads: Vec<f32> = a.cores.iter().take(count).map(|c| ui.glide(*c)).collect();
    let cpu = facts(a).map(|f| f.cpu.clone()).unwrap_or_default();
    let (big, small) = cells(&loads, &cpu.fast, &cpu.core);
    let edge = (i.width >= 22) as u16;
    let die = Rect { x: i.x + edge, width: i.width - 2 * edge, height: i.height - 1, ..i };
    ui.fill(die, mix(board_color(t), t.surface, 0.5));
    let counts = if small.is_empty() { format!("{} cores", big.len()) } else { format!("{}P+{}E", big.len(), small.len()) };
    let limited = |c: &Cell| c.ids.iter().any(|k| n.b.limits.get(*k).is_some_and(|l| *l > 0.0 && *l < 99.5));
    let ids = n.app.map(|x| x.cores()).unwrap_or_default();
    let mine = |c: &Cell| c.ids.iter().any(|k| ids.get(k).is_some_and(|p| *p >= 1.0));
    let held = big.iter().chain(&small).any(limited);
    let line = format!("{counts} · {} GHz · {:.0}%", dec(n.s.mhz as f64 / 1000.0, 1), n.s.cpu);
    let line = if held { format!("▼ held back · {line}") } else { line };
    let line = if width(&line) > i.width { line.replace(" · ", " ") } else { line };
    ui.text_in(i.x, i.bottom() - 1, i.width, &line, fg(if held { t.amber } else { t.text }));
    if big.is_empty() {
        return ui.center(die, die.y + die.height / 2, "reading…", fg(t.dim));
    }
    // Efficiency cores take one or two rows at the bottom of the die.
    let (w, x0) = (die.width, die.x);
    let row = if small.len() as u16 * 2 <= w { small.len().max(1) as u16 } else { w / 2 };
    let small_rows = (small.len() as u16).div_ceil(row);
    let high = die.height.saturating_sub(small_rows + (small_rows > 0) as u16);
    // Large cells with their numbers if they fit, else small ones.
    let per = if big.len() <= 4 { big.len() as u16 } else { (big.len() as u16).div_ceil((high / 2).max(1)).max(4) };
    let each = w / per;
    let glow = |c: Color| mix(c, t.accent, n.lit * 0.8);
    if each >= 5 {
        let lines = (big.len() as u16).div_ceil(per);
        let step = (high / lines).max(2);
        for (k, c) in big.iter().enumerate() {
            let (x, y) = (x0 + k as u16 % per * each, die.y + k as u16 / per * step);
            for dy in 0..step - 1 {
                ui.text(x, y + dy.min(step - 2), "█".repeat(each as usize - 1), fg(heat(t, c.load)));
            }
            let color = if mine(c) {
                glow(t.text)
            } else if c.load >= 70.0 {
                t.bright
            } else {
                t.dim
            };
            let number = format!("{}{:.0}%", if limited(c) { "▼" } else { "" }, c.load);
            ui.right(x + each - 1, y + step - 1, number, fg(color));
        }
    } else {
        // Many cores: smaller cells without empty rows, so that none is missing.
        let dense = big.len() as u16 > w / 3 * high.div_ceil(2);
        let (wide, step) = if dense { (2, 1) } else { (3, 2) };
        let per = w / wide;
        for (k, c) in big.iter().enumerate() {
            let (x, y) = (x0 + k as u16 % per * wide, die.y + k as u16 / per * step);
            if y < die.y + high {
                let color = if limited(c) {
                    t.amber
                } else if mine(c) {
                    glow(heat(t, c.load))
                } else {
                    heat(t, c.load)
                };
                ui.text(x, y, if dense { "█" } else { "██" }, fg(color));
            }
        }
    }
    let each = (w / row).clamp(1, 4);
    for (k, c) in small.iter().enumerate() {
        let (x, y) = (x0 + k as u16 % row * each, die.bottom() - small_rows + k as u16 / row);
        // The dark cells of idle cores must still show on the die.
        let color = if limited(c) {
            t.amber
        } else if mine(c) {
            glow(heat(t, c.load))
        } else {
            mix(t.border, heat(t, c.load), 0.8)
        };
        ui.text(x, y, if each > 1 { "█".repeat(each as usize - 1) } else { "▌".into() }, fg(color));
    }
}

/// A row of a part: a name, a small meter and a value.
fn meter(ui: &mut Ui, i: Rect, y: u16, name: &str, part: f32, value: &str, c: Color) {
    if y >= i.bottom() {
        return;
    }
    let t = ui.t();
    ui.text(i.x + 1, y, name, fg(if part > 0.005 { t.text } else { t.dim }));
    let x = i.x + 9;
    let w = i.right().saturating_sub(x + 6);
    let on = (part.clamp(0.0, 1.0) * w as f32).ceil() as u16;
    for k in 0..w {
        ui.text(x + k, y, if k < on { "▄" } else { "·" }, fg(if k < on { c } else { t.border }));
    }
    ui.right(i.right(), y, format!(" {value}"), fg(if part > 0.005 { t.text } else { t.dim }));
}

fn graphics(ui: &mut Ui, n: &Now, p: &Places) {
    let (a, t) = (ui.app, ui.t());
    let list = facts(a).map(|f| f.gpus.as_slice()).unwrap_or_default();
    let g = list.get(a.xray.gpu);
    // The sensor belongs to the dedicated card. The other chip is a part of the CPU.
    let own = g.is_some_and(|g| g.dedicated) || list.len() < 2;
    let temp = xray::sensors(a).0.map_or(String::new(), |v| a.degrees(v));
    let name = g.map_or("GPU".into(), |g| {
        let s = short_name(&g.name);
        let short = s.trim_start_matches("GeForce ").trim_start_matches("Radeon ").replace(" Laptop GPU", "").replace(" Laptop", "");
        cut(&format!("GPU · {short}"), p.gpu.width - 7)
    });
    let i = body(ui, n, p.gpu, Part::Gpu, &name, &temp);
    let luid = g.map_or(0, |g| g.luid);
    let all = engines(&n.b, luid);
    let step = if i.height >= 11 { 2 } else { 1 };
    let mut best = (0, 0.0);
    for (k, (e, v)) in ENGINES.iter().zip(all).enumerate() {
        let x = v.unwrap_or(0.0);
        if x > best.1 {
            best = (k, x);
        }
        let c = if x >= 80.0 {
            t.pink
        } else if x >= 30.0 {
            t.amber
        } else {
            t.soft
        };
        let text = v.map_or("n/a".into(), |v| format!("{v:.0}%"));
        meter(ui, i, i.y + k as u16 * step, e.1, x / 100.0, &text, c);
    }
    let same = |x: &&AppRow| x.gpu >= 1.0 && x.engine().to_lowercase().replace([' ', '_'], "").starts_with(ENGINES[best.0].0);
    let on = |x: &&AppRow| x.procs.iter().any(|p| p.gpu > 0.0 && p.gpu_luid == luid);
    let who = a.apps.iter().filter(on).filter(same).max_by(|x, y| x.gpu.total_cmp(&y.gpu));
    if let Some(w) = who.filter(|_| best.1 >= 1.0) {
        ui.text_in(i.x + 1, i.bottom() - 1, i.width - 1, &format!("{} ← {}", ENGINES[best.0].1.to_lowercase(), w.name), fg(t.amber));
    }
    // The memory chips light up as they fill.
    let (total, used, more) = {
        let v = n.b.vram.iter().find(|v| v.0 == luid).copied().unwrap_or_default();
        (g.map_or(0, |g| g.vram), v.1, v.2)
    };
    let r = p.vram;
    let glow = n.glow.contains(&Part::Gpu);
    if own && total >= GB {
        let chips = ((r.width - 13) / 3).clamp(2, 8);
        ui.text(r.x + 1, r.y, "VRAM", fg(if glow { mix(t.dim, t.accent, n.lit) } else { t.dim }));
        for k in 0..chips {
            let fill = (used as f32 / total as f32 * chips as f32 - k as f32).clamp(0.0, 1.0);
            let hot = if used as f32 > total as f32 * 0.9 { t.pink } else { t.amber };
            ui.text(r.x + 6 + k * 3, r.y, "██", fg(mix(t.surface, hot, fill)));
        }
        // Full: what does not fit is in the PC's memory.
        let (text, c) = if spills(used, more, total) {
            (format!(" ▸+{} RAM", gb(more)), t.pink)
        } else {
            (format!(" {}/{} GB", gb(used), dec(total as f64 / GB as f64, 0)), t.text)
        };
        ui.right(r.right(), r.y, text, fg(c));
    } else {
        ui.text_in(r.x + 1, r.y, r.width - 1, &format!("uses {} GB of the RAM", gb(used + more)), fg(t.dim));
    }
}

fn memory(ui: &mut Ui, n: &Now, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let Some(f) = facts(a).filter(|f| f.ram.total > 0) else { return };
    let focus = a.xray.part == Some(Part::Ram);
    let m = &f.ram.modules;
    let title = if m.is_empty() { "RAM".into() } else { format!("RAM · {}", f.ram.sizes()) };
    let lit = n.glow.contains(&Part::Ram);
    let c = if focus {
        t.bright
    } else if lit {
        mix(t.soft, t.accent, n.lit)
    } else {
        t.soft
    };
    ui.text(r.x, r.y, &title, bold(c));
    ui.right(r.right(), r.y, "GB", fg(t.dim));
    ui.hit(r, Hit::Part(Part::Ram as usize));
    let name = n.app.map(|x| x.name.as_str()).filter(|_| lit);
    let map = ram_map(f.ram.total, &n.s, &n.b, &a.apps, name);
    let slots = if m.len() == 1 { 1 } else { 2u16 };
    let high = (r.height - 9) / 2;
    let w = r.width - 4;
    // The memory runs through the first slot and on through the second.
    let long = (w * slots) as f64;
    let mut ends = Vec::new();
    let mut sum = 0u64;
    for (_, bytes, _) in &map {
        sum += bytes;
        ends.push(sum as f64 / f.ram.total as f64 * long);
    }
    for slot in 0..slots {
        let y = r.y + 1 + slot * (high + 1);
        ui.text(r.x, y, ["A", "B"][slot as usize], fg(t.dim));
        for dy in 0..high {
            ui.text(r.x + 2, y + dy, "▕", fg(t.faint));
            ui.text(r.x + 3 + w, y + dy, "▏", fg(t.faint));
        }
        for x in 0..w {
            let at = (slot * w + x) as f64 + 0.5;
            let k = ends.iter().position(|e| at < *e).unwrap_or(map.len() - 1);
            let mut c = use_color(t, map[k].2);
            if name == Some(map[k].0.as_str()) {
                c = mix(c, t.accent, n.lit);
            }
            for py in 0..high * 2 {
                // Free memory is a checkerboard.
                let c = if map[k].2 == Use::Free && (x + py) % 2 == 0 { board_color(t) } else { c };
                pixel::dot(ui.buf, r.x + 3 + x, y * 2 + py, c);
            }
        }
    }
    let y = r.y + 2 + slots * (high + 1);
    let half = r.width / 2;
    for (k, (what, bytes, u)) in map.iter().enumerate().take(8) {
        let (x, y) = (r.x + k as u16 / 4 * half, y + k as u16 % 4);
        ui.text(x, y, if *u == Use::Free { "░" } else { "■" }, fg(use_color(t, *u)));
        let mine = name == Some(what.as_str());
        ui.text_in(x + 2, y, half.saturating_sub(9), what, fg(if mine { t.accent } else { t.soft }));
        ui.right(x + half - 2, y, gb(*bytes), fg(t.text));
    }
    let open = f.ram.total.saturating_sub(n.s.mem_used);
    let line = format!("{} GB in use · {} GB really available", gb(n.s.mem_used), gb(open));
    let short = format!("{} used · {} available", gb(n.s.mem_used), gb(open));
    ui.text_in(r.x, r.bottom() - 1, r.width, if width(&line) <= r.width { &line } else { &short }, bold(t.bright));
}

fn drive(ui: &mut Ui, n: &Now, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let f = facts(a);
    let nvme = f.and_then(|f| f.system_disk()).is_some_and(|d| d.bus.eq_ignore_ascii_case("nvme"));
    let i = body(ui, n, r, Part::Drive, if nvme { "SSD · M.2" } else { "DRIVE" }, "");
    let part = |v: f32| (xray::byte_speed(v) / 12.0).min(1.0);
    for (k, (name, v)) in [("read", n.s.read_bps), ("write", n.s.write_bps)].into_iter().enumerate() {
        meter(ui, i, i.y + k as u16, name, part(v), &format!("{}M", speed(v)), if k == 0 { t.soft } else { t.amber });
    }
    let mut by: Vec<&AppRow> = a.apps.iter().filter(|x| x.disk_bps >= 2e4).collect();
    by.sort_by(|x, y| y.disk_bps.total_cmp(&x.disk_bps));
    let y = i.y + 3 - (i.height < 8) as u16;
    ui.text_in(i.x + 1, y, i.width - 1, if by.is_empty() { "nobody uses the drive" } else { "using it now" }, fg(t.dim));
    for (k, x) in by.iter().enumerate().take(i.bottom().saturating_sub(y + 2) as usize) {
        let y = y + 1 + k as u16;
        let what = if x.write_bps * 2.0 > x.disk_bps { " writes" } else { " reads" };
        ui.text_in(i.x + 1, y, i.width.saturating_sub(9), &x.name, fg(t.text));
        ui.right(i.right(), y, what, fg(t.dim));
    }
    let busy = n.s.read_bps + n.s.write_bps >= 1e4;
    // The light goes on and off while the drive works.
    let on = busy && (n.ms.is_none_or(|ms| (ms / 332).is_multiple_of(2)));
    ui.text(i.x + 1, i.bottom() - 1, "●", fg(if on { t.amber } else { t.border }));
    let health = f.and_then(|f| f.system_disk()).and_then(|d| d.health.as_ref()).map(|h| 100u32.saturating_sub(h.used_pct));
    let text = format!("{} free{}", size(a.free), health.map_or(String::new(), |h| format!(" · {h}%")));
    ui.text_in(i.x + 3, i.bottom() - 1, i.width - 3, &text, fg(t.text));
    if busy && a.xray.paused.is_none() && !a.still() {
        ui.wake((a.now / 332 + 1) * 332);
    }
}

fn network(ui: &mut Ui, n: &Now, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let name = net_name(a);
    if name == "WI-FI" {
        for (x, top) in [(r.right() - 6, "╿"), (r.right() - 3, "╿")] {
            ui.text(x, r.y - 1, "│", fg(t.soft));
            ui.text(x, r.y - 2, top, fg(t.soft));
        }
    }
    let i = body(ui, n, r, Part::Net, name, "");
    let most = a.xray.net.iter().map(|x| x.0.max(x.1)).fold(MB as f32 / 10.0, f32::max);
    // Name, value and graph for each way, then two lines about connections.
    let high = (i.height.saturating_sub(4) / 2).max(1);
    let graph = high - 1;
    let mut y = i.y;
    for (k, (what, c, v)) in [("▼ down", t.green, a.down_bps), ("▲ up", t.amber, a.up_bps)].into_iter().enumerate() {
        let w = i.width - 2;
        let text = format!("{} MB/s", speed(v));
        ui.text(i.x + 1, y, what, bold(c));
        ui.text_in(i.x + 1, y + 1, w, &text, fg(t.text));
        let past = recent(a.xray.net.iter().map(|x| [x.0, x.1][k] / most), w);
        for (x, v) in past.iter().enumerate().filter(|_| graph > 0) {
            ui.column(i.right() - 1 - past.len() as u16 + x as u16, y + 1 + graph, graph, *v, c);
        }
        y += 1 + high;
    }
    let conns: u32 = a.apps.iter().map(|x| x.conns).sum();
    ui.text_in(i.x + 1, i.bottom() - 2, i.width - 1, &format!("{conns} conns"), fg(t.text));
    let top = a.apps.iter().max_by(|x, y| x.net_bps.total_cmp(&y.net_bps)).filter(|x| x.net_bps >= 1e3);
    let text = top.map_or("quiet".into(), |x| format!("top: {}", x.name));
    ui.text_in(i.x + 1, i.bottom() - 1, i.width - 1, &text, fg(t.dim));
}

/// The list of apps and what the traces mean.
pub fn side(ui: &mut Ui, r: Rect) {
    if ui.app.tour.is_some() {
        return crate::tui::tour::panel(ui, r);
    }
    crate::tui::layout::draw(ui, Surface::Side, r, true);
}

/// The column of the Default layout.
pub fn side_places(r: Rect) -> Vec<(Widget, Rect)> {
    let (list, legend) = super::rows(r, r.height.saturating_sub(10), 0);
    vec![(Widget::Busiest, list), (Widget::Traces, legend)]
}

/// What the colours mean.
pub fn legend(ui: &mut Ui, legend: Rect) {
    let t = ui.t();
    if ui.app.xray.hot && !xray3d::shown(ui.app) {
        let i = ui.panel(legend, "HEAT", "");
        let steps = [("cool", 20.0), ("mild", 40.0), ("warm", 60.0), ("hot", 75.0), ("near its limit", 90.0)];
        for (k, (text, v)) in steps.into_iter().enumerate() {
            ui.text(i.x + 1, i.y + k as u16, "███", fg(heat(t, v)));
            ui.text_in(i.x + 5, i.y + k as u16, i.width.saturating_sub(5), text, fg(t.soft));
        }
        ui.text(i.x + 1, i.y + 5, "░░░", fg(t.faint));
        ui.text_in(i.x + 5, i.y + 5, i.width.saturating_sub(5), "n/a: no sensor", fg(t.dim));
        ui.text_in(i.x + 1, i.bottom() - 1, i.width - 1, "h goes back", fg(t.dim));
        return;
    }
    if crate::tui::investigate::legend(ui, legend) {
        return;
    }
    if xray3d::shown(ui.app) {
        return xray3d::legend(ui, legend);
    }
    let i = ui.panel(legend, "TRACES", "");
    let rows = [
        (t.green, "■ ─", "power · network"),
        (t.pink, "■ ─", "memory (by CPU load)"),
        (t.amber, "■ ─", "PCIe (by GPU) · drive"),
        (copper(t), "━━━", "heat pipe: hot → cool"),
        (t.amber, "▼", "core that is held back"),
    ];
    for (k, (c, mark, text)) in rows.into_iter().enumerate() {
        ui.text(i.x + 1, i.y + k as u16, mark, fg(c));
        ui.text_in(i.x + 5, i.y + k as u16, i.width.saturating_sub(5), text, fg(t.soft));
    }
    ui.text_in(i.x + 1, i.bottom() - 2, i.width - 1, "faster: more data, watts", fg(t.dim));
    ui.text_in(i.x + 1, i.bottom() - 1, i.width - 1, "↑↓ lights an app's parts", fg(t.dim));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_never_overlap() {
        for w in 73..190 {
            for h in 26..60 {
                let r = Rect::new(3, 4, w, h);
                let p = places(r);
                let all = [p.battery, p.vrm, p.cpu, p.gpu, p.vram, p.fan, p.fins, p.dc, p.drive, p.ram, p.net];
                for (i, a) in all.iter().enumerate() {
                    assert_eq!(a.intersection(r), *a, "part {i} leaves a board of {w} x {h}: {p:?}");
                    assert!(all[i + 1..].iter().all(|b| a.intersection(*b).is_empty()), "part {i} at {w} x {h}: {p:?}");
                }
                // Room for the traces between the upper and the lower parts.
                assert!(p.ram.y >= p.cpu.bottom() + 2 && p.net.y >= p.dc.y + 3 && p.fan.height >= 8, "{w} x {h}: {p:?}");
            }
        }
    }

    #[test]
    fn pipes_cool_down_towards_the_fins() {
        let t = Theme::default();
        let red = |c: Color| if let Color::Rgb(r, ..) = c { r } else { 0 };
        for temp in [45.0, 60.0, 90.0] {
            let v: Vec<u8> = [0.0, 0.3, 0.6, 1.0].map(|x| red(pipe(&t, Some(temp), x))).into();
            assert!(v.windows(2).all(|w| w[0] >= w[1]), "{temp}: {v:?}");
        }
        assert_eq!(pipe(&t, Some(95.0), 0.0), t.pink);
        assert!(red(pipe(&t, Some(45.0), 0.0)) < red(pipe(&t, Some(80.0), 0.0)));
        // An unknown temperature is grey, not cold.
        assert_eq!(pipe(&t, None, 0.0), t.faint);
    }

    #[test]
    fn the_fan_turns_and_comes_around() {
        let shape = |k: f32| (0..400).map(|i| blade((i % 20) as f32 - 9.5, (i / 20) as f32 - 9.5, 10.0, k)).collect::<Vec<_>>();
        let all: Vec<_> = (0..4).map(|k| shape(k as f32)).collect();
        (0..4).for_each(|i| (0..i).for_each(|j| assert_ne!(all[i], all[j])));
        let same = shape(4.0).iter().zip(&all[0]).all(|(a, b)| (a - b).abs() < 0.01);
        assert!(same, "after four quarters it looks the same again");
    }
}
