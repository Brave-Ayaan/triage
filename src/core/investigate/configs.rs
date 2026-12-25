//! Timing values in settings files of any program: YAML, JSON, TOML, INI, XML, .properties, Lua and
//! CSS-like files. Triage knows no program by name. It looks for numbers whose names speak of time.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A number in a file that may set a rhythm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    /// Counted from 1.
    pub line: u32,
    /// The name with the names around it, such as "clock.update_interval".
    pub key: String,
    /// As written, such as "2000" or "5m".
    pub value: String,
    /// Where the number stands in the line, in bytes.
    pub at: (usize, usize),
    /// Seconds between two beats this value could mean, the likeliest first.
    pub seconds: Vec<f64>,
    /// How much the name speaks of repeating, from 0 to 1.
    pub weight: f32,
    /// The unit is written down, in the name or behind the number.
    pub unit: bool,
}

/// Endings of files with settings.
const CONFIGS: [&str; 17] = [
    "yaml",
    "yml",
    "json",
    "jsonc",
    "json5",
    "toml",
    "ini",
    "cfg",
    "conf",
    "config",
    "xml",
    "properties",
    "lua",
    "css",
    "scss",
    "kdl",
    "rasi",
];

pub fn is_config(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| CONFIGS.contains(&e.to_lowercase().as_str()))
}

/// Files and folders nobody should look into: passwords, keys and sign-ins. Triage neither opens nor
/// names them.
pub fn private(p: &Path) -> bool {
    const ENDINGS: [&str; 12] = ["kdbx", "kdb", "pwd", "key", "pem", "pfx", "p12", "ppk", "asc", "gpg", "keystore", "jks"];
    const PLACES: [&str; 18] = [
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".docker",
        "credentials",
        "credential",
        "vault",
        "protect",
        "keyrings",
        "keychains",
        "crypto",
        "passwords",
        "secrets",
        "1password",
        "bitwarden",
        "keepass",
    ];
    const WORDS: [&str; 8] = ["password", "passwd", "secret", "credential", "token", "login data", "cookies", "id_rsa"];
    let end = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    ENDINGS.contains(&end.as_str())
        || WORDS.iter().any(|w| name.contains(w))
        || p.components().any(|c| PLACES.contains(&c.as_os_str().to_string_lossy().to_lowercase().as_str()))
}

/// The words of a name: "updateIntervalMs", "update_interval_ms" and "update-interval-ms" are the same.
fn words(key: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    let mut low = false;
    for c in key.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && low) {
            out.push(String::new());
        }
        if c.is_alphanumeric() {
            out.last_mut().expect("never empty").extend(c.to_lowercase());
        }
        low = c.is_lowercase() || c.is_ascii_digit();
    }
    out.retain(|w| !w.is_empty());
    out
}

/// How much a name speaks of something that repeats, and the unit it names in seconds. A negative
/// unit counts beats per second.
fn meaning(key: &str) -> (f32, Option<f64>) {
    let w = words(key);
    let has = |list: &[&str]| w.iter().any(|x| list.contains(&x.as_str()));
    let unit = if has(&["ms", "msec", "msecs", "millis", "millisecond", "milliseconds"]) {
        Some(0.001)
    } else if has(&["fps", "hz", "hertz", "framerate"]) {
        Some(-1.0)
    } else if has(&["s", "sec", "secs", "second", "seconds"]) {
        Some(1.0)
    // "min_interval" is the least one, "interval_min" counts minutes.
    } else if has(&["mins", "minute", "minutes"]) || has(&["min"]) && !has(&["max"]) && (w.len() == 1 || w[0] != "min") {
        Some(60.0)
    } else if has(&["hour", "hours"]) {
        Some(3600.0)
    } else {
        None
    };
    // Names often run together: "refreshinterval". Short words are also parts of others, such as
    // "strategy" and "sticky", so what is left must be a word of time too.
    const SHORT: [&str; 6] = ["poll", "tick", "rate", "wait", "every", "fps"];
    const LONG: [&str; 13] =
        ["interval", "refresh", "update", "frame", "sample", "time", "ms", "sec", "secs", "seconds", "hz", "max", "min"];
    let fits = |w: &str, x: &str| match w.split_once(x) {
        None => false,
        Some(_) if !SHORT.contains(&x) => true,
        Some((a, b)) => [a, b].iter().all(|r| ["", "s", "ing", "er"].contains(r) || SHORT.contains(r) || LONG.contains(r)),
    };
    let any = |list: &[&str]| w.iter().any(|w| list.iter().any(|x| fits(w, x)));
    let weight = if any(&["interval", "refresh", "poll", "every", "frequency", "cadence", "heartbeat", "fps", "framerate", "tick"])
        || has(&["hz"])
    {
        1.0
    } else if any(&["period", "update", "rate", "delay", "sleep", "reload", "autosave", "repeat", "timer"]) {
        0.8
    } else if any(&["timeout", "debounce", "throttle", "duration", "wait"]) {
        // These end something once. They are only worth a mention.
        0.1
    } else if unit.is_some() {
        0.4
    } else {
        0.0
    };
    (weight, unit)
}

/// The unit written behind a number, in seconds, and its length.
fn suffix(s: &str) -> Option<(f64, usize)> {
    let word: String = s.trim_start().chars().take_while(|c| c.is_alphabetic()).collect();
    let skipped = s.len() - s.trim_start().len();
    let unit = match word.to_lowercase().as_str() {
        "ms" | "msec" | "millis" | "milliseconds" => 0.001,
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hour" | "hours" => 3600.0,
        "hz" | "fps" => -1.0,
        _ => return None,
    };
    Some((unit, skipped + word.len()))
}

/// The seconds between two beats that a value can stand for.
pub fn seconds(n: f64, unit: Option<f64>, weight_rate: bool) -> Vec<f64> {
    let one = |u: f64| if u < 0.0 { 1.0 / n } else { n * u };
    let all = match unit {
        Some(u) => vec![one(u)],
        // Whole thousands are nearly always milliseconds, small numbers seconds.
        None if weight_rate => vec![1.0 / n, n * 0.001, n],
        None if n >= 50.0 => vec![n * 0.001, n],
        None => vec![n, n * 0.001, n * 60.0, 1.0 / n],
    };
    all.into_iter().filter(|s| s.is_finite() && (0.001..=86_400.0).contains(s)).collect()
}

/// A number at the start of the text, and its length.
fn number(s: &str) -> Option<(f64, usize)> {
    let n = s.bytes().take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'_')).count();
    let n = s[..n].trim_end_matches(['.', '_']).len();
    let v = s[..n].replace('_', "").parse().ok()?;
    // "2x4", "10.0.0.1" and "3d" are names, not amounts.
    let next = s[n..].chars().next();
    let odd = next.is_some_and(|c| c.is_alphabetic()) && suffix(&s[n..]).is_none_or(|x| x.1 == 0);
    // Nor is "2026-12-24".
    let date = s[n..].starts_with(['-', '/']) && s[n + 1..].starts_with(|c: char| c.is_ascii_digit());
    (n > 0 && !odd && !date && !matches!(next, Some(':' | '_' | '.'))).then_some((v, n))
}

/// The part of a line that is no comment. `block` carries an open comment to the next line.
fn code<'a>(line: &'a str, kind: &str, block: &mut Option<&'static str>) -> &'a str {
    if let Some(end) = *block {
        return match line.find(end) {
            Some(i) => {
                *block = None;
                &line[i + end.len()..]
            }
            None => "",
        };
    }
    let (one, many): (&[&str], Option<(&str, &'static str)>) = match kind {
        "json" | "jsonc" | "json5" | "scss" | "kdl" | "rasi" => (&["//"], Some(("/*", "*/"))),
        "css" => (&[], Some(("/*", "*/"))),
        "xml" | "config" => (&[], Some(("<!--", "-->"))),
        "lua" => (&["--"], Some(("--[[", "]]"))),
        "ini" | "cfg" | "conf" => (&[";", "#"], None),
        "properties" => (&["#", "!"], None),
        _ => (&["#"], None),
    };
    // In XML a quote may stand alone in the text.
    let quotes = !matches!(kind, "xml" | "config");
    let (mut quote, mut before) = (None, ' ');
    for (i, c) in line.char_indices() {
        match (quote, many) {
            (Some(q), _) if c == q && before != '\\' => quote = None,
            (Some(_), _) => {}
            (None, _) if quotes && (c == '"' || c == '\'') => quote = Some(c),
            (None, Some((open, close))) if line[i..].starts_with(open) => {
                if !line[i..].contains(close) {
                    *block = Some(close);
                }
                return &line[..i];
            }
            // A "#" inside a word belongs to it, as in a colour.
            _ if one.iter().any(|m| line[i..].starts_with(m)) && (before.is_whitespace() || one[0].len() > 1) => {
                return &line[..i];
            }
            _ => {}
        }
        before = c;
    }
    line
}

/// Every number in the text whose name speaks of time, with its line.
pub fn timings(text: &str, kind: &str) -> Vec<Timing> {
    let mut out = Vec::new();
    let mut block = None;
    // The names around a line: (indent, name).
    let mut above: Vec<(usize, String)> = Vec::new();
    let mut section = String::new();
    // An XML element whose number stands on a line of its own.
    let mut tag = String::new();
    let name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    for (i, line) in text.lines().enumerate().take(200_000) {
        let part = code(line, kind, &mut block);
        let trim = part.trim();
        if trim.is_empty() || part.len() > 20_000 {
            continue;
        }
        if trim.starts_with('[')
            && trim.ends_with(']')
            && !trim.contains('=')
            && matches!(kind, "toml" | "ini" | "cfg" | "conf" | "properties")
        {
            section = trim.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        let indent = part.len() - part.trim_start().len();
        above.retain(|a| a.0 < indent);
        // Each separator may have a name before it and a number behind it.
        let mut found = false;
        for (at, c) in part.char_indices().filter(|x| matches!(x.1, ':' | '=' | '>')) {
            if c == '>' && part[..at].ends_with(['=', '-', '/', '?']) {
                continue;
            }
            let head = part[..at].trim_end().trim_end_matches(['"', '\'', ']']);
            let mut name: String = head.chars().rev().take_while(|c| name_char(*c)).collect::<Vec<_>>().into_iter().rev().collect();
            if c == '>' && head.contains('<') {
                // <interval unit="ms">500 is named by its element.
                let el = &head[head.rfind('<').map_or(0, |x| x + 1)..];
                if el.starts_with(['/', '!', '?']) {
                    continue;
                }
                name = el.chars().take_while(|c| name_char(*c)).collect();
                tag.clone_from(&name);
            }
            // <add key="PollMs" value="500"/> and the like name the setting beside it.
            if c == '=' && name.eq_ignore_ascii_case("value") {
                let quoted = |a: &str| part.find(&format!("{a}=\"")).map(|x| &part[x + a.len() + 2..]);
                if let Some(k) = ["key", "name", "id"].iter().find_map(|a| quoted(a)) {
                    name = k.chars().take_while(|c| *c != '"').collect();
                }
            }
            let name = name.trim_matches(['.', '-']).to_string();
            if name.is_empty() {
                continue;
            }
            let rest = &part[at + 1..];
            let skip = rest.len() - rest.trim_start_matches([' ', '\t', '"', '\'', '=']).len();
            let start = at + 1 + skip;
            if let Some((v, len)) = number(&part[start..]) {
                found = true;
                let path: Vec<&str> = std::iter::once(section.as_str())
                    .chain(above.iter().map(|a| a.1.as_str()))
                    .chain([name.as_str()])
                    .filter(|s| !s.is_empty())
                    .collect();
                push(&mut out, i, &path, (v, start, len), &part[start + len..]);
            }
        }
        if !found {
            if !tag.is_empty()
                && let Some((v, len)) = number(trim)
            {
                push(&mut out, i, &[tag.as_str()], (v, indent, len), &part[indent + len..]);
            }
            // "clock:", "clock = {" and "<clock>" open a group.
            let open = trim.trim_end_matches(['{', '[', '(']).trim_end();
            let opens = open.len() < trim.len() || open.ends_with(':');
            let name: String = open
                .trim_end_matches([':', '=', ' ', '"', '\''])
                .chars()
                .rev()
                .take_while(|c| name_char(*c))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let name = name.trim_matches(['.', '-']);
            if opens && !name.is_empty() {
                above.push((indent, name.to_string()));
            }
        }
    }
    out
}

fn push(out: &mut Vec<Timing>, line: usize, path: &[&str], (v, at, len): (f64, usize, usize), rest: &str) {
    let own = path.last().copied().unwrap_or_default();
    let (mut weight, mut unit) = meaning(own);
    // "refresh: { ms: 500 }": the name around it says what the unit belongs to.
    if let [.., up, _] = path
        && weight < 1.0
        && (unit.is_some() || matches!(own.to_lowercase().as_str(), "value" | "time" | "default"))
    {
        weight = weight.max(meaning(up).0 * 0.9);
    }
    let written = suffix(rest);
    let mut len = len;
    if let Some((u, n)) = written {
        unit = Some(u);
        len += n;
        weight = weight.max(0.3);
    }
    if weight == 0.0 || v <= 0.0 {
        return;
    }
    let rate = own.to_lowercase().contains("rate") || own.to_lowercase().contains("frequency");
    let value = format!("{}{}", trim_number(v), written.map_or("", |_| rest[..written.map_or(0, |w| w.1)].trim()));
    out.push(Timing {
        line: line as u32 + 1,
        key: path.join("."),
        value,
        at: (at, len),
        seconds: seconds(v, unit, rate),
        weight,
        unit: unit.is_some(),
    });
}

pub fn trim_number(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// How well a value explains a rhythm, from 0 to 1. 0 when it does not.
pub fn closeness(t: &Timing, period: f64, error: f64) -> f32 {
    let rank = |(i, s): (usize, &f64)| {
        let off = (s - period).abs();
        // The work comes on top of the pause, as in a script, so a rhythm may be a little slower.
        let allowed = (period * 0.02).max(error).max(if period > *s { 0.02 } else { 0.0 });
        if off > allowed {
            return 0.0;
        }
        let near = 1.0 - (off / allowed) as f32 * 0.3;
        near * if t.unit { 1.0 } else { [0.95, 0.8, 0.6, 0.5][i.min(3)] }
    };
    t.seconds.iter().enumerate().map(rank).fold(0.0, f32::max) * (0.4 + 0.6 * t.weight)
}

/// The text of a settings file, or nothing when it is private, too big or no text.
pub fn read(p: &Path) -> Option<String> {
    const MOST: u64 = 2 << 20;
    // Debug information names files of the PC it was made on, which may be on a network.
    if private(p) || crate::win::remote(&p.to_string_lossy()) || std::fs::metadata(p).ok().is_none_or(|m| !m.is_file() || m.len() > MOST) {
        return None;
    }
    let b = std::fs::read(p).ok()?;
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b);
    (!b.contains(&0)).then(|| String::from_utf8_lossy(b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(text: &str, kind: &str, period: f64) -> Vec<(u32, String)> {
        let mut v: Vec<_> = timings(text, kind).into_iter().map(|t| (closeness(&t, period, 0.0), t)).filter(|x| x.0 > 0.0).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v.into_iter().map(|x| (x.1.line, x.1.key)).collect()
    }

    #[test]
    fn only_whole_words_speak_of_time() {
        for (line, s) in [("strategy = 2", 2.0), ("separate: 2", 2.0), ("sticky = 2", 2.0), ("everyone = 2", 2.0)] {
            assert_eq!(best(line, "toml", s), [], "{line}");
        }
        for line in ["pollrate = 2", "poll_ms = 2000", "tickInterval = 2", "polling = 2", "refreshinterval = 2", "min_interval = 2"] {
            assert_eq!(best(line, "toml", 2.0).len(), 1, "{line}");
        }
        assert_eq!(best("interval_min = 5", "toml", 300.0).len(), 1);
        // The work of 12 ms comes on top.
        assert_eq!((best("poll_ms = 300", "toml", 0.312).len(), best("poll_ms = 312", "toml", 0.3).len()), (1, 0));
    }

    #[test]
    fn a_comment_mark_in_a_text_opens_no_comment() {
        let json = "{\n \"exclude\": [\"**/*.log\"], /* a */\n \"poll_ms\": 2000\n}\n";
        assert_eq!(best(json, "json", 2.0), [(3, "poll_ms".to_string())]);
    }

    #[test]
    fn a_date_is_no_time_between_beats() {
        assert_eq!(best("last_updated: 2026-12-24\n", "yaml", 2.026), []);
    }

    #[test]
    fn finds_the_line_in_every_format() {
        let yaml = "bars:\n  main:\n    height: 2000 # interval: 2000\n    widgets:\n      clock:\n        update_interval: 2000\n        timeout: 9\n      other:\n        interval: 5000\n";
        let json = "{\n  // interval: 2000\n  \"width\": 2000,\n  \"clock\": {\n    \"tooltip\": \"a: 2\",\n    \"refreshIntervalMs\": 2000,\n    \"max\": 2\n  }\n}\n";
        let toml = "size = 2000\n[clock]\n# every = \"2s\"\nevery = \"2s\"\n[mail]\nevery = \"10m\"\n";
        let ini = "[General]\nWidth=2000\n;Poll=2000\nPollRateHz=0.5\n";
        let xml = "<config>\n <!-- <interval>2000</interval> -->\n <size>2000</size>\n <interval unit=\"ms\">2000</interval>\n</config>\n";
        let app = "<configuration>\n<add key=\"Name\" value=\"a\"/>\n<add key=\"PollSeconds\" value=\"2\"/>\n</configuration>\n";
        let props = "# poll.interval=2\nwidth=2\npoll.interval=2\n";
        let lua = "local size = 2000\n--[[\ninterval = 2000\n]]\nreturn { clock = { x = 1, interval = 2_000 } }\n";
        let css = ".bar {\n  width: 2000px;\n  /* transition-delay: 2s */\n  animation-duration: 2s;\n}\n";
        let mini = r#"{"w":2000,"a":{"b":7},"poll_interval":2000,"z":[1,2]}"#;
        for (kind, text, line, key) in [
            ("yaml", yaml, 6, "bars.main.widgets.clock.update_interval"),
            ("json", json, 6, "clock.refreshIntervalMs"),
            ("toml", toml, 4, "clock.every"),
            ("ini", ini, 4, "General.PollRateHz"),
            ("xml", xml, 4, "interval"),
            ("config", app, 3, "PollSeconds"),
            ("properties", props, 3, "poll.interval"),
            ("lua", lua, 5, "interval"),
            ("css", css, 4, "bar.animation-duration"),
            ("json", mini, 1, "poll_interval"),
        ] {
            let b = best(text, kind, 2.0);
            assert_eq!(b.first().map(|x| (x.0, x.1.as_str())), Some((line, key)), "{kind}: {:?}", timings(text, kind));
            assert_eq!(b.len(), 1, "{kind}: decoys and comments do not count: {b:?}");
        }
    }

    #[test]
    fn ranks_several_candidates() {
        let text = "timeout = 5\nretry_wait = 5\nrefresh_seconds = 5\nrefresh = 5\nrefresh_minutes = 5\n";
        let b = best(text, "toml", 5.0);
        assert_eq!(b.iter().map(|x| x.0).collect::<Vec<_>>(), [3, 4, 1, 2], "{b:?}");
        assert!(best(text, "toml", 300.0).iter().any(|x| x.0 == 5));
        assert!(best(text, "toml", 7.0).is_empty());
        assert!(best("refresh = 5\n", "toml", 5.3).is_empty(), "close is not enough");
    }

    #[test]
    fn the_place_of_the_number_is_exact() {
        for (line, want) in [("  every: 10m # x", "10m"), ("\"intervalMs\" : \"2_500\",", "2_500"), ("poll = 1.5", "1.5")] {
            let t = &timings(line, "yaml")[0];
            assert_eq!(&line[t.at.0..t.at.0 + t.at.1], want);
        }
        assert!(timings("version: 1.2.3\nip: 10.0.0.1\ninterval: 2x4\nat: 12:30\n", "yaml").is_empty());
    }

    #[test]
    fn private_files_are_never_read() {
        let t = crate::testutil::TempDir::new();
        for name in ["a.kdbx", "b.key", "c.pwd", "my-passwords.json", r".ssh\config.ini", r"Credentials\x.json", "auth_token.toml"] {
            let p = t.file(name, 9);
            assert!(private(&p) && read(&p).is_none(), "{name}");
        }
        assert!(read(&t.file("fine.json", 9)).is_some());
        assert!(!private(Path::new(r"C:\Users\x\.config\bar\keyboard.json")));
    }
}
