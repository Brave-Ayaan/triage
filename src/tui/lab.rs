//! The stress lab: what to load and for how long, the live numbers on X-RAY, and the result.

use super::app::{App, Msg, XRAY};
use super::modal::Modal;
use super::page::{Ink, Line, Page};
use super::ui::{Hit, Ui, bold, fg};
use crate::core::fmt::{count, dec};
use crate::core::stress::{DONE, KEY, Load, MINUTES, Shared, Stress, summary};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

/// The window before the start.
pub struct Lab {
    pub on: [bool; 5],
    pub minutes: usize,
    pub sel: usize,
}

impl App {
    pub fn open_lab(&mut self) {
        if self.job.is_some() || self.stress.is_some() {
            return self.say("Something is running. Let it finish first");
        }
        self.open(Modal::Lab(Lab { on: [true, false, false, false, false], minutes: 0, sel: 0 }));
    }

    fn start_stress(&mut self, l: &Lab) {
        let loads: Vec<Load> = Load::ALL.into_iter().filter(|x| l.on[*x as usize]).collect();
        if loads.is_empty() {
            return self.say("Tick at least one part");
        }
        self.close();
        let tx = self.tx.clone();
        let end = move || {
            if let Some(tx) = tx {
                let _ = tx.send(Msg::Stressed);
            }
        };
        match Stress::start(loads, Duration::from_secs(MINUTES[l.minutes] as u64 * 60), &self.paths, end) {
            Ok(s) => {
                self.stress = Some(s);
                self.tour = None;
                self.go(XRAY);
                (self.xray.zoom, self.xray.paused) = (false, None);
                self.note("The stress test starts");
            }
            Err(e) => self.say(e),
        }
    }

    /// Any key and any click ends a running test, and does nothing else.
    pub fn stop_stress(&mut self) -> bool {
        let Some(s) = &self.stress else { return false };
        // The key that started it may still be down.
        if self.held {
            return true;
        }
        s.stop();
        self.dirty = true;
        true
    }

    /// Everything has stopped: shows the result.
    pub fn stressed(&mut self) {
        self.over();
        let Some(s) = self.stress.take() else { return };
        let page = report(&s.shared, &s.loads, s.start.elapsed().min(s.time), &|v| self.degrees(v));
        self.note("The stress test ended");
        self.open(Modal::Page(Box::new(page)));
    }

    pub fn lab_message(&self) -> Option<String> {
        let s = self.stress.as_ref()?;
        let (now, all) = (s.start.elapsed().min(s.time).as_secs(), s.time.as_secs());
        // Every few seconds is enough, so the line stays calm.
        let left = (all - now).div_ceil(10) * 10;
        Some(match s.shared.wrong() {
            0 => format!("Stress test: about {left} seconds left, no errors. Any key stops it"),
            n => format!("Stress test: {} so far. Any key stops it", count(n, "wrong result")),
        })
    }
}

pub fn key(app: &mut App, code: KeyCode) {
    let Some(Modal::Lab(l)) = &mut app.modal else { return };
    match code {
        KeyCode::Char(' ') if l.sel < 5 => l.on[l.sel] ^= true,
        KeyCode::Char(c @ '1'..='5') => l.on[c as usize - '1' as usize] ^= true,
        KeyCode::Left => l.minutes = l.minutes.saturating_sub(1),
        KeyCode::Right | KeyCode::Char(' ') => l.minutes = (l.minutes + 1) % MINUTES.len(),
        KeyCode::Enter => {
            let l = Lab { ..*l };
            app.start_stress(&l);
        }
        _ => {}
    }
}

pub fn draw(ui: &mut Ui, l: &Lab, r: Rect) {
    let t = ui.t();
    let mut y = r.y + 1;
    let mut row = |ui: &mut Ui, i: usize, mark: &str, name: &str, help: &str| {
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        let on = i == l.sel;
        if on {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        ui.text(r.x + 1, y, mark, fg(t.accent));
        ui.text(r.x + 5, y, name, if on { bold(t.bright) } else { fg(t.text) });
        ui.text_in(r.x + 27, y, r.width.saturating_sub(27), help, fg(t.dim));
        y += 1;
    };
    for (i, p) in Load::ALL.into_iter().enumerate() {
        row(ui, i, if l.on[i] { "[■]" } else { "[ ]" }, p.title(), p.help());
    }
    let minutes = MINUTES.iter().enumerate().map(|(i, m)| if i == l.minutes { format!("‹{m}›") } else { format!(" {m} ") });
    row(ui, 5, "", "Minutes", &minutes.collect::<Vec<_>>().join(" "));
    y += 1;
    let text = "This makes the PC hot and loud on purpose. It stops at once on any key, close to a temperature limit, \
                below 20% battery, or when Windows answers too slowly. A part marked n/a shows no temperature, and then only \
                its own protection watches the heat. Save your work first: an unstable PC can crash.";
    for s in super::ui::wrap(text, r.width) {
        if y + 3 <= r.bottom() {
            ui.text(r.x, y, &s, fg(t.soft));
            y += 1;
        }
    }
    let x = ui.button(r.x, r.bottom() - 2, "enter  START", true, Hit::Enter);
    let x = ui.button(x, r.bottom() - 2, "esc  cancel", false, Hit::Esc);
    ui.text_in(x, r.bottom() - 2, r.right().saturating_sub(x), "space tick · ←→ minutes", fg(t.dim));
}

/// The live numbers, in the place of the list of apps on X-RAY.
pub fn panel(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let Some(s) = &a.stress else { return };
    let i = ui.panel(r, "STRESS LAB", "any key stops");
    let done = s.start.elapsed().as_secs_f32() / s.time.as_secs_f32();
    let now = s.start.elapsed().min(s.time).as_secs();
    let all = s.time.as_secs();
    let w = i.width.saturating_sub(2);
    ui.text(i.x + 1, i.y, format!("{}:{:02} of {}:00", now / 60, now % 60, all / 60), bold(t.bright));
    ui.bar(i.x + 1, i.y + 1, w, done.min(1.0), t.accent);
    let mut y = i.y + 3;
    let last = s.shared.readings.lock().unwrap_or_else(|e| e.into_inner()).last().copied().unwrap_or_default();
    let mut rows: Vec<(String, String, bool)> = Vec::new();
    let na = || "n/a".to_string();
    let ghz = |v: Option<f32>| v.filter(|v| *v > 0.0).map_or(na(), |v| format!("{} GHz", dec(v as f64 / 1000.0, 2)));
    let held = |x: bool| if x { " ▼" } else { "" };
    let chip = |clock: String, c: Option<f32>, w: Option<f32>, hold: bool| {
        format!("{clock}{} · {} · {}", held(hold), c.map_or(na(), |v| a.degrees(v)), w.map_or("W n/a".into(), |w| format!("{w:.0} W")))
    };
    rows.push(("CPU".into(), chip(ghz(Some(last.cpu_mhz)), last.cpu_c, last.cpu_w, last.hold.is_some()), false));
    if last.gpu_mhz.is_some() || last.gpu_c.is_some() {
        rows.push(("GPU".into(), chip(ghz(last.gpu_mhz), last.gpu_c, last.gpu_w, last.gpu_reasons != 0), false));
    }
    if let Some(c) = last.drive_c {
        rows.push(("Drive".into(), a.degrees(c), false));
    }
    rows.push((String::new(), String::new(), false));
    for l in &s.loads {
        let (n, bad) = (s.shared.rounds[*l as usize].load(Relaxed), s.shared.errors[*l as usize].load(Relaxed));
        let failed = s.shared.failed.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|f| f.0 == *l);
        let text = match (failed, bad, n) {
            (true, ..) => "did not run".into(),
            (_, 0, 0) => "starting".into(),
            (_, 0, _) => "no errors".into(),
            _ => count(bad, "error"),
        };
        rows.push((l.title().replace("Processor, ", "CPU, "), text, bad > 0 || failed));
    }
    rows.push(("▼ held back by heat or power".into(), String::new(), false));
    for (name, text, bad) in rows {
        if y >= i.bottom() {
            break;
        }
        ui.text_in(i.x + 1, y, w, &name, fg(t.dim));
        ui.right(i.right() - 1, y, &text, fg(if bad { t.pink } else { t.text }));
        y += 1;
    }
}

pub fn report(s: &Shared, loads: &[Load], ran: Duration, degrees: &dyn Fn(f32) -> String) -> Page {
    let fact = |a: &str, b: String, ink| Line::Fact(a.into(), b, ink, None);
    let why = s.ended().unwrap_or_default();
    let wrong = s.wrong();
    let calm = why == DONE || why == KEY;
    let seconds = ran.as_secs();
    let mut l = vec![Line::Head("RESULT".into())];
    l.push(match (wrong, calm) {
        (0, _) if !s.complete(loads) => Line::Text("Not every part could be tested, so this says little. See below.".into(), Ink::Warn),
        (0, _) if seconds < 10 => Line::Text("Too short to say anything.".into(), Ink::Dim),
        (0, _) => Line::Text("Every result was right. No sign of an unstable PC in this time.".into(), Ink::Good),
        _ => Line::Text(
            "Some results were wrong. A healthy PC makes no mistakes. Undo any overclocking, undervolting or memory profile \
             (XMP, EXPO), then test again. If it stays, run Windows Memory Diagnostic."
                .into(),
            Ink::Bad,
        ),
    });
    l.push(fact("It ended", format!("after {}:{:02}. {why}.", seconds / 60, seconds % 60), if calm { Ink::Plain } else { Ink::Warn }));
    l.extend([Line::Gap, Line::Head("WHAT IT TESTED".into())]);
    let failed = s.failed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for x in loads {
        let (n, bad) = (s.rounds[*x as usize].load(Relaxed), s.errors[*x as usize].load(Relaxed));
        let text = match failed.iter().find(|f| f.0 == *x) {
            Some(f) => format!("did not run to the end: {}", f.1),
            None if n == 0 => "not one check was finished".into(),
            None if bad == 0 => format!("{}, all right", count(n, "check")),
            None => format!("{} of {} wrong", bad, count(n, "check")),
        };
        l.push(fact(x.title(), text, if bad > 0 || failed.iter().any(|f| f.0 == *x) { Ink::Bad } else { Ink::Plain }));
    }
    // The first seconds show how the parts wake up, not how they work.
    let m = {
        let v = s.readings.lock().unwrap_or_else(|e| e.into_inner());
        summary(if v.len() > 6 { &v[3..] } else { &v })
    };
    type Three = Option<(f32, f32, f32)>;
    let na = || "n/a, this PC does not show it".to_string();
    let ghz = |v: Three| {
        let g = |x: f32| dec(x as f64 / 1000.0, 2);
        v.map_or(na(), |v| format!("{} GHz on average, {} at the slowest", g(v.0), g(v.1)))
    };
    let hot = |v: Three| v.map_or(na(), |v| format!("{} at the hottest", degrees(v.2)));
    let watts = |v: Three| v.map_or(na(), |v| format!("{:.0} W on average, {:.0} W at most", v.0, v.2));
    let held = |(heat, power): (u32, u32)| match (heat, power) {
        (0, 0) => "never".to_string(),
        _ => format!("{heat}% of the time by heat, {power}% by power"),
    };
    l.extend([Line::Gap, Line::Head("PROCESSOR".into())]);
    l.push(fact("Speed", ghz(m.cpu_mhz), Ink::Plain));
    l.push(fact("Temperature", hot(m.cpu_c), Ink::Plain));
    l.push(fact("Power", watts(m.cpu_w), Ink::Plain));
    l.push(fact("Held back", format!("{} (estimate)", held(m.cpu_held)), Ink::Plain));
    if m.gpu_mhz.is_some() || m.gpu_c.is_some() {
        l.extend([Line::Gap, Line::Head("GRAPHICS CARD".into())]);
        l.push(fact("Speed", ghz(m.gpu_mhz), Ink::Plain));
        l.push(fact("Temperature", hot(m.gpu_c), Ink::Plain));
        l.push(fact("Power", watts(m.gpu_w), Ink::Plain));
        l.push(fact("Held back", held(m.gpu_held), Ink::Plain));
    }
    if m.drive_c.is_some() {
        l.extend([Line::Gap, Line::Head("DRIVE".into()), fact("Temperature", hot(m.drive_c), Ink::Plain)]);
    }
    l.push(Line::Gap);
    l.push(Line::Text("Being held back under full load is normal, above all on laptops. Errors are not.".into(), Ink::Dim));
    let mut p = Page::new("STRESS TEST", "", l);
    p.keys.push(('r', "test again", std::sync::Arc::new(|a: &mut App| a.open_lab())));
    p
}
