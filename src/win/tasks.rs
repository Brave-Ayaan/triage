//! Scheduled tasks that run at startup or sign-in, through the Task Scheduler COM interface.

use crate::core::investigate::survey::{Repeat, iso_seconds};
use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface, Result};

#[derive(Debug, Clone)]
pub struct Task {
    pub path: String,
    pub name: String,
    pub author: String,
    pub exe: String,
    pub on: bool,
}

fn text(s: &BSTR) -> String {
    String::from_utf16_lossy(s)
}

fn service() -> Result<ITaskService> {
    // SAFETY: standard COM start-up; calling it again on the same thread is harmless. It is never
    // undone: these threads are short, and Windows cleans up when they end.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        s.Connect(&none, &none, &none, &none)?;
        Ok(s)
    }
}

fn find(path: &str) -> Result<IRegisteredTask> {
    // SAFETY: COM calls on interfaces owned by the windows crate.
    unsafe { service()?.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(path)) }
}

pub fn enabled(path: &str) -> std::result::Result<bool, String> {
    let get = || -> Result<bool> {
        // SAFETY: COM call on a task found above.
        Ok(unsafe { find(path)?.Enabled()? }.as_bool())
    };
    get().map_err(|e| e.message())
}

pub fn set_enabled(path: &str, on: bool) -> std::result::Result<(), String> {
    // SAFETY: COM call on a task found above.
    find(path).and_then(|t| unsafe { t.SetEnabled(on.into()) }).map_err(|e| e.message())
}

fn read(t: &IRegisteredTask) -> Result<Option<Task>> {
    // SAFETY: COM calls on interfaces owned by the windows crate, with valid out pointers.
    unsafe {
        let def = t.Definition()?;
        let (triggers, mut n) = (def.Triggers()?, 0);
        triggers.Count(&mut n)?;
        let mut starts = false;
        for i in 1..=n {
            let mut kind = TASK_TRIGGER_TYPE2::default();
            triggers.get_Item(i)?.Type(&mut kind)?;
            starts |= kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT;
        }
        if !starts {
            return Ok(None);
        }
        let mut exe = BSTR::new();
        if let Ok(a) = def.Actions()?.get_Item(1)
            && let Ok(x) = a.cast::<IExecAction>()
        {
            x.Path(&mut exe)?;
        }
        let mut author = BSTR::new();
        let _ = def.RegistrationInfo()?.Author(&mut author);
        Ok(Some(Task {
            path: text(&t.Path()?),
            name: text(&t.Name()?),
            author: text(&author),
            exe: text(&exe).trim_matches('"').to_string(),
            on: t.Enabled()?.as_bool(),
        }))
    }
}

/// Startup and sign-in tasks outside `\Microsoft\`, which belong to Windows itself.
pub fn list() -> Vec<Task> {
    each(&|t| read(t))
}

/// (path, on) of every task outside `\Microsoft\`.
pub fn all() -> Vec<(String, bool)> {
    // SAFETY: COM calls on a task the walk found.
    each(&|t| unsafe { Ok(Some((text(&t.Path()?), t.Enabled()?.as_bool()))) })
}

/// Tasks with a trigger that repeats, also those of Windows, the most frequent first.
pub fn repeating() -> Vec<Repeat> {
    let one = |t: &IRegisteredTask| -> Result<Option<Repeat>> {
        // SAFETY: COM calls on a task the walk found, with valid out pointers.
        unsafe {
            let def = t.Definition()?;
            let (triggers, mut n) = (def.Triggers()?, 0);
            triggers.Count(&mut n)?;
            let mut every: Option<u32> = None;
            for i in 1..=n {
                let g = triggers.get_Item(i)?;
                let (mut on, mut s) = (Default::default(), BSTR::new());
                g.Enabled(&mut on)?;
                g.Repetition()?.Interval(&mut s)?;
                if on.as_bool()
                    && let Some(e) = iso_seconds(&text(&s))
                {
                    every = Some(every.map_or(e, |x| x.min(e)));
                }
            }
            let Some(every) = every else { return Ok(None) };
            let (mut exe, mut arguments) = (BSTR::new(), BSTR::new());
            if let Ok(a) = def.Actions()?.get_Item(1)
                && let Ok(x) = a.cast::<IExecAction>()
            {
                x.Path(&mut exe)?;
                x.Arguments(&mut arguments)?;
            }
            // Days since the end of 1899, in local time.
            let last = t.LastRunTime().map_or(0, |d| if d > 40_000.0 { ((d - 25_569.0) * 86_400.0) as i64 } else { 0 });
            Ok(Some(Repeat {
                path: text(&t.Path()?),
                every,
                exe: crate::core::paths::expand(text(&exe).trim_matches('"')),
                arguments: text(&arguments),
                on: t.Enabled()?.as_bool(),
                last,
            }))
        }
    };
    let mut v = visit(&one, true);
    v.sort_by_key(|t| t.every);
    v
}

/// (path, process) of every task that runs right now, as far as this user may see them.
pub fn running() -> Vec<(String, u32)> {
    let get = || -> Result<Vec<(String, u32)>> {
        // SAFETY: COM calls on interfaces owned by the windows crate.
        unsafe {
            let list = service()?.GetRunningTasks(TASK_ENUM_HIDDEN.0)?;
            let one = |i| -> Result<(String, u32)> {
                let t = list.get_Item(&VARIANT::from(i))?;
                Ok((text(&t.Path()?), t.EnginePID()?))
            };
            Ok((1..=list.Count()?).filter_map(|i| one(i).ok()).collect())
        }
    };
    get().unwrap_or_default()
}

/// The program a task starts, or `None` when there is no such task.
pub fn program(path: &str) -> Option<String> {
    let get = || -> Result<String> {
        // SAFETY: COM calls on a task found above, with a valid out pointer.
        unsafe {
            let mut exe = BSTR::new();
            find(path)?.Definition()?.Actions()?.get_Item(1)?.cast::<IExecAction>()?.Path(&mut exe)?;
            Ok(text(&exe).trim_matches('"').to_string())
        }
    };
    get().ok()
}

/// Writes a task of this user from its XML text.
pub fn put(name: &str, xml: &str) -> std::result::Result<(), String> {
    let none = VARIANT::default();
    // SAFETY: COM calls on interfaces owned by the windows crate.
    let r = service().and_then(|s| unsafe {
        let f = s.GetFolder(&BSTR::from("\\"))?;
        f.RegisterTask(&BSTR::from(name), &BSTR::from(xml), TASK_CREATE_OR_UPDATE.0, &none, &none, TASK_LOGON_INTERACTIVE_TOKEN, &none)
    });
    r.map(drop).map_err(|e| e.message())
}

pub fn start(path: &str) -> std::result::Result<(), String> {
    // SAFETY: COM call on a task found above.
    find(path).and_then(|t| unsafe { t.Run(&VARIANT::default()) }).map(drop).map_err(|e| e.message())
}

/// Deletes a task. One that is gone already is fine.
pub fn remove(name: &str) -> std::result::Result<(), String> {
    // Any other error does not mean that it is gone.
    const NOT_FOUND: [u32; 2] = [0x8007_0002, 0x8007_0003];
    if find(name).is_err_and(|e| NOT_FOUND.contains(&(e.code().0 as u32))) {
        return Ok(());
    }
    // SAFETY: COM calls on interfaces owned by the windows crate.
    let r = service().and_then(|s| unsafe { s.GetFolder(&BSTR::from("\\"))?.DeleteTask(&BSTR::from(name), 0) });
    r.map_err(|e| {
        format!("Windows kept the task \"{name}\". Delete it in Task Scheduler, as an administrator if it asks ({})", e.message())
    })
}

type Get<'a, T> = &'a dyn Fn(&IRegisteredTask) -> Result<Option<T>>;

fn each<T>(get: Get<T>) -> Vec<T> {
    visit(get, false)
}

/// `all` also looks at the tasks that belong to Windows itself.
fn visit<T>(get: Get<T>, all: bool) -> Vec<T> {
    fn walk<T>(f: &ITaskFolder, get: Get<T>, all: bool, out: &mut Vec<T>) -> Result<()> {
        // SAFETY: as above.
        unsafe {
            let tasks = f.GetTasks(TASK_ENUM_HIDDEN.0)?;
            for i in 1..=tasks.Count()? {
                if let Ok(Some(t)) = tasks.get_Item(&VARIANT::from(i)).and_then(|t| get(&t)) {
                    out.push(t);
                }
            }
            let folders = f.GetFolders(0)?;
            for i in 1..=folders.Count()? {
                let sub = folders.get_Item(&VARIANT::from(i))?;
                if all || text(&sub.Path()?) != "\\Microsoft" {
                    let _ = walk(&sub, get, all, out);
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    // SAFETY: as above.
    if let Ok(root) = service().and_then(|s| unsafe { s.GetFolder(&BSTR::from("\\")) }) {
        let _ = walk(&root, get, all, &mut out);
    }
    out
}
