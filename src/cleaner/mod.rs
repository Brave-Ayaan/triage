//! What can be cleaned. Rules only *find* things; `core::delete` is the only code that moves them.

use crate::core::collect;
use crate::core::config::Config;
use crate::core::delete::{self, Guard, UndoArea, walk};
use crate::core::paths::{self, Paths, env_dir};
use crate::core::snapshot::InstalledApp;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

impl RuleInfo {
    /// Whether an item is offered because nobody used it lately. Such an item stays when it
    /// changed after the preview. A cache may change at any time and can still go.
    pub fn by_age(&self) -> bool {
        self.category > Category::Apps || self.id == "temp_files"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    /// The folder the rule works in. The item must really be inside it.
    pub within: PathBuf,
    pub label: String,
    pub bytes: u64,
    pub files: u64,
    /// Newest change, in Unix seconds.
    pub touched: i64,
    /// For a duplicate: the copy that stays. The item only goes while that one is still the same.
    pub twin: Option<PathBuf>,
}

impl Item {
    /// Looks at the item again right before it moves. Returns its size now.
    pub fn recheck(&self, info: &RuleInfo) -> Result<u64, String> {
        if let Some(t) = &self.twin {
            if crate::win::disks::file_id(t).is_none_or(|id| Some(id) == crate::win::disks::file_id(&self.path)) {
                return Err("the copy to keep is gone, or is this same file".into());
            }
            if !same_content(t, &self.path, &|| true) {
                return Err("the copy to keep has changed or is gone".into());
            }
        }
        let (bytes, _, touched) = measure(&self.path, &|| true).ok_or("it is gone already")?;
        if info.by_age() && touched.max(dev::project_touched(&self.path)) > self.touched {
            return Err("it was used after the preview, so it stays".into());
        }
        Ok(bytes)
    }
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
    /// Desktop, Documents and the like, wherever they are now.
    pub folders: Vec<PathBuf>,
    /// Programs that run now or start with Windows. Their folders are in use.
    pub in_use: Vec<PathBuf>,
    /// Folders searched for developer junk, besides the home folder.
    pub dev_roots: Vec<PathBuf>,
    pub steam: Option<PathBuf>,
    /// `C:\ProgramData`
    pub program_data: PathBuf,
    /// Folders of tools that were moved with a variable, such as CARGO_HOME.
    pub moved: fn(&str) -> Option<PathBuf>,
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
    pub fn real(cfg: &Config, cancel: Option<&'static AtomicBool>) -> Self {
        use crate::core::settings::Hive;
        let steam = crate::win::reg::text(Hive::User, r"Software\Valve\Steam", "SteamPath");
        Ctx {
            home: env_dir("USERPROFILE"),
            local: env_dir("LOCALAPPDATA"),
            roaming: env_dir("APPDATA"),
            temp: temp_folder(&std::env::temp_dir(), &env_dir("LOCALAPPDATA")),
            windows: env_dir("SystemRoot"),
            program_files: vec![env_dir("ProgramFiles"), env_dir("ProgramFiles(x86)")],
            downloads: crate::win::shell::downloads().unwrap_or(env_dir("USERPROFILE").join("Downloads")),
            folders: paths::outermost(paths::user_folders()),
            in_use: collect::programs_in_use(),
            dev_roots: cfg.cleaner.extra_folders.iter().map(|p| paths::full(p)).collect(),
            steam: (!steam.is_empty()).then(|| steam.replace('/', "\\").into()),
            program_data: env_dir("ProgramData"),
            moved: |v| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute()),
            apps: collect::all_apps(),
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
            folders: ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"].map(|f| home.join(f)).to_vec(),
            in_use: vec![],
            dev_roots: vec![],
            steam: Some(root.join("Steam")),
            program_data: root.join("ProgramData"),
            moved: |_| None,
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
        let (bytes, files, touched) = measure(path, &|| !self.cancelled())?;
        (files > 0).then(|| Item {
            // `walk` uses the long-path form. People should not have to read it.
            path: path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).map_or(path.into(), PathBuf::from),
            within: within.into(),
            label: label.into(),
            bytes,
            files,
            touched,
            twin: None,
        })
    }

    /// Whether a program that runs or starts by itself lives in this folder.
    pub fn used(&self, dir: &Path) -> bool {
        self.in_use.iter().any(|p| delete::inside(p, dir))
    }

    /// Files in Downloads with one of these endings that have not changed for a month.
    pub fn old_downloads(&self, endings: &[&str]) -> Vec<Item> {
        let limit = self.now - 30 * 86_400;
        let has = |n: &str| endings.iter().any(|e| n.to_lowercase().ends_with(e));
        let all = self.contents(&self.downloads).into_iter();
        all.filter(|i| i.touched < limit && i.path.is_file() && has(&i.label) && !self.used(&i.path) && !synced(&i.path)).collect()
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

/// When a file arrived or last changed. Copied and unpacked files keep an old change date, so the
/// date they were created here counts too.
pub fn touched(m: &std::fs::Metadata) -> i64 {
    let made = m.created().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    made.max(modified(m))
}

/// (bytes, files, newest change) of a file or folder. `None` for links and missing paths.
fn measure(path: &Path, go: &dyn Fn() -> bool) -> Option<(u64, u64, i64)> {
    let m = std::fs::symlink_metadata(path).ok().filter(|m| !m.file_type().is_symlink())?;
    if !m.is_dir() {
        return Some((m.len(), 1, touched(&m)));
    }
    let (mut bytes, mut files, mut newest) = (0, 0, touched(&m));
    walk(path, &mut |_, m| {
        bytes += m.len();
        files += 1;
        newest = newest.max(touched(m));
        go()
    });
    Some((bytes, files, newest))
}

/// The user's temp folder. TEMP can be set to anything, even `D:\` or a folder with work in it, so
/// it only counts when it really is a temp folder inside AppData.
fn temp_folder(set: &Path, local: &Path) -> PathBuf {
    let normal = local.join("Temp");
    let (Ok(t), Ok(l)) = (delete::real_path(set), delete::real_path(local)) else { return normal };
    let named = matches!(name(&t).to_lowercase().as_str(), "temp" | "tmp");
    if named && delete::inside(&t, &l) { t } else { normal }
}

/// Files that only exist in the cloud: reading them would download them.
pub fn online_only(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS.
    m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

/// Whether a folder is kept in the cloud. What leaves it there leaves the cloud too.
pub fn synced(p: &Path) -> bool {
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().any(|v| delete::inside(p, &env_dir(v)))
}

/// Compares two files byte by byte. A read error, or stopping, counts as different.
pub fn same_content(a: &Path, b: &Path, go: &dyn Fn() -> bool) -> bool {
    use std::io::Read;
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut x, mut y) = (vec![0u8; 1 << 18], vec![0u8; 1 << 18]);
    while go() {
        let Ok(n) = a.read(&mut x) else { return false };
        if n == 0 {
            return b.read(&mut y).is_ok_and(|m| m == 0);
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
    false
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

/// Cache folders that Chromium and Electron apps can always rebuild. `Service Worker\CacheStorage`
/// is not one of them: sites keep pages for offline use there.
pub const CHROMIUM_CACHES: [&str; 5] = ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache"];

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
    /// Only administrators can see these files, so "nothing found" is not known.
    pub locked: bool,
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
    if r.info().category == Category::Developer {
        let oldest = ctx.now - ctx.older_than as i64 * 86_400;
        v.retain(|i| i.touched <= oldest);
    }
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
    let others = crate::win::disks::volumes().iter().filter(|v| !v.external || v.system).map(|v| v.letter).collect();
    UndoArea { root: paths.undo(), others }
}

/// Runs every enabled rule. `each` is called after each one.
pub fn scan(cfg: &Config, paths: &Paths, cancel: Option<&'static AtomicBool>, each: &mut dyn FnMut(&Found)) -> Vec<Found> {
    let on = |i: &RuleInfo| !cfg.cleaner.rules_off.iter().any(|x| x == i.id);
    scan_some(cfg, paths, cancel, &on, each)
}

/// Runs the rules `pick` accepts. A file that two rules find is listed under the first one only.
pub fn scan_some(
    cfg: &Config,
    paths: &Paths,
    cancel: Option<&'static AtomicBool>,
    pick: &dyn Fn(&RuleInfo) -> bool,
    each: &mut dyn FnMut(&Found),
) -> Vec<Found> {
    let (g, a) = (guard(cfg, paths), area(paths));
    let ctx = Ctx::real(cfg, cancel);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let rules: Vec<_> = rules().into_iter().filter(|r| pick(r.info())).collect();
    // With an administrator session open, the helper measures what only it can see.
    let ids: Vec<_> = rules.iter().map(|r| r.info()).filter(|i| i.admin && i.method == Method::Move).map(|i| i.id).collect();
    let mut admin = crate::core::elevate::measure(cfg, &ids, cancel);
    for r in rules {
        if ctx.cancelled() {
            break;
        }
        let id = r.info().id;
        let (items, locked) = match admin.remove(id) {
            Some(items) => (items, false),
            None => (find(r, &ctx, &g, &a), r.info().admin && r.info().method == Method::Move && !crate::win::security::elevated()),
        };
        let mut f = Found { rule: id, locked: locked && items.is_empty(), items };
        f.items.retain(|i| r.info().method != Method::Move || seen.insert(i.path.clone()));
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

    #[test]
    fn temp_is_only_trusted_inside_appdata() {
        let t = TempDir::new();
        let local = t.path().join(r"home\AppData\Local");
        t.file(r"home\AppData\Local\Temp\a", 1);
        t.file(r"home\AppData\Local\Tools\tmp\a", 1);
        let work = t.file(r"work\Temp\plan.docx", 1);
        let normal = local.join("Temp");
        assert_eq!(temp_folder(&normal, &local), normal);
        assert_eq!(temp_folder(&local.join(r"Tools\tmp"), &local), local.join(r"Tools\tmp"));
        for bad in [work.parent().unwrap(), &local.join("Tools"), t.path(), &t.path().join("missing")] {
            assert_eq!(temp_folder(bad, &local), normal, "{bad:?}");
        }
    }

    #[test]
    fn copied_files_are_new() {
        let t = TempDir::new();
        let f = t.file(r"home\Downloads\a.zip", 5);
        let old = SystemTime::now() - std::time::Duration::from_secs(400 * 86_400);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
        let ctx = Ctx::test(t.path());
        assert!(ctx.old_downloads(&[".zip"]).is_empty(), "it arrived today");
        crate::testutil::age(&f, 60);
        assert_eq!(ctx.old_downloads(&[".zip"]).len(), 1);
    }

    #[test]
    fn items_are_looked_at_again_before_they_move() {
        let t = TempDir::new();
        let f = t.file(r"home\AppData\Local\Temp\d\a.tmp", 5);
        crate::testutil::age(&f, 5);
        let ctx = Ctx::test(t.path());
        let r = rule("temp_files").unwrap();
        let i = r.find(&ctx).remove(0);
        assert_eq!(i.recheck(r.info()), Ok(5));
        t.file(r"home\AppData\Local\Temp\d\new.tmp", 7);
        assert!(i.recheck(r.info()).unwrap_err().contains("used after"));
        // A cache may have changed. Its size is the one of now.
        assert_eq!(i.recheck(rule("spotify").unwrap().info()), Ok(12));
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
