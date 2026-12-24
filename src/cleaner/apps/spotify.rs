//! Spotify cache.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "spotify",
    category: Category::Apps,
    name: "Spotify cache",
    safe: true,
    explain: "Songs and pictures Spotify stored to play them faster.",
    effect: "They stream again. Playlists stay. Songs you downloaded for offline use are kept in another folder, which is not touched. Close the app first: while it is open, its cache is skipped.",
    source: "https://support.spotify.com/article/storage-information/",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let store = r"Packages\SpotifyAB.SpotifyMusic_zpdnekdrzrea0\LocalCache\Spotify\Data";
        ctx.folders(&ctx.local, &[r"Spotify\Data", r"Spotify\Browser\Cache", store])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\Spotify\Data\ab\c.file", 10);
        t.file(r"home\AppData\Local\Spotify\Storage\offline.file", 10);
        t.file(r"home\AppData\Roaming\Spotify\prefs", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\Spotify\Storage\offline.file").starts_with(&i.path)));
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Roaming\Spotify\prefs").starts_with(&i.path)));
    }
}
