//! npm cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "npm_cache",
    category: Category::Developer,
    name: "npm cache",
    safe: true,
    explain: "Packages npm downloaded before.",
    effect: "Packages are downloaded again when a project needs them.",
    source: "https://docs.npmjs.com/cli/commands/npm-cache",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.folders(&(ctx.moved)("npm_config_cache").unwrap_or(ctx.local.join("npm-cache")), &["_cacache"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\npm-cache\_cacache\a", 10);
        t.file(r"home\AppData\Roaming\npm\tool.cmd", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\npm\tool.cmd").starts_with(&i.path)));
    }
}
