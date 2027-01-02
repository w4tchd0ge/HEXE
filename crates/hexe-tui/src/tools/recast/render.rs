//! Drawing Recast (ST2, `docs/arch/semantic-tree.md` §10, D13 option C):
//! from the frame [`Model`] alone — the tree, its layout and its side
//! tables (layout hints and paint payloads), never Recast's state, which
//! only [`super::model`] reads. The cast bar, the panes' rules, the
//! notices, the empty states and Recast's own dialog are role renderers
//! (`ui/roles/`); the editors, the brief view and the Render view are
//! custom widgets over their payloads. Writes the frame and its layout map
//! (node regions, [`HitTarget::Node`], ST3) and notes editor geometry in
//! the hit map ([`LayoutNote::Editor`]; the app hands it back through
//! `ToolView::on_layout`).

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::model::{Empty, Model, RequestLook, ResponseLook, StatusLook, TemplateLook};
use super::{display_text, Recast, REQUEST, RESPONSE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::render_view::draw::CHIPS_WIDTH;
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{border, pane_block_marked, RenderCx};
use crate::tree::Node;
use crate::ui::roles::message::pair;
use crate::ui::roles::{dialog, form, message, notice, rule, Actions, PaintItem, Part};
use crate::ui::{ellipsize, width};
use hexe_core::tree::{ActionKind, NodeKey, NodeState};

/// Longest tab title in the strip (cells).
pub(crate) const MAX_TAB_TITLE: u16 = 24;
/// Longest query hint on a strip title (cells, including `?`).
pub(crate) const QUERY_HINT: u16 = 10;
/// Shown after a tab title while it sends; a click on it cancels.
pub const SENDING_GLYPH: &str = "↻";

/// Draws Recast into `area`: builds the frame's model, then draws it.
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
    let m = super::model::build(r, area, cx);
    draw(&m, index, area, frame, hits, cx);
    // Without the left bar (under 100 cells, or hidden): while the tab
    // list has the keys its page stands in place of the panes (the
    // one-column form, shell.md L3).
    if r.page_over_panes(cx) {
        super::tabs::draw_page(
            r,
            &m.tree,
            m.ids.page,
            Actions(&m.resolve),
            m.layout.rest,
            frame,
            hits,
            cx,
        );
    }
}

/// Draws the frame model `m` of Recast into `area`.
pub(crate) fn draw(
    m: &Model<'_>,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let tree = &m.tree;
    let ids = &m.ids;
    let theme = cx.theme;
    let actions = Actions(&m.resolve);
    if let Some(bar) = tree.get(ids.bar) {
        crate::ui::roles::toolbar::draw(
            tree,
            bar,
            &m.hints,
            actions,
            m.layout.bar,
            frame,
            hits,
            theme,
        );
    }
    if ids.empty.and_then(|id| tree.get(id)).is_some() {
        // No item: the shared Bench empty state. The shell draws it itself
        // in place of this render; this is what stays under a modal of
        // Recast's own (the paste prompt).
        if let Some(d) = crate::shell::bench::descriptor(crate::tools::ToolId::Recast) {
            crate::shell::bench::render_empty(d, &m.look.chain, m.layout.rest, frame, hits, cx);
        }
    }
    if let Some(node) = ids.browser.and_then(|id| tree.get(id)) {
        crate::ui::roles::label::draw(node, m.layout.browser, frame, hits, theme);
    }
    if let (Some(node), Some(t)) = (
        ids.template.and_then(|id| tree.get(id)),
        m.look.template.as_ref(),
    ) {
        template_notice(node, t, &actions, m.layout.notice, frame, hits, theme);
    }
    if let Some(panes) = ids.panes {
        draw_panes(m, panes, index, frame, hits, cx);
    }
    if let Some(d) = ids.dialog.and_then(|id| tree.get(id)) {
        dialog::draw(tree, d, &actions, &m.paint, area, frame, hits, theme);
    }
    if let Some((d, f)) = m
        .look
        .group
        .as_ref()
        .and_then(|(id, f)| Some((tree.get(*id)?, f)))
    {
        form::draw(tree, d, f, &actions, &m.paint, area, frame, hits, theme);
    }
    if let Some((d, f)) = m
        .look
        .settings_dialog
        .as_ref()
        .and_then(|(id, f)| Some((tree.get(*id)?, f)))
    {
        form::draw(tree, d, f, &actions, &m.paint, area, frame, hits, theme);
    }
}

/// The message panes, Cast Settings, the separators and the gutters.
fn draw_panes(
    m: &Model<'_>,
    panes: [hexe_core::tree::NodeId; 2],
    index: TabId,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let tree = &m.tree;
    let lay = &m.layout;
    for (i, rect) in lay.rects.iter().copied().enumerate() {
        if rect.is_empty() {
            continue;
        }
        let Some(node) = panes.get(i).copied().and_then(|id| tree.get(id)) else {
            continue;
        };
        let focused = node.state.contains(NodeState::FOCUSED);
        // The pane first: controls drawn in it (R2 chips, the renderer
        // switch) sit on top.
        // Mouse → node (ST3): the pane's node, whose gesture is the
        // editor widget's own pane (click focuses, wheel scrolls, drag
        // selects).
        hits.place_node(
            rect,
            node.id,
            Part::Body,
            Some(HitTarget::Pane {
                tool: index,
                pane: i,
            }),
        );
        let view = match (i == REQUEST, &m.look.request, &m.look.response) {
            (true, Some(look), _) => request_pane(m, node, look, rect, frame, hits, cx),
            (
                false,
                _,
                Some(ResponseLook::Lens {
                    titles,
                    code,
                    rendering,
                    decoded,
                }),
            ) => response_lens(
                m,
                index,
                node,
                titles,
                *code,
                (*rendering, *decoded),
                rect,
                frame,
                hits,
                cx,
            ),
            (false, _, Some(look @ ResponseLook::Pane { .. })) => {
                response_pane(m, index, node, look, rect, frame, hits, cx)
            }
            _ => None,
        };
        if let Some(view) = view {
            hits.note(index, i, LayoutNote::Editor(view));
        }
        if let Some(list) = lay.one {
            let actions = Actions(&m.resolve);
            pair::draw(tree, list, &actions, focused, rect, frame, hits, cx.theme);
        }
        // The in-flight status in the response title sits on top.
        if let (true, Some((status, chips))) = (i == RESPONSE, &m.look.sending) {
            let w = width(status).min(status_room(rect, focused, *chips, lay.one.is_some()));
            let x = rect.right().saturating_sub(1).saturating_sub(w);
            hits.push(
                Rect::new(x, rect.y, w, 1),
                HitTarget::Button(Box::new(Action::RecastCancelSend)),
            );
        }
    }
    if let (Some(sr), Some(look), Some(node)) = (
        lay.settings,
        m.look.settings.as_ref(),
        m.ids.settings.and_then(|id| tree.get(id)),
    ) {
        let scx = crate::tools::cast_settings::render::Ctx {
            focused: node.state.contains(NodeState::FOCUSED),
            tool: index,
            covers_response: look.covers.as_deref(),
        };
        crate::tools::cast_settings::render::pane(&look.pane, &scx, sr, frame, hits, cx.theme);
        hits.place(sr, node.id, Part::Body);
    }
    crate::shell::draw_separators(frame.buffer_mut(), &lay.columns, cx.theme);
    // The request | response gutter, and (§C.1) the response | Cast
    // Settings one on the pane's rule, after the pane drew its switch so a
    // click on `sel req resp opts` still lands there.
    if let (Some(id), Some(g)) = (m.ids.divider, lay.divider) {
        hits.place(g, id, Part::Divider);
    }
    crate::tools::note_gutters(hits, index, lay.panes, &lay.gutters);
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
pub(crate) struct SettingsFit {
    /// The pane has focus (a deck shows it then).
    pub(crate) focused: bool,
    /// The message panes are stacked.
    pub(crate) stacked: bool,
    /// The response's share the user dragged to, if any.
    pub(crate) pct: Option<u16>,
    /// Rows the pane's content needs, its rule included.
    pub(crate) want: u16,
}

/// Where [`settings_layout`] put the pane.
#[derive(Debug, Clone)]
pub(crate) struct SettingsPlace {
    pub(crate) rect: Option<Rect>,
    pub(crate) columns: Vec<Rect>,
    /// The resizable rule row (under the response only).
    pub(crate) gutter: Option<Rect>,
    /// The pane covers the response (a deck).
    pub(crate) covers: bool,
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
/// message panes' rects. The "response" is the one message shown where
/// one is at a time (P14; the caller swaps them).
pub(crate) fn settings_layout(
    rects: &mut [Rect],
    area: Rect,
    fit: SettingsFit,
    geo: crate::shell::Geometry,
) -> SettingsPlace {
    if !fit.stacked && area.width >= SETTINGS_COLUMN_MIN && rects.len() == 2 {
        let mut cols: [Rect; 3] = Layout::horizontal([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .areas(area);
        geo.carve_cols(&mut cols);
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

/// The L7 notice row (a `Label` node): `Template: #12 GET /a · proxy 12:03 ·
/// Cookie carried` in muted text, the change key right-aligned when the
/// picker has something to offer; the whole row runs the node's action
/// (the picker).
fn template_notice(
    node: &Node,
    t: &TemplateLook<'_>,
    actions: &Actions<'_>,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.height == 0 {
        return;
    }
    frame.render_widget(Block::default().style(theme.base()), area);
    let kw = t.key.as_deref().map_or(0, width);
    let room = area.width.saturating_sub(kw).saturating_sub(1);
    let shown = if t.diverged {
        format!(" {}", super::template::diverged_fit(room))
    } else {
        format!(" {}", super::template::notice_fit(t.template, room))
    };
    frame.render_widget(
        Paragraph::new(Span::styled(shown, theme.muted())),
        Rect::new(area.x, area.y, area.width.saturating_sub(kw), 1),
    );
    if let Some(key) = &t.key {
        let x = area.right().saturating_sub(kw);
        frame.render_widget(
            Paragraph::new(Span::styled(key.clone(), theme.muted())),
            Rect::new(x, area.y, kw, 1),
        );
    }
    if let Some(action) = actions.of_kind(node, ActionKind::Secondary) {
        hits.push(area, HitTarget::Button(Box::new(action.clone())));
    }
    hits.place(area, node.id, Part::Body);
}

/// Records a note drawn on the first row of `rect` as a click target for
/// `action`: the first of `needles` (the note's forms; the withheld one's
/// `not filled` words after them) found on the row.
fn note_hit(
    needles: &[String],
    action: &Action,
    rect: Rect,
    buf: &ratatui::buffer::Buffer,
    hits: &mut HitMap,
) {
    if rect.is_empty() {
        return;
    }
    let y = rect.y;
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
    let found = needles.iter().find_map(|n| {
        row.find(n.as_str())
            .and_then(cell_at)
            .map(|x| (x, width(n)))
    });
    if let Some((x, w)) = found {
        hits.push(
            Rect::new(x, y, w.min(rect.right().saturating_sub(x)), 1),
            HitTarget::Button(Box::new(action.clone())),
        );
    }
}

/// Title cells the request's rule keeps for `Request · INSERTION · 6 + 13
/// points` before it offers `pretty`.
const POINTS_ROOM: u16 = 44;

/// Lens shell (U4): the request pane (a `RequestView`) with the
/// header-corrected rule (`Request · 276 B`, shell.md L5) and its view
/// `TabList` (`brief  raw  pretty  hex`) as the switch; the brief view is
/// read-only (the host switches to raw before an edit).
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn request_pane(
    m: &Model<'_>,
    node: &Node,
    look: &RequestLook<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let theme = cx.theme;
    let focused = node.state.contains(NodeState::FOCUSED);
    let editor = message::editor(node, &m.paint)?;
    // The rule says the size: the status line's position does not.
    let status = editor.status();
    let brief = look.brief.is_some();
    let caveats = &look.caveats;
    let caveat = !brief && border::has_caveat(&status, caveats);
    let switch = rule::switch(&m.tree, node, &Actions(&m.resolve));
    // P14: where one message is shown, both names lead the title.
    let named = |t: &str| match m.layout.one {
        Some(_) => pair::title(t),
        None => t.to_owned(),
    };
    let pretty = editor.pretty_shown();
    let mut titles: Vec<String> = look
        .titles
        .iter()
        .map(|t| crate::tools::peek::pretty_name(&named(t), Some(editor)))
        .collect();
    // P-DE-8: `pretty` gives way to the title, to what a cast changed and
    // to the note on recorded names.
    let noted = look.sent.is_some() || look.plain_note;
    let switch: Vec<_> = switch
        .into_iter()
        .filter(|(l, _, lit)| *lit || !noted || *l != crate::tools::peek::PRETTY)
        .collect();
    // It gives way to the `INSERTION` cue the mode puts on this rule too.
    let points = editor
        .overlays()
        .iter()
        .any(|o| matches!(o.kind, crate::editor::OverlayKind::Candidate { .. }));
    let tight = crate::tools::peek::title_room(&switch, focused, caveat, rect, theme) < POINTS_ROOM;
    let switch: Vec<_> = switch
        .into_iter()
        .filter(|(l, _, lit)| *lit || !(points && tight) || *l != crate::tools::peek::PRETTY)
        .collect();
    let switch = crate::tools::decoded::fit_switch(switch, &titles, pretty, |sw| {
        crate::tools::peek::title_room(sw, focused, caveat, rect, theme)
    });
    // The length cue beside a title: the widest form that fits.
    let cue = |sw: &[_]| {
        let room = crate::tools::peek::title_room(sw, focused, caveat, rect, theme);
        caveats.iter().enumerate().find_map(|(i, f)| {
            titles
                .iter()
                .find(|t| width(t).saturating_add(4).saturating_add(width(f)) <= room)
                .map(|t| (i, t.clone(), f.clone()))
        })
    };
    let fewer: Vec<_> = switch
        .iter()
        .filter(|(l, _, lit)| *lit || *l != crate::tools::peek::PRETTY)
        .cloned()
        .collect();
    let length = look.sent.is_none() && look.length_note && !caveats.is_empty();
    let rank = |sw: &[_]| cue(sw).map_or(usize::MAX, |(i, ..)| i);
    let switch = if length && rank(&fewer) < rank(&switch) {
        fewer
    } else {
        switch
    };
    let length_cue = length.then(|| cue(&switch)).flatten();
    // QA-2452: the attempt went out as other bytes than the pane shows (a
    // hook, `{{variables}}`, a downgrade): said on the request's own rule,
    // focused or not (the status line still carries it for the focused
    // editor). The widest title that leaves room for a note form wins, the
    // note as wide as then fits; with no room for any, the title itself
    // says so (`Request · hook applied`, else `hook applied`).
    let mut note: Option<String> = None;
    if let (Some(forms), Some(tag)) = (look.sent.as_deref(), look.tag) {
        let room = crate::tools::peek::title_room(&switch, focused, caveat, rect, theme);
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
            None if tag == super::model::WITHHELD_TAG => {
                titles = vec![
                    named(&format!("Request · vars {tag}")),
                    named(&format!("vars {tag}")),
                    named(tag),
                ];
            }
            None => titles = vec![named(&format!("Request · {tag}")), named(tag)],
        }
    } else if let Some((_, t, f)) = length_cue {
        // The cue outranks the title's size and `pretty`: the widest cue
        // form that fits beside any title, with the widest title that then
        // fits (a `! ` warning says the length is cast as written).
        titles = vec![t];
        note = Some(f);
    } else if length && look.plain_note {
        // No room for the note on recorded names: the title says it.
        let tag = super::model::PLAIN_TAG;
        titles = vec![named(&format!("Request · {tag}")), named(tag)];
    }
    let inner = rule::draw(node, &titles, &switch, caveat, rect, frame, hits, theme);
    if let Some(note) = note {
        // A `! ` warning (the fix on cast is off) in `warn`, like the
        // editor's caveat; a note in `text_muted`.
        let style = if note.starts_with("! ") {
            Style::default().fg(theme.warn)
        } else {
            theme.muted()
        };
        rule::cue(&Line::from(Span::styled(note, style)), rect, frame);
    }
    // The withheld note (or the title that says it) opens Variables….
    if let Some(needles) = &look.withheld {
        note_hit(needles, &Action::VarsShow, rect, frame.buffer_mut(), hits);
    }
    // A name that came with the request: a click makes it a variable.
    if let Some(needles) = &look.plain {
        let action = Action::RecastMakeVariable;
        note_hit(needles, &action, rect, frame.buffer_mut(), hits);
    }
    if inner.is_empty() {
        return None;
    }
    if let Some((fold, scroll)) = look.brief {
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        let d = crate::tools::brief::draw(editor, fold, scroll, content, frame.buffer_mut(), theme);
        if let Some(f) = d.fold {
            hits.push(
                f,
                HitTarget::Button(Box::new(Action::View(crate::action::ViewCmd::Raw))),
            );
        }
        return None;
    }
    let inner = bottom_bar(m, node, false, inner, frame, hits, theme);
    let view = message::draw(node, inner, &m.paint, frame.buffer_mut(), theme)?;
    name_message_regions(editor, &view, hits, true);
    border::editor_status_fit(
        &status,
        look.status_forms.as_deref().unwrap_or(caveats),
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
    if let Some(text) = look.hold.clone().filter(|_| focused) {
        // QA-2908: the status line's cue keeps the switch's name.
        hits.editor_status_holds(border::LENGTH_HOLD_LEAD, text);
    }
    if look.advice && focused {
        hits.editor_status_is_advice();
    }
    if focused {
        if let Some(p) = view.terminal_caret() {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}
/// Draws the bottom bar of message node `node` (the message role's find
/// and replace, the size and time; F5) on the last rows of `inner` and
/// returns the rows left for the message.
fn bottom_bar(
    m: &Model<'_>,
    node: &Node,
    response: bool,
    inner: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let bar = node.id.child(&message::find::bar_key());
    let (Some(PaintItem::Find(find)), Some(editor)) =
        (m.paint.get(bar), message::editor(node, &m.paint))
    else {
        return inner;
    };
    let look = message::find::Look {
        meta: m.look.bars[usize::from(response)],
        editable: !response,
        side: response.into(),
        focused: message::bar_focused(&m.tree, node),
        past_view: find.past_view(editor),
    };
    message::find::draw(find, node.id, &look, inner, frame, hits, theme)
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

/// The Render view's page under `pane`'s view `TabList`, when it has one.
fn render_payload<'a>(m: &Model<'a>, pane: &Node) -> Option<&'a crate::render_view::RenderPane> {
    match m.paint.get(pane.id.child(&NodeKey::slot("view")))? {
        PaintItem::Render(p) => Some(p),
        _ => None,
    }
}

/// QA-2324: a response `recast.json` kept only the head of says so on a
/// muted line above it (`⋯ body in Traffic #12`, `⋯ reading Traffic #12…`,
/// `⋯ body not kept`; the `Status` node's value) until it is read back;
/// the rest of `inner` is returned for the message.
fn not_kept_line(
    m: &Model<'_>,
    inner: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let Some(node) = m
        .ids
        .not_kept
        .and_then(|id| m.tree.get(id))
        .filter(|_| inner.height > 2)
    else {
        return inner;
    };
    let note = node.value.as_ref().map_or("", |v| v.text.as_str());
    let line = display_text(&format!("⋯ {note}"), inner.width);
    notice::row(node, line, inner, frame, hits, theme)
}

/// Lens shell (U4, shell.md L18): the settled response's rule reads
/// `Response · 97 B · 87 ms` (the title forms of its look); the switch is
/// its view `TabList` (`raw  render`).
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn response_lens(
    m: &Model<'_>,
    index: TabId,
    node: &Node,
    titles: &[String],
    code: Option<u16>,
    (rendering, decoded): (bool, bool),
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let theme = cx.theme;
    let focused = node.state.contains(NodeState::FOCUSED);
    let editor = message::editor(node, &m.paint)?;
    let caveat = border::has_caveat(&editor.status(), &[]);
    let switch = rule::switch(&m.tree, node, &Actions(&m.resolve));
    // E6: `decoded` where the rule has the room, the label first.
    let named: Vec<String>;
    let titles = if m.layout.one.is_some() {
        named = titles.iter().map(|t| pair::title(t)).collect();
        named.as_slice()
    } else {
        titles
    };
    let switch = crate::tools::decoded::fit_switch(switch, titles, decoded, |sw| {
        crate::tools::peek::title_room(sw, focused, caveat, rect, theme)
    });
    let inner = rule::draw(node, titles, &switch, caveat, rect, frame, hits, theme);
    crate::tools::peek::paint_status(code, rect, frame.buffer_mut(), theme);
    if inner.is_empty() {
        return None;
    }
    if rendering {
        if let Some(page) = render_payload(m, node) {
            let content = Rect {
                x: inner.x.saturating_add(1),
                width: inner.width.saturating_sub(1),
                ..inner
            };
            crate::render_view::draw::body(
                page,
                content,
                &m.look.response_chain,
                frame,
                hits,
                cx,
                (index, RESPONSE),
            );
            crate::render_view::draw::selection_status(page, hits);
        }
        return None;
    }
    let inner = not_kept_line(m, inner, frame, hits, theme);
    let inner = bottom_bar(m, node, true, inner, frame, hits, theme);
    let view = message::draw(node, inner, &m.paint, frame.buffer_mut(), theme)?;
    name_message_regions(editor, &view, hits, false);
    border::editor_status(
        &editor.status(),
        None,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
    if focused {
        if let Some(p) = view.terminal_caret() {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}

/// Cells of the response title as drawn (`pane_block`); `one`: with the
/// request's name before it (P14).
fn response_title(focused: bool, one: bool) -> u16 {
    let name = if focused {
        " ▸ Response "
    } else {
        " Response "
    };
    let both = if one { width("Request  ") } else { 0 };
    width(name).saturating_add(both)
}

/// Cells the response title's status may use in a pane at `rect`: the
/// border corners, the ` ▸ Response ` title, the chips when `chips` and
/// one cell of gap stay free.
fn status_room(rect: Rect, focused: bool, chips: bool, one: bool) -> u16 {
    let chips = if chips { CHIPS_WIDTH + 1 } else { 0 };
    rect.width
        .saturating_sub(response_title(focused, one) + 3)
        .saturating_sub(chips)
}

/// The response title's status: `200 OK · 1,234 B · 87 ms`, shortened
/// (reason dropped, then the redirect count) to fit `room` cells.
fn status_line(s: &StatusLook, room: u16, theme: &Theme) -> Line<'static> {
    let fit = |line: Line<'static>| -> Line<'static> {
        if u16::try_from(line.width()).unwrap_or(u16::MAX) <= room {
            return line;
        }
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let style = line.spans.first().map_or(Style::default(), |s| s.style);
        Line::styled(ellipsize(&text, room), style)
    };
    let (code, reason, parts, redirects) = match s {
        StatusLook::None => return Line::default(),
        StatusLook::Sending(label) => return fit(Line::styled(label.clone(), theme.accented())),
        StatusLook::Failed { what, time } => {
            return fit(Line::from(vec![
                Span::styled(
                    format!(" {what}"),
                    Style::default()
                        .fg(theme.danger)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" · {time} "), theme.muted()),
            ]));
        }
        StatusLook::Done {
            code,
            reason,
            parts,
            redirects,
        } => (*code, reason, parts, redirects),
    };
    let color = match code {
        Some(200..=299) => theme.ok,
        Some(300..=399) => theme.info,
        Some(400..=499) => theme.warn,
        _ => theme.danger,
    };
    // The parts after the status, most important first; a narrow title
    // drops whole parts from the end (UX R2 request 4), never cuts one.
    let variant = |with_reason: bool, long: bool, keep: usize| -> Line<'static> {
        let mut spans = Vec::new();
        if let Some(code) = code {
            let reason = if with_reason { reason.as_str() } else { "" };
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

/// Scry's `A` badge: this response is anchor A.
fn anchor_badge(theme: &Theme) -> Style {
    Style::default()
        .bg(theme.accent)
        .fg(theme.accent_fg)
        .add_modifier(Modifier::BOLD)
}

/// The response pane while it shows no settled response: its status on the
/// title, the Render chips, the response under a send's error, or the
/// empty state.
#[allow(clippy::too_many_arguments)] // one call site, all of it pane state
fn response_pane(
    m: &Model<'_>,
    index: TabId,
    node: &Node,
    look: &ResponseLook,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let ResponseLook::Pane {
        not_sent,
        chips,
        shown,
        anchored,
        status,
        rendering,
        error,
        empty,
    } = look
    else {
        return None;
    };
    let (chips, anchored) = (*chips, *anchored);
    let focused = node.state.contains(NodeState::FOCUSED);
    let theme = cx.theme;
    let editor = message::editor(node, &m.paint);
    // The last group cast never reached this member: that state stands
    // alone, with no older response under it or its status on the rule
    // (QA-1924; the older attempt is a click away in the attempts strip).
    let response_status = editor.filter(|_| *shown).map(|e| e.status());
    let caveat = response_status
        .as_ref()
        .is_some_and(|s| border::has_caveat(s, &[]));
    let one = m.layout.one.is_some();
    let name = if one {
        pair::title("Response")
    } else {
        "Response".to_owned()
    };
    let mut block = pane_block_marked(&name, focused, caveat, theme);
    let room = status_room(rect, focused, chips, one)
        .saturating_sub(crate::tools::caveat_mark_width(caveat, focused, theme))
        .saturating_sub(if anchored { 4 } else { 0 });
    let mut line = if *not_sent {
        Line::default()
    } else {
        status_line(status, room, theme)
    };
    if anchored && room > 0 {
        // Scry: this response is anchor A.
        line.spans
            .insert(0, Span::styled(" A ", anchor_badge(theme)));
    }
    if line.width() > 0 {
        // The lens rule has no corner: its last cell stays a rule cell,
        // where the classic border's corner is (shell.md L5).
        line.spans.push(Span::styled(
            crate::shell::RULE,
            Style::default().fg(theme.border),
        ));
        block = block.title(line.alignment(Alignment::Right));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.place(Rect { height: 1, ..rect }, node.id, Part::Header);
    if inner.is_empty() {
        return None;
    }
    if chips {
        if let Some(page) = render_payload(m, node) {
            // Right after the title: ` Response  Raw  Render ──── 200 OK ┐`.
            let x = rect.x
                + 1
                + response_title(focused, one)
                + crate::tools::caveat_mark_width(caveat, focused, theme)
                + 1;
            let max_x = rect.right().saturating_sub(1);
            crate::render_view::draw::chips(page, x, rect.y, max_x, frame, hits, theme);
            if *rendering {
                // One cell in from the border, as in Proxy and Oracle.
                let content = Rect {
                    x: inner.x.saturating_add(1),
                    width: inner.width.saturating_sub(1),
                    ..inner
                };
                crate::render_view::draw::body(
                    page,
                    content,
                    &m.look.response_chain,
                    frame,
                    hits,
                    cx,
                    (index, RESPONSE),
                );
                crate::render_view::draw::selection_status(page, hits);
                return None;
            }
        }
    }
    if let (true, Some(editor)) = (*shown, editor) {
        // A send that failed after a response (a redirect it could not
        // follow): the reason stays above that response (QA-19).
        let body = if let Some(err) = error.as_deref().filter(|_| inner.height > 2) {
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
            not_kept_line(m, inner, frame, hits, theme)
        };
        let view = message::draw(node, body, &m.paint, frame.buffer_mut(), theme)?;
        let status = response_status.unwrap_or_else(|| editor.status());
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
            if let Some(p) = view.terminal_caret() {
                frame.set_cursor_position(p);
            }
        }
        return Some(view);
    }
    let headline = |s: &str| {
        Line::styled(
            s.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )
    };
    let lines = match empty {
        Empty::Cancelling => vec![
            headline("Cancelling…"),
            Line::styled("Waiting for the connection to close", theme.muted()),
        ],
        Empty::Sending(cancel) => vec![headline("Sending…"), cancel.clone()],
        // Q3: a group member the cast never reached (not an attempt).
        Empty::NotSent(why) => vec![
            headline("Not sent"),
            Line::styled(
                display_text(&format!("not sent · {why}"), inner.width.saturating_mul(2)),
                theme.muted(),
            ),
        ],
        Empty::Failed(err) => vec![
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
        ],
        // UX-03-06 #4 (F-KC-12): an edited (or reopened) draft over earlier
        // attempts says why the pane is empty; the strip keeps theirs.
        Empty::Edited(n) => {
            let s = if *n == 1 { "" } else { "s" };
            vec![
                headline("Edited since the last cast"),
                Line::styled(
                    format!("Cast it to see its response · {n} earlier attempt{s} kept"),
                    theme.muted(),
                ),
            ]
        }
        Empty::Nothing => vec![
            headline("No response yet"),
            Line::styled("Appears after you send the request", theme.muted()),
        ],
    };
    notice::centered(lines, inner, frame);
    None
}

/// The first line of an engine error.
fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// A `w`×`h` rect centred in `area`, clamped.
pub(crate) fn place(area: Rect, w: u16, h: u16) -> Rect {
    dialog::place(area, w, h)
}
/// A [`LineInput`] in `cells` columns as spans (`base`, the selection in
/// the selection colours, padded to the full width) and the caret column.
pub(crate) fn input_spans(
    input: &super::input::LineInput,
    cells: u16,
    base: Style,
    theme: &Theme,
) -> (Vec<Span<'static>>, u16) {
    crate::line_input::spans(input, cells, base, theme)
}
