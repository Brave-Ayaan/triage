//! CMake build folders.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "cmake_build",
    category: Category::Developer,
    name: "CMake build folders",
    safe: false,
    explain: "Build output of C and C++ projects you have not touched for a while.",
    effect: "The project is configured and built again. Options you typed for that build are lost.",
    source: "https://cmake.org/cmake/help/latest/manual/cmake.1.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        dev::find(ctx, dev::Kind::CmakeBuild)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\code\a\CMakeLists.txt", 10);
        t.file(r"home\code\a\build\CMakeCache.txt", 10);
        t.file(r"home\code\a\build\a.exe", 10);
        // Built inside the source folder: the sources are in there too.
        t.file(r"home\code\b\CMakeLists.txt", 10);
        t.file(r"home\code\b\CMakeCache.txt", 10);
        // Not next to its project, so nothing says it can be built again.
        t.file(r"home\old\build\CMakeCache.txt", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), [t.path().join(r"home\code\a\build")]);
    }
}
