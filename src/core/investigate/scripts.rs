//! Loops and timers in scripts a program runs, read as plain text. Nothing is executed.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A wait or timer in a script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    /// Counted from 1.
    pub line: u32,
    /// The line itself, without the space around it.
    pub code: String,
    pub seconds: f64,
    /// The first line of the loop around it. `None` for a wait outside any loop.
    pub looped: Option<(u32, String)>,
}

const SCRIPTS: [&str; 17] =
    ["ps1", "psm1", "py", "pyw", "js", "mjs", "cjs", "ts", "lua", "bat", "cmd", "ahk", "vbs", "sh", "rb", "pl", "au3"];

pub fn is_script(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| SCRIPTS.contains(&e.to_lowercase().as_str()))
}

/// How a call names its time: seconds for each unit, and which argument it is (from the end with a
/// negative number).
struct Call {
    name: &'static str,
    unit: f64,
    arg: i8,
    /// It repeats by itself, without a loop.
    timer: bool,
    /// The language it belongs to. Empty for all.
    only: &'static [&'static str],
}

const fn call(name: &'static str, unit: f64, arg: i8, timer: bool, only: &'static [&'static str]) -> Call {
    Call { name, unit, arg, timer, only }
}

const JS: &[&str] = &["js", "mjs", "cjs", "ts"];
const AHK: &[&str] = &["ahk"];

/// The first one that fits a line counts, so longer names come first.
const CALLS: [Call; 17] = [
    call("start-sleep", 1.0, 0, false, &["ps1", "psm1"]),
    call("[threading.thread]::sleep", 0.001, 0, false, &["ps1", "psm1"]),
    call("[system.threading.thread]::sleep", 0.001, 0, false, &["ps1", "psm1"]),
    call("setinterval", 0.001, -1, true, JS),
    call("settimeout", 0.001, -1, false, JS),
    call("sleep", 0.001, 0, false, JS),
    call("settimer", 0.001, 1, true, AHK),
    call("sleep", 0.001, 0, false, AHK),
    call("asyncio.sleep", 1.0, 0, false, &["py", "pyw"]),
    call("time.sleep", 1.0, 0, false, &["py", "pyw"]),
    call("threading.timer", 1.0, 0, true, &["py", "pyw"]),
    call("sleep", 1.0, 0, false, &["py", "pyw"]),
    call(".after", 0.001, 0, true, &["py", "pyw"]),
    call("wscript.sleep", 0.001, 0, false, &["vbs"]),
    call("timeout", 1.0, 0, false, &["bat", "cmd"]),
    call("sleep", 0.001, 0, false, &["au3"]),
    call("sleep", 1.0, 0, false, &["lua", "sh", "rb", "pl", "bat", "cmd"]),
];

fn comment(line: &str, kind: &str) -> bool {
    let l = line.trim_start().to_lowercase();
    let marks: &[&str] = match kind {
        "js" | "mjs" | "cjs" | "ts" => &["//", "*", "/*"],
        "lua" => &["--"],
        "ahk" | "au3" => &[";"],
        "vbs" => &["'", "rem "],
        "bat" | "cmd" => &["::", "rem ", "@rem "],
        _ => &["#"],
    };
    marks.iter().any(|m| l.starts_with(m))
}

fn indent(l: &str) -> usize {
    l.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// A plain number, a product such as 5 * 1000, or a name that the script sets to one.
fn amount(s: &str, lines: &[&str], deep: u8) -> Option<f64> {
    let s = s.trim().trim_matches(['(', ')', '"', '\'', ';', '{', '}']).trim();
    if let Some((a, b)) = s.split_once('*') {
        return Some(amount(a, lines, deep)? * amount(b, lines, deep)?);
    }
    if let Some((a, b)) = s.split_once('/') {
        return Some(amount(a, lines, deep)? / amount(b, lines, deep)?).filter(|n| n.is_finite());
    }
    if let Ok(n) = s.replace('_', "").parse::<f64>() {
        return Some(n);
    }
    let name = s.trim_matches('%').trim_start_matches("this.").trim_start_matches("self.");
    if deep == 0 || name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.')) {
        return None;
    }
    // The first line that gives the name a value.
    lines.iter().find_map(|l| {
        let l = l.split(['#', ';']).next().unwrap_or(l);
        let (left, right) = l.split_once('=')?;
        let left = left.trim_end_matches([':', ' ']);
        let own = left.split([' ', '\t', ']', '.']).next_back()?;
        (own.eq_ignore_ascii_case(name) && !right.starts_with('=')).then(|| amount(right, lines, deep - 1))?
    })
}

/// The arguments behind a call that may go on over the next lines, split at the outer commas.
fn arguments(lines: &[&str], i: usize, from: usize) -> Vec<String> {
    let (mut depth, mut out, mut quote) = (0i32, vec![String::new()], None);
    let open = lines[i][from..].trim_start().starts_with('(');
    for (n, l) in lines.iter().enumerate().skip(i).take(60) {
        let l = if n == i { &l[from..] } else { l };
        for c in l.chars() {
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                continue;
            }
            match c {
                '"' | '\'' | '`' => quote = Some(c),
                '(' | '{' | '[' => {
                    depth += 1;
                    if depth == 1 && open {
                        continue;
                    }
                }
                ')' | '}' | ']' => {
                    depth -= 1;
                    if depth <= 0 && open {
                        return out;
                    }
                    if depth < 0 {
                        return out;
                    }
                }
                ',' if depth == open as i32 => {
                    out.push(String::new());
                    continue;
                }
                ';' if depth == 0 => return out,
                _ => {}
            }
            out.last_mut().expect("never empty").push(c);
        }
        if !open {
            return out;
        }
        out.last_mut().expect("never empty").push(' ');
        quote = None;
    }
    out
}

/// The loop a line belongs to.
fn around(lines: &[&str], i: usize, kind: &str) -> Option<(u32, String)> {
    let show = |n: usize| (n as u32 + 1, lines[n].trim().to_string());
    if matches!(kind, "bat" | "cmd") {
        // ":again ... goto again" is how batch files loop.
        let back = lines[i..].iter().find_map(|l| {
            let l = l.to_lowercase();
            let at = l.find("goto ")?;
            Some(l[at + 5..].trim().trim_start_matches(':').split_whitespace().next()?.to_string())
        });
        return back
            .and_then(|b| (0..i).rev().find(|n| lines[*n].trim().to_lowercase().strip_prefix(':').is_some_and(|l| l.trim() == b)))
            .map(show);
    }
    let starts = |l: &str| {
        let l = l.trim_start().trim_start_matches('}').trim_start().to_lowercase();
        ["while", "for", "foreach", "loop", "do", "repeat", "until", "async for", "forever"]
            .iter()
            .any(|w| l.strip_prefix(w).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_')))
    };
    if starts(lines[i]) {
        return Some(show(i));
    }
    let mut level = indent(lines[i]);
    // "{" alone on a line belongs to the loop above it.
    let mut brace = false;
    for n in (0..i).rev() {
        if lines[n].trim().is_empty() || comment(lines[n], kind) {
            continue;
        }
        let own = indent(lines[n]);
        if own < level || (own == level && brace) {
            if starts(lines[n]) {
                return Some(show(n));
            }
            (level, brace) = (own, lines[n].trim() == "{");
        }
    }
    None
}

/// Every wait and timer in a script whose time is written down in it.
pub fn waits(text: &str, kind: &str) -> Vec<Wait> {
    let kind = kind.to_lowercase();
    let lines: Vec<&str> = text.lines().take(50_000).collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.len() > 5_000 || comment(line, &kind) {
            continue;
        }
        let low = line.to_ascii_lowercase();
        let hit = CALLS.iter().filter(|c| c.only.contains(&kind.as_str())).find_map(|c| {
            let at = low.find(c.name)?;
            let before = low[..at].chars().next_back();
            let after = low[at + c.name.len()..].chars().next();
            let word = |x: Option<char>| x.is_some_and(|x| x.is_alphanumeric() || x == '_');
            (!word(before) && !word(after) || c.name.starts_with('.') && !word(after)).then_some((c, at + c.name.len()))
        });
        let Some((c, from)) = hit else { continue };
        let args = arguments(&lines, i, from);
        let seconds = if c.name == "start-sleep" {
            // -Milliseconds 500, -ms 500, -Seconds 5, -s 5, or just 5.
            let words: Vec<&str> = line[from..].split([' ', ';', '}', ')']).filter(|w| !w.is_empty()).collect();
            let ms = words.first().is_some_and(|w| w.to_lowercase().starts_with("-m"));
            let named = words.first().is_some_and(|w| w.starts_with('-'));
            words.get(named as usize).and_then(|w| amount(w, &lines, 2)).map(|n| if ms { n / 1000.0 } else { n })
        } else if c.name == "timeout" {
            line[from..].split_whitespace().find_map(|w| w.parse::<f64>().ok())
        } else {
            let n = if c.arg < 0 { args.len().checked_sub(1) } else { Some(c.arg as usize) };
            // AutoHotkey 1 writes "SetTimer, Name, 500", with a comma behind the name of the call.
            let shift = (kind == "ahk" && args.first().is_some_and(|a| a.trim().is_empty())) as usize;
            n.and_then(|n| args.get(n + shift)).and_then(|a| amount(a, &lines, 2)).map(|n| n.abs() * c.unit)
        };
        let Some(seconds) = seconds.filter(|s| (0.001..=86_400.0).contains(s)) else { continue };
        let looped = if c.timer { Some((i as u32 + 1, line.trim().to_string())) } else { around(&lines, i, &kind) };
        // A timer that sets itself again is a loop as well, but nothing shows it here.
        out.push(Wait { line: i as u32 + 1, code: line.trim().chars().take(160).collect(), seconds, looped });
    }
    out
}

/// How well a wait explains a rhythm, from 0 to 1. The work in the loop comes on top of the wait, so
/// the rhythm may be a little slower than what is written there.
pub fn closeness(w: &Wait, period: f64, error: f64) -> f32 {
    let more = period - w.seconds;
    let (early, late) = ((w.seconds * 0.01).max(error), (w.seconds * 0.08).max(error).max(0.02));
    if more < -early || more > late {
        return 0.0;
    }
    (1.0 - (more.max(0.0) / late) as f32 * 0.4) * if w.looped.is_some() { 1.0 } else { 0.5 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_loop_and_the_line() {
        let ps = "# Start-Sleep 9\n$wait = 500\nwhile ($true) {\n    Get-Date\n    Start-Sleep -Milliseconds 500\n}\nforeach ($x in 1..3) { Start-Sleep -Seconds 2 }\nStart-Sleep 4\nwhile (1) {\n  Start-Sleep -Milliseconds $wait\n}\n";
        let py = "import time\nEVERY = 5 * 2\ndef main():\n    while True:\n        if ready():\n            work()\n        time.sleep(EVERY)\n    time.sleep(1)\n";
        let js = "// setInterval(a, 1)\nsetInterval(() => {\n  poll(1, 2);\n}, 2000);\nsetTimeout(f, 30);\nasync function x() {\n  for (;;) {\n    await sleep(250);\n  }\n}\n";
        let lua = "while true do\n  poll()\n  socket.sleep(0.5)\nend\n";
        let ahk = "SetTimer, Check, 1500\nSetTimer Check2, 250\nLoop\n{\n    Sleep, 50\n}\n; Sleep 9\n";
        let bat = "@echo off\n:again\ncurl x\ntimeout /t 10 /nobreak >nul\ngoto again\n";
        for (kind, text, want) in [
            ("ps1", ps, vec![(5, 0.5, Some(3)), (7, 2.0, Some(7)), (8, 4.0, None), (10, 0.5, Some(9))]),
            ("py", py, vec![(7, 10.0, Some(4)), (8, 1.0, None)]),
            ("js", js, vec![(2, 2.0, Some(2)), (5, 0.03, None), (8, 0.25, Some(7))]),
            ("lua", lua, vec![(3, 0.5, Some(1))]),
            ("ahk", ahk, vec![(1, 1.5, Some(1)), (2, 0.25, Some(2)), (5, 0.05, Some(3))]),
            ("bat", bat, vec![(4, 10.0, Some(2))]),
        ] {
            let got: Vec<_> = waits(text, kind).iter().map(|w| (w.line, w.seconds, w.looped.as_ref().map(|l| l.0))).collect();
            assert_eq!(got, want, "{kind}");
        }
    }

    #[test]
    fn a_loop_is_a_little_slower_than_its_wait() {
        let w = |seconds, looped: bool| Wait { line: 1, code: String::new(), seconds, looped: looped.then(|| (1, String::new())) };
        assert!(closeness(&w(0.5, true), 0.51, 0.001) > closeness(&w(0.5, true), 0.53, 0.001));
        assert!(closeness(&w(0.5, true), 0.6, 0.001) == 0.0 && closeness(&w(0.5, true), 0.45, 0.001) == 0.0);
        assert!(closeness(&w(0.5, true), 0.5, 0.001) > closeness(&w(0.5, false), 0.5, 0.001));
    }
}
