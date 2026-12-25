//! Where did my space go? Small snapshots of folder sizes, and what changed between two of them.
//!
//! The sizes come from the same walk that fills the Disk tab, so a drive is never read a second time for this.

use super::baseline::Baseline;
use super::config::Config;
use super::delete::inside;
use super::diskmap::{self, Folder, Map, Sizes};
use super::fmt::{count, size};
use super::history::History;
use super::paths::{Paths, load_lines, replace_file};
use super::scan::Control;
use crate::cleaner::{self, Category, Found, Method, RuleInfo};
use crate::win::{disks, locale};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;
/// Smaller folders are only part of their parent.
const LEAST: u64 = 100 << 20;
/// Snapshots kept for each drive.
const KEEP: usize = 40;
/// Sizes this new are not read again after a scan.
const FRESH: u64 = 3600;

/// (name, bytes, folders inside). Written as a list, because there are hundreds of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dir(pub String, pub u64, pub Vec<Dir>);

impl Dir {
    pub fn kid(&self, name: &str) -> Option<&Dir> {
        self.2.iter().find(|k| same(&k.0, name))
    }
    /// The folder at a path such as `Users\me`.
    pub fn at(&self, path: &str) -> Option<&Dir> {
        path.split('\\').filter(|n| !n.is_empty()).try_fold(self, |d, n| d.kid(n))
    }
    fn of(f: &Folder, least: u64) -> Dir {
        Dir(f.name.clone(), f.bytes(), f.kids.iter().filter(|k| k.bytes() >= least).map(|k| Dir::of(k, least)).collect())
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.into() } else { format!(r"{dir}\{name}") }
}

/// The folder sizes of one drive at one time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub time: i64,
    /// The volume's serial number: another drive can get the same letter.
    pub id: Option<u32>,
    pub total: u64,
    pub free: u64,
    /// Every folder could be read, which takes an administrator.
    pub full: bool,
    /// Folders below this size are not listed.
    pub least: u64,
    pub root: Dir,
}

impl Space {
    pub fn of(m: &Map, id: Option<u32>) -> Self {
        let least = m.least().max(LEAST);
        Space { time: m.taken, id, total: m.total, free: m.free, full: m.locked == 0, least, root: Dir::of(&m.root, least) }
    }
    fn used(&self) -> i64 {
        self.total.saturating_sub(self.free) as i64
    }
    fn same_drive(&self, o: &Space) -> bool {
        match (self.id, o.id) {
            (Some(a), Some(b)) => a == b,
            _ => self.total == o.total,
        }
    }
}

// ------------------------------------------------------------------------------------ the store

/// Adds up a drive, and keeps the map for the Disk tab and a snapshot for later. `None` when it was
/// stopped. The text says what could not be saved.
pub fn read(paths: &Paths, drive: char, ctl: &Control, each: &mut dyn FnMut(&Sizes)) -> Option<(Map, Result<(), String>)> {
    let root = PathBuf::from(format!(r"{drive}:\"));
    let m = diskmap::measure(&root, ctl, each)?;
    // Triage's data may just have been removed.
    if ctl.cancelled() {
        return None;
    }
    let id = disks::file_id(&root).map(|i| i.0);
    let saved = m.save(paths, drive).and(store(paths, drive, Space::of(&m, id)));
    Some((m, saved))
}

/// Whether the sizes of a drive were noted within the last hour.
pub fn fresh(paths: &Paths, drive: char) -> bool {
    let age = std::fs::metadata(paths.space(drive)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    age.is_some_and(|a| a.as_secs() < FRESH)
}

/// Adds a snapshot. Lines that are damaged fall out; a file that cannot be read is left alone.
fn store(paths: &Paths, drive: char, s: Space) -> Result<(), String> {
    let file = paths.space(drive);
    let mut all = load_lines::<Space>(&file)?.good;
    all.push(s);
    thin(&mut all, Baseline::load(paths).ok().flatten().map(|b| b.taken));
    let lines: Result<Vec<_>, _> = all.iter().map(serde_json::to_string).collect();
    let text = lines.map_err(|e| e.to_string())?.join("\n") + "\n";
    std::fs::create_dir_all(&paths.data)
        .and_then(|_| replace_file(&file, text))
        .map_err(|e| format!("could not save the folder sizes: {e}"))
}

/// Below this a folder may just not be listed: the map keeps only the largest folders of each parent.
fn floor(d: &Dir, least: i64) -> i64 {
    if d.2.len() < diskmap::MOST_KIDS { least } else { d.2.iter().map(|k| k.1 as i64 * 11 / 10).min().unwrap_or(0).max(least) }
}

/// Keeps one snapshot a day for two weeks, one a week for three months, then one a month. The newest
/// and the one that belongs to the healthy baseline always stay.
fn thin(all: &mut Vec<Space>, baseline: Option<i64>) {
    let Some(now) = all.last().map(|s| s.time) else { return };
    let pinned = baseline.and_then(|b| near(all.iter().map(|s| s.time), b));
    let must = |s: &Space| s.time == now || Some(s.time) == pinned;
    let mut seen = HashSet::new();
    all.retain(|s| {
        let slot = match (now - s.time) / DAY {
            ..14 => (1, s.time / DAY),
            14..98 => (7, s.time / DAY / 7),
            _ => (30, s.time / DAY / 30),
        };
        // Another drive with the same letter, and a reading with more rights, are no repetition.
        seen.insert((slot, s.id, s.full)) || must(s)
    });
    while all.len() > KEEP {
        let Some(i) = all.iter().position(|s| !must(s)) else { break };
        all.remove(i);
    }
}

/// The snapshot taken together with the baseline: the closest one, within a day.
fn near(times: impl Iterator<Item = i64>, at: i64) -> Option<i64> {
    times.filter(|t| (t - at).abs() <= DAY).min_by_key(|t| (t - at).abs())
}

// ------------------------------------------------------------------------------------ the comparison

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Grown,
    Shrunk,
    /// Made after the older snapshot.
    New,
    Gone,
    /// Where it was before.
    Moved(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Without the drive: `Users\me\Downloads`. Empty for the drive itself.
    pub path: String,
    pub delta: i64,
    pub what: What,
    /// Only the files and small folders in it. What else changed inside has its own line.
    pub rest: bool,
}

/// What changed between two snapshots. `used` is always the sum of the list, `small` and `hidden`.
#[derive(Clone, Debug, PartialEq)]
pub struct Diff {
    pub since: i64,
    pub until: i64,
    /// More (or less) used space on the drive.
    pub used: i64,
    /// Largest first. No folder is counted twice.
    pub list: Vec<Change>,
    /// Changes too small for a line of their own.
    pub small: i64,
    /// Used space that no readable folder accounts for.
    pub hidden: i64,
    /// Changes below this have no line.
    pub least: i64,
    /// Only one of the two could read every folder.
    pub uneven: bool,
    pub resized: bool,
    /// The folders of both snapshots, to tell what grew from what is only large.
    dirs: (Dir, Dir),
}

struct Walk<'a> {
    out: Vec<Change>,
    /// Folders that are only in the older, and only in the newer snapshot: (line, path, folder).
    lost: Vec<(usize, String, &'a Dir)>,
    came: Vec<(usize, String, &'a Dir)>,
    least: i64,
}

impl<'a> Walk<'a> {
    fn line(&mut self, path: &str, delta: i64, what: What, rest: bool) {
        self.out.push(Change { path: path.into(), delta, what, rest });
    }

    /// Lists what changed below a folder. Returns how much of its change is told.
    fn folder(&mut self, a: &'a Dir, b: &'a Dir, path: &str) -> i64 {
        let (first, mut told) = (self.out.len(), 0);
        for y in &b.2 {
            let p = join(path, &y.0);
            match a.kid(&y.0) {
                Some(x) => told += self.folder(x, y, &p),
                None if y.1 as i64 >= floor(a, self.least) => {
                    self.line(&p, y.1 as i64, What::New, false);
                    self.came.push((self.out.len() - 1, p, y));
                    told += y.1 as i64;
                }
                None => {}
            }
        }
        let least = floor(b, self.least);
        for x in a.2.iter().filter(|x| x.1 as i64 >= least && b.kid(&x.0).is_none()) {
            let p = join(path, &x.0);
            self.line(&p, -(x.1 as i64), What::Gone, false);
            self.lost.push((self.out.len() - 1, p, x));
            told -= x.1 as i64;
        }
        let rest = b.1 as i64 - a.1 as i64 - told;
        if rest.abs() < self.least {
            return told;
        }
        let inner = self.out.len() > first;
        self.line(path, rest, if rest > 0 { What::Grown } else { What::Shrunk }, inner);
        told + rest
    }
}

/// A folder and everything listed in it, parents first.
fn flat<'a>(line: usize, path: &str, d: &'a Dir, out: &mut Vec<(usize, String, &'a Dir)>) {
    out.push((line, path.into(), d));
    d.2.iter().for_each(|k| flat(line, &join(path, &k.0), k, out));
}

/// `made` gives the time a folder was made, or nothing when it does not exist now.
pub fn compare(old: &Space, new: &Space, made: &dyn Fn(&str) -> Option<i64>) -> Diff {
    let least = (old.least.max(new.least) * 2).max(256 << 20) as i64;
    let mut w = Walk { out: vec![], lost: vec![], came: vec![], least };
    w.folder(&old.root, &new.root, "");
    let Walk { mut out, lost, came, .. } = w;
    // Moved and renamed folders take no new space.
    let (mut from, mut to) = (vec![], vec![]);
    lost.iter().for_each(|(i, p, d)| flat(*i, p, d, &mut from));
    came.iter().for_each(|(i, p, d)| flat(*i, p, d, &mut to));
    from.sort_by_key(|f| std::cmp::Reverse(f.2.1));
    let mut used: Vec<(String, String)> = vec![];
    let over = |a: &str, b: &str| inside(Path::new(a), Path::new(b)) || inside(Path::new(b), Path::new(a));
    for (i, was, x) in from.iter().filter(|f| f.2.1 as i64 >= least) {
        if used.iter().any(|u| over(&u.0, was)) {
            continue;
        }
        let fits = |path: &str, y: &Dir| {
            let names = |d: &Dir| d.2.iter().map(|k| k.0.to_lowercase()).collect::<HashSet<_>>();
            x.1.abs_diff(y.1) <= x.1 / 50
                && (same(&x.0, &y.0) || (!x.2.is_empty() && names(x) == names(y)) || made(path).is_some_and(|t| t < old.time))
        };
        let Some((j, now, y)) = to.iter().find(|t| !used.iter().any(|u| over(&u.1, &t.1)) && fits(&t.1, t.2)) else { continue };
        out[*i].delta += x.1 as i64;
        out[*j].delta -= y.1 as i64;
        let what = What::Moved(was.clone());
        out.push(Change { path: now.clone(), delta: y.1 as i64 - x.1 as i64, what, rest: false });
        used.push((was.clone(), now.clone()));
    }
    // What is left of a new or lost folder after something moved out of it may be too small to tell.
    out.retain(|c| c.delta.abs() >= least || matches!(c.what, What::Moved(_)));
    for c in &mut out {
        match (&c.what, made(&c.path)) {
            // It was there before, but too small for the older snapshot. Or nobody can tell.
            (What::New, t) if t.is_none_or(|t| t < old.time) => c.what = What::Grown,
            // Still there, but small now.
            (What::Gone, Some(_)) => c.what = What::Shrunk,
            _ => {}
        }
        c.rest |= used.iter().any(|u| match c.what {
            What::Moved(_) => false,
            _ => inside(Path::new(&u.0), Path::new(&c.path)) || inside(Path::new(&u.1), Path::new(&c.path)),
        });
    }
    out.sort_by_key(|c| (matches!(c.what, What::Moved(_)), std::cmp::Reverse(c.delta.abs())));
    let files = new.root.1 as i64 - old.root.1 as i64;
    let used = new.used() - old.used();
    Diff {
        since: old.time,
        until: new.time,
        used,
        small: files - out.iter().map(|c| c.delta).sum::<i64>(),
        hidden: used - files,
        list: out,
        least,
        uneven: old.full != new.full,
        resized: old.total != new.total,
        dirs: (old.root.clone(), new.root.clone()),
    }
}

// ------------------------------------------------------------------------------------ the answer

/// A short name for the answer. The list has the whole path.
fn short(path: &str) -> String {
    let parts: Vec<&str> = path.split('\\').collect();
    match parts.as_slice() {
        [""] => "files directly on the drive, such as the page file".into(),
        [w, s, ..] if same(w, "windows") && same(s, "softwaredistribution") => "Windows Update".into(),
        [r, ..] if same(r, "$recycle.bin") => "Recycle Bin".into(),
        // The user's own folders need no "Users\name" in front.
        [u, _, rest @ ..] if same(u, "users") && !rest.is_empty() => rest[rest.len().saturating_sub(2)..].join(r"\"),
        all => all[all.len().saturating_sub(2)..].join(r"\"),
    }
}

impl Diff {
    /// The cleaner rule whose files make up at least half of what a folder grew by.
    pub fn rule(&self, c: &Change, drive: char, found: &[Found]) -> Option<&'static RuleInfo> {
        if c.delta <= 0 {
            return None;
        }
        let full = |p: &str| PathBuf::from(format!(r"{drive}:\{p}"));
        let dir = full(&c.path);
        // Changes inside this folder with a line of their own.
        let other: Vec<_> =
            self.list.iter().filter(|o| c.rest && o.path != c.path).map(|o| full(&o.path)).filter(|o| inside(o, &dir)).collect();
        let of = |f: &Found| -> u64 {
            let bin = f.info().method == Method::RecycleBin;
            let one = |i: &crate::cleaner::Item| {
                let path = if bin { full("$Recycle.Bin") } else { i.path.clone() };
                match () {
                    _ if inside(&dir, &path) => c.delta as u64,
                    _ if inside(&path, &dir) && !other.iter().any(|o| inside(&path, o)) => self.grew(i, drive),
                    _ => 0,
                }
            };
            f.items.iter().map(one).fold(0, u64::saturating_add)
        };
        let best = found.iter().map(|f| (of(f), f)).max_by_key(|x| x.0)?;
        (best.0 >= c.delta as u64 / 2 && best.0 > 0).then(|| best.1.info())
    }

    /// How much an item of a cleaner rule can have added. A large cache that was there before added nothing.
    fn grew(&self, i: &crate::cleaner::Item, drive: char) -> u64 {
        if i.touched < self.since {
            return 0;
        }
        let path = i.path.to_string_lossy();
        let path = path.strip_prefix(&format!(r"{drive}:\")).unwrap_or(&path);
        match (self.dirs.0.at(path), self.dirs.1.at(path)) {
            (Some(a), Some(b)) => b.1.saturating_sub(a.1),
            _ => i.bytes,
        }
    }

    /// The answer in a few plain sentences.
    pub fn answer(&self, drive: char, found: &[Found]) -> Vec<String> {
        let mut groups: Vec<(String, i64)> = vec![];
        for c in &self.list {
            let mut name = self.rule(c, drive, found).map_or_else(|| short(&c.path), |r| r.name.to_string());
            if let What::Moved(_) = c.what {
                continue;
            }
            if c.rest && !c.path.is_empty() && !groups.iter().any(|g| g.0 == name) {
                name = format!("other files in {name}");
            }
            match groups.iter_mut().find(|g| g.0 == name && (g.1 > 0) == (c.delta > 0)) {
                Some(g) => g.1 += c.delta,
                None => groups.push((name, c.delta)),
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.1.abs()));
        let list = |up: bool| {
            let v: Vec<_> = groups.iter().filter(|g| (g.1 > 0) == up).collect();
            // "In 1 more place" would be no shorter than the place.
            let shown = if v.len() == 4 { 4 } else { 3 };
            let mut s: Vec<_> = v.iter().take(shown).map(|(n, d)| format!("{} {n}", size(d.unsigned_abs()))).collect();
            if v.len() > shown {
                let more: u64 = v[shown..].iter().map(|g| g.1.unsigned_abs()).sum();
                s.push(format!("{} in {}", size(more), count((v.len() - shown) as u64, "more place")));
            }
            s.join(", ")
        };
        let days = locale::day_number(self.until) - locale::day_number(self.since);
        let since = if days < 1 {
            "Since earlier today".into()
        } else {
            format!("Since {} ({})", locale::day(self.since), count(days as u64, "day"))
        };
        let (up, down) = (list(true), list(false));
        let amount = size(self.used.unsigned_abs());
        let mut out = vec![match self.used {
            u if u.abs() < 100 << 20 => format!("{since}, the free space on {drive}: is about the same."),
            1.. if up.is_empty() => format!("{since}, {drive}: lost {amount} of free space."),
            1.. => format!("{since}, {drive}: lost {amount} of free space: {up}."),
            _ => format!("{since}, {drive}: gained {amount} of free space."),
        }];
        if !down.is_empty() {
            out.push(format!("Went away: {down}."));
        }
        if !up.is_empty() && self.used < 100 << 20 {
            out.push(format!("Grown: {up}."));
        }
        let sign = |v: i64| format!("{}{}", if v < 0 { "-" } else { "+" }, size(v.unsigned_abs()));
        let hidden = if self.hidden.abs() < 100 << 20 {
            "Folders explain all of it".to_string()
        } else {
            format!("Not explained: {}, possibly in locked folders, restore points or the drive's own tables", sign(self.hidden))
        };
        let small = if self.small.abs() < 100 << 20 { String::new() } else { format!(" · many small changes: {}", sign(self.small)) };
        out.push(format!("{hidden}{small}."));
        if self.uneven {
            out.push("Only one of the two readings had administrator rights, so locked folders can look new or gone.".into());
        }
        if self.resized {
            out.push("The drive itself changed its size.".into());
        }
        out
    }
}

/// What the cleaner rules cover, whatever its age: a folder that just grew was used just now, and the
/// Cleaner itself leaves that alone. Only for their paths. Duplicates and leftovers are no reason to grow.
pub fn rules(cfg: &Config, paths: &Paths, stop: &'static std::sync::atomic::AtomicBool) -> Vec<Found> {
    let mut cfg = cfg.clone();
    cfg.cleaner.older_than_days = 0;
    let off = cfg.cleaner.rules_off.clone();
    let pick = |i: &RuleInfo| i.category < Category::Duplicates && !off.iter().any(|x| x == i.id);
    cleaner::scan_some(&cfg, paths, Some(stop), &pick, &mut |_| ())
}

/// Everything the changes view of one drive shows.
pub struct View {
    pub drive: char,
    pub new: Space,
    /// The one it is compared with, and what changed since.
    pub old: Option<(Space, Diff)>,
    /// Times it can be compared with, oldest first.
    pub times: Vec<i64>,
    /// The one taken with the healthy baseline.
    pub baseline: Option<i64>,
    /// (time, free bytes), oldest first.
    pub free: Vec<(i64, u64)>,
}

/// What to compare with.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Pick {
    #[default]
    Week,
    Baseline,
    At(i64),
}

/// The snapshot that stands for "last week": the newest one more than five days older, otherwise the
/// oldest. One that could read as much as the new one is better.
fn week(list: &[Space], new: &Space) -> Option<usize> {
    let of = |ok: &dyn Fn(&Space) -> bool| {
        let v: Vec<usize> = (0..list.len()).filter(|i| ok(&list[*i])).collect();
        v.iter().rev().find(|i| new.time - list[**i].time > 5 * DAY).or(v.first()).copied()
    };
    of(&|s| s.full == new.full).or_else(|| of(&|_| true))
}

/// Reads the snapshots of a drive and compares two of them. `Ok(None)` when there are none.
pub fn view(paths: &Paths, drive: char, pick: Pick) -> Result<Option<View>, String> {
    let mut all = load_lines::<Space>(&paths.space(drive))?.good;
    let Some(new) = all.pop() else { return Ok(None) };
    // Another drive with this letter, or a clock that was wrong, says nothing.
    all.retain(|s| s.same_drive(&new) && s.time < new.time);
    all.sort_by_key(|s| s.time);
    let times: Vec<i64> = all.iter().map(|s| s.time).collect();
    let mut free: Vec<_> = all.iter().chain([&new]).map(|s| (s.time, s.free)).collect();
    // Scans note the free space of the drive Windows is on.
    if std::env::var("SystemDrive").is_ok_and(|s| s.starts_with(drive)) {
        free.extend(History::load(paths).scans.iter().filter(|s| s.free > 0).map(|s| (s.time, s.free)));
    }
    free.sort();
    let baseline = Baseline::load(paths).ok().flatten().and_then(|b| near(times.iter().copied(), b.taken));
    let at = match pick {
        Pick::Week => None,
        Pick::Baseline => baseline,
        Pick::At(t) => Some(t),
    };
    let i = at.and_then(|t| times.iter().position(|x| *x == t)).or_else(|| week(&all, &new));
    let made = |p: &str| {
        let m = std::fs::symlink_metadata(format!(r"\\?\{drive}:\{p}")).ok()?;
        let t = m.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(t.as_secs() as i64)
    };
    let old = i.map(|i| all.swap_remove(i)).map(|o| {
        let d = compare(&o, &new, &made);
        (o, d)
    });
    Ok(Some(View { drive, new, old, times, baseline, free }))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::cleaner::Item;
    use crate::testutil::TempDir;

    pub const GB: u64 = 1 << 30;
    const NOW: i64 = 1_766_000_000;

    /// A folder with its own files on top of what is inside.
    pub fn dir(name: &str, own_gb: u64, kids: Vec<Dir>) -> Dir {
        Dir(name.into(), own_gb * GB + kids.iter().map(|k| k.1).sum::<u64>(), kids)
    }
    pub fn space(days_ago: i64, hidden_gb: u64, kids: Vec<Dir>) -> Space {
        let root = dir("", 0, kids);
        let free = 1000 * GB - root.1 - hidden_gb * GB;
        Space { time: NOW - days_ago * DAY, id: Some(1), total: 1000 * GB, free, full: false, least: LEAST, root }
    }
    fn paths(t: &TempDir) -> Paths {
        Paths { config: t.path().join("c"), data: t.path().join("d") }
    }
    /// Every folder was made after the older snapshot.
    fn now(_: &str) -> Option<i64> {
        Some(NOW)
    }
    fn lines(d: &Diff) -> Vec<(&str, i64)> {
        d.list.iter().map(|c| (c.path.as_str(), c.delta / GB as i64)).collect()
    }
    fn adds_up(d: &Diff) {
        assert_eq!(d.used, d.list.iter().map(|c| c.delta).sum::<i64>() + d.small + d.hidden);
    }

    #[test]
    fn grown_folders_are_told_once_and_everything_adds_up() {
        let home = |target, own, downloads| {
            dir(
                "Users",
                0,
                vec![dir(
                    "me",
                    own,
                    vec![dir("code", 1, vec![dir("app", 1, vec![dir("target", target, vec![])])]), dir("Downloads", downloads, vec![])],
                )],
            )
        };
        let old = space(7, 5, vec![home(2, 4, 1), dir("Windows", 20, vec![])]);
        let new = space(0, 6, vec![home(16, 6, 4), dir("Windows", 20, vec![])]);
        let d = compare(&old, &new, &now);
        assert_eq!(lines(&d), [(r"Users\me\code\app\target", 14), (r"Users\me\Downloads", 3), (r"Users\me", 2)]);
        assert!(d.list[2].rest && !d.list[0].rest && d.list.iter().all(|c| c.what == What::Grown));
        assert_eq!((d.used, d.hidden, d.small), (20 * GB as i64, GB as i64, 0));
        adds_up(&d);
        let a = d.answer('C', &[]);
        assert!(a[0].contains("(7 days), C: lost 20.0 GB of free space: 14.0 GB app\\target, 3.0 GB Downloads"), "{a:?}");
        assert!(a.last().unwrap().contains("Not explained: +1.0 GB"), "{a:?}");
        // The other way round it is a gain.
        let back = compare(&Space { time: 0, ..new }, &Space { time: NOW, ..old }, &now);
        let a = back.answer('C', &[]);
        assert!(a[0].ends_with("C: gained 20.0 GB of free space.") && a[1].starts_with("Went away: 14.0 GB app\\target"), "{a:?}");
    }

    #[test]
    fn new_gone_and_small_folders() {
        let old = space(7, 0, vec![dir("Old", 9, vec![]), dir("Shrunk", 8, vec![]), dir("Same", 3, vec![])]);
        let new = space(0, 0, vec![dir("Fresh", 6, vec![]), dir("WasSmall", 5, vec![]), dir("same", 3, vec![])]);
        // "WasSmall" existed before, "Shrunk" is still there, "Old" is not.
        let made = |p: &str| match p {
            "Old" => None,
            "WasSmall" | "Shrunk" => Some(NOW - 90 * DAY),
            _ => Some(NOW - DAY),
        };
        let d = compare(&old, &new, &made);
        let what = |p: &str| &d.list.iter().find(|c| c.path == p).unwrap().what;
        assert_eq!([what("Old"), what("Shrunk"), what("Fresh"), what("WasSmall")], [&What::Gone, &What::Shrunk, &What::New, &What::Grown]);
        assert_eq!(d.list.len(), 4, "a name in other letters is the same folder: {d:?}");
        adds_up(&d);
    }

    /// Folders near the smallest size come and go between snapshots without having changed.
    #[test]
    fn folders_around_the_smallest_size_are_no_change() {
        let few = |mb: u64| Dir("Cache".into(), mb << 20, vec![]);
        let mut old = space(7, 0, vec![dir("App", 1, vec![])]);
        let mut new = space(0, 0, vec![dir("App", 1, vec![few(101)])]);
        old.root.2[0].1 += 99 << 20;
        (old.root.1, old.free) = (old.root.1 + (99 << 20), old.free - (99 << 20));
        let d = compare(&old, &new, &now);
        assert_eq!((d.list.len(), d.small), (0, 2 << 20));
        assert!(d.answer('C', &[])[0].contains("about the same"));
        // A snapshot of a bigger drive lists less, so it takes more to be sure.
        new.least = 400 << 20;
        assert_eq!(compare(&old, &new, &now).least, 800 << 20);
    }

    #[test]
    fn moved_and_renamed_folders_take_no_space() {
        let film = |n: &str| dir(n, 30, vec![]);
        let game = |n: &str| dir(n, 5, vec![dir("data", 40, vec![]), dir("bin", 2, vec![])]);
        let old = space(7, 0, vec![dir("A", 1, vec![film("Films"), game("Game")]), dir("Plain", 12, vec![])]);
        // Films moved into a new folder that also got 9 GB of its own, the game and "Plain" have new names.
        let new = space(0, 0, vec![dir("A", 1, vec![game("Game 2")]), dir("Media", 9, vec![film("Films")]), dir("Plain old", 12, vec![])]);
        let made = |p: &str| if p == "Plain old" { Some(NOW - 90 * DAY) } else { Some(NOW - DAY) };
        let d = compare(&old, &new, &made);
        assert_eq!(lines(&d)[0], ("Media", 9));
        assert_eq!((d.list[0].what.clone(), d.list[0].rest), (What::New, true));
        let moved: Vec<_> =
            d.list[1..].iter().map(|c| if let What::Moved(f) = &c.what { (f.as_str(), c.path.as_str()) } else { ("", "") }).collect();
        assert_eq!(moved.len(), 3, "{d:?}");
        for m in [(r"A\Films", r"Media\Films"), (r"A\Game", r"A\Game 2"), ("Plain", "Plain old")] {
            assert!(moved.contains(&m), "{moved:?}");
        }
        adds_up(&d);
        // Without a sign that it is the same folder, one went and another came.
        let d = compare(&space(7, 0, vec![dir("X", 12, vec![])]), &space(0, 0, vec![dir("Y", 12, vec![])]), &now);
        assert_eq!(lines(&d), [("Y", 12), ("X", -12)]);
    }

    pub fn found(rule: &str, path: &str, gb: u64) -> Found {
        let path = PathBuf::from(path);
        let item = Item { within: path.clone(), path, label: String::new(), bytes: gb * GB, files: 1, touched: NOW, twin: None };
        Found { rule: crate::cleaner::rule(rule).unwrap().info().id, items: vec![item], locked: false }
    }

    #[test]
    fn a_cleaner_rule_is_offered_by_its_path() {
        let app = |t| dir("code", 1, vec![dir("app", t, vec![])]);
        let bin = |n| dir("$Recycle.Bin", 0, vec![dir("S-1", n, vec![])]);
        let other = |n| dir("target", n, vec![]);
        let d = compare(&space(7, 0, vec![app(1), bin(1), other(1)]), &space(0, 0, vec![app(15), bin(4), other(9)]), &now);
        let f = [
            found("rust_target", r"C:\code\app\target", 13),
            found("recycle_bin", "Recycle Bin", 4),
            found("npm_cache", r"C:\code\app\x", 1),
        ];
        let rule = |p: &str, drive| d.list.iter().find(|c| c.path == p).and_then(|c| d.rule(c, drive, &f)).map(|r| r.id);
        assert_eq!(rule(r"code\app", 'C'), Some("rust_target"));
        assert_eq!(rule(r"code\app", 'D'), None, "the same path on another drive");
        assert_eq!(rule("$Recycle.Bin\\S-1", 'C'), Some("recycle_bin"));
        assert_eq!(rule("target", 'C'), None, "a name proves nothing");
        // Less than half of what came is no explanation.
        assert_eq!(d.rule(&d.list[0], 'C', &[found("rust_target", r"C:\code\app\target", 5)]).map(|r| r.id), None);
        let name = crate::cleaner::rule("rust_target").unwrap().info().name;
        assert!(d.answer('C', &f)[0].contains(&format!("14.0 GB {name}")));
        // Loose files are not explained by a rule for a folder that has its own line.
        let (a, b) = (dir("p", 1, vec![dir("target", 1, vec![])]), dir("p", 4, vec![dir("target", 9, vec![])]));
        let d = compare(&space(7, 0, vec![a]), &space(0, 0, vec![b]), &now);
        let f = [found("rust_target", r"C:\p\target", 9)];
        assert_eq!(d.list.iter().map(|c| d.rule(c, 'C', &f).is_some()).collect::<Vec<_>>(), [true, false], "{d:?}");
        // A large folder that was there before is no explanation for loose files next to it.
        let app = |own| dir("p", own, vec![dir("target", 13, vec![])]);
        let d = compare(&space(7, 0, vec![app(1)]), &space(0, 0, vec![app(6)]), &now);
        let mut f = found("rust_target", r"C:\p\target", 13);
        assert_eq!(d.rule(&d.list[0], 'C', &[f]).map(|r| r.id), None);
        f = found("rust_target", r"C:\p\small", 5);
        f.items[0].touched = 0;
        assert_eq!(d.rule(&d.list[0], 'C', &[f]).map(|r| r.id), None, "nothing changed in it");
    }

    /// A folder with more folders than the map keeps: one that drops off the end did not shrink.
    #[test]
    fn a_full_list_hides_its_smallest() {
        let many = |last: &str| dir("Games", 0, (0..59).map(|i| dir(&format!("g{i}"), 10, vec![])).chain([dir(last, 3, vec![])]).collect());
        let d = compare(&space(7, 0, vec![many("a")]), &space(0, 0, vec![many("b")]), &now);
        assert!(d.list.is_empty(), "{d:?}");
    }

    #[test]
    fn snapshots_are_kept_thinned_and_survive_damage() {
        let t = TempDir::new();
        let p = paths(&t);
        assert!(view(&p, 'Q', Pick::Week).unwrap().is_none() && !fresh(&p, 'Q'));
        store(&p, 'Q', space(9, 0, vec![dir("A", 1, vec![])])).unwrap();
        assert!(view(&p, 'Q', Pick::Week).unwrap().unwrap().old.is_none() && fresh(&p, 'Q'));
        let text = std::fs::read_to_string(p.space('Q')).unwrap();
        std::fs::write(p.space('Q'), format!("{text}{{\"time\":\u{1}\n[1,2]\n")).unwrap();
        store(&p, 'Q', space(2, 0, vec![dir("A", 2, vec![])])).unwrap();
        store(&p, 'Q', space(0, 0, vec![dir("A", 4, vec![])])).unwrap();
        let v = view(&p, 'Q', Pick::Week).unwrap().unwrap();
        assert_eq!((v.times.len(), v.free.len()), (2, 3));
        assert_eq!(v.old.unwrap().1.since, NOW - 9 * DAY, "the newest one that is a week old");
        let two = view(&p, 'Q', Pick::At(NOW - 2 * DAY)).unwrap().unwrap();
        assert_eq!(two.old.unwrap().1.used, 2 * GB as i64);
        // Another drive has its own file.
        assert!(view(&p, 'R', Pick::Week).unwrap().is_none());
        // A folder in the place of the file cannot be read, and stays.
        std::fs::create_dir_all(p.space('S')).unwrap();
        assert!(store(&p, 'S', space(0, 0, vec![])).is_err() && view(&p, 'S', Pick::Week).is_err());
    }

    #[test]
    fn thinning_keeps_recent_days_and_the_baseline() {
        let mut all: Vec<_> = vec![];
        for d in (0..1500).rev() {
            all.push(space(d, 0, vec![]));
            thin(&mut all, Some(NOW - 500 * DAY + 3600));
        }
        let ages: Vec<i64> = all.iter().map(|s| (NOW - s.time) / DAY).collect();
        assert!(all.len() <= KEEP && all.len() > 30, "{ages:?}");
        assert!((0..14).all(|d| ages.contains(&d)) && ages.contains(&500), "{ages:?}");
        assert!(ages.iter().filter(|a| (14..98).contains(*a)).count() >= 10);
        // Several on one day: the first and the newest.
        let mut day: Vec<_> = (0..5).map(|i| Space { time: NOW + i, ..space(0, 0, vec![]) }).collect();
        thin(&mut day, None);
        assert_eq!(day.iter().map(|s| s.time - NOW).collect::<Vec<_>>(), [0, 4]);
    }

    #[test]
    fn only_snapshots_of_the_same_drive_are_compared() {
        let t = TempDir::new();
        let p = paths(&t);
        let s = |days, id, full| Space { id, full, ..space(days, 0, vec![]) };
        store(&p, 'E', s(30, Some(7), false)).unwrap();
        // A stick that had the same letter, and a time when the clock was wrong.
        store(&p, 'E', s(20, Some(9), false)).unwrap();
        store(&p, 'E', s(-400, Some(7), false)).unwrap();
        store(&p, 'E', s(8, Some(7), true)).unwrap();
        store(&p, 'E', s(0, Some(7), false)).unwrap();
        let v = view(&p, 'E', Pick::Week).unwrap().unwrap();
        assert_eq!(v.times, [NOW - 30 * DAY, NOW - 8 * DAY]);
        assert_eq!(v.old.unwrap().1.since, NOW - 30 * DAY, "one with administrator rights sees other folders");
        let d = view(&p, 'E', Pick::At(NOW - 8 * DAY)).unwrap().unwrap().old.unwrap().1;
        assert!(d.uneven && d.answer('E', &[]).iter().any(|s| s.contains("administrator")));
    }

    /// Read-only, on the real drive: `cargo test --release space_on_a_real_drive -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the whole drive"]
    fn space_on_a_real_drive() {
        let t = TempDir::new();
        let p = paths(&t);
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let (_, saved) = read(&p, 'C', Control::new(), &mut |_| ()).unwrap();
            println!("read and stored in {:?}: {saved:?}, {} KB", start.elapsed(), std::fs::metadata(p.space('C')).unwrap().len() >> 10);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        let start = std::time::Instant::now();
        let v = view(&p, 'C', Pick::Week).unwrap().unwrap();
        println!("compared in {:?}, id {}", start.elapsed(), v.new.id.is_some());
        let cfg = Config::default();
        for (what, all) in [("the Cleaner itself", false), ("rules by path", true), ("the Cleaner itself", false)] {
            let start = std::time::Instant::now();
            let n = if all { rules(&cfg, &p, &Control::new().cancel).len() } else { cleaner::scan(&cfg, &p, None, &mut |_| ()).len() };
            println!("{what}: {n} in {:?}", start.elapsed());
        }
        let start = std::time::Instant::now();
        (0..KEEP).for_each(|_| drop(serde_json::to_string(&v.new).map(|s| serde_json::from_str::<Space>(&s))));
        println!("{KEEP} snapshots written and read as text in {:?}", start.elapsed());
    }
}
