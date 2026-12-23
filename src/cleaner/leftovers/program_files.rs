//! Program folders without an app.

use crate::cleaner::leftover::known;
use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "program_files",
    category: Category::Leftovers,
    name: "Program folders without an app",
    safe: false,
    explain: "Folders in Program Files that no installed app claims, untouched for half a year.",
    effect: "If it is a portable program you copied there yourself, it is gone. Triage guesses from names, so check each folder.",
    source: "https://learn.microsoft.com/windows/win32/msi/uninstall-registry-key",
    admin: true,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let limit = ctx.now - 180 * 86_400;
        if ctx.apps.is_empty() {
            return vec![];
        }
        ctx.program_files
            .iter()
            .flat_map(|root| entries(root).into_iter().map(move |p| (root, p)))
            .filter(|(_, p)| p.is_dir() && !known(ctx, &name(p)) && !ctx.used(p))
            .filter(|(_, p)| !ctx.apps.iter().any(|a| crate::core::delete::inside(Path::new(&a.location), p)))
            .filter_map(|(root, p)| ctx.item(root, &p, name(&p)))
            .filter(|i| i.touched < limit)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn claimed_folders_stay() {
        let t = TempDir::new();
        for n in ["Gone", "Vendor", "Common Files", "Windows Mail"] {
            let f = t.file(&format!(r"Program Files\{n}\a.dll"), 10);
            crate::testutil::age(&f, 400);
        }
        let mut ctx = Ctx::test(t.path());
        let location = t.path().join(r"Program Files\Vendor\Product").display().to_string();
        ctx.apps = vec![InstalledApp { name: "Something".into(), location, ..Default::default() }];
        let v = Rule.find(&ctx);
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Gone"]);
    }
}
