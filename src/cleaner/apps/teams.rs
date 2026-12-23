//! Teams cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "teams",
    category: Category::Apps,
    name: "Teams cache",
    safe: true,
    explain: "Files cached by Microsoft Teams.",
    effect: "Teams starts slower once. Chats and files are kept on the server. Close the app first: while it is open, its cache is skipped.",
    source: "https://learn.microsoft.com/troubleshoot/microsoftteams/teams-administration/clear-teams-cache",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let classic = ctx.roaming.join(r"Microsoft\Teams");
        let new = ctx.local.join(r"Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams\EBWebView");
        let mut out = ctx.folders(&classic, &CHROMIUM_CACHES);
        for p in entries(&new) {
            out.extend(CHROMIUM_CACHES.iter().filter_map(|c| ctx.item(&new, &p.join(c), *c)));
        }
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
        t.file(r"home\AppData\Roaming\Microsoft\Teams\Cache\f_1", 10);
        t.file(r"home\AppData\Local\Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams\EBWebView\WV2Profile_tfw\GPUCache\d", 10);
        t.file(r"home\AppData\Roaming\Microsoft\Teams\settings.json", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\Microsoft\Teams\settings.json").starts_with(&i.path)));
    }
}
