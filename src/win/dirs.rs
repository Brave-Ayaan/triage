//! Fast folder listings: names, real sizes on the drive and file numbers, many files per call.

use super::{Owned, aligned, wide};
use std::path::Path;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, GetLastError, NO_ERROR, SetLastError};
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

pub struct Entry {
    pub name: String,
    pub dir: bool,
    /// Points somewhere else: a junction, a symbolic link or a mounted drive.
    pub link: bool,
    /// Space taken on the drive, not the length of the file.
    pub bytes: u64,
    /// The same number means the same file under another name.
    pub id: i64,
    pub attrs: u32,
    /// Length of the file.
    pub len: u64,
    /// Unix times of the last write, of when it was made and of when it was last opened.
    pub written: i64,
    pub made: i64,
    pub read: i64,
}

fn long(p: &Path) -> Vec<u16> {
    let s = p.to_string_lossy();
    if s.starts_with(r"\\") { wide(p) } else { wide(format!(r"\\?\{s}")) }
}

/// Lists one folder. `None` when Windows does not let this user read it.
pub fn list(dir: &Path) -> Option<Vec<Entry>> {
    const SIZE: usize = 64 * 1024;
    let w = long(dir);
    // SAFETY: the path is NUL-terminated; the handle is closed by `Owned`.
    let h = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let h = Owned(h.ok()?);
    let mut buf = aligned(SIZE);
    let mut out = Vec::new();
    loop {
        // SAFETY: the buffer is passed with its size and Windows fills it with whole records.
        let more = unsafe { GetFileInformationByHandleEx(h.0, FileIdBothDirectoryInfo, buf.as_mut_ptr().cast(), SIZE as u32) };
        if let Err(e) = more {
            // An error in the middle, for example of a drive that was unplugged, is not the end.
            return (e.code() == ERROR_NO_MORE_FILES.to_hresult() || !out.is_empty()).then_some(out);
        }
        let mut at = 0;
        loop {
            // SAFETY: `at` follows the offsets Windows wrote, and each record starts aligned.
            let (e, name) = unsafe {
                let p = buf.as_ptr().cast::<u8>().add(at).cast::<FILE_ID_BOTH_DIR_INFO>();
                let name = std::slice::from_raw_parts((&raw const (*p).FileName).cast::<u16>(), (*p).FileNameLength as usize / 2);
                (&*p, String::from_utf16_lossy(name))
            };
            if name != "." && name != ".." {
                let a = e.FileAttributes;
                let is = |f: FILE_FLAGS_AND_ATTRIBUTES| a & f.0 != 0;
                let folder = is(FILE_ATTRIBUTE_DIRECTORY);
                // Compressed files, files with holes and files that are only in the cloud take less
                // space than the listing says.
                let special = is(FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_OFFLINE)
                    || is(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_REPARSE_POINT);
                let mut bytes = e.AllocationSize.max(0) as u64;
                // Files that Windows compressed for programs say nothing at all.
                let cloud = is(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE);
                let silent = bytes == 0 && e.EndOfFile > 4096 && !cloud;
                if !folder && (special && bytes > 0 || silent) {
                    bytes = real(&dir.join(&name)).unwrap_or(bytes);
                }
                // In a folder's reparse record this field holds the kind of the link.
                let link = is(FILE_ATTRIBUTE_REPARSE_POINT) && folder && e.EaSize & 0x2000_0000 != 0;
                let time = |t: i64| super::filetime_to_unix(t.max(0) as u64);
                out.push(Entry {
                    name,
                    dir: folder,
                    link,
                    bytes,
                    id: e.FileId,
                    attrs: a,
                    len: e.EndOfFile.max(0) as u64,
                    written: time(e.LastWriteTime),
                    made: time(e.CreationTime),
                    read: time(e.LastAccessTime),
                });
            }
            if e.NextEntryOffset == 0 {
                break;
            }
            at += e.NextEntryOffset as usize;
        }
    }
}

/// Space a compressed or partly stored file takes. Never downloads a cloud file.
fn real(p: &Path) -> Option<u64> {
    let (w, mut high) = (long(p), 0);
    // SAFETY: the path is NUL-terminated and the out pointer valid.
    unsafe {
        SetLastError(NO_ERROR);
        let low = GetCompressedFileSizeW(PCWSTR(w.as_ptr()), Some(&mut high));
        (low != u32::MAX || GetLastError() == NO_ERROR).then_some((high as u64) << 32 | low as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_names_sizes_and_links() {
        let t = crate::testutil::TempDir::new();
        t.file("big.bin", 200_000);
        t.file(r"sub\x.txt", 5);
        std::fs::hard_link(t.path().join("big.bin"), t.path().join("same.bin")).unwrap();
        crate::testutil::junction(&t.path().join("jump"), &t.path().join("sub"));
        let l = list(t.path()).unwrap();
        let get = |n: &str| l.iter().find(|e| e.name == n).unwrap();
        assert_eq!(l.len(), 4);
        assert!((200_000..300_000).contains(&get("big.bin").bytes));
        assert_eq!(get("big.bin").id, get("same.bin").id);
        assert!(get("sub").dir && !get("sub").link && get("jump").link);
        assert!(list(&t.path().join("nothing")).is_none());
    }
}
