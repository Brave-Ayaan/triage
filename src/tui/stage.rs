//! Where the pictures go: a terminal, or a window of Triage's own.

use super::app::App;
use super::canvas::Canvas;
use super::screen::Screen;
use crate::win::window::{Font, Shared};
use ratatui::buffer::Buffer;
use ratatui::crossterm::terminal;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

pub enum Stage {
    Terminal(Screen),
    Window(Box<Painter>),
}

pub struct Painter {
    shared: Arc<Shared>,
    font: Font,
    letters: (i32, bool),
    /// The first picture is on the screen.
    on: bool,
    canvas: Canvas,
    next: Buffer,
    bar: Option<Color>,
}

impl Painter {
    pub fn new(shared: Arc<Shared>) -> Option<Self> {
        let letters = (shared.letters(), false);
        let font = Font::new(letters.0, false)?;
        let canvas = Canvas::new(shared.size(), font.cell, 0.0);
        Some(Painter { shared, font, letters, on: false, canvas, next: Buffer::default(), bar: None })
    }

    /// Follows the window: how large it is, and how large the letters are.
    fn size(&mut self, app: &App) -> (u16, u16) {
        let retro = app.cfg.look.window != "clean";
        self.shared.retro(retro);
        let letters = (self.shared.letters(), retro);
        if letters != self.letters
            && let Some(f) = Font::new(letters.0, retro)
        {
            (self.font, self.letters) = (f, letters);
            self.canvas.size = (0, 0);
        }
        self.shared.set_cell(self.font.cell);
        let size = self.shared.size();
        if (self.canvas.size, self.canvas.cell) != (size, self.font.cell) {
            self.canvas = Canvas::new(size, self.font.cell, self.font.grid);
        }
        self.canvas.cells()
    }

    fn show(&mut self, app: &App) {
        if self.bar != Some(app.theme.strip) {
            self.bar = Some(app.theme.strip);
            if let Color::Rgb(r, g, b) = app.theme.strip {
                self.shared.bar([r, g, b]);
            }
        }
        let font = &mut self.font;
        let mut dirty =
            self.canvas.show(&self.next, &app.robots.borrow(), &app.theme, app.cfg.look.crt, &mut |s, bold, w| font.draw(s, bold, w));
        let size = self.canvas.size;
        if self.shared.stale.swap(false, Relaxed) {
            dirty = Some((0, 0, size.0, size.1));
        }
        if !std::mem::replace(&mut self.on, true) && self.font.grid > 0.0 && !app.still() {
            self.switch(true);
        }
        if let Some(d) = dirty {
            self.shared.put(&self.canvas.px, size, d);
        }
    }
}

/// How long an old monitor takes to come on, and to go off.
const SWITCH: (u64, u64) = (420, 260);

impl Painter {
    /// A line of light that opens to the picture, or the picture that falls into a line and a dot.
    fn switch(&self, on: bool) {
        let size = self.canvas.size;
        let start = Instant::now();
        let length = if on { SWITCH.0 } else { SWITCH.1 } as f32;
        let mut px = vec![[0; 4]; self.canvas.px.len()];
        loop {
            let part = start.elapsed().as_millis() as f32 / length;
            if part >= 1.0 {
                break;
            }
            squeeze(&self.canvas.px, size, if on { part } else { 1.0 - part }, &mut px);
            self.shared.put(&px, size, (0, 0, size.0, size.1));
            std::thread::sleep(Duration::from_millis(8));
        }
        if !on {
            px.fill([0; 4]);
            self.shared.put(&px, size, (0, 0, size.0, size.1));
        }
    }
}

/// The picture of a monitor that is on by this share.
fn squeeze(from: &[[u8; 4]], (w, h): (usize, usize), part: f32, to: &mut [[u8; 4]]) {
    // First a dot becomes a line, then the line opens.
    let ease = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let (wide, tall) = (ease(part / 0.35), ease((part - 0.3) / 0.7));
    let (tw, th) = (((w as f32 * wide) as usize).clamp(4.min(w), w), ((h as f32 * tall) as usize).clamp(3.min(h), h));
    let (left, top) = ((w - tw) / 2, (h - th) / 2);
    // All the light is in fewer rows, so they are brighter.
    let white = ((1.0 - tall) * 255.0) as u32;
    to.fill([0; 4]);
    for y in 0..th {
        let row = &from[y * h / th * w..][..w];
        for (x, p) in to[(top + y) * w + left..][..tw].iter_mut().enumerate() {
            *p = row[x * w / tw].map(|c| (c as u32 + (255 - c as u32) * white / 255) as u8);
        }
    }
}

impl Stage {
    /// The app ends.
    pub fn off(&self, app: &App) {
        if let Stage::Window(p) = self
            && p.on
            && p.font.grid > 0.0
            && !app.still()
        {
            p.switch(false);
        }
    }

    pub fn is_window(&self) -> bool {
        matches!(self, Stage::Window(_))
    }

    pub fn size(&mut self, app: &App) -> io::Result<(u16, u16)> {
        match self {
            Stage::Terminal(_) => terminal::size(),
            Stage::Window(p) => Ok(p.size(app)),
        }
    }

    /// True when the size is a new one.
    pub fn fit(&mut self, w: u16, h: u16) -> bool {
        match self {
            Stage::Terminal(s) => s.fit(w, h),
            Stage::Window(p) => {
                let area = Rect::new(0, 0, w, h);
                p.next.area != area && (p.next = Buffer::empty(area), true).1
            }
        }
    }

    /// Everything is sent again. A window never loses its picture without saying so.
    pub fn repaint(&mut self) {
        if let Stage::Terminal(s) = self {
            s.repaint();
        }
    }

    pub fn next(&mut self) -> &mut Buffer {
        match self {
            Stage::Terminal(s) => &mut s.next,
            Stage::Window(p) => &mut p.next,
        }
    }

    pub fn show(&mut self, app: &App) -> io::Result<()> {
        match self {
            Stage::Terminal(s) => s.show(),
            Stage::Window(p) => {
                p.show(app);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_comes_on_from_a_line() {
        let from = vec![[10; 4]; 40 * 20];
        let mut to = from.clone();
        let mut lit = |part| {
            squeeze(&from, (40, 20), part, &mut to);
            (to.iter().filter(|p| **p != [0; 4]).count(), to[10 * 40 + 20][0])
        };
        assert_eq!(lit(0.0), (4 * 3, 255), "a dot");
        assert_eq!(lit(1.0), (800, 10), "the picture");
        assert!((0..=20).map(|i| lit(i as f32 / 20.0).0).is_sorted());
        squeeze(&[], (0, 0), 0.5, &mut []);
    }
}
