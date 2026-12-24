//! Fast Startup.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "fast_startup",
        area: Area::Startup,
        name: "Fast Startup",
        explain: "Shut down saves part of Windows to the drive, so the next start is quicker.",
        why: "It helps on hard drives. On SSDs the gain is usually small, and because Windows never fully restarts, it can keep driver problems alive and block dual-boot drives.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://learn.microsoft.com/troubleshoot/windows-client/setup-upgrade-and-drivers/updates-not-install-with-fast-startup",
    },
    settings,
    on: 1,
    off: 0,
    default_on: true,
    needs: Some((
        || Setting::machine(r"SYSTEM\CurrentControlSet\Control\Power", "HibernateEnabled"),
        "Hibernation is off on this PC, and Fast Startup cannot work without it.",
    )),
    quiet_when: true,
    note: "Needs admin. Turn it off if the PC misbehaves after shutting down but is fine after a restart.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::machine(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn switches_both_ways() {
        let mut s = sample::healthy();
        for (value, quiet) in [(1, true), (0, false)] {
            for set in settings() {
                s.settings.retain(|(k, _)| *k != set);
                s.settings.push((set, Value::Dword(value)));
            }
            let f = &sample::run("fast_startup", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
        let hibernate = CHECK.needs.unwrap().0();
        s.settings.retain(|(k, _)| *k != hibernate);
        s.settings.push((hibernate, Value::Dword(0)));
        assert_eq!(sample::run("fast_startup", &s)[0].severity, Severity::Skipped);
    }
}
