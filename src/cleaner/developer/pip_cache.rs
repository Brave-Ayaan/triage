//! pip cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "pip_cache",
    category: Category::Developer,
    name: "pip cache",
    safe: true,
    explain: "Python packages pip downloaded before.",
    effect: "Packages are downloaded again when a project needs them.",
    source: "https://pip.pypa.io/en/stable/topics/caching/",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.folders(&ctx.local, &[r"pip\cache", r"pip\Cache"]).into_iter().take(1).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\pip\cache\http\a", 10);
        t.file(r"home\AppData\Roaming\pip\pip.ini", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\pip\pip.ini").starts_with(&i.path)));
    }
}
