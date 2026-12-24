//! Services that start with Windows, and their start type.

use super::{aligned, from_pwstr, wide};
use windows::Win32::System::Services::*;
use windows::core::PCWSTR;

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> Result<Sc, String> {
    // SAFETY: null names mean this PC.
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access).map(Sc).map_err(|e| e.message()) }
}

fn open(name: &str, access: u32) -> Result<Sc, String> {
    let (m, w) = (manager(SC_MANAGER_CONNECT)?, wide(name));
    // SAFETY: NUL-terminated name.
    unsafe { OpenServiceW(m.0, PCWSTR(w.as_ptr()), access).map(Sc).map_err(|e| e.message()) }
}

#[derive(Debug, Clone)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub exe: String,
    pub start: u32,
}

fn config(name: &str) -> Result<Service, String> {
    let s = open(name, SERVICE_QUERY_CONFIG)?;
    // SAFETY: aligned buffer of the documented maximum size; strings are copied out of it.
    unsafe {
        let (mut buf, mut need) = (aligned(8192), 0);
        let p = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        QueryServiceConfigW(s.0, Some(p), 8192, &mut need).map_err(|e| e.message())?;
        Ok(Service {
            name: name.into(),
            title: from_pwstr((*p).lpDisplayName),
            exe: from_pwstr((*p).lpBinaryPathName),
            start: (*p).dwStartType.0,
        })
    }
}

pub fn start_type(name: &str) -> Result<u32, String> {
    Ok(config(name)?.start)
}

pub fn set_start_type(name: &str, start: u32) -> Result<(), String> {
    let s = open(name, SERVICE_CHANGE_CONFIG)?;
    let (none, keep) = (PCWSTR::null(), SERVICE_NO_CHANGE);
    // SAFETY: null strings mean "leave as is"; only the start type changes.
    unsafe {
        ChangeServiceConfigW(
            s.0,
            ENUM_SERVICE_TYPE(keep),
            SERVICE_START_TYPE(start),
            SERVICE_ERROR(keep),
            none,
            none,
            None,
            none,
            none,
            none,
            none,
        )
        .map_err(|e| e.message())
    }
}

/// Every normal (non-driver) service.
pub fn list() -> Vec<Service> {
    // SAFETY: the name is valid during the call.
    each(&|s| config(&unsafe { from_pwstr(s.lpServiceName) }).ok())
}

/// (process, title) of every service that runs now.
pub fn running() -> Vec<(u32, String)> {
    each(&|s| {
        let pid = s.ServiceStatusProcess.dwProcessId;
        // SAFETY: as above.
        (pid != 0).then(|| (pid, unsafe { from_pwstr(s.lpDisplayName) }))
    })
}

fn each<T>(get: &dyn Fn(&ENUM_SERVICE_STATUS_PROCESSW) -> Option<T>) -> Vec<T> {
    let Ok(m) = manager(SC_MANAGER_ENUMERATE_SERVICE) else { return Vec::new() };
    let (mut need, mut n, mut resume) = (0, 0, 0);
    // SAFETY: the buffer is the documented 256 KB maximum, aligned, and read within `n` entries.
    unsafe {
        let mut buf = aligned(256 * 1024);
        let mut out = Vec::new();
        // More than fits comes in several parts.
        loop {
            let r = EnumServicesStatusExW(
                m.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(&mut *std::ptr::slice_from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), 256 * 1024)),
                &mut need,
                &mut n,
                Some(&mut resume),
                PCWSTR::null(),
            );
            let part = std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize);
            out.extend(part.iter().filter_map(get));
            if r.is_ok() || n == 0 || resume == 0 {
                return out;
            }
        }
    }
}
