//! Helpers for tests only.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// A folder under the system temp folder, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("triage-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // The real path, without 8.3 short names.
        TempDir(crate::core::delete::real_path(&d).unwrap())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    /// Creates a file (and its folders) with `n` bytes.
    pub fn file(&self, rel: &str, n: usize) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, vec![b'x'; n]).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Makes a directory junction, which needs no special rights.
pub fn junction(link: &Path, target: &Path) {
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(ok.status.success(), "mklink failed");
}

/// Makes a file, and the folders it is in, look `days` old.
pub fn age(p: &Path, days: u64) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
    let times = std::fs::FileTimes::new().set_modified(t).set_created(t);
    for p in p.ancestors().take_while(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("triage-test-"))) {
        // FILE_WRITE_ATTRIBUTES, with the flag that also opens folders.
        let f = std::fs::File::options().access_mode(0x100).custom_flags(0x0200_0000).open(p).unwrap();
        f.set_times(times).unwrap();
    }
}

/// Whether a check or cleaner rule is part of the public app, not of a private extension.
pub fn public(id: &str) -> bool {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    ["checks", "cleaner"]
        .iter()
        .any(|k| std::fs::read_dir(src.join(k)).unwrap().flatten().any(|d| d.path().join(format!("{id}.rs")).is_file()))
}

/// Default settings with the checks of private extensions switched off.
pub fn public_checks() -> crate::core::config::Config {
    let mut cfg = crate::core::config::Config::default();
    cfg.checks.off = crate::core::model::checks().iter().map(|c| c.info().id).filter(|id| !public(id)).map(Into::into).collect();
    cfg
}
