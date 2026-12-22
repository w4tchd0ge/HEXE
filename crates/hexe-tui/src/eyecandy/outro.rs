//! The start sign's way out. A picked project opens at once: the shell
//! takes input from its first frame. For [`OUTRO`] the startup screen's
//! last frame (the sign, the picker) fades out over it: first its
//! characters sink into the shell's background, then the shell's rise
//! out of it. A post-pass like the other effects: visual only, never in
//! the tree. It does not depend on `[ui] eyecandy` (the sign does not
//! either); reduced motion and terminals with 16 colours or none skip it.

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::theme::sign::{rgb_of, Kit, C};
use crate::theme::{Depth, Theme};

/// How long the startup screen takes to fade into the shell.
pub const OUTRO: Duration = Duration::from_millis(360);

/// The startup screen's last frame, fading out.
#[derive(Debug, Clone)]
pub struct Outro {
    from: Buffer,
    /// The first frame it was drawn over.
    pub(super) start: Option<Instant>,
}

impl Outro {
    /// Fades out of `from`.
    pub fn new(from: Buffer) -> Self {
        Self { from, start: None }
    }

    /// True once it is over at `now`.
    pub fn over(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|s| now.saturating_duration_since(s) >= OUTRO)
    }

    /// Draws it over `buf` (the shell's frame) as of `now`, leaving the
    /// cells in `keep` (pictures) alone.
    pub fn draw(&self, theme: &Theme, now: Instant, keep: &[Rect], buf: &mut Buffer) {
        let Some(start) = self.start else {
            return;
        };
        if buf.area != self.from.area || !matches!(theme.depth(), Depth::TrueColor | Depth::C256) {
            return;
        }
        let q = now.saturating_duration_since(start).as_secs_f32() / OUTRO.as_secs_f32();
        if q >= 1.0 {
            return;
        }
        // Smooth at both ends.
        let q = q * q * (3.0 - 2.0 * q);
        let kit = Kit::new(theme);
        let text = rgb_of(theme.text).unwrap_or(kit.peak);
        for at in buf.area.positions() {
            if keep.iter().any(|r| r.contains(at)) {
                continue;
            }
            let old = &self.from[at];
            let new = &mut buf[at];
            if *old == *new {
                continue;
            }
            let ground = rgb_of(new.bg).unwrap_or(kit.bg);
            let paint = |c: C| kit.out(c);
            if q < 0.5 {
                // The old character sinks into the new background.
                let k = q * 2.0;
                let fg = rgb_of(old.fg).unwrap_or(text).mix(ground, k);
                let bg = rgb_of(old.bg).unwrap_or(kit.bg).mix(ground, k);
                let (Some(fg), Some(bg)) = (paint(fg), paint(bg)) else {
                    continue;
                };
                *new = old.clone();
                new.set_fg(fg);
                new.set_bg(bg);
            } else {
                // The new one rises out of it.
                let k = (q - 0.5) * 2.0;
                let fg = ground.mix(rgb_of(new.fg).unwrap_or(text), k);
                if let Some(fg) = paint(fg) {
                    new.set_fg(fg);
                }
            }
        }
    }
}
