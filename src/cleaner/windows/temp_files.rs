//! Temp files.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "temp_files",
    category: Category::Windows,
    name: "Temp files",
    safe: true,
    explain: "Files programs left in your temp folder.",
    effect: "Nothing breaks: programs make new ones when they need them. Files from the last day are left alone.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let old = ctx.now - 86_400;
        ctx.contents(&ctx.temp).into_iter().filter(|i| i.touched < old).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn leaves_fresh_files_alone() {
        let t = TempDir::new();
        let old = t.file(r"home\AppData\Local\Temp\old.tmp", 10);
        t.file(r"home\AppData\Local\Temp\new.tmp", 10);
        crate::testutil::age(&old, 3);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["old.tmp"]);
    }
}
