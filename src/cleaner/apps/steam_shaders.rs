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
        ctx.folders(steam, &[r"steamapps\shadercache"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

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
