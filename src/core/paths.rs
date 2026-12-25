//! Where Triage keeps its own files.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    /// Portable mode (a file called `portable` next to the exe) keeps everything beside the exe.
    pub fn find() -> Self {
        let exe = std::env::current_exe().unwrap_or_default();
        Self::of(exe.parent().unwrap_or(&exe))
    }
    /// The folders of the copy of Triage in this folder.
    pub fn of(d: &Path) -> Self {
        if d.is_absolute() && d.join("portable").exists() {
            return Paths { config: d.join("triage-config"), data: d.join("triage-data") };
        }
        Paths { config: env_dir("USERPROFILE").join(r".config\triage"), data: env_dir("LOCALAPPDATA").join("Triage") }
    }
    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }
    pub fn themes(&self) -> PathBuf {
        self.config.join("themes")
    }
    pub fn layouts(&self) -> PathBuf {
        self.config.join("layouts")
    }
    pub fn changes(&self) -> PathBuf {
        self.data.join("changes.jsonl")
    }
    pub fn scans(&self) -> PathBuf {
        self.data.join("scans.jsonl")
    }
    pub fn benches(&self) -> PathBuf {
        self.data.join("benchmarks.jsonl")
    }
    pub fn marks(&self) -> PathBuf {
        self.data.join("marks.jsonl")
    }
    pub fn last_scan(&self) -> PathBuf {
        self.data.join("last-scan.json")
    }
    pub fn energy(&self) -> PathBuf {
        self.data.join("energy.json")
    }
    pub fn baseline(&self) -> PathBuf {
        self.data.join("baseline.json")
    }
    /// Folder sizes of a drive over time.
    pub fn space(&self, drive: char) -> PathBuf {
        self.data.join(format!("space-{drive}.jsonl"))
    }
    /// When Triage last offered a check, as unix time.
    pub fn offered(&self) -> PathBuf {
        self.data.join("last-offer")
    }
    pub fn undo(&self) -> PathBuf {
        self.data.join("undo")
    }
}

/// The folder for elevated work. Only administrators can write to it.
pub fn admin_root() -> PathBuf {
    env_dir("ProgramData").join("Triage")
}

/// A standard folder. The machine-wide ones come from Windows itself, because a user can redefine
/// the variables and the elevated helper must not be steered by them.
pub fn env_dir(name: &str) -> PathBuf {
    use windows::Win32::UI::Shell::*;
    let id = match name {
        "SystemRoot" => Some(FOLDERID_Windows),
        "ProgramData" => Some(FOLDERID_ProgramData),
        "ProgramFiles" | "ProgramW6432" => Some(FOLDERID_ProgramFiles),
        "ProgramFiles(x86)" => Some(FOLDERID_ProgramFilesX86),
        _ => None,
    };
    id.and_then(crate::win::shell::folder).unwrap_or_else(|| std::env::var_os(name).map(PathBuf::from).unwrap_or_default())
}

/// Replaces `%NAME%` with environment variables. Unknown names stay as they are.
pub fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        let Some(b) = rest[a + 1..].find('%').map(|b| a + 1 + b) else { break };
        out += &rest[..a];
        match std::env::var(&rest[a + 1..b]) {
            Ok(v) => out += &v,
            Err(_) => out += &rest[a..=b],
        }
        rest = &rest[b + 1..];
    }
    out + rest
}

/// Adds one JSON line to a file, creating it if needed.
pub fn append_line(file: &Path, v: &impl serde::Serialize) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let go = || -> std::io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(file)?;
        // After a crash in the middle of a write, the new line must not be glued to the torn one.
        let mut last = *b"\n";
        if f.metadata()?.len() > 0 {
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
        }
        let gap = if last == *b"\n" { "" } else { "\n" };
        // One write call, so two running copies cannot mix their lines.
        f.write_all(format!("{gap}{}\n", serde_json::to_string(v)?).as_bytes())?;
        f.sync_data()
    };
    go().map_err(|e| format!("could not write {}: {e}", file.display()))
}

/// A path from the settings as a full Windows path: variables filled in, `/` as `\`.
pub fn full(p: &str) -> PathBuf {
    let p = expand(p);
    std::path::absolute(&p).unwrap_or(p.into())
}

/// The user's own folders, wherever they are now: OneDrive and people move them.
pub fn user_folders() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::*;
    let ids = [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos];
    ids.iter().filter_map(|id| crate::win::shell::folder(*id)).collect()
}

/// The same folders without those inside another one. People move Documents and Downloads to one
/// place, and a file that is found twice would look like its own copy.
pub fn outermost(all: Vec<PathBuf>) -> Vec<PathBuf> {
    use super::delete::{inside, real_path};
    let mut out: Vec<PathBuf> = Vec::new();
    for p in all {
        let p = real_path(&p).unwrap_or(p);
        if !out.iter().any(|o| inside(&p, o)) {
            out.retain(|o| !inside(o, &p));
            out.push(p);
        }
    }
    out
}

/// Replaces a file in one step, so a crash or a full disk leaves the old one intact.
pub fn replace_file(file: &Path, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = file.with_extension("tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_ref())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, file)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&tmp)))
}

/// What a JSON-lines file holds: the good lines, and the ones that could not be read.
pub struct Lines<T> {
    pub good: Vec<T>,
    pub damaged: Vec<String>,
}

/// Reads a JSON-lines file line by line, so one bad byte costs one line. Only a missing file counts
/// as empty; any other problem is an error, because "nothing there" would be a lie.
pub fn load_lines<T: serde::de::DeserializeOwned>(file: &Path) -> Result<Lines<T>, String> {
    let mut out = Lines { good: vec![], damaged: vec![] };
    for l in read_retry(file).map_err(|e| format!("could not read {}: {e}", file.display()))?.split(|b| *b == b'\n') {
        match serde_json::from_slice(l) {
            Ok(v) => out.good.push(v),
            Err(_) if l.trim_ascii().is_empty() => {}
            Err(_) => out.damaged.push(String::from_utf8_lossy(l).into_owned()),
        }
    }
    Ok(out)
}

/// The bytes of a file, or none when it does not exist. Virus scanners and backups hold files for
/// a moment, so a locked file is tried again a few times.
fn read_retry(file: &Path) -> std::io::Result<Vec<u8>> {
    let mut left = 5;
    loop {
        match std::fs::read(file) {
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound) => return Ok(vec![]),
            Err(_) if left > 0 => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            r => return r,
        }
    }
}

/// The good lines of a file whose loss does no harm, such as the scan history.
pub fn read_lines<T: serde::de::DeserializeOwned>(file: &Path) -> Vec<T> {
    load_lines(file).map(|l| l.good).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_variables() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand(r"%SystemRoot%\Temp"), format!(r"{root}\Temp"));
        assert_eq!(expand("%NoSuchThing%x"), "%NoSuchThing%x");
        assert_eq!(expand("50% off"), "50% off");
    }

    #[test]
    fn json_lines_survive_a_torn_write() {
        let t = crate::testutil::TempDir::new();
        let f = t.path().join("a.jsonl");
        append_line(&f, &1).unwrap();
        std::fs::write(&f, b"1\n{\"half\xff").unwrap();
        append_line(&f, &2).unwrap();
        let l = load_lines::<i32>(&f).unwrap();
        assert_eq!((l.good, l.damaged.len()), (vec![1, 2], 1));
        assert!(load_lines::<i32>(&t.path().join("none")).unwrap().good.is_empty());
        assert!(load_lines::<i32>(t.path()).is_err(), "a folder is not an empty file");
    }
}
