//! Python __pycache__.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "pycache",
    category: Category::Developer,
    name: "Python __pycache__",
    safe: true,
    explain: "Compiled copies of Python files.",
    effect: "Python makes them again when the program runs.",
    source: "https://docs.python.org/3/tutorial/modules.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        dev::find(ctx, dev::Kind::PyCache)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\code\a\__pycache__\m.pyc", 10);
        t.file(r"home\code\a\m.py", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\code\a\m.py").starts_with(&i.path)));
    }
}
