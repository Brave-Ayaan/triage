//! From the recording to a ranked list of what wastes work. Every rule is about what a program does,
//! none about which program it is.

use super::Confidence;
use super::cadence::{self, Cadence};
use super::survey::Survey;
use super::trace::{Traced, Use};
use super::watch::{Item, Recording, Rewrite, Seen, What};
use crate::core::fmt::{count, dec, thousands};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const MB: f32 = 1_048_576.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Timer,
    Busy,
    Background,
    Wakes,
    Hidden,
    Rewrite,
    Leak,
    Swarm,
    Starts,
    Polling,
    Task,
    Resolution,
    Drivers,
    Paging,
    Awake,
}

/// What it costs. Everything is measured, except the watts, which are an estimate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    /// Percent of the whole processor.
    pub cpu: f32,
    /// A minute.
    pub wakes: f32,
    /// MB an hour.
    pub disk: f32,
    pub net: Option<f32>,
    pub growth: f32,
    pub gpu: f32,
    /// Programs started, a minute.
    pub starts: f32,
    pub watts: Option<f32>,
}

impl Cost {
    /// The numbers that say something, the most telling first.
    pub fn words(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.cpu >= 0.05 {
            v.push(format!("{}% CPU", dec(self.cpu as f64, if self.cpu < 10.0 { 1 } else { 0 })));
        }
        if let Some(w) = self.watts.filter(|w| *w >= 0.05) {
            v.push(format!("≈{} W", dec(w as f64, 1)));
        }
        if self.starts > 0.0 {
            v.push(format!("{} starts/min", dec(self.starts as f64, 0)));
        }
        if self.gpu >= 0.5 {
            v.push(format!("{}% GPU", dec(self.gpu as f64, 0)));
        }
        if self.growth >= 1.0 {
            v.push(format!("+{} MB an hour", dec(self.growth as f64, 0)));
        }
        if self.wakes >= 30.0 {
            v.push(format!("{} wakeups/min", thousands(self.wakes as u64)));
        }
        if self.disk >= 20.0 {
            v.push(match self.disk {
                d if d >= 1000.0 => format!("{} GB/h on the drive", dec(d as f64 / 1024.0, 1)),
                d => format!("{} MB/h on the drive", dec(d as f64, 0)),
            });
        }
        if let Some(n) = self.net.filter(|n| *n >= 5.0) {
            // Without the trace this is everything besides files that a program with a connection did.
            v.push(format!("≈{} MB/h network", dec(n as f64, 0)));
        }
        v
    }
}

/// The exact spot a finding leads to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spot {
    Config,
    Script,
    Function,
    Task,
    File,
    Thread,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub spot: Spot,
    /// "~\.config\bar\config.yaml, line 32" or "feed.exe!Refresh".
    pub label: String,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
    /// The line itself. Only shown, and left out of reports unless the user wants it.
    pub excerpt: String,
    /// Why it was chosen, such as "`update_interval: 2000` is 2 s".
    pub reason: String,
    pub score: f32,
}

/// A new value for one line of a settings file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub file: PathBuf,
    pub line: u32,
    pub old: String,
    pub new: String,
    /// "2000 → 10000"
    pub what: (String, String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub kind: Kind,
    pub app: String,
    /// The process to look at more closely. 0 for the PC as a whole.
    pub pid: u32,
    pub exe: String,
    pub title: String,
    pub place: Option<Place>,
    /// Other spots that would explain it, best first.
    pub others: Vec<Place>,
    pub cost: Cost,
    pub cadence: Option<Cadence>,
    pub what: Option<What>,
    pub thread: Option<u32>,
    pub explain: String,
    /// What was measured, and how it led to the spot.
    pub chain: Vec<String>,
    pub confidence: Confidence,
    pub help: String,
    pub saving: Option<String>,
    pub edit: Option<Edit>,
    /// The scheduled task it is about.
    pub task: Option<String>,
    /// For the order in the list.
    pub score: f32,
}

impl Found {
    fn new(kind: Kind, app: &str, title: String) -> Self {
        Found {
            kind,
            app: app.into(),
            pid: 0,
            exe: String::new(),
            title,
            place: None,
            others: vec![],
            cost: Cost::default(),
            cadence: None,
            what: None,
            thread: None,
            explain: String::new(),
            chain: vec![],
            confidence: Confidence::Certain,
            help: String::new(),
            saving: None,
            edit: None,
            task: None,
            score: 0.0,
        }
    }
}

/// The processes of one program.
pub struct Group<'a> {
    pub name: String,
    pub items: Vec<&'a Item>,
}

/// Processes by program. Services that share Windows' host process are told apart by their names.
pub fn groups(r: &Recording) -> Vec<Group<'_>> {
    let mut by: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in &r.items {
        let name = match i.services.first() {
            Some(s) if i.exe.eq_ignore_ascii_case("svchost.exe") => format!("{s} (Windows service)"),
            _ if i.app == "Windows" => format!("{} (Windows)", i.exe.trim_end_matches(".exe")),
            _ => i.app.clone(),
        };
        by.entry(name).or_default().push(i);
    }
    let mut v: Vec<Group> = by.into_iter().map(|(name, items)| Group { name, items }).collect();
    v.iter_mut().for_each(|g| g.items.sort_by(|a, b| b.cost().total_cmp(&a.cost())));
    v.sort_by(|a, b| b.cost().total_cmp(&a.cost()));
    v
}

impl Group<'_> {
    fn cost(&self) -> f32 {
        self.items.iter().map(|i| i.cost()).sum()
    }
    fn sum(&self) -> Cost {
        let s = |f: &dyn Fn(&Item) -> f32| self.items.iter().map(|i| f(i)).sum::<f32>();
        let has = |f: &dyn Fn(&Item) -> Option<f32>| self.items.iter().filter_map(|i| f(i)).reduce(|a, b| a + b);
        Cost {
            cpu: s(&|i| i.cpu),
            wakes: s(&|i| i.wakes),
            disk: s(&|i| i.read + i.write) * 3600.0 / MB,
            net: has(&|i| i.net).map(|n| n * 3600.0 / MB),
            growth: 0.0,
            gpu: s(&|i| i.gpu),
            starts: 0.0,
            watts: has(&|i| i.watts),
        }
    }
    fn background(&self) -> bool {
        self.items.iter().all(|i| i.background())
    }
    /// Browsers and others draw in a process that never has a window, so all of them count.
    fn unseen(&self) -> bool {
        self.items.iter().all(|i| matches!(i.seen, Seen::Hidden | Seen::Minimised))
    }
}

/// No path means that Windows keeps the process to itself.
pub fn part_of_windows(path: &str) -> bool {
    path.is_empty() || crate::core::delete::inside(std::path::Path::new(path), &crate::core::paths::env_dir("SystemRoot"))
}

fn seen(s: Seen) -> &'static str {
    match s {
        Seen::Hidden => "it has no visible window",
        Seen::Minimised => "its windows are minimised",
        Seen::Background => "another window was in use",
        Seen::Foreground => "its window was in use",
    }
}

/// Everything worth telling, the most expensive first. `asked` is true when the user chose one app:
/// then small things count too, and being in use is no excuse.
pub fn find(r: &Recording, s: &Survey, t: Option<&Traced>, asked: bool) -> Vec<Found> {
    let mut out = Vec::new();
    let (cpu, wakes) = if asked { (0.01, 20.0) } else { (0.1, 600.0) };
    for g in groups(r) {
        let top = g.items[0];
        let quiet = g.background();
        let cost = g.sum();
        let first = out.len();
        if quiet || asked {
            out.extend(activity(&g, &cost, cpu, wakes, r.seconds));
        }
        // Many small ones together say more than "it wakes often".
        if quiet
            && g.items.iter().filter(|i| i.wakes >= 10.0).count() >= 8
            && out[first..].iter().all(|f| f.kind == Kind::Wakes)
            && cost.wakes >= wakes
        {
            out.truncate(first);
            out.push(swarm(&g, cost));
        }
        let draws_much = |i: &&&Item| i.gpu >= 1.0 || i.pictures >= 5.0;
        // The program that puts all windows together has no window of its own.
        let draws = !["dwm.exe", "csrss.exe", "system"].contains(&top.exe.to_lowercase().as_str());
        if quiet
            && draws
            && g.unseen()
            && let Some(i) = g.items.iter().find(draws_much)
        {
            let mut f = Found::new(Kind::Hidden, &g.name, format!("{} uses the graphics chip although nobody sees it", g.name));
            (f.pid, f.exe) = (i.pid, i.path.clone());
            f.cost = Cost { gpu: i.gpu, watts: i.watts, cpu: i.cpu, ..Default::default() };
            f.explain = "It draws, or plays a video, while no window of it can be seen. Unless it records or calculates something on purpose, that work is for nobody.".into();
            f.chain =
                vec![format!("measured: {}% of the graphics chip on average", dec(i.gpu as f64, 1)), format!("measured: {}", seen(i.seen))];
            f.confidence = Confidence::Possible;
            if i.pictures >= 1.0 {
                f.chain.push(format!("traced: it finished {} pictures a second", dec(i.pictures as f64, 0)));
                f.confidence = Confidence::Likely;
            }
            f.help = "Look for a switch such as \"pause when minimised\" or \"hardware acceleration\" in its settings, or close it.".into();
            f.score = i.gpu / 5.0 + i.pictures / 200.0;
            out.push(f);
        }
        for i in &g.items {
            let Some(w) = i.rewrites.iter().max_by_key(|w| w.times).filter(|w| w.times >= 4) else { continue };
            out.push(rewrite(&g, i, w, r.seconds));
        }
        if let Some(i) = g.items.iter().filter(|i| i.growth != (0.0, 0.0, 0.0)).max_by(|a, b| a.growth.0.total_cmp(&b.growth.0)) {
            out.extend(leak(&g, i, r.seconds));
        }
    }
    for (pid, what, times, cadence) in &r.starts {
        let who = r.items.iter().find(|i| i.pid == *pid);
        let app = who.map_or("A program", |i| i.app.as_str());
        let mut f = Found::new(Kind::Starts, app, format!("{app} starts {what} again and again"));
        f.pid = *pid;
        f.exe = who.map(|i| i.path.clone()).unwrap_or_default();
        let spent: f32 = r.items.iter().filter(|i| i.parent == *pid && i.exe == *what).map(|i| i.cpu).sum();
        f.cost = Cost { cpu: spent, starts: *times as f32 * 60.0 / r.seconds, ..Default::default() };
        f.explain = "Starting a program costs far more than a small job inside one that runs already. Often it is a script or a status bar that asks another tool for one number.".into();
        f.chain = vec![format!("measured: {} of {what} in {} s", count(*times as u64, "start"), r.seconds as u32)];
        if let Some(c) = cadence {
            f.chain.push(format!("measured: a new one {}", c.text()));
        }
        (f.cadence, f.what) = (*cadence, Some(What::Start));
        f.help = "Make it ask less often, or not at all, in the settings of the program that starts it.".into();
        // A start costs about 20 ms of one core, most of it too short to be seen in any list.
        f.score = spent.max(f.cost.starts / 60.0 * 0.02 * 100.0 / r.total.cores.max(1) as f32);
        out.push(f);
    }
    out.extend(t.into_iter().flat_map(|t| polls(r, t, asked)));
    if !asked {
        out.extend(system(r, s, t));
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// Files and registry values that are asked for again and again, although nothing changed.
fn polls(r: &Recording, t: &Traced, asked: bool) -> Vec<Found> {
    let minute = 60.0 / t.seconds.max(1.0);
    // Whole looks at the file. A big one that is read once arrives in many parts.
    let looks = |u: &Use, size: u64| u.opens.max((u.read_bytes / size.max(1)).min(u.reads as u64) as u32);
    let unchanged = |u: &Use| {
        let m = std::fs::metadata(&u.name).ok()?;
        (crate::win::unix(m.modified().ok()?) < r.began).then(|| looks(u, m.len()))
    };
    let written: std::collections::HashSet<&str> =
        t.list.iter().flat_map(|p| &p.keys).filter(|k| k.writes > 0).map(|k| k.name.as_str()).collect();
    let mut out = Vec::new();
    for p in &t.list {
        let Some(i) = r.items.iter().find(|i| i.pid == p.pid).filter(|i| asked || !part_of_windows(&i.path)) else { continue };
        let often = |n: u32| n as f32 * minute >= 20.0;
        let quiet = |u: &&Use| u.writes == 0 && often(u.opens.max(u.reads));
        let files = p.files.iter().filter(quiet).filter_map(|u| Some((u, unchanged(u)?)));
        let file = files.filter(|x| often(x.1)).max_by_key(|x| x.1);
        let keys = p.keys.iter().filter(quiet).filter(|u| !written.contains(u.name.as_str()));
        let key = keys.map(|u| (u, u.opens.max(u.reads))).max_by_key(|x| x.1);
        for ((u, n), registry) in [(file, false), (key, true)].into_iter().filter_map(|(u, r)| Some((u?, r))) {
            let short = u.name.rsplit('\\').next().unwrap_or(&u.name);
            let mut f = Found::new(
                Kind::Polling,
                &i.app,
                format!("{} asks for {short} {} times a minute", i.app, dec((n as f32 * minute) as f64, 0)),
            );
            (f.pid, f.exe) = (i.pid, i.path.clone());
            f.cost = Cost { disk: u.read_bytes as f32 * minute * 60.0 / MB, ..Default::default() };
            f.place = Some(Place {
                spot: Spot::File,
                label: u.name.clone(),
                file: (!registry).then(|| u.name.clone().into()),
                line: None,
                excerpt: String::new(),
                reason: format!("asked for {n} times"),
                score: 1.0,
            });
            let times: Vec<f64> = u.times.iter().map(|x| *x as f64).collect();
            f.cadence = cadence::find(&cadence::onsets(&times, 0.05), 0.02);
            f.what = Some(if registry { What::Registry } else { What::Files });
            f.chain = vec![format!(
                "traced: opened {} and read {} in {} s",
                count(u.opens as u64, "time"),
                count(u.reads as u64, "time"),
                t.seconds as u32
            )];
            f.chain.extend(f.cadence.map(|c| format!("traced: {}", c.text())));
            f.chain.push(if registry {
                "traced: nobody was seen writing there meanwhile".into()
            } else {
                "read: the file did not change meanwhile".into()
            });
            f.explain = "It asks again and again for something that stays the same. Windows can tell a program when a file or a key changes, which costs nothing while it waits.".into();
            f.help = "If its settings name how often it looks, choose a longer time. Otherwise only its makers can change it.".into();
            f.score = n as f32 * minute / 120_000.0 * 2.0;
            out.push(f);
        }
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    // A program with several processes often asks for the same thing in each of them.
    let mut once: Vec<(Found, u64)> = Vec::new();
    for f in out {
        let same = |x: &Found| x.app == f.app && x.place.as_ref().map(|p| &p.label) == f.place.as_ref().map(|p| &p.label);
        match once.iter_mut().find(|x| same(&x.0)) {
            Some((x, more)) => (x.score, x.cost.disk, *more) = (x.score + f.score, x.cost.disk + f.cost.disk, *more + 1),
            None => once.push((f, 0)),
        }
    }
    let told = |(mut f, more): (Found, u64)| {
        if more > 0 {
            f.chain.push(format!("traced: {} of the same program asked for it too, less often", count(more, "other process")));
        }
        f
    };
    let mut out: Vec<Found> = once.into_iter().map(told).collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate(if asked { 6 } else { 8 });
    out
}

/// Why a program is busy: a thread that never rests, a steady rhythm, or just work.
fn activity(g: &Group, cost: &Cost, least_cpu: f32, least_wakes: f32, seconds: f32) -> Vec<Found> {
    let top = g.items[0];
    if cost.cpu < least_cpu && cost.wakes < least_wakes {
        return vec![];
    }
    let mut chain = vec![format!(
        "measured for {} s: {}",
        seconds as u32,
        [format!("{}% of the processor", dec(cost.cpu as f64, 2)), format!("{} wakeups a minute", thousands(cost.wakes as u64))].join(", ")
    )];
    if g.items.len() > 1 {
        chain.push(format!("measured: process {} of {} does the most", top.pid, count(g.items.len() as u64, "process")));
    }
    let windows = part_of_windows(&top.path);
    if !windows {
        chain.push(format!("measured: {}", seen(top.seen)));
    }
    let held = g.items.iter().filter(|i| i.eco).count();
    chain.push(match held {
        0 => "measured: Windows does not hold it back to save power".into(),
        n if n == g.items.len() => "measured: Windows already holds it back to save power".into(),
        n => format!("measured: Windows holds back {n} of its {} processes to save power", g.items.len()),
    });
    if top.audio {
        chain.push("measured: it plays or records sound, which needs regular wakeups".into());
    }
    let score = g.cost();
    let base = |kind, title: String| {
        let mut f = Found::new(kind, &g.name, title);
        (f.pid, f.exe, f.cost, f.chain, f.score) = (top.pid, top.path.clone(), *cost, chain.clone(), score);
        f
    };
    const LEAVE: &str = "It belongs to Windows or a driver, which often works for other programs. There is nothing to change here.";
    if top.thread_top.0 >= 85.0 && top.present > 0.8 {
        let mut f = base(Kind::Busy, format!("One thread of {} never rests", g.name));
        f.thread = Some(top.thread_top.1);
        f.chain.push(format!("measured: thread {} kept one core {}% busy all the time", top.thread_top.1, dec(top.thread_top.0 as f64, 0)));
        f.confidence = Confidence::Likely;
        f.explain = "It uses a whole core without a pause. That is either a long calculation, or a loop that asks \"is it ready?\" as fast as it can instead of waiting. The processor cannot rest and stays warm.".into();
        f.help =
            "If it is not calculating something for you, restart the program. If it comes back, look for an update or tell its makers."
                .into();
        return vec![f];
    }
    // The rhythm that costs most counts. Fast ones without a clear beat say little.
    let mut beats: Vec<(&Item, &super::watch::Beat)> =
        g.items.iter().take(12).flat_map(|i| i.beats.iter().filter(|b| b.what != What::Rewrite).map(move |b| (*i, b))).collect();
    beats.sort_by(|a, b| (b.1.cpu + b.1.cadence.sure * 0.05).total_cmp(&(a.1.cpu + a.1.cadence.sure * 0.05)));
    let mut out = Vec::new();
    let mut periods: Vec<f64> = Vec::new();
    let mut told = 0.0;
    // Whether the rhythms are what the program works on. If not, they only get their own part.
    let main = beats.iter().map(|b| b.1.cpu).sum::<f32>() >= cost.cpu * 0.5 || cost.cpu < 1.0;
    for (i, b) in beats {
        if periods.iter().any(|p| (p - b.cadence.period).abs() < p * 0.02) || out.len() >= 3 {
            continue;
        }
        // Further rhythms only count when they cost something of their own.
        if !out.is_empty() && b.cpu < least_cpu {
            continue;
        }
        periods.push(b.cadence.period);
        told += b.cpu;
        let does = match b.what {
            What::WakeAndFiles => "wakes and reads or writes files",
            What::Files => "reads or writes files",
            What::Network => "talks to the network",
            _ => "wakes",
        };
        let mut f = base(Kind::Timer, format!("{} {does} {}", g.name, short(&b.cadence)));
        (f.pid, f.exe, f.cadence, f.what, f.thread) = (i.pid, i.path.clone(), Some(b.cadence), Some(b.what), b.thread);
        if !out.is_empty() || !main {
            f.cost = Cost { cpu: b.cpu, wakes: 60.0 / b.cadence.period as f32, ..Default::default() };
            f.score = b.cpu + 0.01;
        }
        f.chain.push(format!(
            "measured: {}{} {}, {} seen, {}% steady",
            match b.what {
                What::Files => "files",
                What::Network => "its connections",
                _ => "thread ",
            },
            b.thread.map(|t| t.to_string()).unwrap_or_default(),
            b.cadence.text(),
            count(b.cadence.beats as u64, "beat"),
            dec(b.cadence.sure as f64 * 100.0, 0)
        ));
        f.confidence = if b.cadence.sure >= 0.7 { Confidence::Likely } else { Confidence::Possible };
        f.explain = "A timer in it goes off again and again, also while nobody needs an answer. Each time a core has to wake up, which costs more than the little work it then does.".into();
        f.help = if windows { LEAVE } else { "Make it look less often, if its settings allow that." }.into();
        out.push(f);
    }
    if !out.is_empty() && (main || cost.cpu - told < 1.0) {
        return out;
    }
    if cost.cpu >= 1.0 {
        let quiet = g.background();
        let mut f = base(Kind::Background, format!("{} works hard{}", g.name, if quiet { " in the background" } else { "" }));
        f.thread = Some(top.thread_top.1).filter(|t| *t > 0);
        f.confidence = Confidence::Likely;
        f.explain = format!(
            "It used {}% of the whole processor{}. {}, so it is real work and not a timer.",
            dec(cost.cpu as f64, 1),
            if quiet { " while something else was in use" } else { "" },
            if out.is_empty() { "There is no steady rhythm in it" } else { "Its timers explain only a small part of that" }
        );
        f.help = if windows { LEAVE } else { "If you do not need it now, close it, or keep it from starting with Windows." }.into();
        out.push(f);
        return out;
    }
    if cost.wakes >= least_wakes.max(600.0) {
        let mut f = base(Kind::Wakes, format!("{} wakes the processor {} times a minute", g.name, thousands(cost.wakes as u64)));
        f.thread = Some(top.thread_top.1).filter(|t| *t > 0);
        f.confidence = Confidence::Likely;
        f.explain = "It does little each time, but it does it often. A core that is woken again and again never reaches its deepest rest, which costs battery and heat.".into();
        f.help = if windows { LEAVE } else { "Look in its settings for animations, live widgets or how often it updates." }.into();
        return vec![f];
    }
    vec![]
}

fn short(c: &Cadence) -> String {
    let t = c.text();
    t.split(" ±").next().unwrap_or(&t).to_string()
}

fn rewrite(g: &Group, i: &Item, w: &Rewrite, seconds: f32) -> Found {
    let name = w.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut f = Found::new(Kind::Rewrite, &g.name, format!("{} writes {name} again and again", g.name));
    (f.pid, f.exe) = (i.pid, i.path.clone());
    // A log grows at its end, so the program wrote much less than the whole file each time.
    let hour = (w.times as f32 * 3600.0 / seconds * w.size as f32).min(i.write * 3600.0) / MB;
    f.cost = Cost { disk: hour, ..Default::default() };
    f.cadence = i.beats.iter().find(|b| b.what == What::Rewrite).map(|b| b.cadence);
    f.what = Some(What::Rewrite);
    f.place = Some(Place {
        spot: Spot::File,
        label: w.path.display().to_string(),
        file: Some(w.path.clone()),
        line: None,
        excerpt: String::new(),
        reason: format!("changed {} times", w.times),
        score: 1.0,
    });
    f.chain = vec![
        format!("measured: the file changed {} times in {} s, and is {} big", w.times, seconds as u32, crate::core::fmt::size(w.size)),
        format!("likely: {} wrote it, because it lies in one of its folders and the program was writing", g.name),
    ];
    f.confidence = Confidence::Likely;
    f.explain = "Logs and state files that are saved all the time keep the drive from resting. The amount is an estimate: the whole file each time it changed, but never more than the program wrote.".into();
    f.help = "Look for a log level, or for how often it saves, in its settings.".into();
    f.score = (hour / 1500.0).min(3.0) + 0.05;
    f
}

fn leak(g: &Group, i: &Item, seconds: f32) -> Option<Found> {
    let (mem, handles, threads) = i.growth;
    let mut parts = Vec::new();
    let mb = mem as f32 / MB;
    if mem > 0.0 {
        parts.push(format!("memory by about {} MB an hour", dec(mb as f64, 0)));
    }
    if handles > 0.0 {
        parts.push(format!("open handles by about {} an hour", dec(handles, 0)));
    }
    if threads > 0.0 {
        parts.push(format!("threads by about {} an hour", dec(threads, 0)));
    }
    let what = match (mem > 0.0, handles > 0.0) {
        (true, _) => "memory",
        (_, true) => "handles",
        _ => "threads",
    };
    let mut f = Found::new(Kind::Leak, &g.name, format!("{} needs more {what} all the time", g.name));
    (f.pid, f.exe) = (i.pid, i.path.clone());
    f.cost = Cost { growth: mb, ..Default::default() };
    f.chain = vec![format!("measured: in every quarter of {} s it grew: {}", seconds as u32, parts.join(", "))];
    f.confidence = Confidence::Possible;
    f.explain = "It grew without giving anything back while Triage watched. That can be a leak, or simply work that needs room. A longer look tells them apart.".into();
    f.help = "Investigate it again for 5 minutes. If it still grows, restart the program from time to time and look for an update.".into();
    f.score = (mb / 500.0).clamp(0.05, 3.0);
    // A few handles more are nothing to worry anyone about.
    (mb >= 20.0 || handles >= 400.0 || threads >= 100.0).then_some(f)
}

fn swarm(g: &Group, cost: Cost) -> Found {
    let mut f = Found::new(Kind::Swarm, &g.name, format!("{} processes of {} wake up side by side", g.items.len(), g.name));
    (f.pid, f.exe, f.cost, f.score) = (g.items[0].pid, g.items[0].path.clone(), cost, g.cost());
    let busy = g.items.iter().filter(|i| i.wakes >= 10.0).count();
    f.chain = vec![
        format!("measured: {busy} of its {} processes wake up at least ten times a minute", g.items.len()),
        format!("measured: together {} wakeups a minute", thousands(cost.wakes as u64)),
    ];
    f.confidence = Confidence::Likely;
    f.explain = "Programs like this give each tab, window or extension a process of its own. Each has its own timers, also when nobody looks at it.".into();
    f.help = "Close tabs, windows or extensions you do not need, or let it put them to sleep in its settings.".into();
    f
}

/// What concerns the PC as a whole.
fn system(r: &Recording, s: &Survey, t: Option<&Traced>) -> Vec<Found> {
    let mut out = Vec::new();
    for t in s.tasks.iter().filter(|t| t.on) {
        let windows = t.path.starts_with(r"\Microsoft\");
        if t.every > if windows { 600 } else { 3600 } {
            continue;
        }
        let name = t.path.rsplit('\\').next().unwrap_or(&t.path);
        let mut f = Found::new(Kind::Task, name, format!("The task \"{name}\" runs every {}", span(t.every)));
        let ran = r.items.iter().find(|i| !t.exe.is_empty() && i.path.eq_ignore_ascii_case(&t.exe) && i.present < 1.0);
        f.cost = ran
            .map(|i| Cost { cpu: i.cpu, watts: i.watts, disk: (i.read + i.write) * 3600.0 / MB, ..Default::default() })
            .unwrap_or_default();
        f.exe.clone_from(&t.exe);
        f.task = (!windows).then(|| t.path.clone());
        f.place = Some(Place {
            spot: Spot::Task,
            label: format!("Task Scheduler: {}", t.path),
            file: None,
            line: None,
            excerpt: format!("{} {}", t.exe, t.arguments).trim().to_string(),
            reason: format!("its trigger repeats every {}", span(t.every)),
            score: 1.0,
        });
        f.chain = vec![
            format!("read: the trigger of the task repeats every {}", span(t.every)),
            match ran {
                Some(_) => "measured: it ran while Triage watched".into(),
                None => "not seen: it did not run while Triage watched, so its cost is unknown".into(),
            },
        ];
        f.explain = "Windows' Task Scheduler starts it again and again, also when nobody uses the PC.".into();
        f.help = if windows {
            "It belongs to Windows. Leave it.".into()
        } else {
            "If you do not need it, turn the task off. Undo turns it on again.".into()
        };
        f.score = f.cost.cpu + 60.0 / t.every as f32 * 0.1;
        out.push(f);
    }
    if let Some((now, rest)) = r.total.timer.filter(|t| t.0 < t.1 * 0.7) {
        let mut f = Found::new(
            Kind::Resolution,
            "System timer",
            format!("The system timer ticks every {} ms instead of every {}", dec(now as f64, 1), dec(rest as f64, 1)),
        );
        f.chain = vec![
            format!("measured: {} ms now, {} ms at rest", dec(now as f64, 1), dec(rest as f64, 1)),
            "not known: which program asked for it. A full scan as administrator can tell".into(),
        ];
        f.explain = "A program asked Windows for a faster timer. Players and games need it, others forget to give it back. Since Windows 10 2004 it mostly affects the program that asked.".into();
        f.help = "Run a full scan with administrator rights: the Doctor then names the programs.".into();
        f.score = 0.15;
        out.push(f);
    }
    if r.total.dpc + r.total.interrupt >= 2.0 {
        let sum = r.total.dpc + r.total.interrupt;
        let mut f = Found::new(Kind::Drivers, "Drivers", format!("Drivers keep the processor busy {}% of the time", dec(sum as f64, 1)));
        f.cost.cpu = sum;
        f.chain = vec![format!(
            "measured: {}% for interrupts and {}% for the work after them",
            dec(r.total.interrupt as f64, 1),
            dec(r.total.dpc as f64, 1)
        )];
        f.explain = "This is work of drivers, in no program's list. Above 2% it can cause crackling sound and stutter.".into();
        f.help = "The deep trace names the driver. Network, sound and graphics drivers are the usual ones: update them from the maker of your PC.".into();
        if let Some(top) = t.and_then(|t| t.drivers.first()) {
            f.title = format!("{}, most of it in {}", f.title, top.0);
            let list = t.into_iter().flat_map(|t| &t.drivers).take(4);
            f.chain.extend(list.map(|(n, pct, times)| {
                format!("traced: {n} used {}% of one core, {} times a second", dec(*pct as f64, 1), thousands(*times as u64))
            }));
            f.help = format!(
                "Look for a newer {} at the maker of your PC or of that part. The name of the file usually tells which part it is for.",
                top.0
            );
        }
        f.score = sum;
        out.push(f);
    }
    if r.total.pages_in >= 300.0 {
        let mut f = Found::new(
            Kind::Paging,
            "Memory",
            format!("Windows reads {} pages a second back from the drive", dec(r.total.pages_in as f64, 0)),
        );
        f.chain = vec![format!("measured: {} pages a second on average", dec(r.total.pages_in as f64, 0))];
        f.confidence = Confidence::Likely;
        f.explain = "Memory that was moved to the drive, or never read yet, is needed. All the time, this means the RAM is too small for what is open. It is normal while programs start.".into();
        f.help = "Close what needs most memory. The Dashboard sorts by it.".into();
        f.score = r.total.pages_in / 1000.0;
        out.push(f);
    }
    if let Some((system, screen)) = s.awake.filter(|a| a.0 || a.1) {
        let what = if screen { "its screen" } else { "the PC" };
        let mut f = Found::new(Kind::Awake, "Sleep", format!("Something keeps {what} from going to sleep"));
        f.chain = vec![format!(
            "read from Windows: system {}, screen {}",
            if system { "held awake" } else { "free" },
            if screen { "held on" } else { "free" }
        )];
        f.chain.extend(s.requests.iter().flatten().map(|r| format!("read from Windows: {r}")));
        let playing: Vec<&str> = r.items.iter().filter(|i| i.audio).map(|i| i.app.as_str()).collect();
        if !playing.is_empty() {
            f.chain.push(format!("measured: sound is on in {}", playing.join(", ")));
        }
        f.explain = "Players and calls do this on purpose. Left over, it empties a battery overnight.".into();
        f.help = "Close players, calls and downloads you do not need. The deep trace names who asked for it.".into();
        f.score = 0.1;
        out.push(f);
    }
    out
}

pub fn span(s: u32) -> String {
    match s {
        60 => "minute".into(),
        3600 => "hour".into(),
        s if s < 60 => format!("{s} s"),
        s if s.is_multiple_of(3600) => format!("{} hours", s / 3600),
        s => format!("{} minutes", dec(s as f64 / 60.0, if s.is_multiple_of(60) { 0 } else { 1 })),
    }
}

/// "Your PC wakes up 4,800 times a minute. These 6 programs cause 82% of that."
/// What the program of a finding cost in a recording, or the whole PC.
pub fn cost_of(r: &Recording, f: &Found) -> Option<Cost> {
    if f.pid == 0 {
        return Some(Cost { cpu: r.total.cpu, wakes: r.total.wakes, watts: r.total.watts, ..Default::default() });
    }
    let list = groups(r);
    let same = list.iter().find(|g| g.name == f.app).or_else(|| list.iter().find(|g| g.items.iter().any(|i| i.app == f.app)));
    same.map(|g| g.sum())
}

pub fn summary(r: &Recording) -> (String, Vec<(String, f32)>) {
    let all = r.total.wakes.max(1.0);
    let mut v: Vec<(String, f32)> = groups(r).iter().map(|g| (g.name.clone(), g.items.iter().map(|i| i.wakes).sum())).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut sum = 0.0;
    let n = v.iter().position(|x| {
        sum += x.1;
        sum >= all * 0.8
    });
    v.truncate(n.map_or(v.len(), |n| n + 1).min(8));
    let part = v.iter().map(|x| x.1).sum::<f32>() / all * 100.0;
    let text = format!(
        "Your PC wakes up {} times a minute. {} {} {}% of that.",
        thousands(all as u64),
        if v.len() == 1 { "One program".to_string() } else { format!("{} programs", v.len()) },
        if v.len() == 1 { "causes" } else { "cause" },
        dec(part.min(100.0) as f64, 0)
    );
    (text, v)
}

#[cfg(test)]
pub mod tests {
    use super::super::watch::{Beat, Total};
    use super::*;

    pub fn item(app: &str, pid: u32) -> Item {
        Item {
            app: app.into(),
            exe: format!("{app}.exe"),
            path: format!(r"C:\Apps\{app}\{app}.exe"),
            pid,
            present: 1.0,
            watts: Some(0.0),
            ..Default::default()
        }
    }
    pub fn beat(period: f64, cpu: f32) -> Beat {
        Beat {
            cadence: Cadence { period, spread: 0.02, beats: (120.0 / period) as u32, sure: 0.9 },
            what: What::Wake,
            thread: Some(7),
            cpu,
        }
    }
    pub fn recording(items: Vec<Item>) -> Recording {
        let wakes = items.iter().map(|i| i.wakes).sum();
        Recording {
            seconds: 120.0,
            total: Total { wakes, processes: items.len() as u32, ..Default::default() },
            items,
            looks: 1200,
            ..Default::default()
        }
    }

    #[test]
    fn each_pattern_is_named_and_ranked() {
        let mut busy = item("Spinner", 1);
        (busy.cpu, busy.thread_top, busy.wakes) = (4.0, (99.0, 5), 900.0);
        let mut timer = item("Bar", 2);
        (timer.cpu, timer.wakes, timer.beats) = (0.8, 400.0, vec![beat(2.0, 0.6), beat(2.01, 0.1), beat(5.0, 0.2)]);
        let mut hidden = item("Player", 3);
        (hidden.gpu, hidden.seen) = (9.0, Seen::Minimised);
        let mut leaky = item("Notes", 4);
        leaky.growth = (300.0 * 1_048_576.0, 0.0, 0.0);
        let mut used = item("Editor", 5);
        (used.cpu, used.seen, used.beats) = (3.0, Seen::Foreground, vec![beat(1.0, 2.0)]);
        let mut writer = item("Logger", 6);
        writer.rewrites = vec![Rewrite { path: r"C:\Apps\Logger\state.json".into(), times: 24, size: 4_000_000 }];
        writer.write = 100_000.0;
        let mut idle = item("Idle", 7);
        idle.wakes = 5.0;
        let tabs = (0..9).map(|i| Item { wakes: 80.0, ..item("Browser", 100 + i) });
        let mut all = vec![busy, timer, hidden, leaky, used, writer, idle];
        all.extend(tabs);
        let mut r = recording(all);
        r.starts = vec![(2, "query.exe".into(), 60, Some(beat(2.0, 0.0).cadence))];
        let s = Survey {
            tasks: vec![
                super::super::survey::Repeat {
                    path: r"\Vendor Telemetry".into(),
                    every: 300,
                    exe: r"C:\Apps\v.exe".into(),
                    on: true,
                    ..Default::default()
                },
                super::super::survey::Repeat { path: r"\Microsoft\Windows\X".into(), every: 3600, on: true, ..Default::default() },
                super::super::survey::Repeat { path: r"\Off".into(), every: 60, on: false, ..Default::default() },
            ],
            awake: Some((true, false)),
            ..Default::default()
        };
        let f = find(&r, &s, None, false);
        let kinds: Vec<(Kind, &str)> = f.iter().map(|f| (f.kind, f.app.as_str())).collect();
        for want in [
            (Kind::Busy, "Spinner"),
            (Kind::Timer, "Bar"),
            (Kind::Hidden, "Player"),
            (Kind::Leak, "Notes"),
            (Kind::Rewrite, "Logger"),
            (Kind::Swarm, "Browser"),
            (Kind::Starts, "Bar"),
            (Kind::Task, "Vendor Telemetry"),
            (Kind::Awake, "Sleep"),
        ] {
            assert!(kinds.contains(&want), "{want:?} is missing in {kinds:?}");
        }
        assert_eq!(kinds[0], (Kind::Busy, "Spinner"));
        assert_eq!(kinds.iter().filter(|k| k.1 == "Bar" && k.0 == Kind::Timer).count(), 2, "2.00 s and 2.01 s are the same");
        assert!(!kinds.iter().any(|k| ["Editor", "Idle", "Off", "X"].contains(&k.1)), "{kinds:?}");
        assert!(f.iter().all(|f| !f.chain.is_empty() && !f.explain.is_empty() && !f.help.is_empty()));
        // Asked about the editor itself, being in use is no excuse.
        r.items.retain(|i| i.app == "Editor");
        r.starts.clear();
        assert_eq!(find(&r, &s, None, true).iter().map(|f| f.kind).collect::<Vec<_>>(), [Kind::Timer]);
    }

    #[test]
    fn a_small_timer_does_not_hide_the_work() {
        let mut i = item("Indexer", 1);
        (i.cpu, i.wakes, i.beats) = (5.0, 900.0, vec![beat(10.0, 0.0)]);
        let f = find(&recording(vec![i]), &Survey::default(), None, false);
        assert_eq!(f.iter().map(|f| (f.kind, f.cost.cpu)).collect::<Vec<_>>(), [(Kind::Background, 5.0), (Kind::Timer, 0.0)]);
    }

    #[test]
    fn a_browser_on_a_second_screen_is_seen() {
        let mut card = item("Browser", 1);
        card.gpu = 9.0;
        let window = Item { seen: Seen::Background, ..item("Browser", 2) };
        assert!(find(&recording(vec![card.clone(), window]), &Survey::default(), None, false).is_empty());
        assert_eq!(find(&recording(vec![card]), &Survey::default(), None, false)[0].kind, Kind::Hidden);
    }

    #[test]
    fn a_log_costs_what_was_written() {
        let mut i = item("Logger", 1);
        i.write = 1000.0;
        i.rewrites = vec![Rewrite { path: r"C:\a.log".into(), times: 120, size: 200 << 20 }];
        let f = find(&recording(vec![i]), &Survey::default(), None, false);
        assert!(f[0].cost.disk < 4.0, "{:?}", f[0].cost);
    }

    /// One file read once in many parts, and one opened again and again.
    #[test]
    fn asking_again_is_not_reading_a_big_file() {
        let t = crate::testutil::TempDir::new();
        let (big, small) = (t.file("big.bin", 1 << 20), t.file("small.ini", 100));
        let of = |p: &std::path::Path, opens, reads, read_bytes| Use {
            name: p.display().to_string(),
            opens,
            reads,
            read_bytes,
            ..Default::default()
        };
        let process = |f| super::super::trace::Process { pid: 1, files: vec![f], ..Default::default() };
        let look = |f, began| {
            let r = Recording { began, ..recording(vec![item("Bar", 1)]) };
            let t = Traced { seconds: 60.0, list: vec![process(f)], ..Default::default() };
            find(&r, &Survey::default(), Some(&t), false).iter().filter(|f| f.kind == Kind::Polling).count()
        };
        let later = crate::win::now() + 60;
        assert_eq!(look(of(&big, 1, 256, 1 << 20), later), 0);
        assert_eq!(look(of(&small, 60, 60, 6000), later), 1);
        assert_eq!(look(of(&small, 60, 60, 6000), later - 7200), 0, "it changed after the recording began");
    }

    #[test]
    fn processes_that_ask_for_the_same_key_are_one_finding() {
        let key = |opens| Use { name: r"\REGISTRY\MACHINE\Same".into(), opens, ..Default::default() };
        let process = |pid, opens| super::super::trace::Process { pid, keys: vec![key(opens)], ..Default::default() };
        let r = recording(vec![item("Editor", 1), item("Editor", 2), item("Bar", 3)]);
        let t = Traced { seconds: 60.0, list: vec![process(1, 50), process(2, 90), process(3, 70)], ..Default::default() };
        let f: Vec<_> = find(&r, &Survey::default(), Some(&t), false).into_iter().filter(|f| f.kind == Kind::Polling).collect();
        assert_eq!(f.iter().map(|f| (f.app.as_str(), f.pid)).collect::<Vec<_>>(), [("Editor", 2), ("Bar", 3)]);
        assert!(f[0].title.contains("90 times") && f[0].chain.last().unwrap().contains("1 other process"), "{:?}", f[0]);
    }

    #[test]
    fn the_summary_names_the_few() {
        let v = [("A", 700.0), ("B", 200.0), ("C", 60.0), ("D", 40.0)]
            .iter()
            .enumerate()
            .map(|(i, x)| Item { wakes: x.1, ..item(x.0, i as u32) });
        let (text, list) = summary(&recording(v.collect()));
        assert!(text.contains("2 programs cause 90%"), "{text}");
        assert_eq!(list.len(), 2);
        assert!(summary(&Recording::default()).0.contains("programs"));
    }
}
