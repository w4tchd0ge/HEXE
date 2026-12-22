//! The `TabList` role as a **column**: one readable row per `Tab`, in a
//! scrollable list (feedback F6, F9: Recast's tabs on the left bar; any
//! other view's item list can use it).
//!
//! ```text
//! ▸ 1 POST   /api/login            ×3 401     selected: `selection`, `▸`
//!   2 GET    /api/orders              401
//!  12•POST   /api/coupons             200     `•` unsent edits (warn)
//!  28 POST   /api/login            ×3 200     a search result:
//!       req #1 …"pass":"hunter2","rem… +2     where it matched, the match marked
//! ```
//!
//! Conventions of the role here (as [`super::context`] has for the row
//! form): a `Tab`'s `Primary` action is a press; the list's two
//! `Navigation` actions are next and previous, in that order, and **the
//! wheel over the list runs them** ([`wheel`], rule 12: every tab list
//! steps with the wheel, whichever feature built it). `SELECTED` is the
//! shown tab, `HIDDEN` tabs are not listed, `BUSY` and `INVALID` are the
//! tab's own state.
//!
//! What a row shows beyond its node's text is a layout hint ([`Row`], by
//! node): its columns, and for a search result the marks in them and the
//! detail line. Marks are drawn with [`Theme::search_hit`], the one search
//! highlight (the editor's `OverlayKind::Match` uses the same), so a hit
//! looks the same in the list and in the message it opens (F14).
//!
//! Pure: [`draw`] reads the tree and the hints, writes the buffer and the
//! hit map. Only the rows in view are built (200 tabs cost what 40 do).

use std::collections::HashMap;
use std::ops::Range;

use hexe_core::tree::{ActionKind, NodeId, NodeState, Role};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::{Actions, Part};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tree::{Node, Tree};
use crate::ui::{ellipsize, width};

/// Cells of the method column.
const METHOD_CELLS: u16 = 6;
/// Cells of the status column.
const STATUS_CELLS: u16 = 3;
/// The marker of the selected row.
const SELECTED: &str = "▸";

/// The newest status of a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    /// Never cast.
    #[default]
    None,
    /// The newest attempt's status code.
    Code(u16),
    /// The newest attempt failed (`✗`).
    Failed,
    /// A cast is in flight (`↻`).
    Sending,
}

/// A search result's second line: where the text was found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Detail {
    /// `req #1`, `resp #2`, `draft`.
    pub place: String,
    /// The text around the match (display-safe).
    pub text: String,
    /// The match inside [`Self::text`], in bytes.
    pub mark: Range<usize>,
    /// Further matches in the tab (`+2`; `0` shows nothing).
    pub more: usize,
}

/// What one `Tab` row shows (a layout hint; all texts display-safe).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    /// The tab's number.
    pub num: String,
    /// The request's method.
    pub method: String,
    /// A muted note before everything else of the row's text (`▶ (3)`:
    /// the row stands for a folded group of three).
    pub fold: String,
    /// A muted lead before the path (the host, when tabs differ in it).
    pub lead: String,
    /// The path, or the tab's own name.
    pub path: String,
    /// Search marks in [`Self::lead`], in bytes.
    pub lead_marks: Vec<Range<usize>>,
    /// Search marks in [`Self::path`], in bytes.
    pub path_marks: Vec<Range<usize>>,
    /// Casts kept, when more than one (`×3`).
    pub casts: Option<String>,
    /// The newest status.
    pub status: Status,
    /// The status is a search hit.
    pub status_mark: bool,
    /// Unsent edits (`•`).
    pub edited: bool,
    /// Marked in Mark rows (`+`).
    pub marked: bool,
    /// A search result's second line.
    pub detail: Option<Detail>,
}

impl Row {
    /// Rows the entry takes.
    pub fn height(&self) -> u16 {
        1 + u16::from(self.detail.is_some())
    }
}

/// The list's hints, by `Tab` node.
pub type Hints = HashMap<NodeId, Row>;

/// The listed tabs of `list` (not `HIDDEN`), in order.
pub fn listed<'t>(tree: &'t Tree, list: &Node) -> Vec<&'t Node> {
    tree.children(list)
        .iter()
        .filter(|n| n.role == Role::Tab && !n.state.contains(NodeState::HIDDEN))
        .collect()
}

/// The first row index to draw so that row `selected` is in view in
/// `rows` screen rows, moving as little as possible from `scroll`, and
/// never leaving rows of the view empty while rows above are cut (a list
/// that got shorter under its scroll). `heights` are the rows' heights in
/// order.
pub fn window(heights: &[u16], selected: Option<usize>, scroll: usize, rows: u16) -> usize {
    let sum = |from: usize, to: usize| -> u32 {
        heights
            .get(from..=to)
            .unwrap_or_default()
            .iter()
            .map(|h| u32::from(*h))
            .sum()
    };
    let last = heights.len().saturating_sub(1);
    let mut top = scroll.min(last);
    match selected.filter(|s| *s < heights.len()) {
        Some(sel) if sel < top => top = sel,
        // Move down until the selected row's last line fits.
        Some(sel) => {
            while top < sel && sum(top, sel) > u32::from(rows) {
                top += 1;
            }
        }
        None => {}
    }
    // Fill the view: back up while everything from the row above fits.
    while top > 0 && sum(top - 1, last) <= u32::from(rows) {
        top -= 1;
    }
    top
}

/// The wheel over a tab list (rule 12): the list's next (down) or previous
/// (up) `Navigation` action, as the drawn tree resolves it.
pub fn wheel(list: &Node, actions: Actions<'_>, down: bool) -> Option<Action> {
    if list.role != Role::TabList {
        return None;
    }
    let nav = actions.all_of_kind(list, ActionKind::Navigation);
    nav.get(usize::from(!down)).map(|a| (*a).clone())
}

/// Text `s` cut to `cells` with `marks` (byte ranges) drawn as search
/// hits over `base`.
fn marked(
    s: &str,
    marks: &[Range<usize>],
    cells: u16,
    base: Style,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let cut = ellipsize(s, cells);
    // The kept prefix (an ellipsis replaces the cut tail).
    let kept = cut.strip_suffix('…').filter(|_| cut != s).unwrap_or(&cut);
    let ell = cut.len() != kept.len();
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut sorted: Vec<&Range<usize>> = marks.iter().collect();
    sorted.sort_by_key(|m| m.start);
    for m in sorted {
        let (start, end) = (m.start.max(at), m.end.min(kept.len()));
        if start >= end || !kept.is_char_boundary(start) || !kept.is_char_boundary(end) {
            continue;
        }
        if let Some(plain) = kept.get(at..start).filter(|p| !p.is_empty()) {
            out.push(Span::styled(plain.to_owned(), base));
        }
        if let Some(hit) = kept.get(start..end) {
            out.push(Span::styled(hit.to_owned(), theme.search_hit(base)));
        }
        at = end;
    }
    if let Some(rest) = kept.get(at..).filter(|p| !p.is_empty()) {
        out.push(Span::styled(rest.to_owned(), base));
    }
    if ell {
        // A match cut away still shows: the ellipsis carries the mark.
        let hidden = marks.iter().any(|m| m.end > kept.len());
        let st = if hidden { theme.search_hit(base) } else { base };
        out.push(Span::styled("…", st));
    }
    out
}

fn spans_width(spans: &[Span<'_>]) -> u16 {
    spans.iter().map(|s| width(&s.content)).sum()
}

fn pad(spans: &mut Vec<Span<'static>>, to: u16, base: Style) {
    let w = spans_width(spans);
    if w < to {
        spans.push(Span::styled(" ".repeat(usize::from(to - w)), base));
    }
}

/// The first line of a row, `cells` wide.
fn row_line(
    row: &Row,
    num_cells: u16,
    cells: u16,
    selected: bool,
    focused: bool,
    theme: &Theme,
) -> Line<'static> {
    let band = selected && (focused || !theme.reverse_states());
    let base = if band {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    // A style inside the band keeps the band's background; in reverse
    // video the band is one colour.
    let on = |st: Style| -> Style {
        if !band {
            st
        } else if theme.reverse_states() {
            base
        } else {
            st.bg(base.bg.unwrap_or(theme.bg))
        }
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    // Marker: the selected row's `▸` (accent only with the keys), else `+`.
    let marker = if selected {
        let st = if focused {
            theme.accented()
        } else {
            theme.muted()
        };
        Span::styled(SELECTED, on(st))
    } else if row.marked {
        Span::styled("+", on(theme.muted()))
    } else {
        Span::styled(" ", base)
    };
    spans.push(marker);
    let num_style = if selected {
        base.add_modifier(Modifier::BOLD)
    } else {
        on(theme.muted())
    };
    spans.push(Span::styled(
        format!("{:>w$}", row.num, w = usize::from(num_cells)),
        num_style,
    ));
    spans.push(if row.edited {
        Span::styled("•", on(Style::default().fg(theme.warn)))
    } else if row.marked && selected {
        // The selected row's marker is its `▸`: the mark moves here.
        Span::styled("+", on(theme.muted()))
    } else {
        Span::styled(" ", base)
    });
    let method = ellipsize(&row.method, METHOD_CELLS);
    spans.push(Span::styled(
        format!("{method:<w$} ", w = usize::from(METHOD_CELLS)),
        base.add_modifier(Modifier::BOLD),
    ));
    // The right end: casts and the status.
    let mut right: Vec<Span<'static>> = Vec::new();
    if let Some(c) = &row.casts {
        right.push(Span::styled(format!("{c} "), on(theme.muted())));
    }
    let (text, st) = match row.status {
        Status::None => (String::new(), base),
        Status::Code(c) => (
            c.to_string(),
            on(theme.http_status(Some(c)).add_modifier(Modifier::BOLD)),
        ),
        Status::Failed => ("✗".to_owned(), on(Style::default().fg(theme.danger))),
        Status::Sending => ("↻".to_owned(), on(Style::default().fg(theme.accent))),
    };
    let st = if row.status_mark {
        theme.search_hit(st)
    } else {
        st
    };
    let fill = STATUS_CELLS.saturating_sub(width(&text));
    right.push(Span::styled(" ".repeat(usize::from(fill)), base));
    right.push(Span::styled(text, st));
    right.push(Span::styled(" ", base));
    let right_w = spans_width(&right);
    if !row.fold.is_empty() {
        spans.push(Span::styled(format!("{} ", row.fold), on(theme.muted())));
    }
    let left_w = spans_width(&spans);
    let room = cells.saturating_sub(left_w).saturating_sub(right_w + 1);
    // The lead (a host) takes at most half of the room.
    let lead_room = if row.lead.is_empty() { 0 } else { room / 2 };
    let lead = marked(
        &row.lead,
        &row.lead_marks,
        lead_room,
        on(theme.muted()),
        theme,
    );
    let lead_w = spans_width(&lead);
    spans.extend(lead);
    spans.extend(marked(
        &row.path,
        &row.path_marks,
        room.saturating_sub(lead_w),
        base,
        theme,
    ));
    pad(&mut spans, cells.saturating_sub(right_w), base);
    spans.extend(right);
    Line::from(spans)
}

/// A result's detail line, `cells` wide.
fn detail_line(d: &Detail, indent: u16, cells: u16, theme: &Theme) -> Line<'static> {
    let muted = theme.muted();
    let mut spans = vec![
        Span::raw(" ".repeat(usize::from(indent))),
        Span::styled(format!("{} ", d.place), muted),
    ];
    let more = if d.more > 0 {
        format!(" +{}", d.more)
    } else {
        String::new()
    };
    let room = cells
        .saturating_sub(spans_width(&spans))
        .saturating_sub(width(&more) + 1);
    // Keep the match in view: cut the text's head when the mark would not
    // fit.
    let (text, mark) = fit_mark(&d.text, &d.mark, room);
    spans.extend(marked(
        &text,
        std::slice::from_ref(&mark),
        room,
        Style::default().fg(theme.text),
        theme,
    ));
    spans.push(Span::styled(more, muted));
    Line::from(spans)
}

/// `text` with its head cut (`…`) so that `mark` ends within `cells`.
fn fit_mark(text: &str, mark: &Range<usize>, cells: u16) -> (String, Range<usize>) {
    let upto = text.get(..mark.end.min(text.len())).unwrap_or(text);
    if width(upto) <= cells.saturating_sub(1) || mark.start == 0 {
        return (text.to_owned(), mark.clone());
    }
    // Drop chars from the front until the mark's end fits behind a `…`.
    let mut cut = 0usize;
    for (i, _) in text.char_indices() {
        if i > mark.start {
            break;
        }
        cut = i;
        let rest = text.get(i..mark.end.min(text.len())).unwrap_or_default();
        if width(rest) < cells.saturating_sub(1) {
            break;
        }
    }
    let tail = text.get(cut..).unwrap_or_default();
    (
        format!("…{tail}"),
        (mark.start - cut + '…'.len_utf8())..(mark.end.min(text.len()) - cut + '…'.len_utf8()),
    )
}

/// Draws tab list `list` of `tree` into `area`, from row `scroll` on
/// (as [`window`] gave it), and records each drawn `Tab` as its node with
/// its press. `press` overrides what a press on row `i` (of the listed
/// tabs) runs (a search result opens at its hit); `focused` says the list
/// has the keys.
#[allow(clippy::too_many_arguments)] // tree, node, side tables, buffer
pub fn draw(
    tree: &Tree,
    list: &Node,
    hints: &Hints,
    actions: Actions<'_>,
    press: &dyn Fn(usize) -> Option<Action>,
    scroll: usize,
    focused: bool,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    // The list's own region (inert to a press) and its wheel: a notch
    // steps to the next or previous tab, over a row or between rows.
    hits.place_node(area, list.id, Part::Body, None);
    let steps = wheel(list, actions, false).zip(wheel(list, actions, true));
    if let Some((up, down)) = &steps {
        hits.wheel_node(list.id, up.clone(), down.clone());
    }
    let tabs = listed(tree, list);
    let num_cells = tabs
        .iter()
        .filter_map(|n| hints.get(&n.id))
        .map(|r| width(&r.num))
        .max()
        .unwrap_or(1)
        .max(2);
    let mut y = area.y;
    for (i, node) in tabs.iter().enumerate().skip(scroll) {
        if y >= area.bottom() {
            break;
        }
        let fallback;
        let row = match hints.get(&node.id) {
            Some(r) => r,
            None => {
                fallback = Row {
                    num: node.label.text.trim_start_matches('#').to_owned(),
                    path: node
                        .value
                        .as_ref()
                        .map(|v| v.text.clone())
                        .unwrap_or_default(),
                    ..Row::default()
                };
                &fallback
            }
        };
        let selected = node.state.contains(NodeState::SELECTED);
        let rect = Rect::new(area.x, y, area.width, row.height().min(area.bottom() - y));
        let line = row_line(row, num_cells, area.width, selected, focused, theme);
        let mut first = Rect { height: 1, ..rect };
        line.render(first, buf);
        if selected && focused && theme.reverse_states() {
            buf.set_style(first, Style::default().add_modifier(Modifier::BOLD));
        }
        if let (Some(d), true) = (&row.detail, rect.height > 1) {
            first.y += 1;
            detail_line(d, num_cells + 2, area.width, theme).render(first, buf);
        }
        // A press shows the tab; where the tab offers them, a double
        // click is its secondary action (rename) and a middle click its
        // destructive one (close), as on every tab label.
        let primary = actions.of_kind(node, ActionKind::Primary).cloned();
        let gesture = match (press(i), primary) {
            (Some(a), _) => Some(HitTarget::Button(Box::new(a))),
            (None, Some(p)) => Some(
                match (
                    actions.of_kind(node, ActionKind::Secondary),
                    actions.of_kind(node, ActionKind::Destructive),
                ) {
                    (Some(d), Some(m)) => HitTarget::Label {
                        press: Box::new(p),
                        double: Box::new(d.clone()),
                        middle: Box::new(m.clone()),
                    },
                    _ => HitTarget::Button(Box::new(p)),
                },
            ),
            (None, None) => None,
        };
        hits.place_node(rect, node.id, Part::Body, gesture);
        if let Some((up, down)) = &steps {
            hits.wheel_node(node.id, up.clone(), down.clone());
        }
        y += rect.height;
    }
}

#[cfg(test)]
// The marks under test are slices of one byte range each.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn the_window_keeps_the_selected_row_in_view_and_moves_little() {
        let h = vec![1u16; 50];
        assert_eq!(window(&h, Some(0), 0, 10), 0);
        assert_eq!(window(&h, Some(9), 0, 10), 0, "still in view");
        assert_eq!(window(&h, Some(10), 0, 10), 1, "one row down");
        assert_eq!(window(&h, Some(3), 20, 10), 3, "up to the row");
        assert_eq!(window(&h, None, 7, 10), 7);
        assert_eq!(window(&h, Some(49), 0, 10), 40);
        // Two-line rows count as two.
        let h2 = vec![2u16; 10];
        assert_eq!(window(&h2, Some(5), 0, 10), 1);
        assert_eq!(window(&[], Some(0), 3, 10), 0);
        assert_eq!(window(&h, Some(5), 0, 0), 5, "no room: the row itself");
        // A list that got shorter under its scroll fills the view again.
        let few = vec![2u16; 5];
        assert_eq!(window(&few, None, 4, 20), 0);
        assert_eq!(window(&few, None, 4, 4), 3, "the last two rows fill it");
        assert_eq!(window(&h, None, 49, 10), 40);
    }

    #[test]
    fn a_mark_is_drawn_as_a_search_hit_and_survives_the_cut() {
        let theme = Theme::dark();
        let base = Style::default().fg(theme.text);
        let spans = marked("/api/login", &[5..10], 20, base, &theme);
        let hit: Vec<&str> = spans
            .iter()
            .filter(|s| s.style == theme.search_hit(base))
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(hit, vec!["login"]);
        // Cut before the mark: the ellipsis carries it.
        let cut = marked("/api/v1/products/login", &[17..22], 8, base, &theme);
        assert_eq!(cut.last().map(|s| s.content.as_ref()), Some("…"));
        assert_eq!(cut.last().map(|s| s.style), Some(theme.search_hit(base)));
        assert!(spans_width(&cut) <= 8);
        // A mark that splits a char is skipped, never a panic.
        let odd = marked("/日本", &[2..3], 10, base, &theme);
        assert_eq!(spans_width(&odd), 5);
    }

    #[test]
    fn a_detail_keeps_its_match_in_view() {
        let text = "a long line of body text before the secret hunter2 and after";
        let at = text.find("hunter2").unwrap_or(0);
        let (t, m) = fit_mark(text, &(at..at + 7), 20);
        assert_eq!(t.get(m.clone()), Some("hunter2"));
        assert!(width(t.get(..m.end).unwrap_or_default()) <= 20);
        let (t, m) = fit_mark("hunter2 first", &(0..7), 20);
        assert_eq!((t.as_str(), m), ("hunter2 first", 0..7));
    }
}
