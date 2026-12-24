//! Memory growth.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "growth",
        area: Area::Memory,
        name: "Memory growth",
        explain: "Programs whose memory kept growing during the watch.",
        why: "A program that never gives memory back (a leak) fills it up over hours, until everything slows down.",
        fix: "Guided: restart the program and look for an update.",
        source: "https://learn.microsoft.com/windows/win32/win7appqual/preventing-memory-leaks-in-windows-applications",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// A watch of fewer seconds cannot tell growing from starting.
const SHORTEST: usize = 20;

/// Growing means: at least 200 MB and 20% more at the end, and rising in most seconds.
fn leaking(m: &[u64]) -> bool {
    // Zeros mean it was not running: before it started, or after it closed.
    let m = running(m);
    let (Some(a), Some(b)) = (m.first(), m.last()) else { return false };
    let ups = m.windows(2).filter(|w| w[1] > w[0]).count();
    m.len() >= SHORTEST && *b > a + 200 * MB && *b > a + a / 5 && ups * 10 >= (m.len() - 1) * 7
}

fn running(m: &[u64]) -> &[u64] {
    if m.last() == Some(&0) { &[] } else { &m[m.iter().take_while(|x| **x == 0).count()..] }
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    if (w.seconds as usize) < SHORTEST {
        return Finding::skipped(i, "The watch was too short to tell. It needs at least 20 seconds (scan, watch_seconds in the settings).");
    }
    let own = |a: &&AppWatch| !crate::core::sampler::part_of_windows(&a.name);
    let bad: Vec<_> = w.apps.iter().filter(own).filter(|a| leaking(&a.mem)).collect();
    let Some(a) = bad.first() else { return Finding::fine(i, "No leaks during the watch") };
    let m = running(&a.mem);
    let (from, to) = (m[0], m[m.len() - 1]);
    vec![
        Finding::new(i, Severity::Warn, format!("{} keeps taking more memory", a.name))
            .impact(format!("+{} in {} seconds (measured)", size(to - from), m.len()))
            .what("Its memory grew almost every second of the watch. That can be a leak, or just heavy work in progress.")
            .ev("at the start", size(from))
            .ev("at the end", size(to))
            .guided(&["Scan again while the program is idle.", "Still growing? Restart it and look for an update."], "", None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn steady_growth_only() {
        assert_eq!(sample::run("growth", &sample::healthy())[0].severity, Severity::Fine);
        assert!(sample::run("growth", &sample::troubled())[0].title.contains("Leaky"));
        let mut s = sample::troubled();
        s.watch.as_mut().unwrap().seconds = 5;
        assert_eq!(sample::run("growth", &s)[0].severity, Severity::Skipped);
        let jump: Vec<u64> = (0..60).map(|i| if i < 30 { GB } else { 2 * GB }).collect();
        assert!(!leaking(&jump), "one jump is not a leak");
        let up = |i: u64| GB + i * 20 * MB;
        let late: Vec<u64> = (0..60).map(|i| if i < 50 { 0 } else { up(i) }).collect();
        assert!(!leaking(&late), "starting is not growing");
        let closed: Vec<u64> = (0..60).map(|i| if i < 50 { up(i) } else { 0 }).collect();
        assert!(!leaking(&closed));
    }
}
