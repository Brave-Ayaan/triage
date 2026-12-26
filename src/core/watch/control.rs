//! Turning the watcher on and off, and whether it lives. What touches Windows is behind `Desk`, so
//! the order of the steps is tested without registering anything.

use super::store::{self, Beat};
use super::{Mode, whole};
use crate::core::config::{self, Config};
use crate::core::paths::Paths;
use crate::win::{self, listen, security, tasks, toast};

/// The scheme of the links in notifications.
pub const SCHEME: &str = "triage";

/// Starts a program without a window.
pub const NO_WINDOW: u32 = 0x0800_0000;

/// What names belong to the watcher of this data folder. Another copy of Triage, and every test, has
/// its own.
pub struct Names {
    pub lock: String,
    pub stop: String,
    pub pipe: String,
}

pub fn names(paths: &Paths) -> Names {
    // FNV-1a: only has to tell folders apart, and to stay the same in every version.
    let text = paths.data.to_string_lossy().to_lowercase();
    let h = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    Names {
        lock: format!(r"Local\Triage-watcher-{h:016x}"),
        stop: format!(r"Local\Triage-watcher-stop-{h:016x}"),
        pipe: format!("triage-watcher-{h:016x}"),
    }
}

/// The parts of Windows the watcher needs, and the watcher itself.
pub trait Desk {
    /// Tells Windows who shows the notifications and opens their links.
    fn register(&mut self) -> Result<(), String>;
    fn unregister(&mut self) -> Result<(), String>;
    /// Makes the task that starts it at sign-in.
    fn add_task(&mut self) -> Result<(), String>;
    fn remove_task(&mut self) -> Result<(), String>;
    fn start(&mut self) -> Result<(), String>;
    /// Ends it. One that does not run is fine.
    fn stop(&mut self) -> Result<(), String>;
}

/// Turns the watcher on, or changes what it may do. When a step fails, nothing of it stays.
pub fn on(desk: &mut dyn Desk, paths: &Paths, mode: Mode) -> Result<(), String> {
    if mode == Mode::Off {
        return off(desk, paths);
    }
    let was = whole(&config::load(paths).0);
    // The one that runs may be an older version, or one that does not answer.
    desk.stop()?;
    if was == Mode::Off {
        store::forget(paths)?;
    }
    let steps = |desk: &mut dyn Desk| {
        desk.register()?;
        desk.add_task()?;
        config::save(paths, "watcher", "mode", Mode::NAMES[mode as usize])?;
        desk.start()
    };
    let r = steps(desk);
    if r.is_err() && was == Mode::Off {
        let _ = off(desk, paths);
    }
    r
}

/// Turns it off and removes everything it registered. Every step is tried, and the first problem told.
pub fn off(desk: &mut dyn Desk, paths: &Paths) -> Result<(), String> {
    let saved = if whole(&config::load(paths).0) == Mode::Off { Ok(()) } else { config::save(paths, "watcher", "mode", "off") };
    // Whose they are is read from the task, so the links go before it. It cannot start again: the
    // settings say "off" already.
    [desk.unregister(), desk.remove_task(), desk.stop(), saved].into_iter().find(|r| r.is_err()).unwrap_or(Ok(()))
}

pub struct RealDesk<'a>(pub &'a Paths);

/// Every user of a PC sees the same list of tasks, so the name says whose it is.
pub fn task_name() -> Result<String, String> {
    Ok(format!("Triage watcher {}", security::user_of(std::process::id()).ok_or("Windows did not say who this is")?))
}

/// The program the task starts, when there is one.
pub fn task_program() -> Option<String> {
    tasks::program(&task_name().ok()?)
}

/// Another copy of Triage with folders of its own that this user's task belongs to.
fn other_copy(paths: &Paths) -> Option<String> {
    let p = task_program()?;
    let exe = std::path::Path::new(&p);
    let mine = std::env::current_exe().is_ok_and(|e| e.as_os_str().eq_ignore_ascii_case(&p));
    (!mine && exe.is_file() && Paths::of(exe.parent()?).data != paths.data).then_some(p)
}

/// The task: at sign-in of this user, with normal rights, also on battery, without a time limit.
fn task_xml(exe: &str, sid: &str) -> Result<String, String> {
    // Task Scheduler fills in %NAMES%, and a program on a server is not ours to start every day.
    if win::remote(exe) || exe.contains(['%', '"']) || !exe.contains(':') {
        return Err(format!("move triage.exe to a normal folder on this PC first. It is in {exe}"));
    }
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>Triage</Author><Description>The watcher of Triage. Turn it off in Triage or with: triage watch off</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{}"</Command><Arguments>watch run</Arguments></Exec></Actions>
</Task>"#,
        safe(exe)
    ))
}

fn exe() -> Result<String, String> {
    let e = std::env::current_exe().map_err(|e| e.to_string())?;
    e.to_str().map(String::from).ok_or_else(|| "the path of triage.exe has characters Windows cannot use here".into())
}

/// Tests use a mock. This one changes the real PC, so it refuses there.
fn not_a_test() -> Result<(), String> {
    if cfg!(test) { Err("tests never touch Windows' tasks or registry".into()) } else { Ok(()) }
}

impl Desk for RealDesk<'_> {
    fn register(&mut self) -> Result<(), String> {
        not_a_test()?;
        toast::register(&exe()?)
    }
    fn unregister(&mut self) -> Result<(), String> {
        not_a_test()?;
        // Its notifications need them.
        if other_copy(self.0).is_some() { Ok(()) } else { toast::unregister() }
    }
    fn add_task(&mut self) -> Result<(), String> {
        not_a_test()?;
        let sid = security::user_of(std::process::id()).ok_or("Windows did not say who this is")?;
        if !exe()?.chars().next().is_some_and(win::disks::fixed) {
            return Err("move triage.exe to a drive that is always in this PC first".into());
        }
        tasks::put(&task_name()?, &task_xml(&exe()?, &sid)?)
    }
    fn remove_task(&mut self) -> Result<(), String> {
        not_a_test()?;
        if other_copy(self.0).is_some() { Ok(()) } else { tasks::remove(&task_name()?) }
    }
    fn start(&mut self) -> Result<(), String> {
        not_a_test()?;
        tasks::start(&task_name()?)
    }
    fn stop(&mut self) -> Result<(), String> {
        stop(self.0)
    }
}

/// Asks the watcher to end, waits, and ends it when it does not answer.
pub fn stop(paths: &Paths) -> Result<(), String> {
    let n = names(paths);
    let gone = || (0..50).any(|_| !listen::exists(&n.lock) || (std::thread::sleep(std::time::Duration::from_millis(100)), false).1);
    if !listen::exists(&n.lock) {
        return Ok(());
    }
    listen::ring(&n.stop);
    if gone() {
        return Ok(());
    }
    let b = store::beat(paths).ok_or("the watcher does not answer. End triage.exe in Task Manager")?;
    // The file only names a process. It has to be this program, or nothing is ended.
    let same = win::procs::path(b.pid).zip(exe().ok()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b));
    if !same || b.pid == std::process::id() {
        return Err("the watcher does not answer. End triage.exe in Task Manager".into());
    }
    win::procs::end(b.pid, b.created)?;
    if gone() { Ok(()) } else { Err("the watcher did not end".into()) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Off,
    Running,
    /// It holds its place but gives no sign of life.
    Stuck,
    /// It ended without saying so.
    Crashed,
    /// It is on, but was never started, or ended properly.
    Waiting,
}

/// More than twice the time between two signs of life.
const SILENT: i64 = 300;

fn judge(mode: Mode, running: bool, beat: Option<&Beat>, now: i64, session: i64) -> Life {
    match (mode, running, beat) {
        (_, true, Some(b)) if (0..SILENT).contains(&(now - b.time)) => Life::Running,
        // Just started, and the first sign is still to come.
        (_, true, None) => Life::Running,
        (_, true, _) => Life::Stuck,
        (Mode::Off, ..) => Life::Off,
        // A sign-out, or a PC that lost its power, took the watcher with it.
        (_, _, Some(b)) if !b.stopped && b.time > session => Life::Crashed,
        _ => Life::Waiting,
    }
}

pub fn life(paths: &Paths, cfg: &Config) -> Life {
    let running = listen::exists(&names(paths).lock);
    let session = win::signed_in().unwrap_or(0).max(win::now() - win::uptime() as i64);
    judge(whole(cfg), running, store::beat(paths).as_ref(), win::now(), session)
}

#[cfg(test)]
pub mod mock {
    use super::*;

    /// Writes down the steps, and fails where told.
    #[derive(Default)]
    pub struct Desktop {
        pub steps: Vec<&'static str>,
        pub fails: Option<&'static str>,
    }

    impl Desktop {
        fn step(&mut self, s: &'static str) -> Result<(), String> {
            self.steps.push(s);
            if self.fails == Some(s) { Err(format!("{s} failed")) } else { Ok(()) }
        }
    }

    impl Desk for Desktop {
        fn register(&mut self) -> Result<(), String> {
            self.step("register")
        }
        fn unregister(&mut self) -> Result<(), String> {
            self.step("unregister")
        }
        fn add_task(&mut self) -> Result<(), String> {
            self.step("add task")
        }
        fn remove_task(&mut self) -> Result<(), String> {
            self.step("remove task")
        }
        fn start(&mut self) -> Result<(), String> {
            self.step("start")
        }
        fn stop(&mut self) -> Result<(), String> {
            self.step("stop")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mock::Desktop;
    use super::*;
    use crate::testutil::TempDir;

    fn home() -> (TempDir, Paths) {
        let t = TempDir::new();
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        (t, p)
    }

    #[test]
    fn on_and_off_leave_nothing_behind() {
        let (_t, p) = home();
        let mode = || whole(&config::load(&p).0);
        let mut d = Desktop::default();
        on(&mut d, &p, Mode::Tell).unwrap();
        assert_eq!(d.steps, ["stop", "register", "add task", "start"]);
        assert_eq!(mode(), Mode::Tell);
        d.steps.clear();
        off(&mut d, &p).unwrap();
        assert_eq!(d.steps, ["unregister", "remove task", "stop"]);
        assert_eq!(mode(), Mode::Off);
        for step in ["register", "add task", "start"] {
            let mut d = Desktop { fails: Some(step), ..Default::default() };
            assert_eq!(on(&mut d, &p, Mode::Fix), Err(format!("{step} failed")));
            assert!(d.steps.ends_with(&["unregister", "remove task", "stop"]), "{:?}", d.steps);
            assert_eq!(mode(), Mode::Off);
        }
        // One step that fails does not keep the others from happening.
        for step in ["remove task", "stop", "unregister"] {
            let mut d = Desktop { fails: Some(step), ..Default::default() };
            assert!(off(&mut d, &p).is_err());
            assert_eq!(d.steps.len(), 3);
        }
        assert!(!p.data.exists());
    }

    /// An update starts it again, and it must not forget what it knows. Turning it on from off does.
    #[test]
    fn starting_again_keeps_what_it_knows() {
        let (_t, p) = home();
        let mut d = Desktop::default();
        on(&mut d, &p, Mode::Fix).unwrap();
        let known = store::State { open: [("refresh".to_string(), 7)].into(), ..Default::default() };
        store::save_state(&p, &known).unwrap();
        on(&mut d, &p, Mode::Fix).unwrap();
        assert!(store::state(&p) == known && whole(&config::load(&p).0) == Mode::Fix);
        off(&mut d, &p).unwrap();
        on(&mut d, &p, Mode::Fix).unwrap();
        assert!(store::state(&p) == store::State::default());
    }

    #[test]
    fn the_task_runs_this_program_quoted_and_with_normal_rights() {
        let x = task_xml(r"C:\My <Tools> & more\triage.exe", "S-1-5-21-1-2-3-1001").unwrap();
        assert!(x.contains("<Command>\"C:\\My &lt;Tools&gt; &amp; more\\triage.exe\"</Command><Arguments>watch run</Arguments>"));
        assert!(x.contains("LeastPrivilege") && x.contains("InteractiveToken") && !x.contains("HighestAvailable"));
        assert_eq!(x.matches("<UserId>S-1-5-21-1-2-3-1001</UserId>").count(), 2);
        for bad in
            [r"\\server\share\triage.exe", r"//server/share/triage.exe", r"C:\%TEMP%\triage.exe", "C:\\a\" /c calc \"\\t.exe", "triage.exe"]
        {
            assert!(task_xml(bad, "S-1-5-18").is_err(), "{bad}");
        }
    }

    #[test]
    fn it_is_known_whether_it_lives() {
        let b = |time, stopped| Beat { time, stopped, ..Default::default() };
        let j = |m, r, b: Option<Beat>| judge(m, r, b.as_ref(), 1000, 500);
        assert_eq!(j(Mode::Off, false, Some(b(990, false))), Life::Off);
        assert_eq!(j(Mode::Tell, true, Some(b(900, false))), Life::Running);
        assert_eq!(j(Mode::Tell, true, None), Life::Running);
        assert_eq!(j(Mode::Tell, true, Some(b(100, false))), Life::Stuck);
        assert_eq!(j(Mode::Tell, false, Some(b(990, false))), Life::Crashed);
        assert_eq!(j(Mode::Tell, false, Some(b(990, true))), Life::Waiting);
        assert_eq!(j(Mode::Tell, false, Some(b(400, false))), Life::Waiting, "the power went, or the user signed out");
        assert!(win::signed_in().is_none_or(|t| t > 1_500_000_000 && t <= win::now()));
        assert_eq!(j(Mode::Tell, false, None), Life::Waiting);
        // Nothing runs for this folder, so there is nothing to stop.
        let (_t, p) = home();
        assert_eq!(life(&p, &Config::default()), Life::Off);
        stop(&p).unwrap();
        let (a, c) = (names(&p), names(&Paths { config: p.config.clone(), data: p.config }));
        assert!(a.lock != c.lock && a.pipe != c.pipe && a.stop != c.stop);
    }
}
