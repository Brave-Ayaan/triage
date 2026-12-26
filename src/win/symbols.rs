//! From an address in a program to its function and source line.
//!
//! Two sources: debug information inside the file (programs built with GNU tools), and PDB files
//! through Windows' DbgHelp library. Without either there is no name, and none is guessed.

use super::symserver::Server;
use super::{Owned, unwide, wide};
use object::{Object, ObjectSection, ObjectSymbol, SymbolKind};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

/// Where an address belongs to, as far as it is known.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    /// The path of the program or library.
    pub module: String,
    /// From the start of the module.
    pub offset: u32,
    pub function: Option<String>,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
}

impl Place {
    /// "feed.exe!Refresh" or "feed.exe + 0x1a2b".
    pub fn text(&self) -> String {
        let m = self.module.rsplit(['\\', '/']).next().unwrap_or_default();
        match &self.function {
            Some(f) => format!("{m}!{f}"),
            None => format!("{m} + 0x{:x}", self.offset),
        }
    }
}

/// Bigger files are not searched for debug information.
const MOST: u64 = 400 << 20;

/// Names for many addresses. Files stay loaded until it is dropped.
pub struct Symbols {
    inside: HashMap<String, Option<Inside>>,
    pdb: Pdb,
}

impl Symbols {
    /// `online` is Microsoft's public server, when the user turned that on.
    pub fn new(online: Option<Server>) -> Self {
        Symbols { inside: HashMap::new(), pdb: Pdb::new(online) }
    }

    /// Where the statement at `il` of a .NET method begins. `name` comes from .NET itself. Without
    /// `il` nobody knows the line.
    pub fn method(&mut self, module: &str, name: &str, token: u32, il: Option<u32>) -> Place {
        let mut p = Place { module: module.into(), offset: 0, function: Some(name.into()), ..Default::default() };
        let path = Path::new(module);
        if !super::remote(module)
            && let Some(il) = il
            && let Some((pdb, id)) = super::dotnet::pdb_of(path)
        {
            let portable = std::fs::read(&pdb).ok().and_then(|b| super::dotnet::line(&b, id, token, il));
            if let Some((file, line)) = portable.or_else(|| self.pdb.method(module, token, il)) {
                (p.file, p.line) = (Some(file), Some(line));
            }
        }
        p
    }

    pub fn find(&mut self, module: &str, offset: u32) -> Place {
        let mut p = Place { module: module.into(), offset, ..Default::default() };
        // A program on a network share would send a request there.
        if super::remote(module) {
            return p;
        }
        let i = self.inside.entry(module.into()).or_insert_with(|| Inside::open(Path::new(module)));
        if let Some(i) = i {
            (p.function, p.file, p.line) = i.find(offset);
        }
        if p.line.is_none() {
            let (function, file, line) = self.pdb.find(module, offset);
            if function.is_some() {
                (p.function, p.file, p.line) = (function, file, line);
            }
        }
        p
    }
}

type Names = (Option<String>, Option<PathBuf>, Option<u32>);

/// Debug information inside the file itself.
struct Inside {
    base: u64,
    lines: Option<addr2line::Context<gimli::EndianArcSlice<gimli::LittleEndian>>>,
    /// (offset, name) of the functions in the plain symbol table, sorted.
    names: Vec<(u32, String)>,
}

impl Inside {
    fn open(path: &Path) -> Option<Self> {
        if std::fs::metadata(path).ok()?.len() > MOST {
            return None;
        }
        let data = std::fs::read(path).ok()?;
        let f = object::File::parse(&*data).ok()?;
        let base = f.relative_address_base();
        let load = |id: gimli::SectionId| -> Result<gimli::EndianArcSlice<gimli::LittleEndian>, gimli::Error> {
            let d = f.section_by_name(id.name()).and_then(|s| s.uncompressed_data().ok()).unwrap_or(Cow::Borrowed(&[]));
            Ok(gimli::EndianArcSlice::new(d.as_ref().into(), gimli::LittleEndian))
        };
        let lines = f
            .section_by_name(".debug_info")
            .and_then(|_| gimli::Dwarf::load(load).ok())
            .and_then(|d| addr2line::Context::from_dwarf(d).ok());
        let mut names: Vec<(u32, String)> = f
            .symbols()
            .filter(|s| s.kind() == SymbolKind::Text && s.address() >= base)
            .filter_map(|s| Some(((s.address() - base) as u32, plain(s.name().ok()?))))
            .filter(|s| !s.1.is_empty())
            .collect();
        names.sort();
        (lines.is_some() || !names.is_empty()).then_some(Inside { base, lines, names })
    }

    fn find(&self, offset: u32) -> Names {
        let mut out: Names = (None, None, None);
        if let Some(c) = &self.lines
            && let Ok(mut frames) = c.find_frames(self.base + offset as u64).skip_all_loads()
        {
            // The first frame is the innermost one. Small pieces of Rust's own library are built into
            // the user's function, whose name and line say more.
            while let Ok(Some(f)) = frames.next() {
                let name = f.function.as_ref().and_then(|n| n.demangle().ok()).map(|n| plain(n.as_ref()));
                let (file, line) = f.location.map_or((None, None), |l| (l.file, l.line));
                let library = file.is_some_and(|f| f.contains("/rustc/"));
                if out.0.is_none() || !library {
                    out = (name, file.map(PathBuf::from), line);
                }
                if !library {
                    break;
                }
            }
        }
        if out.0.is_none() {
            let i = self.names.partition_point(|n| n.0 <= offset);
            out.0 = i.checked_sub(1).map(|i| self.names[i].1.clone());
        }
        out
    }
}

/// A readable name: without Rust's hash at the end.
fn plain(name: &str) -> String {
    let s = format!("{:#}", addr2line::demangle_auto(name.into(), None));
    match s.rsplit_once("::h") {
        Some((front, hash)) if hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) => front.into(),
        _ => s,
    }
}

/// DbgHelp may only be used by one thread at a time.
static ONE: Mutex<()> = Mutex::new(());

/// PDB files through DbgHelp.
struct Pdb {
    /// DbgHelp wants a number that stands for a process. It never has to be a real one.
    id: HANDLE,
    ready: bool,
    loaded: HashMap<String, u64>,
    online: Option<Server>,
}

fn lock() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The user's own places for symbols, without servers: nothing is loaded from the network unasked.
fn local_places(path: &str) -> Vec<&str> {
    path.split(';').map(str::trim).filter(|p| !p.is_empty() && !p.contains('*') && !p.contains("//") && !p.starts_with(r"\\")).collect()
}

impl Pdb {
    fn new(online: Option<Server>) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x7001);
        let n = NEXT.fetch_add(4, std::sync::atomic::Ordering::Relaxed);
        Pdb { id: HANDLE(n as *mut _), ready: false, loaded: HashMap::new(), online }
    }

    fn load(&mut self, module: &str) -> u64 {
        if let Some(b) = self.loaded.get(module) {
            return *b;
        }
        // DbgHelp also looks where the PDB was made, which may be another PC.
        if super::dotnet::embedded(Path::new(module)).is_some_and(|x| super::remote(&x.0)) {
            self.loaded.insert(module.into(), 0);
            return 0;
        }
        let dir = Path::new(module).parent().map(|p| p.display().to_string()).unwrap_or_default();
        let mut path = vec![dir];
        path.extend(local_places(&std::env::var("_NT_SYMBOL_PATH").unwrap_or_default()).into_iter().map(String::from));
        if let Some(s) = &mut self.online
            && let Some(d) = s.fetch(Path::new(module))
        {
            path.push(d.display().to_string());
        }
        let path = wide(path.join(";"));
        let file = wide(module);
        let _one = lock();
        // Every module gets a place of its own, 4 GB apart.
        let base = (self.loaded.len() as u64 + 1) << 32;
        // SAFETY: strings end with a zero and outlive the calls. The id is this object's own.
        let at = unsafe {
            if !self.ready {
                SymSetOptions(SYMOPT_UNDNAME | SYMOPT_LOAD_LINES | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS | SYMOPT_EXACT_SYMBOLS);
                self.ready = SymInitializeW(self.id, PCWSTR::null(), false).is_ok();
            }
            let _ = SymSetSearchPathW(self.id, PCWSTR(path.as_ptr()));
            let at = SymLoadModuleExW(self.id, None, PCWSTR(file.as_ptr()), PCWSTR::null(), base, 0, None, None);
            let mut i = IMAGEHLP_MODULEW64 { SizeOfStruct: size_of::<IMAGEHLP_MODULEW64>() as u32, ..Default::default() };
            // The list of exported names is no answer: whatever lies between two of them would get the
            // wrong name.
            let real = at != 0 && SymGetModuleInfoW64(self.id, at, &mut i).is_ok() && [SymPdb, SymDia, SymCv].contains(&i.SymType);
            if real { at } else { 0 }
        };
        self.loaded.insert(module.into(), at);
        at
    }

    fn find(&mut self, module: &str, offset: u32) -> Names {
        let base = self.load(module);
        if base == 0 {
            return Default::default();
        }
        const NAME: usize = 1024;
        #[repr(C)]
        struct Room {
            info: SYMBOL_INFOW,
            name: [u16; NAME],
        }
        let _one = lock();
        // SAFETY: the structure is followed by room for the name, and says how much.
        unsafe {
            let mut r: Room = std::mem::zeroed();
            (r.info.SizeOfStruct, r.info.MaxNameLen) = (size_of::<SYMBOL_INFOW>() as u32, NAME as u32);
            let at = base + offset as u64;
            let mut off = 0u64;
            if SymFromAddrW(self.id, at, Some(&mut off), &mut r.info).is_err() {
                return Default::default();
            }
            let n = (r.info.NameLen as usize).min(NAME);
            let name = std::slice::from_raw_parts((&raw const r.info.Name).cast::<u16>(), n);
            let name = plain(&unwide(name));
            let (file, line) = self.line(at).unzip();
            (Some(name), file, line)
        }
    }

    /// # Safety
    /// The caller holds the lock.
    unsafe fn line(&self, at: u64) -> Option<(PathBuf, u32)> {
        let mut l = IMAGEHLP_LINEW64 { SizeOfStruct: size_of::<IMAGEHLP_LINEW64>() as u32, ..Default::default() };
        let mut off = 0u32;
        // SAFETY: the structure says how big it is, and its text is copied before the next call.
        unsafe {
            SymGetLineFromAddrW64(self.id, at, &mut off, &mut l).ok()?;
            Some((PathBuf::from(super::from_pwstr(l.FileName)), l.LineNumber))
        }
    }

    /// The same for .NET, where a place is a method and an instruction in it.
    fn method(&mut self, module: &str, token: u32, il: u32) -> Option<(PathBuf, u32)> {
        let base = self.load(module);
        if base == 0 {
            return None;
        }
        let _one = lock();
        let mut s = SYMBOL_INFOW { SizeOfStruct: size_of::<SYMBOL_INFOW>() as u32, ..Default::default() };
        // SAFETY: the structure says that it has no room for a name.
        unsafe {
            SymFromTokenW(self.id, base, token, &mut s).ok()?;
            // The compiler marks code nobody wrote with this line. What came before it counts.
            const HIDDEN: u32 = 0xFE_EFEE;
            (0..=il as u64).rev().find_map(|i| self.line(s.Address + i).filter(|l| l.1 != HIDDEN))
        }
    }
}

impl Drop for Pdb {
    fn drop(&mut self) {
        if self.ready {
            let _one = lock();
            // SAFETY: made ready in `load`, and ended once.
            let _ = unsafe { SymCleanup(self.id) };
        }
    }
}

/// The modules of a process: (path, start, size). Empty when Windows does not allow a look.
pub fn modules(pid: u32) -> Vec<(String, u64, u32)> {
    let Some(p) = super::procs::open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ) else { return vec![] };
    let mut list = vec![Default::default(); 2048];
    let mut need = 0;
    // SAFETY: every buffer is passed with its size.
    unsafe {
        let bytes = (list.len() * size_of::<usize>()) as u32;
        if EnumProcessModulesEx(p.0, list.as_mut_ptr(), bytes, &mut need, LIST_MODULES_ALL).is_err() {
            return vec![];
        }
        list.truncate(need as usize / size_of::<usize>());
        list.into_iter()
            .filter_map(|m| {
                let mut name = vec![0u16; 1024];
                (GetModuleFileNameExW(Some(p.0), Some(m), &mut name) > 0).then_some(())?;
                let mut i = MODULEINFO::default();
                GetModuleInformation(p.0, m, &mut i, size_of::<MODULEINFO>() as u32).ok()?;
                Some((unwide(&name), i.lpBaseOfDll as u64, i.SizeOfImage))
            })
            .collect()
    }
}

/// The module and offset a thread began in, and the name its program gave it.
pub fn thread_start(tid: u32, modules: &[(String, u64, u32)]) -> (Option<(String, u32)>, Option<String>) {
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQueryInformationThread(h: HANDLE, class: u32, buf: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    /// ThreadQuerySetWin32StartAddress
    const START: u32 = 9;
    // SAFETY: the handle is closed by `Owned`, the buffer has the size this question wants, and the
    // name is copied before it is freed.
    unsafe {
        let name = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid).ok().map(Owned).and_then(|h| {
            let p = GetThreadDescription(h.0).ok()?;
            let s = p.to_string().ok();
            windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p.0.cast())));
            s.filter(|s| !s.is_empty())
        });
        let Ok(h) = OpenThread(THREAD_QUERY_INFORMATION, false, tid).map(Owned) else { return (None, name) };
        let mut at = 0u64;
        if NtQueryInformationThread(h.0, START, (&raw mut at).cast(), 8, std::ptr::null_mut()) != 0 {
            return (None, name);
        }
        let m = modules.iter().find(|m| (m.1..m.1 + m.2 as u64).contains(&at));
        (m.map(|m| (m.0.clone(), (at - m.1) as u32)), name)
    }
}

/// Test programs with a known hot function, built on the spot.
#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::process::Command;

    const RUST: &str = r#"
use std::hint::black_box;
#[inline(never)]
#[unsafe(no_mangle)]
pub fn plain_name(x: u64) -> u64 { black_box(x + 1) }
mod feed {
    #[inline(never)]
    pub fn refresh_disk(n: u64) -> u64 {
        let mut s = 0u64;
        for i in 0..n { s = s.wrapping_add(std::hint::black_box(i) * 7); }
        s
    }
}
fn main() {
    let f = feed::refresh_disk as fn(u64) -> u64 as usize;
    let g = plain_name as fn(u64) -> u64 as usize;
    println!("{} {}", f, g);
    if std::env::args().count() > 1 { loop { black_box(feed::refresh_disk(black_box(1000))); std::thread::sleep(std::time::Duration::from_millis(300)); } }
}
"#;

    /// Builds a program with the Rust compiler of this project. `None` where there is none.
    pub fn build_rust(t: &TempDir) -> Option<PathBuf> {
        let src = t.path().join("feeder.rs");
        std::fs::write(&src, RUST).unwrap();
        let out = t.path().join("feeder.exe");
        let rustc = std::env::var("RUSTC").unwrap_or("rustc".into());
        let ok = Command::new(rustc).args(["-g", "-O", "--edition=2024", "-o"]).arg(&out).arg(&src).status().ok()?.success();
        ok.then_some(out)
    }

    #[test]
    fn a_rust_program_leads_to_file_and_line() {
        let t = TempDir::new();
        let Some(exe) = build_rust(&t) else { return };
        // Microsoft's toolchain keeps the names in a PDB, which has its own test.
        if exe.with_extension("pdb").exists() {
            return;
        }
        // The addresses move with every start, so the program says where its own functions are.
        let data = std::fs::read(&exe).unwrap();
        let f = object::File::parse(&*data).unwrap();
        let base = f.relative_address_base();
        let offset = |part: &str| {
            let s = f.symbols().find(|s| s.name().is_ok_and(|n| n.contains(part))).map(|s| (s.address() - base) as u32);
            s.unwrap_or_else(|| panic!("no {part}"))
        };
        let mut s = Symbols::new(None);
        // A few bytes in, where samples would be.
        let p = s.find(&exe.to_string_lossy(), offset("refresh_disk") + 4);
        assert_eq!(p.function.as_deref(), Some("feeder::feed::refresh_disk"), "{p:?}");
        assert!(p.file.as_ref().unwrap().ends_with("feeder.rs") && (8..=11).contains(&p.line.unwrap()), "{p:?}");
        assert_eq!(p.text(), "feeder.exe!feeder::feed::refresh_disk");
        assert_eq!(s.find(&exe.to_string_lossy(), offset("plain_name")).function.as_deref(), Some("plain_name"));
    }

    /// A library with a PDB, made with the linker that comes with Rust. Needs the parts for Microsoft's
    /// kind of programs, which not every toolchain has.
    #[test]
    fn a_pdb_leads_to_file_and_line() {
        let t = TempDir::new();
        let src = t.path().join("hot.rs");
        let code = "#![no_std]\n#![no_main]\n#[panic_handler]\nfn stop(_: &core::panic::PanicInfo) -> ! { loop {} }\n\n#[unsafe(no_mangle)]\n#[inline(never)]\npub extern \"C\" fn hot_loop(n: u32) -> u32 {\n    let mut s = 0u32;\n    for i in 0..n { s = s.wrapping_add(core::hint::black_box(i)); }\n    s\n}\n#[unsafe(no_mangle)]\npub extern \"C\" fn start() -> u32 { hot_loop(core::hint::black_box(9)) }\n";
        std::fs::write(&src, code).unwrap();
        let exe = t.path().join("hot.exe");
        let rustc = std::env::var("RUSTC").unwrap_or("rustc".into());
        let made = Command::new(rustc)
            .args(["-g", "-Copt-level=1", "--edition=2024", "--target=x86_64-pc-windows-msvc", "-Cpanic=abort", "-Clinker=rust-lld"])
            .args([
                "-Clinker-flavor=lld-link",
                "-Cdefault-linker-libraries=no",
                "-Clink-args=/entry:start /subsystem:console /nodefaultlib /debug",
            ])
            .arg("-o")
            .arg(&exe)
            .arg(&src)
            .output();
        let Ok(o) = made else { return };
        if !o.status.success() {
            eprintln!("no PDB test here: {}", String::from_utf8_lossy(&o.stderr));
            return;
        }
        assert!(exe.with_extension("pdb").exists());
        let data = std::fs::read(&exe).unwrap();
        let f = object::File::parse(&*data).unwrap();
        // The first function in the file begins where the code begins, so all of the code is tried.
        let code = f.section_by_name(".text").unwrap();
        let first = (code.address() - f.relative_address_base()) as u32;
        let mut s = Symbols::new(None);
        let all: Vec<Place> = (first..first + code.size() as u32).step_by(4).map(|o| s.find(&exe.to_string_lossy(), o)).collect();
        let hot = all.iter().find(|p| p.function.as_deref() == Some("hot::hot_loop")).unwrap_or_else(|| panic!("{all:?}"));
        assert!(hot.file.as_ref().unwrap().ends_with("hot.rs") && (8..=11).contains(&hot.line.unwrap()), "{hot:?}");
        // Without its PDB there is no name, and none is made up.
        std::fs::remove_file(exe.with_extension("pdb")).unwrap();
        let p = Symbols::new(None).find(&exe.to_string_lossy(), first);
        assert_eq!((p.function, p.line), (None, None));
    }

    #[test]
    fn an_older_dotnet_program_leads_to_file_and_line() {
        let t = TempDir::new();
        let Some(exe) = crate::win::dotnet::tests::build(&t, false) else { return };
        let mut s = Symbols::new(None);
        let lines: Vec<Place> = (0..40).map(|il| s.method(&exe.to_string_lossy(), "Feed.Disk.Refresh", 0x0600_0001, Some(il))).collect();
        let has = |n: u32| lines.iter().any(|p| p.line == Some(n) && p.file.as_ref().is_some_and(|f| f.ends_with("feed.cs")));
        assert!([5, 7, 8, 9].into_iter().all(has), "{lines:?}");
    }

    #[test]
    fn exported_names_are_no_answer_and_servers_are_left_out() {
        let dll = crate::win::shell::system_exe("version.dll");
        let p = Symbols::new(None).find(&dll.to_string_lossy(), 0x1234);
        assert_eq!((&p.function, p.text().as_str()), (&None, "version.dll + 0x1234"));
        let all = r"C:\sym;srv*C:\x*https://example.com/s;\\server\sym;https://example.com; D:\y ";
        assert_eq!(local_places(all), [r"C:\sym", r"D:\y"]);
    }

    #[test]
    fn a_thread_leads_to_its_start() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let h = std::thread::Builder::new()
            .name("poller".into())
            .spawn(move || {
                // SAFETY: no arguments.
                tx.send(unsafe { GetCurrentThreadId() }).unwrap();
                let _ = wait.recv();
            })
            .unwrap();
        let m = modules(std::process::id());
        let (at, name) = thread_start(rx.recv().unwrap(), &m);
        assert!(at.unwrap().0.to_lowercase().contains("triage") && name.as_deref() == Some("poller"));
        drop(stop);
        h.join().unwrap();
    }
}
