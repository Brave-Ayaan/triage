//! Runs the real exe for every command. Its home folders point into a temporary folder, so the
//! PC's own files and Triage's own data are never touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("triage-cli-{}-{name}", std::process::id()));
        std::fs::create_dir_all(p.join("Temp")).unwrap();
        Home(p)
    }
    fn file(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "x".repeat(1000)).unwrap();
        p
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_triage"));
        c.args(args)
            .env("USERPROFILE", &self.0)
            .env("LOCALAPPDATA", self.0.join(r"AppData\Local"))
            .env("APPDATA", self.0.join(r"AppData\Roaming"))
            .env("ProgramData", self.0.join("ProgramData"))
            .env("TEMP", self.0.join("Temp"))
            .env("TMP", self.0.join("Temp"))
            // Real caches that were moved with these must stay out of the tests.
            .env_remove("CARGO_HOME")
            .env_remove("GOPATH")
            .env_remove("npm_config_cache")
            .env_remove("PIP_CACHE_DIR")
            .stdin(std::process::Stdio::null());
        c
    }
    fn data(&self) -> PathBuf {
        self.0.join(r"AppData\Local\Triage")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap()
}

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

#[test]
fn version_help_and_mistakes() {
    let h = Home::new("help");
    let o = h.run(&["--version"]);
    assert_eq!((code(&o), text(&o).trim()), (0, concat!("triage ", env!("CARGO_PKG_VERSION"))));
    assert!(text(&h.run(&["--help"])).contains("triage scan"));
    for bad in [
        &["nonsense"][..],
        &["scan", "--what"],
        &["fix"],
        &["fix", "nope"],
        &["undo"],
        &["clean", "nope"],
        &["undo", "77"],
        &["apply-elevated"],
        &["scan", "extra"],
        &["scan", "-x"],
        &["bottleneck", "--seconds", "5"],
        &["bottleneck", "--seconds", "x"],
    ] {
        assert_eq!(code(&h.run(bad)), 2, "{bad:?}");
    }
    assert_eq!(code(&h.run(&["clean", "--help"])), 0);
    assert!(!h.data().exists(), "looking around writes nothing");
}

#[test]
fn scan_then_report() {
    let h = Home::new("scan");
    assert_eq!(code(&h.run(&["report", "--html", "x.html"])), 3, "no scan yet");
    let o = h.run(&["scan", "--quick", "--json"]);
    assert!(code(&o) <= 1);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["findings"].as_array().unwrap().len() > 40 && v["health"].as_u64().unwrap() <= 100);
    assert!(text(&h.run(&["scan", "--quick"])).contains("Health"));
    let (html, md) = (h.0.join("r.html"), h.0.join("r.md"));
    assert_eq!(code(&h.run(&["report", "--html", html.to_str().unwrap()])), 0);
    assert_eq!(code(&h.run(&["report", "--md", md.to_str().unwrap()])), 0);
    assert_eq!(code(&h.run(&["report"])), 2);
    let name = std::env::var("COMPUTERNAME").unwrap();
    for f in [html, md] {
        let t = std::fs::read_to_string(f).unwrap();
        assert!(t.contains("Triage report") && !t.to_lowercase().contains(&name.to_lowercase()));
    }
    assert_eq!(std::fs::read_to_string(h.data().join("scans.jsonl")).unwrap().lines().count(), 2);
}

#[test]
fn a_fix_needs_confirmation() {
    let h = Home::new("fix");
    // Where it is on already, there is nothing to ask about.
    let o = h.run(&["fix", "storage_sense"]);
    let want = if text(&o).contains("nothing to fix") { 0 } else { 4 };
    assert_eq!(code(&o), want, "{}", text(&o));
    assert!(text(&o).contains("Storage Sense"));
    assert!(!h.data().join("changes.jsonl").exists(), "nothing was changed");
}

#[test]
fn the_baseline_is_not_replaced_without_asking() {
    let h = Home::new("baseline");
    // Folder sizes from a moment ago, so that no test adds up the PC's real drives.
    ('A'..='Z').for_each(|c| write(&h.data().join(format!("space-{c}.jsonl")), "\n"));
    assert_eq!(code(&h.run(&["baseline", "diff"])), 3, "there is none");
    assert_eq!(code(&h.run(&["baseline", "sve"])), 2);
    assert_eq!(code(&h.run(&["baseline", "save"])), 0);
    assert!(h.data().join("baseline.json").exists());
    assert_eq!(code(&h.run(&["baseline", "save"])), 4);
    let o = h.run(&["baseline", "diff", "--json"]);
    assert!(code(&o) == 0 && text(&o).contains("\"changes\""), "{}", text(&o));
}

#[test]
fn a_layout_is_chosen_by_name() {
    let h = Home::new("layout");
    let o = h.run(&["layout"]);
    assert!(code(&o) == 0 && text(&o).contains("* default") && text(&o).contains("gamer"), "{}", text(&o));
    assert_eq!(code(&h.run(&["layout", "minimal"])), 0);
    let config = h.0.join(r".config\triage\config.toml");
    assert!(std::fs::read_to_string(&config).unwrap().contains("\nlayout = \"minimal\""));
    write(&h.0.join(r".config\triage\layouts\mine.toml"), "dashboard = [{ show = \"apps\", x = 0, y = 0, w = 60, h = 24 }]");
    write(&h.0.join(r".config\triage\layouts\bad.toml"), "dashboard = 1");
    assert_eq!(code(&h.run(&["layout", "mine"])), 0);
    assert_eq!(code(&h.run(&["layout", "bad"])), 3);
    for name in [r"..\config", "nope", "nul"] {
        assert_eq!(code(&h.run(&["layout", name])), 2, "{name}");
    }
    assert!(text(&h.run(&["layout"])).contains("* mine"), "a mistake changes nothing");
}

#[test]
fn clean_and_undo() {
    let h = Home::new("clean");
    let junk = h.file(r"AppData\Local\npm-cache\_cacache\a");
    let keep = h.file(r"AppData\Local\pnpm\store\v3\a");
    assert!(!text(&h.run(&["clean", "developer"])).contains("npm cache"), "used in the last 30 days");
    write(&h.0.join(r".config\triage\config.toml"), "[cleaner]\nolder_than_days = 0\n");
    let o = h.run(&["clean", "developer"]);
    assert_eq!(code(&o), 0);
    assert!(text(&o).contains("npm cache") && text(&o).contains("only a look"));
    assert!(junk.exists(), "a dry run moves nothing");
    assert!(text(&h.run(&["clean", "npm_cache", "--older-than", "90d", "--yes"])).contains("Nothing to clean"));
    let o = h.run(&["clean", "npm_cache", "--yes"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert!(!junk.exists() && keep.exists());
    assert!(text(&h.run(&["changes"])).contains("npm cache"));
    let v: serde_json::Value = serde_json::from_slice(&h.run(&["changes", "--json"]).stdout).unwrap();
    assert_eq!(v[0]["state"], "Active");
    assert_eq!(code(&h.run(&["undo", "--last"])), 0);
    assert!(junk.exists());
    assert_eq!(code(&h.run(&["undo", "1"])), 3, "only once");
    assert!(text(&h.run(&["undo", "--session"])).contains("nothing to undo"));
}

/// Nothing here turns the watcher on: tasks and links belong to the real PC, not to the test's folders.
#[test]
fn the_watcher_is_off_and_links_are_only_ids() {
    let h = Home::new("watch");
    let o = h.run(&["watch", "status"]);
    assert!(code(&o) == 0 && text(&o).contains("Nothing of Triage runs in the background"), "{}", text(&o));
    assert_eq!(code(&h.run(&["lag"])), 3);
    assert_eq!(code(&h.run(&["watch", "run"])), 0, "it ends at once when it is off");
    for bad in [&["watch", "nonsense"][..], &["watch", "status", "--fix"], &["watch", "try", "--minutes", "0"], &["watch", "link"]] {
        assert_eq!(code(&h.run(bad)), 2, "{bad:?}");
    }
    for bad in ["triage:", "triage:00000000000000000000000000000000", "triage:../../calc.exe", "calc.exe"] {
        assert_eq!(code(&h.run(&["watch", "link", bad])), 3, "{bad}");
    }
    assert_eq!(code(&h.run(&["watch", "link", "triage:0", "calc.exe"])), 2, "one link and nothing after it");
    let exe = std::fs::read(env!("CARGO_BIN_EXE_triage")).unwrap();
    let policy = b">detached</consoleAllocationPolicy>";
    assert!(exe.windows(policy.len()).any(|w| w == policy), "without it a console window opens at every sign-in");
}

/// Ctrl+C cannot be sent to one program alone, but Ctrl+Break can, and both are handled the same way.
#[test]
fn stopping_watch_try_leaves_no_folder() {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::{Console::*, Threading::CREATE_NEW_PROCESS_GROUP};
    let h = Home::new("try");
    let left = || std::fs::read_dir(h.0.join("Temp")).unwrap().count();
    let mut c = h.command(&["watch", "try", "--minutes", "2"]).creation_flags(CREATE_NEW_PROCESS_GROUP.0).spawn().unwrap();
    let start = std::time::Instant::now();
    while left() == 0 {
        assert!(start.elapsed().as_secs() < 60);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // SAFETY: the group is the one program that was started here.
    if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, c.id()) }.is_err() {
        c.kill().unwrap();
        c.wait().unwrap();
        return eprintln!("skipped: the tests run without a terminal");
    }
    assert_eq!(c.wait().unwrap().code(), Some(0));
    assert!(left() == 0 && start.elapsed().as_secs() < 100);
}

#[test]
fn uninstall_needs_confirmation() {
    let h = Home::new("uninstall");
    let config = h.0.join(r".config\triage\config.toml");
    write(&config, "[look]\ntheme = \"light\"\n");
    assert_eq!(code(&h.run(&["uninstall"])), 4);
    // Never with --yes: the reminder and the administrators' folder are the real ones even here.
    assert!(config.exists());
}

#[test]
fn a_broken_config_is_reported_but_not_fatal() {
    let h = Home::new("config");
    write(&h.0.join(r".config\triage\config.toml"), "[look\n");
    let o = h.run(&["changes"]);
    assert_eq!(code(&o), 0);
    assert!(String::from_utf8_lossy(&o.stderr).contains("mistake"));
    // The protected folders are unknown now, so nothing may be cleaned.
    let junk = h.file(r"AppData\Local\npm-cache\_cacache\a");
    assert_ne!(code(&h.run(&["clean", "npm_cache", "--older-than", "0d", "--yes"])), 0);
    assert!(junk.exists());
}

/// Takes about a minute at full size, so it only runs when asked: `cargo test -- --ignored`.
#[test]
#[ignore]
fn bench() {
    let h = Home::new("bench");
    let v: serde_json::Value = serde_json::from_slice(&h.run(&["bench", "--json"]).stdout).unwrap();
    assert!(v["score"].as_f64().unwrap() > 0.0);
    assert_eq!(std::fs::read_dir(h.data()).unwrap().count(), 1, "the temporary file is gone");
}
