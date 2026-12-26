//! The drive: in order and in random places, one request at a time and 32 at once.

use super::{Fault, Outcome};
use crate::core::bench::Rng;
use crate::core::fmt::size;
use crate::core::scan::Control;
use crate::win;
use crate::win::aio::{SECTOR, TempFile};
use std::path::Path;
use std::time::{Duration, Instant};

/// Reads and writes in order use blocks of this size, random ones single sectors.
const BLOCK: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    pub random: bool,
    pub write: bool,
    pub depth: usize,
}

pub struct Drive {
    file: TempFile,
    size: u64,
    /// What each block holds, before every sector gets its number. Random, so drives that compress
    /// cannot cheat.
    pattern: Vec<u8>,
}

/// The test must not fill the drive.
fn enough(free: u64, need: u64) -> Result<(), Fault> {
    let least = need * 4;
    if free >= least { Ok(()) } else { Err(Fault::No(format!("the drive test needs {} of free space", size(least)))) }
}

/// The number at the start of a sector tells it apart from every other one.
fn number(sector: u64) -> [u8; 8] {
    (sector + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes()
}

/// Fills `b` with what belongs at `at` in the file.
fn fill(b: &mut [u8], at: u64, pattern: &[u8]) {
    let from = at as usize % BLOCK;
    b.copy_from_slice(&pattern[from..from + b.len()]);
    b.chunks_mut(SECTOR).zip(at / SECTOR as u64..).for_each(|(s, n)| s[..8].copy_from_slice(&number(n)));
}

fn numbers_right(b: &[u8], at: u64) -> bool {
    b.chunks(SECTOR).zip(at / SECTOR as u64..).all(|(s, n)| s[..8] == number(n))
}

impl Drive {
    /// Makes the file in `folder` and writes all of it once.
    pub fn new(folder: &Path, size: u64, ctl: &Control) -> Result<Self, Fault> {
        let err = |e: &dyn std::fmt::Display| Fault::No(format!("the drive test could not start: {e}"));
        std::fs::create_dir_all(folder).map_err(|e| err(&e))?;
        enough(win::disks::space(&folder.display().to_string()).map_or(0, |s| s.0), size)?;
        let path = folder.join("triage-mark.tmp");
        // Windows deletes the file even when Triage crashes. Only a power cut can leave one behind, and
        // it goes here. While another Triage uses it, this fails and `create` says so.
        let _ = std::fs::remove_file(&path);
        let mut r = Rng(99);
        let pattern = (0..BLOCK / 8).flat_map(|_| r.next().to_le_bytes()).collect();
        let d = Drive { file: TempFile::create(&path).map_err(|e| err(&e.message()))?, size, pattern };
        d.pass(Way { random: false, write: true, depth: 4 }, (0, 1), Duration::MAX, ctl)?;
        Ok(d)
    }

    /// MB a second in the best of some rounds, which share the time. All writes together end after the
    /// size of the file, because every write wears a drive a little.
    pub fn run(&self, way: Way, rounds: u32, time: Duration, ctl: &Control) -> Outcome {
        let (mut round, time) = (0, time / rounds);
        super::best(rounds, || {
            round += 1;
            // A drive that just took a lot empties its fast cache first, and hardly writes meanwhile.
            let start = Instant::now();
            while way.write && start.elapsed() < time * 2 && !ctl.cancelled() {
                std::thread::sleep(Duration::from_millis(20).min(time));
            }
            self.pass(way, (round - 1, rounds), time, ctl)
        })
    }

    /// One round of several: its number and how many there are.
    fn pass(&self, way: Way, (round, rounds): (u32, u32), time: Duration, ctl: &Control) -> Outcome {
        let block = if way.random { SECTOR } else { BLOCK };
        let places = self.size / block as u64;
        let share = places / rounds as u64;
        let first = share * round as u64;
        // Each depth has its own places, so no cache of the drive knows them from the test before.
        let mut r = Rng(5 + way.depth as u64 + 100 * round as u64);
        let (mut asked, mut bytes, mut good) = (0u64, 0u64, true);
        // Getting the memory ready is not the drive's time.
        let mut start = None;
        // With one request at a time the drive waits while the next block is made and the last one is
        // checked.
        let own = std::cell::Cell::new(Duration::ZERO);
        let ours = |from: Instant| own.set(own.get() + if way.depth == 1 { from.elapsed() } else { Duration::ZERO });
        let mut next = |b: &mut [u8]| {
            let start = start.get_or_insert_with(Instant::now);
            if ctl.cancelled() || (asked > 0 && start.elapsed() >= time) || (way.write && asked >= share) {
                return None;
            }
            let at = if way.random { r.next() % places } else { (first + asked) % places } * block as u64;
            asked += 1;
            if way.write {
                let from = Instant::now();
                fill(b, at, &self.pattern);
                ours(from);
            }
            Some(at)
        };
        let mut done = |at: u64, b: &[u8]| {
            let from = Instant::now();
            bytes += b.len() as u64;
            good &= way.write || numbers_right(b, at);
            ours(from);
        };
        let r = self.file.run(way.write, way.depth, block, &mut next, &mut done);
        let seconds = start.map_or(0.0, |s| s.elapsed().saturating_sub(own.get()).as_secs_f64());
        if ctl.cancelled() {
            return Err(Fault::Stopped);
        }
        r.map_err(|e| Fault::No(format!("the drive reported an error: {}", e.message())))?;
        if good { Ok(bytes as f64 / 1e6 / seconds) } else { Err(Fault::Wrong) }
    }

    /// Reads the whole file and compares every byte. After any number of writes it holds the same.
    pub fn check(&self, ctl: &Control) -> Result<(), Fault> {
        let (blocks, mut at, mut good) = (self.size / BLOCK as u64, 0, true);
        let mut want = vec![0; BLOCK];
        let mut next = |_: &mut [u8]| {
            at += 1;
            (at <= blocks && !ctl.cancelled()).then(|| (at - 1) * BLOCK as u64)
        };
        let mut done = |at: u64, b: &[u8]| {
            fill(&mut want, at, &self.pattern);
            good &= b == want;
        };
        let r = self.file.run(false, 4, BLOCK, &mut next, &mut done);
        if ctl.cancelled() {
            return Err(Fault::Stopped);
        }
        r.map_err(|e| Fault::No(format!("the drive reported an error: {}", e.message())))?;
        if good { Ok(()) } else { Err(Fault::Wrong) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn all_ways_work_and_the_file_is_checked_and_gone() {
        let t = TempDir::new();
        // One that a power cut left behind.
        t.file("triage-mark.tmp", 9);
        let ctl = Control::new();
        let files = || std::fs::read_dir(t.path()).unwrap().count();
        let d = Drive::new(t.path(), 8 << 20, ctl).unwrap();
        for i in 0..8 {
            let way = Way { random: i & 1 == 1, write: i & 2 == 2, depth: if i & 4 == 4 { 32 } else { 1 } };
            assert!(d.run(way, 2, Duration::from_millis(20), ctl).unwrap() > 0.0, "{way:?}");
        }
        assert_eq!((d.check(ctl), files()), (Ok(()), 1));
        assert!(matches!(Drive::new(t.path(), 8 << 20, ctl), Err(Fault::No(_))), "a second one keeps off");
        // A sector in the wrong place is noticed, in the test and at the end.
        let mut once = Some(5 * SECTOR as u64);
        let wrong = |b: &mut [u8]| {
            fill(b, 9 * SECTOR as u64, &d.pattern);
            once.take()
        };
        d.file.run(true, 1, SECTOR, &mut { wrong }, &mut |_, _| ()).unwrap();
        assert_eq!(d.check(ctl), Err(Fault::Wrong));
        assert_eq!(d.run(Way { random: false, write: false, depth: 1 }, 1, Duration::from_millis(50), ctl), Err(Fault::Wrong));
        ctl.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(d.run(Way { random: true, write: false, depth: 32 }, 1, Duration::MAX, ctl), Err(Fault::Stopped));
        drop(d);
        assert_eq!(files(), 0);
    }

    #[test]
    fn a_full_drive_is_left_alone() {
        assert!(enough(3 << 30, 1 << 30).is_err() && enough(4 << 30, 1 << 30).is_ok());
    }

    #[test]
    fn the_content_is_fixed() {
        let mut r = Rng(99);
        let pattern: Vec<u8> = (0..BLOCK / 8).flat_map(|_| r.next().to_le_bytes()).collect();
        let mut b = vec![0; 2 * SECTOR];
        fill(&mut b, 3 * SECTOR as u64, &pattern);
        assert!(numbers_right(&b, 3 * SECTOR as u64) && !numbers_right(&b, 0));
        assert_eq!(super::super::lz::sum(&b), 16_690_902_063_135_402_788);
    }
}
