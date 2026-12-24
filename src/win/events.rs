//! Reads Windows event logs as XML and picks single fields out of it.

use super::{aligned, unwide, wide};
use windows::Win32::System::EventLog::*;
use windows::core::PCWSTR;

struct Handle(EVT_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        unsafe {
            let _ = EvtClose(self.0);
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum EventError {
    Denied,
    Other,
}

/// Newest events first, at most `max`.
pub fn query(channel: &str, filter: &str, max: usize) -> Result<Vec<String>, EventError> {
    let (c, f) = (wide(channel), wide(filter));
    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
    // SAFETY: strings are NUL-terminated, every event handle is closed by `Handle`, and the
    // render buffer is sized by a first call.
    unsafe {
        let q = EvtQuery(None, PCWSTR(c.as_ptr()), PCWSTR(f.as_ptr()), flags)
            .map_err(|e| if e.code() == windows::Win32::Foundation::E_ACCESSDENIED { EventError::Denied } else { EventError::Other })?;
        let q = Handle(q);
        let mut out = Vec::new();
        while out.len() < max {
            let (mut batch, mut n) = ([0isize; 16], 0);
            // A busy log can take a while. The end of the log is reported at once.
            if EvtNext(q.0, &mut batch, 10_000, 0, &mut n).is_err() || n == 0 {
                break;
            }
            for e in &batch[..n as usize] {
                let e = Handle(EVT_HANDLE(*e));
                let (mut used, mut props) = (0, 0);
                let _ = EvtRender(None, e.0, EvtRenderEventXml.0, 0, None, &mut used, &mut props);
                let mut buf = aligned(used as usize);
                let p = buf.as_mut_ptr().cast();
                if EvtRender(None, e.0, EvtRenderEventXml.0, used, Some(p), &mut used, &mut props).is_ok() {
                    out.push(unwide(std::slice::from_raw_parts(p.cast::<u16>(), used as usize / 2)));
                }
            }
        }
        out.truncate(max);
        Ok(out)
    }
}

/// The text of `<Data Name='name'>...</Data>`.
pub fn field(xml: &str, name: &str) -> Option<String> {
    let at = [format!("Name='{name}'>"), format!("Name=\"{name}\">")].iter().find_map(|k| xml.find(k.as_str()).map(|i| i + k.len()))?;
    let rest = &xml[at..];
    let text = &rest[..rest.find('<')?];
    // `&amp;` last, or "&amp;lt;" would become "<".
    let marks = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
    Some(marks.iter().fold(text.to_string(), |t, m| t.replace(m.0, m.1)))
}

pub fn number(xml: &str, name: &str) -> Option<f64> {
    field(xml, name)?.parse().ok()
}

/// When the event was written, in Unix seconds.
pub fn time(xml: &str) -> Option<i64> {
    let at = xml.find("SystemTime=")? + 12;
    parse_iso(xml.get(at..at + 19)?)
}

/// `2026-12-23T08:41:02` (UTC) to Unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    Some(days(y, m, d) * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

/// Days from 1970-01-01 to a date in the Gregorian calendar.
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (m * 153 + 2) / 5 + d - 1 - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_fields_and_time() {
        let xml = "<Event><System><TimeCreated SystemTime='2026-12-23T08:41:02.1234567Z'/></System>\
                   <EventData><Data Name='BootTime'>14200</Data><Data Name=\"X\">y &amp; z</Data></EventData></Event>";
        assert_eq!(number(xml, "BootTime"), Some(14200.0));
        assert_eq!(field(xml, "X").as_deref(), Some("y & z"));
        assert_eq!(field(xml, "None"), None);
        assert_eq!(time(xml), Some(1_798_015_262));
        assert_eq!(parse_iso("1970-01-02T00:00:01"), Some(86_401));
        assert_eq!(parse_iso("garbage"), None);
    }
}
