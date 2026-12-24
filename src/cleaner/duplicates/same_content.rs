//! Files with the same content.

use crate::cleaner::*;
use std::collections::HashMap;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "same_content",
    category: Category::Duplicates,
    name: "Files with the same content",
    safe: false,
    explain: "Copies of the same file (over 1 MB) in your own folders. One copy is kept and not listed: the one that looks oldest. Programs, projects and OneDrive are left out.",
    effect: "One copy always stays. Make sure you do not need the file in both places.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

const MIN: u64 = 1 << 20;
/// Parts of programs. Two programs may ship the same file and both need it.
const PROGRAM: [&str; 16] =
    ["exe", "dll", "sys", "ocx", "drv", "com", "scr", "msi", "lib", "obj", "pdb", "rlib", "rmeta", "node", "pyd", "jar"];

/// Folders where the same file in two places is on purpose: projects, tools and programs.
fn on_purpose(dir: &Path, root: bool) -> bool {
    if name(dir).starts_with('.') {
        return true;
    }
    // One installer in Downloads does not make all of Downloads a program.
    let ending = |n: &str, list: &[&str]| n.rsplit_once('.').is_some_and(|(_, e)| list.contains(&e.to_lowercase().as_str()));
    entries(dir)
        .iter()
        .map(|p| name(p))
        .any(|n| dev::PROJECT_FILES.contains(&n.as_str()) || ending(&n, &["sln", "csproj", "vcxproj"]) || !root && ending(&n, &["exe"]))
}

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // Same size first, then every byte. Most files never get read at all.
        let mut by_size: HashMap<u64, Vec<(PathBuf, PathBuf)>> = HashMap::new();
        let mut keep_out: HashMap<PathBuf, bool> = HashMap::new();
        for root in &ctx.folders {
            crate::core::delete::walk(root, &mut |p, m| {
                let program = p.extension().is_some_and(|e| PROGRAM.contains(&e.to_string_lossy().to_lowercase().as_str()));
                if m.len() >= MIN && !program && !online_only(m) {
                    by_size.entry(m.len()).or_default().push((root.clone(), p.into()));
                }
                !ctx.cancelled()
            });
        }
        let mut out = Vec::new();
        for mut group in by_size.into_values().filter(|g| g.len() > 1) {
            group.retain(|(base, p)| {
                let root = base.to_string_lossy().to_lowercase();
                let mut up = p.ancestors().skip(1).take_while(|a| {
                    let a = a.to_string_lossy().to_lowercase();
                    a.trim_start_matches(r"\\?\").starts_with(&root)
                });
                let skip = up.any(|a| *keep_out.entry(a.into()).or_insert_with(|| on_purpose(a, crate::core::delete::same(a, base))));
                // A hard link is a second name for one file, so removing it frees nothing.
                !skip && !synced(p) && crate::win::disks::links(p) == Some(1)
            });
            let age = |p: &Path| std::fs::metadata(p).map_or((i64::MAX, 0), |m| (modified(&m), touched(&m)));
            group.sort_by_cached_key(|(_, p)| (age(p), p.clone()));
            let mut kept: Vec<PathBuf> = Vec::new();
            for (root, p) in group {
                if ctx.cancelled() {
                    return out;
                }
                match kept.iter().find(|k| same_content(k, &p, &|| !ctx.cancelled())) {
                    Some(k) => {
                        let k = PathBuf::from(k.to_string_lossy().trim_start_matches(r"\\?\"));
                        let item = ctx.item(&root, &p, format!("{} (same as {})", name(&p), k.display()));
                        out.extend(item.map(|i| Item { twin: Some(k), ..i }));
                    }
                    None => kept.push(p),
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn keeps_the_oldest_and_compares_every_byte() {
        let t = TempDir::new();
        let first = t.file(r"home\Documents\a.bin", MIN as usize);
        t.file(r"home\Pictures\copy.bin", MIN as usize);
        crate::testutil::age(&first, 5);
        let near = t.file(r"home\Pictures\near.bin", MIN as usize);
        let mut bytes = std::fs::read(&near).unwrap();
        *bytes.last_mut().unwrap() = b'y';
        std::fs::write(&near, bytes).unwrap();
        t.file(r"home\Pictures\small.bin", 5);
        t.file(r"home\Documents\small.bin", 5);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1);
        assert!(v[0].path.ends_with("copy.bin") && v[0].label.contains("a.bin"));
        // The kept copy is looked at again before the other one goes.
        assert!(v[0].recheck(&INFO).is_ok());
        std::fs::write(&first, "changed").unwrap();
        assert!(v[0].recheck(&INFO).unwrap_err().contains("copy to keep"));
        std::fs::remove_file(&first).unwrap();
        assert!(v[0].recheck(&INFO).is_err());
    }

    /// Downloads moved into Documents: the one file there is no copy of itself.
    #[test]
    fn a_file_is_never_its_own_copy() {
        let t = TempDir::new();
        let f = t.file(r"home\Documents\Downloads\big.zip", MIN as usize);
        let docs = t.path().join(r"home\Documents");
        let mut ctx = Ctx::test(t.path());
        ctx.folders = crate::core::paths::outermost(vec![docs.join("Downloads"), docs.clone(), docs.clone()]);
        assert_eq!(ctx.folders, std::slice::from_ref(&docs));
        assert_eq!(Rule.find(&ctx).len(), 0);
        let item = ctx.item(&docs, &f, "x").map(|i| Item { twin: Some(f.clone()), ..i }).unwrap();
        assert!(item.recheck(&INFO).is_err() && f.exists());
    }

    #[test]
    fn an_installer_beside_them_does_not_hide_copies() {
        let t = TempDir::new();
        for n in ["setup.exe", "film.mkv", "film (1).mkv"] {
            t.file(&format!(r"home\Downloads\{n}"), MIN as usize);
        }
        assert_eq!(Rule.find(&Ctx::test(t.path())).len(), 1);
    }

    #[test]
    fn programs_projects_and_hard_links_stay() {
        let t = TempDir::new();
        let n = MIN as usize;
        for f in [
            r"Documents\code\p\.tools\bin\cargo",
            r"Documents\code\p\.tools\bin\rustc",
            r"Documents\code\p\Cargo.toml",
            r"Documents\repo\.git\x",
            r"Documents\repo\assets\a.bin",
            r"Documents\repo\copy\a.bin",
            r"Desktop\a.exe",
            r"Desktop\Tool\b.exe",
            r"Desktop\Tool\data\x.pak",
        ] {
            t.file(&format!(r"home\{f}"), n);
        }
        let one = t.file(r"home\Pictures\one.jpg", n);
        std::fs::hard_link(&one, t.path().join(r"home\Pictures\two.jpg")).unwrap();
        let v = Rule.find(&Ctx::test(t.path()));
        assert!(v.is_empty(), "{v:?}");
    }
}
