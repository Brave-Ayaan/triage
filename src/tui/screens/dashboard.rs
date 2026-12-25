//! Live tiles, the grouped app list, shortcuts and the top findings.

use super::{columns, facts, rows, split};
use crate::core::fmt::{dec, size, span};
use crate::core::layout::{Surface, Widget};
use crate::core::model::Severity;
use crate::core::prelude::short_name;
use crate::core::snapshot::{GB, MB, SysSample};
use crate::tui::app::{App, DOCTOR, DashRow, JobKind};
use crate::tui::fx::{self, mix};
use crate::tui::keys::Action;
use crate::tui::layout;
use crate::tui::pixel::{self, Mood};
use crate::tui::ui::{Hit, UP, Ui, bold, cut, fg, width, window};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// From here on processor, graphics, memory, drive and network count as busy. A busy GPU is normal in
/// games, so it has the highest limit. The network has none.
pub const HIGH: [f32; 5] = [80.0, 95.0, 80.0, 90.0, f32::MAX];

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    layout::draw(ui, Surface::Dash, r, wide);
}

/// The Default layout: it follows the size of the window more closely than a grid could.
pub fn places(app: &App, r: Rect, wide: bool) -> Vec<(Widget, Rect)> {
    let show = &app.cfg.dash;
    let height = match r.height {
        _ if !wide => 7,
        ..36 => 10,
        _ => 12,
    };
    let (top, rest) = rows(r, height, 0);
    let tiles = [Widget::Cpu, Widget::Gpu, Widget::Ram, Widget::Disk, Widget::Network];
    let mut out: Vec<(Widget, Rect)> = tiles.into_iter().zip(columns(top, 5, wide as u16)).collect();
    if !wide {
        let (line, below) = rows(rest, show.cores as u16, 0);
        if show.cores {
            out.push((Widget::Cores, line));
        }
        out.push((Widget::Apps, below));
        return out;
    }
    let side = 39 + rest.width.saturating_sub(118).min(80) / 4;
    let any = show.shortcuts || show.findings || show.activity;
    let (left, mut right) = if any { split(rest, rest.width - side) } else { (rest, Rect::ZERO) };
    let (a, b) = rows(left, if show.cores { (rest.height / 4).clamp(7, 9) } else { 0 }, 0);
    if show.cores {
        out.push((Widget::Cores, a));
    }
    out.push((Widget::Apps, b));
    let list = [(show.shortcuts, 8, Widget::Shortcuts), (show.findings, 6, Widget::Findings)];
    for (_, h, w) in list.into_iter().filter(|p| p.0) {
        if right.height >= h {
            let (a, b) = rows(right, h, 0);
            out.push((w, a));
            right = b;
        }
    }
    let robot = if app.cfg.look.mascot { 8 } else { 0 };
    if show.activity && right.height >= robot + 5 {
        let (a, b) = rows(right, right.height - robot, 0);
        out.push((Widget::Activity, a));
        right = b;
    }
    if right.height >= 7 && app.cfg.look.mascot {
        out.push((Widget::Medi, right));
    }
    out
}

pub fn activity(ui: &mut Ui, r: Rect) {
    let inner = ui.panel(r, "ACTIVITY", &format!("{} shows more", ui.app.keys.label(Action::Activity)));
    crate::tui::activity::log(ui, Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner }, false);
}

pub fn gb(b: u64) -> String {
    dec(b as f64 / GB as f64, 1)
}

pub fn speed(b: f32) -> String {
    let m = b as f64 / MB as f64;
    dec(m, if m >= 10.0 { 0 } else { 1 })
}

/// A small line, in full and for narrow tiles.
type Fact = (String, String);

/// The three small lines and the device name of a tile.
fn facts_of(a: &App, i: usize, s: &SysSample) -> ([Fact; 3], String) {
    let same = |s: String| (s.clone(), s);
    let none = || same(String::new());
    let Some(f) = facts(a) else { return Default::default() };
    match i {
        0 => {
            let temp = s.temp_c.map_or(none(), |t| same(a.degrees(t)));
            let ghz = format!("{} GHz", dec(s.mhz as f64 / 1000.0, 1));
            ([same(ghz), temp, (format!("{} threads", f.cpu.threads), format!("{} thr", f.cpu.threads))], short_name(&f.cpu.name))
        }
        1 => {
            let g = f.dedicated_gpu().or(f.gpus.first());
            let (used, all) = (s.vram_used, g.map_or(0, |g| g.vram));
            let short = format!("{}/{} GB", gb(used), dec(all as f64 / GB as f64, 0));
            let vram = if all > 0 { (format!("VRAM {short}"), short) } else { none() };
            let temp = s.gpu_temp.map_or(none(), |v| same(a.degrees(v)));
            let power = match (s.gpu_power, s.gpu_clock) {
                (Some(v), Some(c)) => (format!("{} GHz · {v:.0}% pwr", dec(c.0 as f64 / 1000.0, 1)), format!("{v:.0}% power")),
                (Some(v), None) => (format!("{v:.0}% power"), format!("{v:.0}% pwr")),
                (None, Some(c)) => same(format!("{} GHz", dec(c.0 as f64 / 1000.0, 1))),
                _ => none(),
            };
            ([vram, temp, power], g.map_or(String::new(), |g| short_name(&g.name)))
        }
        2 => {
            let m = &f.ram.modules;
            let comp = if s.compressed > 0 { same(format!("{} comp", gb(s.compressed))) } else { none() };
            let kind = m.first().map_or(String::new(), |x| format!("{} {} · {}", x.kind, x.rated, f.ram.sizes()));
            let all = format!("of {} GB", dec(f.ram.total as f64 / GB as f64, 0));
            ([same(format!("{} GB", gb(s.mem_used))), same(all), comp], kind)
        }
        3 => {
            let free = if a.free > 0 { a.free } else { f.system_volume().map_or(0, |v| v.free) };
            let health = f.system_disk().and_then(|d| d.health.as_ref()).map(|h| 100u32.saturating_sub(h.used_pct));
            let name = format!("{} free{}", size(free), health.map_or(String::new(), |h| format!(" · {h}%")));
            let line = |c, v| (format!("{c} {} MB/s", speed(v)), format!("{c} {}", speed(v)));
            ([line("R", s.read_bps), line("W", s.write_bps), (String::new(), "MB/s".into())], name)
        }
        _ => Default::default(),
    }
}

/// From calm to busy.
pub fn heat(ui: &Ui, v: f32) -> Color {
    let t = ui.t();
    match v {
        ..55.0 => mix(t.blue, t.green, v / 55.0),
        55.0..80.0 => mix(t.green, t.amber, (v - 55.0) / 25.0),
        _ => mix(t.amber, t.pink, (v - 80.0) / 15.0),
    }
}

pub fn tile(ui: &mut Ui, i: usize, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let v = ui.glide(app.values[i]);
    let high = v >= HIGH[i];
    let title = ["CPU", "GPU", "RAM", "DISK", "NET"][i];
    let (border, name) = if high { (t.amber, bold(t.amber)) } else { (t.border, bold(t.bright)) };
    let inner = ui.panel_in(r, title, "", border, name, t.panel);
    if high {
        ui.comet(r, t.pink);
    }
    if high && wide {
        ui.right(r.right() - 1, r.y, " ▲ high ", fg(t.amber));
    }
    let (x, end) = (inner.x + 1, inner.right() - 1);
    let total = app.ram_total();
    let Some(s) = app.live.back().filter(|_| i != 2 || total.is_finite()) else {
        return ui.center(inner, inner.y + inner.height / 2, "reading…", fg(t.dim));
    };
    let (lines, device) = facts_of(app, i, s);
    let most = app.live.iter().map(|s| s.net_bps).fold(MB as f32, f32::max);
    let mut series: Vec<f32> = app
        .live
        .iter()
        .map(|s| match i {
            0 => s.cpu,
            1 => s.gpu,
            2 => s.mem_used as f32 * 100.0 / total,
            3 => s.disk,
            _ => s.net_bps * 100.0 / most,
        })
        .collect();
    // Every column flows from the reading before it, so the graph never jumps.
    let age = app.now.saturating_sub(app.live_at);
    let length = fx::FLOW.min(app.cfg.dash.refresh_ms as u64 * 4 / 5);
    if !app.still() && age < length {
        let done = fx::swing(age as f32 / length as f32);
        for k in (1..series.len()).rev() {
            series[k] = series[k - 1] + (series[k] - series[k - 1]) * done;
        }
        ui.wake(app.now + 25);
    }
    let colors: Vec<Color> = (0..=20).map(|k| if i == 4 { t.blue } else { heat(ui, k as f32 * 5.0) }).collect();
    let ink = |v: f32| colors[((v / 5.0) as usize).min(20)];
    let number = if i == 4 { speed(v) } else { format!("{v:.0}") };
    let updown = format!("↓ {}  ↑ {} MB/s", speed(app.down_bps), speed(app.up_bps));
    if wide {
        let after = ui.big(x, inner.y, &number, if high { t.amber } else { t.bright });
        ui.text_in(after + 1, inner.y + 2, end.saturating_sub(after + 1), if i == 4 { "MB/s" } else { "%" }, bold(t.soft));
        let room = end.saturating_sub(after + 3);
        for (k, (long, short)) in lines.iter().enumerate() {
            let l = if width(long) <= room { long } else { short };
            if width(l) <= room {
                ui.right(end, inner.y + k as u16, l, fg(if k == 0 { t.soft } else { t.dim }));
            }
        }
        let graph = Rect::new(x, inner.y + 3, end - x, inner.height.saturating_sub(4));
        ui.graph(graph, &series, 0, &ink);
        let device = if i == 4 { &updown } else { &device };
        ui.right(end, inner.bottom() - 1, cut(device, end - x), fg(t.dim));
    } else {
        ui.right(
            end,
            inner.y,
            if i == 4 { format!("{number} MB") } else { format!("{number}%") },
            bold(if high { t.amber } else { t.bright }),
        );
        ui.graph(Rect::new(x, inner.y + 1, end - x, 3), &series, 0, &ink);
        let l = match i {
            0 => format!("{} {}", lines[0].1, lines[1].1),
            1 => lines[0].1.clone(),
            2 => format!("{} {}", lines[0].1, lines[1].1),
            3 => device,
            _ => format!("↓{} ↑{}", speed(app.down_bps), speed(app.up_bps)),
        };
        ui.text_in(x, inner.bottom() - 1, end - x, l.trim(), fg(t.dim));
    }
}

/// The logical processors in drawing order, fast ones first, and how many of them are fast.
/// 0 when they are all alike.
fn order(app: &App) -> (Vec<usize>, usize) {
    let fast = facts(app).map(|f| f.cpu.fast.as_slice()).unwrap_or_default();
    let is = |i: usize| fast.get(i).copied().unwrap_or(false);
    let mut v: Vec<usize> = (0..app.cores.len()).collect();
    v.sort_by_key(|i| !is(*i));
    let n = v.iter().filter(|i| is(**i)).count();
    (v, if n == app.cores.len() { 0 } else { n })
}

/// One column per logical processor.
pub fn cores(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let up = if app.uptime_s > 0 { format!("PC on for {}", span(app.uptime_s)) } else { String::new() };
    let inner = ui.panel(r, "PROCESSOR CORES", &up);
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    let (order, fast) = order(app);
    let n = order.len() as u16;
    if n == 0 || inner.height < 4 {
        return ui.center(inner, inner.y + inner.height / 2, "reading…", fg(t.dim));
    }
    let now: Vec<f32> = order.iter().map(|i| ui.glide(app.cores[*i])).collect();
    let gap = if fast > 0 { 2 } else { 0 };
    let each = (w.saturating_sub(gap) / n).clamp(1, 6);
    let bar = if each > 2 { each - 1 } else { each };
    let h = inner.height - 2;
    let place = |k: u16| x + k * each + if fast > 0 && k >= fast as u16 { gap } else { 0 };
    let average = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let busiest = now.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or((0, 0.0), |b| (order[b.0], *b.1));
    let text = if fast > 0 {
        let (p, e) = now.split_at(fast);
        format!("performance {:.0}%   efficiency {:.0}%   busiest: core {} at {:.0}%", average(p), average(e), busiest.0, busiest.1)
    } else {
        format!("average {:.0}%   busiest: core {} at {:.0}%", average(&now), busiest.0, busiest.1)
    };
    let room = (w.saturating_sub(gap) / each) as usize;
    let text = if room < now.len() { format!("{text}   {room} of {} shown", now.len()) } else { text };
    ui.text_in(x, inner.y, w, &text, fg(t.soft));
    for (k, v) in now.iter().enumerate() {
        let at = place(k as u16);
        if at + bar > inner.right() {
            break;
        }
        let c = heat(ui, *v);
        for dx in 0..bar {
            for y in 0..h {
                ui.buf[(at + dx, inner.y + 1 + y)].set_bg(t.strip);
            }
            ui.column(at + dx, inner.y + h, h, v / 100.0, c);
        }
        let hot = order[k] == busiest.0;
        if each >= 3 || k % 4 == 0 {
            ui.text_in(at, inner.bottom() - 1, each.max(2), &order[k].to_string(), fg(if hot { t.bright } else { t.faint }));
        }
    }
}

/// All cores in one row, for small windows.
pub fn core_line(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    ui.fill(r, t.bg);
    let mut x = ui.text(r.x + 1, r.y, "CORES ", bold(t.dim));
    for i in order(app).0 {
        if x + 12 > r.right() {
            break;
        }
        let v = ui.glide(app.cores[i]);
        let c = heat(ui, v);
        x = ui.text(x, r.y, UP[((v / 100.0 * 8.0).round() as usize).clamp(1, 8)], fg(c));
    }
    if app.uptime_s > 0 {
        ui.right(r.right() - 1, r.y, format!("on for {}", span(app.uptime_s)), fg(t.faint));
    }
}

/// A Nerd Font icon for a kind of app.
pub fn icon(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let is = |w: &[&str]| w.iter().any(|w| n.contains(w));
    match () {
        _ if is(&["chrome", "edge", "firefox", "browser", "opera", "vivaldi", "webview", "chromium"]) => "\u{f0ac}",
        _ if is(&["code", "studio", "editor", "idea", "vim", "notepad", "sublime", "zed"]) => "\u{f121}",
        _ if is(&["discord", "chat", "teams", "slack", "whatsapp", "telegram", "message"]) => "\u{f086}",
        _ if is(&["terminal", "console", "powershell", "wezterm", "alacritty", "command", "shell"]) => "\u{f120}",
        _ if is(&["defender", "malware", "security", "antivirus"]) => "\u{f132}",
        _ if is(&["window manager", "desktop"]) => "\u{f2d0}",
        _ if is(&["explorer", "files"]) => "\u{f07b}",
        _ if is(&["onedrive", "drive", "dropbox", "cloud", "sync"]) => "\u{f0c2}",
        _ if is(&["search", "index"]) => "\u{f002}",
        _ if is(&["spotify", "music", "audio", "sound"]) => "\u{f001}",
        _ if is(&["game", "steam", "epic", "xbox"]) => "\u{f11b}",
        _ if is(&["nvidia", "amd", "intel", "driver", "graphics"]) => "\u{f108}",
        _ => "\u{f013}",
    }
}

pub fn apps(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let list = app.dash_rows();
    let names = ["#", "CPU", "RAM", "GPU", "DISK"];
    let info = match (app.typing_filter || !app.filter.is_empty(), wide) {
        (true, _) => format!("filter: {}{}", app.filter, if app.typing_filter { "█" } else { "" }),
        (_, true) => format!("{} processes · grouped by app", app.procs),
        _ => format!("sorted by {}", if app.sort == 0 { "count" } else { names[app.sort] }),
    };
    let inner = ui.panel(r, if wide { "APPS & PROCESSES" } else { "APPS" }, &info);
    // Column ends, from the right edge.
    let e = inner.right();
    let (disk, gpu) = if wide { (e - 3, e - 11) } else { (e, e) };
    // A name needs more room than the small bars.
    let bars = !wide || inner.width >= 70;
    let (ram_bar, cpu_bar) = if wide { (e - 21, e - 35) } else { (e - 15, e - 29) };
    let (ram, cpu) = if bars { (ram_bar - 1, cpu_bar - 1) } else { (e - 17, e - 25) };
    let num = cpu - 9;
    let name = inner.x + if wide { 5 } else { 2 };
    let ends = [num, cpu, ram, gpu, disk];
    ui.text(name - if wide { 2 } else { 0 }, inner.y, "APP", bold(t.dim));
    for (i, n) in names.iter().enumerate().take(if wide { 5 } else { 3 }) {
        if i == app.sort {
            ui.right(ends[i] - 1, inner.y, n, bold(t.soft));
            ui.text(ends[i], inner.y, "▼", fg(t.accent));
        } else {
            ui.right(ends[i], inner.y, n, bold(t.dim));
        }
    }
    let head = 1 + wide as u16;
    let body = Rect { y: inner.y + head, height: inner.height.saturating_sub(head + 1 + wide as u16), ..inner };
    let hint = inner.bottom() - 1;
    if app.live.is_empty() {
        ui.empty(body, &pixel::CHIP, &["Taking the first reading"]);
        return;
    }
    if list.is_empty() {
        ui.empty(body, &[], &["No app matches the filter", "press esc to clear it"]);
        return;
    }
    let total = app.ram_total();
    let top = window(list.len(), app.sel[0], body.height as usize);
    for (k, row) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (k - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(k));
        let on = k == app.sel[0];
        if on {
            ui.select(line);
            ui.text(inner.x, y, "▶", fg(t.accent));
        }
        let (label, n, c, m, g, d, child) = match *row {
            DashRow::App(a) => {
                let a = &app.apps[a];
                if wide {
                    let open = app.open_apps.contains(&a.name);
                    ui.text(inner.x + 1, y, if open { "▾" } else { "▸" }, fg(t.dim));
                    if app.nerd {
                        ui.text(inner.x + 3, y, icon(&a.name), fg(t.soft));
                    }
                }
                (a.name.clone(), a.procs.len(), a.cpu, a.mem, a.gpu, a.disk_bps, false)
            }
            DashRow::Child(a, c) => {
                let p = &app.apps[a].procs[c];
                (p.title.clone().unwrap_or_else(|| p.exe.clone()), 1, p.cpu, p.mem, p.gpu, p.disk_bps, true)
            }
            DashRow::More(a, n) => {
                let rest = &app.apps[a].procs[app.apps[a].procs.len() - n..];
                let sum = |f: &dyn Fn(&crate::core::sampler::ProcRow) -> f32| rest.iter().map(f).sum::<f32>();
                let mem = rest.iter().map(|p| p.mem).sum();
                (format!("{n} more"), n, sum(&|p| p.cpu), mem, sum(&|p| p.gpu), sum(&|p| p.disk_bps), true)
            }
        };
        if child {
            ui.text(inner.x + if wide { 3 } else { 1 }, y, "│", fg(t.border));
        }
        let st = match (on, child) {
            (true, _) => bold(t.bright),
            (_, true) => fg(t.soft),
            _ => fg(t.text),
        };
        let name = name + (child && !wide) as u16;
        ui.text_in(name, y, num.saturating_sub(name + 4), &label, st);
        let ink = |hot: bool| fg(if hot { t.text } else { t.dim });
        ui.right(num, y, n.to_string(), fg(t.dim));
        ui.right(cpu, y, format!("{}%", dec(c as f64, 1)), ink(c >= 1.0));
        if bars {
            ui.mini(cpu_bar, y, c / 20.0);
            ui.mini(ram_bar, y, m as f32 / total * 4.0);
        }
        ui.right(ram, y, format!("{}G", gb(m)), ink(m > GB / 2));
        if wide {
            ui.right(gpu, y, format!("{g:.0}%"), ink(g >= 1.0));
            ui.right(disk, y, dec(d as f64 / MB as f64, 1), ink(d >= 1e5));
        }
    }
    let k = |a| app.keys.label(a);
    let s = if wide {
        format!(
            "enter expand   {} end app   {} what is this?   {} {} sort   {} filter",
            k(Action::EndApp),
            k(Action::WhatIsThis),
            k(Action::SortLeft),
            k(Action::SortRight),
            k(Action::Filter)
        )
    } else {
        format!("enter expand · {} {} sort · {} lists all keys", k(Action::SortLeft), k(Action::SortRight), k(Action::Help))
    };
    ui.text_in(inner.x + 1, hint, inner.width - 2, &s, fg(t.dim));
}

pub fn shortcuts(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let inner = ui.panel(r, "SHORTCUTS", "");
    let safe = match &app.found {
        Some(f) => Some(f.iter().filter(|f| f.info().safe).map(|f| f.bytes()).sum()),
        None => app.scan.as_ref().and_then(|s| s.snapshot.cleanable).map(|c| c.0),
    };
    let watch = app.cfg.scan.watch_seconds;
    let list = [
        (Action::Scan, "Full scan", format!("{} min", (watch + 20).div_ceil(60)), t.dim),
        (Action::QuickScan, "Quick scan", "5 s".into(), t.dim),
        (Action::Clean, "Quick clean", safe.map_or(String::new(), size), t.green),
        (Action::Bench, "Benchmark", "1 min".into(), t.dim),
        (Action::Undo, "Undo last change", String::new(), t.dim),
        (Action::Export, "Arrange panels", String::new(), t.dim),
    ];
    for (i, (a, name, info, c)) in list.into_iter().enumerate().take(inner.height as usize) {
        let y = inner.y + i as u16;
        ui.hit(Rect { y, height: 1, ..inner }, Hit::Do(a));
        let x = ui.key(inner.x + 1, y, app.keys.label(a), if i == 0 { t.accent } else { t.soft });
        ui.text(x + 1, y, name, fg(if ui.app.hover == Some(Hit::Do(a)) { t.bright } else { t.text }));
        ui.right(inner.right() - 1, y, info, fg(c));
    }
}

pub fn findings(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let when = app.scan.as_ref().map_or(String::new(), |s| app.when(s.snapshot.taken));
    let inner = ui.panel(r, "TOP FINDINGS", &when);
    let Some(s) = &app.scan else {
        ui.text(inner.x + 1, inner.y, "Nothing yet.", fg(t.soft));
        let x = ui.text(inner.x + 1, inner.y + 1, "Press ", fg(t.dim));
        let x = ui.text(x, inner.y + 1, app.keys.label(Action::Scan), bold(t.accent));
        ui.text(x, inner.y + 1, " to scan this PC.", fg(t.dim));
        return;
    };
    ui.hit(inner, Hit::Tab(DOCTOR));
    let mut top: Vec<_> = s.findings.iter().filter(|f| f.to_fix()).collect();
    top.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let room = inner.height as usize - 1;
    let shown = top.len().min(if top.len() < room { top.len() } else { room });
    let mut y = inner.y;
    for f in &top[..shown] {
        let (i, c) = ui.icon(f.severity);
        ui.text(inner.x + 1, y, i, bold(c));
        ui.text_in(inner.x + 3, y, inner.width - 4, &f.title, fg(t.text));
        y += 1;
    }
    if shown < room {
        let fine = s.tally().0;
        ui.text(inner.x + 1, y, "✓", fg(t.green));
        ui.text_in(inner.x + 3, y, inner.width - 4, &format!("{fine} checks look fine"), fg(t.soft));
    }
    // On X-RAY, 3 is the 3D view.
    let key = if ui.app.tab == crate::tui::app::XRAY { "1, 3" } else { "3" };
    ui.text(inner.x + 1, inner.bottom() - 1, format!("{key}  open in Doctor"), fg(t.dim));
}

pub fn medi(ui: &mut Ui, r: Rect) {
    let app = ui.app;
    let (bad, warn) = app.scan.as_ref().map_or((0, 0), |s| (s.count(Severity::Problem), s.count(Severity::Warn)));
    let busy = app.live.back().is_some_and(|s| s.cpu >= 85.0);
    let (mood, say) = match (app.job.as_ref().map(|j| j.kind), &app.scan, bad, warn) {
        (Some(JobKind::Clean | JobKind::Free), ..) => (Mood::Clean, "tidying up".to_string()),
        (Some(_), ..) => (Mood::Scan, "on it…".into()),
        _ if busy => (Mood::Hot, "phew, hard work".into()),
        (_, None, ..) => (Mood::Idle, format!("hi! press {}", app.keys.label(Action::Scan))),
        (_, _, 0, 0) => (Mood::Idle, "all good!".into()),
        (_, _, 0, n) => (Mood::Worried, format!("{n} to fix")),
        _ => (Mood::Worried, "please have a look".into()),
    };
    // The bubble stays off the panel to the left.
    ui.medi(r.right() - 17, r.bottom() - 7, mood, &[&cut(&say, r.width.saturating_sub(23))]);
}
