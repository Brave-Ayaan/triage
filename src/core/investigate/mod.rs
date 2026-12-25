//! Investigate: watches everything that runs, finds what wastes work, and follows it to its cause.
//!
//! It knows no program by name. Everything comes from what programs do, from numbers in their own
//! settings files and scripts, and from debug information that is on this PC.

pub mod cadence;
pub mod configs;
pub mod edit;
pub mod export;
pub mod findings;
pub mod scripts;
pub mod survey;
pub mod trace;
pub mod trail;
pub mod watch;

use crate::core::config::Config;
use crate::core::elevate::{self, Action};
use crate::core::scan::Control;
use crate::win::symserver::Server;
use findings::Found;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How sure Triage is that it named the cause.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// One of several things that would explain it.
    #[default]
    Possible,
    /// It fits closely, but nobody saw the last step.
    Likely,
    /// Measured, or read, all the way.
    Certain,
}

impl Confidence {
    pub fn word(self) -> &'static str {
        match self {
            Confidence::Possible => "possible",
            Confidence::Likely => "likely",
            Confidence::Certain => "certain",
        }
    }
}

/// What the user wants to know.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub seconds: u32,
    /// Only the program this process belongs to, with every process of it.
    pub app: Option<u32>,
    /// Record Windows' own events too. Needs an administrator.
    pub deep: bool,
    /// The folder for symbols from Microsoft's server, when the user turned that on.
    pub online: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    /// Unix seconds.
    pub at: i64,
    pub app: Option<String>,
    /// What the deep trace was about, without its details.
    pub trace: Option<trace::Traced>,
    pub summary: String,
    /// (program, wakeups a minute), most first.
    pub wakers: Vec<(String, f32)>,
    pub findings: Vec<Found>,
    pub recording: watch::Recording,
    pub survey: survey::Survey,
    /// Seconds it took to work out the answer after the recording.
    pub thinking: f32,
}

pub enum Step {
    /// Windows asks for an administrator.
    Asking,
    /// Recording: the share that is done, and how many processes were seen.
    Watching(f32, usize),
    /// Working out what it means.
    Thinking(usize),
}

/// What `Step::Thinking` counts through.
pub const THINKING: [&str; 3] = ["the deep trace", "tasks, services and what keeps the PC awake", "settings files, scripts and functions"];

/// Findings that are followed to their cause. The others cost next to nothing.
const FOLLOWED: usize = 25;

/// When `ctl` says that nobody wants the result, it ends early with an empty report.
pub fn run(ask: &Ask, ctl: &'static Control, emit: &mut dyn FnMut(Step)) -> Report {
    let mut refused = None;
    if ask.deep {
        emit(Step::Asking);
        refused = elevate::connect().err();
    }
    let traced = Control::new();
    let tracer = (ask.deep && refused.is_none()).then(|| {
        // Longer than the recording here, which ends it.
        let step = Action::Trace { seconds: ask.seconds + 30 };
        std::thread::spawn(move || elevate::run(&Config::default(), vec![step], traced, &mut |_| ()))
    });
    let mut recording = watch::run(ask.seconds, ctl, &mut |f, n| emit(Step::Watching(f, n)));
    traced.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    if ctl.dropped() {
        // The helper ends its recording and deletes it by itself.
        return Report::default();
    }
    let begin = std::time::Instant::now();
    if tracer.is_some() {
        emit(Step::Thinking(0));
    }
    let trace = match tracer.map(|t| t.join()) {
        Some(Ok(Ok(mut r))) => {
            refused = r.lost.take().or_else(|| r.done.iter().find(|d| !d.ok).map(|d| d.message.clone()));
            r.traced
        }
        Some(Ok(Err(e))) => {
            refused = Some(e);
            None
        }
        _ => None,
    };
    if ctl.dropped() {
        return Report::default();
    }
    emit(Step::Thinking(1));
    let mut survey = survey::read();
    if let Some(t) = &trace {
        recording.deepen(t);
        survey.deepen(t);
    }
    survey.gaps.extend(refused.map(|e| format!("The deep trace did not work: {e}.")));
    let (mut summary, wakers) = findings::summary(&recording);
    let app = ask.app.and_then(|pid| recording.items.iter().find(|i| i.pid == pid)).map(|i| i.app.clone());
    if ask.app.is_some() {
        recording.items.retain(|i| Some(&i.app) == app.as_ref());
        recording.starts.retain(|s| recording.items.iter().any(|i| i.pid == s.0));
    }
    if ask.app.is_some() && recording.items.is_empty() {
        summary = "The program closed before the end, so there is nothing to tell about it.".into();
    }
    let mut list = findings::find(&recording, &survey, trace.as_ref(), ask.app.is_some());
    emit(Step::Thinking(2));
    let mut trail = trail::Trail::new(ask.online.clone().map(|dir| Server::new(dir, ctl)));
    for f in list.iter_mut().take(FOLLOWED).take_while(|_| !ctl.dropped()) {
        trail.follow(f, trace.as_ref());
    }
    Report {
        at: crate::win::now(),
        app,
        trace: trace.map(|t| trace::Traced { list: vec![], scripts: vec![], ..t }),
        summary,
        wakers,
        findings: list,
        recording,
        survey,
        thinking: begin.elapsed().as_secs_f32(),
    }
}
