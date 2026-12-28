//! Every switch, with what it does and what it needs. The full set is in the settings file.

use super::split;
use crate::core::changes;
use crate::core::config::Config;
use crate::core::delete::batch_time;
use crate::core::energy;
use crate::core::fmt::{count, size};
use crate::core::ops;
use crate::core::watch;
use crate::tui::app::{App, SETTINGS, START_TABS};
use crate::tui::keys::Action;
use crate::tui::modal::{Confirm, Modal, Then, Typing, free_undo};
use crate::tui::pixel;
use crate::tui::theme::{ACCENTS, SHELLS, Theme};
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
    pub key: (&'static str, &'static str),
    pub help: &'static str,
    pub kind: Kind,
}

fn next(list: &[&str], now: &str, d: i32) -> toml::Value {
    let at = list.iter().position(|x| *x == now).unwrap_or(0) as i32;
    list[(at + d).rem_euclid(list.len() as i32) as usize].into()
}

fn number(steps: &[i64], now: i64, d: i32) -> toml::Value {
    let to = if d > 0 { steps.iter().find(|x| **x > now) } else { steps.iter().rev().find(|x| **x < now) };
    (*to.unwrap_or(&now)).into()
}

macro_rules! switch {
    ($group:expr, $name:expr, $s:ident . $k:ident, $help:expr) => {
        Opt { group: $group, name: $name, key: (stringify!($s), stringify!($k)), help: $help, kind: Kind::Switch(|c| c.$s.$k) }
    };
}
macro_rules! pick {
    ($group:expr, $name:expr, $s:ident . $k:ident, $list:expr, $help:expr) => {
        Opt {
            group: $group,
            name: $name,
            key: (stringify!($s), stringify!($k)),
            help: $help,
            kind: Kind::Choice(|c| c.$s.$k.clone(), |a, d| next(&$list, &a.cfg.$s.$k, d)),
        }
    };
}
macro_rules! steps {
    ($group:expr, $name:expr, $s:ident . $k:ident, $unit:expr, $steps:expr, $help:expr) => {
        Opt {
            group: $group,
            name: $name,
            key: (stringify!($s), stringify!($k)),
            help: $help,
            kind: Kind::Choice(|c| format!("{} {}", c.$s.$k, $unit), |a, d| number(&$steps, a.cfg.$s.$k as i64, d)),
        }
    };
}

pub fn options() -> &'static [Opt] {
    const LOOK: &str = "LOOK";
    const MOTION: &str = "MOTION & INPUT";
    const DASH: &str = "DASHBOARD";
    const START: &str = "WHEN TRIAGE OPENS";
    const FILES: &str = "SCAN & CLEANER";
    const WATCH: &str = "WATCHER";
    const LIST: &[Opt] = &[
        Opt {
            group: LOOK,
            name: "Theme",
            key: ("look", "theme"),
            help: "Enter shows all of them. Your own theme files in the themes folder show up too",
            kind: Kind::Choice(
                |c| c.look.theme.clone(),
                |a, d| next(&a.themes.iter().map(String::as_str).collect::<Vec<_>>(), &a.cfg.look.theme, d),
            ),
        },
        pick!(
            LOOK,
            "Accent colour",
            look.accent,
            ACCENTS,
            "The colour of the selection and buttons. The settings file also takes your own, like \"#FF8800\""
        ),
        pick!(LOOK, "Borders", look.borders, ["thin", "rounded", "double", "thick"], "The lines around panels"),
        pick!(
            LOOK,
            "Graphs",
            look.graph,
            ["bars", "dots", "pixels"],
            "Bars are smooth, dots draw a fine line, pixels look like the old days"
        ),
        pick!(LOOK, "Meters", look.bars, ["solid", "line", "dots"], "The bars that show a share or progress"),
        pick!(
            LOOK,
            "Icons",
            look.icons,
            ["auto", "nerd", "plain"],
            "Only in a terminal: nerd needs a Nerd Font there. If you see boxes, choose plain"
        ),
        pick!(LOOK, "Clock", look.clock, ["auto", "12", "24"], "Auto follows your Windows region"),
        pick!(LOOK, "Temperatures", look.temperature, ["c", "f"], "Celsius or Fahrenheit on the Dashboard"),
        switch!(LOOK, "Transparent background", look.transparent, "In a terminal: uses its own background"),
        pick!(
            LOOK,
            "Its own window",
            look.window,
            ["retro", "clean"],
            "Retro is an old monitor: pixel letters, glow, scanlines. Not for the terminal"
        ),
        switch!(LOOK, "CRT mode", look.crt, "Faint scanlines, like an old monitor. Darker ones in the retro window"),
        switch!(LOOK, "Screenshot mode", look.screenshot_mode, "Hides the computer name in the top line"),
        switch!(LOOK, "Medi the robot medic", look.mascot, "Shows the mascot when the window is wide enough"),
        pick!(LOOK, "Medi's shell", look.robot, SHELLS, "What the robot is made of"),
        steps!(
            MOTION,
            "Smoothness",
            look.fps,
            "pictures a second",
            [15, 30, 60, 120],
            "While something moves. Less saves battery. Nothing is drawn while nothing moves"
        ),
        switch!(MOTION, "Reduce motion", look.reduce_motion, "Every change is instant and nothing moves by itself"),
        switch!(MOTION, "Splash screen", look.splash, "Shows the start screen every time, not only the first"),
        switch!(MOTION, "Mouse", look.mouse, "Click, scroll and hover. Takes effect at the next start"),
        Opt {
            group: DASH,
            name: "Layout",
            key: ("dash", "layout"),
            help: "Which panels the Dashboard and X-RAY show, and where. Enter lists them. Press e there to arrange your own",
            kind: Kind::Choice(
                |c| c.dash.layout.clone(),
                |a, d| next(&a.layouts.iter().map(String::as_str).collect::<Vec<_>>(), &a.cfg.dash.layout, d),
            ),
        },
        Opt {
            group: DASH,
            name: "Reset layout",
            key: ("", ""),
            help: "Goes back to the Default layout. Layouts you saved stay in the list",
            kind: Kind::Button(|a| a.reset_layout()),
        },
        steps!(
            DASH,
            "Time between readings",
            dash.refresh_ms,
            "ms",
            [500, 1000, 2000, 5000],
            "Shorter is livelier and uses a little more processor time"
        ),
        switch!(DASH, "Processor cores", dash.cores, "One column for every core. This and the next three belong to the Default layout"),
        switch!(DASH, "Shortcuts", dash.shortcuts, "The panel with the main keys"),
        switch!(DASH, "Top findings", dash.findings, "What the last scan found"),
        switch!(DASH, "Activity", dash.activity, "What Triage did lately. Needs a tall window"),
        pick!(START, "First tab", start.tab, START_TABS, "What you see when Triage opens"),
        switch!(
            START,
            "Ask for administrator rights",
            start.admin,
            "Windows asks once when Triage opens, instead of in the middle of something"
        ),
        steps!(
            START,
            "Offer a check after",
            start.check_days,
            "days (0 never)",
            [0, 1, 3, 7, 14, 30],
            "Triage asks first and runs nothing without a yes"
        ),
        steps!(
            FILES,
            "Watch time",
            scan.watch_seconds,
            "seconds",
            [15, 30, 60, 120, 300],
            "How long a full scan watches the PC. Longer finds more"
        ),
        steps!(
            FILES,
            "Keep cleaned files",
            cleaner.undo_days,
            "days",
            [1, 3, 7, 14, 30],
            "How long you can undo a clean. The space is free after that"
        ),
        steps!(
            FILES,
            "Developer junk older than",
            cleaner.older_than_days,
            "days",
            [0, 7, 14, 30, 60, 90, 180],
            "Only offers build folders you have not touched for this long"
        ),
        switch!(
            FILES,
            "Ask to compress folders",
            shrink.ask,
            "Once a week Triage looks for big folders you do not use, and asks. F shows them"
        ),
        steps!(
            FILES,
            "Folder unused after",
            shrink.days,
            "days",
            [14, 30, 60, 90, 180, 365],
            "How long a folder must be untouched before Triage offers to compress it"
        ),
        Opt {
            group: FILES,
            name: "Monthly reminder",
            key: ("reminder", "monthly"),
            help: "Windows Task Scheduler asks once a month if you want a scan. Nothing runs in between",
            kind: Kind::Switch(|c| c.reminder.monthly),
        },
        Opt {
            group: WATCH,
            name: "Watcher",
            key: ("watcher", "mode"),
            help: "The part of Triage that watches in the background, from sign-in on. Off removes it completely. W shows it",
            kind: Kind::Choice(|c| watch::whole(c).words().into(), |a, d| next(&watch::Mode::NAMES, &a.cfg.watcher.mode, d)),
        },
        switch!(
            WATCH,
            "Desktop widgets",
            widget.on,
            "Between your wallpaper and your windows: load, heat, programs, the watcher and Medi. They start at sign-in while the watcher is on"
        ),
        Opt {
            group: WATCH,
            name: "Choose widgets",
            key: ("", ""),
            help: "A switch, a look, a size and a colour for each of them. Also with D",
            kind: Kind::Button(|a| a.open(Modal::Gadgets(0))),
        },
        steps!(
            WATCH,
            "Busy for",
            watcher.busy_minutes,
            "minutes",
            [2, 5, 10, 20, 30, 60],
            "How long a program you are not using may keep the processor busy before the watcher tells you"
        ),
        Opt {
            group: "ELECTRICITY",
            name: "Price of one kWh",
            key: ("power", "price"),
            help: "It is on your electricity bill. Enter to type it. X-RAY's power part and History then show costs",
            kind: Kind::Choice(
                |c| if c.power.price > 0.0 { energy::cost(1.0, &c.power) } else { "not set".into() },
                |a, d| (((a.cfg.power.price * 100.0).round() + d as f64).max(0.0) / 100.0).into(),
            ),
        },
        Opt {
            group: "ELECTRICITY",
            name: "Currency",
            key: ("power", "currency"),
            help: "Auto follows your Windows region. Enter to type another sign",
            kind: Kind::Choice(|c| c.power.currency.clone(), |a, d| next(&["auto", "€", "$", "£"], &a.cfg.power.currency, d)),
        },
        Opt {
            group: "YOUR DATA",
            name: "Save as healthy baseline",
            key: ("", ""),
            help: "Notes how the PC is set up while it is fast. Press v later to see everything that changed since",
            kind: Kind::Button(|a| a.ask_baseline()),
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
            help: "Turns the watcher off and deletes Triage's settings, history and undo area. Then you can delete the program",
            kind: Kind::Button(|a| {
                let mut lines = vec![
                    "This deletes settings, history, the changes log and the undo area, the reminder task and the watcher.".to_string(),
                    "Changes that Triage made to Windows stay as they are, and can no longer be undone here.".into(),
                ];
                let files = |id: &u32| matches!(a.log.get(*id).map(|r| &r.kind), Some(changes::Kind::Files { .. }));
                let ids: Vec<u32> = a.log.active().into_iter().filter(files).collect();
                if !ids.is_empty() {
                    let bytes = ops::waiting(&a.log).iter().map(|w| w.2).sum();
                    lines.push(format!(
                        "{} ({}) can still be restored. After this they are gone for good.",
                        count(ids.len() as u64, "clean"),
                        size(bytes)
                    ));
                }
                a.open(Modal::Confirm(Confirm {
                    title: "REMOVE ALL DATA OF TRIAGE?".into(),
                    lines,
                    yes: "remove",
                    then: Then::RemoveAll,
                    other: (!ids.is_empty()).then_some(("restore first", Then::Undo(ids))),
                }))
            }),
        },
    ];
    LIST
}

/// Enter: the list of themes, or one step.
pub fn press(app: &mut App) {
    if options().get(app.sel[SETTINGS]).is_some_and(|o| o.key == ("look", "theme")) {
        let at = app.themes.iter().position(|t| *t == app.cfg.look.theme).unwrap_or(0);
        return app.open(Modal::Themes(at));
    }
    if options().get(app.sel[SETTINGS]).is_some_and(|o| o.key == ("dash", "layout")) {
        return app.pick_layout();
    }
    let typing = match options().get(app.sel[SETTINGS]).map(|o| o.key) {
        Some(("power", "price")) => Some(Typing {
            title: "PRICE OF ONE KWH",
            help: "In your currency, such as 0.31. An empty line removes it.".into(),
            text: if app.cfg.power.price > 0.0 { app.cfg.power.price.to_string() } else { String::new() },
            done: |a, s| {
                let v = if s.is_empty() { 0.0 } else { energy::parse_price(s).ok_or("Type a number, such as 0.31")? };
                a.set_config("power", "price", v);
                Ok(())
            },
        }),
        Some(("power", "currency")) => Some(Typing {
            title: "CURRENCY",
            help: "A sign or a short name, such as € or CHF. An empty line follows your Windows region.".into(),
            text: String::new(),
            done: |a, s| {
                if s.chars().count() > 5 {
                    return Err("Five letters at most".into());
                }
                a.set_config("power", "currency", if s.is_empty() { "auto" } else { s });
                Ok(())
            },
        }),
        _ => None,
    };
    if let Some(t) = typing {
        return app.open(Modal::Type(t));
    }
    if let Some(Kind::Button(f)) = options().get(app.sel[SETTINGS]).map(|o| &o.kind) {
        return f(app);
    }
    change(app, 1);
}

/// Changes the selected option by one step.
pub fn change(app: &mut App, d: i32) {
    let Some(o) = options().get(app.sel[SETTINGS]) else { return };
    let v = match &o.kind {
        Kind::Switch(get) => (!get(&app.cfg)).into(),
        Kind::Choice(_, step) => step(app, d),
        Kind::Button(_) => return,
    };
    if o.key == ("watcher", "mode") {
        return app.ask_watcher(v.as_str().and_then(watch::Mode::parse).unwrap_or(watch::Mode::Off));
    }
    if o.key.0 == "widget" {
        return app.toggle_widget();
    }
    if o.key.0 == "reminder"
        && let Err(e) = ops::set_reminder(v == toml::Value::Boolean(true))
    {
        return app.say(format!("The reminder could not be changed: {e}"));
    }
    // The next start empties everything that is older.
    if o.key == ("cleaner", "undo_days")
        && let Some(days) = v.as_integer().and_then(|n| u32::try_from(n).ok())
    {
        let old = |b: &str| batch_time(b).is_some_and(|t| app.clock - t > days as i64 * 86_400);
        let ends: Vec<u64> = ops::waiting(&app.log).into_iter().filter(|w| old(&w.0)).map(|w| w.2).collect();
        if !ends.is_empty() {
            return app.open(Modal::Confirm(Confirm {
                title: "KEEP CLEANED FILES FOR LESS TIME?".into(),
                lines: vec![
                    format!(
                        "{} ({}) then ends for good: older than {days} days.",
                        count(ends.len() as u64, "clean"),
                        size(ends.iter().sum())
                    ),
                    "The cleaned files in it can no longer be restored.".into(),
                ],
                yes: "keep them for less time",
                then: Then::KeepDays(days),
                other: None,
            }));
        }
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
            ui.select(line);
            ui.text(inner.x, y, "▌", fg(t.accent));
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
                ui.right(end, y, if on { format!("‹ {s} ›") } else { s }, fg(if on { t.accent } else { t.soft }));
            }
            Kind::Button(_) => ui.right(end, y, "enter", fg(if on { t.accent } else { t.faint })),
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
            ui.text_in(x, y, w, &format!("[{}] {}", o.key.0, o.key.1), fg(t.dim));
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
        ui.text_in(x, y, w, &format!("{k}  opens it: keys, games, protected"), fg(t.dim));
    }
}

/// The colours of the theme as pixels.
fn palette(ui: &mut Ui, x: u16, y: u16, w: u16, t: &Theme) {
    ui.text(x, y, "THEME", bold(t.dim));
    let c = [t.border, t.faint, t.dim, t.soft, t.text, t.accent, t.pink, t.amber, t.green, t.violet, t.blue];
    let each = (w / c.len() as u16).clamp(1, 4);
    for (i, c) in c.into_iter().enumerate() {
        for (dx, dy) in (0..each * 4).map(|k| (k % each, k / each)) {
            pixel::dot(ui.buf, x + i as u16 * each + dx, (y + 1) * 2 + dy, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A number of the user's own lies between two steps.
    #[test]
    fn steps_go_to_the_next_one() {
        let n = |now, d| number(&[0, 30, 60, 90], now, d).as_integer().unwrap();
        assert_eq!([n(45, 1), n(45, -1), n(30, 1), n(90, 1), n(200, 1), n(200, -1), n(0, -1)], [60, 30, 60, 90, 200, 90, 0]);
    }
}
