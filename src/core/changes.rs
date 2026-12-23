//! The changes log: one line for everything Triage ever changed, in `changes.jsonl`.

use super::paths::{append_line, read_lines};
use super::settings::{Setting, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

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
}

impl Log {
    pub fn open(file: PathBuf, session: String) -> Self {
        let records = read_lines(&file);
        Log { file, job: None, session, records }
    }

    /// Writes the record to disk before returning, so call this before making the change.
    pub fn add(&mut self, time: i64, fix: &str, kind: Kind) -> Result<u32, String> {
        // Another thread may have written since this log was opened, and ids must stay unique.
        static WRITING: Mutex<()> = Mutex::new(());
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        self.records = read_lines(&self.file);
        let id = self.records.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let job = *self.job.get_or_insert(id);
        let r = Record { id, session: self.session.clone(), time, job, fix: fix.into(), kind };
        append_line(&self.file, &r)?;
        self.records.push(r);
        Ok(id)
    }

    pub fn get(&self, id: u32) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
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
            .filter(|r| matches!(r.kind, Kind::Setting { .. } | Kind::Files { .. } | Kind::Permanent { .. }))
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

    fn pick(&self, f: impl Fn(&Record) -> bool) -> Vec<u32> {
        self.active().into_iter().filter(|i| self.get(*i).is_some_and(&f)).collect()
    }
}

impl Record {
    pub fn label(&self) -> &str {
        match &self.kind {
            Kind::Setting { label, .. } | Kind::Files { label, .. } | Kind::Permanent { label, .. } => label,
            Kind::Failed { error, .. } => error,
            Kind::Undone { .. } => "undone",
            Kind::Purged { .. } => "undo area emptied",
        }
    }
    /// "60 Hz → 180 Hz" or "214 files, 1.8 GB".
    pub fn detail(&self) -> String {
        match &self.kind {
            Kind::Setting { old_text, new_text, .. } => format!("{old_text} → {new_text}"),
            Kind::Files { count, bytes, .. } => {
                format!("{} · {}", super::fmt::count(*count as u64, "item"), super::fmt::size(*bytes))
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
}
