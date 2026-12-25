//! What one process has to do with the rest of the PC. Only read when somebody asks.

use super::procs::open;
use super::{Owned, unwide};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
use windows::Win32::System::Diagnostics::ProcessSnapshotting::*;
use windows::Win32::System::Threading::*;
use windows::core::{BOOL, PWSTR};

/// Whether Windows stops when this process ends.
pub fn critical(pid: u32) -> bool {
    let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut b = BOOL::default();
    // SAFETY: a valid handle and out pointer.
    unsafe { IsProcessCritical(h.0, &mut b).is_ok() && b.as_bool() }
}

/// "Contoso.PhotoApp_1.2.0.0_x64__8wekyb3d8bbwe" for programs from the Store or an MSIX package.
pub fn package(pid: u32) -> Option<String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut b, mut n) = ([0u16; 256], 256);
    // SAFETY: `n` is the length of the buffer in characters.
    let r = unsafe { GetPackageFullName(h.0, &mut n, Some(PWSTR(b.as_mut_ptr()))) };
    (r == ERROR_SUCCESS).then(|| unwide(&b))
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct OpenFile {
    pub path: String,
    /// Bytes its place in the file moved while Triage looked.
    pub moved: u64,
    /// Unix seconds of the last write.
    pub written: i64,
}

/// A file as one look saw it. The number is that of the handle in its own process.
struct Look {
    handle: usize,
    path: String,
    written: i64,
    place: i64,
}

/// One look at the files behind these handles, or behind all of them. Each one is copied, looked at and
/// closed at once: as long as a copy is open, its program may not be able to rename or delete the file.
fn look(pid: u32, which: Option<Vec<usize>>, places: bool, end: Instant) -> Option<Vec<Look>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (allowed, may) = std::sync::mpsc::channel();
    // Some pipes block whoever asks about them for good. Then only this thread waits.
    std::thread::spawn(move || {
        let p = open(pid, PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ);
        let list = p.as_ref().and_then(|p| which.or_else(|| Some(handles(p)?.into_iter().map(|h| h.0 as usize).collect())));
        let _ = allowed.send(list.is_some());
        for h in list.into_iter().flatten() {
            if let Some(l) = p.as_ref().and_then(|p| named(p, h, places))
                && tx.send(l).is_err()
            {
                return;
            }
        }
    });
    let left = || end.saturating_duration_since(Instant::now());
    may.recv_timeout(left()).unwrap_or(false).then_some(())?;
    Some(std::iter::from_fn(|| rx.recv_timeout(left()).ok()).collect())
}

/// Files a process has open, those it reads or writes right now first. Some programs read in a way
/// that does not move the place in the file, so none may look busy. `None` when Windows does not allow it.
/// `watch` is how long to look for files that move on. Without it `moved` is always 0.
pub fn files(pid: u32, watch: Duration) -> Option<Vec<OpenFile>> {
    let most = Duration::from_secs(if watch.is_zero() { 1 } else { 3 });
    let places = !watch.is_zero();
    let first = look(pid, None, places, Instant::now() + most)?;
    let mut later: BTreeMap<usize, Look> = BTreeMap::new();
    if places {
        std::thread::sleep(watch);
        let again = look(pid, Some(first.iter().map(|l| l.handle).collect()), true, Instant::now() + most);
        later = again.into_iter().flatten().map(|l| (l.handle, l)).collect();
    }
    let mut all: BTreeMap<String, OpenFile> = BTreeMap::new();
    for l in first {
        // The number may belong to another file by now.
        let moved = later.get(&l.handle).filter(|x| x.path == l.path).map_or(0, |x| x.place.abs_diff(l.place));
        let f = all.entry(l.path.clone()).or_insert(OpenFile { path: l.path, moved: 0, written: l.written });
        f.moved += moved;
    }
    let mut v: Vec<_> = all.into_values().collect();
    v.sort_by_key(|f| std::cmp::Reverse((f.moved, f.written)));
    Some(v)
}

/// The handles of a process that are files, through Windows' process snapshots.
fn handles(p: &Owned) -> Option<Vec<HANDLE>> {
    let mut snap = HPSS::default();
    let what = PSS_CAPTURE_HANDLES | PSS_CAPTURE_HANDLE_BASIC_INFORMATION;
    // SAFETY: the snapshot and the marker are freed on every path. An entry is read only after a
    // successful call, and its strings live as long as the snapshot.
    unsafe {
        if PssCaptureSnapshot(p.0, what, None, &mut snap) != 0 {
            return None;
        }
        let mut mark = HPSSWALK::default();
        let mut out = Vec::new();
        if PssWalkMarkerCreate(None, &mut mark) == 0 {
            loop {
                let mut e = PSS_HANDLE_ENTRY::default();
                let b = std::slice::from_raw_parts_mut((&raw mut e).cast::<u8>(), size_of::<PSS_HANDLE_ENTRY>());
                if PssWalkSnapshot(snap, PSS_WALK_HANDLES, mark, Some(b)) != 0 {
                    break;
                }
                let kind = if e.TypeName.is_null() {
                    String::new()
                } else {
                    String::from_utf16_lossy(std::slice::from_raw_parts(e.TypeName.0, e.TypeNameLength as usize / 2))
                };
                if kind.trim_end_matches('\0') == "File" {
                    // The pipes that block have these rights, so they come last.
                    out.push((e.GrantedAccess == 0x0012_019F, e.Handle));
                }
            }
            PssWalkMarkerFree(mark);
        }
        PssFreeSnapshot(GetCurrentProcess(), snap);
        out.sort_by_key(|x| x.0);
        Some(out.into_iter().map(|x| x.1).collect())
    }
}

/// The path, the last write and the place in it, for files on a drive. Folders are left out.
fn named(p: &Owned, theirs: usize, places: bool) -> Option<Look> {
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQueryInformationFile(h: HANDLE, status: *mut [usize; 2], out: *mut i64, size: u32, what: u32) -> i32;
    }
    const POSITION: u32 = 14;
    let mut mine = HANDLE::default();
    // SAFETY: the copy is closed by `Owned`; buffers are passed with their size.
    unsafe {
        DuplicateHandle(p.0, HANDLE(theirs as *mut _), GetCurrentProcess(), &mut mine, 0, false, DUPLICATE_SAME_ACCESS).ok()?;
        let mine = Owned(mine);
        (GetFileType(mine.0) == FILE_TYPE_DISK).then_some(())?;
        let mut i = BY_HANDLE_FILE_INFORMATION::default();
        GetFileInformationByHandle(mine.0, &mut i).ok()?;
        (i.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0).then_some(())?;
        let mut b = vec![0u16; 1024];
        let n = GetFinalPathNameByHandleW(mine.0, &mut b, FILE_NAME_NORMALIZED);
        (n > 0 && (n as usize) < b.len()).then_some(())?;
        let path = unwide(&b);
        let t = i.ftLastWriteTime;
        let written = super::filetime_to_unix((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64);
        // SetFilePointerEx would write the place back, and the program that owns the file shares it.
        let (mut place, mut status) = (0i64, [0usize; 2]);
        if places && NtQueryInformationFile(mine.0, &mut status, &mut place, 8, POSITION) != 0 {
            place = 0;
        }
        Some(Look { handle: theirs, path: path.strip_prefix(r"\\?\").unwrap_or(&path).to_string(), written, place })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_an_open_file_that_is_being_read() {
        use std::io::Read;
        let t = crate::testutil::TempDir::new();
        let file = t.path().join("busy.bin");
        std::fs::write(&file, vec![0u8; 1 << 20]).unwrap();
        let mut f = std::fs::File::open(&file).unwrap();
        let reader = std::thread::spawn(move || {
            for _ in 0..40 {
                let _ = f.read(&mut [0u8; 4096]);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let v = files(std::process::id(), Duration::from_secs(1)).unwrap();
        let hit = v.iter().find(|f| f.path.ends_with("busy.bin")).unwrap_or_else(|| panic!("{v:?}"));
        assert!(hit.moved > 0 && hit.written > 0, "{hit:?}");
        reader.join().unwrap();
        assert!(!critical(std::process::id()) && package(std::process::id()).is_none());
    }
}
