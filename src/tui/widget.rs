//! The widgets on the desktop: Medi, and a card for each part of the PC. They are a program of their
//! own, so the watcher stays small whether they are there or not. They run all day, so nothing is
//! read that no widget shows, nothing is drawn that did not change, and nothing at all happens while
//! windows cover them.

use super::fx::mix;
use super::page::Ink;
use super::pixel::{self, Mood};
use super::theme::Theme;
use crate::core::config::{self, Config};
use crate::core::fmt::{count, dec, degrees, size, span, whole as whole_size};
use crate::core::gadget::{self, Gadget, Opt};
use crate::core::meter::{Meter, Reading};
use crate::core::paths::{Paths, replace_file};
use crate::core::snapshot::HOT_C;
use crate::core::watch::control::{self, Life};
use crate::core::watch::store::{self, Alert, Say};
use crate::core::watch::{Mode, Rule, live, mode, whole};
use crate::win::desk::{Desk, Did, Picture, Text, screen};
use crate::win::{self, listen, locale, power};
use ratatui::style::Color;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime};

/// Between two pictures of Medi while he moves.
const FRAME: u64 = 33;
/// An alert makes Medi worried for this long.
const NEWS: i64 = 3600;
/// Nobody touched the PC for this long: Medi sleeps.
const NAP: u64 = 300;
/// The graphics card counts as hot from here on, as for the watcher.
const CARD_C: f32 = 85.0;
/// How long a click makes Medi happy.
const JOY: Duration = Duration::from_secs(3);
/// Readings a graph can show.
const PAST: usize = 72;
/// Between the widgets, and to the edge of the screen.
const GAP: f32 = 10.0;

struct Names {
    lock: String,
    stop: String,
    news: String,
}

fn names(paths: &Paths) -> Names {
    let n = control::names(paths);
    Names { lock: format!("{}-widget", n.lock), stop: format!("{}-widget", n.stop), news: format!("{}-widget-news", n.stop) }
}

fn place_file(paths: &Paths) -> std::path::PathBuf {
    paths.data.join("widget.json")
}

pub fn running(paths: &Paths) -> bool {
    listen::exists(&names(paths).lock)
}

/// Shows the widgets, if they are not there already.
pub fn start(paths: &Paths) -> Result<(), String> {
    if cfg!(test) || running(paths) {
        return Ok(());
    }
    live::child(&["widget", "run"])?.spawn().map(drop).map_err(|e| format!("The widgets could not start: {e}"))
}

/// Makes the desktop follow the settings, without waiting.
pub fn follow(paths: &Paths, cfg: &Config) -> Result<(), String> {
    if gadget::shown(cfg).is_empty() {
        listen::ring(&names(paths).stop);
    } else if !listen::ring(&names(paths).news) {
        return start(paths);
    }
    Ok(())
}

pub fn stop(paths: &Paths) -> Result<(), String> {
    listen::ring(&names(paths).stop);
    let gone = || (0..50).any(|_| !running(paths) || (std::thread::sleep(Duration::from_millis(100)), false).1);
    if gone() { Ok(()) } else { Err("The widgets do not go. Close their menu and try again".into()) }
}

/// Switches one of them, or all, now and for every later start. One that is switched on brings the
/// others that are on with it, because it could not be seen otherwise.
pub fn set(paths: &Paths, g: Option<Gadget>, on: bool) -> Result<(), String> {
    match g {
        Some(g) => config::save(paths, &g.section(), "on", on)?,
        None => config::save(paths, "widget", "on", on)?,
    }
    if on && g.is_some() {
        config::save(paths, "widget", "on", true)?;
    }
    follow(paths, &config::load(paths).0)
}

/// Puts all of them back in a column at the right.
pub fn tidy(paths: &Paths) -> Result<(), String> {
    match std::fs::remove_file(place_file(paths)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("The places could not be forgotten: {e}")),
        _ => listen::ring(&names(paths).news),
    };
    Ok(())
}

/// What a widget says, whatever it looks like. Two that are the same need no new picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub title: &'static str,
    pub note: String,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// Large pixel digits, and next to them a graph (0 to 100, oldest first) or a few words.
    Big {
        text: String,
        dot: u8,
        tone: u8,
        note: String,
        past: Vec<u8>,
    },
    /// A share in percent. `tone` is how bad that is.
    Bar {
        name: String,
        part: u8,
        tone: u8,
        value: String,
    },
    Columns(Vec<u8>),
    Line {
        left: String,
        right: String,
        ink: Ink,
        dot: bool,
    },
}

/// Everything the cards are made of.
pub struct Facts<'a> {
    pub cfg: &'a Config,
    pub reading: &'a Reading,
    pub past: &'a HashMap<Gadget, VecDeque<f32>>,
    pub alerts: &'a [Alert],
    pub life: Life,
    pub now: i64,
    pub uptime: u64,
}

fn pct(v: f32) -> u8 {
    v.clamp(0.0, 100.0).round() as u8
}

fn line(left: impl Into<String>, right: impl Into<String>, ink: Ink) -> Row {
    Row::Line { left: left.into(), right: right.into(), ink, dot: false }
}

/// A number with its history: as a graph, a bar or alone.
fn meter(look: &str, v: Option<f32>, past: Option<&VecDeque<f32>>, words: &str) -> Row {
    let Some(v) = v.map(pct) else { return line("Windows does not tell", "", Ink::Dim) };
    match look {
        "bar" => Row::Bar { name: String::new(), part: v, tone: v, value: format!("{v}%") },
        _ => {
            let past = if look == "graph" { past.into_iter().flatten().map(|p| pct(*p)).collect() } else { vec![] };
            Row::Big { text: format!("{v}%"), dot: 4, tone: v, note: words.into(), past }
        }
    }
}

pub fn card(g: Gadget, f: &Facts) -> Card {
    let (r, look, past) = (f.reading, gadget::choice(f.cfg, Some(g), Opt::Look), f.past.get(&g));
    let heat = |c: Option<f32>| c.map(|c| degrees(c, &f.cfg.look.temperature));
    let speed = |v: f32| format!("{}/s", size(v as u64));
    let share = |(used, all): (u64, u64)| (all > 0).then(|| used as f32 / all as f32 * 100.0);
    let mut note = String::new();
    let rows = match g {
        Gadget::Medi => vec![],
        Gadget::Cpu => {
            let ghz = (r.mhz > 0.0).then(|| format!("{} GHz", dec(r.mhz as f64 / 1000.0, 1)));
            note = ghz.into_iter().chain(heat(r.temps[0])).collect::<Vec<_>>().join("  ");
            vec![meter(look, r.cpu, past, "in use")]
        }
        Gadget::Gpu => {
            note = heat(r.temps[1]).unwrap_or_default();
            vec![meter(look, r.gpu, past, "in use")]
        }
        Gadget::Ram | Gadget::Vram => {
            let m = if g == Gadget::Ram { r.ram } else { r.vram };
            note = if m.1 > 0 { format!("{} of {}", size(m.0), whole_size(m.1)) } else { String::new() };
            vec![meter(look, share(m), past, "in use")]
        }
        Gadget::Cores => {
            note = count(r.cores.len() as u64, "processor");
            vec![Row::Columns(r.cores.iter().map(|c| pct(*c)).collect())]
        }
        Gadget::Temps => {
            let all = ["PC", "GPU", "DRIVE"].into_iter().zip(r.temps).filter_map(|(n, t)| Some((n, t?)));
            let mut v: Vec<Row> = all
                .map(|(n, t)| {
                    let (part, value) = (pct(t), degrees(t, &f.cfg.look.temperature));
                    match look {
                        "bars" => Row::Bar { name: n.into(), part, tone: part, value },
                        _ => line(n, value, if part >= 90 { Ink::Bad } else { Ink::Plain }),
                    }
                })
                .collect();
            if v.is_empty() {
                v.push(line("This PC does not tell its heat", "", Ink::Dim));
            }
            v
        }
        Gadget::Disk => {
            note = format!("{} read", speed(r.disk_bps.0));
            vec![meter(look, r.disk, past, "busy"), line("written", speed(r.disk_bps.1), Ink::Plain)]
        }
        Gadget::Storage => {
            note = "free".into();
            let one = |(c, free, all): &(char, u64, u64)| {
                let part = pct(share((all.saturating_sub(*free), *all)).unwrap_or(0.0));
                match look {
                    "bars" => Row::Bar { name: format!("{c}:"), part, tone: part, value: size(*free) },
                    _ => line(format!("{c}:"), format!("{} of {}", size(*free), whole_size(*all)), Ink::Plain),
                }
            };
            r.drives.iter().take(8).map(one).collect()
        }
        Gadget::Network => {
            let mut v = vec![];
            if look == "graph" {
                // Against the most of this graph, but a trickle stays small.
                let most = past.into_iter().flatten().fold(100_000.0f32, |a, b| a.max(*b));
                let past = past.into_iter().flatten().map(|p| pct(p / most * 100.0)).collect();
                v.push(Row::Big { text: String::new(), dot: 4, tone: 0, note: String::new(), past });
            }
            v.extend([line("down", speed(r.net_bps.0), Ink::Plain), line("up", speed(r.net_bps.1), Ink::Plain)]);
            v
        }
        Gadget::Power => {
            let whose = if r.battery.is_some_and(|b| !b.1) { "whole PC" } else { "processor" };
            let watts = r.watts.map(|w| format!("{} W", dec(w as f64, if w < 10.0 { 1 } else { 0 })));
            let mut v = vec![];
            if let Some((p, plugged)) = r.battery {
                note = if plugged { "plugged in" } else { "on battery" }.into();
                // Little left is what is bad here.
                let tone = if plugged { 0 } else { 100 - p };
                v.push(match look {
                    "bar" => Row::Bar { name: String::new(), part: p, tone, value: format!("{p}%") },
                    _ => Row::Big { text: format!("{p}%"), dot: 4, tone, note: "left".into(), past: vec![] },
                });
            }
            v.extend(watts.map(|w| line(whose, w, Ink::Plain)));
            if v.is_empty() {
                v.push(line("This PC does not tell its watts", "", Ink::Dim));
            }
            v
        }
        Gadget::Programs => {
            let n = if look == "long" { 8 } else { 3 };
            let one = |(name, most, mem): &(String, f32, u64)| line(name.clone(), format!("{}% {:>7}", pct(*most), size(*mem)), Ink::Plain);
            r.programs.iter().take(n).map(one).collect()
        }
        Gadget::Watcher => {
            let on: Vec<(Rule, Mode)> = Rule::ALL.into_iter().map(|r| (r, mode(f.cfg, r))).filter(|r| r.1 != Mode::Off).collect();
            let fixes = on.iter().filter(|r| r.1 == Mode::Fix).count() as u64;
            note = match f.life {
                Life::Off => "off",
                Life::Running => "on",
                Life::Waiting | Life::Crashed | Life::Stuck => "not running",
            }
            .into();
            let mut v = match f.life {
                Life::Off => vec![line("Nothing is watched. Turn it on", "", Ink::Dim), line("with W in Triage", "", Ink::Dim)],
                Life::Running => vec![],
                _ => vec![line("Start it with W in Triage", "", Ink::Warn)],
            };
            if f.life != Life::Off && look == "short" {
                v.push(line("looks for", count(on.len() as u64, "thing"), Ink::Plain));
                v.push(line("may fix", if fixes > 0 { fixes.to_string() } else { "nothing".into() }, Ink::Plain));
            } else if f.life != Life::Off {
                v.extend(on.iter().map(|(r, m)| Row::Line {
                    left: r.name().into(),
                    right: if *m == Mode::Fix { "fixes" } else { "" }.into(),
                    ink: if *m == Mode::Fix { Ink::Good } else { Ink::Plain },
                    dot: true,
                }));
            }
            v
        }
        Gadget::Alerts => {
            let list = f.alerts.iter().rev().filter(|a| a.rule.is_some()).take(if look == "long" { 8 } else { 3 });
            let mut v: Vec<Row> = list
                .map(|a| {
                    let ago = (f.now - a.time).max(0);
                    let ink = match a.fixed {
                        Some(_) => Ink::Good,
                        None if ago < NEWS => Ink::Warn,
                        None => Ink::Plain,
                    };
                    let age = match ago {
                        0..60 => "now".into(),
                        60..3600 => format!("{} min", ago / 60),
                        3600..86_400 => format!("{} h", ago / 3600),
                        _ => format!("{} d", ago / 86_400),
                    };
                    Row::Line { left: a.title.clone(), right: age, ink, dot: true }
                })
                .collect();
            if v.is_empty() {
                v.push(Row::Line { left: "All calm".into(), right: String::new(), ink: Ink::Good, dot: true });
            }
            v
        }
        Gadget::Clock => {
            const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            let day = DAYS[locale::local(f.now).wDayOfWeek as usize % 7];
            let time = locale::time(f.now, &f.cfg.look.clock);
            note = format!("{day}, {}", locale::day(f.now));
            let up = line("PC on for", span(f.uptime), Ink::Plain);
            if look == "small" {
                vec![line("time", time, Ink::Plain), up]
            } else {
                // The pixel letters are digits. "PM" stands next to them.
                let digit = |c: char| c.is_ascii_digit() || matches!(c, ':' | '.');
                let (text, rest) = (time.chars().filter(|c| digit(*c)).collect(), time.chars().filter(|c| !digit(*c)).collect::<String>());
                vec![Row::Big { text, dot: 6, tone: 0, note: rest.trim().into(), past: vec![] }, up]
            }
        }
    };
    Card { title: g.info().title, note, rows }
}

/// Green, amber or red by how bad it is, or the colour the user chose.
pub fn tone(t: &Theme, load: bool, v: u8) -> Color {
    match v {
        _ if !load => t.accent,
        90.. => t.pink,
        70.. => t.amber,
        _ => t.green,
    }
}

/// How a card is drawn, besides what it says.
struct Style<'a> {
    t: &'a Theme,
    /// Pixels of the screen for each of a normal one.
    k: f32,
    back: u8,
    /// Coloured by load.
    load: bool,
    /// Lines of an old monitor.
    retro: bool,
}

fn rgb(c: Color) -> [u8; 3] {
    if let Color::Rgb(r, g, b) = c { [r, g, b] } else { [128; 3] }
}

fn paint(c: &Card, s: &Style) -> Picture {
    let (t, d) = (s.t, |v: f32| (v * s.k).round() as i32);
    let one = d(1.0).max(1);
    let tall = |r: &Row| match r {
        Row::Big { dot, .. } => *dot as f32 * 5.0 + 6.0,
        Row::Bar { .. } => 17.0,
        Row::Columns(_) => 34.0,
        Row::Line { .. } => 16.0,
    };
    let (w, pad, font) = (d(232.0), d(11.0), d(13.0));
    let mut p = Picture::new(w, d(c.rows.iter().map(tall).sum::<f32>() + 37.0));
    // A pixel is missing at each corner, like an old window.
    let (nick, h) = (d(3.0), p.h);
    p.rect(nick, 0, w - 2 * nick, h, rgb(t.panel), s.back);
    p.rect(0, nick, w, h - 2 * nick, rgb(t.panel), s.back);
    p.rect(nick, 0, w - 2 * nick, d(2.0).max(1), rgb(t.accent), s.back.max(120));

    let (right, room) = (w - pad, w - 2 * pad);
    let mut texts = vec![];
    let mut say = |x, y, w, right, c: Color, s: &str| {
        texts.push(Text { x, y, w, h: font, right, color: rgb(c), text: s.chars().filter(|c| !c.is_control()).collect() });
    };
    // Every letter of Consolas is 0.55 of its height wide, in whole pixels.
    let wide = |s: &str| s.chars().count() as i32 * (font as f32 * 0.55).ceil() as i32 + one;
    let side = |s: &str| wide(s).min(room * 2 / 3);
    say(pad, d(8.0), room - side(&c.note), false, t.accent, c.title);
    say(right - side(&c.note), d(8.0), side(&c.note), true, t.dim, &c.note);

    let mut y = d(30.0) as f32;
    for r in &c.rows {
        let top = y as i32;
        y += tall(r) * s.k;
        match r {
            Row::Big { text, dot, tone: v, note, past } => {
                let (dot, ink) = (d(*dot as f32).max(1), tone(t, s.load, *v));
                let mut x = pad;
                for ch in text.chars() {
                    for (j, bits) in (0..).zip(pixel::glyph(ch)) {
                        for i in (0..3).filter(|i| bits >> (2 - i) & 1 == 1) {
                            p.rect(x + i * dot, top + j * dot, dot, dot, rgb(ink), 255);
                        }
                    }
                    x += 4 * dot;
                }
                if past.is_empty() {
                    say(x + d(4.0), top + 5 * dot - font - one, right - x - d(4.0), false, t.dim, note);
                    continue;
                }
                // One column for each reading, the newest at the right.
                let from = if text.is_empty() { pad } else { pad + 17 * dot };
                let (col, high) = (d(3.0).max(2), 5 * dot);
                for (i, v) in (1..=(right - from) / col).zip(past.iter().rev().map(Some).chain(std::iter::repeat(None))) {
                    // The past fades, so the eye finds the newest value.
                    let age = i as f32 / ((right - from) / col) as f32;
                    let up = v.map_or(0, |v| high * *v as i32 / 100).max(one);
                    let c = v.map_or(t.surface, |v| mix(tone(t, s.load, *v), t.surface, age * 0.45));
                    p.rect(right - i * col, top + high - up, col - one, up, rgb(c), 255);
                }
            }
            Row::Bar { name, part, tone: v, value } => {
                let (from, end) = (pad + if name.is_empty() { 0 } else { d(42.0) }, right - d(58.0));
                say(pad, top, d(42.0), false, t.soft, name);
                say(end, top, right - end, true, t.text, value);
                let each = d(6.0).max(3);
                let n = (end - from) / each;
                for i in 0..n {
                    let c = if i * 100 < *part as i32 * n { tone(t, s.load, *v) } else { t.surface };
                    p.rect(from + i * each, top + d(3.0), each - d(2.0).max(1), d(9.0), rgb(c), 255);
                }
            }
            Row::Columns(v) => {
                let n = (v.len() as i32).max(1);
                let each = (room / n).clamp(2, d(14.0).max(2));
                let high = d(28.0);
                for (i, v) in (0..).zip(v) {
                    let up = (high * *v as i32 / 100).max(one);
                    let x = pad + i * each;
                    p.rect(x, top, each - one, high, rgb(t.surface), s.back.max(60));
                    p.rect(x, top + high - up, each - one, up, rgb(tone(t, s.load, *v)), 255);
                }
            }
            Row::Line { left, right: r, ink, dot } => {
                let c = ink.color(t);
                let x = if *dot { pad + d(11.0) } else { pad };
                if *dot {
                    p.rect(pad, top + d(5.0), d(5.0), d(5.0), rgb(if *ink == Ink::Plain { t.dim } else { c }), 255);
                }
                let label = if r.is_empty() || *dot { c } else { t.soft };
                say(x, top, right - x - side(r) - if r.is_empty() { 0 } else { d(6.0) }, false, label, left);
                say(right - side(r), top, side(r), true, if *dot { t.dim } else { c }, r);
            }
        }
    }
    p.texts = texts;
    if s.retro {
        // Every third line is a little darker. The text stays clear.
        for y in (0..h).step_by((3 * one) as usize) {
            for c in (y..(y + one).min(h)).flat_map(|y| y * w..(y + 1) * w).collect::<Vec<_>>() {
                let c = &mut p.px[c as usize];
                (0..3).for_each(|i| c[i] = (c[i] as u32 * 7 / 8) as u8);
            }
        }
    }
    p
}

/// Medi alone. `k` is the scale of the screen.
fn robot(t: &Theme, mood: Mood, ms: u64, k: f32) -> Picture {
    let (w, h, px) = pixel::medi_alone(t, mood, ms, (3.0 * k).round().max(1.0) as u16);
    Picture { w: w as i32, h: h as i32, px: px.into_iter().map(|[r, g, b, a]| [b, g, r, a]).collect(), texts: vec![] }
}

/// Whether Medi has his eyes closed at this moment, and for how many milliseconds that stays so.
fn blink(ms: u64) -> (bool, u64) {
    const EACH: u64 = 6000;
    const SHUT: u64 = 140;
    // Not like a clock: somewhere in the first four seconds of every six.
    let at = |n: u64| 500 + n.wrapping_mul(2_654_435_761) % 3500;
    let (n, now) = (ms / EACH, ms % EACH);
    match at(n) {
        a if now < a => (false, a - now),
        a if now < a + SHUT => (true, a + SHUT - now),
        _ => (false, EACH - now + at(n + 1)),
    }
}

type Point = (i32, i32);

/// Places for pictures of these sizes. Those without a place of their own fill the screen from the
/// upper right, down and then to the left, around the others. Those that have grown into the one below
/// push it down.
fn arrange(list: &[(Option<Point>, Point)], [l, t, r, b]: [i32; 4], gap: i32) -> Vec<(i32, i32)> {
    let mut own: Vec<(usize, (i32, i32))> = list.iter().enumerate().filter_map(|(i, l)| Some((i, l.0?))).collect();
    own.sort_by_key(|(_, at)| (at.1, at.0));
    let mut taken: Vec<[i32; 4]> = vec![];
    let mut kept = HashMap::new();
    for (i, (x, mut y)) in own {
        let (w, h) = list[i].1;
        while let Some(o) = taken.iter().find(|o| x < o[2] && o[0] < x + w && y < o[3] && o[1] < y + h) {
            y = o[3] + gap;
        }
        // Pushed off the main screen, it looks for a free spot like the others.
        if y + h <= b || !(l..r).contains(&x) || Some((x, y)) == list[i].0 {
            taken.push([x, y, x + w, y + h]);
            kept.insert(i, (x, y));
        }
    }
    let mut out = vec![];
    for (i, (_, (w, h))) in list.iter().enumerate() {
        let at = kept.get(&i).copied().unwrap_or_else(|| {
            let mut xs: Vec<i32> = taken.iter().map(|o| o[0] - gap - w).chain([r - gap - w]).filter(|x| *x >= l && x + w <= r).collect();
            let mut ys: Vec<i32> = taken.iter().map(|o| o[3] + gap).chain([t + gap]).filter(|y| *y >= t && y + h <= b).collect();
            xs.sort_by(|a, b| b.cmp(a));
            ys.sort();
            let free =
                |x: i32, y: i32| taken.iter().all(|o| x >= o[2] + gap || x + w + gap <= o[0] || y >= o[3] + gap || y + h + gap <= o[1]);
            let spot = xs.iter().flat_map(|x| ys.iter().map(move |y| (*x, *y))).find(|(x, y)| free(*x, *y));
            // A full screen: better on top of another one than nowhere.
            let (x, y) = spot.unwrap_or((l.max(r - gap - w), t + gap));
            taken.push([x, y, x + w, y + h]);
            (x, y)
        });
        out.push(at);
    }
    out
}

/// A widget that was let go close to another one or to the edge lines up with it.
fn snap((x, y): (i32, i32), (w, h): (i32, i32), others: &[[i32; 4]], [l, t, r, b]: [i32; 4], gap: i32) -> (i32, i32) {
    let near = |v: i32, all: Vec<i32>| all.into_iter().min_by_key(|a| (a - v).abs()).filter(|a| (a - v).abs() <= gap).unwrap_or(v);
    let xs = others.iter().flat_map(|o| [o[0], o[2] - w, o[2] + gap, o[0] - gap - w]).chain([l + gap, r - gap - w]).collect();
    let ys = others.iter().flat_map(|o| [o[1], o[3] - h, o[3] + gap, o[1] - gap - h]).chain([t + gap, b - gap - h]).collect();
    (near(x, xs).min(r - w).max(l), near(y, ys).min(b - h).max(t))
}

fn look(cfg: &Config, paths: &Paths) -> Theme {
    // The colours of a terminal mean nothing here.
    let t = Theme::load(&cfg.look.theme, &paths.themes()).ok().filter(|t| matches!(t.panel, Color::Rgb(..)));
    t.unwrap_or_default().personal(&cfg.look.accent, &cfg.look.robot)
}

/// What a picture was made of.
#[derive(PartialEq)]
enum View {
    Card(Card),
    Medi(Mood, u64),
}

#[derive(PartialEq)]
struct Drawn {
    view: View,
    scale: f32,
    back: u8,
    color: &'static str,
    /// Counts every new theme and settings file.
    version: u32,
}

fn modified(f: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(f).and_then(|m| m.modified()).ok()
}

struct Show<'a> {
    paths: &'a Paths,
    desk: Desk,
    cfg: Config,
    saved: Option<SystemTime>,
    /// The settings file is broken, so the settings before it count for now.
    cfg_unread: bool,
    theme: Theme,
    version: u32,
    shown: Vec<Gadget>,
    meter: Meter,
    reading: Reading,
    past: HashMap<Gadget, VecDeque<f32>>,
    alerts: Vec<Alert>,
    alerts_at: Option<SystemTime>,
    life: (Life, Instant),
    /// Where the user put them.
    places: BTreeMap<String, (i32, i32)>,
    drawn: HashMap<Gadget, Drawn>,
    sizes: HashMap<Gadget, (i32, i32)>,
    /// Everything has to be drawn and put in its place once, also what nobody sees.
    fresh: bool,
    start: Instant,
    poked: Option<Instant>,
}

impl Show<'_> {
    /// Reads the settings again. False when nothing is left to show.
    fn reload(&mut self) -> bool {
        let time = modified(&self.paths.config_file());
        let cfg = config::load(self.paths).0;
        if cfg.broken {
            // Somebody may be in the middle of writing it.
            self.cfg_unread = true;
            return true;
        }
        self.cfg_unread = false;
        (self.saved, self.cfg) = (time, cfg);
        self.theme = look(&self.cfg, self.paths);
        self.version += 1;
        self.fresh = true;
        self.places = std::fs::read(place_file(self.paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        self.desk.lock(self.cfg.widget.locked);
        let shown = gadget::shown(&self.cfg);
        for g in self.shown.iter().filter(|g| !shown.contains(g)) {
            self.desk.hide(*g as usize);
            self.drawn.remove(g);
            self.sizes.remove(g);
        }
        if shown != self.shown {
            self.meter = Meter::new(&shown);
            self.shown = shown;
        }
        self.life.0 = control::life(self.paths, &self.cfg);
        !self.shown.is_empty()
    }

    fn has(&self, g: Gadget) -> bool {
        self.shown.contains(&g)
    }

    fn read(&mut self) {
        self.reading = self.meter.read();
        let (r, share) = (&self.reading, |(a, b): (u64, u64)| (b > 0).then(|| a as f32 / b as f32 * 100.0));
        let net = Some(r.net_bps.0 + r.net_bps.1);
        for (g, v) in [
            (Gadget::Cpu, r.cpu),
            (Gadget::Gpu, r.gpu),
            (Gadget::Ram, share(r.ram)),
            (Gadget::Vram, share(r.vram)),
            (Gadget::Disk, r.disk),
            (Gadget::Network, net),
        ] {
            if let Some(v) = v.filter(|_| self.shown.contains(&g)) {
                let p = self.past.entry(g).or_default();
                p.push_back(v);
                p.drain(..p.len().saturating_sub(PAST));
            }
        }
        if self.has(Gadget::Alerts) || self.has(Gadget::Medi) {
            let time = modified(&store::alerts_file(self.paths));
            if time != self.alerts_at {
                (self.alerts_at, self.alerts) = (time, store::alerts(self.paths));
            }
        }
        if self.has(Gadget::Watcher) && self.life.1.elapsed() >= Duration::from_secs(30) {
            self.life = (control::life(self.paths, &self.cfg), Instant::now());
        }
    }

    /// Medi's picture now, and how many milliseconds it stays the same.
    fn medi(&self) -> (View, Option<u64>) {
        let hot = self.reading.temps[0].is_some_and(|t| t >= HOT_C) || self.reading.temps[1].is_some_and(|t| t >= CARD_C);
        let now = win::now();
        let worried = self.alerts.iter().rev().find(|a| a.rule.is_some()).is_some_and(|a| now - a.time < NEWS);
        let still = self.cfg.look.reduce_motion || gadget::choice(&self.cfg, Some(Gadget::Medi), Opt::Look) == "still";
        let mood = match () {
            _ if self.poked.is_some_and(|p| p.elapsed() < JOY) => Mood::Happy,
            _ if hot => Mood::Hot,
            _ if listen::idle() > NAP => Mood::Asleep,
            _ if worried => Mood::Worried,
            _ => Mood::Idle,
        };
        let ms = self.start.elapsed().as_millis() as u64;
        if still {
            return (View::Medi(mood, 0), (mood == Mood::Happy).then_some(JOY.as_millis() as u64));
        }
        if mood == Mood::Happy || gadget::choice(&self.cfg, Some(Gadget::Medi), Opt::Look) == "lively" {
            return (View::Medi(mood, ms + 1), Some(FRAME));
        }
        match blink(ms) {
            (shut, left) if mood == Mood::Idle => (View::Medi(if shut { Mood::Blink } else { mood }, 0), Some(left)),
            _ => (View::Medi(mood, 0), None),
        }
    }

    /// Draws what changed, of all of them or only of these.
    fn draw(&mut self, only: Option<Gadget>) {
        let retro = self.cfg.look.window == "retro";
        let (now, uptime) = (win::now(), win::uptime());
        let mut pictures = vec![];
        for g in self.shown.clone() {
            if only.is_some_and(|o| o != g) || !self.fresh && self.drawn.contains_key(&g) && !self.desk.seen(g as usize) {
                continue;
            }
            let view = if g == Gadget::Medi {
                self.medi().0
            } else {
                let (cfg, reading, past, alerts, life) = (&self.cfg, &self.reading, &self.past, &self.alerts[..], self.life.0);
                View::Card(card(g, &Facts { cfg, reading, past, alerts, life, now, uptime }))
            };
            let scale = screen(self.places.get(g.info().id).copied()).scale * gadget::scale(&self.cfg, g);
            let color = gadget::choice(&self.cfg, Some(g), Opt::Color);
            let d = Drawn { view, scale, back: gadget::back(&self.cfg, g), color, version: self.version };
            if self.drawn.get(&g) == Some(&d) {
                continue;
            }
            let p = match &d.view {
                View::Medi(mood, ms) => robot(&self.theme, *mood, *ms, scale),
                View::Card(c) => {
                    let t = self.theme.clone().personal(color, "");
                    paint(c, &Style { t: &t, k: scale, back: d.back, load: color == "load", retro })
                }
            };
            self.drawn.insert(g, d);
            pictures.push((g, p));
        }
        let mut resized = std::mem::take(&mut self.fresh);
        for (g, p) in &pictures {
            resized |= self.sizes.insert(*g, (p.w, p.h)) != Some((p.w, p.h));
        }
        let at = if resized { self.arranged() } else { HashMap::new() };
        for (g, p) in &pictures {
            let at = at.get(g).copied().or_else(|| self.desk.at(*g as usize)).unwrap_or_default();
            self.desk.show(*g as usize, at, p);
        }
        at.into_iter().for_each(|(g, at)| self.desk.place(g as usize, at));
    }

    /// Where each of them belongs.
    fn arranged(&self) -> HashMap<Gadget, (i32, i32)> {
        let main = screen(None);
        let one = |g: &Gadget| {
            let (w, h) = *self.sizes.get(g)?;
            // Its screen may be smaller now, or gone.
            let inside = |at: (i32, i32)| {
                let [l, t, r, b] = screen(Some(at)).area;
                (at.0.min(r - w).max(l), at.1.min(b - h).max(t))
            };
            Some((*g, (self.places.get(g.info().id).copied().map(inside), (w, h))))
        };
        let (who, list): (Vec<Gadget>, Vec<_>) = self.shown.iter().filter_map(one).unzip();
        who.into_iter().zip(arrange(&list, main.area, (GAP * main.scale) as i32)).collect()
    }

    /// Keeps the places of all of them after one was dragged, so the others do not move up.
    fn dropped(&mut self, id: usize) {
        let all: Vec<(Gadget, [i32; 4])> = self
            .shown
            .iter()
            .filter_map(|g| {
                let ((x, y), (w, h)) = (self.desk.at(*g as usize)?, *self.sizes.get(g)?);
                Some((*g, [x, y, x + w, y + h]))
            })
            .collect();
        for (g, [x, y, r, b]) in &all {
            let mut at = (*x, *y);
            if *g as usize == id {
                let s = screen(Some(at));
                let others: Vec<[i32; 4]> = all.iter().filter(|o| o.0 != *g).map(|o| o.1).collect();
                at = snap(at, (r - x, b - y), &others, s.area, (GAP * s.scale) as i32);
                self.desk.place(id, at);
            }
            self.places.insert(g.info().id.into(), at);
        }
        if let Ok(b) = serde_json::to_vec(&self.places) {
            let _ = std::fs::create_dir_all(&self.paths.data).map(|_| replace_file(&place_file(self.paths), b));
        }
    }

    /// The menu of one widget. What was chosen is saved, and counts at once.
    fn menu(&mut self, id: usize) -> Result<(), String> {
        let g = gadget::ALL[id].gadget;
        let watched = whole(&self.cfg) != Mode::Off;
        let mut picks: Vec<(String, Pick)> =
            vec![("Open Triage".into(), Pick::App(None)), ("Choose widgets".into(), Pick::App(Some(CHOOSE)))];
        picks.push((String::new(), Pick::Nothing));
        for (o, name) in [(Opt::Look, "Look"), (Opt::Size, "Size"), (Opt::Color, "Colour"), (Opt::Back, "Background")] {
            let next = gadget::next(&self.cfg, Some(g), o);
            // Medi has no card.
            if o == Opt::Look && g.info().looks.len() < 2 || g == Gadget::Medi && matches!(o, Opt::Color | Opt::Back) {
                continue;
            }
            let word = if next.is_empty() { "like the others" } else { next };
            picks.push((format!("{name}: {} → {word}", gadget::choice(&self.cfg, Some(g), o)), Pick::Set(o, next)));
        }
        picks.push((String::new(), Pick::Nothing));
        picks.push((if self.cfg.widget.locked { "Let the mouse move widgets" } else { "Lock all widgets in place" }.into(), Pick::Lock));
        picks.push(("Put all in order".into(), Pick::Tidy));
        if watched {
            picks.push(("Pause the watcher for 1 hour".into(), Pick::Pause));
        }
        picks.push((format!("Hide {}", if g == Gadget::Medi { "Medi" } else { "this widget" }), Pick::Hide(Some(g))));
        picks.push(("Hide all widgets".into(), Pick::Hide(None)));
        let lines: Vec<String> = picks.iter().map(|p| p.0.clone()).collect();
        let Some((_, pick)) = self.desk.menu(id, &lines).and_then(|n| picks.into_iter().nth(n)) else { return Ok(()) };
        match pick {
            Pick::Nothing => {}
            Pick::App(what) => live::open_app(what)?,
            Pick::Set(o, v) => config::save(self.paths, &g.section(), o.key(), v)?,
            Pick::Lock => config::save(self.paths, "widget", "locked", !self.cfg.widget.locked)?,
            Pick::Tidy => tidy(self.paths)?,
            Pick::Pause => store::answer(self.paths, Say::Pause(win::now() + 3600))?,
            Pick::Hide(Some(g)) => config::save(self.paths, &g.section(), "on", false)?,
            Pick::Hide(None) => config::save(self.paths, "widget", "on", false)?,
        }
        Ok(())
    }
}

/// What `triage window` opens for "Choose widgets", in the place of an alert.
pub const CHOOSE: &str = "widgets";

enum Pick {
    Nothing,
    App(Option<&'static str>),
    Set(Opt, &'static str),
    Lock,
    Tidy,
    Pause,
    /// One of them, or all.
    Hide(Option<Gadget>),
}

/// Runs until they are switched off or the user signs out.
pub fn run(paths: &Paths) -> Result<(), String> {
    let n = names(paths);
    let Some(_only) = listen::only_one(&n.lock) else { return Ok(()) };
    let mut s = Show {
        paths,
        desk: Desk::new(&n.stop, &n.news)?,
        cfg: Config::default(),
        saved: None,
        cfg_unread: false,
        theme: Theme::default(),
        version: 0,
        shown: vec![],
        meter: Meter::new(&[]),
        reading: Reading::default(),
        past: HashMap::new(),
        alerts: vec![],
        alerts_at: None,
        life: (Life::Off, Instant::now()),
        places: BTreeMap::new(),
        drawn: HashMap::new(),
        sizes: HashMap::new(),
        fresh: true,
        start: Instant::now(),
        poked: None,
    };
    if !s.reload() {
        return Ok(());
    }
    // Speeds need two readings with some time between them.
    let mut due = Instant::now() + Duration::from_millis(400);
    let (mut looks, mut medi_seen, mut changed) = (0u32, false, false);
    loop {
        if std::mem::take(&mut changed) {
            let before = s.shown.clone();
            if !s.reload() {
                return Ok(());
            }
            let wait = match () {
                _ if s.cfg_unread => 2000,
                _ if s.shown != before => 300,
                _ => 0,
            };
            due = Instant::now() + Duration::from_millis(wait);
        }
        for id in s.desk.lost() {
            // Explorer started again, and took everything on the desktop with it.
            s.drawn.remove(&gadget::ALL[id].gadget);
            (s.fresh, due) = (true, Instant::now());
        }
        if Instant::now() >= due && !s.desk.busy() {
            if modified(&paths.config_file()) != s.saved || s.cfg_unread {
                changed = true;
                continue;
            }
            if s.desk.screens_changed() {
                s.drawn.clear();
                s.fresh = true;
            }
            let on_ac = power::status().ACLineStatus != 0;
            let quiet = listen::disturbs();
            // Nobody sees them behind a game or a large window, so they cost nothing there.
            let seen = s.fresh || !quiet && s.shown.iter().any(|g| s.desk.seen(*g as usize));
            if seen {
                s.read();
                s.draw(None);
                looks += 1;
                if looks == 3 {
                    // Starting needs memory that is never used again.
                    listen::trim_memory();
                }
            }
            medi_seen = seen && s.has(Gadget::Medi) && s.desk.seen(Gadget::Medi as usize);
            let every = if on_ac && !quiet { s.cfg.widget.seconds } else { s.cfg.widget.seconds.max(5) };
            due = Instant::now() + Duration::from_secs(every as u64);
        }
        let mut left = due.saturating_duration_since(Instant::now()).as_millis() as u64;
        if medi_seen && !s.desk.busy() {
            s.draw(Some(Gadget::Medi));
            left = left.min(s.medi().1.unwrap_or(left));
        }
        // While one is dragged, only the mouse counts.
        let Some((news, did)) = s.desk.wait(if s.desk.busy() { 50 } else { left as u32 + 1 }) else { return Ok(()) };
        changed = news;
        for (id, d) in did {
            match d {
                Did::Poke => s.poked = Some(Instant::now()),
                Did::Open => drop(live::open_app(None)),
                Did::Moved => {
                    s.dropped(id);
                    changed = true;
                }
                // What could not be saved stays as it is, and the menu shows it.
                Did::Menu => {
                    let _ = s.menu(id);
                    changed = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::layered;
    use crate::core::gadget::ALL;
    use crate::testutil::TempDir;
    use crate::win::desk::finished;

    fn facts<'a>(cfg: &'a Config, reading: &'a Reading, past: &'a HashMap<Gadget, VecDeque<f32>>, alerts: &'a [Alert]) -> Facts<'a> {
        Facts { cfg, reading, past, alerts, life: Life::Running, now: 1_800_000_000, uptime: 200_000 }
    }

    fn alerts() -> Vec<Alert> {
        let a = |ago: i64, title: &str| Alert::new(1_800_000_000 - ago, Some(Rule::Busy), "x", title.into(), "".into());
        vec![a(90_000, "Something new at startup"), a(1200, "Exporter keeps the processor busy")]
    }

    fn style(t: &Theme, k: f32, back: u8) -> Style<'_> {
        Style { t, k, back, load: true, retro: true }
    }

    /// Every widget in every look, at three sizes: nothing is cut off, and text is there and readable.
    #[test]
    fn every_look_fits_its_card() {
        let (t, list) = (Theme::default(), alerts());
        let mut sheet = vec![];
        for i in ALL.iter().filter(|i| i.gadget != Gadget::Medi) {
            for l in i.looks {
                let cfg =
                    layered(&[&format!("[widgets.{}]\nlook = '{l}'\n[watcher]\nmode = 'fix'\nrules = {{ heat = 'fix' }}", i.id)]).unwrap();
                let (reading, past) = crate::tui::gadgets::example(i.gadget);
                let c = card(i.gadget, &facts(&cfg, &reading, &past, &list));
                assert!(!c.rows.is_empty(), "{} {l}", i.id);
                for k in [1.0, 1.5, 2.0] {
                    let p = paint(&c, &style(&t, k, 222));
                    assert!(p.texts.iter().all(|t| t.x >= 0 && t.w >= 0 && t.x + t.w <= p.w && t.y + t.h < p.h), "{} {l} {k}", i.id);
                    let px = finished(&p);
                    assert!(px.iter().all(|c| c[..3].iter().all(|v| *v <= c[3])), "no colour is brighter than its opacity");
                    assert_eq!((px[0][3], px[(p.h / 2 * p.w) as usize][3]), (0, 222), "a missing corner, and see-through glass");
                    assert_ne!(px, p.px);
                    if k == 1.5 {
                        sheet.push(p);
                    }
                }
                // Text without a card behind it is still solid.
                let px = finished(&paint(&c, &style(&t, 1.5, 1)));
                assert!(px.iter().filter(|c| c[3] > 200).count() > 200);
                // What nobody can tell apart needs no new picture.
                assert_eq!(c, card(i.gadget, &facts(&cfg, &reading, &past, &list)));
            }
        }
        for (mood, ms) in [(Mood::Idle, 0), (Mood::Blink, 0), (Mood::Happy, 300)] {
            let p = robot(&t, mood, ms, 1.5);
            assert!(p.h <= 90 && finished(&p)[0][3] == 0);
            sheet.push(p);
        }
        if let Some(to) = std::env::var_os("TRIAGE_WIDGET_BMP") {
            // All on a wallpaper of one colour, as a plain bitmap.
            let (w, h) = (1500, 1160);
            let sizes: Vec<_> = sheet.iter().map(|p| (None, (p.w, p.h))).collect();
            let mut out = vec![[0x60u8, 0x40, 0x30, 255]; (w * h) as usize];
            for (p, (x, y)) in sheet.iter().zip(arrange(&sizes, [0, 0, w, h], 10)) {
                for (i, c) in finished(p).iter().enumerate() {
                    let o = &mut out[((y + i as i32 / p.w) * w + x + i as i32 % p.w) as usize];
                    (0..3).for_each(|j| o[j] = (c[j] as u32 + o[j] as u32 * (255 - c[3] as u32) / 255) as u8);
                }
            }
            let over = out.concat();
            let mut b = b"BM".to_vec();
            for v in [54 + over.len() as u32, 0, 54, 40, w as u32, (-h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            std::fs::write(to, [b, over].concat()).unwrap();
        }
    }

    #[test]
    fn they_find_their_places() {
        let screen = [0, 0, 1000, 500];
        let s = (100, 200);
        // Down, then to the left.
        assert_eq!(arrange(&[(None, s); 3], screen, 10), [(890, 10), (890, 220), (780, 10)]);
        // Around one the user put somewhere.
        assert_eq!(arrange(&[(None, s), (Some((880, 50)), s)], screen, 10), [(890, 260), (880, 50)]);
        assert_eq!(arrange(&[(None, (5000, 5000))], screen, 10), [(0, 10)], "larger than the screen");
        // One grew into the one below. With no room there, it goes to a free spot.
        assert_eq!(arrange(&[(Some((880, 150)), s), (Some((880, 10)), s)], screen, 10), [(880, 220), (880, 10)]);
        assert_eq!(arrange(&[(Some((880, 290)), s), (Some((880, 100)), s)], screen, 10), [(770, 10), (880, 100)]);
        let one = [[500, 100, 600, 300]];
        assert_eq!(snap((505, 306), s, &one, screen, 10), (500, 300), "below its neighbour, inside the screen");
        assert_eq!(snap((612, 96), s, &one, screen, 10), (610, 100), "next to it");
        assert_eq!(snap((300, 50), s, &one, screen, 10), (300, 50), "far from everything");
        assert_eq!(snap((985, -40), s, &[], screen, 10), (900, 0));
    }

    #[test]
    fn calm_medi_wakes_the_pc_twice_for_a_blink() {
        let (mut ms, mut shut, mut wakes) = (0, 0, 0);
        while ms < 600_000 {
            let (s, left) = blink(ms);
            assert!(left > 0 && blink(ms + left - 1).0 == s && blink(ms + left).0 != s, "{ms}");
            (ms, shut, wakes) = (ms + left, shut + s as u32, wakes + 1);
        }
        assert!((95..=105).contains(&shut) && wakes <= 2 * shut + 1, "{shut} {wakes}");
    }

    #[test]
    fn switching_is_kept() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        let shown = || gadget::shown(&config::load(&paths).0);
        set(&paths, Some(Gadget::Clock), true).unwrap();
        assert!(shown().contains(&Gadget::Clock) && shown().contains(&Gadget::Cpu), "one that is chosen is also seen");
        set(&paths, Some(Gadget::Cpu), false).unwrap();
        assert!(!shown().contains(&Gadget::Cpu));
        set(&paths, None, false).unwrap();
        assert!(shown().is_empty());
        set(&paths, None, true).unwrap();
        assert!(shown().contains(&Gadget::Clock) && !shown().contains(&Gadget::Cpu), "the choice outlives the big switch");
        tidy(&paths).unwrap();
        assert_eq!(config::load(&paths).1, None, "nothing in the file is unknown");
    }
}
