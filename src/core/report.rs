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

/// The scan with every text that will be shown cleaned of names and addresses. It happens before
/// the page is built, so escaping cannot hide a name and a short name cannot damage the page.
fn shown(s: &Scan, keep: bool) -> (Vec<(&'static str, String)>, Vec<Finding>) {
    let (mut h, mut f) = (hardware(s), s.findings.clone());
    if !keep {
        let x = Secrets::real(s);
        h.iter_mut().for_each(|v| v.1 = x.remove(&v.1));
        // These two are secret whatever they look like. `remove` leaves short ones alone.
        h.retain(|v| !matches!(v.0, "Computer name" | "Serial number"));
        f.iter_mut().for_each(|f| x.finding(f));
    }
    (h, f)
}

/// Program names can contain anything, even a link to a picture that loads when the text is
/// pasted into a forum.
pub fn md(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '#' | '!') {
            o.push('\\');
        }
        o.push(if c == '\n' { ' ' } else { c });
    }
    o
}

pub fn markdown(s: &Scan, keep: bool) -> String {
    let (hardware, findings) = shown(s, keep);
    let mut o = format!("# Triage report\n\n{} · health {} of 100\n\n", locale::date(s.snapshot.taken), s.health());
    o += "| | |\n|---|---|\n";
    for (k, v) in hardware {
        writeln!(o, "| {k} | {} |", md(&v)).unwrap();
    }
    for a in Area::ALL {
        writeln!(o, "\n## {}\n", a.title()).unwrap();
        for f in findings.iter().filter(|f| f.area == a) {
            writeln!(o, "- **{}** ({})", md(&f.title), word(f.severity)).unwrap();
            if f.severity == Severity::Fine {
                continue;
            }
            writeln!(o, "  - {}", md(&f.what)).unwrap();
            for (k, v) in &f.evidence {
                writeln!(o, "  - {}: {}", md(k), md(v)).unwrap();
            }
            for l in fix_lines(f).iter().filter(|_| f.to_fix()) {
                writeln!(o, "  - fix: {}", md(l)).unwrap();
            }
        }
    }
    o
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One self-contained page: no scripts, nothing loaded from anywhere.
pub fn html(s: &Scan, keep: bool) -> String {
    let (hardware, findings) = shown(s, keep);
    let mut o = String::from(HEAD);
    write!(
        o,
        "<h1>Triage report</h1><p class=dim>{} · health <b>{}</b> of 100</p><table>",
        esc(&locale::date(s.snapshot.taken)),
        s.health()
    )
    .unwrap();
    for (k, v) in hardware {
        write!(o, "<tr><th>{k}<td>{}", esc(&v)).unwrap();
    }
    o += "</table>";
    for a in Area::ALL {
        write!(o, "<h2>{}</h2>", esc(a.title())).unwrap();
        for f in findings.iter().filter(|f| f.area == a) {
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

pub const HEAD: &str = "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'>\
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

/// What makers write when they have no serial number.
const NO_SERIAL: [&str; 8] =
    ["to be filled by o.e.m.", "default string", "system serial number", "none", "not specified", "not applicable", "unknown", "invalid"];

impl Secrets {
    pub fn new(s: &Scan, users: &[&str], home: &str) -> Self {
        Self::of(&s.snapshot.pc.name, &s.snapshot.pc.serial, users, home, "[home folder]")
    }
    /// The names of this PC and its user, without a scan. Paths begin with "~".
    pub fn here() -> Self {
        let var = |n| std::env::var(n).unwrap_or_default();
        let users = [var("USERNAME"), crate::win::security::display_name()];
        Self::of(&var("COMPUTERNAME"), "", &[&users[0], &users[1]], &var("USERPROFILE"), "~")
    }
    /// `mark` stands for the user's own folder.
    pub fn of(pc: &str, serial: &str, users: &[&str], home: &str, mark: &'static str) -> Self {
        let serial = serial.trim();
        let real = serial.len() > 4 && serial.chars().any(|c| c != '0') && !NO_SERIAL.contains(&serial.to_lowercase().as_str());
        let mut v = vec![(home.trim_end_matches('\\').to_string(), mark), (pc.to_string(), "[computer name]")];
        v.extend(real.then(|| (serial.to_string(), "[serial number]")));
        v.extend(users.iter().map(|u| (u.trim().to_string(), "[user name]")));
        // The folder can have another name than the account.
        let folder = home.trim_end_matches('\\').rsplit('\\').next().unwrap_or("");
        v.push((folder.to_string(), "[user name]"));
        v.retain(|x| !x.0.trim().is_empty());
        // Longest first, so a name inside a longer one does not break it up.
        v.sort_by_key(|x| std::cmp::Reverse(x.0.len()));
        v.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
        Secrets(v)
    }
    pub fn real(s: &Scan) -> Self {
        let var = |n| std::env::var(n).unwrap_or_default();
        Self::new(s, &[&var("USERNAME"), &crate::win::security::display_name()], &var("USERPROFILE"))
    }

    /// Removes the names, and anything that looks like an IP or MAC address.
    pub fn remove(&self, text: &str) -> String {
        let mut t = text.to_string();
        for (secret, mark) in &self.0 {
            // "Al" or "Max" is also an ordinary word, so a short name only counts inside a path.
            if secret.chars().count() < 4 {
                for c in ['\\', '/'] {
                    t = replace_word(&t, &format!("{c}{secret}{c}"), &format!("{c}{mark}{c}"));
                }
            } else {
                t = replace_word(&t, secret, mark);
            }
        }
        accounts(&addresses(&t))
    }

    fn finding(&self, f: &mut Finding) {
        let mut all = vec![&mut f.title, &mut f.what, &mut f.why, &mut f.impact];
        f.evidence.iter_mut().for_each(|(k, v)| all.extend([k, v]));
        match &mut f.fix {
            Fix::None => {}
            Fix::OneClick { changes, note, .. } => {
                all.push(note);
                changes.iter_mut().for_each(|c| all.extend([&mut c.label, &mut c.old_text, &mut c.new_text]));
            }
            Fix::Guided { steps, note, .. } => {
                all.push(note);
                all.extend(steps);
            }
        }
        all.into_iter().for_each(|t| *t = self.remove(t));
    }

    /// The same for every text in a JSON value.
    pub fn remove_json(&self, v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => *s = self.remove(s),
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| self.remove_json(x)),
            serde_json::Value::Object(o) => o.values_mut().for_each(|x| self.remove_json(x)),
            _ => {}
        }
    }
}

/// Replaces whole words, ignoring case.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    // A word that starts or ends with a slash brings its own edge.
    let edge = |c: Option<char>| word.starts_with(['\\', '/']) || !c.is_some_and(char::is_alphanumeric);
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

/// The number Windows gives an account: "S-1-5-21-", or "S-1-12-1-" for one of a company, and four more parts.
fn accounts(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    const KINDS: [&str; 2] = ["S-1-5-21-", "S-1-12-1-"];
    while let Some(i) = KINDS.iter().filter_map(|k| rest.find(k)).min() {
        out += &rest[..i];
        out += "[account]";
        rest = rest[i + 9..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
    }
    out + rest
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// The mark for a piece of text that is an address as a whole.
fn address(t: &str) -> Option<&'static str> {
    let groups = |sep: char, count: usize, len: usize| t.split(sep).count() == count && t.split(sep).all(|p| hex(p, len));
    let plain = hex(t, 12) && t.contains(|c: char| c.is_ascii_digit()) && t.contains(|c: char| c.is_ascii_alphabetic());
    if groups(':', 6, 2) || groups('-', 6, 2) || groups('.', 3, 4) && t.contains(|c: char| c.is_ascii_alphabetic()) || plain {
        return Some("[MAC address]");
    }
    let ip = t.contains(['.', ':']) && t.len() > 3 && (t.parse::<IpAddr>().is_ok() || t.parse::<std::net::SocketAddrV4>().is_ok());
    ip.then_some("[IP address]")
}

fn addresses(text: &str) -> String {
    let part = |c: char| c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '-');
    let (mut out, mut token) = (String::with_capacity(text.len()), String::new());
    for c in text.chars().chain(['\0']) {
        if part(c) {
            token.push(c);
            continue;
        }
        // "version 1.2.3.4" is not an address.
        let before = out.trim_end().to_lowercase();
        let version = ["version", "driver", "build", "firmware", "bios"].iter().any(|w| before.ends_with(w));
        // "thread::add::begin" is the name of a function, although parts of it look like an address.
        let hex = |c: char| c.is_ascii_hexdigit();
        let after = out.ends_with(char::is_alphanumeric) && token.trim_start_matches(hex).starts_with("::");
        let code = after || c.is_alphabetic() && token.trim_end_matches(hex).ends_with("::");
        out += &if version || code { token.clone() } else { mark(&token) };
        token.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// A GUID that tells nothing about a PC. One of version 1 ends in the network address of the PC that
/// made it, which is only harmless for Windows' own device classes.
fn harmless_guid(t: &str) -> bool {
    let p: Vec<&str> = t.split('-').collect();
    p.len() == 5
        && p.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| hex(p, n))
        && (!p[2].starts_with('1') || p[4].eq_ignore_ascii_case("08002be10318"))
}

/// Replaces a token that is an address, with or without punctuation, or the addresses in it.
fn mark(token: &str) -> String {
    let short = token.trim_matches(['.', '-']);
    if harmless_guid(short) {
        return token.into();
    }
    for core in [short, short.trim_end_matches(':'), short.trim_matches(':')] {
        if let Some(m) = address(core) {
            return token.replacen(core, m, 1);
        }
    }
    // A range, or a word that happens to end in hex digits: "10.0.0.1-10.0.0.9", "node:10.0.0.1".
    for sep in ['-', ':'] {
        if token.split(sep).any(|p| address(p).is_some()) {
            return token.split(sep).map(|p| address(p).unwrap_or(p)).collect::<Vec<_>>().join(&sep.to_string());
        }
    }
    token.into()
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
    fn a_guid_is_no_address() {
        for s in ["{ae0d3b00-82d7-4574-b8df-0a1b2c3d4e5f}", r"Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000"] {
            assert_eq!(addresses(s), s);
        }
        let first = "{ae0d3b00-82d7-1574-b8df-0a1b2c3d4e5f}";
        assert_eq!(addresses(first), "{ae0d3b00-82d7-1574-b8df-[MAC address]}", "it holds the address of the PC that made it");
    }

    #[test]
    fn names_of_functions_are_no_addresses() {
        for s in ["std::sys::thread::windows::Thread", "std::add(x)", "add::begin", "core::cafe"] {
            assert_eq!(addresses(s), s);
        }
        for s in ["fe80::1", "at 2001:db8::1, up", "node:10.0.0.1", "[::1234]"] {
            assert!(addresses(s).contains("[IP address]"), "{s}");
        }
    }

    #[test]
    fn account_numbers_are_removed() {
        assert_eq!(accounts("a S-1-12-1-36-13-17-1001 b"), "a [account] b");
        assert_eq!(accounts(r"\X\S-1-5-21-36-13-17-1001\T and S-1-5-18"), r"\X\[account]\T and S-1-5-18");
    }

    #[test]
    fn reports_contain_every_finding_and_are_escaped() {
        let mut s = scan();
        s.findings[0].title = "<script>x".into();
        let (m, h) = (markdown(&s, true), html(&s, true));
        for f in &s.findings[1..] {
            assert!(m.contains(&md(&f.title)) && h.contains(&esc(&f.title)), "{}", f.title);
        }
        assert!(!h.contains("<script") && !h.contains("http"));
        assert!(m.contains("DEMO-PC") && m.contains("SN-12345") && !m.contains("**<script"));
    }

    #[test]
    fn identifying_info_is_removed() {
        let s = scan();
        for t in [markdown(&s, false), html(&s, false)] {
            for secret in ["DEMO-PC", "SN-12345", "192.168.1.1"] {
                assert!(!t.contains(secret), "{secret} leaked");
            }
        }
        let x = Secrets::new(&s, &["Samuel", "Samuel Example"], r"C:\Users\samex");
        assert_eq!(x.remove(r"c:\users\samex\Desktop and SAMUEL, samuels"), r"[home folder]\Desktop and [user name], samuels");
        assert_eq!(x.remove(r"D:\samex\Games by Samuel Example"), r"D:\[user name]\Games by [user name]");
        assert_eq!(x.remove("mac 0A:1b:2C:3d:4E:5f, ip fe80::1:2 end."), "mac [MAC address], ip [IP address] end.");
        assert_eq!(x.remove("2001:db8:: 10.0.0.1-10.0.0.9 node:10.0.0.1"), "[IP address] [IP address]-[IP address] node:[IP address]");
        let same = "driver 32.0.15.9144 at 2:14, v0.1.0, version 1.2.3.4";
        assert_eq!(x.remove(&format!("10.0.0.7:53 {same}")), format!("[IP address] {same}"));
    }

    /// In its own row a short name would stand there alone.
    #[test]
    fn a_short_computer_name_is_removed() {
        let mut s = scan();
        (s.snapshot.pc.name, s.snapshot.pc.serial) = ("NUC".into(), "A7Q".into());
        assert!([markdown(&s, false), html(&s, false)].iter().all(|t| !t.contains("NUC") && !t.contains("A7Q")));
        assert!(markdown(&s, true).contains("NUC"));
    }

    /// A short name or a filler serial number must not chew up the report.
    #[test]
    fn ordinary_words_stay() {
        let mut s = scan();
        s.snapshot.pc.serial = "Default string".into();
        let x = Secrets::new(&s, &["Al"], r"C:\Users\Al");
        assert_eq!(x.remove(r"Al is fine, D:\Al\x, Default string"), r"Al is fine, D:\[user name]\x, Default string");
    }
}
