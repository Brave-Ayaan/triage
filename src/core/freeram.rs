//! Freeing memory the honest way: the user picks apps, each is asked to close, and what that gave is
//! measured. Nothing is forced, and nothing empties caches or working sets.

use super::detective::essential;
use super::prelude::{file_name, game_folder};
use super::sampler::{self, AppRow, Ram};
use crate::win::procs::{self, Proc};
use crate::win::{close, detail, security};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

/// How long an app may take before Triage says that it is still there.
pub const PATIENCE: u64 = 10_000;
/// Windows gives memory back a moment after a process is gone.
const SETTLE: u64 = 1_500;
/// Smaller apps give too little back to be worth a question.
const LEAST: u64 = 30 << 20;
const MOST: usize = 25;

type Id = (u32, i64);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Window {
    /// Nothing to ask, so it can only be ended.
    #[default]
    None,
    /// A Store app. Its window belongs to Windows.
    Store,
    Own,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub procs: Vec<Id>,
    pub mem: u64,
    pub window: Window,
    /// Whether it has a file open that looks like a document. `None` when Windows does not allow a look.
    pub document: Option<bool>,
    /// Unix time when Triage last saw it in front.
    pub used: Option<i64>,
}

/// What Triage runs in: itself, whoever started it, and the window it is shown in.
fn own_chain(all: &[Proc], me: u32, shown_in: &[u32]) -> HashSet<u32> {
    let mut out: HashSet<u32> = shown_in.iter().copied().filter(|p| *p != 0).collect();
    let mut at = all.iter().find(|p| p.pid == me);
    out.insert(me);
    // A parent that is younger than its child is someone else with the same number.
    while let Some(p) = at {
        at = all.iter().find(|x| x.pid == p.parent && x.created <= p.created && !out.contains(&x.pid));
        out.extend(at.map(|x| x.pid));
    }
    out
}

fn folder(path: &str) -> String {
    path.rsplit_once('\\').map_or(String::new(), |p| p.0.to_lowercase())
}

/// Windows' own parts. Windows' shared web view belongs to other apps, which would break without it.
fn windows_own(name: &str, exe: &str, path: &str) -> bool {
    let p = path.to_lowercase();
    let windows = super::paths::env_dir("SystemRoot").display().to_string().to_lowercase() + "\\";
    path.is_empty()
        || sampler::part_of_windows(name)
        || essential(exe, path)
        || p.starts_with(&windows)
        || p.contains(r"\windowsapps\microsoftwindows.")
        || p.contains(r"\windows defender")
        || file_name(&p) == "msedgewebview2.exe"
}

/// The apps that may be offered, with the memory they use now. `mine` tells whether a process belongs
/// to this user and Windows can do without it.
fn pick(apps: &[AppRow], all: &[Proc], chain: &HashSet<u32>, mine: &dyn Fn(u32) -> bool) -> Vec<Item> {
    let now: HashMap<Id, u64> = all.iter().map(|p| ((p.pid, p.created), p.mem)).collect();
    let rows = || apps.iter().flat_map(|a| &a.procs);
    // Terminals bring helpers of their own in the same folder.
    let homes: HashSet<String> = rows().filter(|p| chain.contains(&p.pid) && !p.path.is_empty()).map(|p| folder(&p.path)).collect();
    let mut out = Vec::new();
    for a in apps {
        let bad =
            |p: &sampler::ProcRow| chain.contains(&p.pid) || homes.contains(&folder(&p.path)) || windows_own(&a.name, &p.exe, &p.path);
        if a.procs.iter().any(bad) {
            continue;
        }
        // Programs that only share a name, such as two built from the same kit, are closed one by one.
        let mut homes: BTreeMap<String, Vec<&sampler::ProcRow>> = BTreeMap::new();
        a.procs.iter().for_each(|p| homes.entry(folder(&p.path)).or_default().push(p));
        for group in homes.into_values() {
            let list: Vec<(Id, u64)> =
                group.iter().map(|p| (p.pid, p.created)).filter_map(|id| Some((id, *now.get(&id)?))).filter(|p| mine(p.0.0)).collect();
            let mem = list.iter().map(|p| p.1).sum();
            if mem >= LEAST {
                let procs = list.into_iter().map(|p| p.0).collect();
                let path = group.iter().find(|p| p.path == a.path).unwrap_or(&group[0]).path.clone();
                out.push(Item { name: a.name.clone(), path, procs, mem, ..Default::default() });
            }
        }
    }
    out.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.name.cmp(&b.name)));
    out.truncate(MOST);
    out
}

/// A file people work on, and not one that came with a program.
fn is_document(path: &str, program: &str) -> bool {
    const KINDS: [&str; 34] = [
        "doc", "docx", "docm", "xls", "xlsx", "xlsm", "ppt", "pptx", "pptm", "odt", "ods", "odp", "rtf", "txt", "md", "csv", "pdf", "one",
        "vsdx", "pub", "psd", "xcf", "kra", "ai", "indd", "svg", "blend", "dwg", "prproj", "aep", "flp", "als", "aup3", "ipynb",
    ];
    let p = path.to_lowercase();
    let kind = file_name(&p).rsplit_once('.').is_some_and(|x| KINDS.contains(&x.1));
    kind && !p.starts_with(&(folder(program) + "\\"))
        && ![r"\appdata\", r"\programdata\", r"\program files", r"\windows\"].iter().any(|x| p.contains(x))
}

/// Everything the window shows. Takes up to a second, because some programs answer slowly.
/// `front` is the process in front when the user asked: the terminal.
pub fn list(apps: &[AppRow], used: &HashMap<String, i64>, front: u32) -> Vec<Item> {
    let me = std::process::id();
    let user = security::user(me);
    let mine = |pid| user.is_some() && security::user(pid) == user && !detail::critical(pid);
    let all = procs::list(false);
    let mut out = pick(apps, &all, &own_chain(&all, me, &[front, close::console_owner()]), &mine);
    let seen = close::look();
    std::thread::scope(|s| {
        for i in &mut out {
            let windowed: Vec<u32> = i.procs.iter().map(|p| p.0).filter(|p| seen.windows.contains_key(p)).collect();
            i.window = match () {
                _ if !windowed.is_empty() => Window::Own,
                _ if i.procs.iter().any(|p| seen.store.contains(&p.0)) => Window::Store,
                _ => Window::None,
            };
            i.used = used.get(&i.name).copied();
            // The protection of some games takes offence at a look inside.
            if game_folder(&i.path) {
                continue;
            }
            s.spawn(move || {
                let first = i.procs.first().map(|p| p.0);
                let look = |p| detail::files(p, Duration::ZERO).map(|f| f.iter().any(|f| is_document(&f.path, &i.path)));
                let found: Vec<Option<bool>> = windowed.into_iter().chain(first.filter(|_| i.window != Window::Own)).map(look).collect();
                i.document =
                    if found.contains(&Some(true)) { Some(true) } else { found.into_iter().collect::<Option<Vec<_>>>().map(|_| false) };
            });
        }
    });
    out
}

/// The parts of the PC that closing touches, so tests can bring their own.
pub trait Desk {
    /// Asks the windows of a process to close. How many it asked, or why not.
    fn ask(&self, p: Id) -> Result<u32, String>;
    /// Every process that runs, and whether it has a window.
    fn running(&self) -> HashMap<Id, bool>;
    fn ram(&self) -> Ram;
    fn wait(&self, ms: u64);
}

pub struct RealDesk;
impl Desk for RealDesk {
    fn ask(&self, p: Id) -> Result<u32, String> {
        close::ask(p.0, p.1)
    }
    fn running(&self) -> HashMap<Id, bool> {
        let seen = close::look();
        procs::list(false).iter().map(|p| ((p.pid, p.created), seen.windows.contains_key(&p.pid))).collect()
    }
    fn ram(&self) -> Ram {
        sampler::ram()
    }
    fn wait(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// What became of an app, by its place in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Closed(usize, Ram),
    /// It is still there, and why.
    Stays(usize, String),
    /// Memory some time after the last one closed.
    Settled(Ram),
}

/// Asks the apps to close and watches them until all are gone or `tell` returns false. It never ends
/// one. With `ask` off it only watches, for apps the user ends.
pub fn close_all(d: &dyn Desk, apps: &[(usize, Vec<Id>)], ask: bool, tell: &mut dyn FnMut(Option<Step>) -> bool) {
    let mut left: Vec<&(usize, Vec<Id>)> = apps.iter().collect();
    let mut waiting = HashSet::new();
    for (i, procs) in apps.iter().filter(|_| ask) {
        let answers: Vec<_> = procs.iter().map(|p| d.ask(*p)).collect();
        if answers.iter().any(|a| matches!(a, Ok(n) if *n > 0)) {
            waiting.insert(*i);
            continue;
        }
        // One that closed by itself meanwhile is noticed below.
        let why = answers.into_iter().find_map(Result::err).unwrap_or("it has no window any more, so it cannot be asked".into());
        if !tell(Some(Step::Stays(*i, why))) {
            return;
        }
    }
    let (mut time, mut settle) = (0, None);
    while !left.is_empty() || settle.is_some() {
        let step = if time < PATIENCE { 250 } else { 1000 };
        d.wait(step);
        time += step;
        // The window may be closed by now.
        if !tell(None) {
            return;
        }
        let running = d.running();
        let (stay, gone): (Vec<_>, Vec<_>) = left.into_iter().partition(|a| a.1.iter().any(|p| running.contains_key(p)));
        left = stay;
        for a in gone {
            waiting.remove(&a.0);
            settle = Some(time + SETTLE);
            if !tell(Some(Step::Closed(a.0, d.ram()))) {
                return;
            }
        }
        if time >= PATIENCE {
            for a in left.iter().filter(|a| waiting.remove(&a.0)) {
                let window = a.1.iter().any(|p| running.get(p) == Some(&true));
                let why = if window {
                    "still open after 10 s. It may be asking you to save, so look at its window"
                } else {
                    "it closed its window, but runs on in the background"
                };
                if !tell(Some(Step::Stays(a.0, why.into()))) {
                    return;
                }
            }
        }
        if settle.is_some_and(|t| time >= t) {
            settle = None;
            if !tell(Some(Step::Settled(d.ram()))) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sampler::{ProcRow, group};
    use std::cell::{Cell, RefCell};

    fn proc(pid: u32, parent: u32, mb: u64) -> Proc {
        Proc { pid, parent, created: pid as i64, mem: mb << 20, ..Default::default() }
    }

    #[test]
    fn only_apps_of_the_user_are_offered() {
        let windows = std::env::var("SystemRoot").unwrap();
        let list = [
            (1, 0, "Editor", r"C:\Apps\Editor\editor.exe".to_string(), 900),
            (2, 1, "Editor", r"C:\Apps\Editor\editor.exe".into(), 100),
            (3, 0, "Terminal", r"C:\Apps\Term\term.exe".into(), 500),
            (4, 3, "Shell", r"C:\Apps\Shell\shell.exe".into(), 500),
            (5, 4, "Triage", r"C:\Apps\Triage\triage.exe".into(), 500),
            (6, 0, "Terminal helper", r"C:\Apps\Term\console.exe".into(), 500),
            (7, 0, "Windows Explorer", format!(r"{windows}\explorer.exe"), 500),
            (8, 0, "Protected", String::new(), 500),
            (9, 0, "Somebody's", r"C:\Apps\Other\other.exe".into(), 500),
            (10, 0, "Small", r"C:\Apps\Small\small.exe".into(), 5),
            (11, 0, "Host", r"C:\Apps\Host\host.exe".into(), 500),
            (12, 0, "Web view", r"C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe".into(), 500),
            (13, 0, "Chat", r"C:\Apps\Chat\chat.exe".into(), 2000),
        ];
        let all: Vec<Proc> = list.iter().map(|x| proc(x.0, x.1, x.4)).collect();
        let mut rows: Vec<ProcRow> = list
            .iter()
            .map(|x| ProcRow {
                pid: x.0,
                created: x.0 as i64,
                app: x.2.into(),
                path: x.3.clone(),
                exe: file_name(&x.3).into(),
                ..Default::default()
            })
            .collect();
        // This one is gone, and its number belongs to another program now.
        rows.push(ProcRow { created: 77, ..rows[12].clone() });
        rows.last_mut().unwrap().app = "Gone".into();
        let chain = own_chain(&all, 5, &[11, 0]);
        assert_eq!(chain, HashSet::from([5, 4, 3, 11]));
        let got = pick(&group(&rows), &all, &chain, &|p| p != 9);
        let names: Vec<_> = got.iter().map(|i| (i.name.as_str(), i.mem >> 20, i.procs.len())).collect();
        assert_eq!(names, [("Chat", 2000, 1), ("Editor", 1000, 2)]);
    }

    #[test]
    fn documents_are_told_from_program_files() {
        let app = r"C:\Apps\Editor\editor.exe";
        assert!(is_document(r"D:\Work\Plan.DOCX", app));
        for p in [r"C:\Apps\Editor\help.pdf", r"C:\Users\me\AppData\Local\x\log.txt", r"D:\Work\photo.jpg", r"D:\Work\pdf"] {
            assert!(!is_document(p, app), "{p}");
        }
    }

    /// App 1 closes after a second, 2 refuses, 3 runs on without its window, 4 closes after 12 seconds.
    #[derive(Default)]
    struct Fake {
        time: Cell<u64>,
        asked: RefCell<Vec<u32>>,
    }
    impl Desk for Fake {
        fn ask(&self, p: Id) -> Result<u32, String> {
            self.asked.borrow_mut().push(p.0);
            if p.0 == 2 { Err("no".into()) } else { Ok(1) }
        }
        fn running(&self) -> HashMap<Id, bool> {
            let t = self.time.get();
            let ends = [(1, 1000), (2, 20_000), (3, 20_000), (4, 12_000)];
            ends.into_iter().filter(|e| t < e.1).map(|e| ((e.0, 0), e.0 != 3)).collect()
        }
        fn ram(&self) -> Ram {
            Ram { used: 100 - self.running().len() as u64, cache: 0, total: 200 }
        }
        fn wait(&self, ms: u64) {
            self.time.set(self.time.get() + ms);
        }
    }

    #[test]
    fn slow_apps_are_named_and_never_ended() {
        let d = Fake::default();
        let apps: Vec<_> = (0..4).map(|i| (i, vec![(i as u32 + 1, 0)])).collect();
        let mut got = Vec::new();
        close_all(&d, &apps, true, &mut |s| {
            got.extend(s.map(|s| (d.time.get(), s)));
            true
        });
        let short: Vec<(u64, String)> = got.iter().map(|(t, s)| (*t, format!("{s:?}").chars().take(8).collect())).collect();
        let want = [
            (0, "Stays(1,"),
            (1000, "Closed(0"),
            (2500, "Settled("),
            (10_000, "Stays(2,"),
            (10_000, "Stays(3,"),
            (12_000, "Closed(3"),
            (14_000, "Settled("),
            (20_000, "Closed(1"),
            (20_000, "Closed(2"),
            (22_000, "Settled("),
        ];
        assert_eq!(short, want.map(|w| (w.0, w.1.to_string())));
        assert!(
            matches!(&got[3].1, Step::Stays(_, s) if s.contains("background"))
                && matches!(&got[4].1, Step::Stays(_, s) if s.contains("save"))
        );
        // Each window is asked once, and without a listener the watch ends at once.
        assert_eq!(*d.asked.borrow(), [1, 2, 3, 4]);
        let d = Fake::default();
        close_all(&d, &apps, false, &mut |_| false);
        assert!(d.asked.borrow().is_empty() && d.time.get() == 250);
    }

    /// The whole way with a real window of a program this test started.
    #[test]
    fn a_real_program_closes() {
        let p = close::tests::start(false);
        let mut got = Vec::new();
        close_all(&RealDesk, &[(7, vec![(p.0.id(), p.1)])], true, &mut |s| {
            got.extend(s);
            true
        });
        assert!(matches!(got[..], [Step::Closed(7, a), Step::Settled(b)] if a.used > 0 && b.total > b.used), "{got:?}");
    }

    /// Only looks. Prints how long the list takes on this PC, and no names.
    #[test]
    #[ignore = "a measurement"]
    fn list_time() {
        let mut s = sampler::Sampler::new(false);
        let apps = group(&s.sample(false).procs);
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let v = list(&apps, &HashMap::new(), 0);
            let n = |f: &dyn Fn(&Item) -> bool| v.iter().filter(|i| f(i)).count();
            println!(
                "{} apps in {:?}: {} with a window, {} Store, {} with a document, {} n/a",
                v.len(),
                t.elapsed(),
                n(&|i| i.window == Window::Own),
                n(&|i| i.window == Window::Store),
                n(&|i| i.document == Some(true)),
                n(&|i| i.document.is_none())
            );
        }
        let t = std::time::Instant::now();
        RealDesk.running();
        println!("one look at what still runs: {:?}", t.elapsed());
    }
}
