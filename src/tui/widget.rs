//! Medi on the desktop: the robot, how the PC is doing, and what uses it. A program of its own, so
//! the watcher stays small whether Medi is there or not.

use super::pixel::{self, Mood};
use super::theme::Theme;
use crate::core::config::{self, Config};
use crate::core::fmt::{dec, size};
use crate::core::paths::{Paths, replace_file};
use crate::core::sampler::Sampler;
use crate::core::snapshot::{HOT_C, Hold};
use crate::core::watch::store::{self, Alert, Say};
use crate::core::watch::{Mode, control, live, whole};
use crate::win::desk::{Desk, Did, Picture, Text};
use crate::win::{self, listen};
use ratatui::style::Color;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Between two pictures: 60 in a second.
const FRAME: u32 = 16;
/// Between two looks at the PC.
const LOOK: Duration = Duration::from_secs(2);
/// An alert makes Medi worried for this long.
const NEWS: i64 = 3600;
/// Nobody touched the PC for this long: Medi sleeps.
const NAP: u64 = 300;
/// The graphics card counts as hot from here on, as for the watcher.
const CARD_C: f32 = 85.0;

fn names(paths: &Paths) -> (String, String) {
    let n = control::names(paths);
    (format!("{}-widget", n.lock), format!("{}-widget", n.stop))
}

pub fn running(paths: &Paths) -> bool {
    listen::exists(&names(paths).0)
}

/// Shows Medi, if he is not there already.
pub fn start(paths: &Paths) -> Result<(), String> {
    if cfg!(test) || running(paths) {
        return Ok(());
    }
    live::child(&["widget", "run"])?.spawn().map(drop).map_err(|e| format!("Medi could not start: {e}"))
}

/// Asks him to go, without waiting.
pub fn ask_to_stop(paths: &Paths) {
    listen::ring(&names(paths).1);
}

pub fn stop(paths: &Paths) -> Result<(), String> {
    ask_to_stop(paths);
    let gone = || (0..50).any(|_| !running(paths) || (std::thread::sleep(Duration::from_millis(100)), false).1);
    if gone() { Ok(()) } else { Err("Medi on the desktop does not go. Close his menu and try again".into()) }
}

/// Switches him on or off, now and for every later start.
pub fn set(paths: &Paths, on: bool) -> Result<(), String> {
    config::save(paths, "widget", "on", on)?;
    if on { start(paths) } else { stop(paths) }
}

/// What the panel says.
#[derive(Clone, Default)]
struct Facts {
    /// Name, percent, and what stands next to it.
    bars: Vec<(&'static str, f32, String)>,
    /// Program, and what it uses.
    programs: Vec<(String, String)>,
    news: Option<String>,
    worried: bool,
    hot: bool,
}

fn facts(s: &mut Sampler, alerts: &[Alert], now: i64) -> Facts {
    let x = s.sample(false);
    let degrees = |t: Option<f32>| t.map_or(String::new(), |t| format!(" {}°C", dec(t as f64, 0)));
    let total = x.sys.mem_used + listen::free_memory();
    let mem = x.sys.mem_used as f32 / total.max(1) as f32 * 100.0;
    let percent = |v: f32| format!("{}%", dec(v as f64, 0));
    let mut all: Vec<(String, f32, f32, u64)> = vec![];
    for p in x.procs.iter().filter(|p| p.pid > 4) {
        match all.iter_mut().find(|a| a.0 == p.app) {
            Some(a) => (a.1, a.2, a.3) = (a.1 + p.cpu, a.2.max(p.gpu), a.3 + p.mem),
            None => all.push((p.app.clone(), p.cpu, p.gpu, p.mem)),
        }
    }
    all.sort_by(|a, b| b.1.max(b.2).total_cmp(&a.1.max(a.2)).then(b.3.cmp(&a.3)));
    let last = alerts.iter().rev().find(|a| a.rule.is_some() && now - a.time < 86_400);
    Facts {
        bars: vec![
            ("CPU", x.sys.cpu, percent(x.sys.cpu) + &degrees(x.sys.temp_c)),
            ("GPU", x.sys.gpu, percent(x.sys.gpu) + &degrees(x.sys.gpu_temp)),
            ("RAM", mem, size(x.sys.mem_used)),
        ],
        programs: all.into_iter().take(3).map(|(n, cpu, gpu, mem)| (n, format!("{} {}", percent(cpu.max(gpu)), size(mem)))).collect(),
        news: last.map(|a| a.title.clone()),
        worried: last.is_some_and(|a| now - a.time < NEWS),
        hot: x.sys.hold() == Some(Hold::Heat) || x.sys.temp_c.is_some_and(|t| t >= HOT_C) || x.sys.gpu_temp.is_some_and(|t| t >= CARD_C),
    }
}

/// `shown` are the bars on their way to the new values. `k` is the scale of the screen.
fn picture(f: &Facts, shown: &[f32], t: &Theme, mood: Mood, ms: u64, k: f32) -> Picture {
    let d = |v: f32| (v * k).round() as i32;
    let rgb = |c: Color| if let Color::Rgb(r, g, b) = c { [r, g, b] } else { [128; 3] };
    let (one, w) = (d(2.0).max(1), d(288.0));
    let (mw, mh, medi) = pixel::medi_alone(t, mood, ms, 3);
    let (top, line) = (mh as i32 * one, d(19.0));
    let rows = f.bars.len() + f.programs.len() + 1;
    let mut p = Picture::new(w, top + rows as i32 * line + d(30.0));
    let left = (w - mw as i32 * one) / 2;
    for (i, [r, g, b, a]) in medi.into_iter().enumerate() {
        let (x, y) = (left + (i % mw) as i32 * one, (i / mw) as i32 * one);
        p.rect(x, y, one, one, [r, g, b], a);
    }

    // The panel, with a pixel missing at each corner like an old window.
    const GLASS: u8 = 225;
    let (nick, h) = (d(4.0), p.h);
    p.rect(nick, top, w - 2 * nick, h - top, rgb(t.panel), GLASS);
    p.rect(0, top + nick, w, h - top - 2 * nick, rgb(t.panel), GLASS);
    p.rect(nick, top, w - 2 * nick, d(2.0).max(1), rgb(t.accent), 255);

    let (pad, font) = (d(12.0), d(12.0));
    let mut y = top + d(11.0);
    let mut say = |x, y, w, right, c: Color, s: &str| {
        p.texts.push(Text { x, y, w, h: font, right, color: rgb(c), text: s.chars().filter(|c| !c.is_control()).collect() });
    };
    let mut lit = vec![];
    for ((name, _, value), at) in f.bars.iter().zip(shown) {
        say(pad, y, d(36.0), false, t.soft, name);
        say(w - pad - d(90.0), y, d(90.0), true, t.text, value);
        lit.push((y + d(3.0), *at));
        y += line;
    }
    let rule = y + d(3.0);
    y += d(8.0);
    for (name, uses) in &f.programs {
        say(pad, y, d(156.0), false, t.soft, name);
        say(w - pad - d(108.0), y, d(108.0), true, t.dim, uses);
        y += line;
    }
    let (c, news) = match &f.news {
        _ if f.hot => (t.pink, "The PC is hot"),
        Some(n) => (if f.worried { t.amber } else { t.dim }, n.as_str()),
        None => (t.green, "All calm"),
    };
    say(pad + d(12.0), y, w - 2 * pad - d(12.0), false, c, news);

    const PARTS: i32 = 14;
    for (y, at) in lit {
        let c = if at >= 90.0 {
            t.pink
        } else if at >= 70.0 {
            t.amber
        } else {
            t.green
        };
        for i in 0..PARTS {
            // The last block fills up slowly, so the bar glides.
            let part = (at / 100.0 * PARTS as f32 - i as f32).clamp(0.0, 1.0);
            p.rect(pad + d(36.0) + i * d(8.0), y, d(6.0), d(9.0), rgb(super::fx::mix(t.surface, c, part)), 255);
        }
    }
    p.rect(pad, rule, w - 2 * pad, d(1.0).max(1), rgb(t.border), 255);
    p.rect(pad, y + d(5.0), d(6.0), d(6.0), rgb(c), 255);
    p
}

fn look(cfg: &Config, paths: &Paths) -> Theme {
    // The colours of a terminal mean nothing here.
    let t = Theme::load(&cfg.look.theme, &paths.themes()).ok().filter(|t| matches!(t.panel, Color::Rgb(..)));
    t.unwrap_or_default().personal(&cfg.look.accent, &cfg.look.robot)
}

/// Runs until he is switched off or the user signs out.
pub fn run(paths: &Paths) -> Result<(), String> {
    let (lock, stop) = names(paths);
    let Some(_only) = listen::only_one(&lock) else { return Ok(()) };
    let place = paths.data.join("widget.json");
    let at = std::fs::read(&place).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let mut desk = Desk::new(&stop, at)?;
    let file = || std::fs::metadata(paths.config_file()).and_then(|m| m.modified()).ok();
    let (mut cfg, _) = config::load(paths);
    let (mut theme, mut saved) = (look(&cfg, paths), file());

    // Reading takes a moment, and must never hold up the picture or the desktop.
    let shared = Arc::new(Mutex::new(Facts::default()));
    let (out, data) = (shared.clone(), paths.clone());
    std::thread::spawn(move || {
        let mut s = Sampler::new(false);
        loop {
            if !listen::disturbs() {
                let f = facts(&mut s, &store::alerts(&data), win::now());
                *out.lock().unwrap_or_else(|e| e.into_inner()) = f;
            }
            std::thread::sleep(LOOK);
        }
    });

    let (start, mut looked, mut quiet) = (Instant::now(), Instant::now(), false);
    let mut shown = vec![0.0f32; 3];
    let mut poked: Option<Instant> = None;
    loop {
        if looked.elapsed() >= LOOK {
            looked = Instant::now();
            // Nobody sees him behind a game, so he stands still and costs it nothing.
            quiet = listen::disturbs();
            if file() != saved {
                saved = file();
                cfg = config::load(paths).0;
                theme = look(&cfg, paths);
                if !cfg.widget.on {
                    return Ok(());
                }
            }
        }
        let still = cfg.look.reduce_motion;
        if !quiet {
            let f = shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
            for (s, b) in shown.iter_mut().zip(&f.bars) {
                *s += (b.1 - *s) * if still { 1.0 } else { 0.08 };
            }
            let mood = match () {
                _ if poked.is_some_and(|p| p.elapsed().as_secs() < 3) => Mood::Happy,
                _ if f.hot => Mood::Hot,
                _ if listen::idle() > NAP => Mood::Asleep,
                _ if f.worried => Mood::Worried,
                _ => Mood::Idle,
            };
            let ms = if still { 0 } else { start.elapsed().as_millis() as u64 };
            let k = desk.scale();
            desk.show(&picture(&f, &shown, &theme, mood, ms, k));
        }
        let Some(did) = desk.wait(if quiet || still { 500 } else { FRAME }) else { return Ok(()) };
        for d in did {
            match d {
                Did::Poke => poked = Some(Instant::now()),
                Did::Open => drop(live::open_app(None)),
                Did::Moved => {
                    if let Some(b) = desk.moved().and_then(|at| serde_json::to_vec(&at).ok()) {
                        let _ = std::fs::create_dir_all(&paths.data).map(|_| replace_file(&place, b));
                    }
                }
                Did::Menu => {
                    let mut lines = vec!["Open Triage".to_string(), "Hide Medi".into()];
                    let watched = whole(&cfg) != Mode::Off;
                    if watched {
                        lines.push("Pause the watcher for 1 hour".into());
                    }
                    let all = store::alerts(paths);
                    let recent: Vec<&Alert> = all.iter().rev().filter(|a| a.rule.is_some()).take(5).collect();
                    let first = lines.len() + 1;
                    if !recent.is_empty() {
                        lines.push(String::new());
                        lines.extend(recent.iter().map(|a| a.title.clone()));
                    }
                    match desk.menu(&lines) {
                        Some(0) => drop(live::open_app(None)),
                        Some(1) => return config::save(paths, "widget", "on", false),
                        Some(2) if watched => drop(store::answer(paths, Say::Pause(win::now() + 3600))),
                        Some(n) if n >= first => drop(recent.get(n - first).map(|a| live::open_app(Some(a.id())))),
                        _ => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use crate::win::desk::finished;

    fn some() -> Facts {
        let two = |a: &str, b: &str| (a.to_string(), b.to_string());
        Facts {
            bars: vec![("CPU", 24.0, "24% 61°C".into()), ("GPU", 78.0, "78% 74°C".into()), ("RAM", 45.0, "14.2 GB".into())],
            programs: vec![two("Game", "41% 5.3 GB"), two("Browser with a very long name", "12% 1.9 GB"), two("Editor", "3% 610 MB")],
            news: Some("Exporter keeps the processor busy".into()),
            ..Default::default()
        }
    }

    #[test]
    fn the_picture_is_see_through_around_medi_and_readable_below() {
        let (f, t) = (some(), Theme::default());
        for (k, mood) in [(1.0, Mood::Idle), (1.5, Mood::Worried), (2.0, Mood::Hot)] {
            let p = picture(&f, &[24.0, 78.0, 45.0], &t, mood, 1234, k);
            let px = finished(&p);
            assert!(px.iter().all(|c| c[..3].iter().all(|v| *v <= c[3])), "no colour is brighter than its opacity");
            assert_eq!((px[0][3], px[p.w as usize - 1][3]), (0, 0));
            // Under its text the panel keeps its opacity, and the text is there.
            let row = |y: i32| &px[(y * p.w) as usize..((y + 1) * p.w) as usize];
            assert!(row(p.h * 3 / 4).iter().all(|c| c[3] >= 225));
            assert!(p.texts.iter().all(|t| t.x >= 0 && t.x + t.w <= p.w && t.y + t.h < p.h));
            assert_ne!(px, p.px);
        }
        if let Some(to) = std::env::var_os("TRIAGE_WIDGET_BMP") {
            let p = picture(&f, &[24.0, 78.0, 45.0], &t, Mood::Idle, 1234, 2.0);
            // On a wallpaper of one colour, as a plain bitmap.
            let over: Vec<u8> = finished(&p)
                .iter()
                .flat_map(|c| {
                    let mix = |i: usize, w: u32| (c[i] as u32 + w * (255 - c[3] as u32) / 255) as u8;
                    [mix(0, 0x60), mix(1, 0x40), mix(2, 0x30), 255]
                })
                .collect();
            let mut b = b"BM".to_vec();
            for v in [54 + over.len() as u32, 0, 54, 40, p.w as u32, (-p.h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            std::fs::write(to, [b, over].concat()).unwrap();
        }
    }

    #[test]
    fn switching_is_kept_and_the_readings_fit() {
        let t = TempDir::new();
        let paths = Paths { config: t.path().join("c"), data: t.path().join("d") };
        for on in [true, false] {
            set(&paths, on).unwrap();
            assert_eq!(config::load(&paths).0.widget.on, on);
        }
        let mut a = Alert::new(1000, Some(crate::core::watch::Rule::Busy), "x", "Busy".into(), "".into());
        a.time = 1000;
        let mut s = Sampler::new(false);
        let f = facts(&mut s, &[a.clone()], 1100);
        assert_eq!((f.bars.len(), f.news.as_deref(), f.worried), (3, Some("Busy"), true));
        assert!(f.bars[2].1 > 0.0 && f.bars[2].1 < 100.0 && f.programs.len() == 3);
        let f = facts(&mut s, &[a], 1000 + 2 * NEWS);
        assert!(f.news.is_some() && !f.worried);
    }
}
