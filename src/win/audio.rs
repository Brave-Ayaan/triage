//! Which programs play or record sound right now.

use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{Interface, Result};

/// The processes with a running sound stream on any device. Empty when Windows does not say.
pub fn active() -> Vec<u32> {
    let get = || -> Result<Vec<u32>> {
        let mut out = Vec::new();
        // SAFETY: COM calls on interfaces owned by the windows crate. COM is started for this thread;
        // doing it twice is harmless.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = all.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)?;
            for i in 0..devices.GetCount()? {
                // A device that fails says nothing about the others.
                let _ = || -> Result<()> {
                    let m: IAudioSessionManager2 = devices.Item(i)?.Activate(CLSCTX_ALL, None)?;
                    let list = m.GetSessionEnumerator()?;
                    for i in 0..list.GetCount()? {
                        let s = list.GetSession(i)?;
                        if s.GetState()? == AudioSessionStateActive {
                            out.push(s.cast::<IAudioSessionControl2>()?.GetProcessId()?);
                        }
                    }
                    Ok(())
                }();
            }
        }
        Ok(out)
    };
    get().unwrap_or_default()
}
