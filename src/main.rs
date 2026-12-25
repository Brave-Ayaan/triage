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

// The manifest as a resource (type 24, name 1), for the toolchain without a resource compiler. It
// says that Windows makes no console window for Triage by itself, so the watcher has none.
// https://learn.microsoft.com/windows/console/console-allocation-policy
#[cfg(target_env = "gnu")]
std::arch::global_asm!(
    r#".section .rsrc,"dr""#,
    ".balign 4",
    ".long 0, 0, 0, 0x10000, 24, 0x80000018",
    ".long 0, 0, 0, 0x10000, 1, 0x80000030",
    ".long 0, 0, 0, 0x10000, 1033, 0x48",
    ".rva triage_manifest",
    ".long triage_manifest_end - triage_manifest, 0, 0",
    "triage_manifest:",
    concat!(".incbin \"", env!("TRIAGE_MANIFEST"), "\""),
    "triage_manifest_end:",
    ".text",
    options(raw)
);

fn main() {
    win::shell::harden();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let alert = match args.as_slice() {
        [a, b, id] if a == "watch" && b == "open" => Some(id.as_str()),
        _ => None,
    };
    if args.is_empty() || alert.is_some() {
        win::shell::own_console();
    }
    // Without arguments in a terminal, Triage is a full-screen app.
    let both = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let code = if (args.is_empty() || alert.is_some()) && both { tui::run(alert) } else { cli::run(&args) };
    win::etw::stop_running();
    std::process::exit(code);
}
