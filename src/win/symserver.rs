//! Symbols from Microsoft's public server. Only used when the user turns it on for one
//! investigation. What leaves the PC is the name of a Windows file and the number of its build.

use super::wide;
use crate::core::scan::Control;
use object::Object;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

/// Bytes one investigation loads at most.
const MOST: usize = 600 << 20;

/// The server, for one investigation.
pub struct Server {
    cache: PathBuf,
    left: usize,
    /// It did not answer once. Every further file would wait as long.
    gone: bool,
    ctl: &'static Control,
}

impl Server {
    pub fn new(cache: PathBuf, ctl: &'static Control) -> Self {
        Server { cache, left: MOST, gone: false, ctl }
    }

    /// The folder with the PDB of a module, loaded when it is not there yet. Only for Microsoft's own
    /// files: the server knows no others, and their names are nobody's business.
    pub fn fetch(&mut self, module: &Path) -> Option<PathBuf> {
        if !super::procs::describe(&module.to_string_lossy()).1.starts_with("Microsoft") {
            return None;
        }
        let (name, id) = build(module)?;
        let dir = self.cache.join(&name).join(&id);
        if !dir.join(&name).exists() {
            if self.gone || self.ctl.dropped() {
                return None;
            }
            let data = match get(&format!("/download/symbols/{name}/{id}/{name}"), self.left, self.ctl) {
                Ok(d) => d?,
                Err(()) => {
                    self.gone = true;
                    return None;
                }
            };
            self.left -= data.len();
            std::fs::create_dir_all(&dir).ok()?;
            crate::core::paths::replace_file(&dir.join(&name), &data).ok()?;
        }
        Some(dir)
    }
}

/// The name of the PDB a program was built with, and the number of that build.
fn build(module: &Path) -> Option<(String, String)> {
    let data = std::fs::read(module).ok()?;
    let f = object::File::parse(&*data).ok()?;
    let c = f.pdb_info().ok()??;
    let path = String::from_utf8_lossy(c.path()).into_owned();
    let name = path.rsplit(['\\', '/']).next()?.to_string();
    let safe = name.to_lowercase().ends_with(".pdb") && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    safe.then(|| (name, number(c.guid(), c.age())))
}

/// The build number as the server writes it: the parts of the GUID as numbers, then the age.
fn number(g: [u8; 16], age: u32) -> String {
    let a = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let (b, c) = (u16::from_le_bytes([g[4], g[5]]), u16::from_le_bytes([g[6], g[7]]));
    let rest: String = g[8..].iter().map(|x| format!("{x:02X}")).collect();
    format!("{a:08X}{b:04X}{c:04X}{rest}{age:X}")
}

struct Net(*mut c_void);
impl Drop for Net {
    fn drop(&mut self) {
        // SAFETY: a WinHTTP handle that is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// One file from the server, of up to `most` bytes. `None` when it does not have it or it is too big,
/// an error when it does not answer.
fn get(path: &str, most: usize, ctl: &Control) -> Result<Option<Vec<u8>>, ()> {
    let path = wide(path);
    let keep = |h: *mut c_void| if h.is_null() { Err(()) } else { Ok(Net(h)) };
    // SAFETY: strings end with a zero and outlive the calls, handles are closed by `Net`, and each
    // read says how much room there is.
    unsafe {
        let s = keep(WinHttpOpen(w!("Triage"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 5000, 5000, 10_000, 15_000).map_err(drop)?;
        let c = keep(WinHttpConnect(s.0, w!("msdl.microsoft.com"), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let r = WinHttpOpenRequest(
            c.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        let r = keep(r)?;
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(drop)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(drop)?;
        let number = |what: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            let what = what | WINHTTP_QUERY_FLAG_NUMBER;
            WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some((&raw mut v).cast()), &mut n, std::ptr::null_mut()).ok().map(|_| v)
        };
        if number(WINHTTP_QUERY_STATUS_CODE) != Some(200) || number(WINHTTP_QUERY_CONTENT_LENGTH).is_some_and(|n| n as usize > most) {
            return Ok(None);
        }
        let mut out = Vec::new();
        let mut part = vec![0u8; 1 << 16];
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n).map_err(drop)?;
            if n == 0 {
                return Ok(Some(out));
            }
            out.extend_from_slice(&part[..n as usize]);
            if out.len() > most || ctl.dropped() {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_build_as_the_server_does() {
        let g = [0xDC, 0x23, 0x1E, 0x49, 0x5B, 0xA6, 0x47, 0x0F, 0x8A, 0x1C, 1, 2, 3, 4, 5, 6];
        assert_eq!(number(g, 1), "491E23DCA65B0F478A1C0102030405061");
        let (name, id) = build(&crate::win::shell::system_exe("ntdll.dll")).unwrap();
        assert!(name.eq_ignore_ascii_case("ntdll.pdb") && id.len() >= 33, "{name} {id}");
        // Somebody else's program never leads to a request.
        let t = crate::testutil::TempDir::new();
        assert!(Server::new(t.path().into(), Control::new()).fetch(&std::env::current_exe().unwrap()).is_none());
    }
}
