//! One file per tab. Each has a `draw` that only reads the app state.

mod bench;
pub mod board;
mod bottleneck;
mod cleaner;
pub mod dashboard;
mod disk;
mod doctor;
mod findings;
mod hardware;
pub mod history;
pub mod settings;
mod space;
mod startup;
pub mod xray;
pub mod xray3d;

pub use doctor::TOP;

use super::app::{self, App, JobKind};
use super::keys::Action;
use super::modal::Modal;
use super::ui::{Hit, Ui};
use super::{Cap, cap, facts};
use crate::core::model::Area;
use ratatui::layout::Rect;

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    match ui.app.tab {
        app::DASH => dashboard::draw(ui, r, wide),
        app::XRAY => xray::draw(ui, r, wide),
        app::DOCTOR if ui.app.probe.open => crate::tui::investigate::draw(ui, r, wide),
        app::DOCTOR if ui.app.limits.is_some() => {
            let app = ui.app;
            app.limits.iter().for_each(|s| bottleneck::draw(ui, r, s));
        }
        app::DOCTOR if ui.app.nap.open => crate::tui::sleep::draw(ui, r, wide),
        app::DOCTOR if ui.app.area.is_some() && ui.app.scan.is_some() => findings::draw(ui, r, wide),
        app::DOCTOR => doctor::draw(ui, r, wide),
        app::CLEAN => cleaner::draw(ui, r, wide),
        app::DISK if ui.app.space.on => space::draw(ui, r, wide),
        app::DISK => disk::draw(ui, r, wide),
        app::STARTUP => startup::draw(ui, r, wide),
        app::HARDWARE => hardware::draw(ui, r, wide),
        app::BENCH if ui.app.mark.open => crate::tui::mark::draw(ui, r, wide),
        app::BENCH => bench::draw(ui, r, wide),
        app::HISTORY => history::draw(ui, r, wide),
        app::WIDGETS => crate::tui::gadgets::draw(ui, r),
        app::TUNER => crate::tui::tune::draw(ui, r, wide),
        app::FOLDERS => crate::tui::press::draw(ui, r, wide),
        _ => settings::draw(ui, r, wide),
    }
}

/// The key caps in the last row, most useful first.
pub fn footer(a: &App, wide: bool) -> Vec<Cap> {
    let fixed = |k: &str, d, h| (k.to_string(), d, h);
    let help = cap(a, Action::Help, "help");
    if a.typing_filter {
        return vec![fixed("enter", "keep", Some(Hit::Enter)), fixed("esc", "clear", Some(Hit::Esc))];
    }
    if let Some(m) = &a.modal {
        let ok = match m {
            Modal::Preview(_) => "apply",
            Modal::Files(..) => return vec![fixed("esc", "back", Some(Hit::Esc)), fixed("j/k", "move", None)],
            Modal::Export { .. } => "save",
            Modal::Investigate(_) => "start",
            Modal::Confirm(c) => c.yes,
            Modal::Changes(_) => "undo",
            Modal::Themes(_) => "use it",
            Modal::Page(_) => "open",
            Modal::Type(_) => "save",
            Modal::Lab(_) => "start",
            Modal::Scenes(_) => "switch",
            Modal::Ram(_) => "close ticked",
            Modal::Layouts(_) => "use it",
            Modal::Widgets(_) => "add",
            _ => "close",
        };
        let mut v = vec![fixed("enter", ok, Some(Hit::Enter)), fixed("esc", "close", Some(Hit::Esc)), fixed("j/k", "move", None)];
        match m {
            Modal::Help(_) => drop(v.remove(0)),
            Modal::Page(p) => {
                if p.go().is_none() {
                    v.remove(0);
                }
            }
            Modal::Info(..) | Modal::Welcome => v.truncate(1),
            Modal::Type(_) => v.truncate(2),
            Modal::Confirm(c) => {
                v.truncate(2);
                if c.then.for_good() {
                    v[0] = fixed("y", ok, Some(Hit::Yes));
                }
            }
            _ => {}
        }
        return v;
    }
    if a.monitor.open {
        return vec![fixed("esc", "back", Some(Hit::Esc)), help, cap(a, Action::Quit, "quit")];
    }
    if a.tab == app::WIDGETS {
        return vec![
            fixed("space", "show or hide", Some(Hit::Space)),
            fixed("j/k", "move", None),
            fixed("esc", "back", Some(Hit::Esc)),
            help,
            cap(a, Action::Quit, "quit"),
        ];
    }
    if a.tab == app::TUNER {
        let running = a.job.as_ref().is_some_and(|j| j.kind == JobKind::Tune);
        let mut v = vec![fixed("esc", if running { "stop" } else { "back" }, Some(Hit::Esc)), help];
        if !running {
            v.insert(0, fixed("enter", if a.tune.fresh { "keep it" } else { "start" }, Some(Hit::Enter)));
            v.insert(2, if a.tune.report.is_some() { fixed("r", "new goal", None) } else { fixed("left/right", "goal", None) });
        }
        return v;
    }
    if a.tab == app::FOLDERS {
        let busy = a.press_busy();
        let list = a.press.look.as_ref().is_some_and(|l| !l.folders.is_empty());
        let mut v = vec![fixed("esc", if busy { "stop" } else { "back" }, Some(Hit::Esc)), help];
        if !busy {
            v.insert(0, fixed("enter", if list { "compress" } else { "look" }, Some(Hit::Enter)));
            let more = [
                ("space", "choose", true),
                ("n", "never", true),
                ("left/right", "days", false),
                ("s", "strength", false),
                ("r", "look again", true),
            ];
            more.into_iter().filter(|m| list || !m.2).rev().for_each(|m| v.insert(1, fixed(m.0, m.1, None)));
        }
        return v;
    }
    if a.edit.is_some() {
        use ratatui::crossterm::event::KeyCode::*;
        return vec![
            fixed("arrows", "move", None),
            fixed("shift", "size", None),
            fixed("enter", "place", Some(Hit::Edit(Enter))),
            fixed("esc", "leave", Some(Hit::Edit(Esc))),
            fixed("a", "add", Some(Hit::Edit(Char('a')))),
            fixed("x", "remove", Some(Hit::Edit(Char('x')))),
            fixed("s", "save", Some(Hit::Edit(Char('s')))),
            fixed("l", "layouts", Some(Hit::Edit(Char('l')))),
            fixed("r", "reset", Some(Hit::Edit(Char('r')))),
        ];
    }
    if a.tour.is_some() && a.tab == app::XRAY && !a.xray.zoom {
        return vec![fixed("left/right", "turn the page", None), fixed("esc", "end the tour", Some(Hit::Esc)), help];
    }
    let running = a.job.as_ref().map(|j| j.kind);
    let mut v = match a.tab {
        app::DASH => vec![
            cap(a, Action::Scan, "scan"),
            cap(a, Action::Clean, "clean"),
            cap(a, Action::EndApp, if wide { "end app" } else { "end" }),
            cap(a, Action::Filter, "filter"),
            help,
            cap(a, Action::Quit, "quit"),
        ],
        app::XRAY if xray3d::shown(a) => vec![
            fixed("x", "2D view", Some(Hit::Solid)),
            fixed("arrows", "turn", None),
            fixed("+ -", "zoom", None),
            fixed("a", if a.xray.solid.turning() { "stop turning" } else { "turn by itself" }, None),
            fixed("r", "reset", None),
            help,
            fixed("tab", "part", None),
            cap(a, Action::Pause, if a.xray.paused.is_some() { "go on" } else { "pause" }),
            fixed("h", "heat", Some(Hit::Heat)),
        ],
        app::XRAY => {
            let mut v = vec![
                fixed("tab", if wide { "next part" } else { "part" }, None),
                if a.xray.zoom { fixed("esc", "back", Some(Hit::Esc)) } else { fixed("enter", "zoom", Some(Hit::Enter)) },
                cap(a, Action::EndApp, if wide { "end app" } else { "end" }),
                cap(a, Action::Pause, if a.xray.paused.is_some() { "go on" } else { "pause" }),
                help,
            ];
            if a.xray.zoom && a.xray.part == Some(xray::Part::Gpu) {
                v.insert(2, cap(a, Action::Bottleneck, "bottleneck"));
            }
            if facts(a).is_some_and(|f| f.gpus.len() > 1) {
                v.insert(4, cap(a, Action::NextGpu, "other GPU"));
            }
            if !a.xray.zoom {
                v.insert(2, fixed("h", "heat", Some(Hit::Heat)));
                v.insert(2, fixed("x", "3D", Some(Hit::Solid)));
                // Without room for it, the help screen still lists it.
                if wide {
                    v.insert(v.len() - 1, cap(a, Action::Learn, "learn"));
                }
            }
            v
        }
        app::DOCTOR if a.nap_shown() => vec![
            cap(a, Action::Fix, "what may wake it"),
            fixed("tab", if a.nap.week { "24 hours" } else { "7 days" }, None),
            fixed("enter", "details", Some(Hit::Enter)),
            fixed("esc", "back", Some(Hit::Esc)),
            cap(a, Action::Admin, if a.nap.data.as_ref().is_some_and(|d| d.battery.is_none()) { "sleep study" } else { "by app" }),
            help,
        ],
        app::DOCTOR if running == Some(JobKind::Scan) => vec![
            fixed("esc", "cancel scan", Some(Hit::Esc)),
            fixed("space", "pause", Some(Hit::Space)),
            cap(a, Action::Details, "details"),
            help,
        ],
        app::DOCTOR if a.probe.open && running == Some(JobKind::Investigate) => {
            vec![fixed("enter", "show what it has", Some(Hit::Enter)), fixed("esc", "drop it", Some(Hit::Esc)), help]
        }
        app::DOCTOR if a.probe.open => vec![
            cap(a, Action::Fix, "fix"),
            fixed("r", "measure again", Some(Hit::Other)),
            fixed("x", "on the board", Some(Hit::Beat)),
            cap(a, Action::Export, "export"),
            fixed("esc", "back", Some(Hit::Esc)),
            help,
            cap(a, Action::Investigate, "new"),
        ],
        app::DOCTOR if running == Some(JobKind::Bottleneck) => {
            vec![fixed("esc", "stop", Some(Hit::Esc)), fixed("space", "pause", Some(Hit::Space)), help]
        }
        app::DOCTOR if a.limits.is_some() => {
            vec![fixed("esc", "back", Some(Hit::Esc)), cap(a, Action::Bottleneck, "measure again"), help]
        }
        app::DOCTOR if a.area.is_some_and(|x| Area::ALL[x] == Area::Gpu) => vec![
            cap(a, Action::Bottleneck, "find bottleneck"),
            cap(a, Action::Fix, "fix"),
            fixed("esc", "back", Some(Hit::Esc)),
            fixed("j/k", "move", None),
            cap(a, Action::Details, "details"),
            help,
        ],
        app::DOCTOR if a.area.is_some_and(|x| Area::ALL[x] == Area::Sleep) => vec![
            cap(a, Action::Sleep, "timeline"),
            cap(a, Action::Fix, "fix"),
            fixed("esc", "back", Some(Hit::Esc)),
            fixed("j/k", "move", None),
            cap(a, Action::Details, "details"),
            help,
        ],
        app::DOCTOR if a.area.is_some() => vec![
            cap(a, Action::Fix, "fix"),
            fixed("esc", "back", Some(Hit::Esc)),
            fixed("j/k", "move", None),
            cap(a, Action::Details, "details"),
            cap(a, Action::OpenSource, "open source"),
            help,
        ],
        app::DOCTOR => vec![
            fixed("enter", "open area", Some(Hit::Enter)),
            cap(a, Action::Fix, "fix all safe"),
            cap(a, Action::Scan, if a.scan.is_some() { "rescan" } else { "scan" }),
            cap(a, Action::Investigate, "investigate"),
            cap(a, Action::Online, "network"),
            cap(a, Action::Export, "export"),
            fixed("arrows", "move", None),
            help,
        ],
        app::CLEAN if running == Some(JobKind::Clean) => {
            vec![cap(a, Action::Clean, "pause"), fixed("esc", "stop", Some(Hit::Esc)), help]
        }
        app::CLEAN => vec![
            cap(a, Action::Clean, "clean ticked"),
            fixed("space", "tick", Some(Hit::Space)),
            cap(a, Action::AllSafe, "all safe"),
            cap(a, Action::None, "none"),
            fixed("enter", "expand", Some(Hit::Enter)),
            cap(a, Action::Changes, "undo"),
            cap(a, Action::Filter, "filter"),
            help,
        ],
        app::DISK if a.space.on => space::footer(a),
        app::DISK => vec![
            fixed("enter", "open", Some(Hit::Enter)),
            fixed("esc", "back", Some(Hit::Esc)),
            fixed("tab", if a.place == app::Place::Kinds { "folders" } else { "kinds" }, None),
            fixed("x", "what grew", Some(Hit::Since)),
            cap(a, Action::AllSafe, "read again"),
            cap(a, Action::OpenSource, "show in Explorer"),
            cap(a, Action::SortRight, "next drive"),
            cap(a, Action::Filter, "filter"),
            help,
        ],
        app::STARTUP => vec![
            fixed("j/k", "move", None),
            fixed("space", "on/off", Some(Hit::Space)),
            fixed("enter", "details", Some(Hit::Enter)),
            cap(a, Action::Undo, "undo"),
            help,
        ],
        app::HARDWARE => vec![cap(a, Action::Clean, "copy all"), cap(a, Action::Export, "export"), help],
        app::BENCH if a.mark.open => crate::tui::mark::footer(a, wide),
        app::BENCH if running == Some(JobKind::Bench) => {
            vec![fixed("esc", "cancel", Some(Hit::Esc)), fixed("space", "pause", Some(Hit::Space)), help]
        }
        app::BENCH => vec![
            cap(a, Action::Bench, if a.history.benches.is_empty() { "run" } else { "run again" }),
            cap(a, Action::Mark, "Triage Mark"),
            fixed("h", "history", Some(Hit::Tab(app::HISTORY))),
            cap(a, Action::Export, "export"),
            help,
        ],
        app::HISTORY => vec![
            cap(a, Action::Baseline, "since the baseline"),
            cap(a, Action::Changes, "changes and undo"),
            cap(a, Action::Bench, "benchmark"),
            help,
        ],
        _ => {
            vec![fixed("j/k", "move", None), fixed("space", "change", Some(Hit::Space)), cap(a, Action::OpenSource, "open the file"), help]
        }
    };
    if a.tab == app::DASH && wide {
        v.insert(0, fixed("1-9", "tabs", None));
    }
    v
}

/// Splits a width into equal parts with a gap between them.
pub fn columns(r: Rect, n: u16, gap: u16) -> Vec<Rect> {
    let free = r.width - gap * (n - 1);
    let mut x = r.x;
    (0..n)
        .map(|i| {
            let w = free / n + (i < free % n) as u16;
            let c = Rect { x, width: w, ..r };
            x += w + gap;
            c
        })
        .collect()
}

/// Splits off the left part, with a gap of one column.
pub fn split(r: Rect, left: u16) -> (Rect, Rect) {
    let right = Rect { x: r.x + left + 1, width: r.width.saturating_sub(left + 1), ..r };
    (Rect { width: left, ..r }, right)
}

pub fn rows(r: Rect, top: u16, gap: u16) -> (Rect, Rect) {
    let top = top.min(r.height);
    let y = (r.y + top + gap).min(r.bottom());
    (Rect { height: top, ..r }, Rect { y, height: r.bottom() - y, ..r })
}
