//! Link speed.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "link_speed",
        area: Area::Network,
        name: "Link speed",
        explain: "The speed the network adapter agreed on with the router.",
        why: "A damaged or old cable can make a fast adapter fall back to 100 Mbit/s.",
        fix: "Guided: another cable or port.",
        source: "https://learn.microsoft.com/windows/win32/api/netioapi/ns-netioapi-mib_if_row2",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let up: Vec<_> = s.adapters.iter().filter(|a| a.up && a.link_mbps > 0).collect();
    let Some(first) = up.first() else { return Finding::skipped(i, "No network is connected.") };
    if let Some(a) = up.iter().find(|a| !a.wifi && a.link_mbps <= 100) {
        return vec![
            Finding::new(i, Severity::Warn, format!("{} is connected at only {} Mbit/s", a.name, a.link_mbps))
                .impact("a tenth of normal Ethernet, 1000 Mbit/s")
                .what("The cable, the port it goes to, or the adapter itself allows no more. Older and cheap USB adapters stop at 100.")
                .ev("adapter", a.desc.clone())
                .guided(
                    &[
                        "Try another cable (Cat 5e or better).",
                        "Try another port on the router.",
                        "Still 100? Look up the adapter or dock: it may not be able to go faster.",
                    ],
                    "",
                    None,
                ),
        ];
    }
    vec![Finding::new(i, Severity::Fine, format!("{} link at {} Mbit/s", first.name, first.link_mbps)).ev("adapter", first.desc.clone())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn slow_cable() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("link_speed", &s)[0].severity, Severity::Fine);
        (s.adapters[0].wifi, s.adapters[0].link_mbps) = (false, 100);
        assert_eq!(sample::run("link_speed", &s)[0].severity, Severity::Warn);
    }
}
