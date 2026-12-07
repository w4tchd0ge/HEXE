//! The terminal layer for builtin pixel protocols: after ratatui flushed a
//! frame, [`ImageLayer::sync`] writes the escapes for pictures that are new
//! or moved and deletes kitty pictures that went away. It is the only code
//! that writes picture bytes, and it runs in the event loop's draw step,
//! never in the draw pass (rule 4).
//!
//! What is on screen is tracked as `(rect, key)`. A picture is written
//! once and stays: kitty keeps its placement; Sixel and iTerm2 pixels stay
//! because ratatui does not rewrite the (blank, [`super::blank_under`])
//! cells under them while they are unchanged; a new picture in the same
//! cells is written over the old one. When a Sixel or iTerm2 picture goes
//! away, the cells it covered that no picture covers now are written
//! again from the frame ([`ImageLayer::take_repaint`]: they may not have
//! changed, run 4 R4-3); kitty pictures are deleted explicitly.
//! After a full redraw or a resize ([`ImageLayer::reset`]) everything is
//! written again.
//!
//! A placement whose encoding is not ready may carry the older encoding
//! the pane drew in its place ([`super::StalePicture`], audit D7): its
//! pixels are written at the rect it was drawn in, the part of them that
//! rect holds ([`super::Encoded::escape_for`]: cut off, never scaled),
//! tracked under its own key, and replaced when the new encoding lands.
//!
//! The cursor is saved and restored around each picture (`ESC 7` / `ESC
//! 8`), so ratatui's idea of where it is stays true.
//!
//! # kitty placeholders (renderer audit D4)
//!
//! A kitty picture shown through Unicode placeholders
//! ([`super::placeholder`]) has no place on screen of its own: the frame's
//! cells are the picture. All the layer does for it is transmit the image
//! with its virtual placement, and it does so **before** ratatui flushes
//! the frame that holds the cells ([`ImageLayer::sync_virtual`]), so the
//! terminal knows the image when it draws them. It is tracked by its key
//! and deleted by id when no frame shows it any more. Whether something
//! covers part of it does not matter: the covered cells are no
//! placeholders any more, the rest still show their part.
//!
//! The virtual placement is always the size in cells the picture was
//! encoded for, also while the picture stands in at a smaller rect
//! (renderer audit run 3, S3): the terminal fits a picture into the box
//! of its virtual placement, so another box would squeeze it. The frame
//! then holds only the placeholder cells of the part that is left, each
//! numbered with its own row and column, and the terminal draws exactly
//! those parts: cropped, at the old scale, and nothing is sent again.

use std::borrow::Cow;
use std::io::{self, Write};

use hexe_core::render::GraphicsProtocol;
use ratatui::layout::Rect;

use super::{kitty, Encoded, ImageKey, ImagePlacement, ImageStore, PartKey, StalePicture};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    rect: Rect,
    key: ImageKey,
    kitty_id: Option<u32>,
    /// The cells under it when it was written
    /// ([`ImagePlacement::under`]).
    under: u64,
}

/// A kitty image transmitted with a virtual placement (of `key`'s size in
/// cells).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Virtual {
    key: ImageKey,
    id: u32,
}

/// What the terminal shows besides ratatui's cells. See the [module
/// docs](self).
#[derive(Debug, Default)]
pub struct ImageLayer {
    shown: Vec<Shown>,
    virtuals: Vec<Virtual>,
    area: Option<Rect>,
    /// Cells to write again from the frame just flushed
    /// ([`Self::take_repaint`]).
    repaint: Vec<Rect>,
    /// iTerm2 pictures fill their cells exactly ([`Self::set_exact_box`]).
    exact_box: bool,
    /// The cell measured now ([`Self::set_cell`]).
    cell: Option<(u16, u16)>,
}

impl ImageLayer {
    /// A frame of another size: a resize cleared the screen; kitty keeps
    /// placements across a clear, so they are deleted too.
    fn resized(&mut self, area: Rect, out: &mut impl Write) -> io::Result<bool> {
        if self.area == Some(area) {
            return Ok(false);
        }
        let wrote = self.reset(out)?;
        self.area = Some(area);
        Ok(wrote)
    }

    /// Before a frame of size `area` is flushed: transmits the kitty
    /// images its placeholder cells show (virtual placements) and deletes
    /// the ones no placement shows any more; returns true if it wrote
    /// anything (the caller flushes, before the frame's cells go out).
    pub fn sync_virtual(
        &mut self,
        area: Rect,
        placements: &[ImagePlacement],
        store: &ImageStore,
        out: &mut impl Write,
    ) -> io::Result<bool> {
        let mut wrote = self.resized(area, out)?;
        // `(key, encoding)`, as in `sync`; covered or not. An older
        // picture standing in keeps its key, and with it its box: the
        // rect it is drawn in only decides which of its cells the frame
        // holds (S3).
        let want: Vec<(ImageKey, &Encoded)> = placements
            .iter()
            .filter_map(|p| match (&p.stale, p.ready) {
                (_, true) => Some((p.key, store.get(&p.key)?.as_ref())),
                (Some(s), false) if s.pixels => Some((s.key, s.enc.as_ref())),
                _ => None,
            })
            .filter(|(key, enc)| {
                key.mode.kitty_placeholders() && enc.escape.is_some() && enc.kitty_id.is_some()
            })
            .collect();
        let mut keep = Vec::with_capacity(want.len());
        for v in std::mem::take(&mut self.virtuals) {
            if want.iter().any(|(key, _)| *key == v.key) {
                keep.push(v);
            } else {
                out.write_all(&kitty::delete(v.id, v.key.mode.tmux))?;
                crate::terminal::forget_kitty_virtual(v.id);
                wrote = true;
            }
        }
        for (key, enc) in want {
            if keep.iter().any(|v| v.key == key) {
                continue;
            }
            let (Some(escape), Some(id)) = (enc.escape.as_deref(), enc.kitty_id) else {
                continue;
            };
            // So the terminal restore deletes it even after a panic.
            crate::terminal::note_kitty_virtual(id, key.mode.tmux);
            out.write_all(escape)?;
            wrote = true;
            keep.push(Virtual { key, id });
        }
        self.virtuals = keep;
        Ok(wrote)
    }

    /// Brings the screen in line with `placements` of a frame of size
    /// `area`; returns true if it wrote anything (the caller flushes).
    pub fn sync(
        &mut self,
        area: Rect,
        placements: &[ImagePlacement],
        store: &ImageStore,
        out: &mut impl Write,
    ) -> io::Result<bool> {
        self.repaint.clear();
        let mut wrote = self.resized(area, out)?;
        // What should be on screen: `(rect, key, encoding)`; the key is
        // the encoding's own (an older picture standing in keeps its key).
        // Then: its pixels are a part cut off the UI thread (run 4, R4-1);
        // it was made for another cell than the one now (R4-6: WezTerm
        // sizes an iTerm2 picture that keeps its aspect by its width, so
        // one made for a relatively narrower cell ran past its rows).
        // A stand-in carries itself (it makes its own escape: a part, a
        // Sixel made for another cell).
        type Want<'a> = (
            Rect,
            ImageKey,
            &'a Encoded,
            u64,
            Option<&'a StalePicture>,
            bool,
        );
        let want: Vec<Want<'_>> = placements
            .iter()
            .filter(|p| !p.occluded)
            .filter_map(|p| match (&p.stale, p.ready) {
                (_, true) => Some((
                    p.rect,
                    p.key,
                    store.get(&p.key)?.as_ref(),
                    p.under,
                    None,
                    false,
                )),
                (Some(s), false) if s.pixels => Some((
                    s.rect,
                    s.key,
                    s.enc.as_ref(),
                    p.under,
                    Some(s),
                    s.key.mode.cell != p.key.mode.cell,
                )),
                _ => None,
            })
            .filter(|(rect, key, enc, ..)| {
                key.mode.builtin_pixels()
                    && !key.mode.kitty_placeholders()
                    && enc.escape.is_some()
                    && rect.intersection(area) == *rect
            })
            .collect();
        let mut keep = Vec::with_capacity(want.len());
        let covers: Vec<Rect> = want.iter().map(|(rect, ..)| *rect).collect();
        // Stand-ins waiting for a part cut off the UI thread (run 4,
        // R4-1): an old picture at the same corner stays in their rect
        // until the part is written over it.
        let waiting: Vec<Rect> = placements
            .iter()
            .filter(|p| !p.occluded && p.part_wanted().is_some())
            .filter_map(|p| p.stale.as_ref().map(|s| s.rect))
            .collect();
        for s in std::mem::take(&mut self.shown) {
            // A Sixel or iTerm2 picture whose cells changed under it was
            // erased by the terminal: it is not on screen any more.
            if want.iter().any(|(rect, key, _, under, ..)| {
                *rect == s.rect && *key == s.key && *under == s.under
            }) {
                keep.push(s);
            } else if let Some(id) = s.kitty_id {
                out.write_all(&kitty::delete(id, s.key.mode.tmux))?;
                wrote = true;
            } else {
                // Run 4, R4-3: its cells may not have changed (blank under
                // the pixels, blank where it went), so ratatui left them
                // and the pixels with them. Those no picture covers now
                // are written again.
                let corner = s.rect.as_position();
                let mut kept = covers.clone();
                kept.extend(waiting.iter().filter(|w| w.as_position() == corner));
                self.repaint
                    .extend(uncovered(s.rect.intersection(area), &kept));
            }
        }
        for (rect, key, enc, under, stale, old_cell) in want {
            if keep.iter().any(|s| s.rect == rect && s.key == key) {
                continue;
            }
            // Only now (a write is due) is the escape made for the rect;
            // a large part was cut already.
            let escape = match stale {
                Some(s) if s.cut => {
                    let part = PartKey {
                        key,
                        cols: rect.width,
                        rows: rect.height,
                    };
                    store.part(&part).map(|p| Cow::Borrowed(p.as_slice()))
                }
                Some(s) => s.escape(),
                None => enc.escape_for(&key, rect.width, rect.height),
            };
            let Some(mut escape) = escape else {
                continue;
            };
            // Run 5, R5-2: also a picture made for another cell than the
            // one measured now (a stand-in while the new cell's render is
            // pending carries its own key, so `old_cell` cannot tell).
            let other_cell = old_cell || self.cell.is_some_and(|c| c != key.mode.cell);
            if (self.exact_box || other_cell) && key.mode.protocol == GraphicsProtocol::Iterm2 {
                if let Some(exact) = super::iterm2::exact_box(&escape) {
                    escape = Cow::Owned(exact);
                }
            }
            if enc.kitty_id.is_some() {
                // So the terminal restore deletes it even after a panic.
                crate::terminal::note_kitty_pictures(key.mode.tmux);
            }
            write!(out, "\x1b7\x1b[{};{}H", rect.y + 1, rect.x + 1)?;
            out.write_all(&escape)?;
            out.write_all(b"\x1b8")?;
            wrote = true;
            keep.push(Shown {
                rect,
                key,
                kitty_id: enc.kitty_id,
                under,
            });
        }
        self.shown = keep;
        Ok(wrote)
    }

    /// While the cell is being measured again after a resize (a font zoom
    /// may have changed it; renderer audit run 4, R4-6), iTerm2 pictures
    /// written are told to fill their cells exactly
    /// ([`super::iterm2::exact_box`]): a picture scaled for the old cell
    /// is stretched a little instead of running past its rect.
    pub fn set_exact_box(&mut self, exact: bool) {
        self.exact_box = exact;
    }

    /// The cell measured now: an iTerm2 picture made for another one is
    /// written to fill its cells exactly ([`Self::set_exact_box`]; run 5,
    /// R5-2: WezTerm lays such a picture out by its width, past its rect).
    pub fn set_cell(&mut self, cell: (u16, u16)) {
        self.cell = Some(cell);
    }

    /// True when a Sixel or iTerm2 picture is on screen: the next
    /// [`sync`](Self::sync) may ask for cells to be written again, so the
    /// caller keeps the frame it flushes.
    pub fn may_erase(&self) -> bool {
        self.shown.iter().any(|s| s.kitty_id.is_none())
    }

    /// The cells the last [`sync`](Self::sync) wants written again from
    /// the frame it followed (in rows): where a Sixel or iTerm2 picture
    /// went and no picture is now. Writing a cell erases the pixels over
    /// it; ratatui writes only cells that changed, and blank cells under
    /// a picture ([`super::blank_under`]) often stay the same.
    pub fn take_repaint(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.repaint)
    }

    /// Forgets what is shown (the screen was cleared), deleting kitty
    /// pictures; the next [`sync`](Self::sync) writes everything again.
    /// Returns true if it wrote anything.
    pub fn reset(&mut self, out: &mut impl Write) -> io::Result<bool> {
        let mut wrote = false;
        self.repaint.clear();
        for s in std::mem::take(&mut self.shown) {
            if let Some(id) = s.kitty_id {
                out.write_all(&kitty::delete(id, s.key.mode.tmux))?;
                wrote = true;
            }
        }
        for v in std::mem::take(&mut self.virtuals) {
            out.write_all(&kitty::delete(v.id, v.key.mode.tmux))?;
            crate::terminal::forget_kitty_virtual(v.id);
            wrote = true;
        }
        Ok(wrote)
    }

    /// Pictures on screen (tests).
    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.shown.len()
    }

    /// kitty images transmitted for placeholder cells (tests).
    #[cfg(test)]
    pub fn virtuals(&self) -> usize {
        self.virtuals.len()
    }
}

/// The cells of `rect` outside every rect of `covers`, as runs along its
/// rows.
fn uncovered(rect: Rect, covers: &[Rect]) -> Vec<Rect> {
    let mut out = Vec::new();
    for y in rect.top()..rect.bottom() {
        let mut run: Option<Rect> = None;
        for x in rect.left()..rect.right() {
            let at = ratatui::layout::Position::new(x, y);
            if covers.iter().any(|c| c.contains(at)) {
                out.extend(run.take());
            } else if let Some(r) = run.as_mut() {
                r.width += 1;
            } else {
                run = Some(Rect::new(x, y, 1, 1));
            }
        }
        out.extend(run);
    }
    out
}
