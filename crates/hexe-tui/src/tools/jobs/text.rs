//! Jobs › Output and Results as selectable text and rows (playtest A5 and
//! F1): the lower pane's text is selected by mouse like the Render view
//! (press, drag, double and triple press; the same
//! [`TextSelection`] model over this pane's lines) and by keyboard
//! (Select all, Shift+arrows), Copy copies what is shown, and each result
//! is a row with a cursor and a menu. A row that names a URL goes to
//! Recast or Ritual as a preloaded tab, built by the same builder as
//! Target's discovered URLs; nothing here sends a request (rule 9).
//!
//! Only the lines on screen are laid out: a gesture maps cells through the
//! visible rows ([`select::visible`]), never through the whole output.

use std::collections::VecDeque;
use std::time::Instant;

use hexe_core::jobs::OutputLine;
use hexe_core::tools::Discovery;
use ratatui::layout::{Position, Rect};

use super::{render, Jobs, Lower, OUTPUT};
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::KeyChord;
use crate::menu::{Entry, Item as MenuItem};
use crate::render_view::select::{self, Gesture, Lines, Step, TextPos, Viewport};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx};
use crate::ui::escape::{escaped_text, wrap_starts, wrapped_rows};

/// Reason on URL rows of the menu when the row names none.
const NO_URL: &str = "this row has no URL";

/// The lower pane's lines, as the selection reads them: displayed
/// (escaped) text, wrapped as the pane draws it.
#[derive(Debug, Clone, Copy)]
pub(super) enum LowerText<'a> {
    /// The kept output lines.
    Output {
        /// The lines.
        lines: &'a VecDeque<OutputLine>,
        /// Lines wrap (else one cut row each).
        wrap: bool,
    },
    /// One line per result.
    Results {
        /// The results.
        parsed: &'a [Discovery],
        /// Lines wrap (else one cut row each).
        wrap: bool,
    },
}

impl LowerText<'_> {
    fn raw(&self, i: usize) -> Option<std::borrow::Cow<'_, str>> {
        match self {
            Self::Output { lines, .. } => lines.get(i).map(|l| l.text.as_str().into()),
            Self::Results { parsed, .. } => parsed.get(i).map(|d| render::result_text(d).into()),
        }
    }

    fn wraps(&self) -> bool {
        match self {
            Self::Output { wrap, .. } | Self::Results { wrap, .. } => *wrap,
        }
    }
}

impl Lines for LowerText<'_> {
    fn count(&self) -> usize {
        match self {
            Self::Output { lines, .. } => lines.len(),
            Self::Results { parsed, .. } => parsed.len(),
        }
    }

    fn chars(&self, i: usize) -> Option<Vec<char>> {
        self.raw(i).map(|t| escaped_text(&t).chars().collect())
    }

    fn row_starts(&self, i: usize, _chars: &[char], cols: u16) -> Vec<usize> {
        match self.raw(i) {
            Some(t) if self.wraps() => wrap_starts(&t, cols),
            _ => vec![0],
        }
    }
}

/// Where the selectable lines are drawn and how far they are scrolled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    /// The cells the lines take.
    pub rect: Rect,
    /// The first shown line and the wrapped row within it.
    pub scroll: (usize, usize),
}

/// The URL a result row names: a found URL as it is, a TLS result as its
/// `https://host[:port]/`.
pub(super) fn row_url(d: &Discovery) -> Option<String> {
    match d {
        Discovery::Url { url, .. } => Some(url.clone()),
        Discovery::Tls(t) => {
            let host = if t.host.contains(':') && !t.host.starts_with('[') {
                format!("[{}]", t.host)
            } else {
                t.host.clone()
            };
            Some(match t.port {
                Some(443) | None => format!("https://{host}/"),
                Some(p) => format!("https://{host}:{p}/"),
            })
        }
        _ => None,
    }
}

/// The keyboard step of an arrow, Home or End.
fn step_of(key: Key) -> Option<Step> {
    Some(match key {
        Key::Left => Step::Left,
        Key::Right => Step::Right,
        Key::Up => Step::Up,
        Key::Down => Step::Down,
        Key::Home => Step::Home,
        Key::End => Step::End,
        _ => return None,
    })
}

impl Jobs {
    /// The shown job's results (empty until its record is loaded).
    pub(super) fn results(&self) -> &[Discovery] {
        match &self.record {
            Some(r) if Some(r.summary.id) == self.shown.job => &r.parsed,
            _ => &[],
        }
    }

    /// The lower pane's lines for the selection.
    pub(super) fn lower_text(&self) -> LowerText<'_> {
        match self.lower {
            Lower::Output => LowerText::Output {
                lines: &self.shown.lines,
                wrap: self.wrap,
            },
            Lower::Results => LowerText::Results {
                parsed: self.results(),
                wrap: self.wrap,
            },
        }
    }

    /// Where the kept output lines are drawn in the text area `text`, as
    /// the drawing lays them out: above the live line, below the `earlier
    /// lines` note. `None` while there are none.
    pub(super) fn output_view_in(&self, text: Rect) -> Option<View> {
        let shown = &self.shown;
        if shown.lines.is_empty() || text.is_empty() {
            return None;
        }
        let live = self.live_line().is_some_and(|l| l.line.is_some());
        let mut rect = text;
        if live && rect.height >= 2 {
            rect.height -= 1;
        }
        let rows = usize::from(rect.height);
        let older = shown.lines.front().map_or(0, |l| l.seq);
        let scroll = if self.wrap {
            let tail = super::wrapped_tail(&shown.lines, rect.width, rows);
            if shown.follow {
                tail
            } else {
                (shown.top, shown.top_row).min(tail)
            }
        } else {
            let max = shown.lines.len().saturating_sub(rows);
            let start = if shown.follow {
                max
            } else {
                shown.top.min(max)
            };
            (start, 0)
        };
        // The note takes the first row at the very top.
        if scroll == (0, 0) && older > 0 && rows > 1 {
            rect.y += 1;
            rect.height -= 1;
        }
        Some(View { rect, scroll })
    }

    /// Rows result `i` takes at `cols`.
    fn result_rows(&self, i: usize, cols: u16) -> usize {
        match self.results().get(i) {
            Some(d) if self.wrap => wrapped_rows(&render::result_text(d), cols),
            _ => 1,
        }
    }

    /// The first result of a window of `body` that ends with result
    /// `last` whole (walks back at most a screenful).
    pub(super) fn result_top_for(&self, last: usize, body: Rect) -> usize {
        let rows = usize::from(body.height.max(1));
        let mut used = 0usize;
        let mut top = last;
        for i in (0..=last).rev() {
            used += self.result_rows(i, body.width);
            if used > rows {
                break;
            }
            top = i;
        }
        top
    }

    /// The first result drawn in `body` (the scroll position, kept so the
    /// last screenful stays full).
    pub(super) fn result_start(&self, body: Rect) -> usize {
        let Some(last) = self.results().len().checked_sub(1) else {
            return 0;
        };
        self.result_top.min(self.result_top_for(last, body))
    }

    /// Where the selectable lines were drawn in the last frame.
    pub(super) fn lower_view(&self) -> Option<View> {
        match self.lower {
            Lower::Output => self.output_view_in(self.text_area),
            Lower::Results => {
                let body = self.body_area;
                (!body.is_empty() && !self.results().is_empty()).then(|| View {
                    rect: body,
                    scroll: (self.result_start(body), 0),
                })
            }
        }
    }

    /// The cell the keyboard's menu opens at: the cursor's result row
    /// when it is on screen, else the pane's first text cell.
    pub(super) fn result_cell(&self) -> Option<Position> {
        let area = match self.lower {
            Lower::Results if !self.body_area.is_empty() => self.body_area,
            _ => self.text_area,
        };
        if area.is_empty() {
            return None;
        }
        let mut y = area.y;
        if self.lower == Lower::Results {
            let start = self.result_start(area);
            let cur = self.result_cursor;
            if cur >= start {
                let above: usize = (start..cur)
                    .take(usize::from(area.height))
                    .map(|i| self.result_rows(i, area.width))
                    .sum();
                if let Some(off) = u16::try_from(above).ok().filter(|o| *o < area.height) {
                    y = area.y + off;
                }
            }
        }
        Some(Position::new(area.x.saturating_add(2), y))
    }

    /// The result under the cursor.
    pub fn cursor_result(&self) -> Option<&Discovery> {
        if self.lower != Lower::Results {
            return None;
        }
        let r = self.results();
        r.get(self.result_cursor.min(r.len().checked_sub(1)?))
    }

    /// The URL of the result under the cursor.
    pub fn cursor_url(&self) -> Option<String> {
        self.cursor_result().and_then(row_url)
    }

    /// The selected text as shown (lines joined with `\n`), if any.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.sel.range()?;
        let text = select::text(&self.lower_text(), a, b);
        (!text.is_empty()).then_some(text)
    }

    /// Forgets the selection and the result cursor (another job, another
    /// view, reloaded lines).
    pub(super) fn reset_lower(&mut self) {
        self.sel.clear();
        self.result_cursor = 0;
        self.result_top = 0;
        self.waits.result = false;
    }

    /// Scrolls the results by `delta` results.
    pub(super) fn scroll_results(&mut self, delta: i32) {
        let from = self.result_start(self.body_area);
        let Some(last) = self.results().len().checked_sub(1) else {
            return;
        };
        let max = self.result_top_for(last, self.body_area);
        let by = delta.unsigned_abs() as usize;
        self.result_top = if delta < 0 {
            from.saturating_sub(by)
        } else {
            from.saturating_add(by).min(max)
        };
    }

    /// The keyboard walks the cursor to `i`: a caret a click left behind
    /// goes, so Shift+arrows start at the cursor row.
    fn walk_result_cursor(&mut self, i: usize) {
        self.sel.clear();
        self.set_result_cursor(i);
    }

    /// Moves the result cursor to `i` (clamped) and keeps it on screen.
    pub(super) fn set_result_cursor(&mut self, i: usize) {
        let Some(last) = self.results().len().checked_sub(1) else {
            return;
        };
        let i = i.min(last);
        self.result_cursor = i;
        let body = self.body_area;
        let top = self.result_start(body);
        self.result_top = if i < top {
            i
        } else {
            top.max(self.result_top_for(i, body))
        };
    }

    fn scroll_toward(&mut self, area: Rect, cell: (u16, u16)) {
        match select::TextSelection::scroll_for(area, cell) {
            select::Scroll::Up => self.scroll_output(-1),
            select::Scroll::Down => self.scroll_output(1),
            select::Scroll::None => {}
        }
    }

    /// Applies a pointer action (press, double or triple press, drag) to
    /// the text selection; false when it is not about the pane's text.
    pub(super) fn lower_pointer(&mut self, action: &Action, now: Instant) -> bool {
        let Some(g) = Gesture::of(action) else {
            return false;
        };
        let Some(view) = self.lower_view() else {
            return false;
        };
        if let Gesture::Drag { from, to, end } = g {
            // Anchored where it was pressed, before anything scrolls.
            let began = self.with_sel(|sel, text| {
                let v = Viewport {
                    rendered: text,
                    area: view.rect,
                    scroll: view.scroll,
                };
                sel.begin_drag(from, &v, now)
            });
            if !began {
                return false;
            }
            // A drag past the top or bottom edge scrolls a row per event.
            if !end {
                self.scroll_toward(view.rect, to);
            }
        }
        self.apply_gesture(g, now)
    }

    /// Runs `f` with the selection and the pane's lines (the selection is
    /// part of `self`, the lines borrow it).
    fn with_sel<T>(
        &mut self,
        f: impl FnOnce(&mut select::TextSelection, &LowerText<'_>) -> T,
    ) -> T {
        let mut sel = std::mem::take(&mut self.sel);
        let out = f(&mut sel, &self.lower_text());
        self.sel = sel;
        out
    }

    /// Applies `g` against the view as it is scrolled now.
    fn apply_gesture(&mut self, g: Gesture, now: Instant) -> bool {
        let Some(view) = self.lower_view() else {
            return false;
        };
        self.with_sel(|sel, text| {
            let v = Viewport {
                rendered: text,
                area: view.rect,
                scroll: view.scroll,
            };
            sel.apply(g, &v, now)
        })
    }

    /// One auto-scroll step of a drag held past an edge, when due.
    pub(super) fn autoscroll(&mut self, now: Instant) {
        let Some(cell) = self.sel.due(now) else {
            return;
        };
        let Some(view) = self.lower_view() else {
            self.sel.stop_autoscroll();
            return;
        };
        self.scroll_toward(view.rect, cell);
        let Some(view) = self.lower_view() else {
            return;
        };
        self.with_sel(|sel, text| {
            let v = Viewport {
                rendered: text,
                area: view.rect,
                scroll: view.scroll,
            };
            sel.held(&v, now);
        });
    }

    /// Scrolls until the line of `p` is on screen (a keyboard step moves
    /// one line at a time, so this is a row or two).
    fn reveal_pos(&mut self, p: TextPos) {
        let Some(view) = self.lower_view() else {
            return;
        };
        for _ in 0..usize::from(view.rect.height).saturating_mul(2).max(4) {
            let Some(v) = self.lower_view() else {
                return;
            };
            let rows = select::visible(
                &self.lower_text(),
                v.scroll.0,
                v.scroll.1,
                v.rect.width,
                v.rect.height,
            );
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                return;
            };
            if p.line < first.line || (p.line == first.line && v.scroll.1 > 0 && p.ch == 0) {
                self.scroll_output(-1);
            } else if p.line > last.line {
                self.scroll_output(1);
            } else {
                return;
            }
            if self.lower_view().is_some_and(|n| n.scroll == v.scroll) {
                return;
            }
        }
    }

    /// Shift+arrow: moves the selection's end one step, from the cursor
    /// row (Results) or the first line on screen (Output).
    fn extend_selection(&mut self, step: Step) {
        let start = match self.lower {
            Lower::Results => TextPos {
                line: self.result_cursor,
                ch: 0,
            },
            Lower::Output => TextPos {
                line: self.lower_view().map_or(0, |v| v.scroll.0),
                ch: 0,
            },
        };
        let head = self.with_sel(|sel, text| sel.extend(text, step, start));
        if let Some(p) = head {
            self.reveal_pos(p);
        }
    }

    /// Selects every line of the pane.
    fn select_all_lower(&mut self) {
        self.with_sel(|sel, text| sel.select_all(text));
    }

    /// Copy: the selected text as shown, else the cursor's result row.
    fn copy_lower(&mut self, cx: &mut ToolCx) {
        if let Some(text) = self.selected_text() {
            cx.request(AppRequest::CopyShown { text });
            return;
        }
        match self.cursor_result() {
            Some(d) => cx.request(AppRequest::Copy {
                text: escaped_text(&render::result_text(d)),
                what: "row",
            }),
            None => cx.toast(
                "Nothing selected · drag over the text, or select all",
                ToastLevel::Info,
            ),
        }
    }

    /// Send to Recast or Ritual for the cursor row's URL: a preloaded tab
    /// (the discovered-URL builder), never a send.
    fn send_row(&mut self, to_ritual: bool, cx: &mut ToolCx) {
        let tool = if to_ritual { "Ritual" } else { "Recast" };
        let Some(url) = self.cursor_url() else {
            cx.toast(
                format!("Not sent to {tool} · select a result with a URL"),
                ToastLevel::Info,
            );
            return;
        };
        match crate::tools::target::plain_request(&url, None) {
            Ok((request, target)) if to_ritual => cx.request(AppRequest::SendToRitual {
                request,
                target,
                positions: Vec::new(),
            }),
            Ok((request, target)) => cx.request(AppRequest::SendToRecast { request, target }),
            Err(why) => cx.toast(format!("Not sent to {tool} · {why}"), ToastLevel::Info),
        }
    }

    /// A press in the lower pane: the result row under it becomes the
    /// cursor, the press places the caret; a double press on a row with a
    /// URL sends it to Recast (as in Target's discovered URLs), elsewhere
    /// it selects the word.
    pub(super) fn lower_click(&mut self, action: &Action, cx: &mut ToolCx) {
        let at = match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => at,
            _ => return,
        };
        if let Some(HitTarget::Row {
            pane: OUTPUT, row, ..
        }) = at.target
        {
            self.set_result_cursor(usize::try_from(row).unwrap_or(usize::MAX));
            if matches!(action, Action::DoubleClick(_)) && self.cursor_url().is_some() {
                self.sel.clear();
                self.send_row(false, cx);
                return;
            }
        }
        self.lower_pointer(action, cx.now());
    }

    /// The lower pane's own actions (selection, copy, the result rows);
    /// `None` when `action` is not one of them.
    pub(super) fn lower_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<()> {
        let results = self.lower == Lower::Results && !self.results().is_empty();
        let page = usize::from(self.body_area.height.max(2)) - 1;
        match action {
            Action::Copy => self.copy_lower(cx),
            Action::SelectAll => self.select_all_lower(),
            Action::CopyUrl => match self.cursor_url() {
                Some(text) => cx.request(AppRequest::Copy { text, what: "URL" }),
                None => cx.toast("Select a result with a URL first", ToastLevel::Info),
            },
            Action::SendToRecast => self.send_row(false, cx),
            Action::SendToRitual => self.send_row(true, cx),
            // Enter on a row with a URL is its primary action.
            Action::Confirm if self.cursor_url().is_some() => self.send_row(false, cx),
            Action::Cancel if self.sel.range().is_some() => self.sel.clear(),
            Action::Key(KeyChord { mods, key }) if mods.shift && !mods.ctrl && !mods.alt => {
                self.extend_selection(step_of(*key)?);
            }
            // The cursor walks the results; the wheel scrolls them.
            Action::ScrollUp if results => {
                self.walk_result_cursor(self.result_cursor.saturating_sub(1))
            }
            Action::ScrollDown if results => self.walk_result_cursor(self.result_cursor + 1),
            Action::PageUp if results => {
                self.walk_result_cursor(self.result_cursor.saturating_sub(page))
            }
            Action::PageDown if results => self.walk_result_cursor(self.result_cursor + page),
            Action::ScrollTop if results => self.walk_result_cursor(0),
            Action::ScrollBottom if results => self.walk_result_cursor(usize::MAX),
            Action::Key(KeyChord { mods, key })
                if results && *mods == crate::keymap::Mods::NONE =>
            {
                let at = self.result_cursor;
                let to = match key {
                    Key::Up | Key::Char('k') => at.saturating_sub(1),
                    Key::Down | Key::Char('j') => at + 1,
                    Key::PageUp => at.saturating_sub(page),
                    Key::PageDown => at + page,
                    Key::Home | Key::Char('g') => 0,
                    Key::End => usize::MAX,
                    _ => return None,
                };
                self.walk_result_cursor(to);
            }
            _ => return None,
        }
        Some(())
    }

    /// The lower pane's menu rows: the result row and the text, above the
    /// job's own rows.
    pub(super) fn lower_entries(&self) -> Vec<Entry> {
        let selected = self.sel.range().is_some();
        let any = self.lower_text().count() > 0;
        let mut out: Vec<Entry> = Vec::new();
        if self.lower == Lower::Results {
            let url = self.cursor_url().is_some();
            let row = self.cursor_result().is_some();
            out.extend([
                MenuItem::new(Action::SendToRecast)
                    .label("Send to Recast")
                    .enabled_if(url, NO_URL)
                    .into(),
                MenuItem::new(Action::SendToRitual)
                    .label("Send to Ritual")
                    .enabled_if(url, NO_URL)
                    .into(),
                // Playtest F3.
                {
                    let item = MenuItem::new(Action::Jobs(super::JobsCmd::RunFromHere));
                    match self.run_from_here_target() {
                        Ok(_) => item.into(),
                        Err(why) => item.disabled_explained(why).into(),
                    }
                },
                Entry::Separator,
                MenuItem::new(Action::Copy)
                    .label(if selected {
                        "Copy selection"
                    } else {
                        "Copy row"
                    })
                    .enabled_if(selected || row, "no results")
                    .into(),
                MenuItem::new(Action::CopyUrl)
                    .label("Copy URL")
                    .enabled_if(url, NO_URL)
                    .into(),
            ]);
        } else {
            out.push(
                MenuItem::new(Action::Copy)
                    .label("Copy selection")
                    .enabled_if(selected, "select text first")
                    .into(),
            );
        }
        out.push(
            MenuItem::new(Action::SelectAll)
                .label("Select all")
                .enabled_if(any, "nothing to select")
                .into(),
        );
        // Playtest F2.
        out.push(Entry::Separator);
        out.push(
            MenuItem::new(Action::Search)
                .label("Find…")
                .enabled_if(any, "nothing to search")
                .into(),
        );
        if self.find().is_some() {
            out.extend([
                MenuItem::new(Action::Jobs(super::actions::JobsCmd::FindNext))
                    .label("Next match")
                    .into(),
                MenuItem::new(Action::Jobs(super::actions::JobsCmd::FindPrev))
                    .label("Previous match")
                    .into(),
                MenuItem::new(Action::Jobs(super::actions::JobsCmd::FindClose))
                    .label("Close find")
                    .into(),
            ]);
        }
        out.push(Entry::Separator);
        out
    }
}
