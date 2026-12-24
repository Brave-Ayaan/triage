//! cargo registry cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "cargo_cache",
    category: Category::Developer,
    name: "cargo registry cache",
    safe: true,
    explain: "Rust packages cargo downloaded before.",
    effect: "Packages are downloaded again when a project needs them.",
    source: "https://doc.rust-lang.org/cargo/guide/cargo-home.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let home = (ctx.moved)("CARGO_HOME").unwrap_or(ctx.home.join(".cargo"));
        ctx.folders(&home, &[r"registry\cache", r"registry\src", r"git\checkouts"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\.cargo\registry\cache\i\a.crate", 10);
        t.file(r"home\.cargo\registry\src\i\a\lib.rs", 10);
        t.file(r"home\.cargo\bin\tool.exe", 10);
        t.file(r"home\.cargo\credentials.toml", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\.cargo\bin\tool.exe").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\.cargo\credentials.toml").starts_with(&i.path)));
    }
}
