//! One area of the Doctor: its findings, and everything about the selected one.

use super::{rows, split};
use crate::core::fmt::{ago, dec, size, whole};
use crate::core::model::{Area, Finding, Fix, Severity, checks};
use crate::core::scan::Scan;
use crate::core::snapshot::{GB, SysSample};
use crate::tui::app::{App, source};
use crate::tui::keys::Action;
use crate::tui::pixel;
use crate::tui::ui::{Hit, Ui, bold, fg, squeeze, width, window, wrap};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let (Some(a), Some(s)) = (app.area, &app.scan) else { return };
    let area = Area::ALL[a];
    let list = app.area_findings();
    let (head, body) = rows(r, 1, 0);
    let x = ui.text(head.x + 1, head.y, "DOCTOR", fg(t.dim));
    let x = ui.text(x, head.y, " › ", fg(t.faint));
    ui.text(x, head.y, area.title(), bold(t.bright));
    let fix = list.iter().filter(|f| f.to_fix()).count();
    let n = list.len();
    ui.right(head.right() - 1, head.y, format!("{n} finding{} · {fix} worth fixing", if n == 1 { "" } else { "s" }), fg(t.dim));
    let (left, right) = split(body, if wide { r.width * 41 / 100 } else { 31 });
    let inner = ui.panel(left, "FINDINGS", &filter(app));
    let visual = if wide && inner.height >= 22 { 9 } else { 0 };
    let (list_r, visual_r) = rows(inner, inner.height - visual, 0);
    self::list(ui, list_r, &list, wide);
    if visual > 0 {
        picture(ui, Rect { x: visual_r.x + 2, width: visual_r.width - 4, ..visual_r }, area, s);
    }
    if let Some(f) = list.get(app.finding) {
        detail(ui, right, f);
    } else {
        let inner = ui.panel(right, "", "");
        if app.filter.is_empty() {
            ui.empty(inner, &pixel::CHECK, &["Nothing here"]);
        } else {
            ui.empty(inner, &[], &["Nothing matches the filter", "press esc to clear it"]);
        }
    }
}

fn filter(app: &App) -> String {
    match (app.typing_filter, app.filter.is_empty()) {
        (true, _) => format!("filter: {}█", app.filter),
        (_, false) => format!("filter: {}", app.filter),
        _ => String::new(),
    }
}

fn list(ui: &mut Ui, r: Rect, list: &[&Finding], wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let step = if wide && list.len() * 3 < r.height as usize { 3 } else { 2 };
    let room = (r.height.saturating_sub(wide as u16) / step) as usize;
    let top = window(list.len(), app.finding, room.max(1));
    for (i, f) in list.iter().enumerate().skip(top).take(room) {
        let y = r.y + wide as u16 + (i - top) as u16 * step;
        let both = Rect { y, height: 2, ..r };
        ui.hit(both, Hit::Row(i));
        let on = i == app.finding;
        if on {
            ui.select(both);
            ui.text(r.x, y, "▌", fg(t.accent));
            ui.text(r.x, y + 1, "▌", fg(t.accent));
        }
        let (icon, c) = ui.icon(f.severity);
        ui.text(r.x + 2, y, icon, bold(c));
        let st = match f.severity {
            _ if on => bold(t.bright),
            Severity::Fine | Severity::Skipped => fg(t.soft),
            _ => fg(t.text),
        };
        ui.text_in(r.x + 4, y, r.width - 5, &f.title, st);
        let sub = match (&f.impact, f.severity) {
            (i, _) if !i.is_empty() => i.as_str(),
            (_, Severity::Info) => "tip",
            (_, Severity::Skipped) if f.needs_admin => "needs administrator",
            (_, Severity::Skipped) => "not checked",
            _ => "",
        };
        let c = if f.to_fix() { c } else { t.dim };
        ui.text_in(r.x + 4, y + 1, r.width - 5, sub, fg(c));
    }
    if top + room < list.len() {
        ui.right(r.right() - 1, r.bottom() - 1, format!("↓ {} more", list.len() - top - room), fg(t.dim));
    }
}

enum Line {
    Text(String, Style),
    Pair(String, String),
    Step(usize, String, bool),
    Meter,
    Button,
    Change(String, String, String),
}

fn detail(ui: &mut Ui, r: Rect, f: &Finding) {
    let t = ui.t();
    let app = ui.app;
    let c = if f.to_fix() { ui.color(f.severity) } else { t.bright };
    let kind = match &f.fix {
        Fix::Guided { .. } => "guided fix",
        Fix::OneClick { optional: true, .. } => "your choice",
        Fix::OneClick { .. } => "one-click fix",
        Fix::None => "",
    };
    let inner = ui.panel_in(r, &f.title.to_uppercase(), "", t.border, bold(c), t.panel);
    if width(&f.title) + width(kind) + 10 < r.width && !kind.is_empty() {
        ui.right(r.right() - 1, r.y, format!(" {kind} "), fg(if f.to_fix() { c } else { t.dim }));
    }
    let (x, w) = (inner.x + 2, inner.width.saturating_sub(4));
    let mut l = Vec::new();
    let head = bold(t.dim);
    let para = |l: &mut Vec<Line>, s: &str, st: Style| l.extend(wrap(&app.keys.own(s), w).into_iter().map(|s| Line::Text(s, st)));
    para(&mut l, &f.what, fg(t.text));
    if !f.why.is_empty() && f.severity != Severity::Skipped {
        l.push(Line::Text(String::new(), head));
        l.push(Line::Text("WHY IT MATTERS".into(), head));
        para(&mut l, &f.why, fg(t.soft));
    }
    if !f.evidence.is_empty() {
        l.push(Line::Text(String::new(), head));
        l.push(Line::Text("EVIDENCE".into(), head));
        l.extend(f.evidence.iter().map(|(k, v)| Line::Pair(k.clone(), v.clone())));
    }
    if f.meter.is_some() {
        l.push(Line::Text(String::new(), head));
        l.push(Line::Meter);
    }
    match &f.fix {
        Fix::None => {}
        Fix::Guided { steps, note, link } => {
            l.push(Line::Text(String::new(), head));
            l.push(Line::Text("HOW TO FIX  (only you can do this)".into(), head));
            for (i, s) in steps.iter().enumerate() {
                l.extend(wrap(&app.keys.own(s), w - 4).into_iter().enumerate().map(|(k, s)| Line::Step(i + 1, s, k == 0)));
            }
            if let Some(link) = link {
                let what = if link.starts_with("ms-settings:") { "open the settings page".into() } else { format!("open {}", site(link)) };
                l.push(Line::Text(format!("{}  {what}", app.keys.label(Action::OpenSource)), fg(t.dim)));
            }
            if !note.is_empty() {
                l.push(Line::Text(String::new(), head));
                para(&mut l, note, fg(t.dim));
            }
        }
        Fix::OneClick { changes, note, .. } => {
            l.push(Line::Text(String::new(), head));
            l.push(Line::Text("HOW TO FIX".into(), head));
            l.extend(changes.iter().take(6).map(|c| Line::Change(c.label.clone(), c.old_text.clone(), c.new_text.clone())));
            if changes.len() > 6 {
                l.push(Line::Text(format!("and {} more", changes.len() - 6), fg(t.dim)));
            }
            l.push(Line::Text(String::new(), head));
            l.push(Line::Button);
            if !note.is_empty() {
                l.push(Line::Text(String::new(), head));
                para(&mut l, note, fg(t.dim));
            }
        }
    }
    if app.details
        && f.check == "unused_apps"
        && let Some(s) = &app.scan
    {
        l.push(Line::Text(String::new(), head));
        l.push(Line::Text(format!("ALL {} INSTALLED APPS", s.snapshot.apps.len()), head));
        let mut v: Vec<_> = s.snapshot.apps.iter().collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.size));
        l.extend(v.into_iter().map(|a| {
            let used = a.last_used.map_or("no start noted".into(), |t| format!("opened {}", ago(t, s.snapshot.taken)));
            let bytes = if a.size > 0 { size(a.size) } else { "size unknown".into() };
            Line::Pair(a.name.clone(), format!("{bytes} · {used}"))
        }));
    }
    if app.details {
        l.push(Line::Text(String::new(), head));
        l.push(Line::Text("DETAILS".into(), head));
        l.push(Line::Pair("check id".into(), f.check.clone()));
        let info = checks().into_iter().find(|c| c.info().id == f.check).map(|c| c.info());
        if let Some(i) = info.filter(|i| !i.fix.is_empty()) {
            para(&mut l, &format!("What the fix does: {}", i.fix), fg(t.soft));
        }
    }
    let top = inner.y + (inner.height >= 26) as u16;
    let room = inner.bottom().saturating_sub(top + 1) as usize;
    app.most.set(l.len().saturating_sub(room));
    let skip = app.scroll.min(app.most.get());
    let label = f.evidence.iter().map(|e| width(&e.0)).max().unwrap_or(0).clamp(8, w / 2) + 3;
    for (i, line) in l.iter().skip(skip).take(room).enumerate() {
        let y = top + i as u16;
        match line {
            Line::Text(s, st) => {
                ui.text(x, y, s, *st);
            }
            Line::Pair(k, v) => {
                ui.text_in(x, y, label - 1, k, fg(t.dim));
                ui.text_in(x + label, y, w.saturating_sub(label), v, fg(t.bright));
            }
            Line::Step(n, s, first) => {
                if *first {
                    ui.key(x, y, &n.to_string(), t.soft);
                }
                ui.text(x + 4, y, s, fg(t.text));
            }
            Line::Meter => {
                let Some(m) = &f.meter else { continue };
                let from = ui.text(x, y, &m.label, fg(t.dim)) + 2;
                let bar = (x + w).saturating_sub(from + width(&m.text) + 1).min(40);
                ui.bar(from, y, bar, m.fraction, if f.to_fix() { c } else { t.soft });
                ui.text(from + bar + 1, y, &m.text, fg(if f.to_fix() { c } else { t.soft }));
            }
            Line::Button => {
                ui.button(x, y, &format!("{}  preview the fix", app.keys.label(Action::Fix)), true, Hit::Do(Action::Fix));
            }
            Line::Change(name, old, new) => {
                ui.text(x, y, "~", fg(t.amber));
                let x2 = ui.text_in(x + 2, y, w / 2, name, fg(t.text)) + 2;
                let left = (x + w).saturating_sub(x2);
                let x2 = ui.text_in(x2, y, left / 2 - 1, old, fg(t.pink));
                let x2 = ui.text(x2, y, " → ", fg(t.dim));
                ui.text_in(x2, y, (x + w).saturating_sub(x2), new, bold(t.green));
            }
        }
    }
    let y = inner.bottom() - 1;
    if l.len() > room {
        let s = if skip + room < l.len() { "↓ page down" } else { "↑ page up" };
        ui.right(x + w, y, s, fg(t.dim));
    }
    let src = site(source(&f.check));
    if !src.is_empty() {
        let x2 = ui.text(x, y, "source  ", fg(t.faint));
        ui.text_in(x2, y, w.saturating_sub(20), &src, fg(t.dim));
    }
}

/// "https://learn.microsoft.com/en-us/windows/x" to "learn.microsoft.com · x".
fn site(url: &str) -> String {
    let u = url.trim_start_matches("https://").trim_end_matches('/');
    let (host, path) = u.split_once('/').unwrap_or((u, ""));
    let last = path.rsplit('/').next().unwrap_or("").split(['?', '#']).next().unwrap_or("");
    if last.is_empty() { host.into() } else { format!("{host} · {last}") }
}

/// A small picture of the whole area.
fn picture(ui: &mut Ui, r: Rect, a: Area, s: &Scan) {
    let t = ui.t();
    let snap = &s.snapshot;
    let gb = |b: u64| b as f64 / GB as f64;
    match a {
        Area::Memory => {
            let total = snap.ram.total;
            let mut apps: Vec<(String, u64)> = snap
                .watch
                .iter()
                .flat_map(|w| &w.apps)
                .filter(|a| !crate::core::sampler::part_of_windows(&a.name))
                .map(|a| (a.name.clone(), a.mem.last().copied().unwrap_or(0)))
                .collect();
            apps.sort_by_key(|a| std::cmp::Reverse(a.1));
            apps.truncate(3);
            let used = snap.ram.used.max(apps.iter().map(|a| a.1).sum());
            let rest = used - apps.iter().map(|a| a.1).sum::<u64>();
            let ink = [t.pink, t.amber, t.green];
            let mut v: Vec<_> = apps.into_iter().zip(ink).map(|((n, b), c)| (n, gb(b), size(b), c)).collect();
            v.push(("other".into(), gb(rest), size(rest), t.faint));
            stack(
                ui,
                r,
                &format!("WHERE YOUR {} GOES", whole(total)),
                &v,
                Some(("free", gb(total.saturating_sub(used)), size(total.saturating_sub(used)))),
            );
        }
        Area::Storage => {
            let v: Vec<_> = snap
                .volumes
                .iter()
                .take(4)
                .map(|v| {
                    let used = (v.total - v.free.min(v.total)) as f32 / v.total.max(1) as f32;
                    (format!("{}:", v.letter), used, format!("{} free", size(v.free)), if used > 0.9 { t.amber } else { t.soft })
                })
                .collect();
            meters(ui, r, "HOW FULL YOUR DRIVES ARE", &v);
        }
        Area::Thermals => {
            let mut v: Vec<_> = Vec::new();
            if let Some(b) = &snap.battery {
                let p = (b.full_mwh as f32 / b.design_mwh.max(1) as f32).min(1.0);
                v.push(("battery health".to_string(), p, format!("{:.0}%", p * 100.0), if p < 0.8 { t.amber } else { t.green }));
            }
            for (n, c) in snap.temps.iter().take(3) {
                v.push((n.to_lowercase(), c / 100.0, format!("{c:.0}°C"), if *c > 85.0 { t.pink } else { t.soft }));
            }
            meters(ui, r, "HEAT AND BATTERY", &v);
        }
        Area::Startup => {
            let Some(b) = snap.boot.ok() else {
                let why = match snap.boot {
                    crate::core::snapshot::Reading::NeedsAdmin => "Boot times need administrator rights: press A.",
                    _ => "Windows has not recorded a boot time.",
                };
                return missing(ui, r, "THE LAST START", why);
            };
            let ink = [t.faint, t.soft, t.dim, t.pink];
            let v: Vec<_> =
                b.phases.iter().zip(ink).map(|((n, s), c)| (n.clone(), *s as f64, format!("{} s", dec(*s as f64, 1)), c)).collect();
            stack(ui, r, &format!("DESKTOP AFTER {} S, THEN BACKGROUND WORK", dec(b.total() as f64, 1)), &v, None);
        }
        Area::Network => {
            let mut v = Vec::new();
            for (n, _, ms) in snap.online.iter().flat_map(|o| &o.dns).take(3) {
                v.push((
                    format!("DNS {n}"),
                    (ms.unwrap_or(0.0) / 100.0).min(1.0),
                    ms.map_or("no answer".into(), |ms| format!("{ms:.0} ms")),
                    t.soft,
                ));
            }
            if v.is_empty() {
                return missing(ui, r, "DNS ANSWER TIMES", "[online] Not measured yet: press t.");
            }
            meters(ui, r, "DNS ANSWER TIMES", &v);
        }
        Area::Cpu | Area::Gpu => {
            let Some(w) = &snap.watch else {
                return missing(ui, r, "DURING THE WATCH", "A quick scan does not watch the PC. A full scan does: press s.");
            };
            let get = |x: &SysSample| if a == Area::Cpu { x.cpu } else { x.gpu };
            let v: Vec<f32> = w.samples.iter().map(get).collect();
            ui.text(r.x, r.y, format!("{} DURING THE WATCH", a.title()), bold(t.dim));
            ui.graph(Rect { y: r.y + 1, height: 5, ..r }, &squeeze(&v, r.width), 0, &|v| if v > 80.0 { t.pink } else { t.soft });
            let max = v.iter().copied().fold(0.0, f32::max);
            ui.text(r.x, r.y + 7, format!("average {:.0}% · highest {max:.0}%", w.avg(get)), fg(t.dim));
        }
        Area::Sleep => {
            let Some(d) = snap.sleep.as_ref().filter(|d| !d.levels.is_empty()) else {
                return missing(ui, r, "BATTERY AND SLEEP", "No battery levels. Press Z to see when this PC slept and what woke it.");
            };
            let day = crate::core::sleep::DAY;
            let at = |i: i64| d.taken - day + day * i / r.width.max(1) as i64;
            let v: Vec<f32> = (1..=r.width as i64).map(|i| d.level(at(i)).map_or(0.0, |l| l.0)).collect();
            ui.text_in(r.x, r.y, r.width, "BATTERY LEVEL, LAST 24 HOURS", bold(t.dim));
            ui.graph(Rect { y: r.y + 1, height: 5, ..r }, &v, 0, &|_| t.soft);
            missing(ui, Rect { y: r.y + 5, ..r }, "", "Press Z for the timeline: which apps used it, and what woke the PC.");
        }
        Area::Windows => {
            let n = |f: fn(&Finding) -> bool| s.findings.iter().filter(|x| x.area == a && f(x)).count() as f64;
            let v = [
                ("fine".to_string(), n(|f| f.severity == Severity::Fine), t.green),
                ("your choice".into(), n(|f| f.severity == Severity::Info), t.soft),
                ("worth fixing".into(), n(|f| f.to_fix()), t.amber),
                ("not checked".into(), n(|f| f.severity == Severity::Skipped), t.faint),
            ];
            let v: Vec<_> = v.into_iter().map(|(n, v, c)| (n, v, format!("{v:.0}"), c)).collect();
            stack(ui, r, "THESE SETTINGS AT A GLANCE", &v, None);
        }
    }
}

/// Why there is no picture, and what gives one.
fn missing(ui: &mut Ui, r: Rect, title: &str, why: &str) {
    let t = ui.t();
    ui.text_in(r.x, r.y, r.width, title, bold(t.dim));
    for (i, l) in wrap(&ui.app.keys.own(why), r.width).iter().enumerate() {
        ui.text(r.x, r.y + 2 + i as u16, l, fg(t.soft));
    }
}

type Free<'a> = Option<(&'a str, f64, String)>;

/// A stacked pixel bar with a two-column legend.
fn stack(ui: &mut Ui, r: Rect, title: &str, parts: &[(String, f64, String, Color)], free: Free) {
    let t = ui.t();
    ui.text_in(r.x, r.y, r.width, title, bold(t.dim));
    let total: f64 = parts.iter().map(|p| p.1).sum::<f64>() + free.as_ref().map_or(0.0, |f| f.1);
    let mut x = r.x;
    let mut sum = 0.0;
    for (_, v, _, c) in parts {
        sum += v;
        let end = r.x + (sum / total.max(0.001) * r.width as f64).round() as u16;
        for px in x..end {
            for py in 0..4 {
                pixel::dot(ui.buf, px, (r.y + 1) * 2 + py, *c);
            }
        }
        x = end.max(x);
    }
    for px in x..r.right() {
        for py in (0..4).filter(|py| (px + py) % 2 == 0) {
            pixel::dot(ui.buf, px, (r.y + 1) * 2 + py, t.surface);
        }
    }
    let half = r.width / 2;
    let free = free.map(|f| (f.0.to_string(), f.1, f.2, t.surface));
    for (i, (name, _, text, c)) in parts.iter().cloned().chain(free).enumerate() {
        let (x, y) = (r.x + (i as u16 % 2) * half, r.y + 4 + i as u16 / 2);
        ui.text(x, y, "■", fg(c));
        let end = x + half - 2;
        ui.right(end, y, &text, fg(t.text));
        ui.text_in(x + 2, y, end.saturating_sub(x + 3 + width(&text)), &name, fg(t.soft));
    }
}

fn meters(ui: &mut Ui, r: Rect, title: &str, v: &[(String, f32, String, Color)]) {
    if v.is_empty() {
        return;
    }
    let t = ui.t();
    ui.text_in(r.x, r.y, r.width, title, bold(t.dim));
    let label = v.iter().map(|x| width(&x.0)).max().unwrap_or(0).min(16) + 2;
    let end = v.iter().map(|x| width(&x.2)).max().unwrap_or(0) + 1;
    for (i, (name, p, text, c)) in v.iter().enumerate() {
        let y = r.y + 2 + i as u16 * if v.len() <= 3 { 2 } else { 1 };
        ui.text_in(r.x, y, label - 1, name, fg(t.soft));
        ui.bar(r.x + label, y, r.width.saturating_sub(label + end), *p, *c);
        ui.right(r.right(), y, text, fg(t.text));
    }
}
