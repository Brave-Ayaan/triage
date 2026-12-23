//! Live tiles, the grouped app list, shortcuts and the top findings.

use super::{columns, facts, rows, split};
use crate::core::fmt::{dec, size, whole};
use crate::core::model::Severity;
use crate::core::prelude::short_name;
use crate::core::snapshot::{GB, SysSample};
use crate::tui::app::{App, DashRow};
use crate::tui::keys::Action;
use crate::tui::pixel::{self, Mood};
use crate::tui::ui::{Hit, Ui, bold, cut, fg, window};
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let (top, rest) = rows(r, if wide { 11 } else { 7 }, 0);
    for (i, c) in columns(top, 4, wide as u16).into_iter().enumerate() {
        tile(ui, i, c, wide);
    }
    if !wide {
        return apps(ui, rest, false);
    }
    let (left, right) = split(rest, rest.width - 39 - rest.width.saturating_sub(118).min(80) / 4);
    apps(ui, left, true);
    let (a, right) = rows(right, 8, 0);
    shortcuts(ui, a);
    let (b, right) = rows(right, 6, 0);
    findings(ui, b);
    if right.height >= 7 {
        medi(ui, right);
    }
}

fn gb(b: u64) -> String {
    dec(b as f64 / GB as f64, 1)
}

fn speed(b: f32) -> String {
    let m = b as f64 / 1e6;
    dec(m, if m >= 10.0 { 0 } else { 1 })
}

/// The three small lines and the device name of a tile.
fn facts_of(a: &App, i: usize, s: &SysSample) -> ([String; 3], String) {
    let none = String::new;
    let Some(f) = facts(a) else { return Default::default() };
    match i {
        0 => {
            let temp = s.temp_c.map_or(none(), |t| format!("{t:.0}°C"));
            let ghz = format!("{} GHz", dec(s.mhz as f64 / 1000.0, 1));
            ([ghz, temp, format!("{} threads", f.cpu.threads)], short_name(&f.cpu.name))
        }
        1 => {
            let g = f.dedicated_gpu().or(f.gpus.first());
            let (used, all) = (s.vram_used, g.map_or(0, |g| g.vram));
            let vram = if all > 0 { format!("VRAM {}/{} GB", gb(used), dec(all as f64 / GB as f64, 0)) } else { none() };
            let temp = s.gpu_temp.map_or(none(), |v| format!("{v:.0}°C"));
            let power = s.gpu_power.map_or(none(), |v| format!("{v:.0}% power"));
            ([vram, temp, power], g.map_or(none(), |g| short_name(&g.name)))
        }
        2 => {
            let m = &f.ram.modules;
            let comp = if a.compressed > 0 { format!("comp {} GB", gb(a.compressed)) } else { none() };
            let kind = m.first().map_or(none(), |x| format!("{} {} · {} × {}", x.kind, x.rated, m.len(), whole(x.size)));
            ([format!("{}/{} GB", gb(s.mem_used), gb(f.ram.total)), comp, format!("commit {:.0} GB", s.commit as f64 / GB as f64)], kind)
        }
        _ => {
            let free = f.system_volume().map_or(none(), |v| format!("{}: {} free", v.letter, size(v.free)));
            let name = f.system_disk().map_or(none(), |d| match &d.health {
                Some(h) => format!("{} · health {}%", d.bus, 100u32.saturating_sub(h.used_pct)),
                None => format!("{} {}", d.bus, if d.ssd == Some(true) { "SSD" } else { "" }),
            });
            ([format!("R {} MB/s", speed(s.read_bps)), format!("W {} MB/s", speed(s.write_bps)), free], name)
        }
    }
}

fn tile(ui: &mut Ui, i: usize, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let (v, next) = if app.still() { (app.values[i].get(u64::MAX).0, None) } else { app.values[i].get(app.now) };
    next.into_iter().for_each(|n| ui.wake(n));
    // A busy GPU is normal in games, so it has the highest limit.
    let high = v >= [80.0, 95.0, 70.0, 80.0][i];
    let title = ["CPU", "GPU", "RAM", "DISK"][i];
    let (border, name) = if high { (t.amber, bold(t.amber)) } else { (t.border, bold(t.bright)) };
    let inner = ui.panel_in(r, title, "", border, name, t.panel);
    if high && wide {
        ui.right(r.right() - 1, r.y, " ▲ high ", fg(t.amber));
    }
    let (x, end) = (inner.x + 1, inner.right() - 1);
    let Some(s) = app.live.back() else {
        for y in inner.y + 1..inner.bottom() - 1 {
            ui.text(x, y, "░".repeat((end - x) as usize), fg(t.surface));
        }
        return;
    };
    let (lines, device) = facts_of(app, i, s);
    let series: Vec<f32> = app
        .live
        .iter()
        .map(|s| match i {
            0 => s.cpu,
            1 => s.gpu,
            2 => s.mem_used as f32 * 100.0 / facts(app).map_or(1, |f| f.ram.total).max(1) as f32,
            _ => s.disk,
        })
        .collect();
    let ink = |v: f32| match i {
        0 if v > 80.0 => t.pink,
        2 if high => t.amber,
        _ => t.soft,
    };
    let number = format!("{v:.0}");
    if wide {
        let after = ui.big(x, inner.y, &number, t.bright);
        ui.text(after + 1, inner.y + 2, "%", bold(t.soft));
        for (k, l) in lines.iter().enumerate() {
            let room = end.saturating_sub(after + 3);
            ui.right(end, inner.y + k as u16, cut(l, room), fg(if k == 0 { t.soft } else { t.dim }));
        }
        ui.graph(Rect::new(x, inner.y + 4, end - x, 4), &series, 0, &ink);
        ui.right(end, inner.bottom() - 1, cut(&device, end - x), fg(t.dim));
    } else {
        ui.right(end, inner.y, format!("{number}%"), bold(if high { t.amber } else { t.bright }));
        ui.graph(Rect::new(x, inner.y + 1, end - x, 3), &series, 0, &ink);
        let l = match i {
            0 => format!("{} {}", lines[0], lines[1]),
            1 => lines[0].replace("VRAM ", ""),
            2 => lines[0].clone(),
            _ => lines[2].split_once(' ').map_or("", |l| l.1).to_string(),
        };
        ui.text_in(x, inner.bottom() - 1, end - x, l.trim(), fg(t.dim));
    }
}

/// A Nerd Font icon for a kind of app.
fn icon(name: &str) -> &'static str {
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

fn apps(ui: &mut Ui, r: Rect, wide: bool) {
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
    let (ram_bar, cpu_bar) = if wide { (e - 21, e - 35) } else { (e - 15, e - 29) };
    let (ram, cpu) = (ram_bar - 1, cpu_bar - 1);
    let num = cpu - 9;
    let name = inner.x + if wide { 5 } else { 2 };
    let ends = [num, cpu, ram, gpu, disk];
    ui.text(name - if wide { 2 } else { 0 }, inner.y, "APP", bold(t.dim));
    for (i, n) in names.iter().enumerate().take(if wide { 5 } else { 3 }) {
        if i == app.sort {
            ui.right(ends[i] - 1, inner.y, n, bold(t.soft));
            ui.text(ends[i], inner.y, "▼", fg(t.pink));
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
    let total = facts(app).map_or(1, |f| f.ram.total).max(1) as f32;
    let top = window(list.len(), app.sel[0], body.height as usize);
    for (k, row) in list.iter().enumerate().skip(top).take(body.height as usize) {
        let y = body.y + (k - top) as u16;
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(k));
        let on = k == app.sel[0];
        if on {
            ui.tint(line, t.surface);
            ui.text(inner.x, y, "▶", fg(t.pink));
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
        ui.mini(cpu_bar, y, c / 20.0);
        ui.right(ram, y, format!("{}G", gb(m)), ink(m > GB / 2));
        ui.mini(ram_bar, y, m as f32 / total * 4.0);
        if wide {
            ui.right(gpu, y, format!("{g:.0}%"), ink(g >= 1.0));
            ui.right(disk, y, dec(d as f64 / 1e6, 1), ink(d >= 1e5));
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
    ui.text_in(inner.x + 1, hint, inner.width - 2, &s, fg(t.faint));
}

fn shortcuts(ui: &mut Ui, r: Rect) {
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
        (Action::Export, "Export report", String::new(), t.dim),
    ];
    for (i, (a, name, info, c)) in list.into_iter().enumerate() {
        let y = inner.y + i as u16;
        ui.hit(Rect { y, height: 1, ..inner }, Hit::Do(a));
        let x = ui.key(inner.x + 1, y, app.keys.label(a), if i == 0 { t.pink } else { t.soft });
        ui.text(x + 1, y, name, fg(if ui.app.hover == Some(Hit::Do(a)) { t.bright } else { t.text }));
        ui.right(inner.right() - 1, y, info, fg(c));
    }
}

fn findings(ui: &mut Ui, r: Rect) {
    let t = ui.t();
    let app = ui.app;
    let when = app.scan.as_ref().map_or(String::new(), |s| app.when(s.snapshot.taken));
    let inner = ui.panel(r, "TOP FINDINGS", &when);
    let Some(s) = &app.scan else {
        ui.text(inner.x + 1, inner.y, "Nothing yet.", fg(t.soft));
        let x = ui.text(inner.x + 1, inner.y + 1, "Press ", fg(t.dim));
        let x = ui.text(x, inner.y + 1, app.keys.label(Action::Scan), bold(t.pink));
        ui.text(x, inner.y + 1, " to scan this PC.", fg(t.dim));
        return;
    };
    ui.hit(inner, Hit::Tab(1));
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
        let fine = s.count(Severity::Fine);
        ui.text(inner.x + 1, y, "✓", fg(t.green));
        ui.text_in(inner.x + 3, y, inner.width - 4, &format!("{fine} checks look fine"), fg(t.soft));
    }
    ui.text(inner.x + 1, inner.bottom() - 1, "2  open in Doctor", fg(t.faint));
}

fn medi(ui: &mut Ui, r: Rect) {
    let (bad, warn) = ui.app.scan.as_ref().map_or((0, 0), |s| (s.count(Severity::Problem), s.count(Severity::Warn)));
    let (mood, say) = match (&ui.app.scan, bad, warn) {
        (None, ..) => (Mood::Idle, "hi! press s".to_string()),
        (_, 0, 0) => (Mood::Idle, "all good!".into()),
        (_, 0, 1) => (Mood::Idle, "all good! 1 tip".into()),
        (_, 0, n) => (Mood::Idle, format!("all good! {n} tips")),
        _ => (Mood::Worried, "please have a look".into()),
    };
    ui.medi(r.right() - 17, r.bottom() - 7, mood, &[&say]);
}
