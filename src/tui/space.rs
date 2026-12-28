//! "Where did my space go?" on the Disk tab: noting folder sizes after a scan, and the changes view.

use super::app::{App, CLEAN, CleanRow, DISK, JobKind, Msg};
use crate::cleaner::{self, Found, RuleInfo};
use crate::core::scan::Control;
use crate::core::space::{self, Change, Diff, Pick, View};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, OnceLock};

#[derive(Default)]
pub struct State {
    pub on: bool,
    /// Counts comparisons made in the background. Only the newest one is shown.
    pub no: u32,
    pub view: Option<View>,
    pub pick: Pick,
    /// How many folders deep the map is opened, on the way to the selected change.
    pub zoom: usize,
    /// The answer, and the cleaner rule for each line of the list. Worked out in the background.
    pub answer: Vec<String>,
    links: Vec<Option<&'static RuleInfo>>,
    /// What the cleaner rules cover. Read once, when there is something to explain.
    rules: Arc<OnceLock<Vec<Found>>>,
    /// Stops reading them.
    ctl: Option<&'static Control>,
    /// The drive that was added up because nothing was noted yet. Once, even when that cannot be saved.
    first: Option<char>,
    /// Drives to add up after this one.
    pub queue: Vec<char>,
    /// The rule to select in the Cleaner once it has measured.
    goal: Option<&'static str>,
}

/// What reading a whole drive would disturb, or bring files back after.
fn disturbed(k: JobKind) -> bool {
    matches!(
        k,
        JobKind::Scan
            | JobKind::Shrink
            | JobKind::Tune
            | JobKind::Bench
            | JobKind::Mark
            | JobKind::Bottleneck
            | JobKind::Investigate
            | JobKind::Remove
    )
}

/// News from the background.
pub enum Event {
    /// The comparison, with the number of the request. `None` when no sizes were ever noted.
    View(u32, Box<Result<Option<View>, String>>),
    /// The answer with the names of cleaner rules, and the rule of each change.
    Links(u32, Vec<String>, Vec<Option<&'static RuleInfo>>),
}

impl App {
    /// Notes the folder sizes of every built-in drive that has none from the last hour.
    pub fn note_space(&mut self) {
        if self.tx.is_none() {
            return;
        }
        // Reading whole drives costs battery, and nobody asked for it.
        if crate::win::power::status().ACLineStatus == 0 {
            return;
        }
        let drives = self.facts.iter().flat_map(|f| &f.volumes).filter(|v| !v.external).map(|v| v.letter);
        self.space.queue = drives.collect();
        self.next_space();
    }

    /// Adds up the next drive in the queue.
    pub fn next_space(&mut self) {
        while self.mapping.is_none() && !self.measuring_now() && !self.space.queue.is_empty() {
            let v = self.space.queue.remove(0);
            if !space::fresh(&self.paths, v) {
                self.add_up(v);
            }
        }
    }

    /// Whether something runs that reading a whole drive would disturb.
    pub fn measuring_now(&self) -> bool {
        self.job.as_ref().is_some_and(|j| disturbed(j.kind))
    }

    /// Reading a whole drive would disturb a measurement, and must not write after everything was removed.
    pub fn quiet_drive(&mut self, k: JobKind) {
        if !disturbed(k) {
            return;
        }
        self.space.queue.clear();
        self.space.ctl.iter().for_each(|c| c.cancel.store(true, Relaxed));
        if self.mapping.is_some() {
            self.map_ctl.cancel.store(true, Relaxed);
            self.note("Stopped adding up the drive, so it does not disturb");
        }
    }

    pub fn toggle_space(&mut self) {
        self.space.on = !self.space.on;
        self.disk_go(self.place.clone());
        if self.space.on {
            self.load_space();
        }
    }

    /// The changes of the drive since the healthy baseline.
    pub fn space_since_baseline(&mut self) {
        self.go(DISK);
        (self.space.on, self.space.pick) = (true, Pick::Baseline);
        self.load_space();
    }

    pub fn load_space(&mut self) {
        let Some(v) = self.drive_letter() else { return };
        if self.space.view.as_ref().is_some_and(|x| x.drive != v) {
            self.space.view = None;
        }
        self.space.no += 1;
        let (n, pick, paths) = (self.space.no, self.space.pick, self.paths.clone());
        let (cfg, rules) = (self.cfg.clone(), self.space.rules.clone());
        let quiet = self.measuring_now();
        let ctl = Control::new();
        self.space.ctl = Some(ctl);
        self.spawn(move |tx| {
            let v = space::view(&paths, v, pick);
            let diff = v.as_ref().ok().and_then(|v| Some((v.as_ref()?.drive, v.as_ref()?.old.as_ref()?.1.clone())));
            let _ = tx.send(Msg::Space(Event::View(n, Box::new(v))));
            let Some((drive, d)) = diff.filter(|d| d.1.list.iter().any(|c| c.delta > 0)) else { return };
            // The names of cleaner rules take a while to find, so not next to a measurement.
            if quiet {
                return;
            }
            let found = rules.get().cloned().unwrap_or_else(|| space::rules(&cfg, &paths, &ctl.cancel));
            if ctl.cancelled() {
                return;
            }
            let found = rules.get_or_init(|| found);
            let links = d.list.iter().map(|c| d.rule(c, drive, found)).collect();
            let _ = tx.send(Msg::Space(Event::Links(n, d.answer(drive, found), links)));
        });
    }

    pub fn space_event(&mut self, e: Event) {
        match e {
            Event::Links(n, answer, links) if n == self.space.no => (self.space.answer, self.space.links) = (answer, links),
            Event::Links(..) => {}
            Event::View(n, _) if n != self.space.no => {}
            Event::View(_, v) => match *v {
                Err(e) => self.say(super::app::sentence(&e)),
                // Nothing noted yet, so this is the first time.
                Ok(None) if self.space.first != self.drive_letter() => {
                    self.space.first = self.drive_letter();
                    self.map_drive(true);
                }
                Ok(None) => self.say("No folder sizes could be kept"),
                Ok(Some(v)) => {
                    self.space.answer = v.old.as_ref().map(|(_, d)| d.answer(v.drive, &[])).unwrap_or_default();
                    (self.space.view, self.space.links, self.space.zoom) = (Some(v), vec![], 0);
                    self.sel[DISK] = 0;
                }
            },
        }
    }

    pub fn space_diff(&self) -> Option<&Diff> {
        Some(&self.space.view.as_ref()?.old.as_ref()?.1)
    }

    pub fn space_change(&self) -> Option<&Change> {
        self.space_diff()?.list.get(self.sel[DISK])
    }

    /// The cleaner rule that covers a line of the list.
    pub fn space_rule(&self, i: usize) -> Option<&'static RuleInfo> {
        self.space.links.get(i).copied().flatten()
    }

    pub fn space_path(&self) -> Option<PathBuf> {
        let c = self.space_change()?;
        Some(PathBuf::from(format!(r"{}:\{}", self.space.view.as_ref()?.drive, c.path)))
    }

    /// The Cleaner at the rule that covers the selected folder, otherwise the folder in Explorer.
    pub fn space_enter(&mut self) {
        if self.space_change().is_none() {
            return;
        }
        match self.space_rule(self.sel[DISK]) {
            Some(r) => self.show_rule(r.id),
            None => self.open_source(),
        }
    }

    pub fn show_rule(&mut self, id: &'static str) {
        self.go(CLEAN);
        if self.found.is_none() {
            self.space.goal = Some(id);
            return;
        }
        let Some(info) = cleaner::rule(id).map(|r| r.info()) else { return };
        self.closed.remove(&info.category);
        let at = self.clean_rows().into_iter().position(|r| matches!((r, &self.found), (CleanRow::Rule(i), Some(f)) if f[i].rule == id));
        match at {
            Some(i) => self.sel[CLEAN] = i,
            None if info.by_age() => {
                let days = crate::core::fmt::count(self.cfg.cleaner.older_than_days as u64, "day");
                self.say(format!("{}: nothing to offer yet. It waits until files were not used for {days}", info.name));
            }
            None => self.say(format!("{}: there is nothing to clean right now", info.name)),
        }
    }

    /// Selects the rule the user came for, now that the Cleaner knows what it found.
    pub fn space_goal(&mut self) {
        if let Some(id) = self.space.goal.take()
            && self.tab == CLEAN
        {
            self.show_rule(id);
        }
    }

    /// Compares with an older or newer snapshot.
    pub fn space_other(&mut self, d: i32) {
        let Some(v) = &self.space.view else { return };
        let Some((old, _)) = &v.old else { return };
        let at = v.times.iter().position(|t| *t == old.time).unwrap_or(0) as i32;
        self.space.pick = Pick::At(v.times[(at - d).rem_euclid(v.times.len() as i32) as usize]);
        self.load_space();
    }

    /// Opens the map further towards the selected change, or closes it by one folder.
    pub fn space_zoom(&mut self, d: i32) {
        let depth = self.space_change().map_or(0, |c| c.path.split('\\').count().saturating_sub(!c.rest as usize));
        self.space.zoom = (self.space.zoom.min(depth) as i32 + d).clamp(0, depth as i32) as usize;
    }

    pub fn space_tip(&self, i: usize) -> Option<String> {
        use crate::core::space::What;
        let c = self.space_diff()?.list.get(i)?;
        let drive = self.space.view.as_ref()?.drive;
        Some(match (&c.what, self.space_rule(i)) {
            (What::Moved(from), _) => format!(r"{drive}:\{} was {drive}:\{from} before. Moving takes no new space", c.path),
            (_, Some(r)) => format!("{}: {} {}", r.name, r.explain, r.effect),
            (What::Gone, _) => format!(r"{drive}:\{} is not there any more", c.path),
            _ if c.rest => format!(r"{drive}:\{} · files and small folders that have no line of their own", c.path),
            _ => format!(r"{drive}:\{}", c.path),
        })
    }
}
