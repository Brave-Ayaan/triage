//! The connected Wi-Fi network and the other bands it offers.

use super::reg;
use crate::core::settings::Hive;
use crate::core::snapshot::Wifi;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;

struct Client(HANDLE);
impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: opened in `read`, closed once.
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

pub fn band(khz: u32) -> f32 {
    match khz {
        0..3_000_000 => 2.4,
        3_000_000..5_925_000 => 5.0,
        _ => 6.0,
    }
}

fn standard(phy: DOT11_PHY_TYPE) -> &'static str {
    match phy.0 {
        7 => "Wi-Fi 4",
        8 => "Wi-Fi 5",
        10 => "Wi-Fi 6",
        11 => "Wi-Fi 7",
        _ => "Wi-Fi",
    }
}

/// `None` without Wi-Fi, when not connected, or when Windows' location privacy setting hides it.
pub fn read() -> Option<Wifi> {
    // Opening the client on a PC without Wi-Fi can wait on a stopped service; skip it then.
    reg::dword(Hive::Machine, r"SYSTEM\CurrentControlSet\Services\WlanSvc", "Start").filter(|s| *s != 4)?;
    let (mut v, mut h) = (0, HANDLE::default());
    // SAFETY: lists are allocated by Windows, read within their own counts and freed once.
    unsafe {
        if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
            return None;
        }
        let c = Client(h);
        let mut list = std::ptr::null_mut();
        if WlanEnumInterfaces(c.0, None, &mut list) != 0 {
            return None;
        }
        let n = (*list).dwNumberOfItems as usize;
        let ids: Vec<_> = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), n).iter().map(|i| i.InterfaceGuid).collect();
        WlanFreeMemory(list.cast());

        ids.iter().find_map(|id| {
            let (mut len, mut p) = (0, std::ptr::null_mut());
            if WlanQueryInterface(c.0, id, wlan_intf_opcode_current_connection, None, &mut len, &mut p, None) != 0 {
                return None;
            }
            let a = (*p.cast::<WLAN_CONNECTION_ATTRIBUTES>()).wlanAssociationAttributes;
            WlanFreeMemory(p);
            let ssid = |s: &DOT11_SSID| s.ucSSID[..(s.uSSIDLength as usize).min(32)].to_vec();
            let mine = ssid(&a.dot11Ssid);

            let mut w = Wifi {
                ssid: String::from_utf8_lossy(&mine).into(),
                standard: standard(a.dot11PhyType).into(),
                link_mbps: a.ulRxRate / 1000,
                // Quality is 0 at -100 dBm and 100 at -50 dBm.
                dbm: a.wlanSignalQuality as i32 / 2 - 100,
                ..Default::default()
            };
            let mut bss = std::ptr::null_mut();
            if WlanGetNetworkBssList(c.0, id, None, dot11_BSS_type_any, false, None, &mut bss) == 0 {
                let n = (*bss).dwNumberOfItems as usize;
                for b in std::slice::from_raw_parts((*bss).wlanBssEntries.as_ptr(), n) {
                    let ghz = band(b.ulChCenterFrequency);
                    if b.dot11Bssid == a.dot11Bssid {
                        (w.band_ghz, w.dbm) = (ghz, b.lRssi);
                    } else if ssid(&b.dot11Ssid) == mine {
                        w.other_bands.push((ghz, b.lRssi));
                    }
                }
                WlanFreeMemory(bss.cast());
            }
            Some(w)
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bands() {
        assert_eq!(super::band(2_437_000), 2.4);
        assert_eq!(super::band(5_180_000), 5.0);
        assert_eq!(super::band(5_955_000), 6.0);
    }
}
