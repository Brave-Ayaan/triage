//! What the processor does for programs nobody opened.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "background_tax",
        area: Area::Cpu,
        name: "Background CPU tax",
        explain: "How much of the processor went to programs that have no window and that you did not start, sorted by what they \
                  are for. The desktop itself, idle time and Triage do not count. The kind comes from the program's name, so it \
                  can be wrong for programs Triage does not know.",
        why: "Many small helpers together cost speed, battery and fan noise, although none of them stands out alone.",
        fix: "Guided: where each kind can be switched off. Security programs are only explained, never changed.",
        source: "https://learn.microsoft.com/windows/win32/perfctrs/about-performance-counters",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// (kind, parts of names). The first match counts, so security comes first.
const KINDS: [(&str, &[&str]); 7] = [
    (
        "security",
        &[
            "defender",
            "windows security",
            "avast",
            "avg",
            "norton",
            "mcafee",
            "kaspersky",
            "bitdefender",
            "eset",
            "malwarebytes",
            "sophos",
            "crowdstrike",
            "avira",
            "f-secure",
            "trend micro",
        ],
    ),
    ("indexing", &["searchindexer", "searchprotocol", "searchfilter", "search indexer", "everything"]),
    ("updates", &["update", "tiworker", "trustedinstaller", "modules installer", "mousocore", "wuauclt", "usoclient", "msiexec"]),
    ("cloud sync", &["onedrive", "dropbox", "googledrive", "google drive", "icloud", "megasync", "nextcloud", "syncthing", "box sync"]),
    ("browser in the background", &["chrome", "msedge", "microsoft edge", "firefox", "brave", "opera", "vivaldi"]),
    (
        "lights, mice and keyboards",
        &[
            "icue",
            "corsair",
            "lghub",
            "logi",
            "razer",
            "synapse",
            "steelseries",
            "signalrgb",
            "openrgb",
            "hyperx",
            "wooting",
            "lightingservice",
        ],
    ),
    (
        "PC maker's tools",
        &[
            "asus",
            "armoury",
            "lenovo",
            "vantage",
            "dell",
            "alienware",
            "hewlett",
            "hp ",
            r"\hp\",
            "acer",
            "msi center",
            "gigabyte",
            "samsung",
            "nvidia",
            "nvcontainer",
            "nvdisplay",
            "amd ",
            "radeon",
            "intel",
        ],
    ),
];

/// Whether a program goes by this name. Some names are also parts of other words, such as "eset" in
/// "reset", "logi" in "technologies" and "intel" in "intellij".
fn named(text: &str, n: &str) -> bool {
    if !["avg", "eset", "opera", "intel", "logi"].contains(&n) {
        return text.contains(n);
    }
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let whole = |i: usize| edge(text[..i].chars().next_back()) && (n == "logi" || edge(text[i + n.len()..].chars().next()));
    text.match_indices(n).any(|(i, _)| whole(i))
}

fn kind(a: &AppWatch) -> &'static str {
    let path = a.path.to_lowercase();
    // The folder says who made it, the user's own folders do not.
    let place = path.strip_prefix(r"c:\program files").unwrap_or(file_name(&path));
    let text = format!("{} {place}", a.name.to_lowercase());
    KINDS.iter().find(|k| k.1.iter().any(|n| named(&text, n))).map_or("other, mostly Windows itself", |k| k.0)
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let tax = w.tax();
    let mut kinds: Vec<(&str, f32, Vec<&AppWatch>)> = Vec::new();
    for a in w.background() {
        let k = kind(a);
        match kinds.iter_mut().find(|x| x.0 == k) {
            Some(x) => {
                x.1 += a.cpu;
                x.2.push(a);
            }
            None => kinds.push((k, a.cpu, vec![a])),
        }
    }
    kinds.sort_by(|a, b| b.1.total_cmp(&a.1));
    let title = if tax < 0.95 {
        "Your PC spends less than 1% of its CPU on things you didn't open".to_string()
    } else {
        format!("Your PC spends {tax:.0}% of its CPU on things you didn't open")
    };
    // Single heavy programs have their own check, so this one never costs points twice.
    let sev = if tax >= 5.0 { Severity::Info } else { Severity::Fine };
    let mut f = Finding::new(i, sev, title).meter("tax", tax / 100.0, format!("{}% on average", dec(tax as f64, 1)));
    for (k, cpu, apps) in kinds.iter().filter(|k| k.1 >= 0.05) {
        let names: Vec<_> = apps.iter().filter(|a| a.cpu >= 0.05).take(3).map(|a| a.name.as_str()).collect();
        f = f.ev(*k, format!("{}%: {}", dec(*cpu as f64, 1), names.join(", ")));
    }
    if sev == Severity::Fine {
        return vec![f];
    }
    let how = |k: &str| match k {
        "security" => "Security: its scans are normal and protect you. Triage never changes security programs.",
        "indexing" => "Indexing: see \"Search indexing\" under Windows settings to index fewer folders.",
        "updates" => "Updates: let them finish. Updaters of single programs can be turned off on the Startup tab.",
        "cloud sync" => "Cloud sync: pause it in its own menu, or turn it off on the Startup tab.",
        "browser in the background" => "Browser: turn off \"continue running background apps\" in its settings, under System.",
        "lights, mice and keyboards" => {
            "Lights, mice and keyboards: most keep their settings without the program. Try it on the Startup tab."
        }
        "PC maker's tools" => "PC maker's tools: turn off the ones you do not use on the Startup tab.",
        _ => "Other: mostly work Windows does for you. If one name stands out, look for it on the Startup tab.",
    };
    let steps: Vec<&str> = kinds.iter().filter(|k| k.1 >= 0.3).take(4).map(|k| how(k.0)).collect();
    vec![f.impact(format!("{}% of the processor (measured)", dec(tax as f64, 1))).guided(
        &steps,
        "The History tab shows this number over time, so you can see whether a change helped.",
        None,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn counts_and_sorts_what_nobody_opened() {
        assert_eq!(sample::run("background_tax", &sample::healthy())[0].severity, Severity::Fine);
        let app = |name: &str, path: &str, cpu| AppWatch { name: name.into(), path: path.into(), cpu, ..Default::default() };
        let mut s = sample::healthy();
        s.watch.as_mut().unwrap().apps = vec![
            AppWatch { yours: true, ..app("build", r"C:\x\build.exe", 40.0) },
            AppWatch { windowed: true, ..app("Chat", r"C:\x\chat.exe", 9.0) },
            app("Desktop Window Manager", "", 3.0),
            app("Microsoft Defender", "", 2.6),
            app("Lights", r"C:\Program Files\Corsair\iCUE5\x.exe", 2.0),
            app("Tool", r"D:\nvidia fan\tool.exe", 1.4),
        ];
        let f = &sample::run("background_tax", &s)[0];
        assert_eq!(f.title, "Your PC spends 6% of its CPU on things you didn't open");
        let kinds: Vec<_> = f.evidence.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(kinds, ["security", "lights, mice and keyboards", "other, mostly Windows itself"]);
        let Fix::Guided { steps, .. } = &f.fix else { panic!() };
        assert!(steps[0].contains("never changes security"));
    }

    #[test]
    fn a_name_inside_another_word_does_not_count() {
        for (text, n, want) in [
            ("dell technologies", "logi", false),
            ("logitech g hub", "logi", true),
            ("intellij idea", "intel", false),
            (r"intel(r) graphics \intel\", "intel", true),
            ("preset manager", "eset", false),
            ("googleupdate", "update", true),
        ] {
            assert_eq!(named(text, n), want, "{text}");
        }
    }
}
