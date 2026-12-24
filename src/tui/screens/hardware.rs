//! A read-only spec sheet.

use super::{facts, rows, split};
use crate::core::fmt::{ago, dec, size, span, whole};
use crate::core::prelude::{driver_version, short_name};
use crate::core::snapshot::Snapshot;
use crate::tui::pixel;
use crate::tui::ui::{Ui, bold, cut, fg};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// Pieces of one line, each with its colour.
type Line = Vec<(String, Color)>;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let Some(s) = facts(ui.app) else {
        let inner = ui.panel(r, "HARDWARE", "");
        return ui.empty(inner, &pixel::CHIP, &["Reading your hardware"]);
    };
    let last = if wide { 5 } else { 3 };
    let (grid, system) = rows(r, r.height - last, 0);
    let art: [(&str, &[&str]); 6] = [
        ("PROCESSOR", &pixel::CHIP),
        ("GRAPHICS", &pixel::CARD),
        ("MEMORY", &pixel::RAM),
        ("STORAGE", &pixel::SSD),
        ("DISPLAY", &pixel::SCREEN),
        ("BATTERY", &pixel::BATTERY),
    ];
    let mut rest = grid;
    for pair in 0..3 {
        let (line, below) = rows(rest, rest.height / (3 - pair as u16), 0);
        rest = below;
        let (a, b) = split(line, (line.width - 1) / 2);
        for (k, c) in [a, b].into_iter().enumerate() {
            let (title, art) = art[pair * 2 + k];
            let inner = ui.panel(c, title, "");
            let gap = (inner.height >= 7) as u16;
            let x = if wide {
                ui.sprite(inner.x + 1, inner.y + gap, art);
                if title == "BATTERY" {
                    charge(ui, inner.x + 1, inner.y + gap, s);
                }
                inner.x + 13
            } else {
                inner.x + 1
            };
            let step = 1 + (inner.height >= 6) as u16;
            for (i, l) in card(ui, pair * 2 + k, s).into_iter().enumerate() {
                let y = inner.y + gap + i as u16 * step;
                if y >= inner.bottom() {
                    break;
                }
                let mut x = x;
                for (text, c) in l {
                    let room = inner.right().saturating_sub(x + 1);
                    x = ui.text(x, y, cut(&text, room), if i == 0 { bold(c) } else { fg(c) });
                }
            }
        }
    }
    let inner = ui.panel(system, "SYSTEM", "");
    let p = &s.pc;
    let line =
        format!("{} {} · BIOS {} ({}) · {} build {} · up {}", p.maker, p.model, p.bios, p.bios_date, p.os, p.build, span(p.uptime_s));
    ui.text_in(inner.x + 1, inner.y, inner.width - 2, line.trim(), fg(t.text));
    if wide {
        let note = "computer name and serial number are left out of copies and exports unless you choose to include them";
        ui.text_in(inner.x + 1, inner.y + 1, inner.width - 2, note, fg(t.dim));
    }
}

/// Fills the battery icon as far as it is charged.
fn charge(ui: &mut Ui, x: u16, y: u16, s: &Snapshot) {
    if s.battery.is_none() {
        return;
    }
    let (t, percent) = (ui.t(), s.power.percent.unwrap_or(0));
    let c = if percent < 20 { t.pink } else { t.green };
    for i in 0..(6 * percent as u16).div_ceil(100) {
        pixel::dot(ui.buf, x + 1 + i, y * 2 + 2, c);
        pixel::dot(ui.buf, x + 1 + i, y * 2 + 3, c);
    }
}

fn card(ui: &Ui, i: usize, s: &Snapshot) -> Vec<Line> {
    let t = ui.t();
    let clock = ui.app.clock;
    let main = |s: String| vec![(s, t.bright)];
    let sub = |s: String| vec![(s, t.soft)];
    match i {
        0 => {
            let c = &s.cpu;
            let mix = if c.fast_cores > 0 && c.fast_cores < c.cores {
                format!(" ({} P + {} E)", c.fast_cores, c.cores - c.fast_cores)
            } else {
                String::new()
            };
            let name = c.name.replace("(R)", "").replace("(TM)", "").replace("  ", " ");
            vec![
                main(name),
                sub(format!("{} cores{mix} · {} threads", c.cores, c.threads)),
                sub(format!("{} GHz base · {} MB cache", dec(c.base_mhz as f64 / 1000.0, 1), c.cache_mb)),
            ]
        }
        1 => {
            let mut g: Vec<_> = s.gpus.iter().collect();
            g.sort_by_key(|g| !g.dedicated);
            let mut v: Vec<Line> = g
                .iter()
                .take(2)
                .enumerate()
                .map(|(i, g)| {
                    let mem = if g.dedicated { format!(" · {}", whole(g.vram)) } else { " (integrated)".into() };
                    let l = g.name.replace("(R)", "") + &mem;
                    if i == 0 { main(l) } else { sub(l) }
                })
                .collect();
            if let Some(g) = g.first().filter(|g| !g.driver.is_empty()) {
                let old = clock - g.driver_date > 365 * 86_400;
                let mut l = sub(format!("driver {} · ", driver_version(g)));
                l.push((ago(g.driver_date, clock), if old { t.amber } else { t.soft }));
                v.push(l);
            }
            v
        }
        2 => {
            let m = &s.ram.modules;
            let Some(first) = m.first() else { return vec![main(whole(s.ram.total))] };
            let channels = match (m.len(), s.ram.channels()) {
                (1, _) => ("one module".to_string(), t.amber),
                (_, Some(1)) => ("one channel".into(), t.amber),
                (_, Some(2)) => ("dual channel".into(), t.bright),
                (_, Some(n)) => (format!("{n} channels"), t.bright),
                (n, None) => (format!("{n} modules"), t.bright),
            };
            let all: u64 = m.iter().map(|m| m.size).sum();
            let mut top = main(format!("{} {} · {} × {} · ", whole(all), first.kind, m.len(), whole(first.size)));
            top.push(channels);
            let slow = first.configured > 0 && first.speed() < first.rated;
            let mut speed = sub(format!("rated {} MT/s · ", first.rated));
            speed.push((format!("running {} MT/s", first.speed()), if slow { t.amber } else { t.soft }));
            let slots: Vec<_> = m.iter().map(|m| m.slot.as_str()).collect();
            let kind = if first.soldered { "soldered".to_string() } else { format!("slots {} of {}", slots.join(" + "), s.ram.slots) };
            vec![top, speed, sub(kind)]
        }
        3 => {
            let mut v = Vec::new();
            if let Some(d) = s.system_disk().or(s.disks.first()) {
                let kind = match d.ssd {
                    Some(true) => "SSD",
                    Some(false) => "hard drive",
                    None => "drive",
                };
                v.push(main(format!("{} {} {kind} · {}", whole(d.size), d.bus, d.model)));
                if let Some(h) = &d.health {
                    let left = 100u32.saturating_sub(h.used_pct);
                    let mut l = sub("health ".into());
                    l.push((format!("{left}%"), if left < 20 || h.critical { t.pink } else { t.soft }));
                    l.push((format!(" · {} TB written", dec(h.written_tb as f64, 0)), t.soft));
                    v.push(l);
                } else {
                    v.push(sub(ui.app.keys.own("health: press A in the Doctor to read it")));
                }
            }
            let free: Vec<_> = s.volumes.iter().take(3).map(|v| format!("{}: {} free", v.letter, size(v.free))).collect();
            v.push(sub(free.join(" · ")));
            v
        }
        4 => {
            let Some(d) = s.displays.first() else { return vec![main("no display found".into())] };
            let mut top = main(format!("{} × {} · ", d.width, d.height));
            let slow = d.hz + 1 < d.max_hz;
            top.push((format!("{} Hz", d.hz), if slow { t.amber } else { t.bright }));
            if slow {
                top.push((format!(" of {} Hz", d.max_hz), t.soft));
            }
            let more = s.displays.len() - 1;
            let mut line = format!("scaling {}%", d.scale);
            if more > 0 {
                line += &format!(" · {more} more display{}", if more == 1 { "" } else { "s" });
            }
            vec![top, sub(line), sub(format!("connected to {}", short_name(&d.adapter)))]
        }
        _ => {
            let Some(b) = &s.battery else {
                return vec![main("no battery".into()), sub("this PC always runs on mains power".into())];
            };
            let wh = |m: u32| dec(m as f64 / 1000.0, if m.is_multiple_of(1000) { 0 } else { 1 });
            let design = b.design_mwh.max(1) as u64;
            // A new battery often holds a little more than it was designed for.
            let left = ((b.full_mwh as u64 * 100 + design / 2) / design).min(100);
            let ink = if left < 80 { t.amber } else { t.bright };
            // Some batteries report numbers without a unit.
            let top = if b.relative {
                vec![(format!("holds {left}% of its original charge"), ink)]
            } else {
                let mut top = main(format!("{} Wh design · ", wh(b.design_mwh)));
                top.push((format!("{} Wh now ({left}%)", wh(b.full_mwh)), ink));
                top
            };
            let state = match s.power.rate_mw {
                Some(mw) if mw > 0 => format!("charging at {} W", mw / 1000),
                Some(mw) if mw < 0 => format!("using {} W", -mw / 1000),
                _ => s.power.percent.map_or("charge unknown".into(), |p| format!("{p}% charged")),
            };
            let cycles = if b.cycles > 0 { format!("{} cycles · ", b.cycles) } else { String::new() };
            vec![top, sub(format!("{cycles}{}", if s.power.on_ac { "plugged in" } else { "on battery" })), sub(state)]
        }
    }
}
