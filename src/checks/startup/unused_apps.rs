//! Unused apps.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "unused_apps",
        area: Area::Startup,
        name: "Unused apps",
        explain: "Large apps that have not been opened for half a year.",
        why: "They take space, and some keep updaters running.",
        fix: "",
        source: "https://support.microsoft.com/windows/uninstall-or-remove-apps-and-programs-in-windows-4b55f974-2cc6-2d2b-d092-5905080eaf98",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.apps.is_empty() {
        return Finding::skipped(i, "The list of installed apps could not be read.");
    }
    // Only apps Windows has seen being opened: for the rest "never used" would be a guess.
    let old = |a: &&InstalledApp| a.size > 500 * MB && a.last_used.is_some_and(|t| s.taken - t > 180 * 86_400);
    let mut v: Vec<_> = s.apps.iter().filter(old).collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.size));
    if v.is_empty() {
        return Finding::fine(i, "No large unused apps");
    }
    let total: u64 = v.iter().map(|a| a.size).sum();
    let mut f = Finding::new(i, Severity::Info, format!("{} not opened for 6 months", count(v.len() as u64, "large app")))
        .impact(size(total))
        .guided(
            &["Press o to open Windows' list of installed apps.", "Uninstall what you no longer need."],
            "Triage never uninstalls anything itself.",
            Some("ms-settings:appsfeatures"),
        );
    for a in v.iter().take(8) {
        f = f.ev(a.name.clone(), format!("{}, {}", size(a.size), ago(a.last_used.unwrap_or(0), s.taken)));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn old_and_large() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("unused_apps", &s)[0].severity, Severity::Fine);
        s.apps[0].size = 2 * GB;
        s.apps[0].last_used = Some(s.taken - 300 * 86_400);
        assert_eq!(sample::run("unused_apps", &s)[0].severity, Severity::Info);
        s.apps[0].last_used = None;
        assert_eq!(sample::run("unused_apps", &s)[0].severity, Severity::Fine);
    }
}
