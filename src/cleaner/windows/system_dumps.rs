//! System crash dumps.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "system_dumps",
    category: Category::Windows,
    name: "System crash dumps",
    safe: true,
    explain: "Memory copies saved when Windows itself crashed (blue screens).",
    effect: "Only needed to investigate a blue screen. Keep them if you are doing that now.",
    source: "https://learn.microsoft.com/troubleshoot/windows-server/performance/memory-dump-file-options",
    admin: true,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // The folders belong to Windows and stay. Only the dumps inside go.
        let mut out = ctx.folders(&ctx.windows, &["MEMORY.DMP"]);
        out.extend(["Minidump", "LiveKernelReports"].iter().flat_map(|d| ctx.contents(&ctx.windows.join(d))));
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
        t.file(r"Windows\MEMORY.DMP", 10);
        t.file(r"Windows\Minidump\a.dmp", 10);
        t.file(r"Windows\System32\b.dmp", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"Windows\System32\b.dmp").starts_with(&i.path)));
    }
}
