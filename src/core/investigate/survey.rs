//! What starts, repeats or keeps the PC awake, besides the programs that run right now.

use crate::win::{power, services, tasks, wmi};
use serde::{Deserialize, Serialize};

/// A scheduled task that runs again and again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Repeat {
    pub path: String,
    /// Seconds between two runs.
    pub every: u32,
    pub exe: String,
    pub arguments: String,
    pub on: bool,
    /// Unix seconds. 0 when it never ran.
    pub last: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Survey {
    /// (name, place, on)
    pub startup: Vec<(String, String, bool)>,
    /// (process, name) of the services that run.
    pub services: Vec<(u32, String)>,
    pub tasks: Vec<Repeat>,
    /// What Windows does by itself when something happens: (filter, question). `None` when Windows
    /// shows it only to administrators.
    pub subscriptions: Option<Vec<(String, String)>>,
    /// Something keeps the PC, or its screen, from going to sleep. `None` when Windows does not say.
    pub awake: Option<(bool, bool)>,
    /// Who does that. Only administrators may ask.
    pub requests: Option<Vec<String>>,
    /// What Triage could not look at, and why.
    pub gaps: Vec<String>,
}

pub fn read() -> Survey {
    let filters = wmi::query(r"ROOT\subscription", "SELECT Name, Query FROM __EventFilter", &["Name", "Query"]);
    let mut gaps = vec!["Watchers of folders: Windows has no way to list them.".to_string()];
    // Every Windows has at least its own filter, so an empty answer means it was refused.
    let subscriptions = (!filters.is_empty()).then(|| filters.into_iter().map(|mut r| (r.remove(0), r.remove(0))).collect());
    if subscriptions.is_none() {
        gaps.push("WMI subscriptions: Windows shows them only to administrators.".into());
    }
    let awake = power::kept_awake();
    if awake.is_some_and(|a| a.0 || a.1) {
        gaps.push("Who keeps the PC awake: only the deep trace can ask that.".into());
    }
    Survey {
        startup: crate::core::collect::startup().into_iter().map(|s| (s.name, s.place, s.on)).collect(),
        services: services::running(),
        tasks: tasks::repeating(),
        subscriptions,
        awake,
        requests: None,
        gaps,
    }
}

impl Survey {
    /// What only the elevated helper could ask.
    pub fn deepen(&mut self, t: &super::trace::Traced) {
        self.gaps.retain(|g| !g.starts_with("WMI") && !g.starts_with("Who"));
        self.requests = Some(t.requests.clone());
        self.subscriptions = Some(t.subscriptions.clone());
    }
}

/// Seconds in a time as Task Scheduler writes it, such as "PT5M" or "P1DT12H".
pub fn iso_seconds(s: &str) -> Option<u32> {
    let mut total = 0u32;
    let (mut n, mut time) = (String::new(), false);
    for c in s.strip_prefix('P')?.chars() {
        match c {
            'T' => time = true,
            '0'..='9' => n.push(c),
            _ => {
                let one = match (c, time) {
                    ('D', false) => 86_400,
                    ('W', false) => 604_800,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
                total = total.checked_add(n.parse::<u32>().ok()?.checked_mul(one)?)?;
                n.clear();
            }
        }
    }
    (total > 0 && n.is_empty()).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_times_of_tasks() {
        for (s, want) in [
            ("PT5M", Some(300)),
            ("PT1H30M", Some(5400)),
            ("P1D", Some(86_400)),
            ("P1DT1S", Some(86_401)),
            ("", None),
            ("PT", None),
            ("5M", None),
        ] {
            assert_eq!(iso_seconds(s), want, "{s}");
        }
    }

    #[test]
    fn reads_this_pc() {
        let s = read();
        assert!(!s.services.is_empty() && !s.gaps.is_empty());
        assert!(s.tasks.iter().all(|t| t.every > 0 && t.path.starts_with('\\')), "{:?}", s.tasks);
    }
}
