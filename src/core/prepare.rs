//! What Windows needs long for, read once and kept while Triage runs, so a scan need not wait for it.
//! Whoever comes while it is being read waits for the same reading.

use super::config::Config;
use super::elevate;
use super::sleep::Locked;
use crate::win;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What happens, for the user to follow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Tell {
    /// This begins now, and what ran before is over.
    Step(String),
    /// What came out of it. It is over now.
    Note(String),
}

/// How old a reading may be, in seconds.
const FRESH: i64 = 3600;

#[derive(Default)]
struct State {
    got: Option<Locked>,
    /// Somebody reads now, and what happened so far.
    reading: bool,
    said: Vec<Tell>,
}

static STATE: Mutex<State> = Mutex::new(State { got: None, reading: false, said: Vec::new() });

fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Offers a reading from the last scan. It counts while it is fresh.
pub fn keep(l: Locked) {
    let mut s = lock(&STATE);
    if s.got.as_ref().is_none_or(|g| g.at < l.at) {
        s.got = Some(l);
    }
}

pub fn ready() -> bool {
    lock(&STATE).got.as_ref().is_some_and(|l| fresh(l, win::now()))
}

fn fresh(l: &Locked, now: i64) -> bool {
    (0..FRESH).contains(&(now - l.at)) && l.whole()
}

/// The battery and sleep reports only administrators can read. `background` gives way to everything
/// else that needs an administrator.
pub fn reports(cfg: &Config, background: bool, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(Tell)) -> Result<Locked, String> {
    shared(&STATE, win::now(), stop, tell, &mut |tell| elevate::reports(cfg, background, stop, tell))
}

type Read<'a> = &'a mut dyn FnMut(&mut dyn FnMut(Tell)) -> Result<Locked, String>;

fn shared(state: &Mutex<State>, now: i64, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(Tell), read: Read) -> Result<Locked, String> {
    let mut told = 0;
    loop {
        let news = {
            let mut s = lock(state);
            if let Some(l) = s.got.as_ref().filter(|l| fresh(l, now.max(l.at))) {
                let (l, rest) = (l.clone(), s.said.get(told..).unwrap_or_default().to_vec());
                drop(s);
                if told == 0 {
                    tell(Tell::Step("Battery and sleep reports".into()));
                    tell(Tell::Note(match (now - l.at) / 60 {
                        ..1 => "ready, read a moment ago".into(),
                        m => format!("ready, read {m} min ago"),
                    }));
                } else {
                    rest.into_iter().for_each(tell);
                }
                return Ok(l);
            }
            if !s.reading {
                (s.reading, s.said) = (true, vec![]);
                break;
            }
            s.said.get(told..).unwrap_or_default().to_vec()
        };
        told += news.len();
        news.into_iter().for_each(&mut *tell);
        if stop() {
            return Err("stopped".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = read(&mut |t| {
        lock(state).said.push(t.clone());
        tell(t);
    });
    let r = r.and_then(|l| if l.whole() { Ok(l) } else { Err("stopped".into()) });
    let mut s = lock(state);
    s.reading = false;
    if let Ok(l) = &r {
        s.got = Some(l.clone());
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    fn step(s: &str) -> Tell {
        Tell::Step(s.into())
    }

    /// The scan that starts while Triage prepares waits for the same reading and sees what happens.
    #[test]
    fn two_share_one_reading() {
        let state = Mutex::new(State::default());
        let reads = AtomicU32::new(0);
        let get = |now: i64, heard: &mut Vec<Tell>| {
            shared(&state, now, &|| false, &mut |t| heard.push(t), &mut |tell| {
                reads.fetch_add(1, Relaxed);
                tell(step("one"));
                std::thread::sleep(Duration::from_millis(300));
                tell(step("two"));
                Ok(Locked { at: now, ..Default::default() })
            })
        };
        std::thread::scope(|s| {
            let a = s.spawn(|| get(1000, &mut vec![]).unwrap());
            std::thread::sleep(Duration::from_millis(100));
            let mut heard = vec![];
            assert_eq!(get(1000, &mut heard).unwrap(), a.join().unwrap());
            assert_eq!(heard, [step("one"), step("two")]);
        });
        let mut heard = vec![];
        get(1000 + FRESH - 1, &mut heard).unwrap();
        assert!(matches!(&heard[1], Tell::Note(n) if n.contains("59 min")) && reads.load(Relaxed) == 1);
        get(1000 + FRESH, &mut vec![]).unwrap();
        assert_eq!(reads.load(Relaxed), 2);
    }

    /// Preparing gives way. The scan that waited for it then reads by itself.
    #[test]
    fn who_waits_takes_over() {
        let state = Mutex::new(State::default());
        std::thread::scope(|s| {
            let a = s.spawn(|| {
                shared(&state, 5, &|| false, &mut |_| (), &mut |_| {
                    std::thread::sleep(Duration::from_millis(200));
                    Ok(Locked { at: 5, gaps: vec![super::super::sleep::STOPPED.into()], ..Default::default() })
                })
            });
            std::thread::sleep(Duration::from_millis(80));
            assert!(shared(&state, 5, &|| true, &mut |_| (), &mut |_| panic!("somebody reads already")).is_err());
            let b = shared(&state, 5, &|| false, &mut |_| (), &mut |_| Ok(Locked { at: 5, ..Default::default() }));
            assert!(b.is_ok() && a.join().unwrap().is_err());
        });
    }
}
