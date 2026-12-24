//! Programs that keep the system timer fast.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "timer_hogs",
        area: Area::Cpu,
        name: "Timer hogs",
        explain: "Whether a program made the system timer tick faster than normal during the watch. Everybody may read the speed. \
                  Which program asked is only in Windows' energy report, which needs administrator rights and 10 seconds, so \
                  Triage makes it when you press A.",
        why: "A fast timer wakes the processor up to 2,000 times a second instead of 64, so it rests less and the battery empties \
              faster. Video, sound and games need it while they run.",
        fix: "",
        source: "https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    let ms = |v: f32| format!("{} ms", dec(v as f64, 1));
    let all: Vec<(f32, f32)> = w.samples.iter().filter_map(|x| x.timer).collect();
    let mut f = Finding::new(i, Severity::Fine, "The system timer rests");
    if !all.is_empty() {
        let fast = all.iter().filter(|t| t.0 < t.1 * 0.7).count() * 100 / all.len();
        let low = all.iter().map(|t| t.0).fold(f32::MAX, f32::min);
        f = f.ev("normal timer", ms(all[0].1)).ev("fastest during the watch", ms(low)).ev("fast", format!("{fast}% of the time"));
        if fast >= 50 {
            f.title = format!("A program keeps the system timer at {}", ms(low));
            f.severity = Severity::Info;
        }
    } else if s.timers.is_none() {
        return Finding::skipped(i, "Windows did not report the speed of its timer.");
    }
    let Some(users) = &s.timers else {
        if f.severity == Severity::Info {
            if !s.timer_error.is_empty() {
                f = f.ev("last try", s.timer_error.clone());
            }
            f.what = "Press A to let Windows measure for 10 seconds which program asks for it. That needs administrator rights.".into();
            f.needs_admin = true;
        }
        return vec![f];
    };
    for (name, v) in users.iter().take(8) {
        f = f.ev(name.clone(), format!("asks for {}", ms(*v)));
    }
    if let Some((name, v)) = users.first() {
        f.severity = Severity::Info;
        f.title = match users.len() {
            1 => format!("{name} keeps the system timer at {}", ms(*v)),
            n => format!("{n} programs keep the system timer fast"),
        };
        f.what = "Close these programs when you do not need them, or look for an update. If you play video, sound or a game right \
                  now, this is normal."
            .into();
    } else {
        f = f.ev("asked by a program", "none in the 10 seconds Windows measured");
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn names_the_program_only_after_the_report() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("timer_hogs", &s)[0].severity, Severity::Fine);
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.timer = Some((1.0, 15.6)));
        let f = &sample::run("timer_hogs", &s)[0];
        assert!(f.needs_admin && f.title.ends_with("at 1.0 ms") && f.fix == Fix::None);
        s.timers = Some(vec![("Player.exe".into(), 1.0)]);
        let f = &sample::run("timer_hogs", &s)[0];
        assert!(!f.needs_admin && f.title.starts_with("Player.exe"));
        s.watch.as_mut().unwrap().samples.iter_mut().for_each(|x| x.timer = None);
        s.timers = None;
        assert_eq!(sample::run("timer_hogs", &s)[0].severity, Severity::Skipped);
    }
}
