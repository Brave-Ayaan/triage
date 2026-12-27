//! Processes: one system call lists them all, so sampling once a second stays cheap.

use super::{Owned, aligned, unwide, wide};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, PWSTR};

/// The documented prefix of SYSTEM_PROCESS_INFORMATION, with the fields Task Manager reads.
#[repr(C)]
struct Raw {
    next: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    _peak_threads: u32,
    _cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name_len: u16,
    _name_max: u16,
    name: *const u16,
    _priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    _key: usize,
    _sizes: [usize; 2],
    faults: u32,
    _peak_ws: usize,
    _ws: usize,
    _pools: [usize; 4],
    /// Page file use now and at its highest, and private bytes.
    pagefile: [usize; 3],
    /// How often it read, wrote and asked for something else.
    ops: [i64; 3],
    read: i64,
    write: i64,
    other: i64,
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    /// The process that started it, which may be gone.
    pub parent: u32,
    pub name: String,
    /// Creation time; together with the pid it identifies a process even if the pid is reused.
    pub created: i64,
    /// CPU time used so far, in 100 ns units.
    pub cpu_time: u64,
    pub mem: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub other_bytes: u64,
    pub read_ops: u64,
    pub write_ops: u64,
    pub handles: u32,
    pub faults: u32,
    /// Memory only this process can use, also when it is not in the RAM.
    pub private: u64,
    /// Only when asked for.
    pub threads: Vec<Thread>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Thread {
    pub id: u32,
    /// Windows gives the numbers of ended threads to new ones, so this tells them apart.
    pub created: i64,
    /// Processor time used so far, in 100 ns units.
    pub time: u64,
    /// How often it got a processor so far.
    pub switches: u32,
}

impl Proc {
    pub fn work(&self) -> [u64; 4] {
        [self.cpu_time, self.read_bytes, self.write_bytes, self.other_bytes]
    }
    /// How often it read or wrote.
    pub fn ops(&self) -> u64 {
        self.read_ops + self.write_ops
    }
}

/// SYSTEM_THREAD_INFORMATION. A process entry is followed by one for each of its threads.
#[repr(C)]
struct RawThread {
    kernel: i64,
    user: i64,
    created: i64,
    _wait: u32,
    _start: usize,
    _pid: usize,
    tid: usize,
    _priority: [u32; 2],
    switches: u32,
    _state: [u32; 3],
}

pub fn list(threads: bool) -> Vec<Proc> {
    const PROCESS_INFO: u32 = 5;
    let mut size = 512 * 1024;
    // SAFETY: the buffer is aligned and its size is passed; entries are walked only while `next`
    // stays inside the bytes Windows wrote, and names point into the same buffer.
    unsafe {
        loop {
            let mut buf = aligned(size);
            let mut got = 0;
            let r = NtQuerySystemInformation(PROCESS_INFO, buf.as_mut_ptr().cast(), size as u32, &mut got);
            if r == 0xC000_0004u32 as i32 {
                size = got as usize + 64 * 1024;
                continue;
            }
            if r != 0 {
                return Vec::new();
            }
            let (mut out, base, mut at) = (Vec::with_capacity(256), buf.as_ptr().cast::<u8>(), 0usize);
            while at + size_of::<Raw>() <= got as usize {
                let p = &*base.add(at).cast::<Raw>();
                let name = if p.name.is_null() {
                    "Idle".to_string()
                } else {
                    String::from_utf16_lossy(std::slice::from_raw_parts(p.name, p.name_len as usize / 2))
                };
                if p.pid != 0 {
                    let first = at + size_of::<Raw>();
                    let n = if threads { p.threads as usize } else { 0 };
                    let n = n.min((got as usize - first) / size_of::<RawThread>());
                    let list = std::slice::from_raw_parts(base.add(first).cast::<RawThread>(), n);
                    out.push(Proc {
                        threads: list
                            .iter()
                            .map(|t| Thread {
                                id: t.tid as u32,
                                created: t.created,
                                time: (t.kernel + t.user) as u64,
                                switches: t.switches,
                            })
                            .collect(),
                        pid: p.pid as u32,
                        parent: p.parent as u32,
                        name,
                        created: p.created,
                        cpu_time: (p.user + p.kernel) as u64,
                        mem: p.private_ws.max(0) as u64,
                        read_bytes: p.read as u64,
                        write_bytes: p.write as u64,
                        other_bytes: p.other as u64,
                        read_ops: p.ops[0] as u64,
                        write_ops: p.ops[1] as u64,
                        handles: p.handles,
                        faults: p.faults,
                        private: p.pagefile[2] as u64,
                    });
                }
                if p.next == 0 {
                    break;
                }
                at += p.next as usize;
            }
            return out;
        }
    }
}

pub fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Owned> {
    // SAFETY: plain call; the handle is closed by `Owned`.
    unsafe { OpenProcess(access, false, pid).ok().map(Owned) }
}

pub fn path(pid: u32) -> Option<String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    // The longest path Windows allows.
    let mut buf = vec![0u16; 32_768];
    let mut n = buf.len() as u32;
    // SAFETY: `n` is the buffer length in characters.
    unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).ok()? };
    Some(unwide(&buf))
}

/// True when Windows runs the process in efficiency mode (EcoQoS).
pub fn eco(pid: u32) -> bool {
    let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    // SAFETY: `s` matches the requested class and size.
    unsafe {
        GetProcessInformation(h.0, ProcessPowerThrottling, (&raw mut s).cast(), size_of_val(&s) as u32).is_ok()
            && s.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
    }
}

/// The logical processor Windows prefers for a thread, counted through all groups. Windows may run it
/// elsewhere for a while, so this is a good guess and no measurement.
pub fn ideal_core(thread: u32) -> Option<usize> {
    let mut n = Default::default();
    // SAFETY: the handle is closed by `Owned`; `n` is written on success.
    unsafe {
        let h = Owned(OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread).ok()?);
        GetThreadIdealProcessorEx(h.0, &mut n).ok()?;
        Some((0..n.Group).map(|g| GetActiveProcessorCount(g) as usize).sum::<usize>() + n.Number as usize)
    }
}

/// When the process behind a handle started, as in `Proc::created`.
pub fn started(h: &Owned) -> Option<i64> {
    let mut t = [FILETIME::default(); 4];
    let [made, exit, kernel, user] = &mut t;
    // SAFETY: plain out pointers.
    unsafe { GetProcessTimes(h.0, made, exit, kernel, user).ok()? };
    Some((made.dwHighDateTime as i64) << 32 | made.dwLowDateTime as i64)
}

/// Ends a process, but only if it is still the same one the user saw.
pub fn end(pid: u32, created: i64) -> Result<(), String> {
    // The list takes a while, and a browser has many processes, so it is only read to say what went wrong.
    let h = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION).ok_or_else(|| {
        let there = list(false).iter().any(|p| p.pid == pid && p.created == created);
        if there { "Windows does not allow ending it without admin rights" } else { "it already closed" }
    })?;
    if super::detail::critical(pid) {
        return Err("Windows would stop without it".into());
    }
    if started(&h) != Some(created) {
        return Err("it already closed".into());
    }
    // SAFETY: the handle has the right, and stays with this process even if the pid is reused.
    unsafe { TerminateProcess(h.0, 1).map_err(|e| e.message()) }
}

/// (FileDescription, CompanyName) from a program's version info.
pub fn describe(path: &str) -> (String, String) {
    // A program on a network share would make every scan wait for that server.
    if path.starts_with(r"\\") {
        return Default::default();
    }
    let w = wide(path);
    let p = PCWSTR(w.as_ptr());
    // SAFETY: the block is sized by GetFileVersionInfoSizeW; VerQueryValueW returns pointers into
    // it, and every string is copied before the block is dropped.
    unsafe {
        let n = GetFileVersionInfoSizeW(p, None);
        if n == 0 {
            return Default::default();
        }
        let mut buf = aligned(n as usize);
        if GetFileVersionInfoW(p, None, n, buf.as_mut_ptr().cast()).is_err() {
            return Default::default();
        }
        let query = |what: &str| {
            let (w, mut out, mut len) = (wide(what), std::ptr::null_mut(), 0u32);
            VerQueryValueW(buf.as_ptr().cast(), PCWSTR(w.as_ptr()), &mut out, &mut len)
                .as_bool()
                .then_some((out, len as usize))
                .filter(|(p, n)| !p.is_null() && *n > 0)
        };
        let Some((t, _)) = query(r"\VarFileInfo\Translation").filter(|(_, n)| *n >= 4) else {
            return Default::default();
        };
        let lang = std::slice::from_raw_parts(t.cast::<u16>(), 2);
        let get = |k: &str| {
            query(&format!(r"\StringFileInfo\{:04x}{:04x}\{k}", lang[0], lang[1]))
                .map(|(p, n)| unwide(std::slice::from_raw_parts(p.cast::<u16>(), n)).trim().to_string())
                .unwrap_or_default()
        };
        (get("FileDescription"), get("CompanyName"))
    }
}

/// The priority class of a process and of its drive work, as Task Manager and its makers call them.
pub fn priorities(pid: u32) -> (String, String) {
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    }
    const IO_PRIORITY: u32 = 33;
    let na = || "n/a".to_string();
    let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return (na(), na()) };
    let mut io = u32::MAX;
    // SAFETY: a valid handle, and a buffer of the size Windows expects for this question.
    let (class, ok) =
        unsafe { (GetPriorityClass(h.0), NtQueryInformationProcess(h.0, IO_PRIORITY, (&raw mut io).cast(), 4, std::ptr::null_mut())) };
    let class = match PROCESS_CREATION_FLAGS(class) {
        IDLE_PRIORITY_CLASS => "low",
        BELOW_NORMAL_PRIORITY_CLASS => "below normal",
        NORMAL_PRIORITY_CLASS => "normal",
        ABOVE_NORMAL_PRIORITY_CLASS => "above normal",
        HIGH_PRIORITY_CLASS => "high",
        REALTIME_PRIORITY_CLASS => "realtime",
        _ => "n/a",
    };
    let io = match (ok, io) {
        (0, 0) => "very low",
        (0, 1) => "low",
        (0, 2) => "normal",
        (0, 3) => "high",
        _ => "n/a",
    };
    (class.into(), io.into())
}

/// Processes whose windows are all minimised.
pub fn minimised() -> HashSet<u32> {
    type Both = [HashSet<u32>; 2];
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the pair passed below, alive for the whole enumeration.
        unsafe {
            let small = IsIconic(h).as_bool();
            // Many programs have windows without a title that nobody ever sees.
            if IsWindowVisible(h).as_bool() && (small || GetWindowTextLengthW(h) > 0) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                (&mut *(out.0 as *mut Both))[small as usize].insert(pid);
            }
        }
        true.into()
    }
    let mut set = Both::default();
    // SAFETY: the callback only runs during this call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut set as isize));
    }
    let [open, small] = set;
    &small - &open
}

/// The process whose window has the keyboard, or 0.
pub fn focused() -> u32 {
    let mut pid = 0;
    // SAFETY: a stale window handle only makes the call fail.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid
}

/// Titles of visible top-level windows, by process id.
pub fn window_titles() -> HashMap<u32, String> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the map passed below, alive for the whole enumeration.
        unsafe {
            let map = &mut *(out.0 as *mut HashMap<u32, String>);
            if IsWindowVisible(h).as_bool() {
                let mut t = [0u16; 128];
                let (n, mut pid) = (GetWindowTextW(h, &mut t), 0);
                GetWindowThreadProcessId(h, Some(&mut pid));
                if n > 0 {
                    map.entry(pid).or_insert_with(|| unwide(&t));
                }
            }
        }
        true.into()
    }
    let mut map = HashMap::new();
    // SAFETY: the callback only runs during this call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut map as isize));
    }
    map
}

/// Milliseconds between two ticks of the system timer now, and at rest.
pub fn timer() -> Option<(f32, f32)> {
    let (mut slow, mut fast, mut now) = (0, 0, 0);
    // SAFETY: plain out pointers.
    let ok = unsafe { windows::Wdk::System::SystemInformation::NtQueryTimerResolution(&mut slow, &mut fast, &mut now) }.is_ok();
    (ok && now > 0).then_some((now as f32 / 1e4, slow as f32 / 1e4))
}

/// How many logical processors the PC has, also above 64.
pub fn processors() -> u32 {
    // SAFETY: a plain number in, a plain number out.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_itself() {
        let me = std::process::id();
        let all = super::list(true);
        let p = all.iter().find(|p| p.pid == me).expect("own process");
        assert!(p.mem > 100_000 && p.name.contains("triage"));
        assert!(super::path(me).unwrap().to_lowercase().contains("triage"));
        assert!(super::end(me, p.created + 1).is_err(), "a reused pid must not be ended");
    }
}
