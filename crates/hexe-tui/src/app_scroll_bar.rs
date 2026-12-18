//! The app's side of the scroll bar (playtest A3): a press on a bar's thumb
//! captures the drag until release, a press on its track pages toward the
//! pointer. What a bar scrolls is told by its [`ScrollOwner`]: a pane is
//! scrolled through [`crate::tools::ToolView::scroll_pane`] exactly as the
//! wheel scrolls it (so every pane that takes the wheel takes the bar), the
//! overlay on top gets [`Action::ScrollTo`].
//!
//! **Capture.** [`Action::Drag`] carries the target the button went down on,
//! so a drag that began on a bar is taken here, before any overlay, mode or
//! tool sees it, whatever the pointer crosses on its way.
//!
//! The geometry is [`crate::ui::kit::scrollbar`]'s; this file only keeps the
//! grab and applies the offset.

use ratatui::layout::Rect;

use super::AppState;
use crate::action::{Action, MouseAt, ScrollDir};
use crate::hit::{HitMap, HitTarget, ScrollAxis, ScrollBar, ScrollOwner};
use crate::keymap::Mods;
use crate::tools::ToolCx;
use crate::ui::kit::scrollbar::{self, Press};

/// The scroll bars of the last frame and the drag in progress, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScrollBars {
    /// Every bar the last frame drew, with its track.
    drawn: Vec<(Rect, ScrollBar)>,
    /// The bar the left button went down on, until it is released.
    held: Option<Held>,
}

/// A press on a scroll bar that has not been released yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    /// The bar as last drawn (the content may grow under a drag).
    bar: ScrollBar,
    /// Its track as last drawn.
    track: Rect,
    /// Cells from the thumb's start to the pointer; `None` after a press
    /// on the track (it paged; the drag that follows moves nothing).
    grab: Option<u16>,
    /// The offset asked for since the last frame, which the next frame
    /// will show: a second drag event before that frame measures from it.
    asked: Option<u64>,
}

impl ScrollBars {
    /// True while a scroll bar holds the mouse.
    #[cfg(test)]
    pub(crate) fn dragging(&self) -> bool {
        self.held.is_some_and(|h| h.grab.is_some())
    }

    /// Lets go of the bar (the window lost focus, the terminal resized).
    pub(crate) fn release(&mut self) {
        self.held = None;
    }
}

impl AppState {
    /// Notes the scroll bars a frame drew; a held bar follows its redrawn
    /// self (rows may have arrived, the pane may have moved).
    pub(crate) fn scroll_bars_drawn(&mut self, hits: &HitMap) {
        let bars = &mut self.scroll_bars;
        bars.drawn.clear();
        bars.drawn
            .extend(hits.regions().iter().filter_map(|(r, t)| match t {
                HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            }));
        if let Some(h) = bars.held.as_mut() {
            let now = bars
                .drawn
                .iter()
                .rev()
                .find(|(_, b)| b.axis == h.bar.axis && b.owner.same(h.bar.owner));
            if let Some((track, bar)) = now {
                h.track = *track;
                h.bar = *bar;
                h.asked = None;
            } else {
                // The pane or overlay it scrolled is gone (closed, or
                // its content fits now): the drag has nothing to move.
                bars.held = None;
            }
        }
    }

    /// Takes the mouse actions that belong to a scroll bar: a press on
    /// one, and every drag and release of a press that began on one. True
    /// when the action was taken.
    pub(crate) fn scroll_bar_mouse(&mut self, action: &Action) -> bool {
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let Some(bar) = at.target.as_ref().and_then(HitTarget::scroll_bar) else {
                    // Any other press ends a hold whose release was lost.
                    self.scroll_bars.held = None;
                    return false;
                };
                self.scroll_bar_press(*bar, at);
                true
            }
            Action::Drag { from, to } => {
                if from
                    .target
                    .as_ref()
                    .and_then(HitTarget::scroll_bar)
                    .is_none()
                {
                    return false;
                }
                self.scroll_bar_drag(to);
                true
            }
            Action::DragEnd { from, to } => {
                if from
                    .target
                    .as_ref()
                    .and_then(HitTarget::scroll_bar)
                    .is_none()
                {
                    return false;
                }
                self.scroll_bar_drag(to);
                self.scroll_bars.held = None;
                true
            }
            _ => false,
        }
    }

    /// A press on `bar` at `at`: grabs the thumb or pages.
    fn scroll_bar_press(&mut self, bar: ScrollBar, at: &MouseAt) {
        let track = self
            .scroll_bars
            .drawn
            .iter()
            .rev()
            .find(|(r, b)| {
                *b == bar && r.contains(ratatui::layout::Position::new(at.column, at.row))
            })
            .map(|(r, _)| *r);
        let Some(track) = track else {
            return;
        };
        let mut held = Held {
            bar,
            track,
            grab: None,
            asked: None,
        };
        match scrollbar::press(track, &bar, at.column, at.row) {
            Some(Press::Thumb { grab }) => {
                held.grab = Some(grab);
                // A minimap: the view comes to the pointer at once.
                if bar.jump {
                    self.scroll_bars.held = Some(held);
                    self.scroll_bar_drag(at);
                    return;
                }
            }
            Some(Press::Page { to }) => {
                self.scroll_bar_show(&bar, bar.offset, to);
                held.asked = Some(to);
            }
            None => {}
        }
        self.scroll_bars.held = Some(held);
    }

    /// The pointer moved to `to` with a bar held.
    fn scroll_bar_drag(&mut self, to: &MouseAt) {
        let Some(h) = self.scroll_bars.held else {
            return;
        };
        let Some(grab) = h.grab else {
            return;
        };
        let Some(want) = scrollbar::drag(h.track, &h.bar, grab, to.column, to.row) else {
            return;
        };
        let from = h.asked.unwrap_or(h.bar.offset);
        if want == from {
            return;
        }
        self.scroll_bar_show(&h.bar, from, want);
        if let Some(h) = self.scroll_bars.held.as_mut() {
            h.asked = Some(want);
        }
    }

    /// A drag on a bar of the Scry overlay's editors (QA-2955): that side
    /// jumps to `to`, the other follows to the same place on its own bar
    /// (the two sides scroll together, as the wheel moves them).
    fn scry_bar_to(&mut self, bar: &ScrollBar, part: usize, to: u64) {
        let Some(side) = part.checked_sub(crate::scry::BAR_PART).filter(|s| *s < 2) else {
            return;
        };
        let other = 1 - side;
        let follow = self
            .scroll_bars
            .drawn
            .iter()
            .find(|(_, b)| {
                b.owner
                    == ScrollOwner::Overlay {
                        part: crate::scry::BAR_PART + other,
                    }
            })
            .map(|(_, b)| {
                let mine = scrollbar::max_offset(bar.total, bar.view);
                let theirs = scrollbar::max_offset(b.total, b.view);
                if mine == 0 || to >= mine {
                    theirs
                } else {
                    u64::try_from(u128::from(to) * u128::from(theirs) / u128::from(mine))
                        .unwrap_or(theirs)
                }
            });
        if let Some(s) = self.scry.as_mut() {
            s.bar_to(side, to);
            if let Some(at) = follow {
                s.bar_to(other, at);
            }
        }
    }

    /// Shows offset `to` in what `bar` scrolls, which stands at `from`.
    fn scroll_bar_show(&mut self, bar: &ScrollBar, from: u64, to: u64) {
        self.dirty = true;
        match bar.owner {
            ScrollOwner::Overlay { part } => {
                if self.overlay.is_some() {
                    let rows = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
                    self.apply_overlay(Action::ScrollTo {
                        part,
                        offset: rows(to),
                        view: rows(bar.view),
                    });
                } else if self.scry.is_some() {
                    self.scry_bar_to(bar, part, to);
                }
            }
            ScrollOwner::Pane { tool, pane, at } => {
                let delta = i128::from(to) - i128::from(from);
                let delta =
                    i32::try_from(delta).unwrap_or(if delta < 0 { i32::MIN + 1 } else { i32::MAX });
                if delta == 0 {
                    return;
                }
                let dir = match (bar.axis, delta < 0) {
                    (ScrollAxis::Vertical, true) => ScrollDir::Up,
                    (ScrollAxis::Vertical, false) => ScrollDir::Down,
                    (ScrollAxis::Horizontal, true) => ScrollDir::Left,
                    (ScrollAxis::Horizontal, false) => ScrollDir::Right,
                };
                // The wheel's own path, with the exact offset riding on the
                // target for views that step by their own amount (editors).
                let wheel = Action::Scroll {
                    at: MouseAt {
                        column: at.0,
                        row: at.1,
                        target: Some(HitTarget::ScrollBar(Box::new(ScrollBar {
                            goto: Some(to),
                            ..*bar
                        }))),
                        mods: Mods::default(),
                    },
                    dir,
                };
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                if let Some(t) = self.tools.view_mut(tool) {
                    t.scroll_pane(pane, delta, &wheel, &mut cx);
                }
                self.run_requests(cx.take_requests(), 0);
            }
        }
    }
}
