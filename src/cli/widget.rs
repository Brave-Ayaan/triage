//! `triage widget`: the widgets on the desktop, all of them or one by one.

use super::{Args, Exit, OK, out, usage};
use crate::core::config::{self, Config};
use crate::core::gadget::{ALL, Gadget};
use crate::core::paths::Paths;
use crate::tui::widget;
use crate::win::shell;

pub fn widget(paths: &Paths, cfg: &Config, a: &Args) -> Exit {
    let names: Vec<&str> = a.names.iter().map(String::as_str).collect();
    let (which, on) = match names.as_slice() {
        [] => (None, !widget::running(paths)),
        ["on"] => (None, true),
        ["off"] => (None, false),
        ["list"] => {
            list(cfg);
            return Ok(OK);
        }
        // What the switch starts.
        ["run"] => {
            shell::leave_console();
            return widget::run(paths).map(|_| OK);
        }
        // After signing in or an update.
        ["again"] => return if cfg.widget.on { widget::start(paths).map(|_| OK) } else { Ok(OK) },
        [id, rest @ ..] => {
            let Some(g) = Gadget::find(id) else {
                return Ok(usage(&format!("there is no widget called {id}. triage widget list shows all of them")));
            };
            let on = match rest {
                [] => !(cfg.widget.on && g.wanted(cfg)),
                ["on"] => true,
                ["off"] => false,
                _ => return Ok(usage("a widget takes on or off")),
            };
            (Some(g), on)
        }
    };
    widget::set(paths, which, on)?;
    match which {
        Some(_) => list(&config::load(paths).0),
        None if on => out("The widgets are on your desktop. Choose them with D in Triage, or: triage widget list"),
        None => out("The widgets are hidden. Bring them back with: triage widget"),
    }
    Ok(OK)
}

fn list(cfg: &Config) {
    out(if cfg.widget.on { "On your desktop:" } else { "All widgets are hidden. These would show:" });
    for i in &ALL {
        out(&format!("  {:9} {:3}  {}", i.id, if i.gadget.wanted(cfg) { "on" } else { "off" }, i.about));
    }
}
