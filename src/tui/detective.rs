//! Process detective: the window behind "what is this?".

use super::app::{App, STARTUP};
use super::modal::{Confirm, Modal, Then};
use super::page::{Go, Ink, Line, Page};
use crate::core::detective::{self, Story, Usage, Why};
use crate::core::fmt::{ago, count, dec, size};
use crate::win::procs::{self, Proc};
use crate::win::trust::Signature;
use crate::win::{self, locale};
use std::sync::Arc;

pub fn page(s: &Story, clock: &str, now: i64) -> Page {
    let fact = |a: &str, b: String, ink| Line::Fact(a.into(), b, ink, None);
    let or = |s: &str| if s.is_empty() { "n/a, Windows does not show it".to_string() } else { s.to_string() };
    let mut l = vec![Line::Head("WHY IT RUNS".into()), Line::Text(s.why_text(), Ink::Plain)];
    let chain: Vec<&str> = s.parents.iter().rev().map(|p| p.1.as_str()).chain([s.name.as_str()]).collect();
    l.push(fact("Started by", if s.parents.is_empty() { "a program that is gone".into() } else { chain.join(" → ") }, Ink::Plain));
    let when = format!("{} {} ({})", locale::day(s.started), locale::time(s.started, clock), ago(s.started, now));
    l.push(fact("Since", when, Ink::Plain));

    l.extend([Line::Gap, Line::Head("WHAT IT IS".into())]);
    l.push(fact("Made by", if s.publisher.is_empty() { "not stated".into() } else { s.publisher.clone() }, Ink::Plain));
    let ink = match s.signature {
        Signature::Valid(_) => Ink::Good,
        Signature::Broken => Ink::Bad,
        Signature::Missing | Signature::Stranger => Ink::Warn,
        Signature::Unknown => Ink::Dim,
    };
    l.push(fact("Signature", s.signature_text(), ink));
    l.push(fact("File", or(&s.path), Ink::Plain));
    // Some programs start with pages of options. The first ones tell enough.
    let command = if s.command.chars().count() > 300 {
        format!("{} … (cut)", s.command.chars().take(300).collect::<String>())
    } else {
        or(&s.command)
    };
    l.push(fact("Command line", command, Ink::Dim));
    if let Some(p) = &s.package {
        l.push(fact("Store package", p.clone(), Ink::Dim));
    }

    let u = &s.usage;
    l.extend([Line::Gap, Line::Head(format!("WHAT IT USED IN THE LAST {} SECONDS", u.seconds))]);
    l.push(fact("Processor", format!("{}%", dec(u.cpu as f64, 1)), Ink::Plain));
    l.push(fact("Memory", size(u.mem), Ink::Plain));
    l.push(fact("Disk", format!("{}/s", size(u.disk_bps as u64)), Ink::Plain));
    l.push(fact("Graphics", format!("{}%", dec(u.gpu as f64, 1)), Ink::Plain));
    if s.helpers > 0 {
        l.push(fact("Processes", format!("this one and {}", count(s.helpers as u64, "more process")), Ink::Dim));
    }

    l.extend([Line::Gap, Line::Head("CONNECTED TO".into())]);
    if s.remotes.is_empty() {
        l.push(Line::Text("Nothing right now".into(), Ink::Dim));
    }
    for r in s.remotes.iter().take(8) {
        let name = r.name.clone().unwrap_or_else(|| "name not known to Windows".into());
        l.push(fact(&r.address, format!("{name}, port {}", r.port), if r.name.is_some() { Ink::Plain } else { Ink::Dim }));
    }
    if s.remotes.len() > 8 {
        l.push(Line::Text(format!("and {} more", s.remotes.len() - 8), Ink::Dim));
    }

    l.extend([Line::Gap, Line::Head("OPEN FILES, THE BUSIEST FIRST".into())]);
    match &s.files {
        None => l.push(Line::Text("n/a, Windows does not allow a look into this process".into(), Ink::Dim)),
        Some(f) if f.is_empty() => l.push(Line::Text("None".into(), Ink::Dim)),
        Some(f) => {
            for x in f.iter().take(8) {
                let what = if x.moved > 0 { format!("{}/s", size(x.moved)) } else { format!("written {}", ago(x.written, now)) };
                l.push(fact(&what, x.path.clone(), if x.moved > 0 { Ink::Plain } else { Ink::Dim }));
            }
            if f.len() > 8 {
                l.push(Line::Text(format!("and {} more", f.len() - 8), Ink::Dim));
            }
        }
    }

    l.extend([Line::Gap, Line::Head("HOW TO STOP IT FOR GOOD".into())]);
    match (&s.startup, s.keep()) {
        (Some((_, true, set)), false) => {
            l.push(Line::Fact("Startup switch".into(), s.stop_text(), Ink::Plain, Some(Go::Startup(set.clone()))))
        }
        _ => l.push(Line::Text(s.stop_text(), Ink::Plain)),
    }
    let mut p = Page::new(s.title.to_uppercase(), "process detective", l);
    if !s.keep() && !matches!(s.why, Why::Windows | Why::Service(_)) {
        let (name, pid, at) = (s.title.clone(), s.pid, s.started);
        p.keys.push(('x', "end it now", Arc::new(move |a| a.ask_end(&name, pid, at))));
    }
    if matches!(&s.startup, Some((_, true, _))) && !s.keep() {
        p.keys.push(('t', "startup programs", Arc::new(|a| a.go(STARTUP))));
    }
    p
}

impl App {
    /// The story of the selected app, read in the background.
    pub fn what_is_this(&mut self) {
        let Some((name, _, procs)) = self.selected_procs() else { return };
        self.need_facts();
        let startup = self.facts.as_ref().map(|f| f.startup.clone()).unwrap_or_default();
        let (usage, clock) = (self.usage(&name), self.cfg.look.clock.clone());
        self.say(format!("Looking into {name}"));
        self.make_page(move || {
            let all = procs::list(false);
            let mine: Vec<&Proc> = all.iter().filter(|p| procs.contains(&(p.pid, p.created))).collect();
            let pid = detective::main_one(&mine).ok_or("it already closed")?;
            Ok(page(&detective::read(pid, &startup, usage)?, &clock, win::now()))
        });
    }

    /// The average of the last minute the Dashboard or X-RAY saw.
    fn usage(&self, app: &str) -> Usage {
        let Some(v) = self.past.get(app).filter(|v| !v.is_empty()) else { return Usage::default() };
        let mean = |i: usize| v.iter().map(|x| x.1[i]).sum::<f32>() / v.len() as f32;
        let mem = self.apps.iter().find(|a| a.name == app).map_or(0, |a| a.mem);
        let seconds = ((self.now - v[0].0) / 1000).max(1) as u32;
        Usage { seconds, cpu: mean(0), mem, disk_bps: mean(1), gpu: mean(2) }
    }

    fn ask_end(&mut self, name: &str, pid: u32, started: i64) {
        // The page may have been open for a while, and Windows gives numbers again.
        let all = procs::list(false);
        let Some(p) = all.iter().find(|p| p.pid == pid && win::filetime_to_unix(p.created as u64) == started) else {
            return self.say(format!("{name} already closed"));
        };
        self.open(Modal::Confirm(Confirm {
            title: format!("END {}?", name.to_uppercase()),
            lines: vec![
                "Work you have not saved in it is lost.".into(),
                "It can start again. The Startup tab keeps it from starting by itself.".into(),
            ],
            yes: "end it",
            then: Then::EndApp(name.into(), vec![(pid, p.created)]),
            other: None,
        }));
    }
}
