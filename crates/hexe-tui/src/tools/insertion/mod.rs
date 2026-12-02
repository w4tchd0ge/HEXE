//! Insertion-reveal mode (M6, `docs/ux/menu-layout.md` §4): the app-level modal
//! that overlays a request's discovered insertion points and opens the
//! checks∩context dropdown on one (built by the shared fuzz-menu builder,
//! [`crate::tools::quick_cast::menu`]). It is not a tool tab; it attaches to whatever
//! request editor is focused (Recast, Proxy detail), so the single [`InsertionView`]
//! lives in `AppState` and is driven through [`Action::Insertion`](crate::action::Action::Insertion).
//!
//! The view is **read-only** for its lifetime (rule 2: entering never alters
//! bytes). It holds the discovered [`InsertionPoint`]s, which one is *hot*
//! (hover / keyboard cursor), which are *marked*, and the last check run (so
//! `s` repeats it). Rendering stays pure: the app paints [`OverlayKind::Candidate`]
//! on the host editor and records one [`HitTarget::Point`] per visible cell-run.

pub mod actions;

#[cfg(test)]
mod tests;

use hexe_core::http::Span;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span as TextSpan};

pub use self::actions::InsertionCmd;
use crate::editor::{Editor, Overlay, OverlayKind};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::tab::TabId;

/// The live insertion-reveal state (one per app, attached to a request pane).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionView {
    /// The host tool's tab.
    tool: TabId,
    /// The pane index within the host tool.
    pane: usize,
    /// The discovered points, document order (validated non-overlapping by
    /// discovery).
    points: Vec<InsertionPoint>,
    /// The zero-based line each point starts on (for line-wise nav), in
    /// lock-step with `points`.
    lines: Vec<usize>,
    /// The hot point (hover / keyboard cursor).
    hot: usize,
    /// Points the user marked for a multi-point scan.
    marked: Vec<usize>,
    /// The last check id run from the dropdown (for `s` quick-scan repeat).
    last_check: Option<String>,
    /// The saved recipe armed for the dropdown's quick scans (TX-T9), by
    /// library name.
    recipe: Option<String>,
    /// Why the last quick scan sent nothing, in full (QA-TX9-T1), shown in
    /// the legend until the next scan.
    notice: Option<String>,
}

impl InsertionView {
    /// Discovers the points in `msg` (header values included) and builds a view
    /// attached to `tool`/`pane`. `None` when the request has no insertion
    /// points, so the mode never opens empty.
    pub fn discover(tool: TabId, pane: usize, msg: &hexe_core::http::HttpMessage) -> Option<Self> {
        let points = discover_with(
            msg,
            DiscoverOptions {
                headers: true,
                host: true,
            },
        )
        .points;
        if points.is_empty() {
            return None;
        }
        let bytes = msg.as_bytes();
        let lines = points
            .iter()
            .map(|p| line_of(bytes, p.span.start))
            .collect();
        Some(Self {
            tool,
            pane,
            points,
            lines,
            hot: 0,
            marked: Vec::new(),
            last_check: None,
            recipe: None,
            notice: None,
        })
    }

    /// The host tool's tab.
    pub fn tool(&self) -> TabId {
        self.tool
    }

    /// The host pane index.
    pub fn pane(&self) -> usize {
        self.pane
    }

    /// The discovered points (used by tests and future callers).
    #[allow(dead_code)]
    pub fn points(&self) -> &[InsertionPoint] {
        &self.points
    }

    /// The hot point's index.
    #[allow(dead_code)]
    pub fn hot(&self) -> usize {
        self.hot
    }

    /// The hot point, if any.
    pub fn hot_point(&self) -> Option<&InsertionPoint> {
        self.points.get(self.hot)
    }

    /// Makes point `index` hot (clamped, no-op if out of range).
    pub fn set_hot(&mut self, index: usize) {
        if index < self.points.len() {
            self.hot = index;
        }
    }

    /// Moves the hot point by `delta`, clamped to the ends.
    pub fn step(&mut self, delta: i32) {
        let n = self.points.len();
        if n == 0 {
            return;
        }
        let max = (n - 1) as i64;
        let next = i64::from(i32::try_from(self.hot).unwrap_or(i32::MAX)) + i64::from(delta);
        self.hot = next.clamp(0, max) as usize;
    }

    /// Moves the hot point to the nearest point on the next line (`forward`)
    /// or the previous line (`!forward`); a no-op when there is none
    /// (keybindings §3.2, `insertion.line_next`/`line_prev`). "Nearest" is
    /// the closest line in that direction, then the first point on it.
    pub fn step_line(&mut self, forward: bool) {
        let Some(&cur) = self.lines.get(self.hot) else {
            return;
        };
        // The best candidate line in the chosen direction, and the index of
        // its first point (document order).
        let mut best: Option<(usize, usize)> = None;
        for (i, &line) in self.lines.iter().enumerate() {
            let candidate = if forward { line > cur } else { line < cur };
            if !candidate {
                continue;
            }
            // Closer to `cur` wins; ties keep the first point met.
            let closer = match best {
                None => true,
                Some((bl, _)) if forward => line < bl,
                Some((bl, _)) => line > bl,
            };
            if closer {
                best = Some((line, i));
            }
        }
        if let Some((_, i)) = best {
            self.hot = i;
        }
    }

    /// Toggles the hot point's mark.
    pub fn toggle_mark(&mut self) {
        if let Some(pos) = self.marked.iter().position(|m| *m == self.hot) {
            self.marked.remove(pos);
        } else {
            self.marked.push(self.hot);
        }
    }

    /// Clears every mark.
    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// True if point `index` is marked.
    pub fn is_marked(&self, index: usize) -> bool {
        self.marked.contains(&index)
    }

    /// The last check id run from the dropdown.
    pub fn last_check(&self) -> Option<&str> {
        self.last_check.as_deref()
    }

    /// Remembers the last check run (for `s`).
    pub fn set_last_check(&mut self, id: impl Into<String>) {
        self.last_check = Some(id.into());
    }

    /// The saved recipe armed for quick scans (TX-T9), by library name.
    pub fn recipe(&self) -> Option<&str> {
        self.recipe.as_deref()
    }

    /// Arms (or with `None` disarms) a saved recipe for quick scans.
    pub fn set_recipe(&mut self, recipe: Option<String>) {
        self.recipe = recipe;
        self.notice = None;
    }

    /// Why the last quick scan sent nothing, if it did not.
    #[cfg(test)]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Sets (or clears) [`Self::notice`].
    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    /// The byte spans of every point (for the editor's point-cell hit map).
    pub fn spans(&self) -> Vec<Span> {
        self.points.iter().map(|p| p.span).collect()
    }

    /// The candidate overlays to paint on the host editor: every point is a
    /// [`OverlayKind::Candidate`], the hot one `hot`, marked ones `marked`.
    pub fn overlays(&self) -> Vec<Overlay> {
        self.points
            .iter()
            .enumerate()
            .map(|(i, p)| Overlay {
                span: p.span,
                kind: OverlayKind::Candidate {
                    hot: i == self.hot,
                    marked: self.is_marked(i),
                },
            })
            .collect()
    }

    /// The legend line under the pane: the hot point's taxonomy label and its
    /// `name=value`, so users learn the vocabulary the checks use (§4.4).
    pub fn legend_line(&self, theme: &Theme) -> Line<'static> {
        let Some(point) = self.hot_point() else {
            return Line::from(TextSpan::styled(" no insertion points", theme.muted()));
        };
        let value = String::from_utf8_lossy(&point.base_value);
        let value = fit_value(&value, 24);
        // Marking is kept for the future multi-point scan; that runner is not
        // built yet, so the legend says so rather than leaving `m`/`x` feeling
        // like dead keys (QA-1131).
        let marked = if self.marked.is_empty() {
            String::new()
        } else {
            format!("  {} marked (no scan-all yet)", self.marked.len())
        };
        Line::from(vec![
            TextSpan::styled(
                format!(" {}", point.context.taxonomy()),
                theme.accented().add_modifier(Modifier::BOLD),
            ),
            TextSpan::styled(format!("  {}={value}", point.name), theme.muted()),
            TextSpan::styled(
                format!("   {}/{}{marked}", self.hot + 1, self.points.len()),
                theme.muted(),
            ),
            // U10: `s` repeats the last check with the armed recipe.
            TextSpan::styled(
                self.recipe
                    .as_deref()
                    .map(|r| format!("  · recipe {r}"))
                    .unwrap_or_default(),
                theme.muted(),
            ),
            TextSpan::styled(
                self.notice
                    .as_deref()
                    .map(|n| format!("  ! {n}"))
                    .unwrap_or_default(),
                Style::default().fg(theme.warn),
            ),
        ])
    }

    /// Records one [`HitTarget::Point`] per visible cell-run of every point in
    /// `editor` (the host request editor, already rendered this frame).
    pub fn record_hits(&self, editor: &Editor, hits: &mut HitMap) {
        for (index, rect) in editor.point_cells(&self.spans()) {
            hits.push(
                rect,
                HitTarget::Point {
                    tool: self.tool,
                    pane: self.pane,
                    index,
                },
            );
        }
    }
}

/// The zero-based line `offset` falls on in `bytes` (count of newlines
/// before it). Used to group points by line for line-wise navigation.
fn line_of(bytes: &[u8], offset: usize) -> usize {
    bytes
        .get(..offset.min(bytes.len()))
        .unwrap_or(bytes)
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Cuts a value preview to `width` columns, one line, control bytes shown as
/// their escapes would be noisy here, so they are replaced by `·`.
fn fit_value(value: &str, width: usize) -> String {
    let clean: String = value
        .chars()
        .map(|c| if c.is_control() { '·' } else { c })
        .collect();
    if clean.chars().count() <= width {
        clean
    } else {
        let mut s: String = clean.chars().take(width - 1).collect();
        s.push('…');
        s
    }
}
