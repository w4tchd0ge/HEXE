//! Drawing Recast: tab strip, target bar, request and response panes, and
//! Recast's modals. Pure: reads state, writes the frame and hit regions,
//! and notes editor geometry in the hit map ([`LayoutNote::Editor`]; the
//! app hands it back through `ToolView::on_layout`).

use hexe_core::http::HttpMessage;
use hexe_core::recast::RecastTab;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use super::input::{target_label, LineInput};
use super::{
    bytes_label, display_text, history_label, strip_titles, time_label, Modal, Recast, TabUi,
    REQUEST, RESPONSE,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::render_view::draw::CHIPS_WIDTH;
use crate::shell::context_line::{
    Attempts, ContextLine, Field, Item, Marker, Switcher, TabNav, TargetSlot, Trail,
};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, note_pane_gutters, pane_block_marked, render_placeholder_pane, RenderCx,
    ToolView,
};
use crate::ui::{ellipsize, strip, width};

/// Longest tab title in the strip (cells).
const MAX_TAB_TITLE: u16 = 24;
/// Longest query hint on a strip title (cells, including `?`).
const QUERY_HINT: u16 = 10;
/// Cells of an overflow marker (`‹ ` / ` ›`), as in the tool tab bar.
const MARKER: u16 = 2;
/// The new-tab button.
const PLUS: &str = " + ";
/// Shown after a tab title while it sends; a click on it cancels.
pub const SENDING_GLYPH: &str = "↻";
/// Widest a Recast dialog gets.
const DIALOG_MAX_WIDTH: u16 = 64;

/// Draws Recast into `area`.
pub fn render(
    r: &Recast,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.height < 3 || area.width < 4 {
        return;
    }
    let [strip_row, rest] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    // Lens (U2): the strip's row is the context line, which also carries
    // the target (shell.md L7, Recast's line).
    let lens = cx.theme.shell.is_lens();
    if !lens {
        render_strip(r, strip_row, frame, hits, cx);
    } else {
        hits.note(index, super::SLOT_LENS, LayoutNote::Area(area));
    }
    // Q2: the action bar is the lens shell's row under the context line.
    let [bar_row, rest] =
        Layout::vertical([Constraint::Length(u16::from(lens)), Constraint::Fill(1)]).areas(rest);
    if lens {
        super::bar::render(r, bar_row, frame, hits, cx);
    }
    match r.active_ui() {
        None => {
            let rects = r.panes.rects_in(rest, cx.theme.shell);
            for (i, rect) in rects.iter().copied().enumerate() {
                let chain = r.pane_chain(i);
                render_placeholder_pane(
                    &r.panes,
                    i,
                    &chain,
                    rect,
                    frame,
                    &RenderCx {
                        show_focus: cx.show_focus && r.modal.is_none(),
                        ..*cx
                    },
                );
                hits.push(
                    rect,
                    HitTarget::Pane {
                        tool: index,
                        pane: i,
                    },
                );
            }
            crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
            note_pane_gutters(hits, index, &r.panes, rest, cx.theme.shell);
        }
        Some((tab, ui)) => {
            // L7: a tab opened from a URL says where its request came from.
            let notice = u16::from(ui.template.is_some());
            let [target_row, notice_row, panes] = Layout::vertical([
                Constraint::Length(u16::from(!lens)),
                Constraint::Length(notice),
                Constraint::Fill(1),
            ])
            .areas(rest);
            if !lens {
                render_target_bar(r, tab, target_row, frame, hits, cx);
            }
            if let Some(t) = &ui.template {
                // QA-218: the row only claims the template while the editor
                // still holds exactly its bytes; an edit (or `Ctrl+Z` undoing
                // the template application) diverges and the row says so.
                let diverged = !t.matches(ui.request.message().as_bytes());
                render_template_notice(r, t, diverged, notice_row, frame, hits, cx);
            }
            let mut rects = r.panes.rects_in(panes, cx.theme.shell);
            // Q4: Cast Settings under the response, a third column once the
            // Recast area holds three 60-cell columns; the separators follow
            // the columns drawn.
            let subject =
                super::settings::subject_of(&r.set, &r.tabs, &r.panes, r.render.rendering());
            let points_key = cx.labels.compact_preferring(
                &Action::Insertion(crate::action::InsertionCmd::Toggle),
                &r.pane_chain(REQUEST),
                None,
            );
            let place = if r.settings.open {
                let view = r.settings.view(&subject);
                let want = r
                    .settings
                    .rows(view, &subject, points_key.as_deref(), None)
                    .len();
                settings_layout(
                    &mut rects,
                    panes,
                    SettingsFit {
                        focused: r.settings.focused,
                        stacked: r.panes.stacked_at(panes),
                        pct: r.settings_split.value(),
                        want: u16::try_from(want).unwrap_or(u16::MAX).saturating_add(1),
                    },
                    cx.theme.shell,
                )
            } else {
                SettingsPlace {
                    rect: None,
                    columns: rects.clone(),
                    gutter: None,
                    covers: false,
                }
            };
            let (settings_rect, columns) = (place.rect, place.columns.clone());
            for (i, rect) in rects.iter().copied().enumerate() {
                if rect.is_empty() {
                    continue;
                }
                let focused = cx.show_focus
                    && r.modal.is_none()
                    && r.target_edit.is_none()
                    && r.settings.dialog.is_none()
                    && !r.settings.focused
                    && r.panes.focus() == i;
                // The pane first: controls drawn in it (R2 chips, the
                // renderer switch) sit on top.
                hits.push(
                    rect,
                    HitTarget::Pane {
                        tool: index,
                        pane: i,
                    },
                );
                let view = if i == REQUEST {
                    let fix = cx.labels.compact_preferring(
                        &Action::FixContentLength,
                        &r.pane_chain(REQUEST),
                        None,
                    );
                    if lens {
                        render_request_lens(
                            r,
                            tab,
                            ui,
                            rect,
                            focused,
                            fix.as_deref(),
                            frame,
                            hits,
                            cx,
                        )
                    } else {
                        render_request(
                            tab,
                            ui,
                            rect,
                            focused,
                            fix.as_deref(),
                            r.shows_anchor(tab),
                            frame,
                            hits,
                            cx,
                        )
                    }
                } else if lens && response_settled(tab) && !not_sent_shown(tab, ui) {
                    render_response_lens(r, tab, ui, rect, focused, frame, hits, cx)
                } else {
                    render_response(r, tab, ui, rect, focused, frame, hits, cx)
                };
                if let Some(view) = view {
                    hits.note(index, i, LayoutNote::Editor(view));
                }
                // The in-flight status in the response title sits on top.
                if i == RESPONSE && tab.is_sending() {
                    let status = sending_label(r, cx);
                    let w = width(&status).min(status_room(rect, focused, chips_shown(r, tab)));
                    let x = rect.right().saturating_sub(1).saturating_sub(w);
                    hits.push(
                        Rect::new(x, rect.y, w, 1),
                        HitTarget::Button(Box::new(Action::RecastCancelSend)),
                    );
                }
            }
            if let Some(sr) = settings_rect {
                // A short slot: the pane covers the response while it has
                // focus, and its rule says how to get it back (§C.1).
                let back = place
                    .covers
                    .then(|| {
                        cx.labels
                            .primary_compact(&Action::FocusNext, &r.focus_chain())
                    })
                    .flatten();
                let scx = crate::tools::cast_settings::render::Ctx {
                    subject: &subject,
                    points_key: points_key.as_deref(),
                    focused: cx.show_focus
                        && r.modal.is_none()
                        && r.target_edit.is_none()
                        && r.settings.focused,
                    tool: index,
                    covers_response: back.as_deref(),
                };
                crate::tools::cast_settings::render::pane(
                    &r.settings,
                    &scx,
                    sr,
                    frame,
                    hits,
                    cx.theme,
                );
            }
            crate::shell::draw_separators(frame.buffer_mut(), &columns, cx.theme);
            // The request | response gutter, and (§C.1) the response |
            // Cast Settings one on the pane's rule, after the pane drew its
            // switch so a click on `sel req resp opts` still lands there.
            // PL: as a third column (fixed thirds) the request │ response
            // split is not the `PaneSet`'s, so it records no gutter: a drag
            // there would save a ratio that is not shown.
            let mut gutters = if place.columns.len() == 3 {
                Vec::new()
            } else {
                r.panes.gutters_in(panes, cx.theme.shell)
            };
            if let Some(g) = place.gutter {
                gutters.push((SETTINGS_BOUNDARY, g));
            }
            crate::tools::note_gutters(hits, index, panes, &gutters, cx.theme.shell);
        }
    }
    if let Some(modal) = &r.modal {
        render_modal(modal, area, frame, hits, cx);
    }
    if let Some(d) = &r.group_dialog {
        super::group::render_dialog(d, &r.set, area, frame, hits, cx);
    }
    let enter = cx
        .labels
        .primary_compact(&Action::Confirm, &r.focus_chain())
        .unwrap_or_else(|| "Enter".to_owned());
    crate::tools::cast_settings::render::dialog(&r.settings, area, &enter, frame, hits, cx.theme);
}

/// The Recast area width from which Cast Settings is a third column: three
/// 60-cell columns and their two separators. Measured on the area, not the
/// terminal, so the rail (18 cells from 150) is not counted: 200 cells with
/// the rail give 182, 60 cells a column (recast.md §C.1).
pub(crate) const SETTINGS_COLUMN_MIN: u16 = 182;

/// The split boundary between the response and Cast Settings (boundary 0
/// is request | response).
pub(crate) const SETTINGS_BOUNDARY: usize = 1;
/// Fewest rows Cast Settings gets under the response: its rule and eight
/// content rows (§C.1).
pub(crate) const SETTINGS_MIN_ROWS: u16 = 9;
/// Fewest rows the response keeps above Cast Settings.
pub(crate) const RESPONSE_MIN_ROWS: u16 = 4;
/// The response's default share of the slot (55 %).
pub(crate) const RESPONSE_PCT: u16 = 55;

/// What [`settings_layout`] weighs.
#[derive(Debug, Clone, Copy)]
struct SettingsFit {
    /// The pane has focus (a deck shows it then).
    focused: bool,
    /// The message panes are stacked.
    stacked: bool,
    /// The response's share the user dragged to, if any.
    pct: Option<u16>,
    /// Rows the pane's content needs, its rule included.
    want: u16,
}

/// Where [`settings_layout`] put the pane.
#[derive(Debug, Clone)]
struct SettingsPlace {
    rect: Option<Rect>,
    columns: Vec<Rect>,
    /// The resizable rule row (under the response only).
    gutter: Option<Rect>,
    /// The pane covers the response (a deck).
    covers: bool,
}

/// The pane's height under a response slot `h` rows high (`h` ≥
/// [`SETTINGS_MIN_ROWS`] + [`RESPONSE_MIN_ROWS`]): the user's share when
/// dragged, else 45 % grown to what the content needs (up to 60 %, so
/// `[ Copy decoded ]` does not fall off at 80×24); never under
/// [`SETTINGS_MIN_ROWS`] nor leaving the response under
/// [`RESPONSE_MIN_ROWS`].
pub(crate) fn settings_rows(h: u16, pct: Option<u16>, want: u16) -> u16 {
    let share =
        |p: u16| h.saturating_sub(u16::try_from(u32::from(h) * u32::from(p) / 100).unwrap_or(h));
    let rows = match pct {
        Some(p) => share(p),
        None => share(RESPONSE_PCT).max(want.min(h.saturating_mul(3) / 5)),
    };
    rows.clamp(
        SETTINGS_MIN_ROWS,
        h.saturating_sub(RESPONSE_MIN_ROWS).max(SETTINGS_MIN_ROWS),
    )
}

/// Where Cast Settings goes (recast.md §C.1): from [`SETTINGS_COLUMN_MIN`]
/// cells of Recast area a third column (request, response and settings a
/// third each); else under the response, split by a gutter on the pane's
/// rule ([`settings_rows`]); when the response slot is too short for both,
/// a deck: the pane takes the slot while it has focus. `rects` becomes the
/// message panes' rects.
fn settings_layout(
    rects: &mut [Rect],
    area: Rect,
    fit: SettingsFit,
    shell: crate::shell::Shell,
) -> SettingsPlace {
    if !fit.stacked && area.width >= SETTINGS_COLUMN_MIN && rects.len() == 2 {
        let mut cols: [Rect; 3] = Layout::horizontal([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .areas(area);
        shell.carve_cols(&mut cols);
        if let [a, b] = rects {
            *a = cols[0];
            *b = cols[1];
        }
        return SettingsPlace {
            rect: Some(cols[2]),
            columns: cols.to_vec(),
            gutter: None,
            covers: false,
        };
    }
    let columns = rects.to_vec();
    let mut place = SettingsPlace {
        rect: None,
        columns,
        gutter: None,
        covers: false,
    };
    let Some(resp) = rects.get_mut(RESPONSE) else {
        return place;
    };
    let h = resp.height;
    if h >= SETTINGS_MIN_ROWS + RESPONSE_MIN_ROWS {
        let rows = settings_rows(h, fit.pct, fit.want);
        let top = h - rows;
        let settings = Rect {
            y: resp.y + top,
            height: rows,
            ..*resp
        };
        resp.height = top;
        place.gutter = Some(Rect {
            height: 1,
            ..settings
        });
        place.rect = Some(settings);
        return place;
    }
    if fit.focused {
        let settings = *resp;
        *resp = Rect::new(resp.x, resp.y, 0, 0);
        place.rect = Some(settings);
        place.covers = true;
    }
    place
}

/// Recast's lens context line (U2, shell.md L7 "Recast's line"): the
/// chip, the tab switcher (`↻ ✗ •`, `+` pinned after it, the tab-bar window
/// algorithm), `to <target>` (never dropped; a click edits it as `Ctrl+L`
/// does, and while it is edited the field is here), then the history
/// position at the right edge.
/// The tabs as bench items (Q1 navigation menu): the strip's title, a state
/// glyph (`↻ ✗ •`) and the tab to select.
pub(crate) fn bench_items(r: &Recast) -> Vec<crate::tools::BenchItem> {
    let tabs = r.set.tabs();
    let titles = strip_titles(tabs, MAX_TAB_TITLE, QUERY_HINT);
    // Q3: a group's members together under its heading (recast.md §B.5);
    // a collapsed group as its heading over one row.
    super::group::bench_shown(&r.set, &r.group_ui.collapsed)
        .into_iter()
        .filter_map(|(i, heading, member)| {
            Some((i, tabs.get(i)?, titles.get(i)?.clone(), heading, member))
        })
        .map(|(i, t, title, heading, member)| {
            let state = if t.is_sending() {
                Some(SENDING_GLYPH)
            } else if t.shown_item().is_some_and(|i| i.error.is_some()) {
                Some("✗")
            } else if r.tabs.get(&t.id()).is_some_and(|u| u.edited) {
                Some("•")
            } else {
                None
            };
            // Scry: the tab holding anchor A, while another is shown.
            let title = if r.holds_anchor_elsewhere(t.id()) {
                format!("{title} ·A")
            } else {
                title
            };
            crate::tools::BenchItem {
                title,
                state: state.map(str::to_owned),
                open: Action::RecastSelectTab(i),
                heading: heading.map(|h| display_text(&h, MAX_TAB_TITLE)),
                member,
                marked: r.marks.contains(&t.id()),
            }
        })
        .collect()
}

pub(crate) fn context_line<'a>(r: &'a Recast, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::chip(crate::tools::ToolId::Recast.title());
    let tabs = r.set.tabs();
    let titles = strip_titles(tabs, MAX_TAB_TITLE, QUERY_HINT);
    let active = r.set.active_index();
    let items = tabs
        .iter()
        .zip(&titles)
        .enumerate()
        .map(|(i, (t, title))| {
            let ui = r.tabs.get(&t.id());
            let marker = if t.is_sending() {
                Some(Marker::Sending)
            } else if t.shown_item().is_some_and(|i| i.error.is_some()) {
                Some(Marker::Failed)
            } else if ui.is_some_and(|u| u.edited) {
                Some(Marker::Edited)
            } else {
                None
            };
            // Scry: the tab holding anchor A, while another is shown.
            let anchor = if r.holds_anchor_elsewhere(t.id()) {
                " ·A"
            } else {
                ""
            };
            Item::view(
                format!("{} {title}{anchor}", t.id().0),
                active == Some(i),
                Action::RecastSelectTab(i),
            )
            .marked(marker)
            .tab(Action::RecastRenameTab, Action::RecastCloseTabAt(i))
        })
        .collect();
    line.switcher = Some(Switcher {
        items,
        tabs: Some(TabNav {
            prev: Action::RecastTabPrev,
            next: Action::RecastTabNext,
        }),
        // Q2 (user decision): `[ + New ]` lives in the action bar only.
        plus: None,
        late: false,
    });
    if let Some((tab, ui)) = r.active_ui() {
        let editing = r.target_edit.as_ref().map(Field::Line);
        let (scheme, authority, unset) = match tab.target() {
            Some(t) => {
                let label = target_label(t);
                let (scheme, rest) = match label.split_once("://") {
                    Some((s, rest)) => (format!("{s}://"), rest.to_owned()),
                    None => (String::new(), label.clone()),
                };
                (scheme, display_text(&rest, u16::MAX), None)
            }
            None => {
                let action = Action::RecastEditTarget;
                let text = match cx.labels.primary_full(&action, &r.pane_chain(REQUEST)) {
                    Some(k) => format!("not set · {k} or click to set it"),
                    None => "not set · click here to set it".to_owned(),
                };
                (String::new(), String::new(), Some(text))
            }
        };
        line.target = Some(TargetSlot {
            scheme,
            authority,
            path: String::new(),
            unset,
            editing,
            focused: cx.show_focus && r.modal.is_none(),
            action: Action::RecastEditTarget,
        });
        line.trail = history_label(tab, ui).map(|text| Trail {
            text,
            action: Some(Action::RecastHistoryPrev),
        });
        line.attempts = attempts_marked(tab, r.anchor_attempt(tab.id()));
        // Q3: the status line names the group (`Recast › login flow · 3 of
        // 3`); the context line itself is unchanged.
        let dialog = r.modal.is_some() || r.group_dialog.is_some() || r.settings.dialog.is_some();
        if let Some(g) = r.set.group_of(tab.id()).filter(|_| !dialog) {
            let at = g.position(tab.id()).map_or(0, |i| i + 1);
            // Scry: anchor A in another member of this group says which.
            let anchor = r
                .scry_anchor
                .filter(|(id, _)| *id != tab.id())
                .and_then(|(id, _)| g.position(id))
                .map(|i| format!(" · A in {}", i + 1))
                .unwrap_or_default();
            line.position = Some(format!(
                "Recast › {} · {at} of {}{anchor}",
                display_text(g.name(), 24),
                g.members().len()
            ));
        }
    }
    line
}

/// The attempts strip (Q2, `recast.md` §A.5): every cast of the tab with
/// its status, the one in flight as `↻`, and the unsent draft last; the
/// shown one marked. `None` before the first cast.
#[cfg(test)]
pub(crate) fn attempts(tab: &RecastTab) -> Option<Attempts> {
    attempts_marked(tab, None)
}

/// [`attempts`] with attempt `anchor` (0-based) badged as Scry's anchor A.
pub(crate) fn attempts_marked(tab: &RecastTab, anchor: Option<usize>) -> Option<Attempts> {
    use crate::shell::context_line::{Attempt, AttemptState};
    use hexe_core::recast::HistoryView;
    let history = tab.history();
    if history.is_empty() && !tab.is_sending() {
        return None;
    }
    let view = tab.view();
    let mut items: Vec<Attempt> = history
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let state = match (
                h.error.as_ref(),
                h.final_response().and_then(HttpMessage::status_code),
            ) {
                (Some(_), _) | (None, None) => AttemptState::Failed,
                (None, Some(code)) => AttemptState::Status(code),
            };
            Attempt {
                n: i + 1,
                state,
                active: view == HistoryView::Entry(i),
                action: Action::RecastHistorySelect(Some(i)),
                anchor: anchor == Some(i),
            }
        })
        .collect();
    if tab.is_sending() {
        items.push(Attempt {
            n: history.len() + 1,
            state: AttemptState::Sending,
            active: false,
            action: Action::RecastCancelSend,
            anchor: false,
        });
    }
    if tab.has_draft() && !history.is_empty() {
        items.push(Attempt {
            n: 0,
            state: AttemptState::Draft,
            active: view == HistoryView::Draft,
            action: Action::RecastHistorySelect(None),
            anchor: false,
        });
    }
    Some(Attempts {
        items,
        back: Action::RecastHistoryPrev,
    })
}

/// One tab's strip label from its `title`: ` 3 GET /x ↻ ` (sending), ` ✗`
/// (last send failed) or ` •` (unsent edits).
fn tab_label(tab: &RecastTab, title: &str, ui: Option<&TabUi>, anchored: bool) -> String {
    let state = if tab.is_sending() {
        format!(" {SENDING_GLYPH}")
    } else if tab.shown_item().is_some_and(|i| i.error.is_some()) {
        " ✗".to_owned()
    } else if ui.is_some_and(|u| u.edited) {
        " •".to_owned()
    } else {
        String::new()
    };
    // Scry: this tab holds anchor A (shown while another tab is active);
    // `·A` is painted in the accent style by `render_strip`.
    let anchor = if anchored { " ·A" } else { "" };
    format!(" {} {title}{state}{anchor} ", tab.id().0)
}

fn render_strip(r: &Recast, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    frame.render_widget(Block::default().style(theme.base()), area);
    let tabs = r.set.tabs();
    let titles = strip_titles(tabs, MAX_TAB_TITLE, QUERY_HINT);
    let labels: Vec<String> = tabs
        .iter()
        .zip(&titles)
        .map(|(t, title)| {
            let anchored = r.scry_anchor.is_some_and(|(id, _)| id == t.id())
                && r.set.active_id() != Some(t.id());
            tab_label(t, title, r.tabs.get(&t.id()), anchored)
        })
        .collect();
    let widths: Vec<u16> = labels.iter().map(|l| width(l)).collect();
    let plus_w = width(PLUS);
    let avail = area.width.saturating_sub(plus_w);
    let active = r.set.active_index().unwrap_or(0);
    let s = strip(&widths, active, avail);
    let right_edge = area.x.saturating_add(avail);
    let mut x = area.x;
    if !tabs.is_empty() && s.overflow {
        if s.first > 0 {
            let rect = Rect::new(x, area.y, MARKER.min(area.width), 1);
            frame.render_widget(Paragraph::new(Span::styled("‹ ", theme.accented())), rect);
            hits.push(rect, HitTarget::Button(Box::new(Action::RecastTabPrev)));
        }
        x = x.saturating_add(MARKER);
    }
    let content_end = if s.overflow {
        right_edge.saturating_sub(MARKER)
    } else {
        right_edge
    };
    for (i, label) in labels.iter().enumerate().take(s.last + 1).skip(s.first) {
        if tabs.is_empty() {
            break;
        }
        let room = content_end.saturating_sub(x);
        if room == 0 {
            break;
        }
        let text = ellipsize(label, room);
        let w = width(&text);
        let is_active = r.set.active_index() == Some(i);
        // The shared sub-tab style (theme.md section 5).
        let style = if is_active {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), rect);
        let anchored = r
            .scry_anchor
            .is_some_and(|(id, _)| Some(id) == tabs.get(i).map(RecastTab::id))
            && !is_active;
        if anchored && w == width(label) && w >= 3 {
            // The anchor badge stands apart from the title: `·A` in the
            // accent style, before the closing pad.
            let badge = Rect::new(rect.right().saturating_sub(3), area.y, 2, 1);
            frame.buffer_mut().set_style(badge, theme.accented());
        }
        // Press selects, double click renames, middle click closes.
        hits.push(
            rect,
            HitTarget::Label {
                press: Box::new(Action::RecastSelectTab(i)),
                double: Box::new(Action::RecastRenameTab),
                middle: Box::new(Action::RecastCloseTabAt(i)),
            },
        );
        let sending = tabs.get(i).is_some_and(RecastTab::is_sending);
        if is_active && sending && w == width(label) {
            // `↻ ` before the closing pad cancels.
            let gx = rect.right().saturating_sub(2);
            hits.push(
                Rect::new(gx, area.y, 1, 1),
                HitTarget::Button(Box::new(Action::RecastCancelSend)),
            );
        }
        x = x.saturating_add(w);
    }
    if !tabs.is_empty() && s.overflow && s.last + 1 < tabs.len() {
        let rect = Rect::new(content_end, area.y, MARKER, 1);
        frame.render_widget(Paragraph::new(Span::styled(" ›", theme.accented())), rect);
        hits.push(rect, HitTarget::Button(Box::new(Action::RecastTabNext)));
    }
    let px = if s.overflow && !tabs.is_empty() {
        right_edge
    } else {
        x
    };
    let plus_label = if tabs.is_empty() { " + New tab " } else { PLUS };
    let pw = width(plus_label).min(area.right().saturating_sub(px));
    let rect = Rect::new(px, area.y, pw, 1);
    frame.render_widget(
        Paragraph::new(Span::styled(plus_label, theme.accented())),
        rect,
    );
    hits.push(rect, HitTarget::Button(Box::new(Action::RecastNewTab)));
}

fn render_target_bar(
    r: &Recast,
    tab: &RecastTab,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    frame.render_widget(Block::default().style(theme.base()), area);
    let label = " Target ";
    let lw = width(label);
    let mut spans = vec![Span::styled(label, theme.muted())];
    match &r.target_edit {
        Some(input) => {
            let help = "  Enter sets · Esc cancels ";
            let help_w = if area.width > lw + width(help) + 16 {
                width(help)
            } else {
                0
            };
            let field = area.width.saturating_sub(lw + help_w + 1);
            let base = Style::default()
                .fg(theme.text)
                .bg(theme.surface)
                .add_modifier(Modifier::UNDERLINED);
            let (field_spans, caret) = input_spans(input, field, base, theme);
            spans.extend(field_spans);
            if help_w > 0 {
                spans.push(Span::styled(help, theme.muted()));
            }
            if cx.show_focus && r.modal.is_none() {
                frame.set_cursor_position(Position::new(
                    area.x.saturating_add(lw).saturating_add(caret),
                    area.y,
                ));
            }
            // While editing, the bar is still a mouse target so it hover-lights
            // and a click keeps the edit (selects all), matching the search
            // field in Proxy. Without this the field is dead to the pointer.
            hits.push(area, HitTarget::Button(Box::new(Action::RecastEditTarget)));
        }
        None => {
            // How to edit it, right-aligned (docs/ux/recast.md §4).
            let chain = r.pane_chain(REQUEST);
            let action = Action::RecastEditTarget;
            let edit = cx
                .labels
                .compact_preferring(&action, &chain, None)
                .map(|k| format!(" {k} edit "));
            let rest = area.width.saturating_sub(lw);
            let edit = edit.filter(|e| width(e).saturating_add(12) <= rest);
            let ew = edit.as_deref().map_or(0, width);
            let room = rest.saturating_sub(ew);
            match tab.target() {
                Some(t) => spans.push(Span::styled(
                    display_text(&target_label(t), room),
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                )),
                None => {
                    let text = match cx.labels.primary_full(&action, &chain) {
                        Some(k) => format!("not set · {k} or click to set it"),
                        None => "not set · click here to set it".to_owned(),
                    };
                    spans.push(Span::styled(
                        ellipsize(&text, room),
                        Style::default().fg(theme.warn),
                    ));
                }
            }
            if let Some(edit) = edit {
                let x = area.right().saturating_sub(ew);
                frame.render_widget(
                    Paragraph::new(Span::styled(edit, theme.muted())),
                    Rect::new(x, area.y, ew, 1),
                );
            }
            // The whole bar is the mouse target.
            hits.push(area, HitTarget::Button(Box::new(action)));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The L7 notice row: `Template: #12 GET /a · proxy 12:03 · Cookie
/// carried` in muted text, the change key right-aligned when the picker has
/// something to offer; the whole row opens the picker.
fn render_template_notice(
    r: &Recast,
    t: &super::template::TabTemplate,
    diverged: bool,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.height == 0 {
        return;
    }
    let theme = cx.theme;
    frame.render_widget(Block::default().style(theme.base()), area);
    let (_, offer) = super::template::notice_text(t);
    let action = Action::RecastTemplateChange;
    let key = offer
        .then(|| {
            cx.labels
                .compact_preferring(&action, &r.pane_chain(REQUEST), None)
                .map(|k| format!(" {k} change "))
        })
        .flatten();
    let kw = key.as_deref().map_or(0, width);
    let room = area.width.saturating_sub(kw).saturating_sub(1);
    let shown = if diverged {
        format!(" {}", super::template::diverged_fit(room))
    } else {
        format!(" {}", super::template::notice_fit(t, room))
    };
    frame.render_widget(
        Paragraph::new(Span::styled(shown, theme.muted())),
        Rect::new(area.x, area.y, area.width.saturating_sub(kw), 1),
    );
    if let Some(key) = key {
        let x = area.right().saturating_sub(kw);
        frame.render_widget(
            Paragraph::new(Span::styled(key, theme.muted())),
            Rect::new(x, area.y, kw, 1),
        );
    }
    hits.push(area, HitTarget::Button(Box::new(action)));
}

/// A [`LineInput`] in `cells` columns as spans (`base`, the selection in
/// the selection colours, padded to the full width) and the caret column.
pub(crate) fn input_spans(
    input: &LineInput,
    cells: u16,
    base: Style,
    theme: &Theme,
) -> (Vec<Span<'static>>, u16) {
    let view = input.view(cells);
    let selected = theme.on_selection(base.fg(theme.selection_fg));
    let mut spans = Vec::with_capacity(4);
    match view.selected {
        Some((s, e)) => {
            let take = |a: usize, b: usize| -> String {
                view.shown
                    .chars()
                    .skip(a)
                    .take(b.saturating_sub(a))
                    .collect()
            };
            spans.push(Span::styled(take(0, s), base));
            spans.push(Span::styled(take(s, e), selected));
            spans.push(Span::styled(take(e, usize::MAX), base));
        }
        None => spans.push(Span::styled(view.shown.clone(), base)),
    }
    let pad = cells.saturating_sub(width(&view.shown));
    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
    (spans, view.caret)
}

/// Draws the request pane; returns the editor geometry.
/// `fix` is the live key of Fix Content-Length, named by the border
/// warning when the request's `Content-Length` does not match its body.
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn render_request(
    tab: &RecastTab,
    ui: &TabUi,
    rect: Rect,
    focused: bool,
    fix: Option<&str>,
    anchored: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let auto = tab.options().update_content_length;
    // Lens: the history position is on the context line (QA-1529: it was
    // cut mid-word in a short rule).
    let history = history_label(tab, ui).filter(|_| !cx.theme.shell.is_lens());
    let mut title = match history {
        Some(h) => format!("Request · {h}"),
        None => "Request".to_owned(),
    };
    if anchored {
        // Scry: the entry shown is anchor A.
        title.push_str(" · A");
    }
    if auto {
        title.push_str(" · auto length");
    }
    // QA-197: a request written as `HTTP/2` that went on the wire as
    // HTTP/1.1 is shown as the downgraded bytes once its send is the entry
    // on screen; say so in the border instead of letting the version change
    // look like a silent edit.
    let caveats = if let Some(sent) = sent_caveats(tab) {
        sent
    } else {
        super::shown_mismatch(ui.request.message())
            .map(|m| border::length_caveats(&m, auto, fix))
            .unwrap_or_default()
    };
    let status = ui.request.status();
    let caveat = border::has_caveat(&status, &caveats);
    let block = pane_block_marked(&title, focused, caveat, cx.theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.is_empty() {
        return None;
    }
    let view = ui
        .request
        .render(inner, frame.buffer_mut(), cx.theme, focused);
    name_message_regions(&ui.request, &view, hits, true);
    border::editor_status_fit(
        &status,
        &caveats,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        cx.theme,
    );
    // The withheld note opens Variables… on a click.
    note_withheld_hit(
        tab,
        rect,
        rect.bottom().saturating_sub(1),
        frame.buffer_mut(),
        hits,
    );
    if focused {
        if let Some(p) = view.cursor {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}

/// The request border's caveat when the shown attempt went on the wire as
/// other bytes than the pane shows, longest form first: an `HTTP/2` request
/// downgraded to HTTP/1.1 (QA-197, the pane shows the sent bytes), or one
/// whose `{{name}}` placeholders the variable store filled (QA-2439: the
/// pane keeps the placeholders; the bytes sent are the history row's).
fn sent_caveats(tab: &RecastTab) -> Option<Vec<String>> {
    let item = tab.shown_item()?;
    let other = other_sent_caveats(item);
    // QA-2431: a placeholder left as typed went out as `{{name}}`; said
    // first (the request on the wire is not what the user may expect), with
    // the attempt's other notes after it when they fit.
    match withheld_caveats(&item.withheld, item.withheld_why) {
        Some(forms) => Some(with_other_notes(forms, other.as_ref())),
        None => other.map(|(forms, _)| forms),
    }
}

/// The notes of an attempt other than the withheld one, longest form
/// first, and their shortest whole wording for a merged note: an `HTTP/2`
/// request downgraded to HTTP/1.1, a pre-send hook, filled variables.
fn other_sent_caveats(item: &hexe_core::recast::HistoryItem) -> Option<(Vec<String>, String)> {
    if item.downgraded_h2 {
        return Some((
            vec![
                "! sent as HTTP/1.1 · server did not offer h2".to_owned(),
                "! sent as HTTP/1.1 · no h2".to_owned(),
                "sent as HTTP/1.1".to_owned(),
            ],
            "sent as HTTP/1.1".to_owned(),
        ));
    }
    // P0.3: a pre-send hook changed the request on the way out; the pane
    // keeps it as written. Variables filled too are named as well.
    if let Some((first, rest)) = item.hooks.split_first() {
        let first = crate::ui::escape::escaped_text(first);
        let which = match rest.len() {
            0 => format!("hook {first}"),
            1 => format!("{first} and 1 hook"),
            n => format!("{first} and {n} hooks"),
        };
        // Narrower forms keep the hook's id before they drop it (QA-2452).
        if item.variables_filled() {
            return Some((
                vec![
                    format!("{which} + {{{{variables}}}} applied on cast · sent bytes in Logger"),
                    format!("{which} + vars applied on cast"),
                    format!("{which} + vars applied"),
                    "hooks applied".to_owned(),
                ],
                format!("{which} + vars applied"),
            ));
        }
        return Some((
            vec![
                format!("{which} applied on cast · sent bytes in Logger"),
                format!("{which} applied on cast"),
                format!("{which} applied"),
                "hooks applied".to_owned(),
            ],
            format!("{which} applied"),
        ));
    }
    item.written.is_some().then(|| {
        (
            vec![
                "{{variables}} applied on cast · sent bytes in Logger".to_owned(),
                "{{variables}} applied on cast".to_owned(),
                "vars applied".to_owned(),
            ],
            "vars applied".to_owned(),
        )
    })
}

/// The withheld note's `forms` with the attempt's `other` note kept: each
/// form with the other note's short wording after it (merged, when that
/// fits), then with `· +1 note`, and last the shortest form alone.
fn with_other_notes(forms: Vec<String>, other: Option<&(Vec<String>, String)>) -> Vec<String> {
    let Some((_, short)) = other else {
        return forms;
    };
    let mut out: Vec<String> = forms.iter().map(|f| format!("{f} · {short}")).collect();
    out.extend(forms.iter().map(|f| format!("{f} · +1 note")));
    out.extend(forms.last().cloned());
    out
}

/// Cells a withheld placeholder's name takes in the border note at most.
const WITHHELD_NAME_CELLS: u16 = 20;

/// `{{token}}`, `{{token}} and 2 more`: the names a cast left as typed.
fn withheld_names(withheld: &[String]) -> Option<String> {
    let (first, rest) = withheld.split_first()?;
    let name = super::display_text(first, WITHHELD_NAME_CELLS);
    Some(match rest.len() {
        0 => format!("{{{{{name}}}}}"),
        n => format!("{{{{{name}}}}} and {n} more"),
    })
}

/// True when the names were left because only another origin's `[target]`
/// table binds them (the scope is not why).
fn other_origin(why: Option<hexe_core::vars::WithheldWhy>) -> bool {
    why == Some(hexe_core::vars::WithheldWhy::OtherOrigin)
}

/// The border note for `{{name}}`s a cast left as typed (QA-2431), longest
/// first: `! {{token}} not filled · host not in scope` (the reason as it
/// was at the cast, `why`; `… and 2 more …` for several), then without the
/// reason, then `! vars not filled · scope`. `None` when nothing was
/// withheld.
pub(super) fn withheld_caveats(
    withheld: &[String],
    why: Option<hexe_core::vars::WithheldWhy>,
) -> Option<Vec<String>> {
    use hexe_core::vars::WithheldWhy as W;
    let which = withheld_names(withheld)?;
    let reason = match why {
        Some(W::NoScopeRule) => Some("no scope rule"),
        Some(W::HostOutOfScope) => Some("host not in scope"),
        Some(W::RequestOutOfScope) => Some("request not in scope"),
        Some(W::OtherOrigin) => Some("not this origin"),
        Some(W::Undefined) => Some("not defined"),
        // An attempt recorded before the reason was kept.
        None => None,
    };
    let mut forms = Vec::new();
    if let Some(reason) = reason {
        forms.push(format!("! {which} not filled · {reason}"));
    }
    forms.push(format!("! {which} not filled"));
    forms.push(if why == Some(W::Undefined) {
        "! vars not defined".to_owned()
    } else if other_origin(why) {
        "! vars not filled · [target]".to_owned()
    } else {
        "! vars not filled · scope".to_owned()
    });
    Some(forms)
}

/// What to do about the withheld names, for the status line while the
/// request pane has the focus (lens shell; the rule is too short for it),
/// longest first. Each form is whole: the status line picks the widest
/// that fits and never cuts one of these.
pub(super) fn withheld_detail(
    withheld: &[String],
    why: Option<hexe_core::vars::WithheldWhy>,
) -> Vec<String> {
    let Some(which) = withheld_names(withheld) else {
        return Vec::new();
    };
    if why == Some(hexe_core::vars::WithheldWhy::Undefined) {
        return vec![
            format!("{which} not filled: no variable of that name · Variables… defines one"),
            format!("{which} not filled · not defined"),
        ];
    }
    if other_origin(why) {
        return vec![
            format!("{which} not filled: only another origin's [target] table has it"),
            format!("{which} not filled · not this origin"),
        ];
    }
    let it = if withheld.len() > 1 { "them" } else { "it" };
    vec![
        format!("{which} not filled: add a scope include rule, or move {it} to a [target] table"),
        format!("{which} not filled · add a scope rule or a [target] table"),
        format!("{which} not filled · add a scope rule"),
    ]
}

/// Records the withheld note drawn on row `y` of `rect` as a click target
/// that opens Variables… (`vars.show`): the note itself when it was drawn
/// whole, else its `not filled` words (a cut note, the rule's title tag).
fn note_withheld_hit(
    tab: &RecastTab,
    rect: Rect,
    y: u16,
    buf: &ratatui::buffer::Buffer,
    hits: &mut HitMap,
) {
    let Some(item) = tab.shown_item().filter(|i| !i.withheld.is_empty()) else {
        return;
    };
    if y < rect.y || y >= rect.bottom() {
        return;
    }
    let cells: Vec<(u16, &str)> = (rect.x..rect.right())
        .filter_map(|x| buf.cell((x, y)).map(|c| (x, c.symbol())))
        .collect();
    let row: String = cells.iter().map(|(_, s)| *s).collect();
    // Byte offset in `row` to the cell that starts there.
    let cell_at = |at: usize| {
        let mut seen = 0usize;
        cells.iter().find_map(|(x, s)| {
            let here = seen == at;
            seen += s.len();
            here.then_some(*x)
        })
    };
    let mut needles = withheld_caveats(&item.withheld, item.withheld_why).unwrap_or_default();
    needles.push("vars not filled".to_owned());
    needles.push("not filled".to_owned());
    let found = needles.iter().find_map(|n| {
        row.find(n.as_str())
            .and_then(cell_at)
            .map(|x| (x, width(n)))
    });
    if let Some((x, w)) = found {
        hits.push(
            Rect::new(x, y, w.min(rect.right().saturating_sub(x)), 1),
            HitTarget::Button(Box::new(Action::VarsShow)),
        );
    }
}

/// The rule title's tag for a cast that left a `{{name}}` as typed.
const WITHHELD_TAG: &str = "not filled";

/// The short form of [`sent_caveats`] (the notes' own word, `applied`) a narrow request rule's title
/// carries when no note fits beside it (QA-2452).
fn sent_tag(tab: &RecastTab) -> Option<&'static str> {
    let item = tab.shown_item()?;
    if !item.withheld.is_empty() {
        Some(WITHHELD_TAG)
    } else if item.downgraded_h2 {
        Some("sent h1.1")
    } else if !item.hooks.is_empty() {
        Some("hook applied")
    } else {
        item.written.is_some().then_some("vars applied")
    }
}

/// Lens shell (U4): the request pane with the header-corrected rule
/// (`Request · 276 B`, shell.md L5) and the view switch `brief  raw  hex`;
/// the brief view is read-only (the host switches to raw before an edit).
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn render_request_lens(
    r: &Recast,
    tab: &RecastTab,
    ui: &TabUi,
    rect: Rect,
    focused: bool,
    fix: Option<&str>,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let auto = tab.options().update_content_length;
    let size = crate::tools::proxy::columns::size(ui.request.message().len() as u64);
    // Scry: the attempt shown is anchor A.
    let a = if r.shows_anchor(tab) { " · A" } else { "" };
    let mut titles = vec![format!("Request · {size}{a}")];
    if auto {
        titles.insert(0, format!("Request · {size}{a} · auto length"));
    }
    if !a.is_empty() {
        titles.push(format!("Request{a}"));
    }
    titles.push("Request".to_owned());
    let brief = r.brief_shown();
    let sent = sent_caveats(tab);
    let mut advice = false;
    let caveats = if let Some(sent) = sent.clone() {
        // QA-2431: the rule is half the width, so what to do about a
        // `{{name}}` left as typed is said in the status line (the focused
        // editor's caveat), widest form that fits; the rule's forms follow.
        let mut detail = tab
            .shown_item()
            .map(|i| withheld_detail(&i.withheld, i.withheld_why))
            .unwrap_or_default();
        advice = !detail.is_empty();
        detail.extend(sent);
        detail
    } else {
        // Q3: the caret on a `{{name}}` the cast cannot fill says why first.
        let var = super::vars::caret_caveats(&ui.vars, ui.request.cursor());
        if var.is_empty() {
            super::shown_mismatch(ui.request.message())
                .map(|m| border::length_caveats(&m, auto, fix))
                .unwrap_or_default()
        } else {
            var
        }
    };
    let status = ui.request.status();
    let caveat = !brief && border::has_caveat(&status, &caveats);
    let switch = r.req_view.items();
    // QA-2452: the attempt went out as other bytes than the pane shows (a
    // hook, `{{variables}}`, a downgrade): said on the request's own rule,
    // focused or not (the status line still carries it for the focused
    // editor). The widest title that leaves room for a note form wins,
    // the note as wide as then fits; with no room for any, the title
    // itself says so (`Request · hook applied`, else `hook applied`).
    let mut note: Option<String> = None;
    if let (Some(forms), Some(tag)) = (sent.as_deref(), sent_tag(tab)) {
        let room = crate::tools::peek::title_room(&switch, focused, caveat, rect, cx.theme);
        // A title, then ` ─ ` + the note + ` ─` before the switch's space.
        let pair = titles.iter().find_map(|t| {
            let left = room.saturating_sub(width(t).saturating_add(4));
            forms
                .iter()
                .find(|f| width(f) <= left)
                .map(|f| (t.clone(), f.clone()))
        });
        match pair {
            Some((t, f)) => {
                titles = vec![t];
                note = Some(f);
            }
            // No room for a note: the title says it. A withheld variable
            // keeps `vars` while that fits.
            None if tag == WITHHELD_TAG => {
                titles = vec![
                    format!("Request · vars {tag}"),
                    format!("vars {tag}"),
                    tag.to_owned(),
                ];
            }
            None => titles = vec![format!("Request · {tag}"), tag.to_owned()],
        }
    }
    let inner = crate::tools::peek::message_rule(
        &titles, &switch, focused, caveat, None, rect, frame, hits, cx.theme,
    );
    if let Some(note) = note {
        let line = Line::from(Span::styled(note, cx.theme.muted()));
        border::draw_in_rule(&line, rect, frame.buffer_mut());
    }
    // The withheld note (or the title that says it) opens Variables….
    note_withheld_hit(tab, rect, rect.y, frame.buffer_mut(), hits);
    if inner.is_empty() {
        return None;
    }
    if brief {
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        let d = crate::tools::brief::draw(
            &ui.request,
            r.fold(),
            r.req_scroll(),
            content,
            frame.buffer_mut(),
            cx.theme,
        );
        if let Some(f) = d.fold {
            hits.push(
                f,
                HitTarget::Button(Box::new(Action::View(crate::action::ViewCmd::Raw))),
            );
        }
        return None;
    }
    let view = ui
        .request
        .render(inner, frame.buffer_mut(), cx.theme, focused);
    name_message_regions(&ui.request, &view, hits, true);
    border::editor_status_fit(
        &status,
        &caveats,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        cx.theme,
    );
    if advice && focused {
        hits.editor_status_is_advice();
    }
    if focused {
        if let Some(p) = view.cursor {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}

/// Names what the tutorial lights in a drawn message (Q7): the body's
/// first line (`request body line` / `response body`) and, for the request,
/// its first change-marked line (`change marks`, gutter included).
fn name_message_regions(
    ed: &crate::editor::Editor,
    view: &crate::editor::EditorView,
    hits: &mut HitMap,
    request: bool,
) {
    use crate::tutorial::anchor::Region;
    use hexe_core::http::Span;
    let msg = ed.message();
    let bytes = msg.as_bytes();
    let line_span = |start: usize| {
        let end = bytes
            .get(start..)
            .and_then(|b| b.iter().position(|c| *c == b'\n'))
            .map_or(bytes.len(), |i| start + i);
        Span::new(start, end.max(start.saturating_add(1)).min(bytes.len()))
    };
    let widen = |r: Rect| Rect {
        x: view.area.x,
        width: r.right().saturating_sub(view.area.x),
        ..r
    };
    let body = msg.body_span();
    if !body.is_empty() {
        if let Some((_, r)) = ed.point_cells(&[line_span(body.start)]).first() {
            let region = if request {
                Region::RequestBody
            } else {
                Region::ResponseBody
            };
            hits.name(widen(*r), region);
        }
    }
    if !request {
        return;
    }
    let Some(&line) = ed.line_marks().and_then(<[usize]>::first) else {
        return;
    };
    let start = std::iter::once(0)
        .chain(
            bytes
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b'\n')
                .map(|(i, _)| i + 1),
        )
        .nth(line);
    if let Some(start) = start.filter(|s| *s < bytes.len()) {
        if let Some((_, r)) = ed.point_cells(&[line_span(start)]).first() {
            hits.name(widen(*r), Region::ChangeMarks);
        }
    }
}

/// True when the response pane shows a settled response (not sending, not
/// failed): the lens rule then carries bytes meta only (U4).
fn response_settled(tab: &RecastTab) -> bool {
    !tab.is_sending()
        && tab.response().is_some()
        && !tab.shown_item().is_some_and(|i| i.error.is_some())
}

/// Lens shell (U4, shell.md L18): the response rule reads `Response · 97 B ·
/// 87 ms` (`truncated` and `N redirects` kept); the status joins it only in
/// the `render` view or while line 1 is scrolled off; the switch is
/// `raw  render`.
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn render_response_lens(
    r: &Recast,
    tab: &RecastTab,
    ui: &TabUi,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let theme = cx.theme;
    let resp = tab.response()?;
    let chips = chips_shown(r, tab);
    let rendering = chips && r.render.rendering();
    let show_status = rendering || !ui.response.at_top();
    let item = tab.shown_item();
    let truncated = item.is_some_and(|i| {
        i.redirects
            .last()
            .map_or(i.response_truncated, |h| h.response_truncated)
    });
    let code = resp.status_code().filter(|_| show_status);
    let reason = reason(resp);
    let status_full = code.map(|c| format!("{c}{reason}"));
    // QA-2324: a body recast.json kept only the head of: its real size
    // and where it is.
    let not_kept = r.not_kept_note(tab);
    let size = bytes_label(not_kept.as_ref().map_or(resp.len(), |(n, _)| {
        usize::try_from(*n).unwrap_or(usize::MAX)
    }));

    let time = item.map(|i| time_label(i.elapsed));
    let redirects = item.map(|i| i.redirects.len()).filter(|n| *n > 0).map(|n| {
        let s = if n == 1 { "" } else { "s" };
        format!("{n} redirect{s}")
    });
    // Scry: the response shown is anchor A (kept in every narrowing).
    let head = if r.shows_anchor(tab) {
        "Response · A"
    } else {
        "Response"
    };
    let join = |parts: Vec<Option<String>>| -> String {
        std::iter::once(Some(head.to_owned()))
            .chain(parts)
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let trunc = truncated.then(|| "truncated".to_owned());
    let code_only = code.map(|c| c.to_string());
    let mut titles = vec![
        join(vec![
            status_full.clone(),
            Some(size.clone()),
            trunc.clone(),
            time.clone(),
            redirects,
        ]),
        join(vec![
            status_full.clone(),
            Some(size.clone()),
            trunc.clone(),
            time,
        ]),
        join(vec![status_full.clone(), Some(size.clone()), trunc]),
        join(vec![status_full.clone(), Some(size)]),
        join(vec![status_full]),
        join(vec![code_only]),
    ];
    titles.dedup();
    let caveat = border::has_caveat(&ui.response.status(), &[]);
    let switch: Vec<(&str, Action, bool)> = if chips {
        use crate::render_view::RenderCmd;
        vec![
            ("raw", Action::Render(RenderCmd::ShowRaw), !rendering),
            ("render", Action::Render(RenderCmd::ShowRender), rendering),
        ]
    } else {
        Vec::new()
    };
    let inner = crate::tools::peek::message_rule(
        &titles, &switch, focused, caveat, None, rect, frame, hits, theme,
    );
    crate::tools::peek::paint_status(code, rect, frame.buffer_mut(), theme);
    if inner.is_empty() {
        return None;
    }

    if rendering {
        let chain = r.pane_chain(RESPONSE);
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        crate::render_view::draw::body(&r.render, content, &chain, frame, hits, cx);
        crate::render_view::draw::selection_status(&r.render, rect, frame, theme);
        return None;
    }
    let inner = not_kept_line(r, tab, inner, frame, theme);
    let view = ui
        .response
        .render(inner, frame.buffer_mut(), theme, focused);
    name_message_regions(&ui.response, &view, hits, false);
    border::editor_status(
        &ui.response.status(),
        None,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
    if focused {
        if let Some(p) = view.cursor {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}

/// QA-2324: a response `recast.json` kept only the head of says so on a
/// muted line above it (`⋯ body in Traffic #12`, `⋯ reading Traffic #12…`,
/// `⋯ body not kept`) until it is read back; the rest of `inner` is
/// returned for the message.
fn not_kept_line(
    r: &Recast,
    tab: &RecastTab,
    inner: Rect,
    frame: &mut Frame,
    theme: &crate::theme::Theme,
) -> Rect {
    let Some((_, note)) = r.not_kept_note(tab).filter(|_| inner.height > 2) else {
        return inner;
    };
    let line = display_text(&format!("⋯ {note}"), inner.width);
    frame.render_widget(
        Paragraph::new(Span::styled(line, theme.muted())),
        Rect { height: 1, ..inner },
    );
    Rect {
        y: inner.y + 1,
        height: inner.height - 1,
        ..inner
    }
}

/// `↻ Sending · Esc cancels` with the live cancel key, or `↻ Cancelling…`
/// once the user cancelled and the engine has not confirmed yet.
fn sending_label(r: &Recast, cx: &RenderCx) -> String {
    if r.active_ui().is_some_and(|(_, ui)| ui.cancelling) {
        return format!(" {SENDING_GLYPH} Cancelling… ");
    }
    let key = cx
        .labels
        .primary_full(&Action::Cancel, &r.pane_chain(RESPONSE))
        .unwrap_or_else(|| "Esc".to_owned());
    format!(" {SENDING_GLYPH} Sending · {key} cancels ")
}

/// The response title as drawn (`pane_block`).
fn response_title(focused: bool) -> &'static str {
    if focused {
        " ▸ Response "
    } else {
        " Response "
    }
}

/// Whether the Raw | Render chips (R2) follow the response title: there is
/// a response and rendering is on.
fn chips_shown(r: &Recast, tab: &RecastTab) -> bool {
    r.render.enabled() && tab.response().is_some()
}

/// Cells the response title's status may use in a pane at `rect`: the
/// border corners, the ` ▸ Response ` title, the chips when `chips` and
/// one cell of gap stay free.
fn status_room(rect: Rect, focused: bool, chips: bool) -> u16 {
    let chips = if chips { CHIPS_WIDTH + 1 } else { 0 };
    rect.width
        .saturating_sub(width(response_title(focused)) + 3)
        .saturating_sub(chips)
}

/// The response title's status: `200 OK · 1,234 B · 87 ms`, shortened
/// (reason dropped, then the redirect count) to fit `room` cells.
fn status_line(r: &Recast, tab: &RecastTab, room: u16, cx: &RenderCx) -> Line<'static> {
    let theme = cx.theme;
    let fit = |line: Line<'static>| -> Line<'static> {
        if u16::try_from(line.width()).unwrap_or(u16::MAX) <= room {
            return line;
        }
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let style = line.spans.first().map_or(Style::default(), |s| s.style);
        Line::styled(ellipsize(&text, room), style)
    };
    if tab.is_sending() {
        return fit(Line::styled(sending_label(r, cx), theme.accented()));
    }
    let item = tab.shown_item();
    if let Some(item) = item.filter(|i| i.error.is_some()) {
        let what = if item.timed_out {
            "✗ Timed out"
        } else {
            "✗ Failed"
        };
        return fit(Line::from(vec![
            Span::styled(
                format!(" {what}"),
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" · {} ", time_label(item.elapsed)), theme.muted()),
        ]));
    }
    let Some(resp) = tab.response() else {
        return Line::default();
    };
    let code = resp.status_code();
    // The client stopped at its size limit, or only the start was kept for
    // the UI (the history store has it all).
    let truncated = item.is_some_and(|i| {
        i.redirects
            .last()
            .map_or(i.response_truncated, |h| h.response_truncated)
    });
    let color = match code {
        Some(200..=299) => theme.ok,
        Some(300..=399) => theme.info,
        Some(400..=499) => theme.warn,
        _ => theme.danger,
    };
    // The parts after the status, most important first; a narrow title
    // drops whole parts from the end (UX R2 request 4), never cuts one.
    let not_kept = r.not_kept_note(tab);
    let mut parts = vec![bytes_label(
        not_kept.as_ref().map_or(resp.len(), |(n, _)| {
            usize::try_from(*n).unwrap_or(usize::MAX)
        }),
    )];
    if truncated {
        parts.push("truncated".to_owned());
    }
    let mut redirects = None;
    if let Some(item) = item {
        parts.push(time_label(item.elapsed));
        let n = item.redirects.len();
        if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            redirects = Some(format!("{n} redirect{s}"));
        }
    }
    let variant = |with_reason: bool, long: bool, keep: usize| -> Line<'static> {
        let mut spans = Vec::new();
        if let Some(code) = code {
            let reason = if with_reason {
                reason(resp)
            } else {
                String::new()
            };
            spans.push(Span::styled(
                format!(" {code}{reason}"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
        }
        let mut rest = String::new();
        let extra = redirects.iter().filter(|_| long);
        for p in parts.iter().take(keep).chain(extra) {
            rest.push_str(" · ");
            rest.push_str(p);
        }
        rest.push(' ');
        spans.push(Span::styled(rest, theme.muted()));
        Line::from(spans)
    };
    let all = parts.len();
    let tries = [(true, true, all), (false, true, all)]
        .into_iter()
        .chain((0..=all).rev().map(|keep| (false, false, keep)));
    for (with_reason, long, keep) in tries {
        let line = variant(with_reason, long, keep);
        if u16::try_from(line.width()).unwrap_or(u16::MAX) <= room {
            return line;
        }
    }
    fit(variant(false, false, 0))
}

/// ` OK` from the status line (empty when there is none or it holds
/// control characters; long phrases are cut).
fn reason(resp: &HttpMessage) -> String {
    resp.status_line()
        .and_then(|s| s.reason)
        .map(|span| resp.span_text(span).into_owned())
        .filter(|s| !s.trim().is_empty() && s.chars().all(|c| !c.is_control()))
        .map(|s| format!(" {}", display_text(&s, 24)))
        .unwrap_or_default()
}

/// Scry's `A` badge: this response is anchor A.
fn anchor_badge(theme: &Theme) -> Style {
    Style::default()
        .bg(theme.accent)
        .fg(theme.accent_fg)
        .add_modifier(Modifier::BOLD)
}

#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn render_response(
    r: &Recast,
    tab: &RecastTab,
    ui: &TabUi,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let theme = cx.theme;
    // The last group cast never reached this member: that state stands
    // alone, with no older response under it or its status on the rule
    // (QA-1924; the older attempt is a click away in the attempts strip).
    let not_sent = not_sent_shown(tab, ui);
    let chips = chips_shown(r, tab) && !not_sent;
    let response_status = tab
        .response()
        .filter(|_| !not_sent)
        .map(|_| ui.response.status());
    let caveat = response_status
        .as_ref()
        .is_some_and(|s| border::has_caveat(s, &[]));
    let mut block = pane_block_marked("Response", focused, caveat, theme);
    let anchored = !not_sent && r.shows_anchor(tab);
    let room = status_room(rect, focused, chips)
        .saturating_sub(crate::tools::caveat_mark_width(caveat, focused, theme))
        .saturating_sub(if anchored { 4 } else { 0 });
    let mut status = if not_sent {
        Line::default()
    } else {
        status_line(r, tab, room, cx)
    };
    if anchored && room > 0 {
        // Scry: this response is anchor A.
        status
            .spans
            .insert(0, Span::styled(" A ", anchor_badge(theme)));
    }
    if status.width() > 0 {
        if theme.shell.is_lens() {
            // The lens rule has no corner: its last cell stays a rule cell,
            // where the classic border's corner is (shell.md L5).
            status.spans.push(Span::styled(
                crate::shell::RULE,
                Style::default().fg(theme.border),
            ));
        }
        block = block.title(status.alignment(Alignment::Right));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.is_empty() {
        return None;
    }
    if chips {
        // Right after the title: ` Response  Raw  Render ──── 200 OK ┐`.
        let x = rect.x
            + 1
            + width(response_title(focused))
            + crate::tools::caveat_mark_width(caveat, focused, theme)
            + 1;
        let max_x = rect.right().saturating_sub(1);
        crate::render_view::draw::chips(&r.render, x, rect.y, max_x, frame, hits, theme);
        if r.render.rendering() {
            let chain = r.pane_chain(RESPONSE);
            // One cell in from the border, as in Proxy and Oracle.
            let content = Rect {
                x: inner.x.saturating_add(1),
                width: inner.width.saturating_sub(1),
                ..inner
            };
            crate::render_view::draw::body(&r.render, content, &chain, frame, hits, cx);
            crate::render_view::draw::selection_status(&r.render, rect, frame, theme);
            return None;
        }
    }
    let error = tab.shown_item().and_then(|i| i.error.as_deref());
    if tab.response().is_some() && !not_sent {
        // A send that failed after a response (a redirect it could not
        // follow): the reason stays above that response (QA-19).
        let body = if let Some(err) = error.filter(|_| inner.height > 2) {
            let line = display_text(&format!("✗ {}", first_line(err)), inner.width);
            frame.render_widget(
                Paragraph::new(Span::styled(line, Style::default().fg(theme.danger))),
                Rect { height: 1, ..inner },
            );
            Rect {
                y: inner.y + 1,
                height: inner.height - 1,
                ..inner
            }
        } else {
            not_kept_line(r, tab, inner, frame, theme)
        };
        let view = ui.response.render(body, frame.buffer_mut(), theme, focused);
        let status = response_status.unwrap_or_else(|| ui.response.status());
        border::editor_status(
            &status,
            None,
            focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
        if focused {
            if let Some(p) = view.cursor {
                frame.set_cursor_position(p);
            }
        }
        return Some(view);
    }
    let chain = r.pane_chain(RESPONSE);
    let fill = |s: &str| fill_marked(s, &chain, &cx.labels, &cx.values);
    let headline = |s: &str| {
        Line::styled(
            s.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )
    };
    let lines = if tab.is_sending() && ui.cancelling {
        vec![
            headline("Cancelling…"),
            Line::styled("Waiting for the connection to close", theme.muted()),
        ]
    } else if tab.is_sending() {
        vec![
            headline("Sending…"),
            fill("{nav.cancel} cancels").line(theme.muted(), theme),
        ]
    } else if let Some(why) = ui.not_sent.as_deref() {
        // Q3: a group member the cast never reached (not an attempt).
        vec![
            headline("Not sent"),
            Line::styled(
                display_text(&format!("not sent · {why}"), inner.width.saturating_mul(2)),
                theme.muted(),
            ),
        ]
    } else if let Some(err) = error {
        vec![
            Line::styled(
                "Request failed",
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            ),
            // Wrapped over at most a few lines of the pane.
            Line::styled(
                display_text(err, inner.width.saturating_mul(4)),
                theme.muted(),
            ),
            Line::styled("Check the target and send again", theme.muted()),
        ]
    } else if tab.has_draft() && !tab.history().is_empty() {
        // UX-03-06 #4 (F-KC-12): an edited (or reopened) draft over earlier
        // attempts says why the pane is empty; the strip keeps theirs.
        let n = tab.history().len();
        let s = if n == 1 { "" } else { "s" };
        vec![
            headline("Edited since the last cast"),
            Line::styled(
                format!("Cast it to see its response · {n} earlier attempt{s} kept"),
                theme.muted(),
            ),
        ]
    } else {
        vec![
            headline("No response yet"),
            Line::styled("Appears after you send the request", theme.muted()),
        ]
    };
    centered(lines, inner, frame);
    None
}

/// Q3: true when the response pane shows the `Not sent` state (the last
/// group cast never reached this member) instead of any response.
fn not_sent_shown(tab: &RecastTab, ui: &TabUi) -> bool {
    ui.not_sent.is_some() && !tab.is_sending()
}

/// The first line of an engine error.
fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// Centred, word-wrapped lines (empty-state layout).
fn centered(lines: Vec<Line>, inner: Rect, frame: &mut Frame) {
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = inner.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: inner.y.saturating_add(top),
        height: inner.height.saturating_sub(top),
        ..inner
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

/// A `w`×`h` rect centred in `area`, clamped.
pub(crate) fn place(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

fn render_modal(modal: &Modal, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    // Dim Recast underneath; clicks there are swallowed.
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = area.width.saturating_sub(2).min(DIALOG_MAX_WIDTH);
    // Body lines, then buttons (label, action, destructive).
    let mut body: Vec<Line> = vec![Line::raw("")];
    let mut buttons: Vec<(&str, Action, bool, bool)> = Vec::new();
    let mut field: Option<&LineInput> = None;
    match modal {
        Modal::Rename { input, .. } => {
            field = Some(input);
            body.push(Line::raw(""));
            body.push(Line::styled(
                "Enter renames · Esc cancels",
                Style::default().fg(theme.text),
            ));
            body.push(Line::styled(
                "Leave it empty to use the request line",
                theme.muted(),
            ));
            buttons.push(("Rename", Action::Confirm, false, true));
            buttons.push(("Cancel", Action::Cancel, false, false));
        }
        Modal::PasteAsTab => {
            body.push(Line::styled(
                "Paste a curl command or raw request now",
                Style::default().fg(theme.text),
            ));
            // Ctrl+V does not paste in most terminals.
            body.push(Line::styled(
                "Use your terminal's paste (Ctrl+Shift+V, Shift+Insert)",
                theme.muted(),
            ));
            body.push(Line::styled("Esc cancels", theme.muted()));
            buttons.push(("Cancel", Action::Cancel, false, true));
        }
    }
    let rows = u16::try_from(body.len()).unwrap_or(u16::MAX);
    // Border (2) + body + blank + buttons.
    let rect = place(area, w, rows.saturating_add(4));
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            format!(" {} ", modal.title()),
            theme.accented(),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    frame.render_widget(
        Paragraph::new(body.clone()).alignment(Alignment::Center),
        inner,
    );
    if let Some(input) = field {
        let fw = inner.width.saturating_sub(4);
        let base = Style::default()
            .fg(theme.text)
            .bg(theme.bg)
            .add_modifier(Modifier::UNDERLINED);
        let (spans, caret) = input_spans(input, fw, base, theme);
        let fr = Rect::new(inner.x + 2, inner.y + 1, fw, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)), fr);
        frame.set_cursor_position(Position::new(fr.x.saturating_add(caret), fr.y));
    }
    // Buttons on the last inner row, centred.
    let y = inner.y + inner.height - 1;
    let texts: Vec<String> = buttons.iter().map(|(l, ..)| format!("[ {l} ]")).collect();
    let gap: u16 = 3;
    let total = texts.iter().map(|t| width(t)).sum::<u16>().saturating_add(
        gap.saturating_mul(u16::try_from(texts.len().saturating_sub(1)).unwrap_or(0)),
    );
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for ((_, action, destructive, selected), text) in buttons.into_iter().zip(texts) {
        let w = width(&text).min((inner.x + inner.width).saturating_sub(x));
        let style = theme.button(destructive, selected);
        let br = Rect::new(x, y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), br);
        hits.push(br, HitTarget::ReleaseButton(Box::new(action)));
        x = x.saturating_add(w).saturating_add(gap);
    }
}
