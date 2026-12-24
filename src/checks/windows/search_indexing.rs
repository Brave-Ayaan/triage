//! Search indexing.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "search_indexing",
        area: Area::Windows,
        name: "Search indexing",
        explain: "How much of the PC Windows search keeps an index of.",
        why: "\"Enhanced\" indexes every file on the PC, which keeps the drive and processor busy after big changes.",
        fix: "Guided: Windows search settings.",
        source: "https://support.microsoft.com/windows/search-indexing-in-windows-da061c83-af6b-095c-0f7a-4dfecda4d15a",
    },
    run,
)
.reads(|| vec![setting()]);
inventory::submit!(CheckEntry(&CHECK));

fn setting() -> Setting {
    Setting::machine(r"SOFTWARE\Microsoft\Windows Search\Gather\Windows\SystemIndex", "EnableFindMyFiles")
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    match s.num(&setting(), 0) {
        None => Finding::skipped(i, "Windows did not let Triage read this setting."),
        Some(1) => vec![
            Finding::new(i, Severity::Info, "Search indexes the whole PC (Enhanced)")
                .impact("extra background work after big changes")
                .guided(
                    &["Press o to open the search settings.", "Choose Classic, or exclude folders with many small files."],
                    "Classic still finds everything in Documents, Pictures, Music and on the desktop.",
                    Some("ms-settings:cortana-windowssearch"),
                ),
        ],
        Some(_) => Finding::fine(i, "Search indexes your own folders only (Classic)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn enhanced() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("search_indexing", &s)[0].severity, Severity::Fine);
        s.settings.retain(|(k, _)| *k != setting());
        s.settings.push((setting(), Value::Dword(1)));
        assert_eq!(sample::run("search_indexing", &s)[0].severity, Severity::Info);
    }
}
