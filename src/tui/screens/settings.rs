//! Every switch, with what it does and what it needs. The full set is in the settings file.

use super::split;
use crate::core::config::Config;
use crate::core::fmt::size;
use crate::core::ops;
use crate::tui::app::{App, SETTINGS};
use crate::tui::keys::Action;
use crate::tui::modal::{Confirm, Modal, Then, free_undo};
use crate::tui::pixel::{self, Mood};
use crate::tui::theme::Theme;
use crate::tui::ui::{Hit, Ui, bold, fg, window, wrap};
use ratatui::layout::Rect;

pub enum Kind {
    Switch(fn(&Config) -> bool),
    /// The value now, and what one step to either side gives.
    Choice(fn(&Config) -> String, fn(&App, i32) -> toml::Value),
    Button(fn(&mut App)),
}

pub struct Opt {
    group: &'static str,
    name: &'static str,
    /// Section and key in the settings file.
    key: (&'static str, &'static str),
    pub help: &'static str,
    pub kind: Kind,
}

fn next(list: &[&str], now: &str, d: i32) -> toml::Value {
    let at = list.iter().position(|x| *x == now).unwrap_or(0) as i32;
    list[(at + d).rem_euclid(list.len() as i32) as usize].into()
}

fn number(steps: &[i64], now: i64, d: i32) -> toml::Value {
    let at = steps.iter().position(|x| *x >= now).unwrap_or(steps.len() - 1) as i32;
    steps[(at + d).clamp(0, steps.len() as i32 - 1) as usize].into()
}

macro_rules! switch {
    ($group:expr, $name:expr, $s:ident . $k:ident, $help:expr) => {
        Opt { group: $group, name: $name, key: (stringify!($s), stringify!($k)), help: $help, kind: Kind::Switch(|c| c.$s.$k) }
    };
}
macro_rules! steps {
    ($name:expr, $s:ident . $k:ident, $unit:expr, $steps:expr, $help:expr) => {
        Opt {
            group: "SCAN & CLEANER",
            name: $name,
            key: (stringify!($s), stringify!($k)),
            help: $help,
            kind: Kind::Choice(|c| format!("{} {}", c.$s.$k, $unit), |a, d| number(&$steps, a.cfg.$s.$k as i64, d)),
        }
    };
}

pub fn options() -> &'static [Opt] {
    const LOOK: &str = "LOOK";
    const LIST: &[Opt] = &[
        Opt {
            group: LOOK,
            name: "Theme",
            key: ("look", "theme"),
            help: "Colours. Your own theme files in the themes folder show up here too",
            kind: Kind::Choice(
                |c| c.look.theme.clone(),
                |a, d| next(&a.themes.iter().map(String::as_str).collect::<Vec<_>>(), &a.cfg.look.theme, d),
            ),
        },
        Opt {
            group: LOOK,
            name: "Icons",
            key: ("look", "icons"),
            help: "Nerd needs a Nerd Font in your terminal. If you see boxes, choose plain",
            kind: Kind::Choice(|c| c.look.icons.clone(), |a, d| next(&["auto", "nerd", "plain"], &a.cfg.look.icons, d)),
        },
        Opt {
            group: LOOK,
            name: "Clock",
            key: ("look", "clock"),
            help: "Auto follows your Windows region",
            kind: Kind::Choice(|c| c.look.clock.clone(), |a, d| next(&["auto", "12", "24"], &a.cfg.look.clock, d)),
        },
        switch!(LOOK, "Transparent background", look.transparent, "Uses your terminal's own background"),
        switch!(LOOK, "Rounded corners", look.rounded, "Rounds the corners of panels"),
        switch!(LOOK, "Medi the robot medic", look.mascot, "Shows the mascot on wide terminals"),
        switch!(LOOK, "Reduce motion", look.reduce_motion, "Every change is instant and nothing moves by itself"),
        switch!(LOOK, "Splash screen", look.splash, "Shows the start screen every time, not only the first"),
        switch!(LOOK, "CRT mode", look.crt, "Faint scanlines, like an old monitor"),
        switch!(LOOK, "Screenshot mode", look.screenshot_mode, "Hides the computer name in the top line"),
        switch!(LOOK, "Mouse", look.mouse, "Click, scroll and hover. Takes effect at the next start"),
        steps!(
            "Watch time",
            scan.watch_seconds,
            "seconds",
            [15, 30, 60, 120, 300],
            "How long a full scan watches the PC. Longer finds more"
        ),
        steps!(
            "Keep cleaned files",
            cleaner.undo_days,
            "days",
            [1, 3, 7, 14, 30],
            "How long you can undo a clean. The space is free after that"
        ),
        steps!(
            "Developer junk older than",
            cleaner.older_than_days,
            "days",
            [0, 7, 14, 30, 60, 90, 180],
            "Only offers build folders you have not touched for this long"
        ),
        Opt {
            group: "SCAN & CLEANER",
            name: "Monthly reminder",
            key: ("reminder", "monthly"),
            help: "Windows Task Scheduler asks once a month if you want a scan. Nothing runs in between",
            kind: Kind::Switch(|c| c.reminder.monthly),
        },
        Opt {
            group: "YOUR DATA",
            name: "Free the undo area now",
            key: ("", ""),
            help: "Gives the space of cleaned files back at once. Those cleans can no longer be undone",
            kind: Kind::Button(|a| {
                let bytes: u64 = ops::waiting(&a.log).iter().map(|w| w.2).sum();
                if bytes == 0 { a.say("The undo area is empty") } else { a.open(Modal::Confirm(free_undo(bytes))) }
            }),
        },
        Opt {
            group: "YOUR DATA",
            name: "Remove everything",
            key: ("", ""),
            help: "Deletes Triage's settings, history and undo area. Then you can delete the program",
            kind: Kind::Button(|a| {
                a.open(Modal::Confirm(Confirm {
                    title: "REMOVE ALL DATA OF TRIAGE?".into(),
                    lines: vec![
                        "This deletes settings, history, the changes log and the undo area, and the reminder task.".into(),
                        "Changes that Triage made to Windows stay as they are, and can no longer be undone here.".into(),
                    ],
                    yes: "remove",
                    then: Then::RemoveAll,
                }))
            }),
        },
    ];
    LIST
}

/// Changes the selected option by one step.
pub fn change(app: &mut App, d: i32) {
    let Some(o) = options().get(app.sel[SETTINGS]) else { return };
    let v = match &o.kind {
        Kind::Switch(get) => (!get(&app.cfg)).into(),
        Kind::Choice(_, step) => step(app, d),
        Kind::Button(f) => return f(app),
    };
    if o.key.0 == "reminder"
        && let Err(e) = ops::set_reminder(v == toml::Value::Boolean(true))
    {
        return app.say(format!("The reminder could not be changed: {e}"));
    }
    app.set_config(o.key.0, o.key.1, v);
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let t = ui.t();
    let app = ui.app;
    let (left, right) = split(r, if wide { r.width * 57 / 100 } else { 50 });
    let inner = ui.panel(left, "SETTINGS", "saved at once");
    // Options with their headings, and an empty line between groups when there is room.
    let mut lines = Vec::new();
    let mut last = "";
    for (i, o) in options().iter().enumerate() {
        if o.group != last {
            if !last.is_empty() {
                lines.push(None);
            }
            lines.push(Some((None, o)));
            last = o.group;
        }
        lines.push(Some((Some(i), o)));
    }
    let sel = app.sel[SETTINGS];
    let body = Rect { y: inner.y + wide as u16, height: inner.height - wide as u16, ..inner };
    let at = lines.iter().position(|l| matches!(l, Some((Some(i), _)) if *i == sel)).unwrap_or(0);
    let top = window(lines.len(), at, body.height as usize);
    for (k, l) in lines.iter().skip(top).take(body.height as usize).enumerate() {
        let y = body.y + k as u16;
        let Some((i, o)) = l else { continue };
        let Some(i) = i else {
            ui.text(inner.x + 2, y, o.group, bold(t.dim));
            continue;
        };
        let line = Rect { y, height: 1, ..inner };
        ui.hit(line, Hit::Row(*i));
        let on = *i == sel;
        if on {
            ui.tint(line, t.surface);
            ui.text(inner.x, y, "▌", fg(t.pink));
        }
        ui.text_in(inner.x + 3, y, inner.width - 20, o.name, if on { bold(t.bright) } else { fg(t.text) });
        let end = inner.right() - 2;
        match &o.kind {
            Kind::Switch(get) => {
                let v = get(&app.cfg);
                let st = if v { bold(t.ink).bg(t.green) } else { fg(t.dim).bg(if on { t.border } else { t.surface }) };
                ui.right(end, y, if v { " ON " } else { " OFF" }, st);
            }
            Kind::Choice(get, _) => {
                let s = get(&app.cfg);
                ui.right(end, y, if on { format!("‹ {s} ›") } else { s }, fg(if on { t.pink } else { t.soft }));
            }
            Kind::Button(_) => ui.right(end, y, "enter", fg(if on { t.pink } else { t.faint })),
        }
    }
    let inner = ui.panel(right, "WHAT IT DOES", "");
    let (x, w) = (inner.x + 2, inner.width.saturating_sub(4));
    let mut y = inner.y + 1;
    if let Some(o) = options().get(sel) {
        ui.text_in(x, y, w, o.name, bold(t.bright));
        for l in wrap(o.help, w) {
            y += 1;
            ui.text(x, y, l, fg(t.soft));
        }
        if app.details && !o.key.0.is_empty() {
            y += 1;
            ui.text_in(x, y, w, &format!("[{}] {}", o.key.0, o.key.1), fg(t.faint));
        }
    }
    y += 2;
    palette(ui, x, y, w, t);
    y += 4;
    let waiting: u64 = ops::waiting(&app.log).iter().map(|w| w.2).sum();
    let file = app.paths.config_file().display().to_string();
    let about = [
        ("undo area", if waiting > 0 { size(waiting) } else { "empty".into() }),
        ("protected", format!("{} of your own", app.cfg.cleaner.protected.len())),
        ("network", "off, except [online] checks".into()),
        ("file", if app.cfg.look.screenshot_mode { "config.toml".into() } else { file }),
    ];
    for (k, v) in about {
        if y >= inner.bottom() {
            break;
        }
        ui.text(x, y, k, fg(t.dim));
        ui.text_in(x + 11, y, w.saturating_sub(11), &v, fg(t.text));
        y += 1;
    }
    if y < inner.bottom() {
        let k = app.keys.label(Action::OpenSource);
        ui.text_in(x, y, w, &format!("{k}  opens it: keys, games, protected"), fg(t.faint));
    }
    if inner.bottom() > y + 8 {
        ui.medi(inner.right() - 18, inner.bottom() - 7, Mood::Idle, &["make it yours"]);
    }
}

/// The colours of the theme as pixels.
fn palette(ui: &mut Ui, x: u16, y: u16, w: u16, t: &Theme) {
    ui.text(x, y, "THEME", bold(t.dim));
    let c = [t.border, t.faint, t.dim, t.soft, t.text, t.pink, t.amber, t.green, t.violet, t.blue];
    let each = (w / c.len() as u16).clamp(1, 4);
    for (i, c) in c.into_iter().enumerate() {
        for (dx, dy) in (0..each * 4).map(|k| (k % each, k / each)) {
            pixel::dot(ui.buf, x + i as u16 * each + dx, (y + 1) * 2 + dy, c);
        }
    }
}
