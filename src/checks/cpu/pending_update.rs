//! Pending restart.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "pending_update",
        area: Area::Cpu,
        name: "Pending restart",
        explain: "Whether Windows waits for a restart to finish installing.",
        why: "Until then the update is not active, and Windows cannot install some others. Over long uptimes small memory leaks add up.",
        fix: "Guided: restart the PC.",
        source: "https://learn.microsoft.com/windows/deployment/update/how-windows-update-works",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let days = s.pc.uptime_s / 86_400;
    let up = crate::core::fmt::span(s.pc.uptime_s);
    let steps = ["Save your work.", "Choose Restart, not Shut down: with Fast Startup only a restart is a full one."];
    if s.pending_reboot {
        return vec![
            Finding::new(i, Severity::Warn, "Windows is waiting for a restart")
                .impact("the update is not active yet")
                .what("Windows needs a restart to finish installing something, usually an update.")
                .ev("running for", up)
                .guided(&steps, "", Some("ms-settings:windowsupdate")),
        ];
    }
    if days >= 14 {
        return vec![
            Finding::new(i, Severity::Info, format!("Not restarted for {days} days"))
                .impact("a restart often helps")
                .ev("running for", up)
                .guided(&steps, "", None),
        ];
    }
    Finding::fine(i, format!("No restart needed (up {up})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn reboot_and_uptime() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("pending_update", &s)[0].severity, Severity::Fine);
        s.pc.uptime_s = 20 * 86_400;
        assert_eq!(sample::run("pending_update", &s)[0].severity, Severity::Info);
        s.pending_reboot = true;
        assert_eq!(sample::run("pending_update", &s)[0].severity, Severity::Warn);
    }
}
