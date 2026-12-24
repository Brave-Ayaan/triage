//! Page file.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "page_file",
        area: Area::Memory,
        name: "Page file",
        explain: "The file Windows uses when memory is full: whether it exists, and which drive it is on.",
        why: "Without one, programs crash when memory runs out. On a hard drive, it is very slow.",
        fix: "Guided: the Windows setting that manages it automatically.",
        source: "https://learn.microsoft.com/troubleshoot/windows-client/performance/introduction-to-the-page-file",
    },
    run,
);
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    if s.ram.commit_limit == 0 {
        return Finding::skipped(i, "Windows did not report memory use.");
    }
    let steps = [
        "Press Win, type \"advanced system settings\" and open it.",
        "Performance, Settings, Advanced, Virtual memory, Change.",
        "Tick \"Automatically manage paging file size\" and restart.",
    ];
    if s.ram.page_files.is_empty() {
        return vec![
            Finding::new(i, Severity::Warn, "The page file is turned off")
                .impact("programs can crash when memory is full")
                .what("Turning it off is a common tip, but it does not make a PC faster.")
                .guided(&steps, "", None),
        ];
    }
    let hdd = |p: &String| {
        let v = s.volumes.iter().find(|v| p.starts_with(v.letter))?;
        let d = s.disks.iter().find(|d| Some(d.index) == v.disk)?;
        (d.ssd == Some(false)).then_some(v.letter)
    };
    let letter = s.ram.page_files.iter().find_map(hdd);
    // Automatic management puts it on the Windows drive, so it only helps when that one is fast.
    if let Some(letter) = letter.filter(|_| s.system_disk().is_some_and(|d| d.ssd == Some(true))) {
        return vec![
            Finding::new(i, Severity::Warn, format!("The page file is on a hard drive ({letter}:)"))
                .impact("long pauses when memory is full")
                .what("Windows itself is on an SSD, which is far faster for this.")
                .guided(&steps, "Automatic management puts it on the Windows drive.", None),
        ];
    }
    if letter.is_some() {
        return vec![
            Finding::new(i, Severity::Fine, "The page file is on, on a hard drive")
                .what("That is slow when memory is full, but Windows itself is on a hard drive too. Moving Windows to an SSD solves both."),
        ];
    }
    let drives = s.ram.page_files.iter().map(|p| s.volumes.iter().find(|v| p.starts_with(v.letter)).and_then(|v| v.disk));
    let fast = drives.map(|n| s.disks.iter().find(|d| Some(d.index) == n)).all(|d| d.is_some_and(|d| d.ssd == Some(true)));
    Finding::fine(i, if fast { "The page file is on and on a fast drive" } else { "The page file is on" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn missing_or_slow() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("page_file", &s)[0].severity, Severity::Fine);
        s.disks.push(Disk { index: 1, ssd: Some(false), ..Default::default() });
        s.volumes.push(Volume { letter: 'D', disk: Some(1), ..Default::default() });
        s.ram.page_files = vec![r"D:\pagefile.sys".into()];
        assert!(sample::run("page_file", &s)[0].title.contains("D:"));
        s.disks[0].ssd = Some(false);
        let f = &sample::run("page_file", &s)[0];
        assert!(f.severity == Severity::Fine && !f.title.contains("fast"), "no advice that would change nothing");
        s.ram.page_files.clear();
        assert_eq!(sample::run("page_file", &s)[0].severity, Severity::Warn);
    }
}
