//! The app: setting up the terminal or the window, the event loop, and the frame every screen shares.

/// The process detective as text.
pub fn print_story(s: &crate::core::detective::Story, cfg: &crate::core::config::Config) -> Vec<String> {
    detective::page(s, &cfg.look.clock, crate::win::now()).plain()
}

mod activity;
mod app;
mod baseline;
mod canvas;
mod detective;
mod freeram;
mod fx;
mod gadgets;
mod investigate;
mod keys;
mod lab;
mod layout;
mod mark;
mod modal;
mod monitor;
mod page;
mod pixel;
mod press;
mod scenes;
mod screen;
mod screens;
mod sleep;
#[cfg(test)]
mod snap;
mod soft3d;
mod space;
mod splash;
mod stage;
mod theme;
mod tour;
mod tune;
mod ui;
mod watcher;
pub mod widget;

use crate::core::config;
use crate::core::ops;
use crate::core::paths::{Paths, replace_file};
use crate::core::sampler::Sampler;
use crate::core::snapshot::Snapshot;
use crate::win::{self, window};
use app::{App, JobKind, Msg, TABS};
use keys::Action;
use modal::Modal;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event, MouseEventKind,
};
use ratatui::crossterm::terminal::{
    DisableLineWrap, EnableLineWrap, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode,
    enable_raw_mode,
};
use ratatui::crossterm::{cursor, execute};
use ratatui::layout::Rect;
use ratatui::style::Color;
use stage::Stage;
use std::io::{self, stdout};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use theme::Depth;
pub use ui::wrap;
use ui::{Hit, Ui, bold, fg, width};

/// While the window changes its size, wait for this long without a new size before drawing.
const SETTLE: u64 = 45;

/// The title of the terminal before Triage changed it.
static TITLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Ctrl+break and closing the window end the program right after this, without any other cleanup.
unsafe extern "system" fn ended(_: u32) -> windows::core::BOOL {
    restore();
    false.into()
}

fn restore() {
    // One by one and the important ones first: crossterm stops at the first command that fails, and
    // "stop capturing the mouse" fails when it was never captured.
    let mut o = stdout();
    let _ = execute!(o, EndSynchronizedUpdate);
    let _ = execute!(o, EnableLineWrap);
    let _ = execute!(o, LeaveAlternateScreen);
    let _ = execute!(o, cursor::Show);
    if let Some(t) = TITLE.get() {
        let _ = execute!(o, SetTitle(t));
    }
    let _ = execute!(o, DisableFocusChange);
    let _ = execute!(o, DisableMouseCapture);
    let _ = disable_raw_mode();
}

/// Windows' clock ticks every 16 ms, too coarse for smooth movement. While something moves it is
/// asked for 1 ms, and given back afterwards, because that costs battery.
#[derive(Default)]
struct Clock(bool);

impl Clock {
    fn fine(&mut self, on: bool) {
        use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
        if on != self.0 {
            self.0 = on;
            // SAFETY: plain numbers, and every begin has its end.
            unsafe { if on { timeBeginPeriod(1) } else { timeEndPeriod(1) } };
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        self.fine(false);
    }
}

/// Puts the terminal back however the app ends.
struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        restore();
    }
}

/// `alert` is the id of an alert of the watcher to open at.
pub fn run(alert: Option<&str>) -> i32 {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        restore();
        old(p);
    }));
    match terminal(alert) {
        Ok(()) => 0,
        Err(e) => {
            restore();
            eprintln!("The terminal could not be used: {e}");
            3
        }
    }
}

/// The same app in a window of its own.
pub fn run_window(alert: Option<&str>) -> i32 {
    std::panic::set_hook(Box::new(|p| window::sorry(&format!("Triage had to stop because of a mistake in it.\n\n{p}"))));
    let paths = Paths::find();
    let file = paths.data.join("window.json");
    let place = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let (cfg, _) = config::load(&paths);
    let bar = match theme::Theme::load(&cfg.look.theme, &paths.themes()).unwrap_or_default().strip {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [0; 3],
    };
    let (tx, rx) = channel();
    let input = tx.clone();
    let opened = window::open(place, bar, cfg.look.window != "clean", true, Box::new(move |e| _ = input.send(Msg::Input(e))));
    let shared = match opened {
        Ok(s) => s,
        Err(e) => {
            window::sorry(&format!("Triage could not open its window: {e}\n\nIt still works in a terminal: run triage there."));
            return 3;
        }
    };
    let alert = alert.map(String::from);
    let (to, end) = (shared.clone(), shared);
    // The window stays quick while the app is busy, because each has its own thread.
    let app = std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
        let r = stage::Painter::new(to).ok_or(io::Error::other("Windows has no font for it"));
        let r = r.and_then(|p| live(alert.as_deref(), Stage::Window(Box::new(p)), tx, rx, true));
        end.close();
        r
    });
    let Ok(app) = app else { return 3 };
    let place = window::run();
    let r = app.join();
    if std::fs::create_dir_all(&paths.data).is_ok()
        && let Ok(b) = serde_json::to_vec(&place)
    {
        let _ = replace_file(&file, b);
    }
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            window::sorry(&format!("Triage's window could not be used: {e}"));
            3
        }
        Err(_) => 3,
    }
}

fn terminal(alert: Option<&str>) -> io::Result<()> {
    let ansi = ratatui::crossterm::ansi_support::supports_ansi();
    let mut title = [0; 512];
    // SAFETY: the buffer is alive during the call, and the handler is a plain function.
    unsafe {
        let n = windows::Win32::System::Console::GetConsoleTitleW(&mut title) as usize;
        let _ = TITLE.set(String::from_utf16_lossy(&title[..n.min(title.len())]));
        let _ = windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ended), true);
    }
    enable_raw_mode()?;
    let _restore = Restore;
    execute!(stdout(), EnterAlternateScreen, SetTitle("Triage"), EnableFocusChange, cursor::Hide)?;
    // A line that is too long for a moment, while the window shrinks, must not scroll the screen.
    execute!(stdout(), DisableLineWrap)?;
    if config::load(&Paths::find()).0.look.mouse {
        execute!(stdout(), EnableMouseCapture)?;
    }
    let (tx, rx) = channel();
    let input = tx.clone();
    std::thread::spawn(move || {
        loop {
            match event::read() {
                Ok(e) => {
                    if input.send(Msg::Input(e)).is_err() {
                        return;
                    }
                }
                // Without this thread no key would work any more.
                Err(_) => std::thread::sleep(PAUSE),
            }
        }
    });
    live(alert, Stage::Terminal(screen::Screen::new()), tx, rx, ansi)
}

/// The app itself, until the user quits.
fn live(alert: Option<&str>, mut stage: Stage, tx: Sender<Msg>, rx: Receiver<Msg>, ansi: bool) -> io::Result<()> {
    let start = Instant::now();
    let paths = Paths::find();
    let first = !paths.config_file().exists();
    let (cfg, problem) = config::load(&paths);
    if let Err(e) = config::create_file(&paths) {
        eprintln!("{e}");
    }
    let mut app = App::new(paths, cfg, Some(tx.clone()));
    app.window = stage.is_window();
    app.nerd &= !app.window;
    let var = |n: &str| std::env::var(n).ok();
    app.depth = if app.window { Depth::True } else { Depth::detect(var, ansi) };
    // The classic console draws an empty box for characters its font does not have.
    app.basic = !app.window && ["WT_SESSION", "TERM_PROGRAM", "TERM", "ALACRITTY_WINDOW_ID"].iter().all(|n| var(n).is_none());
    if (first || app.cfg.look.splash) && !app.still() {
        app.splash = Some(app.now);
    }
    if first {
        // The welcome window says how to scan. The offer to check waits for another day.
        app.offered = win::now();
        app.open(Modal::Welcome);
    }
    // In a window, because the next message would replace a line within a moment.
    let problems: Vec<String> = problem.into_iter().chain(app.key_problems.clone()).chain(app.layout_problem.clone()).collect();
    if !problems.is_empty() {
        app.open(Modal::Info("YOUR SETTINGS FILE".into(), problems));
    }
    if let Some(l) = app.scan.as_ref().and_then(|s| s.snapshot.sleep.as_ref()?.locked.clone()) {
        crate::core::prepare::keep(l);
    }
    // The last scan already knows this PC. What changed since is read when a screen needs it.
    if app.facts.is_none() {
        app.load_facts();
    }
    app.go(app::start_tab(&app.cfg.start.tab));
    match alert {
        Some(widget::CHOOSE) => app.go(app::WIDGETS),
        Some(id) => app.show_alert(id),
        None => app.check_watcher(),
    }
    let sampler = start_sampler(&app, tx);
    if app.cfg.start.admin {
        app.ask_admin();
    }
    app.recover_tune(false);
    let (paths, cfg) = (app.paths.clone(), app.cfg.clone());
    std::thread::spawn(move || {
        ops::tidy(&paths, &cfg);
        ops::sync_reminder(&cfg);
    });

    let ms = || start.elapsed().as_millis() as u64 + 1;
    let mut clock = Clock::default();
    // A second full picture shortly after a resize: some terminals move text around on their own.
    let mut again = None;
    let mut lost = 0;
    let mut waiting = None;
    while !app.quit {
        app.now = ms();
        app.clock = win::now();
        if app.splash.is_some_and(|s| app.now - s >= splash::LENGTH) {
            app.splash = None;
        }
        app.tick();
        if app.sampling.load(Relaxed) {
            sampler.unpark();
        }
        let Some((w, h)) = patient(&mut lost, stage.size(&app))? else {
            std::thread::sleep(PAUSE);
            continue;
        };
        if stage.fit(w, h) {
            again = (!app.window).then_some(app.now + 150);
        } else if again.is_some_and(|at| app.now >= at) {
            stage.repaint();
            again = None;
        }
        app.page = h.saturating_sub(12).max(4) as usize;
        app.small = too_small(w, h);
        let (hits, wake) = frame(&app, stage.next());
        app.set_hits(hits);
        if patient(&mut lost, stage.show(&app))?.is_none() {
            stage.repaint();
            std::thread::sleep(PAUSE);
            continue;
        }
        lost = 0;
        app.dirty = false;

        let minute = app.now + (60 - win::now().rem_euclid(60) as u64) * 1000;
        let gap = 1000 / app.cfg.look.fps as u64;
        clock.fine(wake.is_some_and(|w| w < app.now + 100));
        let next = [wake, app.next_change(), again, Some(minute)].into_iter().flatten().min().unwrap_or(minute);
        let soon = app.now + gap;
        let mut due = next.max(soon);
        // Counted from here, because on a slow PC the picture alone took longer than that.
        let long = ms() + gap;
        while !app.quit {
            let left = due.saturating_sub(ms());
            let m = match waiting.take().map_or_else(|| rx.recv_timeout(Duration::from_millis(left)), Ok) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            app.now = ms();
            due = match &m {
                Msg::Input(Event::Resize(..)) if app.window => due.min(soon.max(app.now)),
                Msg::Input(Event::Resize(..)) => app.now + SETTLE,
                // Keys and clicks show at once, everything else with the next picture.
                Msg::Input(Event::Key(_)) => due.min(app.now),
                Msg::Input(Event::Mouse(e)) if matches!(e.kind, MouseEventKind::Down(_)) => due.min(app.now),
                _ => due,
            };
            app.update(m);
            if app.dirty {
                due = due.min(soon.max(app.now));
            }
            if due <= app.now && !(more(&rx, &mut waiting) && app.now < long) {
                break;
            }
        }
    }
    stage.off(&app);
    app.save_meter(true);
    Ok(())
}

/// Whether the next message can be handled before the next picture. On a slow PC keys come faster than
/// pictures, and lists would go on moving after the key is up. A click waits for the picture it is meant for.
fn more(rx: &Receiver<Msg>, waiting: &mut Option<Msg>) -> bool {
    *waiting = rx.try_recv().ok();
    waiting.as_ref().is_some_and(|m| !matches!(m, Msg::Input(Event::Mouse(e)) if matches!(e.kind, MouseEventKind::Down(_))))
}

/// How long to wait before asking a terminal again that did not answer.
const PAUSE: Duration = Duration::from_millis(100);

/// The terminal can fail for a moment, for example while a test uses the whole PC. Only a terminal that
/// stays away ends Triage.
fn patient<T>(lost: &mut u32, r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if *lost >= 100 => Err(e),
        Err(_) => {
            *lost += 1;
            Ok(None)
        }
    }
}

/// Regular readings while the Dashboard or X-RAY is visible; asleep otherwise.
fn start_sampler(app: &App, tx: Sender<Msg>) -> std::thread::Thread {
    let (on, every, detail) = (app.sampling.clone(), app.interval.clone(), app.detail.clone());
    let t = std::thread::spawn(move || {
        let mut s = Sampler::new(false);
        std::thread::sleep(Duration::from_millis(300));
        loop {
            if !on.load(Relaxed) {
                while !on.load(Relaxed) {
                    std::thread::park();
                }
                // The first reading would be an average of the whole pause.
                s.sample(detail.load(Relaxed));
                std::thread::sleep(Duration::from_millis(300));
            }
            if tx.send(Msg::Sample(Box::new(s.sample(detail.load(Relaxed))))).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(every.load(Relaxed) as u64));
        }
    });
    t.thread().clone()
}

fn too_small(w: u16, h: u16) -> bool {
    w < 80 || h < 24
}

/// Draws everything. Returns the areas the mouse can hit and when to draw again.
pub fn frame(app: &App, buf: &mut Buffer) -> (Vec<(Rect, Hit)>, Option<u64>) {
    let area = buf.area;
    app.robots.borrow_mut().clear();
    let mut ui = Ui { app, buf, hits: vec![], wake: None };
    ui.fill(area, app.theme.bg);
    if too_small(area.width, area.height) {
        ui.center(area, area.height / 2, "Triage needs a window of at least 80 × 24", fg(app.theme.text));
    } else if let Some(at) = app.splash {
        splash::draw(&mut ui, area, app.now - at);
    } else {
        whole(&mut ui, area);
    }
    let (hits, wake) = (std::mem::take(&mut ui.hits), ui.wake);
    theme::finish(buf, &app.theme, app.depth, app.basic, app.cfg.look.crt && !app.window);
    (hits, wake)
}

fn whole(ui: &mut Ui, area: Rect) {
    let app = ui.app;
    let wide = area.width >= 100 && area.height >= 30;
    let body = if wide { Rect::new(1, 3, area.width - 2, area.height - 4) } else { Rect::new(0, 2, area.width, area.height - 3) };
    app.canvas.set(None);
    if app.monitor.open {
        monitor::draw(ui, Rect { height: area.height - 1, ..area });
    } else {
        screens::draw(ui, body, wide);
    }
    // Nothing to wait for: the next key shows everything.
    let age = app.now.saturating_sub(app.tab_at);
    if app.depth == Depth::True && !app.still() && !app.monitor.open && app.tab_at > 0 && app.poke <= app.tab_at && age < fx::SWEEP {
        fx::sweep(ui.buf, &app.theme, body, age, app.tab < app.tab_from);
        ui.animate();
    }
    let window = app.modal.as_ref().map(|m| (m, app.now - app.modal_at));
    let closing = app.closing.as_ref().map(|(m, at)| (m, fx::OPEN.saturating_sub(app.now - at)));
    if let Some((m, age)) = window.or(closing) {
        let behind = Rect { x: 0, y: 2, width: area.width, height: area.height - 3 };
        // The next key or click ends every movement.
        let part = if app.still() || app.modal.is_some() && app.poke > app.modal_at { 1.0 } else { fx::part(age, fx::OPEN) };
        ui.hits.clear();
        fx::dim(ui.buf, &app.theme, behind, part);
        app.robots.borrow_mut().iter_mut().for_each(|r| r.dim(&app.theme, part));
        let r = modal::rect(app, m, area);
        let before = (part < 1.0).then(|| ui.buf.clone());
        modal::draw(ui, m, r);
        if let Some(b) = before {
            // The window opens from its middle row.
            let hidden = (r.height as f32 / 2.0 * (1.0 - part)).round() as u16;
            for p in behind.positions().filter(|p| p.y < r.y + hidden || p.y + hidden >= r.bottom()) {
                ui.buf[p] = b[p].clone();
            }
            ui.animate();
        }
        // A window that is closing takes no clicks any more.
        if app.modal.is_none() {
            ui.hits.clear();
        }
    }
    if app.monitor.open {
        return footer(ui, area);
    }
    tabs(ui, area);
    // It would hide a question whose keys still work.
    if app.modal.is_none() {
        activity::draw(ui, area);
    }
    strip(ui, area);
    footer(ui, area);
}

/// The label at the far left: its text and its colour.
fn pill(app: &App) -> (String, Color) {
    use crate::core::model::Severity;
    let t = &app.theme;
    if let Some(j) = &app.job {
        let pct = format!("{:.0}%", (j.part * 100.0).min(99.0));
        let step = format!("{}/{}", (j.done.len() + 1).min(j.steps.max(1)), j.steps.max(1));
        return match j.kind {
            _ if j.ctl.pause.load(Relaxed) => ("PAUSED".into(), t.soft),
            JobKind::Scan if app.preparing() => ("PREPARING".into(), t.amber),
            JobKind::Scan => (format!("SCANNING {pct}"), t.amber),
            JobKind::Clean => (format!("CLEANING {pct}"), t.pink),
            JobKind::Shrink => (format!("PRESSING {pct}"), t.pink),
            JobKind::Apply => (format!("APPLYING {step}"), t.pink),
            JobKind::Undo => (format!("UNDOING {step}"), t.pink),
            JobKind::Tune => (format!("TUNING {pct}"), t.amber),
            JobKind::Bench | JobKind::Mark | JobKind::Bottleneck | JobKind::Investigate => (format!("MEASURING {pct}"), t.amber),
            JobKind::Admin | JobKind::Online => ("CHECKING".into(), t.amber),
            JobKind::Free | JobKind::Remove => (format!("DELETING {step}"), t.pink),
        };
    }
    if app.prep.now.is_some() {
        return ("PREPARING".into(), t.soft);
    }
    let Some(s) = &app.scan else { return ("IDLE".into(), t.soft) };
    let (bad, warn) = (s.count(Severity::Problem), s.count(Severity::Warn));
    match (bad, warn) {
        (0, 0) => ("HEALTHY".into(), t.green),
        (0, n) => (format!("{n} TO FIX"), t.amber),
        (1, _) => ("1 PROBLEM".into(), t.pink),
        (n, _) => (format!("{n} PROBLEMS"), t.pink),
    }
}

fn strip(ui: &mut Ui, area: Rect) {
    let app = ui.app;
    let t = ui.t();
    let line = Rect { height: 1, ..area };
    ui.fill(line, t.strip);
    ui.hit(line, Hit::Strip);
    let (label, color) = pill(app);
    // As wide as the longest state of a job, so the text next to it stands still.
    let room = if app.job.is_some() { 14 } else { 0 };
    let x = ui.text(1, 0, format!(" {label:<room$} "), bold(t.ink).bg(color));
    let x = ui.text(x + 1, 0, if app.panel.0 { "▾" } else { "▸" }, fg(color)) + 1;
    let mut end = area.width - 1;
    if area.width >= 100 {
        let time = app.time(app.clock);
        let name = app.facts.as_ref().map(|f| f.pc.name.as_str()).unwrap_or_default();
        let s = if app.cfg.look.screenshot_mode || name.is_empty() { time } else { format!("{name} · {time}") };
        ui.right(end - 1, 0, &s, fg(t.dim));
        end -= width(&s) + 3;
    }
    let age = app.now.saturating_sub(app.message.at);
    let seen = if app.still() || app.poke > app.message.at { 1.0 } else { fx::part(age, fx::FADE) };
    if seen < 1.0 {
        ui.animate();
    }
    ui.text_in(x, 0, end.saturating_sub(x + 1), &app.message.text, fg(fx::mix(t.strip, t.text, 0.35 + 0.65 * seen)));
}

fn tabs(ui: &mut Ui, area: Rect) {
    let t = ui.t();
    let app = ui.app;
    let bar = Rect { y: 1, height: 1, ..area };
    ui.fill(bar, t.strip);
    // The roomiest way that fits: how many names are long, the room next to a name, the gap between two.
    let name = |i: usize, long: u8| match long {
        2 => TABS[i].0,
        1 if !matches!(i, app::HARDWARE | app::SETTINGS) => TABS[i].0,
        _ => TABS[i].1,
    };
    let keys: Vec<String> = (0..TABS.len()).map(|i| app.tab_key(i)).collect();
    // The user may have chosen a key with a long name.
    // A letter needs a space before the name, or it reads as a part of it.
    let space = |i: usize, pad: u16| (pad > 2 || i >= app::WIDGETS) as u16;
    let wide = |i: usize, long, pad: u16| name(i, long).len() as u16 + pad.max(2 + space(i, pad)) + width(&keys[i]) - 1;
    let ways = [(2, 4, 2), (2, 4, 1), (2, 3, 1), (1, 3, 1), (0, 4, 1), (0, 3, 1), (0, 2, 0)];
    let fits = |w: &(u8, u16, u16)| area.width > (0..TABS.len()).map(|i| wide(i, w.0, w.1) + w.2).sum::<u16>() - w.2;
    let (long, pad, gap) = ways.into_iter().find(fits).unwrap_or(ways[6]);
    let mut at = Vec::new();
    let mut x = 1;
    for (i, key) in keys.iter().enumerate() {
        let r = Rect::new(x, 1, wide(i, long, pad), 1);
        let on = i == app.tab;
        let hover = app.hover == Some(Hit::Tab(i));
        let after = ui.text(x + 1, 1, key, if on { bold(t.accent) } else { fg(t.faint) });
        ui.text(after + space(i, pad), 1, name(i, long), if on { bold(t.bright) } else { fg(if hover { t.text } else { t.dim }) });
        ui.hit(r, Hit::Tab(i));
        at.push(r);
        x = r.right() + gap;
    }
    // The highlight glides from the last tab to this one, by parts of a cell.
    let done =
        if app.still() || app.tab_at == 0 || app.poke > app.tab_at { 1.0 } else { fx::part(app.now.saturating_sub(app.tab_at), fx::GLIDE) };
    if done < 1.0 {
        ui.animate();
    }
    let between = |a: u16, b: u16| a as f32 + (b as f32 - a as f32) * done;
    let (a, b) = (at[app.tab_from.min(at.len() - 1)], at[app.tab]);
    let (left, right) = (between(a.x, b.x), between(a.right(), b.right()));
    for p in bar.positions() {
        let over = (right.min(p.x as f32 + 1.0) - left.max(p.x as f32)).clamp(0.0, 1.0);
        if over > 0.0 {
            ui.buf[p].bg = fx::mix(t.strip, t.surface, over);
        }
    }
    ui.text(left.round() as u16, 1, "▌", fg(t.accent));
}

fn footer(ui: &mut Ui, area: Rect) {
    let t = ui.t();
    let y = area.bottom() - 1;
    ui.fill(Rect { y, height: 1, ..area }, t.strip);
    let mut end = area.width;
    if area.width >= 100 {
        let version = concat!("triage ", env!("CARGO_PKG_VERSION"));
        end -= 1 + width(version);
        ui.text(end, y, version, fg(t.faint));
    }
    let list = screens::footer(ui.app, area.width >= 100);
    let room = |c: &Cap| width(&c.0) + 2 + 1 + width(c.1);
    let help = Some(Hit::Do(Action::Help));
    // The way to all other keys always fits.
    let kept = list.iter().find(|c| c.2 == help).map_or(0, |c| room(c) + 2);
    let mut x = 1;
    for c in list {
        let w = room(&c);
        if x + w + if c.2 == help { 0 } else { kept } >= end {
            continue;
        }
        let (key, what, hit) = c;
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
