//! "Since baseline": what changed since the PC was fast.

use super::app::{App, BENCH, DISK};
use super::modal::{Confirm, Modal, Then};
use super::page::{Go, Ink, Line, Page};
use crate::core::baseline::{Baseline, Difference, Link, diff, grouped};
use crate::core::snapshot::Snapshot;
use crate::win::locale;
use std::sync::Arc;

pub fn page(old: &Baseline, list: &[Difference]) -> Page {
    let mut l = vec![Line::Text(
        format!("Compared with the healthy baseline of {}. What most likely matters comes first.", locale::date(old.taken)),
        Ink::Dim,
    )];
    if list.is_empty() {
        l.extend([Line::Gap, Line::Text("Nothing changed that Triage knows of.".into(), Ink::Good)]);
    }
    for (g, items) in grouped(list) {
        l.extend([Line::Gap, Line::Head(g.title().into())]);
        for d in items {
            let ink = match d.worse {
                Some(true) if d.weight >= 50 => Ink::Bad,
                Some(true) => Ink::Warn,
                Some(false) => Ink::Good,
                None => Ink::Plain,
            };
            let go = match &d.link {
                Link::None => None,
                Link::Startup(s) => Some(Go::Startup(s.clone())),
                Link::Check(id) => Some(Go::Check(id)),
                Link::Bench => Some(Go::Tab(BENCH)),
                Link::Disk => Some(Go::Tab(DISK)),
            };
            l.push(Line::Fact(d.what.clone(), format!("{} → {}", d.old, d.new), ink, go));
        }
    }
    let mut p = Page::new("SINCE THE BASELINE", "what changed since it was fast", l);
    p.keys.push(('s', "save a new baseline", Arc::new(|a| a.ask_baseline())));
    p
}

fn same(s: Option<Snapshot>) -> Result<Snapshot, String> {
    s.ok_or_else(|| "Triage is still reading this PC. Try again in a moment".into())
}

impl App {
    /// The comparison, or the offer to save a first baseline.
    pub fn show_baseline(&mut self) {
        match Baseline::load(&self.paths) {
            Err(e) => self.say(super::app::sentence(&e)),
            Ok(None) => self.ask_baseline(),
            Ok(Some(old)) => {
                self.need_facts();
                let (facts, paths) = (self.facts.clone(), self.paths.clone());
                self.say("Comparing this PC with the baseline");
                self.make_page(move || Ok(page(&old, &diff(&old, &Baseline::read(&same(facts)?, &paths)))));
            }
        }
    }

    pub fn ask_baseline(&mut self) {
        let mut lines = vec![
            "Triage notes what starts with Windows, services, tasks, apps, drivers, settings, free space and the last benchmark. Later it can show everything that changed.".to_string(),
            "Do this while the PC feels fast. It stays on this PC.".into(),
        ];
        match Baseline::load(&self.paths) {
            Ok(Some(b)) => lines.push(format!("It replaces the baseline of {}.", locale::date(b.taken))),
            Err(_) => lines.push("It replaces the one that cannot be read.".into()),
            Ok(None) => {}
        }
        if self.history.benches.is_empty() {
            lines.push("There is no benchmark yet. Run one first (b) to compare speed later as well.".into());
        }
        let title = "SAVE AS HEALTHY BASELINE?".into();
        self.open(Modal::Confirm(Confirm { title, lines, yes: "save it", then: Then::Baseline, other: None }));
    }

    pub fn save_baseline(&mut self) {
        self.need_facts();
        let (facts, paths) = (self.facts.clone(), self.paths.clone());
        self.say("Saving the baseline");
        // Errors and success both end on the message line.
        self.make_page(move || {
            let b = Baseline::read(&same(facts)?, &paths);
            b.save(&paths)?;
            Err(format!("saved the baseline: {} apps, {} drivers, {} startup items", b.apps.len(), b.drivers.len(), b.startup.len()))
        });
    }
}
