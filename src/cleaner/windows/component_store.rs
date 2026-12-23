//! Old Windows Update files.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "component_store",
    category: Category::Windows,
    name: "Old Windows Update files",
    safe: false,
    explain: "Older versions of Windows files that a newer update already replaced.",
    effect: "Windows removes them now instead of after 30 days. Its own tool (DISM) does the work. It takes a few minutes and has no undo.",
    source: "https://learn.microsoft.com/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder",
    admin: true,
    method: Method::Dism,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // Only DISM knows how much can go, because the folder is full of shared files.
        let store = ctx.windows.join("WinSxS");
        if !store.is_dir() {
            return vec![];
        }
        let label = "size known after cleaning";
        vec![Item { path: store, within: ctx.windows.clone(), label: label.into(), bytes: 0, files: 1, touched: ctx.now, twin: None }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn never_guesses_a_size() {
        let t = TempDir::new();
        t.file(r"Windows\WinSxS\a.dll", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!((v.len(), v[0].bytes, INFO.method), (1, 0, Method::Dism));
    }
}
