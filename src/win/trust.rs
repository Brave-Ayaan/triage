//! Digital signatures: who made a program, and whether it was changed since.

use super::{unwide, wide};
use serde::Serialize;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::Catalog::*;
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::*;
use windows::core::{PCWSTR, w};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Signature {
    /// Valid, and whose it is.
    Valid(String),
    /// There is one, but it does not fit the file, or somebody took the trust back.
    Broken,
    /// There is one, from a maker this PC does not know.
    Stranger,
    Missing,
    /// The file could not be read.
    Unknown,
}

/// What Windows says about a signature that is not valid.
fn bad(code: i32) -> Signature {
    match code as u32 {
        // TRUST_E_BAD_DIGEST, TRUST_E_EXPLICIT_DISTRUST, CERT_E_REVOKED
        0x8009_6010 | 0x800B_0111 | 0x800B_010C => Signature::Broken,
        // CERT_E_UNTRUSTEDROOT, CERT_E_CHAINING, CERT_E_UNTRUSTEDCA, CERT_E_EXPIRED
        0x800B_0109 | 0x800B_010A | 0x800B_0112 | 0x800B_0101 => Signature::Stranger,
        _ => Signature::Unknown,
    }
}

const NOT_SIGNED: i32 = 0x800B_0100u32 as i32;

/// Checks the signature inside the file, then Windows' list of signed files. Asks no server, so a
/// certificate that was called back later is not noticed.
pub fn check(path: &str) -> Signature {
    // A server that does not answer would hold this up.
    if path.is_empty() || path.starts_with(r"\\") {
        return Signature::Unknown;
    }
    let name = wide(path);
    let mut file =
        WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let inside = verify(WTD_CHOICE_FILE, WINTRUST_DATA_0 { pFile: &mut file });
    match inside {
        Err(NOT_SIGNED) => catalog(path, &name).unwrap_or(Signature::Missing),
        Err(_) if std::fs::File::open(path).is_err() => Signature::Unknown,
        Err(e) => bad(e),
        Ok(who) => Signature::Valid(who),
    }
}

fn verify(kind: WINTRUST_DATA_UNION_CHOICE, what: WINTRUST_DATA_0) -> Result<String, i32> {
    let mut d = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: kind,
        Anonymous: what,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `d` and what it points to outlive both calls. The second call frees the state of the
    // first, and the name is copied before that.
    unsafe {
        let r = WinVerifyTrust(HWND::default(), &mut action, (&raw mut d).cast());
        let who = if r == 0 { signer(d.hWVTStateData) } else { String::new() };
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut d).cast());
        if r == 0 { Ok(who) } else { Err(r) }
    }
}

/// # Safety
/// `state` must come from a successful `WinVerifyTrust` that was not closed yet.
unsafe fn signer(state: HANDLE) -> String {
    // SAFETY: Windows owns these structures until the state is closed; null is checked at each step.
    unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return String::new();
        }
        let s = WTHelperGetProvSignerFromChain(data, 0, false, 0);
        if s.is_null() || (*s).csCertChain == 0 || (*s).pasCertChain.is_null() {
            return String::new();
        }
        let mut b = [0u16; 256];
        CertGetNameStringW((*(*s).pasCertChain).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut b));
        unwide(&b)
    }
}

/// Most files of Windows carry no signature themselves. A signed catalog lists their hashes.
fn catalog(path: &str, name: &[u16]) -> Option<Signature> {
    use std::os::windows::io::AsRawHandle;
    let f = std::fs::File::open(path).ok()?;
    let h = HANDLE(f.as_raw_handle());
    let mut admin = 0isize;
    // SAFETY: every handle is released before returning; buffers are passed with their size.
    unsafe {
        CryptCATAdminAcquireContext2(&mut admin, None, w!("SHA256"), None, None).ok()?;
        let look = || {
            let (mut hash, mut n) = ([0u8; 64], 64u32);
            CryptCATAdminCalcHashFromFileHandle2(admin, h, &mut n, Some(hash.as_mut_ptr()), None).ok()?;
            let hash = &mut hash[..n as usize];
            let found = CryptCATAdminEnumCatalogFromHash(admin, hash, None, None);
            if found == 0 {
                return None;
            }
            let mut info = CATALOG_INFO { cbStruct: size_of::<CATALOG_INFO>() as u32, ..Default::default() };
            let ok = CryptCATCatalogInfoFromContext(found, &mut info, 0).is_ok();
            let _ = CryptCATAdminReleaseCatalogContext(admin, found, 0);
            ok.then_some(())?;
            let tag = wide(hash.iter().map(|b| format!("{b:02X}")).collect::<String>());
            let mut c = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(tag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(name.as_ptr()),
                hMemberFile: h,
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: n,
                hCatAdmin: admin,
                ..Default::default()
            };
            let r = verify(WTD_CHOICE_CATALOG, WINTRUST_DATA_0 { pCatalog: &mut c });
            Some(r.map_or_else(bad, Signature::Valid))
        };
        let r = look();
        let _ = CryptCATAdminReleaseContext(admin, 0);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_files_are_signed_and_this_test_is_not() {
        let sys = crate::win::shell::system_exe("notepad.exe").display().to_string();
        let s = check(&sys);
        assert!(matches!(&s, Signature::Valid(who) if who.contains("Microsoft")), "{s:?}");
        let me = std::env::current_exe().unwrap().display().to_string();
        assert_eq!(check(&me), Signature::Missing);
        assert_eq!(check(r"C:\no such file.exe"), Signature::Unknown);
        // One changed byte in a signed program.
        let t = crate::testutil::TempDir::new();
        let signed = ["explorer.exe", r"System32\ntdll.dll"].iter().map(|n| crate::core::paths::env_dir("SystemRoot").join(n));
        let signed = signed.filter(|p| matches!(check(&p.display().to_string()), Signature::Valid(_)));
        for p in signed {
            let (copy, mut b) = (t.path().join("copy.exe"), std::fs::read(&p).unwrap());
            std::fs::write(&copy, &b).unwrap();
            if !matches!(check(&copy.display().to_string()), Signature::Valid(_)) {
                continue; // Signed by a catalog, which does not matter here.
            }
            let at = b.len() / 2;
            b[at] ^= 1;
            std::fs::write(&copy, &b).unwrap();
            assert!(!matches!(check(&copy.display().to_string()), Signature::Valid(_)), "{}", p.display());
        }
        assert_eq!((bad(0x8009_6010u32 as i32), bad(0x800B_0109u32 as i32)), (Signature::Broken, Signature::Stranger));
    }
}
