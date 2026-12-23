//! Tests that keep the public files right: CHECKS.md matches the registry, and nothing private
//! is in the repository.

use crate::cleaner::{self, Category, Method};
use crate::core::model::{Area, PROBLEM_WEIGHT, WARN_WEIGHT, checks};
use crate::testutil::public;
use std::fmt::Write;
use std::path::{Path, PathBuf};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn catalogue() -> String {
    let checks: Vec<_> = checks().into_iter().filter(|c| public(c.info().id)).collect();
    let rules: Vec<_> = cleaner::rules().into_iter().filter(|r| public(r.info().id)).collect();
    let mut o = format!(
        "# Checks and cleaner rules\n\n\
         This file is generated from the code by `cargo test`. Set `TRIAGE_UPDATE=1` to write it again.\n\n\
         **{} checks** in {} areas and **{} cleaner rules**. Reading never changes anything. Every fix shows its\n\
         old and new value first, is written to the changes log, and can be undone with `u` or `triage undo`.\n\n\
         ## Health score\n\n\
         100, minus {PROBLEM_WEIGHT} for every problem and {WARN_WEIGHT} for everything worth fixing, never below 0. Tips do not count.\n",
        checks.len(),
        Area::ALL.len(),
        rules.len()
    );
    for area in Area::ALL {
        let _ = write!(o, "\n## {}\n", area.title());
        for c in checks.iter().filter(|c| c.info().area == area) {
            let i = c.info();
            let mut tags = vec![format!("`{}`", i.id)];
            tags.extend(c.watches().then(|| "full scan only".into()));
            tags.extend(c.online().then(|| "uses the network, only when you start it".into()));
            let _ = write!(o, "\n### {}\n\n{}\n\n{}\n\n", i.name, tags.join(" · "), i.explain);
            let fix = if i.fix.is_empty() { "nothing to change, for your information only" } else { i.fix };
            let _ = write!(o, "- **Why it matters:** {}\n- **Fix and undo:** {fix}\n- **Source:** <{}>\n", i.why, i.source);
        }
    }
    o += "\n# Cleaner rules\n\n\
          **Safe** files come back by themselves when they are needed, and are ticked for you. **Check first** files are\n\
          never ticked for you. Files older than the undo time (7 days by default) leave the undo area for good.\n";
    for cat in Category::ALL {
        let _ = write!(o, "\n## {}\n", cat.title());
        for r in rules.iter().filter(|r| r.info().category == cat) {
            let i = r.info();
            let undo = match i.method {
                Method::Move => "moved to the undo area, so it can be put back",
                Method::Dism => "none: Windows' own component cleanup is permanent",
                Method::DeliveryOptimization => "none: Windows' own cleanup is permanent, and Windows downloads the files again if needed",
                Method::RecycleBin => "none: emptying the Recycle Bin is permanent",
            };
            let admin = if i.admin { " · needs administrator rights" } else { "" };
            let _ = write!(
                o,
                "\n### {}\n\n`{}` · {}{admin}\n\n{}\n\n- **What happens:** {}\n- **Undo:** {undo}\n- **Source:** <{}>\n",
                i.name,
                i.id,
                if i.safe { "safe" } else { "check first" },
                i.explain,
                i.effect,
                i.source
            );
        }
    }
    o
}

/// The short list in the README.
fn list() -> String {
    let mut o = String::from("| Checks | |\n|---|---|\n");
    let mut row = |title: &str, names: Vec<&str>| {
        let _ = writeln!(o, "| **{title}** | {} |", names.join(" · ").replace('_', "\\_"));
    };
    let all = checks();
    for a in Area::ALL {
        row(a.title(), all.iter().map(|c| c.info()).filter(|i| i.area == a && public(i.id)).map(|i| i.name).collect());
    }
    row("**Cleaner**", vec![]);
    let all = cleaner::rules();
    for c in Category::ALL {
        row(c.title(), all.iter().map(|r| r.info()).filter(|i| i.category == c && public(i.id)).map(|i| i.name).collect());
    }
    o.replace("****", "**")
}

#[test]
fn readme_list_is_current() {
    let old = std::fs::read_to_string(root().join("README.md")).unwrap().replace("\r\n", "\n");
    let (a, b) = ("<!-- list -->\n", "<!-- end -->");
    let new = format!("{}{a}{}{b}{}", old.split(a).next().unwrap(), list(), old.split(b).nth(1).unwrap());
    if std::env::var("TRIAGE_UPDATE").is_ok() {
        return std::fs::write(root().join("README.md"), new).unwrap();
    }
    assert!(old == new, "The list in README.md is out of date. Run the tests with TRIAGE_UPDATE=1.");
}

#[test]
fn checks_md_is_current() {
    let (file, new) = (root().join("CHECKS.md"), catalogue());
    if std::env::var("TRIAGE_UPDATE").is_ok() {
        std::fs::write(&file, &new).unwrap();
    }
    let old = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
    assert!(old == new, "CHECKS.md is out of date. Run the tests with TRIAGE_UPDATE=1 and look at the difference.");
}

/// A check or rule without a real explanation or source has no place in this app.
#[test]
fn everything_is_explained_and_sourced() {
    let c = checks().into_iter().map(|c| c.info()).map(|i| (i.id, [i.name, i.explain, i.why], i.source));
    for (id, texts, source) in c {
        assert!(texts.iter().all(|t| !t.is_empty()), "{id}");
        assert!(source.starts_with("https://"), "{id}: {source}");
    }
    for i in cleaner::rules().into_iter().map(|r| r.info()) {
        assert!(!i.explain.is_empty() && !i.effect.is_empty() && i.source.starts_with("https://"), "{}", i.id);
    }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let (p, name) = (e.path(), e.file_name());
        // Ignored by git, so never published.
        if ["target", "personal", ".git", ".tools"].iter().any(|x| name == *x) {
            continue;
        }
        if p.is_dir() { files(&p, out) } else { out.push(p) }
    }
}

/// Nothing outside `personal/` may name the person who wrote it or their folders. The words are
/// put together here, so that this file does not contain them.
#[test]
fn nothing_private_is_published() {
    let words = [
        concat!("aya", "an"),
        concat!("du", "ck"),
        concat!("gamemode", ".txt"),
        concat!("documents\\", "productivity"),
        concat!("documents/", "productivity"),
        concat!(".config\\", "yasb"),
        concat!("om", "en-16"),
    ];
    let mut all = Vec::new();
    files(root(), &mut all);
    assert!(all.len() > 100);
    for f in all {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).to_lowercase();
        for w in words {
            assert!(
                !text.contains(w) && !f.strip_prefix(root()).unwrap().to_string_lossy().to_lowercase().contains(w),
                "{} contains {w:?}",
                f.display()
            );
        }
    }
}
