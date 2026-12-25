//! Windows' own event recording (ETW): starting it, stopping it, and reading the file it leaves.
//!
//! Recording what the kernel does needs an administrator. The files are rings of a fixed size, so a
//! long recording keeps its end and never fills the drive.

use super::wide;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::core::{GUID, PCWSTR, PWSTR};

/// The two files, in MB. PERF.md names them.
pub const KERNEL_MB: u32 = 512;
pub const APPS_MB: u32 = 128;

pub const PERF: GUID = GUID::from_u128(0xce1dbfb4_137e_4da6_87b0_3f59aa102cbc);
pub const STACK: GUID = GUID::from_u128(0xdef2fe46_7bd6_4b80_bd94_f57fe20d0ce3);
pub const IMAGE: GUID = GUID::from_u128(0x2cb15d1d_5fc1_11d2_abe1_00a0c911f518);
pub const THREAD: GUID = GUID::from_u128(0x3d6fa8d1_fe05_11d0_9dda_00c04fd7ba7c);
pub const FILE: GUID = GUID::from_u128(0x90cbdc39_4a3e_11d1_84f4_0000f80464e3);
pub const REGISTRY: GUID = GUID::from_u128(0xae53722e_c863_11d2_8659_00c04fa321a1);
pub const TCP: GUID = GUID::from_u128(0x9a280ac0_c8e0_11d1_84e2_00c04fb998a2);
pub const UDP: GUID = GUID::from_u128(0xbf3a50c5_a9c9_4988_a005_2df0b7c80f80);
pub const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
pub const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
pub const DOTNET: GUID = GUID::from_u128(0xe13c0d23_ccbc_4e12_931b_d9cc2eee27e4);
pub const DOTNET_END: GUID = GUID::from_u128(0xa669021c_c450_4609_a035_5af59af4df18);
pub const POWERSHELL: GUID = GUID::from_u128(0xa0c1853b_5c40_4b15_8766_3cf1c58f985a);
pub const PWSH: GUID = GUID::from_u128(0xf90714a8_5509_434a_bf6d_b1624c8a19a2);

/// Loading of code, compiling, and which instruction belongs to which statement.
const DOTNET_WORDS: u64 = 0x8 | 0x10 | 0x20 | 0x2_0000;
/// The same for everything that was there before, told when the recording ends.
const DOTNET_AT_END: u64 = DOTNET_WORDS | 0x100;

fn check(r: WIN32_ERROR, what: &str) -> Result<(), String> {
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("{what}: {}", windows::core::Error::from(r).message())) }
}

/// The description of a recording, followed by room for its two names.
#[repr(C)]
struct Props {
    p: EVENT_TRACE_PROPERTIES,
    name: [u16; 128],
    file: [u16; 1024],
}

impl Props {
    fn new(guid: GUID, mode: u32, mb: u32, file: Option<&Path>) -> Result<Box<Self>, String> {
        // SAFETY: all of it is plain data, for which zeros are valid.
        let mut p: Box<Props> = Box::new(unsafe { std::mem::zeroed() });
        p.p.Wnode.BufferSize = size_of::<Props>() as u32;
        p.p.Wnode.Guid = guid;
        // The processor's counter as clock: the same as in the events about stacks.
        p.p.Wnode.ClientContext = 1;
        p.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        (p.p.BufferSize, p.p.MinimumBuffers, p.p.MaximumBuffers) = (512, 32, 160);
        (p.p.MaximumFileSize, p.p.LogFileMode, p.p.FlushTimer) = (mb, mode, 1);
        p.p.LoggerNameOffset = std::mem::offset_of!(Props, name) as u32;
        p.p.LogFileNameOffset = std::mem::offset_of!(Props, file) as u32;
        if let Some(f) = file {
            let f = wide(f);
            p.file.get_mut(..f.len()).ok_or("the path of the recording is too long")?.copy_from_slice(&f);
        }
        Ok(p)
    }
}

/// One running recording. Dropping it stops it.
pub struct Session {
    name: Vec<u16>,
    handle: CONTROLTRACE_HANDLE,
    pub file: PathBuf,
    guid: GUID,
    /// Events that did not fit in the buffers.
    pub lost: u32,
    on: bool,
}

impl Session {
    fn start(name: &str, guid: GUID, mode: u32, mb: u32, flags: EVENT_TRACE_FLAG, file: PathBuf) -> Result<Self, String> {
        let mut p = Props::new(guid, mode, mb, Some(&file))?;
        p.p.EnableFlags = flags;
        let name = wide(name);
        let mut handle = CONTROLTRACE_HANDLE::default();
        // SAFETY: the structure says how big it is, the name ends with a zero, and both outlive the call.
        check(unsafe { StartTraceW(&mut handle, PCWSTR(name.as_ptr()), &raw mut p.p) }, "Windows did not start the recording")?;
        Ok(Session { name, handle, file, guid, lost: 0, on: true })
    }

    /// Everything the kernel does that says who worked, who waited and who used which file.
    pub fn kernel(dir: &Path) -> Result<Self, String> {
        clean(dir);
        guard();
        let flags = EVENT_TRACE_FLAG_PROCESS
            | EVENT_TRACE_FLAG_THREAD
            | EVENT_TRACE_FLAG_IMAGE_LOAD
            | EVENT_TRACE_FLAG_PROFILE
            | EVENT_TRACE_FLAG_CSWITCH
            | EVENT_TRACE_FLAG_DISK_IO
            | EVENT_TRACE_FLAG_DISK_FILE_IO
            | EVENT_TRACE_FLAG_FILE_IO_INIT
            | EVENT_TRACE_FLAG_REGISTRY
            | EVENT_TRACE_FLAG_NETWORK_TCPIP
            | EVENT_TRACE_FLAG_DPC
            | EVENT_TRACE_FLAG_INTERRUPT;
        let mode = EVENT_TRACE_FILE_MODE_CIRCULAR | EVENT_TRACE_SYSTEM_LOGGER_MODE;
        let guid = GUID::from_u128(0x4d8a3b1c_52f6_4b8e_9a77_8c1e5b0f2d41);
        let s = Session::start(NAMES[0], guid, mode, KERNEL_MB, flags, dir.join(KERNEL_FILE))?;
        // Samples, switches, opening and reading and writing files, and opening and reading keys.
        let with_stack = [(PERF, 46u8), (THREAD, 36), (FILE, 64), (FILE, 67), (FILE, 68), (REGISTRY, 11), (REGISTRY, 16)];
        let list = with_stack.map(|(g, t)| CLASSIC_EVENT_ID { EventGuid: g, Type: t, Reserved: [0; 7] });
        // SAFETY: the list is passed with its size. The session is ours and running.
        let r = unsafe { TraceSetInformation(s.handle, TraceStackTracingInfo, list.as_ptr().cast(), size_of_val(&list) as u32) };
        check(r, "Windows did not record who called")?;
        Ok(s)
    }

    /// What programs tell about themselves: pictures shown, .NET code and PowerShell scripts.
    pub fn apps(dir: &Path) -> Result<Self, String> {
        let guid = GUID::from_u128(0x7b0c6b0e_1f0a_4d57_b2a4_4f0d9d1c7a35);
        let s = Session::start(NAMES[1], guid, EVENT_TRACE_FILE_MODE_CIRCULAR, APPS_MB, EVENT_TRACE_FLAG(0), dir.join(APPS_FILE))?;
        s.enable(DXGI, 4, 0x2);
        s.enable(D3D9, 4, 0x2);
        s.enable(DOTNET, 5, DOTNET_WORDS);
        s.enable(POWERSHELL, 5, 0);
        s.enable(PWSH, 5, 0);
        Ok(s)
    }

    /// Asks a provider to talk. One that is not there costs nothing.
    fn enable(&self, provider: GUID, level: u8, words: u64) {
        // SAFETY: a running session and a valid identifier.
        let _ = unsafe { EnableTraceEx2(self.handle, &provider, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, level, words, 0, 0, None) };
    }

    /// Makes every .NET program name the code it has compiled so far.
    pub fn name_dotnet(&self) {
        self.enable(DOTNET_END, 5, DOTNET_AT_END);
    }

    pub fn stop(&mut self) {
        if !std::mem::take(&mut self.on) {
            return;
        }
        let Ok(mut p) = Props::new(self.guid, 0, 0, None) else { return };
        // SAFETY: as in `start`.
        unsafe {
            let _ = ControlTraceW(self.handle, PCWSTR(self.name.as_ptr()), &raw mut p.p, EVENT_TRACE_CONTROL_STOP);
        }
        self.lost = p.p.EventsLost;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_file(&self.file);
    }
}

const NAMES: [&str; 2] = ["Triage investigation (kernel)", "Triage investigation (apps)"];

/// Whether this process may have a recording running.
static RUNS: AtomicBool = AtomicBool::new(false);

/// Ends the recordings when the program ends without cleaning up: Ctrl+C, a closed window or a crash.
fn guard() {
    unsafe extern "system" fn ended(_: u32) -> windows::core::BOOL {
        stop_running();
        false.into()
    }
    if !RUNS.swap(true, Relaxed) {
        // SAFETY: the handler is a plain function that lives as long as the program.
        let _ = unsafe { windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ended), true) };
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            stop_running();
            old(p);
        }));
    }
}

/// Before the program ends.
pub fn stop_running() {
    if RUNS.load(Relaxed) {
        stop_left_over();
    }
}

/// Removes what a program that was stopped by force left behind.
pub fn clean(dir: &Path) {
    stop_left_over();
    for f in [KERNEL_FILE, APPS_FILE] {
        let _ = std::fs::remove_file(dir.join(f));
    }
}

const KERNEL_FILE: &str = "kernel.etl";
const APPS_FILE: &str = "apps.etl";

/// Ends recordings of a helper that was stopped by force. Windows keeps them running otherwise.
pub fn stop_left_over() {
    for n in NAMES {
        let n = wide(n);
        let Ok(mut p) = Props::new(GUID::default(), 0, 0, None) else { return };
        // SAFETY: as in `Session::start`. A name nobody uses is only an error code.
        unsafe {
            let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), PCWSTR(n.as_ptr()), &raw mut p.p, EVENT_TRACE_CONTROL_STOP);
        }
    }
}

/// One event, as the file holds it.
#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    pub provider: GUID,
    /// The kind of event in old providers, such as the kernel.
    pub op: u8,
    /// The kind of event in new ones.
    pub id: u16,
    /// In ticks of the processor's counter.
    pub time: i64,
    pub pid: u32,
    pub tid: u32,
    pub data: &'a [u8],
}

type Each<'a> = &'a mut dyn FnMut(&Event);

/// Reads a recording from start to end. Returns how many ticks a second has.
pub fn read(file: &Path, mut each: Each) -> Result<i64, String> {
    unsafe extern "system" fn one(r: *mut EVENT_RECORD) {
        // SAFETY: Windows passes a valid record, whose data has the length it names. The context is
        // the closure below, alive during `ProcessTrace`.
        unsafe {
            let r = &*r;
            let h = &r.EventHeader;
            let data =
                if r.UserData.is_null() { &[][..] } else { std::slice::from_raw_parts(r.UserData.cast(), r.UserDataLength as usize) };
            let d = h.EventDescriptor;
            let e = Event { provider: h.ProviderId, op: d.Opcode, id: d.Id, time: h.TimeStamp, pid: h.ProcessId, tid: h.ThreadId, data };
            (*r.UserContext.cast::<Each>())(&e);
        }
    }
    let mut name = wide(file);
    let mut l =
        EVENT_TRACE_LOGFILEW { LogFileName: PWSTR(name.as_mut_ptr()), Context: (&raw mut each).cast::<c_void>(), ..Default::default() };
    l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
    l.Anonymous2.EventRecordCallback = Some(one);
    // SAFETY: the structure, the name and the closure live until the trace is closed.
    unsafe {
        let h = OpenTraceW(&mut l);
        if h.Value == u64::MAX {
            return Err(format!("the recording cannot be read: {}", windows::core::Error::from_thread().message()));
        }
        let r = ProcessTrace(&[h], None, None);
        let _ = CloseTrace(h);
        check(r, "the recording cannot be read")?;
    }
    Ok(l.LogfileHeader.PerfFreq.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    /// A recording inside this process only, which needs no rights: it proves that starting, stopping
    /// and reading work, without watching anybody.
    #[test]
    fn reads_back_what_was_recorded() {
        let t = TempDir::new();
        let guid = GUID::from_u128(0x11d5b7a2_93c4_4e0b_8f62_5a1c0e7d4b90);
        let mut reg = REGHANDLE::default();
        // SAFETY: registered here and given back below.
        assert_eq!(unsafe { EventRegister(&guid, None, None, &mut reg) }, 0);
        let mode = EVENT_TRACE_FILE_MODE_SEQUENTIAL | EVENT_TRACE_PRIVATE_LOGGER_MODE | EVENT_TRACE_PRIVATE_IN_PROC;
        let mut s = Session::start("triage test", guid, mode, 8, EVENT_TRACE_FLAG(0), t.path().join("t.etl")).unwrap();
        s.enable(guid, 5, 0);
        for i in 0..100u32 {
            let d = EVENT_DESCRIPTOR { Id: 7, Level: 4, ..Default::default() };
            let mut x = EVENT_DATA_DESCRIPTOR { Ptr: (&raw const i) as u64, Size: 4, ..Default::default() };
            x.Anonymous.Reserved = 0;
            // SAFETY: the data outlives the call.
            assert_eq!(unsafe { EventWrite(reg, &d, Some(&[x])) }, 0);
        }
        s.stop();
        let mut got = Vec::new();
        let ticks = read(&s.file, &mut |e| {
            if e.provider == guid {
                assert_eq!((e.id, e.pid), (7, std::process::id()));
                got.push((e.time, u32::from_le_bytes(e.data.try_into().unwrap())));
            }
        });
        // SAFETY: registered above.
        unsafe { EventUnregister(reg) };
        assert!(ticks.unwrap() > 1000);
        assert_eq!(got.iter().map(|g| g.1).collect::<Vec<_>>(), (0..100).collect::<Vec<_>>());
        assert!(got.windows(2).all(|w| w[0].0 <= w[1].0));
        let file = s.file.clone();
        drop(s);
        assert!(!file.exists(), "the recording is deleted");
        assert!(read(&file, &mut |_| ()).is_err());
    }
}
