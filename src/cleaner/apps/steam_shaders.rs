//! Steam shader cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "steam_shaders",
    category: Category::Apps,
    name: "Steam shader cache",
    safe: false,
    explain: "Graphics code Steam prepared so games start and run smoothly.",
    effect: "Games may stutter for a while until it is built again. Only worth it when you need the space.",
    source: "https://help.steampowered.com/faqs/view/2AF3-7F8E-3D6B-9F1D",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let Some(steam) = &ctx.steam else { return vec![] };
        // Games on other drives are in libraries of their own.
        let list = std::fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
        let mut all = vec![steam.clone()];
        for l in libraries(&list) {
            if !all.iter().any(|x| x.as_os_str().eq_ignore_ascii_case(&l)) {
                all.push(l);
            }
        }
        all.iter().flat_map(|l| ctx.folders(l, &[r"steamapps\shadercache"])).collect()
    }
}

/// The folders in Steam's own list: `"path"  "D:\\Games"`.
fn libraries(list: &str) -> Vec<PathBuf> {
    let path = |l: &str| Some(l.trim().strip_prefix("\"path\"")?.trim().trim_matches('"').replace(r"\\", r"\"));
    list.lines().filter_map(path).map(PathBuf::from).filter(|p| p.is_absolute()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn reads_the_other_libraries() {
        let t = TempDir::new();
        t.file(r"Steam\steamapps\shadercache\1\a", 10);
        t.file(r"Games\steamapps\shadercache\2\a", 10);
        let esc = |p: &str| t.path().join(p).display().to_string().replace('\\', r"\\");
        let list = format!("\t\t\"path\"\t\t\"{}\"\n\t\t\"path\"\t\t\"{}\"\n", esc("steam"), esc("Games"));
        std::fs::write(t.path().join(r"Steam\steamapps\libraryfolders.vdf"), list).unwrap();
        assert_eq!(Rule.find(&Ctx::test(t.path())).len(), 2);
    }

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"Steam\steamapps\shadercache\1\a", 10);
        t.file(r"Steam\steamapps\common\game.exe", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"Steam\steamapps\common\game.exe").starts_with(&i.path)));
    }
}
