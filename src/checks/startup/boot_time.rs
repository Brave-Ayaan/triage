//! Boot time.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "boot_time",
        area: Area::Startup,
        name: "Boot time",
        explain: "How long the last start took, from Windows' own boot log.",
        why: "Startup programs and slow drivers add up to the time you wait for a usable desktop.",
        fix: "",
        source: "https://learn.microsoft.com/windows-hardware/test/wpt/boot-and-shutdown-scenario",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let b = match &s.boot {
        Reading::Ok(b) => b,
        Reading::NeedsAdmin => return Finding::admin(i),
        Reading::Unavailable => return Finding::skipped(i, "Windows has not recorded a start yet."),
    };
    let t = b.total();
    let sev = match t {
        t if t > 90.0 => Severity::Problem,
        t if t > 45.0 => Severity::Warn,
        _ => Severity::Fine,
    };
    let mut f = Finding::new(i, sev, format!("Boot takes {} s", dec(t as f64, 1)));
    for (n, v) in &b.phases {
        f = f.ev(n.clone(), format!("{} s", dec(*v as f64, 1)));
    }
    if sev == Severity::Fine {
        return vec![f];
    }
    vec![f.impact("time you wait at every start (measured)").guided(
        &[
            "Press 4 for the Startup tab.",
            "Turn off the items with the longest bars that you do not need.",
            "Restart twice and scan again: the first start after a change is slower.",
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
    fn needs_admin_then_levels() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("boot_time", &s)[0].title, "Boot takes 14.2 s");
        let Reading::Ok(b) = &mut s.boot else { panic!() };
        b.phases[3].1 = 60.0;
        assert_eq!(sample::run("boot_time", &s)[0].severity, Severity::Warn);
        s.boot = Reading::NeedsAdmin;
        assert!(sample::run("boot_time", &s)[0].needs_admin);
    }
}
