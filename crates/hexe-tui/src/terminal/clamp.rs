//! A ratatui backend that clamps the reported terminal size (QA-8).
//!
//! An absurd terminal size — a buggy multiplexer or a hostile `TIOCSWINSZ`
//! reporting e.g. 65535×65535 — makes ratatui allocate a cell buffer of
//! billions of cells. That allocation aborts the process with `SIGABRT`, which
//! no panic hook can catch, so the terminal is left raw and unrestored — the
//! one thing that must never happen. There is no way to recover *after* the
//! abort, so we prevent it: [`ClampedBackend`] caps the size ratatui ever sees
//! (and so ever allocates) at [`MAX_DIM`] per side. On a sane terminal the cap
//! never bites; on an absurd one the UI renders into the top-left and the app
//! stays alive and fully restorable.

use std::io::{self, Write};

use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};

/// Largest terminal side (columns or rows) hexe will allocate a buffer for.
/// A real terminal never approaches this; `1024×1024` is ~1M cells, drawn
/// promptly, while `65535×65535` (~4.3 billion) aborts on allocation.
pub const MAX_DIM: u16 = 1024;

/// Clamps `width`/`height` to [`MAX_DIM`] each, so no buffer or layout is ever
/// sized from an absurd terminal report.
pub fn clamp_dim(width: u16, height: u16) -> (u16, u16) {
    (width.min(MAX_DIM), height.min(MAX_DIM))
}

/// A [`CrosstermBackend`] whose reported size is clamped to [`MAX_DIM`] per
/// side. Every other operation forwards unchanged.
#[derive(Debug)]
pub struct ClampedBackend<W: Write> {
    inner: CrosstermBackend<W>,
}

impl<W: Write> ClampedBackend<W> {
    /// Wraps a writer in a size-clamping crossterm backend.
    pub fn new(writer: W) -> Self {
        Self {
            inner: CrosstermBackend::new(writer),
        }
    }
}

impl<W: Write> Write for ClampedBackend<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Write::flush(&mut self.inner)
    }
}

impl<W: Write> Backend for ClampedBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.inner.draw(content)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.inner.append_lines(n)
    }

    /// The terminal size, clamped so ratatui never allocates an absurd buffer.
    fn size(&self) -> io::Result<Size> {
        let size = self.inner.size()?;
        let (width, height) = clamp_dim(size.width, size.height);
        Ok(Size { width, height })
    }

    /// The window size, with columns/rows clamped to match [`size`](Self::size).
    fn window_size(&mut self) -> io::Result<WindowSize> {
        let mut ws = self.inner.window_size()?;
        let (width, height) = clamp_dim(ws.columns_rows.width, ws.columns_rows.height);
        ws.columns_rows = Size { width, height };
        Ok(ws)
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absurd_sizes_are_clamped_sane_sizes_are_not() {
        assert_eq!(clamp_dim(80, 24), (80, 24));
        assert_eq!(clamp_dim(500, 500), (500, 500));
        assert_eq!(clamp_dim(1024, 1024), (1024, 1024));
        assert_eq!(clamp_dim(65535, 65535), (MAX_DIM, MAX_DIM));
        assert_eq!(clamp_dim(10000, 200), (MAX_DIM, 200));
        assert_eq!(clamp_dim(0, 0), (0, 0));
        // The clamped cell count stays well under what aborts allocation.
        let (w, h) = clamp_dim(65535, 65535);
        assert!(u64::from(w) * u64::from(h) <= 1024 * 1024);
    }
}
