//! Crash dumps.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "crash_dumps",
    category: Category::Windows,
    name: "Crash dumps",
    safe: true,
    explain: "Memory copies saved when a program crashed.",
    effect: "Only developers need them to find out why a program crashed.",
    source: "https://learn.microsoft.com/windows/win32/wer/collecting-user-mode-dumps",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.folders(&ctx.local, &["CrashDumps"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\CrashDumps\a.dmp", 10);
        t.file(r"home\AppData\Local\Other\b.dmp", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Other\b.dmp").starts_with(&i.path)));
    }
}
