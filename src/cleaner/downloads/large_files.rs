//! Large files.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "large_files",
    category: Category::Downloads,
    name: "Large files",
    safe: false,
    explain: "Files over 1 GB in your own folders, not changed for half a year.",
    effect: "These are your own files. Look at each one before ticking it.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

const FOLDERS: [&str; 6] = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"];
/// Tests use a small limit, so no gigabytes are written.
const MIN: u64 = if cfg!(test) { 1 << 20 } else { 1 << 30 };

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let limit = ctx.now - 180 * 86_400;
        let mut out = Vec::new();
        for f in FOLDERS {
            let root = ctx.home.join(f);
            crate::core::delete::walk(&root, &mut |p, m| {
                if m.len() >= MIN && modified(m) < limit {
                    out.extend(ctx.item(&root, p, name(p)));
                }
                !ctx.cancelled()
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn large_and_old() {
        let t = TempDir::new();
        for (n, len, days) in [("big-old.mkv", MIN, 300), ("big-new.mkv", MIN, 1), ("small-old.mkv", 10, 300)] {
            let p = t.file(&format!(r"home\Videos\a\{n}"), 0);
            // A sparse length: no real gigabyte is written.
            std::fs::File::options().write(true).open(&p).unwrap().set_len(len).unwrap();
            crate::testutil::age(&p, days);
        }
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["big-old.mkv"]);
    }
}
