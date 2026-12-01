//! The terminal layer for builtin pixel protocols: after ratatui flushed a
//! frame, [`ImageLayer::sync`] writes the escapes for pictures that are new
//! or moved and deletes kitty pictures that went away. It is the only code
//! that writes picture bytes, and it runs in the event loop's draw step,
//! never in the draw pass (rule 4).
//!
//! What is on screen is tracked as `(rect, key)`. A picture is written
//! once and stays: kitty keeps its placement; Sixel and iTerm2 pixels stay
//! because ratatui does not rewrite the half-block cells under them while
//! they are unchanged. When the picture goes away those cells change, so
//! ratatui overwrites the pixels; kitty pictures are deleted explicitly.
//! After a full redraw or a resize ([`ImageLayer::reset`]) everything is
//! written again.
//!
//! The cursor is saved and restored around each picture (`ESC 7` / `ESC
//! 8`), so ratatui's idea of where it is stays true.

use std::io::{self, Write};

use ratatui::layout::Rect;

use super::{kitty, ImageKey, ImagePlacement, ImageStore};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    rect: Rect,
    key: ImageKey,
    kitty_id: Option<u32>,
}

/// What the terminal shows besides ratatui's cells. See the [module
/// docs](self).
#[derive(Debug, Default)]
pub struct ImageLayer {
    shown: Vec<Shown>,
    area: Option<Rect>,
}

impl ImageLayer {
    /// Brings the screen in line with `placements` of a frame of size
    /// `area`; returns true if it wrote anything (the caller flushes).
    pub fn sync(
        &mut self,
        area: Rect,
        placements: &[ImagePlacement],
        store: &ImageStore,
        out: &mut impl Write,
    ) -> io::Result<bool> {
        let mut wrote = false;
        if self.area != Some(area) {
            // A resize cleared the screen; kitty keeps placements across
            // a clear, so they are deleted too.
            wrote |= self.reset(out)?;
            self.area = Some(area);
        }
        let want: Vec<(&ImagePlacement, &[u8], Option<u32>)> = placements
            .iter()
            .filter(|p| p.ready && !p.occluded && p.key.mode.builtin_pixels())
            .filter(|p| p.rect.intersection(area) == p.rect)
            .filter_map(|p| {
                let enc = store.get(&p.key)?;
                Some((p, enc.escape.as_deref()?, enc.kitty_id))
            })
            .collect();
        let mut keep = Vec::with_capacity(want.len());
        for s in std::mem::take(&mut self.shown) {
            if want
                .iter()
                .any(|(p, _, _)| p.rect == s.rect && p.key == s.key)
            {
                keep.push(s);
            } else if let Some(id) = s.kitty_id {
                out.write_all(&kitty::delete(id, s.key.mode.tmux))?;
                wrote = true;
            }
        }
        for (p, escape, kitty_id) in want {
            if keep.iter().any(|s| s.rect == p.rect && s.key == p.key) {
                continue;
            }
            if kitty_id.is_some() {
                // So the terminal restore deletes it even after a panic.
                crate::terminal::note_kitty_pictures(p.key.mode.tmux);
            }
            write!(out, "\x1b7\x1b[{};{}H", p.rect.y + 1, p.rect.x + 1)?;
            out.write_all(escape)?;
            out.write_all(b"\x1b8")?;
            wrote = true;
            keep.push(Shown {
                rect: p.rect,
                key: p.key,
                kitty_id,
            });
        }
        self.shown = keep;
        Ok(wrote)
    }

    /// Forgets what is shown (the screen was cleared), deleting kitty
    /// pictures; the next [`sync`](Self::sync) writes everything again.
    /// Returns true if it wrote anything.
    pub fn reset(&mut self, out: &mut impl Write) -> io::Result<bool> {
        let mut wrote = false;
        for s in std::mem::take(&mut self.shown) {
            if let Some(id) = s.kitty_id {
                out.write_all(&kitty::delete(id, s.key.mode.tmux))?;
                wrote = true;
            }
        }
        Ok(wrote)
    }

    /// Pictures on screen (tests).
    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.shown.len()
    }
}
