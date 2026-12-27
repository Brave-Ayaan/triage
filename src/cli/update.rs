//! `triage update`: gets the new version from Scoop. Scoop does not replace a program that runs, so
//! the watcher makes room for a moment, and the rest happens in a window of its own after this ends.

use super::{Exit, OK, out};
use crate::core::config::Config;
use crate::core::paths::Paths;
use crate::core::watch::control::{self, RealDesk};
use crate::core::watch::{Mode, store, whole};
use crate::tui::widget;
use crate::win::{procs, shell};
use std::path::{Path, PathBuf};

/// Fixed text. The paths come as variables of the environment, so none of them can be read as a command.
/// The watcher starts again whether or not there was an update.
const SCRIPT: &str = "\
$Host.UI.RawUI.WindowTitle = 'Updating Triage'
Wait-Process -Id $env:TRIAGE_PID -Timeout 20 -ErrorAction SilentlyContinue
& $env:TRIAGE_SCOOP update $env:TRIAGE_APP
$exe = Join-Path $env:TRIAGE_DIR 'current\\triage.exe'
if ($env:TRIAGE_WATCH) { & $exe watch again }
& $exe widget again
Write-Host ''
& $exe --version
Read-Host 'Done. Press Enter to close this window'";

struct Scoop {
    /// `scoop\apps\triage`
    dir: PathBuf,
    app: String,
    script: PathBuf,
}

/// The Scoop that installed this program file, which is `scoop\apps\NAME\VERSION\triage.exe`.
fn scoop(exe: &Path) -> Option<Scoop> {
    let dir = exe.parent()?.parent()?;
    let apps = dir.parent()?;
    let app = dir.file_name()?.to_str()?.to_string();
    let script = apps.parent()?.join(r"shims\scoop.ps1");
    let plain = app.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !app.starts_with('-');
    let name = apps.file_name()?.eq_ignore_ascii_case("apps");
    (plain && name && script.is_file()).then(|| Scoop { dir: dir.into(), app, script })
}

/// Whether another Triage from this folder is open. The watcher does not count.
fn open(dir: &Path, watcher: Option<u32>) -> bool {
    let me = std::process::id();
    let inside = |p: String| Path::new(&p.to_lowercase()).starts_with(dir.to_string_lossy().to_lowercase());
    procs::list(false).iter().any(|p| p.pid != me && Some(p.pid) != watcher && procs::path(p.pid).is_some_and(inside))
}

pub fn run(paths: &Paths, cfg: &Config) -> Exit {
    // He runs from the same file. The new version brings him back.
    widget::stop(paths)?;
    let r = update(paths, cfg);
    if r.is_err() && cfg.widget.on {
        let _ = widget::start(paths);
    }
    r
}

fn update(paths: &Paths, cfg: &Config) -> Exit {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let Some(s) = scoop(&exe) else {
        return Err(format!(
            "this copy did not come from Scoop. Get the new version from {}/releases/latest and replace {}",
            env!("CARGO_PKG_REPOSITORY"),
            exe.display()
        ));
    };
    if open(&s.dir, store::beat(paths).map(|b| b.pid)) {
        return Err("Triage is open in another window. Close it with q, then run this again".into());
    }
    let mode = whole(cfg);
    // Only stopped, not turned off: its rules, and what it knows about this PC, stay.
    control::stop(paths)?;
    let mut c = std::process::Command::new(shell::system_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
        .env("TRIAGE_PID", std::process::id().to_string())
        .env("TRIAGE_SCOOP", &s.script)
        .env("TRIAGE_APP", &s.app)
        .env("TRIAGE_DIR", &s.dir)
        .env("TRIAGE_WATCH", if mode == Mode::Off { "" } else { "1" })
        // The modules of a newer PowerShell do not work in this one.
        .env_remove("PSModulePath");
    if let Err(e) = shell::in_new_window(&mut c) {
        if mode != Mode::Off {
            control::on(&mut RealDesk(paths), paths, mode)?;
        }
        return Err(format!("the update could not start: {e}"));
    }
    out("The update goes on in a new window.");
    if mode != Mode::Off {
        out("The watcher stops for it and starts again by itself.");
    }
    Ok(OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn knows_a_copy_from_scoop() {
        let t = TempDir::new();
        let exe = |app: &str| t.path().join(format!(r"apps\{app}\current\triage.exe"));
        assert!(scoop(&exe("triage")).is_none(), "there is no Scoop here");
        t.file(r"shims\scoop.ps1", 1);
        let s = scoop(&exe("triage")).unwrap();
        assert_eq!((s.app.as_str(), s.dir), ("triage", t.path().join(r"apps\triage")));
        for bad in ["-x", "a b", "a;calc"] {
            assert!(scoop(&exe(bad)).is_none(), "{bad}");
        }
        assert!(scoop(&t.path().join(r"other\triage\current\triage.exe")).is_none());
        assert!(scoop(Path::new("triage.exe")).is_none());
    }

    #[test]
    fn another_open_copy_is_noticed() {
        let me = std::env::current_exe().unwrap();
        assert!(!open(&TempDir::new().path().join("apps"), None));
        // This program itself never counts.
        assert!(!open(&me, None));
    }
}
