//! What can be cleaned. Rules only *find* things; `core::delete` is the only code that moves them.

use crate::core::collect;
use crate::core::config::Config;
use crate::core::delete::{Guard, UndoArea, walk};
use crate::core::paths::{Paths, env_dir, expand};
use crate::core::snapshot::InstalledApp;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

pub mod dev;
pub mod leftover;

include!(concat!(env!("OUT_DIR"), "/rules.rs"));

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Category {
    Windows,
    Apps,
    Developer,
    Downloads,
    Duplicates,
    Leftovers,
}

impl Category {
    pub const ALL: [Category; 6] =
        [Category::Windows, Category::Apps, Category::Developer, Category::Downloads, Category::Duplicates, Category::Leftovers];
    pub fn title(self) -> &'static str {
        match self {
            Category::Windows => "WINDOWS",
            Category::Apps => "APPS",
            Category::Developer => "DEVELOPER",
            Category::Downloads => "DOWNLOADS",
            Category::Duplicates => "DUPLICATES",
            Category::Leftovers => "APP LEFTOVERS",
        }
    }
}

/// How a rule's items are removed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    /// Moved to the undo area.
    Move,
    /// Windows' own component cleanup. Permanent.
    Dism,
    /// Windows' own Delivery Optimization cleanup. Permanent, but Windows can download it again.
    DeliveryOptimization,
    /// Empties the Recycle Bin. Permanent.
    RecycleBin,
}

pub struct RuleInfo {
    pub id: &'static str,
    pub category: Category,
    pub name: &'static str,
    /// Safe rules are ticked for the user; the others are "check first" and never are.
    pub safe: bool,
    pub explain: &'static str,
    /// What happens when it is deleted.
    pub effect: &'static str,
    pub source: &'static str,
    pub admin: bool,
    pub method: Method,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    /// The folder the rule works in. The item must really be inside it.
    pub within: PathBuf,
    pub label: String,
    pub bytes: u64,
    pub files: u64,
    /// Newest change, in Unix seconds.
    pub touched: i64,
}

/// Where rules look. Tests point these at temporary folders.
pub struct Ctx {
    pub home: PathBuf,
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub temp: PathBuf,
    pub windows: PathBuf,
    pub program_files: Vec<PathBuf>,
    pub downloads: PathBuf,
    /// Folders searched for developer junk, besides the home folder.
    pub dev_roots: Vec<PathBuf>,
    pub steam: Option<PathBuf>,
    pub apps: Vec<InstalledApp>,
    /// Only offer developer junk untouched for this many days.
    pub older_than: u32,
    pub now: i64,
    pub cancel: &'static AtomicBool,
    /// The developer folders are walked once and shared by all developer rules.
    pub dev: OnceLock<Vec<dev::Junk>>,
}

static NEVER: AtomicBool = AtomicBool::new(false);

impl Ctx {
    pub fn real(cfg: &Config, apps: Vec<InstalledApp>, cancel: Option<&'static AtomicBool>) -> Self {
        use crate::core::settings::Hive;
        let steam = crate::win::reg::text(Hive::User, r"Software\Valve\Steam", "SteamPath");
        Ctx {
            home: env_dir("USERPROFILE"),
            local: env_dir("LOCALAPPDATA"),
            roaming: env_dir("APPDATA"),
            temp: std::env::temp_dir(),
            windows: env_dir("SystemRoot"),
            program_files: vec![env_dir("ProgramFiles"), env_dir("ProgramFiles(x86)")],
            downloads: crate::win::shell::downloads().unwrap_or(env_dir("USERPROFILE").join("Downloads")),
            dev_roots: cfg.cleaner.extra_folders.iter().map(|p| expand(p).into()).collect(),
            steam: (!steam.is_empty()).then(|| steam.replace('/', "\\").into()),
            apps,
            older_than: cfg.cleaner.older_than_days,
            now: crate::win::now(),
            cancel: cancel.unwrap_or(&NEVER),
            dev: OnceLock::new(),
        }
    }

    /// Everything under one test folder, with standard names.
    #[cfg(test)]
    pub fn test(root: &Path) -> Self {
        let home = root.join("home");
        Ctx {
            local: home.join(r"AppData\Local"),
            roaming: home.join(r"AppData\Roaming"),
            temp: home.join(r"AppData\Local\Temp"),
            windows: root.join("Windows"),
            program_files: vec![root.join("Program Files")],
            downloads: home.join("Downloads"),
            dev_roots: vec![],
            steam: Some(root.join("Steam")),
            apps: vec![],
            older_than: 0,
            now: crate::win::now(),
            cancel: &NEVER,
            dev: OnceLock::new(),
            home,
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// One item with its size. `None` when it does not exist or is empty.
    pub fn item(&self, within: &Path, path: &Path, label: impl Into<String>) -> Option<Item> {
        let m = std::fs::symlink_metadata(path).ok()?;
        if m.file_type().is_symlink() {
            return None;
        }
        let (mut bytes, mut files, mut touched) = (0, 0, 0);
        if m.is_dir() {
            walk(path, &mut |_, m| {
                bytes += m.len();
                files += 1;
                touched = touched.max(modified(m));
                !self.cancelled()
            });
        } else {
            (bytes, files, touched) = (m.len(), 1, modified(&m));
        }
        (files > 0).then(|| Item {
            // `walk` uses the long-path form. People should not have to read it.
            path: path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).map_or(path.into(), PathBuf::from),
            within: within.into(),
            label: label.into(),
            bytes,
            files,
            touched,
        })
    }

    /// Everything directly inside a folder, as separate items.
    pub fn contents(&self, dir: &Path) -> Vec<Item> {
        entries(dir).iter().filter_map(|p| self.item(dir, p, name(p))).collect()
    }

    /// The first existing folders of a list, one item each.
    pub fn folders(&self, within: &Path, rel: &[&str]) -> Vec<Item> {
        rel.iter().filter_map(|r| self.item(within, &within.join(r), *r)).collect()
    }
}

pub fn modified(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

pub fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Paths in a folder, without links.
pub fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
        .map(|e| e.path())
        .collect()
}

/// Cache folders that Chromium and Electron apps can always rebuild.
pub const CHROMIUM_CACHES: [&str; 6] =
    ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", r"Service Worker\CacheStorage"];

pub trait CleanRule: Sync {
    fn info(&self) -> &RuleInfo;
    fn find(&self, ctx: &Ctx) -> Vec<Item>;
}

pub struct RuleEntry(pub &'static dyn CleanRule);
inventory::collect!(RuleEntry);

pub fn rules() -> Vec<&'static dyn CleanRule> {
    let mut v: Vec<_> = inventory::iter::<RuleEntry>.into_iter().map(|e| e.0).collect();
    v.sort_by_key(|r| (r.info().category, !r.info().safe, r.info().id));
    v
}

pub fn rule(id: &str) -> Option<&'static dyn CleanRule> {
    rules().into_iter().find(|r| r.info().id == id)
}

/// A rule and what it found.
#[derive(Clone)]
pub struct Found {
    pub rule: &'static str,
    pub items: Vec<Item>,
}

impl Found {
    pub fn info(&self) -> &'static RuleInfo {
        rule(self.rule).expect("rule ids come from the registry").info()
    }
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

/// Runs one rule and keeps only what the deletion module would accept.
pub fn find(r: &dyn CleanRule, ctx: &Ctx, guard: &Guard, area: &UndoArea) -> Vec<Item> {
    let mut v = r.find(ctx);
    if r.info().method == Method::Move {
        // Checking elevated items without rights fails on access; the helper checks them again.
        v.retain(|i| r.info().admin || area.check(guard, &i.within, &i.path).is_ok());
    }
    v.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    v
}

pub fn guard(cfg: &Config, paths: &Paths) -> Guard {
    Guard::new(&cfg.cleaner.protected, &[paths.config.clone(), paths.data.clone()])
}

pub fn area(paths: &Paths) -> UndoArea {
    UndoArea { root: paths.undo(), other_drives: true }
}

/// Runs every enabled rule. `each` is called after each one.
pub fn scan(cfg: &Config, paths: &Paths, cancel: Option<&'static AtomicBool>, each: &mut dyn FnMut(&Found)) -> Vec<Found> {
    let (g, a) = (guard(cfg, paths), area(paths));
    let ctx = Ctx::real(cfg, collect::installed_apps(), cancel);
    let mut out = Vec::new();
    for r in rules() {
        if ctx.cancelled() {
            break;
        }
        if cfg.cleaner.rules_off.iter().any(|x| x == r.info().id) {
            continue;
        }
        let f = Found { rule: r.info().id, items: find(r, &ctx, &g, &a) };
        each(&f);
        out.push(f);
    }
    out
}

/// (bytes ticked by default, all bytes).
pub fn totals(found: &[Found]) -> (u64, u64) {
    let safe = found.iter().filter(|f| f.info().safe).map(Found::bytes).sum();
    (safe, found.iter().map(Found::bytes).sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TempDir, junction};

    #[test]
    fn rules_are_documented_and_unique() {
        let mut ids: Vec<_> = rules().iter().map(|r| r.info().id).collect();
        assert!(ids.len() >= 28);
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), rules().len());
        for r in rules() {
            let i = r.info();
            assert!(i.source.starts_with("https://") && !i.explain.is_empty() && !i.effect.is_empty(), "{}", i.id);
            // Permanent methods must never be ticked by default, except re-downloadable caches.
            assert!(!(i.safe && matches!(i.method, Method::Dism | Method::RecycleBin)), "{}", i.id);
        }
    }

    /// Every rule must cope with folders that do not exist.
    #[test]
    fn empty_pc() {
        let t = TempDir::new();
        let ctx = Ctx::test(&t.path().join("nothing"));
        for r in rules().iter().filter(|r| r.info().method == Method::Move && crate::testutil::public(r.info().id)) {
            assert!(r.find(&ctx).is_empty(), "{}", r.info().id);
        }
    }

    #[test]
    fn links_are_never_items() {
        let t = TempDir::new();
        t.file(r"outside\big.bin", 100);
        t.file(r"home\AppData\Local\Temp\a.tmp", 10);
        let ctx = Ctx::test(t.path());
        junction(&ctx.temp.join("link"), &t.path().join("outside"));
        let v = ctx.contents(&ctx.temp);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].bytes, 10);
        // A link inside an item adds nothing to its size.
        let dir = t.file(r"home\AppData\Local\Temp\d\b.tmp", 5).parent().unwrap().to_path_buf();
        junction(&dir.join("link"), &t.path().join("outside"));
        assert_eq!(ctx.item(&ctx.temp, &dir, "d").unwrap().bytes, 5);
    }
}
