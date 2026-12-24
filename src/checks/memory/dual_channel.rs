//! Dual channel.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "dual_channel",
        area: Area::Memory,
        name: "Dual channel",
        explain: "Whether the memory sticks can work as a pair, from the slots they are in.",
        why: "Two sticks can move twice as much data at once as one. It matters most with built-in graphics.",
        fix: "Guided: add or move a memory stick.",
        source: "https://learn.microsoft.com/windows/win32/cimwin32prov/win32-physicalmemory",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let m = &s.ram.modules;
    let Some(first) = m.first() else {
        return Finding::skipped(i, "This PC does not report its memory sticks.");
    };
    // "16 GB DDR5", or only the size when the PC does not say what kind it is.
    let stick = format!("{} {}", whole(first.size), first.kind).trim().to_string();
    let gb = whole(first.size);
    if m.len() > 1 {
        let channels = s.ram.channels();
        let slots: Vec<_> = m.iter().map(|x| x.slot.as_str()).collect();
        if channels == Some(1) && !first.soldered {
            return vec![
                Finding::new(i, Severity::Warn, "All memory sticks share one channel")
                    .impact("slower memory, most with built-in graphics (estimate)")
                    .what("The sticks are in slots of the same channel, so they take turns instead of working side by side.")
                    .ev("slots used", slots.join(", "))
                    .guided(
                        &[
                            "Turn the PC off and unplug it before opening it.",
                            "Move one stick to a slot of the other channel. With four slots that is often 2 and 4; the manual names them.",
                        ],
                        "",
                        None,
                    ),
            ];
        }
        let title = match channels {
            Some(n @ 2..) => {
                let sizes: Vec<_> = m.iter().map(|x| whole(x.size)).collect();
                format!("Memory uses {n} channels ({})", sizes.join(" + "))
            }
            _ => format!("{} memory modules", m.len()),
        };
        let mut f = Finding::new(i, Severity::Fine, title).ev("slots used", slots.join(", "));
        if channels.is_none() {
            f = f.what("This PC does not say which channels they use. The manual names the right slots.");
        }
        return vec![f];
    }
    if s.ram.slots < 2 {
        return Finding::skipped(i, "This PC has one place for memory, so there is no second channel to use.");
    }
    if first.soldered {
        return vec![
            Finding::new(i, Severity::Info, "There may be a free memory slot")
                .impact("slower memory, most with built-in graphics (estimate)")
                .what("Part of the memory is built in and runs alone. The PC reports another place for memory, which is empty.")
                .ev("built in", stick.clone())
                .guided(
                    &[
                        "Look up the model on the maker's site: some report a slot that is not there.",
                        &format!("If there is one, add a {stick} stick."),
                    ],
                    "",
                    None,
                ),
        ];
    }
    vec![
        Finding::new(i, Severity::Warn, format!("Only one memory stick ({gb})"))
            .impact("slower memory, most with built-in graphics (estimate)")
            .what("The PC has room for a second stick. One stick alone runs in slower single-channel mode.")
            .ev("sticks", format!("1 of {} slots used ({})", s.ram.slots, first.slot))
            .guided(
                &[
                    &match first.rated {
                        0 => format!("Buy a second {stick} stick of the same kind and speed."),
                        r => format!("Buy a second {stick} stick with the same speed ({r} MT/s)."),
                    },
                    "Turn the PC off and unplug it before opening it.",
                    "With four slots, use the pair the manual names (often slots 2 and 4).",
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
    fn one_stick() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Fine);
        s.ram.modules[1].channel = "A".into();
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Warn, "both in the wrong slots");
        s.ram.modules[1].channel.clear();
        assert_eq!(sample::run("dual_channel", &s)[0].title, "2 memory modules", "no claim without knowing");
        s.ram.modules.pop();
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Warn);
        s.ram.modules[0].soldered = true;
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Info);
        s.ram.slots = 1;
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Skipped);
    }
}
