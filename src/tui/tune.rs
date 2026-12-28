//! The auto-tuner: choosing a goal on a radio dial, the live curves of a run, and the result.

use super::app::{App, Finished, JobKind, Msg};
use super::fx::Smooth;
use super::modal::{Confirm, Modal, Then};
use super::pixel::dot;
use super::screens::{rows, split};
use super::ui::{Hit, Ui, bold, cut, fg, width, wrap};
use crate::core::fmt::{count, dec};
use crate::core::model::Area;
use crate::core::tune::{self, Diff, Goal, Helped, NOISE, News, Report, Round, Trial};
use crate::core::{elevate, ops, scene};
use crate::win::power;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Color;

#[derive(Default)]
pub struct View {
    pub open: bool,
    goal: Goal,
    dial: Smooth,
    /// Every measurement of this run, and whether it was one of the settings on trial.
    points: Vec<(Round, bool)>,
    trials: Vec<Trial>,
    pub report: Option<Report>,
    /// The result is from now, so what it found can be kept.
    pub fresh: bool,
    /// Why the last run ended early.
    ended: Option<String>,
    /// Settings that a run which was cut off left behind.
    left: usize,
}

impl App {
    fn tuning(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.kind == JobKind::Tune)
    }

    pub fn open_tune(&mut self) {
        self.go(self.tab);
        (self.tune.open, self.tab_at) = (true, self.now);
        self.tune.left = tune::left(&self.paths).len();
        if self.tune.report.is_none() {
            self.tune.report = Report::load(&self.paths);
        }
        self.turn(self.tune.goal);
    }

    #[cfg(test)]
    pub fn tune_points(&self) -> usize {
        self.tune.points.len()
    }

    fn turn(&mut self, g: Goal) {
        self.tune.goal = g;
        self.tune.dial.set((g as usize as f32 * 2.0 + 1.0) / 6.0, self.now);
    }

    /// Puts back what a run that was cut off left behind. The Windows prompt only comes when `asked`.
    pub fn recover_tune(&mut self, asked: bool) {
        let left = tune::left(&self.paths);
        if left.is_empty() || self.tx.is_none() || !asked && !elevate::active() && left.iter().any(|s| s.needs_admin()) {
            return;
        }
        let (cfg, paths) = (self.cfg.clone(), self.paths.clone());
        self.spawn(move |tx| {
            let r = tune::recover(&mut Helped::new(&cfg), &paths);
            let _ = tx.send(Msg::Failed(match r {
                Ok(()) => "The settings from before the interrupted tuning run are back".into(),
                Err(e) => e,
            }));
        });
        self.tune.left = 0;
    }

    fn start_tune(&mut self) {
        if self.stress.is_some() {
            return self.say("Something is running. Let it finish first");
        }
        if !tune::left(&self.paths).is_empty() {
            return self.recover_tune(true);
        }
        if let Some((name, _)) = scene::active(&self.log) {
            return self.say(format!("The scene {name} is on. Leave it first (M), so that its settings are not mixed up with the test"));
        }
        let Some(ctl) = self.start(JobKind::Tune, "looking at the settings") else { return };
        (self.tune.points, self.tune.trials) = (vec![], vec![]);
        (self.tune.report, self.tune.ended, self.tune.fresh) = (None, None, false);
        let (cfg, paths, goal) = (self.cfg.clone(), self.paths.clone(), self.tune.goal);
        self.spawn(move |tx| {
            let go = || {
                tune::ready()?;
                let mut sys = Helped::new(&cfg);
                let admin = elevate::active() || crate::win::security::elevated();
                let knobs = tune::knobs(&power::read(), &sys, goal, admin);
                tune::run(&mut sys, &paths, goal, &knobs, &mut tune::measurer(ctl), ctl, &mut |n| {
                    let _ = tx.send(Msg::Tune(n));
                })
            };
            let r = go();
            let error = r.as_ref().ok().and_then(|r| r.save(&paths).err());
            let _ = tx.send(Msg::Done(Box::new(Finished { tune: Some(r), error, ..Default::default() })));
        });
    }

    pub fn tune_news(&mut self, n: News) {
        match n {
            News::Now(what, part) => self.stage(what, part),
            News::Point(r, on_trial) => self.tune.points.push((r, on_trial)),
            News::Judged(t) => {
                self.note(format!("{} {}", t.name, if t.kept { "helped" } else { "did not help" }));
                self.tune.trials.push(t);
            }
        }
    }

    pub fn tune_done(&mut self, r: Result<Report, String>) {
        self.report_at = self.now;
        match r {
            Ok(r) => {
                self.say(format!("Auto-tuner: {}", r.headline(&|d| self.warmth(d))));
                (self.tune.fresh, self.tune.report) = (!r.changes.is_empty(), Some(r));
            }
            Err(why) => {
                self.say(format!("The auto-tuner ended early. {why}"));
                self.tune.ended = Some(why);
            }
        }
    }

    /// A difference in the unit the user chose.
    fn warmth(&self, d: f64) -> String {
        if self.cfg.look.temperature == "f" { format!("{} °F", dec(d * 1.8, 0)) } else { format!("{} °C", dec(d, 0)) }
    }

    fn keep_tune(&mut self) {
        let Some(r) = self.tune.report.as_ref().filter(|r| !r.changes.is_empty()) else { return };
        let sets = r.changes.iter().map(|c| ("Auto-tuner".to_string(), c.clone())).collect();
        if self.job.is_none() {
            self.tune.fresh = false;
            self.will_touch(vec![Area::Cpu]);
            self.start_apply(ops::Job { sets, ..Default::default() }, false);
        }
    }

    /// Keys of this screen. Whether it was one of them.
    pub fn tune_key(&mut self, k: &KeyEvent) -> bool {
        if !self.tune.open || self.panel.0 {
            return false;
        }
        let step = |g: Goal, d: usize| Goal::ALL[(g as usize + d) % 3];
        match k.code {
            _ if self.held && !matches!(k.code, KeyCode::Left | KeyCode::Right) => {}
            KeyCode::Esc if self.tuning() => self.open(Modal::Confirm(Confirm {
                title: "STOP THE TUNING RUN?".into(),
                lines: vec!["Your settings go back to how they were. What was measured so far is lost.".into()],
                yes: "stop",
                then: Then::Stop,
                other: None,
            })),
            KeyCode::Esc => self.tune.open = false,
            KeyCode::Enter if self.tuning() => {}
            KeyCode::Enter if self.tune.fresh => self.keep_tune(),
            KeyCode::Enter => self.start_tune(),
            KeyCode::Char('r') if self.job.is_none() => {
                (self.tune.report, self.tune.ended, self.tune.fresh) = (None, None, false);
            }
            KeyCode::Left if self.job.is_none() => self.turn(step(self.tune.goal, 2)),
            KeyCode::Right | KeyCode::Tab if self.job.is_none() => self.turn(step(self.tune.goal, 1)),
            KeyCode::Char('a') if !self.admin => self.ask_admin(),
            _ => return self.view_key(k),
        }
        true
    }

    pub fn tune_click(&mut self, i: u16) {
        if let Some(g) = Goal::ALL.get(i as usize).filter(|_| self.job.is_none()) {
            self.turn(*g);
        }
    }
}

pub fn draw(ui: &mut Ui, r: Rect, wide: bool) {
    let app = ui.app;
    if app.tuning() {
        return running(ui, r, wide);
    }
    match &app.tune.report {
        Some(rep) => result(ui, r, rep, wide),
        None => start(ui, r),
    }
}

/// The scale of an old radio, with the needle at the goal.
fn dial(ui: &mut Ui, x: u16, y: u16, w: u16) {
    let t = ui.t();
    let at = ui.glide(ui.app.tune.dial);
    let third = w / 3;
    for (i, g) in Goal::ALL.into_iter().enumerate() {
        let cell = Rect { x: x + i as u16 * third, y, width: third, height: 1 };
        let on = g == ui.app.tune.goal;
        ui.center(cell, y, g.title(), if on { bold(t.bright) } else { fg(t.dim) });
        ui.hit(Rect { height: 3, ..cell }, Hit::View(i as u16));
    }
    let w = third * 3;
    let needle = ((w - 1) as f32 * at).round() as u16;
    for i in 0..w {
        // The light of the scale falls off from the needle.
        let near = 1.0 - (i as f32 - needle as f32).abs() / (w as f32 / 5.0);
        let ink = super::fx::mix(t.faint, t.amber, near.max(0.0));
        ui.text(
            x + i,
            y + 1,
            if i % 10 == 4 {
                "┃"
            } else if i % 2 == 0 {
                "╷"
            } else {
                " "
            },
            fg(ink),
        );
    }
    ui.text(x + needle, y + 1, "█", fg(t.pink));
    for i in 0..w {
        ui.text(x + i, y + 2, "▔", fg(if i.abs_diff(needle) < 2 { t.pink } else { t.border }));
    }
}

fn start(ui: &mut Ui, r: Rect) {
    let (app, t) = (ui.app, ui.t());
    let i = ui.panel(r, "AUTO-TUNER", "finds the best Windows settings for this PC by trying them");
    let w = i.width.saturating_sub(4).min(92);
    let x = i.x + (i.width - w) / 2;
    let mut y = i.y + (i.height.saturating_sub(17) / 3).min(6);
    dial(ui, x, y, w);
    y += 4;
    ui.center(Rect { x, width: w, ..i }, y, app.tune.goal.about(), fg(t.accent));
    y += 2;
    let what = if app.admin {
        "It tries the power mode, the processor's boost and its energy preference, one value after the other."
    } else {
        "It tries the three power modes. With administrator rights (key a) also the processor's boost and energy preference."
    };
    let texts = [
        (app.tune.ended.as_ref().map(|e| format!("The last run ended early. {}.", e.trim_end_matches('.'))), t.amber),
        (
            (app.tune.left > 0).then(|| {
                format!(
                    "A run was cut off and left {} changed. Enter puts everything back.",
                    count(app.tune.left as u64, "setting").replace("1 setting", "a setting")
                )
            }),
            t.pink,
        ),
        (Some(what.into()), t.text),
        (Some("Each value is measured against yours in turns, old, new, new, old, so that luck and a PC that warms up do not count.".into()), t.soft),
        (Some("Only normal Windows settings for when it is plugged in: no overclocking, no voltages. They go back at the end, and you decide what stays.".into()), t.soft),
        (Some("It takes 5 to 20 minutes and makes the PC warm. Leave it alone, plugged in, with other programs closed.".into()), t.soft),
    ];
    for (s, ink) in texts.into_iter().filter_map(|(s, i)| Some((s?, i))) {
        for l in wrap(&s, w) {
            if y + 2 < i.bottom() {
                ui.text(x, y, l, fg(ink));
                y += 1;
            }
        }
    }
    let by = (y + 1).min(i.bottom() - 1);
    let e = ui.button(x, by, if app.tune.left > 0 { "enter  PUT BACK" } else { "enter  START TUNING" }, true, Hit::Enter);
    ui.text_in(e, by, (x + w).saturating_sub(e), "←→ turn the dial", fg(t.dim));
}

/// One curve: a column for each measurement, the settings on trial brighter than the old ones. The
/// scale ends just around the values, because the differences are small.
fn curve(ui: &mut Ui, r: Rect, name: &str, unit: &str, v: &[(Option<f32>, bool)], ink: Color) {
    let t = ui.t();
    if r.height < 2 || r.width < 20 {
        return;
    }
    let known = || v.iter().filter_map(|p| p.0);
    let e = ui.text(r.x, r.y, name, bold(ink));
    let Some(last) = known().next_back() else {
        ui.text_in(
            e + 2,
            r.y,
            r.right() - e - 2,
            if v.is_empty() { "waiting for the first number" } else { "this PC does not show it" },
            fg(t.dim),
        );
        return;
    };
    let (low, high) = (known().fold(f32::MAX, f32::min), known().fold(f32::MIN, f32::max));
    let pad = ((high - low) * 0.15).max(high.abs() * 0.01).max(0.1);
    let (low, high) = (low - pad, high + pad);
    ui.right(r.right(), r.y, format!("{last:.0}{unit}"), bold(t.bright));
    let area = Rect { y: r.y + 1, height: r.height - 1, ..r };
    let room = (area.width / 2) as usize;
    let dots = area.height * 2;
    let first = v.len().saturating_sub(room);
    // Two cells each while there is room, so a short run does not look lost.
    for (i, (p, on_trial)) in v[first..].iter().enumerate() {
        let Some(p) = p else { continue };
        let tall = (((p - low) / (high - low)) * (dots - 1) as f32).round() as u16;
        let c = if *on_trial { ink } else { super::fx::mix(t.surface, ink, 0.4) };
        for k in 0..=tall {
            let c = if k == tall {
                super::fx::mix(c, t.bright, 0.35)
            } else {
                super::fx::mix(t.surface, c, 0.35 + 0.65 * k as f32 / dots as f32)
            };
            dot(ui.buf, area.x + i as u16 * 2, area.y * 2 + dots - 1 - k, c);
        }
    }
}

fn curves(ui: &mut Ui, r: Rect, info: &str) {
    let (app, t) = (ui.app, ui.t());
    let i = ui.panel(r, "LIVE CURVE", info);
    let i = Rect { x: i.x + 1, width: i.width.saturating_sub(2), ..i };
    let p = &app.tune.points;
    let of = |f: &dyn Fn(&Round) -> Option<f32>| p.iter().map(|(r, on)| (f(r), *on)).collect::<Vec<_>>();
    let base = p.first().map_or(1.0, |p| p.0.speed.max(0.001));
    let f = app.cfg.look.temperature == "f";
    let heat = of(&|r| r.temp.map(|c| if f { c * 1.8 + 32.0 } else { c }));
    let watts = of(&|r| r.watts);
    // Without a sensor there is no curve, so the others get its room.
    let list = [
        ("SPEED", "%", of(&|r| Some((r.speed / base * 100.0) as f32)), t.green),
        ("HEAT", if f { "°F" } else { "°C" }, heat, t.pink),
        ("POWER", " W", watts, t.amber),
    ];
    let list: Vec<_> = list.into_iter().filter(|l| l.2.is_empty() || l.2.iter().any(|x| x.0.is_some())).collect();
    let each = i.height / list.len().max(1) as u16;
    for (n, (name, unit, v, ink)) in list.iter().enumerate() {
        curve(ui, Rect { y: i.y + n as u16 * each, height: each.saturating_sub((each > 4) as u16), ..i }, name, unit, v, *ink);
    }
}

/// "+2.1% speed · −11 °C · −27% power".
fn numbers(app: &App, d: &Diff) -> String {
    let sign = |v: f64, s: String| format!("{}{s}", if v < 0.0 { "−" } else { "+" });
    let mut v = vec![sign(d.speed.by, format!("{:.1}% speed", d.speed.by.abs()))];
    v.extend(d.heat.map(|h| sign(h.by, app.warmth(h.by.abs()))));
    v.extend(d.watts.map(|w| sign(w.by, format!("{:.0}% power", w.by.abs()))));
    v.join(" · ")
}

fn trials(ui: &mut Ui, r: Rect, list: &[Trial]) {
    let (app, t) = (ui.app, ui.t());
    let kept = list.iter().filter(|t| t.kept).count();
    let i = ui.panel(r, "TRIED", &if list.is_empty() { String::new() } else { format!("{kept} of {} helped", list.len()) });
    if list.is_empty() {
        return ui.center(i, i.y + i.height / 2, "The first result comes in about 2 minutes", fg(t.dim));
    }
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let tall = if i.height as usize >= list.len() * 2 { 2 } else { 1 };
    let room = (i.height / tall) as usize;
    for (n, x_) in list[list.len().saturating_sub(room)..].iter().enumerate() {
        let y = i.y + n as u16 * tall;
        let (mark, ink) = if x_.kept { ("✓", t.green) } else { ("✗", t.dim) };
        ui.text(x, y, mark, bold(ink));
        let name = if x_.kept { bold(t.bright) } else { fg(t.text) };
        if tall == 2 {
            ui.text_in(x + 2, y, w - 2, &x_.name, name);
            ui.text_in(x + 2, y + 1, w - 2, &numbers(app, &x_.diff), fg(if x_.kept { t.green } else { t.dim }));
        } else {
            let s = numbers(app, &x_.diff);
            let room = w.saturating_sub(width(&s) + 4);
            ui.text(x + 2, y, cut(&x_.name, room), name);
            ui.right(x + w, y, s, fg(if x_.kept { t.green } else { t.dim }));
        }
    }
}

fn running(ui: &mut Ui, r: Rect, wide: bool) {
    let (app, t) = (ui.app, ui.t());
    let Some(j) = &app.job else { return };
    let (top, rest) = rows(r, 5, 0);
    let i = ui.panel(top, "AUTO-TUNER", app.tune.goal.title());
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    // Drawing costs work of its own, so while it measures nothing moves faster than this.
    let beat = app.now / 500;
    ui.wake((beat + 1) * 500);
    ui.bar(x, i.y, w, app.part.get(u64::MAX).0, t.amber);
    let lamp = if beat % 2 == 0 || app.still() { t.pink } else { t.faint };
    ui.text(x, i.y + 1, "●", fg(lamp));
    let end = format!("{:.0}%  ·  {}", j.part * 100.0, crate::core::fmt::span(j.spent(app.now) / 1000));
    ui.right(x + w, i.y + 1, &end, fg(t.soft));
    ui.text_in(x + 2, i.y + 1, w.saturating_sub(width(&end) + 4), &super::app::sentence(&j.stage), bold(t.bright));
    ui.text_in(x, i.y + 2, w, "Leave the PC alone for a fair result. Esc stops, and your settings go back.", fg(t.dim));
    let info = "bright: on trial · dark: your settings";
    if wide {
        let (left, right) = split(rest, rest.width - 50);
        curves(ui, left, info);
        trials(ui, right, &app.tune.trials);
    } else {
        let (up, down) = rows(rest, rest.height * 3 / 5, 0);
        curves(ui, up, info);
        trials(ui, down, &app.tune.trials);
    }
}

fn result(ui: &mut Ui, r: Rect, rep: &Report, wide: bool) {
    let (app, t) = (ui.app, ui.t());
    let fresh = app.tune.fresh;
    let won = !rep.changes.is_empty();
    let info = format!("{} · {}", rep.goal.title(), app.when(rep.time));
    let height = (10 + rep.changes.len().max(1) as u16).min(r.height * 2 / 3);
    let (top, rest) = rows(r, height, 0);
    let i = ui.panel(top, "AUTO-TUNER", &info);
    let (x, w) = (i.x + 2, i.width.saturating_sub(4));
    let mut y = i.y;
    if let Some(d) = rep.proof.filter(|_| won) {
        let good = |yes: bool| if yes { t.green } else { t.text };
        let f = if app.cfg.look.temperature == "f" { 1.8 } else { 1.0 };
        let mut at = x;
        let mut tile = |ui: &mut Ui, v: f64, end: &str, name: &str, ink: Color| {
            let e = ui.big(at, y, &format!("{}{:.0}{end}", if v < 0.0 { "-" } else { "+" }, v.abs()), ink);
            ui.text(at, y + 3, name, fg(t.dim));
            at = e.max(at + width(name)) + 4;
        };
        if let Some(h) = d.heat {
            tile(ui, h.by * f, "", if f > 1.0 { "°F heat" } else { "°C heat" }, good(h.by <= -NOISE.2));
        }
        tile(ui, d.speed.by, "%", "speed", good(d.speed.by >= NOISE.0));
        if let Some(p) = d.watts {
            tile(ui, p.by, "%", "power", good(p.by <= -NOISE.1));
        }
        y += 5;
        for c in &rep.changes {
            if y + 2 < i.bottom() {
                let e = ui.text(x, y, "✓ ", bold(t.green));
                let e = ui.text(e, y, format!("{}: ", c.label), fg(t.text));
                let e = ui.text(e, y, format!("{} → ", c.old_text), fg(t.dim));
                ui.text_in(e, y, (x + w).saturating_sub(e), &c.new_text, bold(t.bright));
                y += 1;
            }
        }
    } else {
        ui.text_in(x, y, w, "NOTHING HELPED, SO NOTHING WAS CHANGED", bold(t.bright));
        y += 2;
        let no = match rep.proof {
            Some(_) => "One value looked better at first, but did not win again in the last test. That was luck, not speed.",
            None => "Your settings are already the best of what was tried. That is a good result.",
        };
        for l in wrap(no, w) {
            ui.text(x, y, l, fg(t.soft));
            y += 1;
        }
    }
    let by = i.bottom() - 1;
    let note = match (fresh, won) {
        (true, _) => "Your old settings are back for now. Keeping these can be undone (u).",
        (_, true) => "From an earlier run. Changes and undo (U) show what was kept.",
        _ => "",
    };
    let e =
        if fresh { ui.button(x, by, "enter  KEEP IT", true, Hit::Enter) } else { ui.button(x, by, "enter  TUNE AGAIN", true, Hit::Enter) };
    ui.text_in(e, by, (x + w).saturating_sub(e), note, fg(t.dim));
    if won && fresh && !app.still() && app.now - app.report_at < 1600 {
        super::fx::sparkle(ui.buf, i, app.now - app.report_at, t.amber);
        ui.animate();
    }
    if wide && !app.tune.points.is_empty() {
        let (left, right) = split(rest, rest.width - 54);
        curves(ui, left, "bright: on trial");
        trials(ui, right, &rep.trials);
    } else {
        trials(ui, rest, &rep.trials);
    }
}
