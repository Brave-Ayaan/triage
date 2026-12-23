//! Wi-Fi signal.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "wifi_signal",
        area: Area::Network,
        name: "Wi-Fi signal",
        explain: "How strong the Wi-Fi signal is where the PC stands.",
        why: "A weak signal means slower transfers and drop-outs in calls and games.",
        fix: "",
        source: "https://support.microsoft.com/windows/wi-fi-problems-and-your-home-layout-e1ed42e7-a3c5-d1be-2abb-e8fad00ad32a",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.wifi else { return no_wifi(i, s) };
    let (sev, word) = match w.dbm {
        d if d < -80 => (Severity::Problem, "very weak"),
        d if d < -70 => (Severity::Warn, "weak"),
        d if d < -60 => (Severity::Fine, "good"),
        _ => (Severity::Fine, "strong"),
    };
    let f = Finding::new(i, sev, format!("Wi-Fi signal is {word} ({} dBm)", w.dbm))
        .ev("signal", format!("{} dBm", w.dbm))
        .ev("link speed", format!("{} Mbit/s", w.link_mbps))
        .meter("signal", (w.dbm + 95) as f32 / 50.0, word);
    if sev == Severity::Fine {
        return vec![f];
    }
    vec![f.impact("slower, may drop out").guided(
        &[
            "Move closer to the router, or move the router out in the open.",
            "Use a network cable for a PC that never moves.",
            "For far rooms, a mesh system helps more than a repeater.",
        ],
        "",
        None,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn levels() {
        let mut s = sample::healthy();
        for (dbm, sev) in [(-52, Severity::Fine), (-75, Severity::Warn), (-88, Severity::Problem)] {
            s.wifi.as_mut().unwrap().dbm = dbm;
            assert_eq!(sample::run("wifi_signal", &s)[0].severity, sev);
        }
    }
}
