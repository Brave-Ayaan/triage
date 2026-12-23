//! Recycle Bin.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "recycle_bin",
    category: Category::Windows,
    name: "Recycle Bin",
    safe: false,
    explain: "Files you deleted that can still be brought back.",
    effect: "They are gone for good. There is no undo.",
    source: "https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shemptyrecyclebinw",
    admin: false,
    method: Method::RecycleBin,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let (bytes, files) = crate::win::shell::recycle_bin();
        if files == 0 {
            return vec![];
        }
        let path = PathBuf::from("Recycle Bin");
        vec![Item { within: path.clone(), path, label: "Recycle Bin".into(), bytes, files, touched: ctx.now, twin: None }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn is_never_ticked_by_default() {
        let _ = TempDir::new();
        assert!(!INFO.safe && INFO.method == Method::RecycleBin);
    }
}
