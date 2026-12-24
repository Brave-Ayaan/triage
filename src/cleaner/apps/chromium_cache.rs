//! Browser caches.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "chromium_cache",
    category: Category::Apps,
    name: "Browser caches",
    safe: true,
    explain: "Copies of web pages and pictures kept by Chrome, Edge and other Chromium browsers.",
    effect: "Sites load a little slower the first time. History, cookies, passwords and tabs are never touched. Close the browser first: while it is open, its cache is skipped.",
    source: "https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // Every Chromium browser keeps its profiles in a folder called "User Data".
        let mut out = Vec::new();
        let level1 = entries(&ctx.local);
        let level2 = level1.iter().flat_map(|p| entries(p));
        for dir in level1.iter().cloned().chain(level2) {
            let data = dir.join("User Data");
            if !data.join("Local State").is_file() {
                continue;
            }
            let browser = name(&dir);
            for profile in entries(&data).into_iter().filter(|p| p.join("Preferences").is_file()) {
                for c in CHROMIUM_CACHES {
                    out.extend(ctx.item(&data, &profile.join(c), format!("{browser} · {} · {c}", name(&profile))));
                }
            }
            for c in ["ShaderCache", "GrShaderCache", "GraphiteDawnCache"] {
                out.extend(ctx.item(&data, &data.join(c), format!("{browser} · {c}")));
            }
        }
        // Opera has no "User Data" folder and keeps its caches apart from the profile.
        let opera = ctx.local.join("Opera Software");
        for dir in entries(&opera) {
            for place in [dir.clone(), dir.join("Default")] {
                for c in CHROMIUM_CACHES {
                    out.extend(ctx.item(&opera, &place.join(c), format!("{} · {c}", name(&dir))));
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
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\Cache\Cache_Data\f_1", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\Code Cache\js\a", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Local State", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\Preferences", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\History", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\Login Data", 10);
        t.file(r"home\AppData\Local\Vendor\Browser\User Data\Default\Network\Cookies", 10);
        t.file(r"home\AppData\Local\Other\User Data\Default\Cache\x", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Vendor\Browser\User Data\Local State").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Vendor\Browser\User Data\Default\Preferences").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Vendor\Browser\User Data\Default\History").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Vendor\Browser\User Data\Default\Login Data").starts_with(&i.path)));
        assert!(
            v.iter().all(|i| !t.path().join(r"home\AppData\Local\Vendor\Browser\User Data\Default\Network\Cookies").starts_with(&i.path))
        );
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Other\User Data\Default\Cache\x").starts_with(&i.path)));
    }
}
