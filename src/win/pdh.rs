//! Windows performance counters, by their English names so any display language works.

use super::{aligned, from_pwstr, wide};
use windows::Win32::System::Performance::*;
use windows::core::PCWSTR;

/// Lets counters such as "% Processor Performance" go above 100.
const NOCAP100: u32 = 0x8000;

pub struct Query {
    q: PDH_HQUERY,
    counters: Vec<Option<PDH_HCOUNTER>>,
}

// SAFETY: PDH handles may be used from any thread; `Query` is only used by one at a time.
unsafe impl Send for Query {}

impl Query {
    /// Missing counters are kept as gaps and read as `None`.
    pub fn new(paths: &[&str]) -> Option<Self> {
        let mut q = PDH_HQUERY::default();
        // SAFETY: `q` is written on success; paths are NUL-terminated.
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let counters = paths
                .iter()
                .map(|p| {
                    let (w, mut c) = (wide(p), PDH_HCOUNTER::default());
                    (PdhAddEnglishCounterW(q, PCWSTR(w.as_ptr()), 0, &mut c) == 0).then_some(c)
                })
                .collect();
            Some(Query { q, counters })
        }
    }

    /// Stands in for a query Windows refused: every value is missing.
    pub fn none() -> Self {
        Query { q: PDH_HQUERY::default(), counters: vec![] }
    }

    pub fn collect(&self) {
        // SAFETY: the query is open for the life of `self`.
        unsafe { PdhCollectQueryData(self.q) };
    }

    pub fn value(&self, i: usize) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: PDH fills `v` as a double because that format was requested.
        unsafe {
            let ok =
                PdhGetFormattedCounterValue(self.counters.get(i).copied().flatten()?, PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100), None, &mut v);
            (ok == 0).then_some(v.Anonymous.doubleValue)
        }
    }

    /// All instances of a wildcard counter.
    pub fn array(&self, i: usize) -> Vec<(String, f64)> {
        let Some(c) = self.counters.get(i).copied().flatten() else { return Vec::new() };
        let (mut bytes, mut n) = (0u32, 0u32);
        // SAFETY: first call returns the needed size, second fills an aligned buffer of that size.
        unsafe {
            PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut n, None);
            if bytes == 0 {
                return Vec::new();
            }
            let mut buf = aligned(bytes as usize);
            let p = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut n, Some(p)) != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(p, n as usize)
                .iter()
                // No valid value means nothing happened, for example on a core that slept all along.
                .map(|i| (from_pwstr(i.szName), if i.FmtValue.CStatus <= 1 { i.FmtValue.Anonymous.doubleValue } else { 0.0 }))
                .collect()
        }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, closed once.
        unsafe { PdhCloseQuery(self.q) };
    }
}
