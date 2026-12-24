//! Efficiency mode.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "efficiency_mode",
        area: Area::Cpu,
        name: "Efficiency mode",
        explain: "Programs Windows runs in efficiency mode (slower, on the small cores).",
        why: "It saves power for background work, but makes a program you care about slow.",
        fix: "One click: tells Windows never to slow this program down to save power (powercfg /powerthrottling). Undo gives the \
              choice back to Windows. It does not help when the program asked for efficiency mode itself, or Task Manager set \
              it. When the program is still slow afterwards, the steps for that follow.",
        source: "https://learn.microsoft.com/windows/win32/procthread/quality-of-service",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// The fix for a program Windows slows down: an exemption, where Windows takes one.
pub fn full_speed(f: Finding, s: &Snapshot, a: &AppWatch, optional: bool) -> Finding {
    let setting = Setting::FullSpeed { exe: a.path.clone() };
    if !crate::core::elevate::allowed(&setting, &Value::Dword(1)) || s.get(&setting) == Some(&Value::Dword(1)) {
        let steps: &[&str] = if s.pc.build >= 22_000 {
            &["Open Task Manager and find the program under Details.", "Right-click it and untick Efficiency mode."]
        } else {
            &[
                "Close the program and start it again.",
                "Windows 10 has no switch for this. Look for an energy saving option in the program.",
            ]
        };
        return f.guided(steps, "", None);
    }
    let change = Change {
        label: format!("Power throttling of {}", a.name),
        setting,
        new: Value::Dword(1),
        new_text: "never slowed down".into(),
        old_text: "Windows decides".into(),
    };
    let note = "Uses more battery while this program works. It counts from the program's next start, and does not help when the \
                program chose efficiency mode itself.";
    if optional { f.toggle(change, note) } else { f.one_click(vec![change], note) }
}

fn run(i: &Info, s: &Snapshot, cfg: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let eco: Vec<_> = w.apps.iter().filter(|a| a.eco).collect();
    let is_game = |a: &&&AppWatch| cfg.games.list.iter().any(|g| same_exe(&a.path, g));
    if let Some(g) = eco.iter().find(is_game) {
        return vec![
            full_speed(Finding::new(i, Severity::Warn, format!("{} runs in efficiency mode", g.name)), s, g, false)
                .impact("noticeably slower (estimate)")
                .what("A program on your games list is slowed down to save power.")
                .ev("program", g.path.clone()),
        ];
    }
    // The program somebody is working in should not be held back either.
    if let Some(a) = eco.iter().find(|a| a.focused) {
        return vec![
            full_speed(Finding::new(i, Severity::Info, format!("{} runs in efficiency mode while you use it", a.name)), s, a, true)
                .impact("may feel slower")
                .what("The program was in front during the watch, but runs slowed down to save power.")
                .ev("program", a.path.clone()),
        ];
    }
    if eco.is_empty() {
        return Finding::fine(i, "No app is slowed down to save power");
    }
    let mut f = Finding::new(i, Severity::Fine, format!("{} in efficiency mode", count(eco.len() as u64, "app")));
    for a in eco.iter().take(6) {
        f = f.ev(a.name.clone(), "efficiency mode");
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn games_and_the_program_in_front_matter() {
        let mut s = sample::healthy();
        let a = &mut s.watch.as_mut().unwrap().apps[0];
        (a.eco, a.focused) = (true, false);
        assert_eq!(sample::run("efficiency_mode", &s)[0].severity, Severity::Fine);
        s.watch.as_mut().unwrap().apps[0].focused = true;
        assert_eq!(sample::run("efficiency_mode", &s)[0].severity, Severity::Info);
        let mut cfg = Config::default();
        cfg.games.list = vec!["BROWSER".into()];
        let f = &CHECK.run(&s, &cfg)[0];
        assert!(f.severity == Severity::Warn && matches!(f.fix, Fix::OneClick { .. }));
        // Already exempt, and still slow: the program does it itself.
        let exe = s.watch.as_ref().unwrap().apps[0].path.clone();
        s.settings.push((Setting::FullSpeed { exe }, Value::Dword(1)));
        assert!(matches!(CHECK.run(&s, &cfg)[0].fix, Fix::Guided { .. }));
        // Windows' own programs take no exemption.
        s.watch.as_mut().unwrap().apps[0].path = crate::win::shell::system_exe("browser.exe").to_string_lossy().into();
        assert!(matches!(CHECK.run(&s, &cfg)[0].fix, Fix::Guided { .. }));
    }
}
