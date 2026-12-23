//! One walk through the user's folders that finds every kind of developer junk.

use super::{Ctx, Item, entries, modified, name};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    RustTarget,
    NodeModules,
    Venv,
    PyCache,
    JavaBuild,
    CmakeBuild,
}

pub struct Junk {
    pub kind: Kind,
    pub root: PathBuf,
    pub path: PathBuf,
    /// Newest change in the project folder or the junk itself.
    pub touched: i64,
}

const MAX_DEPTH: usize = 10;

/// Which junk a folder is, judged by the files next to it, never by its name alone.
fn classify(dir: &Path, siblings: &[String]) -> Option<Kind> {
    let has = |n: &str| siblings.iter().any(|s| s.eq_ignore_ascii_case(n));
    let gradle = || has("build.gradle") || has("build.gradle.kts");
    match name(dir).as_str() {
        "target" if has("Cargo.toml") => Some(Kind::RustTarget),
        "target" if has("pom.xml") => Some(Kind::JavaBuild),
        "build" | ".gradle" if gradle() => Some(Kind::JavaBuild),
        "node_modules" if has("package.json") => Some(Kind::NodeModules),
        "__pycache__" => Some(Kind::PyCache),
        _ if has("CMakeLists.txt") && dir.join("CMakeCache.txt").is_file() && !dir.join("CMakeLists.txt").exists() => {
            Some(Kind::CmakeBuild)
        }
        _ if dir.join("pyvenv.cfg").is_file() => Some(Kind::Venv),
        _ => None,
    }
}

fn time(p: &Path) -> i64 {
    std::fs::symlink_metadata(p).map_or(0, |m| modified(&m))
}

fn search(ctx: &Ctx, root: &Path, dir: &Path, depth: usize, out: &mut Vec<Junk>) {
    if depth > MAX_DEPTH || ctx.cancelled() {
        return;
    }
    let all = entries(dir);
    let names: Vec<String> = all.iter().map(|p| name(p)).collect();
    for p in all.iter().filter(|p| p.is_dir()) {
        if let Some(kind) = classify(p, &names) {
            let project = all.iter().filter(|x| x.is_file()).map(|x| time(x)).max().unwrap_or(0);
            let touched = project.max(time(p)).max(entries(p).iter().map(|x| time(x)).max().unwrap_or(0));
            out.push(Junk { kind, root: root.into(), path: p.clone(), touched });
            continue;
        }
        let n = name(p);
        // Tool folders have their own rules; AppData holds installed programs, not projects.
        let skip = n.starts_with('.') || n.starts_with('$') || (depth == 0 && matches!(n.as_str(), "AppData" | "scoop" | "go"));
        if !skip && !matches!(n.as_str(), "node_modules" | "Windows" | "Program Files" | "Program Files (x86)") {
            search(ctx, root, p, depth + 1, out);
        }
    }
}

/// Items of one kind, old enough to offer.
pub fn find(ctx: &Ctx, kind: Kind) -> Vec<Item> {
    let all = ctx.dev.get_or_init(|| {
        let mut out: Vec<Junk> = Vec::new();
        let mut done: Vec<PathBuf> = Vec::new();
        for root in std::iter::once(&ctx.home).chain(&ctx.dev_roots) {
            if done.iter().any(|d| crate::core::delete::inside(root, d)) {
                continue;
            }
            search(ctx, root, root, 0, &mut out);
            done.push(root.clone());
        }
        out
    });
    let oldest = ctx.now - ctx.older_than as i64 * 86_400;
    all.iter()
        .filter(|j| j.kind == kind && j.touched <= oldest)
        .filter_map(|j| {
            let label = j.path.parent().map(name).unwrap_or_default();
            let mut i = ctx.item(&j.root, &j.path, label)?;
            i.touched = j.touched;
            Some(i)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TempDir, age};

    #[test]
    fn needs_a_project_file_next_to_it() {
        let t = TempDir::new();
        t.file(r"home\code\app\Cargo.toml", 1);
        t.file(r"home\code\app\target\debug\a.exe", 50);
        t.file(r"home\photos\target\holiday.jpg", 50);
        t.file(r"home\music\node_modules\song.mp3", 50);
        let ctx = Ctx::test(t.path());
        let v = find(&ctx, Kind::RustTarget);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].label.as_str(), v[0].bytes), ("app", 50));
        assert!(find(&ctx, Kind::NodeModules).is_empty());
    }

    #[test]
    fn recent_projects_are_left_out() {
        let t = TempDir::new();
        for n in ["old", "new"] {
            t.file(&format!(r"home\code\{n}\package.json"), 1);
            t.file(&format!(r"home\code\{n}\node_modules\x\i.js"), 9);
        }
        // Only the files can be aged; the folders themselves are new, so both are recent.
        age(&t.path().join(r"home\code\old\package.json"), 90);
        let mut ctx = Ctx::test(t.path());
        ctx.older_than = 30;
        assert!(find(&ctx, Kind::NodeModules).is_empty());
        let mut later = Ctx::test(t.path());
        later.older_than = 30;
        later.now += 40 * 86_400;
        assert_eq!(find(&later, Kind::NodeModules).len(), 2);
    }

    #[test]
    fn extra_folders_are_searched_once() {
        let t = TempDir::new();
        t.file(r"work\p\pom.xml", 1);
        t.file(r"work\p\target\a.class", 7);
        let mut ctx = Ctx::test(t.path());
        ctx.dev_roots = vec![t.path().join("work"), t.path().join(r"work\p")];
        assert_eq!(find(&ctx, Kind::JavaBuild).len(), 1);
    }
}
