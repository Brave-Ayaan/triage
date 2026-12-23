//! Old archives.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "archives",
    category: Category::Downloads,
    name: "Old archives",
    safe: false,
    explain: "Zip and other archives in Downloads, older than a month.",
    effect: "Check that you unpacked what you need. They are often extracted already.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.old_downloads(&[".zip", ".7z", ".rar", ".tar", ".gz", ".xz", ".iso"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn old_ones_only() {
        let t = TempDir::new();
        for n in ["old.zip", "new.zip", "old.docx"] {
            let f = t.file(&format!(r"home\Downloads\{n}"), 10);
            if n.starts_with("old") {
                crate::testutil::age(&f, 60);
            }
        }
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["old.zip"]);
    }
}
