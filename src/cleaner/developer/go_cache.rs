//! Go build and module cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "go_cache",
    category: Category::Developer,
    name: "Go build and module cache",
    safe: true,
    explain: "Go packages and build results.",
    effect: "Packages are downloaded again when a project needs them. The next build takes longer.",
    source: "https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let mut out = ctx.folders(&ctx.local, &["go-build"]);
        out.extend(ctx.folders(&(ctx.moved)("GOPATH").unwrap_or(ctx.home.join("go")), &[r"pkg\mod"]));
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
        t.file(r"home\AppData\Local\go-build\a", 10);
        t.file(r"home\go\pkg\mod\x\a.go", 10);
        t.file(r"home\go\bin\tool.exe", 10);
        t.file(r"home\go\src\mine\main.go", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\go\bin\tool.exe").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\go\src\mine\main.go").starts_with(&i.path)));
    }
}
