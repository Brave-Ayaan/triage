//! Thumbnail and icon caches.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "thumbnail_cache",
    category: Category::Windows,
    name: "Thumbnail and icon caches",
    safe: true,
    explain: "Small preview pictures Explorer saved.",
    effect: "Explorer makes them again, so folders with pictures open a little slower the first time. Files in use are skipped.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let dir = ctx.local.join(r"Microsoft\Windows\Explorer");
        let ours = |n: &str| (n.starts_with("thumbcache_") || n.starts_with("iconcache_")) && n.ends_with(".db");
        ctx.contents(&dir).into_iter().filter(|i| ours(&i.label)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\Microsoft\Windows\Explorer\thumbcache_96.db", 10);
        t.file(r"home\AppData\Local\Microsoft\Windows\Explorer\iconcache_32.db", 10);
        t.file(r"home\AppData\Local\Microsoft\Windows\Explorer\settings.dat", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Microsoft\Windows\Explorer\settings.dat").starts_with(&i.path)));
    }
}
