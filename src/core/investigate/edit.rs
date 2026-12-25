//! Changes the number in one line of a settings file, and nothing else.
//!
//! Every rule is checked again when it is written, because the file may have changed since the
//! preview: it must be a settings file of the user, not a private one, and no program may have it
//! open for writing.

use super::configs::{is_config, private};
use super::findings::Edit;
use crate::core::delete::{inside, real_path};
use crate::core::model::Change;
use crate::core::paths::env_dir;
use crate::core::settings::Setting;
use crate::core::settings::Value;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const MOST: u64 = 2 << 20;

fn may(file: &Path) -> Result<PathBuf, String> {
    let p = real_path(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let home = real_path(&env_dir("USERPROFILE")).map_err(|e| e.to_string())?;
    if !inside(&p, &home) {
        return Err("Triage only edits files in your own user folder".into());
    }
    // The name the user sees counts as much as the place it leads to.
    if [file, p.as_path()].iter().any(|p| !is_config(p) || private(p)) {
        return Err("Triage only edits settings files, and never private ones".into());
    }
    Ok(p)
}

fn open(file: &Path, write: bool) -> Result<(std::fs::File, String), String> {
    let p = may(file)?;
    // Others may read it meanwhile. When one of them can write it, Windows refuses.
    let share = if write { 1 } else { 7 };
    let mut f = std::fs::File::options().read(true).write(write).share_mode(share).open(&p).map_err(|e| match e.raw_os_error() {
        Some(32) => "a program has this file open. Close it and try again".to_string(),
        _ => e.to_string(),
    })?;
    if f.metadata().map_err(|e| e.to_string())?.len() > MOST {
        return Err("this file is too big for a settings file".into());
    }
    let mut text = String::new();
    f.read_to_string(&mut text).map_err(|_| "this file is not plain text (UTF-8)")?;
    Ok((f, text))
}

/// Where a line is: its first byte, and its length without the line break.
fn place(text: &str, line: u32) -> Option<(usize, usize)> {
    let n = (line as usize).checked_sub(1)?;
    let start = if n == 0 { 0 } else { text.match_indices('\n').nth(n - 1)?.0 + 1 };
    let rest = &text[start..];
    let len = rest.find('\n').unwrap_or(rest.len());
    Some((start, rest[..len].strip_suffix('\r').map_or(len, str::len)))
}

pub fn read(file: &Path, line: u32) -> Result<String, String> {
    let (_, text) = open(file, false)?;
    let (at, len) = place(&text, line).ok_or("the file has no such line any more")?;
    Ok(text[at..at + len].into())
}

/// Whether two lines differ in one number and nothing else.
fn one_number(old: &str, new: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit() || matches!(c, '.' | '_');
    let first = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    if !old.is_char_boundary(first) || !new.is_char_boundary(first) {
        return false;
    }
    // The whole number, also when both begin alike.
    let (a, b) = (old[first..].trim_start_matches(digit), new[first..].trim_start_matches(digit));
    let number = |s: &str, rest: &str| {
        let whole = &s[..s.len() - rest.len()];
        let from = whole.trim_end_matches(digit).len();
        whole[from..].replace('_', "").parse::<f64>().is_ok_and(|n| n > 0.0)
    };
    a == b && number(old, a) && number(new, b)
}

pub fn write(file: &Path, line: u32, new: &str) -> Result<(), String> {
    let (mut f, text) = open(file, true)?;
    let (at, len) = place(&text, line).ok_or("the file has no such line any more")?;
    let old = &text[at..at + len];
    if old == new {
        return Ok(());
    }
    if !one_number(old, new) {
        return Err("the line is not the one Triage knows, so it was left alone".into());
    }
    // From here to the end in one go. The rights and the age of the file stay its own.
    let tail = format!("{new}{}", &text[at + len..]);
    let mut put = || -> std::io::Result<()> {
        f.seek(SeekFrom::Start(at as u64))?;
        f.write_all(tail.as_bytes())?;
        f.set_len((at + tail.len()) as u64)?;
        f.sync_all()
    };
    put().map_err(|e| e.to_string())
}

/// The change for the preview, when the file still says what the investigation read.
pub fn change(e: &Edit) -> Result<Change, String> {
    if read(&e.file, e.line)? != e.old || !one_number(&e.old, &e.new) {
        return Err("the file changed since the investigation. Investigate again".into());
    }
    Ok(Change {
        label: format!("{}, line {}", super::trail::tidy(&e.file), e.line),
        setting: Setting::Line { file: e.file.display().to_string(), line: e.line },
        new: Value::Text(e.new.clone()),
        new_text: e.new.trim().into(),
        old_text: e.old.trim().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::changes::Log;
    use crate::core::fix;
    use crate::core::settings::RealSystem;
    use crate::testutil::TempDir;

    #[test]
    fn an_edit_and_its_undo_leave_every_byte_as_it_was() {
        for text in ["a: 1\r\n  every: 2000  # \u{e4}\r\nb: 2", "x\nevery = 2000\n", "every=2000", "\u{e4}\n\n\nevery=2000\r\n\r\n"] {
            let t = TempDir::new();
            let file = t.path().join("bar.yaml");
            std::fs::write(&file, text).unwrap();
            let line = text.lines().position(|l| l.contains("2000")).unwrap() as u32 + 1;
            let old = text.lines().nth(line as usize - 1).unwrap().to_string();
            let e = Edit { file: file.clone(), line, new: old.replace("2000", "10000"), old, what: Default::default() };
            let mut log = Log::open(t.path().join("log"), "s".into());
            let o = fix::apply(&mut RealSystem, &mut log, "x", &change(&e).unwrap(), 1);
            assert!(o.ok, "{o:?}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text.replace("2000", "10000"));
            assert!(change(&e).is_err(), "the preview is out of date now");
            let area = crate::core::delete::UndoArea { root: t.path().join("undo"), others: vec![] };
            let id = log.active()[0];
            let o = fix::undo(&mut RealSystem, &area, &mut log, id, 2);
            assert!(o.ok, "{o:?}");
            assert_eq!(std::fs::read(&file).unwrap(), text.as_bytes());
        }
    }

    #[test]
    fn everything_else_is_refused() {
        let t = TempDir::new();
        let make = |n: &str| {
            let p = t.path().join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "a = 5\n").unwrap();
            p
        };
        let good = make("a.toml");
        for new in ["b = 5", "a = 5; rm", "a = x", "a = 0", "a = 55 5", "", "a = 1.2.3"] {
            assert!(write(&good, 1, new).is_err(), "{new}");
        }
        assert!(write(&good, 3, "a = 6").is_err());
        for bad in ["a.exe", "a.rs", r".ssh\config.toml", "vault.kdbx", "passwords.ini"] {
            assert!(write(&make(bad), 1, "a = 6").is_err(), "{bad}");
        }
        assert!(may(&env_dir("SystemRoot").join("win.ini")).unwrap_err().contains("user folder"));
        std::fs::write(t.path().join("w.toml"), [0xFF, 0xFE, b'a', 0]).unwrap();
        assert!(read(&t.path().join("w.toml"), 1).unwrap_err().contains("UTF-8"));
        // Somebody has it open for writing.
        let other = std::fs::File::options().append(true).open(&good).unwrap();
        assert!(write(&good, 1, "a = 6").unwrap_err().contains("open"));
        drop(other);
        write(&good, 1, "a = 6").unwrap();
        assert_eq!(std::fs::read_to_string(&good).unwrap(), "a = 6\n");
    }

    #[test]
    fn a_number_may_begin_like_the_old_one() {
        for (a, b, ok) in [("x: 200", "x: 1000", true), ("x: 2", "x: 20", true), ("x: 25 y", "x: 20 y", true), ("x1: 2", "x2: 2", true)] {
            assert_eq!(one_number(a, b), ok, "{a} {b}");
        }
        assert!(!one_number("x: 2 3", "x: 4 5") && !one_number("\u{e4}", "\u{e5}"));
    }
}
