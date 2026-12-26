//! What one process has to do with the rest of the PC. Only read when somebody asks.

use super::procs::open;
use super::{Owned, unwide};
use std::collections::BTreeMap;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::thread::JoinHandle;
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
    // While a program waits for changes in a folder, whoever asks about the folder waits too, and Windows
    // cannot cancel that. So only this thread waits, until it is ended.
    let asking = Arc::new(AtomicUsize::new(0));
    let state = asking.clone();
    let thread = std::thread::spawn(move || {
        let p = open(pid, PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ);
        let list = p.as_ref().and_then(|p| which.or_else(|| Some(handles(p)?.into_iter().map(|h| h.0 as usize).collect())));
        let _ = allowed.send(p.as_ref().filter(|_| list.is_some()).map(|p| p.0.0 as usize));
        for h in list.into_iter().flatten() {
            if state.load(SeqCst) == GIVEN_UP {
                return;
            }
            if let Some(l) = p.as_ref().and_then(|p| named(p, h, places, &state))
                && tx.send(l).is_err()
            {
                return;
            }
        }
    });
    let left = || end.saturating_duration_since(Instant::now());
    let process = may.recv_timeout(left()).ok().flatten();
    let seen = process.map(|_| std::iter::from_fn(|| rx.recv_timeout(left()).ok()).collect());
    give_up(&asking, &thread, process);
    seen
}

/// Instead of the handle a thread asks about: nobody waits for the answer any more.
const GIVEN_UP: usize = usize::MAX;

/// Ends a thread that hangs in `info`, and closes its two handles. Any other one ends by itself.
fn give_up(asking: &AtomicUsize, thread: &JoinHandle<()>, process: Option<usize>) {
    let copy = asking.swap(GIVEN_UP, SeqCst);
    if copy == 0 || copy == GIVEN_UP {
        return;
    }
    // SAFETY: the thread is inside `info`, and never leaves it now that it was given up. It holds no
    // lock there, and nobody else closes its handles.
    unsafe {
        let _ = TerminateThread(HANDLE(thread.as_raw_handle()), 0);
        for h in [Some(copy), process].into_iter().flatten() {
            let _ = CloseHandle(HANDLE(h as *mut _));
        }
    }
}

/// Facts about a file or folder on a drive. This is the question that can stay without an answer.
fn info(h: &Owned, asking: &AtomicUsize) -> Option<BY_HANDLE_FILE_INFORMATION> {
    let me = h.0.0 as usize;
    asking.compare_exchange(0, me, SeqCst, SeqCst).ok()?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a valid handle and out pointer.
    let ok = unsafe { GetFileType(h.0) == FILE_TYPE_DISK && GetFileInformationByHandle(h.0, &mut i).is_ok() };
    while asking.compare_exchange(me, 0, SeqCst, SeqCst).is_err() {
        // Given up a moment before the answer. The handles are closed already, and the end is near.
        std::thread::sleep(Duration::from_secs(1));
    }
    ok.then_some(i)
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
                    // Pipes and folders that a program waits for have these rights, so they come last.
                    out.push((matches!(e.GrantedAccess, 0x0012_019F | 0x0010_0081), e.Handle));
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
fn named(p: &Owned, theirs: usize, places: bool, asking: &AtomicUsize) -> Option<Look> {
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
        let i = info(&mine, asking)?;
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
    use windows::core::PCWSTR;

    /// A program waits for changes in a folder, and nobody else can ask about the folder until one comes.
    #[test]
    fn a_folder_that_does_not_answer_keeps_no_thread() {
        let t = crate::testutil::TempDir::new();
        let path = crate::win::wide(t.path());
        let (share, flags) = (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, FILE_FLAG_BACKUP_SEMANTICS);
        // SAFETY: the path ends with a zero, and the handle is closed by `Owned`.
        let folder = unsafe { CreateFileW(PCWSTR(path.as_ptr()), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, flags, None) };
        let folder = folder.unwrap().0 as usize;
        let waits = std::thread::spawn(move || {
            let (h, mut b, mut n) = (Owned(HANDLE(folder as *mut _)), [0u64; 64], 0);
            // SAFETY: the buffer is passed with its size and lives until the call returns.
            unsafe { ReadDirectoryChangesW(h.0, b.as_mut_ptr().cast(), 512, false, FILE_NOTIFY_CHANGE_FILE_NAME, Some(&mut n), None, None) }
                .is_ok()
        });
        std::thread::sleep(Duration::from_millis(300));
        let asking = Arc::new(AtomicUsize::new(0));
        let (state, me) = (asking.clone(), std::process::id());
        let asker = std::thread::spawn(move || {
            let p = open(me, PROCESS_DUP_HANDLE).unwrap();
            named(&p, folder, false, &state);
        });
        // SAFETY: the handle lives as long as `asker`.
        let ended = |ms| unsafe { WaitForSingleObject(HANDLE(asker.as_raw_handle()), ms) } == WAIT_OBJECT_0;
        let hung = !ended(500) && asking.load(SeqCst) != 0;
        give_up(&asking, &asker, None);
        let gone = ended(5000);
        t.file("new", 1);
        assert!(waits.join().unwrap() && hung && gone, "hung {hung}, gone {gone}");
        // Nobody asks any more after that.
        assert!(info(&Owned(HANDLE::default()), &asking).is_none());
    }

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
