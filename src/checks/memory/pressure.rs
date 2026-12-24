//! Memory pressure.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "pressure",
        area: Area::Memory,
        name: "Memory pressure",
        explain: "Whether programs ask for more memory than the PC has.",
        why: "When memory runs out, Windows moves data to the drive and back, which is hundreds of times slower.",
        fix: "Guided: close what is not needed, or add memory.",
        source: "https://learn.microsoft.com/troubleshoot/windows-client/performance/introduction-to-the-page-file",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let r = &s.ram;
    if r.commit_limit == 0 {
        return Finding::skipped(i, "Windows did not report memory use.");
    }
    let share = r.commit as f32 / r.commit_limit as f32;
    let paging = s.watch.as_ref().map_or(0.0, |w| w.avg(|x| x.pages_in));
    // Reading files counts as paging too, so it only means something when memory is nearly full.
    let used_now = s.watch.as_ref().map_or(r.used, |w| w.avg(|x| x.mem_used as f32) as u64);
    let free = r.total.saturating_sub(used_now);
    let short = paging > 1000.0 && free < r.total / 10;
    let (used, limit) = (size(r.commit), size(r.commit_limit));
    let squeezed = s.watch.as_ref().and_then(|w| w.samples.last()).map_or(0, |x| x.compressed);
    let sev = if share > 0.9 {
        Severity::Problem
    } else if share > 0.8 {
        Severity::Warn
    } else if short {
        return vec![
            Finding::new(i, Severity::Warn, "Memory was full during the watch")
                .impact(format!("{paging:.0} pages a second came back from the drive (measured)"))
                .what("Almost no memory was free, so Windows kept moving data to the drive and back.")
                .ev("free on average", format!("{} of {}", size(free), size(r.total)))
                .ev("promised to programs", format!("{used} of {limit}"))
                .guided(&["Close programs and browser tabs you do not need.", "Happens often? More RAM is the real fix."], "", None),
        ];
    } else {
        return vec![
            Finding::new(i, Severity::Fine, "No memory pressure")
                .ev("promised to programs", format!("{used} of {limit}"))
                .ev("in use", format!("{} of {}", size(r.used), size(r.total)))
                .ev("read back from the drive", format!("{paging:.0} pages/s"))
                .ev("compressed by Windows", if squeezed > 0 { size(squeezed) } else { "nothing seen".into() }),
        ];
    };
    vec![
        Finding::new(i, sev, "Memory is running out")
            .impact("everything slows down when it is full")
            .what("Programs have asked for almost all the memory Windows can give.")
            .ev("promised to programs", format!("{used} of {limit}"))
            .ev("read back from the drive", format!("{paging:.0} pages/s"))
            .meter("memory", share, format!("{:.0}% of the limit", share * 100.0))
            .guided(
                &[
                    "Close programs and browser tabs you do not need.",
                    "Happens often? More RAM is the real fix.",
                    "Do not turn the page file off: it is the safety net.",
                ],
                "",
                None,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn commit_and_paging() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("pressure", &s)[0].severity, Severity::Fine);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.pages_in = 5000.0);
        assert_eq!(sample::run("pressure", &s)[0].severity, Severity::Fine, "reading files is not pressure");
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.mem_used = 31 * GB);
        assert_eq!(sample::run("pressure", &s)[0].severity, Severity::Warn);
        s.ram.commit = 47 * GB;
        assert_eq!(sample::run("pressure", &s)[0].severity, Severity::Problem);
    }
}
