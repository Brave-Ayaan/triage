//! Network adapters, traffic totals, open connections and DNS servers.

use super::power::parse_guid;
use super::{aligned, from_pwstr, reg, unwide, wide};
use crate::core::settings::Hive;
use crate::core::snapshot::Adapter;
use std::collections::HashSet;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::*;
use windows::core::PWSTR;

const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";

/// (bytes moved since boot, fastest link in bits per second) over connected physical adapters.
pub fn totals() -> (u64, u64) {
    each_physical(|r| (r.InOctets + r.OutOctets, r.ReceiveLinkSpeed)).into_iter().fold((0, 0), |a, b| (a.0 + b.0, a.1.max(b.1)))
}

fn each_physical<T>(f: impl Fn(&MIB_IF_ROW2) -> T) -> Vec<T> {
    let mut t = std::ptr::null_mut();
    // SAFETY: Windows allocates the table; it is read within `NumEntries` and freed once.
    unsafe {
        if GetIfTable2(&mut t).is_err() {
            return Vec::new();
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        const HARDWARE: u8 = 1;
        let out = rows
            .iter()
            .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & HARDWARE != 0)
            .filter(|r| r.OperStatus.0 == 1 && matches!(r.Type, 6 | 71))
            .map(f)
            .collect();
        FreeMibTable(t.cast());
        out
    }
}

/// Processes with at least one open TCP connection to another machine.
pub fn connected_pids() -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut size = 0;
    // SAFETY: the table is read within its own entry count, from an aligned buffer sized by the
    // first call (with room for new connections in between).
    unsafe {
        let af = AF_INET.0 as u32;
        GetExtendedTcpTable(None, &mut size, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
        size += 4096;
        let mut buf = aligned(size as usize);
        let p = buf.as_mut_ptr();
        if GetExtendedTcpTable(Some(p.cast()), &mut size, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) != 0 {
            return out;
        }
        let t = &*p.cast::<MIB_TCPTABLE_OWNER_PID>();
        for r in std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize) {
            if r.dwRemoteAddr != 0 && r.dwRemoteAddr & 0xff != 127 {
                out.insert(r.dwOwningPid);
            }
        }
    }
    out
}

pub fn adapters() -> Vec<Adapter> {
    let mut size = 64 * 1024;
    let mut buf = aligned(size as usize);
    let p = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut out = Vec::new();
    // SAFETY: Windows builds a linked list inside the aligned buffer, which outlives the walk.
    unsafe {
        if GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(p), &mut size) != 0 {
            return out;
        }
        let mut a = p.cast_const();
        while let Some(x) = a.as_ref() {
            a = x.Next;
            if !matches!(x.IfType, 6 | 71) {
                continue;
            }
            let guid = x.AdapterName.to_string().unwrap_or_default();
            let mut dns = Vec::new();
            let mut d = x.FirstDnsServerAddress.cast_const();
            while let Some(s) = d.as_ref() {
                d = s.Next;
                let sa = s.Address.lpSockaddr;
                if !sa.is_null() && (*sa).sa_family == AF_INET {
                    let ip = (*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                    dns.push(std::net::Ipv4Addr::from(ip.to_ne_bytes()).to_string());
                }
            }
            out.push(Adapter {
                name: from_pwstr(x.FriendlyName),
                desc: from_pwstr(x.Description),
                wifi: x.IfType == 71,
                up: x.OperStatus.0 == 1,
                link_mbps: if x.ReceiveLinkSpeed == u64::MAX { 0 } else { x.ReceiveLinkSpeed / 1_000_000 },
                dns,
                guid,
                ..Default::default()
            });
        }
    }
    // Keep adapters with a physical device behind them; that key also holds the power setting.
    for k in reg::subkeys(Hive::Machine, CLASS) {
        let key = format!(r"{CLASS}\{k}");
        let id = reg::text(Hive::Machine, &key, "NetCfgInstanceId");
        let physical = reg::dword(Hive::Machine, &key, "Characteristics").unwrap_or(0) & 4 != 0;
        if let Some(a) = out.iter_mut().find(|a| a.guid.eq_ignore_ascii_case(&id)).filter(|_| physical) {
            // PnPCapabilities 0x18 means "do not allow Windows to turn off this device".
            let caps = reg::dword(Hive::Machine, &key, "PnPCapabilities").unwrap_or(0);
            a.power_saving = Some(caps & 0x18 != 0x18);
            a.driver_key = key;
        }
    }
    out.retain(|a| !a.driver_key.is_empty());
    out
}

/// Sets IPv4 DNS servers ("1.1.1.1,1.0.0.1"), or automatic when empty.
pub fn set_dns(adapter: &str, servers: &str) -> Result<(), String> {
    let g = parse_guid(adapter).ok_or("unknown network adapter")?;
    let mut list = wide(servers);
    let s = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: DNS_SETTING_NAMESERVER as u64,
        NameServer: PWSTR(list.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: `s` and the string it points to outlive the call.
    unsafe { SetInterfaceDnsSettings(g, &s).ok().map_err(|e| e.message()) }
}

pub fn computer_name() -> String {
    unwide(&wide(std::env::var("COMPUTERNAME").unwrap_or_default()))
}
