//! The folder press: finds big folders that nobody used for a long time, and compresses them with the
//! compression that Windows has for programs. Everything in them works as before, and undo unpacks them.
//!
//! What counts as use: a file that was changed, added or opened, a program that Windows remembers
//! starting, and a program that Triage itself saw running from there (`used.json`).

use super::bench::Rng;
use super::changes::{Kind, Log};
use super::delete::{Guard, inside, real_path, same};
use super::fix::{Outcome, note};
use super::fmt::{count, size};
use super::paths::{Paths, env_dir, replace_file};
use super::scan::Control;
use crate::win::dirs::{self, Entry};
use crate::win::press::{BLOCK, Open, Trial};
use crate::win::{self, disks, procs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows::Win32::Storage::FileSystem::*;

pub const DAY: i64 = 86_400;
const MB: u64 = 1 << 20;
/// Smaller folders and smaller gains are not worth a question.
const LEAST: u64 = 500 * MB;
const GAIN: u64 = 100 * MB;
/// Windows stores files in pieces of this size, so a smaller file cannot shrink.
const PIECE: u64 = 4096;

/// What is packed already, so that trying it only costs time.
const DENSE: [&str; 46] = [
    "7z", "aac", "apk", "avi", "avif", "br", "bz2", "cab", "crx", "docx", "flac", "gif", "gz", "heic", "jar", "jpeg", "jpg", "lz4", "lzma",
    "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "mpg", "msix", "nupkg", "ogg", "opus", "png", "pptx", "rar", "tgz", "vsix", "webm", "webp",
    "whl", "wma", "wmv", "woff2", "xlsx", "xz", "zip", "zst", "wem",
];
/// What something writes to all the time or in place, and what starts before Windows can unpack it.
const ALIVE: [&str; 14] = ["sys", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "pst", "ost", "db", "sqlite", "sqlite3", "mdf", "ldf", "log"];
/// Folders that only hold others, also when some files lie next to them.
const SHELVES: [&str; 14] = [
    "steam",
    "steamapps",
    "steamlibrary",
    "common",
    "games",
    "epic games",
    "gog games",
    "gog galaxy",
    "xboxgames",
    "riot games",
    "ubisoft game launcher",
    "ea games",
    "origin games",
    "programs",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    /// Space it takes now.
    pub bytes: u64,
    /// The part of it that can be compressed.
    pub fit: u64,
    pub files: u32,
    /// The last sign of use.
    pub used: i64,
    /// About how much smaller it would get.
    pub save: u64,
}

impl Folder {
    pub fn name(&self) -> String {
        short(&self.path)
    }
}

/// A folder with the one it is in, because "bin" or "9.1" alone says nothing.
fn short(p: &Path) -> String {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    match (p.parent().and_then(name), name(p)) {
        (Some(up), Some(n)) => format!(r"{up}\{n}"),
        (_, n) => n.unwrap_or_else(|| p.display().to_string()),
    }
}

/// What the last look found, in `shrink.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub time: i64,
    /// Folders untouched for so many days were wanted.
    pub days: u32,
    /// Where the most can be saved first.
    pub folders: Vec<Folder>,
    /// How many folders it looked at, and how many of the unused ones only administrators may change.
    pub seen: u32,
    pub denied: u32,
}

impl Look {
    fn file(paths: &Paths) -> PathBuf {
        paths.data.join("shrink.json")
    }
    pub fn load(paths: &Paths) -> Option<Look> {
        serde_json::from_str(&std::fs::read_to_string(Self::file(paths)).ok()?).ok()
    }
    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&paths.data)
            .and_then(|_| replace_file(&Self::file(paths), text))
            .map_err(|e| format!("the list of folders could not be saved: {e}"))
    }
    pub fn total(&self) -> u64 {
        self.folders.iter().map(|f| f.save).sum()
    }
}

/// Folders of programs that Triage saw running, and when it last did.
#[derive(Default, Serialize, Deserialize)]
pub struct Used {
    pub since: i64,
    seen: BTreeMap<String, i64>,
}

impl Used {
    fn file(paths: &Paths) -> PathBuf {
        paths.data.join("used.json")
    }
    pub fn load(paths: &Paths) -> Used {
        std::fs::read_to_string(Self::file(paths)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    /// Whether something is new. A day is exact enough, so the file is hardly ever written.
    fn add(&mut self, dirs: impl Iterator<Item = String>, now: i64) -> bool {
        let mut new = self.since == 0;
        if new {
            self.since = now;
        }
        for d in dirs {
            let t = self.seen.entry(d).or_default();
            if now - *t >= DAY {
                (*t, new) = (now, true);
            }
        }
        if new {
            self.seen.retain(|_, t| now - *t < 400 * DAY);
        }
        new
    }
}

/// Remembers which programs run now. Cheap enough for every few minutes.
pub fn note_running(paths: &Paths, now: i64) {
    let win = env_dir("SystemRoot");
    let dirs = running().into_iter().filter(|p| !inside(p, &win)).filter_map(|p| Some(p.parent()?.to_string_lossy().to_lowercase()));
    let mut u = Used::load(paths);
    if u.add(dirs, now)
        && let Ok(text) = serde_json::to_string(&u)
    {
        // Losing this only makes the next look a little less sure.
        let _ = std::fs::create_dir_all(&paths.data).and_then(|_| replace_file(&Used::file(paths), text));
    }
}

fn running() -> Vec<PathBuf> {
    let mut v: Vec<_> = procs::list(false).iter().filter_map(|p| procs::path(p.pid)).map(PathBuf::from).collect();
    v.sort();
    v.dedup();
    v
}

/// The drives this works on: built in, with the file system that can compress.
pub fn roots() -> Vec<PathBuf> {
    let ok = |v: &super::snapshot::Volume| !v.external && disks::fixed(v.letter) && win::press::supported(v.letter);
    let mut out: Vec<PathBuf> = disks::volumes().iter().filter(|v| ok(v)).map(|v| PathBuf::from(format!(r"{}:\", v.letter))).collect();
    // Programs installed for one user live in a hidden folder, which the search leaves out.
    out.push(env_dir("LOCALAPPDATA").join("Programs"));
    out
}

fn ending(name: &str) -> String {
    name.rsplit_once('.').map_or(String::new(), |e| e.1.to_lowercase())
}

/// A folder that can be looked into: no link, not hidden, not of the system, not kept in the cloud.
fn plain(e: &Entry) -> bool {
    let no =
        FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_ENCRYPTED.0;
    !e.link && e.attrs & no == 0
}

/// Whether compressing this file can help and does no harm.
fn fits(guard: &Guard, path: &Path, e: &Entry) -> bool {
    let no = FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0 | FILE_ATTRIBUTE_REPARSE_POINT.0;
    let end = ending(&e.name);
    !e.dir
        && plain(e)
        && e.attrs & no == 0
        && e.len > PIECE
        && !DENSE.contains(&end.as_str())
        && !ALIVE.contains(&end.as_str())
        && guard.allows(path).is_ok()
}

/// Visits everything below a folder, without following links. False when `f` stopped it.
fn walk(dir: &Path, f: &mut dyn FnMut(PathBuf, &Entry) -> bool) -> bool {
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in dirs::list(&d).unwrap_or_default() {
            let p = d.join(&e.name);
            if !f(p.clone(), &e) {
                return false;
            }
            if e.dir && plain(&e) {
                todo.push(p);
            }
        }
    }
    true
}

/// The folders that are looked at as one thing: a game, a program, a project.
fn units(guard: &Guard, root: &Path, never: &[PathBuf], ctl: &Control) -> Vec<PathBuf> {
    let (mut todo, mut out) = (vec![(root.to_path_buf(), 0)], vec![]);
    while let Some((d, depth)) = todo.pop() {
        if !ctl.go() {
            break;
        }
        for e in dirs::list(&d).unwrap_or_default() {
            let hidden = e.attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0;
            let p = d.join(&e.name);
            if !e.dir || hidden || !plain(&e) || e.name.starts_with(['.', '$']) {
                continue;
            }
            if guard.all.iter().chain(never).any(|a| inside(&p, a)) {
                continue;
            }
            // Something in it must stay as it is, or it is one of the user's own big folders.
            let holds = guard.all.iter().chain(&guard.itself).chain(never).any(|a| inside(a, &p));
            let shelf = || {
                let l = dirs::list(&p).unwrap_or_default();
                SHELVES.contains(&e.name.to_lowercase().as_str())
                    || l.iter().any(|x| x.dir) && !l.iter().any(|x| !x.dir && x.attrs & FILE_ATTRIBUTE_HIDDEN.0 == 0)
            };
            if depth < 9 && (holds || shelf()) {
                todo.push((p, depth + 1));
            } else if !holds {
                out.push(p);
            }
        }
    }
    out
}

/// The last time files were opened in earnest. A backup opens everything on one day, and the search of
/// Windows or a virus scanner a file here and there, which says nothing about the user.
fn opened(days: &HashMap<i64, (u32, i64)>, files: u32) -> i64 {
    let sweep = |n: u32| files >= 50 && n * 2 > files;
    let mut v: Vec<_> = days.values().filter(|d| !sweep(d.0)).collect();
    v.sort_by_key(|d| std::cmp::Reverse(d.1));
    let mut n = 0;
    let real = v.into_iter().find(|d| {
        n += d.0;
        n * 20 >= files
    });
    real.map_or(0, |d| d.1)
}

/// How many files are tried out for the estimate, and how many blocks altogether.
const FILES: usize = 48;
const BLOCKS: usize = 192;

/// Looks at one folder. `None` when it was used after `cutoff`, or is not worth it.
fn study(guard: &Guard, dir: &Path, used: &[(String, i64)], cutoff: i64, now: i64, ctl: &Control) -> Option<Result<Folder, ()>> {
    let base = format!(r"{}\", dir.to_string_lossy().trim_end_matches('\\').to_lowercase());
    let mut last = used.iter().filter(|u| u.0.starts_with(&base) || u.0 == base[..base.len() - 1]).map(|u| u.1).max().unwrap_or(0);
    if last >= cutoff {
        return None;
    }
    let mut f = Folder { path: dir.into(), bytes: 0, fit: 0, files: 0, used: 0, save: 0 };
    let (mut days, mut rng) = (HashMap::<i64, (u32, i64)>::new(), Rng(now as u64 | 1));
    // Large files count for more, so they are picked more often: the highest keys win.
    let mut picks: Vec<(f64, PathBuf, u64)> = Vec::new();
    let done = walk(dir, &mut |p, e| {
        if e.dir {
            return ctl.go();
        }
        // A clock that was wrong once must not keep a folder in use forever.
        let t = [e.written, e.made].into_iter().filter(|t| *t < now + DAY).max().unwrap_or(0);
        last = last.max(t);
        // Games that read with DirectStorage would lose that.
        if last >= cutoff || e.name.eq_ignore_ascii_case("dstorage.dll") {
            return false;
        }
        if e.read < now + DAY {
            let d = days.entry(e.read / DAY).or_default();
            *d = (d.0 + 1, d.1.max(e.read));
        }
        f.files += 1;
        f.bytes += e.bytes;
        if fits(guard, &p, e) {
            f.fit += e.bytes;
            let u = (rng.next() >> 11) as f64 / (1u64 << 53) as f64;
            let key = u.max(1e-300).ln() / e.len as f64;
            let low = (picks.len() >= FILES).then(|| (0..FILES).min_by(|a, b| picks[*a].0.total_cmp(&picks[*b].0)).unwrap());
            match low {
                None => picks.push((key, p, e.len)),
                Some(i) if picks[i].0 < key => picks[i] = (key, p, e.len),
                _ => {}
            }
        }
        true
    });
    f.used = last.max(opened(&days, f.files));
    if !done || f.used >= cutoff || f.fit < GAIN || f.bytes < LEAST {
        return None;
    }
    let (mut before, mut after, mut opened) = (0.0, 0.0, 0);
    let trial = Trial::new()?;
    let all = picks.len() < FILES;
    let mut buf = vec![0; BLOCK];
    for (_, p, len) in &picks {
        let Ok(o) = Open::new(p) else { continue };
        opened += 1;
        let (mut b, mut a) = (0, 0);
        for _ in 0..BLOCKS.div_ceil(picks.len()) {
            let at = rng.next() % len.div_ceil(BLOCK as u64) * BLOCK as u64;
            let n = o.read(at, &mut buf);
            b += n;
            a += trial.size(&buf[..n]);
        }
        if b > 0 {
            let part = if o.pressed() { 1.0 } else { a as f64 / b as f64 };
            // With all files at hand their sizes count. Otherwise the choice was already made by size.
            let weight = if all { *len as f64 } else { 1.0 };
            (before, after) = (before + weight, after + weight * part);
        }
    }
    if opened == 0 {
        return Some(Err(()));
    }
    // A little less than measured: a promise that is kept.
    f.save = if before > 0.0 { (f.fit as f64 * (1.0 - after / before).max(0.0) * 0.95) as u64 } else { 0 };
    (f.save >= GAIN).then_some(Ok(f))
}

/// Finds the folders that were not used for `days` days. Changes nothing, and leaves no trace that a
/// file was opened.
pub fn look(
    guard: &Guard,
    roots: &[PathBuf],
    never: &[PathBuf],
    used: &[(String, i64)],
    days: u32,
    ctl: &Control,
    tell: &mut dyn FnMut(&Path, f32),
) -> Look {
    let now = win::now();
    let mut out = Look { time: now, days, ..Default::default() };
    let list: Vec<PathBuf> = roots.iter().flat_map(|r| units(guard, r, never, ctl)).collect();
    for (i, d) in list.iter().enumerate() {
        if !ctl.go() {
            break;
        }
        tell(d, i as f32 / list.len() as f32);
        out.seen += 1;
        match study(guard, d, used, now - days as i64 * DAY, now, ctl) {
            Some(Ok(f)) => out.folders.push(f),
            // shortcut: what only administrators may change is counted but not offered; needs a step in the helper.
            Some(Err(())) => out.denied += 1,
            None => {}
        }
    }
    out.folders.sort_by_key(|f| std::cmp::Reverse(f.save));
    out
}

/// Everything that is known about use from outside the folders: (lowercase path, time).
pub fn signs(paths: &Paths) -> Vec<(String, i64)> {
    let mut v = super::collect::last_used();
    v.extend(Used::load(paths).seen);
    v
}

/// Handles files with a few threads. `step` gets the bytes done so far. False when it was stopped.
fn each_file(files: &[(PathBuf, u64)], ctl: &Control, step: &mut dyn FnMut(u64), work: &(dyn Fn(&Path) + Sync)) -> bool {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
    let next = AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..n {
            let (tx, next) = (tx.clone(), &next);
            s.spawn(move || {
                // shortcut: a stop waits for the files being handled, which takes minutes for a huge one.
                while ctl.go()
                    && let Some((p, len)) = files.get(next.fetch_add(1, Relaxed))
                {
                    work(p);
                    let _ = tx.send(*len);
                }
            });
        }
        drop(tx);
        let mut done = 0;
        for len in rx {
            done += len;
            step(done);
        }
    });
    !ctl.cancelled()
}

/// Reasons to leave a folder alone.
fn check(guard: &Guard, dir: &Path) -> Result<(), String> {
    let real = real_path(dir).map_err(|_| "the folder is not there")?;
    if !same(&real, dir) {
        return Err("it is reached through a link".into());
    }
    guard.allows(&real)
}

#[derive(Default)]
struct Sum {
    files: u32,
    before: u64,
    after: u64,
    bad: Vec<String>,
}

/// Compresses one folder and notes it first, so that undo knows of it whatever happens.
#[allow(clippy::too_many_arguments)] // The same parts as `fix::clean`.
pub fn pack(
    log: &mut Log,
    guard: &Guard,
    never: &[PathBuf],
    dir: &Path,
    strong: bool,
    now: i64,
    ctl: &Control,
    step: &mut dyn FnMut(u64),
) -> Outcome {
    let label = format!("Compressed {}", short(dir));
    let ready = || {
        check(guard, dir)?;
        if never.iter().any(|n| inside(dir, n) || inside(n, dir)) {
            return Err("it is on your list of folders to leave alone".into());
        }
        match running().iter().find(|p| inside(p, dir)) {
            Some(p) => Err(format!("{} is running", p.file_name().unwrap_or_default().to_string_lossy())),
            None => Ok(()),
        }
    };
    if let Err(e) = ready() {
        return Outcome::err(&label, e);
    }
    let mut files = vec![];
    walk(dir, &mut |p, e| {
        if fits(guard, &p, e) {
            files.push((p, e.bytes));
        }
        ctl.go()
    });
    let kind = Kind::Packed { label: label.clone(), dir: dir.into(), count: 0, bytes: 0 };
    let of = match log.add(now, "folder press", kind) {
        Ok(id) => id,
        Err(e) => return Outcome::err(&label, format!("could not start: {e}")),
    };
    let sum = std::sync::Mutex::new(Sum::default());
    let whole = each_file(&files, ctl, step, &|p| {
        let one = || {
            let o = Open::new(p)?;
            // Compressed by someone else, who may also want to undo it.
            if o.pressed() {
                return Ok(None);
            }
            let before = o.sizes().map_or(0, |s| s.1);
            Ok(o.press(strong)?.then(|| (before, o.sizes().map_or(before, |s| s.1))))
        };
        let r: Result<_, String> = one();
        let mut s = sum.lock().unwrap();
        match r {
            Ok(Some((b, a))) => (s.files, s.before, s.after) = (s.files + 1, s.before + b, s.after + a),
            Ok(None) => {}
            Err(e) => s.bad.push(format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy())),
        }
    });
    let s = sum.into_inner().unwrap();
    let saved = s.before.saturating_sub(s.after);
    if s.files == 0 {
        let why = match s.bad.first() {
            Some(b) => format!("no file could be compressed. First: {b}"),
            None if !whole => "stopped before the first file".into(),
            None => "nothing in it gets smaller".into(),
        };
        let mut o = Outcome::err(&label, &why);
        note(log, "folder press", Kind::Failed { of, error: why }, &mut o);
        return o;
    }
    let mut text = format!("{} smaller", size(saved));
    if !whole {
        text += ", stopped before the end";
    }
    if let Some(b) = s.bad.first() {
        text += &format!(", {} left alone. First: {b}", count(s.bad.len() as u64, "file"));
    }
    let mut o = Outcome::ok(&label, text, saved);
    note(log, "folder press", Kind::Moved { of, count: s.files, bytes: saved }, &mut o);
    o
}

/// Unpacks everything in a folder, for undo.
pub fn unpack(guard: &Guard, dir: &Path, ctl: &Control, step: &mut dyn FnMut(u64)) -> Result<String, String> {
    if !dir.exists() {
        let drive = dir.ancestors().last().is_some_and(Path::exists);
        return if drive {
            Ok("the folder is gone, so there is nothing to unpack".into())
        } else {
            Err("its drive is not connected".into())
        };
    }
    check(guard, dir)?;
    let (mut files, mut more) = (vec![], 0);
    walk(dir, &mut |p, e| {
        // Only a file that takes less room than it is long can be compressed.
        if !e.dir && plain(e) && e.len > PIECE && e.bytes < e.len {
            more += e.len - e.bytes;
            files.push((p, e.len));
        }
        ctl.go()
    });
    // Windows itself needs some room as well.
    if let Some((free, _)) = disks::space(&dir.to_string_lossy())
        && free < more + 1024 * MB
    {
        return Err(format!("unpacking needs {} and only {} are free", size(more + 1024 * MB), size(free)));
    }
    let sum = std::sync::Mutex::new(Sum::default());
    let whole = each_file(&files, ctl, step, &|p| {
        let r = Open::new(p).and_then(|o| o.loosen());
        let mut s = sum.lock().unwrap();
        match r {
            Ok(did) => s.files += did as u32,
            Err(e) => s.bad.push(format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy())),
        }
    });
    let s = sum.into_inner().unwrap();
    let n = count(s.files as u64, "file");
    match s.bad.first() {
        _ if !whole => Err(format!("stopped after {n}. The rest is still compressed, and undo can go on later")),
        Some(b) => Err(format!("{n} unpacked, {} still compressed. First: {b}", count(s.bad.len() as u64, "file"))),
        None => Ok(format!("{n} unpacked")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TempDir, age, junction};

    fn text(t: &TempDir, rel: &str, n: usize) -> PathBuf {
        let p = t.file(rel, 0);
        let s: Vec<u8> = (0..).flat_map(|i: u32| format!("{} {rel} words and more words\n", i % 5003).into_bytes()).take(n).collect();
        std::fs::write(&p, s).unwrap();
        p
    }

    fn entry(name: &str, len: u64) -> Entry {
        Entry { name: name.into(), dir: false, link: false, bytes: len, id: 0, attrs: 0, len, written: 0, made: 0, read: 0 }
    }

    #[test]
    fn units_are_whole_things_and_protected_folders_are_left_out() {
        let t = TempDir::new();
        for f in [
            r"Games\One\one.exe",
            r"Games\Two\two.exe",
            r"Games\readme.txt",
            r"docs\work\deep\project\a.txt",
            r"docs\work\secret\b.txt",
            r"docs\work\note.txt",
            r"left\alone\c.txt",
            r"left\other\c.txt",
            r".tools\x\d.txt",
        ] {
            t.file(f, 10);
        }
        junction(&t.path().join("jump"), &t.path().join("docs"));
        let p = |s: &str| t.path().join(s);
        let g = Guard { all: vec![p(r"docs\work\secret")], itself: vec![p("docs")], ..Default::default() };
        let mut u = units(&g, t.path(), &[p(r"left\alone")], Control::new());
        u.sort();
        assert_eq!(u, [p(r"Games\One"), p(r"Games\Two"), p(r"docs\work\deep\project"), p(r"left\other")]);
    }

    #[test]
    fn a_scan_of_everything_is_not_use() {
        let days = |v: &[(i64, u32)]| v.iter().map(|(d, n)| (*d, (*n, d * DAY + 5))).collect::<HashMap<_, _>>();
        assert_eq!(opened(&days(&[(100, 90), (50, 10)]), 100), 50 * DAY + 5);
        assert_eq!(opened(&days(&[(100, 6), (50, 94)]), 100), 100 * DAY + 5);
        // Two files of a hundred are not use, five in three days are.
        assert_eq!(opened(&days(&[(100, 2), (50, 98)]), 100), 0);
        assert_eq!(opened(&days(&[(100, 1), (99, 2), (98, 2), (50, 95)]), 100), 98 * DAY + 5);
        // With a few files, all of them on one day is quite normal.
        assert_eq!(opened(&days(&[(100, 3)]), 3), 100 * DAY + 5);
        assert_eq!(opened(&HashMap::new(), 0), 0);
    }

    #[test]
    fn chooses_files_that_can_shrink() {
        let g = Guard { endings: vec![".kdbx".into()], ..Default::default() };
        let ok = |n: &str, len, attrs| fits(&g, &Path::new(r"C:\x").join(n), &Entry { attrs, ..entry(n, len) });
        assert!(ok("a.dll", 9000, 0) && ok("noend", 9000, FILE_ATTRIBUTE_READONLY.0));
        for n in ["a.ZIP", "a.mp4", "driver.sys", "disk.vhdx", "pass.kdbx"] {
            assert!(!ok(n, 9000, 0), "{n}");
        }
        assert!(!ok("a.dll", 4096, 0));
        for a in [FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_SPARSE_FILE] {
            assert!(!ok("a.dll", 9000, a.0));
        }
    }

    #[test]
    fn use_is_remembered_by_day() {
        let mut u = Used::default();
        assert!(u.add(["a".to_string()].into_iter(), 1000 * DAY));
        assert!(!u.add(["a".to_string()].into_iter(), 1000 * DAY + 60));
        assert!(u.add(["a".to_string(), "b".to_string()].into_iter(), 1002 * DAY));
        assert_eq!((u.since, u.seen["a"], u.seen.len()), (1000 * DAY, 1002 * DAY, 2));
        assert!(u.add(["c".to_string()].into_iter(), 1410 * DAY));
        assert_eq!(u.seen.len(), 1);
        let t = TempDir::new();
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        note_running(&p, 1000 * DAY);
        let me = std::env::current_exe().unwrap().parent().unwrap().to_string_lossy().to_lowercase();
        assert!(Used::load(&p).seen.contains_key(&me));
        assert!(signs(&p).iter().any(|s| s.0 == me));
    }

    /// 600 MB, but only as long as this test runs.
    #[test]
    fn finds_what_nobody_used() {
        let t = TempDir::new();
        let words = std::fs::read(text(&t, "words", 30 * MB as usize)).unwrap();
        for d in ["Old", "New", "Played"] {
            for i in 0..20 {
                std::fs::write(t.file(&format!(r"games\{d}\{i}.pak"), 0), if d == "Old" || i == 0 { &words[..] } else { &[] }).unwrap();
            }
            t.file(&format!(r"games\{d}\{d}.exe"), 5000);
        }
        let old = |d: &str| {
            for e in std::fs::read_dir(t.path().join(format!(r"games\{d}"))).unwrap().flatten() {
                age(&e.path(), 200);
                let f = std::fs::File::options().write(true).open(e.path()).unwrap();
                f.set_times(
                    std::fs::FileTimes::new().set_accessed(std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 86_400)),
                )
                .unwrap();
            }
        };
        ["Old", "Played"].iter().for_each(|d| old(d));
        let g = Guard::default();
        let root = [t.path().join("games")];
        let find = |days, used: &[(String, i64)]| look(&g, &root, &[], used, days, Control::new(), &mut |_, _| ());
        let l = find(60, &[]);
        let f = &l.folders[..];
        assert!(f.len() == 1 && f[0].name() == r"games\Old" && f[0].files == 21 && l.seen == 3, "{l:?}");
        assert!((89..=91).contains(&((l.time - f[0].used) / DAY)));
        assert!(f[0].save > f[0].bytes / 2 && f[0].save < f[0].bytes);
        // The look itself is not use, and a program that ran there is.
        assert_eq!(find(60, &[]).folders[0].used, f[0].used);
        assert!(find(120, &[]).folders.is_empty());
        let ran = t.path().join(r"games\old").to_string_lossy().to_lowercase();
        assert!(find(60, &[(ran, l.time - DAY)]).folders.is_empty());
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        assert!(Look::load(&p).is_none());
        l.save(&p).unwrap();
        assert_eq!(Look::load(&p).unwrap(), l);
        assert_eq!(l.total(), f[0].save);
    }

    #[test]
    fn packs_and_unpacks_a_folder() {
        let t = TempDir::new();
        let files = [text(&t, r"a\one.txt", 900_000), text(&t, r"a\sub\two.dat", 300_000), text(&t, r"a\small.txt", 100)];
        let safe = [text(&t, r"a\pass.kdbx", 200_000), text(&t, r"a\b.zip", 200_000), text(&t, r"out\far.txt", 200_000)];
        junction(&t.path().join(r"a\jump"), &t.path().join("out"));
        let read = || files.iter().chain(&safe).map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>();
        let was = read();
        let dir = t.path().join("a");
        let g = Guard { endings: vec![".kdbx".into()], ..Default::default() };
        let mut log = Log::open(t.path().join("changes.jsonl"), "s".into());
        let packed = |f: &PathBuf| Open::new(f).unwrap().pressed();
        let mut most = 0;
        let o = pack(&mut log, &g, &[], &dir, false, 5, Control::new(), &mut |b| most = b);
        assert!(o.ok && o.bytes > 600_000 && most >= 1_200_000, "{o:?} {most}");
        assert_eq!(files.each_ref().map(packed), [true, true, false]);
        assert!(!safe.iter().any(packed));
        assert_eq!(read(), was);
        let c = log.changes();
        assert!(matches!(&c[0].0.kind, Kind::Packed { count: 2, bytes, .. } if *bytes == o.bytes) && log.active() == [1]);
        // Nothing is left to do a second time, and that leaves no change to undo.
        assert!(!pack(&mut log, &g, &[], &dir, false, 6, Control::new(), &mut |_| ()).ok);
        assert_eq!(log.active(), [1]);
        // A stop leaves the rest compressed. Then all of it is unpacked.
        let stop = Control::new();
        stop.cancel.store(true, Relaxed);
        assert!(unpack(&g, &dir, stop, &mut |_| ()).is_err());
        assert_eq!(unpack(&g, &dir, Control::new(), &mut |_| ()).unwrap(), "2 files unpacked");
        assert!(!files.iter().any(packed));
        assert_eq!(read(), was);
        assert!(unpack(&g, &t.path().join("gone"), Control::new(), &mut |_| ()).is_ok());
    }

    #[test]
    fn leaves_folders_alone() {
        let t = TempDir::new();
        let f = text(&t, r"a\one.txt", 100_000);
        let dir = t.path().join("a");
        let mut log = Log::open(t.path().join("changes.jsonl"), "s".into());
        let mut no = |g: &Guard, never: &[PathBuf], d: &Path| {
            let o = pack(&mut log, g, never, d, false, 5, Control::new(), &mut |_| ());
            assert!(!o.ok && log.records.is_empty());
            o.message
        };
        let free = Guard::default();
        assert!(no(&Guard { all: vec![dir.clone()], ..Default::default() }, &[], &dir).contains("protected"));
        assert!(no(&Guard { all: vec![f.clone()], ..Default::default() }, &[], &dir).contains("protected"));
        assert!(no(&free, std::slice::from_ref(&dir), &dir).contains("leave alone"));
        junction(&t.path().join("jump"), &dir);
        assert!(no(&free, &[], &t.path().join("jump")).contains("link"));
        assert!(no(&free, &[], &t.path().join("gone")).contains("not there"));
        let me = std::env::current_exe().unwrap();
        assert!(no(&free, &[], &real_path(me.parent().unwrap()).unwrap()).contains("is running"));
        assert!(!Open::new(&f).unwrap().pressed());
    }
}
