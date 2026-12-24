//! The SMBIOS table: memory modules, maker, model and BIOS, without WMI.

use crate::core::snapshot::{MB, Module, Pc, Ram};
use windows::Win32::System::SystemInformation::*;

pub fn raw() -> Vec<u8> {
    let sig = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    // SAFETY: first call returns the size, second fills a buffer of that size.
    unsafe {
        let n = GetSystemFirmwareTable(sig, 0, None);
        let mut buf = vec![0u8; n as usize];
        GetSystemFirmwareTable(sig, 0, Some(&mut buf));
        buf
    }
}

struct Entry<'a> {
    kind: u8,
    data: &'a [u8],
    strings: Vec<String>,
}

impl Entry<'_> {
    fn u8(&self, i: usize) -> u8 {
        self.data.get(i).copied().unwrap_or(0)
    }
    fn u16(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.u8(i), self.u8(i + 1)])
    }
    fn u32(&self, i: usize) -> u32 {
        self.u16(i) as u32 | (self.u16(i + 2) as u32) << 16
    }
    fn text(&self, i: usize) -> String {
        let n = self.u8(i) as usize;
        self.strings.get(n.wrapping_sub(1)).cloned().unwrap_or_default()
    }
}

/// Splits the table into entries. Stops at the first malformed one.
fn entries(raw: &[u8]) -> Vec<Entry<'_>> {
    // The first 8 bytes are Windows' own header.
    let (mut t, mut out) = (raw.get(8..).unwrap_or(&[]), Vec::new());
    while t.len() >= 4 {
        let len = t[1] as usize;
        const END: u8 = 127;
        if len < 4 || len > t.len() || t[0] == END {
            break;
        }
        let tail = &t[len..];
        let Some(end) = tail.windows(2).position(|w| w == [0, 0]) else { break };
        let strings = tail[..end].split(|c| *c == 0).map(|s| String::from_utf8_lossy(s).trim().to_string()).collect();
        out.push(Entry { kind: t[0], data: &t[..len], strings });
        t = &tail[end + 2..];
    }
    out
}

/// The memory channel named by a slot, such as "A" for "DIMM_A1" or "Controller0-ChannelA-DIMM0".
/// Empty when the firmware uses other names.
fn channel(slot: &str, bank: &str) -> String {
    let t = format!("{slot} {bank}").to_uppercase();
    let after = |word: &str| {
        let rest = t[t.find(word)? + word.len()..].trim_start_matches([' ', '_', '-']);
        rest.chars().next().filter(char::is_ascii_alphanumeric)
    };
    if let Some(c) = after("CHANNEL") {
        return after("CONTROLLER").map(String::from).unwrap_or_default() + &c.to_string();
    }
    // "DIMM_A2": the letter is the channel, the number its slot. "DIMM 1" says nothing.
    let slot = slot.to_uppercase();
    let Some(i) = slot.rfind("DIMM") else { return String::new() };
    let mut rest = slot[i + 4..].trim_start_matches([' ', '_', '-']).chars();
    match (rest.next(), rest.next()) {
        (Some(c @ 'A'..='P'), None | Some('0'..='9')) => c.to_string(),
        _ => String::new(),
    }
}

pub fn parse(raw: &[u8]) -> (Pc, Ram) {
    let (mut pc, mut ram) = (Pc::default(), Ram::default());
    let all = entries(raw);
    // Memory that is not the PC's main memory, such as a cache or flash. Use 3 is main memory.
    let other: Vec<u16> = all.iter().filter(|e| e.kind == 16 && !matches!(e.u8(5), 0 | 3)).map(|e| e.u16(2)).collect();
    for e in all {
        match e.kind {
            17 if other.contains(&e.u16(4)) => {}
            0 => (pc.bios, pc.bios_date) = (e.text(5), e.text(8)),
            1 => (pc.maker, pc.model, pc.serial) = (e.text(4), e.text(5), e.text(7)),
            // Chassis types: portable, laptop, notebook, sub-notebook, tablet, convertible, detachable.
            3 => pc.laptop |= matches!(e.u8(5) & 0x7f, 8 | 9 | 10 | 14 | 30 | 31 | 32),
            17 => {
                ram.slots += 1;
                let size = match e.u16(12) {
                    0 | 0xffff => 0,
                    0x7fff => (e.u32(28) & 0x7fff_ffff) as u64 * MB,
                    n if n & 0x8000 != 0 => (n & 0x7fff) as u64 * 1024,
                    n => n as u64 * MB,
                };
                if size == 0 {
                    continue;
                }
                // 0xffff means the speed is in the extended field (SMBIOS 3.3).
                let speed = |short, long| match e.u16(short) {
                    0xffff => e.u32(long),
                    n => n as u32,
                };
                ram.modules.push(Module {
                    size,
                    kind: match e.u8(18) {
                        24 => "DDR3",
                        26 => "DDR4",
                        30 => "LPDDR4",
                        34 => "DDR5",
                        35 => "LPDDR5",
                        _ => "",
                    }
                    .into(),
                    rated: speed(21, 84),
                    configured: speed(32, 88),
                    slot: e.text(16),
                    channel: channel(&e.text(16), &e.text(17)),
                    // Form factor 11 is "row of chips": soldered, so it cannot be changed.
                    soldered: e.u8(14) == 11 || matches!(e.u8(18), 27..=30 | 35),
                });
            }
            _ => {}
        }
    }
    (pc, ram)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_from_slot_names() {
        for (slot, bank, want) in [
            ("Controller0-ChannelA-DIMM0", "BANK 0", "0A"),
            ("Controller1-ChannelA-DIMM0", "BANK 1", "1A"),
            ("DIMM_A2", "", "A"),
            ("DIMM B", "", "B"),
            ("DIMM 1", "P0 CHANNEL B", "B"),
            ("DIMM 1", "BANK 1", ""),
            ("DIMM", "BANK 1", ""),
        ] {
            assert_eq!(channel(slot, bank), want, "{slot} {bank}");
        }
    }

    fn entry(kind: u8, len: usize, set: &[(usize, &[u8])], strings: &[&str]) -> Vec<u8> {
        let mut e = vec![0u8; len];
        (e[0], e[1]) = (kind, len as u8);
        for (at, bytes) in set {
            e[*at..at + bytes.len()].copy_from_slice(bytes);
        }
        for s in strings {
            e.extend(s.as_bytes());
            e.push(0);
        }
        e.push(0);
        if strings.is_empty() {
            e.push(0);
        }
        e
    }

    #[test]
    fn parses_memory_and_model() {
        let mut t = vec![0u8; 8];
        t.extend(entry(1, 27, &[(4, &[1]), (5, &[2])], &["Contoso", "Book 5"]));
        t.extend(entry(3, 22, &[(5, &[10])], &[]));
        let stick = |slot| {
            entry(
                17,
                92,
                &[(12, &0x4000u16.to_le_bytes()), (16, &[1]), (18, &[34]), (21, &5600u16.to_le_bytes()), (32, &4800u16.to_le_bytes())],
                &[slot],
            )
        };
        t.extend(stick("DIMM A"));
        t.extend(stick("DIMM B"));
        t.extend(entry(17, 92, &[], &[]));
        let (pc, ram) = parse(&t);
        assert_eq!((pc.maker.as_str(), pc.model.as_str(), pc.laptop), ("Contoso", "Book 5", true));
        assert_eq!((ram.modules.len(), ram.slots), (2, 3));
        let m = &ram.modules[1];
        assert_eq!((m.size >> 30, m.kind.as_str(), m.rated, m.configured), (16, "DDR5", 5600, 4800));
        assert_eq!(m.slot, "DIMM B");
    }

    #[test]
    fn survives_garbage() {
        for n in 0..64 {
            parse(&vec![0xAB; n]);
            parse(&vec![0; n]);
        }
    }
}
