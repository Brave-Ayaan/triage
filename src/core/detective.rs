//! The full story of one process: who started it, why it runs, what it uses, and how to stop it for good.

use super::collect::exe_of;
use super::prelude::file_name;
use super::settings::Setting;
use super::snapshot::StartupItem;
use crate::win::detail::{self, OpenFile};
use crate::win::procs::{self, Proc};
use crate::win::trust::{self, Signature};
use crate::win::{self, net, services, tasks, wmi};
use serde::Serialize;

/// What it used on average over the last seconds.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Usage {
    pub seconds: u32,
    pub cpu: f32,
    pub mem: u64,
    pub disk_bps: f32,
    pub gpu: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// A part of Windows that has to run.
    Windows,
    Service(String),
    Task(String),
    /// An entry of the startup list: its name and place.
    Startup(String, String),
    /// Explorer started it, which is what happens after a click on an icon.
    You,
    /// Another program started it.
    Program(String),
    /// A part of Windows started it, and Windows does not say for whom.
    Part(String),
    /// Windows' own starter for Store apps.
    StoreApp,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Remote {
    pub address: String,
    pub port: u16,
    /// From Windows' own DNS cache. Triage looks nothing up.
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Story {
    pub pid: u32,
    pub name: String,
    pub title: String,
    pub publisher: String,
    pub signature: Signature,
    pub path: String,
    pub command: String,
    pub package: Option<String>,
    /// Unix seconds.
    pub started: i64,
    /// Whoever started it, then who started that, up to one that is gone.
    pub parents: Vec<(u32, String)>,
    /// Further processes of the same program.
    pub helpers: usize,
    pub why: Why,
    /// The matching entry of the startup list, also when it did not start the program this time.
    pub startup: Option<(String, bool, Setting)>,
    pub usage: Usage,
    /// `None` when Windows does not allow a look.
    pub files: Option<Vec<OpenFile>>,
    pub remotes: Vec<Remote>,
    /// Ending it would stop Windows.
    pub critical: bool,
}

/// Processes every sign-in or start of Windows needs. Windows marks only some of them itself.
const CORE: [&str; 17] = [
    "system",
    "registry",
    "secure system",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "logonui.exe",
    "explorer.exe",
];

/// `path` is empty when Windows does not show it. Anyone can call a program svchost.exe.
pub fn essential(name: &str, path: &str) -> bool {
    let windows = super::paths::env_dir("SystemRoot").display().to_string().to_lowercase() + "\\";
    CORE.contains(&name.to_lowercase().as_str()) && (path.is_empty() || path.to_lowercase().starts_with(&windows))
}

/// A process id, or the name of a program with or without ".exe". Several processes of one program
/// lead to the one that started the others.
pub fn find(what: &str) -> Result<u32, String> {
    let all = procs::list(false);
    if let Ok(pid) = what.parse::<u32>() {
        return all.iter().any(|p| p.pid == pid).then_some(pid).ok_or(format!("no process has the number {pid}"));
    }
    let want = what.trim_end_matches(".exe").to_lowercase();
    let same = |p: &&Proc| p.name.to_lowercase().trim_end_matches(".exe") == want;
    let mut hits: Vec<&Proc> = all.iter().filter(same).collect();
    if hits.is_empty() {
        // The name in the lists of Triage is the program's own, such as "Google Chrome".
        let titled = |p: &&Proc| procs::path(p.pid).is_some_and(|x| procs::describe(&x).0.to_lowercase().contains(&want));
        hits = all.iter().filter(titled).collect();
    }
    main_one(&hits).ok_or(format!("nothing called {what} runs right now"))
}

/// The process none of the others started. Of several, the one with the most memory.
pub fn main_one(list: &[&Proc]) -> Option<u32> {
    let root = |p: &&&Proc| !list.iter().any(|o| o.pid == p.parent && o.created <= p.created);
    list.iter().filter(root).max_by_key(|p| p.mem).map(|p| p.pid)
}

fn parents(all: &[Proc], p: &Proc) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    let mut at = p;
    // Windows gives numbers again: a parent that is younger than its child is someone else.
    while let Some(up) = all.iter().find(|x| x.pid == at.parent && x.created <= at.created && x.pid != at.pid)
        && out.len() < 12
    {
        out.push((up.pid, up.name.clone()));
        at = up;
    }
    out
}

/// The entry of the startup list that belongs to a program. Many entries start a small helper with
/// the program's name behind it.
pub fn startup_of<'a>(items: &'a [StartupItem], path: &str, package: Option<&str>) -> Option<&'a StartupItem> {
    let (path, file) = (path.to_lowercase(), file_name(path).to_lowercase());
    // "Name_1.2_x64__hash" belongs to the family "Name_hash".
    let family = package.and_then(|p| Some(format!("{}_{}", p.split('_').next()?, p.rsplit('_').next()?)));
    let same = |i: &StartupItem| !path.is_empty() && exe_of(&i.command).to_lowercase() == path;
    let fits = |i: &&StartupItem| {
        let c = i.command.to_lowercase();
        // The helper must live in the same folder or above: many programs have an "update.exe".
        let home = exe_of(&i.command).to_lowercase().rsplit_once('\\').map(|h| format!("{}\\", h.0));
        let near = home.is_some_and(|h| h.matches('\\').count() > 1 && path.starts_with(&h));
        let named = near && file.len() > 4 && c.split(['"', ' ', '\\']).any(|w| w == file);
        same(i) || named || family.as_ref().is_some_and(|f| i.command.eq_ignore_ascii_case(f))
    };
    let mut hits: Vec<&StartupItem> = items.iter().filter(fits).collect();
    hits.sort_by_key(|i| (!same(i), !i.on));
    hits.first().copied()
}

/// What the evidence says, the surest first. `since` is how many seconds after the desktop it started.
fn reason(s: &Story, services: &[String], task: Option<String>, since: Option<i64>) -> Why {
    let parent = s.parents.first().map(|p| p.1.to_lowercase()).unwrap_or_default();
    if let Some(n) = services.first() {
        return Why::Service(if services.len() > 1 { format!("{n} and {} more", services.len() - 1) } else { n.clone() });
    }
    if essential(&s.name, &s.path) || s.critical {
        return Why::Windows;
    }
    if let Some(t) = task {
        return Why::Task(t);
    }
    // Explorer starts the startup programs too, so the first minutes after signing in belong to them.
    let early = since.is_some_and(|n| n < 180);
    if let Some((name, true, _)) = &s.startup
        && (early || parent.is_empty())
    {
        return Why::Startup(name.clone(), String::new());
    }
    match parent.as_str() {
        "explorer.exe" => Why::You,
        "svchost.exe" | "runtimebroker.exe" | "sihost.exe" if s.package.is_some() => Why::StoreApp,
        "svchost.exe" | "services.exe" | "wininit.exe" | "winlogon.exe" | "userinit.exe" => Why::Part(s.parents[0].1.clone()),
        "" => Why::Unknown,
        _ => Why::Program(s.parents[0].1.clone()),
    }
}

pub fn read(pid: u32, startup: &[StartupItem], usage: Usage) -> Result<Story, String> {
    let all = procs::list(false);
    let p = all.iter().find(|p| p.pid == pid).ok_or("it already closed")?;
    let path = procs::path(pid).unwrap_or_default();
    let (title, publisher) = procs::describe(&path);
    let package = detail::package(pid);
    let item = startup_of(startup, &path, package.as_deref());
    let mut s = Story {
        pid,
        name: p.name.clone(),
        title: if title.is_empty() { p.name.trim_end_matches(".exe").into() } else { title },
        publisher,
        signature: trust::check(&path),
        command: wmi::command_line(pid),
        started: win::filetime_to_unix(p.created as u64),
        parents: parents(&all, p),
        helpers: all.iter().filter(|x| x.name == p.name && x.pid != pid).count(),
        why: Why::Unknown,
        startup: item.map(|i| (i.name.clone(), i.on, i.setting.clone())),
        usage,
        files: detail::files(pid, std::time::Duration::from_secs(1)),
        remotes: remotes(pid),
        critical: detail::critical(pid),
        package,
        path,
    };
    let near: Vec<u32> = std::iter::once(pid).chain(s.parents.iter().map(|p| p.0)).collect();
    let task = tasks::running().into_iter().find(|t| near.iter().take(2).any(|n| *n == t.1)).map(|t| t.0);
    let services: Vec<String> = services::running().into_iter().filter(|x| x.0 == pid).map(|x| x.1).collect();
    let desktop = all.iter().filter(|x| x.name.eq_ignore_ascii_case("explorer.exe")).map(|x| x.created).min();
    let since = desktop.map(|d| (p.created - d) / 10_000_000);
    s.why = reason(&s, &services, task, since);
    if let (Why::Startup(_, place), Some(i)) = (&mut s.why, item) {
        *place = i.place.clone();
    }
    Ok(s)
}

fn remotes(pid: u32) -> Vec<Remote> {
    let list = net::remotes(pid);
    let known = if list.is_empty() { vec![] } else { wmi::dns_cache() };
    let mut out: Vec<Remote> = Vec::new();
    for (ip, port) in list {
        let address = ip.to_string();
        if !out.iter().any(|r| r.address == address && r.port == port) {
            let name = known.iter().find(|k| k.0.parse() == Ok(ip)).map(|k| k.1.clone());
            out.push(Remote { address, port, name });
        }
    }
    // The ones with a name say more.
    out.sort_by_key(|r| r.name.is_none());
    out
}

impl Story {
    /// Nobody should end or switch off these.
    pub fn keep(&self) -> bool {
        self.critical || essential(&self.name, &self.path)
    }

    pub fn why_text(&self) -> String {
        match &self.why {
            Why::Windows if self.name.eq_ignore_ascii_case("explorer.exe") => {
                "It is the desktop, the taskbar and the file windows. Windows starts it when you sign in.".into()
            }
            Why::Windows => "It is a part of Windows and has to run.".into(),
            Why::Service(n) => format!("It is a Windows service: {n}."),
            Why::Task(t) => format!("Windows' Task Scheduler started it: {t}."),
            Why::Startup(n, place) => format!("It starts with Windows: {n} ({place})."),
            Why::You => match &self.startup {
                Some((n, true, _)) => format!("You started it. It also starts by itself with Windows ({n})."),
                _ => "You started it, for example from the Start menu, the taskbar or by opening a file.".into(),
            },
            Why::Program(p) => format!("Another program started it: {p}."),
            Why::Part(p) => format!("A part of Windows started it: {p}."),
            Why::StoreApp => "It is a Store app. Windows starts those when you open them, or for a notification.".into(),
            Why::Unknown => "The program that started it has closed, so Windows no longer knows.".into(),
        }
    }

    pub fn signature_text(&self) -> String {
        match &self.signature {
            Signature::Valid(who) => format!("valid, from {who}"),
            Signature::Broken => "there is one, but it does not fit this file or was taken back. The file may have been changed".into(),
            Signature::Stranger => "there is one, from a maker this PC does not know, so it proves little".into(),
            Signature::Missing => "none. Many small programs have none, but then nobody vouches for it".into(),
            Signature::Unknown => "n/a, Windows could not check the file".into(),
        }
    }

    /// The advice for stopping it for good.
    pub fn stop_text(&self) -> String {
        if self.keep() {
            return "Leave it alone. Windows needs it, and Triage will not end it.".into();
        }
        match (&self.why, &self.startup) {
            (_, Some((n, true, _))) => {
                format!("Turn off {n} on the Startup tab. It then no longer starts by itself, and you can undo that.")
            }
            (Why::Service(_), _) => {
                "It is a service that belongs to Windows or only starts when asked. Triage leaves it as it is. Uninstalling its program removes it.".into()
            }
            (Why::Task(t), _) => format!("Open Task Scheduler and disable {t}, if you know what it is for."),
            (Why::Program(p), _) => format!("Close {p}, or look for a switch in its settings. This one only runs because of it."),
            (Why::StoreApp, _) => "Settings, Apps, Installed apps, Advanced options: set \"Background app permissions\" to Never.".into(),
            _ => "Closing it is enough. Triage found nothing that starts it by itself.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    fn proc(pid: u32, parent: u32, name: &str, created: i64) -> Proc {
        Proc { pid, parent, name: name.into(), created, ..Default::default() }
    }

    fn story(name: &str, parent: &str) -> Story {
        Story {
            pid: 9,
            name: name.into(),
            title: name.into(),
            publisher: String::new(),
            signature: Signature::Missing,
            path: String::new(),
            command: String::new(),
            package: None,
            started: 0,
            parents: if parent.is_empty() { vec![] } else { vec![(1, parent.into())] },
            helpers: 0,
            why: Why::Unknown,
            startup: None,
            usage: Usage::default(),
            files: None,
            remotes: vec![],
            critical: false,
        }
    }

    #[test]
    fn a_reused_number_is_not_the_parent() {
        let all = [
            proc(1, 0, "explorer.exe", 5),
            proc(2, 1, "a.exe", 10),
            proc(3, 2, "b.exe", 20),
            proc(4, 7, "c.exe", 30),
            proc(7, 1, "late.exe", 40),
        ];
        assert_eq!(parents(&all, &all[2]), [(2, "a.exe".into()), (1, "explorer.exe".into())]);
        assert_eq!(parents(&all, &all[3]), [], "number 7 started after its supposed child");
        assert_eq!(main_one(&[&all[1], &all[2]]), Some(2));
    }

    #[test]
    fn every_reason_is_told_apart() {
        let app = story("app.exe", "explorer.exe");
        assert_eq!(reason(&app, &[], None, Some(9000)), Why::You);
        assert_eq!(reason(&app, &["Update Service".into()], None, None), Why::Service("Update Service".into()));
        assert_eq!(reason(&app, &[], Some(r"\Daily".into()), None), Why::Task(r"\Daily".into()));
        assert_eq!(reason(&story("app.exe", "game.exe"), &[], None, None), Why::Program("game.exe".into()));
        assert_eq!(reason(&story("app.exe", ""), &[], None, None), Why::Unknown);
        assert_eq!(reason(&story("csrss.exe", ""), &[], None, None), Why::Windows);
        let mut auto = app.clone();
        auto.startup = Some(("App".into(), true, Setting::user("Run", "App")));
        assert!(matches!(reason(&auto, &[], None, Some(20)), Why::Startup(..)));
        assert_eq!(reason(&auto, &[], None, Some(9000)), Why::You, "hours after signing in it was the user");
        auto.startup.as_mut().unwrap().1 = false;
        assert_eq!(reason(&auto, &[], None, Some(20)), Why::You, "the entry is switched off");
        let store = Story { package: Some("Contoso.App_1_x64__abc".into()), ..story("app.exe", "svchost.exe") };
        assert_eq!(reason(&store, &[], None, None), Why::StoreApp);
    }

    #[test]
    fn finds_the_startup_entry() {
        let mut i = sample::healthy().startup[0].clone();
        i.command = r#""C:\Apps\Chat\Update.exe" --processStart Chat.exe"#.into();
        let list = [i.clone()];
        assert!(startup_of(&list, r"C:\Apps\Chat\app-1\Chat.exe", None).is_some());
        assert!(startup_of(&list, r"C:\Other\hat.exe", None).is_none());
        assert!(startup_of(&list, r"C:\Other\Chat.exe", None).is_none(), "the same name elsewhere is another program");
        i.command = "Contoso.App_abc".into();
        assert!(startup_of(&[i], "", Some("Contoso.App_1.2.0.0_x64__abc")).is_some());
    }

    #[test]
    fn what_windows_needs_is_never_offered_to_stop() {
        for n in ["csrss.exe", "LSASS.exe", "svchost.exe"] {
            let s = story(n, "wininit.exe");
            assert!(s.keep() && s.stop_text().starts_with("Leave it alone"));
        }
        assert!(!story("game.exe", "").keep());
        let fake = Story { path: r"D:\Tools\svchost.exe".into(), ..story("svchost.exe", "svchost.exe") };
        assert!(!fake.keep() && reason(&fake, &[], None, None) == Why::Part("svchost.exe".into()));
    }

    /// Reads only, on the real PC.
    #[test]
    fn reads_this_test() {
        let s = read(std::process::id(), &[], Usage::default()).unwrap();
        assert!(s.command.to_lowercase().contains("triage") && !s.parents.is_empty() && s.files.is_some(), "{s:?}");
        assert!(find("no such program 123").is_err() && find("4294967295").is_err());
        assert_eq!(find(&std::process::id().to_string()), Ok(std::process::id()));
    }
}
