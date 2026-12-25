//! Follows a finding to its cause: the line of a settings file, the line of a script, or the function.

use super::Confidence;
use super::configs::{self, Timing, is_config};
use super::findings::{Edit, Found, Kind, Place, Spot};
use super::scripts::{self, is_script};
use super::trace::{self, Traced};
use super::watch::{What, folders, readable};
use crate::win::symbols::{self, Symbols};
use crate::win::symserver::Server;
use crate::win::{detail, wmi};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Percent of the work a function must do to be named as the cause.
const LEAST: f32 = 25.0;

/// How a file is known to belong to a process, the surest first.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Tie {
    /// The trace saw the process read it, this many times.
    Read(u32),
    /// It is on the command line, or the process has it open.
    Named,
    /// It lies in one of the program's folders.
    Near,
}

pub type Files = Vec<(PathBuf, Tie)>;

/// Files named on a command line. Only what exists counts.
fn on_command_line(line: &str, exe: &str) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    let mut rest = line;
    // Quoted parts first, the others at spaces.
    while let Some(a) = rest.find('"') {
        parts.extend(rest[..a].split_whitespace());
        let Some(b) = rest[a + 1..].find('"') else { break };
        parts.push(&rest[a + 1..a + 1 + b]);
        rest = &rest[a + b + 2..];
    }
    parts.extend(rest.split_whitespace());
    let dir = Path::new(exe).parent();
    parts
        .iter()
        // "--config=C:\x.toml"
        .map(|p| p.split_once('=').map_or(*p, |x| x.1))
        .filter(|p| !p.starts_with(r"\\") && !p.eq_ignore_ascii_case(exe))
        // An absolute path stays as it is.
        .filter_map(|p| Some(dir?.join(p)))
        .filter(|p| (is_config(p) || is_script(p)) && p.is_absolute() && p.is_file())
        .collect()
}

/// The settings and scripts a process probably works with.
pub fn files(pid: u32, exe: &str, app: &str, line: &str, read: &[(PathBuf, u32)]) -> Files {
    let fits = |p: &Path| is_config(p) || is_script(p);
    let mut out: Files = read.iter().filter(|f| fits(&f.0)).map(|f| (f.0.clone(), Tie::Read(f.1))).collect();
    out.extend(on_command_line(line, exe).into_iter().map(|p| (p, Tie::Named)));
    let open = detail::files(pid, Duration::ZERO).unwrap_or_default();
    out.extend(open.into_iter().map(|f| PathBuf::from(f.path)).filter(|p| fits(p)).map(|p| (p, Tie::Named)));
    // The folders of an interpreter hold its own library. The script it runs has a folder as well.
    let script = out.iter().find(|f| is_script(&f.0)).and_then(|f| Some(f.0.parent()?.to_path_buf()));
    match script {
        Some(d) => out.extend(readable(&d).into_iter().filter(|p| is_config(p)).take(60).map(|p| (p, Tie::Near))),
        None => out.extend(folders(Path::new(exe), app).iter().flat_map(|d| readable(d)).map(|p| (p, Tie::Near))),
    }
    let mut seen = HashSet::new();
    out.retain(|f| !configs::private(&f.0) && seen.insert(f.0.to_string_lossy().to_lowercase()));
    out.truncate(600);
    out
}

/// "~" for the user's own folder.
pub fn tidy(p: &Path) -> String {
    let home = crate::core::paths::env_dir("USERPROFILE");
    match p.strip_prefix(&home) {
        Ok(r) if !home.as_os_str().is_empty() => format!(r"~\{}", r.display()),
        _ => p.display().to_string(),
    }
}

/// Every line in these files that would explain the rhythm, best first.
pub fn match_lines(files: &Files, period: f64, error: f64) -> Vec<(Place, Option<Edit>, Tie)> {
    let mut out: Vec<(Place, Option<Edit>, Tie)> = Vec::new();
    for (p, tie) in files {
        let Some(text) = configs::read(p) else { continue };
        let kind = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let bonus = match tie {
            Tie::Read(_) => 1.0,
            Tie::Named => 0.95,
            Tie::Near => 0.85,
        };
        let line = |n: u32| text.lines().nth(n as usize - 1).unwrap_or_default();
        let place = |spot, n: u32, reason: String, score: f32| Place {
            spot,
            label: format!("{}, line {n}", tidy(p)),
            file: Some(p.clone()),
            line: Some(n),
            excerpt: line(n).trim().chars().take(160).collect(),
            reason,
            score,
        };
        if is_script(p) {
            for w in scripts::waits(&text, &kind) {
                let c = scripts::closeness(&w, period, error) * bonus;
                if c > 0.0 {
                    let mut reason = format!("it waits {}", seconds(w.seconds));
                    let mut begins = String::new();
                    if let Some((n, code)) = w.looped.as_ref().filter(|l| l.0 != w.line) {
                        reason += &format!(", in the loop that begins in line {n}");
                        begins = code.chars().take(80).collect::<String>() + " … ";
                    }
                    let mut p = place(Spot::Script, w.line, reason, c);
                    p.excerpt.insert_str(0, &begins);
                    out.push((p, None, *tie));
                }
            }
        }
        if is_config(p) {
            for t in configs::timings(&text, &kind) {
                let c = configs::closeness(&t, period, error) * bonus;
                if c > 0.0 {
                    let edit = slower(&t, line(t.line), period).filter(|_| super::edit::editable(p)).map(|(old, new, what)| Edit {
                        file: p.clone(),
                        line: t.line,
                        old,
                        new,
                        what,
                    });
                    let reason = format!("`{}: {}` stands for {}", t.key, t.value, seconds(period_of(&t, period)));
                    out.push((place(Spot::Config, t.line, reason, c), edit, *tie));
                }
            }
        }
    }
    out.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
    out
}

fn seconds(s: f64) -> String {
    if s < 1.0 { format!("{:.0} ms", s * 1000.0) } else { format!("{} s", configs::trim_number(s)) }
}

/// The meaning of a value that comes closest to the rhythm.
fn period_of(t: &Timing, period: f64) -> f64 {
    t.seconds.iter().copied().min_by(|a, b| (a - period).abs().total_cmp(&(b - period).abs())).unwrap_or(period)
}

/// The same line with a value five times slower, and both values.
fn slower(t: &Timing, line: &str, period: f64) -> Option<(String, String, (String, String))> {
    let old = line.get(t.at.0..t.at.0 + t.at.1)?;
    let digits = old.bytes().take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'_')).count();
    let n: f64 = old[..digits].replace('_', "").parse().ok()?;
    // 1 can be a second, a rate or a switch, and nothing here tells which.
    if n == 1.0 {
        return None;
    }
    // For a rate a smaller number is slower.
    let rate = (1.0 / n - period_of(t, period)).abs() < 1e-9;
    let new = if rate { n / 5.0 } else { n * 5.0 };
    // A whole number stays one: many programs accept nothing else.
    let whole = !old[..digits].contains('.');
    if whole && new.fract() != 0.0 {
        return None;
    }
    let new = format!("{}{}", configs::trim_number(new), &old[digits..]);
    let changed = format!("{}{new}{}", &line[..t.at.0], &line[t.at.0 + t.at.1..]);
    Some((line.to_string(), changed, (old.into(), new)))
}

pub struct Trail {
    files: HashMap<u32, Files>,
    modules: HashMap<u32, Vec<(String, u64, u32)>>,
    lines: HashMap<u32, String>,
    pub symbols: Symbols,
}

impl Trail {
    pub fn new(online: Option<Server>) -> Self {
        Trail { files: HashMap::new(), modules: HashMap::new(), lines: wmi::command_lines(), symbols: Symbols::new(online) }
    }

    fn name(&mut self, s: &trace::Spot) -> symbols::Place {
        match &s.method {
            Some(m) => self.symbols.method(&s.module, &m.name, m.token, m.il),
            None => self.symbols.find(&s.module, s.offset),
        }
    }

    /// The function most of the hits fall into, its line with most hits, and its share in percent.
    fn busiest(&mut self, list: &[(trace::Spot, u32)], all: u32) -> Option<(symbols::Place, f32)> {
        let mut by: HashMap<(String, Option<String>), (u32, u32, symbols::Place)> = HashMap::new();
        for (s, n) in list {
            let p = self.name(s);
            // Without a name every address is a place of its own.
            let key = (p.module.clone(), Some(p.function.clone().unwrap_or_else(|| p.offset.to_string())));
            let x = by.entry(key).or_insert((0, 0, p.clone()));
            x.0 += n;
            if *n > x.1 {
                (x.1, x.2) = (*n, p);
            }
        }
        let (n, _, p) = by.into_values().max_by_key(|x| x.0)?;
        Some((p, n as f32 * 100.0 / all.max(1) as f32))
    }

    /// Names the code behind a finding from the callers in the trace. False when it has none.
    fn code(&mut self, f: &mut Found, p: &trace::Process) -> bool {
        let (list, all, what) = match f.kind {
            Kind::Polling => {
                let label = f.place.as_ref().map(|p| p.label.clone()).unwrap_or_default();
                let by = p.files.iter().chain(&p.keys).find(|u| u.name == label).and_then(|u| u.by.clone());
                (by.map(|b| (b, 1)).into_iter().collect(), 1, "of these requests come from")
            }
            Kind::Timer | Kind::Wakes => match p.wakes.iter().find(|w| Some(w.tid) == f.thread) {
                Some(w) => (w.by.clone(), w.by.iter().map(|b| b.1).sum(), "of these wakeups go on in"),
                None => return false,
            },
            Kind::Rewrite => {
                let label = f.place.as_ref().map(|p| p.label.clone()).unwrap_or_default();
                let by = p.files.iter().find(|u| u.name.eq_ignore_ascii_case(&label)).and_then(|u| u.by.clone());
                (by.map(|b| (b, 1)).into_iter().collect(), 1, "of these writes come from")
            }
            // What burns most processor time is not what leaks or starts programs.
            Kind::Leak | Kind::Starts | Kind::Swarm => return false,
            _ => (p.hot.clone(), p.samples, "of its processor time is spent in"),
        };
        // Work can happen in there. Waiting and asking only pass through.
        let work = !matches!(f.kind, Kind::Polling | Kind::Timer | Kind::Wakes | Kind::Rewrite);
        let known: Vec<_> = list.iter().filter(|x| work || !x.0.passes_on()).cloned().collect();
        if known.is_empty() && !list.is_empty() {
            f.chain
                .push("traced: only parts of Windows that every program uses were seen there, so the trace does not name the code".into());
        }
        let Some((at, share)) = self.busiest(&known, all) else { return false };
        f.chain.push(match f.kind {
            Kind::Polling => format!("traced: most of these requests come from {}", at.text()),
            Kind::Rewrite => format!("traced: most of these writes come from {}", at.text()),
            _ => format!("traced: {}% {what} {}", share.round(), at.text()),
        });
        if at.function.is_none() {
            f.chain.push("There are no symbols for that file, so the function has no name here".into());
        }
        let place = function(&at, "the callers in the trace lead here");
        // A line of a settings file says how to change it. A function says who does it.
        let better = match &f.place {
            // A small part of the work explains little.
            _ if share < LEAST => false,
            None => true,
            Some(p) => p.spot == Spot::File && at.function.is_some() || matches!(f.kind, Kind::Busy | Kind::Background),
        };
        if better {
            f.others.extend(f.place.replace(place));
            f.confidence = if at.function.is_some() { Confidence::Certain } else { Confidence::Likely };
        } else {
            f.others.push(place);
        }
        true
    }

    /// Follows one finding as far as the evidence goes, and says how far that is.
    pub fn follow(&mut self, f: &mut Found, trace: Option<&Traced>) {
        if f.pid == 0 || matches!(f.kind, Kind::Task | Kind::Hidden) {
            return;
        }
        let seen = trace.and_then(|t| t.list.iter().find(|p| p.pid == f.pid));
        // What it read by itself, and the scripts PowerShell reported.
        let mut read: Vec<(PathBuf, u32)> =
            seen.into_iter().flat_map(|p| &p.files).map(|u| (u.name.clone().into(), u.opens.max(u.reads))).collect();
        read.extend(trace.into_iter().flat_map(|t| &t.scripts).filter(|s| s.0 == f.pid).map(|s| (s.1.clone().into(), 1)));
        read.retain(|r| r.1 > 0);
        if let Some(c) = f.cadence.filter(|c| c.sure >= 0.4) {
            let line = self.lines.get(&f.pid).map_or("", String::as_str);
            let list = self.files.entry(f.pid).or_insert_with(|| files(f.pid, &f.exe, &f.app, line, &read));
            let looked = list.len();
            let mut hits = match_lines(list, c.period, c.error());
            if f.what == Some(What::Start) {
                favour_commands(&mut hits);
            }
            judge(f, hits, looked);
        }
        if let Some(p) = seen
            && self.code(f, p)
        {
            return;
        }
        let Some(tid) = f.thread else { return };
        let pid = f.pid;
        let modules = self.modules.entry(pid).or_insert_with(|| symbols::modules(pid));
        let (at, name) = symbols::thread_start(tid, modules);
        if let Some(n) = &name {
            f.chain.push(format!("read: the program calls this thread \"{n}\""));
        }
        let Some((module, offset)) = at else { return };
        let p = self.symbols.find(&module, offset);
        f.chain.push(match &p.function {
            Some(_) => format!("read: the thread began in {}. Without the deep trace that is as close as it gets", p.text()),
            None => format!("read: the thread began in {}. There are no symbols for this file, so its function has no name here", p.text()),
        });
        // Where a thread begins is not what it does, so it never replaces a better spot.
        let mut place = function(&p, "the thread that does this began here");
        place.spot = Spot::Thread;
        match (&f.place, p.function.is_some()) {
            (None, true) => f.place = Some(place),
            (Some(_), true) => f.others.push(place),
            // Only the number of a byte: the chain has it, and it is no answer.
            _ => {}
        }
    }
}

/// Programs are started by lines about commands, not by lines that draw a number.
fn favour_commands(hits: &mut [(Place, Option<Edit>, Tie)]) {
    const WORDS: [&str; 8] = ["exec", "run", "command", "cmd", "script", "shell", "process", "program"];
    for (p, _, _) in hits.iter_mut().filter(|h| h.0.spot == Spot::Config) {
        if !WORDS.iter().any(|w| p.reason.to_lowercase().contains(w)) {
            p.score *= 0.7;
        }
    }
    hits.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
}

fn function(p: &symbols::Place, reason: &str) -> Place {
    // Only files that exist here can be quoted.
    let excerpt = p
        .file
        .as_ref()
        .zip(p.line)
        .and_then(|(f, n)| configs::read(f)?.lines().nth(n as usize - 1).map(|l| l.trim().chars().take(160).collect()));
    let label = match (&p.file, p.line) {
        (Some(f), Some(n)) => format!("{} ({}, line {n})", p.text(), tidy(f)),
        _ => p.text(),
    };
    Place {
        spot: Spot::Function,
        label,
        file: p.file.clone(),
        line: p.line,
        excerpt: excerpt.unwrap_or_default(),
        reason: reason.into(),
        score: 1.0,
    }
}

/// Picks the line, and says how sure that is.
fn judge(f: &mut Found, hits: Vec<(Place, Option<Edit>, Tie)>, looked: usize) {
    let what = f.cadence.map(|c| c.text()).unwrap_or_default();
    let Some(best) = hits.first().map(|h| h.0.score) else {
        f.chain.push(match looked {
            0 => "searched: no settings file or script of it was found".into(),
            n => format!("searched: none of {n} settings files and scripts has a time that fits. It is probably built into the program"),
        });
        return;
    };
    let near = hits.iter().filter(|h| h.0.score >= best - 0.12).count();
    let (place, edit, tie) = hits[0].clone();
    if best < 0.45 {
        f.chain.push(format!("searched: only weak matches for {what}, the best is {}", place.label));
        f.others = hits.into_iter().take(5).map(|h| h.0).collect();
        return;
    }
    f.chain.push(match tie {
        Tie::Read(n) => format!("traced: the program read {} {n} times", place.label),
        Tie::Named => "read: the program was started with this file, or has it open".into(),
        Tie::Near => "found: the file lies in a folder of this program. Nobody saw it read the file".into(),
    });
    f.chain.push(format!("matched: {}, and it was measured {what}", place.reason));
    let steady = f.cadence.is_some_and(|c| c.sure >= 0.7);
    f.confidence = match (near, tie) {
        (1, Tie::Read(_)) if best >= 0.85 && steady => Confidence::Certain,
        (1, _) if best >= 0.68 && steady => Confidence::Likely,
        _ => Confidence::Possible,
    };
    if near > 1 {
        f.chain.push(format!("{near} lines fit about equally well, so this is the best guess of them"));
    }
    if let Some(e) = &edit {
        let cut = if f.what == Some(What::Rewrite) { "of these writes" } else { "of these wakeups" };
        f.help = format!("Change {} to {} in that line. It then happens five times less often.", e.what.0, e.what.1);
        f.saving = Some(format!("about 80% {cut} (estimate)"));
    } else if place.spot == Spot::Script {
        f.help = "Make the script wait longer there, or let it react to a change instead of asking again and again.".into();
        f.saving = Some("five times the wait saves about 80% (estimate)".into());
    }
    f.edit = edit;
    f.place = Some(place);
    f.others = hits.into_iter().skip(1).take(5).map(|h| h.0).collect();
}

#[cfg(test)]
mod tests {
    use super::super::findings::tests::{beat, item, recording};
    use super::super::survey::Survey;
    use super::*;
    use crate::testutil::TempDir;

    fn timer(period: f64) -> Found {
        let mut i = item("Bar", 2);
        (i.cpu, i.wakes, i.beats) = (0.8, 400.0, vec![beat(period, 0.6)]);
        super::super::findings::find(&recording(vec![i]), &Survey::default(), None, false).remove(0)
    }

    #[test]
    fn a_rhythm_leads_to_the_line_and_a_slower_value() {
        let t = TempDir::new();
        let yaml = t.path().join("config.yaml");
        std::fs::write(&yaml, "height: 2000\nclock:\n  update_interval: 2000  # ms\n  tooltip: 1\n").unwrap();
        let other = t.path().join("theme.json");
        std::fs::write(&other, "{ \"fade_ms\": 200, \"poll_seconds\": 30 }").unwrap();
        let mut f = timer(2.0);
        let hits = |tie| match_lines(&vec![(yaml.clone(), tie), (other.clone(), tie)], 2.0, 0.01);
        judge(&mut f, hits(Tie::Near), 2);
        let p = f.place.clone().unwrap();
        assert_eq!((p.line, p.excerpt.as_str(), f.confidence), (Some(3), "update_interval: 2000  # ms", Confidence::Likely));
        let e = f.edit.clone().unwrap();
        assert_eq!((e.new.as_str(), e.what.0.as_str(), e.what.1.as_str()), ("  update_interval: 10000  # ms", "2000", "10000"));
        // Seen being read, it is certain.
        judge(&mut f, hits(Tie::Read(3)), 2);
        assert_eq!(f.confidence, Confidence::Certain);
        // Two lines that fit are one guess too many.
        std::fs::write(&other, "{ \"poll_interval_ms\": 2000 }").unwrap();
        judge(&mut f, hits(Tie::Read(3)), 2);
        assert_eq!((f.confidence, f.others.len()), (Confidence::Possible, 1));
        // Nothing fits: it says so, and names no line.
        let mut f = timer(7.0);
        judge(&mut f, match_lines(&vec![(yaml, Tie::Read(1))], 7.0, 0.01), 1);
        assert!(f.place.is_none() && f.chain.last().unwrap().contains("built into the program"));
    }

    #[test]
    fn a_script_leads_to_its_loop() {
        let t = TempDir::new();
        let ps = t.path().join("watch.ps1");
        std::fs::write(&ps, "$a = 1\nwhile ($true) {\n  Get-Date\n  Start-Sleep -Milliseconds 500\n}\n").unwrap();
        let mut f = timer(0.512);
        judge(&mut f, match_lines(&vec![(ps.clone(), Tie::Named)], 0.512, 0.002), 1);
        let p = f.place.unwrap();
        assert!(
            p.spot == Spot::Script
                && p.line == Some(4)
                && p.reason.contains("line 2")
                && p.excerpt == "while ($true) { … Start-Sleep -Milliseconds 500",
            "{p:?}"
        );
        let line = format!("powershell.exe -File \"{}\" -x --config={}", ps.display(), t.path().join("none.toml").display());
        assert_eq!(on_command_line(&line, r"C:\x\powershell.exe"), [ps]);
    }

    #[test]
    fn slower_values_keep_their_form() {
        let one = |line: &str, period: f64| {
            let t = configs::timings(line, "toml").remove(0);
            slower(&t, line, period).map(|x| x.1)
        };
        assert_eq!(one("every = \"2s\" # x", 2.0).as_deref(), Some("every = \"10s\" # x"));
        assert_eq!(one("poll = 0.5", 0.5).as_deref(), Some("poll = 2.5"));
        assert_eq!(one("max_fps = 60", 1.0 / 60.0).as_deref(), Some("max_fps = 12"));
        assert_eq!(one("max_fps = 144", 1.0 / 144.0), None, "28.8 pictures a second is no whole number");
    }

    /// The deep trace, with a made-up recording of a real program: it must end at the source line.
    #[test]
    fn callers_lead_to_the_line_of_the_source() {
        let t = TempDir::new();
        let Some(exe) = crate::win::dotnet::tests::build(&t, false) else { return };
        let mut i = item("feed", 40);
        (i.cpu, i.cpu_peak, i.thread_top) = (3.0, 5.0, (99.0, 41));
        let mut trace = super::super::trace::tests::traced();
        let p = trace.list.iter_mut().find(|p| p.pid == 40).unwrap();
        for m in p.hot.iter_mut().filter_map(|h| h.0.method.is_some().then_some(&mut h.0)) {
            m.module = exe.display().to_string();
        }
        p.hot.retain(|h| h.0.method.is_some());
        let mut list = super::super::findings::find(&recording(vec![i]), &Survey::default(), Some(&trace), false);
        let mut trail = Trail::new(None);
        list.iter_mut().for_each(|f| trail.follow(f, Some(&trace)));
        let busy = list.iter().find(|f| f.kind == Kind::Busy).unwrap();
        let at = busy.place.as_ref().unwrap();
        assert_eq!(
            (at.line, at.excerpt.as_str(), busy.confidence),
            (Some(7), "for (int i = 0; i < n; i++)", Confidence::Certain),
            "{busy:?}"
        );
        // The key it asks for all the time. Its file is not there, so nobody can say it did not change.
        let polls: Vec<&Found> = list.iter().filter(|f| f.kind == Kind::Polling).collect();
        assert_eq!(polls.len(), 1);
        assert!(polls[0].title.contains("feed asks for Speed") && polls[0].cadence.is_some(), "{:?}", polls[0]);
    }

    /// The whole way with a real program: built here, watched by thread, and named by its debug info.
    #[test]
    fn a_thread_leads_to_a_function() {
        let t = TempDir::new();
        let Some(exe) = crate::win::symbols::tests::build_rust(&t) else { return };
        let mut c = std::process::Command::new(&exe).arg("loop").stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(700));
        let tid = crate::win::procs::list(true).into_iter().find(|p| p.pid == c.id()).unwrap().threads[0].id;
        let mut f = timer(0.3);
        (f.pid, f.exe, f.thread, f.cadence) = (c.id(), exe.display().to_string(), Some(tid), None);
        Trail::new(None).follow(&mut f, None);
        let _ = c.kill();
        let _ = c.wait();
        assert!(f.chain.last().unwrap().contains("the thread began in feeder.exe"), "{:?}", f.chain);
    }
}
