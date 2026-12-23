//! NuGet cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "nuget_cache",
    category: Category::Developer,
    name: "NuGet cache",
    safe: true,
    explain: ".NET packages downloaded before.",
    effect: "Packages are downloaded again when a project needs them.",
    source: "https://learn.microsoft.com/nuget/consume-packages/managing-the-global-packages-and-cache-folders",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let mut out = ctx.folders(&ctx.local, &[r"NuGet\v3-cache", r"NuGet\plugins-cache"]);
        out.extend(ctx.folders(&ctx.home.join(".nuget"), &["packages"]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\NuGet\v3-cache\a", 10);
        t.file(r"home\.nuget\packages\x\a.dll", 10);
        t.file(r"home\AppData\Roaming\NuGet\NuGet.Config", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\NuGet\NuGet.Config").starts_with(&i.path)));
    }
}
