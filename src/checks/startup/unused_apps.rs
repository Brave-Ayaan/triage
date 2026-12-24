//! Unused apps.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "unused_apps",
        area: Area::Startup,
        name: "Unused apps",
        explain: "Large apps that were not started from the Start menu, the taskbar or the desktop for half a year.",
        why: "They take space, and some keep updaters running.",
        fix: "Guided: opens Windows' list of installed apps. Triage never uninstalls anything itself.",
        source: "https://support.microsoft.com/windows/uninstall-or-remove-apps-and-programs-in-windows-4b55f974-2cc6-2d2b-d092-5905080eaf98",
    },
    run,
)
.reads(|| vec![tracking()]);
inventory::submit!(CheckEntry(&CHECK));

fn tracking() -> Setting {
    Setting::user(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "Start_TrackProgs")
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.apps.is_empty() {
        return Finding::skipped(i, "The list of installed apps could not be read.");
    }
    if s.get(&tracking()).and_then(Value::num) == Some(0) {
        return Finding::skipped(i, "App launch tracking is off, so Windows does not know when an app was last opened.");
    }
    // Only apps Windows has seen being opened: for the rest "never used" would be a guess.
    let old = |a: &&InstalledApp| a.size > 500 * MB && a.last_used.is_some_and(|t| s.taken - t > 180 * 86_400);
    let mut v: Vec<_> = s.apps.iter().filter(old).collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.size));
    if v.is_empty() {
        return Finding::fine(i, "No large unused apps");
    }
    let total: u64 = v.iter().map(|a| a.size).sum();
    let mut f = Finding::new(i, Severity::Info, format!("{} without a start for 6 months", count(v.len() as u64, "large app")))
        .impact(size(total))
        .what("Windows only notes starts from the Start menu, the taskbar and the desktop. An app that another program opens, such as a game in its launcher, can be in this list although you use it.")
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
        s.settings.retain(|(k, _)| *k != tracking());
        s.settings.push((tracking(), Value::Dword(0)));
        assert_eq!(sample::run("unused_apps", &s)[0].severity, Severity::Skipped);
        s.settings.pop();
        s.apps[0].last_used = None;
        assert_eq!(sample::run("unused_apps", &s)[0].severity, Severity::Fine);
    }
}
