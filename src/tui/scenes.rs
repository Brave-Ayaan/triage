//! The scenes window: pick one, see what it changes, apply it or leave it.

use super::app::{App, Msg};
use super::modal::{Modal, Preview, Typing, What};
use super::ui::{Hit, Ui, bold, fg, wrap};
use crate::core::config;
use crate::core::model::Area;
use crate::core::scene::{self, Plan};
use crate::core::settings::RealSystem;
use crate::win;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;

impl App {
    pub fn open_scenes(&mut self) {
        let on = scene::active(&self.log).map(|a| a.0);
        let at = scene::all(&self.cfg).keys().position(|n| Some(n) == on.as_ref()).unwrap_or(0);
        self.open(Modal::Scenes(at));
    }

    /// Switches to a scene after a preview, or leaves it when it is on.
    fn pick_scene(&mut self, at: usize) {
        let Some((name, s)) = scene::all(&self.cfg).into_iter().nth(at) else { return };
        if scene::active(&self.log).is_some_and(|a| a.0 == name) {
            return self.leave_scene();
        }
        if self.job.is_some() {
            return self.say("Something is running. Let it finish first");
        }
        let Some(tx) = self.tx.clone() else { return };
        let programs: Vec<String> = self.apps.iter().map(|a| a.path.clone()).collect();
        let (cfg, file, session) = (self.cfg.clone(), self.paths.changes(), self.log.session.clone());
        self.say("Reading the current values");
        std::thread::spawn(move || {
            let log = crate::core::changes::Log::open(file, session);
            let plan = scene::plan(&s, &scene::facts(), &programs, &cfg, &RealSystem, &log);
            let _ = tx.send(Msg::Scene(name, plan));
        });
    }

    fn leave_scene(&mut self) {
        match scene::active(&self.log) {
            Some((_, ids)) => {
                self.close();
                self.start_undo(ids);
            }
            None => self.say("No scene is on"),
        }
    }

    /// The preview, once the current values are known.
    pub fn scene_ready(&mut self, name: &str, plan: Plan) {
        // The user may have closed the window or started something else since.
        if !matches!(self.modal, Some(Modal::Scenes(_))) || self.job.is_some() {
            return;
        }
        let leave = scene::active(&self.log);
        if plan.changes.is_empty() {
            let mut lines = vec![match &leave {
                Some((old, _)) => format!("Nothing in \"{name}\" differs from how this PC was before \"{old}\". Leave that scene instead."),
                None => format!("This PC is already set the way \"{name}\" wants it."),
            }];
            lines.extend(plan.notes);
            return self.open(Modal::Info(format!("SCENE {}", name.to_uppercase()), lines));
        }
        let note = |c: &crate::core::model::Change| {
            use crate::core::settings::Setting::*;
            match c.setting {
                Refresh { .. } => "The screen may go black for a second while it switches.",
                Processor { .. } if c.new_text == "off" => "Much cooler and quieter, and slower when the PC is busy.",
                Reg { .. } => "Takes effect the next time the game starts.",
                _ => "",
            }
        };
        let row = |c: crate::core::model::Change| {
            let note = note(&c).to_string();
            (true, What::Set { title: scene::title(name), area: Area::Windows, change: c, note })
        };
        let rows = plan.changes.into_iter().map(row).collect();
        let mut first = plan.notes;
        if let Some((old, _)) = &leave {
            first.insert(0, format!("Leaves the scene \"{old}\" first."));
        }
        let title = format!("SCENE {}", name.to_uppercase());
        self.open(Modal::Preview(Preview { title, rows, sel: 0, leave: leave.map(|l| l.1).unwrap_or_default(), notes: first }));
    }

    fn new_scene(&mut self) {
        self.open(Modal::Type(Typing {
            title: "NEW SCENE",
            help: "Saves how this PC is set now: refresh rate, power mode, boost and animations. A name in small letters, such as movie."
                .into(),
            text: String::new(),
            done: |a, name| {
                if !scene::good_name(name) {
                    return Err("Use up to 16 small letters, digits or -".into());
                }
                if scene::all(&a.cfg).contains_key(name) {
                    return Err("There is a scene with this name already".into());
                }
                let s = scene::current(&scene::facts(), &RealSystem);
                let section = format!("scenes.{name}");
                let values = toml::Table::try_from(&s).map_err(|e| e.to_string())?;
                for (k, v) in values {
                    config::save(&a.paths, &section, &k, v)?;
                }
                a.reload_config();
                a.say(format!("Saved the scene {name}"));
                Ok(())
            },
        }));
    }
}

pub fn key(app: &mut App, code: KeyCode) {
    let Some(Modal::Scenes(sel)) = app.modal else { return };
    match code {
        KeyCode::Enter | KeyCode::Char(' ') => app.pick_scene(sel),
        KeyCode::Char(c @ '1'..='9') => app.pick_scene(c as usize - '1' as usize),
        KeyCode::Char('x') => app.leave_scene(),
        KeyCode::Char('n') => app.new_scene(),
        KeyCode::Char('e') => {
            let _ = config::create_file(&app.paths);
            win::power::open_link(&app.paths.config_file().display().to_string());
        }
        _ => {}
    }
}

pub fn draw(ui: &mut Ui, sel: usize, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let on = scene::active(&a.log).map(|x| x.0);
    let list = scene::all(&a.cfg);
    let room = r.height.saturating_sub(8) as usize;
    let top = super::ui::window(list.len(), sel, room);
    let mut y = r.y + 1;
    for (i, (name, s)) in list.iter().enumerate().skip(top).take(room) {
        let line = Rect { x: r.x - 1, y, width: r.width + 2, height: 1 };
        ui.hit(line, Hit::Item(i));
        if i == sel {
            ui.select(line);
            ui.text(r.x - 1, y, "▌", fg(t.accent));
        }
        let live = on.as_ref() == Some(name);
        if i < 9 {
            ui.text(r.x + 1, y, (i + 1).to_string(), fg(t.dim));
        }
        ui.text(r.x + 3, y, if live { "●" } else { "·" }, fg(if live { t.green } else { t.faint }));
        ui.text_in(r.x + 5, y, 16, name, if live { bold(t.green) } else { bold(t.bright) });
        ui.text_in(r.x + 22, y, r.width.saturating_sub(22), &s.words().join(" · "), fg(t.soft));
        y += 1;
    }
    y += 1;
    let text = match &on {
        Some(n) => format!("\"{n}\" is on. Leaving it puts every setting back to how it was before."),
        None => "Nothing switches by itself. You see every change before it happens, and leaving a scene puts everything back.".into(),
    };
    for l in wrap(&text, r.width).into_iter().take(2) {
        ui.text(r.x, y, &l, fg(t.dim));
        y += 1;
    }
    let y = r.bottom() - 2;
    let live = list.keys().nth(sel) == on.as_ref() && on.is_some();
    let x = ui.button(r.x, y, if live { "enter  LEAVE SCENE" } else { "enter  SWITCH" }, true, Hit::Enter);
    let keys = format!("{}n new from now · e edit", if on.is_some() && !live { "x leave · " } else { "" });
    ui.text_in(x, y, r.right().saturating_sub(x), &keys, fg(t.dim));
}
