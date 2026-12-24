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
    let secs = |c: f32| format!("{} s", dec(c as f64, 1));
    let heavy = |x: &&&StartupItem| x.cost.is_some_and(|c| c >= 2.0) || x.disk >= 200 * MB || x.delay.is_some_and(|d| d >= 1.0);
    let mut slow: Vec<_> = on.iter().filter(heavy).collect();
    slow.sort_by(|a, b| b.cost.unwrap_or(0.0).total_cmp(&a.cost.unwrap_or(0.0)));
    let mut f = Finding::new(i, Severity::Fine, count(on.len() as u64, "startup app"));
    let mut shown: Vec<_> = on.iter().filter(|x| x.cost.is_some() || x.delay.is_some()).collect();
    shown.sort_by(|a, b| b.cost.unwrap_or(0.0).total_cmp(&a.cost.unwrap_or(0.0)));
    for x in shown.into_iter().take(6) {
        let mut t = format!("{} of processor time", secs(x.cost.unwrap_or(0.0)));
        if x.disk > 0 {
            t += &format!(", {} read or written", size(x.disk));
        }
        if let Some(d) = x.delay {
            t += &format!(", {} slower than usual", secs(d));
        }
        f = f.ev(x.name.clone(), t);
    }
    // One click never touches services, updaters and security programs: they would stop doing their job.
    let changes: Vec<_> = slow
        .iter()
        .filter(|x| !x.service() && !x.updater() && !x.guards())
        .map(|x| Change {
            label: format!("Start {} with Windows", x.name),
            setting: x.setting.clone(),
            new: x.off_value.clone(),
            new_text: "off".into(),
            old_text: "on".into(),
        })
        .collect();
    if changes.is_empty() {
        if on.len() > 12 {
            f.severity = Severity::Info;
            f = f.impact("worth a look on the Startup tab (press 5)");
        }
        return vec![f];
    }
    f.severity = Severity::Warn;
    f.title = format!("{} · {} busy at sign-in", f.title, count(changes.len() as u64, "program"));
    let cpu = slow.iter().filter_map(|x| x.cost).fold(0.0, f32::max);
    f = f.impact(format!("up to {} of processor time each at the last start (measured)", secs(cpu)));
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
        assert_eq!(sample::run("startup_items", &sample::healthy())[0].title, "6 startup apps");
        let mut s = sample::troubled();
        let n = |s: &Snapshot| match &sample::run("startup_items", s)[0].fix {
            Fix::OneClick { changes, optional: true, .. } => changes.len(),
            _ => 0,
        };
        assert_eq!(n(&s), 1);
        // Services and security programs are never part of the one click.
        s.startup.iter_mut().for_each(|x| x.cost = Some(9.0));
        s.startup[1].place = "service".into();
        s.startup[2].command = r"C:\Windows\System32\SecurityHealthSystray.exe".into();
        assert_eq!(n(&s), 3);
        s.startup[2].command = r"C:\Apps\Presets\preset.exe".into();
        assert!(!s.startup[2].guards());
    }
}
