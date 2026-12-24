//! Connection delay.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "latency",
        area: Area::Network,
        name: "Connection delay",
        explain: "How long a round trip to a well-known server takes, and how steady it is.",
        why: "High or jumpy delay is what makes calls and games lag, even on a fast line.",
        fix: "Guided: how to tell whether it is the Wi-Fi, the router or the provider.",
        source: "https://www.itu.int/rec/T-REC-G.114",
    },
    run,
)
.online();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(o) = &s.online else { return vec![] };
    let Some(ms) = o.latency_ms else {
        return Finding::skipped(i, "The test server did not answer. Check the internet connection.");
    };
    let bad = ms > 100.0 || o.jitter_ms > 30.0 || o.lost * 10 > o.sent;
    let f = Finding::new(i, if bad { Severity::Warn } else { Severity::Fine }, format!("Connection delay is {ms:.0} ms"))
        .ev("typical delay", format!("{ms:.0} ms"))
        .ev("jumps by", format!("{:.0} ms", o.jitter_ms))
        .ev("lost", format!("{} of {}", o.lost, o.sent));
    if !bad {
        return vec![f];
    }
    vec![f.impact("lag in calls and games (measured)").guided(
        &[
            "Test again next to the router, or with a cable.",
            "Better there? It is the Wi-Fi. Still bad? Restart the router.",
            "Still bad with a cable: ask your internet provider.",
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
    fn delay_jitter_loss() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("latency", &s)[0].severity, Severity::Fine);
        s.online.as_mut().unwrap().jitter_ms = 50.0;
        assert_eq!(sample::run("latency", &s)[0].severity, Severity::Warn);
        s.online.as_mut().unwrap().latency_ms = None;
        assert_eq!(sample::run("latency", &s)[0].severity, Severity::Skipped);
    }
}
