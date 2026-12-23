//! Gradle and Maven caches.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "gradle_cache",
    category: Category::Developer,
    name: "Gradle and Maven caches",
    safe: false,
    explain: "Java packages downloaded before.",
    effect: "Packages are downloaded again when a project needs them. Anything you installed yourself with mvn install is not on any server, so check that first.",
    source: "https://docs.gradle.org/current/userguide/directory_layout.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let mut out = ctx.folders(&ctx.home.join(".gradle"), &["caches"]);
        out.extend(ctx.folders(&ctx.home.join(".m2"), &["repository"]));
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
        t.file(r"home\.gradle\caches\a", 10);
        t.file(r"home\.m2\repository\a.jar", 10);
        t.file(r"home\.m2\settings.xml", 10);
        t.file(r"home\.gradle\gradle.properties", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\.m2\settings.xml").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\.gradle\gradle.properties").starts_with(&i.path)));
    }
}
