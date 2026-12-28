//! The changes log: one line for everything Triage ever changed, in `changes.jsonl`.

use super::paths::{append_line, load_lines};
use super::settings::{Setting, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: u32,
    /// One run of Triage.
    pub session: String,
    pub time: i64,
    /// The first id written by the same run of fixes or cleans.
    #[serde(default)]
    pub job: u32,
    /// The fix or clean this belongs to.
    pub fix: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Setting {
        label: String,
        setting: Setting,
        old: Value,
        new: Value,
        old_text: String,
        new_text: String,
    },
    /// Files moved to the undo area.
    Files {
        label: String,
        batch: String,
        count: u32,
        bytes: u64,
        elevated: bool,
    },
    /// A folder that was compressed in place, and how much smaller it got.
    Packed {
        label: String,
        dir: PathBuf,
        count: u32,
        bytes: u64,
    },
    /// The final numbers of record `of`, whose files were announced before they moved.
    Moved {
        of: u32,
        count: u32,
        bytes: u64,
    },
    /// Something that cannot be undone, such as emptying the Recycle Bin.
    Permanent {
        label: String,
        bytes: u64,
    },
    /// A setting could not be written after all, so record `of` never took effect.
    Failed {
        of: u32,
        error: String,
    },
    /// Record `of` was reversed.
    Undone {
        of: u32,
    },
    /// The files of record `of` left the undo area for good.
    Purged {
        of: u32,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Can be undone.
    Active,
    Undone,
    Failed,
    /// Permanent, or its files are gone.
    Final,
}

pub struct Log {
    file: PathBuf,
    job: Option<u32>,
    pub session: String,
    pub records: Vec<Record>,
    /// Why the log is incomplete, in words for the user.
    pub problem: Option<String>,
    /// The next free id. Damaged lines count too, so their ids are never given out twice.
    next: u32,
}

impl Log {
    pub fn open(file: PathBuf, session: String) -> Self {
        let mut l = Log { file, job: None, session, records: vec![], problem: None, next: 1 };
        if let Err(e) = l.read() {
            l.problem = Some(e);
        }
        l
    }

    fn read(&mut self) -> Result<(), String> {
        let l = load_lines::<Record>(&self.file)?;
        let id = |s: &String| -> Option<u32> {
            let s = s.split_once("\"id\":")?.1;
            s[..s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())].parse().ok()
        };
        let used = l.good.iter().map(|r| r.id).chain(l.damaged.iter().filter_map(id)).max().unwrap_or(0);
        self.next = used + 1;
        self.problem = (!l.damaged.is_empty()).then(|| {
            let n = super::fmt::count(l.damaged.len() as u64, "line");
            format!("{n} in {} cannot be read, so those changes are missing from the undo list", self.file.display())
        });
        self.records = l.good;
        for i in 0..self.records.len() {
            self.settle(i);
        }
        Ok(())
    }

    /// Puts the final numbers of a clean into the record that announced it.
    fn settle(&mut self, i: usize) {
        let Kind::Moved { of, count: n, bytes: b } = self.records[i].kind else { return };
        if let Some(Kind::Files { count, bytes, .. } | Kind::Packed { count, bytes, .. }) =
            self.records.iter_mut().find(|r| r.id == of).map(|r| &mut r.kind)
        {
            (*count, *bytes) = (n, b);
        }
    }

    /// Writes the record to disk before returning, so call this before making the change.
    pub fn add(&mut self, time: i64, fix: &str, kind: Kind) -> Result<u32, String> {
        // The app and a command can run side by side, and ids must stay unique.
        let _one = self.lock()?;
        // Without the old records there is no safe new id, so nothing may change.
        self.read()?;
        let id = self.next;
        let job = *self.job.get_or_insert(id);
        let r = Record { id, session: self.session.clone(), time, job, fix: fix.into(), kind };
        append_line(&self.file, &r)?;
        self.records.push(r);
        self.next = id + 1;
        self.settle(self.records.len() - 1);
        Ok(id)
    }

    /// Nobody else can add a record until the returned file is closed.
    fn lock(&self) -> Result<std::fs::File, String> {
        let file = self.file.with_extension("lock");
        let open = || {
            std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
            let f = std::fs::File::options().create(true).write(true).truncate(false).open(&file)?;
            f.lock()?;
            Ok(f)
        };
        open().map_err(|e: std::io::Error| format!("could not write {}: {e}", file.display()))
    }

    pub fn get(&self, id: u32) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    /// What the settings are now that changed after this record.
    pub fn written(&self, after: u32) -> Vec<(Setting, Value)> {
        let failed = |id| self.records.iter().any(|r| matches!(r.kind, Kind::Failed { of, .. } if of == id));
        let mut out = vec![];
        for r in self.records.iter().filter(|r| r.id > after && !failed(r.id)) {
            match &r.kind {
                Kind::Setting { setting, new, .. } => out.push((setting.clone(), new.clone())),
                Kind::Undone { of } => {
                    if let Some(Kind::Setting { setting, old, .. }) = self.get(*of).map(|r| &r.kind) {
                        out.push((setting.clone(), old.clone()));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Every real change (not the bookkeeping lines) with its state, oldest first.
    pub fn changes(&self) -> Vec<(&Record, State)> {
        let (mut undone, mut failed, mut purged) = (HashSet::new(), HashSet::new(), HashSet::new());
        for r in &self.records {
            match r.kind {
                Kind::Undone { of } => undone.insert(of),
                Kind::Failed { of, .. } => failed.insert(of),
                Kind::Purged { of } => purged.insert(of),
                _ => false,
            };
        }
        self.records
            .iter()
            .filter(|r| matches!(r.kind, Kind::Setting { .. } | Kind::Files { .. } | Kind::Packed { .. } | Kind::Permanent { .. }))
            .map(|r| {
                let s = if failed.contains(&r.id) {
                    State::Failed
                } else if undone.contains(&r.id) {
                    State::Undone
                } else if purged.contains(&r.id) || matches!(r.kind, Kind::Permanent { .. }) {
                    State::Final
                } else {
                    State::Active
                };
                (r, s)
            })
            .collect()
    }

    /// Ids that can still be undone, newest first, so undoing them in order is always right.
    pub fn active(&self) -> Vec<u32> {
        self.changes().iter().rev().filter(|(_, s)| *s == State::Active).map(|(r, _)| r.id).collect()
    }

    /// Active changes made by the same fix at the same time as `id`.
    pub fn same_fix(&self, id: u32) -> Vec<u32> {
        let Some(r) = self.get(id) else { return vec![] };
        self.pick(|x| x.job == r.job && x.fix == r.fix)
    }

    /// Active changes applied together with `id`.
    pub fn same_job(&self, id: u32) -> Vec<u32> {
        let Some(r) = self.get(id) else { return vec![] };
        self.pick(|x| x.job == r.job)
    }

    pub fn same_session(&self, session: &str) -> Vec<u32> {
        self.pick(|x| x.session == session)
    }

    /// Newer active changes of the same setting. They must be undone first, or the old value ends up wrong.
    pub fn newer_same(&self, id: u32) -> Vec<u32> {
        let Some(Kind::Setting { setting, .. }) = self.get(id).map(|r| &r.kind) else { return vec![] };
        self.pick(|x| x.id > id && matches!(&x.kind, Kind::Setting { setting: s, .. } if s == setting))
    }

    /// Whether the watcher's record `r` only repeats an older active change that is in `ids` too.
    pub fn repeats(&self, r: &Record, ids: &[u32]) -> bool {
        let Kind::Setting { setting, new, .. } = &r.kind else { return false };
        let same = |x: &Record| matches!(&x.kind, Kind::Setting { setting: s, new: n, .. } if s == setting && n == new);
        r.by_watcher() && self.active().iter().any(|i| *i < r.id && ids.contains(i) && self.get(*i).is_some_and(same))
    }

    fn pick(&self, f: impl Fn(&Record) -> bool) -> Vec<u32> {
        self.active().into_iter().filter(|i| self.get(*i).is_some_and(&f)).collect()
    }
}

impl Record {
    /// Whether the watcher made this change by itself.
    pub fn by_watcher(&self) -> bool {
        self.session == super::watch::guard::SESSION
    }
    pub fn label(&self) -> &str {
        match &self.kind {
            Kind::Setting { label, .. } | Kind::Files { label, .. } | Kind::Packed { label, .. } | Kind::Permanent { label, .. } => label,
            Kind::Failed { error, .. } => error,
            Kind::Undone { .. } => "undone",
            Kind::Purged { .. } => "undo area emptied",
            Kind::Moved { .. } => "finished",
        }
    }
    /// "60 Hz → 180 Hz" or "214 files, 1.8 GB".
    pub fn detail(&self) -> String {
        match &self.kind {
            Kind::Setting { old_text, new_text, .. } => {
                format!("{old_text} → {new_text}{}", if self.by_watcher() { " · by the watcher" } else { "" })
            }
            Kind::Files { count, bytes, .. } => {
                format!("{} · {}", super::fmt::count(*count as u64, "item"), super::fmt::size(*bytes))
            }
            Kind::Packed { count, bytes, .. } => {
                format!("{} · {} saved", super::fmt::count(*count as u64, "file"), super::fmt::size(*bytes))
            }
            Kind::Permanent { bytes, .. } => format!("{} · permanent", super::fmt::size(*bytes)),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(n: u32) -> Kind {
        Kind::Setting {
            label: "x".into(),
            setting: Setting::PowerPlan,
            old: Value::Dword(n),
            new: Value::Dword(n + 1),
            old_text: "a".into(),
            new_text: "b".into(),
        }
    }

    #[test]
    fn tracks_state_and_survives_reopening() {
        let t = crate::testutil::TempDir::new();
        let f = t.path().join("changes.jsonl");
        let mut l = Log::open(f.clone(), "s1".into());
        let a = l.add(1, "fix one", set(1)).unwrap();
        let b = l.add(2, "fix one", set(2)).unwrap();
        let c = l.add(3, "fix two", set(3)).unwrap();
        l.add(4, "fix two", Kind::Failed { of: c, error: "no".into() }).unwrap();
        let d = l.add(5, "clean", Kind::Permanent { label: "bin".into(), bytes: 5 }).unwrap();
        l.add(6, "", Kind::Undone { of: a }).unwrap();
        let l = Log::open(f, "s2".into());
        let states: Vec<_> = l.changes().iter().map(|(r, s)| (r.id, *s)).collect();
        assert_eq!(states, [(a, State::Undone), (b, State::Active), (c, State::Failed), (d, State::Final)]);
        assert_eq!(l.active(), [b]);
        assert_eq!(l.same_fix(a), [b]);
        assert_eq!(l.same_session("s1"), [b]);
        assert!(l.same_session("s2").is_empty());
    }

    #[test]
    fn damage_never_reuses_an_id() {
        let t = crate::testutil::TempDir::new();
        let f = t.path().join("changes.jsonl");
        let mut l = Log::open(f.clone(), "s".into());
        l.add(1, "a", set(1)).unwrap();
        let b = l.add(1, "a", set(2)).unwrap();
        let mut bytes = std::fs::read(&f).unwrap();
        bytes.extend(b"{\"id\":7,\"session\":\"\xff");
        std::fs::write(&f, bytes).unwrap();
        let mut l = Log::open(f.clone(), "s".into());
        assert!(l.problem.is_some());
        assert_eq!(l.active().len(), 2);
        assert_eq!(l.newer_same(1), [b]);
        assert_eq!(l.add(1, "a", set(3)).unwrap(), 8);
        // A log that cannot be read at all blocks new changes.
        let mut l = Log::open(t.path().into(), "s".into());
        assert!(l.problem.is_some() && l.add(1, "a", set(1)).is_err());
    }

    #[test]
    fn final_numbers_replace_the_announced_ones() {
        let t = crate::testutil::TempDir::new();
        let f = t.path().join("changes.jsonl");
        let mut l = Log::open(f.clone(), "s".into());
        let k = Kind::Files { label: "x".into(), batch: "1-1".into(), count: 9, bytes: 90, elevated: false };
        let of = l.add(1, "clean", k).unwrap();
        l.add(1, "clean", Kind::Moved { of, count: 2, bytes: 20 }).unwrap();
        for l in [l, Log::open(f, "s".into())] {
            assert!(matches!(l.get(of).unwrap().kind, Kind::Files { count: 2, bytes: 20, .. }));
            assert_eq!(l.active(), [of]);
        }
    }
}
