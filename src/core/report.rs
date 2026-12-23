//! Exports a scan as HTML or Markdown. The files stay on the PC.

use super::fmt::span;
use super::model::{Area, Finding, Fix, Severity};
use super::prelude::{driver_version, size};
use super::scan::Scan;
use crate::win::locale;
use std::fmt::Write;
use std::net::IpAddr;

fn word(s: Severity) -> &'static str {
    match s {
        Severity::Skipped => "not checked",
        Severity::Fine => "fine",
        Severity::Info => "tip",
        Severity::Warn => "worth fixing",
        Severity::Problem => "problem",
    }
}

/// The hardware list, also used by "copy as text".
pub fn hardware(s: &Scan) -> Vec<(&'static str, String)> {
    let s = &s.snapshot;
    let mut v = vec![
        ("PC", format!("{} {}", s.pc.maker, s.pc.model)),
        ("Computer name", s.pc.name.clone()),
        ("Serial number", s.pc.serial.clone()),
        ("Windows", format!("{} build {}, up {}", s.pc.os, s.pc.build, span(s.pc.uptime_s))),
        ("BIOS", format!("{} ({})", s.pc.bios, s.pc.bios_date)),
        ("Processor", format!("{}, {} cores, {} threads", s.cpu.name, s.cpu.cores, s.cpu.threads)),
    ];
    for g in &s.gpus {
        v.push(("Graphics", format!("{}, driver {}", g.name, driver_version(g))));
    }
    v.push(("Memory", format!("{} in {} modules", size(s.ram.total), s.ram.modules.len())));
    for d in &s.disks {
        v.push(("Drive", format!("{} {}, {}", d.model, d.bus, size(d.size))));
    }
    for d in &s.displays {
        v.push(("Display", format!("{} x {}, {} Hz of {} Hz", d.width, d.height, d.hz, d.max_hz)));
    }
    v.retain(|x| !x.1.trim().is_empty());
    v
}

fn fix_lines(f: &Finding) -> Vec<String> {
    match &f.fix {
        Fix::None => vec![],
        Fix::OneClick { changes, note, .. } => {
            let mut v: Vec<_> = changes.iter().map(|c| format!("{}: {} → {}", c.label, c.old_text, c.new_text)).collect();
            v.push(note.clone());
            v
        }
        Fix::Guided { steps, note, .. } => {
            let mut v: Vec<_> = steps.iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)).collect();
            v.push(note.clone());
            v
        }
    }
    .into_iter()
    .filter(|l| !l.is_empty())
    .collect()
}

pub fn markdown(s: &Scan) -> String {
    let mut o = format!("# Triage report\n\n{} · health {} of 100\n\n", locale::date(s.snapshot.taken), s.health());
    o += "| | |\n|---|---|\n";
    for (k, v) in hardware(s) {
        writeln!(o, "| {k} | {} |", v.replace('|', "/")).unwrap();
    }
    for a in Area::ALL {
        writeln!(o, "\n## {}\n", a.title()).unwrap();
        for f in s.findings.iter().filter(|f| f.area == a) {
            writeln!(o, "- **{}** ({})", f.title, word(f.severity)).unwrap();
            if f.severity == Severity::Fine {
                continue;
            }
            writeln!(o, "  - {}", f.what).unwrap();
            for (k, v) in &f.evidence {
                writeln!(o, "  - {k}: {v}").unwrap();
            }
            for l in fix_lines(f).iter().filter(|_| f.to_fix()) {
                writeln!(o, "  - fix: {l}").unwrap();
            }
        }
    }
    o
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One self-contained page: no scripts, nothing loaded from anywhere.
pub fn html(s: &Scan) -> String {
    let mut o = String::from(HEAD);
    write!(
        o,
        "<h1>Triage report</h1><p class=dim>{} · health <b>{}</b> of 100</p><table>",
        esc(&locale::date(s.snapshot.taken)),
        s.health()
    )
    .unwrap();
    for (k, v) in hardware(s) {
        write!(o, "<tr><th>{k}<td>{}", esc(&v)).unwrap();
    }
    o += "</table>";
    for a in Area::ALL {
        write!(o, "<h2>{}</h2>", esc(a.title())).unwrap();
        for f in s.findings.iter().filter(|f| f.area == a) {
            let open = if f.to_fix() { " open" } else { "" };
            write!(o, "<details{open} class=s{}><summary>{} <span>{}</span></summary>", f.severity as u8, esc(&f.title), word(f.severity))
                .unwrap();
            write!(o, "<p>{}<p class=dim>{}", esc(&f.what), esc(&f.why)).unwrap();
            if !f.evidence.is_empty() {
                o += "<table>";
                for (k, v) in &f.evidence {
                    write!(o, "<tr><th>{}<td>{}", esc(k), esc(v)).unwrap();
                }
                o += "</table>";
            }
            for l in fix_lines(f) {
                write!(o, "<p>{}", esc(&l)).unwrap();
            }
            o += "</details>";
        }
    }
    o + "</main></html>"
}

const HEAD: &str = "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'>\
<title>Triage report</title><style>\
body{background:#0e0e10;color:#e5e7eb;font:15px/1.5 ui-monospace,Consolas,monospace}\
main{max-width:52rem;margin:2rem auto;padding:0 1rem}h1,h2,b{color:#fafafa}h2{font-size:1rem;margin-top:2rem}\
.dim,th{color:#a1a1aa;font-weight:400}th{text-align:left;padding-right:2rem;vertical-align:top}\
details{border:1px solid #3f3f46;background:#131316;padding:.5rem 1rem;margin:.5rem 0}\
summary{cursor:pointer}summary span{float:right;color:#8dbf9a}\
.s0 span,.s2 span{color:#a1a1aa}.s3{border-color:#d6b26e}.s3 span{color:#d6b26e}.s4{border-color:#df8ca3}.s4 span{color:#df8ca3}\
</style><main>";

/// Names that identify the user, found nowhere else.
pub struct Secrets(Vec<(String, &'static str)>);

impl Secrets {
    pub fn new(s: &Scan, user: &str, home: &str) -> Self {
        let p = &s.snapshot;
        let mut v = vec![
            (home.to_string(), "[home folder]"),
            (p.pc.name.clone(), "[computer name]"),
            (p.pc.serial.clone(), "[serial number]"),
            (user.to_string(), "[user name]"),
        ];
        if let Some(w) = &p.wifi {
            v.push((w.ssid.clone(), "[network name]"));
        }
        v.retain(|x| !x.0.trim().is_empty());
        // Longest first, so a name inside a longer one does not break it up.
        v.sort_by_key(|x| std::cmp::Reverse(x.0.len()));
        Secrets(v)
    }
    pub fn real(s: &Scan) -> Self {
        let var = |n| std::env::var(n).unwrap_or_default();
        Self::new(s, &var("USERNAME"), &var("USERPROFILE"))
    }

    /// Removes the names, and anything that looks like an IP or MAC address.
    pub fn remove(&self, text: &str) -> String {
        let mut t = text.to_string();
        for (secret, mark) in &self.0 {
            t = replace_word(&t, secret, mark);
            t = replace_word(&t, &esc(secret), mark);
        }
        addresses(&t)
    }
}

/// Replaces whole words, ignoring case.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    let (t, w): (Vec<char>, Vec<char>) = (text.chars().collect(), word.chars().collect());
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    while i < t.len() {
        let hit = t.len() - i >= w.len()
            && w.iter().zip(&t[i..]).all(|(a, b)| same(*a, *b))
            && edge(i.checked_sub(1).map(|j| t[j]))
            && edge(t.get(i + w.len()).copied());
        if hit {
            out += with;
            i += w.len();
        } else {
            out.push(t[i]);
            i += 1;
        }
    }
    out
}

fn addresses(text: &str) -> String {
    let part = |c: char| c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '-');
    let (mut out, mut token) = (String::with_capacity(text.len()), String::new());
    for c in text.chars().chain(['\0']) {
        if part(c) {
            token.push(c);
            continue;
        }
        let core = token.trim_matches(['.', '-']).trim_end_matches(':');
        let mac = core.len() == 17
            && core.split([':', '-']).count() == 6
            && core.split([':', '-']).all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
        let ip = core.contains(['.', ':'])
            && core.len() > 3
            && (core.parse::<IpAddr>().is_ok() || core.parse::<std::net::SocketAddrV4>().is_ok());
        if mac || ip {
            out += &token.replacen(core, if mac { "[MAC address]" } else { "[IP address]" }, 1);
        } else {
            out += &token;
        }
        token.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Config;

    fn scan() -> Scan {
        let mut s = Scan { quick: false, snapshot: crate::core::sample::troubled(), findings: vec![] };
        s.recheck(&Config::default());
        s
    }

    #[test]
    fn reports_contain_every_finding_and_are_escaped() {
        let mut s = scan();
        s.findings[0].title = "<script>x".into();
        let (m, h) = (markdown(&s), html(&s));
        for f in &s.findings[1..] {
            assert!(m.contains(&f.title) && h.contains(&esc(&f.title)), "{}", f.title);
        }
        assert!(!h.contains("<script") && !h.contains("http"));
        assert!(m.contains("DEMO-PC") && m.contains("SN-12345"));
    }

    #[test]
    fn identifying_info_is_removed() {
        let s = scan();
        let x = Secrets::new(&s, "Sam", r"C:\Users\Sam");
        for t in [markdown(&s), html(&s)] {
            let t = x.remove(&t);
            for secret in ["DEMO-PC", "SN-12345", "HomeNet", "192.168.1.1"] {
                assert!(!t.contains(secret), "{secret} leaked");
            }
        }
        assert_eq!(x.remove(r"c:\users\sam\Desktop and SAM, sample"), r"[home folder]\Desktop and [user name], sample");
        assert_eq!(x.remove("mac 0A:1b:2C:3d:4E:5f, ip fe80::1:2 end."), "mac [MAC address], ip [IP address] end.");
        assert_eq!(
            x.remove("10.0.0.7:53 driver 32.0.15.9144 at 2:14, v0.1.0"),
            "10.0.0.7:53 driver 32.0.15.9144 at 2:14, v0.1.0".replace("10.0.0.7:53", "[IP address]")
        );
    }
}
