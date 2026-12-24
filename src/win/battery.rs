//! Battery capacity, wear and charge rate, from the battery driver.

use super::disks::ioctl;
use super::{Owned, aligned, from_pwstr, wide};
use crate::core::snapshot::Battery;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Power::*;
use windows::core::{PCWSTR, PWSTR};

fn device_path(index: u32) -> Option<String> {
    // SAFETY: the device list is destroyed on every path; the detail buffer is aligned, sized by
    // the first call, and its cbSize is set as SetupAPI requires.
    unsafe {
        let flags = DIGCF_PRESENT | DIGCF_DEVICEINTERFACE;
        let set = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), PCWSTR::null(), None, flags).ok()?;
        let mut i = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        let path = SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, index, &mut i).ok().and_then(|_| {
            let mut n = 0;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &i, None, 0, Some(&mut n), None);
            if (n as usize) < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                return None;
            }
            let mut buf = aligned(n as usize);
            let d = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*d).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            SetupDiGetDeviceInterfaceDetailW(set, &i, Some(d), n, None, None).ok()?;
            Some(from_pwstr(PWSTR((&raw mut (*d).DevicePath).cast())))
        });
        let _ = SetupDiDestroyDeviceInfoList(set);
        path
    }
}

/// All batteries of the PC added up, and their charge rate in mW (negative while discharging).
/// The rate is `None` when Windows does not know it.
pub fn read() -> Option<(Battery, Option<i32>)> {
    // An empty bay still has a path, so a gap does not end the list.
    let all: Vec<_> = (0..8).map_while(device_path).filter_map(one).collect();
    add(&all)
}

fn add(all: &[(Battery, Option<i32>)]) -> Option<(Battery, Option<i32>)> {
    let mut sum = all.first()?.clone();
    for (b, rate) in &all[1..] {
        sum.0.design_mwh += b.design_mwh;
        sum.0.full_mwh += b.full_mwh;
        sum.0.cycles = sum.0.cycles.max(b.cycles);
        sum.0.relative |= b.relative;
        sum.1 = sum.1.zip(*rate).map(|(a, b)| a + b);
    }
    Some(sum)
}

/// The battery's handle, and the number it has until it is taken out.
fn connect(path: String) -> Option<(Owned, u32)> {
    let w = wide(path);
    // SAFETY: NUL-terminated path; the handle is closed by `Owned`.
    let h = unsafe {
        Owned(
            CreateFileW(
                PCWSTR(w.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .ok()?,
        )
    };
    let tag = u32_at(&ioctl(&h, IOCTL_BATTERY_QUERY_TAG, &0u32.to_le_bytes(), 4)?, 0)?;
    Some((h, tag))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// Degrees Celsius of the warmest battery. Few batteries tell it.
pub fn temperature() -> Option<f32> {
    let one = |path| {
        let (h, tag) = connect(path)?;
        // BATTERY_QUERY_INFORMATION with level 2 = BatteryTemperature, in tenths of a kelvin.
        let ask = [tag, 2, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
        let c = u32_at(&ioctl(&h, IOCTL_BATTERY_QUERY_INFORMATION, &ask, 4)?, 0)? as f32 / 10.0 - 273.15;
        (1.0..100.0).contains(&c).then_some(c)
    };
    (0..8).map_while(device_path).filter_map(one).reduce(f32::max)
}

fn one(path: String) -> Option<(Battery, Option<i32>)> {
    let (h, tag) = connect(path)?;
    let u = u32_at;
    let ask = [tag, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    let info = ioctl(&h, IOCTL_BATTERY_QUERY_INFORMATION, &ask, 36)?;
    let ask = [tag, 0, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    let status = ioctl(&h, IOCTL_BATTERY_QUERY_STATUS, &ask, 16);
    let caps = u(&info, 0)?;
    const RELATIVE: u32 = 0x4000_0000;
    // An uninterruptible power supply on USB, not a laptop battery.
    const SHORT_TERM: u32 = 0x2000_0000;
    if caps & SHORT_TERM != 0 {
        return None;
    }
    let relative = caps & RELATIVE != 0;
    // Windows reports an unknown rate as the smallest number, and a relative one is not in milliwatts.
    let rate = status.and_then(|s| u(&s, 12)).map(|r| r as i32).filter(|r| *r != i32::MIN && !relative);
    // All bits set stands for "unknown".
    let known = |i| u(&info, i).filter(|v| *v != u32::MAX);
    Some((Battery { design_mwh: known(12)?, full_mwh: known(16)?, cycles: u(&info, 32)?, relative }, rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_batteries_add_up() {
        let b = |full_mwh, cycles| Battery { design_mwh: 50_000, full_mwh, cycles, relative: false };
        let (sum, rate) = add(&[(b(40_000, 90), Some(-3000)), (b(45_000, 20), Some(-2000))]).unwrap();
        assert_eq!((sum.design_mwh, sum.full_mwh, sum.cycles, rate), (100_000, 85_000, 90, Some(-5000)));
        assert_eq!(add(&[(b(1, 1), Some(5)), (b(1, 1), None)]).unwrap().1, None, "unknown stays unknown");
        assert!(add(&[]).is_none());
    }
}
