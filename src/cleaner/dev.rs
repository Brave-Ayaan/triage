//! One walk through the user's folders that finds every kind of developer junk.

use super::{Ctx, Item, entries, name, touched};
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
    /// Newest change anywhere in the project.
    pub touched: i64,
}

const MAX_DEPTH: usize = 10;
/// Files looked at per project. A bigger one counts as in use, which is the safe answer.
const MAX_FILES: usize = 20_000;

/// Files that make a folder a project somebody can build again.
pub const PROJECT_FILES: [&str; 14] = [
    ".git",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "requirements.txt",
    "CMakeLists.txt",
    "Makefile",
    "build.gradle",
    "build.gradle.kts",
    "pom.xml",
    "go.mod",
    "composer.json",
    "Gemfile",
    "build.zig",
];
const LOCK_FILES: [&str; 6] = ["package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml", "bun.lock", "bun.lockb"];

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

/// Whether `node_modules` can be installed again: the project says exactly what was in it, or it
/// is under version control. Installed programs built on Electron keep theirs for good.
fn installable(project: &Path, root: &Path) -> bool {
    let up = || project.ancestors().take_while(|a| a.starts_with(root));
    let program = |a: &Path| {
        name(a).eq_ignore_ascii_case("resources")
            && a.parent().is_some_and(|p| entries(p).iter().any(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))))
    };
    let packed = project.ends_with(r"resources\app");
    !packed && !up().any(program) && up().any(|a| a.join(".git").exists() || LOCK_FILES.iter().any(|f| a.join(f).is_file()))
}

fn time(p: &Path) -> i64 {
    std::fs::symlink_metadata(p).map_or(0, |m| touched(&m))
}

/// The newest file of a project, without its junk. Work deep inside `src` counts, and so does a
/// commit or a branch switch.
fn newest(project: &Path) -> i64 {
    let mut out = [r".git\index", r".git\HEAD", r".git\logs\HEAD"].iter().map(|f| time(&project.join(f))).max().unwrap_or(0);
    let (mut todo, mut n) = (vec![project.to_path_buf()], 0);
    while let Some(dir) = todo.pop() {
        let all = entries(&dir);
        let names: Vec<String> = all.iter().map(|p| name(p)).collect();
        for p in &all {
            n += 1;
            if n > MAX_FILES {
                return i64::MAX;
            }
            if !p.is_dir() {
                out = out.max(time(p));
            } else if !name(p).starts_with('.') && name(p) != "node_modules" && classify(p, &names).is_none() {
                todo.push(p.clone());
            }
        }
    }
    out
}

/// Newest change of the project a junk folder belongs to. 0 for anything that is not junk.
pub fn project_touched(junk: &Path) -> i64 {
    let Some(project) = junk.parent().filter(|_| junk.is_dir()) else { return 0 };
    let names: Vec<String> = entries(project).iter().map(|p| name(p)).collect();
    // A project too big to look through was only offered because the user set no age limit.
    classify(junk, &names).map(|k| activity(k, project)).filter(|t| *t != i64::MAX).unwrap_or(0)
}

fn activity(kind: Kind, project: &Path) -> i64 {
    let direct = || entries(project).iter().filter(|x| x.is_file()).map(|x| time(x)).max().unwrap_or(0);
    // The sources of a __pycache__ are right next to it.
    if kind == Kind::PyCache { direct() } else { newest(project) }
}

fn search(ctx: &Ctx, root: &Path, dir: &Path, depth: usize, out: &mut Vec<Junk>) {
    if depth > MAX_DEPTH || ctx.cancelled() {
        return;
    }
    let all = entries(dir);
    let names: Vec<String> = all.iter().map(|p| name(p)).collect();
    for p in all.iter().filter(|p| p.is_dir()) {
        if let Some(kind) = classify(p, &names) {
            // A folder with a program that runs or starts by itself is not junk.
            if !ctx.used(p) && (kind != Kind::NodeModules || installable(dir, root)) {
                let touched = activity(kind, dir).min(ctx.now.max(time(p)));
                out.push(Junk { kind, root: root.into(), path: p.clone(), touched });
            }
            continue;
        }
        let n = name(p);
        // Tool folders have their own rules; AppData holds installed programs, not projects.
        let skip = n.starts_with('.') || n.starts_with('$') || (dir == ctx.home && matches!(n.as_str(), "AppData" | "scoop" | "go"));
        if !skip && !matches!(n.as_str(), "node_modules" | "Windows" | "Program Files" | "Program Files (x86)") {
            search(ctx, root, p, depth + 1, out);
        }
    }
}

/// Items of one kind. `cleaner::find` drops the ones that are too new.
pub fn find(ctx: &Ctx, kind: Kind) -> Vec<Item> {
    let all = ctx.dev.get_or_init(|| {
        let mut out: Vec<Junk> = Vec::new();
        for root in std::iter::once(&ctx.home).chain(&ctx.dev_roots) {
            search(ctx, root, root, 0, &mut out);
        }
        // Folders inside each other are searched twice and found once.
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out.dedup_by(|a, b| a.path == b.path);
        out
    });
    all.iter()
        .filter(|j| j.kind == kind)
        .filter_map(|j| {
            let label = j.path.parent().map(name).unwrap_or_default();
            let mut i = ctx.item(&j.root, &j.path, label)?;
            i.touched = i.touched.max(j.touched);
            Some(i)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner;
    use crate::core::delete::{Guard, UndoArea};
    use crate::testutil::{TempDir, age};

    /// What the user is offered: the rule plus the age limit.
    fn offered(t: &TempDir, rule: &str, days: u32) -> usize {
        let mut ctx = Ctx::test(t.path());
        ctx.older_than = days;
        let area = UndoArea { root: t.path().join("undo"), others: vec![] };
        cleaner::find(cleaner::rule(rule).unwrap(), &ctx, &Guard::default(), &area).len()
    }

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
    fn work_anywhere_in_the_project_counts() {
        let t = TempDir::new();
        let files =
            ["Cargo.toml", r"src\deep\lib.rs", r".git\index", r"target\debug\a.exe"].map(|f| t.file(&format!(r"home\code\p\{f}"), 9));
        files.iter().for_each(|f| age(f, 90));
        assert_eq!(offered(&t, "rust_target", 30), 1);
        for f in &files {
            std::fs::write(f, "new").unwrap();
            assert_eq!(offered(&t, "rust_target", 30), 0, "{f:?}");
            files.iter().for_each(|f| age(f, 90));
        }
        // The same is checked once more right before the move.
        let i = find(&Ctx::test(t.path()), Kind::RustTarget).remove(0);
        let info = cleaner::rule("rust_target").unwrap().info();
        assert!(i.recheck(info).is_ok());
        std::fs::write(&files[1], "new").unwrap();
        assert!(i.recheck(info).is_err());
    }

    #[test]
    fn node_modules_of_programs_stay() {
        let t = TempDir::new();
        for app in [r"home\app\resources\app", r"home\tool\resources\server", r"home\loose"] {
            t.file(&format!(r"{app}\package.json"), 1);
            t.file(&format!(r"{app}\node_modules\x\i.js"), 9);
        }
        t.file(r"home\app\package-lock.json", 1);
        t.file(r"home\tool\Tool.exe", 1);
        t.file(r"home\tool\resources\server\yarn.lock", 1);
        assert!(find(&Ctx::test(t.path()), Kind::NodeModules).is_empty());
        // A lock file further up is how workspaces look.
        t.file(r"home\mono\pnpm-lock.yaml", 1);
        t.file(r"home\mono\web\package.json", 1);
        t.file(r"home\mono\web\node_modules\x\i.js", 9);
        assert_eq!(find(&Ctx::test(t.path()), Kind::NodeModules).len(), 1);
    }

    #[test]
    fn folders_with_running_programs_stay() {
        let t = TempDir::new();
        t.file(r"home\p\Cargo.toml", 1);
        let exe = t.file(r"home\p\target\release\tool.exe", 9);
        let mut ctx = Ctx::test(t.path());
        ctx.in_use = vec![exe];
        assert!(find(&ctx, Kind::RustTarget).is_empty());
    }

    #[test]
    fn extra_folders_are_searched_once() {
        let t = TempDir::new();
        t.file(r"work\p\pom.xml", 1);
        t.file(r"work\p\target\a.class", 7);
        t.file(r"home\go\src\j\pom.xml", 1);
        t.file(r"home\go\src\j\target\a.class", 7);
        let mut ctx = Ctx::test(t.path());
        ctx.dev_roots = vec![t.path().join("work"), t.path().join(r"work\p")];
        assert_eq!(find(&ctx, Kind::JavaBuild).len(), 1);
        // The home search leaves this one out, so naming it must work.
        let mut ctx = Ctx::test(t.path());
        ctx.dev_roots = vec![t.path().join(r"home\go\src")];
        assert_eq!(find(&ctx, Kind::JavaBuild).len(), 1);
    }
}
