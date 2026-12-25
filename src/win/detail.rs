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

/// A handle on its way to another thread.
struct Moving(Owned);
// SAFETY: a file handle belongs to the process, not to a thread.
unsafe impl Send for Moving {}

/// Files a process has open, those it reads or writes right now first. Some programs read in a way
/// that does not move the place in the file, so none may look busy. `None` when Windows does not allow it.
/// `watch` is how long to look for files that move on. Without it `moved` is always 0.
pub fn files(pid: u32, watch: Duration) -> Option<Vec<OpenFile>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (allowed, may) = std::sync::mpsc::channel();
    // Some pipes block whoever asks about them for good. Then only this thread waits.
    std::thread::spawn(move || {
        let p = open(pid, PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ);
        let list = p.as_ref().and_then(handles);
        let _ = allowed.send(list.is_some());
        for h in list.into_iter().flatten() {
            if let Some((h, path, written)) = p.as_ref().and_then(|p| named(p, h))
                && tx.send((Moving(h), path, written)).is_err()
            {
                return;
            }
        }
    });
    let most = if watch.is_zero() { Duration::from_secs(1) } else { Duration::from_secs(3) };
    let end = Instant::now() + most;
    if !may.recv_timeout(most).unwrap_or(false) {
        return None;
    }
    let mut list = Vec::new();
    while let Ok(f) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        list.push(f);
    }
    let place = |h: &Moving| {
        #[link(name = "ntdll", kind = "raw-dylib")]
        unsafe extern "system" {
            fn NtQueryInformationFile(h: HANDLE, status: *mut [usize; 2], out: *mut i64, size: u32, what: u32) -> i32;
        }
        const POSITION: u32 = 14;
        if watch.is_zero() {
            return 0;
        }
        // SetFilePointerEx would write the place back, and the program that owns the file shares it.
        let (mut at, mut status) = (0i64, [0usize; 2]);
        // SAFETY: a valid handle, and room for the status and for one 64-bit number. It only reads.
        let r = unsafe { NtQueryInformationFile(h.0.0, &mut status, &mut at, 8, POSITION) };
        if r == 0 { at } else { 0 }
    };
    let before: Vec<i64> = list.iter().map(|f| place(&f.0)).collect();
    std::thread::sleep(watch);
    let mut all: BTreeMap<String, OpenFile> = BTreeMap::new();
    for ((h, path, written), old) in list.into_iter().zip(before) {
        let moved = place(&h).abs_diff(old);
        let f = all.entry(path.clone()).or_insert(OpenFile { path, moved: 0, written });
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

/// A copy of the handle, the path and the last write, for files on a drive. Folders are left out.
fn named(p: &Owned, theirs: HANDLE) -> Option<(Owned, String, i64)> {
    let mut mine = HANDLE::default();
    // SAFETY: the copy is closed by `Owned`; buffers are passed with their size.
    unsafe {
        DuplicateHandle(p.0, theirs, GetCurrentProcess(), &mut mine, 0, false, DUPLICATE_SAME_ACCESS).ok()?;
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
        Some((mine, path.strip_prefix(r"\\?\").unwrap_or(&path).to_string(), written))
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
