//! Memory growth.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "growth",
        area: Area::Memory,
        name: "Memory growth",
        explain: "Programs whose memory kept growing during the watch.",
        why: "A program that never gives memory back (a leak) fills it up over hours, until everything slows down.",
        fix: "",
        source: "https://learn.microsoft.com/windows/win32/win7appqual/preventing-memory-leaks-in-windows-applications",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// Growing means: at least 200 MB and 20% more at the end, and rising in most seconds.
fn leaking(m: &[u64]) -> bool {
    let (Some(a), Some(b)) = (m.first(), m.last()) else { return false };
    let ups = m.windows(2).filter(|w| w[1] > w[0]).count();
    m.len() >= 20 && *b > a + 200 * MB && *b > a + a / 5 && ups * 10 >= (m.len() - 1) * 7
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let bad: Vec<_> = w.apps.iter().filter(|a| leaking(&a.mem)).collect();
    let Some(a) = bad.first() else { return Finding::fine(i, "No leaks during the watch") };
    let (from, to) = (a.mem[0], a.mem[a.mem.len() - 1]);
    vec![
        Finding::new(i, Severity::Warn, format!("{} keeps taking more memory", a.name))
            .impact(format!("+{} in {} seconds (measured)", size(to - from), w.seconds))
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
        let jump: Vec<u64> = (0..60).map(|i| if i < 30 { GB } else { 2 * GB }).collect();
        assert!(!leaking(&jump), "one jump is not a leak");
    }
}
