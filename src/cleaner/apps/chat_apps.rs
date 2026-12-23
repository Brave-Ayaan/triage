//! Chat app caches.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "chat_apps",
    category: Category::Apps,
    name: "Chat app caches",
    safe: true,
    explain: "Pictures and code cached by Discord, Slack, Signal, WhatsApp and similar apps.",
    effect: "The app downloads them again. Messages and sign-ins are never touched. Close the app first, or files in use are skipped.",
    source: "https://www.electronjs.org/docs/latest/api/session",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let mut out = Vec::new();
        for app in ["discord", "discordptb", "discordcanary", "Slack", "Signal", "Element", "WhatsApp"] {
            let dir = ctx.roaming.join(app);
            for c in CHROMIUM_CACHES {
                out.extend(ctx.item(&dir, &dir.join(c), format!("{app} · {c}")));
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
        t.file(r"home\AppData\Roaming\discord\Cache\Cache_Data\f_1", 10);
        t.file(r"home\AppData\Roaming\Slack\Code Cache\js\a", 10);
        t.file(r"home\AppData\Roaming\discord\Local Storage\leveldb\a", 10);
        t.file(r"home\AppData\Roaming\Signal\sql\db.sqlite", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\discord\Local Storage\leveldb\a").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\Signal\sql\db.sqlite").starts_with(&i.path)));
    }
}
