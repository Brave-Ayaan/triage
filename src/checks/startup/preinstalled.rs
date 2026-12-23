//! Preinstalled apps.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "preinstalled",
        area: Area::Startup,
        name: "Preinstalled apps",
        explain: "Trials and extras that came with the PC.",
        why: "Many start with Windows and show ads for paid versions.",
        fix: "",
        source: "https://support.microsoft.com/windows/uninstall-or-remove-apps-and-programs-in-windows-4b55f974-2cc6-2d2b-d092-5905080eaf98",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

/// Beginnings of the names of well-known trials and maker extras.
const KNOWN: [&str; 26] = [
    "mcafee",
    "norton",
    "wildtangent",
    "expressvpn",
    "dropbox promotion",
    "booking.com",
    "keeper password",
    "hp wolf security",
    "hp jumpstart",
    "hp documentation",
    "hp sure",
    "hp connection optimizer",
    "hp audio switch",
    "dell supportassist",
    "dell digital delivery",
    "dell customer connect",
    "dell optimizer",
    "partnerpromo",
    "lenovo now",
    "lenovo welcome",
    "acer jumpstart",
    "acer collection",
    "asus giftbox",
    "asus hello",
    "myasus splendid",
    "candy crush",
];

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let found: Vec<_> = s.apps.iter().filter(|a| KNOWN.iter().any(|k| a.name.to_lowercase().starts_with(k))).collect();
    if found.is_empty() {
        return if s.apps.is_empty() {
            Finding::skipped(i, "The list of installed apps could not be read.")
        } else {
            Finding::fine(i, "No known preinstalled extras")
        };
    }
    let mut f = Finding::new(i, Severity::Info, format!("{} came with the PC", count(found.len() as u64, "extra app")))
        .impact("remove the ones you do not use")
        .guided(
            &["Press o to open Windows' list of installed apps.", "Find the app and choose Uninstall."],
            "Triage never uninstalls anything itself.",
            Some("ms-settings:appsfeatures"),
        );
    for a in found.iter().take(8) {
        f = f.ev(a.name.clone(), if a.size > 0 { size(a.size) } else { a.publisher.clone() });
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn known_names() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("preinstalled", &s)[0].severity, Severity::Fine);
        s.apps.push(InstalledApp { name: "McAfee LiveSafe".into(), ..Default::default() });
        assert_eq!(sample::run("preinstalled", &s)[0].severity, Severity::Info);
    }
}
