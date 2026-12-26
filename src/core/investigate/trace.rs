//! The deep trace: what Windows' own events say about who works, who wakes and who reads what.
//!
//! It runs in the elevated helper. The recording is looked at when it is over, in two passes, because
//! Windows names most programs and files only at its end. Then it is deleted.

use super::configs::{is_config, private};
use super::scripts::is_script;
use crate::win::etw::{self, Event};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A place in a program, before anybody looked up its name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Spot {
    pub module: String,
    pub offset: u32,
    pub method: Option<Method>,
}

/// A .NET method.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    pub token: u32,
    /// The instruction before it was compiled, which leads to a line. .NET does not always tell.
    pub il: Option<u32>,
}

impl Spot {
    /// Whether it lies in a file of Windows every program calls and waits in. It says nothing about the cause.
    pub fn passes_on(&self) -> bool {
        const FILES: [&str; 14] = [
            "ntdll.dll",
            "win32u.dll",
            "kernel32.dll",
            "kernelbase.dll",
            "user32.dll",
            "advapi32.dll",
            "sechost.dll",
            "ucrtbase.dll",
            "msvcrt.dll",
            "wow64.dll",
            "wow64win.dll",
            "wow64cpu.dll",
            // Run programs for Intel and AMD on an ARM processor.
            "xtajit.dll",
            "xtajit64.dll",
        ];
        let name = self.module.rsplit('\\').next().unwrap_or_default();
        self.method.is_none() && FILES.iter().any(|f| f.eq_ignore_ascii_case(name))
    }
}

/// How a process used a file or a key of the registry.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Use {
    pub name: String,
    pub opens: u32,
    pub reads: u32,
    pub writes: u32,
    pub read_bytes: u64,
    pub write_bytes: u64,
    /// Seconds since the start, up to 2,000.
    pub times: Vec<f32>,
    /// The code that did it most often.
    pub by: Option<Spot>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Wakes {
    pub tid: u32,
    pub count: u32,
    /// Where it goes on when it wakes.
    pub by: Vec<(Spot, u32)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    /// Looks at the processors that found this process, a thousand a second for each processor.
    pub samples: u32,
    pub hot: Vec<(Spot, u32)>,
    pub wakes: Vec<Wakes>,
    pub files: Vec<Use>,
    pub keys: Vec<Use>,
    /// Bytes sent and received, and when.
    pub net: (u64, u64),
    pub net_times: Vec<f32>,
    /// Pictures it finished.
    pub pictures: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Traced {
    pub seconds: f32,
    pub events: u64,
    /// Events that did not fit in the buffers.
    pub lost: u32,
    /// Bytes of both recordings.
    pub size: u64,
    /// Seconds it took to look at them.
    pub reading: f32,
    pub list: Vec<Process>,
    /// (driver, percent of one processor, interrupts a second)
    pub drivers: Vec<(String, f32, f32)>,
    /// (process, script) that PowerShell reported.
    pub scripts: Vec<(u32, String)>,
    /// What keeps the PC awake, as Windows words it.
    pub requests: Vec<String>,
    /// (name, question) of what Windows does by itself when something happens.
    pub subscriptions: Vec<(String, String)>,
}

/// Reads numbers and texts out of an event. Nothing beyond its end.
struct Data<'a>(&'a [u8]);

impl Data<'_> {
    fn n<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at + N)?.try_into().ok()
    }
    fn u16(&self, at: usize) -> Option<u16> {
        self.n(at).map(u16::from_le_bytes)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        self.n(at).map(u32::from_le_bytes)
    }
    fn u64(&self, at: usize) -> Option<u64> {
        self.n(at).map(u64::from_le_bytes)
    }
    /// A text, and where the next field begins.
    fn text(&self, at: usize) -> Option<(String, usize)> {
        let w: Vec<u16> = self.0.get(at..)?.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
        Some((String::from_utf16_lossy(&w), at + w.len() * 2 + 2))
    }
}

struct Image {
    base: u64,
    size: u64,
    path: String,
}

struct Code {
    size: u32,
    module: u64,
    id: u64,
    token: u32,
    name: String,
}

/// Everything that has a name, from the first pass.
struct Names {
    /// (device, drive), such as ("\Device\HarddiskVolume3", "C:").
    drives: Vec<(String, String)>,
    windows: String,
    images: HashMap<u32, Vec<Image>>,
    threads: HashMap<u32, u32>,
    files: HashMap<u64, String>,
    keys: HashMap<u64, String>,
    code: HashMap<u32, BTreeMap<u64, Code>>,
    modules: HashMap<(u32, u64), String>,
    /// (native offset, offset in the .NET instructions)
    maps: HashMap<(u32, u64), Vec<(u32, u32)>>,
    first: i64,
    last: i64,
}

/// The upper half of all addresses belongs to the kernel.
const KERNEL: u64 = 1 << 63;

impl Names {
    fn new(drives: Vec<(String, String)>, windows: &Path) -> Self {
        Names {
            drives,
            windows: windows.to_string_lossy().to_lowercase() + "\\",
            images: HashMap::new(),
            threads: HashMap::new(),
            files: HashMap::new(),
            keys: HashMap::new(),
            code: HashMap::new(),
            modules: HashMap::new(),
            maps: HashMap::new(),
            first: i64::MAX,
            last: 0,
        }
    }

    /// A path as people know it.
    fn path(&self, p: &str) -> String {
        for (device, drive) in &self.drives {
            if let Some(r) = p.get(..device.len()).filter(|x| x.eq_ignore_ascii_case(device)).map(|_| &p[device.len()..])
                && r.starts_with('\\')
            {
                return format!("{drive}{r}");
            }
        }
        match p.get(..12) {
            Some(x) if x.eq_ignore_ascii_case(r"\SystemRoot\") => format!("{}{}", self.windows, &p[12..]),
            _ => p.trim_start_matches(r"\??\").into(),
        }
    }

    fn add(&mut self, e: &Event) -> Option<()> {
        let d = Data(e.data);
        // The header of the file has a time of its own.
        if [etw::PERF, etw::THREAD, etw::FILE].contains(&e.provider) {
            (self.first, self.last) = (self.first.min(e.time), self.last.max(e.time));
        }
        match (e.provider, e.op, e.id) {
            (etw::IMAGE, 2..=4 | 10, _) => {
                let (base, size, pid) = (d.u64(0)?, d.u64(8)?, d.u32(16)?);
                let path = self.path(&d.text(56)?.0);
                // The same module is told when it is loaded and at the end.
                let list = self.images.entry(if base >= KERNEL { 0 } else { pid }).or_default();
                if !list.iter().any(|i| i.base == base) {
                    list.push(Image { base, size, path });
                }
            }
            (etw::THREAD, 1..=4, _) => drop(self.threads.insert(d.u32(4)?, d.u32(0)?)),
            (etw::FILE, 0 | 32 | 35 | 36, _) => {
                let p = self.path(&d.text(8)?.0);
                if !p.is_empty() {
                    self.files.insert(d.u64(0)?, p);
                }
            }
            (etw::REGISTRY, 22 | 24 | 25, _) => drop(self.keys.insert(d.u64(16)?, d.text(24)?.0)),
            (etw::DOTNET, _, 143) | (etw::DOTNET_END, _, 143 | 144) => {
                let (space, next) = d.text(36)?;
                let name = format!("{space}.{}", d.text(next)?.0);
                let c = Code { id: d.u64(0)?, module: d.u64(8)?, size: d.u32(24)?, token: d.u32(28)?, name };
                self.code.entry(e.pid).or_default().insert(d.u64(16)?, c);
            }
            (etw::DOTNET, _, 152) | (etw::DOTNET_END, _, 153 | 154) => drop(self.modules.insert((e.pid, d.u64(0)?), d.text(24)?.0)),
            (etw::DOTNET, _, 190) | (etw::DOTNET_END, _, 149 | 150) => {
                let n = d.u16(17)? as usize;
                let list = (0..n).filter_map(|i| Some((d.u32(19 + (n + i) * 4)?, d.u32(19 + i * 4)?)));
                // Offsets at the very top mark the code around a method.
                let mut list: Vec<(u32, u32)> = list.filter(|x| x.1 < 0xFFFF_FFF0).collect();
                list.sort_unstable();
                self.maps.insert((e.pid, d.u64(0)?), list);
            }
            _ => {}
        }
        Some(())
    }

    fn finish(&mut self) {
        self.images.values_mut().for_each(|v| v.sort_by_key(|i| i.base));
    }

    fn image(&self, pid: u32, at: u64) -> Option<&Image> {
        let v = self.images.get(&if at >= KERNEL { 0 } else { pid })?;
        let i = v.partition_point(|i| i.base <= at).checked_sub(1)?;
        Some(&v[i]).filter(|i| at - i.base < i.size)
    }

    fn spot(&self, pid: u32, at: u64) -> Option<Spot> {
        if let Some((start, c)) = self.code.get(&pid).and_then(|c| c.range(..=at).next_back())
            && at - start < c.size as u64
        {
            let off = (at - start) as u32;
            let il = self.maps.get(&(pid, c.id)).and_then(|m| Some(m[m.partition_point(|x| x.0 <= off).checked_sub(1)?].1));
            let module = self.modules.get(&(pid, c.module)).cloned().unwrap_or_default();
            let method = Method { name: c.name.clone(), token: c.token, il };
            return Some(Spot { module, offset: 0, method: Some(method) });
        }
        let i = self.image(pid, at)?;
        Some(Spot { module: i.path.clone(), offset: (at - i.base) as u32, method: None })
    }

    /// Whether a module is the program's own, and not a part of Windows or .NET every program uses.
    fn own(&self, module: &str) -> bool {
        let m = module.to_lowercase();
        !m.is_empty() && !m.starts_with(&self.windows) && !m.contains(r"\dotnet\shared\") && !m.contains(r"\windowsapps\microsoft.net")
    }

    /// The place a list of callers stands for: the innermost one in the program's own code, or in a part
    /// of Windows with a job of its own, or the innermost of all. Every address but the first is where a
    /// call returns to.
    fn caller(&self, pid: u32, stack: impl Iterator<Item = u64>, exact: bool) -> Option<Spot> {
        let (mut first, mut part) = (None, None);
        for (i, at) in stack.enumerate() {
            let at = if i == 0 && exact { at } else { at.saturating_sub(1) };
            let Some(s) = self.spot(pid, at) else { continue };
            if self.own(&s.module) {
                return Some(s);
            }
            if !s.passes_on() {
                part.get_or_insert(s);
            } else {
                first.get_or_insert(s);
            }
        }
        part.or(first)
    }
}

/// What a list of callers belongs to.
#[derive(Clone, Copy)]
enum For {
    Sample,
    Wake(u32),
    File(u32),
    Key(u32),
}

#[derive(Default)]
struct Acc {
    samples: u32,
    hot: HashMap<Spot, u32>,
    wakes: HashMap<u32, (u32, HashMap<Spot, u32>)>,
    files: HashMap<u32, (Use, HashMap<Spot, u32>)>,
    keys: HashMap<u32, (Use, HashMap<Spot, u32>)>,
    net: (u64, u64),
    net_times: Vec<f32>,
    pictures: u32,
}

const TIMES: usize = 2000;

/// The second pass.
struct Count<'a> {
    n: &'a Names,
    ticks: f64,
    texts: Vec<String>,
    ids: HashMap<String, u32>,
    open: HashMap<u64, u32>,
    /// Events that wait for their callers: (time, thread) and when they came.
    pending: HashMap<(i64, u32), (u32, For)>,
    waiting: HashSet<u32>,
    list: HashMap<u32, Acc>,
    drivers: HashMap<String, (f64, u32)>,
    scripts: Vec<(u32, String)>,
    events: u64,
}

impl Count<'_> {
    fn id(&mut self, s: String) -> u32 {
        if let Some(i) = self.ids.get(&s) {
            return *i;
        }
        let i = self.texts.len() as u32;
        self.texts.push(s.clone());
        self.ids.insert(s, i);
        i
    }
    fn at(&self, t: i64) -> f32 {
        ((t - self.n.first) as f64 / self.ticks) as f32
    }
    fn wait(&mut self, time: i64, tid: u32, pid: u32, what: For) {
        // The callers follow within moments. What is left after that never gets any.
        if self.pending.len() > 200_000 {
            let old = time - (self.ticks * 2.0) as i64;
            self.pending.retain(|k, _| k.0 > old);
        }
        self.pending.insert((time, tid), (pid, what));
    }

    fn add(&mut self, e: &Event) -> Option<()> {
        self.events += 1;
        let d = Data(e.data);
        let now = self.at(e.time);
        match (e.provider, e.op, e.id) {
            (etw::PERF, 46, _) => {
                let tid = d.u32(8)?;
                let pid = *self.n.threads.get(&tid).filter(|p| tid != 0 && **p != 0)?;
                self.list.entry(pid).or_default().samples += 1;
                self.wait(e.time, tid, pid, For::Sample);
            }
            // Interrupts, and the work they leave for right after.
            (etw::PERF, 66..=69, _) => {
                let (began, routine) = (d.u64(0)? as i64, d.u64(8)?);
                let name = self.n.image(0, routine).map_or("unknown", |i| i.path.rsplit('\\').next().unwrap_or(&i.path));
                let x = self.drivers.entry(name.to_lowercase()).or_default();
                x.0 += ((e.time - began).max(0) as f64 / self.ticks).min(1.0);
                x.1 += 1;
            }
            (etw::THREAD, 36, _) => {
                let (new, old, state) = (d.u32(0)?, d.u32(4)?, *e.data.get(14)?);
                const WAITING: u8 = 5;
                if state == WAITING {
                    self.waiting.insert(old);
                } else {
                    self.waiting.remove(&old);
                }
                if new != 0 && self.waiting.remove(&new) {
                    let pid = *self.n.threads.get(&new)?;
                    self.list.entry(pid).or_default().wakes.entry(new).or_default().0 += 1;
                    self.wait(e.time, new, pid, For::Wake(new));
                }
            }
            (etw::FILE, 64, _) => {
                let (object, tid) = (d.u64(8)?, d.u32(16)?);
                let id = self.id(self.n.path(&d.text(32)?.0));
                self.open.insert(object, id);
                self.used(e.time, tid, id, For::File(id), |u| u.opens += 1);
            }
            (etw::FILE, 67 | 68, _) => {
                let (object, key, tid, size) = (d.u64(16)?, d.u64(24)?, d.u32(32)?, d.u32(36)?);
                let id = match self.n.files.get(&key) {
                    Some(p) => self.id(p.clone()),
                    None => *self.open.get(&object)?,
                };
                let write = e.op == 68;
                self.used(e.time, tid, id, For::File(id), |u| {
                    if write {
                        (u.writes, u.write_bytes) = (u.writes + 1, u.write_bytes + size as u64);
                    } else {
                        (u.reads, u.read_bytes) = (u.reads + 1, u.read_bytes + size as u64);
                    }
                });
            }
            // Opening a key names it from an open one. Reading a value names the value.
            (etw::REGISTRY, 11 | 14 | 16, _) => {
                let (handle, name) = (d.u64(16)?, d.text(24)?.0);
                let key = self.n.keys.get(&handle).map_or("", String::as_str);
                let full = [key, name.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\\");
                if full.is_empty() {
                    return None;
                }
                // A value that is written changes its key as well.
                if e.op == 14 && !key.is_empty() {
                    let id = self.id(key.to_string());
                    self.used(e.time, e.tid, id, For::Key(id), |u| u.writes += 1);
                }
                let id = self.id(full);
                self.used(e.time, e.tid, id, For::Key(id), |u| match e.op {
                    11 => u.opens += 1,
                    14 => u.writes += 1,
                    _ => u.reads += 1,
                });
            }
            (etw::TCP | etw::UDP, 10 | 11 | 26 | 27, _) => {
                let (pid, size) = (d.u32(0)?, d.u32(4)? as u64);
                let a = self.list.entry(pid).or_default();
                if matches!(e.op, 10 | 26) {
                    a.net.0 += size
                } else {
                    a.net.1 += size
                }
                if a.net_times.len() < TIMES {
                    a.net_times.push(now);
                }
            }
            (etw::DXGI, _, 42) | (etw::D3D9, _, 1) => self.list.entry(e.pid).or_default().pictures += 1,
            (etw::POWERSHELL | etw::PWSH, _, 4104) => {
                let (_, next) = d.text(8)?;
                let path = d.text(d.text(next)?.1)?.0;
                if !path.is_empty() && !self.scripts.iter().any(|s| s.0 == e.pid && s.1 == path) {
                    self.scripts.push((e.pid, path));
                }
            }
            (etw::STACK, 32, _) => {
                let (time, tid) = (d.u64(0)? as i64, d.u32(12)?);
                let stack = e.data.get(16..)?.as_chunks().0.iter().map(|c| u64::from_le_bytes(*c));
                // The kernel's part comes first and on its own, and says little about a program.
                let user: Vec<u64> = stack.skip_while(|a| *a >= KERNEL).collect();
                if user.is_empty() {
                    return None;
                }
                let (pid, what) = self.pending.remove(&(time, tid))?;
                // The address where a sample hit is exact only without a kernel part before it.
                let exact = matches!(what, For::Sample) && user.len() * 8 + 16 == e.data.len();
                let s = self.n.caller(pid, user.into_iter(), exact)?;
                let a = self.list.get_mut(&pid)?;
                let to = match what {
                    For::Sample => &mut a.hot,
                    For::Wake(t) => &mut a.wakes.get_mut(&t)?.1,
                    For::File(i) => &mut a.files.get_mut(&i)?.1,
                    For::Key(i) => &mut a.keys.get_mut(&i)?.1,
                };
                *to.entry(s).or_default() += 1;
            }
            _ => {}
        }
        Some(())
    }

    fn used(&mut self, time: i64, tid: u32, id: u32, what: For, f: impl FnOnce(&mut Use)) {
        let Some(pid) = self.n.threads.get(&tid).copied().filter(|p| *p != 0) else { return };
        let now = self.at(time);
        let a = self.list.entry(pid).or_default();
        let u = &mut if matches!(what, For::Key(_)) { &mut a.keys } else { &mut a.files }.entry(id).or_default().0;
        f(u);
        if u.times.len() < TIMES {
            u.times.push(now);
        }
        self.wait(time, tid, pid, what);
    }

    fn finish(self) -> Traced {
        let seconds = ((self.n.last - self.n.first).max(1) as f64 / self.ticks) as f32;
        let texts = self.texts;
        let uses = |m: HashMap<u32, (Use, HashMap<Spot, u32>)>, most: usize| {
            let mut v: Vec<Use> = m
                .into_iter()
                .map(|(id, (u, by))| Use { name: texts[id as usize].clone(), by: top(by, 1).pop().map(|x| x.0), ..u })
                // What is private stays so, its name too.
                .filter(|u| !private(Path::new(&u.name)))
                .collect();
            // Settings and scripts matter however seldom they are read.
            let matters = |u: &Use| is_config(Path::new(&u.name)) || is_script(Path::new(&u.name));
            v.sort_by_key(|u| std::cmp::Reverse((matters(u), u.opens + u.reads + u.writes)));
            let wanted = v.iter().filter(|u| matters(u)).count().min(most);
            // Both kinds get their share.
            let rest = v.split_off(wanted.max(v.iter().filter(|u| matters(u)).count()).min(v.len()));
            v.truncate(most);
            v.extend(rest.into_iter().take(most));
            v
        };
        let mut list: Vec<Process> = self
            .list
            .into_iter()
            .filter(|a| a.0 != std::process::id())
            .map(|(pid, a)| {
                let mut wakes: Vec<Wakes> = a.wakes.into_iter().map(|(tid, (count, by))| Wakes { tid, count, by: top(by, 5) }).collect();
                wakes.sort_by_key(|w| std::cmp::Reverse(w.count));
                wakes.truncate(20);
                Process {
                    pid,
                    samples: a.samples,
                    hot: top(a.hot, 1000),
                    wakes,
                    files: uses(a.files, 60),
                    keys: uses(a.keys, 30),
                    net: a.net,
                    net_times: a.net_times,
                    pictures: a.pictures,
                }
            })
            .collect();
        list.sort_by_key(|p| std::cmp::Reverse(p.samples));
        let mut drivers: Vec<(String, f32, f32)> =
            self.drivers.into_iter().map(|(n, (t, c))| (n, t as f32 / seconds * 100.0, c as f32 / seconds)).collect();
        drivers.sort_by(|a, b| b.1.total_cmp(&a.1));
        drivers.truncate(12);
        Traced { seconds, events: self.events, list, drivers, scripts: self.scripts, ..Default::default() }
    }
}

fn top(m: HashMap<Spot, u32>, most: usize) -> Vec<(Spot, u32)> {
    let mut v: Vec<(Spot, u32)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(most);
    v
}

/// Something that plays all events to a closure, as often as asked. Returns the ticks of a second.
type Play<'a> = &'a dyn Fn(&mut dyn FnMut(&Event)) -> Result<i64, String>;

fn analyse(play: Play, drives: Vec<(String, String)>, windows: &Path) -> Result<Traced, String> {
    let mut n = Names::new(drives, windows);
    let ticks = play(&mut |e| {
        n.add(e);
    })?;
    n.finish();
    let mut c = Count {
        n: &n,
        ticks: ticks as f64,
        texts: vec![],
        ids: HashMap::new(),
        open: HashMap::new(),
        pending: HashMap::new(),
        waiting: HashSet::new(),
        list: HashMap::new(),
        drivers: HashMap::new(),
        scripts: vec![],
        events: 0,
    };
    play(&mut |e| {
        c.add(e);
    })?;
    Ok(c.finish())
}

/// Records until the time is over or `go` says no, looks at it, and deletes it. Needs an administrator.
pub fn record(dir: &Path, seconds: u32, go: &mut dyn FnMut() -> bool) -> Result<Traced, String> {
    let room = crate::win::disks::space(&dir.to_string_lossy()).map_or(0, |s| s.0);
    let need = (etw::KERNEL_MB + etw::APPS_MB) as u64 + 1024;
    if room < need << 20 {
        return Err(format!("the deep trace needs {} GB of free space on the Windows drive", need.div_ceil(1024)));
    }
    let mut kernel = etw::Session::kernel(dir)?;
    // Without this part the rest still says a lot.
    let mut apps = etw::Session::apps(dir).ok();
    let end = Instant::now() + Duration::from_secs(seconds as u64);
    while Instant::now() < end && go() {
        // Longer pauses keep Triage itself out of the recording.
        std::thread::sleep(Duration::from_millis(200));
    }
    kernel.stop();
    if let Some(a) = &mut apps {
        a.name_dotnet();
        // Programs tell the names one after the other. Nothing says when the last one is done.
        std::thread::sleep(Duration::from_millis(2500));
        a.stop();
    }
    let begin = Instant::now();
    let files: Vec<PathBuf> = [Some(&kernel), apps.as_ref()].into_iter().flatten().map(|s| s.file.clone()).collect();
    let size = files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    let play = |each: &mut dyn FnMut(&Event)| {
        let ticks = etw::read(&files[0], each)?;
        files.get(1).map(|f| etw::read(f, each));
        Ok(ticks)
    };
    let mut t = analyse(&play, crate::win::disks::devices(), &crate::core::paths::env_dir("SystemRoot"))?;
    (t.size, t.lost, t.reading) = (size, kernel.lost + apps.as_ref().map_or(0, |a| a.lost), begin.elapsed().as_secs_f32());
    t.requests = crate::win::power::requests();
    let rows = crate::win::wmi::query(r"ROOT\subscription", "SELECT Name, Query FROM __EventFilter", &["Name", "Query"]);
    t.subscriptions = rows.into_iter().map(|mut r| (r.remove(0), r.remove(0))).collect();
    Ok(t)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use windows::core::GUID;

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// Provider, old kind, new kind, time, process, thread and data.
    type Row = (GUID, u8, u16, i64, u32, u32, Vec<u8>);

    #[derive(Default)]
    struct Tape(Vec<Row>);

    impl Tape {
        fn add(&mut self, g: GUID, op: u8, time: i64, tid: u32, parts: &[&[u8]]) {
            self.0.push((g, op, 0, time, 0, tid, parts.concat()));
        }
        fn new_kind(&mut self, g: GUID, id: u16, time: i64, pid: u32, parts: &[&[u8]]) {
            self.0.push((g, 0, id, time, pid, 1, parts.concat()));
        }
        fn stack(&mut self, time: i64, pid: u32, tid: u32, at: &[u64]) {
            let at: Vec<u8> = at.iter().flat_map(|a| a.to_le_bytes()).collect();
            self.add(etw::STACK, 32, time, 0, &[&time.to_le_bytes(), &pid.to_le_bytes(), &tid.to_le_bytes(), &at]);
        }
        fn switch(&mut self, time: i64, new: u32, old: u32) {
            self.add(etw::THREAD, 36, time, 0, &[&new.to_le_bytes(), &old.to_le_bytes(), &[0, 0, 0, 0, 0, 0, 5, 0], &[0; 8]]);
        }
        fn image(&mut self, base: u64, pid: u32, path: &str) {
            let rest = [0u8; 36];
            self.add(etw::IMAGE, 4, 900, 0, &[&base.to_le_bytes(), &0x10000u64.to_le_bytes(), &pid.to_le_bytes(), &rest, &wide(path)]);
        }
    }

    const PID: u32 = 40;
    const TID: u32 = 41;

    /// A made-up recording of one second with 1,000 ticks, of a program that asks a file, a key and
    /// the network every 100 ticks. The names come last, as in real ones.
    pub fn traced() -> Traced {
        let mut t = Tape::default();
        let (exe, dll, managed) = (0x1000_0000u64, 0x7000_0000u64, 0x5000_0000u64);
        for i in 0..10i64 {
            let now = i * 100;
            t.switch(now, TID, 0);
            t.stack(now, PID, TID, &[dll + 5, exe + 0x101]);
            let open = [0u64.to_le_bytes(), 77u64.to_le_bytes()].concat();
            let path = wide(r"\Device\HarddiskVolume3\Apps\feed\config.yaml");
            t.add(etw::FILE, 64, now + 1, TID, &[&open, &TID.to_le_bytes(), &[0; 12], &path]);
            t.stack(now + 1, PID, TID, &[KERNEL + 1, KERNEL + 2]);
            t.stack(now + 1, PID, TID, &[dll + 9, exe + 0x201]);
            let read = [0u64, 0, 77, 0].map(u64::to_le_bytes).concat();
            t.add(etw::FILE, 67, now + 2, TID, &[&read, &TID.to_le_bytes(), &512u32.to_le_bytes(), &[0; 4]]);
            t.add(etw::REGISTRY, 16, now + 3, TID, &[&[0; 16], &9u64.to_le_bytes(), &wide("Speed")]);
            t.add(etw::REGISTRY, 14, now + 3, TID, &[&[0; 16], &8u64.to_le_bytes(), &wide("Count")]);
            t.add(etw::TCP, 10, now + 4, 0, &[&PID.to_le_bytes(), &100u32.to_le_bytes(), &[0; 12]]);
            for k in 5..9 {
                t.add(etw::PERF, 46, now + k, 0, &[&(dll + 1).to_le_bytes(), &TID.to_le_bytes(), &[1, 0, 0, 0]]);
                // Half of the samples hit a .NET method, the others the program itself through Windows.
                let at = if k % 2 == 0 { [managed + 0x22, exe] } else { [dll + 1, exe + 0x301] };
                t.stack(now + k, PID, TID, &at);
            }
            t.add(etw::PERF, 68, now + 10, 0, &[&(now + 9).to_le_bytes(), &(KERNEL + 0x20_0010).to_le_bytes()]);
            t.switch(now + 11, 0, TID);
            t.new_kind(etw::DXGI, 42, now + 12, PID, &[&[0; 16]]);
        }
        t.add(etw::THREAD, 4, 901, 0, &[&PID.to_le_bytes(), &TID.to_le_bytes(), &[0; 40]]);
        t.add(etw::REGISTRY, 25, 902, 0, &[&[0; 16], &9u64.to_le_bytes(), &wide(r"\REGISTRY\MACHINE\Feed")]);
        t.add(etw::REGISTRY, 25, 902, 0, &[&[0; 16], &8u64.to_le_bytes(), &wide(r"\REGISTRY\MACHINE\Mine")]);
        t.image(exe, PID, r"\Device\HarddiskVolume3\Apps\feed\feed.exe");
        t.image(dll, PID, r"\Device\HarddiskVolume3\Windows\System32\ntdll.dll");
        t.image(KERNEL + 0x20_0000, 0, r"\SystemRoot\System32\drivers\toy.sys");
        let m = |v: &[u64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let sizes = [0x80u32, 0x0600_0001, 0].map(u32::to_le_bytes).concat();
        t.new_kind(etw::DOTNET_END, 144, 903, PID, &[&m(&[5, 6, managed]), &sizes, &wide("Feed.Disk"), &wide("Refresh"), &wide("")]);
        t.new_kind(etw::DOTNET_END, 154, 904, PID, &[&m(&[6, 0]), &[0; 8], &wide(r"C:\Apps\feed\feed.dll"), &wide("")]);
        let map = [0u32, 7, 0xFFFF_FFFE, 0, 0x20, 0x40].map(u32::to_le_bytes).concat();
        t.new_kind(etw::DOTNET_END, 150, 905, PID, &[&m(&[5, 0]), &[0], &3u16.to_le_bytes(), &map]);
        t.new_kind(etw::POWERSHELL, 4104, 906, PID, &[&[0; 8], &wide("secret text"), &wide("id"), &wide(r"C:\Apps\x.ps1")]);
        // Cut off in the middle: nobody may stumble over it.
        for g in [etw::PERF, etw::STACK, etw::IMAGE, etw::THREAD, etw::FILE, etw::REGISTRY, etw::TCP, etw::DOTNET] {
            for op in 0..=70 {
                t.0.push((g, op, 143 + op as u16, 907, PID, TID, vec![0; 11]));
            }
        }
        let play = |each: &mut dyn FnMut(&Event)| {
            for (g, op, id, time, pid, tid, data) in &t.0 {
                each(&Event { provider: *g, op: *op, id: *id, time: *time, pid: *pid, tid: *tid, data });
            }
            Ok(1000)
        };
        analyse(&play, vec![(r"\Device\HarddiskVolume3".into(), "C:".into())], Path::new(r"C:\Windows")).unwrap()
    }

    /// The innermost caller is where every program waits. The one behind it says more.
    #[test]
    fn waiting_inside_windows_is_not_the_place() {
        let mut n = Names::new(vec![(r"\Device\HarddiskVolume3".into(), "C:".into())], Path::new(r"C:\Windows"));
        let files = [(0x1000u64, "ntdll.dll"), (0x2000, "dwmcore.dll"), (0x3000, "KERNEL32.DLL")];
        for (base, name) in files {
            n.images.entry(1).or_default().push(Image { base, size: 0x1000, path: format!(r"C:\Windows\System32\{name}") });
        }
        let ends = |stack: &[u64]| n.caller(1, stack.iter().copied(), true).unwrap().module;
        assert!(ends(&[0x1010, 0x2010, 0x3010]).ends_with("dwmcore.dll"));
        assert!(ends(&[0x1010, 0x3010]).ends_with("ntdll.dll"));
    }

    #[test]
    fn a_recording_says_who_did_what() {
        let t = traced();
        let p = t.list.iter().find(|p| p.pid == PID).unwrap();
        assert_eq!((p.samples, p.net, p.pictures), (40, (1000, 0), 10));
        let native = Spot { module: r"C:\Apps\feed\feed.exe".into(), offset: 0x300, method: None };
        let dotnet = Method { name: "Feed.Disk.Refresh".into(), token: 0x0600_0001, il: Some(7) };
        assert_eq!(p.hot.len(), 2, "{:?}", p.hot);
        assert!(
            p.hot.contains(&(native, 20))
                && p.hot.contains(&(Spot { module: r"C:\Apps\feed\feed.dll".into(), offset: 0, method: Some(dotnet) }, 20))
        );
        let f = &p.files[0];
        assert_eq!((f.name.as_str(), f.opens, f.reads, f.read_bytes), (r"C:\Apps\feed\config.yaml", 10, 10, 5120));
        assert_eq!(f.by.as_ref().unwrap().offset, 0x200, "the kernel's part of the callers comes first");
        let key = |n: &str| p.keys.iter().find(|k| k.name == n).map(|k| (k.reads, k.writes));
        assert_eq!(key(r"\REGISTRY\MACHINE\Feed\Speed"), Some((10, 0)));
        assert_eq!((key(r"\REGISTRY\MACHINE\Mine"), key(r"\REGISTRY\MACHINE\Mine\Count")), (Some((0, 10)), Some((0, 10))));
        // The first time nobody saw it go to sleep.
        assert_eq!((p.wakes[0].tid, p.wakes[0].count, p.wakes[0].by[0].0.offset), (TID, 9, 0x100));
        assert_eq!(t.drivers[0].0, "toy.sys");
        assert_eq!(t.scripts, [(PID, r"C:\Apps\x.ps1".to_string())]);
        assert!((t.seconds - 0.911).abs() < 0.001, "{}", t.seconds);
    }

    #[test]
    fn the_period_of_a_poll_is_in_it() {
        let t = traced();
        let p = t.list.iter().find(|p| p.pid == PID).unwrap();
        let times: Vec<f64> = p.keys[0].times.iter().map(|x| *x as f64).collect();
        let c = super::super::cadence::find(&times, 0.001).unwrap();
        assert!((c.period - 0.1).abs() < 0.001, "{c:?}");
    }
}
