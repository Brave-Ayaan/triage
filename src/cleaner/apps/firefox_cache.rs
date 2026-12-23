//! Firefox cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "firefox_cache",
    category: Category::Apps,
    name: "Firefox cache",
    safe: true,
    explain: "Copies of web pages and pictures kept by Firefox and its relatives.",
    effect: "Sites load a little slower the first time. History, cookies and passwords are never touched. Close the browser first: while it is open, its cache is skipped.",
    source: "https://support.mozilla.org/kb/how-clear-firefox-cache",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let mut out = Vec::new();
        for (vendor, browser) in [("Mozilla", "Firefox"), ("LibreWolf", ""), ("Waterfox", ""), ("zen", "")] {
            let dir = ctx.local.join(vendor).join(browser).join("Profiles");
            for p in entries(&dir) {
                for c in ["cache2", "startupCache"] {
                    out.extend(ctx.item(&dir, &p.join(c), format!("{} · {c}", name(&p))));
                }
            }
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
        t.file(r"home\AppData\Local\Mozilla\Firefox\Profiles\x.default\cache2\entries\A", 10);
        t.file(r"home\AppData\Roaming\Mozilla\Firefox\Profiles\x.default\places.sqlite", 10);
        t.file(r"home\AppData\Local\Mozilla\Firefox\Profiles\x.default\thumbnails\a.png", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\Mozilla\Firefox\Profiles\x.default\places.sqlite").starts_with(&i.path))
        );
        assert!(
            v.iter()
                .all(|i| !t.path().join(r"home\AppData\Local\Mozilla\Firefox\Profiles\x.default\thumbnails\a.png").starts_with(&i.path))
        );
    }
}
