//! `triage watch` and `triage lag`. The words that are not in the help are for Triage itself: the
//! task at sign-in, the watcher's child processes, and the buttons of notifications.

use super::{Args, Exit, FAILED, FOUND, OK, out, usage};
use crate::core::changes::{Log, State};
use crate::core::config::Config;
use crate::core::fmt::count;
use crate::core::ops;
use crate::core::paths::Paths;
use crate::core::scan::{Control, new_session};
use crate::core::settings::RealSystem;
use crate::core::watch::control::{self, Life, RealDesk};
use crate::core::watch::store::{self, Act, Alert};
use crate::core::watch::{Mode, Rule, engine, live, mode, since, whole};
use crate::win::{self, listen, shell, toast};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::System::Console::{CTRL_BREAK_EVENT, SetConsoleCtrlHandler};
use windows::core::BOOL;

pub fn watch(paths: &Paths, cfg: &Config, a: &Args) -> Exit {
    let names: Vec<&str> = a.names.iter().map(String::as_str).collect();
    if a.has("--fix") && names != ["on"] || a.has("--minutes") && names != ["try"] {
        return Ok(usage("--fix belongs to watch on, and --minutes to watch try"));
    }
    match names.as_slice() {
        [] | ["status"] => status(paths, cfg),
        ["on"] => {
            let m = if a.has("--fix") { Mode::Fix } else { Mode::Tell };
            control::on(&mut RealDesk(paths), paths, m)?;
            out("The watcher is on. It starts when you sign in, runs as you, and sends nothing anywhere.");
            if m == Mode::Fix {
                out("It fixes only what you set to \"fix\" under [watcher.rules] or on its screen in Triage (W).");
            }
            out("Turn it off with: triage watch off");
            Ok(OK)
        }
        ["off"] => {
            control::off(&mut RealDesk(paths), paths)?;
            out("The watcher is off. Its task, links and notification entry are gone.");
            Ok(OK)
        }
        // After an update. The task and the links may name an older program.
        ["again"] => {
            if whole(cfg) != Mode::Off {
                control::on(&mut RealDesk(paths), paths, whole(cfg))?;
                out("The watcher runs again.");
            }
            Ok(OK)
        }
        ["try"] => attempt(paths, a.value("--minutes")),
        ["run"] => {
            shell::leave_console();
            live::run(paths.clone(), None)?;
            Ok(OK)
        }
        ["list"] => {
            out(&serde_json::to_string(&live::inventory()).map_err(|e| e.to_string())?);
            Ok(OK)
        }
        ["show", id] => {
            let (a, _) = store::look_up(paths, &format!("{}:{id}", control::SCHEME)).ok_or("there is no such alert")?;
            toast::show(&a)?;
            Ok(OK)
        }
        ["link", uri] => link(paths, cfg, uri),
        _ => Ok(usage("watch takes on, off, status or try")),
    }
}

/// The event that ends `watch try`.
static STOP: OnceLock<String> = OnceLock::new();

/// Ctrl+C or a closed window: `watch try` ends the usual way, and its folder goes with it.
unsafe extern "system" fn ended(why: u32) -> BOOL {
    let asked = STOP.get().is_some_and(|n| listen::ring(n));
    // Windows ends the program as soon as this returns, except after Ctrl+C and Ctrl+Break.
    if asked && why > CTRL_BREAK_EVENT {
        std::thread::sleep(Duration::from_secs(4));
    }
    asked.into()
}

/// Runs it in this terminal for a while, with a folder of its own.
fn attempt(paths: &Paths, minutes: Option<&str>) -> Exit {
    let Some(minutes) = minutes.map_or(Ok(5), str::parse::<u64>).ok().filter(|m| (1..=120).contains(m)) else {
        return Ok(usage("--minutes goes from 1 to 120"));
    };
    let data = std::env::temp_dir().join(format!("triage-try-{}", std::process::id()));
    out(&format!("Watching for {}. It registers nothing, changes nothing and shows its alerts here.", count(minutes, "minute")));
    let p = Paths { config: paths.config.clone(), data: data.clone() };
    let _ = STOP.set(control::names(&p).stop);
    // SAFETY: the handler is a plain function that lives as long as the program.
    let _ = unsafe { SetConsoleCtrlHandler(Some(ended), true) };
    let r = live::run(p, Some(Duration::from_secs(minutes * 60)));
    crate::core::delete::remove_own(std::slice::from_ref(&data), &data)?;
    r.map(|_| OK)
}

/// A button of a notification, or whatever else opened a `triage:` link. Only an id that is in the
/// list of alerts does anything, and nothing here changes a setting without showing it first.
fn link(paths: &Paths, cfg: &Config, uri: &str) -> Exit {
    let (a, act) = store::look_up(paths, uri).ok_or("this link does not belong to an alert")?;
    match act {
        Act::Open | Act::Fix => {
            let id = a.links.iter().find(|l| l.0 == act).map(|l| l.1.as_str());
            live::open_app(id)?;
        }
        Act::Ignore | Act::Never => drop(engine::answer(paths, &a, act)?),
        Act::Undo => {
            let (title, text) = match undo(paths, cfg, &a) {
                Ok(t) => ("Undone", t),
                Err(e) => ("Could not undo it", e),
            };
            toast::show(&Alert::new(win::now(), a.rule, &a.key, title.into(), text))?;
        }
    }
    Ok(OK)
}

/// Undoes the one change the watcher made for this alert.
fn undo(paths: &Paths, cfg: &Config, a: &Alert) -> Result<String, String> {
    let id = a.fixed.ok_or("nothing was changed")?;
    let mut log = Log::open(paths.changes(), new_session());
    let list = log.changes();
    let (r, state) = list.iter().find(|(r, _)| r.id == id && r.by_watcher()).ok_or("this change is not in the list any more")?;
    if *state != State::Active {
        return Err("it is undone already".into());
    }
    let label = r.label().to_string();
    let done = ops::undo(&mut RealSystem, paths, cfg, &mut log, &[id], Control::new(), &mut |_| ());
    match done.first() {
        Some(o) if o.ok => Ok(format!("{label}: {}", o.message)),
        Some(o) => Err(o.message.clone()),
        None => Err("nothing was done".into()),
    }
}

fn status(paths: &Paths, cfg: &Config) -> Exit {
    let life = control::life(paths, cfg);
    let now = win::now();
    let beat = store::beat(paths);
    let again = if whole(cfg) == Mode::Fix { "triage watch on --fix" } else { "triage watch on" };
    out(&match life {
        Life::Off => "The watcher is off. Nothing of Triage runs in the background.".into(),
        Life::Running => format!("The watcher is running ({}).", whole(cfg).words()),
        Life::Stuck => format!("The watcher runs but has not given a sign of life for a while. Start it again with: {again}"),
        Life::Crashed => format!("The watcher is on but stopped by itself. Start it again with: {again}"),
        Life::Waiting if control::task_program().is_none() => {
            format!("The watcher is on but does not run, and its task is missing. Put it back with: {again}")
        }
        Life::Waiting => format!("The watcher is on but does not run. It starts at the next sign-in, or now with: {again}"),
    });
    if let Some(b) = beat.filter(|_| life != Life::Off) {
        out(&format!("Started {}, last sign of life {}.", since(b.started, now), since(b.time, now)));
    }
    if life == Life::Running {
        live::readings(paths).iter().enumerate().for_each(|(i, l)| out(&format!("{}{l}", if i == 0 { "" } else { "  " })));
    }
    let own: Vec<String> =
        Rule::ALL.iter().filter(|r| mode(cfg, **r) != Mode::Tell).map(|r| format!("{} ({})", r.id(), mode(cfg, *r).words())).collect();
    if life != Life::Off && !own.is_empty() {
        out(&format!("Rules that do not just tell: {}.", own.join(", ")));
    }
    for a in store::alerts(paths).iter().rev().filter(|a| a.rule.is_some()).take(10) {
        let by = if a.fixed.is_some() { "  (fixed by the watcher)" } else { "" };
        out(&format!("  {:<14} {}{by}", since(a.time, now), a.title));
    }
    Ok(if matches!(life, Life::Stuck | Life::Crashed) { FOUND } else { OK })
}

pub fn lag(paths: &Paths) -> Exit {
    match live::lag(paths) {
        Ok(lines) => lines.iter().for_each(|l| out(l)),
        Err(e) => {
            eprintln!("{e}");
            return Ok(FAILED);
        }
    }
    Ok(OK)
}
