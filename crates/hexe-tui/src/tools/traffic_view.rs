//! Traffic drawn from the semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/proxy-history.md` "Tree schema"):
//! Traffic › proxy (Proxy history) and Traffic › all (the Logger) share
//! one list, one exchange and one builder here.
//!
//! A frame is [`model`] then [`draw`]: the model is the one place a frame
//! reads the tool's state ([`Src`]); it builds the tree (the layout's
//! split from [`traffic_layout`], the list as a `Table`, the exchange's
//! message views), lays it out and derives the layout hints and paint
//! payloads keyed by node. [`draw`] reads only the model: the list through
//! the `Table` role, each message through the rule and message roles, the
//! peek through its own widget, the notes through their nodes. The same
//! builder, without a layout, is the tool's [`ToolView::tree`] for the
//! dispatcher (keys, help and palette by node).
//!
//! **Chain.** The focus path's contexts are the tool's pane chain, exactly
//! (pinned in the tests): the list region adds `history`, the table
//! `list`, an open filter or comment field `text_input`, a message view
//! `editor`, the lens the tool's own context.
//!
//! **Origins (§12).** Every cell and message summary a target wrote (method,
//! host, path, title, comment, request and status lines) is
//! `Origin::Target`; headings, names and HEXE's notes are `Origin::Hexe`.
//! Sorting, the view switches and the peek are `Read` for agents; nothing
//! here sends, forwards or drops.
//!
//! [`ToolView::tree`]: crate::tools::ToolView::tree

use std::collections::BTreeSet;

use hexe_core::history::{HistoryId, HistoryRecord, HistorySummary};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::action::{Action, ViewCmd};
use crate::editor::Editor;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::render_view::RenderPane;
use crate::theme::Theme;
use crate::tools::peek::{self, LensRects, MsgView, TrafficLens};
use crate::tools::proxy::actions::{HistoryAction, HistoryColumn};
use crate::tools::proxy::columns;
use crate::tools::proxy::filter_note::Note;
use crate::tools::proxy::lens_list::{self, Col, LensColumns, LensSet, Plan};
use crate::tools::proxy::table::{sort_column, HistoryTable};
use crate::tools::tab::TabId;
use crate::tools::{border, traffic_layout, Filled, RenderCx};
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::message::{find, pair};
use crate::ui::roles::table::{self, Align, ColumnLook, Tone};
use crate::ui::roles::{Actions, Paint, PaintItem, Part};

/// The list pane (both tools).
pub(crate) const LIST: usize = 0;
/// The request pane.
pub(crate) const REQUEST: usize = 1;
/// The response pane.
pub(crate) const RESPONSE: usize = 2;

/// The loaded exchange a tool shows.
#[derive(Clone, Copy)]
pub(crate) struct Shown<'a> {
    /// The record.
    pub record: &'a HistoryRecord,
    /// Its request's editor.
    pub request: &'a Editor,
    /// Its response's editor.
    pub response: Option<&'a Editor>,
    /// MR: the request pane shows the request as the client sent it.
    pub original: bool,
    /// The messages' bottom bars (the message role's find, F5); `None`
    /// where none is drawn (the peek).
    pub bars: Option<&'a find::Bars>,
}

/// What a frame (or the dispatcher) reads of a Traffic tool.
pub(crate) struct Src<'a> {
    /// The lens view (`proxy`, `all`).
    pub view: &'static str,
    /// The tool's keymap context (`proxy`, `logger`).
    pub context: Context,
    /// The tab.
    pub index: TabId,
    /// The table's label (`History`, `Log`).
    pub label: &'static str,
    /// The columns.
    pub set: &'static LensSet,
    /// The column toggles.
    pub lens: &'a LensColumns,
    /// Optional columns hidden by hand.
    pub hidden: &'a BTreeSet<HistoryColumn>,
    /// The rows.
    pub table: &'a HistoryTable,
    /// The layout state.
    pub traffic: &'a TrafficLens,
    /// The focused pane ([`LIST`], [`REQUEST`], [`RESPONSE`]).
    pub focus: usize,
    /// The message pane focused last ([`REQUEST`], [`RESPONSE`]): the one
    /// shown where only one fits (P14).
    pub message: usize,
    /// A field is open on the list: (its label, the filter's text input).
    pub typing: Option<&'static str>,
    /// The exchange shown, if loaded.
    pub shown: Option<Shown<'a>>,
    /// The peek's exchange: the last one loaded, whatever is selected
    /// (U4: the old picture stays while the next row loads, no flash).
    pub peeked: Option<Shown<'a>>,
    /// The record that failed to load and why.
    pub load_error: Option<(HistoryId, &'a str)>,
    /// The response's decoded view.
    pub decoded: &'a crate::tools::decoded::DecodedPane,
    /// Proxy: the response's Render view (`None`: the tool has none).
    pub render: Option<&'a RenderPane>,
    /// Proxy: the view switches carry their pane (UA2).
    pub pane_switch: bool,
    /// Proxy: the match-and-replace rules that changed the request, and
    /// whether the client's bytes show.
    pub rewrite: Option<(&'a str, bool)>,
    /// Proxy: how many facts the reverse enrichment has about the request,
    /// and its line.
    pub enrich: Option<(usize, String)>,
    /// Proxy: nothing is recorded yet, so the list offers HEXE's browser.
    pub start: bool,
}

impl Src<'_> {
    /// True while the response shows the Render view.
    fn rendering(&self) -> bool {
        self.render_on() && self.render.is_some_and(RenderPane::rendering)
    }

    /// True while the Render view is on for a response.
    fn render_on(&self) -> bool {
        self.render.is_some_and(RenderPane::enabled)
            && self.shown.is_some_and(|s| s.record.response.is_some())
    }

    /// The bottom bar of message pane `pane` and what it says (the size
    /// of the bytes shown, a response's time); `None` in the Render view,
    /// which shows no bytes to search.
    fn bar(&self, pane: usize) -> Option<(&find::Find, find::Meta)> {
        let s = self.shown?;
        let bars = s.bars?;
        if pane == REQUEST {
            // MR: the size of the bytes shown (sent, or the client's).
            let size = match (&s.record.request_original, s.original) {
                (Some(o), true) => o.len(),
                _ => s.record.request.len(),
            };
            return Some((bars.get(false), find::Meta { size, time: None }));
        }
        let m = s.record.response.as_ref()?;
        if self.rendering() {
            return None;
        }
        let meta = find::Meta {
            size: m.len(),
            time: peek::response_took(&s.record.summary, true),
        };
        Some((bars.get(true), meta))
    }

    /// The editor of message pane `pane`.
    fn editor(&self, pane: usize) -> Option<&Editor> {
        let s = self.shown?;
        if pane == REQUEST {
            Some(s.request)
        } else {
            s.response
        }
    }
}

/// What the layout gives a frame: the parts' rects and the list's plan.
pub(crate) struct Laid<'a> {
    /// The parts.
    pub rects: &'a LensRects,
    /// The list's columns, folds and minimap.
    pub plan: &'a Plan,
    /// The list's body rows.
    pub rows: u16,
    /// Focus is drawn (no overlay holds it).
    pub show_focus: bool,
    /// The frame's width level (the lens's own is last frame's).
    pub level: crate::shell::levels::Level,
    /// The Traffic page stands on the left bar in this frame.
    pub page: bool,
}

/// Ids the draw looks nodes up by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ids {
    /// The layout's split, list region, divider and exchange.
    pub layout: traffic_layout::Ids,
    /// The table.
    pub table: NodeId,
    /// The request and response views.
    pub messages: [NodeId; 2],
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// The tree key of lens column `c`.
pub(crate) fn col_key(c: Col) -> &'static str {
    match c {
        Col::Bar => "bar",
        Col::Hist(h) => match h {
            HistoryColumn::Id => "id",
            HistoryColumn::Host => "host",
            HistoryColumn::Method => "method",
            HistoryColumn::Url => "path",
            HistoryColumn::Status => "status",
            HistoryColumn::Length => "size",
            HistoryColumn::Mime => "type",
            HistoryColumn::Title => "title",
            HistoryColumn::Tls => "tls",
            HistoryColumn::Time => "utc",
            HistoryColumn::Duration => "time",
            HistoryColumn::Tool => "tool",
            HistoryColumn::Comment => "comment",
        },
    }
}

/// A column's name in the tree (the heading; the size bar has none drawn).
fn col_label(c: Col) -> &'static str {
    match c {
        Col::Bar => "Size bar",
        other => lens_list::header(other),
    }
}

/// A target wrote this cell's text (it reaches the tree as untrusted).
fn target_cell(c: Col) -> bool {
    matches!(
        c,
        Col::Hist(
            HistoryColumn::Host
                | HistoryColumn::Method
                | HistoryColumn::Url
                | HistoryColumn::Title
                | HistoryColumn::Comment
        )
    )
}

/// Row `r`'s text in column `c` (unfitted; the layout fits it).
fn cell_text(c: Col, r: &HistorySummary, max_len: Option<u64>) -> String {
    match c {
        Col::Bar => {
            let steps = max_len.map_or(0, |max| lens_list::bar_steps(r.response_len, max));
            format!("{steps}/{}", lens_list::BAR_STEPS)
        }
        Col::Hist(h) => match h {
            HistoryColumn::Url => columns::clean(&r.url),
            HistoryColumn::Status => lens_list::status_text(r),
            HistoryColumn::Length => r.response_len.map(lens_list::size_text).unwrap_or_default(),
            HistoryColumn::Mime => r
                .mime
                .map(lens_list::type_label)
                .unwrap_or_default()
                .to_owned(),
            HistoryColumn::Duration => r
                .timings
                .total
                .map(lens_list::time_text)
                .unwrap_or_default(),
            other => columns::cell(other, r),
        },
    }
}

/// The base tone of column `c`.
fn col_tone(c: Col) -> Tone {
    match c {
        Col::Bar => Tone::Bar(0),
        Col::Hist(h) => match h {
            HistoryColumn::Url => Tone::Path,
            HistoryColumn::Status => Tone::Status(None),
            HistoryColumn::Method => Tone::Strong,
            HistoryColumn::Id
            | HistoryColumn::Mime
            | HistoryColumn::Duration
            | HistoryColumn::Time => Tone::Muted,
            _ => Tone::Text,
        },
    }
}

/// The table's columns: every candidate the list would draw, minus the
/// folded ones, in display order; with a plan, the ones it sheds are
/// `HIDDEN` (layout never removes meaning).
fn table_cols(src: &Src, plan: Option<&Plan>) -> Vec<(Col, bool)> {
    let cols = lens_list::unfolded(src.set, src.lens, src.hidden, src.table.facets());
    cols.into_iter()
        .map(|c| {
            let shown = plan.is_none_or(|p| p.cols.iter().any(|(d, _)| *d == c));
            (c, shown)
        })
        .collect()
}

/// What the empty list's button runs.
fn start_action() -> Action {
    Action::Browser(crate::action::BrowserCmd::Launch)
}

/// The list's table node and its resolve entries: the header row (sort on
/// each sortable heading), the window `first .. first + rows` of rows.
fn table_spec(
    src: &Src,
    cols: &[(Col, bool)],
    rows: u16,
    focused: bool,
    table_id: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let t = src.table;
    let header_id = table_id.child(&table::header_key());
    let sort = t.sort();
    let mut header = NodeSpec::new(table::header_key(), Role::Row, TreeText::hexe("Columns"));
    for (c, shown) in cols {
        let key = slot(col_key(*c));
        let mut h = NodeSpec::new(
            key.clone(),
            Role::ColumnHeader,
            TreeText::hexe(col_label(*c)),
        );
        if let Col::Hist(col) = c {
            if *col == sort.0 {
                h = h.value(TreeText::hexe(match sort.1 {
                    hexe_core::history::SortDir::Asc => table::SORT_ASC,
                    hexe_core::history::SortDir::Desc => table::SORT_DESC,
                }));
            }
            if sort_column(*col).is_some() {
                let action = Action::History(HistoryAction::SortBy(*col));
                resolve.push((
                    header_id.child(&key),
                    ActionName::new(action.id()),
                    action.clone(),
                ));
                h = h.action(
                    NodeAction::new(action.id(), action.title(), ActionKind::Primary)
                        .agent(AgentExposure::Read),
                );
            }
        }
        if !shown {
            h = h.state(NodeState::HIDDEN);
        }
        header = header.child(h);
    }
    let mut spec = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe(src.label))
        .context(ContextName::new(Context::List.name()))
        .child(header);
    if src.start {
        // Starts a program, so no agent is offered it.
        let action = start_action();
        let key = slot("open-browser");
        resolve.push((
            table_id.child(&key),
            ActionName::new(action.id()),
            action.clone(),
        ));
        spec = spec.child(
            NodeSpec::new(key, Role::Button, TreeText::hexe("Open HEXE's browser")).action(
                NodeAction::new(action.id(), action.title(), ActionKind::Primary),
            ),
        );
    }
    if let Some(m) = t.matched() {
        spec = spec.count(Count {
            total: m,
            first_shown: t.offset(),
        });
    }
    let max_len = t.facets().map(|f| f.max_response_len);
    let selected = t.selected();
    let mut row_focused = false;
    for k in 0..u64::from(rows) {
        let i = t.offset() + k;
        if t.matched().is_some_and(|m| i >= m) {
            break;
        }
        let Some(r) = t.row(i) else {
            // A placeholder only inside a known count: before the first
            // count there is no row to stand for.
            if t.matched().is_none() {
                break;
            }
            spec = spec.child(NodeSpec::new(
                NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
                Role::Row,
                TreeText::hexe("loading"),
            ));
            continue;
        };
        let mut row = NodeSpec::new(
            NodeKey::History(r.id),
            Role::Row,
            TreeText::hexe(r.id.to_string()),
        );
        let notes: Vec<String> = r
            .comment
            .iter()
            .map(|c| columns::note_line(c))
            .chain(r.tags.iter().map(|t| format!("#{}", columns::clean(t))))
            .collect();
        if !notes.is_empty() {
            row = row.description(TreeText::target(notes.join(" · ")));
        }
        if selected == Some(i) {
            row = row.state(NodeState::SELECTED);
            if focused {
                row = row.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        for (c, shown) in cols {
            let text = cell_text(*c, r, max_len);
            let value = if target_cell(*c) {
                TreeText::target(text)
            } else {
                TreeText::hexe(text)
            };
            let mut cell =
                NodeSpec::new(slot(col_key(*c)), Role::Cell, TreeText::hexe(col_label(*c)))
                    .value(value);
            if !shown {
                cell = cell.state(NodeState::HIDDEN);
            }
            row = row.child(cell);
        }
        spec = spec.child(row);
    }
    let mut state = NodeState::FOCUSABLE;
    if focused && !row_focused {
        state |= NodeState::FOCUSED;
    }
    spec = spec.state(state);
    if let Some(label) = src.typing {
        let mut input = NodeSpec::new(slot("field"), Role::TextInput, TreeText::hexe(label))
            .context(ContextName::new(Context::TextInput.name()))
            .state(NodeState::FOCUSABLE);
        if focused {
            input = input.state(NodeState::FOCUSED);
        }
        spec = spec.child(input);
    }
    spec
}

/// Longest message summary kept as a node value (cells).
const SUMMARY_CELLS: u16 = 120;

/// `POST /login HTTP/1.1 · 312 B`: a message's first line and size.
pub(crate) fn summary(msg: &hexe_core::http::HttpMessage) -> TreeText {
    let bytes = msg.as_bytes();
    let end = bytes
        .iter()
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or(bytes.len())
        .min(usize::from(SUMMARY_CELLS) * 4);
    let first = String::from_utf8_lossy(bytes.get(..end).unwrap_or_default());
    let line = columns::fit(&columns::clean(&first), SUMMARY_CELLS);
    TreeText::target(format!("{line} · {}", columns::bytes(bytes.len() as u64)))
}

/// The view switch of message pane `pane`: (label, action, on), every
/// item the pane offers (the layout fits them to the rule).
fn switch_items(src: &Src, pane: usize) -> Vec<(&'static str, Action, bool)> {
    let ed = src.editor(pane);
    let rendering = src.rendering();
    let pane_view = |response: bool, view: ViewCmd| {
        Action::Intercept(crate::action::InterceptCmd::PaneView { response, view })
    };
    if pane == REQUEST && ed.is_some() {
        return src
            .traffic
            .req_view
            .items()
            .into_iter()
            .map(|(label, action, on)| match action {
                // UA2 (EDITOR-03): each chip carries its own pane.
                Action::View(v) if src.pane_switch => (label, pane_view(false, v), on),
                // `raw` and `pretty` are the response's views too.
                Action::View(view @ (ViewCmd::Pretty | ViewCmd::Raw)) => (
                    label,
                    Action::MessageView {
                        response: false,
                        view,
                    },
                    on,
                ),
                other => (label, other, on),
            })
            .collect();
    }
    if pane != RESPONSE || (ed.is_none() && !src.render_on()) {
        return Vec::new();
    }
    let decoded_on = src.traffic.resp_decoded;
    let pretty = src.traffic.resp_view == MsgView::Pretty;
    if !src.pane_switch {
        // Logger: the bytes as received, or the decoded view of them.
        return vec![
            (
                "raw",
                Action::ResponseDecoded(false),
                !decoded_on && !pretty,
            ),
            (
                crate::tools::decoded::SWITCH,
                Action::ResponseDecoded(true),
                decoded_on,
            ),
            (
                peek::PRETTY,
                Action::MessageView {
                    response: true,
                    view: ViewCmd::Pretty,
                },
                pretty,
            ),
        ];
    }
    let hex = src.traffic.resp_view == MsgView::Hex;
    // E6: `decoded` is a view of the raw text; hex is the wire's.
    let decoded = decoded_on && !hex;
    let mut v = vec![
        (
            "raw",
            pane_view(true, ViewCmd::Raw),
            !rendering && !hex && !decoded && !pretty,
        ),
        (
            crate::tools::decoded::SWITCH,
            Action::ResponseDecoded(true),
            !rendering && decoded,
        ),
        (
            peek::PRETTY,
            pane_view(true, ViewCmd::Pretty),
            !rendering && pretty,
        ),
        ("hex", pane_view(true, ViewCmd::Hex), !rendering && hex),
    ];
    if src.render_on() {
        v.push((
            "render",
            Action::Render(crate::render_view::RenderCmd::ShowRender),
            rendering,
        ));
    }
    v
}

/// The read-only exposure of a view switch (§12): how a view shows what
/// it holds; the Render view runs a renderer, so it stays `Never`.
fn switch_exposure(a: &Action) -> AgentExposure {
    match a {
        Action::Render(_) => AgentExposure::Never,
        other => crate::shell::tree::exposure(other),
    }
}

/// Message pane `pane`'s node: a `Document` in the peek (read-only, never
/// focused), else a `RequestView` / `ResponseView` with its view switch
/// (`TabList` keyed `view`) and, over a request, the rewrite and
/// enrichment notes.
fn message_spec(
    src: &Src,
    pane: usize,
    peek_form: bool,
    focused: bool,
    id: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let (key, name) = if pane == REQUEST {
        ("request", "Request")
    } else {
        ("response", "Response")
    };
    let msg = src.shown.and_then(|s| {
        if pane == REQUEST {
            match (&s.record.request_original, s.original) {
                (Some(o), true) => Some(o),
                _ => Some(&s.record.request),
            }
        } else {
            s.record.response.as_ref()
        }
    });
    if peek_form {
        let mut doc = NodeSpec::new(slot(key), Role::Document, TreeText::hexe(name))
            .state(NodeState::READ_ONLY);
        if let Some(m) = msg {
            doc = doc.value(summary(m));
        }
        return doc;
    }
    let role = if pane == REQUEST {
        Role::RequestView { editable: false }
    } else {
        Role::ResponseView
    };
    let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
    let bar = src.bar(pane);
    // A field of the bottom bar has the keys: the bar's node is the focus.
    if focused && !bar.is_some_and(|(f, _)| f.typing()) {
        state |= NodeState::FOCUSED;
    }
    let mut spec = NodeSpec::new(slot(key), role, TreeText::hexe(name))
        .state(state)
        .context(ContextName::new(Context::Editor.name()));
    if let Some(m) = msg {
        spec = spec.value(summary(m));
    }
    let items = switch_items(src, pane);
    if !items.is_empty() {
        let list_id = id.child(&slot("view"));
        let mut list = NodeSpec::new(slot("view"), Role::TabList, TreeText::hexe("View"));
        for (label, action, on) in items {
            let tab_key = slot(label);
            // An item that names its pane is still the view's own action.
            let named = match action {
                Action::MessageView { view, .. } => Action::View(view),
                ref other => other.clone(),
            };
            resolve.push((
                list_id.child(&tab_key),
                ActionName::new(named.id()),
                action.clone(),
            ));
            let mut tab = NodeSpec::new(tab_key, Role::Tab, TreeText::hexe(label)).action(
                NodeAction::new(named.id(), named.title(), ActionKind::Primary)
                    .agent(switch_exposure(&action)),
            );
            if on {
                tab = tab.state(NodeState::SELECTED);
            }
            list = list.child(tab);
        }
        spec = spec.child(list);
    }
    if let Some((f, meta)) = bar {
        // The bottom bar (the message role's): find, the size and time.
        let response = pane == RESPONSE;
        for c in find::nodes(f, &meta, id, focused, response, false, resolve) {
            spec = spec.child(c);
        }
    }
    if pane == REQUEST && src.editor(REQUEST).is_some() {
        if let Some((rules, original)) = src.rewrite {
            let action = Action::Rules(crate::action::RulesCmd::ShowOriginal);
            let note_id = id.child(&slot("rewrite"));
            resolve.push((
                note_id.child(&slot("switch")),
                ActionName::new(action.id()),
                action.clone(),
            ));
            spec = spec.child(
                NodeSpec::new(
                    slot("rewrite"),
                    Role::Status,
                    TreeText::hexe("Rewritten by"),
                )
                .value(TreeText::hexe(columns::clean(rules)))
                .child(
                    NodeSpec::new(
                        slot("switch"),
                        Role::Button,
                        TreeText::hexe(if original {
                            "show sent"
                        } else {
                            "show original"
                        }),
                    )
                    .action(NodeAction::new(
                        action.id(),
                        action.title(),
                        ActionKind::Primary,
                    )),
                ),
            );
        }
        if let Some((_, line)) = &src.enrich {
            let action = Action::History(HistoryAction::Derived);
            let key = slot("derived");
            resolve.push((id.child(&key), ActionName::new(action.id()), action.clone()));
            let mut derived = NodeSpec::new(key, Role::Button, TreeText::hexe("Derived"))
                .value(TreeText::hexe(line.clone()))
                .action(
                    NodeAction::new(action.id(), action.title(), ActionKind::Primary)
                        .agent(crate::shell::tree::exposure(&action)),
                );
            if src.traffic.derived {
                derived = derived.state(NodeState::EXPANDED);
            }
            spec = spec.child(derived);
        }
    }
    spec
}

/// One frame's (or the dispatcher's) Traffic tree and its side tables.
pub(crate) struct Built {
    /// The window root with the lens under it.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// Ids the draw needs.
    pub ids: Ids,
}

/// Builds the Traffic tree. With `laid` (a frame) the layout's facts mark
/// what is not drawn `HIDDEN` and the window is the rows drawn; without
/// (the dispatcher, the tree captures) nothing is hidden by layout and the
/// window is the table's page.
pub(crate) fn build(src: &Src, laid: Option<&Laid>) -> Built {
    let show_focus = laid.is_none_or(|l| l.show_focus);
    let on = |pane: usize| show_focus && src.focus == pane;
    let none = LensRects::default();
    let rects = laid.map_or(&none, |l| l.rects);
    let mut lt = traffic_layout::build(
        src.traffic,
        laid.map(|l| l.rects),
        &traffic_layout::TreeCx {
            view: src.view,
            context: src.context,
            list_focused: on(LIST),
            exchange_focused: on(REQUEST) || on(RESPONSE),
            level: laid.map(|l| l.level),
            page: laid.is_some_and(|l| l.page),
        },
    );
    let table_id = lt.ids.list.child(&slot("table"));
    let cols = table_cols(src, laid.map(|l| l.plan));
    let rows = laid.map_or_else(
        || u16::try_from(src.table.page_rows().max(0)).unwrap_or(u16::MAX),
        |l| l.rows,
    );
    let table = table_spec(src, &cols, rows, on(LIST), table_id, &mut lt.resolve);
    let form = laid.map_or_else(
        || src.traffic.form(),
        |l| src.traffic.layout.form_beside(l.level, l.page),
    );
    let peek_form =
        !src.traffic.exchange && form == traffic_layout::Form::Peek && src.focus == LIST;
    let shown = src.traffic.exchange
        || form != traffic_layout::Form::Peek
        || src.traffic.peek.open
        || src.focus != LIST;
    let messages = [REQUEST, RESPONSE].map(|p| {
        lt.ids
            .exchange
            .child(&slot(if p == REQUEST { "request" } else { "response" }))
    });
    let mut kids = Vec::new();
    // P14: one message at a time, with the switch between them.
    let one = laid.map_or(src.traffic.one, |l| l.rects.one);
    if shown {
        if one {
            kids.push(pair::node(
                lt.ids.exchange,
                src.message == RESPONSE,
                &mut lt.resolve,
            ));
        }
        for (pane, id) in [REQUEST, RESPONSE].into_iter().zip(messages) {
            let mut m = message_spec(src, pane, peek_form, on(pane), id, &mut lt.resolve);
            let rect = if pane == REQUEST {
                rects.request
            } else {
                rects.response
            };
            let drawn = if peek_form {
                rects.peek.is_some()
            } else {
                rect.area() > 0
            };
            if (laid.is_some() && !drawn && !on(pane)) || (one && pane != src.message) {
                m = m.state(NodeState::HIDDEN);
            }
            kids.push(m);
        }
    }
    if shown && src.table.selected_id().is_some() {
        kids.push(words_spec(lt.ids.exchange, &mut lt.resolve));
    }
    traffic_layout::attach(&mut lt.spec, table, kids);
    Built {
        spec: lt.spec,
        resolve: lt.resolve,
        ids: Ids {
            layout: lt.ids,
            table: table_id,
            messages,
        },
    }
}

/// What can be done with the shown exchange, as its header's words say it
/// (§19): a toolbar of buttons. They send nothing (a send opens a
/// preloaded tab) but write to the project, so none is an agent's.
fn words_spec(exchange: NodeId, resolve: &mut Vec<(NodeId, ActionName, Action)>) -> NodeSpec {
    let key = slot("actions");
    let id = exchange.child(&key);
    let mut bar = NodeSpec::new(key, Role::Toolbar, TreeText::hexe("Actions"));
    const KEYS: [&str; 5] = ["→ Recast", "→ Ritual", "● mark", "note…", "tag…"];
    for (word, key) in peek::exchange_words(&[]).into_iter().zip(KEYS) {
        let key = slot(key);
        let name = word.action.id();
        resolve.push((id.child(&key), ActionName::new(name), word.action.clone()));
        bar = bar.child(
            NodeSpec::new(key, Role::Button, TreeText::hexe(word.action.title())).action(
                NodeAction::new(name, word.action.title(), ActionKind::Primary)
                    .agent(AgentExposure::Never),
            ),
        );
    }
    bar
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(src: &Src) -> crate::dispatch::LensTree {
    let built = build(src, None);
    crate::dispatch::LensTree::from_window(built.spec, built.resolve)
}

/// What a frame's list shows besides the tree (the tool's texts, filled
/// with live keys by the tool).
pub(crate) struct ListLook {
    /// Nothing recorded yet: the onboarding lines over the whole list.
    pub onboarding: Option<Vec<Filled>>,
    /// The body's lines instead of rows (loading, nothing matching).
    pub empty: Option<Vec<String>>,
    /// The filter note (E9) and the key that completes a field.
    pub filter_note: Option<(Note, Option<String>)>,
    /// The messages' empty lines when nothing is selected
    /// (`[request, response]`, with `{action}` marks).
    pub pane_empty: [&'static [&'static str]; 2],
}

/// One message pane's look.
pub(crate) struct MsgLook {
    /// The pane's rect (rule included).
    pub rect: Rect,
    /// Its node.
    pub id: NodeId,
    /// Title forms, widest first.
    pub titles: Vec<String>,
    /// The status code the title carries (painted in its colour).
    pub code: Option<u16>,
    /// The view switch as fitted to the rule.
    pub switch: Vec<(&'static str, Action, bool)>,
    /// The editor's caveat mark is on the rule.
    pub caveat: bool,
    /// The editor's status and length caveat (its status line).
    pub status: Option<(crate::editor::EditorStatus, Option<String>)>,
    /// The request in the brief view.
    pub brief: bool,
    /// The row's comment on the rule (the pair at the bottom).
    pub comment: Option<String>,
    /// The rewrite note's lead and button (with its key) and its action.
    pub rewrite: Option<(String, String)>,
    /// The enrichment's word on the rule (`2 derived`) and its line.
    pub enrich: Option<(String, String)>,
    /// The Render view draws the response.
    pub rendering: bool,
    /// The editor numbers its lines (its gutter takes the padding cell).
    pub numbered: bool,
    /// The lines with no exchange to show.
    pub empty: Vec<Filled>,
    /// The bottom bar: what it says, and whether the current match lies
    /// past what the editor shows.
    pub bar: Option<(find::Meta, bool)>,
}

/// One Traffic frame: the tree, its side tables and its layout.
pub(crate) struct Model<'a> {
    /// The tree.
    pub tree: Tree,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// Ids.
    pub ids: Ids,
    /// Paint payloads (the message editors).
    pub paint: Paint<'a>,
    /// The parts' rects.
    pub rects: LensRects,
    /// The tool's area, its body, and the tab.
    pub area: Rect,
    /// The body (under Proxy's context-line row).
    pub body: Rect,
    /// The tab.
    pub index: TabId,
    /// Onboarding lines over the whole list.
    pub onboarding: Option<Vec<Filled>>,
    /// The filter note and its row.
    pub filter_note: Option<(Note, Option<String>, Rect)>,
    /// The table's rect and look.
    pub table: Option<(Rect, table::Look)>,
    /// The message panes.
    pub messages: Vec<MsgLook>,
    /// The peek's subject and empty lines.
    pub peek: Option<(Rect, Option<peek::Subject<'a>>, Vec<String>)>,
    /// The tool's peek and fold state.
    pub traffic: &'a TrafficLens,
    /// The Render view (Proxy).
    pub render: Option<&'a RenderPane>,
    /// Proxy's switches carry their pane.
    pub pane_switch: bool,
    /// The tool's keymap context.
    pub context: Context,
}

/// The table's look for the rows of the window, laid out as `plan`.
fn table_look(src: &Src, plan: &Plan, rows: u16, ids: &Ids, theme: &Theme) -> table::Look {
    let t = src.table;
    let max_len = t.facets().map(|f| f.max_response_len);
    let columns = plan
        .cols
        .iter()
        .map(|(c, w)| ColumnLook {
            width: *w,
            align: if right(*c) { Align::Right } else { Align::Left },
            heading: matches!(c, Col::Bar).then_some(""),
            tone: col_tone(*c),
        })
        .collect();
    let mut look = table::Look {
        lead: lens_list::MARKER,
        columns,
        edges: plan
            .cols
            .iter()
            .enumerate()
            .filter_map(|(i, (c, _))| match c {
                Col::Hist(h) => lens_list::boundary_of(*h).map(|b| (i, b)),
                Col::Bar => None,
            })
            .collect(),
        owner: Some((src.index, LIST)),
        anchors: true,
        ..table::Look::default()
    };
    for k in 0..u64::from(rows) {
        let i = t.offset() + k;
        if t.matched().is_some_and(|m| i >= m) {
            break;
        }
        let Some(r) = t.row(i) else { continue };
        let row_id = ids.table.child(&NodeKey::History(r.id));
        let mark = match (r.highlight, r.comment.is_some()) {
            (Some(h), _) => Some(("●", theme.highlight(h))),
            (None, true) => Some(("*", theme.text_muted)),
            // TAGS: the tag itself stands in the path's spare cells.
            (None, false) if !r.tags.is_empty() => Some(("#", theme.text_muted)),
            // MR: a match-and-replace rule changed the request.
            (None, false) if r.rewritten_by.is_some() => Some(("⇄", theme.warn)),
            (None, false) => None,
        };
        if let Some(m) = mark {
            look.marks.insert(row_id, m);
        }
        for (c, w) in &plan.cols {
            let cell = row_id.child(&slot(col_key(*c)));
            match c {
                Col::Bar => {
                    let steps = max_len.map_or(0, |max| lens_list::bar_steps(r.response_len, max));
                    look.tones.insert(cell, Tone::Bar(steps));
                }
                Col::Hist(HistoryColumn::Status) => {
                    let fg = crate::tools::proxy::render::status_style(r.status, theme).fg;
                    look.tones.insert(cell, Tone::Status(fg));
                }
                Col::Hist(HistoryColumn::Url) if !r.tags.is_empty() => {
                    look.tails.insert(cell, r.tags.clone());
                }
                Col::Hist(HistoryColumn::Host) => {
                    look.texts.insert(cell, columns::host_fitted(r, *w));
                }
                _ => {}
            }
        }
    }
    look.scroll = if plan.minimap {
        match t.matched() {
            Some(m) => table::Scroll::Minimap(lens_list::minimap_cells(
                m,
                t.offset(),
                rows,
                t.facets(),
                theme,
            )),
            None => table::Scroll::None,
        }
    } else {
        table::Scroll::Bar
    };
    look
}

/// Right-aligned columns (numbers).
fn right(c: Col) -> bool {
    matches!(
        c,
        Col::Hist(
            HistoryColumn::Id
                | HistoryColumn::Status
                | HistoryColumn::Length
                | HistoryColumn::Duration
        )
    )
}

/// True if the row's response is only the part that was kept: what arrived
/// before the exchange failed, or the start of one too large to hold, which
/// the client got whole (PROXY-1).
fn cut_short(s: &hexe_core::history::HistorySummary) -> bool {
    s.response_truncated
}

/// Message pane `pane`'s look in `rect`.
fn message_look<'a>(
    src: &Src<'a>,
    pane: usize,
    rect: Rect,
    id: NodeId,
    focused: bool,
    one: bool,
    cx: &RenderCx,
) -> MsgLook {
    let theme = cx.theme;
    let shown = src.shown;
    let editor = if src.rendering() && pane == RESPONSE {
        None
    } else {
        shown.and_then(|s| {
            if pane == REQUEST {
                Some(s.request)
            } else {
                s.response
            }
        })
    };
    let rendering = pane == RESPONSE && src.rendering();
    let brief = pane == REQUEST && src.traffic.req_view == MsgView::Brief;
    let status = editor.zip(shown).map(|(ed, s)| {
        let full = if pane == REQUEST {
            Some(s.record.request.len())
        } else {
            s.record.response.as_ref().map(|m| m.len())
        };
        (
            ed.status(),
            full.and_then(|n| crate::tools::proxy::render::truncation_caveat(ed, n)),
        )
    });
    let caveat = !brief
        && status
            .as_ref()
            .is_some_and(|(st, c)| border::has_caveat(st, c.as_slice()));
    let rewrite = (pane == REQUEST).then_some(src.rewrite).flatten();
    let name = match (pane == REQUEST, rewrite) {
        (true, Some((_, true))) => "Request · as the client sent it",
        (true, Some((_, false))) => "Request · as sent",
        // QA-PX-4: HEXE repeated it by itself; the row says so.
        (true, None) if shown.is_some_and(|s| s.record.summary.wire.resent) => {
            "Request · sent twice"
        }
        (true, None) => "Request",
        (false, _) => "Response",
    };
    let mut name = name.to_owned();
    if let Some(s) = shown.map(|s| &s.record.summary).filter(|_| pane != REQUEST) {
        // QA-PX-5, PROXY-1: only a part of the response was kept.
        if cut_short(s) {
            name.push_str(" · incomplete");
        }
        // QA-PX-11: accepted, because verification is off, but said.
        if let Some(why) = &s.wire.cert_error {
            name.push_str(" · ");
            name.push_str(why);
        }
    }
    // The upstream proxy it went through (never its user name).
    if let Some(via) = shown
        .filter(|_| pane == REQUEST)
        .and_then(|s| s.record.summary.wire.via.as_deref())
    {
        name.push_str(" · via ");
        name.push_str(&crate::ui::escape::escaped_text(via));
    }
    // P-DE-8: the pretty view is marked on the rule, before anything else.
    let name = peek::pretty_name(&name, editor);
    let name = name.as_str();
    // P14: where one is shown at a time both names lead the title.
    let both = one.then(|| pair::title(name));
    let name = both.as_deref().unwrap_or(name);
    let resp_editor = shown.and_then(|s| s.response);
    // L18: the status only while line 1 is off screen.
    let status_part = shown
        .filter(|s| pane == RESPONSE && s.record.response.is_some())
        .filter(|_| rendering || resp_editor.is_some_and(|e| !e.at_top()))
        .and_then(|s| peek::status_of(&s.record.summary, resp_editor));
    let code = status_part.as_ref().map(|(c, _)| *c);
    let titles: Vec<String> = match shown {
        Some(s) if pane == REQUEST => {
            // MR: the size of the bytes shown (sent, or the client's).
            let size = match (&s.record.request_original, s.original) {
                (Some(o), true) => o.len(),
                _ => s.record.request.len(),
            };
            // The bottom bar says the size (F5: one owner).
            let size = src.bar(pane).is_none().then_some(size as u64);
            peek::rule_titles(name, None, size, None)
        }
        Some(s) => match s.record.response.as_ref() {
            Some(m) => {
                // E6: while the viewer shows decoded bytes the rule says so.
                let label = src.decoded.label(Some(m)).filter(|_| !rendering);
                crate::tools::decoded::names(
                    name,
                    label,
                    theme.glyphs == crate::shell::glyphs::Glyphs::Plain,
                )
                .iter()
                .flat_map(|n| {
                    // The bottom bar says the size and time (F5: one
                    // owner); the Render view has no bar.
                    let barred = src.bar(pane).is_some();
                    peek::rule_titles(
                        n,
                        status_part.clone(),
                        (!barred).then_some(m.len() as u64),
                        peek::response_took(&s.record.summary, true).filter(|_| !barred),
                    )
                })
                .collect()
            }
            None => vec![name.to_owned()],
        },
        None => vec![name.to_owned()],
    };
    // QA-2751: a message shown cut says so on its rule, outlasting the meta.
    let cut = editor.and_then(crate::tools::proxy::render::truncation_note);
    let titles = match cut {
        Some(note) => titles
            .iter()
            .map(|t| format!("{t} · {note}"))
            .chain(titles.iter().cloned())
            .collect(),
        None => titles,
    };
    let enrich = (pane == REQUEST && editor.is_some())
        .then(|| src.enrich.clone())
        .flatten()
        .map(|(n, line)| (format!("{n} derived"), line));
    // One word on the rule where it has the room; a click shows the line.
    let titles = match &enrich {
        Some((word, _)) => titles
            .iter()
            .map(|t| format!("{t} · {word}"))
            .chain(titles.iter().map(|t| format!("{t} · {DERIVED}")))
            .chain(titles.iter().cloned())
            .collect(),
        None => titles,
    };
    // E6: `decoded` where the rule has the room, the label first.
    let switch = crate::tools::decoded::fit_switch(
        switch_items(src, pane),
        &titles,
        editor.is_some_and(Editor::pretty_shown)
            || (pane == RESPONSE && src.traffic.resp_decoded && !rendering),
        |sw| peek::title_room(sw, focused, caveat, rect, theme),
    );
    // QA-1623, U5: the comment is on the exchange header; E3: the pair at
    // the bottom has none, so its request rule carries it.
    let comment = shown
        .filter(|_| pane == REQUEST && src.traffic.pair_shown())
        .and_then(|s| s.record.summary.comment.as_deref())
        .map(columns::note_line);
    let chain = [Context::Editor, src.context];
    let rewrite = rewrite
        .filter(|_| editor.is_some())
        .map(|(rules, original)| {
            let action = Action::Rules(crate::action::RulesCmd::ShowOriginal);
            let key = cx
                .labels
                .compact_preferring(&action, &chain, None)
                .map(|k| format!("{k} "))
                .unwrap_or_default();
            let button = if original {
                format!("[ {key}show sent ]")
            } else {
                format!("[ {key}show original ]")
            };
            (crate::ui::escape::escaped_text(rules), button)
        });
    let empty: Vec<Filled> = match (src.table.selected_id(), shown) {
        (Some(_), Some(s)) => vec![
            crate::tools::proxy::Proxy::outcome_line(s.record).into(),
            crate::tools::proxy::Proxy::recorded_line(s.record).into(),
        ],
        (Some(id), None) if src.load_error.is_some_and(|(e, _)| e == id) => vec![
            format!("Cannot show {id}").into(),
            columns::clean(src.load_error.map_or("", |(_, e)| e)).into(),
        ],
        (Some(id), None) => vec![format!("Loading {id}…").into()],
        (None, _) => Vec::new(),
    };
    let numbered = !brief && src.editor(pane).is_some_and(|e| e.options().line_numbers);
    MsgLook {
        bar: None,
        numbered,
        rect,
        id,
        titles,
        code,
        switch,
        caveat,
        status: editor.and(status),
        brief,
        comment,
        rewrite,
        enrich,
        rendering,
        empty,
    }
}

/// The frame model of a Traffic tool: `src` in `area` (its `body` under
/// the context line's row), laid out as `rects`.
#[allow(clippy::too_many_arguments)] // one model per frame, all inputs
pub(crate) fn model<'a>(
    src: &'a Src<'a>,
    list: ListLook,
    area: Rect,
    body: Rect,
    rects: LensRects,
    cx: &RenderCx,
) -> Model<'a> {
    let theme = cx.theme;
    // The list's own layout: notes take rows, the table the rest.
    let mut inner = rects.list;
    let onboarding = list.onboarding.filter(|_| inner.area() > 0);
    let mut filter_note = None;
    if onboarding.is_none() {
        if let Some((note, key)) = list.filter_note {
            if inner.height >= 2 && inner.width >= 4 {
                filter_note = Some((note, key, Rect { height: 1, ..inner }));
                inner = Rect {
                    y: inner.y + 1,
                    height: inner.height - 1,
                    ..inner
                };
            }
        }
    }
    let rows = inner.height.saturating_sub(1);
    let p = lens_list::plan(
        src.set,
        src.lens,
        src.hidden,
        src.table,
        inner.width,
        rows,
        cx.side_page,
        theme,
    );
    let laid = Laid {
        rects: &rects,
        plan: &p,
        rows,
        show_focus: cx.show_focus,
        level: cx.level,
        page: cx.side_page,
    };
    let built = build(src, Some(&laid));
    let mut look = table_look(src, &p, rows, &built.ids, theme);
    look.empty = list.empty;
    let table = (onboarding.is_none() && inner.area() > 0).then_some((inner, look));
    let on = |pane: usize| cx.show_focus && src.focus == pane;
    let mut paint = Paint::new();
    let mut messages = Vec::new();
    let pairs = [(REQUEST, rects.request), (RESPONSE, rects.response)];
    for ((pane, rect), id) in pairs.into_iter().zip(built.ids.messages) {
        if rect.area() == 0 {
            continue;
        }
        let mut m = message_look(src, pane, rect, id, on(pane), rects.one, cx);
        if m.empty.is_empty() {
            let chain = [Context::Editor, src.context];
            m.empty = list.pane_empty[pane - REQUEST]
                .iter()
                .map(|l| crate::tools::fill_marked(l, &chain, &cx.labels, &cx.values))
                .collect();
        }
        if let Some(ed) = src.editor(pane).filter(|_| !m.rendering) {
            paint.put(id, PaintItem::Editor(ed));
            if let Some((f, meta)) = src.bar(pane) {
                paint.put(id.child(&find::bar_key()), PaintItem::Find(f));
                m.bar = Some((meta, f.past_view(ed)));
            }
        }
        messages.push(m);
    }
    let peek = rects.peek.map(|r| {
        let subject = src.peeked.map(|s| peek::Subject {
            summary: &s.record.summary,
            request: s.request,
            response: s.response,
            now: cx.now,
        });
        let selected = src.table.selected_id();
        let empty: Vec<String> = match selected {
            None => vec!["No request selected".to_owned()],
            Some(id) if src.load_error.is_some_and(|(e, _)| e == id) => vec![
                format!("Cannot show {id}"),
                columns::clean(src.load_error.map_or("", |(_, e)| e)),
            ],
            Some(id) => vec![format!("Loading {id}…")],
        };
        (r, subject, empty)
    });
    Model {
        tree: TreeBuilder::new().build(built.spec),
        resolve: built.resolve,
        ids: built.ids,
        paint,
        rects,
        area,
        body,
        index: src.index,
        onboarding,
        filter_note,
        table,
        messages,
        peek,
        traffic: src.traffic,
        render: src.render,
        pane_switch: src.pane_switch,
        context: src.context,
    }
}

/// The body slot of the layout notes (both tools).
const SLOT_ROWS: usize = 0;
/// The history view's body.
const SLOT_BODY: usize = 31;
/// The exchange beside or under the list.
const SLOT_PREVIEW: usize = 32;
/// Noted while one message is shown at a time (P14).
pub(crate) const SLOT_ONE: usize = 33;
/// The first of the notes that give each sizable column's drawn width (by
/// its place in `HistoryColumn::ALL`).
pub(crate) const SLOT_COLUMN: usize = 40;

/// Draws a Traffic frame from its model alone.
pub(crate) fn draw(m: &Model, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let r = &m.rects;
    let index = m.index;
    hits.note(index, SLOT_BODY, LayoutNote::Area(m.body));
    if r.one {
        hits.note(index, SLOT_ONE, LayoutNote::Area(m.body));
    }
    for (pane, rect) in [(LIST, r.list), (REQUEST, r.request), (RESPONSE, r.response)] {
        if rect.area() > 0 {
            hits.push(rect, HitTarget::Pane { tool: index, pane });
        }
    }
    let gutters = peek::lens_gutters(r, m.area);
    crate::tools::note_gutters(hits, index, m.area, &gutters);
    peek::note_columns(hits, index, r, m.area, m.traffic.exchange);
    traffic_layout::place(hits, &m.ids.layout, r, &gutters);
    if r.list.area() > 0 {
        draw_list(m, frame, hits, theme);
    }
    let actions = Actions(&m.resolve);
    let messages = |frame: &mut Frame, hits: &mut HitMap| {
        for msg in &m.messages {
            draw_message(m, msg, &actions, frame, hits, cx);
        }
    };
    if let Some(lower) = r.below.filter(|_| !m.traffic.exchange) {
        // E3: the pair under the list, request │ response (stacked when
        // narrow), focusable like the exchange column.
        hits.note(index, SLOT_PREVIEW, LayoutNote::Area(lower));
        messages(frame, hits);
        if !r.one {
            crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, theme);
        }
        return;
    }
    if m.traffic.exchange {
        messages(frame, hits);
        if !r.one {
            crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, theme);
        }
        return;
    }
    if let Some(col) = r.column {
        // U5: the exchange column, request above response (L4); its `│`
        // runs from the context line's row down (L2).
        hits.note(index, SLOT_PREVIEW, LayoutNote::Area(col));
        messages(frame, hits);
        let full = Rect {
            y: m.area.y,
            height: m.body.bottom().saturating_sub(m.area.y),
            ..r.list
        };
        let right = Rect {
            y: m.area.y,
            height: full.height,
            ..col
        };
        crate::shell::draw_separator(frame.buffer_mut(), full, right, theme);
        return;
    }
    if let Some((rect, subject, empty)) = &m.peek {
        // The peek: its own widget over the two read-only documents.
        let drawn = peek::render(
            &m.traffic.peek,
            *subject,
            empty,
            &m.traffic.fold,
            index,
            *rect,
            frame,
            hits,
            theme,
        );
        if let Some(v) = drawn.request {
            hits.note(index, REQUEST, LayoutNote::Editor(v));
        }
        if let Some(v) = drawn.response {
            hits.note(index, RESPONSE, LayoutNote::Editor(v));
        }
    }
}

/// The empty list's button, where its line was drawn (it is there only
/// while the proxy runs and the pane is wide enough for it).
fn draw_start(rect: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let text = crate::tools::proxy::START_BUTTON;
    let w = crate::ui::width(text);
    if rect.width < w {
        return;
    }
    // Centred, as the paragraph puts it: each half is rounded on its own.
    let x = rect.x + (rect.width / 2).saturating_sub(w / 2);
    let buf = frame.buffer_mut();
    let area = rect.intersection(buf.area);
    for y in area.y..area.bottom() {
        let row: String = (x..x.saturating_add(w))
            .filter_map(|x| buf.cell((x, y)).map(|c| c.symbol()))
            .collect();
        if row == text {
            let at = Rect::new(x, y, w, 1);
            buf.set_style(
                at,
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            );
            hits.push(at, HitTarget::Button(Box::new(start_action())));
            return;
        }
    }
}

/// Draws the list region: the onboarding lines, or the notes and the
/// table (through the `Table` role).
fn draw_list(m: &Model, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let rect = m.rects.list;
    // Lens (U2, shell.md L7): the list has no rule; the context line is its
    // header, its focus cue the selected row (L6).
    frame.render_widget(ratatui::widgets::Block::default().style(theme.base()), rect);
    if let Some(lines) = &m.onboarding {
        crate::tools::proxy::render::empty_state(lines, rect, frame, theme);
        draw_start(rect, frame, hits, theme);
        return;
    }
    if let Some((note, key, row)) = &m.filter_note {
        crate::tools::proxy::filter_note::draw(
            note,
            Rect {
                height: rect.bottom().saturating_sub(row.y),
                ..*row
            },
            frame,
            hits,
            theme,
            key.as_deref(),
        );
    }
    let Some((rect, look)) = &m.table else { return };
    let Some(node) = m.tree.get(m.ids.table) else {
        return;
    };
    if let Some(body) = table::draw(
        &m.tree,
        node,
        look,
        &Actions(&m.resolve),
        *rect,
        frame,
        hits,
        theme,
    ) {
        hits.note(m.index, SLOT_ROWS, LayoutNote::Area(body));
        for (i, boundary) in &look.edges {
            if let Some(c) = look.columns.get(*i) {
                let slot = SLOT_COLUMN + (boundary - crate::tools::COLUMN_BOUNDARY);
                hits.note(m.index, slot, LayoutNote::Area(Rect::new(0, 0, c.width, 1)));
            }
        }
    }
}

/// The view switch of `node` as its rule draws it, in `fitted`'s order
/// and labels (the layout's fit) with each tab's action from the tree.
fn tree_switch(
    tree: &Tree,
    node: &Node,
    actions: &Actions<'_>,
    fitted: &[(&'static str, Action, bool)],
) -> Vec<(&'static str, Action, bool)> {
    let drawn = crate::ui::roles::rule::switch(tree, node, actions);
    fitted
        .iter()
        .filter_map(|(label, _, _)| {
            drawn
                .iter()
                .find(|(l, _, _)| l == label)
                .map(|(_, a, on)| (*label, a.clone(), *on))
        })
        .collect()
}

/// The enrichment's word on a rule with no room for its number.
const DERIVED: &str = "derived";

/// Where `word` (ASCII, HEXE's own) stands on the rule of `rect`, if the
/// title form that carries it was drawn.
fn on_rule(word: &str, rect: Rect, buf: &ratatui::buffer::Buffer) -> Option<Rect> {
    let want: Vec<String> = word.chars().map(String::from).collect();
    let n = u16::try_from(want.len()).ok()?;
    let last = rect.right().checked_sub(n)?;
    (rect.x..=last)
        .find(|x| {
            (*x..).zip(&want).all(|(x, c)| {
                buf.cell((x, rect.y))
                    .is_some_and(|cell| cell.symbol() == c.as_str())
            })
        })
        .map(|x| Rect::new(x, rect.y, n, 1))
}

/// Draws one message pane from its node and look.
fn draw_message(
    m: &Model,
    msg: &MsgLook,
    actions: &Actions<'_>,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let Some(node) = m.tree.get(msg.id) else {
        return;
    };
    let pane = if node.role == Role::ResponseView {
        RESPONSE
    } else {
        REQUEST
    };
    let rect = msg.rect;
    let focused = node.state.contains(NodeState::FOCUSED);
    // Q6: the tutorial's `region:request` / `region:response` anchors.
    hits.name(
        rect,
        if pane == REQUEST {
            crate::tutorial::anchor::Region::Request
        } else {
            crate::tutorial::anchor::Region::Response
        },
    );
    let switch = tree_switch(&m.tree, node, actions, &msg.switch);
    let inner = crate::ui::roles::rule::draw_noted(
        node,
        &msg.titles,
        &switch,
        msg.caveat,
        msg.comment.as_deref(),
        rect,
        frame,
        hits,
        theme,
    );
    if m.rects.one {
        let list = m.ids.layout.exchange.child(&pair::key());
        pair::draw(&m.tree, list, actions, focused, rect, frame, hits, theme);
    }
    peek::paint_status(msg.code, rect, frame.buffer_mut(), theme);
    let editor = crate::ui::roles::message::editor(node, &m.paint);
    // L5: content starts one cell in; numbered lines (U5) put their gutter
    // in that cell budget instead (mock 5: `  1 POST …` from the edge).
    let pad = u16::from(!msg.numbered);
    let mut content = Rect {
        x: inner.x.saturating_add(pad),
        width: inner.width.saturating_sub(pad),
        ..inner
    };
    // MR: one line above the request naming the rules that changed it and
    // the switch to the other bytes (a click flips it).
    if let (Some((rules, button)), true) = (&msg.rewrite, content.height > 2) {
        let row = Rect {
            height: 1,
            ..content
        };
        let room = row.width.saturating_sub(crate::ui::width(button));
        // The long form where it fits, else the rule ids alone.
        let long = format!("⇄ rewritten by {rules} ");
        let lead = if crate::ui::width(&long) <= room {
            long
        } else {
            format!("⇄ {rules} ")
        };
        let lead = columns::fit(&lead, room);
        let lead_w = crate::ui::width(&lead);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(lead, ratatui::style::Style::default().fg(theme.warn)),
                Span::styled(button.clone(), theme.button(false, false)),
            ])),
            row,
        );
        let note = msg.id.child(&slot("rewrite"));
        if let Some(b) = m.tree.get(note.child(&slot("switch"))) {
            let spot = Rect {
                x: row.x.saturating_add(lead_w),
                width: crate::ui::width(button).min(row.width.saturating_sub(lead_w)),
                ..row
            };
            hits.place(row, note, Part::Body);
            hits.place_node(
                spot,
                b.id,
                Part::Body,
                crate::dispatch::gesture(b, *actions, false),
            );
        }
        content = Rect {
            y: content.y.saturating_add(1),
            height: content.height.saturating_sub(1),
            ..content
        };
    }
    // The enrichment's word on the rule: a press shows or hides its line.
    let derived = msg.id.child(&slot("derived"));
    if let (Some((word, _)), Some(n)) = (&msg.enrich, m.tree.get(derived)) {
        let buf = frame.buffer_mut();
        if let Some(spot) = on_rule(word, rect, buf).or_else(|| on_rule(DERIVED, rect, buf)) {
            hits.place_node(
                spot,
                derived,
                Part::Body,
                crate::dispatch::gesture(n, *actions, false),
            );
        }
    }
    // QA-2748 (QA-1246): one muted `derived ·` line above the request,
    // while it is asked for.
    if let (Some((_, line)), true) = (&msg.enrich, m.traffic.derived && content.height > 2) {
        let row = Rect {
            height: 1,
            ..content
        };
        frame.render_widget(
            Paragraph::new(Span::styled(columns::fit(line, row.width), theme.muted())),
            row,
        );
        hits.place(row, derived, Part::Body);
        content = Rect {
            y: content.y.saturating_add(1),
            height: content.height.saturating_sub(1),
            ..content
        };
    }
    if msg.rendering {
        if let Some(render) = m.render {
            let chain = [Context::Editor, m.context];
            crate::render_view::draw::body(
                render,
                content,
                &chain,
                frame,
                hits,
                cx,
                (m.index, pane),
            );
            crate::render_view::draw::selection_status(render, hits);
        }
        return;
    }
    if let (Some(ed), Some((status, caveat))) = (editor, &msg.status) {
        if msg.brief {
            let d = crate::tools::brief::draw(
                ed,
                &m.traffic.fold,
                m.traffic.req_scroll,
                content,
                frame.buffer_mut(),
                theme,
            );
            if let Some(r) = d.fold {
                let raw = if m.pane_switch {
                    Action::Intercept(crate::action::InterceptCmd::PaneView {
                        response: false,
                        view: ViewCmd::Raw,
                    })
                } else {
                    Action::View(ViewCmd::Raw)
                };
                hits.push(r, HitTarget::Button(Box::new(raw)));
            }
            return;
        }
        // The bottom bar takes the content's last row.
        let content = match (m.paint.get(node.id.child(&find::bar_key())), msg.bar) {
            (Some(PaintItem::Find(f)), Some((meta, past_view))) => {
                let look = find::Look {
                    meta,
                    editable: false,
                    side: (pane == RESPONSE).into(),
                    focused: crate::ui::roles::message::bar_focused(&m.tree, node),
                    past_view,
                };
                find::draw(f, node.id, &look, content, frame, hits, theme)
            }
            _ => content,
        };
        if let Some(view) =
            crate::ui::roles::message::draw(node, content, &m.paint, frame.buffer_mut(), theme)
        {
            if focused {
                if let Some(pos) = view.cursor {
                    frame.set_cursor_position(pos);
                }
            }
            hits.note(m.index, pane, LayoutNote::Editor(view));
        }
        border::editor_status(
            status,
            caveat.clone(),
            focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
        return;
    }
    crate::tools::proxy::render::empty_state(&msg.empty, inner, frame, theme);
}

#[cfg(test)]
#[path = "traffic_view_tests.rs"]
mod tests;
