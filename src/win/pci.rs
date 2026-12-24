//! PCI Express devices: how fast their link runs, and when their driver changed.

use super::{unwide, wide};
use crate::core::snapshot::PciLink;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::{GUID, PCWSTR, w};

/// The PCI properties of `pciprop.h`. The `windows` crate files them under Wi-Fi, which Triage leaves out.
const fn pci(pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid }
}
const BASE_CLASS: DEVPROPKEY = pci(3);
const SUB_CLASS: DEVPROPKEY = pci(4);
const SPEED: DEVPROPKEY = pci(9);
const WIDTH: DEVPROPKEY = pci(10);
const MAX_SPEED: DEVPROPKEY = pci(11);
const MAX_WIDTH: DEVPROPKEY = pci(12);

fn property(node: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let (mut kind, mut n) = (DEVPROPTYPE::default(), 1024u32);
    let mut b = vec![0u8; n as usize];
    // SAFETY: the buffer and its size belong together.
    let r = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(b.as_mut_ptr()), &mut n, 0) };
    b.truncate(n as usize);
    (r == CR_SUCCESS).then_some(b)
}

fn number(node: u32, key: &DEVPROPKEY) -> Option<u32> {
    Some(u32::from_le_bytes(property(node, key)?.get(..4)?.try_into().ok()?))
}

fn text(node: u32, key: &DEVPROPKEY) -> String {
    let b = property(node, key).unwrap_or_default();
    unwide(&b.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
}

/// Every graphics chip and NVMe drive that is plugged into PCI Express.
fn nodes() -> Vec<(u32, bool)> {
    // PCI class 3 is a display, class 1 with subclass 8 an NVMe controller.
    let kind = |node| match (number(node, &BASE_CLASS)?, number(node, &SUB_CLASS)?) {
        (3, _) => Some((node, true)),
        (1, 8) => Some((node, false)),
        _ => None,
    };
    devices(w!("PCI"), CM_GETIDLIST_FILTER_ENUMERATOR).into_iter().filter_map(kind).collect()
}

/// (device, version) of every driver that is not from Microsoft, for devices that are there now.
pub fn drivers() -> Vec<(String, String)> {
    let driver = |node| {
        let maker = text(node, &DEVPKEY_Device_DriverProvider);
        let version = text(node, &DEVPKEY_Device_DriverVersion);
        let name = name(node).trim().to_string();
        (![&maker, &version, &name].iter().any(|s| s.is_empty()) && !maker.starts_with("Microsoft")).then_some((name, version))
    };
    devices(PCWSTR::null(), 0).into_iter().filter_map(driver).collect()
}

fn devices(filter: PCWSTR, flags: u32) -> Vec<u32> {
    let flags = flags | CM_GETIDLIST_FILTER_PRESENT;
    let mut n = 0;
    // SAFETY: the list is sized by the first call, and every id in it ends with a NUL.
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, filter, flags) != CR_SUCCESS {
            return vec![];
        }
        let mut b = vec![0u16; n as usize];
        if CM_Get_Device_ID_ListW(filter, &mut b, flags) != CR_SUCCESS {
            return vec![];
        }
        let ids = b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy);
        ids.filter_map(|id| {
            let (id, mut node) = (wide(id), 0);
            (CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS).then_some(node)
        })
        .collect()
    }
}

fn name(node: u32) -> String {
    let n = text(node, &DEVPKEY_Device_FriendlyName);
    if n.is_empty() { text(node, &DEVPKEY_Device_DeviceDesc) } else { n }
}

/// Links as Windows knows them. Chips inside the processor have none.
pub fn links() -> Vec<PciLink> {
    let link = |(node, gpu)| {
        let l = PciLink {
            name: name(node),
            gpu,
            speed: number(node, &SPEED)?,
            width: number(node, &WIDTH)?,
            max_speed: number(node, &MAX_SPEED)?,
            max_width: number(node, &MAX_WIDTH)?,
            ..Default::default()
        };
        (l.speed > 0 && l.width > 0 && l.max_speed > 0 && l.max_width > 0).then_some(l)
    };
    let mut v: Vec<PciLink> = nodes().into_iter().filter_map(link).collect();
    // Drives on Windows' own driver all have the same name.
    for i in 1..v.len() {
        let before = v[..i].iter().filter(|l| l.name == v[i].name || l.name.starts_with(&format!("{} (", v[i].name))).count();
        if before > 0 {
            v[i].name += &format!(" ({})", before + 1);
        }
    }
    v
}

/// (name, unix time) of the last driver installation of every graphics chip.
pub fn driver_changes() -> Vec<(String, i64)> {
    let when = |node| {
        let t = property(node, &DEVPKEY_Device_InstallDate)?;
        Some(super::filetime_to_unix(u64::from_le_bytes(t.get(..8)?.try_into().ok()?)))
    };
    nodes().into_iter().filter(|n| n.1).filter_map(|(n, _)| Some((name(n), when(n)?))).collect()
}

#[cfg(test)]
mod tests {
    /// Reads only.
    #[test]
    fn reads_the_links_of_this_pc() {
        for l in super::links() {
            assert!((1..=8).contains(&l.max_speed) && l.max_width <= 32 && !l.name.is_empty(), "{l:?}");
        }
        assert!(super::drivers().iter().all(|d| !d.0.is_empty() && !d.1.is_empty()));
        assert!(super::driver_changes().iter().all(|d| d.1 > 0));
    }
}
