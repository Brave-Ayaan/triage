//! `triage widget`: Medi on the desktop.

use super::{Args, Exit, OK, out, usage};
use crate::core::config::Config;
use crate::core::paths::Paths;
use crate::tui::widget;
use crate::win::shell;

pub fn widget(paths: &Paths, cfg: &Config, a: &Args) -> Exit {
    let names: Vec<&str> = a.names.iter().map(String::as_str).collect();
    let on = match names.as_slice() {
        [] => !widget::running(paths),
        ["on"] => true,
        ["off"] => false,
        // What the switch starts.
        ["run"] => {
            shell::leave_console();
            return widget::run(paths).map(|_| OK);
        }
        // After signing in or an update.
        ["again"] => return if cfg.widget.on { widget::start(paths).map(|_| OK) } else { Ok(OK) },
        _ => return Ok(usage("widget takes on or off")),
    };
    widget::set(paths, on)?;
    out(if on { "Medi is on your desktop. Hide him with: triage widget" } else { "Medi is hidden. Bring him back with: triage widget" });
    Ok(OK)
}
