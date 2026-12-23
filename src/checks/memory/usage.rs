//! What uses memory.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "usage",
        area: Area::Memory,
        name: "What uses memory",
        explain: "The programs that hold the most memory.",
        why: "Used memory is not bad in itself. It only slows the PC down when there is none left.",
        fix: "",
        source: "https://learn.microsoft.com/windows/win32/memory/working-set",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let mut apps: Vec<_> = s.watch.iter().flat_map(|w| &w.apps).collect();
    let mem = |a: &AppWatch| a.mem.last().copied().unwrap_or(0);
    apps.sort_by_key(|a| std::cmp::Reverse(mem(a)));
    let Some(top) = apps.first() else {
        return Finding::skipped(i, "This needs the 60-second watch. Press s for a full scan.");
    };
    let title = format!("{} holds {} ({})", top.name, size(mem(top)), count(top.procs as u64, "process"));
    let mut f = Finding::new(i, Severity::Info, title).impact("info");
    for a in apps.iter().take(6) {
        f = f.ev(a.name.clone(), size(mem(a)));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn names_the_largest() {
        let f = &sample::run("usage", &sample::healthy())[0];
        assert_eq!(f.title, "Browser holds 6.2 GB (31 processes)");
        assert_eq!(f.severity, Severity::Info);
    }
}
