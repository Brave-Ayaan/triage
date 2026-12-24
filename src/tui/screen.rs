//! Puts finished pictures on the terminal: only what changed, in one piece, never blank between.

use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::buffer::{Buffer, Cell};
use ratatui::crossterm::queue;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::layout::Rect;
use std::io::{self, Write, stdout};
use windows::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE, WriteConsoleW};

/// Collects the text of one picture. Rust's own console output sends it in small parts, and the
/// terminal would show the steps in between.
#[derive(Default)]
struct Whole(Vec<u8>);

impl Write for Whole {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let bytes = std::mem::take(&mut self.0);
        if bytes.is_empty() {
            return Ok(());
        }
        let text: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
        // SAFETY: the handle belongs to the process and is not closed.
        let out = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }?;
        let mut rest = &text[..];
        while !rest.is_empty() {
            // Older consoles refuse more than 64 KB at once.
            let mut n = rest.len().min(30_000);
            if n < rest.len() && (0xD800..0xDC00).contains(&rest[n - 1]) {
                n -= 1;
            }
            let mut done = 0;
            // SAFETY: the slice and the out pointer are valid.
            if unsafe { WriteConsoleW(out, &rest[..n], Some(&mut done), None) }.is_err() || done == 0 {
                // Not a console, for example a pipe.
                let left = String::from_utf16_lossy(rest);
                return stdout().write_all(left.as_bytes()).and_then(|_| stdout().flush());
            }
            rest = &rest[(done as usize).min(rest.len())..];
        }
        Ok(())
    }
}

pub struct Screen {
    out: CrosstermBackend<Whole>,
    /// What the terminal shows.
    shown: Buffer,
    /// The next picture.
    pub next: Buffer,
}

/// A cell that differs from everything that can be drawn.
fn unknown(area: Rect) -> Buffer {
    Buffer::filled(area, Cell::new("\u{10FFFD}"))
}

impl Screen {
    pub fn new() -> Self {
        Screen { out: CrosstermBackend::new(Whole::default()), shown: Buffer::default(), next: Buffer::default() }
    }

    /// Follows the size of the terminal. True when it changed.
    pub fn fit(&mut self, w: u16, h: u16) -> bool {
        let area = Rect::new(0, 0, w, h);
        if self.next.area == area {
            return false;
        }
        self.next = Buffer::empty(area);
        self.repaint();
        true
    }

    /// Every cell is sent again with the next picture. The screen is not cleared before it, which
    /// is what makes other programs flash.
    pub fn repaint(&mut self) {
        self.shown = unknown(self.next.area);
    }

    pub fn show(&mut self) -> io::Result<()> {
        let new = self.shown.diff(&self.next);
        if !new.is_empty() {
            queue!(self.out, BeginSynchronizedUpdate)?;
            self.out.draw(new.into_iter())?;
            queue!(self.out, EndSynchronizedUpdate)?;
            Write::flush(&mut self.out)?;
        }
        self.shown.clone_from(&self.next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_only_changes_and_everything_after_a_resize() {
        let mut s = Screen::new();
        assert!(s.fit(10, 2) && !s.fit(10, 2));
        assert_eq!(s.shown.diff(&s.next).len(), 20);
        s.shown.clone_from(&s.next);
        assert!(s.shown.diff(&s.next).is_empty());
        s.next[(3, 1)].set_symbol("x");
        assert_eq!(s.shown.diff(&s.next).len(), 1);
        assert!(s.fit(12, 2));
        assert_eq!(s.shown.diff(&s.next).len(), 24);
    }
}
