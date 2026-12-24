//! Feedback requests.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "feedback_requests",
        area: Area::Windows,
        name: "Feedback requests",
        explain: "Windows sometimes asks what you think of it.",
        why: "It does not slow the PC down. It is one interruption less.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services",
    },
    run,
)
.reads(settings);
inventory::submit!(CheckEntry(&CHECK));

/// How many questions, and in how much time. Both 0 means never, both missing means Windows decides.
fn settings() -> Vec<Setting> {
    ["NumberOfSIUFInPeriod", "PeriodInNanoSeconds"].map(|n| Setting::user(r"Software\Microsoft\Siuf\Rules", n)).into()
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let now: Vec<_> = settings().into_iter().map(|k| (s.get(&k).cloned(), k)).collect();
    if now.iter().any(|v| v.0.is_none()) {
        return Finding::skipped(i, "Windows did not let Triage read this setting.");
    }
    let off = now.iter().all(|v| v.0 == Some(Value::Dword(0)));
    let word = |off: bool| if off { "never" } else { "Windows decides" };
    let new = if off { Value::Absent } else { Value::Dword(0) };
    let changes = now
        .into_iter()
        .filter(|v| v.0.as_ref() != Some(&new))
        .map(|(_, setting)| Change {
            label: i.name.into(),
            setting,
            new: new.clone(),
            new_text: word(!off).into(),
            old_text: word(off).into(),
        })
        .collect();
    let severity = if off { Severity::Fine } else { Severity::Info };
    let mut f = Finding::new(i, severity, format!("{}: {}", i.name, word(off))).ev("now", word(off));
    f.fix = Fix::OneClick { changes, note: "You can still send feedback yourself in the Feedback Hub.".into(), optional: true };
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn switches_both_ways() {
        let mut s = sample::healthy();
        for (value, new) in [(Value::Dword(0), Value::Absent), (Value::Absent, Value::Dword(0))] {
            for set in settings() {
                s.settings.retain(|(k, _)| *k != set);
                s.settings.push((set, value.clone()));
            }
            let f = &sample::run("feedback_requests", &s)[0];
            assert_eq!(f.severity == Severity::Fine, value == Value::Dword(0));
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert!(changes.len() == 2 && changes.iter().all(|c| c.new == new));
        }
    }
}
