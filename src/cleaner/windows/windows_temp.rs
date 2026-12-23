//! Windows temp files.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "windows_temp",
    category: Category::Windows,
    name: "Windows temp files",
    safe: true,
    explain: "Files Windows and installers left in the system's temp folder.",
    effect: "Nothing breaks. Files from the last day are left alone.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: true,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let old = ctx.now - 86_400;
        ctx.contents(&ctx.windows.join("Temp")).into_iter().filter(|i| i.touched < old).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn leaves_fresh_files_alone() {
        let t = TempDir::new();
        let old = t.file(r"Windows\Temp\old.log", 10);
        t.file(r"Windows\Temp\new.log", 10);
        t.file(r"Windows\System32\keep.dll", 10);
        crate::testutil::age(&old, 3);
        assert_eq!(Rule.find(&Ctx::test(t.path())).len(), 1);
    }
}
