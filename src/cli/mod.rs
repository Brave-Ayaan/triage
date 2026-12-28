//! The plain command line. Same engine as the TUI, text or JSON output, meaningful exit codes.

mod mark;
mod update;
mod watch;
mod widget;

use crate::cleaner::{self, Category};
use crate::core::baseline::{Baseline, Link, diff, grouped};
use crate::core::bench::{self, Bench};
use crate::core::bottleneck::{self, Verdict};
use crate::core::changes::{Log, State};
use crate::core::config::{self, Config};
use crate::core::detective::{self, Usage};
use crate::core::fmt::{ago, count, size};
use crate::core::investigate::{self, Ask, Step, export};
use crate::core::layout;
use crate::core::model::{Area, Fix, Severity, checks};
use crate::core::ops::{self, Job, Progress};
use crate::core::paths::{Paths, append_line};
use crate::core::report::{self, Secrets};
use crate::core::scan::{self, Control, Event, Scan};
use crate::core::scene;
use crate::core::settings::RealSystem;
use crate::core::space;
use crate::core::{collect, sampler::Sampler};
use crate::core::{elevate, fix::Outcome};
use crate::tui;
use crate::win::{self, locale};
use std::io::{IsTerminal, Write};

pub const OK: i32 = 0;
/// A scan found something worth fixing.
pub const FOUND: i32 = 1;
pub const USAGE: i32 = 2;
pub const FAILED: i32 = 3;
/// Nothing was done because it was not confirmed.
pub const NOT_CONFIRMED: i32 = 4;

const HELP: &str = "\
Triage, the honest PC doctor. Run it without arguments to open the app.

  triage window                         open the app in its own window instead of the terminal
  triage scan [--quick] [--json]        find what slows this PC down (changes nothing)
         [--keep-names]                 leave user name and addresses in the JSON. So do changes,
                                        what and baseline diff
  triage report --html FILE | --md FILE save the last scan as a file
         [--keep-names]                 keep computer name, user name, serial and addresses
  triage fix ID... [--yes] [--bench]    preview and apply one-click fixes
         [--restore-point]              make a System Restore point first
  triage undo ID | --last | --session   undo one change, the last fix, or the last session
  triage changes [--json]               list everything Triage ever changed
  triage clean [NAME] [--older-than 90d] [--dry-run | --yes]
                                        show what can go; only --yes moves it (with undo).
                                        Some rules make Windows ask for administrator approval
  triage bench [--json]                 run the benchmark (about a minute)
  triage mark [--quick | --full] [--json]
                                        Triage Mark: every part, 30 seconds (the default)
                                        or 3 minutes with --full.
                                        Any key stops it
  triage bottleneck [--seconds 60] [--json]
                                        what limits a game: play while it measures (30 to 120 s)
  triage investigate [--seconds 120] [--app NAME | PID] [--json | --html FILE | --md FILE]
                                        what wakes and works on this PC, down to the file and line
         [--deep]                       also record Windows' events, with administrator approval
         [--online]                     get names of Windows functions from Microsoft's symbol server
         [--keep-names]                 leave the user name and lines of files in it
  triage what NAME | PID [--json]       the full story of a program: why it runs, how to stop it
  triage baseline save [--yes]          remember how this PC is set up while it is fast
  triage baseline diff [--json]         show what changed since then
  triage scene [NAME | off] [--yes]     switch settings together, put them back, or list the scenes
  triage layout [NAME]                  switch the panels of the Dashboard and X-RAY, or list the layouts
  triage watch on [--fix] | off | status
                                        the watcher: tells you when something slows this PC down. Off until
                                        you turn it on; then it runs in the background
  triage watch try [--minutes 5]        run it in this terminal, without setting anything up
  triage widget [NAME] [on | off]       Widgets on the desktop, all or one of them. NAME can be list.
                                        Without a word it switches him on or off
  triage lag                            ask the watcher what happened in the last 30 seconds
  triage update                         get the new version from Scoop, and start the watcher again
  triage uninstall [--yes]              remove Triage's settings, data, undo area,
                                        monthly reminder and the watcher
  triage --version

NAME is windows, apps, developer, downloads, duplicates, leftovers, or one rule's id.

Exit codes: 0 fine, 1 something is worth fixing, 2 wrong command, 3 failed, 4 not confirmed.
";

struct Args {
    names: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    /// `flags` lists what the command knows; a trailing "=" means the flag takes a value.
    fn parse(args: &[String], known: &[&str]) -> Result<Self, String> {
        let mut out = Args { names: vec![], flags: vec![] };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if !a.starts_with('-') || a.len() == 1 {
                out.names.push(a.clone());
                continue;
            }
            let (name, inline) = a.split_once('=').map_or((a.as_str(), None), |(n, v)| (n, Some(v.to_string())));
            if known.contains(&name) && inline.is_none() {
                out.flags.push((name.into(), None));
            } else if known.contains(&format!("{name}=").as_str()) {
                let v = inline.or_else(|| it.next().cloned()).ok_or(format!("{name} needs a value"))?;
                out.flags.push((name.into(), Some(v)));
            } else {
                return Err(format!("unknown option {a}"));
            }
        }
        Ok(out)
    }
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x.0 == f)
    }
    fn value(&self, f: &str) -> Option<&str> {
        self.flags.iter().find(|x| x.0 == f)?.1.as_deref()
    }
}

struct Cli {
    paths: Paths,
    cfg: Config,
}

type Exit = Result<i32, String>;

pub fn run(args: &[String]) -> i32 {
    let (cmd, rest) = args.split_first().map_or(("help", args), |(c, r)| (c.as_str(), r));
    // The helper reads no settings: its plan is all it gets.
    if cmd == "apply-elevated" {
        let [token, pid] = rest else { return usage("this command is started by Triage itself") };
        return match elevate::helper(token, pid.parse().unwrap_or(0)) {
            Ok(()) => OK,
            Err(e) => {
                eprintln!("{e}");
                FAILED
            }
        };
    }
    let known: &[&str] = match cmd {
        "scan" => &["--quick", "--json", "--keep-names"],
        "report" => &["--html=", "--md=", "--keep-names"],
        "fix" => &["--yes", "--bench", "--restore-point"],
        "undo" => &["--last", "--session"],
        "changes" | "what" => &["--json", "--keep-names"],
        "bench" => &["--json"],
        "mark" => &["--quick", "--full", "--json"],
        "baseline" => &["--json", "--yes", "--keep-names"],
        "scene" => &["--yes"],
        "bottleneck" => &["--seconds=", "--json"],
        "investigate" => &["--seconds=", "--app=", "--deep", "--online", "--json", "--html=", "--md=", "--keep-names"],
        "clean" => &["--older-than=", "--dry-run", "--yes"],
        "uninstall" => &["--yes"],
        "remind" | "layout" | "lag" | "update" | "widget" | "window" => &[],
        "watch" => &["--fix", "--minutes="],
        "--version" | "-V" | "version" => {
            out(&format!("triage {}", env!("CARGO_PKG_VERSION")));
            return OK;
        }
        "--help" | "-h" | "help" => {
            out(HELP.trim_end());
            return OK;
        }
        _ => return usage(&format!("unknown command {cmd}")),
    };
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        out(HELP.trim_end());
        return OK;
    }
    let a = match Args::parse(rest, known) {
        Ok(a) => a,
        Err(e) => return usage(&e),
    };
    if !matches!(cmd, "fix" | "undo" | "clean" | "baseline" | "what" | "scene" | "layout" | "watch" | "widget" | "window")
        && let Some(x) = a.names.first()
    {
        return usage(&format!("{cmd} does not know what to do with {x}"));
    }
    FINISH
        .store(matches!(cmd, "fix" | "undo" | "clean" | "scene" | "uninstall" | "watch" | "update"), std::sync::atomic::Ordering::Relaxed);
    if cmd == "report" && a.value("--html").is_some() == a.value("--md").is_some() {
        return usage("report needs --html FILE or --md FILE");
    }
    if cmd == "investigate" && ["--json", "--html", "--md"].iter().filter(|f| a.has(f) || a.value(f).is_some()).count() > 1 {
        return usage("investigate takes one of --json, --html FILE or --md FILE");
    }
    let (usual, range) = if cmd == "investigate" { (120, 10..=300) } else { (bottleneck::SECONDS, bottleneck::RANGE) };
    let seconds = a.value("--seconds").map_or(Ok(usual), str::parse);
    let Some(seconds) = seconds.ok().filter(|s| range.contains(s)) else {
        return usage(&format!("--seconds goes from {} to {}", range.start(), range.end()));
    };
    let paths = Paths::find();
    let (cfg, problem) = config::load(&paths);
    if let Some(p) = problem {
        eprintln!("{p}");
    }
    let c = Cli { paths, cfg };
    let r = match cmd {
        "scan" => c.scan(&a),
        "report" => c.report(&a),
        "fix" => c.fix(&a),
        "undo" => c.undo(&a),
        "changes" => c.changes(&a),
        "clean" => c.clean(&a),
        "bench" => c.bench(&a),
        "mark" => mark::run(&c, &a),
        "what" => c.what(&a),
        "baseline" => c.baseline(&a),
        "scene" => c.scene(&a),
        "layout" => c.layout(&a),
        "bottleneck" => limits(seconds, a.has("--json")),
        "investigate" => investigation(seconds, &a),
        "watch" => watch::watch(&c.paths, &c.cfg, &a),
        "widget" => widget::widget(&c.paths, &c.cfg, &a),
        // Without anything else it never gets here.
        "window" => return usage("window takes nothing else"),
        "lag" => watch::lag(&c.paths),
        "update" => update::run(&c.paths, &c.cfg),
        "uninstall" => c.uninstall(&a),
        _ => remind(),
    };
    r.unwrap_or_else(|e| {
        eprintln!("{e}");
        FAILED
    })
}

fn usage(e: &str) -> i32 {
    eprintln!("{e}\nRun triage --help to see every command.");
    USAGE
}

/// Asks on the terminal. Scripts must pass --yes instead.
fn confirm(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        eprintln!("Nothing was changed. Add --yes to go ahead.");
        return false;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim().eq_ignore_ascii_case("y")
}

/// Like `confirm`, but no answer within 15 seconds means no: the screen may be black.
fn in_time(question: &str) -> bool {
    let question = question.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(confirm(&question)));
    rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap_or(false)
}

/// A progress line on stderr, so stdout stays clean for scripts. An empty text clears it.
fn status(text: &str) {
    if std::io::stderr().is_terminal() {
        let short: String = text.chars().take(78).collect();
        eprint!("\r{:78}\r{short}", "");
        let _ = std::io::stderr().flush();
    }
}

/// Set by commands that change something. They finish even when nobody reads along.
static FINISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One line on stdout. When the reader is gone (`triage changes | more`, then q) there is nobody
/// left to tell, so it ends quietly.
fn out(line: &str) {
    if writeln!(std::io::stdout(), "{line}").is_err() && !FINISH.load(std::sync::atomic::Ordering::Relaxed) {
        std::process::exit(OK);
    }
}

fn mark(s: Severity) -> &'static str {
    match s {
        Severity::Skipped => "-",
        Severity::Fine => "✓",
        Severity::Info => "i",
        Severity::Warn => "!",
        Severity::Problem => "✗",
    }
}

fn show(outcomes: &[Outcome]) -> i32 {
    for o in outcomes {
        let freed = if o.bytes > 0 { format!(" ({})", size(o.bytes)) } else { String::new() };
        out(&format!("{} {}: {}{freed}", if o.ok { "✓" } else { "✗" }, o.label, o.message));
    }
    if outcomes.iter().all(|o| o.ok) { OK } else { FAILED }
}

fn print_progress(p: Progress) {
    match p {
        Progress::Now(s) => status(&s),
        Progress::Bytes(b) => status(&size(b)),
        Progress::Done(_) => status(""),
    }
}

impl Cli {
    fn log(&self) -> Log {
        Log::open(self.paths.changes(), scan::new_session())
    }

    fn scan(&self, a: &Args) -> Exit {
        let mut emit = |e: Event| {
            if let Event::Stage(s, p) = e {
                status(&format!("{:3.0}%  {s}", p * 100.0));
            }
        };
        let s = scan::run(&self.cfg, &self.paths, a.has("--quick"), Control::new(), &mut emit).ok_or("the scan was cancelled")?;
        status("");
        scan::record(&s, &self.paths)?;
        if a.has("--json") {
            let v = serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "taken": s.snapshot.taken,
                "quick": s.quick,
                "health": s.health(),
                "findings": s.findings,
            });
            let mut v = v;
            if !a.has("--keep-names") {
                Secrets::real(&s).remove_json(&mut v);
            }
            out(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.to_string());
        } else {
            print_scan(&s);
        }
        if !a.has("--quick") {
            self.note_space();
        }
        let found = s.findings.iter().any(|f| f.to_fix());
        Ok(if found { FOUND } else { OK })
    }

    /// Notes folder sizes for "where did my space go?", after the result is out. The app shows them.
    fn note_space(&self) {
        let start = std::time::Instant::now();
        for v in win::disks::volumes().iter().filter(|v| !v.external).map(|v| v.letter) {
            // An old hard drive with millions of files must not hold up a script for long.
            let ctl = Control::new();
            let mut each = |s: &crate::core::diskmap::Sizes| {
                status(&format!("noting the folder sizes of {v}: · {}", size(s.iter().sum())));
                ctl.cancel.store(start.elapsed().as_secs() > 120, std::sync::atomic::Ordering::Relaxed);
            };
            if !space::fresh(&self.paths, v)
                && let Some((_, Err(e))) = space::read(&self.paths, v, ctl, &mut each)
            {
                eprintln!("{e}");
            }
        }
        status("");
    }

    fn what(&self, a: &Args) -> Exit {
        if a.names.is_empty() {
            return Ok(usage("what needs the name of a program, or the number of a process"));
        }
        let pid = detective::find(&a.names.join(" "))?;
        const SECONDS: u32 = 5;
        status("Watching it for five seconds");
        let mut sampler = Sampler::new(false);
        let mut u = Usage { seconds: SECONDS, ..Default::default() };
        for _ in 0..SECONDS {
            std::thread::sleep(std::time::Duration::from_secs(1));
            if let Some(p) = sampler.sample(false).procs.iter().find(|p| p.pid == pid) {
                (u.cpu, u.gpu, u.disk_bps) = (u.cpu + p.cpu, u.gpu + p.gpu, u.disk_bps + p.disk_bps);
                u.mem = p.mem;
            }
        }
        let n = SECONDS as f32;
        (u.cpu, u.gpu, u.disk_bps) = (u.cpu / n, u.gpu / n, u.disk_bps / n);
        let s = detective::read(pid, &collect::startup(), u)?;
        status("");
        if a.has("--json") {
            let mut v = serde_json::to_value(&s).map_err(|e| e.to_string())?;
            (v["why_text"], v["how_to_stop"]) = (s.why_text().into(), s.stop_text().into());
            json(v, a)?;
        } else {
            tui::print_story(&s, &self.cfg).iter().for_each(|l| out(l));
        }
        Ok(OK)
    }

    fn baseline(&self, a: &Args) -> Exit {
        let save = match a.names.as_slice() {
            [n] if n == "save" => true,
            [n] if n == "diff" => false,
            _ => return Ok(usage("baseline needs save or diff")),
        };
        // Saving again is also the way out of one that cannot be read.
        let old = match Baseline::load(&self.paths) {
            Err(e) if !save => return Err(e),
            r => r.unwrap_or_default(),
        };
        if let Some(b) = old.as_ref().filter(|_| save)
            && !a.has("--yes")
            && !confirm(&format!("Replace the baseline of {}?", locale::date(b.taken)))
        {
            return Ok(NOT_CONFIRMED);
        }
        let old = old.filter(|_| !save);
        if !save && old.is_none() {
            return Err("There is no baseline yet. Run triage baseline save while the PC feels fast.".into());
        }
        // Slow measurements, such as the cost of a startup item, come from the last scan.
        let mut s = Scan::load(&self.paths).unwrap_or(Scan { quick: true, snapshot: Default::default(), findings: vec![] });
        s.refresh(&self.cfg);
        let now = Baseline::read(&s.snapshot, &self.paths);
        let Some(old) = old else {
            now.save(&self.paths)?;
            let missing = [("a full scan", now.tax.is_none()), ("a benchmark", now.bench.is_none())];
            let missing: Vec<_> = missing.iter().filter(|m| m.1).map(|m| m.0).collect();
            self.note_space();
            out("Saved the baseline. triage baseline diff shows what changed since.");
            if !missing.is_empty() {
                out(&format!("Without {} it cannot compare speed. Run that and save again.", missing.join(" and ")));
            }
            return Ok(OK);
        };
        let list = diff(&old, &now);
        if a.has("--json") {
            json(serde_json::json!({ "baseline": old.taken, "taken": now.taken, "changes": list }), a)?;
            return Ok(OK);
        }
        out(&format!("Since the baseline of {}:", locale::date(old.taken)));
        if list.is_empty() {
            out("Nothing changed that Triage knows of.");
        }
        for (g, items) in grouped(&list) {
            out(&format!("\n{}", g.title()));
            for d in items {
                let link = match &d.link {
                    Link::Startup(_) if d.worse == Some(true) => "  (Startup tab turns it off)".into(),
                    Link::Check(id) => format!("  (check {id})"),
                    _ => String::new(),
                };
                let mark = match d.worse {
                    Some(true) => "!",
                    Some(false) => "✓",
                    None => "·",
                };
                out(&format!("{mark} {}: {} → {}{link}", d.what, d.old, d.new));
            }
        }
        Ok(OK)
    }

    fn last_scan(&self) -> Result<Scan, String> {
        Scan::load(&self.paths).ok_or_else(|| "There is no scan yet. Run triage scan first.".into())
    }

    fn report(&self, a: &Args) -> Exit {
        let s = self.last_scan()?;
        let (file, text) = match (a.value("--html"), a.value("--md")) {
            (Some(f), None) => (f, report::html(&s, a.has("--keep-names"))),
            (None, Some(f)) => (f, report::markdown(&s, a.has("--keep-names"))),
            _ => return Ok(usage("report needs --html FILE or --md FILE")),
        };
        std::fs::write(file, text).map_err(|e| format!("could not write {file}: {e}"))?;
        out(&format!("Saved {file}"));
        Ok(OK)
    }

    fn fix(&self, a: &Args) -> Exit {
        if a.names.is_empty() {
            return Ok(usage("fix needs at least one check id. triage scan lists them"));
        }
        if let Some(bad) = a.names.iter().find(|n| !checks().iter().any(|c| c.info().id == *n)) {
            return Ok(usage(&format!("there is no check called {bad}")));
        }
        // Fresh facts, so the preview shows today's values. Slow measurements come from the last scan.
        let mut s = Scan::load(&self.paths).unwrap_or(Scan { quick: true, snapshot: Default::default(), findings: vec![] });
        s.refresh(&self.cfg);
        let mut job = Job { restore_point: a.has("--restore-point"), ..Default::default() };
        for f in s.findings.iter().filter(|f| a.names.contains(&f.check)) {
            match &f.fix {
                // Fine means there is nothing to fix. Changing it anyway would make things worse.
                Fix::OneClick { .. } if f.severity == Severity::Fine => out(&format!("{}: nothing to fix", f.title)),
                Fix::OneClick { changes, note, .. } => {
                    out(&format!("{}\n  {note}", f.title));
                    for c in changes {
                        out(&format!("  ~ {}: {} → {}", c.label, c.old_text, c.new_text));
                        job.sets.push((f.title.clone(), c.clone()));
                    }
                }
                Fix::Guided { steps, note, .. } => {
                    out(&format!("{} (only you can do this)", f.title));
                    steps.iter().enumerate().for_each(|(i, s)| out(&format!("  {}. {s}", i + 1)));
                    out(&format!("  {note}"));
                }
                Fix::None => out(&format!("{}: nothing to fix", f.title)),
            }
        }
        if job.sets.is_empty() {
            return Ok(OK);
        }
        if job.needs_admin() {
            if !elevate::active() {
                out("Windows will ask for administrator approval.");
            }
            if !job.restore_point {
                out("Add --restore-point to make a System Restore point first.");
            }
        }
        self.carry_out(a, &job, "Apply? triage undo --last puts it back.")
    }

    /// Asks, applies, and asks again when the picture could be gone.
    fn carry_out(&self, a: &Args, job: &Job, question: &str) -> Exit {
        if !a.has("--yes") && !confirm(question) {
            return Ok(NOT_CONFIRMED);
        }
        if a.has("--bench") {
            self.run_bench()?;
        }
        let mut log = self.log();
        let before = log.records.iter().map(|r| r.id).max().unwrap_or(0);
        let o = ops::apply(&mut RealSystem, &self.paths, &self.cfg, &mut log, job, Control::new(), &mut print_progress);
        status("");
        let code = show(&o);
        let screens = ops::new_refresh(&log, before);
        if !screens.is_empty() {
            // Also with --yes: a screen that stays black must not come back black after a restart.
            if !std::io::stdin().is_terminal() {
                out("Nobody could say whether the picture is there, so the new refresh rate only lasts until you sign out.");
            } else if in_time("Keep this refresh rate? Without an answer it goes back.") {
                ops::keep_refresh(&log, &screens)?;
            } else {
                show(&ops::undo(&mut RealSystem, &self.paths, &self.cfg, &mut log, &screens, Control::new(), &mut print_progress));
                return Ok(NOT_CONFIRMED);
            }
        }
        if a.has("--bench") {
            self.print_bench(&self.run_bench()?);
        }
        Ok(code)
    }

    /// Changes only Triage's own settings file.
    fn layout(&self, a: &Args) -> Exit {
        let folder = self.paths.layouts();
        let all = layout::names(&folder);
        let name = match a.names.as_slice() {
            [] => {
                for n in &all {
                    let mark = if *n == self.cfg.dash.layout { "*" } else { " " };
                    out(&format!("{mark} {n:16} {}", layout::load(n, &folder).map_or_else(|e| e, |l| layout::words(&l))));
                }
                return Ok(OK);
            }
            [n] if all.contains(n) => n,
            [n] => return Ok(usage(&format!("there is no layout called {n}. triage layout lists them"))),
            _ => return Ok(usage("layout needs one name")),
        };
        layout::load(name, &folder)?;
        config::save(&self.paths, "dash", "layout", name.as_str())?;
        out(&format!("The layout is {name}. Triage shows it the next time it opens."));
        Ok(OK)
    }

    fn scene(&self, a: &Args) -> Exit {
        let mut log = self.log();
        let (all, on) = (scene::all(&self.cfg), scene::active(&log));
        let name = match a.names.as_slice() {
            [] => {
                for (n, s) in &all {
                    let mark = if on.as_ref().is_some_and(|o| o.0 == *n) { "*" } else { " " };
                    out(&format!("{mark} {n:16} {}", s.words().join(", ")));
                }
                out(if on.is_some() { "The one with * is on. triage scene off leaves it." } else { "No scene is on." });
                return Ok(OK);
            }
            [n] if n == "off" => {
                let Some((_, ids)) = on else {
                    out("No scene is on.");
                    return Ok(OK);
                };
                let o = ops::undo(&mut RealSystem, &self.paths, &self.cfg, &mut log, &ids, Control::new(), &mut print_progress);
                status("");
                return Ok(show(&o));
            }
            [n] => n,
            _ => return Ok(usage("scene needs one name, or off")),
        };
        let Some(s) = all.get(name) else { return Ok(usage(&format!("there is no scene called {name}. triage scene lists them"))) };
        let programs: Vec<String> = crate::win::procs::list(false).iter().filter_map(|p| crate::win::procs::path(p.pid)).collect();
        let plan = scene::plan(s, &scene::facts(), &programs, &self.cfg, &RealSystem, &log);
        if let Some((old, _)) = &on {
            out(&format!("First leaves the scene {old}."));
        }
        plan.changes.iter().for_each(|c| out(&format!("  ~ {}: {} → {}", c.label, c.old_text, c.new_text)));
        plan.notes.iter().for_each(|n| out(&format!("  {n}")));
        if plan.changes.is_empty() && on.is_none() {
            out("Nothing to change.");
            return Ok(OK);
        }
        let sets = plan.changes.into_iter().map(|c| (scene::title(name), c)).collect();
        let job = Job { sets, leave: on.map(|o| o.1).unwrap_or_default(), ..Default::default() };
        if job.needs_admin() && !elevate::active() {
            out("Windows will ask for administrator approval.");
        }
        self.carry_out(a, &job, "Switch? triage scene off puts everything back.")
    }

    fn undo(&self, a: &Args) -> Exit {
        let mut log = self.log();
        let newest = log.active().first().copied();
        let ids = match (a.names.as_slice(), a.has("--last"), a.has("--session")) {
            ([], true, false) => newest.map(|n| log.same_fix(n)).unwrap_or_default(),
            ([], false, true) => {
                let s = newest.and_then(|n| log.get(n)).map(|r| r.session.clone()).unwrap_or_default();
                log.same_session(&s)
            }
            ([id], false, false) => match id.parse::<u32>().ok().filter(|i| log.get(*i).is_some()) {
                Some(i) => vec![i],
                None => return Ok(usage(&format!("there is no change {id}. triage changes lists them"))),
            },
            _ => return Ok(usage("undo needs a change id, --last or --session")),
        };
        if ids.is_empty() {
            out("There is nothing to undo.");
            return Ok(OK);
        }
        let o = ops::undo(&mut RealSystem, &self.paths, &self.cfg, &mut log, &ids, Control::new(), &mut print_progress);
        status("");
        Ok(show(&o))
    }

    fn changes(&self, a: &Args) -> Exit {
        let log = self.log();
        let list = log.changes();
        if a.has("--json") {
            json(list.iter().map(|(r, s)| serde_json::json!({"change": r, "state": format!("{s:?}")})).collect(), a)?;
            return Ok(OK);
        }
        if list.is_empty() {
            out("Triage has not changed anything on this PC.");
        }
        for (r, s) in list {
            let state = match s {
                State::Active => "can be undone",
                State::Undone => "undone",
                State::Failed => "failed, nothing changed",
                State::Final => "permanent",
            };
            out(&format!("{:>4}  {}  {}  {}  ({state})", r.id, locale::date(r.time), r.label(), r.detail()));
        }
        Ok(OK)
    }

    fn clean(&self, a: &Args) -> Exit {
        let mut cfg = self.cfg.clone();
        if let Some(v) = a.value("--older-than") {
            let days = v.trim_end_matches('d').parse::<u32>();
            let Ok(days) = days else { return Ok(usage("--older-than needs a number of days, such as 90d")) };
            cfg.cleaner.older_than_days = days;
        }
        let wanted = a.names.first().map(String::as_str);
        let category = Category::ALL.into_iter().find(|c| Some(format!("{c:?}").to_lowercase().as_str()) == wanted);
        let single = wanted.and_then(cleaner::rule);
        if a.names.len() > 1 || (wanted.is_some() && category.is_none() && single.is_none()) {
            return Ok(usage(&format!("nothing to clean is called {}", a.names.join(" "))));
        }
        let min_age = a.value("--older-than").map(|_| win::now() - cfg.cleaner.older_than_days as i64 * 86_400);
        let on = |i: &cleaner::RuleInfo| !cfg.cleaner.rules_off.iter().any(|x| x == i.id);
        let pick = |i: &cleaner::RuleInfo| match (single, category) {
            (Some(s), _) => s.info().id == i.id,
            (_, Some(c)) => i.category == c && on(i),
            _ => on(i),
        };
        let yes = a.has("--yes") && !a.has("--dry-run");
        if yes {
            ops::tidy(&self.paths, &cfg);
            // Its files are only visible to administrators, so the prompt comes before the search.
            if single.is_some_and(|r| r.info().admin) {
                elevate::connect()?;
            }
        }
        let mut found = cleaner::scan_some(&cfg, &self.paths, None, &pick, &mut |f| status(f.info().name));
        let locked: Vec<_> = found.iter().filter(|f| f.locked).map(|f| f.info().name).collect();
        for f in &mut found {
            f.items.retain(|x| min_age.is_none_or(|m| x.touched <= m));
        }
        found.retain(|f| !f.items.is_empty());
        status("");
        if !locked.is_empty() {
            out(&format!("Only administrators can see: {}. Name one rule with --yes, or use the app.\n", locked.join(", ")));
        }
        if found.is_empty() {
            out("Nothing to clean here.");
            return Ok(OK);
        }
        for f in &found {
            let i = f.info();
            out(&format!("{}  {}  {}  [{}]", i.name, size(f.bytes()), if i.safe { "safe" } else { "check first" }, i.id));
            out(&format!("    {}", i.effect));
            for x in f.items.iter().take(10) {
                out(&format!("    {:>9}  {}  ({})", size(x.bytes), x.path.display(), ago(x.touched, win::now())));
            }
            if f.items.len() > 10 {
                out(&format!("    and {} more", f.items.len() - 10));
            }
        }
        // "Check first" rules only go when the user names that one rule.
        let (go, first): (Vec<_>, Vec<_>) = found.into_iter().partition(|f| f.info().safe || single.is_some());
        if !first.is_empty() {
            let ids: Vec<_> = first.iter().map(|f| f.rule).collect();
            out(&format!("\nCheck first, so each needs its own name, for example triage clean {} --yes: {}", ids[0], ids.join(", ")));
        }
        let job = Job { cleans: go.into_iter().map(|f| (f.rule, f.items)).collect(), ..Default::default() };
        if !yes {
            out(&format!("\nThis was only a look. Add --yes to clean {} of it.", size(job.bytes())));
            return Ok(OK);
        }
        if job.cleans.is_empty() {
            out("Nothing was cleaned.");
            return Ok(NOT_CONFIRMED);
        }
        let permanent = |id: &str| cleaner::rule(id).is_some_and(|r| r.info().method != cleaner::Method::Move);
        let movable = job.cleans.iter().any(|c| !permanent(c.0));
        let o = ops::apply(&mut RealSystem, &self.paths, &cfg, &mut self.log(), &job, Control::new(), &mut print_progress);
        status("");
        let code = show(&o);
        if movable && o.iter().any(|o| o.ok) {
            out(&format!("The space comes back when the undo area is emptied, after {} days or from the app.", cfg.cleaner.undo_days));
        }
        Ok(code)
    }

    fn run_bench(&self) -> Result<Bench, String> {
        let mut each = |p: bench::Part, f: f32| status(&format!("{:3.0}%  {}", f * 100.0, p.title()));
        let b = bench::run(&self.paths, &bench::FULL, Control::new(), &mut each).ok_or("the benchmark was cancelled")?;
        status("");
        append_line(&self.paths.benches(), &b)?;
        Ok(b)
    }

    fn print_bench(&self, b: &Bench) {
        let all: Vec<Bench> = crate::core::paths::read_lines(&self.paths.benches());
        let before = all.iter().rev().find(|x| x.time < b.time);
        let c = before.map(|x| crate::core::history::versus(&self.log(), x, b));
        out(&format!("Score {:.0} ({})", b.score(), b.state()));
        for (p, v) in &b.parts {
            let change = c.as_ref().and_then(|c| c.rows.iter().find(|r| r.0 == *p));
            let noise = if change.is_some_and(|r| r.3.abs() < p.noise()) { " (noise)" } else { "" };
            let change = change.map(|r| crate::core::history::percent(r.3)).unwrap_or_default();
            out(&format!("  {:<20} {:>9} {:<7} {change}{noise}", p.title(), p.text(*v), p.unit()));
        }
        if let Some(m) = b.missing() {
            out(&m);
        }
        if let Some(c) = c {
            out(&format!("Overall {} compared with the last run.", crate::core::history::percent(c.overall)));
            c.differs.iter().for_each(|d| out(&format!("Not comparable: {d}.")));
        }
    }

    fn bench(&self, a: &Args) -> Exit {
        let b = self.run_bench()?;
        if a.has("--json") {
            let v = serde_json::json!({ "score": b.score(), "result": b });
            out(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.to_string());
        } else {
            self.print_bench(&b);
        }
        Ok(OK)
    }

    fn uninstall(&self, a: &Args) -> Exit {
        let mut log = self.log();
        let (files, bytes) = ops::waiting(&log).iter().fold((0, 0), |(n, b), w| (n + 1, b + w.2));
        out("This deletes Triage's settings, history, reminder and undo area, and turns the watcher off.");
        if files > 0 {
            out(&format!(
                "{} ({}) can still be restored. Run triage undo first if you want them back.",
                count(files, "clean"),
                size(bytes)
            ));
        }
        out("Settings you changed stay as they are, and can no longer be undone.");
        if !a.has("--yes") && !confirm("Remove everything?") {
            return Ok(NOT_CONFIRMED);
        }
        ops::remove_everything(&self.paths, &self.cfg, &mut log)?;
        for d in ops::leftovers(&self.paths) {
            out(&format!("{} still holds files, maybe of another copy of Triage. Look inside, then delete it.", d.display()));
        }
        out("Done. Delete triage.exe to finish.");
        Ok(OK)
    }
}

/// JSON without the names of this PC and its user, unless they are wanted.
fn json(mut v: serde_json::Value, a: &Args) -> Result<(), String> {
    if !a.has("--keep-names") {
        Secrets::here().remove_json(&mut v);
    }
    out(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?);
    Ok(())
}

fn limits(seconds: usize, json: bool) -> Exit {
    if !json {
        out(&format!("Switch to your game or program now. Triage measures for {seconds} seconds and changes nothing."));
    }
    let s = bottleneck::run(seconds, Control::new(), &mut |s| {
        let now = s.moments.last().map_or("", |m| m.verdict.word());
        status(&format!("{} of {seconds} s · {now}", s.moments.len()));
    });
    status("");
    let (v, share) = s.answer();
    if json {
        let e: serde_json::Map<_, _> = s.evidence().into_iter().map(|(k, v)| (k.to_string(), v.into())).collect();
        let v = serde_json::json!({ "verdict": v, "share": share, "program": s.app(), "evidence": e, "session": s });
        out(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.to_string());
        return Ok(OK);
    }
    out(&format!("\n{}", v.title()));
    out(v.means());
    for (k, v) in s.evidence() {
        out(&format!("  {k:<18}{v}"));
    }
    if v == Verdict::Idle {
        return Ok(OK);
    }
    out("\nSecond by second");
    for lane in Verdict::LANES.into_iter().filter(|l| s.moments.iter().any(|m| m.verdict == *l)) {
        let line: String = s.moments.iter().map(|m| if m.verdict == lane { '█' } else { '·' }).collect();
        out(&format!("  {:<11}{line}", lane.word()));
    }
    out("\nWhat usually helps");
    v.helps().iter().for_each(|h| out(&format!("  {h}")));
    out("  Nobody can say how many frames it brings.");
    Ok(OK)
}

fn investigation(seconds: usize, a: &Args) -> Exit {
    let app = a.value("--app").map(detective::find).transpose()?;
    let online = a.has("--online").then(|| Paths::find().data.join("symbols"));
    let ask = Ask { seconds: seconds as u32, app, deep: a.has("--deep"), online };
    if ask.deep {
        eprintln!("The deep trace records Windows' own events for {seconds} s: who works, wakes, and reads which file.");
        eprintln!("Windows asks once for an administrator. Nothing is changed, and the recording is deleted afterwards.");
    }
    let r = investigate::run(&ask, Control::new(), &mut |s| match s {
        Step::Asking => status("Waiting for your answer to the Windows prompt"),
        Step::Watching(f, n) => status(&format!("{:3.0}% · watching {n} processes, changing nothing", f * 100.0)),
        Step::Thinking(i) => status(&format!("Looking at {}", investigate::THINKING[i])),
    });
    status("");
    let keep = a.has("--keep-names");
    let file = a.value("--html").or(a.value("--md"));
    if a.has("--json") || file.is_some() {
        let r = if keep { r } else { export::clean(&r, false, &Secrets::here())? };
        let Some(file) = file else {
            out(&serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?);
            return Ok(OK);
        };
        let text = if a.has("--html") { export::html(&r, keep) } else { export::markdown(&r, keep) };
        std::fs::write(file, text).map_err(|e| format!("{file}: {e}"))?;
        let sent = if a.has("--online") { "" } else { " Nothing was sent anywhere." };
        out(&format!("Saved as {file}.{sent}"));
        return Ok(OK);
    }
    out(&r.summary);
    for (i, f) in r.findings.iter().enumerate() {
        out(&format!("\n{:>2}. {}\n    where         {}\n    cost          {}", i + 1, f.title, export::spot(f), export::cost(f)));
        for (k, v) in export::details(f, true) {
            for (n, l) in tui::wrap(&v, 90).iter().enumerate() {
                out(&format!("    {:<14}{l}", if n == 0 { k } else { "" }));
            }
        }
    }
    if r.findings.is_empty() {
        out("Nothing stood out: what runs is quiet.");
    }
    out("");
    export::method(&r).iter().for_each(|l| out(l));
    Ok(OK)
}

fn print_scan(s: &Scan) {
    for area in Area::ALL {
        out(&format!("\n{}", area.title()));
        for f in s.findings.iter().filter(|f| f.area == area) {
            out(&format!(
                "  {} {:<50} {}",
                mark(f.severity),
                f.title,
                if f.to_fix() { format!("[{}] {}", f.check, f.impact) } else { String::new() }
            ));
        }
    }
    out(&format!(
        "\nHealth {} of 100 · {} · {} worth fixing",
        s.health(),
        count(s.count(Severity::Problem) as u64, "problem"),
        s.count(Severity::Warn)
    ));
}

/// Started by the optional monthly Task Scheduler entry.
fn remind() -> Exit {
    if win::shell::message_box("Triage", "It has been a month. Check your PC now?") {
        crate::core::watch::live::open_app(None)?;
    }
    Ok(OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags() {
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let a = Args::parse(&v("apps --older-than 90d --yes"), &["--older-than=", "--yes"]).unwrap();
        assert_eq!((a.names.as_slice(), a.value("--older-than"), a.has("--yes")), (&["apps".to_string()][..], Some("90d"), true));
        assert_eq!(Args::parse(&v("--html=x.html"), &["--html="]).unwrap().value("--html"), Some("x.html"));
        assert!(Args::parse(&v("--what"), &["--yes"]).is_err());
        assert!(Args::parse(&v("--html"), &["--html="]).is_err());
    }
}
