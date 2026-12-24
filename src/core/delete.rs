//! The only code in Triage that deletes or moves the user's files.
//!
//! Cleaning never deletes directly: items are renamed into an undo area on the same drive, and
//! removed from there after a few days or when the user asks. The rules, in order:
//!
//! 1. Open the item itself, never what a link points to. Links are refused.
//! 2. Ask Windows where that open file really is. It must be inside the folder the rule named,
//!    so a junction below it cannot lead somewhere else. The rule's own folder may be a link
//!    itself: people do move Downloads to another drive, and the rules below still apply there.
//! 3. Refuse system folders, protected paths, and folders that contain protected files.
//! 4. Rename through the same open handle, so nothing can be swapped between check and move.
//!
//! Each move is written to the batch's manifest first, so a crash never loses an original path.

use super::paths::{append_line, env_dir, load_lines, read_lines};
use crate::win::{Owned, aligned, wide};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

pub type Res<T> = Result<T, String>;

/// An open file or folder that was not followed through a link.
pub struct Opened {
    h: Owned,
    attrs: u32,
}

impl Opened {
    pub fn handle(&self) -> HANDLE {
        self.h.0
    }
    /// Symbolic links and junctions.
    pub fn is_link(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }
    pub fn is_dir(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
    /// The full path Windows reports for the open file, with every link resolved.
    pub fn real(&self) -> Res<PathBuf> {
        let mut buf = vec![0u16; 32_768];
        // SAFETY: the handle is open and the buffer length is passed by the slice.
        let n = unsafe { GetFinalPathNameByHandleW(self.h.0, &mut buf, Default::default()) } as usize;
        if n == 0 || n > buf.len() {
            return Err("Windows could not tell where this file really is".into());
        }
        let s = String::from_utf16(&buf[..n]).map_err(|_| "the path is not valid text")?;
        Ok(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)))
    }
}

/// Adds the `\\?\` prefix, so paths longer than 260 characters work.
fn verbatim(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    if s.starts_with(r"\\") { p.into() } else { PathBuf::from(format!(r"\\?\{s}")) }
}

fn open_with(path: &Path, access: u32) -> Res<Opened> {
    open_shared(path, access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
}

fn open_shared(path: &Path, access: u32, share: FILE_SHARE_MODE) -> Res<Opened> {
    let w = wide(verbatim(path));
    // SAFETY: NUL-terminated path; the handle is closed by `Owned`; `info` matches its class.
    unsafe {
        let h = CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            share,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .map(Owned)
        .map_err(|e| match e.code().0 as u32 & 0xffff {
            5 => "Windows denied access".to_string(),
            32 => "it is in use by another program".to_string(),
            _ => e.message(),
        })?;
        let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
        let size = size_of_val(&info) as u32;
        GetFileInformationByHandleEx(h.0, FileAttributeTagInfo, (&raw mut info).cast(), size).map_err(|e| e.message())?;
        // Cloud placeholders (OneDrive) also carry a tag, but are not links.
        const NAME_SURROGATE: u32 = 0x2000_0000;
        let link = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && info.ReparseTag & NAME_SURROGATE != 0;
        let attrs = info.FileAttributes & !FILE_ATTRIBUTE_REPARSE_POINT.0 | if link { FILE_ATTRIBUTE_REPARSE_POINT.0 } else { 0 };
        Ok(Opened { h, attrs })
    }
}

/// Opens a path for looking at its owner and attributes, without following links.
pub fn open_no_follow(path: &Path) -> Res<Opened> {
    open_with(path, READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)
}

/// Resolves every link in a path that exists.
pub fn real_path(path: &Path) -> Res<PathBuf> {
    let p = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let s = p.to_string_lossy();
    Ok(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)))
}

fn lower(p: &Path) -> String {
    let s = p.to_string_lossy();
    // `walk` gives long-path names, which mean the same place.
    let s = s.strip_prefix(r"\\?\UNC\").map_or(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(), |r| format!(r"\\{r}"));
    s.trim_end_matches('\\').to_lowercase()
}

/// Whether two paths are written for the same place.
pub fn same(a: &Path, b: &Path) -> bool {
    lower(a) == lower(b)
}

/// True when `p` is `base` or anything inside it. Case is ignored, as Windows does.
pub fn inside(p: &Path, base: &Path) -> bool {
    let (p, b) = (lower(p), lower(base));
    !b.is_empty() && (p == b || p.strip_prefix(&b).is_some_and(|r| r.starts_with('\\')))
}

fn drive(p: &Path) -> Option<char> {
    match p.components().next()? {
        Component::Prefix(x) => match x.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase() as char),
            _ => None,
        },
        _ => None,
    }
}

/// What must never be touched.
#[derive(Clone, Default)]
pub struct Guard {
    /// These folders and everything in them.
    pub all: Vec<PathBuf>,
    /// These folders themselves (their contents may be cleaned by a rule).
    pub itself: Vec<PathBuf>,
    /// Exceptions inside `all`: Windows' own temp and dump folders.
    pub except: Vec<PathBuf>,
    /// File endings such as ".kdbx".
    pub endings: Vec<String>,
}

impl Guard {
    /// System folders, the user's own folders, and the protected paths from the settings.
    /// An entry such as `*.kdbx` protects every file with that ending.
    pub fn new(protected: &[String], own: &[PathBuf]) -> Self {
        let win = env_dir("SystemRoot");
        let home = env_dir("USERPROFILE");
        let mut g = Guard {
            except: ["Temp", "Minidump", "MEMORY.DMP", "LiveKernelReports"].map(|x| win.join(x)).to_vec(),
            // Password databases and private keys. Nobody wants a cleaner near those.
            endings: [".kdbx", ".kdb", ".ppk", ".pfx"].map(String::from).to_vec(),
            ..Default::default()
        };
        for pf in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"].map(env_dir) {
            for x in ["Common Files", "WindowsApps", "ModifiableWindowsApps", "Package Cache"] {
                g.all.push(pf.join(x));
            }
            g.itself.push(pf.join("Microsoft"));
            g.itself.push(pf);
        }
        g.all.push(win);
        // The running program itself, wherever it is.
        g.all.extend(std::env::current_exe().ok().and_then(|e| real_path(&e).ok()));
        g.all.extend([".ssh", ".gnupg", ".aws", ".azure", ".kube"].map(|x| home.join(x)));
        g.all.push(env_dir("APPDATA").join("gnupg"));
        g.all.extend(own.iter().cloned());
        let folders = [
            "Desktop",
            "Documents",
            "Downloads",
            "Music",
            "Pictures",
            "Videos",
            "OneDrive",
            r"AppData\Local\Microsoft",
            r"AppData\Local\Packages",
            r"AppData\Local\Programs",
            r"AppData\Local\Temp",
            r"AppData\LocalLow",
            r"AppData\Roaming\Microsoft",
        ];
        g.itself.extend(folders.map(|x| home.join(x)));
        g.itself.push(home);
        g.itself.extend(super::paths::user_folders());
        for p in protected.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
            match p.strip_prefix('*') {
                Some(end) if end.starts_with('.') => g.endings.push(end.to_lowercase()),
                _ => g.all.push(super::paths::full(p)),
            }
        }
        // Protect every path as written and the place it links to.
        for list in [&mut g.all, &mut g.itself, &mut g.except] {
            let real: Vec<_> = list.iter().filter_map(|p| real_path(p).ok()).filter(|r| !list.contains(r)).collect();
            list.extend(real);
        }
        g
    }

    fn ending(&self, p: &Path) -> bool {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        self.endings.iter().any(|e| n.ends_with(e))
    }

    /// Checks a real (fully resolved) path.
    pub fn allows(&self, p: &Path) -> Res<()> {
        let normal = p.components().filter(|c| matches!(c, Component::Normal(_))).count();
        if drive(p).is_none() || normal == 0 || p.components().any(|c| c == Component::ParentDir) {
            return Err("it is not a file or folder on a local drive".into());
        }
        // Things inside an exception are fine; the exception itself only when it is a dump file.
        let excepted = self.except.iter().any(|e| inside(p, e) && (lower(p) != lower(e) || lower(e).ends_with(".dmp")));
        for a in &self.all {
            if inside(a, p) || inside(p, a) && !excepted {
                return Err(format!("{} is protected", a.display()));
            }
        }
        if let Some(a) = self.itself.iter().find(|a| inside(a, p)) {
            return Err(format!("{} is protected", a.display()));
        }
        if self.ending(p) {
            return Err("this kind of file is protected".into());
        }
        Ok(())
    }

    /// Looks for protected files inside a folder that would move as a whole.
    fn contents(&self, dir: &Path) -> Res<()> {
        if self.endings.is_empty() {
            return Ok(());
        }
        let mut found = None;
        let all = walk(dir, &mut |p, _| {
            if self.ending(p) {
                found = Some(p.to_path_buf());
            }
            found.is_none()
        });
        match found {
            Some(p) => Err(format!("it contains the protected file {}", p.display())),
            None if !all => Err("a folder in it cannot be read, so Triage cannot tell what it holds".into()),
            None => Ok(()),
        }
    }
}

/// Visits every file below `dir` without following links. Stops early when `f` returns false.
/// True when it saw everything.
pub fn walk(dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata) -> bool) -> bool {
    let (mut todo, mut all) = (vec![verbatim(dir)], true);
    while let Some(d) = todo.pop() {
        let Ok(rd) = fs::read_dir(&d) else {
            all = false;
            continue;
        };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                todo.push(e.path());
            } else if !t.is_symlink() && !e.metadata().map_or(true, |m| f(&e.path(), &m)) {
                return false;
            }
        }
    }
    all
}

/// One moved item, as written to the batch manifest before it moves.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Moved {
    pub from: PathBuf,
    pub stored: String,
    pub bytes: u64,
}

/// Where cleaned files wait. One folder per clean, called a batch.
#[derive(Clone)]
pub struct UndoArea {
    pub root: PathBuf,
    /// Other drives that get their own hidden folder, so moves stay instant renames. Only fixed
    /// drives: a stick that is pulled out would take the undo with it.
    pub others: Vec<char>,
}

const MANIFEST: &str = "manifest.jsonl";

impl UndoArea {
    fn root_for(&self, p: &Path) -> Res<PathBuf> {
        match (drive(p), drive(&self.root)) {
            (Some(a), Some(b)) if a == b => Ok(self.root.clone()),
            (Some(a), _) if self.others.contains(&a) => Ok(PathBuf::from(format!(r"{a}:\.triage-undo"))),
            _ => Err("it is on a drive Triage cannot undo on, such as a USB stick".into()),
        }
    }

    fn batch_dir(&self, batch: &str, near: &Path) -> Res<PathBuf> {
        if batch.is_empty() || !batch.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("not a valid undo id".into());
        }
        Ok(self.root_for(near)?.join(batch))
    }

    /// Every folder that may hold batches.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut v = vec![self.root.clone()];
        v.extend(self.others.iter().map(|d| PathBuf::from(format!(r"{d}:\.triage-undo"))));
        v.retain(|p| p.is_dir());
        v
    }

    fn dirs(&self, batch: &str) -> Vec<PathBuf> {
        let ok = !batch.is_empty() && batch.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        self.roots().into_iter().map(|r| r.join(batch)).filter(|d| ok && d.is_dir()).collect()
    }

    /// All checks for one item, without changing anything. This is the dry run.
    /// `within` is the folder the cleaner rule works in.
    pub fn check(&self, guard: &Guard, within: &Path, item: &Path) -> Res<()> {
        self.prepare(guard, within, item, FILE_READ_ATTRIBUTES.0).map(|_| ())
    }

    fn prepare(&self, guard: &Guard, within: &Path, item: &Path, access: u32) -> Res<(Opened, PathBuf)> {
        let o = open_with(item, access)?;
        if o.is_link() {
            return Err("it is a link, and Triage never follows links".into());
        }
        let real = o.real()?;
        let within = real_path(within)?;
        if !inside(&real, &within) {
            return Err(format!("it really lives in {}, outside the folder being cleaned", real.display()));
        }
        guard.allows(&real)?;
        self.root_for(&real)?;
        if o.is_dir() {
            guard.contents(&real)?;
        }
        Ok((o, real))
    }

    /// Moves one item into the undo area.
    pub fn take(&self, guard: &Guard, batch: &str, within: &Path, item: &Path, bytes: u64) -> Res<Moved> {
        let (o, real) = self.prepare(guard, within, item, DELETE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0)?;
        let dir = self.batch_dir(batch, &real)?;
        fs::create_dir_all(&dir).map_err(|e| format!("could not create the undo area: {e}"))?;
        if !inside(&dir, &self.root) {
            hide(dir.parent().unwrap_or(&dir));
        }
        // A batch belongs to one process, so counting here is enough for unique names.
        static N: AtomicU32 = AtomicU32::new(0);
        let m = Moved { from: real, stored: format!("{:05}", N.fetch_add(1, Ordering::Relaxed)), bytes };
        append_line(&dir.join(MANIFEST), &m)?;
        rename(&o, &dir.join(&m.stored))?;
        Ok(m)
    }

    /// Puts a whole batch back where it was. Returns (restored, problems).
    pub fn restore(&self, batch: &str) -> (usize, Vec<String>) {
        let (mut done, mut bad) = (0, Vec::new());
        for dir in self.dirs(batch) {
            let record = match load_lines::<Moved>(&dir.join(MANIFEST)) {
                Ok(l) => l,
                Err(e) => {
                    bad.push(e);
                    continue;
                }
            };
            let mut left = 0;
            // Newest first, so nested items go back in the right order.
            for m in record.good.iter().rev() {
                let stored = dir.join(&m.stored);
                if fs::symlink_metadata(&stored).is_err() {
                    continue; // Never moved, or already restored.
                }
                match self.restore_one(&dir, m) {
                    Ok(()) => done += 1,
                    Err(e) => {
                        left += 1;
                        bad.push(format!("{}: {e}", m.from.display()));
                    }
                }
            }
            // Files the record does not explain are never deleted, only reported.
            let kept = fs::read_dir(&dir).map_or(0, |d| d.flatten().filter(|e| e.file_name() != MANIFEST).count());
            if kept == 0 {
                let _ = fs::remove_file(dir.join(MANIFEST)).and_then(|_| fs::remove_dir(&dir));
            } else if kept > left {
                bad.push(format!("part of the undo record is damaged. {} still in {}", kept - left, dir.display()));
            }
        }
        (done, bad)
    }

    fn restore_one(&self, dir: &Path, m: &Moved) -> Res<()> {
        if m.stored.contains(['\\', '/', '.', ':']) {
            return Err("the undo record is damaged".into());
        }
        let parent = m.from.parent().ok_or("the undo record is damaged")?;
        // The nearest folder that still exists must be where it was, before anything is created.
        let near = parent.ancestors().find(|p| p.is_dir()).ok_or("its old drive is gone")?;
        // Without delete sharing nobody can rename or remove the folder while the handle is open.
        // Windows only enforces that for handles that ask for more than attributes.
        let straight = |p: &Path| -> Res<_> {
            let list = FILE_LIST_DIRECTORY.0 | READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0;
            let o = open_shared(p, list, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
            let same = !o.is_link() && lower(&o.real()?) == lower(p);
            if same { Ok(o) } else { Err("its old folder now links somewhere else".into()) }
        };
        let _near = straight(near)?;
        fs::create_dir_all(verbatim(parent)).map_err(|e| format!("could not recreate its folder: {e}"))?;
        // Held until the rename is done, so it cannot be swapped for a link.
        let _held = straight(parent)?;
        if fs::symlink_metadata(verbatim(&m.from)).is_ok() {
            return Err("something with the same name is there now, so the old copy was kept in the undo area".into());
        }
        let o = open_with(&dir.join(&m.stored), DELETE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0)?;
        rename(&o, &m.from)
    }

    /// Where the files of a batch came from.
    pub fn origins(&self, batch: &str) -> Vec<PathBuf> {
        self.dirs(batch).iter().flat_map(|d| read_lines::<Moved>(&d.join(MANIFEST))).map(|m| m.from).collect()
    }

    /// Batches in Triage's own folder with files in them: (name, items, bytes).
    pub fn batches(&self) -> Vec<(String, u32, u64)> {
        let names = fs::read_dir(&self.root).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        names
            .filter(|n| batch_time(n).is_some())
            .map(|n| {
                let list = read_lines::<Moved>(&self.root.join(&n).join(MANIFEST));
                let here = list.iter().filter(|m| fs::symlink_metadata(self.root.join(&n).join(&m.stored)).is_ok());
                let (items, bytes) = here.fold((0, 0), |a, m| (a.0 + 1, a.1 + m.bytes));
                (n, items, bytes)
            })
            .filter(|b| b.1 > 0)
            .collect()
    }

    /// Bytes waiting in a batch.
    pub fn size(&self, batch: &str) -> u64 {
        self.dirs(batch)
            .iter()
            .flat_map(|d| read_lines::<Moved>(&d.join(MANIFEST)).into_iter().map(|m| (d.join(&m.stored), m.bytes)))
            .filter(|(p, _)| fs::symlink_metadata(p).is_ok())
            .map(|(_, b)| b)
            .sum()
    }

    /// Deletes a batch for good. Its space is free afterwards.
    pub fn purge(&self, batch: &str) -> Res<()> {
        self.dirs(batch).iter().try_for_each(|d| self.remove_batch(d))
    }

    /// Batches older than `days`, by the time in their name.
    pub fn expired(&self, days: u32, now: i64) -> Vec<String> {
        let mut v: Vec<String> = self
            .roots()
            .iter()
            .filter_map(|r| fs::read_dir(r).ok())
            .flat_map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()))
            .filter(|n| batch_time(n).is_some_and(|t| now - t > days as i64 * 86_400))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Removes undo folders that are empty. One that still holds another copy's files stays.
    pub fn drop_empty_roots(&self) {
        for r in self.roots() {
            let _ = fs::remove_dir(r);
        }
    }

    fn remove_batch(&self, dir: &Path) -> Res<()> {
        let o = open_no_follow(dir)?;
        let real = o.real()?;
        let ours = self.roots().iter().filter_map(|r| real_path(r).ok()).any(|r| real.parent() == Some(&r));
        drop(o);
        if !ours {
            return Err("it is not in the undo area".into());
        }
        clear_read_only(&real);
        fs::remove_dir_all(verbatim(&real)).map_err(|e| format!("could not empty the undo area: {e}"))
    }
}

/// A new batch id that sorts by time.
pub fn new_batch(now: i64) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!("{now}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// The time in a batch name, which is always `time-process-number`.
pub fn batch_time(name: &str) -> Option<i64> {
    let mut parts = name.split('-').map(|p| p.parse::<u32>().ok());
    let time = parts.next()??;
    (parts.next()?.is_some() && parts.next()?.is_some() && parts.next().is_none()).then_some(time as i64)
}

fn hide(dir: &Path) {
    let w = wide(dir);
    // SAFETY: NUL-terminated path. Only the look in Explorer depends on it.
    unsafe {
        let _ = SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_ATTRIBUTE_HIDDEN);
    }
}

fn clear_read_only(dir: &Path) {
    walk(dir, &mut |p, m| {
        let mut perm = m.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)] // Windows only has the one flag.
            perm.set_readonly(false);
            let _ = fs::set_permissions(p, perm);
        }
        true
    });
}

/// Renames an open file. Never replaces an existing one, never copies across drives.
fn rename(o: &Opened, to: &Path) -> Res<()> {
    let name: Vec<u16> = wide(verbatim(to));
    let bytes = (name.len() - 1) * 2;
    let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + bytes + 2;
    let mut buf = aligned(size);
    // SAFETY: the buffer is aligned, zeroed and large enough for the header plus the whole name.
    unsafe {
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).FileNameLength = bytes as u32;
        let dst = (&raw mut (*info).FileName).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len());
        SetFileInformationByHandle(o.handle(), FileRenameInfo, info.cast(), size as u32).map_err(|e| match e.code().0 as u32 & 0xffff {
            32 => "it is in use by another program".into(),
            // Windows gives the same answer for a folder with an open file in it.
            5 => "a program is using something in it, or Windows does not allow it".into(),
            _ => e.message(),
        })
    }
}

/// Removes one of Triage's own files or folders (never the user's). `own` lists the only folders
/// it may touch.
pub fn remove_own(own: &[PathBuf], path: &Path) -> Res<()> {
    let Ok(o) = open_no_follow(path) else { return Ok(()) };
    let real = o.real()?;
    let is_dir = o.is_dir();
    drop(o);
    if !own.iter().filter_map(|d| real_path(d).ok()).any(|d| inside(&real, &d)) {
        return Err(format!("{} does not belong to Triage", real.display()));
    }
    if is_dir {
        clear_read_only(&real);
        fs::remove_dir_all(verbatim(&real))
    } else {
        fs::remove_file(verbatim(&real))
    }
    .map_err(|e| format!("could not remove {}: {e}", real.display()))
}

/// Empties the Recycle Bin of every drive. There is no undo, so callers must say so first.
pub fn empty_recycle_bin() -> Res<()> {
    use windows::Win32::UI::Shell::*;
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    // SAFETY: a null path means every drive.
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags).map_err(|e| e.message()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TempDir, junction};

    fn setup() -> (TempDir, UndoArea, Guard) {
        let t = TempDir::new();
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
        (t, area, Guard::default())
    }

    #[test]
    fn move_and_restore_exactly() {
        let (t, area, g) = setup();
        let root = t.path().join("cache");
        let f = t.file(r"cache\a\one.bin", 10);
        t.file(r"cache\a\deep\two.bin", 20);
        let dir = root.join("a");
        let m = area.take(&g, "1-x", &root, &dir, 30).unwrap();
        assert!(!dir.exists());
        assert_eq!(m.from, dir);
        assert_eq!(area.size("1-x"), 30);
        assert_eq!(area.restore("1-x"), (1, vec![]));
        assert_eq!(fs::read(&f).unwrap().len(), 10);
        assert!(dir.join(r"deep\two.bin").exists());
        assert!(area.dirs("1-x").is_empty(), "an empty batch is removed");
    }

    #[test]
    fn dry_run_changes_nothing() {
        let (t, area, g) = setup();
        let f = t.file(r"cache\a.bin", 10);
        area.check(&g, &t.path().join("cache"), &f).unwrap();
        assert!(f.exists() && !area.root.exists());
    }

    #[test]
    fn never_follows_links() {
        let (t, area, g) = setup();
        let secret = t.file(r"outside\secret.txt", 5);
        t.file(r"cache\ok.txt", 5);
        let cache = t.path().join("cache");
        let link = cache.join("link");
        junction(&link, &t.path().join("outside"));
        // The link itself, and a file reached through it.
        assert!(area.take(&g, "1-x", &cache, &link, 0).unwrap_err().contains("link"));
        assert!(area.take(&g, "1-x", &cache, &link.join("secret.txt"), 0).unwrap_err().contains("outside"));
        assert!(secret.exists() && link.exists());
        // Moving and purging a folder that contains a link leaves the link's target alone.
        area.take(&g, "1-y", t.path(), &cache, 0).unwrap();
        area.purge("1-y").unwrap();
        assert!(secret.exists());
    }

    #[test]
    fn symlinks_are_refused_too() {
        let (t, area, g) = setup();
        let target = t.file(r"outside\a.txt", 5);
        t.file(r"cache\ok.txt", 5);
        let link = t.path().join(r"cache\sym.txt");
        // Creating symlinks needs developer mode or admin; junctions above cover PCs without.
        if std::os::windows::fs::symlink_file(&target, &link).is_ok() {
            assert!(area.take(&g, "1-x", &t.path().join("cache"), &link, 0).is_err());
            assert!(target.exists());
        }
    }

    #[test]
    fn protected_paths_and_endings() {
        let (t, area, mut g) = setup();
        let keep = t.file(r"cache\notes\keep.txt", 1);
        let vault = t.file(r"cache\other\deep\vault.KDBX", 1);
        let cache = t.path().join("cache");
        g.all.push(cache.join("NOTES"));
        g.endings.push(".kdbx".into());
        for p in [&keep, &cache.join("notes"), &vault, &cache.join("other")] {
            assert!(area.take(&g, "1-x", &cache, p, 0).is_err(), "{p:?}");
        }
        // A folder above a protected one is refused as well.
        assert!(area.take(&g, "1-x", t.path(), &cache, 0).unwrap_err().contains("protected"));
        assert!(keep.exists() && vault.exists());
    }

    #[test]
    fn system_folders_are_refused() {
        let g = Guard::new(&[r"%USERPROFILE%\keep".into(), "*.pwd".into()], &[]);
        let win = env_dir("SystemRoot");
        let home = env_dir("USERPROFILE");
        let bad = [
            PathBuf::from(r"C:\"),
            win.clone(),
            win.join("System32"),
            win.join(r"System32\drivers\etc\hosts"),
            win.join("WinSxS"),
            win.join("Temp"),
            env_dir("ProgramFiles"),
            env_dir("ProgramFiles").join(r"WindowsApps\x"),
            env_dir("ProgramData"),
            home.clone(),
            home.join("Documents"),
            home.join("AppData"),
            home.join(r".ssh\id_ed25519"),
            home.join(r"keep\sub\file"),
            home.join(r"x\safe.PWD"),
            PathBuf::from(r"\\server\share\x"),
            PathBuf::from(r"relative\path"),
        ];
        for p in bad {
            assert!(g.allows(&p).is_err(), "{p:?} must be refused");
        }
        for p in [win.join(r"Temp\x.tmp"), win.join("MEMORY.DMP"), home.join(r"AppData\Local\Temp\x")] {
            assert!(g.allows(&p).is_ok(), "{p:?} may be cleaned");
        }
    }

    #[test]
    fn similar_names_are_not_inside() {
        assert!(inside(Path::new(r"C:\a\B"), Path::new(r"c:\A")));
        assert!(!inside(Path::new(r"C:\abc"), Path::new(r"C:\ab")));
        assert!(inside(Path::new(r"\\?\C:\Me\OneDrive\x"), Path::new(r"C:\me\onedrive")), "as `walk` writes them");
        assert!(!inside(Path::new(r"C:\a"), Path::new("")));
    }

    #[test]
    fn read_only_long_and_busy_files() {
        let (t, area, g) = setup();
        let cache = t.path().join("cache");
        // Read-only.
        let ro = t.file(r"cache\ro.bin", 3);
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        area.take(&g, "1-ro", &cache, &ro, 3).unwrap();
        area.purge("1-ro").unwrap();
        assert_eq!(area.size("1-ro"), 0);
        assert!(area.dirs("1-ro").is_empty());
        // Longer than 260 characters.
        let mut long = verbatim(&cache);
        for _ in 0..8 {
            long.push("d".repeat(60));
        }
        fs::create_dir_all(&long).unwrap();
        let f = long.join("long.bin");
        fs::write(&f, "x").unwrap();
        area.take(&g, "1-long", &cache, &f, 1).unwrap();
        assert!(!f.exists());
        assert_eq!(area.restore("1-long").0, 1);
        assert!(f.exists());
        // In use by another program that does not share it.
        use std::os::windows::fs::OpenOptionsExt;
        let busy = t.file(r"cache\busy.bin", 3);
        let _hold = fs::OpenOptions::new().read(true).share_mode(0).open(&busy).unwrap();
        assert!(area.take(&g, "1-busy", &cache, &busy, 3).unwrap_err().contains("in use"));
        // One open file holds its whole folder.
        assert!(area.take(&g, "1-busy", t.path(), &cache, 3).unwrap_err().contains("using something"));
        assert!(busy.exists());
    }

    #[test]
    fn a_damaged_record_never_costs_files() {
        let (t, area, g) = setup();
        let cache = t.path().join("cache");
        let (a, b) = (t.file(r"cache\a.txt", 3), t.file(r"cache\b.txt", 3));
        for f in [&a, &b] {
            area.take(&g, "1-x", &cache, f, 3).unwrap();
        }
        let dir = area.root.join("1-x");
        let text = fs::read(dir.join(MANIFEST)).unwrap();
        let cut = text.iter().position(|c| *c == b'\n').unwrap() + 9;
        // The second line is torn in the middle, with a byte that is not text.
        fs::write(dir.join(MANIFEST), [&text[..cut], b"\xff"].concat()).unwrap();
        let (n, bad) = area.restore("1-x");
        assert_eq!((n, bad.len()), (1, 1), "{bad:?}");
        assert!(a.exists() && fs::read_dir(&dir).unwrap().count() == 2, "the unexplained file stays");
        // Without any record nothing is deleted either.
        fs::remove_file(dir.join(MANIFEST)).unwrap();
        assert_eq!(area.restore("1-x").1.len(), 1);
        assert!(dir.exists());
    }

    #[test]
    fn the_running_program_is_protected() {
        let me = std::env::current_exe().unwrap();
        assert!(Guard::new(&[], &[]).allows(&real_path(&me).unwrap()).is_err());
    }

    #[test]
    fn restore_never_overwrites() {
        let (t, area, g) = setup();
        let f = t.file(r"cache\a.txt", 3);
        area.take(&g, "1-x", &t.path().join("cache"), &f, 3).unwrap();
        fs::write(&f, "new").unwrap();
        let (n, bad) = area.restore("1-x");
        assert_eq!((n, bad.len()), (0, 1));
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(area.size("1-x"), 3, "the old copy is kept");
    }

    #[test]
    fn restore_refuses_a_swapped_folder() {
        let (t, area, g) = setup();
        let f = t.file(r"cache\sub\a.txt", 3);
        area.take(&g, "1-x", &t.path().join("cache"), &f, 3).unwrap();
        let sub = t.path().join(r"cache\sub");
        fs::remove_dir(&sub).unwrap();
        fs::create_dir(t.path().join("evil")).unwrap();
        junction(&sub, &t.path().join("evil"));
        assert_eq!(area.restore("1-x").0, 0);
        assert!(!t.path().join(r"evil\a.txt").exists());
    }

    #[test]
    fn old_batches_expire() {
        let (t, area, g) = setup();
        let f = t.file(r"cache\a.txt", 3);
        area.take(&g, "1000-1-0", &t.path().join("cache"), &f, 3).unwrap();
        assert!(area.expired(7, 1000 + 7 * 86_400).is_empty());
        assert_eq!(area.expired(7, 1001 + 7 * 86_400), ["1000-1-0"]);
        assert!(area.purge("../cache").is_ok() && t.path().join("cache").exists(), "ids cannot escape");
    }

    #[test]
    fn remove_own_stays_in_its_folder() {
        let (t, ..) = setup();
        let (mine, other) = (t.file(r"mine\a", 1), t.file(r"other\b", 1));
        let own = [t.path().join("mine")];
        assert!(remove_own(&own, &other).is_err() && other.exists());
        remove_own(&own, &mine).unwrap();
        assert!(!mine.exists());
        remove_own(&own, &mine).unwrap(); // Already gone is fine.
    }
}
