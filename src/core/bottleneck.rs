//! What limits the speed of a game or another program that draws: measured once a second while the
//! user plays. Only reads, and never says how many frames a change would bring.

use super::sampler::{Sample, Sampler, group};
use super::scan::Control;
use super::snapshot::{GB, MB};
use crate::checks::gpu::vram_pressure::spills;
use crate::win;
use serde::Serialize;
use std::time::{Duration, Instant};

pub const SECONDS: usize = 60;
pub const RANGE: std::ops::RangeInclusive<usize> = 30..=120;
/// With fewer seconds of real work there is no verdict.
const ENOUGH: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Nothing was drawing.
    Idle,
    /// It draws, but not on the graphics card.
    Chip,
    Gpu,
    Power,
    Heat,
    Vram,
    Cpu,
    Cap,
    /// Work without a clear limit.
    Mixed,
}

impl Verdict {
    /// In the order of the lanes on the screen.
    pub const LANES: [Verdict; 8] =
        [Verdict::Chip, Verdict::Gpu, Verdict::Power, Verdict::Heat, Verdict::Vram, Verdict::Cpu, Verdict::Cap, Verdict::Mixed];

    pub fn word(self) -> &'static str {
        match self {
            Verdict::Idle => "idle",
            Verdict::Chip => "wrong chip",
            Verdict::Gpu => "graphics",
            Verdict::Power => "power",
            Verdict::Heat => "heat",
            Verdict::Vram => "memory",
            Verdict::Cpu => "processor",
            Verdict::Cap => "frame cap",
            Verdict::Mixed => "unclear",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Verdict::Idle => "Nothing was drawing",
            Verdict::Chip => "It does not use the graphics card",
            Verdict::Gpu => "The graphics card sets the pace",
            Verdict::Power => "The graphics card is held back by its power limit",
            Verdict::Heat => "The graphics card is held back by heat",
            Verdict::Vram => "The graphics memory is full",
            Verdict::Cpu => "The processor sets the pace",
            Verdict::Cap => "Probably a frame cap or V-Sync",
            Verdict::Mixed => "No single limit",
        }
    }
    pub fn means(self) -> &'static str {
        match self {
            Verdict::Idle => "Start the game or program, press the key again, and switch to it. Triage goes on measuring behind it.",
            Verdict::Chip => "The program draws on the slower chip built into the processor, while the graphics card rests.",
            Verdict::Gpu => "Most of the time it worked at full load without being held back. That is how it should be.",
            Verdict::Power => "It worked at full load and reached the power it is allowed to use. On laptops that is normal in games.",
            Verdict::Heat => "It lowered its speed to stay cool enough. With better cooling it would run faster.",
            Verdict::Vram => "What does not fit goes to the PC's slower memory. That often causes stutter.",
            Verdict::Cpu => "The graphics card waited, while one core or the whole processor worked at its limit.",
            Verdict::Cap => {
                "Card and processor had time to spare and worked at a steady pace. This is an estimate. If the picture is smooth, all is well."
            }
            Verdict::Mixed => {
                "The limit changed, or neither card nor processor was at its limit. Loading, menus and the network look like this."
            }
        }
    }
    pub fn helps(self) -> &'static [&'static str] {
        match self {
            Verdict::Idle => &[],
            Verdict::Chip => &[
                "Look at \"App graphics preference\" in the Doctor: it can send the program to the card.",
                "On some laptops a display plugged into the card's own port is faster too.",
            ],
            Verdict::Gpu => &["Lower the resolution, shadows or ray tracing.", "Turn on DLSS, FSR or XeSS if the game has it."],
            Verdict::Power => &[
                "Laptop: plug in the original charger and choose the maker's fast mode.",
                "Lower a graphics setting: less work needs less power.",
            ],
            Verdict::Heat => {
                &["Free the air vents, clean the fans, and raise the back of a laptop.", "Choose the maker's cooling or performance mode."]
            }
            Verdict::Vram => {
                &["Lower the texture quality first, then the resolution.", "Close browsers and other programs that use the card."]
            }
            Verdict::Cpu => &[
                "Close programs that work in the background.",
                "Lower view distance, crowds or physics. A lower resolution does not help here.",
            ],
            Verdict::Cap => &[
                "For more frames, turn off V-Sync or the frame limit in the game.",
                "Check that the display runs at its highest refresh rate.",
            ],
            Verdict::Mixed => &["Measure again during a scene that feels slow, not in a menu."],
        }
    }
}

/// One second.
#[derive(Clone, Debug, Serialize)]
pub struct Moment {
    pub verdict: Verdict,
    /// Percent of the graphics card, and of the whole processor.
    pub card: f32,
    pub cpu: f32,
    /// The busiest core: percent, and its number. Of the program that draws when Windows says so.
    pub core: (f32, usize),
    /// Megahertz of the card now, and at most.
    pub clock: Option<(f32, f32)>,
    pub temp: Option<f32>,
    /// Graphics memory in use, and borrowed from the PC.
    pub vram: (u64, u64),
    /// NVIDIA's reasons for not running faster.
    pub reasons: Option<u64>,
    /// Percent of the power the card may use.
    pub power: Option<f32>,
    /// The program that draws most.
    pub app: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Session {
    pub seconds: usize,
    /// Memory of the graphics card.
    pub vram: u64,
    pub moments: Vec<Moment>,
    pub finished: bool,
}

/// See `throttle_reasons`: slowed by heat, and limited by power.
pub const HEAT: u64 = 0x20 | 0x40;
pub const POWER: u64 = 0x04 | 0x80;

impl Session {
    pub fn add(&mut self, s: &Sample) {
        let apps = group(&s.procs);
        // The desktop itself draws whatever the others show.
        let draws = apps.iter().filter(|a| a.gpu_3d >= 1.0 && !a.path.to_lowercase().ends_with(r"\dwm.exe"));
        let app = draws.max_by(|a, b| a.gpu_3d.total_cmp(&b.gpu_3d));
        // One thread cannot use more than one core, so the busiest thread is what can be at its limit.
        let own = app.and_then(|a| a.thread());
        let elsewhere = app.is_some_and(|a| a.gpu_3d >= 10.0 && a.chip() != s.card);
        let mut m = Moment {
            verdict: Verdict::Idle,
            card: s.sys.card_3d,
            cpu: s.sys.cpu,
            core: own.map_or((s.sys.top_core.0, s.sys.top_core.1 as usize), |c| (c.1.min(100.0), c.0)),
            clock: s.sys.gpu_clock,
            temp: s.sys.gpu_temp,
            vram: (s.sys.vram_used, s.sys.vram_shared),
            reasons: s.sys.nvidia.as_ref().and_then(|n| n.reasons),
            power: s.sys.gpu_power,
            app: app.map(|a| a.name.clone()),
        };
        m.verdict = if elsewhere && self.vram >= GB && m.card < 50.0 { Verdict::Chip } else { self.judge(&m) };
        self.moments.push(m);
    }

    fn judge(&self, m: &Moment) -> Verdict {
        if m.card < 10.0 {
            // Some programs draw with the processor alone.
            return if m.cpu >= 90.0 { Verdict::Cpu } else { Verdict::Idle };
        }
        if spills(m.vram.0, m.vram.1, self.vram) {
            return Verdict::Vram;
        }
        let full = m.card >= 90.0;
        // Other makers give no reasons. A hot card that got slower than before counts as held back.
        let peak = self.moments.iter().filter_map(|x| x.clock).map(|c| c.0).fold(0.0, f32::max);
        let hot = match m.reasons {
            Some(r) => r & HEAT != 0 && m.card >= 50.0,
            None => full && m.temp.is_some_and(|t| t >= 80.0) && m.clock.is_some_and(|c| c.0 < peak * 0.8),
        };
        if hot {
            return Verdict::Heat;
        }
        if full {
            let power = m.reasons.map_or(m.power.is_some_and(|p| p >= 97.0), |r| r & POWER != 0);
            return if power { Verdict::Power } else { Verdict::Gpu };
        }
        if m.core.0 >= 85.0 || m.cpu >= 90.0 {
            return Verdict::Cpu;
        }
        // A cap shows as an even load with a card that does not need its full speed.
        let last: Vec<f32> = self.moments.iter().rev().take(4).map(|x| x.card).chain([m.card]).collect();
        let (low, high) = last.iter().fold((f32::MAX, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        let relaxed = m.clock.is_some_and(|c| c.0 < c.1 * 0.9);
        if last.len() == 5 && high - low <= 12.0 && relaxed { Verdict::Cap } else { Verdict::Mixed }
    }

    fn active(&self) -> impl Iterator<Item = &Moment> {
        self.moments.iter().filter(|m| m.verdict != Verdict::Idle)
    }

    /// The limit that was there most of the time, and its share of the seconds with work.
    pub fn answer(&self) -> (Verdict, f32) {
        let n = self.active().count();
        if n < ENOUGH {
            return (Verdict::Idle, 0.0);
        }
        let share = |v| self.active().filter(|m| m.verdict == v).count() as f32 / n as f32;
        let best = Verdict::LANES.map(|v| (v, share(v))).into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Verdict::Mixed, 0.0));
        if best.1 < 0.5 { (Verdict::Mixed, best.1) } else { best }
    }

    /// The program that drew most of the time.
    pub fn app(&self) -> Option<&str> {
        let mut names: Vec<&str> = self.active().filter_map(|m| m.app.as_deref()).collect();
        names.sort_unstable();
        names.chunk_by(|a, b| a == b).max_by_key(|c| c.len()).map(|c| c[0])
    }

    /// The numbers behind the answer, over the seconds with work.
    pub fn evidence(&self) -> Vec<(&'static str, String)> {
        let on: Vec<&Moment> = self.active().collect();
        let mut v = Vec::new();
        if on.is_empty() {
            return v;
        }
        let avg = |f: &dyn Fn(&Moment) -> Option<f32>| {
            let x: Vec<f32> = on.iter().filter_map(|m| f(m)).collect();
            (!x.is_empty()).then(|| x.iter().sum::<f32>() / x.len() as f32)
        };
        let na = || "n/a".to_string();
        let pct = |x: Option<f32>| x.map_or(na(), |x| format!("{x:.0}%"));
        v.push(("program", self.app().map_or(na(), Into::into)));
        v.push(("graphics card", format!("{} on average", pct(avg(&|m| Some(m.card))))));
        let top = on.iter().max_by(|a, b| a.core.0.total_cmp(&b.core.0)).map_or(0, |m| m.core.1);
        v.push(("busiest thread", format!("{} on average, its thread prefers core {top}", pct(avg(&|m| Some(m.core.0))))));
        v.push(("whole processor", format!("{} on average", pct(avg(&|m| Some(m.cpu))))));
        let most = on.iter().filter_map(|m| m.clock).map(|c| c.1).fold(0.0, f32::max);
        v.push(("card clock", avg(&|m| Some(m.clock?.0)).map_or(na(), |c| format!("{c:.0} of {most:.0} MHz"))));
        let hot = on.iter().filter_map(|m| m.temp).reduce(f32::max);
        v.push(("card temperature", hot.map_or(na(), |t| format!("{t:.0} \u{b0}C at most"))));
        let gb = |b: u64| format!("{:.1}", b as f64 / GB as f64);
        let (used, shared) = on.iter().fold((0, 0), |a, m| (a.0.max(m.vram.0), a.1.max(m.vram.1)));
        let more = if shared >= 100 * MB { format!(", {} borrowed", gb(shared)) } else { String::new() };
        let own = if self.vram >= GB { format!("{} of {} GB{more}", gb(used), gb(self.vram)) } else { "uses the PC's memory".into() };
        v.push(("graphics memory", own));
        let share = |bits| on.iter().filter(|m| m.reasons.is_some_and(|r| r & bits != 0)).count() * 100 / on.len();
        let held = if on.iter().any(|m| m.reasons.is_some()) {
            format!("heat {}%, power {}% of the time", share(HEAT), share(POWER))
        } else {
            "n/a, only NVIDIA drivers say".into()
        };
        v.push(("held back by", held));
        // shortcut: no frame times. They need an ETW session with administrator rights; add one to the
        // helper when the verdict alone is not enough.
        v.push(("frame times", "not measured, they need administrator rights".into()));
        v
    }
}

/// Measures until the time is over or the user stops it, and hands out the session every second.
pub fn run(seconds: usize, ctl: &Control, emit: &mut dyn FnMut(&Session)) -> Session {
    let mut s = Session { seconds, ..Default::default() };
    let gpus = win::gpu::list();
    s.vram = gpus.iter().find(|g| g.dedicated).map_or(0, |g| g.vram);
    // With the driver's own reasons for a limit.
    let mut sampler = Sampler::new(true);
    sampler.sample(true);
    let mut next = Instant::now() + Duration::from_secs(1);
    while s.moments.len() < seconds {
        while Instant::now() < next && !ctl.cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let paused = ctl.pause.load(std::sync::atomic::Ordering::Relaxed);
        if ctl.cancelled() || !ctl.go() {
            break;
        }
        next = Instant::now() + Duration::from_secs(1);
        let x = sampler.sample(true);
        // The first reading after a break is an average of the whole break.
        if !paused {
            s.add(&x);
            emit(&s);
        }
    }
    s.finished = true;
    s
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::core::sampler::ProcRow;
    use crate::core::snapshot::{Nvidia, SysSample};

    pub fn second(card: f32, core: f32, reasons: Option<u64>) -> Sample {
        let game =
            ProcRow { app: "Game".into(), path: r"D:\Game\game.exe".into(), gpu_3d: card, thread: Some((4, core)), ..Default::default() };
        let desktop = ProcRow { app: "Desktop".into(), path: r"C:\Windows\System32\dwm.exe".into(), gpu_3d: 99.0, ..Default::default() };
        Sample {
            sys: SysSample {
                card,
                card_3d: card,
                cpu: 30.0,
                gpu_temp: Some(70.0),
                gpu_power: Some(60.0),
                gpu_clock: Some((if card >= 90.0 { 2400.0 } else { 1200.0 }, 2500.0)),
                vram_used: 5 * GB,
                nvidia: reasons.map(|r| Nvidia { reasons: Some(r), ..Default::default() }),
                ..Default::default()
            },
            procs: vec![desktop, game],
            ..Default::default()
        }
    }

    fn session(n: usize, f: impl Fn(usize) -> Sample) -> Session {
        let mut s = Session { seconds: 60, vram: 8 * GB, ..Default::default() };
        (0..n).for_each(|i| s.add(&f(i)));
        s
    }

    #[test]
    fn every_limit_is_recognised() {
        let of = |f: &dyn Fn(usize) -> Sample| session(30, f).answer().0;
        assert_eq!(of(&|_| second(98.0, 40.0, Some(0))), Verdict::Gpu);
        assert_eq!(of(&|_| second(98.0, 40.0, None)), Verdict::Gpu);
        assert_eq!(of(&|_| second(98.0, 40.0, Some(0x04))), Verdict::Power);
        assert_eq!(of(&|_| second(80.0, 40.0, Some(0x24))), Verdict::Heat, "heat comes before power");
        assert_eq!(of(&|_| second(60.0, 97.0, Some(0))), Verdict::Cpu);
        assert_eq!(of(&|_| second(50.0, 40.0, Some(0))), Verdict::Cap);
        assert_eq!(of(&|i| second(if i % 2 == 0 { 20.0 } else { 70.0 }, 40.0, Some(0))), Verdict::Mixed, "not steady");
        assert_eq!(of(&|_| second(3.0, 97.0, Some(0))), Verdict::Idle, "nobody draws");
        let on_the_other_chip = |_| {
            let mut s = second(60.0, 40.0, Some(0));
            (s.sys.card, s.sys.card_3d, s.card) = (0.0, 0.0, 7);
            s
        };
        assert_eq!(of(&on_the_other_chip), Verdict::Chip);
        let video = |_| {
            let mut s = second(0.0, 40.0, Some(0));
            s.sys.card = 95.0;
            s
        };
        assert_eq!(of(&video), Verdict::Idle, "playing video is not drawing");
        assert_eq!(
            of(&|_| {
                let mut s = second(98.0, 40.0, Some(0x04));
                (s.sys.vram_used, s.sys.vram_shared) = (8 * GB - 100 * MB, 2 * GB);
                s
            }),
            Verdict::Vram
        );
        // Without NVIDIA's reasons: at its power limit, and slower than before while hot.
        assert_eq!(
            of(&|_| {
                let mut s = second(98.0, 40.0, None);
                s.sys.gpu_power = Some(99.0);
                s
            }),
            Verdict::Power
        );
        assert_eq!(
            of(&|i| {
                let mut s = second(98.0, 40.0, None);
                if i > 5 {
                    (s.sys.gpu_temp, s.sys.gpu_clock) = (Some(88.0), Some((1500.0, 2500.0)));
                }
                s
            }),
            Verdict::Heat
        );
    }

    #[test]
    fn the_answer_needs_a_majority_and_ignores_idle_seconds() {
        let s = session(40, |i| if i < 30 { second(2.0, 5.0, Some(0)) } else { second(98.0, 40.0, Some(0)) });
        assert_eq!(s.answer(), (Verdict::Gpu, 1.0));
        assert_eq!(s.app(), Some("Game"), "not the desktop, which always draws");
        let s = session(30, |i| second(98.0, 40.0, Some([0, 0x04, 0x20][i % 3])));
        assert_eq!(s.answer().0, Verdict::Mixed);
        assert!(s.evidence().iter().any(|e| e.1.contains("heat 33%, power 33%")), "{:?}", s.evidence());
        assert_eq!(session(4, |_| second(98.0, 40.0, Some(0))).answer().0, Verdict::Idle, "too short");
    }
}
