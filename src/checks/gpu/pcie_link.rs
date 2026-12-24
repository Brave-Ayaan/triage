//! PCI Express links.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "pcie_link",
        area: Area::Gpu,
        name: "PCI Express link",
        explain: "Whether the graphics card and NVMe drives use the full speed and all lanes of their connection. Only judged while \
                  the device works, because an idle link slows down on purpose. NVIDIA's driver reports the link as it is now. \
                  For NVMe drives Windows gives the link it saw when the drive started, and with several drives none is judged. \
                  Other graphics cards are not judged: many have a bridge of their own that hides the slot.",
        why: "On fewer or slower lanes, new pictures, textures and files take longer to arrive.",
        fix: "Guided: seat the card or drive again, or set the slot in the firmware. On laptops the wiring is fixed.",
        source: "https://learn.microsoft.com/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_pci_express_link_capabilities_register",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

/// Usable speed in GB/s, after what each generation loses for its encoding.
fn speed(generation: u32, lanes: u32) -> f32 {
    let lane = match generation {
        0 => 0.0,
        1 => 0.25,
        2 => 0.5,
        3 => 0.985,
        4 => 1.969,
        5 => 3.938,
        _ => 7.56,
    };
    lane * lanes as f32
}

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    if w.links.is_empty() {
        return Finding::skipped(i, "Windows lists no graphics card or NVMe drive with a PCI Express link.");
    }
    let mut out = Vec::new();
    let mut fine = Vec::new();
    for l in &w.links {
        let now = format!("PCIe {}.0 × {}", l.speed, l.width);
        let max = format!("PCIe {}.0 × {}", l.max_speed, l.max_width);
        let slow = l.speed < l.max_speed || l.width < l.max_width;
        // Laptop makers connect the card with fewer lanes than it could take. Nobody can change that.
        let wired = s.pc.laptop && l.gpu && l.speed >= l.max_speed;
        let hidden = l.gpu && !l.live;
        let state = match (l.loaded, slow) {
            _ if hidden => ", not judged: the card may hide its slot",
            (false, _) if !l.gpu => ", not judged",
            (false, _) => ", idle, so not judged",
            (_, false) => ", full speed",
            (_, true) if wired => ", as the laptop maker wired it",
            _ => ", below its best",
        };
        fine.push((l.name.clone(), format!("{now} of {max}{state}")));
        if !l.loaded || !slow || wired || hidden {
            continue;
        }
        let share = speed(l.speed, l.width) / speed(l.max_speed, l.max_width).max(0.001);
        let what = if l.gpu { "The graphics card" } else { "An NVMe drive" };
        let steps: &[&str] = match (s.pc.laptop, l.gpu) {
            (true, _) => &[
                "Install the PC maker's newest firmware (BIOS).",
                "On battery or in a quiet mode some laptops slow the link down. Scan again plugged in.",
            ],
            (_, true) => &[
                "Turn the PC off, take the card out and seat it firmly in the top slot.",
                "Look in the firmware (BIOS) for the speed of the PCIe slot and choose Auto or the highest one.",
                "Another card or drive may share the lanes. The manual of the mainboard says which.",
            ],
            _ => &[
                "Look in the mainboard's manual which M.2 slot is connected to the processor, and move the drive there.",
                "An older slot can be slower than the drive. Then this is as fast as it gets.",
            ],
        };
        out.push(
            Finding::new(i, Severity::Info, format!("{what} runs at {:.0}% of its link speed", share * 100.0))
                .impact(format!("{now} instead of {max} ({})", if l.live { "read under load" } else { "when the drive started" }))
                .what("The connection is slower than the device allows. The slot or the PC may not offer more.")
                .ev("device", l.name.clone())
                .ev("link", now)
                .ev("best possible", max)
                .meter("link", share, format!("{:.0}% of its best", share * 100.0))
                .guided(steps, "Games lose little from a slower link. Loading large files loses more.", None),
        );
    }
    if out.is_empty() {
        let judged = w.links.iter().any(|l| l.loaded && (l.live || !l.gpu));
        let title = if judged { "Links under load run as they should" } else { "Nothing worked hard enough to judge the links" };
        out.push(Finding::new(i, Severity::Fine, title));
    }
    for (k, v) in fine {
        out[0] = out[0].clone().ev(k, v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn only_judged_under_load() {
        let link = |gpu, speed, width, loaded| PciLink {
            name: if gpu { "Card" } else { "Drive" }.into(),
            gpu,
            speed,
            width,
            max_speed: 4,
            max_width: if gpu { 16 } else { 4 },
            loaded,
            live: gpu,
        };
        let mut s = sample::healthy();
        let mut check = |laptop, links| {
            s.pc.laptop = laptop;
            s.watch.as_mut().unwrap().links = links;
            sample::run("pcie_link", &s)
        };
        assert_eq!(check(false, vec![link(true, 1, 16, false)])[0].severity, Severity::Fine, "idle cards slow down");
        assert_eq!(check(true, vec![link(true, 4, 8, true)])[0].severity, Severity::Fine, "laptop wiring");
        let f = check(false, vec![link(true, 4, 8, true), link(false, 3, 4, true)]);
        assert!(f.len() == 2 && f[0].title.contains("50%") && f[1].title.contains("drive"));
        let f = check(false, vec![PciLink { live: false, ..link(true, 4, 8, true) }]);
        assert!(f.len() == 1 && f[0].severity == Severity::Fine, "a card behind its own bridge says nothing about the slot");
        assert_eq!(check(false, vec![])[0].severity, Severity::Skipped);
    }
}
