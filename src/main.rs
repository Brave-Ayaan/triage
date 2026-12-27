//! Triage: an honest, offline PC doctor for Windows, in the terminal or in its own window.

mod checks;
mod cleaner;
mod cli;
mod core;
#[cfg(test)]
mod docs;
#[cfg(test)]
mod testutil;
mod tui;
mod win;

use std::io::IsTerminal;

include!(concat!(env!("OUT_DIR"), "/personal.rs"));

// The manifest and the icon as resources, for the toolchain without a resource compiler; see `build.rs`.
// The manifest says that Windows makes no console window for Triage by itself, so the watcher has none.
// https://learn.microsoft.com/windows/console/console-allocation-policy
#[cfg(target_env = "gnu")]
std::arch::global_asm!(include_str!(concat!(env!("OUT_DIR"), "/resources.s")), options(raw));

fn main() {
    win::shell::harden();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let alert = match args.as_slice() {
        [a, b, id] if a == "watch" && b == "open" => Some(id.as_str()),
        _ => None,
    };
    // Without a terminal to use, or when asked to, it opens its own window.
    let own = match args.as_slice() {
        _ if args.is_empty() || alert.is_some() => win::shell::no_console().then_some(alert),
        [a] if a == "window" => Some(None),
        [a, id] if a == "window" && !id.starts_with('-') => Some(Some(id.as_str())),
        _ => None,
    };
    if let Some(alert) = own {
        // The terminal it was typed in is free again at once.
        let code = if win::shell::in_terminal() {
            core::watch::live::open_app(alert).map_or_else(|e| (eprintln!("{e}"), 3).1, |_| 0)
        } else {
            win::shell::leave_console();
            tui::run_window(alert)
        };
        win::etw::stop_running();
        std::process::exit(code);
    }
    // Without arguments in a terminal, Triage is a full-screen app.
    let both = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let code = if (args.is_empty() || alert.is_some()) && both { tui::run(alert) } else { cli::run(&args) };
    win::etw::stop_running();
    std::process::exit(code);
}
