//! Explain my PC: a walk over the board, one part at a time, with this PC's own parts and numbers.

use super::app::{App, XRAY};
use super::facts;
use super::pixel::Mood;
use super::screens::xray::{Part, first_gpu, parts};
use super::ui::{Hit, Ui, bold, fg, wrap};
use crate::core::fmt::{count, dec, size};
use crate::core::prelude::short_name;
use crate::core::snapshot::SysSample;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stop {
    Cpu,
    Vrm,
    Gpu,
    Vram,
    Ram,
    Drive,
    Net,
    Fan,
    Battery,
}

impl Stop {
    const ALL: [Stop; 9] = [Stop::Cpu, Stop::Vrm, Stop::Gpu, Stop::Vram, Stop::Ram, Stop::Drive, Stop::Net, Stop::Fan, Stop::Battery];

    fn part(self) -> Part {
        match self {
            Stop::Cpu => Part::Cpu,
            Stop::Vrm => Part::Vrm,
            Stop::Gpu | Stop::Vram => Part::Gpu,
            Stop::Ram => Part::Ram,
            Stop::Drive => Part::Drive,
            Stop::Net => Part::Net,
            Stop::Fan => Part::Fan,
            Stop::Battery => Part::Battery,
        }
    }
}

/// What the numbers were when the page opened, to see whether the user tried it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Then {
    cpu: f32,
    watts: Option<f32>,
    gpu: f32,
    vram: u64,
    ram: u64,
    disk: f32,
    down: f32,
    temp: Option<f32>,
    plugged: Option<bool>,
}

pub struct Tour {
    at: usize,
    /// Filled by the first reading on a page.
    then: Option<Then>,
    /// What happened after the user tried it.
    seen: Option<String>,
}

/// The stops this PC has.
fn stops(a: &App) -> Vec<Stop> {
    let own = facts(a).is_some_and(|f| f.gpus.iter().any(|g| g.dedicated));
    Stop::ALL.into_iter().filter(|s| parts(a).contains(&s.part()) && (*s != Stop::Vram || own)).collect()
}

fn now(a: &App, s: &SysSample) -> Then {
    let b = a.xray.board.as_ref();
    Then {
        cpu: s.cpu,
        watts: s.cpu_w,
        gpu: s.gpu,
        vram: s.vram_used,
        ram: s.mem_used,
        disk: s.read_bps + s.write_bps,
        down: a.down_bps,
        temp: s.temp_c.or(s.gpu_temp),
        plugged: b.and_then(|b| b.battery).map(|b| b.plugged),
    }
}

/// What to say when a number moved enough for the user to have done it.
fn noticed(s: Stop, old: &Then, new: &Then, degrees: &dyn Fn(f32) -> String) -> Option<String> {
    let up = |a: f32, b: f32, by: f32| b >= a + by;
    match s {
        Stop::Cpu => up(old.cpu, new.cpu, 10.0).then(|| format!("There it is: from {:.0}% to {:.0}%.", old.cpu, new.cpu)),
        Stop::Vrm => {
            let (a, b) = old.watts.zip(new.watts)?;
            up(a, b, 5.0).then(|| format!("There it is: from {a:.0} W to {b:.0} W."))
        }
        Stop::Gpu => up(old.gpu, new.gpu, 8.0).then(|| format!("There it is: from {:.0}% to {:.0}%.", old.gpu, new.gpu)),
        Stop::Vram => {
            let more = new.vram.saturating_sub(old.vram);
            (more >= 100 << 20).then(|| format!("There it is: {} more on the card.", size(more)))
        }
        Stop::Ram => {
            let more = new.ram.saturating_sub(old.ram);
            (more >= 200 << 20).then(|| format!("There it is: {} more in use.", size(more)))
        }
        Stop::Drive => up(old.disk, new.disk, 2e7).then(|| format!("There it is: {} a second.", size(new.disk as u64))),
        Stop::Net => up(old.down, new.down, 5e5).then(|| format!("There it is: {} a second came in.", size(new.down as u64))),
        Stop::Fan => {
            let (a, b) = old.temp.zip(new.temp)?;
            up(a, b, 3.0).then(|| format!("It warms up: from {} to {}.", degrees(a), degrees(b)))
        }
        Stop::Battery => match (old.plugged?, new.plugged?) {
            (true, false) => Some("Unplugged: the dots now run out of the battery.".into()),
            (false, true) => Some("Plugged in: the dots now run into the battery.".into()),
            _ => None,
        },
    }
}

/// Title, explanation, and what to try.
fn page(a: &App, s: Stop) -> (&'static str, String, &'static str) {
    let Some(f) = facts(a) else { return ("YOUR PC", "Reading what is inside…".into(), "") };
    let last = SysSample::default();
    let live = a.live.back().unwrap_or(&last);
    let b = a.xray.board.as_ref();
    match s {
        Stop::Cpu => {
            let c = &f.cpu;
            let slow = c.cores.saturating_sub(c.fast_cores);
            let cores = if c.fast_cores > 0 && slow > 0 {
                format!(
                    "It has {} and {}. The fast ones do what you wait for, the efficient ones save power.",
                    count(c.fast_cores as u64, "fast core"),
                    count(slow as u64, "efficient one")
                )
            } else {
                format!("It has {}. Each one can work on something else at the same time.", count(c.cores as u64, "core"))
            };
            let text = format!(
                "This is the {}, the part that thinks. {cores} Every square is a core, and it gets brighter the more it works.",
                short_name(&c.name)
            );
            ("YOUR PROCESSOR (CPU)", text, "Open an app, and watch the squares light up.")
        }
        Stop::Vrm => {
            let w = live.cpu_w.map_or("This PC does not show how much that is.".into(), |w| format!("Right now it needs {w:.0} watts."));
            let text = format!(
                "The processor needs a low voltage and a lot of current. These small converters make it from what the charger or battery gives. {w}"
            );
            ("THE POWER SUPPLY ON THE BOARD (VRM)", text, "Open a page with many pictures. More of these blocks light up.")
        }
        Stop::Gpu => {
            let g = f.gpus.get(a.xray.gpu);
            let name = g.map_or("graphics chip".into(), |g| short_name(&g.name));
            let kind = if g.is_some_and(|g| g.dedicated) {
                "It is a chip of its own, made for games and 3D."
            } else {
                "It is built into the processor and saves power."
            };
            let text = format!(
                "This is the {name}. It draws the picture: thousands of simple calculations at once. {kind} DECODE unpacks videos, 3D draws games and windows."
            );
            ("YOUR GRAPHICS CHIP (GPU)", text, "Play a video, and watch DECODE or 3D.")
        }
        Stop::Vram => {
            let total = f.gpus.iter().find(|g| g.dedicated).map_or(0, |g| g.vram);
            let text = format!(
                "The card has {} of memory of its own for pictures. It is much faster than the PC's memory. When it is full, games start to stutter.",
                size(total)
            );
            ("THE CARD'S OWN MEMORY (VRAM)", text, "Open a game or a 3D map in the browser, and watch it fill.")
        }
        Stop::Ram => {
            let kind =
                f.ram.modules.first().map(|m| m.kind.as_str()).filter(|k| !k.is_empty()).map_or(String::new(), |k| format!(" of {k}"));
            let text = format!(
                "Your {}{kind} memory is the desk everything lies on that is open right now. {} are in use. Windows also keeps files there that you may need again, and gives that room back at once.",
                size(f.ram.total),
                size(live.mem_used)
            );
            ("YOUR MEMORY (RAM)", text, "Open five browser tabs, and watch the coloured part grow.")
        }
        Stop::Drive => {
            let d = f.system_disk();
            let kind = match d.and_then(|d| d.ssd) {
                Some(false) => "It has turning disks, so it is slow with many small files.",
                Some(true) => "It has no moving parts, so it finds everything at once.",
                None => "Windows does not say what kind it is.",
            };
            let text = format!("Your files and programs live here, also when the power is off. {kind} {} are free.", size(a.free));
            ("YOUR DRIVE", text, "Open a program you have not used today. READ jumps up while it loads.")
        }
        Stop::Net => {
            let conns: u32 = a.apps.iter().map(|x| x.conns).sum();
            let text = format!(
                "Everything from the internet comes in here. Your programs hold {} open right now, most of them only wait.",
                count(conns as u64, "connection")
            );
            ("YOUR NETWORK", text, "Play a video in the browser. It comes in bursts, not evenly.")
        }
        Stop::Fan => {
            let hot = live
                .temp_c
                .or(live.gpu_temp)
                .map_or("This PC shows no temperature.".into(), |c| format!("It is {} in there.", a.degrees(c)));
            let text = format!(
                "Copper pipes carry the heat from the chips to thin metal fins, and the fan blows it out. The pipes are bright where they are hot. {hot} The fan in the picture turns by temperature, not by its real speed."
            );
            ("FAN AND HEAT PIPES", text, "Play a game for two minutes, then hold a hand near the vents.")
        }
        Stop::Battery => {
            let worn =
                f.battery.as_ref().filter(|b| b.design_mwh > 0 && !b.relative).map(|b| b.full_mwh as f64 * 100.0 / b.design_mwh as f64);
            let worn =
                worn.map_or(String::new(), |p| format!(" It still holds {}% of what it held when it was new.", dec(p.min(100.0), 0)));
            let pct = b.and_then(|b| b.battery).map_or(String::new(), |p| format!(" It is {}% full.", p.pct));
            let text = format!("It keeps the PC running without a plug.{pct}{worn} Heat and always being full wear it out.");
            ("YOUR BATTERY", text, "Pull out the charger for a moment. The dots change direction.")
        }
    }
}

impl App {
    pub fn start_tour(&mut self) {
        if self.stress.is_some() {
            return;
        }
        self.need_facts();
        self.go(XRAY);
        (self.xray.zoom, self.xray.paused, self.xray.hot, self.touched) = (false, None, false, false);
        self.xray.gpu = first_gpu(self);
        self.tour = Some(Tour { at: 0, then: None, seen: None });
        self.show_stop();
    }

    fn show_stop(&mut self) {
        let part = self.tour.as_ref().and_then(|t| stops(self).get(t.at).map(|s| s.part()));
        self.xray.part = part;
        self.dirty = true;
    }

    /// Ends or turns the page. Whether the key was one of the tour's.
    pub fn tour_key(&mut self, k: KeyCode) -> bool {
        let last = stops(self).len().saturating_sub(1);
        let Some(t) = self.tour.as_mut().filter(|_| self.tab == XRAY && !self.xray.zoom) else { return false };
        let to = match k {
            KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Tab if t.at < last => t.at + 1,
            KeyCode::Left | KeyCode::BackTab => t.at.saturating_sub(1),
            KeyCode::Esc | KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Tab => {
                (self.tour, self.xray.part) = (None, None);
                self.dirty = true;
                return true;
            }
            _ => return false,
        };
        *t = Tour { at: to, then: None, seen: None };
        self.show_stop();
        true
    }

    /// Compares a new reading with the one the page began with.
    pub fn tour_sample(&mut self, s: &SysSample) {
        let stop = self.tour.as_ref().and_then(|t| stops(self).get(t.at).copied());
        let new = now(self, s);
        let seen = self.tour.as_ref().and_then(|t| t.then).zip(stop).and_then(|(old, s)| noticed(s, &old, &new, &|c| self.degrees(c)));
        if let Some(t) = &mut self.tour {
            t.then.get_or_insert(new);
            t.seen = t.seen.take().or(seen);
        }
    }
}

/// The page, next to the board.
pub fn panel(ui: &mut Ui, r: Rect) {
    let (a, t) = (ui.app, ui.t());
    let Some(tour) = &a.tour else { return };
    let all = stops(a);
    let Some(s) = all.get(tour.at) else { return };
    let (title, text, task) = page(a, *s);
    let i = ui.panel(r, "EXPLAIN MY PC", &format!("{} of {}", tour.at + 1, all.len()));
    let (x, w) = (i.x + 1, i.width.saturating_sub(2));
    let mut y = i.y;
    // On a wide panel Medi stands in the corner, so the text ends before it.
    let robot = i.height >= 24 && w >= 28;
    let end = i.bottom().saturating_sub(1);
    let mut put = |ui: &mut Ui, s: &str, st| {
        for l in wrap(s, w) {
            if y < end {
                ui.text(x, y, &l, st);
                y += 1;
            }
        }
    };
    put(ui, title, bold(t.bright));
    put(ui, &text, fg(t.text));
    if i.height > 12 {
        put(ui, " ", fg(t.text));
    }
    put(ui, &format!("TRY THIS: {task}"), fg(t.amber));
    if let Some(s) = &tour.seen {
        put(ui, s, bold(t.green));
    }
    if robot && y + 7 < end {
        let (mood, say) = if tour.seen.is_some() { (Mood::Happy, "there it is") } else { (Mood::Idle, "try it") };
        ui.medi(i.right() - 17, end - 7, mood, &[say]);
    }
    let next = if tour.at + 1 < all.len() { "next" } else { "done" };
    let mut x = x;
    for (k, what, hit) in [("←→", next, Hit::Enter), ("esc", "end", Hit::Esc)] {
        let from = x;
        x = ui.key(x, i.bottom() - 1, k, t.soft) + 1;
        x = ui.text(x, i.bottom() - 1, what, fg(t.dim));
        ui.hit(Rect { x: from, y: i.bottom() - 1, width: x - from, height: 1 }, hit);
        x += 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_what_the_user_did() {
        let old = Then { cpu: 5.0, watts: Some(8.0), temp: Some(50.0), plugged: Some(true), ..Default::default() };
        let say = |s, new: Then| noticed(s, &old, &new, &|c| format!("{c:.0}°C"));
        assert_eq!(Stop::ALL.into_iter().filter_map(|s| say(s, old)).count(), 0, "nothing happened");
        let new = Then {
            cpu: 40.0,
            watts: None,
            gpu: 30.0,
            vram: 1 << 30,
            ram: 1 << 30,
            disk: 9e7,
            down: 2e6,
            temp: Some(60.0),
            plugged: Some(false),
        };
        assert_eq!(Stop::ALL.into_iter().filter(|s| say(*s, new).is_none()).collect::<Vec<_>>(), [Stop::Vrm], "no meter, no claim");
        assert_eq!(say(Stop::Cpu, new).unwrap(), "There it is: from 5% to 40%.");
    }
}
