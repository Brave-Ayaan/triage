//! Gradle and Maven build folders.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "java_build",
    category: Category::Developer,
    name: "Gradle and Maven build folders",
    safe: true,
    explain: "Build output of Java and Android projects you have not touched for a while.",
    effect: "The next build of that project takes longer.",
    source: "https://docs.gradle.org/current/userguide/base_plugin.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        dev::find(ctx, dev::Kind::JavaBuild)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\code\a\build\x.jar", 10);
        t.file(r"home\code\a\build.gradle.kts", 10);
        t.file(r"home\art\build\sketch.png", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\code\a\build.gradle.kts").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\art\build\sketch.png").starts_with(&i.path)));
    }
}
