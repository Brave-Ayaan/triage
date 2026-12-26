//! Questions to Windows Management Instrumentation, for what has no simpler documented function.

use windows::Win32::System::Com::*;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VariantToStringAlloc};
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, HSTRING, PCWSTR, Result};

/// One row for each object, with the wanted properties as text. Missing ones are empty.
/// Any failure gives an empty list. A broken WMI can hold this up for two minutes, so only threads
/// in the background ask.
pub fn query(space: &str, wql: &str, names: &[&str]) -> Vec<Vec<String>> {
    let go = || -> Result<Vec<Vec<String>>> {
        let mut out = Vec::new();
        // SAFETY: COM calls on interfaces owned by the windows crate, with valid out pointers. COM is
        // started for this thread; doing it twice is harmless.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let l: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let (none, flags) = (BSTR::new(), WBEM_FLAG_CONNECT_USE_MAX_WAIT.0);
            let s = l.ConnectServer(&BSTR::from(space), &none, &none, &none, flags, &none, None)?;
            let (level, act) = (RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE);
            CoSetProxyBlanket(&s, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, level, act, None, EOAC_NONE)?;
            let how = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
            let list = s.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), how, None)?;
            loop {
                let (mut row, mut n) = ([None], 0);
                // Five seconds, so a broken WMI cannot hold a screen forever.
                if list.Next(5000, &mut row, &mut n).is_err() || n == 0 {
                    return Ok(out);
                }
                let [Some(o)] = row else { return Ok(out) };
                let get = |p: &&str| {
                    let mut v = VARIANT::default();
                    let ok = o.Get(PCWSTR(HSTRING::from(*p).as_ptr()), 0, &mut v, None, None).is_ok();
                    if ok { text(&v) } else { String::new() }
                };
                out.push(names.iter().map(get).collect());
            }
        }
    };
    go().unwrap_or_default()
}

/// # Safety
/// `v` must be a valid variant.
unsafe fn text(v: &VARIANT) -> String {
    // SAFETY: Windows allocates the text, which is copied and then freed once.
    unsafe {
        let Ok(p) = VariantToStringAlloc(v) else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

/// The command line a process was started with. Empty when Windows does not show it.
pub fn command_line(pid: u32) -> String {
    let q = format!("SELECT CommandLine FROM Win32_Process WHERE ProcessId = {pid}");
    query(r"ROOT\CIMV2", &q, &["CommandLine"]).pop().and_then(|mut r| r.pop()).unwrap_or_default()
}

/// The same for every process at once, which takes hardly longer than for one.
pub fn command_lines() -> std::collections::HashMap<u32, String> {
    let rows = query(r"ROOT\CIMV2", "SELECT ProcessId, CommandLine FROM Win32_Process", &["ProcessId", "CommandLine"]);
    rows.into_iter().filter_map(|mut r| Some((r[0].parse().ok()?, r.remove(1)))).collect()
}

/// (address, name) of what Windows' own DNS cache knows right now. Nothing is looked up.
pub fn dns_cache() -> Vec<(String, String)> {
    let rows = query(r"ROOT\StandardCimv2", "SELECT Entry, Data, Type FROM MSFT_DNSClientCache", &["Data", "Entry", "Type"]);
    // 1 is an IPv4 address and 28 an IPv6 one. Other records name no address, and neither do failed lookups.
    let named = |r: &Vec<String>| matches!(r[2].as_str(), "1" | "28") && r[0].parse::<std::net::IpAddr>().is_ok();
    rows.into_iter().filter(named).map(|mut r| (r.remove(0), r.remove(0))).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_command_line_of_this_test() {
        assert!(super::command_line(std::process::id()).to_lowercase().contains("triage"));
        assert!(super::query(r"ROOT\CIMV2", "SELECT nonsense", &["x"]).is_empty());
        assert!(super::dns_cache().iter().all(|r| r.0.parse::<std::net::IpAddr>().is_ok()));
    }
}
