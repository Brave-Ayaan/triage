//! Startup programs.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "startup_items",
        area: Area::Startup,
        name: "Startup programs",
        explain: "Programs that start with Windows, and what each one cost at the last start.",
        why: "They compete for the processor and drive just when you want to begin working, and many stay in memory all day.",
        fix: "One click, optional: turns off the slowest ones. Undo turns them on again. Nothing is uninstalled.",
        source: "https://support.microsoft.com/windows/configure-startup-applications-in-windows-115a420a-0bff-4a6f-90e0-1934c844e473",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let on: Vec<_> = s.startup.iter().filter(|x| x.on).collect();
    let cost: f32 = on.iter().filter_map(|x| x.cost).sum();
    let secs = |c: f32| format!("{} s", dec(c as f64, 1));
    let mut slow: Vec<_> = on.iter().filter(|x| x.cost.is_some_and(|c| c >= 2.0)).collect();
    slow.sort_by(|a, b| b.cost.unwrap_or(0.0).total_cmp(&a.cost.unwrap_or(0.0)));
    let title = if cost > 0.0 {
        format!("{}, {} added", count(on.len() as u64, "startup app"), secs(cost))
    } else {
        count(on.len() as u64, "startup app")
    };
    let mut f = Finding::new(i, Severity::Fine, title);
    for x in on.iter().filter(|x| x.cost.is_some()).take(6) {
        f = f.ev(x.name.clone(), secs(x.cost.unwrap_or(0.0)));
    }
    if slow.is_empty() {
        if on.len() > 12 {
            f.severity = Severity::Info;
            f = f.impact("worth a look on the Startup tab (press 4)");
        }
        return vec![f];
    }
    f.severity = Severity::Warn;
    let changes = slow
        .iter()
        .map(|x| Change {
            label: format!("Start {} with Windows", x.name),
            setting: x.setting.clone(),
            new: x.off_value.clone(),
            new_text: "off".into(),
            old_text: "on".into(),
        })
        .collect();
    f = f.impact(format!("{} at every start (measured)", secs(slow.iter().filter_map(|x| x.cost).sum())));
    f = f.one_click(changes, "The programs still work. They only stop starting by themselves.");
    // Whether a program should start by itself is the user's call.
    if let Fix::OneClick { optional, .. } = &mut f.fix {
        *optional = true;
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn slow_items_can_be_switched_off() {
        assert_eq!(sample::run("startup_items", &sample::healthy())[0].title, "6 startup apps, 5.0 s added");
        let f = &sample::run("startup_items", &sample::troubled())[0];
        assert!(matches!(&f.fix, Fix::OneClick { changes, optional: true, .. } if changes.len() == 1));
    }
}
