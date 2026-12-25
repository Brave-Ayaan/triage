//! `triage mark`: the deep benchmark on the command line.

use super::{Args, Cli, Exit, OK, out, status};
use crate::core::baseline::Baseline;
use crate::core::history::percent;
use crate::core::mark::{self, Comparison, FULL, Group, Mark, QUICK, Test, compare};
use crate::core::paths::{append_line, read_lines};
use crate::core::scan::Control;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use std::io::IsTerminal;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

/// Any key stops the run. The key that started it may still come up, so only presses count.
fn listen(ctl: &'static Control) {
    if !std::io::stdin().is_terminal() {
        return;
    }
    // What was typed before the start does not count.
    while matches!(event::poll(Duration::ZERO), Ok(true)) && event::read().is_ok() {}
    std::thread::spawn(move || {
        while !ctl.cancelled() {
            match event::poll(Duration::from_millis(200)) {
                Ok(true) => {
                    if matches!(event::read(), Ok(Event::Key(k)) if k.kind == KeyEventKind::Press) {
                        ctl.cancel.store(true, Relaxed);
                    }
                }
                Ok(false) => {}
                Err(_) => return,
            }
        }
    });
}

pub fn run(cli: &Cli, a: &Args) -> Exit {
    let size = match (a.has("--quick"), a.has("--full")) {
        (true, true) => return Ok(super::usage("mark takes --quick or --full, not both")),
        (_, true) => &FULL,
        _ => &QUICK,
    };
    let ctl = Control::new();
    if std::io::stdin().is_terminal() {
        eprintln!("Triage Mark, {}. Any key stops it.", size.about());
    }
    listen(ctl);
    let r = mark::run(&std::env::temp_dir(), size, ctl, &mut |name, part| status(&format!("{:3.0}%  {name}", part * 100.0)));
    status("");
    let m = r.map_err(|e| format!("The run ended early. {e}. Nothing was saved."))?;
    let last: Option<Mark> = read_lines(&cli.paths.marks()).pop();
    let base = Baseline::load(&cli.paths).ok().flatten().and_then(|b| b.mark);
    let (last, base) = (last.map(|o| compare(&o, &m)), base.map(|o| compare(&o, &m)));
    if a.has("--json") {
        let groups: serde_json::Map<_, _> = Group::ALL.iter().map(|g| (g.title().to_lowercase(), m.group(*g).into())).collect();
        let versus = |c: &Option<Comparison>| {
            c.as_ref().map(|c| serde_json::json!({ "change": c.overall, "comparable": c.differs.is_empty(), "not_comparable": c.differs }))
        };
        let v = serde_json::json!({
            "score": m.score(), "groups": groups, "result": m, "last_run": versus(&last), "baseline": versus(&base),
        });
        out(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?);
    } else {
        print(&m, last.as_ref(), base.as_ref());
    }
    // Last, so a result that cannot be saved is still shown.
    append_line(&cli.paths.marks(), &m)?;
    Ok(OK)
}

fn print(m: &Mark, last: Option<&Comparison>, base: Option<&Comparison>) {
    let score = m.score().map_or("n/a".into(), |s| format!("{s:.0} points"));
    let heat = |v: Option<f32>| v.map_or("n/a".into(), |v| format!("{v:.0}°C"));
    let power = if m.on_ac { "plugged in" } else { "on battery" };
    out(&format!("Triage Mark: {score} ({} run, {power}, {})", m.length(), m.mode));
    out(&format!("Hottest: PC {}, graphics card {}, drive {}", heat(m.hottest.cpu), heat(m.hottest.gpu), heat(m.hottest.drive)));
    let change = |c: Option<&Comparison>, t: Test| {
        let r = c.and_then(|c| c.rows.iter().find(|r| r.0 == t));
        r.map_or("–".into(), |r| if r.3.abs() < t.noise() { "noise".into() } else { percent(r.3) })
    };
    out(&format!("\n{:<24}{:>10} {:<9}{:>9}{:>10}", "", "result", "", "last run", "baseline"));
    for g in Group::ALL {
        out(&format!("{:<24}{}", g.title(), m.group(g).map_or("n/a".into(), |p| format!("{p:>10.0} points"))));
        for t in Test::ALL.into_iter().filter(|t| t.group() == g) {
            if let Some(v) = m.get(t) {
                out(&format!("  {:<22}{:>10} {:<9}{:>9}{:>10}", t.title(), t.text(v), t.unit(), change(last, t), change(base, t)));
            }
        }
    }
    m.wrong.iter().for_each(|t| out(&format!("Wrong result: {}. A healthy PC makes no mistakes. Try the stress lab.", t.title())));
    m.missing().iter().for_each(|s| out(s));
    out("\n1000 points is a mid-range PC of 2024, 2000 is twice as fast. The four groups count the same.");
    for (name, c) in [("the last run", last), ("the baseline", base)] {
        match c {
            Some(c) if c.differs.is_empty() => out(&format!("Compared with {name}: {}", percent(c.overall))),
            Some(c) => out(&format!("Not comparable with {name}: {}.", c.differs.join(", "))),
            None => {}
        }
    }
}
