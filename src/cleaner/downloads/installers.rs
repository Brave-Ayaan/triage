//! Old installers.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "installers",
    category: Category::Downloads,
    name: "Old installers",
    safe: false,
    explain: "Setup files and other programs in Downloads, older than a month.",
    effect: "You would have to download them again. A program you run straight from Downloads would be gone.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        ctx.old_downloads(&[".exe", ".msi", ".msix", ".appx", ".msixbundle"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn old_ones_only() {
        let t = TempDir::new();
        for n in ["old.exe", "new.exe", "old.pdf"] {
            let f = t.file(&format!(r"home\Downloads\{n}"), 10);
            if n.starts_with("old") {
                crate::testutil::age(&f, 60);
            }
        }
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["old.exe"]);
    }
}
