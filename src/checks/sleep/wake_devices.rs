//! Devices that may wake the PC, and those that do it for nothing.

use crate::core::prelude::*;
use crate::core::sleep::{MANY, Sleep};

static CHECK: Simple = Simple::new(
    Info {
        id: "wake_devices",
        area: Area::Sleep,
        name: "Devices that wake the PC",
        explain: "Which devices Windows allows to wake the PC, and how often each did in the last week probably for nothing: the PC \
                  slept again within 10 minutes.",
        why: "A network adapter or a mouse on a shaky table can wake the PC again and again, and every time costs power.",
        fix: "One click: a device that woke the PC for nothing at least 3 times in a week may no longer do that. The timeline (Z) \
              offers the same for every device.",
        source: "https://learn.microsoft.com/windows/win32/api/powrprof/nf-powrprof-devicepowersetdevicestate",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

pub fn change(name: &str) -> Change {
    Change {
        label: format!("Waking by {name}"),
        setting: Setting::WakeDevice { name: name.into() },
        new: Value::Dword(0),
        new_text: "not allowed".into(),
        old_text: "allowed".into(),
    }
}

/// The devices that may wake the PC, and how often each did that for nothing.
pub fn armed(d: &Sleep) -> impl Iterator<Item = (&str, usize)> {
    d.devices.iter().filter(|x| x.1).map(|x| (x.0.as_str(), d.blame(&x.0)))
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(d) = &s.sleep else { return Finding::skipped(i, "Not read yet. A new scan does it.") };
    if d.devices.is_empty() {
        return Finding::skipped(i, "Windows lists no device that can wake this PC.");
    }
    let bad: Vec<_> = armed(d).filter(|x| x.1 >= MANY).collect();
    let n = armed(d).count();
    let (sev, title) = match bad.first() {
        None => (Severity::Fine, format!("{} may wake the PC, none does it for nothing", count(n as u64, "device"))),
        Some((name, n)) if bad.len() == 1 => (Severity::Warn, format!("{name} woke the PC {n} times for nothing")),
        _ => (Severity::Warn, format!("{} wake the PC for nothing", count(bad.len() as u64, "device"))),
    };
    let mut f = Finding::new(i, sev, title);
    for (name, n) in armed(d).take(8) {
        f = f.ev(name, if n > 0 { format!("{} for nothing this week", count(n as u64, "wake-up")) } else { "may wake the PC".into() });
    }
    if bad.is_empty() {
        return vec![f];
    }
    let note = "\"For nothing\" is judged by the PC sleeping again within 10 minutes. The device goes on working. It only no longer ends sleep, so \"wake on LAN\" or a key press on it stops waking the PC. \
                The power button always does.";
    vec![
        f.impact(if d.battery.is_some() { "costs battery while the PC sleeps" } else { "costs power, and can start the fans" })
            .one_click(bad.iter().map(|b| change(b.0)).collect(), note),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_the_one_that_wakes_for_nothing() {
        let f = &sample::run("wake_devices", &sample::healthy())[0];
        assert!(f.severity == Severity::Fine && f.fix == Fix::None);
        let mut s = sample::troubled();
        let f = &sample::run("wake_devices", &s)[0];
        let Fix::OneClick { changes, .. } = &f.fix else { panic!("{f:?}") };
        assert_eq!(
            changes.iter().map(|c| c.setting.clone()).collect::<Vec<_>>(),
            [Setting::WakeDevice { name: "Example Wi-Fi 6E".into() }]
        );
        s.sleep.as_mut().unwrap().devices.clear();
        assert_eq!(sample::run("wake_devices", &s)[0].severity, Severity::Skipped);
    }
}
