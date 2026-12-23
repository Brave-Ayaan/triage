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
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
        if let Some(d) = exe_dir.filter(|d| d.join("portable").exists()) {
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
    pub fn changes(&self) -> PathBuf {
        self.data.join("changes.jsonl")
    }
    pub fn scans(&self) -> PathBuf {
        self.data.join("scans.jsonl")
    }
    pub fn benches(&self) -> PathBuf {
        self.data.join("benchmarks.jsonl")
    }
    pub fn last_scan(&self) -> PathBuf {
        self.data.join("last-scan.json")
    }
    pub fn undo(&self) -> PathBuf {
        self.data.join("undo")
    }
}

/// The folder for elevated work. Only administrators can write to it.
pub fn admin_root() -> PathBuf {
    env_dir("ProgramData").join("Triage")
}

pub fn env_dir(name: &str) -> PathBuf {
    std::env::var_os(name).map(PathBuf::from).unwrap_or_default()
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
    use std::io::Write;
    let go = || -> std::io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file)?;
        // One write call, so two running copies cannot mix their lines.
        f.write_all(format!("{}\n", serde_json::to_string(v)?).as_bytes())?;
        f.sync_data()
    };
    go().map_err(|e| format!("could not write {}: {e}", file.display()))
}

/// Reads a JSON-lines file. Damaged lines (a crash mid-write) are skipped, not fatal.
pub fn read_lines<T: serde::de::DeserializeOwned>(file: &Path) -> Vec<T> {
    std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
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
        std::fs::write(&f, "1\n{\"half\n2\n").unwrap();
        assert_eq!(read_lines::<i32>(&f), [1, 2]);
    }
}
