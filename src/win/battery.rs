//! Battery capacity, wear and charge rate, from the battery driver.

use super::disks::ioctl;
use super::{Owned, aligned, from_pwstr, wide};
use crate::core::snapshot::Battery;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Power::*;
use windows::core::{PCWSTR, PWSTR};

fn device_path() -> Option<String> {
    // SAFETY: the device list is destroyed on every path; the detail buffer is aligned, sized by
    // the first call, and its cbSize is set as SetupAPI requires.
    unsafe {
        let flags = DIGCF_PRESENT | DIGCF_DEVICEINTERFACE;
        let set = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), PCWSTR::null(), None, flags).ok()?;
        let mut i = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        let path = SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, 0, &mut i).ok().and_then(|_| {
            let mut n = 0;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &i, None, 0, Some(&mut n), None);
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

/// The battery and its charge rate in mW (negative while discharging).
pub fn read() -> Option<(Battery, i32)> {
    let w = wide(device_path()?);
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
    let u = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let tag = u(&ioctl(&h, IOCTL_BATTERY_QUERY_TAG, &0u32.to_le_bytes(), 4)?, 0)?;
    // BATTERY_QUERY_INFORMATION { tag, level 0 = BatteryInformation, rate }.
    let ask = [tag, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    let info = ioctl(&h, IOCTL_BATTERY_QUERY_INFORMATION, &ask, 36)?;
    let ask = [tag, 0, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    let status = ioctl(&h, IOCTL_BATTERY_QUERY_STATUS, &ask, 16);
    let rate = status.and_then(|s| u(&s, 12)).unwrap_or(0) as i32;
    Some((
        Battery { design_mwh: u(&info, 12)?, full_mwh: u(&info, 16)?, cycles: u(&info, 32)? },
        // Windows reports an unknown rate as the smallest number.
        if rate == i32::MIN { 0 } else { rate },
    ))
}
