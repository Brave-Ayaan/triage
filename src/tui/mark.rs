//! The Triage Mark screen, on the Benchmark tab until esc closes it.

use super::app::{App, BENCH, Finished, JobKind, Msg};
use super::keys::Action;
use super::pixel;
use super::screens::{columns, history::columns_chart, rows, split};
use super::ui::{Hit, Ui, bold, fg, wrap};
use crate::core::baseline::Baseline;
use crate::core::fmt::{dec, size};
use crate::core::history::percent;
use crate::core::mark::{self, Comparison, FULL, Group, Mark, QUICK, Size, Test, compare};
use crate::core::paths::append_line;
use crate::win::locale;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

#[derive(Default)]
pub struct View {
    pub open: bool,
    /// What a small window shows: the tests, the memory chart, or the older runs.
    page: usize,
    /// The run in the healthy baseline.
    pub base: Option<Mark>,
    /// Why the last run ended early.
    pub ended: Option<String>,
}

impl App {
    pub fn mark_shown(&self) -> bool {
        self.tab == BENCH && self.mark.open
    }

    fn marking(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Mark)
    }

    pub fn open_mark(&mut self) {
        if self.tab != BENCH {
            self.go(BENCH);
        }
        self.mark.base = Baseline::load(&self.paths).ok().flatten().and_then(|b| b.mark);
        (self.mark.open, self.tab_at) = (true, self.now);
    }

    fn start_mark(&mut self, how: &'static Size) {
        if self.stress.is_some() {
            return self.say("Something is running. Let it finish first");
        }
        let Some(ctl) = self.start(JobKind::Mark, "getting ready") else { return };
        self.mark.ended = None;
        let paths = self.paths.clone();
        self.spawn(move |tx| {
            let r = mark::run(&std::env::temp_dir(), how, ctl, &mut |name, part| {
                let _ = tx.send(Msg::Stage(format!("measuring {}", name.to_lowercase()), part));
            });
            let error = r.as_ref().ok().and_then(|m| append_line(&paths.marks(), m).err());
            let _ = tx.send(Msg::Done(Box::new(Finished { mark: Some(r), error, ..Default::default() })));
        });
    }

    /// Any key and any click ends a running test, and does nothing else.
    pub fn stop_mark(&mut self) -> bool {
        if !self.marking() {
            return false;
        }
        // The key that started it may still be down.
        if !self.held {
            self.stop();
        }
        true
    }

    pub fn mark_done(&mut self, r: Result<Mark, String>) {
        self.dirty = true;
        match r {
            Ok(m) => {
                self.report_at = self.now;
                self.say(m.score().map_or("Triage Mark done, without a score".into(), |s| format!("Triage Mark done · {s:.0} points")));
            }
            Err(why) => {
                self.say(format!("Triage Mark ended early. {why}. Nothing was saved"));
                self.mark.ended = Some(why);
            }
        }
    }

    /// Keys of this screen. Whether it was one of them.
    pub fn mark_key(&mut self, k: &KeyEvent) -> bool {
        if !self.mark_shown() || self.panel.0 {
            return false;
        }
        match k.code {
            KeyCode::Enter if !self.held => self.start_mark(&QUICK),
            KeyCode::Char(' ') if !self.held => self.start_mark(&FULL),
            KeyCode::Enter | KeyCode::Char(' ') => {}
            KeyCode::Tab => self.mark.page = (self.mark.page + 1) % 3,
            KeyCode::BackTab => self.mark.page = (self.mark.page + 2) % 3,
            KeyCode::Esc => self.mark.open = false,
            _ => return false,
        }
        true
    }

    pub fn mark_tip(&self) -> String {
        match self.history.marks.last() {
            None => format!("Press enter for a quick run of {}", QUICK.about()),
            Some(m) if !m.wrong.is_empty() => "A test calculated something wrong. The stress lab (T on X-RAY) can look closer".into(),
            Some(m) => {
                m.missing().into_iter().next().unwrap_or("Every test calculates something with a known result, and checks it".into())
            }
        }
    }
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    let Some(new) = app.history.marks.last() else {
        let inner = ui.panel(r, "TRIAGE MARK", "");
        if app.marking() {
            return running(ui, r, Rect { y: inner.y + inner.height / 3, ..inner });
        }
        return first(ui, inner);
    };
    let before = app.history.marks.len().checked_sub(2).map(|i| &app.history.marks[i]);
    let old = before.map(|o| compare(o, new));
    let base = app.mark.base.as_ref().filter(|b| b.time != new.time).map(|b| compare(b, new));
    if wide {
        let (left, right) = split(r, r.width - 44 - r.width.saturating_sub(118) / 4);
        tests(ui, left, new, old.as_ref(), base.as_ref());
        let (top, rest) = rows(right, 13, 0);
        if app.marking() {
            let inner = ui.panel(top, "MEASURING", "");
            running(ui, top, Rect { y: inner.y + 1, ..inner });
        } else {
            result(ui, top, new, old.as_ref(), base.as_ref());
        }
        let (mid, low) = rows(rest, rest.height / 2, 0);
        memory(ui, mid, new);
        return runs(ui, low, new);
    }
    let (top, rest) = rows(r, 5, 0);
    if app.marking() {
        let inner = ui.panel(top, "MEASURING", "");
        running(ui, top, inner);
    } else {
        short(ui, top, new, old.as_ref(), base.as_ref());
    }
    match app.mark.page {
        0 => pairs(ui, rest, new),
        1 => memory(ui, rest, new),
        _ => runs(ui, rest, new),
    }
}

fn first(ui: &mut Ui, r: Rect) {
    let files = format!("The drive tests write up to {} (quick) or {} (full), then delete it.", size(QUICK.writes()), size(FULL.writes()));
    let ended = ui.app.mark.ended.as_ref().map(|w| format!("The last run ended early. {w}."));
    ui.empty(
        r,
        &pixel::CHIP,
        &[
            ended.as_deref().unwrap_or("No Triage Mark yet"),
            &format!("enter: quick run, {}.   space: full run, {}.", QUICK.about(), FULL.about()),
            "Processor, memory, drive and graphics card, and every result is checked.",
            &files,
            "It stops on any key, close to a temperature limit, and on battery below 20%.",
        ],
    );
}

fn running(ui: &mut Ui, frame: Rect, r: Rect) {
    let t = ui.t();
    let Some(j) = &ui.app.job else { return };
    ui.comet(frame, t.amber);
    let (x, w) = (r.x + 2, r.width.saturating_sub(4));
    let part = ui.glide(ui.app.part);
    ui.progress(x, r.y, w, part, t.amber);
    ui.text_in(x, r.y + 1, w, &format!("{:.0}%  ·  {}", j.part * 100.0, j.stage), fg(t.soft));
    ui.text_in(x, r.y + 2, w, "Any key stops it. Leave the PC alone for a fair result.", fg(t.dim));
}

fn number(v: Option<f64>) -> String {
    v.map_or("n/a".into(), |v| dec(v, 0))
}

fn change(ui: &Ui, c: Option<&Comparison>, test: Test) -> (String, ratatui::style::Style) {
    let t = ui.t();
    match c.and_then(|c| c.rows.iter().find(|r| r.0 == test)) {
        None => ("–".into(), fg(t.faint)),
        Some(r) if r.3 >= test.noise() => (percent(r.3), bold(t.green)),
        Some(r) if r.3 <= -test.noise() => (percent(r.3), bold(t.pink)),
        Some(r) => (percent(r.3), fg(t.dim)),
    }
}

/// The value of a test, or why it has none in one word.
fn value(m: &Mark, t: Test) -> String {
    match m.get(t) {
        Some(v) => format!("{} {}", t.text(v), t.unit()),
        None if m.wrong.contains(&t) => "wrong result".into(),
        None => "n/a".into(),
    }
}

fn tests(ui: &mut Ui, r: Rect, new: &Mark, old: Option<&Comparison>, base: Option<&Comparison>) {
    let t = ui.t();
    let inner = ui.panel(r, "TESTS", &format!("{} run, {}", new.length(), ui.app.when(new.time)));
    let (x, end) = (inner.x + 2, inner.right() - 2);
    let bar = x + 24;
    // Columns from the right: baseline, last run, value.
    let (last, val) = (end - 11, end - 21);
    let w = val.saturating_sub(16).saturating_sub(bar);
    ui.right(val, inner.y, "result", fg(t.dim));
    ui.right(last, inner.y, "last run", fg(t.dim));
    ui.right(end, inner.y, "baseline", fg(t.dim));
    let heads = inner.height as usize > Test::ALL.len() + Group::ALL.len() + 1;
    let mut y = inner.y + 1;
    for g in Group::ALL {
        if heads {
            ui.text(x, y, g.title().to_uppercase(), bold(t.soft));
            ui.text(bar, y, format!("{} points", number(new.group(g))), bold(t.bright));
            y += 1;
        }
        for test in Test::ALL.into_iter().filter(|x| x.group() == g) {
            if y >= inner.bottom() {
                return;
            }
            ui.text(x, y, test.title(), fg(t.text));
            let wrong = new.wrong.contains(&test);
            if let Some(v) = new.get(test) {
                // The whole width stands for twice the reference PC.
                ui.bar(bar, y, w, (test.points(v) / 2000.0) as f32, t.soft);
            }
            ui.right(val, y, value(new, test), fg(if wrong { t.pink } else { t.bright }));
            for (at, c) in [(last, old), (end, base)] {
                let (s, st) = change(ui, c, test);
                ui.right(at, y, s, st);
            }
            y += 1;
        }
    }
    if y < inner.bottom() {
        ui.text_in(x, inner.bottom() - 1, end - x, "Full bar: twice a mid-range PC of 2024. 1, 32: requests at once.", fg(t.dim));
    }
}

/// The tests in two columns, for a small window.
fn pairs(ui: &mut Ui, r: Rect, new: &Mark) {
    let t = ui.t();
    let inner = ui.panel(r, "TESTS", "tab: memory, runs");
    let half = Test::ALL.len() / 2;
    for (c, list) in columns(Rect { x: inner.x + 1, width: inner.width - 2, ..inner }, 2, 2).into_iter().zip(Test::ALL.chunks(half)) {
        for (i, test) in list.iter().enumerate().take(inner.height as usize) {
            let y = inner.y + i as u16;
            ui.text(c.x, y, test.title(), fg(t.text));
            ui.right(c.right(), y, value(new, *test), fg(if new.wrong.contains(test) { t.pink } else { t.bright }));
        }
    }
    if let Some(m) = new.missing().first().filter(|_| inner.height as usize > half) {
        ui.text_in(inner.x + 1, inner.bottom() - 1, inner.width - 2, m, fg(t.amber));
    }
}

/// "+3.1%", or that the two runs say nothing about each other.
fn versus(ui: &Ui, c: Option<&Comparison>, none: &str) -> (String, ratatui::style::Style) {
    let t = ui.t();
    match c {
        None => (none.into(), fg(t.dim)),
        Some(c) if !c.differs.is_empty() => (format!("not comparable: {}", c.differs.join(", ")), fg(t.amber)),
        Some(c) if c.overall == 0.0 => ("no change beyond noise".into(), fg(t.soft)),
        Some(c) => (percent(c.overall), bold(if c.overall > 0.0 { t.green } else { t.pink })),
    }
}

const NO_LAST: &str = "this is the first run";
const NO_BASE: &str = "none with a run in it";

/// The power source and mode, and the temperatures at the start and at the hottest moment.
fn state(app: &App, m: &Mark) -> [String; 2] {
    let show = |v: Option<f32>| v.map_or("n/a".into(), |v| app.degrees(v));
    let heat = |what: &str, a, b| format!("{what} {} → {}", show(a), show(b));
    let power = if m.on_ac { "plugged in" } else { "on battery" };
    let [pc, card] = [heat("PC", m.start.cpu, m.hottest.cpu), heat("card", m.start.gpu, m.hottest.gpu)];
    [format!("{power} · {}", m.mode), format!("{pc} · {card}")]
}

fn result(ui: &mut Ui, r: Rect, new: &Mark, old: Option<&Comparison>, base: Option<&Comparison>) {
    let (app, t) = (ui.app, ui.t());
    let inner = ui.panel(r, "TRIAGE MARK", new.length());
    let (x, w) = (inner.x + 1, inner.width - 2);
    let e = ui.big(x, inner.y, &number(new.score()).replace("n/a", "–"), t.bright);
    ui.text(e + 1, inner.y + 2, "points", bold(t.soft));
    let mut y = inner.y + 4;
    for (name, c, none) in [("last run", old, NO_LAST), ("baseline", base, NO_BASE)] {
        let (s, st) = versus(ui, c, none);
        ui.text(x, y, name, fg(t.dim));
        for l in wrap(&s, w - 10).iter().take(2) {
            ui.text(x + 10, y, l, st);
            y += 1;
        }
    }
    let ended = app.mark.ended.as_ref().map(|w| (format!("The run after this one ended early. {w}."), t.amber));
    let bad = (!new.wrong.is_empty()).then(|| ("Some results were wrong. A healthy PC makes no mistakes.".to_string(), t.pink));
    let formula = "1000 is a mid-range PC of 2024, 2000 is twice as fast. All four groups count the same.";
    let [power, heat] = state(app, new);
    let texts = [bad, ended, Some((power, t.soft)), Some((heat, t.soft)), Some((formula.into(), t.dim))];
    for (s, ink) in texts.into_iter().flatten() {
        for l in wrap(&s, w) {
            if y < inner.bottom() {
                ui.text(x, y, l, fg(ink));
                y += 1;
            }
        }
    }
}

fn short(ui: &mut Ui, r: Rect, new: &Mark, old: Option<&Comparison>, base: Option<&Comparison>) {
    let (app, t) = (ui.app, ui.t());
    let inner = ui.panel(r, "TRIAGE MARK", &format!("{} run, {}", new.length(), app.when(new.time)));
    let (x, w) = (inner.x + 1, inner.width - 2);
    let e = ui.text(x, inner.y, format!("{} points", number(new.score())), bold(t.bright));
    ui.text_in(e + 2, inner.y, (x + w).saturating_sub(e + 2), "1000 is a mid-range PC of 2024. All four groups count the same", fg(t.dim));
    let half = w / 2;
    for (i, (name, c, none)) in [("last run", old, NO_LAST), ("baseline", base, NO_BASE)].into_iter().enumerate() {
        let (s, st) = versus(ui, c, none);
        let at = x + i as u16 * half;
        ui.text(at, inner.y + 1, name, fg(t.dim));
        ui.text_in(at + 9, inner.y + 1, half - 10, &s, st);
    }
    let line = app.mark.ended.as_ref().map_or(state(app, new).join(" · "), |w| format!("The run after this one ended early. {w}."));
    ui.text_in(x, inner.y + 2, w, &line, fg(t.soft));
}

fn block(kb: u32) -> String {
    if kb < 1024 { format!("{kb} KB") } else { format!("{} MB", kb / 1024) }
}

/// The time for one access by block size, both on a scale of doublings. Each cache shows as a step.
fn memory(ui: &mut Ui, r: Rect, m: &Mark) {
    let t = ui.t();
    let inner = ui.panel(r, "MEMORY LATENCY", "each step: a cache is full");
    if inner.height < 3 {
        return;
    }
    if m.map.len() < 2 {
        return ui.center(inner, inner.y + inner.height / 2, "not measured", fg(t.dim));
    }
    let chart = Rect { x: inner.x + 7, y: inner.y, width: inner.width.saturating_sub(8), height: inner.height - 1 };
    let ns = |i: usize| m.map[i].1.max(0.1).log2();
    let all = || (0..m.map.len()).map(ns);
    let (low, high) = (all().fold(f32::MAX, f32::min) - 0.5, all().fold(f32::MIN, f32::max));
    let dots = chart.height * 2;
    let level = |v: f32| ((v - low) / (high - low).max(0.1) * (dots - 1) as f32).round() as u16;
    for x in 0..chart.width {
        let i = x as usize * m.map.len() / chart.width as usize;
        let top = level(ns(i));
        // A step reaches down to where the one before it ended.
        let from = if x == 0 { top } else { level(ns((x as usize - 1) * m.map.len() / chart.width as usize)).min(top) };
        for k in 0..=top {
            pixel::dot(ui.buf, chart.x + x, chart.y * 2 + dots - 1 - k, if k >= from { t.accent } else { t.surface });
        }
    }
    let label = |v: f32| format!("{} ns", dec(v as f64, if v < 10.0 { 1 } else { 0 }));
    ui.right(chart.x - 1, chart.y, label(high.exp2()), fg(t.dim));
    ui.right(chart.x - 1, chart.bottom() - 1, label(m.map[0].1), fg(t.dim));
    let y = chart.bottom();
    let mut free = chart.x;
    for kb in [4, 32, 256, 2048, 16_384] {
        let Some(i) = m.map.iter().position(|p| p.0 == kb) else { continue };
        let x = chart.x + (i * chart.width as usize / m.map.len()) as u16;
        let last = chart.right() - super::ui::width(&block(m.map[m.map.len() - 1].0));
        if x >= free && x + 7 < last {
            free = ui.text(x, y, block(kb), fg(t.dim)) + 2;
        }
    }
    ui.right(chart.right(), y, block(m.map[m.map.len() - 1].0), fg(t.dim));
}

/// The score over time, and the runs that do not belong into the chart.
fn runs(ui: &mut Ui, r: Rect, new: &Mark) {
    let t = ui.t();
    let all = &ui.app.history.marks;
    let (same, other): (Vec<_>, Vec<_>) = all.iter().partition(|m| m.differs(new).is_empty());
    let scores: Vec<(i64, f64)> = same.iter().filter_map(|m| Some((m.time, m.score()?))).collect();
    let inner = ui.panel(r, "RUNS", &format!("{} like this one", scores.len()));
    let body = Rect { x: inner.x + 1, width: inner.width - 2, ..inner };
    let list = (other.len() as u16).min(if body.height > 9 { 4 } else { 1 });
    columns_chart(ui, Rect { height: body.height.saturating_sub(list), ..body }, &scores, 0.6);
    for (i, m) in other.iter().rev().take(list as usize).enumerate() {
        let y = body.bottom() - list + i as u16;
        let why = m.differs(new).join(", ");
        let s = format!("{} {} · not comparable: {why}", locale::day(m.time), number(m.score()));
        ui.text_in(body.x, y, body.width, &s, fg(t.amber));
    }
}

/// The keys of this screen, for the footer.
pub fn footer(app: &App, wide: bool) -> Vec<super::Cap> {
    let fixed = |k: &str, d, h| (k.to_string(), d, h);
    let help = super::cap(app, Action::Help, "help");
    if app.marking() {
        return vec![fixed("any key", "stop", Some(Hit::Esc))];
    }
    let mut v = vec![fixed("enter", "quick run", Some(Hit::Enter)), fixed("space", "full run", Some(Hit::Space))];
    if !wide {
        v.push(fixed("tab", "next view", None));
    }
    v.extend([fixed("esc", "back", Some(Hit::Esc)), help]);
    v
}
