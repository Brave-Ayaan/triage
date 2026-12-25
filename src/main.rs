//! Triage: an honest, offline PC doctor for Windows, in the terminal.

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

fn main() {
    win::shell::harden();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // Without arguments in a terminal, Triage is a full-screen app.
    let both = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let code = if args.is_empty() && both { tui::run() } else { cli::run(&args) };
    win::etw::stop_running();
    std::process::exit(code);
}
