//! The last minute: a few cheap numbers every tick, kept in memory only, and what they say about a
//! moment of lag.

use crate::core::fmt::{dec, size};
use crate::core::snapshot::Hold;
use std::collections::VecDeque;

const SECONDS: i64 = 60;
/// More than a minute can hold, so a clock that jumps cannot make it grow.
const MOST: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub time: i64,
    /// Percent of the whole processor.
    pub cpu: f32,
    /// The programs that used most of it.
    pub top: Vec<(String, f32)>,
    /// Bytes a second that programs read and wrote, and who did most of it.
    pub io: f32,
    pub io_top: Option<(String, f32)>,
    /// Bytes of memory that are free.
    pub free: u64,
    /// How far firmware lets the processor go, in percent.
    pub limit: f32,
    pub hold: Option<Hold>,
    pub temp: Option<f32>,
    /// Programs that started since the sample before.
    pub started: Vec<String>,
}

#[derive(Default)]
pub struct Ring(VecDeque<Sample>);

impl Ring {
    pub fn push(&mut self, s: Sample) {
        self.0.retain(|x| x.time <= s.time && x.time > s.time - SECONDS);
        if self.0.len() == MOST {
            self.0.pop_front();
        }
        self.0.push_back(s);
    }

    /// What happened in the last `secs` seconds before `now`, one line each, the most telling first.
    pub fn explain(&self, now: i64, secs: i64) -> Vec<String> {
        // A sample covers the time before it, so the first one that reaches into the window counts.
        let list: Vec<&Sample> = self.0.iter().filter(|s| s.time > now - secs && s.time <= now).collect();
        let Some(last) = list.last() else { return vec!["n/a: the watcher has no readings of that time yet".into()] };
        let mut out = Vec::new();
        let peak = |f: &dyn Fn(&Sample) -> f32| list.iter().map(|s| f(s)).fold(0.0, f32::max);
        let cpu = peak(&|s| s.cpu);
        let names = |s: &Sample| {
            let v: Vec<_> = s.top.iter().filter(|t| t.1 >= 1.0).map(|(n, c)| format!("{n} {}%", dec(*c as f64, 0))).collect();
            if v.is_empty() { String::new() } else { format!(": {}", v.join(", ")) }
        };
        let most = list.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)).unwrap_or(last);
        let busy = format!("processor up to {}% busy{}", dec(cpu as f64, 0), names(most));
        if cpu >= 50.0 {
            out.push(busy.clone());
        }
        if let Some(s) = list.iter().rev().find(|s| s.hold.is_some()) {
            let why = if s.hold == Some(Hold::Heat) { "heat" } else { "a power limit" };
            out.push(format!("processor held at {}% of its speed by {why}", dec(s.limit as f64, 0)));
        }
        let free = list.iter().map(|s| s.free).min().unwrap_or(0);
        if free > 0 && free < 1 << 30 {
            out.push(format!("memory almost full, {} free", size(free)));
        }
        if let Some(s) = list.iter().filter(|s| s.io >= 50e6).max_by(|a, b| a.io.total_cmp(&b.io)) {
            let who = s.io_top.as_ref().map_or(String::new(), |t| format!(", most by {}", t.0));
            out.push(format!("programs read and wrote {} a second{who}", size(s.io as u64)));
        }
        let mut started: Vec<&str> = list.iter().flat_map(|s| s.started.iter().map(String::as_str)).collect();
        started.sort_unstable();
        started.dedup();
        if !started.is_empty() {
            let more = if started.len() > 4 { format!(" and {} more", started.len() - 4) } else { String::new() };
            out.push(format!("started: {}{more}", started.iter().take(4).copied().collect::<Vec<_>>().join(", ")));
        }
        if let Some(t) = list.iter().filter_map(|s| s.temp).reduce(f32::max).filter(|t| *t >= 80.0) {
            out.push(format!("up to {}°C", dec(t as f64, 0)));
        }
        if out.is_empty() {
            out.push(format!("nothing stood out: {busy}"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calm(time: i64) -> Sample {
        Sample { time, cpu: 5.0, limit: 100.0, free: 8 << 30, ..Default::default() }
    }

    #[test]
    fn it_keeps_one_minute_and_no_more() {
        let mut r = Ring::default();
        for i in 0..100 {
            r.push(calm(i * 10));
        }
        assert_eq!((r.0.len(), r.0[0].time), (6, 940));
        // One that wakes for every event stays small too, and a clock set back starts over.
        (0..100).for_each(|_| r.push(calm(990)));
        assert_eq!(r.0.len(), MOST);
        r.push(calm(5));
        assert_eq!(r.0.len(), 1);
    }

    #[test]
    fn it_says_what_happened_before() {
        let mut r = Ring::default();
        assert!(r.explain(0, 30)[0].starts_with("n/a"));
        r.push(Sample { cpu: 100.0, top: vec![("old".into(), 90.0)], ..calm(100) });
        r.push(calm(140));
        assert_eq!(r.explain(140, 30), ["nothing stood out: processor up to 5% busy"]);
        r.push(Sample {
            cpu: 93.4,
            top: vec![("Updater".into(), 61.2), ("idle".into(), 0.4)],
            io: 210e6,
            io_top: Some(("Updater".into(), 200e6)),
            free: 300 << 20,
            limit: 61.0,
            hold: Some(Hold::Heat),
            temp: Some(97.0),
            started: vec!["Updater".into()],
            ..calm(150)
        });
        let e = r.explain(155, 30);
        assert_eq!(e[0], "processor up to 93% busy: Updater 61%");
        assert_eq!(e[1], "processor held at 61% of its speed by heat");
        assert!(e[2].contains("free") && e[3].ends_with("most by Updater") && e[4] == "started: Updater" && e[5].contains("97"), "{e:?}");
    }
}
