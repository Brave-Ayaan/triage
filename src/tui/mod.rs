//! The full-screen app: terminal setup, the event loop, and the frame every screen shares.

mod app;
mod fx;
mod keys;
mod modal;
mod pixel;
mod screens;
#[cfg(test)]
mod snap;
mod splash;
mod theme;
mod ui;

use crate::core::config;
use crate::core::ops;
use crate::core::paths::Paths;
use crate::core::sampler::Sampler;
use crate::core::snapshot::Snapshot;
use crate::win;
use app::{App, JobKind, Msg, TABS};
use keys::Action;
use modal::Modal;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture};
use ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{cursor, execute};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::io::{self, BufWriter, Write, stdout};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use theme::Depth;
use ui::{Hit, Ui, bold, fg, width};

/// Nothing redraws more often than this.
const FRAME: Duration = Duration::from_millis(33);

fn restore() {
    // One by one and the important ones first: crossterm stops at the first command that fails, and
    // "stop capturing the mouse" fails when it was never captured.
    let mut o = stdout();
    let _ = execute!(o, EndSynchronizedUpdate);
    let _ = execute!(o, LeaveAlternateScreen);
    let _ = execute!(o, cursor::Show);
    let _ = execute!(o, DisableFocusChange);
    let _ = execute!(o, DisableMouseCapture);
    let _ = disable_raw_mode();
}

/// Puts the terminal back however the app ends.
struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        restore();
    }
}

pub fn run() -> i32 {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        restore();
        old(p);
    }));
    match open() {
        Ok(()) => 0,
        Err(e) => {
            restore();
            eprintln!("The terminal could not be used: {e}");
            3
        }
    }
}

fn open() -> io::Result<()> {
    let start = Instant::now();
    let paths = Paths::find();
    let first = !paths.config_file().exists();
    let (cfg, problem) = config::load(&paths);
    if let Err(e) = config::create_file(&paths) {
        eprintln!("{e}");
    }
    let ansi = ratatui::crossterm::ansi_support::supports_ansi();
    enable_raw_mode()?;
    let _restore = Restore;
    execute!(stdout(), EnterAlternateScreen, SetTitle("Triage"), EnableFocusChange, cursor::Hide)?;
    if cfg.look.mouse {
        execute!(stdout(), EnableMouseCapture)?;
    }
    let mut term = Terminal::new(CrosstermBackend::new(BufWriter::with_capacity(1 << 16, stdout())))?;

    let (tx, rx) = channel();
    let mut app = App::new(paths, cfg, Some(tx.clone()));
    let var = |n: &str| std::env::var(n).ok();
    app.depth = Depth::detect(var, ansi);
    // The classic console draws an empty box for characters its font does not have.
    app.basic = ["WT_SESSION", "TERM_PROGRAM", "TERM", "ALACRITTY_WINDOW_ID"].iter().all(|n| var(n).is_none());
    if let Some(p) = problem {
        app.say(p);
    }
    if (first || app.cfg.look.splash) && !app.still() {
        app.splash = Some(app.now);
    }
    if first {
        app.open(Modal::Welcome);
    }
    app.load_facts();
    let sampler = start_sampler(&app, tx.clone());
    let input = tx;
    std::thread::spawn(move || while event::read().is_ok_and(|e| input.send(Msg::Input(e)).is_ok()) {});
    let (paths, cfg) = (app.paths.clone(), app.cfg.clone());
    std::thread::spawn(move || ops::tidy(&paths, &cfg));

    while !app.quit {
        app.now = start.elapsed().as_millis() as u64 + 1;
        app.clock = win::now();
        if app.splash.is_some_and(|s| app.now - s >= splash::LENGTH) {
            app.splash = None;
        }
        app.tick();
        if app.sampling.load(Relaxed) {
            sampler.unpark();
        }
        let mut wake = None;
        execute!(term.backend_mut(), BeginSynchronizedUpdate)?;
        term.draw(|f| {
            let area = f.area();
            app.page = area.height.saturating_sub(12).max(4) as usize;
            let (hits, w) = frame(&app, f.buffer_mut());
            (app.hits, wake) = (hits, w);
        })?;
        execute!(term.backend_mut(), EndSynchronizedUpdate)?;
        term.backend_mut().flush()?;

        let minute = app.now + (60 - win::now().rem_euclid(60) as u64) * 1000;
        let next = [wake, app.event_ends(), Some(minute)].into_iter().flatten().min().unwrap_or(minute);
        let drawn = Instant::now();
        let wait = Duration::from_millis(next.saturating_sub(start.elapsed().as_millis() as u64)).max(FRAME);
        if let Ok(m) = rx.recv_timeout(wait) {
            app.now = start.elapsed().as_millis() as u64 + 1;
            // Collect what arrives within one frame. Keys show at once.
            let mut hurry = matches!(m, Msg::Input(_));
            app.update(m);
            loop {
                let left = if hurry { Duration::ZERO } else { FRAME.saturating_sub(drawn.elapsed()) };
                let Ok(m) = rx.recv_timeout(left) else { break };
                hurry |= matches!(m, Msg::Input(_));
                app.update(m);
            }
        }
    }
    Ok(())
}

/// One reading per second while the Dashboard is visible; asleep otherwise.
fn start_sampler(app: &App, tx: Sender<Msg>) -> std::thread::Thread {
    let on = app.sampling.clone();
    let t = std::thread::spawn(move || {
        let mut s = Sampler::new(false);
        std::thread::sleep(Duration::from_millis(300));
        loop {
            while !on.load(Relaxed) {
                std::thread::park();
            }
            if tx.send(Msg::Sample(Box::new(s.sample()))).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    t.thread().clone()
}

/// Draws everything. Returns the areas the mouse can hit and when to draw again.
pub fn frame(app: &App, buf: &mut Buffer) -> (Vec<(Rect, Hit)>, Option<u64>) {
    let area = buf.area;
    let mut ui = Ui { app, buf, hits: vec![], wake: None };
    ui.fill(area, app.theme.bg);
    if area.width < 80 || area.height < 24 {
        ui.center(area, area.height / 2, "Triage needs a window of at least 80 × 24", fg(app.theme.text));
    } else if let Some(at) = app.splash {
        splash::draw(&mut ui, area, app.now - at);
    } else {
        whole(&mut ui, area);
    }
    let (hits, wake) = (std::mem::take(&mut ui.hits), ui.wake);
    theme::finish(buf, &app.theme, app.depth, app.basic, app.cfg.look.crt);
    (hits, wake)
}

fn whole(ui: &mut Ui, area: Rect) {
    let app = ui.app;
    let wide = area.width >= 100 && area.height >= 30;
    let body = if wide { Rect::new(1, 3, area.width - 2, area.height - 4) } else { Rect::new(0, 2, area.width, area.height - 3) };
    screens::draw(ui, body, wide);
    // Switching tabs dithers the new screen in within 150 ms.
    if !app.still() && app.tab_at > 0 && app.now - app.tab_at < fx::REVEAL / 2 {
        fx::reveal(ui.buf, &app.theme, body, Some((app.now - app.tab_at) * 2));
        ui.wake(app.now + fx::TICK / 2);
    }
    let window = app.modal.as_ref().map(|m| (m, app.now - app.modal_at));
    let closing = app.closing.as_ref().map(|(m, at)| (m, fx::OPEN.saturating_sub(app.now - at)));
    if let Some((m, age)) = window.or(closing) {
        let behind = Rect { x: 0, y: 2, width: area.width, height: area.height - 3 };
        let age = if app.still() { fx::OPEN } else { age };
        ui.hits.clear();
        fx::dim(ui.buf, &app.theme, behind, age >= fx::DIM);
        let r = modal::rect(app, m, area);
        let before = (age < fx::OPEN).then(|| ui.buf.clone());
        modal::draw(ui, m, r);
        if let Some(b) = before {
            // Column by column: the part not yet reached shows what was there.
            let shown = r.width * (age.saturating_sub(fx::DIM) * 4 / (fx::OPEN - fx::DIM)) as u16 / 4;
            for p in behind.positions().filter(|p| p.x >= r.x + shown) {
                ui.buf[p] = b[p].clone();
            }
            ui.wake(app.now + 25);
        }
    }
    strip(ui, area);
    tabs(ui, area);
    footer(ui, area);
}

/// The label at the far left: its text, its colour, and whether something is running.
fn pill(app: &App) -> (String, Color, bool) {
    use crate::core::model::Severity;
    let t = &app.theme;
    if let Some(j) = &app.job {
        let pct = format!("{:.0}%", (j.part * 100.0).min(99.0));
        let step = format!("{}/{}", (j.done.len() + 1).min(j.steps.max(1)), j.steps.max(1));
        return match j.kind {
            JobKind::Scan => (format!("SCANNING {pct}"), t.amber, true),
            JobKind::Clean => (format!("CLEANING {pct}"), t.pink, true),
            JobKind::Apply => (format!("APPLYING {step}"), t.pink, true),
            JobKind::Undo => (format!("UNDOING {step}"), t.pink, true),
            JobKind::Bench => (format!("MEASURING {pct}"), t.amber, true),
            JobKind::Admin | JobKind::Online => ("CHECKING".into(), t.amber, true),
            JobKind::Free | JobKind::Remove => (format!("DELETING {step}"), t.pink, true),
        };
    }
    let Some(s) = &app.scan else { return ("IDLE".into(), t.soft, false) };
    let (bad, warn) = (s.count(Severity::Problem), s.count(Severity::Warn));
    match (bad, warn) {
        (0, 0) => ("HEALTHY".into(), t.green, false),
        (0, n) => (format!("{n} TO FIX"), t.amber, false),
        (1, _) => ("1 PROBLEM".into(), t.pink, false),
        (n, _) => (format!("{n} PROBLEMS"), t.pink, false),
    }
}

/// The darker of the two shades a busy label blinks between.
fn shade(c: Color) -> Color {
    let Color::Rgb(r, g, b) = c else { return c };
    let d = |v: u8| (v as u16 * 3 / 4) as u8;
    Color::Rgb(d(r), d(g), d(b))
}

fn strip(ui: &mut Ui, area: Rect) {
    let app = ui.app;
    let t = ui.t();
    ui.fill(Rect { height: 1, ..area }, t.strip);
    let (label, color, busy) = pill(app);
    let (blink, next) = if busy { app.frame(500, 2) } else { (0, None) };
    next.into_iter().for_each(|n| ui.wake(n));
    let x = ui.text(1, 0, format!(" {label} "), bold(t.ink).bg(if blink == 1 { shade(color) } else { color }));
    let x = ui.text(x + 1, 0, "▶", fg(color)) + 1;
    let mut end = area.width - 1;
    if area.width >= 100 {
        let time = app.time(app.clock);
        let name = app.facts.as_ref().map(|f| f.pc.name.as_str()).unwrap_or_default();
        let s = if app.cfg.look.screenshot_mode || name.is_empty() { time } else { format!("{name} · {time}") };
        ui.right(end - 1, 0, &s, fg(t.dim));
        end -= width(&s) + 3;
    }
    let (s, more) = message(app, end.saturating_sub(x + 1) as usize);
    more.into_iter().for_each(|n| ui.wake(n));
    let x = ui.text(x, 0, s, fg(t.text));
    if blink == 0 {
        ui.text(x, 0, "█", fg(color));
    }
}

/// The part of the message line to show right now.
fn message(app: &App, room: usize) -> (String, Option<u64>) {
    const WIPE: u64 = 50;
    const HOLD: u64 = 3000;
    let m = &app.message;
    let new: Vec<char> = m.new.chars().collect();
    let part = |from: usize, n: usize| new.iter().skip(from).take(n).collect::<String>();
    if app.still() {
        return (ui::cut(&m.new, room as u16), None);
    }
    let age = app.now - m.at;
    if age < WIPE {
        let half = m.old.chars().take(room.min(m.old.chars().count()) / 2).collect();
        return (half, Some(m.at + WIPE));
    }
    let typed = fx::typed(age - WIPE);
    if typed < new.len().min(room) {
        return (part(0, typed), Some(app.now + fx::TICK));
    }
    if new.len() <= room {
        return (m.new.clone(), None);
    }
    // Too long: it moves on four characters at a time, like an LED sign.
    let steps = (new.len() - room).div_ceil(4) as u64;
    let round = HOLD * 2 + steps * 500;
    let at = age % round;
    let step = (at.saturating_sub(HOLD) / 500).min(steps);
    let next = if at < HOLD { HOLD - at } else { 500 - (at - HOLD) % 500 };
    (part(step as usize * 4, room), Some(app.now + next))
}

fn tabs(ui: &mut Ui, area: Rect) {
    let t = ui.t();
    ui.fill(Rect { y: 1, height: 1, ..area }, t.strip);
    let mut x = 1;
    for (i, name) in TABS.iter().enumerate() {
        let name = if area.width >= 100 { name.0 } else { name.1 };
        let w = name.len() as u16 + 4;
        let r = Rect::new(x, 1, w, 1);
        let on = i == ui.app.tab;
        if on {
            ui.tint(r, t.surface);
            ui.text(x, 1, "▌", fg(t.pink));
        }
        let hover = ui.app.hover == Some(Hit::Tab(i));
        ui.text(x + 1, 1, (i + 1).to_string(), if on { bold(t.pink) } else { fg(t.faint) });
        ui.text(x + 3, 1, name, if on { bold(t.bright) } else { fg(if hover { t.text } else { t.dim }) });
        ui.hit(r, Hit::Tab(i));
        x += w + 2;
    }
}

fn footer(ui: &mut Ui, area: Rect) {
    let t = ui.t();
    let y = area.bottom() - 1;
    ui.fill(Rect { y, height: 1, ..area }, t.strip);
    let version = concat!("triage ", env!("CARGO_PKG_VERSION"));
    let end = area.width - 1 - width(version);
    ui.text(end, y, version, fg(t.faint));
    let mut x = 1;
    for (key, what, hit) in screens::footer(ui.app, area.width >= 100) {
        let w = width(&key) + 2 + 1 + width(what);
        if x + w >= end {
            break;
        }
        if let Some(h) = hit {
            ui.hit(Rect::new(x, y, w, 1), h);
        }
        x = ui.key(x, y, &key, t.soft) + 1;
        x = ui.text(x, y, what, fg(t.dim)) + 2;
    }
}

/// The hardware reading to show: the live one is newest, else the last scan's.
fn facts(app: &App) -> Option<&Snapshot> {
    app.facts.as_ref()
}

/// One entry of the footer.
type Cap = (String, &'static str, Option<Hit>);

fn cap(app: &App, a: Action, what: &'static str) -> Cap {
    (app.keys.label(a).to_string(), what, Some(Hit::Do(a)))
}
