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

/// Billions of operations per second, or `None` when there is no Direct3D 11 graphics.
pub fn run(time: Duration, stop: &dyn Fn() -> bool) -> Option<f64> {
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
        dev.CreateUnorderedAccessView(&buf?, None, Some(&mut view)).ok()?;
        ctx.CSSetShader(&shader?, None);
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);

        let mut done = None;
        let q = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
        dev.CreateQuery(&q, Some(&mut done)).ok()?;
        let done: ID3D11Asynchronous = done?.cast().ok()?;
        let batch = |n: u32| -> Option<Duration> {
            let t = Instant::now();
            for _ in 0..n {
                ctx.Dispatch(GROUPS, 1, 1);
            }
            ctx.End(&done);
            let mut ready = 0i32;
            loop {
                ctx.GetData(&done, Some((&raw mut ready).cast()), 4, 0).ok()?;
                if ready != 0 {
                    break;
                }
                std::thread::sleep(Duration::from_micros(50));
                if t.elapsed() > Duration::from_secs(3) {
                    return None;
                }
            }
            Some(t.elapsed())
        };
        // The card wakes up here, and the batch grows until one takes 15 ms or so: long enough to
        // keep the card busy between two looks, short enough to keep the desktop smooth.
        let (warm, mut size) = (Instant::now(), 4u32);
        while warm.elapsed() < Duration::from_millis(600) && !stop() {
            let took = batch(size)?.as_secs_f64().max(1e-6);
            size = (size as f64 * (0.015 / took).clamp(0.5, 4.0)).clamp(1.0, 8192.0) as u32;
        }
        let (t, mut n) = (Instant::now(), 0u32);
        while t.elapsed() < time && !stop() {
            batch(size)?;
            n += size;
        }
        (n > 0).then(|| n as f64 * OPS / t.elapsed().as_secs_f64() / 1e9)
    }
}
