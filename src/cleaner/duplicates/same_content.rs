//! Files with the same content.

use crate::cleaner::*;
use std::collections::HashMap;
use std::io::Read;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "same_content",
    category: Category::Duplicates,
    name: "Files with the same content",
    safe: false,
    explain: "Copies of the same file (over 1 MB) in your own folders. The oldest copy is kept and not listed.",
    effect: "One copy always stays. Make sure you do not need the file in both places.",
    source: "https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32",
    admin: false,
    method: Method::Move,
};

const FOLDERS: [&str; 6] = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"];
const MIN: u64 = 1 << 20;

fn online_only(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS.
    m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

/// Compares two files byte by byte. A read error counts as different.
fn same(a: &Path, b: &Path) -> bool {
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut x, mut y) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let Ok(n) = a.read(&mut x) else { return false };
        if n == 0 {
            return b.read(&mut y).is_ok_and(|m| m == 0);
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // Same size first, then the same start, then every byte. Most files never get read at all.
        let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for f in FOLDERS {
            crate::core::delete::walk(&ctx.home.join(f), &mut |p, m| {
                // Files that only exist in the cloud would be downloaded just by looking at them.
                if m.len() >= MIN && !online_only(m) {
                    by_size.entry(m.len()).or_default().push(p.into());
                }
                !ctx.cancelled()
            });
        }
        let mut out = Vec::new();
        for mut group in by_size.into_values().filter(|g| g.len() > 1) {
            group.sort_by_key(|p| (std::fs::metadata(p).map_or(i64::MAX, |m| modified(&m)), p.clone()));
            let mut kept: Vec<PathBuf> = Vec::new();
            for p in group {
                if ctx.cancelled() {
                    return out;
                }
                match kept.iter().find(|k| same(k, &p)) {
                    Some(k) => out.extend(ctx.item(&ctx.home, &p, format!("{} (same as {})", name(&p), k.display()))),
                    None => kept.push(p),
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
    fn keeps_the_oldest_and_compares_every_byte() {
        let t = TempDir::new();
        let first = t.file(r"home\Documents\a.bin", MIN as usize);
        t.file(r"home\Pictures\copy.bin", MIN as usize);
        crate::testutil::age(&first, 5);
        let near = t.file(r"home\Pictures\near.bin", MIN as usize);
        let mut bytes = std::fs::read(&near).unwrap();
        *bytes.last_mut().unwrap() = b'y';
        std::fs::write(&near, bytes).unwrap();
        t.file(r"home\Pictures\small.bin", 5);
        t.file(r"home\Documents\small.bin", 5);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1);
        assert!(v[0].path.ends_with("copy.bin") && v[0].label.contains("a.bin"));
    }
}
