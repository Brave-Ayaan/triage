//! A light graphics test: a compute shader on the fastest adapter, in batches long enough that
//! waiting for the result does not count.

use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR};

const SHADER: &str = "RWStructuredBuffer<float4> b : register(u0);
[numthreads(64,1,1)] void main(uint3 id : SV_DispatchThreadID) {
  float4 v = b[id.x] + id.x;
  for (int i = 0; i < 256; i++) v = v * 0.999 + v.yzwx * 0.001;
  b[id.x] = v;
}";
const GROUPS: u32 = 4096;
/// 64 threads x 256 rounds x 4 lanes x 3 operations.
const OPS: f64 = GROUPS as f64 * 64.0 * 256.0 * 4.0 * 3.0;

/// The shader, ready to run.
struct Card {
    ctx: ID3D11DeviceContext,
    dev: ID3D11Device,
    buf: ID3D11Buffer,
    view: ID3D11UnorderedAccessView,
    done: ID3D11Asynchronous,
}

/// `None` when there is no Direct3D 11 graphics.
fn open() -> Option<Card> {
    // SAFETY: ordinary Direct3D 11 calls; every out value is checked before use and all objects
    // are reference-counted by the windows crate.
    unsafe {
        // Windows' own preference puts the high-performance adapter first.
        let factory = CreateDXGIFactory1::<IDXGIFactory6>().ok()?;
        let all = (0..).map_while(|i| factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok());
        // Without a real chip Windows draws on the processor, which is not a graphics result.
        let real = |a: &IDXGIAdapter1| a.GetDesc1().is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0);
        let adapter = { all }.find(real)?;
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            Default::default(),
            Default::default(),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .ok()?;
        let (dev, ctx) = (dev?, ctx?);

        let mut code = None;
        let (entry, target) = (PCSTR(c"main".as_ptr().cast()), PCSTR(c"cs_5_0".as_ptr().cast()));
        D3DCompile(SHADER.as_ptr().cast(), SHADER.len(), PCSTR::null(), None, None, entry, target, 0, 0, &mut code, None).ok()?;
        let code = code?;
        let code = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let mut shader = None;
        dev.CreateComputeShader(code, None, Some(&mut shader)).ok()?;

        let desc = D3D11_BUFFER_DESC {
            ByteWidth: GROUPS * 64 * 16,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: 16,
            ..Default::default()
        };
        let (mut buf, mut view) = (None, None);
        dev.CreateBuffer(&desc, None, Some(&mut buf)).ok()?;
        let buf = buf?;
        dev.CreateUnorderedAccessView(&buf, None, Some(&mut view)).ok()?;
        ctx.CSSetShader(&shader?, None);
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
        let mut done = None;
        let q = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
        dev.CreateQuery(&q, Some(&mut done)).ok()?;
        let done: ID3D11Asynchronous = done?.cast().ok()?;
        Some(Card { ctx, dev, buf, view: view?, done })
    }
}

impl Card {
    /// Runs the shader `n` times and waits for the end.
    fn batch(&self, n: u32) -> Option<Duration> {
        let (t, mut waited) = (Instant::now(), Duration::ZERO);
        // SAFETY: calls on live objects, and `ready` is as large as the answer.
        unsafe {
            for _ in 0..n {
                self.ctx.Dispatch(GROUPS, 1, 1);
            }
            self.ctx.End(&self.done);
            let mut ready = 0i32;
            loop {
                self.ctx.GetData(&self.done, Some((&raw mut ready).cast()), 4, 0).ok()?;
                if ready != 0 {
                    break;
                }
                if waited > Duration::from_secs(3) {
                    return None;
                }
                let nap = Instant::now();
                std::thread::sleep(Duration::from_micros(50));
                // A long nap means the PC slept, not that the card is slow.
                waited += nap.elapsed().min(Duration::from_millis(100));
            }
        }
        Some(t.elapsed())
    }

    /// Wakes the card up. The batch grows until one takes 15 ms or so: long enough to keep the card
    /// busy between two looks, short enough to keep the desktop smooth.
    fn warm_up(&self, stop: &dyn Fn() -> bool) -> Option<u32> {
        let (warm, mut size) = (Instant::now(), 4u32);
        while warm.elapsed() < Duration::from_millis(600) && !stop() {
            let took = self.batch(size)?.as_secs_f64().max(1e-6);
            size = (size as f64 * (0.015 / took).clamp(0.5, 4.0)).clamp(1.0, 8192.0) as u32;
        }
        Some(size)
    }

    /// What the shader calculated, from the card's memory.
    fn result(&self, copy: &ID3D11Buffer) -> Option<Vec<u8>> {
        // SAFETY: the mapped memory has the size of the buffer and is read before it is unmapped.
        unsafe {
            self.ctx.CopyResource(copy, &self.buf);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let v = std::slice::from_raw_parts(m.pData.cast::<u8>(), (GROUPS * 64 * 16) as usize).to_vec();
            self.ctx.Unmap(copy, 0);
            Some(v)
        }
    }
}

/// Billions of operations per second, or `None` when there is no Direct3D 11 graphics.
pub fn run(time: Duration, stop: &dyn Fn() -> bool) -> Option<f64> {
    let card = open()?;
    let size = card.warm_up(stop)?;
    let (t, mut n) = (Instant::now(), 0u32);
    while t.elapsed() < time && !stop() {
        card.batch(size)?;
        n += size;
    }
    (n > 0).then(|| n as f64 * OPS / t.elapsed().as_secs_f64() / 1e9)
}

/// Repeats the same calculation until `stop`. `round` hears after each one whether the result was
/// the same as the first. `None` when the card does not work, or stopped working.
pub fn stress(stop: &dyn Fn() -> bool, round: &dyn Fn(bool)) -> Option<()> {
    let card = open()?;
    let size = card.warm_up(stop)?;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: GROUPS * 64 * 16,
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut copy = None;
    // SAFETY: a valid description and out pointer.
    unsafe { card.dev.CreateBuffer(&desc, None, Some(&mut copy)).ok()? };
    let (copy, mut first) = (copy?, None);
    while !stop() {
        // SAFETY: the view belongs to this device.
        unsafe { card.ctx.ClearUnorderedAccessViewUint(&card.view, &[0; 4]) };
        for _ in 0..20 {
            if stop() {
                return Some(());
            }
            card.batch(size)?;
        }
        let now = card.result(&copy)?;
        round(*first.get_or_insert_with(|| now.clone()) == now);
    }
    Some(())
}
