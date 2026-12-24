//! Full graphics memory.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "vram_pressure",
        area: Area::Gpu,
        name: "Graphics memory",
        explain: "Whether the memory of the graphics card was full, so programs had to use the PC's slower memory instead.",
        why: "What does not fit travels over the PCI Express link again and again. That is a common cause of stutter.",
        fix: "Guided: lower texture settings, or close what else uses the card.",
        source: "https://learn.microsoft.com/windows/win32/direct3d12/residency",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// Borrowing less than this is normal: drivers keep small things in the PC's memory on purpose.
pub const SPILL: u64 = 300 * MB;

/// Whether a card is full and borrows from the PC.
pub fn spills(own: u64, shared: u64, total: u64) -> bool {
    total >= GB && own as f64 >= total as f64 * 0.92 && shared >= SPILL
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let Some(g) = s.dedicated_gpu().filter(|g| g.vram >= GB) else {
        return Finding::skipped(i, "The graphics chip has no memory of its own. It always uses the PC's memory.");
    };
    let used = w.samples.iter().map(|x| x.vram_used).max().unwrap_or(0);
    let shared = w.samples.iter().map(|x| x.vram_shared).max().unwrap_or(0);
    let full: Vec<usize> = w.samples.iter().enumerate().filter(|(_, x)| spills(x.vram_used, x.vram_shared, g.vram)).map(|x| x.0).collect();
    let base = |sev, t: &str| {
        Finding::new(i, sev, t)
            .ev("most in use", format!("{} of {}", size(used), size(g.vram)))
            .ev("most borrowed from the PC", size(shared))
            .meter("vram", used as f32 / g.vram as f32, format!("{} of {}", size(used), size(g.vram)))
    };
    if full.len() < 3 {
        return vec![base(Severity::Fine, "The graphics memory was large enough")];
    }
    let mut apps: Vec<_> = w.apps.iter().filter(|a| a.vram.0 + a.vram.1 > 0).collect();
    apps.sort_by_key(|a| std::cmp::Reverse((a.vram.1, a.vram.0)));
    let name = apps.first().map_or("a program", |a| a.name.as_str());
    let spilled = full.iter().map(|n| w.samples[*n].vram_shared).max().unwrap_or(0);
    let mut f = base(Severity::Warn, &format!("{name} filled the graphics memory"))
        .impact(format!("{} went to the PC's slower memory (measured)", size(spilled)))
        .what("The card's own memory was full, so programs used the PC's memory for the rest. That often causes stutter.")
        .ev("when", format!("{} of {} s, first in second {}", full.len(), w.samples.len(), full[0] + 1));
    for a in apps.iter().take(4) {
        f = f.ev(a.name.clone(), format!("{} on the card, {} borrowed", size(a.vram.0), size(a.vram.1)));
    }
    vec![f.guided(
        &[
            "Lower the texture quality or the resolution in the program at the top of the list.",
            "Close browsers, video players and launchers first: they keep memory on the card as well.",
            "Scan again with the program running to see whether it fits now.",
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
    fn full_and_borrowing() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("vram_pressure", &s)[0].severity, Severity::Fine);
        let total = s.gpus[0].vram;
        let w = s.watch.as_mut().unwrap();
        w.apps[0].vram = (7 * GB, 2 * GB);
        for x in &mut w.samples[20..30] {
            (x.vram_used, x.vram_shared) = (total - 100 * MB, 2 * GB);
        }
        let f = &sample::run("vram_pressure", &s)[0];
        assert!(f.severity == Severity::Warn && f.title.starts_with("Browser"));
        assert!(f.evidence.iter().any(|e| e.1.contains("10 of 60 s, first in second 21")), "{:?}", f.evidence);
        // Full without borrowing is only good use of the card.
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.vram_shared = 100 * MB);
        assert_eq!(sample::run("vram_pressure", &s)[0].severity, Severity::Fine);
        s.gpus.retain(|g| !g.dedicated);
        assert_eq!(sample::run("vram_pressure", &s)[0].severity, Severity::Skipped);
    }
}
