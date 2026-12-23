//! Wi-Fi band.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "wifi_band",
        area: Area::Network,
        name: "Wi-Fi band",
        explain: "Whether Wi-Fi uses the fast 5 or 6 GHz band.",
        why: "The 2.4 GHz band is slower and shared with neighbours, Bluetooth and microwave ovens.",
        fix: "",
        source: "https://support.microsoft.com/windows/wi-fi-problems-and-your-home-layout-e1ed42e7-a3c5-d1be-2abb-e8fad00ad32a",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.wifi else { return no_wifi(i, s) };
    if w.band_ghz == 0.0 {
        return Finding::skipped(i, "Windows hides the Wi-Fi band while location access is off.");
    }
    let band = |g: f32| if g < 3.0 { "2.4 GHz".to_string() } else { format!("{g:.0} GHz") };
    let better = w.other_bands.iter().filter(|(g, dbm)| *g > 3.0 && *dbm > -72).max_by(|a, b| a.1.cmp(&b.1));
    let f = |sev, t: String| {
        Finding::new(i, sev, t).ev("band", band(w.band_ghz)).ev("standard", w.standard.clone()).ev("signal", format!("{} dBm", w.dbm))
    };
    let Some((g, dbm)) = better.filter(|_| w.band_ghz < 3.0) else {
        return vec![f(Severity::Fine, format!("{} on {}", w.standard, band(w.band_ghz)))];
    };
    vec![
        f(Severity::Warn, format!("Wi-Fi uses 2.4 GHz although {} is in range", band(*g)))
            .impact("often 3-10x slower downloads (estimate)")
            .what("Your network also sends on a faster band, and its signal is strong enough here.")
            .ev(format!("{} signal", band(*g)), format!("{dbm} dBm"))
            .guided(
                &[
                    "Turn Wi-Fi off and on again: Windows often picks the better band.",
                    "Device Manager, your Wi-Fi adapter, Advanced: set the preferred band to 5 or 6 GHz.",
                    "Or give the 5 GHz network its own name in the router and connect to that.",
                ],
                "",
                Some("ms-settings:network-wifi"),
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_when_a_better_band_is_strong() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("wifi_band", &s)[0].title, "Wi-Fi 6 on 5 GHz");
        s.wifi = sample::troubled().wifi;
        assert_eq!(sample::run("wifi_band", &s)[0].severity, Severity::Warn);
        s.wifi.as_mut().unwrap().other_bands[0].1 = -85;
        assert_eq!(sample::run("wifi_band", &s)[0].severity, Severity::Fine);
        s.wifi = None;
        assert!(sample::run("wifi_band", &s)[0].what.contains("location"));
    }
}
