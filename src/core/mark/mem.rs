//! Memory: how much moves a second, and how long one access takes for blocks of many sizes.

use super::{Fault, Outcome};
use crate::core::bench::Rng;
use crate::core::scan::Control;
use std::hint::black_box;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    Read,
    Write,
    Copy,
}

/// Memory for the test, or the reason why there is none. A plain `vec!` would end the program.
pub fn room<T: Clone + Default>(n: usize) -> Result<Vec<T>, Fault> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| Fault::No("Windows gave no memory for the test".into()))?;
    v.resize(n, T::default());
    Ok(v)
}

const STEP: u64 = 0x9E37_79B9_7F4A_7C15;
const PART: usize = 1 << 17;

/// Two blocks for each thread. The first one holds multiples of `STEP`, whose sum is known.
pub struct Blocks(Vec<(Vec<u64>, Vec<u64>)>);

impl Blocks {
    pub fn new(threads: usize, bytes: usize) -> Result<Self, Fault> {
        let one = |_| -> Result<_, Fault> {
            let mut a: Vec<u64> = room(bytes / 8 / threads)?;
            a.iter_mut().enumerate().for_each(|(i, x)| *x = (i as u64).wrapping_mul(STEP));
            // Windows hands out a page at its first write, and that must not count as a slow one. Zeros
            // may come without any write.
            let mut b: Vec<u64> = room(bytes / 8 / threads)?;
            b.fill(STEP);
            Ok((a, b))
        };
        Ok(Blocks((0..threads).map(one).collect::<Result<_, _>>()?))
    }

    /// GB a second, all threads together. A copied byte counts once.
    pub fn run(&mut self, way: Way, time: Duration, ctl: &Control) -> Outcome {
        let one = |(a, b): &mut (Vec<u64>, Vec<u64>)| {
            let n = a.len() as u64;
            let want = (n * (n - 1) / 2).wrapping_mul(STEP);
            let sum = |v: &[u64]| v.iter().fold(0u64, |s, x| s.wrapping_add(*x));
            let (start, mut passes, mut good) = (Instant::now(), 0u64, true);
            // Only whole passes, because only those have a known result.
            while passes == 0 || start.elapsed() < time {
                if ctl.cancelled() {
                    return Err(Fault::Stopped);
                }
                match way {
                    Way::Read => good &= black_box(&*a).chunks(PART).fold(0u64, |s, p| s.wrapping_add(sum(p))) == want,
                    Way::Write => black_box(&mut *b).chunks_mut(PART).for_each(|p| p.fill(passes ^ STEP)),
                    Way::Copy => black_box(&mut *b).chunks_mut(PART).zip(a.chunks(PART)).for_each(|(b, a)| b.copy_from_slice(a)),
                }
                passes += 1;
            }
            let rate = (passes * n * 8) as f64 / start.elapsed().as_secs_f64() / 1e9;
            good &= match way {
                Way::Read => true,
                Way::Write => b.iter().all(|x| *x == (passes - 1) ^ STEP),
                Way::Copy => a == b,
            };
            if good { Ok(rate) } else { Err(Fault::Wrong) }
        };
        std::thread::scope(|s| {
            let jobs: Vec<_> = self.0.iter_mut().map(|x| s.spawn(move || one(x))).collect();
            jobs.into_iter().map(|j| j.join().unwrap_or(Err(Fault::Stopped))).sum()
        })
    }
}

/// Block sizes in KB: 4, 6, 8, 12, 16, 24 and so on. Two steps for each doubling show the ends of the caches.
pub fn sizes(most_mb: u32) -> Vec<u32> {
    let all = (2..).flat_map(|p| [1u32 << p, 3 << (p - 1)]);
    all.take_while(|kb| *kb <= most_mb * 1024).collect()
}

/// One entry for each cache line of 64 bytes.
const LINE: usize = 16;

/// Puts one random cycle through the first `n` lines, so nobody can guess the next address.
fn cycle(v: &mut [u32], n: usize) {
    (0..n).for_each(|i| v[i * LINE] = i as u32);
    let mut r = Rng(7);
    // Sattolo's shuffle: unlike the usual one, it always gives a single cycle.
    for i in (1..n).rev() {
        v.swap(i * LINE, (r.next() % i as u64) as usize * LINE);
    }
}

/// Nanoseconds for one access in a block of `kb`. `v` is at least that large.
pub fn latency(v: &mut [u32], kb: u32, rounds: u32, time: Duration, ctl: &Control) -> Outcome {
    let n = kb as usize * 1024 / 64;
    cycle(v, n);
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let (start, mut at, mut hops) = (Instant::now(), 0u32, 0u64);
        while hops == 0 || start.elapsed() < time {
            // Small blocks go round often enough that looking at the clock costs nothing.
            for _ in 0..(1usize << 15).div_ceil(n) {
                if ctl.cancelled() {
                    return Err(Fault::Stopped);
                }
                for _ in 0..n {
                    at = v[at as usize * LINE];
                }
                hops += n as u64;
            }
        }
        best = best.min(start.elapsed().as_nanos() as f64 / hops as f64);
        // After whole cycles it is back at the start.
        if black_box(at) != 0 {
            return Err(Fault::Wrong);
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_is_checked() {
        let mut b = Blocks::new(2, 1 << 20).unwrap();
        for w in [Way::Read, Way::Write, Way::Copy] {
            assert!(b.run(w, Duration::from_millis(5), Control::new()).unwrap() > 0.0);
        }
        b.0[1].0[77] ^= 1;
        assert_eq!(b.run(Way::Read, Duration::from_millis(5), Control::new()), Err(Fault::Wrong), "one wrong bit");
        assert!(matches!(room::<u64>(usize::MAX / 16), Err(Fault::No(_))));
    }

    #[test]
    fn the_cycle_visits_every_line_once() {
        for n in [1usize, 2, 64, 1000] {
            let mut v = vec![0; n * LINE];
            cycle(&mut v, n);
            let (mut at, mut seen) = (0, vec![false; n]);
            for _ in 0..n {
                assert!(!std::mem::replace(&mut seen[at], true));
                at = v[at * LINE] as usize;
            }
            assert_eq!(at, 0);
        }
        // The path itself is fixed too.
        let mut v = vec![0; 64 * LINE];
        cycle(&mut v, 64);
        let sum = (0..64).fold(0u64, |a, i| a.rotate_left(5) ^ v[i * LINE] as u64);
        assert_eq!(sum, 8_929_250_465_616_432_223);
    }

    #[test]
    fn latency_is_measured_for_all_sizes() {
        assert_eq!(sizes(1), [4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024]);
        let mut v = vec![0; 256 * 1024 / 4];
        for kb in [4, 6, 256] {
            let ns = latency(&mut v, kb, 1, Duration::from_millis(2), Control::new()).unwrap();
            assert!(ns > 0.0 && ns < 10_000.0);
        }
    }
}
