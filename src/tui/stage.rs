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

pub enum Stage {
    Terminal(Screen),
    Window(Box<Painter>),
}

pub struct Painter {
    shared: Arc<Shared>,
    font: Font,
    letters: i32,
    canvas: Canvas,
    next: Buffer,
    bar: Option<Color>,
}

impl Painter {
    pub fn new(shared: Arc<Shared>) -> Option<Self> {
        let letters = shared.letters();
        let font = Font::new(letters)?;
        shared.set_cell(font.cell);
        let canvas = Canvas::new(shared.size(), font.cell);
        Some(Painter { shared, font, letters, canvas, next: Buffer::default(), bar: None })
    }

    /// Follows the window: how large it is, and how large the letters are.
    fn size(&mut self) -> (u16, u16) {
        let letters = self.shared.letters();
        if letters != self.letters
            && let Some(f) = Font::new(letters)
        {
            (self.font, self.letters) = (f, letters);
            self.shared.set_cell(self.font.cell);
        }
        let size = self.shared.size();
        if (self.canvas.size, self.canvas.cell) != (size, self.font.cell) {
            self.canvas = Canvas::new(size, self.font.cell);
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
        if let Some(d) = dirty {
            self.shared.put(&self.canvas.px, size, d);
        }
    }
}

impl Stage {
    pub fn is_window(&self) -> bool {
        matches!(self, Stage::Window(_))
    }

    pub fn size(&mut self) -> io::Result<(u16, u16)> {
        match self {
            Stage::Terminal(_) => terminal::size(),
            Stage::Window(p) => Ok(p.size()),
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
