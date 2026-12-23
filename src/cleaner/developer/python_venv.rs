//! Python virtual environments.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "python_venv",
    category: Category::Developer,
    name: "Python virtual environments",
    safe: false,
    explain: "Python environments you have not touched for a while, of projects and of tools such as pipx.",
    effect: "You have to create it again and reinstall its packages. Check that the project has a requirements file.",
    source: "https://docs.python.org/3/library/venv.html",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        dev::find(ctx, dev::Kind::Venv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\code\a\venv\pyvenv.cfg", 10);
        t.file(r"home\code\a\main.py", 10);
        t.file(r"home\code\b\venv\notes.txt", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\code\a\main.py").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\code\b\venv\notes.txt").starts_with(&i.path)));
    }
}
