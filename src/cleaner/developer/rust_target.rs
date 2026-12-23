//! Rust `target` folders.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "rust_target",
    category: Category::Developer,
    name: "Rust target\\",
    safe: true,
    explain: "Build output of Rust projects you have not touched for a while.",
    effect: "The next build of that project takes longer, and programs you built there are gone until then. Source code is never touched.",
    source: "https://doc.rust-lang.org/cargo/commands/cargo-clean.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        dev::find(ctx, dev::Kind::RustTarget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\code\a\target\debug\x.exe", 10);
        t.file(r"home\code\a\Cargo.toml", 10);
        t.file(r"home\code\a\src\main.rs", 10);
        t.file(r"home\notes\target\plan.txt", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\code\a\Cargo.toml").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\code\a\src\main.rs").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\notes\target\plan.txt").starts_with(&i.path)));
    }
}
