//! RAM speed.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "rated_speed",
        area: Area::Memory,
        name: "RAM speed",
        explain: "Whether the memory runs at the speed it is rated for.",
        why: "Memory-heavy work (compiling, games, big browsers) waits on RAM. Typical gain at the rated speed: 5-10%. (estimate)",
        fix: "Guided: a BIOS setting called XMP or EXPO.",
        source: "https://learn.microsoft.com/windows/win32/cimwin32prov/win32-physicalmemory",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let known = s.ram.modules.iter().filter(|m| m.rated > 0 && m.configured > 0);
    let Some(m) = known.map(|m| Module { configured: m.speed(), ..m.clone() }).min_by_key(|m| m.configured * 100 / m.rated) else {
        return Finding::skipped(i, "This PC does not report its memory speed.");
    };
    // Within 3% is rounding (4800 and 4788, for example).
    if m.configured as f32 >= m.rated as f32 * 0.97 {
        return Finding::fine(i, format!("RAM runs at its rated {} MT/s", m.rated));
    }
    let all = &s.ram.modules;
    let modules = if all.iter().all(|x| (x.size, &x.kind) == (all[0].size, &all[0].kind)) {
        let slots: Vec<_> = all.iter().map(|x| x.slot.as_str()).collect();
        format!("{} x {} {}, {}", all.len(), whole(m.size), m.kind, slots.join(" + ")).replace(" ,", ",")
    } else {
        all.iter().map(|x| format!("{} in {}", whole(x.size), x.slot)).collect::<Vec<_>>().join(" + ")
    };
    let share = m.configured as f32 / m.rated as f32;
    let f = Finding::new(i, Severity::Warn, "RAM below its rated speed")
        .impact("~5-10% on memory work (estimate)")
        .what(format!(
            "Your memory is rated for {} MT/s but runs at {} MT/s. Often the faster profile (XMP/EXPO) is off in the BIOS. It can also be the limit of your processor or laptop.",
            m.rated, m.configured
        ))
        .ev("configured speed", format!("{} MT/s", m.configured))
        .ev("rated speed (from the PC)", format!("{} MT/s", m.rated))
        .ev("modules", modules)
        .meter("speed", share, format!("{:.0}% of rated", share * 100.0));
    if m.soldered {
        return vec![
            Finding { severity: Severity::Info, ..f }
                .what("The memory is soldered in and the PC maker chose this speed. It cannot be changed."),
        ];
    }
    vec![f.guided(
        &[
            "Restart and press the BIOS key (often F2, F10 or Del).",
            "Find Memory, XMP or EXPO. Set it to Profile 1.",
            "Save and exit. Run a quick scan to confirm.",
        ],
        "Only you can do this: it's in the BIOS. Some laptops lock this setting. If you can't find it, that's normal: add rated_speed under [checks] off in the settings and Triage stops suggesting it.",
        None,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn slow_fine_and_soldered() {
        assert_eq!(sample::run("rated_speed", &sample::healthy())[0].severity, Severity::Fine);
        let mut s = sample::healthy();
        s.ram.modules.iter_mut().for_each(|m| (m.rated, m.configured) = (3200, 1600));
        assert_eq!(sample::run("rated_speed", &s)[0].severity, Severity::Fine, "MHz against MT/s");
        let mut s = sample::typical();
        let f = &sample::run("rated_speed", &s)[0];
        assert_eq!((f.severity, f.meter.as_ref().unwrap().text.as_str()), (Severity::Warn, "86% of rated"));
        s.ram.modules.iter_mut().for_each(|m| m.soldered = true);
        let f = &sample::run("rated_speed", &s)[0];
        assert_eq!((f.severity, &f.fix), (Severity::Info, &Fix::None));
    }
}
