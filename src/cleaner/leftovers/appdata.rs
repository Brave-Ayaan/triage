//! App data without an app.

use crate::cleaner::leftover::known;
use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "appdata",
    category: Category::Leftovers,
    name: "App data without an app",
    safe: false,
    explain: "Folders in AppData whose app is no longer installed, untouched for half a year.",
    effect: "The folder may hold saved games, messages, wallets or keys, not only settings. Triage guesses from names, so check each folder.",
    source: "https://learn.microsoft.com/windows/apps/design/app-settings/store-and-retrieve-app-data",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let limit = ctx.now - 180 * 86_400;
        // Without the list of installed apps everything would look like a leftover.
        if ctx.apps.is_empty() {
            return vec![];
        }
        [&ctx.local, &ctx.roaming]
            .into_iter()
            .flat_map(|root| entries(root).into_iter().map(move |p| (root, p)))
            .filter(|(_, p)| p.is_dir() && !known(ctx, &name(p)) && !ctx.used(p))
            .filter_map(|(root, p)| ctx.item(root, &p, name(&p)))
            .filter(|i| i.touched < limit && i.bytes > 1 << 20)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn installed_and_system_folders_stay() {
        let t = TempDir::new();
        for n in ["OldGame", "Chatty", "Microsoft", "FreshApp"] {
            let f = t.file(&format!(r"home\AppData\Local\{n}\data.bin"), 2 << 20);
            if n != "FreshApp" {
                crate::testutil::age(&f, 400);
            }
        }
        let mut ctx = Ctx::test(t.path());
        assert!(Rule.find(&ctx).is_empty(), "no app list, no guesses");
        ctx.apps = vec![InstalledApp { name: "Chatty Desktop".into(), ..Default::default() }];
        let v = Rule.find(&ctx);
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["OldGame"]);
    }
}
