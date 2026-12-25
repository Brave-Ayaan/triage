//! Apps that used the most battery.

use crate::core::prelude::*;
use crate::core::sleep::DAY;

static CHECK: Simple = Simple::new(
    Info {
        id: "battery_apps",
        area: Area::Sleep,
        name: "What used the battery",
        explain: "How much of a full charge each app used in the last 24 hours, from the energy log Windows keeps. Windows estimates \
                  these numbers.",
        why: "One busy app can cost hours of battery life, even while you do not look at it.",
        fix: "Guided: close the app, or keep it from running in the background.",
        source: "https://devblogs.microsoft.com/sustainable-software/measuring-your-application-power-and-carbon-impact-part-1/",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(d) = s.sleep.as_ref().filter(|d| d.battery.is_some()) else {
        return Finding::skipped(i, "This PC has no battery.");
    };
    let Some(l) = &d.locked else { return Finding::admin(i) };
    if let Some(e) = l.gaps.iter().find(|g| l.uses.is_empty() && g.starts_with("Energy by app")) {
        return Finding::skipped(i, format!("Windows did not give its energy log. {e}."));
    }
    let list = d.uses(d.taken - DAY, d.taken);
    if !list.is_empty() && d.percent(1.0).is_none() {
        return Finding::skipped(i, "This battery does not say how much energy it holds, so there are no shares.");
    }
    let part = |mwh: f32| d.percent(mwh).map_or("n/a".into(), |p| format!("{}% of a full charge", dec(p as f64, 1)));
    let top = list.first().and_then(|t| Some((t, d.percent(t.1)?)));
    let Some(((name, _), p)) = top.filter(|t| t.1 >= 5.0) else {
        return Finding::fine(i, "No app used much battery in the last 24 hours");
    };
    let mut f = Finding::new(i, Severity::Info, format!("{name} used {p:.0}% of a full charge in the last 24 hours"));
    for (name, mwh) in list.iter().take(5) {
        f = f.ev(name, part(*mwh));
    }
    vec![f.what(format!("{} This is an estimate by Windows.", i.explain)).guided(
        &[
            "Close it on battery when you do not need it.",
            "Open the battery page of Settings, choose the app, and limit its background activity.",
        ],
        "",
        Some("ms-settings:batterysaver-usagedetails"),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn names_the_biggest() {
        let mut s = sample::typical();
        let f = &sample::run("battery_apps", &s)[0];
        assert!(f.severity == Severity::Info && f.title.starts_with("Chat used 18%"), "{}", f.title);
        s.sleep.as_mut().unwrap().locked.as_mut().unwrap().uses.clear();
        assert_eq!(sample::run("battery_apps", &s)[0].severity, Severity::Fine);
        s.sleep.as_mut().unwrap().locked = None;
        assert!(sample::run("battery_apps", &s)[0].needs_admin);
        s.sleep.as_mut().unwrap().battery = None;
        assert_eq!(sample::run("battery_apps", &s)[0].severity, Severity::Skipped);
    }
}
