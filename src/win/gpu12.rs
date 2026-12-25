//! The graphics tests of Triage Mark, written directly against Direct3D 12. The work goes to the card
//! in batches of about 15 ms, far below the 2 seconds after which Windows resets a graphics driver.

use super::{Owned, system_dll};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface};

const COMPUTE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mark-compute.cso"));
const FILL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mark-fill.cso"));
const READ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mark-read.cso"));

/// One dispatch of `compute`: 1024 groups, and the work of each as the shader says.
const GROUPS: u32 = 1024;
const OPS: f64 = GROUPS as f64 * 64.0 * 128.0 * 16.0 * 4.0 * 2.0;
/// The memory `read` goes through, larger than the caches of today's cards.
const MEMORY: u64 = 256 << 20;
/// What one dispatch of `fill` and `read` covers, in elements of 16 bytes.
const CHUNK: u32 = (16 << 20) / 16;
const CHUNKS: u32 = (MEMORY / 16) as u32 / CHUNK;
/// Room for the results of either test.
const RESULT: u64 = 2 << 20;
/// How long one batch should take.
const BATCH: f64 = 0.015;
const K: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    /// Billions of FP32 operations a second.
    Compute,
    /// GB a second, read from the card's memory.
    Memory,
}

/// Why there is no number.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// It cannot run here.
    No(String),
    /// The card calculated something wrong.
    Wrong,
    Stopped,
}

impl From<windows::core::Error> for Fault {
    fn from(e: windows::core::Error) -> Self {
        Fault::No(format!("the graphics driver reported an error: {}", e.message()))
    }
}

pub struct Card {
    pub name: String,
    dev: ID3D12Device,
    queue: ID3D12CommandQueue,
    memory: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    root: ID3D12RootSignature,
    fence: ID3D12Fence,
    event: Owned,
    ticket: std::cell::Cell<u64>,
    result: ID3D12Resource,
    copy: ID3D12Resource,
    /// The card may still be at work, so nothing of this may be used or freed any more.
    dead: std::cell::Cell<bool>,
}

impl Drop for Card {
    fn drop(&mut self) {
        if self.dead.get() {
            for x in [&self.result, &self.copy] {
                std::mem::forget(x.clone());
            }
            let all = (self.memory.clone(), self.list.clone(), self.queue.clone(), self.root.clone(), self.fence.clone(), self.dev.clone());
            std::mem::forget(all);
        }
    }
}

/// The adapters, the fastest one first.
fn adapters() -> Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> {
    // SAFETY: ordinary DXGI calls; objects are reference-counted by the windows crate.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory6>() else { return vec![] };
        (0..)
            .map_while(|i| factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok())
            .filter_map(|a| Some((a.clone(), a.GetDesc1().ok()?)))
            .collect()
    }
}

/// The function is looked up while running, so Triage also starts on a Windows without Direct3D 12.
fn device(on: &IDXGIAdapter1) -> Option<ID3D12Device> {
    type Create = unsafe extern "system" fn(*mut c_void, i32, *const GUID, *mut *mut c_void) -> HRESULT;
    // SAFETY: the type is the documented one of D3D12CreateDevice, and the result is only used when
    // the call succeeded. `from_raw` takes over the one reference the call gave.
    unsafe {
        let create = GetProcAddress(system_dll("d3d12.dll")?, windows::core::s!("D3D12CreateDevice"))?;
        let create: Create = std::mem::transmute(create);
        let mut out = std::ptr::null_mut();
        create(on.as_raw(), D3D_FEATURE_LEVEL_11_0.0, &ID3D12Device::IID, &mut out).ok().ok()?;
        (!out.is_null()).then(|| ID3D12Device::from_raw(out))
    }
}

fn buffer(dev: &ID3D12Device, size: u64, readback: bool) -> windows::core::Result<ID3D12Resource> {
    let heap =
        D3D12_HEAP_PROPERTIES { Type: if readback { D3D12_HEAP_TYPE_READBACK } else { D3D12_HEAP_TYPE_DEFAULT }, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: if readback { D3D12_RESOURCE_FLAG_NONE } else { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS },
        ..Default::default()
    };
    let state = if readback { D3D12_RESOURCE_STATE_COPY_DEST } else { D3D12_RESOURCE_STATE_COMMON };
    let mut out: Option<ID3D12Resource> = None;
    // SAFETY: valid descriptions and an out pointer.
    unsafe { dev.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut out)? };
    out.ok_or_else(windows::core::Error::empty)
}

impl Card {
    /// The fastest real card. Windows' own stand-in draws on the processor, so it does not count.
    pub fn open() -> Result<Card, Fault> {
        let real = |d: &DXGI_ADAPTER_DESC1| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0;
        let found = adapters().into_iter().filter(|a| real(&a.1)).find_map(|(a, d)| Some((device(&a)?, d)));
        let (dev, d) = found.ok_or(Fault::No("no graphics card with Direct3D 12".into()))?;
        Self::on(dev, super::unwide(&d.Description))
    }

    fn on(dev: ID3D12Device, name: String) -> Result<Card, Fault> {
        // A compute queue of its own lets the desktop go on drawing.
        const KIND: D3D12_COMMAND_LIST_TYPE = D3D12_COMMAND_LIST_TYPE_COMPUTE;
        // SAFETY: ordinary Direct3D 12 calls with valid descriptions; the root signature is the one
        // that the compiler put into the shader.
        unsafe {
            let queue = dev.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: KIND, ..Default::default() })?;
            let memory: ID3D12CommandAllocator = dev.CreateCommandAllocator(KIND)?;
            let list: ID3D12GraphicsCommandList = dev.CreateCommandList(0, KIND, &memory, None)?;
            list.Close()?;
            Ok(Card {
                name: name.trim().into(),
                queue,
                memory,
                list,
                root: dev.CreateRootSignature(0, COMPUTE)?,
                fence: dev.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                event: Owned(CreateEventW(None, false, false, None)?),
                ticket: Default::default(),
                result: buffer(&dev, RESULT, false)?,
                copy: buffer(&dev, RESULT, true)?,
                dead: Default::default(),
                dev,
            })
        }
    }

    fn pipeline(&self, code: &[u8]) -> windows::core::Result<ID3D12PipelineState> {
        let mut d = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(self.root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        // SAFETY: the description and the code outlive the call, and the extra reference is given back once.
        unsafe {
            let r = self.dev.CreateComputePipelineState(&d);
            ManuallyDrop::drop(&mut d.pRootSignature);
            r
        }
    }

    /// Sends one list of commands to the card and waits for its end. `record` fills the list.
    ///
    /// Between two lists every buffer falls back to the common state, from which the first use in the
    /// next one brings it into the right state, so no barriers are needed.
    fn send(&self, record: &dyn Fn(&ID3D12GraphicsCommandList)) -> Result<f64, Fault> {
        if self.dead.get() {
            return Err(Fault::No("the graphics card stopped answering".into()));
        }
        // SAFETY: the last list has ended, because this function waits for each one, so its memory may
        // be used again. All objects live as long as the card.
        unsafe {
            self.memory.Reset()?;
            self.list.Reset(&self.memory, None)?;
            self.list.SetComputeRootSignature(&self.root);
            record(&self.list);
            self.list.Close()?;
            let t = Instant::now();
            let list = Some(self.list.cast()?);
            // Until the end is known for sure.
            self.dead.set(true);
            self.queue.ExecuteCommandLists(&[list]);
            let ticket = self.ticket.get() + 1;
            self.ticket.set(ticket);
            self.queue.Signal(&self.fence, ticket)?;
            self.fence.SetEventOnCompletion(ticket, self.event.0)?;
            // Windows resets a card that hangs, and the fence then ends too.
            let done = WaitForSingleObject(self.event.0, 10_000) == WAIT_OBJECT_0;
            self.dev.GetDeviceRemovedReason()?;
            self.dead.set(!done);
            if !done {
                return Err(Fault::No("the graphics card stopped answering".into()));
            }
            Ok(t.elapsed().as_secs_f64())
        }
    }

    /// Runs one test for `rounds` rounds and returns the best one.
    pub fn measure(&self, work: Work, rounds: u32, round: Duration, stop: &dyn Fn() -> bool) -> Result<f64, Fault> {
        let main = self.pipeline(if work == Work::Compute { COMPUTE } else { READ })?;
        // SAFETY: only asks for an address.
        let (result, mut data) = (unsafe { self.result.GetGPUVirtualAddress() }, None);
        if work == Work::Memory {
            let b = buffer(&self.dev, MEMORY, false).map_err(|_| Fault::No("not enough graphics memory is free".into()))?;
            let fill = self.pipeline(FILL)?;
            for c in 0..CHUNKS {
                // SAFETY: each dispatch writes 16 MB at `c * CHUNK`, inside the buffer of 256 MB.
                let r = self.send(&|l| unsafe {
                    l.SetPipelineState(&fill);
                    l.SetComputeRootUnorderedAccessView(0, b.GetGPUVirtualAddress());
                    l.SetComputeRoot32BitConstant(2, c * CHUNK, 0);
                    l.Dispatch(CHUNK / 64, 1, 1);
                });
                if let Err(e) = r {
                    // The card may still be writing to it.
                    std::mem::forget((b, fill, main));
                    return Err(e);
                }
            }
            data = Some(b);
        }
        // `n` dispatches, starting at chunk `from`.
        let batch = |from: u32, n: u32| {
            // SAFETY: the shaders stay inside `result` and `data`; the constants above say by how much.
            let r = self.send(&|l| unsafe {
                l.SetPipelineState(&main);
                l.SetComputeRootUnorderedAccessView(0, result);
                l.SetComputeRoot32BitConstant(2, K.to_bits(), 1);
                if let Some(d) = &data {
                    l.SetComputeRootShaderResourceView(1, d.GetGPUVirtualAddress());
                }
                for i in 0..n {
                    match work {
                        Work::Compute => l.Dispatch(GROUPS, 1, 1),
                        Work::Memory => {
                            l.SetComputeRoot32BitConstant(2, (from + i) % CHUNKS * CHUNK, 0);
                            l.Dispatch(CHUNK / 8192, 1, 1);
                        }
                    }
                }
            });
            if r.is_err() {
                std::mem::forget((data.clone(), main.clone()));
            }
            r
        };
        let each = if work == Work::Compute { OPS } else { CHUNK as f64 * 16.0 };
        // The first batches wake the card up, and find the number of dispatches that fills a batch.
        let (warm, mut n) = (Instant::now(), 1u32);
        while warm.elapsed() < Duration::from_millis(600) {
            if stop() {
                return Err(Fault::Stopped);
            }
            n = next(n, batch(0, n)?);
        }
        let (mut best, mut at, mut chunks) = (0f64, 0, 0);
        let want = if work == Work::Compute { expect_compute() } else { expect_read() };
        for _ in 0..rounds {
            let (mut time, mut done) = (0.0, 0u64);
            while time < round.as_secs_f64() || (chunks < CHUNKS && work == Work::Memory) {
                if stop() {
                    return Err(Fault::Stopped);
                }
                let took = batch(at, n)?;
                (time, done, chunks) = (time + took, done + n as u64, chunks.saturating_add(n));
                at = (at + n) % CHUNKS;
                n = next(n, took);
            }
            best = best.max(done as f64 * each / time / 1e9);
            let bytes = self.read_back()?;
            if !want.iter().zip(bytes.as_chunks::<4>().0).all(|(w, b)| w.to_le_bytes() == *b) {
                return Err(Fault::Wrong);
            }
        }
        Ok(best)
    }

    fn read_back(&self) -> Result<Vec<u8>, Fault> {
        // SAFETY: both buffers have this size, and the copy is complete when `send` returns.
        unsafe {
            self.send(&|l| l.CopyBufferRegion(&self.copy, 0, &self.result, 0, RESULT))?;
            let mut p = std::ptr::null_mut();
            self.copy.Map(0, None, Some(&mut p))?;
            let v = std::slice::from_raw_parts(p.cast::<u8>(), RESULT as usize).to_vec();
            self.copy.Unmap(0, None);
            Ok(v)
        }
    }
}

/// The number of dispatches for the next batch. It grows at most four times, so no batch gets long
/// by surprise.
fn next(n: u32, took: f64) -> u32 {
    (n as f64 * (BATCH / took.max(1e-6)).clamp(0.1, 4.0)).clamp(1.0, 4096.0) as u32
}

/// What `compute` must give: the same steps on the processor.
fn expect_compute() -> Vec<u32> {
    let one = |n: u32| {
        let mut x = [n as f32, (n + 1) as f32, (n + 2) as f32, (n + 3) as f32];
        let mut y = [3f32, 5.0, 7.0, 11.0];
        for _ in 0..128 * 8 {
            for i in 0..4 {
                x[i] += y[i] * K;
                y[i] -= x[i] * K;
            }
        }
        [0, 1, 2, 3].map(|i| x[i].to_bits() ^ y[(i + 1) % 4].to_bits())
    };
    let v: Vec<[u32; 4]> = (0..1024).map(one).collect();
    (0..GROUPS as usize * 64).flat_map(|i| v[i % 1024]).collect()
}

/// What `read` must give for each thread.
fn expect_read() -> Vec<u32> {
    let all = CHUNK * CHUNKS;
    (0..all / 8192)
        .flat_map(|g| (0..64).map(move |t| g * 8192 + t))
        .flat_map(|at| {
            // The sum over i of ((at + i * 64) * 4 + lane) * factor, for i from 0 to 127.
            [0u32, 1, 2, 3].map(|lane| {
                let first = at.wrapping_mul(4).wrapping_add(lane).wrapping_mul(128);
                first.wrapping_add(127 * 64 * 64 * 4).wrapping_mul(2_654_435_761)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also on Windows' own software adapter, so it runs on a PC without a graphics card.
    #[test]
    fn every_adapter_gives_the_same_result() {
        for (a, d) in adapters() {
            let Some(dev) = device(&a) else { continue };
            let c = Card::on(dev, crate::win::unwide(&d.Description)).unwrap();
            for w in [Work::Compute, Work::Memory] {
                match c.measure(w, 1, Duration::from_millis(30), &|| false) {
                    Ok(v) => assert!(v > 0.0),
                    Err(e) => assert!(matches!(&e, Fault::No(s) if s.contains("memory")), "{w:?}: {e:?}"),
                }
            }
            assert_eq!(c.measure(Work::Compute, 1, Duration::from_millis(30), &|| true), Err(Fault::Stopped));
        }
    }

    #[test]
    fn batches_stay_short() {
        assert_eq!((next(1, 1e-9), next(4096, 0.0001)), (4, 4096));
        assert_eq!((next(100, 0.015), next(100, 1.0), next(1, 1.0)), (100, 10, 1));
    }

    #[test]
    fn the_expected_results_are_fixed() {
        let sum = |v: Vec<u32>| v.iter().fold(1u64, |a, x| a.wrapping_mul(0x100_0000_01B3) ^ *x as u64);
        assert_eq!((sum(expect_compute()), sum(expect_read())), (5_560_044_539_219_150_465, 15_984_492_708_875_993_089));
    }
}
