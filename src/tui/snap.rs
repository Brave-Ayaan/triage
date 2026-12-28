//! Screens drawn with a made-up PC and compared with the files in `docs/screens`.
//! After a wanted change, run the tests with `TRIAGE_UPDATE=1` and look at the difference.

use super::app::*;
use super::keys::Action;
use super::modal::{Confirm, Modal, Preview, Then, What};
use super::*;
use crate::cleaner::{self, Found, Item};
use crate::core::bench::{Bench, Part};
use crate::core::changes::{self, Log};
use crate::core::diskmap::{Folder, KINDS, Kind, Map};
use crate::core::fix::Outcome;
use crate::core::model::{Area, Finding, Severity};
use crate::core::paths::append_line;
use crate::core::sample::{self, NOW};
use crate::core::sampler::{Board, Power, ProcRow, Sample};
use crate::core::scan::{Control, Scan, ScanLine};
use crate::core::settings::{Setting, Value};
use crate::core::snapshot::{GB, MB, SysSample};
use crate::testutil::{TempDir, public_checks};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::style::Modifier;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;
const START: u64 = 100_000;
/// The smallest, the size a new Windows Terminal window has, the size of the design, and a big one.
const SIZES: [(u16, u16); 4] = [(80, 24), (120, 30), (120, 36), (200, 50)];

fn procs() -> Vec<ProcRow> {
    let list: [(&str, u32, f32, f32, f32, f32); 11] = [
        ("Browser", 26, 11.6, 5.3, 3.0, 1.1),
        ("Code Editor", 4, 1.2, 1.1, 0.0, 0.2),
        ("Chat", 7, 0.8, 0.9, 1.0, 0.0),
        ("Terminal", 3, 0.3, 0.4, 0.0, 0.0),
        ("Microsoft Defender", 1, 2.9, 0.33, 0.0, 3.4),
        ("Desktop Window Manager", 1, 1.7, 0.3, 4.0, 0.0),
        ("Windows Explorer", 2, 0.4, 0.2, 0.0, 0.0),
        ("Cloud Drive", 1, 0.0, 0.12, 0.0, 0.0),
        ("Search Indexer", 2, 0.2, 0.1, 0.0, 0.8),
        ("Music", 5, 0.1, 0.09, 0.0, 0.0),
        ("Memory compression", 1, 0.0, 1.2, 0.0, 0.0),
    ];
    let mut out = Vec::new();
    let mut pid = 100;
    for (app, n, cpu, gb, gpu, disk) in list {
        for i in 0..n {
            pid += 4;
            // The first processes of an app take the most.
            let part =
                if n == 1 { 1.0 } else { [0.4, 0.2, 0.15].get(i as usize).copied().unwrap_or(0.25 / n.saturating_sub(3).max(1) as f32) };
            let title = (app == "Browser" && i < 2)
                .then(|| ["Weather – Browser", "A long video about old computers – Browser"][i as usize].to_string());
            out.push(ProcRow {
                pid,
                parent: 0,
                created: 1,
                app: app.into(),
                exe: if app == "Memory compression" {
                    "Memory Compression".into()
                } else {
                    format!("{}.exe", app.to_lowercase().replace(' ', ""))
                },
                path: if pid > 270 { String::new() } else { format!(r"C:\Apps\{app}\app.exe") },
                cpu: cpu * part,
                mem: (gb * part * GB as f32) as u64,
                gpu: gpu * part,
                gpu_3d: 0.0,
                gpu_luid: sample::typical().gpus[0].luid,
                engine: if app == "Browser" { "VideoDecode" } else { "3D" }.into(),
                disk_bps: disk * part * 1e6,
                write_bps: if app == "Browser" { disk * part * 1e6 } else { 0.0 },
                net_bps: if app == "Browser" { 1.2e6 * part } else { 0.0 },
                conns: matches!(app, "Browser" | "Chat" | "Cloud Drive") as u32 * 2,
                vram: ((gpu * part * 1.2e8) as u64, 0),
                spill: 0,
                cores: if cpu * part >= 0.2 { vec![(pid as usize / 4 % 22, cpu * part * 22.0)] } else { vec![] },
                thread: None,
                eco: false,
                title,
            });
        }
    }
    out
}

fn reading(i: i32, ram: f32) -> SysSample {
    let wave = [12.0, 14.0, 22.0, 30.0, 24.0, 18.0, 16.0, 15.0, 44.0, 52.0, 23.0f32];
    SysSample {
        cpu: wave[i as usize % 11],
        gpu: 8.0,
        disk: if i % 17 > 14 { 24.0 } else { 3.0 },
        net: 2.0,
        mhz: 4800.0,
        read_bps: 12e6,
        write_bps: 4e6,
        mem_used: (ram * GB as f32) as u64,
        compressed: GB * 12 / 10,
        commit: 41 * GB,
        temp_c: Some(61.0),
        gpu_temp: Some(47.0),
        gpu_power: Some(18.0),
        vram_used: 2 * GB,
        cpu_w: Some(38.0),
        nvidia: Some(crate::core::snapshot::Nvidia { watts: Some(21.0), temp_c: 47, ..Default::default() }),
        ..Default::default()
    }
}

/// Chip 1 of the made-up PC is its graphics card.
fn board() -> Board {
    let kinds = [("3D", 21.0), ("VideoDecode", 38.0), ("VideoEncode", 0.0), ("Copy", 4.0), ("Compute", 2.0)];
    let luid = sample::typical().gpus[0].luid;
    Board {
        limits: vec![100.0; 22],
        flags: vec![0; 22],
        mhz: vec![4800.0; 22],
        cpu_w: Some(38.0),
        rails: [("RAPL_Package0_PKG", 38.0), ("RAPL_Package0_PP0", 29.0), ("_Total", 67.0)].map(|r| (r.0.to_string(), r.1)).into(),
        free: Some(2 * GB),
        cache: Some(7 * GB),
        engines: kinds.map(|(n, v)| (luid, n.to_string(), v)).into(),
        vram: vec![(luid, 2 * GB, GB / 5)],
        spill: Default::default(),
        fan_rpm: None,
        zone: (false, false),
        battery: Some(Power { pct: 87, plugged: true, rate_mw: Some(41_000) }),
        drive_c: Some(63.0),
        battery_c: None,
    }
}

fn found() -> Vec<Found> {
    let sizes = [
        ("temp_files", 1800),
        ("delivery_optimization", 1200),
        ("thumbnail_cache", 600),
        ("crash_dumps", 500),
        ("component_store", 2300),
        ("chromium_cache", 2100),
        ("chat_apps", 900),
        ("steam_shaders", 400),
        ("node_modules", 6400),
        ("rust_target", 18200),
        ("cargo_cache", 2700),
        ("python_venv", 1100),
        ("installers", 2000),
        ("archives", 1200),
    ];
    sizes
        .into_iter()
        .map(|(id, mb)| {
            let n = if mb > 6000 { 3 } else { 1 };
            let item = |i: u64| Item {
                path: PathBuf::from(format!(r"C:\Demo\{id}\{i}")),
                within: PathBuf::from(r"C:\Demo"),
                label: format!(r"Projects\demo-{i}"),
                bytes: mb * MB / n,
                files: 300 + i * 11,
                touched: NOW - (40 + i as i64 * 9) * DAY,
                twin: None,
            };
            Found { rule: cleaner::rule(id).expect(id).info().id, items: (0..n).map(item).collect(), locked: false }
        })
        .collect()
}

fn bench(days: i64, k: f64) -> Bench {
    let v = [1070.0, 15600.0, 71.0, 112.0, 6400.0, 5100.0, 82.0, 210.0, 1820.0];
    let gain = [1.009, 1.014, 1.175, 1.0 / 1.125, 1.003, 1.004, 1.011, 1.008, 1.002f64];
    let parts = Part::ALL.into_iter().zip(v).zip(gain).map(|((p, v), g)| (p, v * g.powf(k))).collect();
    Bench {
        time: NOW - days * DAY,
        parts,
        on_ac: true,
        plan: "x".into(),
        mode: "Balanced".into(),
        temp_c: Some(46.0),
        gpu_way: crate::core::bench::GPU_WAY,
        heat: None,
        boot: 0,
        skipped: vec![],
    }
}

/// A made-up drive of 1 TB.
fn disk() -> Map {
    let leaf = |name: &str, k: Kind, gb: u64| {
        let mut by = [0; KINDS];
        by[k as usize] = gb * GB;
        Folder { name: name.into(), by, kids: vec![] }
    };
    let dir = |name: &str, kids: Vec<Folder>| {
        let mut by = [0; KINDS];
        kids.iter().for_each(|k| k.by.iter().enumerate().for_each(|(i, b)| by[i] += b));
        Folder { name: name.into(), by, kids }
    };
    let games =
        dir("Steam", vec![leaf("Star Farm", Kind::Games, 180), leaf("Old Roads", Kind::Games, 122), leaf("Tiny Kart", Kind::Games, 60)]);
    let home = dir(
        "me",
        vec![
            leaf("Documents", Kind::Documents, 31),
            leaf("Projects", Kind::Dev, 74),
            leaf("Pictures", Kind::Photos, 58),
            leaf("Downloads", Kind::Downloads, 22),
            leaf("Work", Kind::Productivity, 17),
            dir("AppData", vec![leaf("Browser", Kind::Browsers, 9), leaf("Chat", Kind::Chat, 4), leaf("Tools", Kind::Apps, 12)]),
        ],
    );
    let root = dir("", vec![games, dir("Users", vec![home]), leaf("Windows", Kind::Windows, 34), leaf("Program Files", Kind::Apps, 21)]);
    Map { taken: NOW - 3 * 3600, total: 1000 * GB, free: 287 * GB, root, locked: 0 }
}

/// The app on a made-up PC, with a finished scan.
fn app(t: &TempDir) -> App {
    let paths = Paths { config: t.path().join("config"), data: t.path().join("data") };
    let mut cfg = config::Config::default();
    cfg.look.clock = "12".into();
    cfg.checks = public_checks().checks;
    let mut s = Scan { quick: false, snapshot: sample::typical(), findings: vec![] };
    s.snapshot.pc.name = "EXAMPLE-PC".into();
    s.snapshot.ram.used = (22.7 * GB as f32) as u64;
    s.snapshot.taken = NOW - 300;
    s.recheck(&cfg);
    s.save(&paths).unwrap();
    for (d, health, boot, free, tax) in [
        (60, 69, 13.4, 210, None),
        (45, 69, 13.9, 205, Some(6.1)),
        (30, 77, 13.0, 260, Some(5.4)),
        (20, 79, 12.1, 280, Some(3.0)),
        (9, 79, 11.4, 276, Some(3.3)),
        (0, 84, 11.1, 287, Some(2.8)),
    ] {
        let l =
            ScanLine { time: NOW - d * DAY - 300, quick: false, health, problems: 0, to_fix: 2, boot_s: Some(boot), free: free * GB, tax };
        append_line(&paths.scans(), &l).unwrap();
    }
    for (d, k) in [(80, -0.4), (60, -0.2), (41, -0.3), (30, 0.0), (22, -0.1), (12, 0.1), (3, 0.0), (0, 1.0)] {
        append_line(&paths.benches(), &bench(d, k)).unwrap();
    }
    let mut a = App::new(paths, cfg, None);
    let change = changes::Kind::Setting {
        label: "Power mode (plugged in)".into(),
        setting: Setting::ModeOn { ac: true },
        old: Value::Absent,
        new: Value::Dword(1),
        old_text: "Best power efficiency".into(),
        new_text: "Balanced".into(),
    };
    a.log.add(NOW - DAY, "power_mode", change).unwrap();
    let files =
        changes::Kind::Files { label: "Temporary files".into(), batch: "1-1-0".into(), count: 2914, bytes: 1800 * MB, elevated: false };
    a.log.add(NOW - DAY / 2, "clean", files).unwrap();
    a.clock = NOW;
    a.now = START;
    a.depth = Depth::True;
    a.nerd = false;
    for i in 0..60 {
        let cores = (0..22).map(|c| ((c * 37 + i as usize * 7) % 60) as f32).collect();
        a.sample(Sample {
            card: 0,
            focus: 0,
            sys: SysSample { net_bps: (i % 7) as f32 * 4e5, ..reading(i, 22.4 + (i % 9) as f32 / 30.0) },
            cores,
            down_bps: 1.1e6,
            up_bps: 1e5,
            free: 287 * GB,
            uptime_s: 3 * 86_400 + 5 * 3600,
            procs: procs(),
            board: Some(board()),
        });
    }
    a.cfg.power = config::Power { price: 0.31, currency: "$".into() };
    let today = crate::win::locale::day_number(NOW);
    for d in 0..14 {
        a.awake.insert(today - d, 3600 * (6 + d * 5 % 7));
        a.meter.days.insert(today - d, crate::core::energy::Day { seconds: 3600.0, wh: 70.0 + (d * 11 % 40) as f64 });
    }
    a.set_found(found());
    a.maps.insert('C', disk());
    a.poke = START;
    a
}

/// Lets every animation finish.
fn settle(a: &mut App) {
    a.tick();
    a.now += 2_500;
    a.tab_at = 0;
    a.tick();
}

fn draw(a: &App, (w, h): (u16, u16)) -> Buffer {
    let mut b = Buffer::empty(Rect::new(0, 0, w, h));
    frame(a, &mut b);
    b
}

fn text(b: &Buffer) -> String {
    let mut out = String::new();
    for row in b.content.chunks(b.area.width as usize) {
        let line: String = row.iter().map(|c| c.symbol()).collect();
        out += line.trim_end();
        out.push('\n');
    }
    out
}

fn hex(c: Color) -> Option<String> {
    let Color::Rgb(r, g, b) = c else { return None };
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

/// The screen as a picture: 10 x 20 units per cell, block characters as exact shapes.
fn svg(b: &Buffer) -> String {
    let (w, h) = (b.area.width as usize, b.area.height as usize);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" font-family=\"JetBrainsMono Nerd Font Mono, JetBrains Mono, Cascadia Mono, Consolas, monospace\" font-size=\"16.6\" xml:space=\"preserve\">\n",
        w * 10,
        h * 20
    );
    let mut dots: Vec<(usize, usize, usize)> = Vec::new();
    let mut rects: Vec<(usize, usize, usize, usize, String)> = Vec::new();
    let mut add = |x: usize, y: usize, h: usize, c: Color| {
        let Some(c) = hex(c) else { return };
        match rects.last_mut() {
            Some(l) if l.0 + l.2 == x && l.1 == y && l.3 == h && l.4 == c => l.2 += 10,
            _ => rects.push((x, y, 10, h, c)),
        }
    };
    for y in 0..h {
        (0..w).for_each(|x| add(x * 10, y * 20, 20, b[(x as u16, y as u16)].bg));
        for x in 0..w {
            let c = &b[(x as u16, y as u16)];
            match c.symbol() {
                "█" => add(x * 10, y * 20, 20, c.fg),
                "▀" => add(x * 10, y * 20, 10, c.fg),
                "▄" => add(x * 10, y * 20 + 10, 10, c.fg),
                _ => {}
            }
        }
    }
    // The dither characters as dot patterns, so they look the same in every font.
    let mut shades: Vec<(u8, String)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let c = &b[(x as u16, y as u16)];
            let (Some(k), Some(ink)) = (["░", "▒", "▓"].iter().position(|k| *k == c.symbol()), hex(c.fg)) else { continue };
            let id = shades.iter().position(|d| *d == (k as u8, ink.clone())).unwrap_or_else(|| {
                shades.push((k as u8, ink.clone()));
                shades.len() - 1
            });
            dots.push((x * 10, y * 20, id));
        }
    }
    for (i, (k, ink)) in shades.iter().enumerate() {
        let d = ["M0 0h2v2h-2z", "M0 0h2v2h-2zM2 2h2v2h-2z", "M0 0h4v2h-4zM2 2h2v2h-2z"][*k as usize];
        let _ = writeln!(
            s,
            "<pattern id=\"d{i}\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><path fill=\"{ink}\" shape-rendering=\"crispEdges\" d=\"{d}\"/></pattern>"
        );
    }
    for (x, y, w, h, c) in rects {
        let _ = writeln!(s, "<path fill=\"{c}\" shape-rendering=\"crispEdges\" d=\"M{x} {y}h{w}v{h}h-{w}z\"/>");
    }
    let mut i = 0;
    while i < dots.len() {
        let (x, y, id) = dots[i];
        let n = dots[i..].iter().zip(0..).take_while(|(d, k)| **d == (x + k * 10, y, id)).count();
        let _ = writeln!(s, "<path fill=\"url(#d{id})\" d=\"M{x} {y}h{0}v20h-{0}z\"/>", n * 10);
        i += n;
    }
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let c = &b[(x as u16, y as u16)];
            if matches!(c.symbol(), " " | "█" | "▀" | "▄" | "░" | "▒" | "▓") {
                x += 1;
                continue;
            }
            let from = x;
            let mut run = String::new();
            while x < w {
                let d = &b[(x as u16, y as u16)];
                if d.fg != c.fg || d.modifier != c.modifier || matches!(d.symbol(), " " | "█" | "▀" | "▄" | "░" | "▒" | "▓") {
                    break;
                }
                run += d.symbol();
                x += 1;
            }
            let run = run.replace('&', "&amp;").replace('<', "&lt;");
            let bold = if c.modifier.contains(Modifier::BOLD) { " font-weight=\"bold\"" } else { "" };
            let _ = writeln!(
                s,
                "<text x=\"{}\" y=\"{}\" fill=\"{}\" textLength=\"{}\"{bold}>{run}</text>",
                from * 10,
                y * 20 + 15,
                hex(c.fg).unwrap_or_default(),
                (x - from) * 10
            );
        }
    }
    s + "</svg>\n"
}

fn compare(file: &str, new: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("screens").join(file);
    if std::env::var("TRIAGE_UPDATE").is_ok() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, new).unwrap();
        return;
    }
    let old = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    if let Some((i, (a, b))) = old.lines().zip(new.lines()).enumerate().find(|(_, (a, b))| a != b) {
        panic!("{file} differs in line {}:\n old {a}\n new {b}\nIf that is wanted, run the tests with TRIAGE_UPDATE=1.", i + 1);
    }
    assert_eq!(old.lines().count(), new.lines().count(), "{file} differs in length");
}

/// Text at every size, and a picture at the size of the design.
fn check(name: &str, a: &App) {
    for size in SIZES {
        let b = draw(a, size);
        compare(&format!("{name}-{}x{}.txt", size.0, size.1), &text(&b));
        if size == (120, 36) {
            compare(&format!("{name}.svg"), &svg(&b));
        }
    }
}

fn press(a: &mut App, keys: &str) {
    for c in keys.chars() {
        let code = match c {
            '\n' => KeyCode::Enter,
            '\x1b' => KeyCode::Esc,
            '↓' => KeyCode::Down,
            '↑' => KeyCode::Up,
            '→' => KeyCode::Right,
            '←' => KeyCode::Left,
            '⇥' => KeyCode::Tab,
            c => KeyCode::Char(c),
        };
        a.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

#[test]
fn xray() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2");
    settle(&mut a);
    assert_eq!((a.tab, a.message.text.contains("CPU at 61")), (XRAY, true), "{}", a.message.text);
    check("xray", &a);
    // Too small for the board: the same parts as a list, and a hint.
    let small = text(&draw(&a, (109, 40)));
    assert!(small.contains("for the board view") && !small.contains("FINS"));
    assert!(text(&draw(&a, (110, 32))).contains("FINS"));
    // A selected app lights the parts it uses, and the picture settles.
    press(&mut a, "↓");
    a.now += 400;
    let accent = a.theme.accent;
    let lit = |a: &App| draw(a, (120, 36)).content.iter().filter(|c| c.fg == accent && matches!(c.symbol(), "┌" | "┐")).count();
    a.sel[XRAY] = a.xray.order.iter().position(|n| n == "Browser").unwrap();
    assert!(lit(&a) >= 6, "{}", lit(&a));
    a.touched = false;
    assert_eq!(lit(&a), 0);
    // Tab walks over the parts, enter zooms each one, esc goes back.
    press(&mut a, "⇥");
    for p in super::screens::xray::parts(&a) {
        assert_eq!(a.xray.part, Some(p));
        press(&mut a, "\n");
        settle(&mut a);
        check(&format!("xray-{p:?}").to_lowercase(), &a);
        press(&mut a, "\x1b⇥");
        assert!(!a.xray.zoom);
    }
    // k asks before it ends an app, and changes nothing else.
    press(&mut a, "k");
    assert!(matches!(&a.modal, Some(Modal::Confirm(c)) if matches!(c.then, Then::EndApp(..))), "{}", a.message.text);
    press(&mut a, "\x1b");
}

/// The laptop as a model, from two sides, and what its keys and the mouse do.
#[test]
fn xray_3d() {
    use super::screens::xray::Part::{Cpu, Fan};
    let t = TempDir::new();
    let mut a = app(&t);
    let size = (120, 36);
    press(&mut a, "2");
    settle(&mut a);
    let flat = draw(&a, size);
    assert!(text(&flat).contains("x  3D"), "the footer names the key");
    press(&mut a, "x");
    settle(&mut a);
    assert_eq!(a.tab, XRAY);
    check("xray-3d", &a);
    let home = draw(&a, size);
    press(&mut a, "→→→→↑");
    a.now += 1000;
    check("xray-3d-side", &a);
    // As far as the keys go, everything still draws, also from behind and from close up.
    for keys in ["↓↓↓↓↓↓↓↓↓↓", "↑↑↑↑↑↑↑↑↑↑↑↑", "→→→→→→→", "++++++++++", "----------------"]
    {
        press(&mut a, keys);
        a.now += 1000;
        SIZES.iter().for_each(|s| drop(draw(&a, *s)));
    }
    press(&mut a, "r");
    a.now += 1000;
    let picture = |b: &Buffer| (4..30).flat_map(|y| (2..80).map(move |x| (x, y))).map(|p| (b[p].fg, b[p].bg)).collect::<Vec<_>>();
    assert_eq!(a.sel[XRAY], 0, "the arrows leave the list alone");
    // The dots moved on in between, so only most of it is the same.
    let same = picture(&home).iter().zip(picture(&draw(&a, size))).filter(|(x, y)| *x == y).count();
    assert!(same > 26 * 78 * 9 / 10, "r goes back: {same}");
    // Another app lights its parts.
    a.key(KeyEvent::from(KeyCode::PageDown));
    assert!(a.sel[XRAY] == 1 && a.touched);
    a.now += 1000;
    let accent = a.theme.accent;
    assert!(picture(&draw(&a, size)).iter().filter(|c| c.0 == accent || c.1 == accent).count() > 20);
    a.touched = false;
    // A drag turns the model, a click chooses the part under it, a second one opens it.
    let mouse = |a: &mut App, kind, column, row| {
        a.hits = frame(a, &mut Buffer::empty(Rect::new(0, 0, 120, 36))).0;
        a.update(Msg::Input(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })));
    };
    let left = MouseButton::Left;
    let shown = draw(&a, size);
    let row = (4..36).find(|y| (0..80).map(|x| shown[(x, *y)].symbol()).collect::<String>().contains(" CPU ")).unwrap();
    let col = (0..80).find(|x| (0..5).map(|k| shown[(x + k, row)].symbol()).collect::<String>() == " CPU ").unwrap() + 2;
    mouse(&mut a, MouseEventKind::Down(left), col, row);
    let from = a.xray.solid.goal();
    mouse(&mut a, MouseEventKind::Drag(left), col + 9, row);
    assert_ne!(a.xray.solid.goal(), from, "the drag turns it");
    mouse(&mut a, MouseEventKind::Up(left), col + 9, row);
    assert_eq!(a.xray.part, None);
    a.now += 1000;
    assert_ne!(picture(&shown), picture(&draw(&a, size)));
    press(&mut a, "r");
    a.now += 1000;
    for open in [false, true] {
        mouse(&mut a, MouseEventKind::Down(left), col, row);
        mouse(&mut a, MouseEventKind::Up(left), col, row);
        assert_eq!((a.xray.part, a.xray.zoom), (Some(Cpu), open));
    }
    press(&mut a, "\x1b");
    assert!(!a.xray.zoom && text(&draw(&a, size)).contains("X-RAY · 3D"));
    (0..7).for_each(|_| press(&mut a, "⇥"));
    assert_eq!(a.xray.part, Some(Fan));
    // The tour explains the flat board; its own keys work there. Esc leaves the model.
    press(&mut a, "L→");
    assert!(text(&draw(&a, size)).contains("FINS") && a.tour.is_some());
    press(&mut a, "\x1b\x1b");
    assert!(!a.xray.solid.on && a.tab == XRAY);
    // The Doctor keeps its number, also in the 3D view.
    press(&mut a, "x3");
    assert_eq!(a.tab, DOCTOR);
    // Without colour there is nothing to see in it.
    a.depth = Depth::None;
    press(&mut a, "2");
    a.xray.solid.on = false;
    press(&mut a, "x");
    assert!(!a.xray.solid.on);
}

/// One picture for one look: only a new camera or new data draws the model again.
#[test]
fn xray_3d_draws_only_what_changed() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2x");
    settle(&mut a);
    let step = |a: &App| {
        let before = a.xray.solid.drawn.get();
        let wake = frame(a, &mut Buffer::empty(Rect::new(0, 0, 120, 36))).1;
        (a.xray.solid.drawn.get() - before, wake)
    };
    assert_eq!(step(&a).0, 1);
    let (n, wake) = step(&a);
    assert!(n == 0 && wake.is_some_and(|w| w > a.now && w <= a.now + 83), "12 pictures a second: {wake:?}");
    a.now = wake.unwrap();
    assert_eq!(step(&a).0, 1, "the fan turned");
    // Paused it rests, but the camera still moves, and rests again.
    press(&mut a, "p");
    a.now += 1000;
    step(&a);
    a.now += 1000;
    assert_eq!(step(&a), (0, None));
    press(&mut a, "→");
    a.now += 100;
    assert!(matches!(step(&a), (1, Some(_))));
    a.now += 1000;
    assert_eq!((step(&a), step(&a)), ((1, None), (0, None)));
    // The turntable goes on until the next "a".
    press(&mut a, "a");
    for _ in 0..3 {
        a.now += 100;
        assert!(matches!(step(&a), (1, Some(_))));
    }
    press(&mut a, "a");
    step(&a);
    a.now += 1000;
    assert_eq!(step(&a), (0, None));
    // In a window behind others nothing moves.
    press(&mut a, "pa");
    a.away = Some(a.now);
    step(&a);
    a.now += 1000;
    assert_eq!(step(&a), (0, None));
    // Reduced motion: no turntable, and the camera is there at once.
    a.away = None;
    press(&mut a, "a");
    a.cfg.look.reduce_motion = true;
    step(&a);
    press(&mut a, "a");
    assert!(!a.xray.solid.turning() && a.activity.back().unwrap().1.contains("Reduce motion"));
    press(&mut a, "←");
    assert_eq!((step(&a), step(&a)), ((1, None), (0, None)));
}

/// Far below the 83 ms between two pictures. The fastest of many, so a busy PC does not matter.
#[test]
fn xray_3d_is_fast() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2x");
    settle(&mut a);
    let once = |a: &mut App| {
        press(a, "→");
        a.now += 1000;
        let start = std::time::Instant::now();
        draw(a, (200, 50));
        start.elapsed()
    };
    let best = (0..20).map(|_| once(&mut a)).min().unwrap();
    assert!(best.as_millis() < 80, "{best:?}");
}

#[test]
fn xray_moves_only_while_it_should() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2");
    settle(&mut a);
    a.tick();
    assert!(a.sampling.load(Relaxed) && a.detail.load(Relaxed));
    let wake = |a: &App| frame(a, &mut Buffer::empty(Rect::new(0, 0, 120, 36))).1;
    let next = wake(&a).unwrap();
    assert!(next > a.now && next <= a.now + 90, "{next} {}", a.now);
    // Not before the next step does anything look different.
    let before = draw(&a, (120, 36));
    a.now = next - 1;
    assert!(draw(&a, (120, 36)) == before);
    a.now = next + 83;
    assert!(draw(&a, (120, 36)) != before);
    // Paused: no readings, no movement.
    press(&mut a, "p");
    a.tick();
    assert!(!a.sampling.load(Relaxed));
    a.now += 3_000;
    a.tick();
    a.now += 1_000;
    let still = draw(&a, (120, 36));
    assert_eq!(wake(&a), None);
    a.now += 5_000;
    assert!(draw(&a, (120, 36)) == still);
    press(&mut a, "p1");
    a.tick();
    assert!(a.sampling.load(Relaxed) && !a.detail.load(Relaxed), "the Dashboard needs no details");
    press(&mut a, "3");
    a.tick();
    assert!(!a.sampling.load(Relaxed));
}

fn start(a: &mut App, kind: JobKind, part: f32, stage: &str) {
    a.job = Some(Job {
        kind,
        ctl: Control::new(),
        started: a.now.saturating_sub(5_000),
        part,
        stage: stage.into(),
        done: vec![],
        steps: 6,
        bytes: (2900 * MB, 9000 * MB, 28_000 * MB),
        idle: (None, 0),
    });
}

#[test]
fn dashboard() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "\n");
    a.touched = false;
    settle(&mut a);
    check("dashboard", &a);
}

#[test]
fn bottleneck() {
    use crate::core::bottleneck::{Session, tests::second};
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(DOCTOR);
    let mut s = Session { seconds: 60, vram: 8 * GB, ..Default::default() };
    for i in 0..60u32 {
        s.add(&match i {
            0..6 => second(2.0, 4.0, Some(0)),
            6..14 => second(45.0 + i as f32, 97.0, Some(0)),
            14..44 => second(97.0, 60.0, Some(0)),
            44..52 => second(96.0, 55.0, Some(0x20)),
            _ => second(97.0, 58.0, Some(0x04)),
        });
    }
    let mut half = s.clone();
    half.moments.truncate(30);
    a.limits = Some(half);
    start(&mut a, JobKind::Bottleneck, 0.5, "measuring what limits the speed");
    a.tick();
    a.now = START + 20_004;
    a.tick();
    check("bottleneck-running", &a);
    // Keys for the lists behind it do nothing, and esc stops the measuring first.
    press(&mut a, "\n↓f");
    assert!(a.area.is_none() && a.modal.is_none());
    press(&mut a, "\x1b");
    assert!(a.limits.is_some() && a.job.as_ref().unwrap().ctl.cancelled());
    a.job = None;
    s.finished = true;
    a.limits = Some(s);
    settle(&mut a);
    check("bottleneck", &a);
    press(&mut a, "\x1b");
    assert!(a.limits.is_none());
}

#[test]
fn full_graphics_memory_is_marked() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2");
    settle(&mut a);
    assert!(!text(&draw(&a, (120, 36))).contains("▸+"));
    let b = a.xray.board.as_mut().unwrap();
    (b.vram[0].1, b.vram[0].2) = (8 * GB - 100 * MB, 2 * GB);
    assert!(text(&draw(&a, (120, 36))).contains("▸+2.0 RAM"));
}

#[test]
fn scanning() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(DOCTOR);
    start(&mut a, JobKind::Scan, 0.42, "watching the system for 60 s");
    let all: Vec<_> = crate::core::scan::enabled(&a.cfg).into_iter().filter(|c| !c.online()).map(|c| c.info().id).collect();
    for (i, id) in all.iter().enumerate().take(16) {
        let s = if i == 3 || i == 13 { Severity::Warn } else { Severity::Fine };
        a.view.states.insert(id, CheckState::Done(s));
    }
    a.view.states.insert(all[16], CheckState::Running);
    a.view.running = Some(all[16]);
    a.view.samples = (0..38).map(|i| SysSample { cpu: if i == 20 { 92.0 } else { reading(i, 9.0).cpu }, ..reading(i, 9.0) }).collect();
    // Held back twice: by power, then by heat.
    for (i, x) in a.view.samples.iter_mut().enumerate() {
        x.limit_low = (18..26).contains(&i).then_some(70.0);
        x.zone.0 = i > 22 && i < 26;
    }
    a.view.spike = Some((20, "Updater".into(), NOW - 18));
    a.tick();
    // A whole blink later, so the picture always shows the same frame.
    a.now = START + 20_004;
    a.job.as_mut().unwrap().started = a.now - 38_000;
    a.tab_at = 0;
    a.tick();
    check("scanning", &a);
}

#[test]
fn report_card() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "3");
    settle(&mut a);
    a.sel[DOCTOR] = 2;
    a.tick();
    a.now += 5000;
    check("report-card", &a);
    // Mid-reveal: the first tiles are done, the last has not started.
    a.report_at = a.now - 200;
    let b = text(&draw(&a, (120, 36)));
    assert!(b.contains("FINE") && !b.contains("WINDOWS SETTINGS"));
    a.cfg.look.reduce_motion = true;
    assert!(text(&draw(&a, (120, 36))).contains("WINDOWS SETTINGS"));
}

#[test]
fn findings() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "3");
    a.sel[DOCTOR] = 2;
    press(&mut a, "\n");
    settle(&mut a);
    check("findings", &a);
    // Every area draws, for every selected finding, on a healthy and on a troubled PC.
    for s in [sample::healthy(), sample::troubled()] {
        let mut scan = Scan { quick: false, snapshot: s, findings: vec![] };
        scan.recheck(&a.cfg);
        a.scan = Some(scan);
        for area in 0..Area::ALL.len() {
            (a.area, a.finding, a.details) = (Some(area), 0, true);
            for i in 0..a.area_findings().len() {
                a.finding = i;
                SIZES.iter().for_each(|s| drop(draw(&a, *s)));
            }
        }
    }
}

#[test]
fn fix_preview() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "3");
    let mut s = Scan { quick: false, snapshot: sample::troubled(), findings: vec![] };
    s.recheck(&a.cfg);
    let list: Vec<Finding> = s.findings.iter().filter(|f| f.to_fix()).cloned().collect();
    let mut p = Preview::fixes(&list, 3);
    p.rows.drain(2..p.rows.len() - 2);
    p.title = "APPLY 2 FIXES".into();
    a.open(Modal::Preview(p));
    settle(&mut a);
    check("fix-preview", &a);
}

#[test]
fn windows() {
    for (name, keys) in [("changes", "U"), ("help", "?"), ("export", ""), ("quick-clean", "c")] {
        let t = TempDir::new();
        let mut a = app(&t);
        press(&mut a, keys);
        // On this tab the key e arranges the panels.
        if name == "export" {
            a.open(Modal::Export { html: true, redact: true, lines: None });
        }
        assert!(a.modal.is_some(), "{name}");
        settle(&mut a);
        check(name, &a);
        press(&mut a, "↓↓↓\x1b");
        assert!(a.modal.is_none());
    }
    let t = TempDir::new();
    let mut a = app(&t);
    a.open(Modal::Welcome);
    settle(&mut a);
    check("welcome", &a);
}

#[test]
fn cleaner_screen() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "4↓↓↓↓↓↓");
    settle(&mut a);
    check("cleaner", &a);
    // The panel beside the list explains the selected line, and Triage does not read the drive for it.
    press(&mut a, "↓");
    let b = text(&draw(&a, (120, 36)));
    assert!(b.contains("Copies of web pages") && b.contains("Can be undone for 7 days") && b.contains("BIGGEST"), "{b}");
    press(&mut a, "↑↑↑↑↑");
    let b = text(&draw(&a, (120, 36)));
    assert!(b.contains("Cannot be undone") && a.mapping.is_none(), "{b}");
    press(&mut a, "↓↓↓↓");
    start(&mut a, JobKind::Clean, 0.43, "Rust target\\");
    let done = |l: &str, b| Outcome { label: l.into(), ok: true, message: String::new(), bytes: b };
    a.job.as_mut().unwrap().done = vec![done("Temporary files", 1800 * MB), done("Crash dumps", 500 * MB)];
    a.now += 100;
    settle(&mut a);
    a.now = a.now / 1000 * 1000;
    check("cleaning", &a);
    a.job = None;
    let done = vec![done("Temporary files", 4100 * MB)];
    a.cleaned = Some(Cleaned { done, bytes: 4100 * MB, back: 4100 * MB, at: 1 });
    assert!(text(&draw(&a, (120, 36))).contains("puts everything back"));
    a.cleaned.as_mut().unwrap().back = 0;
    assert!(text(&draw(&a, (120, 36))).contains("for good"));
}

#[test]
fn startup_hardware_bench_history_settings() {
    for (name, key) in [("disk", "0"), ("startup", "5"), ("hardware", "6"), ("benchmark", "7"), ("history", "8"), ("settings", "9")] {
        let t = TempDir::new();
        let mut a = app(&t);
        // Without this the settings screen shows the path of the temporary folder.
        a.cfg.look.screenshot_mode = name == "settings";
        press(&mut a, key);
        settle(&mut a);
        check(name, &a);
    }
}

/// What changed since the PC was fast, and the way from a change to the place that turns it back.
#[test]
fn since_the_baseline() {
    use crate::core::baseline::{Baseline, diff};
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "v");
    assert!(matches!(&a.modal, Some(Modal::Confirm(c)) if c.title.contains("BASELINE")), "there is none yet, so it offers one");
    press(&mut a, "\x1b");
    let s = a.facts.clone().unwrap();
    let now =
        Baseline::of(&s, &a.history, vec![("Vendor Update Service".into(), true)], vec![], vec![("RTX 4060".into(), "566.36".into())]);
    let mut old = now.clone();
    old.taken = NOW - 60 * DAY;
    old.startup.remove(0);
    old.services.clear();
    old.drivers[0].1 = "560.94".into();
    (old.tax, old.boot, old.free) = (Some(1.4), Some(8.2), old.free + 60 * GB);
    old.bench = a.history.benches.first().cloned();
    let list = diff(&old, &now);
    a.show_page(0, Ok(super::baseline::page(&old, &list)));
    settle(&mut a);
    check("baseline", &a);
    let Some(Modal::Page(p)) = &a.modal else { panic!() };
    let new = p.lines.iter().position(|l| matches!(l, super::page::Line::Fact(n, ..) if *n == now.startup[0].name)).unwrap();
    super::modal::click(&mut a, new);
    a.now += 1000;
    press(&mut a, "\n");
    assert!(a.tab == STARTUP && a.startup_items()[a.sel[STARTUP]].name == now.startup[0].name);
}

/// A made-up watcher: its window, one alert, the question before it starts, and the switches.
#[test]
fn the_watcher() {
    use super::watcher::{Facts, page};
    use crate::core::watch::control::Life;
    use crate::core::watch::store::{self, Act, Alert, Pin, Say};
    use crate::core::watch::{Mode, Rule};
    let t = TempDir::new();
    let mut a = app(&t);
    let alert = |ago, r, key: &str, title: &str, text: &str, fixed| {
        let mut x = Alert::new(NOW - ago, Some(r), key, title.into(), text.into());
        x.before = vec!["Processor 71% on average, most of it exporter".into(), "Disk 48 MB a second, most of it exporter".into()];
        x.fixed = fixed;
        x.link()
    };
    let list = vec![
        alert(7200, Rule::Refresh, "screen", "Display set back to 180 Hz", "It had dropped to 60 Hz while plugged in.", Some(4)),
        alert(300, Rule::Busy, "exporter", "exporter keeps the processor busy", "It used 12% of the processor for 10 minutes.", None),
    ];
    let mut answers = store::Answers { never: [(Rule::Leak, "browser".to_string())].into(), ..Default::default() };
    answers.pins.push(Pin {
        program: "exporter.exe".into(),
        title: "exporter reads one file 40 times a second".into(),
        cpu: 1.0,
        disk: 0.0,
    });
    let readings: Vec<String> = [
        "processor 24% · 9.4 GB memory free · graphics card 61°C · drive 44°C",
        "browser: 11.6% processor, 3% graphics, 5.3 GB memory",
        "exporter: 6.0% processor, 410 MB memory",
    ]
    .map(String::from)
    .into();
    let facts = |life, alerts| Facts {
        life,
        started: NOW - 10_800,
        beat: NOW - 1200,
        other: None,
        alerts,
        answers: answers.clone(),
        readings: readings.clone(),
    };
    a.cfg.watcher.mode = "fix".into();
    a.cfg.watcher.rules.insert("refresh".into(), "fix".into());
    // A rule that may never fix shows what is true, not what the file says.
    a.cfg.watcher.rules.insert("busy".into(), "fix".into());
    a.show_page(0, Ok(page(&a.cfg, &facts(Life::Running, list.clone()), NOW)));
    settle(&mut a);
    let all = text(&draw(&a, (200, 60)));
    assert!(all.contains("tell me and fix: plugged in") && all.contains("tell me: a program that is not in front"), "{all}");
    check("watcher", &a);
    let gone = page(&a.cfg, &facts(Life::Crashed, vec![]), NOW).plain().join(" ");
    assert!(gone.contains("stopped by itself") && gone.contains("Nothing in the last 30 days"));
    a.modal = None;

    // An alert opens from its id. "Never again" is written down, and nothing else happens.
    list.iter().for_each(|x| store::add_alert(&a.paths, x).unwrap());
    // The list drops what is older than a month, by the real clock, and made-up time stands still.
    a.open(Modal::Page(Box::new(super::watcher::alert_page(&list[1], &a))));
    settle(&mut a);
    check("watcher-alert", &a);
    a.now += 1000;
    press(&mut a, "n");
    assert!(a.modal.is_none() && a.job.is_none());
    assert_eq!(store::answers(&a.paths).never.into_iter().collect::<Vec<_>>(), [(Rule::Busy, "exporter".to_string())]);
    a.show_alert("nonsense");
    assert!(a.message.text.contains("not in the list") || a.event.as_ref().is_some_and(|e| e.0.contains("not in the list")));
    a.do_alert(&list[1], Act::Fix);
    assert!(a.modal.is_none(), "nothing to change, so nothing is offered");

    // It never starts without the question.
    a.cfg.watcher.mode = "off".into();
    press(&mut a, "9");
    a.sel[SETTINGS] = super::screens::settings::options().iter().position(|o| o.key == ("watcher", "mode")).unwrap();
    press(&mut a, "\n");
    // Without this the settings behind it show the path of the temporary folder.
    a.cfg.look.screenshot_mode = true;
    settle(&mut a);
    assert!(matches!(&a.modal, Some(Modal::Confirm(c)) if matches!(c.then, Then::Watcher(Mode::Tell))));
    check("watcher-on", &a);
    press(&mut a, "\x1b");
    assert_eq!(a.cfg.watcher.mode, "off");

    // Enter on a rule goes through what it may be, and says so in the settings file.
    for want in ["fix", "off", "tell"] {
        a.watcher_go(super::page::Go::Rule(Rule::Mode));
        assert_eq!(a.cfg.watcher.rules["mode"], want);
    }
    a.watcher_go(super::page::Go::Rule(Rule::Disk));
    assert_eq!(a.cfg.watcher.rules["disk"], "off", "this one cannot fix");
    store::answer(&a.paths, Say::Pin(answers.pins[0].clone())).unwrap();
    a.watcher_go(super::page::Go::Unpin("exporter.exe".into()));
    assert!(store::answers(&a.paths).pins.is_empty());
}

/// The window, the preview, and a scene of the user's own.
#[test]
fn scenes() {
    use crate::core::settings::{MockSystem, Value};
    let t = TempDir::new();
    let mut a = app(&t);
    a.cfg.games.list = vec!["demo".into(), "other".into()];
    press(&mut a, "M");
    settle(&mut a);
    check("scenes", &a);
    let mut sys = MockSystem::default();
    let mut s = a.facts.clone().unwrap();
    s.power.plan = crate::win::power::BALANCED.into();
    s.gpu_choices = vec![(r"C:\Games\Demo\demo.exe".into(), String::new())];
    for ac in [true, false] {
        sys.values.insert(Setting::ModeOn { ac }, Value::Text(crate::win::power::MODE_BALANCED.into()));
    }
    sys.values.insert(Setting::Refresh { device: s.displays[0].device.clone() }, Value::Dword(60));
    let plan = |a: &App, n: &str| crate::core::scene::plan(&crate::core::scene::all(&a.cfg)[n], &s, &[], &a.cfg, &sys, &a.log);
    let p = plan(&a, "game");
    a.scene_ready("game", p);
    settle(&mut a);
    check("scene-game", &a);
    // A plan that comes after the window was closed is dropped.
    a.modal = None;
    let p = plan(&a, "game");
    a.scene_ready("game", p);
    assert!(a.modal.is_none());
    // One is on: it is marked, and enter leaves it.
    let k = crate::core::changes::Kind::Setting {
        label: "Power mode".into(),
        setting: Setting::PowerPlan,
        old: Value::Dword(1),
        new: Value::Dword(2),
        old_text: "a".into(),
        new_text: "b".into(),
    };
    a.log.add(1, "Scene: game", k).unwrap();
    press(&mut a, "M");
    settle(&mut a);
    let s = text(&draw(&a, (120, 36)));
    assert!(s.contains("LEAVE SCENE") && s.contains("\"game\" is on"), "{s}");
    a.now += 1000;
    press(&mut a, "n");
    a.now += 1000;
    press(&mut a, "Bad name\n");
    assert!(matches!(a.modal, Some(Modal::Type(_))));
    (0..9).for_each(|_| a.key(KeyEvent::from(KeyCode::Backspace)));
    press(&mut a, "movie\n");
    assert!(a.modal.is_none() && a.cfg.scenes.contains_key("movie") && !a.cfg.broken);
}

/// Every stop of the tour has room, lights its part, and notices when the user tried something.
#[test]
fn tour() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "L");
    settle(&mut a);
    check("tour", &a);
    for size in [(80, 24), (120, 30), (120, 36), (200, 50)] {
        a.start_tour();
        let mut n = 0;
        while a.tour.is_some() {
            let s = text(&draw(&a, size));
            // The last word of each task, so nothing is cut off.
            let end = ["up.", "up.", "3D.", "fill.", "grow.", "loads.", "evenly.", "vents.", "direction."][n];
            assert!(s.contains("TRY THIS") && s.contains("esc  end") && s.contains(end), "stop {n} at {size:?}:\n{s}");
            assert!(a.xray.part.is_some());
            press(&mut a, "→");
            n += 1;
        }
        assert_eq!((n, a.xray.part), (9, None));
    }
    press(&mut a, "L");
    a.tour_sample(&reading(0, 20.0));
    a.tour_sample(&SysSample { cpu: 90.0, ..reading(0, 20.0) });
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("There it is"));
    press(&mut a, "3");
    assert!(a.tour.is_none(), "another tab ends it");
}

/// The window, the live panel, and the result. Any key stops the test and does nothing else.
#[test]
fn stress_lab() {
    use crate::core::stress::{Load, Reading};
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "T5");
    settle(&mut a);
    check("stress", &a);
    a.now += 1000;
    press(&mut a, "1512345");
    press(&mut a, "12345\n");
    assert!(a.stress.is_none(), "nothing is ticked, so nothing starts");
    press(&mut a, "2\n");
    let Some(s) = &a.stress else { return }; // This PC has a nearly empty battery.
    assert_eq!((s.loads.clone(), a.tab), (vec![Load::CpuOne], XRAY));
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("STRESS LAB") && a.message.text.contains("Any key stops"));
    press(&mut a, "q");
    assert!(!a.quit);
    let s = a.stress.as_ref().unwrap();
    assert!(s.shared.ended().is_some());
    let one = Reading { cpu_mhz: 4100.0, cpu_c: Some(88.0), cpu_w: Some(61.0), ..Default::default() };
    *s.shared.readings.lock().unwrap() = vec![one; 4];
    a.stressed();
    assert!(a.stress.is_none() && matches!(a.modal, Some(Modal::Page(_))));
    // The same page with numbers that never change.
    let s = crate::core::stress::Shared::default();
    *s.readings.lock().unwrap() =
        vec![Reading { gpu_c: Some(81.0), gpu_mhz: Some(2400.0), gpu_w: Some(98.0), drive_c: Some(58.0), ..one }; 4];
    s.rounds.iter().for_each(|r| r.store(5120, std::sync::atomic::Ordering::Relaxed));
    s.errors[Load::Memory as usize].store(2, std::sync::atomic::Ordering::Relaxed);
    s.finish("The graphics card reached 90 °C, which is close to its limit");
    let page = super::lab::report(&s, &Load::ALL, std::time::Duration::from_secs(272), &|v| format!("{v:.0}°C"));
    a.open(Modal::Page(Box::new(page)));
    settle(&mut a);
    check("stress-result", &a);
}

/// Hot parts glow, cool ones do not, and a part without a sensor says so.
#[test]
fn heat_map() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "2h");
    let s = a.live.back_mut().unwrap();
    (s.temp_c, s.gpu_temp) = (Some(88.0), Some(76.0));
    settle(&mut a);
    check("heatmap", &a);
    let shown = text(&draw(&a, (120, 36)));
    assert!(shown.contains("HEAT MAP") && shown.contains("88°C") && shown.contains("n/a"));
    assert!(shown.contains('▒'));
    let s = a.live.back_mut().unwrap();
    (s.temp_c, s.gpu_temp) = (None, None);
    a.xray.board.as_mut().unwrap().drive_c = None;
    assert!(!text(&draw(&a, (120, 36))).contains('▒'), "nothing glows without a reading");
    press(&mut a, "hh");
    assert!(a.activity.back().unwrap().1.contains("no temperatures"));
}

/// The price is typed, not only stepped. Letters that are keys elsewhere belong to the text.
#[test]
fn price_is_typed() {
    let t = TempDir::new();
    let mut a = app(&t);
    let first = a.cfg.clone();
    a.go(SETTINGS);
    let row = |k| super::screens::settings::options().iter().position(|o| o.key == ("power", k)).unwrap();
    a.sel[SETTINGS] = row("price");
    for (typed, price) in [("0,42", 0.42), ("", 0.0)] {
        a.key(KeyEvent::from(KeyCode::Enter));
        a.now += 1000;
        (0..9).for_each(|_| a.key(KeyEvent::from(KeyCode::Backspace)));
        typed.chars().for_each(|c| a.key(KeyEvent::from(KeyCode::Char(c))));
        a.key(KeyEvent::from(KeyCode::Enter));
        assert!(a.modal.is_none() && a.cfg.power.price == price);
    }
    a.sel[SETTINGS] = row("currency");
    a.key(KeyEvent::from(KeyCode::Enter));
    a.now += 1000;
    "qkj yz".chars().for_each(|c| a.key(KeyEvent::from(KeyCode::Char(c))));
    a.key(KeyEvent::from(KeyCode::Enter));
    assert!(a.modal.is_some(), "too long, so it asks again");
    a.key(KeyEvent::from(KeyCode::Backspace));
    // Saving read the settings again, and with them the personal ones.
    a.cfg = config::Config { power: a.cfg.power.clone(), ..first };
    a.cfg.look.screenshot_mode = true;
    check("typing", &a);
    a.key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(a.cfg.power.currency, "qkj y");
}

/// The full story of a program, with the way to stop it. What Windows needs is never offered to end.
#[test]
fn process_detective() {
    use crate::core::detective::{Remote, Story, Usage, Why};
    use crate::win::{detail::OpenFile, trust::Signature};
    let t = TempDir::new();
    let mut a = app(&t);
    let item = a.facts.as_ref().unwrap().startup.iter().find(|i| i.on).unwrap().clone();
    let file = |path: &str, moved| OpenFile { path: path.into(), moved, written: NOW - 400 };
    let mut s = Story {
        pid: 4120,
        name: "Chat.exe".into(),
        title: "Chat".into(),
        publisher: "Example Software Inc.".into(),
        signature: Signature::Valid("Example Software Inc.".into()),
        path: r"C:\Apps\Chat\Chat.exe".into(),
        command: r#""C:\Apps\Chat\Chat.exe" --start-minimized"#.into(),
        package: None,
        started: NOW - 3 * 3600,
        parents: vec![(900, "explorer.exe".into())],
        helpers: 5,
        why: Why::Startup(item.name.clone(), item.place.clone()),
        startup: Some((item.name.clone(), true, item.setting.clone())),
        usage: Usage { seconds: 60, cpu: 1.4, mem: 420 * MB, disk_bps: 3e5, gpu: 0.0 },
        files: Some(vec![file(r"C:\Apps\Chat\cache.db", 65_536), file(r"C:\Apps\Chat\log.txt", 0)]),
        remotes: vec![
            Remote { address: "203.0.113.7".into(), port: 443, name: Some("gateway.example.com".into()) },
            Remote { address: "198.51.100.20".into(), port: 443, name: None },
        ],
        critical: false,
    };
    a.show_page(0, Ok(super::detective::page(&s, "12", NOW)));
    settle(&mut a);
    check("detective", &a);
    let Some(Modal::Page(p)) = &a.modal else { panic!() };
    assert!(p.keys.iter().any(|k| k.0 == 'x'));
    (s.name, s.path) = ("lsass.exe".into(), String::new());
    let p = super::detective::page(&s, "12", NOW);
    assert!(p.keys.is_empty() && !p.lines.iter().any(|l| matches!(l, super::page::Line::Fact(_, _, _, Some(_)))));
}

#[test]
fn splash_screen() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.splash = Some(a.now - 900);
    // The counts change with every new check, so only the picture parts are compared.
    let b = text(&draw(&a, (120, 36)));
    assert!(b.contains("the honest pc doctor") && b.contains("[ok] reading hardware") && b.contains("[ok] warming up"));
    if std::env::var("TRIAGE_UPDATE").is_ok() {
        compare("splash.svg", &svg(&draw(&a, (120, 36))));
    }
}

/// A PC where nothing was read or scanned yet.
#[test]
fn empty_states_and_small_windows() {
    let t = TempDir::new();
    let paths = Paths { config: t.path().join("config"), data: t.path().join("data") };
    let mut a = App::new(paths, config::Config::default(), None);
    for tab in 0..TABS.len() {
        a.go(tab);
        for (w, h) in SIZES.into_iter().chain([(99, 29), (100, 30), (120, 24), (80, 60), (400, 100)]) {
            draw(&a, (w, h));
        }
        for (w, h) in [(79, 24), (20, 5), (1, 1)] {
            draw(&a, (w, h));
        }
    }
    assert!(text(&draw(&a, (60, 20))).contains("at least 80"));
}

/// Every key on every tab: nothing panics and nothing runs without a confirmation.
#[test]
fn keys_never_start_a_change_without_asking() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.scan.as_mut().unwrap().snapshot = sample::troubled();
    let cfg = a.cfg.clone();
    a.scan.as_mut().unwrap().recheck(&cfg);
    for tab in 0..TABS.len() {
        for key in "hjlgxv< >?/\x1b"
            .chars()
            .chain(['↓', '→', '⇥', '\x1b', 'f', '\x1b', 'c', '\x1b', 'e', '\x1b', 'U', '\x1b', 'k', '\x1b', 'i', '\x1b', 'u', '\x1b'])
        {
            a.job = None;
            // Space switches startup items: tested in `held_keys_confirm_and_switch_nothing`.
            if (key == ' ' && tab == STARTUP) || (key == 'c' && tab == HARDWARE) {
                continue;
            }
            a.tab = tab;
            press(&mut a, &key.to_string());
            assert!(a.job.is_none(), "{key:?} on tab {tab} started a job");
            SIZES.iter().for_each(|s| drop(draw(&a, *s)));
        }
        a.modal = None;
    }
}

/// What each question does after a yes, and that a second Enter does nothing more.
#[test]
fn answers_do_what_they_say_once() {
    let t = TempDir::new();
    let mut a = app(&t);
    let ask = |a: &mut App, then: Then| {
        a.job = None;
        let yes = if then.for_good() { "y" } else { "\n" };
        a.open(Modal::Confirm(Confirm { title: "X".into(), lines: vec![], yes: "x", then, other: None }));
        if yes == "y" {
            a.now += 1000;
            press(a, "\n");
            assert!(a.modal.is_some() && a.job.is_none(), "Enter is not enough for this");
        }
        a.now += 1000;
        press(a, yes);
        press(a, "\n");
        a.job.as_ref().map(|j| j.kind)
    };
    assert_eq!(ask(&mut a, Then::Check), Some(JobKind::Scan));
    assert_eq!(ask(&mut a, Then::RemoveAll), Some(JobKind::Remove));
    let item = a.facts.as_ref().unwrap().startup.iter().find(|x| x.on).unwrap().clone();
    assert_eq!(ask(&mut a, Then::Startup(Box::new(item))), Some(JobKind::Apply));
    assert_eq!(ask(&mut a, Then::Undo(vec![])), None);
    assert_eq!(ask(&mut a, Then::Quit), None);
    assert!(a.quit);
}

#[test]
fn quitting_during_a_clean_asks_first() {
    let t = TempDir::new();
    let mut a = app(&t);
    start(&mut a, JobKind::Clean, 0.3, "x");
    press(&mut a, "q");
    assert!(!a.quit && matches!(a.modal, Some(Modal::Confirm(_))));
    press(&mut a, "\x1b");
    assert!(!a.quit && !a.job.as_ref().unwrap().ctl.cancelled());
    press(&mut a, "q");
    a.now += 1000;
    press(&mut a, "\n");
    // It waits for the running step, so nothing is cut in half.
    assert!(a.job.as_ref().is_none_or(|j| j.ctl.cancelled()));
    a.update(Msg::Done(Box::default()));
    a.tick();
    assert!(a.quit);
}

#[test]
fn clicks_stay_inside_an_open_window() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.act(Action::Help);
    settle(&mut a);
    let mut b = Buffer::empty(Rect::new(0, 0, 120, 36));
    a.hits = frame(&a, &mut b).0;
    for (column, row) in (0..120).flat_map(|x| (3..35).map(move |y| (x, y))) {
        let e = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE };
        a.update(Msg::Input(Event::Mouse(e)));
        assert!(a.tab == DASH && a.job.is_none(), "{column} {row}");
        a.modal = Some(Modal::Help(0));
    }
}

#[test]
fn a_fix_starts_only_from_the_preview() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.act(Action::Clean);
    assert!(matches!(a.modal, Some(Modal::Preview(_))) && a.job.is_none());
    press(&mut a, "\n");
    assert!(a.job.is_none(), "too soon to have been read");
    a.now += 1000;
    press(&mut a, "\n");
    assert!(a.modal.is_none() && a.job.as_ref().is_some_and(|j| j.kind == JobKind::Clean));
    // "Check first" files are never part of a quick clean.
    let safe: u64 = found().iter().filter(|f| f.info().safe).map(|f| f.bytes()).sum();
    assert_eq!(a.job.as_ref().unwrap().bytes.2, safe);
}

/// Windows sends a held key again and again.
#[test]
fn held_keys_confirm_and_switch_nothing() {
    let t = TempDir::new();
    let mut a = app(&t);
    let send = |a: &mut App, c, kind| {
        a.now += 500;
        a.update(Msg::Input(Event::Key(KeyEvent::new_with_kind(c, KeyModifiers::NONE, kind))));
    };
    let (enter, space, down, up) = (KeyCode::Enter, KeyCode::Char(' '), KeyEventKind::Press, KeyEventKind::Release);
    send(&mut a, enter, down);
    a.act(Action::Clean);
    (0..5).for_each(|_| send(&mut a, enter, down));
    assert!(a.modal.is_some() && a.job.is_none());
    send(&mut a, enter, up);
    send(&mut a, enter, down);
    assert!(a.modal.is_none() && a.job.is_some());

    // On the Startup tab: one press, one switch, and the selection stays on that program.
    a.job = None;
    a.go(STARTUP);
    let x = a.startup_items()[0].clone();
    (0..3).for_each(|_| send(&mut a, space, down));
    assert_eq!(a.job.take().map(|j| j.steps), Some(1));
    let mut f = a.facts.clone().unwrap();
    f.startup.iter_mut().find(|i| i.setting == x.setting).unwrap().on = false;
    a.update(Msg::Facts(a.reading, Box::new(f)));
    assert_eq!(a.startup_items()[a.sel[STARTUP]].setting, x.setting);

    // What cannot be undone needs its own key.
    a.open(Modal::Confirm(super::modal::free_undo(5)));
    send(&mut a, enter, up);
    send(&mut a, enter, down);
    assert!(a.modal.is_some() && a.job.is_none());
    send(&mut a, KeyCode::Char('y'), down);
    assert!(a.job.is_some_and(|j| j.kind == JobKind::Free));
}

#[test]
fn services_and_security_programs_are_handled_with_care() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(STARTUP);
    let set = |a: &mut App, place: &str, command: &str| {
        a.facts.as_mut().unwrap().startup.iter_mut().for_each(|x| (x.place, x.command, x.on) = (place.into(), command.into(), true));
    };
    set(&mut a, "service", r"C:\Apps\a.exe");
    press(&mut a, " ");
    assert!(a.job.is_none() && matches!(a.modal, Some(Modal::Confirm(_) | Modal::Preview(_))));
    // What needs administrator rights always shows its preview, with the offer of a restore point.
    a.modal = None;
    a.facts.as_mut().unwrap().startup.iter_mut().for_each(|x| x.setting = Setting::Service { name: "x".into() });
    press(&mut a, " ");
    let Some(Modal::Preview(p)) = &a.modal else { panic!("no preview") };
    assert!(p.rows.iter().any(|r| matches!(r.1, What::RestorePoint)));
    a.modal = None;
    set(&mut a, "Run key (you)", r"C:\Windows\System32\SecurityHealthSystray.exe");
    press(&mut a, " ");
    assert!(a.job.is_none() && a.modal.is_none());
}

/// A measurement that ends later must not replace what the user looks at.
#[test]
fn a_late_measurement_opens_nothing_over_a_window() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.found = None;
    a.act(Action::Clean);
    a.open(Modal::Help(0));
    a.update(Msg::Measured(a.measure_ctl.0, Some(found())));
    assert!(a.found.is_some() && matches!(a.modal, Some(Modal::Help(_))));
}

#[test]
fn ticks_follow_the_rules() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(CLEAN);
    let safe = a.ticked_bytes();
    press(&mut a, "n");
    assert_eq!(a.ticked_bytes(), 0);
    press(&mut a, "a");
    assert_eq!(a.ticked_bytes(), safe);
    // Ticking a category leaves its check-first rules alone; ticking the rule itself works.
    let at = |a: &App, r: CleanRow| a.clean_rows().iter().position(|x| *x == r).unwrap();
    a.act(Action::None);
    a.sel[CLEAN] = at(&a, CleanRow::Category(cleaner::Category::Developer));
    press(&mut a, " ");
    let check = a.found.as_ref().unwrap().iter().position(|f| !f.info().safe).unwrap();
    assert_eq!(a.tick_of(CleanRow::Rule(check)), Tick::None);
    a.sel[CLEAN] = at(&a, CleanRow::Rule(check));
    press(&mut a, " ");
    assert_eq!(a.tick_of(CleanRow::Rule(check)), Tick::All);
}

/// What the user unticked stays unticked: in a quick clean and after a new measurement.
#[test]
fn choices_outlive_a_measurement() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(CLEAN);
    let safe = a.found.as_ref().unwrap().iter().position(|f| f.info().safe).unwrap();
    let bytes = a.found.as_ref().unwrap()[safe].bytes();
    let all = a.ticked_bytes();
    a.sel[CLEAN] = a.clean_rows().iter().position(|x| *x == CleanRow::Rule(safe)).unwrap();
    press(&mut a, " ");
    a.set_found(found());
    assert_eq!(a.ticked_bytes(), all - bytes);
    a.go(DASH);
    press(&mut a, "c");
    let Some(Modal::Preview(p)) = &a.modal else { panic!("no preview") };
    let sum = |p: &Preview| {
        p.rows.iter().map(|r| if let What::Clean { items, .. } = &r.1 { items.iter().map(|i| i.bytes).sum() } else { 0 }).sum::<u64>()
    };
    assert_eq!(sum(p), all - bytes);
    // The preview shows every path, and esc goes back to it.
    press(&mut a, "→");
    assert!(matches!(a.modal, Some(Modal::Files(..))));
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains(":\\"));
    press(&mut a, "\x1b");
    assert!(matches!(a.modal, Some(Modal::Preview(_))));
    a.modal = None;
    // Space on a category ticks its safe rules, and then unticks them again.
    a.go(CLEAN);
    for c in cleaner::Category::ALL {
        let row = CleanRow::Category(c);
        let Some(at) = a.clean_rows().iter().position(|x| *x == row) else { continue };
        a.sel[CLEAN] = at;
        press(&mut a, " ");
        if a.tick_of(row) == Tick::None {
            press(&mut a, " ");
        }
        let safe = a.found.iter().flatten().any(|f| f.info().category == c && f.info().safe);
        assert_eq!(a.tick_of(row), if safe { Tick::All } else { Tick::None }, "{c:?}");
        press(&mut a, " ");
        assert_eq!(a.tick_of(row), Tick::None, "{c:?}");
    }
}

fn logged(a: &mut App, setting: Setting) -> u32 {
    let kind = changes::Kind::Setting {
        label: "A setting".into(),
        setting,
        old: Value::Dword(1),
        new: Value::Dword(2),
        old_text: "one".into(),
        new_text: "two".into(),
    };
    a.log.add(NOW, "fix", kind).unwrap()
}

#[test]
fn undo_names_the_change_and_asks() {
    let t = TempDir::new();
    let mut a = app(&t);
    logged(&mut a, Setting::Animations);
    press(&mut a, "u");
    assert!(a.job.is_none() && matches!(a.modal, Some(Modal::Confirm(_))));
    settle(&mut a);
    assert!(text(&draw(&a, (80, 24))).contains("one → two"));
    a.now += 1000;
    press(&mut a, "\n");
    assert!(a.job.as_ref().is_some_and(|j| j.kind == JobKind::Undo));
}

/// A picture nobody can see must not need an answer to go away.
#[test]
fn a_new_refresh_rate_goes_back_without_an_answer() {
    for answer in ["\n", "\x1b", ""] {
        let t = TempDir::new();
        let mut a = app(&t);
        start(&mut a, JobKind::Apply, 0.0, "x");
        let mut other = Log::open(a.paths.changes(), "s".into());
        std::mem::swap(&mut a.log, &mut other);
        logged(&mut a, Setting::Refresh { device: "d".into() });
        std::mem::swap(&mut a.log, &mut other);
        let outcomes = vec![Outcome::ok("Refresh rate", "60 Hz → 180 Hz", 0)];
        a.update(Msg::Done(Box::new(Finished { outcomes, ..Default::default() })));
        a.tick();
        assert!(a.keep.is_some() && a.job.is_none());
        a.now += 1000;
        press(&mut a, answer);
        a.tick();
        if answer.is_empty() {
            assert!(a.job.is_none());
            a.now += 14_000;
            a.tick();
        }
        assert_eq!(a.job.is_some(), answer != "\n", "{answer:?}");
        assert!(a.keep.is_none() && a.modal.is_none());
    }
}

/// After a clean the touched tile lights up, and undo is only offered for what can come back.
#[test]
fn the_end_of_a_clean_is_told_right() {
    let t = TempDir::new();
    let mut a = app(&t);
    let end = |a: &mut App, bytes, moved: bool| {
        a.will_touch(vec![Area::Storage]);
        start(a, JobKind::Clean, 0.0, "x");
        a.tick();
        let mut log = Log::open(a.paths.changes(), "s".into());
        let label = "Temporary files".to_string();
        let kind = match moved {
            true => changes::Kind::Files { label, batch: "1-a".into(), count: 1, bytes, elevated: false },
            false => changes::Kind::Permanent { label, bytes },
        };
        log.add(NOW, "clean", kind).unwrap();
        let outcomes = vec![Outcome::ok("Temporary files", "", bytes)];
        a.update(Msg::Done(Box::new(Finished { outcomes, ..Default::default() })));
        a.tick();
    };
    end(&mut a, 100 * MB, true);
    assert!(a.message.text.contains("undo with u") && a.flash.as_ref().is_some_and(|f| f.0 == [Area::Storage]));
    a.now += 10_000;
    end(&mut a, 100 * MB, false);
    assert!(a.message.text.contains("for good"), "{}", a.message.text);
    start(&mut a, JobKind::Undo, 0.0, "x");
    a.update(Msg::Done(Box::default()));
    assert!(a.cleaned.is_none());
}

#[test]
fn keys_do_nothing_nobody_can_see() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.small = true;
    press(&mut a, "c\n 5 u");
    assert!(a.modal.is_none() && a.job.is_none() && a.tab == DASH);
    press(&mut a, "q");
    assert!(a.quit);
}

/// Esc goes back first, stops a job only where it is shown, and asks before it stops a clean.
#[test]
fn esc_and_space_mean_what_the_screen_shows() {
    let t = TempDir::new();
    let mut a = app(&t);
    start(&mut a, JobKind::Bench, 0.1, "x");
    let stopped = |a: &App| a.job.as_ref().unwrap().ctl.cancelled();
    press(&mut a, "3\n\x1b");
    assert!(a.area.is_none() && !stopped(&a));
    press(&mut a, "\x1b");
    assert!(!stopped(&a));
    press(&mut a, "4 ");
    assert!(!a.job.as_ref().unwrap().ctl.pause.load(std::sync::atomic::Ordering::Relaxed));
    press(&mut a, "7 ");
    assert!(text(&draw(&a, (120, 36))).contains("PAUSED"));
    press(&mut a, " \x1b");
    assert!(stopped(&a));
    start(&mut a, JobKind::Clean, 0.1, "x");
    press(&mut a, "4\x1b");
    assert!(!stopped(&a) && matches!(a.modal, Some(Modal::Confirm(_))));
    a.now += 1000;
    press(&mut a, "\n");
    assert!(stopped(&a));
}

#[test]
fn an_older_reading_never_replaces_a_newer_one() {
    let t = TempDir::new();
    let mut a = app(&t);
    let old = a.scan.clone().unwrap();
    let mut new = old.clone();
    new.snapshot.taken += 60;
    a.update(Msg::ScanDone(Some(Box::new(new.clone()))));
    a.update(Msg::Refreshed(0, Box::new(old)));
    assert_eq!(a.scan.as_ref().unwrap().snapshot.taken, new.snapshot.taken);
}

/// All tabs can be read and clicked in every window, and esc leads out of those with a letter.
#[test]
fn every_tab_fits() {
    let t = TempDir::new();
    let mut a = app(&t);
    for w in 80..=170 {
        let mut b = Buffer::empty(Rect::new(0, 0, w, 36));
        let hits = frame(&a, &mut b).0;
        let at: Vec<Rect> = (0..TABS.len()).map(|i| hits.iter().find(|h| h.0.y == 1 && h.1 == Hit::Tab(i)).unwrap().0).collect();
        assert!(at.windows(2).all(|p| p[0].right() <= p[1].x) && at[FOLDERS].right() <= w, "{w}: {at:?}");
        let line = text(&b).lines().nth(1).unwrap().to_string();
        assert!(line.contains("D WIDG") && line.contains("P TUNE") && line.contains("F FOLD"), "{w}: {line}");
    }
    press(&mut a, "5DPF\x1b");
    assert_eq!(a.tab, DASH, "never round in circles");
    press(&mut a, "5D\x1b");
    assert_eq!(a.tab, STARTUP);
    // With the activity panel open, esc still asks before it ends a tuning run.
    press(&mut a, "P");
    start(&mut a, JobKind::Tune, 0.4, "x");
    a.panel.0 = true;
    press(&mut a, "\x1b");
    assert!(matches!(a.modal, Some(Modal::Confirm(_))) && !a.job.as_ref().unwrap().ctl.cancelled());
}

#[test]
fn mouse_works() {
    let t = TempDir::new();
    let mut a = app(&t);
    let click = |a: &mut App, x, y, kind| {
        let mut b = Buffer::empty(Rect::new(0, 0, 120, 36));
        a.hits = frame(a, &mut b).0;
        a.update(Msg::Input(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE })));
    };
    let down = MouseEventKind::Down(MouseButton::Left);
    click(&mut a, 31, 1, down);
    assert_eq!(a.tab, CLEAN);
    click(&mut a, 20, 6, down);
    assert_eq!(a.sel[CLEAN], 1);
    click(&mut a, 20, 6, MouseEventKind::ScrollDown);
    assert_eq!(a.sel[CLEAN], 4);
    click(&mut a, 24, 1, MouseEventKind::Moved);
    assert_eq!(a.hover, Some(Hit::Tab(DOCTOR)));
}

/// The message line stays readable: what the user does shows at once, the rest waits.
#[test]
fn the_message_line_is_steady() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.poke = 0;
    a.tick();
    let first = a.message.text.clone();
    start(&mut a, JobKind::Scan, 0.1, "reading hardware");
    a.now += 1000;
    a.tick();
    assert_eq!(a.message.text, first);
    assert_eq!(a.next_change(), Some(START + 3000));
    a.now = START + 3000;
    a.tick();
    assert_eq!(a.message.text, "Reading hardware");
    a.say("Freed 4.2 GB");
    a.tick();
    assert_eq!(a.message.text, "Freed 4.2 GB");
    // The panel shows what runs, and the text that was cut.
    press(&mut a, "w");
    settle(&mut a);
    let b = text(&draw(&a, (120, 36)));
    assert!(b.contains("WHAT TRIAGE IS DOING") && b.contains("It changes nothing") && b.contains("Freed 4.2 GB"), "{b}");
    press(&mut a, "\x1b");
    settle(&mut a);
    assert!(!a.panel.0 && a.job.is_some(), "esc closes the panel first");
}

#[test]
fn a_check_is_offered_and_needs_a_yes() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.offer();
    assert!(matches!(a.modal, Some(Modal::Confirm(_))) && a.job.is_none());
    press(&mut a, "\x1b");
    assert!(a.modal.is_none() && a.job.is_none());
    a.offer();
    a.now += 1000;
    press(&mut a, "\n");
    assert!(a.job.as_ref().is_some_and(|j| j.kind == JobKind::Scan) && a.tab == DASH);
    // Quitting waits for the running step; a second time quits at once.
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    a.job = None;
    start(&mut a, JobKind::Bench, 0.1, "x");
    a.key(ctrl_c);
    assert!(!a.quit && a.job.as_ref().unwrap().ctl.cancelled());
    a.key(ctrl_c);
    assert!(a.quit);
    // A scan only reads, so nothing has to be waited for.
    let mut a = app(&t);
    start(&mut a, JobKind::Scan, 0.1, "x");
    a.key(ctrl_c);
    assert!(a.quit);
}

#[test]
fn the_disk_tab_opens_kinds_and_folders() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "0");
    assert_eq!(a.disk_rows()[0].name, "Games");
    press(&mut a, "\n");
    assert_eq!((a.place.clone(), a.disk_rows()[0].name.as_str()), (Place::In(Kind::Games), r"Steam\Star Farm"));
    press(&mut a, "\x1b⇥");
    assert_eq!(a.place, Place::Folder(vec![]));
    press(&mut a, "↓\n\n");
    assert!(a.disk_rows().iter().any(|r| r.name == "Projects"));
    let p = a.disk_path().unwrap();
    assert_eq!(p, PathBuf::from(r"C:\Users\me\Projects"));
    press(&mut a, "\x1b\x1b\x1b");
    assert_eq!(a.place, Place::Kinds);
}

/// Two made-up snapshots a week apart.
fn grown() -> crate::core::space::View {
    use crate::core::space::tests::{dir, space};
    use crate::core::space::{Space, View, compare};
    let leaf = |n: &str, gb| dir(n, gb, vec![]);
    let drive = |games: Vec<_>, docs, me: Vec<_>, target, downloads, update| {
        let app = dir("Projects", 54, vec![dir("app", 0, vec![leaf("target", target)])]);
        let mut home = vec![dir("Documents", 31, docs), app, leaf("Pictures", 58), leaf("Downloads", downloads), leaf("AppData", 25)];
        home.extend(me);
        let games = dir("Steam", 0, [vec![leaf("Star Farm", 180), leaf("Old Roads", 122)], games].concat());
        let windows = dir("Windows", 26, vec![leaf("SoftwareDistribution", update)]);
        vec![games, dir("Users", 0, vec![dir("me", 0, home)]), windows, leaf("Program Files", 21)]
    };
    let old = Space { time: NOW - 8 * DAY, ..space(8, 68, drive(vec![leaf("Big Race", 55)], vec![leaf("Work", 17)], vec![], 6, 19, 2)) };
    let new = Space { time: NOW - 300, ..space(0, 69, drive(vec![leaf("Tiny Kart", 60)], vec![], vec![leaf("Work", 17)], 20, 22, 8)) };
    let d = compare(&old, &new, &|p| (!p.contains("Big Race")).then_some(NOW - 2 * DAY));
    let free = [(60, 210), (45, 205), (30, 260), (20, 280), (15, 318), (8, 316), (3, 301)].map(|(d, gb)| (NOW - d * DAY, gb * GB));
    let free = free.into_iter().chain([(new.time, new.free)]).collect();
    View { drive: 'C', new, times: vec![NOW - 20 * DAY, old.time], old: Some((old, d)), baseline: None, free }
}

#[test]
fn where_did_my_space_go() {
    use super::space::Event;
    use crate::core::space::tests::found as rule;
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "0x");
    assert!(a.space.on && text(&draw(&a, (80, 24))).contains("Comparing folder sizes"));
    let found = [rule("rust_target", r"C:\Users\me\Projects\app\target", 20)];
    let d = grown().old.unwrap().1;
    let links = d.list.iter().map(|c| d.rule(c, 'C', &found)).collect();
    a.space_event(Event::View(a.space.no, Box::new(Ok(Some(grown())))));
    a.space_event(Event::Links(a.space.no, d.answer('C', &found), links));
    // An answer to an older question changes nothing.
    a.space_event(Event::Links(a.space.no - 1, vec![], vec![]));
    settle(&mut a);
    check("space", &a);
    let paths: Vec<_> = a.space_diff().unwrap().list.iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths[..3], [r"Steam\Tiny Kart", r"Steam\Big Race", r"Users\me\Projects\app\target"]);
    // The map opens on the way to the selected folder, and not further.
    press(&mut a, "↓↓→→");
    settle(&mut a);
    let s = text(&draw(&a, (120, 36)));
    assert!(s.contains(r"MAP · C:\Users\me ") && s.contains("enter opens the Cleaner at"), "{s}");
    press(&mut a, "→→→→→→→");
    assert_eq!(a.space.zoom, 4);
    // Enter goes to the rule.
    press(&mut a, "\n");
    let at = a.clean_rows()[a.sel[CLEAN]];
    assert!(a.tab == CLEAN && matches!(at, super::app::CleanRow::Rule(i) if a.found.as_ref().unwrap()[i].rule == "rust_target"));
    // One that has nothing yet says why.
    a.found.as_mut().unwrap().retain(|f| f.rule != "rust_target");
    a.show_rule("rust_target");
    assert!(a.event.as_ref().is_some_and(|e| e.0.contains("30 days")), "{:?}", a.event);
    // Escape goes back to all folders.
    press(&mut a, "0\x1b");
    assert!(!a.space.on && a.tab == DISK);
    // The first time there is nothing to compare with.
    press(&mut a, "x");
    let first = crate::core::space::View { old: None, times: vec![], free: vec![(NOW, GB)], ..grown() };
    a.space_event(Event::View(a.space.no, Box::new(Ok(Some(first)))));
    settle(&mut a);
    check("space-first", &a);
    press(&mut a, "↓\n→⇥o");
    // A measurement needs a quiet drive, and removing everything one that writes nothing afterwards.
    a.mapping = Some(('C', Default::default()));
    a.space.queue = vec!['D'];
    a.quiet_drive(JobKind::Clean);
    assert!(a.space.queue.len() == 1 && !a.map_ctl.cancelled());
    a.quiet_drive(JobKind::Remove);
    assert!(a.space.queue.is_empty() && a.map_ctl.cancelled());
}

#[test]
fn themes_show_before_they_are_saved() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "9\n");
    let old = a.theme.clone();
    press(&mut a, "↓↓↓↓");
    assert!(a.theme != old && a.cfg.look.theme == "zinc");
    settle(&mut a);
    a.cfg.look.screenshot_mode = true;
    check("themes", &a);
    press(&mut a, "\x1b");
    assert_eq!(a.theme, old);
    press(&mut a, "\n↓↓↓↓");
    a.now += 1000;
    press(&mut a, "\n");
    assert_eq!((a.cfg.look.theme.as_str(), a.theme != old), ("dracula", true));
}

/// Every look option draws, at every size.
#[test]
fn every_look_draws() {
    let t = TempDir::new();
    let mut a = app(&t);
    for (borders, graph, bars) in [("rounded", "dots", "line"), ("double", "pixels", "dots"), ("thick", "bars", "solid")] {
        (a.cfg.look.borders, a.cfg.look.graph, a.cfg.look.bars) = (borders.into(), graph.into(), bars.into());
        for theme in a.themes.clone() {
            a.try_theme(&theme);
            for tab in 0..TABS.len() {
                a.go(tab);
                // The board of X-RAY only shows in large windows.
                draw(&a, if tab == XRAY { SIZES[2] } else { SIZES[tab % 4] });
            }
        }
    }
    // A console without font fallback: none of the characters it lacks may be left.
    (a.basic, a.cfg.look.transparent) = (true, true);
    a.apply_look();
    // Views with a picture of their own. The terminal's background is no ink.
    let lacking = "┃╿▕◯◀┏┓┗┛━▶✓◢";
    for keys in ["2x", "m", "1e"] {
        let mut a = app(&t);
        (a.basic, a.cfg.look.transparent) = (true, true);
        a.apply_look();
        press(&mut a, keys);
        a.now += 3000;
        let b = draw(&a, (120, 36));
        assert!(!b.content.iter().any(|c| lacking.contains(c.symbol())), "{keys}");
        assert!(!b.content.iter().any(|c| "▀▄█".contains(c.symbol()) && c.fg == Color::Reset), "{keys}: blocks in the colour of text");
    }
    for tab in 0..TABS.len() {
        a.go(tab);
        settle(&mut a);
        let b = draw(&a, (120, 36));
        let bad = b.content.iter().find(|c| "┃╿▕◯◀┏┓┗┛━▶✓".contains(c.symbol()));
        assert!(bad.is_none(), "tab {tab}: {bad:?}");
    }
}

/// Graphs flow, the highlight slides and a tab is swept in: each starts from the old picture, ends
/// at the new one, and then nothing moves any more.
#[test]
fn movements_have_no_jumps() {
    let t = TempDir::new();
    let mut a = app(&t);
    let size = (120, 36);
    a.cfg.look.mascot = false;
    press(&mut a, "5");
    settle(&mut a);
    let before = draw(&a, size);
    press(&mut a, "↓");
    let same = draw(&a, size);
    let at: Vec<_> = before.area.positions().filter(|p| before[*p].bg != same[*p].bg).collect();
    assert_eq!(at, [], "it starts where it was");
    a.now += 40;
    let half = draw(&a, size);
    a.now += 2_000;
    let end = draw(&a, size);
    let differs = |x: &Buffer, y: &Buffer| x.content.iter().zip(&y.content).any(|(x, y)| x.bg != y.bg);
    assert!(differs(&before, &half) && differs(&half, &end));
    settle(&mut a);
    a.now += 1_000;
    assert_eq!(frame(&a, &mut Buffer::empty(Rect::new(0, 0, 120, 36))).1, None);
    // The sweep hides no panel.
    press(&mut a, "6");
    a.now += 60;
    let b = draw(&a, size);
    let (near, far) = (&b[(1, 3)], &b[(110, 30)]);
    assert!(near.symbol() == "┌" && far.fg != a.theme.text && far.bg == a.theme.panel, "{near:?} {far:?}");
}

/// With "reduce motion" or without colour nothing asks to be drawn again by itself.
#[test]
fn still_screens_do_not_wake_up() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.cfg.look.reduce_motion = true;
    for tab in 0..TABS.len() {
        a.go(tab);
        a.tick();
        let mut b = Buffer::empty(Rect::new(0, 0, 120, 36));
        assert_eq!(frame(&a, &mut b).1, None, "tab {tab}");
    }
    // Without a key for a while Medi sleeps, and a window in the background stands still.
    a.cfg.look.reduce_motion = false;
    a.go(DASH);
    settle(&mut a);
    a.now += 70_000;
    a.tick();
    let mut b = Buffer::empty(Rect::new(0, 0, 200, 50));
    assert_eq!(frame(&a, &mut b).1, None);
    a.depth = Depth::None;
    a.go(DOCTOR);
    assert!(draw(&a, (120, 36)).content.iter().all(|c| c.fg == Color::Reset && c.bg == Color::Reset));
}

/// Paused, with a look at another tab in between: the picture is still there.
#[test]
fn a_paused_board_stays() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(XRAY);
    press(&mut a, "p1");
    a.now += 10_000;
    a.sample(Sample::default());
    press(&mut a, "2");
    assert!(a.xray.paused.is_some() && a.xray.board.is_some());
}

/// With reduced motion a new reading does not move the dots or the fan.
#[test]
fn reduced_motion_holds_the_board_still() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.cfg.look.reduce_motion = true;
    a.go(XRAY);
    let same = Sample { sys: reading(3, 20.0), board: Some(board()), procs: procs(), ..Default::default() };
    let mut picture = || {
        a.now += 1370;
        a.sample(same.clone());
        // The dots and the fan are on the board, left of the list with its smoothed order.
        let b = draw(&a, (120, 36));
        (0..36).flat_map(|y| (0..70).map(move |x| (x, y))).map(|p| (b[p].symbol().to_string(), b[p].fg)).collect::<Vec<_>>()
    };
    (0..3).for_each(|_| drop(picture()));
    assert_eq!(picture(), picture());
}

/// A window only just wide enough for two columns still shows whole names.
#[test]
fn names_fit_beside_the_side_panels() {
    let t = TempDir::new();
    let b = text(&draw(&app(&t), (100, 30)));
    assert!(["Browser", "Code Editor"].iter().all(|n| b.contains(n)), "{b}");
}

/// 52 cores of two kinds on the smallest board, and 64 of one kind: every core is there.
#[test]
fn many_cores_fit_the_board() {
    let t = TempDir::new();
    for (fast, slow) in [(16, 36), (64, 0), (4, 4)] {
        let mut a = app(&t);
        a.go(XRAY);
        let n = fast + slow;
        let f = a.facts.as_mut().unwrap();
        (f.cpu.fast, f.cpu.core) = ((0..n).map(|i| i < fast).collect(), (0..n as u16).collect());
        a.sample(Sample { cores: vec![50.0; n], board: Some(board()), procs: procs(), ..Default::default() });
        for size in [(110, 32), (120, 36), (200, 50)] {
            draw(&a, size);
        }
    }
}

/// Quitting with a refresh rate nobody confirmed puts the old one back first.
#[test]
fn quitting_does_not_keep_an_unconfirmed_refresh_rate() {
    let t = TempDir::new();
    let mut a = app(&t);
    let id = a.log.active()[0];
    a.keep = Some((vec![id], a.now + 10_000));
    a.act(Action::Quit);
    assert!(!a.quit && a.job.as_ref().is_some_and(|j| j.kind == JobKind::Undo), "it is put back first");
    a.update(Msg::Done(Box::default()));
    assert!(a.quit);
}

/// The numbers in PERF.md: `cargo test --release frame_time -- --ignored --nocapture`.
#[test]
#[ignore = "prints timings"]
fn frame_time() {
    let t = TempDir::new();
    let mut a = app(&t);
    for size in SIZES {
        for tab in [DASH, DOCTOR, CLEAN] {
            a.go(tab);
            settle(&mut a);
            let start = std::time::Instant::now();
            (0..500).for_each(|_| drop(draw(&a, size)));
            println!("{size:?} tab {tab}: {:.0} us", start.elapsed().as_micros() as f64 / 500.0);
        }
        a.go(DASH);
        for name in ["gamer", "default"] {
            a.use_layout(name);
            settle(&mut a);
            let start = std::time::Instant::now();
            (0..500).for_each(|_| drop(draw(&a, size)));
            println!("{size:?} layout {name}: {:.0} us", start.elapsed().as_micros() as f64 / 500.0);
        }

        // The 3D view while it turns: a new picture each time, and what of it goes to the terminal.
        a.go(XRAY);
        press(&mut a, "xa");
        let (mut time, mut out, mut old) = (std::time::Duration::ZERO, Vec::new(), draw(&a, size));
        for _ in 0..500 {
            a.now += 83;
            let start = std::time::Instant::now();
            let new = draw(&a, size);
            ratatui::backend::Backend::draw(&mut ratatui::backend::CrosstermBackend::new(&mut out), old.diff(&new).into_iter()).unwrap();
            time += start.elapsed();
            old = new;
        }
        println!("{size:?} 3D: {:.0} us, {} KB", time.as_micros() as f64 / 500.0, out.len() / 500_000);
        press(&mut a, "a3");
    }
}

/// A made-up result with a settings line, a function, a file and the system timer.
fn investigation() -> crate::core::investigate::Report {
    use crate::core::investigate::Confidence;
    use crate::core::investigate::findings::{self, Edit, Place, Spot, tests::*};
    use crate::core::investigate::watch::{Rewrite, Seen, Total};
    let mut bar = item("Status Bar", 40);
    (bar.cpu, bar.cpu_peak, bar.wakes, bar.watts, bar.beats) = (0.8, 4.0, 1900.0, Some(0.4), vec![beat(2.0, 0.7)]);
    let mut feed = item("Feed", 41);
    (feed.cpu, feed.wakes, feed.watts, feed.beats) = (0.5, 900.0, Some(0.2), vec![beat(1.0, 0.4)]);
    let mut browser = item("Browser", 42);
    (browser.cpu, browser.wakes, browser.gpu, browser.seen, browser.watts) = (0.6, 5200.0, 3.0, Seen::Minimised, Some(1.1));
    let mut sync = item("Cloud Drive", 43);
    sync.write = 1.6e6;
    sync.rewrites = vec![Rewrite { path: r"D:\home\casey\Cloud\state.db".into(), times: 40, size: 5 * MB }];
    let mut r = recording(vec![bar, feed, browser, sync]);
    r.total = Total { cpu: 4.0, wakes: 9600.0, timer: Some((1.0, 15.6)), processes: 212, cores: 22, ..Default::default() };
    let mut list = findings::find(&r, &Default::default(), None, false);
    let place = |spot, label: &str, line, excerpt: &str, reason: &str| Place {
        spot,
        label: label.into(),
        file: None,
        line: Some(line),
        excerpt: excerpt.into(),
        reason: reason.into(),
        score: 1.0,
    };
    for f in &mut list {
        match (f.app.as_str(), f.cadence) {
            ("Status Bar", Some(_)) => {
                let why = "`update_interval: 2000` is 2 s, the measured rhythm.";
                f.place = Some(place(Spot::Config, r"~\.config\statusbar\config.yaml, line 32", 32, "    update_interval: 2000", why));
                f.others =
                    vec![place(Spot::Config, r"~\.config\statusbar\config.yaml, line 81", 81, "", "`poll: 2` is 2 s, in another widget")];
                f.confidence = Confidence::Likely;
                f.saving = Some("Estimate: 10000 instead of 2000 saves about 80% of it, 0.6% CPU and 0.3 W.".into());
                f.edit = Some(Edit {
                    file: r"C:\Apps\none.yaml".into(),
                    line: 32,
                    old: "    update_interval: 2000".into(),
                    new: "    update_interval: 10000".into(),
                    what: ("2000".into(), "10000".into()),
                });
            }
            ("Feed", Some(_)) => {
                let why = "61% of its processor time was spent in this line.";
                f.place = Some(place(Spot::Function, "Feed.Disk.Refresh, feed.cs line 214", 214, "foreach (var f in all) Read(f);", why));
            }
            _ => {}
        }
    }
    let (summary, wakers) = findings::summary(&r);
    crate::core::investigate::Report { at: NOW, summary, wakers, findings: list, recording: r, thinking: 2.0, ..Default::default() }
}

#[test]
fn investigate() {
    use crate::core::investigate::Step;
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(DOCTOR);
    press(&mut a, "I");
    settle(&mut a);
    check("investigate-start", &a);
    // Every choice can be turned, also backwards.
    press(&mut a, "↓→→→");
    press(&mut a, "↓ ↓ ");
    let all = text(&draw(&a, (120, 36)));
    assert!(all.contains("1 minute") && all.matches("[■]").count() == 2 && all.contains("Never what is in a file"), "{all}");
    press(&mut a, "\x1b");

    start(&mut a, JobKind::Investigate, 0.4, "watching every program");
    (a.probe.open, a.probe.seconds, a.probe.about, a.probe.deep) = (true, 120, "the whole PC".into(), true);
    a.probe_step(Step::Watching(0.4, 212));
    settle(&mut a);
    a.now = START + 20_004;
    a.tick();
    check("investigate-running", &a);
    // Enter keeps what was seen, esc drops it.
    press(&mut a, "\n");
    assert!(a.job.as_ref().unwrap().ctl.cancelled());
    a.probe_done(investigation(), true);
    a.job = None;
    settle(&mut a);
    check("investigate-result", &a);
    press(&mut a, "↓");
    a.probe_step(Step::Asking);
    assert_eq!((a.probe.sel, a.scroll), (1, 0));
    press(&mut a, "↑e");
    settle(&mut a);
    check("investigate-export", &a);
    press(&mut a, "\x1b");
    // The file is gone, so nothing can be edited, and no window opens.
    a.probe.sel = a.probe.report.as_ref().unwrap().findings.iter().position(|f| f.edit.is_some()).unwrap();
    press(&mut a, "f");
    assert!(a.modal.is_none());
    // The beat on the board, bright at its start and dark in between.
    press(&mut a, "x");
    assert_eq!(a.tab, XRAY);
    let bright = a.beat().unwrap().1;
    a.now += 1_500;
    assert!(bright == 1.0 && a.beat().unwrap().1 < 0.2);
    a.now += 500;
    assert_eq!(a.beat().unwrap().1, 1.0);
    a.probe.pulse = Some(a.now);
    check("investigate-beat", &a);
    a.cfg.look.reduce_motion = true;
    a.now += 1_500;
    assert_eq!((a.beat().unwrap().1, a.beat().unwrap().2), (1.0, None));
    press(&mut a, "\x1b");
    assert!(a.tab == DOCTOR && a.probe_shown());
    press(&mut a, "\x1b");
    assert!(!a.probe_shown());
    // The last result comes back from the window.
    press(&mut a, "Il");
    assert!(a.probe_shown());
}

/// Free memory: nothing is ticked by itself, apps are asked, and only a stubborn one can be ended.
#[test]
fn free_memory() {
    use super::freeram::{State, View};
    use crate::core::freeram::{Item, Step, Window};
    use crate::core::sampler::Ram;
    let t = TempDir::new();
    let mut a = app(&t);
    let item = |name: &str, i: u32, mb: u64, window, document, used: Option<i64>| Item {
        name: name.into(),
        path: format!(r"C:\Apps\{name}\app.exe"),
        // Numbers no process has, because Windows only gives multiples of four.
        procs: vec![(i * 4 + 1, 1)],
        mem: mb * MB,
        window,
        document,
        used: used.map(|s| NOW - s),
    };
    let items = vec![
        item("Browser", 1, 5400, Window::Own, Some(false), Some(20)),
        item("Code Editor", 2, 1130, Window::Own, Some(true), Some(900)),
        item("Chat", 3, 920, Window::Own, None, None),
        item("Cloud Drive", 4, 123, Window::None, Some(false), None),
        item("Photos", 5, 110, Window::Store, Some(false), None),
        item("Music", 6, 92, Window::None, None, Some(7500)),
    ];
    let ram = |used: f64| Ram { used: (used * GB as f64) as u64, cache: 7 * GB, total: 32 * GB };
    a.open(Modal::Ram(Box::new(View::new(3, items, ram(22.7)))));
    settle(&mut a);
    check("free-memory", &a);
    a.now += 1000;
    let view = |a: &App| {
        let Some(Modal::Ram(v)) = &a.modal else { panic!("the window is gone") };
        v.rows.iter().map(|r| (r.ticked, r.state.clone())).collect::<Vec<_>>()
    };
    press(&mut a, "\n");
    assert!(view(&a).iter().all(|r| *r == (false, State::Open)), "nothing was ticked for the user");
    // With a window it is asked first. Without one it cannot be ticked.
    press(&mut a, "x");
    assert!(a.ram.is_none());
    press(&mut a, " ↓ ↓↓ ↓ ");
    assert_eq!(view(&a).iter().map(|r| r.0).collect::<Vec<_>>(), [true, true, false, false, false, false]);
    press(&mut a, "\n");
    assert_eq!(view(&a)[1], (false, State::Asked));
    if let Some(Modal::Ram(v)) = &mut a.modal {
        (v.before, v.sel) = (Some(ram(22.7)), 1);
    }
    // Late news from an older window changes nothing.
    a.update(Msg::Ram(2, Step::Closed(0, ram(1.0))));
    assert_eq!(view(&a)[0].1, State::Asked);
    a.update(Msg::Ram(3, Step::Closed(0, ram(18.1))));
    a.update(Msg::Ram(3, Step::Settled(ram(17.6))));
    a.update(Msg::Ram(3, Step::Stays(1, "still open after 10 s. It may be asking you to save, so look at its window".into())));
    settle(&mut a);
    check("free-memory-result", &a);
    // The end of a task needs its own yes, and esc leads back.
    a.now += 1000;
    press(&mut a, "x");
    assert!(matches!(&a.modal, Some(Modal::Confirm(c)) if matches!(c.then, Then::EndApp(..))));
    a.update(Msg::Ram(3, Step::Settled(ram(17.5))));
    press(&mut a, "\x1b");
    assert_eq!(view(&a)[1].1, State::Stays("still open after 10 s. It may be asking you to save, so look at its window".into()));
    press(&mut a, "x");
    a.now += 1000;
    press(&mut a, "y");
    assert!(view(&a).len() == 6 && a.ram.is_none(), "and so does the answer");
    press(&mut a, "\x1b");
    assert!(a.modal.is_none());
}

/// Readings one second apart, each the one the tests use with a change.
fn watched(a: &mut App, change: impl Fn(u64, &mut SysSample)) {
    a.live.clear();
    a.monitor.log.clear();
    for i in 0..30 {
        a.now = START + i * 1000;
        let mut sys = SysSample { limit_pct: 100.0, ..reading(i as i32, 22.4) };
        change(i, &mut sys);
        let board = Board { fan_rpm: Some(2400), ..board() };
        a.sample(Sample { sys, procs: procs(), board: Some(board), ..Default::default() });
    }
    a.now += 10;
    a.tick();
}

#[test]
fn monitor() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "/m");
    assert!(!a.monitor.open && a.filter == "m", "typing");
    press(&mut a, "\x1b4m");
    watched(&mut a, |i, s| s.gpu = [8.0, 30.0, 61.0][i as usize / 5 % 3]);
    assert!(a.monitor.open && a.detail.load(Relaxed) && a.sampling.load(Relaxed));
    check("monitor", &a);
    let quiet = text(&draw(&a, (120, 36)));
    assert!(quiet.contains("no alarms") && quiet.contains("rpm") && !quiet.contains("SETTINGS"));

    // It moves by one pixel a step, and by a whole second with less motion.
    let same = |a: &mut App, ms: u64| {
        let old = draw(a, (120, 36));
        a.now += ms;
        draw(a, (120, 36)) == old
    };
    a.now = a.now / 1000 * 1000 + 10;
    assert!(same(&mut a, 30) && !same(&mut a, 20));
    a.cfg.look.reduce_motion = true;
    a.now = a.now / 1000 * 1000 + 10;
    assert!(same(&mut a, 980) && !same(&mut a, 20));
    let mut b = Buffer::empty(Rect::new(0, 0, 120, 36));
    assert_eq!(frame(&a, &mut b).1, Some(a.now / 1000 * 1000 + 1000));
    a.cfg.look.reduce_motion = false;

    // Keys and clicks for the screens behind it do nothing. Help works, esc goes back to where it was.
    press(&mut a, "fsMc3\n ↓");
    assert!(a.monitor.open && a.modal.is_none() && a.job.is_none() && a.tab == CLEAN);
    press(&mut a, "?");
    assert!(matches!(a.modal, Some(Modal::Help(_))));
    press(&mut a, "\x1b");
    assert!(a.monitor.open && a.modal.is_none());
    press(&mut a, "\x1b");
    a.tick();
    assert!(!a.monitor.open && a.tab == CLEAN && !a.sampling.load(Relaxed));
    press(&mut a, "mm");
    assert!(!a.monitor.open);
    press(&mut a, "M");
    assert!(matches!(a.modal, Some(Modal::Scenes(_))));
}

#[test]
fn monitor_alarm() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "m");
    watched(&mut a, |i, s| {
        s.cpu = 30.0 + i as f32 * 2.0;
        s.gpu = 70.0;
        s.temp_c = Some(70.0 + i as f32);
    });
    check("monitor-alarm", &a);
    let ink = |a: &App| draw(a, (120, 36)).content.iter().filter(|c| c.bg == a.theme.pink || c.bg == a.theme.amber).count();
    let lit = ink(&a);
    a.now += 500;
    assert!(lit > 10 && ink(&a) == 0, "blinks");
    a.cfg.look.reduce_motion = true;
    assert!(ink(&a) > 10, "stays lit");

    // One place for two temperatures, but no alarm gets lost.
    watched(&mut a, |_, s| (s.temp_c, s.gpu_temp) = (Some(92.0), Some(93.0)));
    let both = text(&draw(&a, (80, 24)));
    assert!(both.contains("! GPU TEMP HIGH · PC TEMP HIGH") && both.contains("GPU · PC 92°"), "{both}");

    // A PC without sensors: no guesses.
    watched(&mut a, |_, s| (s.temp_c, s.gpu_temp, s.gpu_power, s.cpu_w, s.nvidia, s.blind) = (None, None, None, None, None, true));
    a.monitor.fan = None;
    assert_eq!(text(&draw(&a, (120, 36))).matches("n/a").count(), 5);
    for depth in [Depth::None, Depth::C16] {
        a.depth = depth;
        draw(&a, (80, 24));
    }
}

/// Draws the screen, so that the mouse knows what is where, and sends some keys or one mouse event.
fn seen(a: &mut App, size: (u16, u16)) {
    a.hits = frame(a, &mut Buffer::empty(Rect::new(0, 0, size.0, size.1))).0;
}

fn with(a: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    a.key(KeyEvent::new(code, modifiers));
}

fn mouse(a: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
    seen(a, (120, 36));
    a.update(Msg::Input(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })));
}

/// A new layout reads the settings file again. Without this, a personal build brings its own look.
fn plain(a: &mut App) {
    a.set_config("look", "icons", "plain");
    a.set_config("look", "clock", "12");
}

#[test]
fn shipped_layouts() {
    let t = TempDir::new();
    let mut a = app(&t);
    plain(&mut a);
    for name in ["minimal", "gamer"] {
        for (tab, screen) in [(DASH, "dashboard"), (XRAY, "xray")] {
            a.use_layout(name);
            assert_eq!((a.cfg.dash.layout.as_str(), a.layout_problem.is_none()), (name, true));
            a.event = None;
            a.go(tab);
            settle(&mut a);
            a.now += 5_000;
            settle(&mut a);
            check(&format!("layout-{name}-{screen}"), &a);
        }
    }
    // The heat map brings its legend, also when the layout has none.
    press(&mut a, "h");
    assert!(text(&draw(&a, (120, 36))).contains("n/a: no sensor"));
    press(&mut a, "h");
    // The readings of X-RAY are taken on the Dashboard only for a panel that shows them.
    a.go(DASH);
    a.tick();
    assert!(a.detail.load(Relaxed));
    a.reset_layout();
    a.tick();
    assert!(!a.detail.load(Relaxed) && a.cfg.dash.layout == "default");
}

#[test]
fn arranging_starts_from_what_is_on_the_screen() {
    use crate::core::layout::{Surface, Widget, all_fit, collision, from_screen, to_screen};
    let t = TempDir::new();
    let mut a = app(&t);
    for (w, h) in (100..=240).step_by(7).flat_map(|w| (30..=70).map(move |h| (w, h))) {
        let area = Rect::new(1, 3, w - 2, h - 4);
        for mascot in [true, false] {
            a.cfg.look.mascot = mascot;
            let shown = super::screens::dashboard::places(&a, area, true);
            let v = from_screen(shown.clone(), Surface::Dash, area);
            assert!((0..v.len()).all(|i| collision(&v, i).is_none()) && all_fit(&v, Surface::Dash, area), "{w} {h} {v:?}");
            // Medi may be left out, everything else is there and within two steps of where it was.
            for (show, r) in shown.iter().filter(|x| x.0 != Widget::Medi) {
                let p = v.iter().find(|p| p.show == *show).unwrap_or_else(|| panic!("{w} {h} {show:?}"));
                let now = to_screen(area, Surface::Dash, p.at);
                assert!(now.x.abs_diff(r.x) <= 4 && now.y.abs_diff(r.y) <= 6, "{w} {h} {show:?} {r:?} {now:?}");
            }
        }
    }
}

#[test]
fn panels_are_arranged_with_keys() {
    let t = TempDir::new();
    let mut a = app(&t);
    plain(&mut a);
    let big = (120, 36);
    seen(&mut a, (80, 24));
    press(&mut a, "e");
    assert!(a.edit.is_none() && a.event.as_ref().unwrap().0.contains("larger"), "stacked panels have no place to move to");
    seen(&mut a, big);
    press(&mut a, "e");
    settle(&mut a);
    check("arrange", &a);
    // A panel on top of another one cannot stay there, and esc leaves everything as it was.
    seen(&mut a, big);
    press(&mut a, "→→\n");
    assert!(a.event.as_ref().unwrap().0.contains("GPU is in the way"));
    press(&mut a, "\x1b");
    assert!(a.edit.is_none() && a.cfg.dash.layout == "default" && !a.paths.layouts().exists());
    // Smaller with shift, but not smaller than it can be read.
    seen(&mut a, big);
    press(&mut a, "e");
    (0..30).for_each(|_| with(&mut a, KeyCode::Left, KeyModifiers::SHIFT));
    assert!(a.event.as_ref().unwrap().0.contains("at least"));
    // Remove Medi's neighbour, add a panel there, and save under a name.
    press(&mut a, "\n");
    with(&mut a, KeyCode::BackTab, KeyModifiers::NONE);
    press(&mut a, "xa");
    assert!(matches!(a.modal, Some(Modal::Widgets(0))));
    settle(&mut a);
    check("arrange-add", &a);
    seen(&mut a, big);
    let at = a.addable().iter().position(|i| i.id == "power").unwrap();
    a.modal = Some(Modal::Widgets(at));
    press(&mut a, "\n");
    assert!(a.modal.is_none(), "{:?}", a.event);
    // Tabs and other keys do not lose the work by accident.
    press(&mut a, "3q");
    assert!(a.edit.is_some() && a.tab == DASH && !a.quit);
    press(&mut a, "s");
    a.now += 1000;
    press(&mut a, "gamer\n");
    assert!(a.modal.is_some(), "a shipped name is taken");
    (0..5).for_each(|_| with(&mut a, KeyCode::Backspace, KeyModifiers::NONE));
    press(&mut a, "work\n");
    assert!(a.modal.is_none() && a.edit.is_none() && a.cfg.dash.layout == "work", "{:?}", a.event);
    let text = std::fs::read_to_string(a.paths.layouts().join("work.toml")).unwrap();
    assert!(text.contains("\"power\"") && !text.contains("\"medi\"") && !text.contains("xray = ["), "{text}");
    let b = self::text(&draw(&a, big));
    assert!(b.contains("─ POWER ─") && b.contains("the whole PC"), "{b}");
    // It is there at the next start, and once it has a name, s asks nothing.
    let mut n = App::new(a.paths.clone(), config::load(&a.paths).0, None);
    assert_eq!((&n.layout, &n.layout_problem), (&a.layout, &None));
    seen(&mut a, big);
    press(&mut a, "exs");
    assert!(a.edit.is_none() && a.layout != n.layout, "{:?} {:?}", a.event, a.edit.is_none());
    // A file with a mistake stops nothing, and is not overwritten by what the user arranges next.
    std::fs::write(a.paths.layouts().join("work.toml"), "dashboard = [").unwrap();
    n.reload_config();
    assert!(n.layout == Default::default() && n.layout_problem.is_some());
    n.sample(Sample { cores: vec![1.0; 4], procs: procs(), board: Some(board()), ..Default::default() });
    seen(&mut n, big);
    press(&mut n, "es");
    assert!(matches!(n.modal, Some(Modal::Type(_))));
    // Resetting always works, also from here.
    n.modal = None;
    press(&mut n, "r");
    assert!(n.edit.is_none() && n.cfg.dash.layout == "default" && n.layout_problem.is_none());
}

#[test]
fn panels_are_arranged_with_the_mouse() {
    let (down, drag, up) =
        (MouseEventKind::Down(MouseButton::Left), MouseEventKind::Drag(MouseButton::Left), MouseEventKind::Up(MouseButton::Left));
    let t = TempDir::new();
    let mut a = app(&t);
    plain(&mut a);
    a.use_layout("minimal");
    let place = |a: &App, i| a.hits.iter().rev().find(|h| h.1 == Hit::Panel(i)).unwrap().0;
    seen(&mut a, (120, 36));
    let (cpu, apps) = (place(&a, 0), place(&a, 3));
    // A click on a title does nothing, and a drag of a row is no drag of the panel.
    mouse(&mut a, down, (apps.x + 5, apps.y));
    mouse(&mut a, up, (apps.x + 5, apps.y));
    mouse(&mut a, down, (apps.x + 5, apps.y + 4));
    mouse(&mut a, drag, (apps.x + 9, apps.y + 9));
    assert!(a.edit.is_none() && a.sel[DASH] > 0);
    // The upper edge of the list down, its lower edge up: no, the title moves it, and here it cannot go.
    mouse(&mut a, down, (cpu.x + 5, cpu.y));
    mouse(&mut a, drag, (cpu.x + 5, cpu.y + 6));
    assert!(a.edit.is_some());
    seen(&mut a, (120, 36));
    assert!(place(&a, 0).y > cpu.y);
    mouse(&mut a, up, (cpu.x + 5, cpu.y + 6));
    seen(&mut a, (120, 36));
    assert!(place(&a, 0) == cpu && a.event.as_ref().unwrap().0.contains("went back"), "{:?}", a.event);
    // The lower edge makes it smaller, and the room can be used by moving the tile.
    mouse(&mut a, down, (apps.x + 5, apps.bottom() - 1));
    mouse(&mut a, drag, (apps.x + 5, apps.bottom() - 9));
    mouse(&mut a, up, (apps.x + 5, apps.bottom() - 9));
    seen(&mut a, (120, 36));
    let small = place(&a, 3);
    assert!(small.height + 6 <= apps.height && (small.x, small.y, small.width) == (apps.x, apps.y, apps.width), "{small:?}");
    // Tabs do not throw the work away.
    mouse(&mut a, down, (24, 1));
    assert!(a.tab == DASH && a.edit.is_some());
    press(&mut a, "\x1b");
    seen(&mut a, (120, 36));
    assert_eq!(place(&a, 3), apps);
    // The column of X-RAY, and what it looks like while it is arranged.
    a.go(XRAY);
    a.event = None;
    settle(&mut a);
    seen(&mut a, (120, 36));
    press(&mut a, "e");
    // Without room for the column it says so, instead of a list that ignores the keys.
    let small = self::text(&draw(&a, (100, 30)));
    assert!(small.contains("larger to go on arranging"), "{small}");
    seen(&mut a, (120, 36));
    (0..12).for_each(|_| with(&mut a, KeyCode::Up, KeyModifiers::SHIFT));
    press(&mut a, "\na");
    let at = a.addable().iter().position(|i| i.id == "pulse").unwrap();
    a.modal = Some(Modal::Widgets(at));
    a.now += 1000;
    seen(&mut a, (120, 36));
    press(&mut a, "\n");
    settle(&mut a);
    check("arrange-xray", &a);
}

#[test]
fn layouts_show_before_they_are_chosen() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(SETTINGS);
    a.sel[SETTINGS] = super::screens::settings::options().iter().position(|o| o.key == ("dash", "layout")).unwrap();
    press(&mut a, "\n");
    assert!(matches!(a.modal, Some(Modal::Layouts(0))));
    a.go(DASH);
    press(&mut a, "↓");
    assert!(a.layout.dash.is_some() && a.cfg.dash.layout == "default");
    settle(&mut a);
    check("layouts", &a);
    press(&mut a, "\x1b");
    assert!(a.layout.dash.is_none(), "esc keeps the old one");
    a.pick_layout();
    a.now += 1000;
    press(&mut a, "↓↓\n");
    assert_eq!(a.cfg.dash.layout, "gamer");
}

#[test]
fn battery_and_sleep() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.scan = None;
    press(&mut a, "Z");
    assert!(a.nap_shown() && a.nap.loading && text(&draw(&a, (80, 24))).contains("Reading what Windows"));
    // Nothing was read yet, so no key may do anything.
    press(&mut a, "fA\n");
    assert!(a.modal.is_none() && a.job.is_none());
    a.set_sleep(sample::troubled().sleep.unwrap());
    settle(&mut a);
    check("battery-sleep", &a);
    a.update(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    settle(&mut a);
    a.move_by(3);
    check("battery-sleep-week", &a);
    press(&mut a, "\n");
    settle(&mut a);
    let page = text(&draw(&a, (120, 36)));
    assert!(page.contains("DEVICES THAT CAN WAKE THIS PC") && page.contains("Wake History Count - 1"), "{page}");
    a.modal = None;
    // Fixes are only offered, and only what woke the PC for nothing is ticked.
    press(&mut a, "f");
    let Some(Modal::Preview(p)) = &a.modal else { panic!() };
    assert!(p.rows.iter().filter(|r| r.0).count() == 1 && a.job.is_none());
    a.modal = None;
    a.update(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(!a.nap_shown());
    // A PC without a battery that never slept, and one where only the battery is known.
    let taken = NOW;
    for (i, s) in [
        crate::core::sleep::Sleep {
            battery: None,
            levels: vec![],
            capacity: vec![],
            timers: None,
            locked: None,
            ..sample::troubled().sleep.unwrap()
        },
        crate::core::sleep::Sleep { taken, ..Default::default() },
        crate::core::sleep::Sleep { taken, battery: Some(Default::default()), ..Default::default() },
    ]
    .into_iter()
    .enumerate()
    {
        a.nap = Default::default();
        press(&mut a, "Z");
        a.set_sleep(s);
        settle(&mut a);
        if i == 0 {
            check("battery-sleep-desktop", &a);
        }
        SIZES.iter().for_each(|s| drop(draw(&a, *s)));
    }
}

/// A made-up run of Triage Mark, `k` times the reference PC.
fn mark(days: i64, k: f64) -> crate::core::mark::Mark {
    use crate::core::mark::{Mark, Temps, Test, VERSION};
    let v = [
        36.4, 427.0, 287.0, 755.0, 260.0, 178.0, 61.0, 34.0, 24.0, 97.0, 3400.0, 6700.0, 2900.0, 5100.0, 71.0, 1240.0, 230.0, 980.0,
        14_800.0, 262.0,
    ];
    let parts = Test::ALL.into_iter().zip(v).map(|(t, v)| (t, if t == Test::MemLatency { v / k } else { v * k })).collect();
    let steps = |kb: u32| match kb {
        0..=48 => 1.1,
        49..=2048 => 3.4 + kb as f32 / 2000.0,
        2049..=24_576 => 14.0 + kb as f32 / 2400.0,
        _ => 97.0,
    };
    let map = (2..18).flat_map(|p| [1u32 << p, 3 << (p - 1)]).take_while(|kb| *kb <= 128 << 10).map(|kb| (kb, steps(kb))).collect();
    let warm = |cpu, gpu| Temps { cpu: Some(cpu), gpu: Some(gpu), drive: Some(44.0) };
    Mark {
        time: NOW - days * DAY,
        version: VERSION,
        parts,
        map,
        on_ac: true,
        plan: "x".into(),
        mode: "Balanced".into(),
        start: warm(46.0, 41.0),
        hottest: warm(83.0, 67.0),
        card: "RTX 4060".into(),
        ..Default::default()
    }
}

#[test]
fn triage_mark() {
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "K");
    assert!(a.mark.open && a.tab == BENCH, "from every tab");
    press(&mut a, "\x1b7K");
    settle(&mut a);
    assert!(a.mark_shown());
    check("mark-start", &a);
    let battery = crate::core::mark::Mark { on_ac: false, ..mark(9, 0.7) };
    a.history.marks = vec![mark(40, 0.97), mark(21, 0.98), battery, mark(3, 0.96), mark(0, 1.0)];
    a.mark.base = Some(mark(21, 0.98));
    settle(&mut a);
    check("mark", &a);
    // A small window has three views.
    let small = |a: &App| text(&draw(a, (80, 24)));
    for word in ["Path tracer", "MEMORY LATENCY", "not comparable: one run was on battery", "Path tracer"] {
        assert!(small(&a).contains(word), "{word}\n{}", small(&a));
        press(&mut a, "⇥");
    }
    // Something went wrong: no number, and the reason.
    let last = a.history.marks.last_mut().unwrap();
    last.parts.retain(|p| p.0 != crate::core::mark::Test::Pack && p.0.group() != crate::core::mark::Group::Graphics);
    last.wrong = vec![crate::core::mark::Test::Pack];
    let s = text(&draw(&a, (120, 36)));
    assert!(s.contains("wrong result") && s.contains("n/a") && s.contains("not comparable"), "{s}");
    // Any key stops a run and does nothing else, and it is not paused.
    start(&mut a, JobKind::Mark, 0.4, "measuring memory read");
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("Any key stops it") && small(&a).contains("Any key stops it"));
    a.held = true;
    press(&mut a, " ");
    assert!(!a.job.as_ref().unwrap().ctl.cancelled(), "the key that started it is still down");
    a.held = false;
    press(&mut a, "1");
    assert!(a.job.as_ref().unwrap().ctl.cancelled() && a.tab == BENCH);
    a.update(Msg::Done(Box::new(Finished { mark: Some(Err(crate::core::mark::KEY.into())), ..Default::default() })));
    settle(&mut a);
    assert!(a.job.is_none() && text(&draw(&a, (120, 36))).contains("ended early"));
    press(&mut a, "\x1b");
    assert!(!a.mark_shown() && a.tab == BENCH);
}

/// No folder of this PC is looked at or compressed: without a channel nothing starts.
#[test]
fn folder_press() {
    use crate::core::changes::Kind;
    use crate::core::ops::Progress;
    use crate::core::shrink::{Folder, Look};
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "F");
    settle(&mut a);
    assert!(a.tab == FOLDERS && text(&draw(&a, (80, 24))).contains("LOOK NOW"));
    press(&mut a, "\n");
    a.update(Msg::Looking(r"D:\Games\Moon Colony 2".into(), 0.4));
    a.now += 2_000;
    let busy = text(&draw(&a, (120, 36)));
    assert!(busy.contains("LOOKING AT YOUR FOLDERS") && busy.contains(r"D:\Games\Moon Colony 2"));
    let one = |p: &str, days: i64, bytes: u64, save: u64| Folder {
        path: p.into(),
        bytes: bytes * MB,
        fit: bytes * MB * 9 / 10,
        files: 812,
        used: a.clock - days * 86_400,
        save: save * MB,
    };
    let l = Look {
        time: a.clock,
        days: 30,
        folders: vec![
            one(r"D:\Games\Moon Colony 2", 212, 48_300, 17_900),
            one(r"D:\Games\Rally Legends", 95, 22_100, 6_400),
            one(r"C:\Dev\old-engine", 64, 9_800, 5_200),
            one(r"C:\Tools\cad-suite-2023", 410, 6_100, 2_700),
            one(r"C:\Work\survey-data", 41, 2_300, 1_500),
        ],
        seen: 240,
        denied: 0,
    };
    a.update(Msg::Looked(Some(Box::new(l.clone()))));
    settle(&mut a);
    assert!(a.message.text.contains("5 folders nobody uses"), "{}", a.message.text);
    press(&mut a, "↓↓ ↑");
    settle(&mut a);
    check("press", &a);
    // A click takes one out or puts it back.
    a.hits = frame(&a, &mut Buffer::empty(Rect::new(0, 0, 120, 36))).0;
    let row = a.hits.iter().find(|h| h.1 == Hit::View(2)).unwrap().0;
    click(&mut a, row.x + 9, row.y);
    settle(&mut a);
    press(&mut a, "\n");
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("COMPRESS 5 FOLDERS?"));
    press(&mut a, "\n");
    assert!(a.tab == FOLDERS && a.job.as_ref().is_some_and(|j| j.kind == JobKind::Shrink && j.steps == 5));
    a.update(Msg::Step(Progress::Now(r"D:\Games\Moon Colony 2".into())));
    a.update(Msg::Step(Progress::Bytes(l.folders[0].fit)));
    a.update(Msg::Step(Progress::Done(Outcome::ok(r"Compressed Games\Moon Colony 2", "17.1 GB smaller", 17_500 * MB))));
    let half = a.job.as_ref().unwrap().part;
    assert!((0.5..0.6).contains(&half), "{half}");
    a.update(Msg::Step(Progress::Now(r"D:\Games\Rally Legends".into())));
    a.now += 1_400 - a.now % 1_400 + 300;
    a.now += 2_800;
    check("press-running", &a);
    // Esc asks first, and a finished folder leaves the list.
    press(&mut a, "\x1b");
    assert!(matches!(a.modal, Some(Modal::Confirm(_))) && !a.job.as_ref().unwrap().ctl.cancelled());
    press(&mut a, "\x1b");
    let kind =
        Kind::Packed { label: r"Compressed Games\Moon Colony 2".into(), dir: l.folders[0].path.clone(), count: 700, bytes: 17_500 * MB };
    let mut log = changes::Log::open(a.paths.changes(), "test".into());
    log.add(a.clock, "folder press", kind).unwrap();
    let outcomes = vec![Outcome::ok(r"Compressed Games\Moon Colony 2", "17.1 GB smaller", 17_500 * MB)];
    a.update(Msg::Done(Box::new(Finished { outcomes, ..Default::default() })));
    settle(&mut a);
    assert!(a.message.text.contains("1 folder") && a.message.text.contains("17.1 GB"), "{}", a.message.text);
    assert_eq!(a.press.look.as_ref().unwrap().folders.len(), 4);
    assert!(text(&draw(&a, (120, 36))).contains("1 folder compressed · 17.1 GB saved so far"));
    press(&mut a, "U");
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("700 files · 17.1 GB saved"));
    press(&mut a, "\x1b");
    settle(&mut a);
    // Never again: it leaves the list and goes into the settings.
    press(&mut a, "n");
    assert!(a.cfg.shrink.never.len() == 1 && a.press.look.as_ref().unwrap().folders.len() == 3);
    press(&mut a, "s→");
    assert!(a.cfg.shrink.strong() && a.cfg.shrink.days == 60);
    press(&mut a, "\x1b");
    assert!(a.tab == DASH);
    // The question that comes once a week.
    a.press.look = Some(l);
    a.ask_press();
    settle(&mut a);
    let q = text(&draw(&a, (120, 36)));
    assert!(q.contains("COMPRESS WHAT YOU DO NOT USE?") && q.contains("Moon Colony 2 · last used 7 months ago"), "{q}");
    press(&mut a, "r");
    assert!(a.tab == FOLDERS && a.job.is_none());
}

/// Never a real run: without a channel to the app nothing starts, and all numbers are made up.
#[test]
fn auto_tuner() {
    use crate::core::changes::Kind;
    use crate::core::model::Change;
    use crate::core::settings::Value;
    use crate::core::tune::{Diff, Goal, News, Report, Round, Shift, Trial};
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "P");
    settle(&mut a);
    assert!(a.tab == TUNER);
    check("tune", &a);
    // The dial turns, also by mouse, and a list nobody sees is left alone.
    press(&mut a, "→");
    settle(&mut a);
    assert!(text(&draw(&a, (80, 24))).contains("up to 12% of the speed"));
    press(&mut a, "kfcs");
    assert!(a.tab == TUNER && a.modal.is_none() && a.job.is_none());
    a.update(Msg::Input(Event::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE))));
    press(&mut a, "\n");
    assert!(a.job.as_ref().is_some_and(|j| j.kind == JobKind::Tune));
    let shift = |by| Shift { by, off: 0.4 };
    let diff = |s, h, w| Diff { speed: shift(s), heat: Some(shift(h)), watts: Some(shift(w)) };
    let list = [
        ("Power mode: Best performance", diff(1.1, 2.4, 8.0), false),
        ("Power mode: Best power efficiency", diff(-14.2, -9.0, -31.0), false),
        ("Processor boost: efficient", diff(0.4, -9.6, -24.0), true),
        ("Processor boost: efficient, aggressive", diff(0.2, 0.7, 1.0), false),
        ("Energy preference: 0 (all for speed)", diff(2.3, 0.4, 1.5), true),
        ("Energy preference: 60", diff(-3.9, -1.0, -3.0), false),
    ];
    let trials: Vec<Trial> = list.iter().map(|(n, diff, kept)| Trial { name: n.to_string(), diff: *diff, kept: *kept }).collect();
    let mut base = (100.0, 88.0, 61.0);
    for (i, x) in trials.iter().take(4).enumerate() {
        a.update(Msg::Tune(News::Now(x.name.clone(), i as f32 / 7.0 + 0.1)));
        let d = x.diff;
        let new = (base.0 + d.speed.by, base.1 + d.heat.unwrap().by, base.2 * (1.0 + d.watts.unwrap().by / 100.0));
        for on in [false, true, true, false, false, true, true, false] {
            let r = if on { new } else { base };
            let wave = (a.tune_points() * 7 % 5) as f64 / 5.0;
            let r = Round { speed: r.0 + wave * 0.8, temp: Some((r.1 + wave) as f32), watts: Some((r.2 + wave) as f32) };
            a.update(Msg::Tune(News::Point(r, on)));
        }
        if x.kept {
            base = new;
        }
        a.update(Msg::Tune(News::Judged(x.clone())));
    }
    a.now += 5_000 - a.now % 1000;
    a.tick();
    check("tune-running", &a);
    // Other tabs can be used meanwhile. Esc asks first.
    press(&mut a, "3");
    assert!(a.tab == DOCTOR && a.job.is_some());
    press(&mut a, "P\x1b");
    assert!(matches!(a.modal, Some(Modal::Confirm(_))) && !a.job.as_ref().unwrap().ctl.cancelled());
    press(&mut a, "\x1b");
    let boost = Setting::Processor { plan: crate::win::power::BALANCED.into(), id: crate::win::power::BOOST.into(), ac: true };
    let change = Change {
        label: "Processor boost when plugged in".into(),
        setting: boost,
        new: Value::Dword(3),
        new_text: "efficient".into(),
        old_text: "aggressive".into(),
    };
    let r = Report {
        time: a.clock,
        goal: Goal::Both,
        seconds: 900,
        trials,
        proof: Some(diff(2.4, -10.8, -23.0)),
        before: Round::default(),
        after: Round::default(),
        changes: vec![change],
    };
    a.update(Msg::Done(Box::new(Finished { tune: Some(Ok(r.clone())), ..Default::default() })));
    settle(&mut a);
    a.now += 3_000;
    assert!(a.job.is_none() && a.message.text.contains("11 °C cooler, 2% faster, 23% less power"), "{}", a.message.text);
    check("tune-result", &a);
    // Keeping it is a normal change.
    press(&mut a, "\n");
    assert!(a.job.as_ref().is_some_and(|j| j.kind == JobKind::Apply && j.steps == 1) && !a.tune.fresh);
    a.update(Msg::Done(Box::default()));
    // The end of a run that found nothing, and of one that was stopped.
    a.tune.report = Some(Report { changes: vec![], proof: None, ..r });
    assert!(text(&draw(&a, (80, 24))).contains("NOTHING HELPED"));
    settle(&mut a);
    press(&mut a, "r");
    assert!(a.tune.report.is_none());
    start(&mut a, JobKind::Tune, 0.4, "x");
    a.update(Msg::Done(Box::new(Finished { tune: Some(Err("You stopped it".into())), ..Default::default() })));
    settle(&mut a);
    assert!(text(&draw(&a, (80, 24))).contains("ended early. You stopped it"));
    // A scene has settings of its own.
    let kind = Kind::Setting {
        label: "x".into(),
        setting: Setting::PowerPlan,
        old: Value::Absent,
        new: Value::Dword(1),
        old_text: String::new(),
        new_text: String::new(),
    };
    a.log.add(1, &crate::core::scene::title("quiet"), kind).unwrap();
    press(&mut a, "\n");
    assert!(a.job.is_none() && a.tab == TUNER);
    press(&mut a, "\x1b");
    assert!(a.tab == DOCTOR, "back to the tab before it");
}

fn click(a: &mut App, column: u16, row: u16) {
    let e = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE };
    a.update(Msg::Input(Event::Mouse(e)));
}

fn picture(a: &mut App) {
    let mut b = Buffer::empty(Rect::new(0, 0, 80, 24));
    let hits = frame(a, &mut b).0;
    a.set_hits(hits);
}

/// The place where "esc" was may belong to "run again", or to the switch of a startup program.
#[test]
fn a_second_click_on_esc_starts_and_switches_nothing() {
    let t = TempDir::new();
    let mut a = app(&t);
    let stop = Err("You stopped it".to_string());
    for (tab, kind) in [(BENCH, Some(JobKind::Bench)), (BENCH, Some(JobKind::Mark)), (STARTUP, None), (CLEAN, None), (BENCH, None)] {
        (a.job, a.modal, a.mark.open, a.tab) = (None, None, false, tab);
        a.now += 5000;
        match kind {
            Some(JobKind::Mark) => a.open_mark(),
            Some(_) => {}
            None => a.act(Action::Help),
        }
        if let Some(k) = kind {
            start(&mut a, k, 0.3, "x");
        }
        picture(&mut a);
        a.now += 1000;
        let r = a.hits.iter().rev().find(|h| h.1 == Hit::Esc).expect("a button that goes back").0;
        click(&mut a, r.x + 1, r.y);
        if let Some(j) = &a.job {
            assert!(j.ctl.cancelled(), "{kind:?}");
            // It takes a while to stop.
            a.now += 3000;
            let mark = (kind == Some(JobKind::Mark)).then(|| stop.clone());
            a.update(Msg::Done(Box::new(Finished { mark, ..Default::default() })));
        }
        picture(&mut a);
        a.now += 300;
        click(&mut a, r.x + 1, r.y);
        assert!(
            a.job.is_none() && a.modal.is_none() && !a.quit,
            "{tab} {kind:?} job {:?} modal {} {:?}",
            a.job.as_ref().map(|j| j.kind),
            a.modal.is_some(),
            a.message.text
        );
    }
    // After a moment the new button works.
    a.now += 1000;
    let r = a.hits.iter().find(|h| h.1 == Hit::Do(Action::Bench)).unwrap().0;
    click(&mut a, r.x + 1, r.y);
    assert_eq!(a.job.as_ref().map(|j| j.kind), Some(JobKind::Bench));
}

/// A key that stops a test and stays down, or is pressed once more, neither quits nor hides the result.
#[test]
fn stopping_a_test_does_not_leave_triage() {
    let t = TempDir::new();
    let mut a = app(&t);
    let send = |a: &mut App, c, kind| a.update(Msg::Input(Event::Key(KeyEvent::new_with_kind(c, KeyModifiers::NONE, kind))));
    for c in [KeyCode::Char('q'), KeyCode::Esc, KeyCode::Char(' ')] {
        a.open_mark();
        start(&mut a, JobKind::Mark, 0.3, "x");
        a.now += 5000;
        send(&mut a, c, KeyEventKind::Press);
        assert!(a.job.as_ref().unwrap().ctl.cancelled());
        let end = Finished { mark: Some(Err("You stopped it".into())), ..Default::default() };
        a.update(Msg::Done(Box::new(end)));
        // Still down.
        for _ in 0..40 {
            a.now += 33;
            send(&mut a, c, KeyEventKind::Press);
        }
        assert!(!a.quit && a.job.is_none() && a.mark_shown(), "{c:?} held");
        send(&mut a, c, KeyEventKind::Release);
        // Pressed again and again until it stopped.
        start(&mut a, JobKind::Mark, 0.3, "x");
        a.now += 5000;
        send(&mut a, c, KeyEventKind::Press);
        send(&mut a, c, KeyEventKind::Release);
        a.update(Msg::Done(Box::new(Finished { mark: Some(Err("You stopped it".into())), ..Default::default() })));
        a.now += 200;
        send(&mut a, c, KeyEventKind::Press);
        send(&mut a, c, KeyEventKind::Release);
        assert!(!a.quit && a.job.is_none() && a.mark_shown(), "{c:?} twice");
        for _ in 0..if c == KeyCode::Char(' ') { 0 } else { 20 } {
            a.now += 150;
            send(&mut a, c, KeyEventKind::Press);
            send(&mut a, c, KeyEventKind::Release);
        }
        assert!(!a.quit && a.mark_shown(), "{c:?} tapped for three seconds");
        a.now += 5000;
    }
    // Later it means what it says.
    send(&mut a, KeyCode::Char('q'), KeyEventKind::Press);
    assert!(a.quit);
}

#[test]
fn a_terminal_that_fails_for_a_moment_does_not_end_triage() {
    let bad = || Err::<(), _>(std::io::Error::other("busy"));
    let mut lost = 0;
    assert!((0..100).all(|_| matches!(super::patient(&mut lost, bad()), Ok(None))));
    assert!(super::patient(&mut lost, bad()).is_err(), "it stays away");
    assert!(matches!(super::patient(&mut lost, Ok(1)), Ok(Some(1))));
}

/// Windows can take a minute for a report. The user does not have to wait for it, also not with the
/// panel open that says that esc stops the scan.
#[test]
fn esc_stops_a_scan_at_once() {
    let t = TempDir::new();
    for panel in [false, true] {
        let mut a = app(&t);
        a.go(DOCTOR);
        start(&mut a, JobKind::Scan, 0.0, "x");
        let ctl = a.job.as_ref().unwrap().ctl;
        if panel {
            a.toggle_panel();
        }
        press(&mut a, "\x1b");
        assert!(ctl.cancelled() && a.job.is_none() && !a.panel.0 && !a.quit, "{panel}");
        a.tick();
        assert!(a.message.text.contains("cancelled"), "{}", a.message.text);
        // A new one can start, and tapping esc again does not end it by accident.
        a.now += 5000;
        press(&mut a, "s");
        assert!(a.job.as_ref().is_some_and(|j| !j.ctl.cancelled()));
    }
    // From another tab the scan goes on, as the message says.
    let mut a = app(&t);
    start(&mut a, JobKind::Scan, 0.0, "x");
    press(&mut a, "7\x1b");
    a.tick();
    assert!(a.job.is_some() && a.message.text.contains("press 3"), "{}", a.message.text);
}

/// Thousands of keys and clicks in any order, on every screen and size: nothing may crash, and a key that
/// only looks around may not quit. `TRIAGE_STEPS` makes it longer.
#[test]
fn any_order_of_keys_and_clicks_is_fine() {
    let steps = std::env::var("TRIAGE_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
    let keys: Vec<KeyCode> = "0123456789abdefghijklmnprstuvwxzBFIKLMPRSTUWZ?/+-, "
        .chars()
        .map(KeyCode::Char)
        .chain([KeyCode::Esc, KeyCode::Enter, KeyCode::Tab, KeyCode::BackTab, KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right])
        .chain([KeyCode::Home, KeyCode::End, KeyCode::PageUp, KeyCode::PageDown, KeyCode::Backspace, KeyCode::Esc])
        .collect();
    let t = TempDir::new();
    for seed in 1..=4u64 {
        let mut a = app(&t);
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut roll = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 20) as usize % n
        };
        let mut last = std::collections::VecDeque::new();
        for _ in 0..steps {
            let (w, h) = SIZES[roll(SIZES.len())];
            a.small = false;
            a.page = h as usize - 12;
            let mut b = Buffer::empty(Rect::new(0, 0, w, h));
            let hits = frame(&a, &mut b).0;
            a.set_hits(hits);
            a.now += [40, 400, 1200][roll(3)];
            a.tick();
            if a.press_busy() && a.job.is_none() && roll(5) == 0 {
                a.update(Msg::Looked(None));
            }
            // What a yes, or a switch of Windows, does is tested on its own, and never on a real PC.
            let real = a.tab == SETTINGS && a.modal.is_none()
                || matches!(a.modal, Some(Modal::Confirm(_) | Modal::Lab(_) | Modal::Ram(_) | Modal::Preview(_) | Modal::Export { .. }));
            let what = match roll(8) {
                0 if a.job.is_some() => {
                    let scan = a.job.as_ref().is_some_and(|j| j.kind == JobKind::Scan);
                    a.update(if scan { Msg::ScanDone(None) } else { Msg::Done(Box::default()) });
                    "the job ends".to_string()
                }
                0 | 1 => {
                    let (column, row) = (roll(w as usize) as u16, roll(h as usize) as u16);
                    let on = a.hits.iter().rev().find(|(r, _)| r.contains((column, row).into())).map(|h| h.1);
                    if real && !matches!(on, None | Some(Hit::Esc | Hit::Tab(_)))
                        || matches!(on, Some(Hit::Key(_) | Hit::Yes))
                        || on == Some(Hit::Do(Action::Quit))
                    {
                        continue;
                    }
                    click(&mut a, column, row);
                    format!("click {column} {row} {on:?}")
                }
                _ => {
                    let k = keys[roll(keys.len())];
                    if real
                        && matches!(k, KeyCode::Enter | KeyCode::Left | KeyCode::Right | KeyCode::Char(_))
                        && !matches!(k, KeyCode::Char('0'..='9'))
                    {
                        continue;
                    }
                    if matches!(a.modal, Some(Modal::Page(_))) && matches!(k, KeyCode::Char(_)) {
                        continue;
                    }
                    a.update(Msg::Input(Event::Key(KeyEvent::new(k, KeyModifiers::NONE))));
                    a.update(Msg::Input(Event::Key(KeyEvent::new_with_kind(k, KeyModifiers::NONE, KeyEventKind::Release))));
                    format!("{k:?}")
                }
            };
            last.push_back(format!("tab {} {what}", a.tab));
            if last.len() > 12 {
                last.pop_front();
            }
            assert!(!a.quit, "seed {seed}: {last:?}");
        }
        // Esc leads out of everything, and never out of Triage.
        for _ in 0..25 {
            a.now += 2000;
            a.tick();
            if a.job.as_ref().is_some_and(|j| j.ctl.cancelled()) {
                a.update(Msg::Done(Box::default()));
            }
            if a.press_busy() && a.job.is_none() {
                a.update(Msg::Looked(None));
            }
            a.update(Msg::Input(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))));
            a.update(Msg::Input(Event::Key(KeyEvent::new_with_kind(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Release))));
        }
        assert!(
            !a.quit && a.modal.is_none() && !a.monitor.open && a.tab < WIDGETS && a.edit.is_none() && !a.panel.0,
            "seed {seed}: modal {} monitor {} edit {} panel {} tab {} {last:?}",
            a.modal.is_some(),
            a.monitor.open,
            a.edit.is_some(),
            a.panel.0,
            a.tab
        );
    }
}

/// Before the first check, the screen says what is gathered instead of a percentage that stands still.
#[test]
fn preparing_shows_every_step() {
    use crate::core::prepare::Tell;
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(DOCTOR);
    start(&mut a, JobKind::Scan, 0.0, "starting");
    let say = |a: &mut App, wait: u64, t: Tell| {
        a.now += wait;
        a.update(Msg::Scan(crate::core::scan::Event::Say(t)));
    };
    for (name, wait, note) in [
        ("Hardware and Windows settings", 400, "Core Ultra 9 185H · RTX 4060 Laptop · 32 GB RAM"),
        ("Programs", 0, "120 installed · 31 may start with Windows"),
        ("Battery use by app", 21_000, "14 apps"),
        ("Battery history", 2_000, "skipped: Windows needed more than 30 seconds"),
    ] {
        say(&mut a, 0, Tell::Step(name.into()));
        say(&mut a, wait, Tell::Note(note.into()));
    }
    let stage = "preparing and gathering data · What kept the PC busy in its sleep";
    a.update(Msg::Scan(crate::core::scan::Event::Stage(stage.into(), 0.03)));
    say(&mut a, 0, Tell::Step("What kept the PC busy in its sleep".into()));
    a.job.as_mut().unwrap().started = a.now + 4_000 - 28_000;
    a.now += 4_000 - a.now % 800;
    a.tab_at = 0;
    a.tick();
    let s = text(&draw(&a, (120, 36)));
    assert!(s.contains("PREPARING") && s.contains("Prepping and gathering data") && s.contains("14 apps · 21 s"), "{s}");
    assert!(!s.contains("3%") && !s.contains("LIVE WATCH"), "{s}");
    check("preparing", &a);
    // The first result ends it.
    a.view.states.insert("power_mode", CheckState::Running);
    let s = text(&draw(&a, (120, 36)));
    assert!(s.contains("SCANNING 3%") && !s.contains("Prepping"), "{s}");
}

/// What is measured must not be slowed down by it, and a scan uses it.
#[test]
fn preparing_makes_room_for_a_benchmark() {
    let t = TempDir::new();
    let mut a = app(&t);
    a.update(Msg::Prep(crate::core::prepare::Tell::Step("Battery history".into())));
    a.now += 3_000;
    assert!(text(&draw(&a, (120, 36))).contains("PREPARING"));
    press(&mut a, "w");
    settle(&mut a);
    assert!(text(&draw(&a, (120, 36))).contains("Battery history · "));
    a.update(Msg::Prepared(Err("stopped".into())));
    assert!(a.prep.now.is_none() && !a.prep.ready);
    a.update(Msg::Prepared(Ok(())));
    assert!(text(&draw(&a, (120, 36))).contains("battery and sleep reports are ready"));
    for (kind, stops) in [(JobKind::Scan, false), (JobKind::Bench, true)] {
        let ctl = a.prep.pretend();
        a.job = None;
        a.start(kind, "x");
        assert_eq!(ctl.cancelled(), stops);
    }
}

/// The window draws every screen, with Medi in more pixels than a cell has, and only what changes.
#[test]
fn the_window() {
    for retro in [false, true] {
        in_a_window(retro);
    }
}

fn in_a_window(retro: bool) {
    let t = TempDir::new();
    let mut a = app(&t);
    a.window = true;
    press(&mut a, "\n");
    a.touched = false;
    settle(&mut a);
    let mut font = crate::win::window::Font::new(24, retro).unwrap();
    let (cell, grid) = (font.cell, font.grid);
    let size = (cell.0 * 132 + 5, cell.1 * 40 + 7);
    let mut c = super::canvas::Canvas::new(size, cell, grid);
    let mut show = |a: &App, c: &mut super::canvas::Canvas| {
        let b = draw(a, c.cells());
        c.show(&b, &a.robots.borrow(), &a.theme, a.cfg.look.crt, &mut |s, bold, w| font.draw(s, bold, w))
    };
    let save = |name: &str, c: &super::canvas::Canvas| {
        if let Some(to) = std::env::var_os("TRIAGE_WINDOW_BMP") {
            let mut f = b"BM".to_vec();
            for v in [
                54 + c.px.len() as u32 * 4,
                0,
                54,
                40,
                size.0 as u32,
                (size.1 as i32).wrapping_neg() as u32,
                1 | 32 << 16,
                0,
                0,
                0,
                0,
                0,
                0,
            ] {
                f.extend(v.to_le_bytes());
            }
            std::fs::write(Path::new(&to).join(format!("{name}{}.bmp", if retro { "-retro" } else { "" })), [f, c.px.concat()].concat())
                .unwrap();
        }
    };
    assert_eq!(show(&a, &mut c), Some((0, 0, size.0, size.1)));
    let robot = a.robots.borrow()[0].cells.len();
    assert!(robot > 60, "{robot}");
    save("dash", &c);
    // Nothing moved but Medi, who is painted again.
    let d = show(&a, &mut c).unwrap();
    assert!(d.2 - d.0 <= 22 * cell.0 && d.3 - d.1 <= 9 * cell.1, "{d:?}");
    // A window on top of him wins, and nothing of him is left.
    press(&mut a, "?");
    settle(&mut a);
    show(&a, &mut c);
    save("help", &c);
    assert!(c.robots() > 60, "he is behind it, and as sharp as before");
    let mut fresh = super::canvas::Canvas::new(size, cell, grid);
    show(&a, &mut fresh);
    assert!(c.px == fresh.px, "the same as drawn from the start");
    for (key, name) in [("\x1b2", "xray"), ("3", "doctor"), ("4", "clean"), ("m", "monitor")] {
        press(&mut a, key);
        settle(&mut a);
        show(&a, &mut c);
        save(name, &c);
        let mut fresh = super::canvas::Canvas::new(size, cell, grid);
        show(&a, &mut fresh);
        assert!(c.px == fresh.px, "{name}");
    }
    a.cfg.look.crt = true;
    let start = std::time::Instant::now();
    assert_eq!(show(&a, &mut c), Some((0, 0, size.0, size.1)));
    println!("a whole picture: {:?}", start.elapsed());
}

/// A startup app shows as off as soon as that is written, and the next one can follow at once.
#[test]
fn a_switched_app_shows_at_once() {
    use crate::core::changes::{Kind, Log};
    let t = TempDir::new();
    let mut a = app(&t);
    a.go(STARTUP);
    let x = a.startup_items().iter().find(|x| x.on).copied().unwrap().clone();
    let c = super::app::startup_change(&x);
    let kind = Kind::Setting {
        label: c.label,
        setting: x.setting.clone(),
        old: x.on_value.clone(),
        new: c.new,
        old_text: "on".into(),
        new_text: "off".into(),
    };
    let on = |a: &App| a.startup_items().iter().find(|i| i.setting == x.setting).unwrap().on;
    let step = |a: &mut App, job, kind| {
        a.job = Some(Job {
            kind: job,
            ctl: Control::new(),
            started: 0,
            part: 0.0,
            stage: String::new(),
            done: vec![],
            steps: 1,
            bytes: (0, 0, 0),
            idle: (None, 0),
        });
        let id = Log::open(a.paths.changes(), "x".into()).add(1, "startup", kind).unwrap();
        a.update(Msg::Done(Box::default()));
        id
    };
    let of = step(&mut a, JobKind::Apply, kind);
    assert!(!on(&a));
    step(&mut a, JobKind::Undo, Kind::Undone { of });
    assert!(on(&a));
}

/// Keys that came while a picture was drawn are handled together, and a click waits for the next one.
#[test]
fn keys_do_not_pile_up() {
    use ratatui::crossterm::event::Event;
    let (tx, rx) = std::sync::mpsc::channel();
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 0, row: 0, modifiers: KeyModifiers::NONE };
    let key = || Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    [key(), key(), Event::Mouse(click), key()].into_iter().for_each(|e| tx.send(Msg::Input(e)).unwrap());
    let mut waiting = None;
    let mut next = || (super::more(&rx, &mut waiting), waiting.is_some());
    assert_eq!([next(), next(), next(), next(), next()], [(true, true), (true, true), (false, true), (true, true), (false, false)]);
}

/// How long the processor needs for each screen in a large window, in milliseconds:
/// `cargo test --release how_fast -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn how_fast() {
    use std::time::Instant;
    let t = TempDir::new();
    let mut a = app(&t);
    a.window = true;
    let mut font = crate::win::window::Font::new(24, true).unwrap();
    let mut c = super::canvas::Canvas::new((2560, 1570), font.cell, font.grid);
    let area = Rect::new(0, 0, c.cells().0, c.cells().1);
    println!("screen     tick+layout (mid, worst)   pixels (mid, worst)   everything new");
    let at = Instant::now();
    (0..100).for_each(|i| _ = std::hint::black_box(super::pixel::medi_alone(&a.theme, super::pixel::Mood::Idle, i * 16, 4)));
    println!("Medi {:.2}", at.elapsed().as_secs_f64() * 10.0);
    for tab in 0..10 {
        a.go(tab);
        let (mut first, mut times) = (0.0, vec![]);
        for i in 0..150 {
            a.now += 16;
            let at = Instant::now();
            a.tick();
            let mut b = Buffer::empty(area);
            super::frame(&a, &mut b);
            let layout = at.elapsed();
            let at = Instant::now();
            c.show(&b, &a.robots.borrow(), &a.theme, a.cfg.look.crt, &mut |s, bold, w| font.draw(s, bold, w));
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            times.push((ms(layout), ms(at.elapsed())));
            if i == 149 {
                let robots = a.robots.borrow();
                let at = Instant::now();
                c.show(&b, &robots, &a.theme, !a.cfg.look.crt, &mut |s, bold, w| font.draw(s, bold, w));
                first = ms(at.elapsed());
            }
        }
        let of = |f: fn(&(f64, f64)) -> f64| {
            let mut v: Vec<f64> = times.iter().map(f).collect();
            v.sort_by(f64::total_cmp);
            (v[v.len() / 2], v[v.len() - 1])
        };
        let (l, p) = (of(|x| x.0), of(|x| x.1));
        println!("{tab:<10} {:>8.2} {:>8.2}          {:>8.2} {:>8.2}       {first:>8.2}", l.0, l.1, p.0, p.1);
    }
}

#[test]
fn desktop_widgets() {
    use crate::core::gadget::{ALL, Gadget, Opt, choice, shown};
    let t = TempDir::new();
    let mut a = app(&t);
    press(&mut a, "D");
    settle(&mut a);
    assert!(a.tab == WIDGETS && !a.cfg.widget.on);
    check("widgets-all", &a);
    // Switching one on while all are hidden shows it.
    press(&mut a, "↓↓");
    check("widgets-cpu", &a);
    a.sel[WIDGETS] = 13;
    check("widgets-watcher", &a);
    a.sel[WIDGETS] = 2;
    press(&mut a, " ");
    assert!(a.cfg.widget.on && shown(&a.cfg).contains(&Gadget::Cpu));
    let look = choice(&a.cfg, Some(Gadget::Cpu), Opt::Look);
    press(&mut a, "l");
    assert_ne!(choice(&a.cfg, Some(Gadget::Cpu), Opt::Look), look);
    press(&mut a, " ");
    assert!(a.cfg.widget.on && !shown(&a.cfg).contains(&Gadget::Cpu));

    // Every row has a picture at every size, and each option that is shown can be clicked.
    for i in 0..=ALL.len() {
        a.sel[WIDGETS] = i;
        for size in SIZES {
            let s = text(&draw(&a, size));
            let title = if i == 0 { "ALL WIDGETS" } else { ALL[i - 1].title };
            assert!(
                s.contains(title) && s.contains("space  SHOW") | s.contains("space  HIDE") && s.contains("Size"),
                "{title} {size:?}\n{s}"
            );
        }
    }
    a.sel[WIDGETS] = 0;
    let find = |a: &App, what: &str| {
        let s = text(&draw(a, (120, 36)));
        let (y, line) = s.lines().enumerate().find(|(_, l)| l.contains(what)).unwrap();
        (line[..line.find(what).unwrap()].chars().count() as u16, y as u16)
    };
    let (x, y) = find(&a, "New numbers");
    let before = a.cfg.widget.seconds;
    seen(&mut a, (120, 36));
    click(&mut a, x, y);
    assert_ne!(a.cfg.widget.seconds, before);
    assert!(a.sel[WIDGETS] == 0);
    let (x, y) = find(&a, "CLOCK");
    seen(&mut a, (120, 36));
    click(&mut a, x, y);
    assert!(a.sel[WIDGETS] == 15 && !shown(&a.cfg).contains(&Gadget::Clock), "a click on the name only chooses it");
}
