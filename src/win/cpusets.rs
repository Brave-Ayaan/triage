//! Which logical processors are fast and which are slow ones, and keeping a thread on some of them.

use windows::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadSelectedCpuSets};

/// The ids of the fast and of all slower logical processors. `None` when all are of one kind.
pub fn kinds() -> Option<[Vec<u32>; 2]> {
    let mut all: Vec<(u32, u8)> = Vec::new();
    // SAFETY: the first call asks for the size. The entries are walked by their own Size field, only
    // inside the length that Windows gave, and only the CpuSet form exists.
    unsafe {
        let mut n = 0;
        let _ = GetSystemCpuSetInformation(None, 0, &mut n, None, None);
        let mut b = super::aligned(n as usize);
        let p = b.as_mut_ptr().cast::<SYSTEM_CPU_SET_INFORMATION>();
        if !GetSystemCpuSetInformation(Some(p), n, &mut n, None, None).as_bool() {
            return None;
        }
        let mut at = 0;
        while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= n as usize {
            let e = p.byte_add(at);
            let set = &raw const (*e).Anonymous.CpuSet;
            all.push(((*set).Id, (*set).EfficiencyClass));
            at += ((*e).Size as usize).max(8);
        }
    }
    split(&all)
}

/// The class goes up with the speed.
fn split(all: &[(u32, u8)]) -> Option<[Vec<u32>; 2]> {
    let top = all.iter().map(|x| x.1).max()?;
    let (fast, slow): (Vec<_>, Vec<_>) = all.iter().partition(|x| x.1 == top);
    let ids = |v: Vec<(u32, u8)>| v.into_iter().map(|x| x.0).collect::<Vec<_>>();
    (!slow.is_empty()).then(|| [ids(fast), ids(slow)])
}

/// Keeps this thread on these processors until it ends. False when Windows refused.
pub fn stay_on(ids: &[u32]) -> bool {
    // SAFETY: the pseudo handle of this thread, and a slice that knows its length.
    unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), ids).as_bool() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_by_speed() {
        assert_eq!(super::split(&[(256, 1), (257, 1), (258, 0)]), Some([vec![256, 257], vec![258]]));
        assert_eq!(super::split(&[(1, 2), (2, 1), (3, 0)]), Some([vec![1], vec![2, 3]]), "three kinds");
        assert_eq!((super::split(&[(1, 0), (2, 0)]), super::split(&[])), (None, None));
        for k in super::kinds().iter().flatten() {
            assert!(std::thread::scope(|s| s.spawn(|| super::stay_on(k)).join().unwrap()));
        }
    }
}
