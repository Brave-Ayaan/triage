//! What the PC draws from the wall, and what that costs.

use super::config;
use super::fmt::dec;
use super::paths::{Paths, replace_file};
use super::snapshot::SysSample;
use crate::win::{self, events, locale};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Screen, memory, drives, fans and the mainboard have no meter. These are usual values at light work.
const REST_LAPTOP: f32 = 12.0;
const REST_DESKTOP: f32 = 40.0;
/// Power supplies turn about a tenth into heat.
const SUPPLY: f32 = 0.9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Draw {
    /// The whole PC.
    pub watts: f32,
    /// Measured at the battery, which sees everything. Otherwise a part is estimated.
    pub battery: bool,
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    /// The estimated part.
    pub rest: f32,
}

/// The average over some readings. `None` when this PC measures neither its battery nor its chips.
pub fn draw<'a>(list: impl Iterator<Item = &'a SysSample>, laptop: bool) -> Option<Draw> {
    let v: Vec<&SysSample> = list.collect();
    // Plugging in changes what is measured, so only readings like the newest count.
    let battery = v.last()?.battery_w.is_some();
    let v: Vec<&SysSample> = v.into_iter().rev().take_while(|s| s.battery_w.is_some() == battery).collect();
    let mean = |f: &dyn Fn(&SysSample) -> Option<f32>| {
        let x: Vec<f32> = v.iter().filter_map(|s| f(s)).collect();
        (!x.is_empty()).then(|| x.iter().sum::<f32>() / x.len() as f32)
    };
    let (cpu, gpu) = (mean(&|s| s.cpu_w), mean(&|s| s.nvidia.as_ref()?.watts));
    if let Some(watts) = mean(&|s| s.battery_w) {
        return Some(Draw { watts, battery, cpu, gpu, rest: 0.0 });
    }
    // Without the processor the sum would say little.
    let cpu_w = cpu?;
    let parts = cpu_w + gpu.unwrap_or(0.0);
    let watts = (parts + if laptop { REST_LAPTOP } else { REST_DESKTOP }) / SUPPLY;
    Some(Draw { watts, battery, cpu, gpu, rest: watts - parts })
}

impl Draw {
    /// How the number came to be, in plain words.
    pub fn source(&self) -> String {
        if self.battery {
            return "Measured at the battery, so it is the whole PC.".into();
        }
        let gpu = if self.gpu.is_some() {
            "processor and graphics card are measured"
        } else {
            "the processor is measured, a graphics card is not"
        };
        format!("Estimate: {gpu}, {} W for everything else is a guess. A display with its own plug is not in it.", dec(self.rest as f64, 0))
    }

    /// The watts of one app: its share of the work, of the measured power.
    pub fn of(&self, app: (f32, f32), all: (f32, f32)) -> f32 {
        let part = |w: Option<f32>, a: f32, sum: f32| if sum > 0.0 { w.unwrap_or(0.0) * (a / sum).min(1.0) } else { 0.0 };
        part(self.cpu, app.0, all.0) + part(self.gpu, app.1, all.1)
    }
}

/// The price of some energy, or the energy itself while no price is set.
pub fn cost(kwh: f64, c: &config::Power) -> String {
    let (n, unit) = split(kwh, c);
    if c.price > 0.0 { locale::money(&n, &unit) } else { format!("{n} {unit}") }
}

/// Number and unit apart, for big digits.
pub fn split(kwh: f64, c: &config::Power) -> (String, String) {
    if c.price <= 0.0 {
        return (dec(kwh, if kwh < 1.0 { 2 } else { 1 }), "kWh".into());
    }
    let v = kwh * c.price;
    let sign = if c.currency == "auto" { locale::currency().0.clone() } else { c.currency.clone() };
    (
        dec(
            v,
            if v < 0.1 {
                3
            } else if v < 1000.0 {
                2
            } else {
                0
            },
        ),
        sign,
    )
}

/// "0,31" or "0.31".
pub fn parse_price(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| (0.0..=100_000.0).contains(v))
}

/// What Triage measured on one day while it was open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub seconds: f64,
    pub wh: f64,
}

/// By day number, so that a year stays a small file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Meter {
    pub days: BTreeMap<i64, Day>,
    #[serde(skip)]
    unsaved: f64,
}

const KEEP: usize = 400;

impl Meter {
    pub fn load(paths: &Paths) -> Self {
        std::fs::read_to_string(paths.energy()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Adds a reading. Longer gaps are pauses, not work.
    pub fn add(&mut self, day: i64, watts: f32, seconds: f64) {
        let s = seconds.min(10.0);
        let d = self.days.entry(day).or_default();
        (d.seconds, d.wh) = (d.seconds + s, d.wh + watts as f64 * s / 3600.0);
        self.unsaved += s;
        while self.days.len() > KEEP {
            self.days.pop_first();
        }
    }

    /// Writes at most every few minutes, and at the end with `now`.
    pub fn save(&mut self, paths: &Paths, now: bool) -> Result<(), String> {
        if self.unsaved <= 0.0 || (!now && self.unsaved < 300.0) {
            return Ok(());
        }
        self.unsaved = 0.0;
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&paths.data)
            .and_then(|_| replace_file(&paths.energy(), &text))
            .map_err(|e| format!("The power use could not be saved: {e}"))
    }

    /// (day, kWh) for every day the PC was on: the hours it was awake times the average draw. Days
    /// with less than ten minutes of readings use the average of all days.
    pub fn per_day(&self, awake: &BTreeMap<i64, i64>) -> Vec<(i64, f64)> {
        let all = self.days.values().fold(Day::default(), |a, d| Day { seconds: a.seconds + d.seconds, wh: a.wh + d.wh });
        if all.seconds < 60.0 {
            return vec![];
        }
        let watts = |d: &Day| d.wh * 3600.0 / d.seconds;
        let of = |day: &i64| self.days.get(day).filter(|d| d.seconds >= 600.0).map_or(watts(&all), watts);
        awake.iter().map(|(day, s)| (*day, of(day) * *s as f64 / 3.6e6)).collect()
    }
}

/// How many seconds the PC was awake each day, from Windows' own log of the last 60 days.
/// Reading it takes a moment.
pub fn awake() -> BTreeMap<i64, i64> {
    // Kernel-General: 12 start, 13 shutdown. Kernel-Power: 42 sleep, 107 awake again, 506 and 507 the
    // same for PCs that only turn the screen off.
    let filter = "*[System[(Provider[@Name='Microsoft-Windows-Kernel-General'] and (EventID=12 or EventID=13)) or \
                  (Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=42 or EventID=107 or EventID=506 or EventID=507))]]";
    let since = win::now() - 60 * 86_400;
    let mut v: Vec<(i64, bool)> = events::query("System", filter, 4000)
        .unwrap_or_default()
        .iter()
        .filter_map(|x| {
            let id = x.split("<EventID").nth(1)?.split('>').nth(1)?.split('<').next()?;
            Some((events::time(x)?, matches!(id, "12" | "107" | "507")))
        })
        .filter(|e| e.0 >= since)
        .collect();
    v.sort();
    spans(&v, win::now(), &locale::day_number)
}

/// Adds up the time between waking up and going to sleep. The end of a day splits a span.
fn spans(v: &[(i64, bool)], now: i64, day: &dyn Fn(i64) -> i64) -> BTreeMap<i64, i64> {
    let mut out = BTreeMap::new();
    let mut from: Option<i64> = None;
    for (at, on) in v.iter().copied().chain([(now, false)]) {
        match (from, on) {
            (None, true) => from = Some(at),
            // Two starts in a row: the power went off in between, nobody knows when.
            (Some(_), true) => from = Some(at),
            (Some(mut a), false) => {
                while a < at {
                    // An hour at a time is exact enough at midnight.
                    let b = at.min(a + 3600 - a.rem_euclid(3600));
                    *out.entry(day(a)).or_default() += b - a;
                    a = b;
                }
                from = None;
            }
            (None, false) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::snapshot::Nvidia;
    use crate::testutil::TempDir;

    fn plugged(cpu: Option<f32>, gpu: Option<f32>) -> SysSample {
        SysSample { cpu_w: cpu, nvidia: gpu.map(|w| Nvidia { watts: Some(w), ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn battery_beats_the_estimate() {
        let on = plugged(Some(20.0), Some(40.0));
        let d = draw([&on].into_iter(), false).unwrap();
        assert!((d.watts - 100.0 / 0.9).abs() < 0.01 && d.source().starts_with("Estimate"));
        let off = SysSample { battery_w: Some(25.0), ..on.clone() };
        let d = draw([&on, &off].into_iter(), true).unwrap();
        assert!(d.battery && d.watts == 25.0 && d.source().starts_with("Measured"));
        assert_eq!(draw([&plugged(None, Some(9.0))].into_iter(), true), None, "no processor meter, no guess");
        assert_eq!(draw([].into_iter(), true), None);
    }

    #[test]
    fn apps_share_the_measured_power() {
        let d = Draw { watts: 100.0, battery: false, cpu: Some(30.0), gpu: None, rest: 0.0 };
        assert_eq!(d.of((10.0, 50.0), (40.0, 50.0)), 7.5);
        assert_eq!(d.of((0.0, 0.0), (0.0, 0.0)), 0.0);
    }

    #[test]
    fn prices() {
        assert_eq!(parse_price("0,31"), Some(0.31));
        assert_eq!(parse_price(" 0.31 "), Some(0.31));
        assert!(["-1", "x", "", "nan", "inf"].iter().all(|s| parse_price(s).is_none()));
        let mut c = config::Power { price: 0.5, currency: "X".into() };
        assert_eq!(split(0.1, &c), (dec(0.05, 3), "X".into()));
        assert!(cost(10.0, &c).contains(&dec(5.0, 2)) && cost(10.0, &c).contains('X'));
        c.price = 0.0;
        assert!(cost(10.0, &c).ends_with("kWh"));
    }

    #[test]
    fn days_add_up() {
        let h = 3600;
        let day = |t: i64| t.div_euclid(24 * h);
        // On from 22:00 to 02:00, then a start whose end is unknown, then on until now.
        let v = [(22 * h, true), (26 * h, false), (30 * h, true), (40 * h, true)];
        let a = spans(&v, 41 * h, &day);
        assert_eq!(a, BTreeMap::from([(0, 2 * h), (1, 3 * h)]));
        let mut m = Meter::default();
        assert!(m.per_day(&a).is_empty());
        (0..600).for_each(|_| m.add(1, 100.0, 1.0));
        m.add(0, 100.0, 9999.0);
        assert_eq!(m.days[&0].seconds, 10.0, "a pause is not work");
        let k = m.per_day(&a);
        assert!((k[0].1 - 0.2).abs() < 1e-6 && (k[1].1 - 0.3).abs() < 1e-6);
        let t = TempDir::new();
        let p = Paths { config: t.path().into(), data: t.path().join("d") };
        m.save(&p, false).unwrap();
        assert_eq!(Meter::load(&p).days, m.days);
    }

    /// Reads only, on the real PC.
    #[test]
    fn reads_the_log() {
        assert!(awake().values().all(|s| (0..=90_000).contains(s)));
    }
}
