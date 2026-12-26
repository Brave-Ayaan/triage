//! Tests that keep the public files right: CHECKS.md matches the registry, and nothing private
//! is in the repository.

use crate::cleaner::{self, Category, Method};
use crate::core::model::{Area, PROBLEM_WEIGHT, WARN_WEIGHT, checks};
use crate::core::watch::Rule;
use crate::testutil::public;
use std::fmt::Write;
use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn catalogue() -> String {
    let checks: Vec<_> = checks().into_iter().filter(|c| public(c.info().id)).collect();
    let rules: Vec<_> = cleaner::rules().into_iter().filter(|r| public(r.info().id)).collect();
    let mut watcher = String::from(
        "## The watcher\n\n\
         `W` in the app, or `triage watch`. Off until you turn it on. These are the rules it looks at, every 10 seconds, or\n\
         every 30 on battery. The limits are Triage's own. Rules marked \"can fix\" may put a setting back by themselves once\n\
         you set them to \"fix\"; all others only tell.\n\n",
    );
    for r in Rule::ALL {
        let _ = writeln!(watcher, "- **{}**{}: {}", r.name(), if r.can_fix() { " (can fix)" } else { "" }, r.about());
    }
    let mut o = format!(
        "# Checks and cleaner rules\n\n\
         This file is generated from the code by `cargo test`. Set `TRIAGE_UPDATE=1` to write it again.\n\n\
         **{} checks** in {} areas and **{} cleaner rules**. Reading never changes anything. Every fix shows its\n\
         old and new value first, except in watcher rules you set to \"fix\". All of them are written to the changes log and\n\
         can be undone with `u` or `triage undo`. The deep benchmark, Triage Mark, is described in [docs/MARK.md](docs/MARK.md).\n\n\
         ## Bottleneck finder\n\n\
         `B` in the app, or `triage bottleneck`. Not part of a scan: it runs for a minute when you start it, best while a\n\
         game runs, and only reads. Each second it compares the load of the graphics card, the busiest core, the clocks,\n\
         the graphics memory and NVIDIA's own reasons for a lower speed, and names what was the limit most of the time.\n\
         The limits it uses are Triage's own rules of thumb. The busiest core is an estimate: Windows only says where\n\
         it prefers to run a thread. It does not measure frame times, and never says how many frames a change brings.\n\
         [Source](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)\n\n\
         {}\n\
         {watcher}\n\
         ## Health score\n\n\
         100, minus {PROBLEM_WEIGHT} for every problem and {WARN_WEIGHT} for everything worth fixing, never below 0. Tips do not count.\n",
        checks.len(),
        Area::ALL.len(),
        rules.len(),
        include_str!("../docs/investigate.md").replace("\r\n", "\n")
    );
    for area in Area::ALL {
        let _ = write!(o, "\n## {}\n", area.title());
        for c in checks.iter().filter(|c| c.info().area == area) {
            let i = c.info();
            let mut tags = vec![format!("`{}`", i.id)];
            tags.extend(c.watches().then(|| "full scan only".into()));
            tags.extend(c.online().then(|| "[online]: uses the network, only when you start it".into()));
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

/// Lower case, with every way to write a path made the same: `/`, `\` and the `\\` of strings.
fn plain(text: &str) -> String {
    let mut s = text.to_lowercase().replace('/', "\\");
    while s.contains("\\\\") {
        s = s.replace("\\\\", "\\");
    }
    s
}

/// Whether the text has this as a whole word, so short names do not match inside longer ones.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(i, _)| {
        let other = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        other(text[..i].chars().next_back()) && other(text[i + word.len()..].chars().next())
    })
}

/// Names of user folders, apart from the made-up ones.
fn homes(text: &str) -> impl Iterator<Item = &str> {
    text.split("\\users\\").skip(1).filter_map(|t| {
        let name = t.split(|c: char| !(c.is_alphanumeric() || "._-".contains(c))).next()?;
        (!["", "al", "me", "x", "samex", "public", "default"].contains(&name)).then_some(name)
    })
}

/// Nothing git publishes may name the person who wrote it or their folders. Words of one's own go
/// into `personal/private-words.txt`, one per line, so they are not in this repository either.
#[test]
fn nothing_private_is_published() {
    let env = |n: &str| plain(&std::env::var(n).unwrap_or_default());
    let mut words: Vec<_> = [env("USERNAME"), env("USERPROFILE")].into_iter().filter(|w| w.len() > 2).collect();
    let own = std::fs::read_to_string(root().join("personal/private-words.txt")).unwrap_or_default();
    words.extend(own.lines().map(|l| plain(l.trim())).filter(|l| !l.is_empty()));
    // Files that are new and not ignored count too.
    let git = std::process::Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root())
        .output();
    let Some(list) = git.ok().filter(|o| o.status.success()) else { return };
    let list = String::from_utf8(list.stdout).unwrap();
    assert!(list.split('\0').count() > 100);
    for f in list.split('\0').filter(|f| !f.is_empty()) {
        let Ok(bytes) = std::fs::read(root().join(f)) else { continue };
        // The address of the repository is public, whatever name is in it.
        let text = plain(&format!("{f}\n{}", String::from_utf8_lossy(&bytes))).replace(&plain(env!("CARGO_PKG_REPOSITORY")), "");
        for w in &words {
            assert!(!has_word(&text, w), "{f} contains {w:?}");
        }
        assert_eq!(homes(&text).next(), None, "{f} names a user folder");
    }
}

#[test]
fn private_words_are_found_in_every_spelling() {
    // Put together here, or this file would name a user folder itself.
    for t in [r"C:\Users\@\x", r"C:\\Users\\@", "c:/users/@"].map(|t| t.replace('@', "Someone")) {
        assert!(has_word(&plain(&t), &format!(r"c:\users\{}", "someone")) && homes(&plain(&t)).next() == Some("someone"));
    }
    assert!(!has_word("someones", "someone") && has_word("(someone)", "someone"));
}

/// The licences of everything the exe contains have to come with it.
#[test]
fn third_party_licences_are_current() {
    let out = std::process::Command::new(std::env::var("CARGO").unwrap_or("cargo".into()))
        .args(["metadata", "--format-version=1", "--locked", "--offline", "--filter-platform", "x86_64-pc-windows-msvc"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let all: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // `metadata` also lists optional packages that no feature turns on. `tree` lists what is built.
    let tree = std::process::Command::new(std::env::var("CARGO").unwrap_or("cargo".into()))
        .args(["tree", "--locked", "--offline", "-e", "normal", "--prefix", "none", "--format", "{p}"])
        .args(["--target", "x86_64-pc-windows-msvc"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(tree.status.success(), "{}", String::from_utf8_lossy(&tree.stderr));
    let built: std::collections::BTreeSet<String> = String::from_utf8_lossy(&tree.stdout)
        .lines()
        .filter_map(|l| l.split_once(" v").map(|(n, v)| format!("{n} {}", v.split(' ').next().unwrap_or(""))))
        .collect();
    let label = |p: &serde_json::Value| format!("{} {}", p["name"].as_str().unwrap(), p["version"].as_str().unwrap());
    let mut packages: Vec<_> =
        all["packages"].as_array().unwrap().iter().filter(|p| p["name"] != "triage" && built.contains(&label(p))).collect();
    packages.sort_by_key(|p| p["name"].as_str());
    let (mut list, mut texts) = (String::new(), std::collections::BTreeMap::<String, Vec<String>>::new());
    for p in packages {
        let name = label(p);
        let _ = writeln!(list, "- {name} ({})", p["license"].as_str().unwrap_or("see below"));
        let dir = Path::new(p["manifest_path"].as_str().unwrap()).parent().unwrap();
        let mut found: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|f| f.is_file()).collect();
        found.sort();
        let before = texts.values().map(Vec::len).sum::<usize>();
        for f in found {
            let file = f.file_name().unwrap().to_string_lossy().to_uppercase();
            if ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT"].iter().any(|x| file.starts_with(x)) {
                let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).replace("\r\n", "\n");
                texts.entry(text.trim().to_string()).or_default().push(name.clone());
            }
        }
        assert!(texts.values().map(Vec::len).sum::<usize>() > before, "{name} comes without its licence text");
    }
    let mut new = format!("The Triage exe contains these open source packages. Thank you.\n\n{list}");
    for (text, names) in &texts {
        let _ = write!(new, "\n{}\n{}:\n\n{text}\n", "=".repeat(80), names.join(", "));
    }
    let file = root().join("THIRD-PARTY-LICENSES");
    if std::env::var("TRIAGE_UPDATE").is_ok() {
        std::fs::write(&file, &new).unwrap();
    }
    let old = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
    assert!(old == new, "THIRD-PARTY-LICENSES is out of date. Run the tests with TRIAGE_UPDATE=1.");
}
