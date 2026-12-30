//! Drawing the Map lens's surface view (U8, `docs/ux/map.md` §2–§5, §9–§11,
//! §13): the context line, the column header, the tree rows with their
//! `Req` / `Status` / `Sev.` block and the minimap, the states, and the card
//! slot (U9 replaces its body with the node card). Pure functions of the
//! tool's state; they record hit regions and layout notes only.

use hexe_core::findings::Severity;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::{TargetCmd, TreeToggle};
use super::surface::{Mark, Row, RowKind};
use super::{Target, View, SLOT_SURF_ROWS, SURF_TREE};
use crate::action::Action;
use crate::hit::{HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::context_line::{
    self as cl, Badge, BadgeKind, ContextLine, Count, FilterSlot, QuickChip,
};
use crate::shell::lens::{Lens, LensView};
use crate::shell::levels::{self, Level};
use crate::theme::{Depth, Theme};
use crate::tools::proxy::columns;
use crate::tools::proxy::render::empty_state;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, Filled, RenderCx};

/// The narrowest label area before a column drops (§3.4).
pub const MIN_LABEL_AREA: u16 = 24;
/// The `Status` column's cells.
const STATUS_W: u16 = 7;
/// The `Sev.` column's cells.
const SEV_W: u16 = 4;
/// What the minimap costs (a gap and itself).
const MINIMAP_COST: u16 = 2;
/// The narrowest label cut (§3.4).
const MIN_LABEL: usize = 12;

/// Which of the right columns a tree `width` cells wide draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// `Req`, its width.
    pub req: Option<u16>,
    /// `Status`.
    pub status: bool,
    /// `Sev.`.
    pub sev: bool,
    /// The minimap.
    pub minimap: bool,
}

impl Block {
    /// The block's cells (columns and the gaps between them).
    pub fn width(self) -> u16 {
        let parts: Vec<u16> = [
            self.req,
            self.status.then_some(STATUS_W),
            self.sev.then_some(SEV_W),
        ]
        .into_iter()
        .flatten()
        .collect();
        let n = u16::try_from(parts.len()).unwrap_or(0);
        parts.iter().sum::<u16>() + n.saturating_sub(1)
    }

    /// The label area left of the block (§3.4): width − free − block − gap
    /// (− the minimap).
    pub fn label_area(self, width: u16) -> u16 {
        let gap = u16::from(self.width() > 0);
        width
            .saturating_sub(1)
            .saturating_sub(self.width())
            .saturating_sub(gap)
            .saturating_sub(if self.minimap { MINIMAP_COST } else { 0 })
    }

    /// The block for a tree `width` wide: columns drop whole, `Status`
    /// first, then `Req`, then `Sev.`, while the label area would be under
    /// [`MIN_LABEL_AREA`].
    pub fn fit(width: u16, req_w: u16, minimap: bool) -> Self {
        let mut b = Block {
            req: Some(req_w),
            status: true,
            sev: true,
            minimap,
        };
        if b.label_area(width) < MIN_LABEL_AREA {
            b.status = false;
        }
        if b.label_area(width) < MIN_LABEL_AREA {
            b.req = None;
        }
        if b.label_area(width) < MIN_LABEL_AREA {
            b.sev = false;
        }
        b
    }
}

/// Where the surface view's parts go in the tool's `area` (row 0 is the
/// context line's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Parts {
    /// The tree column, row 0 included (the app's context line).
    pub tree: Rect,
    /// The column header row.
    pub header: Rect,
    /// The tree rows.
    pub rows: Rect,
    /// The card column beside the tree, row 0 included (from 100 cells).
    pub card: Option<Rect>,
    /// The peek under the tree (under 100), its rule included.
    pub peek: Option<Rect>,
    /// The whole card over the body (`Enter` under 100).
    pub full: Option<Rect>,
    /// The card stands under the rows, not beside them (MAP-E2: the Map's
    /// area is under [`SIDE_MIN`] cells).
    pub stacked: bool,
}

/// The narrowest Map area that puts the card beside the rows (MAP-E2,
/// `map.md` §31.6: a 118-column terminal less the left panel); under it
/// the card stands below them.
pub const SIDE_MIN: u16 = 88;
/// The rows' share of the body while the card stands under them
/// (percent), and their fewest rows.
const STACK_PCT: u32 = 45;
const STACK_MIN: u16 = 8;
/// Fewest rows a card under the rows needs (its line, the action row and
/// two lines).
const STACK_CARD_MIN: u16 = 4;
/// The rows column beside the card while the hosts stand on the page:
/// its least from 150 columns, and under. It grows with the width
/// ([`ROWS_PCT`]) while the card keeps [`CARD_MIN`] cells.
const COL_WIDE: u16 = 48;
const COL: u16 = 38;
/// The rows column's share of a wide Map (percent).
const ROWS_PCT: u32 = 40;
/// The cells the card (and its message preview) keeps beside wider rows.
const CARD_MIN: u16 = 72;

/// The parts at `level` (`map.md` §9: tree alone under 100, with a peek;
/// tree │ card from 100; the rail is the app's from 150).
pub fn parts(t: &Target, area: Rect, level: Level) -> Parts {
    let body = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    let none = Rect { height: 0, ..body };
    if !level.has_exchange() && t.surface.card_open {
        return Parts {
            tree: Rect { width: 0, ..area },
            header: none,
            rows: none,
            card: None,
            peek: None,
            full: Some(body),
            stacked: false,
        };
    }
    let mut stacked = false;
    let (tree, card) = if !level.has_exchange() {
        (area, None)
    } else if area.width >= SIDE_MIN {
        let (l, c) = match (t.surface.host_only(), t.surface_pct) {
            // One host's rows need less room than the whole tree.
            (true, None) => {
                let least = if level == Level::Three { COL_WIDE } else { COL };
                // QA-3084: paths and titles were cut at a fixed 48 cells
                // beside a mostly empty card.
                let share = u16::try_from(u32::from(area.width) * ROWS_PCT / 100)
                    .unwrap_or(least)
                    .min(area.width.saturating_sub(CARD_MIN));
                let w = least.max(share).min(area.width.saturating_sub(2));
                (
                    Rect { width: w, ..area },
                    Rect {
                        x: area.x.saturating_add(w).saturating_add(1),
                        width: area.width.saturating_sub(w).saturating_sub(1),
                        ..area
                    },
                )
            }
            _ => levels::columns(level, area, t.surface_pct),
        };
        (l, (c.width > 0).then_some(c))
    } else {
        // The card under the rows.
        let body_h = area.height.saturating_sub(1);
        let list = u16::try_from(u32::from(body_h) * STACK_PCT / 100)
            .unwrap_or(body_h)
            .max(STACK_MIN)
            .min(body_h);
        let below = body_h - list;
        if below >= STACK_CARD_MIN {
            stacked = true;
            (
                Rect {
                    height: list.saturating_add(1),
                    ..area
                },
                Some(Rect {
                    y: area.y.saturating_add(1).saturating_add(list),
                    height: below,
                    ..area
                }),
            )
        } else {
            (area, None)
        }
    };
    let mut tbody = Rect {
        y: tree.y.saturating_add(1),
        height: tree.height.saturating_sub(1),
        ..tree
    };
    let mut peek = None;
    if card.is_none() && t.surface.peek {
        if let Some((list, p)) = crate::tools::peek::split(tbody) {
            tbody = list;
            peek = Some(p);
        }
    }
    let header = Rect {
        height: tbody.height.min(1),
        ..tbody
    };
    let rows = Rect {
        y: tbody.y.saturating_add(1),
        height: tbody.height.saturating_sub(1),
        ..tbody
    };
    Parts {
        tree,
        header,
        rows,
        card,
        peek,
        full: None,
        stacked,
    }
}

/// The pane rectangles (tree rows, card) in reading order.
pub fn pane_rects(t: &Target, area: Rect, level: Level) -> Vec<Rect> {
    let p = parts(t, area, level);
    let card = p.card.or(p.peek).or(p.full).unwrap_or(Rect {
        width: 0,
        height: 0,
        ..area
    });
    let tree = Rect {
        y: p.header.y,
        height: p.header.height + p.rows.height,
        ..p.rows
    };
    // U9: the card's preview is the third focus stop while it shows.
    let preview = p
        .card
        .or(p.full)
        .and_then(|c| super::card_render::card_parts(t, c).preview)
        .unwrap_or(Rect {
            width: 0,
            height: 0,
            ..area
        });
    // MAP-E2: the sections stand under the preview.
    let card = match (preview.area(), p.card.or(p.full)) {
        (0, _) | (_, None) => card,
        (_, Some(c)) => super::card_render::card_parts(t, c).list,
    };
    vec![tree, card, preview]
}

/// True when the tree pane has focus.
fn tree_focused(t: &Target, cx: &RenderCx) -> bool {
    cx.show_focus && t.modal.is_none() && t.surface_panes.focus() == SURF_TREE
}

/// Draws the surface view.
pub fn render(
    t: &Target,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    // U9 (G13): the opened exchange takes the whole body (the rail stays,
    // the app's); `Esc` goes back to the same tree row, card row, preview.
    if t.card.exchange {
        super::card_render::render_exchange(t, index, area, frame, hits, cx);
        return;
    }
    // MAP-SRC: a share's file browser stands in the rows' and the card's
    // place (the hosts page stays, the app's).
    if let Some(br) = t.browser.as_deref().filter(|_| t.browsing()) {
        super::shares_render::render(t, br, index, area, frame, hits, cx);
        return;
    }
    let p = parts(t, area, cx.level);
    for (pane, rect) in pane_rects(t, area, cx.level).iter().enumerate() {
        if rect.area() > 0 {
            hits.push(*rect, HitTarget::Pane { tool: index, pane });
        }
    }
    if let Some(full) = p.full {
        super::card_render::render_card(t, index, full, true, frame, hits, cx);
        hits.name(full, crate::tutorial::anchor::Region::MapCard);
        return;
    }
    if let Some(card) = p.card {
        if p.stacked {
            // Under the rows: its line is a rule.
            super::card_render::render_card(t, index, card, true, frame, hits, cx);
        } else {
            // The app's context line covers the tree column only; the card
            // draws its own line over its column (section 8).
            hits.note(index, levels::LINE_SLOT, LayoutNote::Area(p.tree));
            crate::shell::draw_separator(frame.buffer_mut(), p.tree, card, cx.theme);
            super::card_render::render_card(t, index, card, false, frame, hits, cx);
        }
        hits.name(card, crate::tutorial::anchor::Region::MapCard);
    }
    render_tree(t, index, &p, frame, hits, cx);
    if let Some(card) = p.card.filter(|_| !p.stacked) {
        // The separator is the splitter (map.md section 3.4): a drag
        // gutter, the Shift+F11 family and Resize panes move it. Recorded
        // after the tree and the card so it is the topmost region on its
        // column: the pointer's hover cue lights it like every gutter.
        let gutter = Rect::new(card.x.saturating_sub(1), card.y, 1, card.height);
        crate::tools::note_gutters(hits, index, area, &[(0, gutter)]);
    }
    if let Some(peek) = p.peek {
        super::card_render::render_compact(t, index, peek, frame, hits, cx);
        hits.name(peek, crate::tutorial::anchor::Region::MapCard);
    }
}

// ---- the tree ---------------------------------------------------------------

/// The chain the tree's empty-state keys resolve in.
fn tree_chain() -> Vec<Context> {
    vec![
        Context::MapTree,
        Context::List,
        Context::Sitemap,
        Context::Services,
        Context::Target,
    ]
}

fn render_tree(
    t: &Target,
    index: TabId,
    p: &Parts,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let s = &t.surface;
    let area = Rect {
        y: p.header.y,
        height: p.header.height + p.rows.height,
        ..p.rows
    };
    if area.area() == 0 {
        return;
    }
    hits.name(area, crate::tutorial::anchor::Region::Map);
    hits.name(area, crate::tutorial::anchor::Region::MapTree);
    hits.note(index, SLOT_SURF_ROWS, LayoutNote::Area(p.rows));
    let chain = tree_chain();
    let fill = |l: &str| fill_marked(l, &chain, &cx.labels, &cx.values);
    let key = |a: &Action, fallback: &str| {
        cx.labels
            .primary_full(a, &chain)
            .unwrap_or_else(|| fallback.to_owned())
    };
    // States (§3.10).
    if let Some(e) = t.tree.error() {
        let rebuild = key(&Action::Target(TargetCmd::Rebuild), "Rebuild site map");
        empty_state(
            &[
                "Map unavailable".to_owned(),
                columns::clean(e),
                format!("{rebuild} try again"),
            ],
            area,
            frame,
            theme,
        );
        return;
    }
    let rows = s.rows();
    if s.host_count() == 0 {
        if (!t.tree.loaded() && t.tree.busy()) || !s.loaded() {
            empty_state(&["Loading the map…".to_owned()], area, frame, theme);
            return;
        }
        let room = usize::from(area.width.saturating_sub(2));
        let mut lines: Vec<Filled> = Vec::new();
        for l in [
            "No hosts yet",
            "Browse through {proxy.listener}",
            "or import an nmap scan with {target.services.import}",
            "Hosts, services and paths appear here",
        ] {
            let whole = fill(l);
            match l.split_once(" {") {
                Some((head, tail)) if columns::cells(&whole.text) > room => {
                    lines.push(fill(head));
                    lines.push(fill(&format!("{{{tail}")));
                }
                _ => lines.push(whole),
            }
        }
        empty_state(&lines, area, frame, theme);
        return;
    }
    if rows.is_empty() {
        let f = &t.tree.filter;
        if f.in_scope && t.scope().is_empty() {
            // The chip changes nothing without a rule (it toasts); a scope
            // with rules but nothing in it says so.
        }
        if f.in_scope && !t.scope().is_empty() && f.text.trim().is_empty() {
            empty_state(
                &[
                    fill("Nothing is in scope"),
                    fill("Add a rule: {target.scope.include}"),
                ],
                area,
                frame,
                theme,
            );
            return;
        }
        let hidden = s.hidden_hosts();
        let sfx = if hidden == 1 { "" } else { "s" };
        empty_state(
            &[
                fill("No matching rows"),
                fill(&format!("{hidden} host{sfx} hidden by the filter")),
                fill("{nav.search} edit · {target.filter.clear} clear filters"),
            ],
            area,
            frame,
            theme,
        );
        return;
    }
    // MAP-E2: with the hosts on the page the rows are the shown host's.
    let (lo, hi) = s.bounds();
    let first_depth = u16::from(s.host_only());
    let clipped = hi.saturating_sub(lo) > usize::from(p.rows.height);
    let minimap = clipped && theme.glyphs.minimap() && theme.depth() != Depth::None;
    let block = Block::fit(area.width, s.req_width(), minimap);
    let note = NoteFacts {
        unconstrained: t.tree.view().is_unconstrained(),
        clipped: t.tree.map().is_clipped() && !t.tree.map().is_truncated(),
        plain: !theme.glyphs.minimap(),
    };
    render_header(&note, p.header, frame, hits, cx);
    if hi == lo {
        // A host with nothing under it (or every kind of it unchecked).
        let header = s
            .selected_row()
            .is_some_and(|r| matches!(r.kind, RowKind::Group(_)));
        let text = if header {
            "a group of hosts · select a host".to_owned()
        } else if t.shown_host_closed() {
            fill("{target.expand} or a click opens this host").text
        } else if t.tree.filter.is_active() {
            "nothing here passes the filter".to_owned()
        } else {
            "no service known yet".to_owned()
        };
        frame.buffer_mut().set_stringn(
            p.rows.x.saturating_add(3),
            p.rows.y,
            &text,
            usize::from(p.rows.width.saturating_sub(3)),
            Style::default().fg(theme.text_disabled),
        );
        return;
    }
    // The page has the keys: the rows' selection is not the focus cue.
    let focused = tree_focused(t, cx) && !t.keys_on_page();
    // Plain glyphs: `*` `o` `x` markers, `>` `v` arrows; the status
    // bar reads as text with plain glyphs or no colour (§3.5).
    let plain = !theme.glyphs.minimap();
    let text_status = plain || theme.depth() == Depth::None;
    let mut unseen_named = false;
    for k in 0..p.rows.height {
        let i = s.offset() + usize::from(k);
        if i >= hi {
            break;
        }
        let Some(row) = rows.get(i) else { break };
        let r = Rect {
            y: p.rows.y + k,
            height: 1,
            ..p.rows
        };
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: SURF_TREE,
                row: row_no,
            },
        );
        // `row:<path>` (EG5 review §10 item 14): the row by its index.
        hits.name(r, crate::tutorial::anchor::Region::MapRow(row_no));
        let selected = s.selected() == Some(i);
        if selected {
            hits.name(r, crate::tutorial::anchor::Region::SelectedRow);
        }
        if row.unseen && !unseen_named {
            unseen_named = true;
            hits.name(r, crate::tutorial::anchor::Region::MapUnseen);
        }
        let title = match row.kind {
            RowKind::Service(h, sv) => s
                .tree()
                .hosts
                .get(h)
                .and_then(|h| h.services.get(sv))
                .map(super::surface::svc_title),
            _ => None,
        };
        let (line, arrow_x) = row_line(
            row,
            title.as_deref(),
            (selected, focused),
            &block,
            r.width,
            (plain, text_status, first_depth),
            theme,
        );
        frame.render_widget(Paragraph::new(line), r);
        if let Some(ax) = arrow_x {
            hits.push(
                Rect::new(r.x + ax, r.y, 1, 1),
                HitTarget::Button(Box::new(Action::Target(TargetCmd::ToggleRow(row_no)))),
            );
        }
    }
    if minimap {
        render_minimap(t, index, p.rows, (lo, hi), frame, hits, theme);
    } else {
        // No minimap (plain glyphs, no colour): the plain scroll bar.
        let n = u64::try_from(hi - lo).unwrap_or(u64::MAX);
        let off = u64::try_from(s.offset().saturating_sub(lo)).unwrap_or(u64::MAX);
        let buf = frame.buffer_mut();
        crate::ui::kit::scrollbar::pane(p.rows, (index, SURF_TREE), n, off, buf, hits, theme);
    }
}

/// What the header's note says (ST0.d, QA-2776).
#[derive(Debug, Clone, Copy)]
pub(super) struct NoteFacts {
    /// No scope rule is enabled: everything counts as in scope.
    pub unconstrained: bool,
    /// One path was too deep or too long for the map (the rest is whole;
    /// a full map says so on its own cap row instead).
    pub clipped: bool,
    /// Plain glyphs (`*` `o`).
    pub plain: bool,
}

/// The header's note in at most `room` cells (ST0.d, QA-2776; the classic
/// Site map's bottom note): `No rules · all in scope` or the mark legend
/// `● in scope · ○ partly`, then `Long paths cut` or `Paths cut` when a
/// path was clipped. The legend is never cut: what does not fit is left
/// out, the path note first in its shorter form, then the legend.
pub(super) fn map_note(f: &NoteFacts, room: usize, theme: &Theme) -> Vec<Span<'static>> {
    let muted = Style::default().fg(theme.text_muted);
    let legend: Vec<Span<'static>> = if f.unconstrained {
        vec![Span::styled("No rules · all in scope", muted)]
    } else {
        let glyph = |m: Mark| m.glyph(f.plain).unwrap_or(" ");
        vec![
            Span::styled(glyph(Mark::In), muted),
            Span::styled(" in scope · ", muted),
            Span::styled(glyph(Mark::Partial), muted),
            Span::styled(" partly", muted),
        ]
    };
    let width = |v: &[Span<'static>]| v.iter().map(Span::width).sum::<usize>();
    let cuts: &[&str] = if f.clipped {
        &["Long paths cut", "Paths cut"]
    } else {
        &[]
    };
    let lw = width(&legend);
    for cut in cuts {
        if lw + 3 + columns::cells(cut) <= room {
            let mut out = legend;
            out.push(Span::styled(" · ", muted));
            out.push(Span::styled((*cut).to_owned(), muted));
            return out;
        }
    }
    if lw <= room {
        return legend;
    }
    cuts.iter()
        .rev()
        .find(|c| columns::cells(c) <= room)
        .map(|c| vec![Span::styled((*c).to_owned(), muted)])
        .unwrap_or_default()
}

/// The rows' first line (MAP-E2, `map.md` §31.3): the chips `all ·
/// • visited N · ◌ found N` (the `Toolbar` node `seen`, drawn by its
/// role), and the scope note (ST0.d) flush right where it fits.
fn render_header(
    note: &NoteFacts,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    if rect.area() == 0 {
        return;
    }
    let used = hits.seen_bar(rect, frame, cx);
    let room = usize::from(rect.width).saturating_sub(usize::from(used) + 3);
    let spans = map_note(note, room, cx.theme);
    if spans.is_empty() {
        return;
    }
    let w = u16::try_from(spans.iter().map(Span::width).sum::<usize>()).unwrap_or(u16::MAX);
    let at = Rect {
        x: rect.right().saturating_sub(w.saturating_add(1)),
        width: w,
        ..rect
    };
    if at.x >= rect.x {
        frame.render_widget(Paragraph::new(Line::from(spans)), at);
    }
}

/// The x offsets of the block's columns in a row `width` wide.
fn block_x(b: &Block, width: u16) -> (Option<u16>, Option<u16>, Option<u16>) {
    let end = width
        .saturating_sub(1)
        .saturating_sub(if b.minimap { MINIMAP_COST } else { 0 });
    let mut x = end.saturating_sub(b.width());
    let req = b.req.map(|rw| {
        let at = x;
        x = x + rw + 1;
        at
    });
    let status = b.status.then(|| {
        let at = x;
        x = x + STATUS_W + 1;
        at
    });
    let sev = b.sev.then_some(x);
    (req, status, sev)
}

/// One tree row and the x of its arrow (a click target).
fn row_line(
    row: &Row,
    title: Option<&str>,
    (selected, focused): (bool, bool),
    block: &Block,
    width: u16,
    (plain, text_status, first_depth): (bool, bool, u16),
    theme: &Theme,
) -> (Line<'static>, Option<u16>) {
    // A service reads `smb 445` (MAP-E2); every other row its own label.
    let row_label = title.unwrap_or(&row.label);
    let band = selected && (focused || !theme.reverse_states());
    let base = if band {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c: Color| theme.tint(base, c, band);
    let muted = tint(if band {
        theme.selection_fg
    } else {
        theme.text_muted
    });
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(16);
    let marker = if focused {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    spans.push(Span::styled(if selected { "▸" } else { " " }, marker));
    let mark = row.mark.and_then(|m| m.glyph(plain)).unwrap_or(" ");
    spans.push(Span::styled(mark, muted));
    spans.push(Span::styled(" ", base));
    // QA-2225, MAP-E2: a row that draws nothing in the block (a found
    // path, a service nobody requested) may use those cells for its detail.

    let free_block = row.req.is_none() && row.bar.is_none() && row.sev.is_none();
    let label_area = usize::from(if free_block {
        Block {
            req: None,
            status: false,
            sev: false,
            minimap: block.minimap,
        }
        .label_area(width)
    } else {
        block.label_area(width)
    });
    let mut indent = usize::from(row.depth.saturating_sub(first_depth)) * 2;
    indent = indent.min(usize::from(width / 3));
    // Cap rows: a muted (or `warn`) line at the row's indent.
    match row.kind {
        RowKind::More(n) => {
            let text = if n == 0 {
                "… more · filter to narrow".to_owned()
            } else {
                format!("… {n} more · filter to narrow")
            };
            spans.push(Span::styled(
                columns::fit(
                    &text,
                    u16::try_from(label_area.saturating_sub(3)).unwrap_or(0),
                ),
                muted,
            ));
            return (Line::from(spans), None);
        }
        RowKind::Full => {
            let text = "Map full · showing the first 200 000 items";
            spans.push(Span::styled(
                columns::fit(
                    text,
                    u16::try_from(label_area.saturating_sub(3)).unwrap_or(0),
                ),
                tint(theme.warn),
            ));
            return (Line::from(spans), None);
        }
        _ => {}
    }
    let label_w = columns::cells(row_label);
    let detail_w = columns::cells(&row.detail)
        + row.warn.map_or(0, |w| {
            columns::cells(w) + if row.detail.is_empty() { 0 } else { 3 }
        });
    // Label then detail (§3.4 truncation: detail first, then the label,
    // never under 12 cells, then the indent stops growing).
    let mut room = label_area.saturating_sub(5 + indent);
    if room < MIN_LABEL.min(label_w) {
        let need = MIN_LABEL.min(label_w) - room;
        let cut = need.min(indent);
        indent -= cut;
        room += cut;
    }
    let arrow = match (row.has_children, row.expanded, plain) {
        (true, true, false) => "▼",
        (true, false, false) => "▶",
        (true, true, true) => "v",
        (true, false, true) => ">",
        // MAP-E2 (F6): a path that folds nothing shows whether it was
        // requested (`•`) or only found (`◌`) where its arrow would be;
        // MAP-SRC: a share, whether its top was listed.
        (false, ..) => match row.kind {
            RowKind::Share { listed, .. } => listed.map_or(" ", |v| seen_glyph(v, plain)),
            _ => seen_of(row).map_or(" ", |v| seen_glyph(v, plain)),
        },
    };
    spans.push(Span::styled(" ".repeat(indent), base));
    let arrow_x = row
        .has_children
        .then(|| u16::try_from(3 + indent).unwrap_or(u16::MAX))
        .filter(|x| *x < width);
    spans.push(Span::styled(arrow, tint(theme.text_muted)));
    spans.push(Span::styled(" ", base));
    let label_style = if row.unseen {
        tint(theme.text_disabled)
    } else if row.muted {
        muted
    } else if row.host || matches!(row.kind, RowKind::Share { .. }) {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    let label = columns::fit(row_label, u16::try_from(room).unwrap_or(u16::MAX));
    let shown_label = columns::cells(&label);
    spans.push(Span::styled(label, label_style));
    let mut used = 5 + indent + shown_label;
    let detail_room = room.saturating_sub(shown_label + 2);
    if detail_w > 0 && detail_room >= 2 {
        spans.push(Span::styled("  ", base));
        used += 2;
        let detail_style = if row.unseen {
            tint(theme.text_disabled)
        } else {
            muted
        };
        let mut left = detail_room;
        // QA-2225: the `warn` note (`filtered`, `shared name`) is kept and
        // the detail before it cut, while the detail keeps a few cells.
        let sep = if row.detail.is_empty() { "" } else { " · " };
        let warn_w = row
            .warn
            .map_or(0, |w| columns::cells(sep) + columns::cells(w));
        let keep_warn = row.warn.is_some()
            && (columns::cells(&row.detail) + warn_w <= left
                || left >= warn_w + DETAIL_BESIDE_WARN);
        if !row.detail.is_empty() {
            let room = if keep_warn {
                left.saturating_sub(warn_w)
            } else {
                left
            };
            let d = fit_detail(row, room);
            let dw = columns::cells(&d);
            left = left.saturating_sub(dw);
            used += dw;
            spans.push(Span::styled(d, detail_style));
        }
        if let (Some(w), true) = (row.warn, keep_warn) {
            if warn_w <= left {
                used += warn_w;
                spans.push(Span::styled(sep.to_owned(), detail_style));
                spans.push(Span::styled(w.to_owned(), tint(theme.warn)));
            }
        }
    }
    if free_block {
        pad_to_width(&mut spans, used, width, base);
        return (Line::from(spans), arrow_x);
    }
    // The block, right-aligned.
    let (req_x, status_x, sev_x) = block_x(block, width);
    let pad_to = |spans: &mut Vec<Span<'static>>, used: &mut usize, x: u16| {
        let x = usize::from(x);
        if x > *used {
            spans.push(Span::styled(" ".repeat(x - *used), base));
            *used = x;
        }
    };
    if let (Some(x), Some(rw)) = (req_x, block.req) {
        pad_to(&mut spans, &mut used, x);
        let text = row
            .req
            .map(hexe_core::surface::req_text)
            .unwrap_or_default();
        let text = format!("{text:>w$}", w = usize::from(rw));
        used += columns::cells(&text);
        spans.push(Span::styled(text, base));
    }
    if let Some(x) = status_x {
        pad_to(&mut spans, &mut used, x);
        used += usize::from(STATUS_W);
        status_spans(row.bar, text_status, band, base, theme, &mut spans);
    }
    if let Some(x) = sev_x {
        pad_to(&mut spans, &mut used, x);
        used += usize::from(SEV_W);
        match row.sev.filter(|s| *s != Severity::None) {
            Some(s) => {
                let st = crate::tools::findings::severity_style(s, theme);
                let st = if band { base.patch(st) } else { st };
                spans.push(Span::styled(badge(s), st));
            }
            None => spans.push(Span::styled("    ", base)),
        }
    }
    pad_to(&mut spans, &mut used, width);
    (Line::from(spans), arrow_x)
}

/// Fewest detail cells drawn beside a kept `warn` note (QA-2225).
const DETAIL_BESIDE_WARN: usize = 4;

/// A row's detail in `room` cells (QA-2225): an unseen row cuts its source
/// word first and keeps the status (`found by ffuf im… 403`); every other
/// detail is cut at its end.
fn fit_detail(row: &Row, room: usize) -> String {
    let fit = |s: &str, n: usize| columns::fit(s, u16::try_from(n).unwrap_or(u16::MAX));
    if columns::cells(&row.detail) <= room {
        return row.detail.clone();
    }
    let found = row.at.as_ref().and_then(|a| a.found_by.as_ref());
    if let (true, Some((src, Some(st)))) = (row.unseen, found) {
        let head = "found by ";
        let tail = format!(" {st}");
        let mid = room
            .saturating_sub(columns::cells(head))
            .saturating_sub(columns::cells(&tail));
        if mid >= 2 {
            return format!("{head}{}{tail}", fit(src, mid));
        }
        let short = format!("found {st}");
        if columns::cells(&short) <= room {
            return short;
        }
    }
    fit(&row.detail, room)
}

/// Blank cells from `used` to `width`.
fn pad_to_width(spans: &mut Vec<Span<'static>>, used: usize, width: u16, base: Style) {
    let w = usize::from(width);
    if w > used {
        spans.push(Span::styled(" ".repeat(w - used), base));
    }
}

/// The 4-cell severity word (`theme.severity`'s labels).
pub fn badge(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "CRIT",
        Severity::High => "HIGH",
        Severity::Medium => "MED ",
        Severity::Low => "LOW ",
        Severity::Info | Severity::None => "INFO",
    }
}

/// True for a path that was requested, false for one only found; `None`
/// for a row that is neither (a host, a service, a folder nobody asked
/// for itself).
pub(super) fn seen_of(row: &Row) -> Option<bool> {
    if !matches!(row.kind, RowKind::Path { .. }) {
        return None;
    }
    if row.unseen {
        return Some(false);
    }
    row.at
        .as_ref()
        .is_some_and(|a| !a.methods.trim().is_empty() || a.method.is_some())
        .then_some(true)
}

/// The mark of a visited (`•`) or found (`◌`) path, and its plain twin
/// (`+`, `?`: the scope marks own `*` and `o`).
pub(super) fn seen_glyph(visited: bool, plain: bool) -> &'static str {
    match (visited, plain) {
        (true, false) => "•",
        (false, false) => "◌",
        (true, true) => "+",
        (false, true) => "?",
    }
}

/// The `Status` column's seven cells (MAP-E2, replacing the §3.5 bar): the
/// classes seen as text, each in its colour: `2xx` for one class,
/// `2·3·4` for several. `plain`: no colour (the text says it all).
fn status_spans(
    bar: Option<[u64; 4]>,
    plain: bool,
    band: bool,
    base: Style,
    theme: &Theme,
    out: &mut Vec<Span<'static>>,
) {
    let w = usize::from(STATUS_W);
    let classes: Vec<u16> = bar
        .map(|c| {
            (2u16..=5)
                .zip(c)
                .filter(|(_, n)| *n > 0)
                .map(|(k, _)| k)
                .collect()
        })
        .unwrap_or_default();
    let style = |class: u16| -> Style {
        if plain {
            return base;
        }
        let fg = match class {
            2 => theme.text_muted,
            3 => theme.info,
            4 => theme.warn,
            _ => theme.danger,
        };
        theme.tint(base, fg, band)
    };
    let mut used = 0usize;
    match classes.as_slice() {
        [] => {}
        [one] => {
            out.push(Span::styled(format!("{one}xx"), style(*one)));
            used = 3;
        }
        many => {
            for (k, class) in many.iter().enumerate() {
                if k > 0 {
                    out.push(Span::styled("·", theme.tint(base, theme.text_muted, band)));
                    used += 1;
                }
                out.push(Span::styled(class.to_string(), style(*class)));
                used += 1;
            }
        }
    }
    out.push(Span::styled(" ".repeat(w.saturating_sub(used)), base));
}

/// The minimap in the last column of `rows` (§3.8): ticks mark rows with a
/// badge (`danger` high and critical, `warn` medium). It is the tree's
/// scroll bar (playtest A3): a press brings the view there, a drag follows.
fn render_minimap(
    t: &Target,
    index: TabId,
    rows: Rect,
    (lo, hi): (usize, usize),
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    theme: &Theme,
) {
    let s = &t.surface;
    // The listed rows (MAP-E2: the shown host's), counted from `lo`.
    let n = u64::try_from(hi.saturating_sub(lo)).unwrap_or(u64::MAX);
    if rows.width == 0 || n == 0 {
        return;
    }
    let offset = s.offset().saturating_sub(lo);
    // The badge rows the build listed (QA-2201: never a walk over every
    // row per frame): O(slices · log badges + badges).
    let badges = s.badges();
    let x = rows.right() - 1;
    let slices = u64::from(rows.height) * 2;
    let view = (offset as u64)..(offset as u64).saturating_add(u64::from(rows.height));
    let slice = |j: u64| -> Color {
        let from = j.saturating_mul(n) / slices;
        let to = ((j + 1).saturating_mul(n) / slices).max(from + 1);
        let from_row = lo.saturating_add(usize::try_from(from).unwrap_or(usize::MAX));
        let to_row = lo.saturating_add(usize::try_from(to.min(n)).unwrap_or(usize::MAX));
        let start = badges.partition_point(|(i, _)| *i < from_row);
        let worst = badges
            .iter()
            .skip(start)
            .take_while(|(i, _)| *i < to_row)
            .map(|(_, sev)| *sev)
            .max();
        let in_view = from < view.end && to > view.start;
        match worst {
            Some(Severity::Critical | Severity::High) => theme.danger,
            Some(Severity::Medium) => theme.warn,
            _ if in_view && theme.depth() == Depth::C16 => theme.text,
            _ if in_view => theme.text_muted,
            _ => theme.border,
        }
    };
    let buf = frame.buffer_mut();
    for k in 0..rows.height {
        let j = u64::from(k);
        if let Some(cell) = buf.cell_mut((x, rows.y + k)) {
            cell.set_symbol(crate::shell::glyphs::MINIMAP);
            cell.set_style(Style::default().fg(slice(2 * j)).bg(slice(2 * j + 1)));
        }
    }
    let track = Rect::new(x, rows.y, 1, rows.height);
    let off = u64::try_from(offset).unwrap_or(u64::MAX);
    crate::ui::kit::scrollbar::minimap(track, (index, SURF_TREE), n, off, hits);
}

// ---- the card slot ------------------------------------------------------------

/// What the card slot shows for the selected row until the node card (U9):
/// its title, `kind · where · scope`, and fact rows from the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    /// The node's title.
    pub title: String,
    /// `host`, `service`, `endpoint`.
    pub kind: &'static str,
    /// The origin or host it sits on (none when the title names it).
    pub place: Option<String>,
    /// The scope word (none without an enabled include rule).
    pub scope: Option<&'static str>,
    /// Fact rows: label, value, `warn`.
    pub facts: Vec<(&'static str, String, bool)>,
}

fn status_text(c: [u64; 4]) -> String {
    ["2xx", "3xx", "4xx", "5xx"]
        .iter()
        .zip(c)
        .filter(|(_, n)| *n > 0)
        .map(|(l, n)| format!("{l} {n}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The card of the selected row.
pub fn card_of(t: &Target) -> Option<CardView> {
    let s = &t.surface;
    let row = s.selected_row()?;
    let tree = s.tree();
    // F-KB-04 (ux-loop iter 2): with no scope rule a host card says so
    // (tools read the scope strictly), never a stale `in scope`.
    let scope = row
        .scope
        .map(Mark::word)
        .or_else(|| (row.host && t.tree.view().scope().is_empty()).then_some("not in scope"));
    let mut facts: Vec<(&'static str, String, bool)> = Vec::new();
    let req = |facts: &mut Vec<(&'static str, String, bool)>, row: &Row| match row.req {
        Some(n) => {
            facts.push(("Requests", n.to_string(), false));
            if let Some(b) = row.bar {
                facts.push(("Status", status_text(b), false));
            }
        }
        None => facts.push(("Requests", "no requests yet".to_owned(), false)),
    };
    let finding = |facts: &mut Vec<(&'static str, String, bool)>, row: &Row| {
        if let Some(sev) = row.sev.filter(|s| *s != Severity::None) {
            // QA-2213: a collapsed row's badge is the worst below it.
            let place = if row.sev_below {
                "worst below this node"
            } else {
                "on this node"
            };
            facts.push(("Findings", format!("{} {place}", badge(sev).trim()), false));
        }
    };
    match row.kind {
        RowKind::Host(hi) => {
            let h = tree.hosts.get(hi)?;
            if !h.addresses.is_empty() {
                let addrs: Vec<String> = h.addresses.iter().map(|a| columns::clean(a)).collect();
                facts.push(("Address", addrs.join(" · "), false));
            }
            let names: Vec<String> = h
                .traffic
                .iter()
                .filter(|n| **n != h.label)
                .map(|n| columns::clean(n))
                .collect();
            if !names.is_empty() {
                facts.push(("Names", names.join(" · "), false));
            }
            if let Some(os) = &h.os {
                facts.push(("OS", columns::clean(os), false));
            }
            if !h.shared_names.is_empty() {
                // QA-2212: traffic under the name joins the first such host.
                let names: Vec<String> = h.shared_names.iter().map(|n| columns::clean(n)).collect();
                facts.push((
                    "Shared name",
                    format!("{} · another scanned host has it too", names.join(" · ")),
                    true,
                ));
            }
            if h.down {
                facts.push(("State", "down".to_owned(), true));
            }
            facts.push(("Services", h.services.len().to_string(), false));
            req(&mut facts, row);
            finding(&mut facts, row);
            Some(CardView {
                title: row.label.clone(),
                kind: "host",
                place: None,
                scope,
                facts,
            })
        }
        RowKind::Service(hi, si) => {
            let h = tree.hosts.get(hi)?;
            let svc = h.services.get(si)?;
            let product = [svc.product.as_deref(), svc.version.as_deref()]
                .into_iter()
                .flatten()
                .map(columns::clean)
                .collect::<Vec<_>>()
                .join(" ");
            if !product.is_empty() {
                facts.push(("Product", product, false));
            }
            if svc.synthesised() {
                facts.push(("Source", "seen in traffic · not scanned".to_owned(), false));
            } else if !svc.state.is_empty() {
                facts.push(("State", columns::clean(&svc.state), svc.filtered()));
            }
            req(&mut facts, row);
            finding(&mut facts, row);
            Some(CardView {
                title: format!("{} on {}", row.label, columns::clean(&h.label)),
                kind: "service",
                place: None,
                scope,
                facts,
            })
        }
        RowKind::Path { host, svc, .. } => {
            let h = tree.hosts.get(host)?;
            let sv = h.services.get(svc)?;
            let at = row.at.as_ref()?;
            let title = if at.path.is_empty() {
                "/".to_owned()
            } else {
                columns::clean(&at.path)
            };
            // EG5: a method row's card names the method first.
            let title = match &at.method {
                Some(m) => format!("{} {title}", columns::clean(m)),
                None => title,
            };
            if row.unseen {
                match &at.found_by {
                    Some((src, Some(st))) => {
                        facts.push(("Found by", format!("{src} · {st}"), false))
                    }
                    Some((src, None)) => facts.push(("Found by", src.clone(), false)),
                    None => {}
                }
                if let Some(s) = &at.seen_as {
                    facts.push(("Seen as", s.clone(), false));
                }
            }
            // QA-2208: the origins one path row stands for.
            if at.origins.len() > 1 {
                let os: Vec<String> = at
                    .origins
                    .iter()
                    .map(|o| columns::clean(&o.label()))
                    .collect();
                facts.push(("Origins", os.join(" · "), false));
            }
            req(&mut facts, row);
            if !row.unseen {
                if !at.methods.is_empty() {
                    facts.push(("Methods", at.methods.clone(), false));
                }
                if !at.params.is_empty() {
                    facts.push(("Params", at.params.join(" · "), false));
                }
            }
            finding(&mut facts, row);
            Some(CardView {
                title,
                kind: "endpoint",
                place: Some(format!("{}:{}", columns::clean(&h.label), sv.port)),
                scope,
                facts,
            })
        }
        RowKind::Share { host, share, .. } => {
            let h = tree.hosts.get(host)?;
            let r = s.shares().get(share)?;
            // Each account a tool looked as, newest first.
            for a in r.access.iter().take(3) {
                let may = match (a.read, a.write) {
                    (true, true) => "READ · WRITE",
                    (true, false) => "READ",
                    (false, true) => "WRITE",
                    (false, false) => "no access",
                };
                facts.push((
                    "Access",
                    format!("{may}  as {}", columns::clean(&a.identity)),
                    a.write,
                ));
            }
            if let Some(t) = r.share_type.as_deref().filter(|t| !t.is_empty()) {
                facts.push(("Type", columns::clean(t), false));
            }
            if let Some(remark) = r.remark.as_deref().filter(|x| !x.trim().is_empty()) {
                facts.push(("Remark", format!("“{}”", columns::clean(remark)), false));
            }
            facts.push((
                "Listing",
                if r.listed {
                    "in the store · opening it sends nothing".to_owned()
                } else {
                    "not listed yet · opening it asks first".to_owned()
                },
                false,
            ));
            if r.listed {
                if r.unopened > 0 {
                    facts.push(("Not opened", format!("{} folders", r.unopened), false));
                }
                if r.interesting > 0 {
                    facts.push(("Interesting", format!("{} names", r.interesting), false));
                }
                if r.changed > 0 {
                    facts.push(("Changed", format!("{} entries", r.changed), false));
                }
            }
            let at = super::shares::location(r.kind, &columns::clean(&h.label), &row.label, &[]);
            facts.push((super::shares::location_label(r.kind), at, false));
            Some(CardView {
                title: row.label.clone(),
                kind: r.kind.noun(),
                place: Some(columns::clean(&h.label)),
                scope,
                facts,
            })
        }
        RowKind::Group(_) | RowKind::More(_) | RowKind::Full => None,
    }
}

// ---- the context line -----------------------------------------------------------

/// The Map lens's context line over the tree column (§2): ` Map ` (no
/// rail), `surface  scope N  creds N`, the filter, the chips, `N hosts`.
pub fn context_line<'a>(t: &'a Target, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Map, Some(LensView::Surface));
    let rules = t.scope().include.iter().filter(|r| r.enabled).count()
        + t.scope().exclude.iter().filter(|r| r.enabled).count();
    if let Some(sw) = line.switcher.as_mut() {
        sw.late = true;
        for item in &mut sw.items {
            match item.press {
                Action::Target(TargetCmd::ShowScope) if rules > 0 => {
                    item.label = format!("scope {rules}");
                }
                Action::Target(TargetCmd::ShowCredentials) => {
                    if t.creds.unavailable() {
                        item.label = "creds –".to_owned();
                    } else if !t.creds.refs.is_empty() {
                        item.label = format!("creds {}", t.creds.refs.len());
                    }
                }
                _ => {}
            }
        }
    }
    let chain = t.surface_chain(SURF_TREE);
    let key = cx
        .labels
        .primary_compact(&Action::Search, &chain)
        .unwrap_or_else(|| "/".to_owned());
    // MAP-SRC: in the file browser the line's field is the find, over
    // every listed share; the Map's chips have no rows to filter.
    if let Some(br) = t.browser.as_deref().filter(|_| t.browsing()) {
        line.filter = Some(match &br.find {
            Some(f) => FilterSlot::Editing {
                prefix: "find ".to_owned(),
                input: cl::Field::Line(f),
                placeholder: "a name, in every listed share",
                focused: tree_focused(t, cx),
            },
            None if !br.find_text.trim().is_empty() => FilterSlot::Active {
                key,
                text: columns::clean(&br.find_text),
            },
            None => FilterSlot::Idle { key },
        });
        line.count = Some(Count {
            shown: br.len() as u64,
            total: None,
            noun: "entries",
        });
        line.position = Some(columns::fit(
            &columns::clean(&super::shares::location(
                br.kind(),
                &br.host_label,
                br.share_name(),
                &br.path,
            )),
            60,
        ));
        if cx.side_page && t.page_offered() {
            line.switcher = None;
            line.rail = true;
        }
        return line;
    }
    let filter = &t.tree.filter;
    line.filter = Some(match &t.filter {
        Some(f) => FilterSlot::Editing {
            prefix: format!("{key} "),
            input: cl::Field::Line(f),
            placeholder: "host, port, path, method",
            focused: tree_focused(t, cx),
        },
        None if !filter.text.trim().is_empty() => FilterSlot::Active {
            key,
            text: columns::clean(&filter.text),
        },
        None => FilterSlot::Idle { key },
    });
    // F-KB-04: with no scope rule the `in scope` filter has nothing to
    // keep, so its chip goes (unless it is on: then it stays to be undone).
    let no_rules = t.tree.view().scope().is_empty();
    line.chips = [
        (TreeToggle::InScope, "in scope"),
        (TreeToggle::Hide404, "hide:404"),
        (TreeToggle::HideStatic, "hide:static"),
    ]
    .into_iter()
    .filter(|(c, _)| *c != TreeToggle::InScope || !no_rules || filter.is_on(*c))
    .map(|(c, label)| {
        QuickChip::filter(label, filter.is_on(c), Action::Target(TargetCmd::Filter(c)))
    })
    .collect();
    if filter.is_active() {
        line.chips.push(QuickChip::command(
            "clear",
            Action::Target(TargetCmd::Filter(TreeToggle::Clear)),
        ));
    }
    if t.surface.error().is_some() {
        line.badges.push(Badge {
            text: "scan data unavailable".to_owned(),
            kind: BadgeKind::Warn,
            action: Some(Action::Target(TargetCmd::Rebuild)),
        });
    }
    // A build running longer than `SLOW_AFTER` (the old rows stay).
    if t.surface.updating() {
        line.badges.push(Badge {
            text: "updating…".to_owned(),
            kind: BadgeKind::Quiet,
            action: None,
        });
    }
    let total = t.surface.host_count() as u64;
    let hidden = t.surface.hidden_hosts() as u64;
    line.count = Some(Count {
        shown: total.saturating_sub(hidden),
        total: (hidden > 0).then_some(total),
        noun: "hosts",
    });
    line.position = position(t, cx.level);
    // MAP-E2: the hosts page lists the Map's other views and the hosts'
    // count; the line's switcher would say them twice.
    if cx.side_page && t.page_offered() {
        line.switcher = None;
        line.rail = true;
    }
    line
}

/// The status line's left segment (§5): with a rail the node's full key
/// (`shop.acme.test:443/api/v1/cart`, the path cut from the left), else
/// its short label; `Card › cart` in an opened card.
fn position(t: &Target, level: Level) -> Option<String> {
    let s = &t.surface;
    let row = s.selected_row()?;
    // EG5: a method row reads `PUT 42` (its label alone is the method).
    let method = row.at.as_ref().and_then(|a| a.method.as_deref());
    let short = match (row.kind, method) {
        (RowKind::Path { .. }, Some(m)) => {
            let path = row.at.as_ref().map_or("", |a| a.path.as_str());
            let last = path.rsplit('/').next().filter(|l| !l.is_empty());
            let base = format!(
                "{} {}",
                columns::clean(m),
                columns::clean(last.unwrap_or("/"))
            );
            if row.unseen {
                format!("{base} · found")
            } else {
                base
            }
        }
        (RowKind::Path { .. }, None) if row.unseen => format!("{} · found", row.label),
        _ => row.label.clone(),
    };
    if t.surface.card_open && !level.has_exchange() {
        return Some(format!("Card › {}", columns::fit(&short, 40)));
    }
    if level != Level::Three {
        return Some(columns::fit(&short, 40));
    }
    let tree = s.tree();
    let full = match row.kind {
        RowKind::Host(_) => row.label.clone(),
        RowKind::Service(hi, si) => {
            let h = tree.hosts.get(hi)?;
            let svc = h.services.get(si)?;
            format!("{}:{}", columns::clean(&h.label), svc.port)
        }
        RowKind::Path { host, svc, .. } => {
            let h = tree.hosts.get(host)?;
            let sv = h.services.get(svc)?;
            let path = columns::clean(&row.at.as_ref()?.path);
            let head = format!("{}:{}", columns::clean(&h.label), sv.port);
            let max = 60usize.saturating_sub(columns::cells(&head));
            let path = if columns::cells(&path) > max {
                let keep: String = path
                    .chars()
                    .rev()
                    .take(max.saturating_sub(2))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("…/{}", keep.trim_start_matches('/'))
            } else {
                path
            };
            let unseen = if row.unseen { " · found" } else { "" };
            match method {
                Some(m) => format!("{} {head}{path}{unseen}", columns::clean(m)),
                None => format!("{head}{path}{unseen}"),
            }
        }
        RowKind::Share { host, share, .. } => {
            let h = tree.hosts.get(host)?;
            // In the shape of the root's kind (real-app run: an export
            // read `\\\\host\\/export`).
            let kind = s.shares().get(share).map(|r| r.kind)?;
            super::shares::location(kind, &columns::clean(&h.label), &row.label, &[])
        }
        RowKind::Group(g) => g.title().to_owned(),
        RowKind::More(_) | RowKind::Full => return None,
    };
    Some(full)
}

/// True when `t` draws the surface view under `cx`. An open URL table is
/// drawn instead, as [`Target::surface_on`] hands it the keys (UA1,
/// MAP-01: the table took the keys while the surface stayed on screen).
pub fn shown(t: &Target, _cx: &RenderCx) -> bool {
    matches!(t.view, View::SiteMap | View::Services | View::Graph) && t.services.urls.is_none()
}
