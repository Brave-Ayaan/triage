//! A small compression algorithm of the LZ77 family, built in so that every version of Windows does
//! the same work: runs of bytes that came up in the last 64 KB become (length, distance).

use crate::core::bench::Rng;

const TABLE: usize = 14;
/// Shorter repeats would take more room than the bytes themselves.
const LEAST: usize = 4;

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// The part of a length that did not fit into its half of the first byte.
fn rest(out: &mut Vec<u8>, mut n: usize) {
    while n >= 255 {
        out.push(255);
        n -= 255;
    }
    out.push(n as u8);
}

/// Bytes as they are, then a repeat. The last piece of the data has no repeat.
fn piece(out: &mut Vec<u8>, plain: &[u8], repeat: Option<(usize, usize)>) {
    let more = repeat.map_or(0, |r| r.0 - LEAST);
    out.push((plain.len().min(15) << 4 | more.min(15)) as u8);
    if plain.len() >= 15 {
        rest(out, plain.len() - 15);
    }
    out.extend_from_slice(plain);
    if let Some((_, back)) = repeat {
        out.extend_from_slice(&(back as u16).to_le_bytes());
        if more >= 15 {
            rest(out, more - 15);
        }
    }
}

pub fn pack(data: &[u8], out: &mut Vec<u8>) {
    out.clear();
    // Where each hash was seen last, plus one.
    let mut seen = [0u32; 1 << TABLE];
    let (mut i, mut from) = (0, 0);
    while i + LEAST <= data.len() {
        let w = word(data, i);
        let slot = &mut seen[(w.wrapping_mul(2_654_435_761) >> (32 - TABLE)) as usize];
        let old = std::mem::replace(slot, i as u32 + 1) as usize;
        if old == 0 || i + 1 - old > u16::MAX as usize || word(data, old - 1) != w {
            i += 1;
            continue;
        }
        let back = i + 1 - old;
        let more = data[i + LEAST..].iter().zip(&data[old - 1 + LEAST..]).take_while(|(a, b)| a == b).count();
        piece(out, &data[from..i], Some((LEAST + more, back)));
        i += LEAST + more;
        from = i;
    }
    piece(out, &data[from..], None);
}

/// `None` when the packed data is damaged, or would grow past `most`.
pub fn unpack(data: &[u8], out: &mut Vec<u8>, most: usize) -> Option<()> {
    out.clear();
    let mut at = 0;
    let length = |at: &mut usize, short: usize| {
        let mut n = short;
        if short == 15 {
            loop {
                let b = *data.get(*at)?;
                *at += 1;
                n += b as usize;
                if b < 255 {
                    break;
                }
            }
        }
        Some(n)
    };
    loop {
        let first = *data.get(at)? as usize;
        at += 1;
        let plain = length(&mut at, first >> 4)?;
        out.extend_from_slice(data.get(at..at.checked_add(plain)?)?);
        at += plain;
        if at == data.len() {
            return (out.len() <= most).then_some(());
        }
        let back = u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]) as usize;
        at += 2;
        let mut n = length(&mut at, first & 15)? + LEAST;
        if back == 0 || back > out.len() || out.len() + n > most {
            return None;
        }
        let start = out.len() - back;
        // A repeat may reach into itself. Then what is there already doubles until it is long enough.
        while n > 0 {
            let part = n.min(out.len() - start);
            out.extend_from_within(start..start + part);
            n -= part;
        }
    }
}

pub const SIZE: usize = 1 << 20;

/// Made-up text and tables, about as easy to compress as real files.
pub fn data() -> Vec<u8> {
    let mut r = Rng(2024);
    let words: Vec<Vec<u8>> = (0..600).map(|_| (0..2 + r.next() % 8).map(|_| b'a' + (r.next() % 26) as u8).collect()).collect();
    let mut out = Vec::with_capacity(SIZE + 64);
    while out.len() < SIZE {
        if r.next().is_multiple_of(8) {
            // A row of a table: a counter, a fixed field and a random number.
            out.extend_from_slice(&(out.len() as u32).to_le_bytes());
            out.extend_from_slice(&[0; 6]);
            out.extend_from_slice(&r.next().to_le_bytes()[..3]);
        } else {
            // Low numbers come more often, as common words do.
            let n = (r.next() % 600).min(r.next() % 600);
            out.extend_from_slice(&words[n as usize]);
            out.push(b' ');
        }
    }
    out.truncate(SIZE);
    out
}

pub fn sum(b: &[u8]) -> u64 {
    b.chunks(8).fold(b.len() as u64, |a, c| {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        (a.rotate_left(5) ^ u64::from_le_bytes(w)).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    })
}

/// The checksums of the data and of its packed form.
pub const PLAIN: u64 = 12_619_648_623_518_969_917;
pub const PACKED: u64 = 8_741_992_931_695_647_129;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_and_its_packed_form_are_fixed() {
        let (d, mut p, mut u) = (data(), Vec::new(), Vec::new());
        pack(&d, &mut p);
        assert_eq!((sum(&d), sum(&p)), (PLAIN, PACKED), "{} bytes", p.len());
        assert!((SIZE / 4..SIZE * 3 / 4).contains(&p.len()), "{}", p.len());
        unpack(&p, &mut u, SIZE).unwrap();
        assert!(u == d);
    }

    #[test]
    fn everything_comes_back() {
        let mut r = Rng(3);
        for n in (0..70).chain([254, 255, 256, 269, 270, 271, 4000, 200_000]) {
            // From one letter that repeats to random bytes.
            for letters in [1, 2, 5, 256] {
                let d: Vec<u8> = (0..n).map(|_| (r.next() % letters) as u8).collect();
                let (mut p, mut u) = (Vec::new(), Vec::new());
                pack(&d, &mut p);
                unpack(&p, &mut u, n).unwrap();
                assert!(u == d, "{n} bytes of {letters}");
                if n > 0 {
                    assert!(unpack(&p, &mut u, n - 1).is_none(), "longer than allowed");
                }
            }
        }
    }

    #[test]
    fn damaged_data_is_refused_and_never_read_past() {
        let (mut r, mut u) = (Rng(9), Vec::new());
        assert!(unpack(&[], &mut u, 9).is_none() && unpack(&[0x10], &mut u, 9).is_none());
        assert!(unpack(&[0x00, 5, 0], &mut u, 99).is_none(), "it points before the start");
        for _ in 0..20_000 {
            let d: Vec<u8> = (0..r.next() % 40).map(|_| r.next() as u8).collect();
            let _ = unpack(&d, &mut u, 1000);
            assert!(u.len() <= 1000 + d.len());
        }
    }
}
