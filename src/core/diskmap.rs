//! What fills a drive, by kind, for the treemap.

use super::scan::Control;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Games,
    Users,
    Windows,
    Apps,
    Dev,
    Media,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Games, Kind::Users, Kind::Windows, Kind::Apps, Kind::Dev, Kind::Media, Kind::Other];
    pub fn title(self) -> &'static str {
        match self {
            Kind::Games => "Games",
            Kind::Users => "Your files",
            Kind::Windows => "Windows",
            Kind::Apps => "Apps",
            Kind::Dev => "Dev",
            Kind::Media => "Media",
            Kind::Other => "Other",
        }
    }
}

/// The kind of a folder, given its parent's kind and depth below the drive.
fn folder(name: &str, parent: Kind, depth: u32) -> Kind {
    let n = name.to_lowercase();
    match n.as_str() {
        "steamapps" | "steamlibrary" | "epic games" | "xboxgames" | "riot games" | "gog games" | "ea games" | "ubisoft game launcher" => {
            return Kind::Games;
        }
        "games" if depth <= 1 => return Kind::Games,
        "node_modules" | ".cargo" | ".rustup" | ".nuget" | ".gradle" | ".m2" | "go-build" | ".vscode" | ".git" => return Kind::Dev,
        "target" if parent == Kind::Users => return Kind::Dev,
        _ => {}
    }
    match (depth, n.as_str()) {
        (0, "windows" | "$winreagent" | "windows.old" | "recovery" | "system volume information") => Kind::Windows,
        (0, "program files" | "program files (x86)" | "programdata") => Kind::Apps,
        (0, "users") => Kind::Users,
        (2, "appdata") if parent == Kind::Users => Kind::Apps,
        _ => parent,
    }
}

fn media(name: &str) -> bool {
    const ENDINGS: [&str; 16] =
        ["mp4", "mkv", "mov", "avi", "webm", "mp3", "flac", "wav", "m4a", "jpg", "jpeg", "png", "heic", "raw", "gif", "psd"];
    name.rsplit_once('.').is_some_and(|(_, e)| ENDINGS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Bytes per kind, in the order of `Kind::ALL`.
pub type Sizes = [u64; 7];

/// Adds up a drive. `each` sees the running total now and then. Folders Windows does not let
/// you open are left out, so the sum can be below the used space.
pub fn measure(root: &Path, ctl: &Control, each: &mut dyn FnMut(&Sizes)) -> Option<Sizes> {
    let mut sizes = [0; 7];
    let mut todo = vec![(root.to_path_buf(), Kind::Other, 0u32)];
    let mut n = 0u32;
    while let Some((dir, kind, depth)) = todo.pop() {
        if ctl.cancelled() {
            return None;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            // Links are not followed, so nothing is counted twice.
            let Ok(m) = e.metadata() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            if m.is_dir() {
                todo.push((e.path(), folder(&name, kind, depth), depth + 1));
            } else if m.is_file() {
                let k = if kind == Kind::Users && media(&name) { Kind::Media } else { kind };
                sizes[Kind::ALL.iter().position(|x| *x == k).unwrap_or(6)] += m.len();
            }
        }
        n += 1;
        if n.is_multiple_of(4000) {
            each(&sizes);
        }
    }
    Some(sizes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_files_by_kind() {
        let t = crate::testutil::TempDir::new();
        for (f, n) in [
            (r"Windows\a.dll", 1),
            (r"Program Files\X\a.exe", 2),
            (r"Program Files (x86)\Steam\steamapps\common\g\a.pak", 4),
            (r"Users\me\doc.txt", 8),
            (r"Users\me\v.MP4", 16),
            (r"Users\me\code\a\node_modules\b\c.js", 32),
            (r"Users\me\AppData\Local\X\cache.png", 64),
            ("root.bin", 128),
        ] {
            t.file(f, n);
        }
        let s = measure(t.path(), Control::new(), &mut |_| ()).unwrap();
        assert_eq!(s, [4, 8, 1, 2 + 64, 32, 16, 128]);
    }
}
