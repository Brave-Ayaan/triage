//! pnpm store.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "pnpm_cache",
    category: Category::Developer,
    name: "pnpm store",
    safe: false,
    explain: "Packages pnpm keeps in one place for all projects.",
    effect: "pnpm downloads packages again. Tools installed with pnpm add -g, and projects that use the global store directly, stop working until you reinstall them.",
    source: "https://pnpm.io/cli/store",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.folders(&ctx.local, &[r"pnpm\store", "pnpm-cache"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\pnpm\store\v3\files\a", 10);
        t.file(r"home\AppData\Local\pnpm\pnpm.exe", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\pnpm\pnpm.exe").starts_with(&i.path)));
    }
}
