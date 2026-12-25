//! Registry reads and writes. HKLM always uses the 64-bit view.

use super::{unwide, wide};
use crate::core::settings::{Hive, Value};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, PWSTR};

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by this module and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn root(h: Hive) -> HKEY {
    if h == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE }
}

fn open(h: Hive, path: &str) -> Option<Key> {
    let (p, mut k) = (wide(path), HKEY::default());
    // SAFETY: `p` is NUL-terminated and `k` outlives the call.
    unsafe { RegOpenKeyExW(root(h), PCWSTR(p.as_ptr()), None, KEY_READ | KEY_WOW64_64KEY, &mut k).is_ok().then_some(Key(k)) }
}

fn decode(kind: u32, data: Vec<u8>) -> Value {
    let u16s = || data.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>();
    match kind {
        1 | 2 => Value::Text(unwide(&u16s())),
        4 if data.len() >= 4 => Value::Dword(u32::from_le_bytes(data[..4].try_into().unwrap())),
        // Multi-string: one entry per line.
        7 => Value::Text(String::from_utf16_lossy(&u16s()).trim_end_matches('\0').replace('\0', "\n")),
        _ => Value::Bin(data),
    }
}

/// A value in a readable form: lists and texts with variables become plain text.
pub fn read(h: Hive, path: &str, name: &str) -> Result<Value, String> {
    Ok(match raw(h, path, name)? {
        Some((kind, data)) => decode(kind, data),
        None => Value::Absent,
    })
}

/// A value that can be written back exactly, whatever its type.
pub fn read_exact(h: Hive, path: &str, name: &str) -> Result<Value, String> {
    Ok(match raw(h, path, name)? {
        Some((kind, data)) => exact(kind, data),
        None => Value::Absent,
    })
}

fn exact(kind: u32, data: Vec<u8>) -> Value {
    match kind {
        1 | 3 | 4 => decode(kind, data),
        _ => Value::Raw { kind, data },
    }
}

/// Type and bytes of a value. `None` only when it really does not exist: "access denied" is an
/// error, because undo deletes a value that was not there before.
fn raw(h: Hive, path: &str, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR};
    let missing = |r: WIN32_ERROR| r == ERROR_FILE_NOT_FOUND || r == ERROR_PATH_NOT_FOUND;
    let (p, mut key) = (wide(path), HKEY::default());
    // SAFETY: `p` is NUL-terminated and `key` outlives the call.
    let r = unsafe { RegOpenKeyExW(root(h), PCWSTR(p.as_ptr()), None, KEY_READ | KEY_WOW64_64KEY, &mut key) };
    if r.is_err() {
        return if missing(r) { Ok(None) } else { Err(r.to_hresult().message()) };
    }
    let k = Key(key);
    let n = wide(name);
    let (mut kind, mut len) = (REG_VALUE_TYPE(0), 0u32);
    // SAFETY: first call asks for the size, second fills a buffer of exactly that size.
    unsafe {
        let n = PCWSTR(n.as_ptr());
        let r = RegQueryValueExW(k.0, n, None, Some(&mut kind), None, Some(&mut len));
        if r.is_err() {
            return if missing(r) { Ok(None) } else { Err(r.to_hresult().message()) };
        }
        let mut buf = vec![0u8; len as usize];
        let r = RegQueryValueExW(k.0, n, None, Some(&mut kind), Some(buf.as_mut_ptr()), Some(&mut len));
        if r.is_err() {
            return Err(r.to_hresult().message());
        }
        buf.truncate(len as usize);
        Ok(Some((kind.0, buf)))
    }
}

pub fn text(h: Hive, path: &str, name: &str) -> String {
    match read(h, path, name) {
        Ok(Value::Text(s)) => s,
        _ => String::new(),
    }
}

pub fn dword(h: Hive, path: &str, name: &str) -> Option<u32> {
    read(h, path, name).ok()?.num()
}

pub fn write(h: Hive, path: &str, name: &str, v: &Value) -> Result<(), String> {
    let (p, n, mut k) = (wide(path), wide(name), HKEY::default());
    let (kind, data) = match v {
        Value::Absent => (REG_NONE, Vec::new()),
        Value::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
        Value::Text(s) => (REG_SZ, wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()),
        Value::Bin(b) => (REG_BINARY, b.clone()),
        Value::Raw { kind, data } => (REG_VALUE_TYPE(*kind), data.clone()),
    };
    // SAFETY: strings are NUL-terminated, the key handle is closed by `Key`.
    unsafe {
        let acc = KEY_SET_VALUE | KEY_WOW64_64KEY;
        let p = PCWSTR(p.as_ptr());
        let r = if *v == Value::Absent {
            // Removing a value must not leave an empty key behind.
            RegOpenKeyExW(root(h), p, None, acc, &mut k)
        } else {
            RegCreateKeyExW(root(h), p, None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, acc, None, &mut k, None)
        };
        if *v == Value::Absent && r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if r.is_err() {
            return Err(r.to_hresult().message());
        }
        let (k, n) = (Key(k), PCWSTR(n.as_ptr()));
        let r = if *v == Value::Absent {
            let r = RegDeleteValueW(k.0, n);
            if r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            r
        } else {
            RegSetValueExW(k.0, n, None, kind, Some(&data))
        };
        if r.is_err() { Err(r.to_hresult().message()) } else { Ok(()) }
    }
}

/// Whether a key belongs to Triage alone: its last part is Triage's own name, well below the parts
/// Windows and other programs share.
fn is_own_key(path: &str) -> bool {
    let own = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
    own.starts_with("triage") && path.split('\\').count() >= 3 && path.split('\\').all(|p| !p.is_empty())
}

/// Deletes a key of this user with everything in it. Only keys that belong to Triage.
pub fn remove_key(path: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    if !is_own_key(path) {
        return Err(format!("{path} is not a key of Triage"));
    }
    let p = wide(path);
    // SAFETY: NUL-terminated path.
    let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr())) };
    if r.is_ok() || r == ERROR_FILE_NOT_FOUND || r == ERROR_PATH_NOT_FOUND { Ok(()) } else { Err(r.to_hresult().message()) }
}

pub fn subkeys(h: Hive, path: &str) -> Vec<String> {
    let Some(k) = open(h, path) else { return Vec::new() };
    let mut out = Vec::new();
    // SAFETY: the buffer holds the 255-character maximum key name plus the NUL.
    unsafe {
        for i in 0.. {
            let mut buf = [0u16; 256];
            let mut len = 256;
            if RegEnumKeyExW(k.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            out.push(unwide(&buf));
        }
    }
    out
}

pub fn values(h: Hive, path: &str) -> Vec<(String, Value)> {
    let Some(k) = open(h, path) else { return Vec::new() };
    let mut out = Vec::new();
    let mut name = vec![0u16; 16_384];
    // SAFETY: the name buffer has the documented maximum size; data is read again by `read`.
    unsafe {
        for i in 0.. {
            let mut len = name.len() as u32;
            if RegEnumValueW(k.0, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            let n = String::from_utf16_lossy(&name[..len as usize]);
            if let Ok(v) = read(h, path, &n) {
                out.push((n, v));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_registry_types() {
        let sz: Vec<u8> = wide("a b").iter().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode(1, sz), Value::Text("a b".into()));
        assert_eq!(decode(4, vec![2, 1, 0, 0]), Value::Dword(258));
        assert_eq!(decode(3, vec![9]), Value::Bin(vec![9]));
        let multi: Vec<u8> = "a\0b\0\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode(7, multi), Value::Text("a\nb".into()));
    }

    #[test]
    fn other_types_survive_undo() {
        // A text with variables must not come back as a plain one.
        assert_eq!(exact(2, vec![65, 0, 0, 0]), Value::Raw { kind: 2, data: vec![65, 0, 0, 0] });
        assert_eq!(exact(11, vec![1; 8]), Value::Raw { kind: 11, data: vec![1; 8] });
        assert_eq!(exact(4, vec![1, 0, 0, 0]), Value::Dword(1));
    }

    /// Only asks the guard. No test may reach the call that deletes.
    #[test]
    fn only_keys_of_triage_count_as_its_own() {
        for bad in [
            "",
            "Software",
            r"Software\Classes",
            r"Software\Classes\",
            r"Software\Classes\\",
            r"Software\Classes\other",
            "triage",
            r"Software\triage",
            r"\\triage",
        ] {
            assert!(!is_own_key(bad), "{bad}");
        }
        assert!(is_own_key(r"Software\Classes\triage") && is_own_key(r"Software\Classes\AppUserModelId\Triage.Watcher"));
    }

    #[test]
    fn missing_values_read_as_absent() {
        assert_eq!(read(Hive::User, r"Software\TriageDoesNotExist", "x"), Ok(Value::Absent));
    }
}
