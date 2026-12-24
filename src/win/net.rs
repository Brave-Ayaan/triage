//! Network adapters, traffic totals, open connections and DNS servers.

use super::power::parse_guid;
use super::{aligned, from_pwstr, reg, system_dll, wide};
use crate::core::settings::Hive;
use crate::core::snapshot::Adapter;
use std::collections::HashMap;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::*;
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::core::{PCSTR, PWSTR};

const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";

/// Each connected physical adapter: (id, bytes received, bytes sent, link in bits per second).
pub fn totals() -> Vec<(u64, u64, u64, u64)> {
    // SAFETY: the id is a plain number, whichever way the union is read.
    each_physical(|r| (unsafe { r.InterfaceLuid.Value }, r.InOctets, r.OutOctets, r.ReceiveLinkSpeed))
}

fn each_physical<T>(f: impl Fn(&MIB_IF_ROW2) -> T) -> Vec<T> {
    let mut t = std::ptr::null_mut();
    // SAFETY: Windows allocates the table; it is read within `NumEntries` and freed once.
    unsafe {
        if GetIfTable2(&mut t).is_err() {
            return Vec::new();
        }
        let rows = std::slice::from_raw_parts((&raw const (*t).Table).cast::<MIB_IF_ROW2>(), (*t).NumEntries as usize);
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

/// How many connections to other machines each process has open: TCP over IPv4 and IPv6, and UDP sockets
/// that are not limited to this PC. UDP has no connections, so for those it is only a sign.
pub fn connections() -> HashMap<u32, u32> {
    let mut out: Vec<u32> = Vec::new();
    let (v4, v6) = (AF_INET.0 as u32, AF_INET6.0 as u32);
    // SAFETY: every row type matches the table class and address family it is read from.
    unsafe {
        let tcp = |af| move |p, n: *mut u32| GetExtendedTcpTable(p, n, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
        let udp = |af| move |p, n: *mut u32| GetExtendedUdpTable(p, n, false, af, UDP_TABLE_OWNER_PID, 0);
        let here4 = |ip: u32| ip & 0xff == 127;
        let here6 = |ip: &[u8; 16]| std::net::Ipv6Addr::from(*ip).is_loopback();
        let none = |ip: &[u8; 16]| *ip == [0; 16];
        let rows = table::<MIB_TCPROW_OWNER_PID>(tcp(v4));
        out.extend(rows.iter().filter(|r| r.dwRemoteAddr != 0 && !here4(r.dwRemoteAddr)).map(|r| r.dwOwningPid));
        let rows = table::<MIB_TCP6ROW_OWNER_PID>(tcp(v6));
        out.extend(rows.iter().filter(|r| !none(&r.ucRemoteAddr) && !here6(&r.ucRemoteAddr)).map(|r| r.dwOwningPid));
        let rows = table::<MIB_UDPROW_OWNER_PID>(udp(v4));
        out.extend(rows.iter().filter(|r| !here4(r.dwLocalAddr)).map(|r| r.dwOwningPid));
        let rows = table::<MIB_UDP6ROW_OWNER_PID>(udp(v6));
        out.extend(rows.iter().filter(|r| !here6(&r.ucLocalAddr)).map(|r| r.dwOwningPid));
    }
    let mut count = HashMap::new();
    out.into_iter().for_each(|p| *count.entry(p).or_default() += 1);
    count
}

/// The other ends of a process' TCP connections. UDP has none that Windows knows.
pub fn remotes(pid: u32) -> Vec<(std::net::IpAddr, u16)> {
    let port = |p: u32| u16::from_be(p as u16);
    let mut out: Vec<(std::net::IpAddr, u16)> = Vec::new();
    // SAFETY: every row type matches the table class and address family it is read from.
    unsafe {
        let tcp = |af| move |p, n: *mut u32| GetExtendedTcpTable(p, n, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
        let v4 = table::<MIB_TCPROW_OWNER_PID>(tcp(AF_INET.0 as u32));
        out.extend(v4.iter().filter(|r| r.dwOwningPid == pid).map(|r| (r.dwRemoteAddr.to_ne_bytes().into(), port(r.dwRemotePort))));
        let v6 = table::<MIB_TCP6ROW_OWNER_PID>(tcp(AF_INET6.0 as u32));
        out.extend(v6.iter().filter(|r| r.dwOwningPid == pid).map(|r| (r.ucRemoteAddr.into(), port(r.dwRemotePort))));
    }
    out.retain(|r| !r.0.is_loopback() && !r.0.is_unspecified());
    out
}

/// A table that starts with its number of rows.
///
/// # Safety
/// `get` must fill such a table with rows of type `T` and respect the size it is given.
unsafe fn table<T: Copy>(get: impl Fn(Option<*mut core::ffi::c_void>, *mut u32) -> u32) -> Vec<T> {
    let mut size = 0;
    get(None, &mut size);
    // Room for connections that open in between.
    size += 4096;
    let mut buf = aligned(size as usize);
    let p = buf.as_mut_ptr().cast::<u8>();
    if get(Some(p.cast()), &mut size) != 0 {
        return vec![];
    }
    // SAFETY: the buffer is aligned for `T` and at least as long as the table says.
    unsafe {
        let n = *p.cast::<u32>() as usize;
        let first = size_of::<u32>().next_multiple_of(align_of::<T>());
        std::slice::from_raw_parts(p.add(first).cast::<T>(), n).to_vec()
    }
}

pub fn adapters() -> Vec<Adapter> {
    let mut size = 64 * 1024;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    // SAFETY: Windows builds a linked list inside the aligned buffer, which outlives the walk.
    unsafe {
        // A second try has the size Windows asked for.
        let ok = (0..3).any(|_| {
            buf = aligned(size as usize);
            GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr().cast()), &mut size) == 0
        });
        if !ok {
            return out;
        }
        let mut a = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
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
            a.power_caps = caps;
            a.driver_key = key;
        }
    }
    out.retain(|a| !a.driver_key.is_empty());
    out
}

/// Sets IPv4 DNS servers ("1.1.1.1,1.0.0.1"), or automatic when empty. Looked up by name, because
/// Windows before version 2004 does not have it and would refuse to start the whole program.
pub fn set_dns(adapter: &str, servers: &str) -> Result<(), String> {
    let g = parse_guid(adapter).ok_or("unknown network adapter")?;
    let mut list = wide(servers);
    let s = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: DNS_SETTING_NAMESERVER as u64,
        NameServer: PWSTR(list.as_mut_ptr()),
        ..Default::default()
    };
    let dll = system_dll("iphlpapi.dll").ok_or("network settings are not available")?;
    // SAFETY: the export has exactly this signature; `s` and the string it points to outlive the call.
    unsafe {
        let f = GetProcAddress(dll, PCSTR(c"SetInterfaceDnsSettings".as_ptr().cast()))
            .ok_or("this needs Windows 10 version 2004 or newer. Change the DNS server in Settings, Network")?;
        let f: unsafe extern "system" fn(windows::core::GUID, *const DNS_INTERFACE_SETTINGS) -> u32 = std::mem::transmute(f);
        match f(g, &s) {
            0 => Ok(()),
            e => Err(windows::core::Error::from(windows::Win32::Foundation::WIN32_ERROR(e)).message()),
        }
    }
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}
