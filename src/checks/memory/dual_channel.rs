//! Dual channel.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "dual_channel",
        area: Area::Memory,
        name: "Dual channel",
        explain: "Whether the memory sticks work as a pair.",
        why: "Two sticks move twice as much data at once as one. It matters most with built-in graphics.",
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
    let gb = size(first.size).replace(".0", "");
    if m.len() > 1 {
        let same = m.iter().all(|x| x.size == first.size);
        let title = if same { format!("Dual channel ({} x {gb})", m.len()) } else { format!("{} memory sticks", m.len()) };
        return Finding::fine(i, title);
    }
    if first.soldered || s.ram.slots < 2 {
        return Finding::skipped(i, "The memory is built in, so there is nothing to change.");
    }
    vec![
        Finding::new(i, Severity::Warn, format!("Only one memory stick ({gb})"))
            .impact("~5-20%, more with built-in graphics (estimate)")
            .what("The PC has room for a second stick. One stick alone runs in slower single-channel mode.")
            .ev("sticks", format!("1 of {} slots used ({})", s.ram.slots, first.slot))
            .guided(
                &[
                    &format!("Buy a second {gb} {} stick with the same speed ({} MT/s).", first.kind, first.rated),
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
        s.ram.modules.pop();
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Warn);
        s.ram.modules[0].soldered = true;
        assert_eq!(sample::run("dual_channel", &s)[0].severity, Severity::Skipped);
    }
}
