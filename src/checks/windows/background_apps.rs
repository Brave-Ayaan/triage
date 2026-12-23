//! Background apps.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "background_apps",
        area: Area::Windows,
        name: "Background apps",
        explain: "Whether apps from the Store may run while you are not using them.",
        why: "Each one takes a little memory and battery.",
        fix: "One click, optional (Windows 10). On Windows 11 it is set per app, so it is guided.",
        source: "https://support.microsoft.com/windows/windows-background-apps-and-your-privacy-83f2de44-d2d9-2b29-4649-2afe0913360a",
    },
    run,
)
.reads(|| vec![setting()]);
inventory::submit!(CheckEntry(&CHECK));

fn setting() -> Setting {
    Setting::user(r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications", "GlobalUserDisabled")
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.pc.build == 0 {
        return Finding::skipped(i, "The Windows version could not be read.");
    }
    if s.pc.build >= 22_000 {
        return vec![Finding::new(i, Severity::Info, "Background apps are set per app").impact("small, mostly battery").guided(
            &[
                "Press o to open Windows' list of installed apps.",
                "Choose the three dots, Advanced options.",
                "Set \"Let this app run in the background\" to Never.",
            ],
            "",
            Some("ms-settings:appsfeatures"),
        )];
    }
    let off = s.num(&setting(), 0) == Some(1);
    let word = |b| if b { "off" } else { "on" };
    let change = Change {
        label: "Background apps".into(),
        setting: setting(),
        new: Value::Dword(!off as u32),
        new_text: word(!off).into(),
        old_text: word(off).into(),
    };
    let sev = if off { Severity::Fine } else { Severity::Info };
    vec![
        Finding::new(i, sev, format!("Background apps are {}", word(off)))
            .impact("small, mostly battery")
            .toggle(change, "Turning them off can delay notifications from Store apps."),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn windows_10_and_11() {
        let mut s = sample::healthy();
        assert!(matches!(sample::run("background_apps", &s)[0].fix, Fix::Guided { .. }));
        s.pc.build = 19045;
        assert!(matches!(sample::run("background_apps", &s)[0].fix, Fix::OneClick { .. }));
    }
}
