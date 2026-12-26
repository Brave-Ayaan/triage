//! Drives: size, type and health, through storage IOCTLs that need no admin rights.

use super::{Owned, aligned, wide};
use crate::core::snapshot::{Disk, DiskHealth, Volume};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::PCWSTR;

/// Opens a device for queries only (no read or write access).
pub fn open(path: &str) -> Option<Owned> {
    let w = wide(path);
    // SAFETY: the path is NUL-terminated; the handle is closed by `Owned`.
    unsafe {
        CreateFileW(PCWSTR(w.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None)
            .ok()
            .map(Owned)
    }
}

/// Sends one IOCTL with a byte buffer in and out. Returns the bytes Windows wrote.
pub fn ioctl(h: &Owned, code: u32, input: &[u8], out_len: usize) -> Option<Vec<u8>> {
    let mut out = aligned(out_len);
    let mut got = 0;
    // SAFETY: both buffers are passed with their real sizes.
    unsafe {
        DeviceIoControl(
            h.0,
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            input.len() as u32,
            Some(out.as_mut_ptr().cast()),
            out_len as u32,
            Some(&mut got),
            None,
        )
        .ok()?;
    }
    let bytes: Vec<u8> = out.iter().flat_map(|w| w.to_le_bytes()).take(got as usize).collect();
    Some(bytes)
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn query(h: &Owned, property: i32, extra: &[u8], out: usize) -> Option<Vec<u8>> {
    let mut q = [property.to_le_bytes(), 0i32.to_le_bytes()].concat();
    q.extend(extra);
    q.resize(q.len().max(12), 0);
    ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q, out)
}

/// The NVMe SMART / health log page (512 bytes), as laid out in the NVMe specification.
fn parse_nvme(log: &[u8]) -> Option<DiskHealth> {
    if log.len() < 512 {
        return None;
    }
    let units = u64::from_le_bytes(log[48..56].try_into().ok()?);
    let kelvin = u16::from_le_bytes([log[1], log[2]]);
    if kelvin == 0 {
        return None;
    }
    Some(DiskHealth {
        // Bit 1 only means "too warm". The others are spare space, errors, read-only and backup power.
        critical: log[0] & !2 != 0,
        hot: log[0] & 2 != 0,
        spare_min: log[4] as u32,
        temp_c: kelvin as f32 - 273.0,
        spare_pct: log[3] as u32,
        used_pct: log[5] as u32,
        // One unit is 1000 blocks of 512 bytes.
        written_tb: (units as f64 * 512_000.0 / 1e12) as f32,
    })
}

fn nvme_health(h: &Owned) -> Option<DiskHealth> {
    const DEVICE_PROTOCOL_SPECIFIC: i32 = 50;
    const PROTOCOL_NVME: u32 = 3;
    const LOG_PAGE: u32 = 2;
    const HEALTH_LOG: u32 = 2;
    const HEADER: u32 = 40;
    let ask: Vec<u8> = [PROTOCOL_NVME, LOG_PAGE, HEALTH_LOG, 0, HEADER, 512, 0, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut extra = ask;
    extra.resize(HEADER as usize + 512, 0);
    let out = query(h, DEVICE_PROTOCOL_SPECIFIC, &extra, 8 + HEADER as usize + 512)?;
    parse_nvme(out.get(8 + HEADER as usize..)?)
}

/// Whether the name is one that virtual machines give their drives.
fn made_up(model: &str) -> bool {
    let m = model.to_lowercase();
    ["vmware", "vbox", "qemu", "virtual", "virtio"].iter().any(|v| m.contains(v))
}

#[allow(non_upper_case_globals)] // Windows' own names in the match below.
pub fn list() -> Vec<Disk> {
    let mut out = Vec::new();
    for index in 0..32 {
        let Some(h) = open(&format!(r"\\.\PhysicalDrive{index}")) else { continue };
        let Some(d) = query(&h, StorageDeviceProperty.0, &[], 1024) else { continue };
        let text = |off: usize| {
            let at = u32_at(&d, off).unwrap_or(0) as usize;
            let s = d.get(at..).filter(|_| at > 0).unwrap_or(&[]);
            String::from_utf8_lossy(s.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string()
        };
        let bus_id = u32_at(&d, 28).unwrap_or(0) as i32;
        let bus = match STORAGE_BUS_TYPE(bus_id) {
            BusTypeNvme => "NVMe",
            BusTypeSata | BusTypeAta => "SATA",
            BusTypeUsb => "USB",
            BusTypeSd | BusTypeMmc => "eMMC/SD",
            BusTypeRAID => "RAID",
            BusTypeVirtual | BusTypeFileBackedVirtual | BusTypeSpaces => "virtual",
            _ => "",
        };
        // DEVICE_SEEK_PENALTY_DESCRIPTOR: a drive with moving parts has a seek penalty.
        let ssd = query(&h, StorageDeviceSeekPenaltyProperty.0, &[], 12).and_then(|b| b.get(8).map(|x| *x == 0));
        let model = format!("{} {}", text(12), text(16)).trim().to_string();
        // Behind a RAID controller or in a virtual machine "slow" says nothing about the real drive.
        let ssd = ssd.filter(|x| *x || !(matches!(bus, "RAID" | "virtual") || made_up(&model)));
        let geometry = ioctl(&h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256);
        let size = geometry.and_then(|b| Some(u64::from_le_bytes(b.get(24..32)?.try_into().ok()?)));
        out.push(Disk { index, model, bus: bus.into(), ssd, size: size.unwrap_or(0), health: nvme_health(&h) });
    }
    out
}

/// How many names (hard links) a file has.
pub fn links(path: &std::path::Path) -> Option<u32> {
    Some(file_info(path)?.nNumberOfLinks)
}

/// The drive and the number of a file. Two paths with the same ones are one file.
pub fn file_id(path: &std::path::Path) -> Option<(u32, u32, u32)> {
    let i = file_info(path)?;
    Some((i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow))
}

fn file_info(path: &std::path::Path) -> Option<BY_HANDLE_FILE_INFORMATION> {
    let o = crate::core::delete::open_no_follow(path).ok()?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: open handle and a valid out pointer.
    unsafe { GetFileInformationByHandle(o.handle(), &mut i).ok()? };
    Some(i)
}

/// Degrees Celsius of the drive Windows is on.
pub fn system_temp() -> Option<f32> {
    temp(&std::env::var("SystemDrive").unwrap_or("C:".into()))
}

/// "D:" for a folder on that drive, also when a link leads there.
pub fn drive_of(folder: &std::path::Path) -> Option<String> {
    use std::path::{Component, Prefix};
    match folder.canonicalize().ok()?.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::VerbatimDisk(c) | Prefix::Disk(c) => Some(format!("{}:", c as char)),
            _ => None,
        },
        _ => None,
    }
}

/// Degrees Celsius of the drive with this letter, such as "C:".
pub fn temp(drive: &str) -> Option<f32> {
    let number = ioctl(&open(&format!(r"\\.\{drive}"))?, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12)?;
    let h = open(&format!(r"\\.\PhysicalDrive{}", u32_at(&number, 4)?))?;
    // STORAGE_TEMPERATURE_DATA_DESCRIPTOR: the first sensor's value is at 26.
    let other = || {
        let b = query(&h, StorageDeviceTemperatureProperty.0, &[], 256)?;
        (*b.get(12)? > 0).then_some(i16::from_le_bytes(b.get(26..28)?.try_into().ok()?) as f32)
    };
    nvme_health(&h).map(|x| x.temp_c).or_else(other).filter(|c| (1.0..120.0).contains(c))
}

/// (device, drive) of every drive letter, such as ("\Device\HarddiskVolume3", "C:").
pub fn devices() -> Vec<(String, String)> {
    let one = |c: char| {
        let drive = format!("{c}:");
        let name = super::wide(&drive);
        let mut b = [0u16; 512];
        // SAFETY: the name ends with a zero, and the buffer knows its size.
        let n = unsafe { QueryDosDeviceW(windows::core::PCWSTR(name.as_ptr()), Some(&mut b)) };
        (n > 0).then(|| (super::unwide(&b), drive))
    };
    ('A'..='Z').filter_map(one).collect()
}

/// Free and total bytes of the volume holding `path`.
pub fn space(path: &str) -> Option<(u64, u64)> {
    let (w, mut free, mut total) = (wide(path), 0, 0);
    // SAFETY: valid out pointers and a NUL-terminated path.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), None, Some(&mut total), Some(&mut free)).ok()? };
    Some((free, total))
}

/// Whether a drive is built in, or a USB hard drive.
pub fn fixed(letter: char) -> bool {
    const DRIVE_FIXED: u32 = 3;
    let w = wide(format!("{letter}:\\"));
    // SAFETY: the path is NUL-terminated.
    unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) == DRIVE_FIXED }
}

/// Local drives: no network, USB sticks or DVDs. USB hard drives are marked `external`.
pub fn volumes() -> Vec<Volume> {
    let system = std::env::var("SystemDrive").unwrap_or("C:".into());
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            let root = format!("{letter}:\\");
            if !fixed(letter) {
                return None;
            }
            let (free, total) = space(&root)?;
            let h = open(&format!(r"\\.\{letter}:"));
            let disk = h.as_ref().and_then(|h| ioctl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12)).and_then(|b| u32_at(&b, 4));
            // Windows calls USB hard drives "fixed", but they get unplugged like a stick.
            let bus = h.as_ref().and_then(|h| query(h, StorageDeviceProperty.0, &[], 1024)).and_then(|d| u32_at(&d, 28));
            let external = bus.is_some_and(|b| [BusTypeUsb, BusTypeSd, BusTypeMmc].contains(&STORAGE_BUS_TYPE(b as i32)));
            Some(Volume { letter, total, free, disk, system: system.starts_with(letter), external })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_nvme_health_log() {
        let mut log = vec![0u8; 512];
        log[1..3].copy_from_slice(&(273u16 + 45).to_le_bytes());
        log[3] = 100;
        log[5] = 2;
        log[48..56].copy_from_slice(&60_000_000u64.to_le_bytes());
        let h = super::parse_nvme(&log).unwrap();
        assert_eq!((h.temp_c, h.spare_pct, h.used_pct, h.critical), (45.0, 100, 2, false));
        assert!((h.written_tb - 30.72).abs() < 0.01);
        log[0] = 2;
        let h = super::parse_nvme(&log).unwrap();
        assert!(h.hot && !h.critical, "warm is not broken");
        assert!(super::parse_nvme(&[0; 512]).is_none(), "an empty log is not a healthy drive");
    }
}
