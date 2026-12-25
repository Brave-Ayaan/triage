//! Finds a steady rhythm in the moments something happened, such as "every 2.00 s".

use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cadence {
    /// Seconds from one beat to the next.
    pub period: f64,
    /// How far a beat is usually off, in seconds.
    pub spread: f64,
    /// How many beats were seen.
    pub beats: u32,
    /// From 0 to 1: how well a steady rhythm explains what was seen.
    pub sure: f32,
}

impl Cadence {
    /// "every 2.00 s", with as many digits as the measurement deserves.
    pub fn text(&self) -> String {
        match self.period {
            p if p < 0.095 => format!("about {:.0} times a second", 1.0 / p),
            p if p < 1.0 => format!("every {:.0} ms", p * 1000.0),
            p if p < 100.0 => format!("every {p:.2} s ±{:.2}", self.spread.max(0.01)),
            p => format!("every {:.1} min", p / 60.0),
        }
    }
    /// How far the true period may be away from the measured one.
    pub fn error(&self) -> f64 {
        // The spread of single beats averages out over the whole measurement.
        let n = self.beats.max(2) as f64;
        (self.spread * 3.5 / n.powf(1.5)).max(self.period * 0.002)
    }
}

/// How well the times fit a period: 1 when all lie on one grid, near 0 by chance.
fn fit(t: &[f64], p: f64) -> (f64, f64) {
    let (mut s, mut c) = (0.0, 0.0);
    for x in t {
        let (a, b) = (x / p * TAU).sin_cos();
        s += a;
        c += b;
    }
    (s.hypot(c) / t.len() as f64, s.atan2(c) / TAU * p)
}

/// The moments a run of activity begins. `gap` seconds of silence end a run.
pub fn onsets(times: &[f64], gap: f64) -> Vec<f64> {
    let mut last = f64::NEG_INFINITY;
    let mut out = Vec::new();
    for t in times {
        if t - last > gap {
            out.push(*t);
        }
        last = *t;
    }
    out
}

/// The step of the straight line through (place, moment), and how far the moments usually are from
/// it. Moments far off belong to something else and do not count.
fn line(on: &[(f64, f64, f64)]) -> Option<(f64, f64)> {
    let middle = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied()
    };
    let far = middle(on.iter().map(|o| o.2).collect())? * 3.0 + 1e-6;
    let v: Vec<_> = on.iter().filter(|o| o.2 <= far).collect();
    let n = v.len() as f64;
    let (mk, mt) = (v.iter().map(|o| o.0).sum::<f64>() / n, v.iter().map(|o| o.1).sum::<f64>() / n);
    let (top, low) = v.iter().fold((0.0, 0.0), |s, o| (s.0 + (o.0 - mk) * (o.1 - mt), s.1 + (o.0 - mk).powi(2)));
    let p = top / low;
    let spread = middle(v.iter().map(|o| (o.1 - mt - p * (o.0 - mk)).abs()).collect())?;
    (p > 0.0 && p.is_finite()).then_some((p, spread * 1.5))
}

/// The rhythm in moments sorted by time. `bin` is how exactly each moment is known.
///
/// Every distance between moments that are close to each other is tried as a period. Extra moments
/// in between and missing ones only lower the certainty.
pub fn find(times: &[f64], bin: f64) -> Option<Cadence> {
    const MOST: usize = 1500;
    let t = &times[..times.len().min(MOST)];
    if t.len() < 5 {
        return None;
    }
    let mut tries: Vec<f64> =
        (1..=6).flat_map(|k| t.windows(k + 1).take(150).map(move |w| w[k] - w[0])).filter(|d| *d > bin * 1.9 && *d > 0.0).collect();
    tries.sort_by(f64::total_cmp);
    tries.dedup_by(|a, b| (*a - *b).abs() < *b * 0.004);
    let n = t.len() as f64;
    let span = t[t.len() - 1] - t[0];
    let mut best: Option<(f64, Cadence)> = None;
    for guess in &tries {
        if span / guess < 4.0 {
            break;
        }
        // The guess is a little off, which adds up over many beats. So the fit starts with the first
        // few beats and follows with a finer step as more of them join.
        let (mut p, mut part) = (*guess, 8usize);
        loop {
            let some = &t[..part.min(t.len())];
            let len = (some[some.len() - 1] - some[0]).max(*guess);
            let step = p * p / len / 8.0;
            p = (-8..=8).map(|i| p + step * i as f64).filter(|p| *p > 0.0).max_by(|a, b| fit(some, *a).0.total_cmp(&fit(some, *b).0))?;
            if part >= t.len() {
                break;
            }
            part *= 2;
        }
        let (r, phase) = fit(t, p);
        // How many places on the grid something happened at. This tells 2 s from 1 s, which fits as well.
        let near = (p * 0.25).max(bin);
        // The closest moment to each place. (place, moment, distance)
        let mut on: Vec<(f64, f64, f64)> = Vec::new();
        for x in t {
            let k = ((x - phase) / p).round();
            let d = (x - phase - k * p).abs();
            match on.last_mut().filter(|l| l.0 == k) {
                Some(l) if l.2 > d => *l = (k, *x, d),
                Some(_) => {}
                None if d <= near => on.push((k, *x, d)),
                None => {}
            }
        }
        let hit = on.len() as u32;
        let (p, spread) = line(&on).unwrap_or((p, bin));
        let places = (span / p).round() + 1.0;
        let full = (hit as f64 / places).min(1.0);
        let own = (hit as f64 / n).min(1.0);
        // By chance the best of many tries fits this well.
        let luck = ((tries.len() as f64 * 100.0).ln() / n).sqrt();
        if hit < 5 || full < 0.6 || r < luck.min(0.95) {
            continue;
        }
        let sure = r * full * own.sqrt();
        let c = Cadence { period: p, spread, beats: hit, sure: sure as f32 };
        if sure >= 0.45 && best.is_none_or(|b| sure > b.0 + 0.02) {
            best = Some((sure, c));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same "random" numbers every time.
    pub struct Dice(pub u64);
    impl Dice {
        pub fn roll(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Beats seen through samples 0.1 s apart, with jitter, missing beats and extra ones.
    fn seen(p: f64, span: f64, jitter: f64, missing: f64, extra: usize, d: &mut Dice) -> Vec<f64> {
        let first = d.roll() * p;
        let mut t: Vec<f64> = (0..)
            .map(|i| first + p * i as f64)
            .take_while(|x| *x < span)
            .filter_map(|x| {
                let (gone, off) = (d.roll() < missing, (d.roll() - 0.5) * 2.0 * jitter);
                (!gone).then_some(x + off)
            })
            .collect();
        t.extend((0..extra).map(|_| d.roll() * span));
        t.iter_mut().for_each(|x| *x = (*x / 0.1).ceil() * 0.1);
        t.sort_by(f64::total_cmp);
        t.dedup();
        t
    }

    #[test]
    fn finds_known_periods() {
        let mut d = Dice(7);
        for p in [0.5, 0.75, 1.0, 1.5, 2.0, 3.3, 5.0, 10.0, 15.0] {
            for (jitter, missing, extra) in [(0.0, 0.0, 0), (0.02, 0.0, 0), (0.05, 0.1, 0), (0.02, 0.05, 6)] {
                // Twelve beats with gaps in them prove nothing.
                let (missing, extra) = if p < 10.0 { (missing, extra) } else { (0.0, 0) };
                let t = seen(p, 120.0, jitter, missing, extra, &mut d);
                let c = find(&t, 0.1).unwrap_or_else(|| panic!("{p} {jitter} {missing} {extra}: {t:?}"));
                assert!((c.period - p).abs() < p * 0.02, "{p} {jitter} {missing} {extra}: {c:?}");
                assert!(c.spread < 0.12, "{c:?}");
                if (missing, extra) == (0.0, 0) {
                    assert!(c.sure > 0.8 && (c.period - p).abs() <= c.error().max(p * 0.004), "{p}: {c:?}");
                }
            }
        }
    }

    #[test]
    fn noise_has_no_rhythm() {
        let mut d = Dice(99);
        let found = (0..60)
            .filter(|i| {
                let mut t: Vec<f64> = (0..(8 + i * 2)).map(|_| (d.roll() * 1200.0).floor() / 10.0).collect();
                t.sort_by(f64::total_cmp);
                t.dedup();
                find(&t, 0.1).is_some()
            })
            .count();
        assert!(found <= 2, "{found} of 60 noises look like a rhythm");
        assert!(find(&[], 0.1).is_none() && find(&[1.0; 9], 0.1).is_none());
    }

    #[test]
    fn a_burst_is_one_beat() {
        let raw: Vec<f64> = (0..40).flat_map(|i| [0.0, 0.1, 0.2, 0.3].map(|b| i as f64 * 3.0 + b)).collect();
        let c = find(&onsets(&raw, 0.25), 0.1).unwrap();
        assert!((c.period - 3.0).abs() < 0.02 && c.beats == 40, "{c:?}");
        assert_eq!((c.text().as_str(), Cadence { period: 0.5, ..c }.text().as_str()), ("every 3.00 s ±0.01", "every 500 ms"));
    }

    /// Exact times, as an event trace gives them, also for fast rhythms.
    #[test]
    fn exact_times_give_fast_periods() {
        let mut d = Dice(5);
        for p in [0.0156, 0.0333, 0.1, 0.25] {
            let t: Vec<f64> = (0..900).map(|i| i as f64 * p + d.roll() * p * 0.1).collect();
            let c = find(&t, p * 0.05).unwrap();
            assert!((c.period - p).abs() < p * 0.005, "{p}: {c:?}");
        }
    }
}
