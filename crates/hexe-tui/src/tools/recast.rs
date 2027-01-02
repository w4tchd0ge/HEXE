//! Recast (D1–D5, E4 UI): tabs of editable requests sent through the
//! engine, each with its own send history.
//!
//! # State
//!
//! The authoritative model is a core [`RecastSet`] (serialisable; saved
//! in the project, see below). Next to it, every tab has a [`TabUi`]: a C3
//! request [`Editor`] (editable, chain `[Editor, Recast]`), a read-only
//! response viewer, whether it has unsent edits, and the history entry an
//! edit forked from. Every edit is written back to the set at once
//! (`RecastTab::set_request`; cloning an `HttpMessage` shares its bytes),
//! so the set is always what would be sent or saved.
//!
//! # Layout
//!
//! ```text
//! tab strip   │ 1 GET /  │ 2 POST /login ↻ │ +            (clickable)
//! target bar  Target  https://a.test:443           ^L edit (click edits)
//! panes       Request · 3/7  │  Response   200 OK · 1,234 B · 87 ms
//!             ┗━ Ln 1, Col 1 · 0/124 B ━ JSON ┛            (EditorStatus)
//! ```
//!
//! Request and Response sit side by side from 80 columns and stack below
//! (shell spec section 1). Both editors wrap by default and draw their
//! status in the pane's bottom border. With no tab, the panes show the
//! shell spec's empty state and a paste (or typing) into the request pane
//! opens a tab.
//!
//! # Tabs (docs/ux/recast.md section 6)
//!
//! `Ctrl+N` opens a tab, `Ctrl+W` (`Alt+W`) closes it, `F2` renames it and
//! `Ctrl+L` edits its target. Closing keeps the last [`CLOSED_KEPT`] tabs
//! (request, target, history, name) so `Alt+Shift+T` can reopen them; a
//! tab with unsent edits asks first, with Cancel selected. On the strip a
//! click selects, a double click renames and a middle click closes. Tabs
//! whose titles would otherwise be identical show a short query hint.
//!
//! # Sending
//!
//! `Ctrl+Space` / `F5` calls [`RecastEngine::send`] (from
//! `cx.engine().recast()`): it marks the tab in flight and runs on tokio.
//! Progress returns as [`EngineNotice::Recast`] through W1's bounded
//! channel and is applied with [`RecastSet::apply`]; the engine records
//! every hop in the history store. Esc, `Cancel sending` or a click on the
//! `↻` cancels; the tab reads `Cancelling…` until the engine confirms.
//! Nothing is ever sent implicitly (rule 9): Send to Recast only opens a
//! preloaded tab and says where it is. A failed send explains itself in
//! the Response pane; it is toasted only when that tab is not the one
//! shown.
//!
//! # Dialogs and the clipboard
//!
//! Closing a tab with unsent edits asks first through the app's
//! confirmation dialog ([`AppRequest::Confirm`], answered in
//! [`Modal::on_dialog`](crate::tools::Modal::on_dialog)). Copy as curl, Copy URL and Copy as HTTP
//! request go to the app's clipboard ([`AppRequest::Copy`], E2). Renaming and `Paste as new Recast
//! tab` are small Recast-drawn modals (the shell has no input dialog
//! yet); they trap every action except Quit and the palette, and clear the
//! status-bar hints like the app's dialogs ([`Modal::modal_open`](crate::tools::Modal::modal_open)).
//!
//! # Session templates (L7)
//!
//! [`Action::SendUrlToRecast`] (a discovered URL, the example request)
//! asks the engine for a request built by `hexe_core::recast::template`
//! and opens it in a new tab with a muted notice row under the target
//! bar (`Template: #12 GET /account · proxy 12:03 · Cookie carried ·
//! Alt+T change`). `Alt+T` (or a click on the row) asks the engine for
//! the origin's current candidates and opens a picker of them plus
//! `Plain GET (no session)`; a pick rebuilds the request as one undoable
//! edit. See [`template`].
//!
//! # Persistence (V0)
//!
//! The tabs live in the project's `recast.json`. When the engine
//! attaches, the tabs it loaded replace the empty set (tabs opened while it
//! was starting are kept after them). Changes arm a debounce
//! ([`SAVE_DEBOUNCE`], first change wins, so typing saves about once a
//! second rather than never); when it fires and the tabs differ from the
//! last snapshot handed over ([`Print`], a cheap comparison of ids, names,
//! targets, options and shared message buffers), a snapshot goes to
//! [`EngineHandle::save_recast`](crate::engine::EngineHandle::save_recast),
//! which encodes and writes it off the UI thread. On exit
//! ([`crate::tools::Lifecycle::on_quit`]) the current tabs are handed over
//! regardless; the engine skips the write when the bytes are unchanged.
//!
//! # Rendering and editor geometry
//!
//! Rendering is a pure function of state. The editors' geometry (for mouse
//! mapping and paging) is recorded as [`LayoutNote::Editor`]s in the hit
//! map and handed back after the frame through [`ToolView::on_layout`].
//! Typing in a large body leaves an editor's highlighting approximate until
//! typing pauses; [`crate::tools::Lifecycle::deadline`] asks the app's
//! redraw-on-demand timer for [`crate::tools::Lifecycle::on_tick`] (and so
//! `Editor::tick`) only while that is pending.

pub(crate) mod bar;
pub(crate) mod group;
pub(crate) mod group_actions;
pub(crate) mod input;
pub(crate) mod layout;
pub(crate) mod list_actions;
#[cfg(test)]
mod list_tests;
mod method;
pub(crate) mod model;
#[cfg(test)]
mod points_tests;
#[cfg(test)]
mod recorded_tests;
pub(crate) mod render;
mod settings;
pub(crate) mod tabs;
pub(crate) mod template;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod tree;
pub(crate) mod vars;

use crate::ui::roles::message::find::{Meta as FindMeta, Subject as FindSubject};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use hexe_core::http::display::is_hidden_char;
use hexe_core::http::HttpMessage;
use hexe_core::recast::{
    parse_pasted, to_curl, EditOutcome, HistoryNav, HistoryView, PasteFormat, RecastEngine,
    RecastEvent, RecastSet, RecastTab, RedirectPolicy, TabId, TabNav,
};

use self::input::{parse_target, target_label, InputOutcome, LineInput};
use super::{
    handle_pane_navigation, AppRequest, Handled, Hint, Orientation, PaneSet, PaneSpec, Split,
    SplitPct, ToolCx, ToolId, ToolView,
};
use crate::action::{Action, MouseAt};
use crate::config::EditorContext;
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOptions, EditorOutcome, EditorView};
use crate::engine::EngineNotice;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::menu::{self, Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::ui::ellipsize;
use ratatui::layout::Rect;

/// The request pane.
const REQUEST: usize = 0;
/// The response pane.
const RESPONSE: usize = 1;

/// Toasts stay within 44 cells, measured with the longest key labels
/// (shell spec section 5).
const TOAST_CELLS: u16 = 44;

/// Closed tabs kept for `Reopen closed tab`.
const CLOSED_KEPT: usize = 10;

/// Toast when a smart paste is neither a request nor a curl command.
const NOT_PASTED: &str = "Not a request or curl command";
/// Toast for history steps in a tab that never sent.
const NO_HISTORY: &str = "No history yet · {recast.cast} casts it";
/// Toast for typing, a plain paste or Edit target with no tab: nothing is
/// created without the create action.
const EMPTY: &str = "Recast is empty · {recast.tab_new} new request";
/// Toast for Send with no tab.
const NO_REQUEST: &str = "No request yet · {recast.send_to} sends one here";
/// Toast for Send while the tab is sending.
const ALREADY_SENDING: &str = "Already sending · {nav.cancel} cancels";
/// Toast for Ctrl+R inside Recast with no tab.
const NOTHING_TO_SEND: &str = "Nothing to send · {recast.send_to} on any message";

/// `Sent to Recast #3 · Alt+Shift+R shows it` (docs/ux/recast.md
/// section 9). The key is the live, deliverable label.
fn sent_toast(id: TabId) -> String {
    format!("Sent to Recast #{} · {{recast.switch_to}} shows it", id.0)
}

/// `Closed Recast #3 · Alt+Shift+T reopens`.
fn closed_toast(id: TabId) -> String {
    format!("Closed Recast #{} · {{recast.tab_reopen}} reopens", id.0)
}

/// `Pasted curl command · Ctrl+Space casts it`.
fn pasted_toast(what: &str) -> String {
    format!("Pasted {what} · {{recast.cast}} casts it")
}

/// How often deferred editor re-highlighting is checked while pending
/// (the editor itself waits for a pause in typing).
const TICK_EVERY: Duration = Duration::from_millis(100);

/// How long after a change the tabs are saved (V0).
const SAVE_DEBOUNCE: Duration = Duration::from_millis(1000);

/// What a saved snapshot looked like, cheaply: message buffers are
/// compared by address and length (an edit makes a new buffer).
#[derive(Debug, Clone, PartialEq, Eq)]
struct TabPrint {
    id: TabId,
    title: Option<String>,
    title_by: hexe_core::recast::TitleBy,
    target: Option<hexe_core::net::Target>,
    options: hexe_core::recast::TabOptions,
    draft: (usize, usize),
    response: Option<(usize, usize)>,
    view: HistoryView,
    history: usize,
    has_draft: bool,
}

/// [`TabPrint`]s of every tab plus the active one.
type Print = (Vec<TabPrint>, Option<TabId>);

fn buf(m: &HttpMessage) -> (usize, usize) {
    let b = m.as_bytes();
    (b.as_ptr() as usize, b.len())
}

fn print_of(set: &RecastSet) -> Print {
    let tabs = set
        .tabs()
        .iter()
        .map(|t| TabPrint {
            id: t.id(),
            title: t.has_custom_title().then(|| t.title()),
            title_by: t.title_by(),
            target: t.target().cloned(),
            options: t.options().clone(),
            draft: buf(t.draft()),
            response: t.response().map(buf),
            view: t.view(),
            history: t.history().len(),
            has_draft: t.has_draft(),
        })
        .collect();
    (tabs, set.active_id())
}

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Request",
        context: Context::Editor,
        // With no item the shared Bench empty state is drawn, not the panes.
        empty: &[],
        hints: REQUEST_HINTS,
    },
    PaneSpec {
        title: "Response",
        context: Context::Editor,
        empty: &[],
        hints: RESPONSE_HINTS,
    },
];

// Status-bar hints, highest priority first (docs/ux/recast.md section 8).
const HINT_CAST: Hint = Hint::new(Action::CastRequest, "cast");
// No-ALT remap: the compact status hint names the Ctrl+Shift primary (shown
// when kitty is live; otherwise it falls to the first deliverable fallback).
// The help overlay and palette list the full chord set.
const HINT_HISTORY: Hint = Hint::with_key(Action::RecastHistoryNext, "history", "ctrl+shift+.");
const HINT_NEXT_TAB: Hint = Hint::new(Action::RecastTabNext, "next tab");
const HINT_NEW_TAB: Hint = Hint::new(Action::RecastNewTab, "new tab");
const HINT_EXPAND: Hint = Hint::with_key(Action::ExpandSelection, "expand", "ctrl+shift+up");

const REQUEST_HINTS: &[Hint] = &[HINT_CAST, HINT_HISTORY, HINT_NEXT_TAB, HINT_NEW_TAB];
const HINT_FIX_LENGTH: Hint = Hint::new(Action::FixContentLength, "fix length");
/// The request pane while its `Content-Length` does not match the body and
/// the fix on cast is off (C5).
const REQUEST_LENGTH_HINTS: &[Hint] = &[HINT_CAST, HINT_FIX_LENGTH, HINT_HISTORY, HINT_NEXT_TAB];
/// The request pane while its editor has a selection.
const REQUEST_SELECTION_HINTS: &[Hint] = &[
    HINT_EXPAND,
    HINT_CAST,
    HINT_HISTORY,
    HINT_NEXT_TAB,
    HINT_NEW_TAB,
];
const RESPONSE_HINTS: &[Hint] = &[HINT_CAST, HINT_RENDER, HINT_HISTORY, HINT_NEXT_TAB];
/// The response pane while it shows a render (R4 UX review).
const RENDERING_HINTS: &[Hint] = &[
    HINT_CAST,
    crate::render_view::HINT_SHOW_RAW,
    crate::render_view::HINT_CYCLE,
    HINT_NEXT_TAB,
];
/// Raw | Render (R2) on the response pane.
const HINT_RENDER: Hint = Hint::new(
    Action::Render(crate::render_view::RenderCmd::Toggle),
    "render",
);
/// The response pane while its viewer has a selection.
const RESPONSE_SELECTION_HINTS: &[Hint] = &[HINT_EXPAND, HINT_CAST, HINT_HISTORY, HINT_NEXT_TAB];
/// No tab: nothing to send and no tab to go to.
const NO_TAB_HINTS: &[Hint] = &[HINT_NEW_TAB];
/// While the active tab is sending, Esc cancels.
const SENDING_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "cancel"), HINT_NEXT_TAB];
/// While the target is being edited. Enter is typed text in a text input,
/// so it has no keymap binding the status bar could show; the bar itself
/// says `Enter sets · Esc cancels`.
const TARGET_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "cancel")];

/// A Recast-owned modal; traps every action while open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Modal {
    /// Rename a tab.
    Rename {
        /// The tab to rename.
        tab: TabId,
        /// The new name.
        input: LineInput,
    },
    /// Waiting for a paste to open as a new tab.
    PasteAsTab,
    /// A custom request method (playtest K1).
    Method {
        /// The tab whose request changes.
        tab: TabId,
        /// The method typed.
        input: LineInput,
    },
}

impl Modal {
    fn title(&self) -> &'static str {
        match self {
            Modal::Rename { .. } => "Rename tab",
            Modal::PasteAsTab => "Paste as new tab",
            Modal::Method { .. } => "Custom method",
        }
    }
}

/// Per-tab UI state next to the core [`RecastTab`].
#[derive(Debug)]
struct TabUi {
    /// The request editor (C3, editable).
    request: Editor,
    /// The response viewer (C3, read-only).
    response: Editor,
    /// Editor geometry of the last frame, `[request, response]` (from
    /// [`ToolView::on_layout`]); drags are routed by it.
    views: [Option<EditorView>; 2],
    /// Edited since the tab was opened or last sent.
    edited: bool,
    /// History entry (0-based) the draft was forked from by editing it.
    forked_from: Option<usize>,
    /// The user cancelled the send in flight; the engine has not confirmed
    /// yet (`Cancelling…`).
    cancelling: bool,
    /// E6: the response viewer's decoded view.
    decoded: super::decoded::DecodedPane,
    /// Where the request came from, for a tab opened from a URL (L7).
    template: Option<template::TabTemplate>,
    /// Where the request came from, for a tab HEXE's browser opened (BX5):
    /// drawn as the tab's `From the browser` line.
    browser: Option<crate::engine::bridge::Provenance>,
    /// Q3: why this group member was not sent in the last group cast
    /// (`/login failed`), shown muted in the response pane until the next
    /// cast.
    not_sent: Option<String>,
    /// Q3: the request buffer the change marks were computed for.
    marks_key: Option<(usize, usize)>,
    /// Q3: the buffer a change-mark job is running for off the UI thread
    /// (QA-1847); the old marks stay until it lands.
    marks_job: Option<(usize, usize)>,
    /// Q3: the request's `{{name}}` placeholders (lens shell, group member).
    vars: Vec<vars::VarMark>,
    /// Q3: the buffer and group state `vars` was computed for.
    vars_key: Option<(vars::Ident, String)>,
    /// The `{{name}}`s that came with the request and are sent as text.
    plain: Vec<String>,
    /// What `plain` was computed for.
    plain_key: Option<vars::Ident>,
}

/// How message hosts show their editors: wrapped (a 38-cell pane at 80
/// columns clips most lines otherwise; `Alt+Z` turns it off per editor),
/// with the status drawn in the pane's bottom border instead of a row.
fn host_options(read_only: bool) -> EditorOptions {
    EditorOptions {
        read_only,
        wrap: true,
        show_status: false,
        ..EditorOptions::default()
    }
}

/// A request editor in `view`; read-only exactly while `brief` (the brief
/// guard, QA-1725). Recast's request is otherwise always editable.
fn sync_request_view(ed: &mut Editor, view: super::peek::MsgView, brief: bool) {
    super::peek::apply_view(ed, view);
    let mut opts = ed.options();
    if opts.read_only != brief {
        opts.read_only = brief;
        ed.set_options(opts);
    }
}

impl TabUi {
    fn new(tab: &RecastTab) -> Self {
        let mut ui = Self {
            request: Editor::new(tab.request().clone()).with_options(host_options(false)),
            response: Editor::new(HttpMessage::response(Vec::new()))
                .with_options(host_options(true)),
            views: [None, None],
            edited: false,
            forked_from: None,
            cancelling: false,
            decoded: super::decoded::DecodedPane::default(),
            template: None,
            browser: None,
            not_sent: None,
            marks_key: None,
            marks_job: None,
            vars: Vec::new(),
            vars_key: None,
            plain: Vec::new(),
            plain_key: None,
        };
        ui.refresh(tab);
        ui
    }

    fn editor_mut(&mut self, pane: usize) -> &mut Editor {
        if pane == RESPONSE {
            &mut self.response
        } else {
            &mut self.request
        }
    }

    /// Shows what `tab` shows now. An editor whose bytes already match is
    /// left alone, so its caret, scroll and undo history survive.
    fn refresh(&mut self, tab: &RecastTab) {
        if !tab.is_sending() {
            self.cancelling = false;
        }
        let (shown, now) = (self.request.message(), tab.request());
        if !same_bytes(shown, now) || shown.typed_spans() != now.typed_spans() {
            self.request.set_message(tab.request().clone());
        }
        let empty = HttpMessage::response(Vec::new());
        let response = tab.response().unwrap_or(&empty);
        // E6: a viewer showing the decoded view of this very response is
        // up to date (its bytes differ from the wire's by design).
        if !self.decoded.shows(response) && !same_bytes(self.response.message(), response) {
            self.response.set_message(response.clone());
        }
    }
}

/// A closed tab kept for `Reopen closed tab`.
#[derive(Debug)]
struct ClosedTab {
    /// The tab as closed (request, target, history, name, options).
    tab: RecastTab,
    /// Its display index when closed (reopened there).
    index: usize,
    /// It had unsent edits.
    edited: bool,
    /// The history entry its draft was forked from.
    forked_from: Option<usize>,
}

/// What confirming one of Recast's dialogs does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    /// Close this tab despite its unsent edits.
    Close(TabId),
    /// Close every tab but this one.
    CloseOthers(TabId),
    /// Q3: cast this group although these members' targets are out of
    /// scope (`Cast anyway`).
    CastGroupAnyway(hexe_core::recast::GroupId, Vec<group::Allowed>),
    /// Q3: delete this group (its items stay open).
    DeleteGroup(hexe_core::recast::GroupId),
    /// QA-1849: follow this tab's shown redirect to another host or an
    /// internal address (`Follow`); the target is the out-of-scope one
    /// already accepted for it.
    FollowRedirect(
        TabId,
        hexe_core::recast::HopConsent,
        Option<hexe_core::net::Target>,
    ),
    /// SCOPE-MAN: follow this tab's shown redirect once to this
    /// out-of-scope target, with the consent already given for the hop.
    FollowOutOfScope(
        TabId,
        hexe_core::net::Target,
        Option<hexe_core::recast::HopConsent>,
    ),
    /// SCOPE-MAN: cast this tab once to this out-of-scope target (`Send
    /// once`; the extra button turns manual enforcement off first).
    CastOutOfScope(TabId, hexe_core::net::Target),
}

/// The Recast tool.
#[derive(Debug)]
pub struct Recast {
    panes: PaneSet,
    set: RecastSet,
    /// The tab list and its search (F6, F7, F9): the view's page on the
    /// left bar.
    pub(crate) list: tabs::TabList,
    /// QA-2324: history rows asked for a response `recast.json` kept only
    /// the head of, by request: the tab and the row.
    reading_back: BTreeMap<crate::engine::RequestId, (TabId, i64)>,
    /// Rows already asked (or that could not be read back): never asked
    /// twice in a session.
    read_asked: BTreeSet<i64>,
    /// Rows whose read-back failed: the title says the body is not kept.
    read_failed: BTreeSet<i64>,
    tabs: BTreeMap<TabId, TabUi>,
    /// The bottom bars' find state, `[request, response]` (the message
    /// role's; F5): one pair for every tab, so a find is kept across them
    /// (PT042-A P4); its hits are the shown tab's.
    find: [crate::ui::roles::message::Find; 2],
    /// The tab the hits of `find` are of.
    find_tab: Option<TabId>,
    modal: Option<Modal>,
    /// The target bar while it is being edited.
    target_edit: Option<LineInput>,
    /// Close confirmations asked for and not answered yet, by dialog id.
    asked: Questions<Asked>,
    /// The last [`CLOSED_KEPT`] closed tabs, oldest first.
    closed: VecDeque<ClosedTab>,
    /// When the app timer should next run the editors' deferred
    /// re-highlighting (`None` while nothing is pending).
    tick_due: Option<Instant>,
    /// When the tabs are next saved (`None`: nothing changed).
    save_due: Option<Instant>,
    /// The last snapshot handed to the engine.
    saved: Option<Print>,
    /// The Response pane's Raw | Render view (R2), on the active tab's
    /// response.
    pub(crate) render: crate::render_view::RenderPane,
    /// Template requests asked of the engine and not answered yet (L7).
    templates_asked: BTreeMap<crate::engine::RequestId, template::Asked>,
    /// `[target] url_template` (L7).
    url_template: hexe_core::recast::template::TemplateMode,
    /// Scry's anchor A when it is one of Recast's entries: the tab and the
    /// 0-based history entry (badged in the strip and the pane titles).
    pub(crate) scry_anchor: Option<(TabId, usize)>,
    /// Lens shell (U4): the request pane's view (`brief  raw  hex`; raw by
    /// default), the brief lines scrolled away and the fold list.
    pub(crate) req_view: super::peek::MsgView,
    /// Edits applied through Cast Settings this session (Q7 practice).
    pub(crate) settings_edits: usize,
    req_scroll: usize,
    /// E6: responses show their decoded view (one switch for the tool).
    pub(crate) resp_decoded: bool,
    /// P-DE-8: the response's pretty view (one switch for the tool).
    pub(crate) resp_pretty: bool,
    fold: hexe_core::http::brief::FoldList,
    /// The brief's line count per tab (QA-1727), cleared when a request's
    /// bytes or the fold list change.
    brief_lines: super::brief::LineCache,
    /// The Cast Settings pane (Q4; `[ Cast Settings ]` toggles it).
    pub(crate) settings: crate::tools::cast_settings::Pane,
    /// The `[ Group… ]` dialog while open (Q3).
    pub(crate) group_dialog: Option<group::GroupDialog>,
    /// Items marked in Mark rows (Q3: `Group N items…`).
    pub(crate) marks: BTreeSet<TabId>,
    /// Q3: collapsed groups (this session) and the change-mark jobs
    /// running off the UI thread.
    pub(crate) group_ui: group::GroupUi,
    /// Q4: the response's share above Cast Settings (§C.1 gutter, 55 %).
    pub(crate) settings_split: SplitPct,
    /// Playtest E3: `[ui] recast_layout`, how request and response share
    /// the area (the `PaneSet`'s axis follows it, [`Self::set_layout`]).
    pub(crate) layout: layout::RecastLayout,
    /// The last frame showed one message at a time (P14).
    one: bool,
    /// The scope a hand-followed redirect is checked against when there is
    /// no engine (tests).
    #[cfg(test)]
    pub(crate) test_scope: Option<hexe_core::scope::Scope>,
    /// `[scope] manual_enforcement` when there is no engine (tests).
    #[cfg(test)]
    pub(crate) test_enforced: Option<bool>,
    /// AP6 §17: tabs whose request was cast, waiting out the namer's
    /// debounce ([`NAME_DEBOUNCE`]) before the Apprentice is asked for a
    /// title, with the retries left after a busy model.
    pub(crate) name_due: BTreeMap<TabId, (Instant, u8)>,
    /// Sends through this engine instead of `cx.engine()` (tests).
    #[cfg(test)]
    engine: Option<RecastEngine>,
}

/// AP6 §17.4: the namer waits this long after a tab's last cast.
pub(crate) const NAME_DEBOUNCE: Duration = Duration::from_secs(10);
/// AP6 §17.4: a busy model or the rate limit: ask again this much later.
const NAME_RETRY: Duration = Duration::from_secs(30);
/// AP6 §17.4: retries after a busy model or the rate limit.
const NAME_RETRIES: u8 = 3;
/// AP6 §17.2: the marker before a title the Apprentice set.
pub(crate) const APPRENTICE_TITLE_MARK: &str = "~";

/// What a key that would edit the brief view says (U4): it never edits.
pub(crate) const BRIEF_READ_ONLY: &str = "Brief is read-only · switched to raw";

impl Default for Recast {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Cols(&[50, 50])),
            set: RecastSet::new(),
            reading_back: BTreeMap::new(),
            read_asked: BTreeSet::new(),
            read_failed: BTreeSet::new(),
            tabs: BTreeMap::new(),
            modal: None,
            target_edit: None,
            asked: Questions::default(),
            closed: VecDeque::new(),
            tick_due: None,
            save_due: None,
            saved: None,
            render: crate::render_view::RenderPane::default(),
            templates_asked: BTreeMap::new(),
            url_template: hexe_core::recast::template::TemplateMode::default(),
            scry_anchor: None,
            req_view: super::peek::MsgView::Raw,
            settings_edits: 0,
            req_scroll: 0,
            resp_decoded: false,
            resp_pretty: false,
            list: tabs::TabList::default(),
            fold: hexe_core::http::brief::FoldList::default(),
            brief_lines: super::brief::LineCache::default(),
            settings: crate::tools::cast_settings::Pane::default(),
            group_dialog: None,
            marks: BTreeSet::new(),
            find: Default::default(),
            find_tab: None,
            group_ui: group::GroupUi::default(),
            settings_split: SplitPct::new(render::RESPONSE_PCT),
            layout: layout::RecastLayout::Auto,
            one: false,
            name_due: BTreeMap::new(),
            #[cfg(test)]
            test_scope: None,
            #[cfg(test)]
            test_enforced: None,
            #[cfg(test)]
            engine: None,
        }
    }
}

impl Recast {
    /// The tabs (for project files; always up to date with the editors).
    #[allow(dead_code)] // tests
    pub fn set(&self) -> &RecastSet {
        &self.set
    }

    /// The active tab's request-editor cursor (navigation tests).
    #[cfg(test)]
    pub(crate) fn request_cursor(&self) -> Option<usize> {
        self.active_ui().map(|(_, ui)| ui.request.cursor())
    }

    /// Replaces every tab with `set` (loading a project).
    pub fn restore(&mut self, set: RecastSet) {
        self.set = set;
        self.tabs = self
            .set
            .tabs()
            .iter()
            .map(|t| (t.id(), TabUi::new(t)))
            .collect();
        self.sync_request_views();
        self.brief_lines.clear();
        self.modal = None;
        self.target_edit = None;
        self.group_dialog = None;
        self.marks.clear();
        self.asked.clear();
        // Closed tabs belong to the project they were closed in.
        self.closed.clear();
        self.tick_due = None;
        self.arm_tick(Instant::now());
        self.sync_marks();
    }

    /// Moves to the next (`forward`) or previous Recast tab, around the
    /// ends. The keys of a view's own tabs never leave the view (shell
    /// spec R6, PT042-A): with no other tab a toast says so.
    fn step_tab(&mut self, forward: bool, cx: &mut ToolCx) {
        let before = self.set.active_id();
        let nav = if forward {
            self.set.next_tab()
        } else {
            self.set.prev_tab()
        };
        if let TabNav::PastEnd { wrap_to } | TabNav::PastStart { wrap_to } = nav {
            self.set.activate(wrap_to);
        }
        if self.set.active_id() == before {
            cx.toast("No other Recast tab", ToastLevel::Info);
        } else {
            self.target_edit = None;
        }
    }

    fn active_ui(&self) -> Option<(&RecastTab, &TabUi)> {
        let tab = self.set.active()?;
        Some((tab, self.tabs.get(&tab.id())?))
    }

    /// Opens `tab`, activates it and gives it its editors.
    fn open(&mut self, tab: RecastTab) -> TabId {
        let id = self.set.open(tab);
        self.adopt(id);
        self.sync_find();
        id
    }

    /// Creates the UI state of a tab the set just gained.
    fn adopt(&mut self, id: TabId) {
        if let Some(tab) = self.set.tab(id) {
            let mut ui = TabUi::new(tab);
            sync_request_view(&mut ui.request, self.req_view, self.brief_shown());
            self.tabs.insert(id, ui);
        }
        self.target_edit = None;
        self.sync_marks();
    }

    /// Re-syncs the editors of `id` with what its tab shows.
    fn refresh(&mut self, id: TabId) {
        self.brief_lines.clear();
        if let (Some(tab), Some(ui)) = (self.set.tab(id), self.tabs.get_mut(&id)) {
            ui.refresh(tab);
        }
    }

    /// The engine sends go through.
    fn engine(&self, cx: &ToolCx) -> Option<RecastEngine> {
        #[cfg(test)]
        if let Some(e) = &self.engine {
            return Some(e.clone());
        }
        cx.engine().and_then(|e| e.recast()).cloned()
    }

    // ---- sending ----------------------------------------------------------

    /// `[ Cast ]`: casts the active tab. SCOPE-MAN: a target out of scope
    /// (the app's reading, on what the engine checks) asks `<host> is out
    /// of scope` while manual enforcement is on, unless `accepted` is that
    /// target (the dialog's answer); with enforcement off it goes without
    /// asking. Either way the engine gets the accepted target and checks
    /// the bytes that go out again.
    fn send(&mut self, accepted: Option<hexe_core::net::Target>, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            cx.toast_keys(NO_REQUEST, ToastLevel::Info);
            return;
        };
        let Some(tab) = self.set.tab(id) else {
            return;
        };
        if tab.is_sending() {
            cx.toast_keys(ALREADY_SENDING, ToastLevel::Info);
            return;
        }
        if tab.target().is_none() {
            self.start_target_edit();
            cx.toast("Set the target first · Enter sets it", ToastLevel::Info);
            return;
        }
        if let Some(ui) = self.tabs.get_mut(&id) {
            ui.cancelling = false;
        }
        let Some(engine) = self.engine(cx) else {
            if cx.engine().is_some() {
                cx.toast("Sending is unavailable · see log", ToastLevel::Error);
            } else {
                cx.toast("The engine is still starting · try again", ToastLevel::Info);
            }
            return;
        };
        self.fix_length_before_send(id);
        let enforced = self.enforced(cx);
        let Some(target) = self.set.tab(id).and_then(|t| t.target().cloned()) else {
            return;
        };
        let accepted = accepted.filter(|a| *a == target);
        if enforced {
            let scope = self.redirect_scope(cx);
            let template = self.set.tab(id).map(|t| t.cast_template());
            // Excluded: refused like a scan, no question (orchestrator
            // decision 2026-12-07), naming the rule.
            let rule = scope
                .as_ref()
                .zip(template)
                .and_then(|(s, req)| s.excluding_rule(&target, req))
                .map(crate::tools::target::scope::rule_text);
            if let Some(rule) = rule {
                // The host is on the target bar; the rule is the news.
                cx.toast(
                    display_text(&format!("Not sent · excluded by {rule}"), TOAST_CELLS),
                    ToastLevel::Warn,
                );
                return;
            }
            let in_scope = template.is_some_and(|req| {
                scope
                    .as_ref()
                    .is_none_or(|s| s.request_in_scope_or_everything(&target, req))
            });
            if accepted.is_none() && !in_scope {
                self.ask_out_of_scope(id, target, cx);
                return;
            }
        }
        let gate = if enforced {
            hexe_core::recast::CastGate::Enforced(accepted.as_ref())
        } else {
            hexe_core::recast::CastGate::Unchecked
        };
        match engine.send_accepting(&mut self.set, id, gate) {
            Ok(_handle) => {
                // The handle is not needed: the tab cancels via its token
                // and the result arrives as a notice.
                if let Some(ui) = self.tabs.get_mut(&id) {
                    ui.edited = false;
                    ui.forked_from = None;
                }
                // P14: with one message shown at a time, its answer.
                if self.one {
                    self.panes.set_focus(RESPONSE);
                }
            }
            // What went out (variables, hooks) left the scope: ask.
            Err(hexe_core::recast::RecastError::CastOutOfScope(_)) if enforced => {
                if let Some(t) = self.set.tab(id).and_then(|t| t.target().cloned()) {
                    self.ask_out_of_scope(id, t, cx);
                }
            }
            // What went out (variables, hooks) is excluded: refused.
            Err(e @ hexe_core::recast::RecastError::CastExcluded(_)) => cx.toast(
                display_text(&format!("Not sent · {e}"), TOAST_CELLS),
                ToastLevel::Warn,
            ),
            Err(e) => cx.toast(
                display_text(&format!("Not sent · {e}"), TOAST_CELLS),
                ToastLevel::Error,
            ),
        }
    }

    /// Whether `[scope] manual_enforcement` is on (SCOPE-MAN).
    pub(crate) fn enforced(&self, cx: &ToolCx) -> bool {
        #[cfg(test)]
        if let Some(on) = self.test_enforced {
            return on;
        }
        cx.engine().is_none_or(|e| e.manual_enforcement())
    }

    /// `<host> is out of scope` for tab `id`'s cast to `target`.
    fn ask_out_of_scope(&mut self, id: TabId, target: hexe_core::net::Target, cx: &mut ToolCx) {
        let dialog = crate::scope_gate::ask(
            crate::dialog::Purpose::Tool(ToolId::Recast),
            &target.authority(),
            crate::scope_gate::Send::Cast,
        );
        self.asked.ask(&dialog, Asked::CastOutOfScope(id, target));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The answer to `<host> is out of scope`: send once, or turn
    /// enforcement off and send. Only for the tab still shown.
    fn cast_out_of_scope(
        &mut self,
        id: TabId,
        target: hexe_core::net::Target,
        turn_off: bool,
        cx: &mut ToolCx,
    ) {
        if turn_off {
            cx.request(AppRequest::ScopeEnforcementOff);
        }
        if self.set.active_id() != Some(id) {
            return;
        }
        self.send(Some(target), cx);
    }

    /// With the tab's fix on (C5; the default, B7), rewrites `Content-Length` in the
    /// request editor (one undo step) so the pane shows exactly what is
    /// sent. The engine applies the same fix again, which is then a no-op.
    fn fix_length_before_send(&mut self, id: TabId) {
        let auto = self
            .set
            .tab(id)
            .is_some_and(|t| t.options().update_content_length);
        let Some(ui) = self.tabs.get_mut(&id) else {
            return;
        };
        // B7: only what the border also says (`shown_mismatch`): an HTTP/2
        // request with no length frames its body itself and gets none.
        if auto
            && shown_mismatch(ui.request.message()).is_some()
            && ui.request.fix_content_length() == EditorOutcome::Edited
        {
            self.commit_edit(id);
        }
    }

    /// Flips the active tab's `Content-Length` fix on cast (on by default).
    fn toggle_auto_length(&mut self, cx: &mut ToolCx) {
        let Some(tab) = self.set.active_mut() else {
            cx.toast_keys(NO_REQUEST, ToastLevel::Info);
            return;
        };
        let opts = tab.options_mut();
        opts.update_content_length = !opts.update_content_length;
        let text = if opts.update_content_length {
            "Content-Length is fixed on cast · this tab"
        } else {
            "Content-Length is cast as written · this tab"
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// Cancels the active tab's send; false if it is not sending. The tab
    /// reads `Cancelling…` until the engine's `Cancelled` arrives.
    fn cancel_send(&mut self) -> bool {
        let Some(tab) = self.set.active() else {
            return false;
        };
        if !tab.cancel_send() {
            return false;
        }
        if let Some(ui) = self.tabs.get_mut(&tab.id()) {
            ui.cancelling = true;
        }
        true
    }

    fn on_recast(&mut self, event: &RecastEvent, cx: &mut ToolCx) {
        let id = event.tab();
        let title = self.set.tab(id).map(RecastTab::title);
        if let Some(ui) = self.tabs.get_mut(&id) {
            match event {
                RecastEvent::Started { .. } => ui.not_sent = None,
                RecastEvent::NotSent { reason, .. } => ui.not_sent = Some(reason.clone()),
                _ => {}
            }
        }
        if !self.set.apply(event) {
            return;
        }
        // QA-1849: a confirmed hop's name resolved to an internal address
        // the confirm did not name: ask again, naming it.
        if let RecastEvent::RedirectHeld { risk, .. } = event {
            if let Some(ui) = self.tabs.get_mut(&id) {
                ui.cancelling = false;
            }
            self.refresh(id);
            self.ask_follow(id, risk, None, cx);
            return;
        }
        self.refresh(id);
        // AP6 §17.4: a cast ended: the namer may title this tab after the
        // debounce (only with `name_recast_tabs` on, never an operator's).
        if matches!(
            event,
            RecastEvent::Completed { .. } | RecastEvent::Failed { .. }
        ) {
            // The new attempt may hold the text searched for.
            self.search_again(cx);
        }
        if matches!(event, RecastEvent::Completed { .. }) {
            self.schedule_name(id, cx);
        }
        if matches!(
            event,
            RecastEvent::Completed { .. } | RecastEvent::Failed { .. }
        ) {
            self.tag_cast(id, cx);
        }
        match event {
            // The Response pane of the tab on screen already says why; a
            // toast would repeat it and push the hints off for 8 s. Recast
            // cannot tell whether it is the active tool, so "on screen"
            // means Recast's active tab showing this very result.
            RecastEvent::Failed { .. } if self.shows_last_result(id) => {}
            RecastEvent::Failed { error, .. } => {
                let error = error.lines().next().unwrap_or_default();
                cx.toast(
                    display_text(&format!("Send failed · {error}"), TOAST_CELLS),
                    ToastLevel::Error,
                );
            }
            RecastEvent::Cancelled { .. } => {
                let title = title.unwrap_or_default();
                cx.toast(
                    display_text(&format!("Cancelled · {title}"), TOAST_CELLS),
                    ToastLevel::Info,
                );
            }
            _ => {}
        }
    }

    /// The newest attempt of tab `id` carries the tab's tags (TAGS): those
    /// of the request it was opened from.
    fn tag_cast(&self, id: TabId, cx: &mut ToolCx) {
        let Some(tab) = self.set.tab(id).filter(|t| !t.tags().is_empty()) else {
            return;
        };
        let rows = tab.last_item().map(rows_of).unwrap_or_default();
        if let (Some(engine), false) = (cx.engine(), rows.is_empty()) {
            engine.tag_rows(rows, tab.tags().to_vec());
        }
    }

    /// True if tab `id` is Recast's active tab and shows its newest
    /// history entry (the result that just arrived).
    fn shows_last_result(&self, id: TabId) -> bool {
        self.set.active_id() == Some(id)
            && self.set.tab(id).is_some_and(|t| {
                matches!(
                    (t.shown_item(), t.last_item()),
                    (Some(a), Some(b)) if std::ptr::eq(a, b)
                )
            })
    }

    // ---- tabs -------------------------------------------------------------

    /// Closes tab `id` (the active one when `None`), asking first if it has
    /// unsent edits.
    fn close_or_confirm(&mut self, id: Option<TabId>, cx: &mut ToolCx) {
        let Some(tab) = id.or(self.set.active_id()).and_then(|id| self.set.tab(id)) else {
            cx.toast("No Recast tab to close", ToastLevel::Info);
            return;
        };
        let id = tab.id();
        if !self.tabs.get(&id).is_some_and(|u| u.edited) {
            self.close(id, cx);
            return;
        }
        // Destructive: Cancel is selected, and the close chord again (or Y)
        // closes (shell spec section 8).
        let dialog = Dialog::destructive(
            ToolId::Recast,
            "Close tab?",
            vec![
                format!("Recast #{} has unsent edits", id.0),
                display_text(&shown_title(tab), 48),
            ],
            ("closes it", "keeps it"),
            "Close tab",
            Action::RecastCloseTab,
        );
        self.asked.ask(&dialog, Asked::Close(id));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Closes tab `id` and keeps it for `Reopen closed tab`.
    fn close(&mut self, id: TabId, cx: &mut ToolCx) {
        let index = self.set.position(id).unwrap_or(0);
        // Closing cancels a send in flight; its late result is ignored.
        let Some(tab) = self.set.close(id) else {
            return;
        };
        let ui = self.tabs.remove(&id);
        self.target_edit = None;
        self.marks.remove(&id);
        if self.closed.len() >= CLOSED_KEPT {
            self.closed.pop_front();
        }
        self.closed.push_back(ClosedTab {
            tab,
            index,
            edited: ui.as_ref().is_some_and(|u| u.edited),
            forked_from: ui.and_then(|u| u.forked_from),
        });
        cx.toast_keys(closed_toast(id), ToastLevel::Info);
    }

    /// Reopens the most recently closed tab where it was (with a new id).
    fn reopen(&mut self, cx: &mut ToolCx) {
        let Some(closed) = self.closed.pop_back() else {
            cx.toast("No closed Recast tab to reopen", ToastLevel::Info);
            return;
        };
        let ClosedTab {
            mut tab,
            index,
            edited,
            forked_from,
        } = closed;
        // A send cancelled by the close never reports back to the new id.
        if let Some(send) = tab.sending() {
            tab.finish_send(send, None);
        }
        let old = tab.id();
        let id = self.open(tab);
        self.set.move_to(id, index);
        if let Some(ui) = self.tabs.get_mut(&id) {
            ui.edited = edited;
            ui.forked_from = forked_from;
        }
        self.panes.set_focus(REQUEST);
        cx.toast(
            format!("Reopened Recast #{} as #{}", old.0, id.0),
            ToastLevel::Success,
        );
    }

    /// Closes every tab but `keep` (the active one when `None`), asking
    /// first if any of them has unsent edits. They all go to the closed
    /// stack, so they can be reopened one by one.
    fn close_others_or_confirm(&mut self, keep: Option<TabId>, cx: &mut ToolCx) {
        let Some(keep) = keep.or(self.set.active_id()) else {
            cx.toast("No Recast tab", ToastLevel::Info);
            return;
        };
        let others: Vec<TabId> = self
            .set
            .tabs()
            .iter()
            .map(RecastTab::id)
            .filter(|id| *id != keep)
            .collect();
        if others.is_empty() {
            cx.toast("No other Recast tab", ToastLevel::Info);
            return;
        }
        let edited = others
            .iter()
            .filter(|id| self.tabs.get(id).is_some_and(|u| u.edited))
            .count();
        if edited == 0 {
            self.close_others(keep, cx);
            return;
        }
        let n = others.len();
        let s = if edited == 1 { " has" } else { "s have" };
        let dialog = Dialog::destructive(
            ToolId::Recast,
            format!("Close {n} other tabs?"),
            vec![
                format!("{edited} tab{s} unsent edits"),
                "Reopen closed tab brings them back".to_owned(),
            ],
            ("closes them", "keeps them"),
            "Close tabs",
            Action::RecastCloseOtherTabs,
        );
        self.asked.ask(&dialog, Asked::CloseOthers(keep));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Closes every tab but `keep`.
    fn close_others(&mut self, keep: TabId, cx: &mut ToolCx) {
        let others: Vec<TabId> = self
            .set
            .tabs()
            .iter()
            .map(RecastTab::id)
            .filter(|id| *id != keep)
            .collect();
        for id in &others {
            self.close(*id, &mut ToolCx::default());
        }
        self.set.activate(keep);
        let n = others.len();
        let s = if n == 1 { "" } else { "s" };
        cx.toast_keys(
            format!("Closed {n} Recast tab{s} · {{recast.tab_reopen}} reopens"),
            ToastLevel::Info,
        );
    }

    /// The tab strip's menu (right click on a tab label).
    fn tab_menu(&self) -> Menu {
        let more = self.set.len() > 1;
        let by_apprentice = self
            .set
            .active()
            .is_some_and(|t| t.title_by() == hexe_core::recast::TitleBy::Apprentice);
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::RecastRenameTab)
                .label("Rename tab")
                .into(),
            Item::new(Action::RecastTitleRestore)
                .enabled_if(by_apprentice, "not named by the Apprentice")
                .into(),
            Item::new(Action::RecastDuplicateTab)
                .label("Duplicate tab")
                .into(),
            Item::new(Action::RecastCloseTab).label("Close tab").into(),
            Item::new(Action::RecastCloseOtherTabs)
                .label("Close other tabs")
                .enabled_if(more, "only tab")
                .into(),
            Item::new(Action::RecastReopenTab)
                .enabled_if(!self.closed.is_empty(), "none closed")
                .into(),
            Entry::Separator,
            Item::new(Action::RecastNewTab).label("New tab").into(),
        ];
        // Q3 (mouse parity, `recast.md` §B.5): the item's group verbs
        // follow (point_at showed that item first). They were the menu of
        // the rail's item rows until the Bench became one row per tool.
        entries.push(Entry::Separator);
        entries.extend(self.group_menu_entries());
        Menu::new(entries)
    }

    fn start_rename(&mut self, cx: &mut ToolCx) {
        match self.set.active() {
            Some(tab) => {
                // Selected, so typing replaces the old name (QA-20).
                self.modal = Some(Modal::Rename {
                    tab: tab.id(),
                    input: LineInput::selected(&tab.title()),
                });
            }
            None => cx.toast("No Recast tab to rename", ToastLevel::Info),
        }
    }

    fn duplicate(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            cx.toast("No Recast tab to duplicate", ToastLevel::Info);
            return;
        };
        if let Some(new) = self.set.duplicate(id) {
            self.adopt(new);
        }
    }

    /// Ctrl+R inside Recast: the shown request goes to a new tab (never
    /// sent), like Send to Recast from any other tool.
    fn send_to_new_tab(&mut self, cx: &mut ToolCx) {
        let Some(tab) = self.set.active() else {
            cx.toast_keys(NOTHING_TO_SEND, ToastLevel::Info);
            return;
        };
        let copy = RecastTab::new(tab.request().clone(), tab.target().cloned());
        let id = self.open(copy);
        cx.toast(format!("Sent to Recast #{}", id.0), ToastLevel::Success);
    }

    /// Ctrl+I (F2): the shown request goes to a new Ritual tab, the
    /// request editor's selection as its insertion point. Never sends.
    /// Replay as… of the active tab's request (BK 1.1), with the answer
    /// shown when it answered exactly this request.
    fn replay_as(&self, identity: bool, cx: &mut ToolCx) {
        let Some(tab) = self.set.active() else {
            cx.toast_keys(NOTHING_TO_SEND, ToastLevel::Info);
            return;
        };
        let Some(target) = tab.target().cloned() else {
            cx.toast("Set the target first · it names the host", ToastLevel::Info);
            return;
        };
        let request = tab.request().clone();
        let answered = tab.response_item().filter(|i| {
            let is = |m: &HttpMessage| m.as_bytes() == request.as_bytes();
            i.target == target
                && i.response_not_kept.is_none()
                && (is(&i.request) || i.written.as_ref().is_some_and(is))
        });
        let source = crate::engine::replay::ReplaySource::Message {
            answer: answered.and_then(|i| i.response.clone()),
            cut: answered.is_some_and(|i| i.response_truncated),
            elapsed: answered.map(|i| i.elapsed),
            row: answered.and_then(|i| {
                i.history_rows
                    .first()
                    .copied()
                    .map(hexe_core::history::HistoryId)
            }),
            sent: answered.and_then(|i| i.written.as_ref().map(|_| i.request.clone())),
            request,
            target,
        };
        cx.request(AppRequest::ReplayAs {
            source: Box::new(source),
            identity,
            from: None,
        });
    }

    fn send_to_ritual(&mut self, cx: &mut ToolCx) {
        let Some((tab, ui)) = self.active_ui() else {
            cx.toast_keys(NOTHING_TO_SEND, ToastLevel::Info);
            return;
        };
        let Some(target) = tab.target().cloned() else {
            cx.toast("Set the target first · it names the host", ToastLevel::Info);
            return;
        };
        let positions = if self.panes.focus() == REQUEST {
            ui.request
                .selection()
                .map(|s| std::iter::once(s.start..s.end).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let positions = match (&ui.template, positions) {
            (Some(t), p) if p.is_empty() => t.positions(tab.request().as_bytes()),
            (_, p) => p,
        };
        cx.request(AppRequest::SendToRitual {
            request: tab.request().clone(),
            target,
            positions,
        });
    }

    /// Opens the target bar for editing: a set target is selected (typing
    /// replaces it, arrows keep it), an unset one starts as `https://`.
    fn start_target_edit(&mut self) {
        self.target_edit = Some(match self.set.active().and_then(RecastTab::target) {
            Some(t) => LineInput::selected(&target_label(t)),
            None => LineInput::new("https://"),
        });
    }

    /// Commits the target being edited; on a parse error keeps editing
    /// (`keep`) or drops the edit, and says why.
    fn commit_target(&mut self, keep: bool, cx: &mut ToolCx) {
        let Some(input) = &self.target_edit else {
            return;
        };
        match parse_target(input.text()) {
            Ok(target) => {
                if let Some(tab) = self.set.active_mut() {
                    tab.set_target(Some(target));
                }
                self.target_edit = None;
            }
            Err(e) if keep => cx.toast(display_text(&e, TOAST_CELLS), ToastLevel::Warn),
            Err(e) => {
                self.target_edit = None;
                cx.toast(
                    display_text(&format!("Target unchanged · {e}"), TOAST_CELLS),
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// Target bar editing: `Some` when the action was the input's.
    fn handle_target_edit(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        let input = self.target_edit.as_mut()?;
        let outcome = match action {
            // Clicking the bar again keeps editing; Ctrl+L again selects
            // the whole target, as in a browser's address bar.
            Action::RecastEditTarget => {
                input.select_all();
                return Some(Handled::Yes);
            }
            // Ctrl+W is bound to Close tab; in a text field it deletes
            // the previous word (readline).
            Action::RecastCloseTab => {
                input.delete_word_back();
                return Some(Handled::Yes);
            }
            Action::Key(_)
            | Action::Paste(_)
            | Action::Confirm
            | Action::Cancel
            | Action::SelectAll => input.handle(action),
            _ => InputOutcome::Ignored,
        };
        match outcome {
            InputOutcome::Commit => self.commit_target(true, cx),
            InputOutcome::Cancel => self.target_edit = None,
            InputOutcome::Edited => {}
            InputOutcome::Ignored => {
                // Anything else (Tab, a click, Send) finishes the edit
                // first, then runs.
                self.commit_target(false, cx);
                return None;
            }
        }
        Some(Handled::Yes)
    }

    // ---- history ----------------------------------------------------------

    fn history_step(&mut self, older: bool, cx: &mut ToolCx) {
        let Some(tab) = self.set.active_mut() else {
            cx.toast("No Recast tab yet", ToastLevel::Info);
            return;
        };
        let id = tab.id();
        if tab.history().is_empty() {
            cx.toast_keys(NO_HISTORY, ToastLevel::Info);
            return;
        }
        let nav = if older {
            tab.history_prev()
        } else {
            tab.history_next()
        };
        match nav {
            HistoryNav::Moved(_) => self.show_attempt(id),
            HistoryNav::AtOldest => cx.toast("This is the first request sent", ToastLevel::Info),
            HistoryNav::AtNewest => cx.toast("This is the newest request", ToastLevel::Info),
        }
    }

    // ---- editing and paste ------------------------------------------------

    /// Writes the request editor's bytes back to the tab after an edit.
    fn commit_edit(&mut self, id: TabId) {
        self.brief_lines.clear();
        let (Some(tab), Some(ui)) = (self.set.tab_mut(id), self.tabs.get_mut(&id)) else {
            return;
        };
        if let EditOutcome::Forked { from } = tab.set_request(ui.request.message().clone()) {
            ui.forked_from = Some(from);
        }
        ui.edited = true;
        ui.refresh(tab);
    }

    /// Keeps the L7 template notice honest after a request edit (QA-218).
    /// An `Undo`/`Redo` that moves the request off the bytes the template
    /// built replaces the stale "Template changed · Ctrl+Z undoes it" toast
    /// with one saying the request was reverted — the notice row itself
    /// restamps from the live bytes at render time, so no further work is
    /// needed for a plain edit.
    fn reconcile_template(&mut self, id: TabId, action: &Action, cx: &mut ToolCx) {
        if !matches!(action, Action::Undo | Action::Redo) {
            return;
        }
        let Some(ui) = self.tabs.get(&id) else {
            return;
        };
        let Some(t) = ui.template.as_ref() else {
            return;
        };
        if t.matches(ui.request.message().as_bytes()) {
            cx.toast(
                "Template re-applied · request matches it again",
                ToastLevel::Info,
            );
        } else {
            cx.toast(
                "Request reverted · no longer the template shown",
                ToastLevel::Info,
            );
        }
    }

    /// What pane `pane`'s bottom bar says of its message: the size, and
    /// for a response how long the cast took (the bar is the one place
    /// that says either, F5).
    fn bar_meta(&self, tab: &RecastTab, ui: &TabUi, pane: usize) -> FindMeta {
        if pane != RESPONSE {
            return FindMeta {
                size: ui.request.message().len(),
                time: None,
            };
        }
        // QA-2324: the size on the wire, also for a body kept elsewhere.
        let size = self.not_kept_note(tab).map_or_else(
            || tab.response().map_or(0, HttpMessage::len),
            |(n, _)| usize::try_from(n).unwrap_or(usize::MAX),
        );
        FindMeta {
            size,
            time: tab.shown_item().map(|i| i.elapsed),
        }
    }

    /// True while one of the view's own dialogs is open.
    fn dialog_open(&self) -> bool {
        self.modal.is_some() || self.settings.dialog.is_some() || self.group_dialog.is_some()
    }

    /// True while a find field of the focused pane's bottom bar has the
    /// keys.
    fn find_typing(&self) -> bool {
        let pane = self.panes.focus();
        self.find.get(pane).is_some_and(|f| f.typing())
            && self
                .set
                .active()
                .is_some_and(|t| pane == REQUEST || self.response_barred(t))
    }

    /// The message shown where only one fits: the one focused last. Cast
    /// Settings stands under it.
    pub(crate) fn message_shown(&self) -> usize {
        self.panes.shown_in(&[REQUEST, RESPONSE])
    }

    /// True while the response pane has a bottom bar: it shows a
    /// response's bytes (not a send, an error, nothing or the Render view).
    fn response_barred(&self, tab: &RecastTab) -> bool {
        !self.render.rendering()
            && !tab.is_sending()
            && tab.response().is_some()
            && tab.shown_item().is_none_or(|i| i.error.is_none())
    }

    /// Another tab is shown: the open bars go with it (same text, mode and
    /// replace text) and search its messages, a large one on the engine's
    /// pool; the tab left loses their marks.
    fn sync_find(&mut self) {
        let id = self.set.active_id();
        if self.find_tab == id {
            return;
        }
        let left = std::mem::replace(&mut self.find_tab, id);
        if let Some(ui) = left.and_then(|t| self.tabs.get_mut(&t)) {
            for (find, ed) in self.find.iter().zip([&mut ui.request, &mut ui.response]) {
                if find.open() {
                    ed.set_hits(&[], None);
                }
            }
        }
        for find in &mut self.find {
            find.rehost();
        }
        if let Some(ui) = id.and_then(|t| self.tabs.get_mut(&t)) {
            let [req, resp] = &mut self.find;
            req.sync(&mut FindSubject::of(&mut ui.request));
            resp.sync(&mut FindSubject::of(&mut ui.response));
        }
    }

    /// The bottom bars (the message role's find and replace, F5): a
    /// press on a pane's bar goes to that pane and takes the focus there,
    /// a `find.*` command and a menu row go to the focused pane, and
    /// while a field of its bar has the keys so does typing. `None` when
    /// the action is not a bar's. A replace is an edit of the request
    /// like any other (it is committed to the tab; nothing is sent).
    fn find_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.modal.is_some() || self.target_edit.is_some() || self.group_dialog.is_some() {
            return None;
        }
        let pane = match action {
            Action::PaneFind { response, .. } => {
                let pane = if *response { RESPONSE } else { REQUEST };
                self.panes.set_focus(pane);
                pane
            }
            Action::Find(_) | Action::FindPick(_) => self.panes.focus(),
            _ if self.find_typing() => self.panes.focus(),
            _ => return None,
        };
        if pane > RESPONSE || (pane == RESPONSE && self.render.rendering()) {
            return None;
        }
        self.sync_find();
        // Hits are marked in the bytes: the brief view gives way.
        if pane == REQUEST && self.brief_shown() {
            self.set_req_view(super::peek::MsgView::Raw);
        }
        let id = self.set.active_id()?;
        let ui = self.tabs.get_mut(&id)?;
        let editor = ui.editor_mut(pane);
        let before = editor.revision();
        let took = self
            .find
            .get_mut(pane)?
            .handle(action, &mut FindSubject::of(editor), cx);
        let edited = editor.revision() != before;
        if edited && pane == REQUEST {
            self.commit_edit(id);
        }
        took.then_some(Handled::Yes)
    }

    /// Routes an action to editor `pane` of the active tab.
    fn route_editor(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) -> Handled {
        let Some(id) = self.set.active_id() else {
            return Handled::No;
        };
        let Some(ui) = self.tabs.get_mut(&id) else {
            return Handled::No;
        };
        match ui.editor_mut(pane).handle(action) {
            EditorOutcome::Edited => {
                if pane == REQUEST {
                    self.commit_edit(id);
                    self.reconcile_template(id, action, cx);
                }
                Handled::Yes
            }
            EditorOutcome::Handled => Handled::Yes,
            EditorOutcome::Rejected(crate::editor::Rejection::ReadOnly)
                if self.brief_refused(pane, cx) =>
            {
                Handled::Yes
            }
            // Typing in the pretty view goes where it can be typed, as
            // from brief; the key is not applied.
            EditorOutcome::Rejected(r @ crate::editor::Rejection::PrettyView)
                if pane == REQUEST =>
            {
                self.set_req_view(super::peek::MsgView::Raw);
                cx.toast(r.message(), ToastLevel::Info);
                Handled::Yes
            }
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                Handled::Yes
            }
            EditorOutcome::Ignored => Handled::No,
        }
    }

    /// True if the active tab's request is blank (smart paste replaces it).
    fn request_is_blank(&self) -> bool {
        self.set
            .active()
            .is_none_or(|t| t.request().as_bytes().iter().all(u8::is_ascii_whitespace))
    }

    /// Smart paste (E4): parses `text` as a raw request or curl command.
    /// Into the blank active tab when `into_active` (a raw request keeps a
    /// target already set there), else as a new tab. False (nothing
    /// changed) when it is neither.
    fn smart_paste(&mut self, text: &str, into_active: bool, cx: &mut ToolCx) -> bool {
        let Ok(pasted) = parse_pasted(text.as_bytes()) else {
            return false;
        };
        let what = match pasted.format {
            PasteFormat::Curl => "curl command",
            PasteFormat::RawHttp => "request",
        };
        let warnings = pasted.warnings.clone();
        let has_target = pasted.target.is_some();
        let target = self.set.active_id().filter(|_| into_active);
        let id = match target {
            Some(id) => {
                if let Some(tab) = self.set.tab_mut(id) {
                    // A paste is what change marks compare against (Q3).
                    tab.set_original(Some(pasted.request.clone()));
                    tab.set_request(pasted.request);
                    // A curl URL names the target; a raw request's target is
                    // only guessed from `Host`, so a target the user already
                    // set wins.
                    let explicit = pasted.format == PasteFormat::Curl;
                    if pasted.target.is_some() && (explicit || tab.target().is_none()) {
                        tab.set_target(pasted.target);
                    }
                    if pasted.hints.follow_redirects {
                        tab.options_mut().follow_redirects = RedirectPolicy::Always;
                    }
                    if let Some(n) = pasted.hints.max_redirects {
                        tab.options_mut().max_redirects = n;
                    }
                }
                self.target_edit = None;
                self.refresh(id);
                id
            }
            None => self.open(pasted.into_tab()),
        };
        if let Some(ui) = self.tabs.get_mut(&id) {
            ui.edited = true;
        }
        self.panes.set_focus(REQUEST);
        let tab_has_target = self.set.tab(id).is_some_and(|t| t.target().is_some());
        if !has_target && !tab_has_target {
            self.start_target_edit();
        }
        if let Some(first) = warnings.first() {
            let more = warnings.len() - 1;
            // The count goes first so a long warning cannot cut it off.
            let text = if more == 0 {
                first.clone()
            } else {
                format!("(+{more} more) {first}")
            };
            cx.toast(display_text(&text, TOAST_CELLS), ToastLevel::Warn);
        } else if !has_target && !tab_has_target {
            cx.toast(format!("Pasted {what} · set the target"), ToastLevel::Warn);
        } else {
            cx.toast_keys(pasted_toast(what), ToastLevel::Success);
        }
        true
    }

    // ---- modals -----------------------------------------------------------

    fn handle_modal(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        match modal {
            Modal::Rename { tab, input } => {
                let tab = *tab;
                // Ctrl+W is bound to Close tab; here it deletes a word.
                if *action == Action::RecastCloseTab {
                    input.delete_word_back();
                    return;
                }
                match input.handle(action) {
                    InputOutcome::Commit => {
                        let name = input.text().trim().to_owned();
                        // Committing the request line unchanged keeps the
                        // title following the request.
                        let keep_auto = self
                            .set
                            .tab(tab)
                            .is_some_and(|t| !t.has_custom_title() && t.auto_title() == name);
                        let name = (!keep_auto).then_some(name);
                        self.set.rename(tab, name);
                        self.modal = None;
                    }
                    InputOutcome::Cancel => self.modal = None,
                    InputOutcome::Edited | InputOutcome::Ignored => {}
                }
            }
            Modal::Method { tab, input } => {
                let tab = *tab;
                // Ctrl+W is bound to Close tab; here it deletes a word.
                if *action == Action::RecastCloseTab {
                    input.delete_word_back();
                    return;
                }
                match input.handle(action) {
                    InputOutcome::Commit => {
                        let method = input.text().trim().to_owned();
                        // The tab the field was opened for, and only while
                        // it is still the one shown; a refusal keeps the
                        // field open with what was typed.
                        if self.set.active_id() != Some(tab)
                            || self.set_method(method.as_bytes(), cx)
                        {
                            self.modal = None;
                        }
                    }
                    InputOutcome::Cancel => self.modal = None,
                    InputOutcome::Edited | InputOutcome::Ignored => {}
                }
            }
            Modal::PasteAsTab => match action {
                Action::Paste(text) => {
                    let text = text.clone();
                    self.modal = None;
                    if !self.smart_paste(&text, false, cx) {
                        cx.toast(NOT_PASTED, ToastLevel::Warn);
                    }
                }
                Action::Cancel => self.modal = None,
                _ => {}
            },
        }
    }

    /// Copy as curl / Copy URL / Copy as HTTP request of the shown request
    /// (`action` says which).
    fn copy(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(tab) = self.set.active() else {
            cx.toast("No Recast tab to copy", ToastLevel::Info);
            return;
        };
        let request = tab.request();
        if *action == Action::CopyAsHttp {
            cx.request(AppRequest::Copy {
                text: String::from_utf8_lossy(request.as_bytes()).into_owned(),
                what: "HTTP request",
            });
            return;
        }
        let Some(target) = tab.target() else {
            cx.toast("Set the target first · it names the URL", ToastLevel::Info);
            return;
        };
        let (text, what) = if *action == Action::CopyAsCurl {
            (to_curl(request, target), "curl command")
        } else {
            let path = request
                .request_line()
                .and_then(|l| l.target)
                .map(|t| request.span_text(t).into_owned())
                .filter(|p| p.starts_with('/'))
                .unwrap_or_else(|| "/".to_owned());
            (format!("{target}{path}"), "URL")
        };
        cx.request(AppRequest::Copy { text, what });
    }

    /// The history entry (0-based) behind `tab`'s shown response, if any.
    fn response_index(tab: &RecastTab) -> Option<usize> {
        let item = tab.response_item()?;
        tab.history().iter().position(|h| std::ptr::eq(h, item))
    }

    /// The attempt (0-based) of tab `id` that is Scry's anchor A, if any.
    pub(crate) fn anchor_attempt(&self, id: TabId) -> Option<usize> {
        self.scry_anchor.filter(|(t, _)| *t == id).map(|(_, i)| i)
    }

    /// True if tab `id` holds Scry's anchor A and is not the tab shown.
    pub(crate) fn holds_anchor_elsewhere(&self, id: TabId) -> bool {
        self.scry_anchor.is_some_and(|(t, _)| t == id) && self.set.active_id() != Some(id)
    }

    /// True if `tab` shows the entry that is Scry's anchor A.
    pub(crate) fn shows_anchor(&self, tab: &RecastTab) -> bool {
        self.scry_anchor
            .is_some_and(|(id, i)| id == tab.id() && Self::response_index(tab) == Some(i))
    }

    /// The pane whose editor last drew at the cell of `at`.
    fn pane_at(&self, at: &MouseAt) -> Option<usize> {
        if let Some(HitTarget::Pane { pane, .. }) = at.target {
            return (pane < 2).then_some(pane);
        }
        let (_, ui) = self.active_ui()?;
        let p = ratatui::layout::Position::new(at.column, at.row);
        ui.views
            .iter()
            .position(|v| v.is_some_and(|v| v.area.contains(p)))
    }
}

/// What the app knows about the Recast tab: its title, keymap context,
/// `[layout.recast]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    // What creates the first request from inside the empty tool.
    const BENCH_HINTS: &[Hint] = &[
        Hint::new(Action::RecastNewTab, "new request"),
        Hint::new(Action::RecastPasteAsTab, "paste a request"),
    ];
    use crate::action::Action;
    use crate::action::Category;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::tools::descriptor::{BenchEntry, GoList, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        // Pure navigation (user decision 2026-11-27): the tabs, the active
        // one and its state stay; a blank item is `recast.tab_new`.
        PaletteEntry::new(GoList::Pages, 0, "Recast", Action::SwitchToRecast),
        PaletteEntry::new(GoList::Place, 0, "Recast", Action::SwitchToRecast),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Recast"),
        keymap_context: Some(Context::Recast),
        layout_key: Cow::Borrowed("recast"),
        category: Some(Category::Recast),
        settings_section: Some(SectionId::Editors),
        lens: Cow::Borrowed(&[]),
        bench: Some(BenchEntry::new(
            "Recast is empty",
            "Requests you send here with {recast.send_to}, or start from scratch.",
            BENCH_HINTS,
        )),
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Recast {
    fn id(&self) -> ToolId {
        ToolId::Recast
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    // Resizable splits: boundary 0 is request | response (the `PaneSet`);
    // boundary 1 is response | Cast Settings (recast.md §C.1), a
    // `SplitPct` of the response's share, persisted as a third number in
    // `[layout.recast]`.

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // Focus as logic, not as drawn: an overlay of the app hides the
        // focus mark, never the keys' place.
        let cx = tree::TreeCx {
            show_focus: true,
            scope_enforced: true,
            points_key: None,
            // The page's nodes are there while it is drawn, and at once
            // when the list takes the keys (the focus must have a node).
            page: self.list.shown || self.list.has_keys(),
            rail: self.list.on_rail,
            one: self.one,
        };
        let built = tree::build(self, &cx);
        crate::dispatch::LensTree::from_window(built.spec, built.resolve)
    }

    fn selected_row(&self) -> Option<hexe_core::tree::NodeId> {
        let id = self.set.active_id().filter(|_| self.list.shown)?;
        Some(tree::tab_row(id, self.list.on_rail))
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        // An empty Recast has nothing to list: the places stay.
        (!self.list.places && !self.set.is_empty()).then(|| crate::shell::bars::SidePage {
            entries: tabs::RAIL_ENTRIES.to_vec(),
        })
    }

    fn side_entry(
        &self,
        id: &str,
        _at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        tabs::rail_entry(self, id, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.modal.is_some() || self.group_dialog.is_some() || self.settings.dialog.is_some() {
            return false;
        }
        self.focus_list();
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a super::RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        tabs::rail_item(self, id, node, view, cx)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let modal = self.active_ui().filter(|_| pane == REQUEST);
        let mut chain = match (modal, self.panes.specs().get(pane)) {
            (Some((_, ui)), _) => crate::ui::roles::message::vim::contexts(&ui.request).to_vec(),
            (None, Some(spec)) => vec![spec.context],
            (None, None) => Vec::new(),
        };
        chain.extend(self.tool_context());
        chain
    }

    fn focus_chain(&self) -> Vec<Context> {
        if let Some(d) = &self.group_dialog {
            return if d.typing() {
                vec![Context::TextInput, Context::Recast]
            } else {
                vec![Context::RecastGroup, Context::Recast]
            };
        }
        if let Some(chain) = self.settings_chain() {
            return chain;
        }
        match &self.modal {
            Some(Modal::Rename { .. } | Modal::Method { .. }) => {
                vec![Context::TextInput, Context::Recast]
            }
            Some(_) => vec![Context::Recast],
            None if self.target_edit.is_some() => vec![Context::TextInput, Context::Recast],
            None if self.list.has_keys() => self.list_chain().unwrap_or_default(),
            // A find field of the focused pane's bottom bar has the keys.
            None if self.find_typing() => vec![Context::TextInput, Context::Recast],
            None => self.pane_chain(self.panes.focus()),
        }
    }

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        if self.modal.is_some() || self.target_edit.is_some() || self.list.has_keys() {
            return None;
        }
        let (_, ui) = self.active_ui()?;
        let (editor, context, stem) = match self.panes.focus() {
            REQUEST => (&ui.request, EditorContext::Recast, "recast-request"),
            // The Render view hides the response editor.
            RESPONSE if self.render.rendering() => return None,
            RESPONSE => (&ui.response, EditorContext::Other, "recast-response"),
            _ => return None,
        };
        Some(super::FocusedEditor {
            editor,
            context,
            stem,
        })
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        let finding = !self.list.has_keys() && self.find_typing();
        if let Some(d) = &mut self.group_dialog {
            return d.text_field();
        }
        if let Some(d) = &mut self.settings.dialog {
            use crate::tools::cast_settings::Dialog;
            return Some(match d {
                Dialog::Edit(e) => TextField::from(&mut e.input),
                Dialog::Transmute(p) => TextField::new(&mut p.filter, help::SEARCH),
                Dialog::Value(v) => TextField::from(&mut v.input),
            });
        }
        match &mut self.modal {
            Some(Modal::Rename { input, .. } | Modal::Method { input, .. }) => {
                return Some(input.into())
            }
            Some(Modal::PasteAsTab) => return None,
            None => {}
        }
        if let Some(input) = &mut self.target_edit {
            return Some(TextField::new(input, help::TARGET));
        }
        if self.list.typing {
            return Some(TextField::new(&mut self.list.search, help::SEARCH));
        }
        if !finding {
            return None;
        }
        self.find.get_mut(self.panes.focus())?.text_field()
    }

    fn focused_title(&self) -> &'static str {
        if self.group_dialog.is_some() {
            return "Group";
        }
        if self.settings.dialog.is_some() || self.settings.focused {
            return "Cast Settings";
        }
        match &self.modal {
            Some(m) => m.title(),
            None if self.target_edit.is_some() => "Target",
            None => PANES.get(self.panes.focus()).map_or("", |s| s.title),
        }
    }

    fn hints(&self) -> &'static [Hint] {
        if self.settings.value_edit().is_some() {
            return settings::VALUE_HINTS;
        }
        if self.modal.is_some() || self.settings.dialog.is_some() || self.group_dialog.is_some() {
            return &[];
        }
        if self.settings.focused {
            return settings::HINTS;
        }
        if self.target_edit.is_some() {
            return TARGET_HINTS;
        }
        let Some((tab, ui)) = self.active_ui() else {
            return NO_TAB_HINTS;
        };
        if tab.is_sending() {
            return SENDING_HINTS;
        }
        // `M-Up expand` leads while the focused editor has a selection.
        match self.panes.focus() {
            RESPONSE if self.render.rendering() => RENDERING_HINTS,
            RESPONSE if ui.response.selection().is_some() => RESPONSE_SELECTION_HINTS,
            RESPONSE => RESPONSE_HINTS,
            _ if ui.request.selection().is_some() => REQUEST_SELECTION_HINTS,
            // A stale Content-Length with the fix on cast off (C5).
            _ if !tab.options().update_content_length
                && shown_mismatch(ui.request.message()).is_some() =>
            {
                REQUEST_LENGTH_HINTS
            }
            _ => REQUEST_HINTS,
        }
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        if pane == crate::tools::cast_settings::render::PANE {
            self.settings.focused = self.settings.open;
            if self.settings.open {
                self.leave_list();
            }
            return self.settings.open;
        }
        // Leaving a value's field writes it back; a refusal keeps it open.
        if !self.leave_value() {
            return false;
        }
        self.settings.focused = false;
        self.leave_list();
        self.panes.set_focus(pane)
    }

    /// With Cast Settings open, Tab runs request → response → Cast
    /// Settings, so the rail (U5) takes focus only after the pane, and
    /// before the request with `Shift+Tab` (the U6 merge: with the rail
    /// beside Recast, Tab skipped Cast Settings).
    fn focus_at_edge(&self, forward: bool) -> bool {
        if !self.settings.open {
            let n = self.panes.specs().len();
            return if forward {
                self.panes.focus() + 1 >= n
            } else {
                self.panes.focus() == 0
            };
        }
        if forward {
            self.settings.focused
        } else {
            !self.settings.focused && self.panes.focus() == REQUEST
        }
    }

    fn focus_edge(&mut self, first: bool) {
        if !first && self.settings.open {
            self.settings.focused = true;
            return;
        }
        let n = self.panes.specs().len();
        let pane = if first { 0 } else { n.saturating_sub(1) };
        let _ = self.focus_pane(pane);
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if pane == crate::tools::cast_settings::render::PANE {
            let s = i64::try_from(self.settings.scroll).unwrap_or(0) + i64::from(delta);
            self.settings.scroll = usize::try_from(s.max(0)).unwrap_or(0);
            return;
        }
        let Some(id) = self.set.active_id() else {
            self.panes.scroll_by(pane, delta);
            return;
        };
        if pane == RESPONSE && self.render.rendering() {
            self.render.wheel(delta, wheel);
            return;
        }
        if pane == REQUEST && self.brief_shown() {
            let lines = self.brief_line_count(id);
            super::peek::scroll_lines(&mut self.req_scroll, delta, lines);
            return;
        }
        if let Some(ui) = self.tabs.get_mut(&id) {
            ui.editor_mut(pane).handle(wheel);
        }
    }

    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        if self.modal.is_some() {
            return;
        }
        // A tab label: that tab becomes the one the menu acts on.
        if let Some(HitTarget::Label { press, .. }) = &at.target {
            if let Action::RecastSelectTab(i) = **press {
                if let Some(id) = self.set.tabs().get(i).map(RecastTab::id) {
                    self.set.activate(id);
                }
            }
            return;
        }
        let Some(pane) = self.pane_at(at) else {
            return;
        };
        if self.target_edit.is_some() {
            return;
        }
        if let Some(ui) = self.set.active_id().and_then(|id| self.tabs.get_mut(&id)) {
            ui.editor_mut(pane).point_at(at.column, at.row);
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if let MenuTarget::Pointer(MouseAt {
            target: Some(HitTarget::Label { press, .. }),
            ..
        }) = at
        {
            // A tab label; the bar's cast spot (also a label, QA-1843) has
            // no menu.
            return matches!(**press, Action::RecastSelectTab(_)).then(|| self.tab_menu());
        }
        // The target bar, `+`, `‹ ›` and the status bar have no menu.
        if let MenuTarget::Pointer(p) = at {
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        let Some((tab, ui)) = self.active_ui() else {
            return Some(Menu::new(vec![
                Item::new(Action::RecastNewTab).label("New tab").into(),
                Item::new(Action::RecastPasteAsTab).into(),
                Item::new(Action::RecastReopenTab)
                    .enabled_if(!self.closed.is_empty(), "none closed")
                    .into(),
            ]));
        };
        let pane = self.panes.focus();
        // E6: the Render view copies its own text, not the hidden editor's.
        if pane == RESPONSE && self.render.rendering() {
            let send = menu::send_entries(None);
            return Some(Menu::new(crate::render_view::menu_entries(
                &self.render,
                send,
            )));
        }
        let editor = if pane == RESPONSE {
            &ui.response
        } else {
            &ui.request
        };
        let mut entries = Vec::new();
        if pane == REQUEST {
            entries.push(
                Item::new(Action::CastRequest)
                    .enabled_if(!tab.is_sending(), "sending")
                    .into(),
            );
            // C5, next to Send where the bytes leave: only for requests a
            // length concerns (a body or a Content-Length), or with the
            // switch off (B7: on is the default, and the way back on must
            // be here), so a plain GET's menu stays short. The palette
            // always has both.
            let msg = editor.message();
            let auto = tab.options().update_content_length;
            if !auto || !msg.body().is_empty() || msg.header("content-length").is_some() {
                entries.extend([
                    Item::new(Action::FixContentLength)
                        .enabled_if(msg.content_length_mismatch().is_some(), "length matches")
                        .into(),
                    // QA-2918: the switch is `Auto length` with its state
                    // in words; the one-off edit above it is `Fix
                    // Content-Length now`. They read `Fix Content-Length`
                    // and `Fix length`, told apart by a tick alone.
                    Item::new(Action::RecastAutoContentLength)
                        .label(super::border::KEEP_LENGTH_ROW)
                        .checked(auto)
                        .note(if auto { "on" } else { "off" })
                        .into(),
                ]);
            }
            if let Some(first) = ui.plain.first() {
                entries.push(
                    Item::new(Action::RecastMakeVariable)
                        .note(format!("{{{{{}}}}}", display_text(first, 16)))
                        .into(),
                );
            }
            // K1: the method picker, the request's own method beside it.
            if let Some(method) = self.method() {
                let shown = crate::ui::escape::escaped_text(&String::from_utf8_lossy(method));
                entries.push(Entry::Submenu(
                    menu::Submenu::new("Change method", self.method_entries())
                        .note(ellipsize(&shown, 10)),
                ));
            }
            entries.push(Entry::Separator);
        }
        if pane == RESPONSE && tab.response().is_some() {
            // E6: the decoded view, ticked while it is on.
            entries.extend(super::decoded::menu_entries(
                self.resp_decoded,
                self.resp_pretty,
            ));
        }
        entries.extend(menu::editor_entries(editor, None));
        if pane == REQUEST {
            let on = self.req_view == super::peek::MsgView::Pretty;
            super::decoded::add_pretty(&mut entries, on);
        }
        if pane == REQUEST {
            menu::add_replay(&mut entries);
        }
        menu::add_save_request(&mut entries, None);
        // E7: this side's parts, to a file.
        crate::action::SaveCmd::add_to(&mut entries, pane == RESPONSE);
        if pane == RESPONSE {
            // Scry: mark this response as A, or compare it with A.
            let has = Self::response_index(tab).is_some();
            let anchored = self.shows_anchor(tab);
            entries.push(Entry::Separator);
            entries.push(
                Item::new(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Anchor))
                    .label(if anchored {
                        "Clear anchor A"
                    } else {
                        "Mark response as A"
                    })
                    .enabled_if(has, "no response")
                    .into(),
            );
            let why = if self.scry_anchor.is_none() {
                "no anchor A"
            } else {
                "this is A"
            };
            entries.push(
                Item::new(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare))
                    .label("Compare with A")
                    .enabled_if(has && self.scry_anchor.is_some() && !anchored, why)
                    .into(),
            );
        }
        // TAGS: the attempt shown, wherever the click was.
        let why = crate::tools::Sources::no_tag_target(self);
        entries.push(
            Item::new(Action::Tag(crate::tags::TagCmd::Edit))
                .label("Tag this attempt…")
                .enabled_if(why.is_none(), "not cast yet")
                .into(),
        );
        // Q4 (recast.md §D.2): the selection's Cast Settings verbs.
        if editor.selection().is_some() {
            use crate::action::CastSettingsCmd as Cs;
            entries.push(Entry::Separator);
            entries.push(
                Item::new(Action::CastSettings(Cs::EditDecoded))
                    .label("Edit decoded…")
                    .enabled_if(pane == REQUEST, "a response cannot be edited")
                    .into(),
            );
            entries.push(
                Item::new(Action::CastSettings(Cs::Transmute))
                    .label("Transmute selection…")
                    .into(),
            );
            entries.push(Item::new(Action::CastSettings(Cs::CopyDecoded)).into());
        }
        let menu = Menu::new(entries);
        Some(match editor.caret_cell() {
            Some(p) => menu.at(p),
            None => menu,
        })
    }

    fn on_layout(&mut self, hits: &HitMap, index: super::tab::TabId) -> bool {
        self.one = hits.notes_for(index).any(|(slot, n)| {
            matches!(n, LayoutNote::Area(r)
                if slot == super::PANES_AREA_NOTE && self.layout.one_in(r))
        });
        self.list_layout(hits);
        self.sync_find();
        let Some(id) = self.set.active_id() else {
            return false;
        };
        let Some(ui) = self.tabs.get_mut(&id) else {
            return false;
        };
        // A pane whose editor area moved (a response arrived, the layout
        // changed) is drawn once more, so what the frame names from the
        // editor's geometry (insertion points, the tutorial's body line and
        // change marks) matches the cells on screen.
        let mut moved = false;
        for (slot, note) in hits.notes_for(index) {
            if let LayoutNote::Editor(view) = note {
                match slot {
                    REQUEST => {
                        ui.request.set_view(view);
                    }
                    RESPONSE => {
                        ui.response.set_view(view);
                    }
                    _ => continue,
                }
                if let Some(v) = ui.views.get_mut(slot) {
                    moved |= v.as_ref().is_none_or(|old| old.area != view.area);
                    *v = Some(view);
                }
            }
        }
        // The bottom bars' hits follow whatever changed the bytes since
        // (an edit, undo, a cast, another attempt).
        let [req_find, resp_find] = &mut self.find;
        moved |= req_find.sync(&mut FindSubject::of(&mut ui.request));
        moved |= resp_find.sync(&mut FindSubject::of(&mut ui.response));
        moved
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        if let EngineNotice::Apprentice(_) = notice {
            self.apply_names(cx);
            return;
        }
        if let EngineNotice::RecastTemplate { request, result } = notice {
            self.on_template(*request, result, cx);
            self.arm_tick(cx.now());
            self.note_change(cx);
            self.sync_render(cx);
            return;
        }
        if let EngineNotice::Transmuted { request, result } = notice {
            self.on_transmuted(*request, result, cx);
            return;
        }
        if let EngineNotice::RecastSearch {
            request,
            hits,
            done,
        } = notice
        {
            self.on_search(*request, hits, *done);
            return;
        }
        // F5: what the bottom bars asked for (a find, a replace). An answer
        // about a tab left since is of no use: the bars forgot its request.
        if let EngineNotice::Find { .. } = notice {
            self.sync_find();
            let Some(id) = self.set.active_id() else {
                return;
            };
            let Some(ui) = self.tabs.get_mut(&id) else {
                return;
            };
            let [req_find, resp_find] = &mut self.find;
            let before = ui.request.revision();
            req_find.on_engine(notice, &mut FindSubject::of(&mut ui.request));
            resp_find.on_engine(notice, &mut FindSubject::of(&mut ui.response));
            if ui.request.revision() != before {
                self.commit_edit(id);
            }
            self.note_change(cx);
            return;
        }
        // E6: the decoded view a tab's response viewer asked for.
        if let EngineNotice::DecodedView { request, view } = notice {
            for ui in self.tabs.values_mut() {
                if ui.decoded.on_decoded(
                    *request,
                    view.as_deref(),
                    Some(&mut ui.response),
                    usize::MAX,
                ) {
                    break;
                }
            }
            return;
        }
        if let EngineNotice::HistoryRecord { request, result } = notice {
            if self.read_back_done(*request, result) {
                self.sync_render(cx);
            }
            return;
        }
        if let EngineNotice::Recast(event) = notice {
            // A send or a history step may replace the request's bytes.
            self.brief_lines.clear();
            self.on_recast(event, cx);
            self.sync_settings(cx);
            self.sync_marks();
            // A large response opens with region-only colours and is
            // highlighted in the background: the timer delivers it.
            self.arm_tick(cx.now());
            self.note_change(cx);
            self.sync_render(cx);
        }
        self.render.on_engine(notice);
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        self.note_change(cx);
        if matches!(
            request,
            AppRequest::SendToRecast { .. }
                | AppRequest::OpenExchange(_)
                | AppRequest::SendToRecastAs { .. }
                | AppRequest::SendFromBrowser {
                    tool: crate::engine::bridge::SendTool::Recast,
                    ..
                }
        ) {
            self.close_value(cx);
        }
        match request {
            AppRequest::SendToRecast { request, target } => {
                let id = self.open(RecastTab::from_message(request.clone(), target.clone()));
                self.panes.set_focus(REQUEST);
                self.arm_tick(cx.now());
                cx.toast_keys(sent_toast(id), ToastLevel::Success);
                true
            }
            AppRequest::OpenExchange(x) => {
                let mut tab = RecastTab::from_message(x.request.clone(), x.target.clone())
                    .with_answer(x.at, x.response.clone(), x.elapsed, x.row);
                tab.rename(Some(x.title.clone()));
                self.open(tab);
                self.panes.set_focus(REQUEST);
                self.arm_tick(cx.now());
                true
            }
            AppRequest::SendFromBrowser { tool, prepared } => {
                if *tool != crate::engine::bridge::SendTool::Recast {
                    return false;
                }
                let tab =
                    RecastTab::from_message(prepared.request.clone(), prepared.target.clone());
                let id = self.open(tab);
                if let Some(ui) = self.tabs.get_mut(&id) {
                    ui.browser = Some(prepared.provenance.clone());
                }
                self.panes.set_focus(REQUEST);
                self.arm_tick(cx.now());
                cx.toast(
                    format!("Recast #{} · from the browser · not sent", id.0),
                    ToastLevel::Info,
                );
                true
            }
            AppRequest::SendToRecastAs {
                request,
                target,
                title,
                caution,
            } => {
                let mut tab = RecastTab::from_message(request.clone(), target.clone());
                tab.rename(Some(title.clone()));
                let id = self.open(tab);
                self.panes.set_focus(REQUEST);
                self.arm_tick(cx.now());
                cx.toast(format!("Recast #{} · {caution}", id.0), ToastLevel::Info);
                true
            }
            // TAGS: the tab just opened is active.
            AppRequest::OriginTags(tags) => {
                let id = self.set.active_id();
                if let Some(tab) = id.and_then(|id| self.set.tab_mut(id)) {
                    tab.set_tags(tags.clone());
                }
                true
            }
            AppRequest::Retagged { from, to } => {
                let ids: Vec<TabId> = self.set.tabs().iter().map(RecastTab::id).collect();
                for id in ids {
                    let Some(tab) = self.set.tab_mut(id) else {
                        continue;
                    };
                    if tab.tags().contains(from) {
                        let mut tags = tab.tags().to_vec();
                        tags.retain(|t| t != from);
                        tags.extend(to.clone());
                        tab.set_tags(tags);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let handled = self.handle_any(action, cx);
        // P4: an open find goes to the tab shown now; F14: so do the tab
        // search's matches.
        self.sync_find();
        self.sync_found();
        handled
    }

    fn render(
        &self,
        index: super::tab::TabId,
        area: ratatui::layout::Rect,
        frame: &mut ratatui::Frame,
        hits: &mut crate::hit::HitMap,
        cx: &super::RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl Recast {
    /// [`ToolView::handle`] without the search marks' sync.
    fn handle_any(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if let Some(h) = self.value_step(action, cx) {
            self.note_change(cx);
            self.sync_marks();
            return h;
        }
        if self.tab_to_list(action) {
            return Handled::Yes;
        }
        // The list's keys come before the panes' (Cast Settings takes
        // Tab for itself); a dialog keeps its own inside `list_action`.
        if let Some(h) = self.list_action(action, cx) {
            self.arm_tick(cx.now());
            self.note_change(cx);
            self.sync_render(cx);
            self.sync_settings(cx);
            self.sync_marks();
            return h;
        }
        if let Some(h) = self.group_action(action, cx) {
            self.note_change(cx);
            self.sync_marks();
            return h;
        }
        if let Some(h) = self.settings_action(action, cx) {
            self.note_change(cx);
            self.sync_settings(cx);
            return h;
        }
        if let Some(h) = self.find_action(action, cx) {
            self.note_change(cx);
            self.sync_marks();
            return h;
        }
        if let Some(h) = self.view_action(action, cx) {
            return h;
        }
        if let Some(h) = self.render_action(action, cx) {
            return h;
        }
        let before = self.set.len();
        let handled = self.handle_action(action, cx);
        // A tab opened or closed under a search: its rows are asked again.
        if before != self.set.len() {
            self.search_again(cx);
        }
        self.arm_tick(cx.now());
        if handled != Handled::No {
            self.note_change(cx);
        }
        self.sync_render(cx);
        self.sync_settings(cx);
        self.sync_marks();
        handled
    }
}

/// The history rows of an attempt: one per exchange, redirects included.
fn rows_of(item: &hexe_core::recast::HistoryItem) -> Vec<hexe_core::history::HistoryId> {
    let rows = item.history_rows.iter().copied();
    rows.map(hexe_core::history::HistoryId).collect()
}

impl crate::tools::Sources for Recast {
    fn render_source(&self) -> Option<crate::render_view::RenderSource> {
        if self.modal.is_some() || self.target_edit.is_some() || self.panes.focus() != RESPONSE {
            return None;
        }
        self.render.source()
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // QA-1244: a param / cookie / value token selected in the request
        // editor is pivotable as its own graph node. Recast has no history row,
        // so only a resolvable selection yields a node.
        if self.modal.is_some() || self.target_edit.is_some() || self.panes.focus() != REQUEST {
            return None;
        }
        let (_, ui) = self.active_ui()?;
        let span = ui.request.selection()?;
        hexe_core::graph::node_for_selection(ui.request.message(), span)
            .map(hexe_core::graph::view::EntityRef::from_node)
    }

    fn tag_target(&self) -> Option<crate::tags::TagTarget> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        let tab = self.set.active()?;
        let ids = rows_of(tab.response_item()?);
        (!ids.is_empty()).then(|| crate::tags::TagTarget {
            ids,
            title: format!("Recast {}", tab.title()),
        })
    }

    fn no_tag_target(&self) -> Option<&'static str> {
        if self.tag_target().is_some() {
            return None;
        }
        // A param or a cookie selected in the request is the Map's to tag.
        if self.graph_node().is_some() {
            return None;
        }
        Some(match self.set.active() {
            None => "No request here · open a tab first",
            Some(t) if t.response_item().is_none() => "Cast it first · a sent request takes tags",
            Some(_) => "This attempt is not in the history · cast it again",
        })
    }

    fn graph_selection(&self) -> Option<super::GraphSelection> {
        // EG5 (spec P3): resolved against the world off the UI thread: the
        // param of the tab's endpoint when that request was sent there, else
        // (a URL never sent) the whole-project name.
        if self.modal.is_some() || self.target_edit.is_some() || self.panes.focus() != REQUEST {
            return None;
        }
        let (tab, ui) = self.active_ui()?;
        let span = ui.request.selection()?;
        let target = tab.target().map(|t| (t.host.clone(), t.port));
        super::GraphSelection::of(ui.request.message(), span, target)
    }

    fn insertion_host(&mut self) -> Option<(super::PointsOn, &mut Editor)> {
        // Insertion mode attaches only to the request pane (M6).
        if self.dialog_open() || self.target_edit.is_some() || self.panes.focus() != REQUEST {
            return None;
        }
        // QA-1724: the brief view does not draw the editor, so its points
        // would be invisible (and unclickable): the mode shows raw bytes.
        if self.brief_shown() {
            self.set_req_view(super::peek::MsgView::Raw);
        }
        // The mode's keys are the request's: the tab list, Cast Settings and
        // the find field give them up.
        self.leave_list();
        self.settings.focused = false;
        self.find[REQUEST].rest();
        let id = self.set.active_id()?;
        let ui = self.tabs.get_mut(&id)?;
        Some((super::PointsOn::Tab(id), &mut ui.request))
    }

    fn points_shown(&self) -> Option<super::PointsOn> {
        let typing = self.dialog_open() || self.target_edit.is_some() || self.find_typing();
        let beside = self.list.has_keys() || self.settings.focused;
        if typing || beside || self.panes.focus() != REQUEST || self.brief_shown() {
            return None;
        }
        self.set.active_id().map(super::PointsOn::Tab)
    }

    fn points_editor(&mut self, on: super::PointsOn) -> Option<&mut Editor> {
        let super::PointsOn::Tab(id) = on else {
            return None;
        };
        self.tabs.get_mut(&id).map(|ui| &mut ui.request)
    }

    fn insertion_target(&self) -> Option<hexe_core::net::Target> {
        let (tab, _) = self.active_ui()?;
        tab.target().cloned()
    }

    fn quick_cast_source(&self) -> Result<super::QuickCastSource, &'static str> {
        // The request pane only (QC1), the editor `focused_editor` reports.
        if self.modal.is_some() || self.target_edit.is_some() || self.panes.focus() != REQUEST {
            return Err(super::QUICK_CAST_NO_REQUEST);
        }
        let (tab, ui) = self.active_ui().ok_or(super::QUICK_CAST_NO_REQUEST)?;
        super::QuickCastSource::from_editor(&ui.request, tab.target().cloned()).map_err(|why| {
            if why == super::QUICK_CAST_NO_TARGET {
                super::QUICK_CAST_NO_TARGET_RECAST
            } else {
                why
            }
        })
    }

    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        // H3 UX #4: the tab's response from any pane; the request side
        // falls back to the focused editor (selection or message).
        if part != super::ComparePart::Response || self.modal.is_some() {
            return None;
        }
        let tab = self.set.active()?;
        let response = tab.response().filter(|r| !r.is_empty())?;
        Some(super::CompareSource {
            bytes: response.clone(),
            label: format!("Recast #{} › Response", tab.id().0),
            origin: None,
            pasted: false,
        })
    }

    fn scry_source(&self) -> Option<crate::scry::ScryItem> {
        // The shown history entry's final exchange (redirects followed);
        // a draft that was never sent has no response to compare.
        if self.modal.is_some() {
            return None;
        }
        let tab = self.set.active()?;
        let title = display_text(&tab.title(), 24);
        let Some(index) = Self::response_index(tab) else {
            return Some(crate::scry::ScryItem {
                label: format!("Recast {title} · draft"),
                request: Some(tab.request().clone()),
                response: None,
                key: None,
            });
        };
        let item = tab.history().get(index)?;
        let (_, request, response) = item.final_exchange();
        let response = response.filter(|r| !r.is_empty()).cloned();
        let status = response
            .as_ref()
            .and_then(HttpMessage::status_code)
            .map_or_else(|| "no response".to_owned(), |c| c.to_string());
        Some(crate::scry::ScryItem {
            label: format!("Recast {title} · #{} · {status}", index + 1),
            request: Some(request.clone()),
            response,
            key: Some(format!("recast:{}:{index}", tab.id().0)),
        })
    }

    fn scry_anchor_changed(&mut self, key: Option<&str>) {
        self.scry_anchor = key.and_then(|k| {
            let mut parts = k.strip_prefix("recast:")?.split(':');
            let tab = parts.next()?.parse().ok()?;
            let index = parts.next()?.parse().ok()?;
            Some((TabId(tab), index))
        });
    }

    fn no_response_toast(&self) -> &'static str {
        "No response yet · send the request first"
    }

    fn settle_field(&mut self, cx: &mut ToolCx) -> bool {
        // P-DE-13: a value edited in its Cast Settings row.
        self.settle_value(cx)
    }

    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // E7: the active tab's request as it stands and the shown response.
        let tab = self.set.active()?;
        // With its length as a cast would send it (Auto length); switched
        // off, the request is saved as written.
        let request = hexe_core::recast::with_length_fix(tab.request(), tab.options());
        // The request target, for the suggested name (sanitised there).
        let url = request
            .as_bytes()
            .split(|b| *b == b'\r' || *b == b'\n')
            .next()
            .and_then(|line| line.split(|b| *b == b' ').nth(1))
            .map(|t| String::from_utf8_lossy(t).into_owned());
        Some(crate::app::save_file::SaveSource {
            https: tab
                .target()
                .is_some_and(|t| t.scheme == hexe_core::net::Scheme::Https),
            request: Some(request),
            response: tab.response().cloned(),
            url,
        })
    }

    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use super::findings::source::{self, FindingSource, SourceExchange};
        use hexe_core::findings::{OriginKind, Side};
        if self.modal.is_some() {
            return Err("dialog open");
        }
        let (tab, ui) = self.active_ui().ok_or(source::NO_SOURCE)?;
        let draft = ui.request.message();
        // §7: evidence is an exchange that happened. Pin the history entry
        // behind the shown response (the final hop when redirects were
        // followed), never the edited draft with a response it did not
        // produce; with nothing sent, the draft alone.
        let (target, request, response, as_sent) = match tab.response_item() {
            Some(item) => {
                let (target, request, response) = item.final_exchange();
                // Edited relative to what was sent first, not the final
                // hop: following redirects is not an edit.
                let as_sent = draft.as_bytes() != item.request.as_bytes();
                let response = response.filter(|r| !r.is_empty()).cloned();
                (target.clone(), request.clone(), response, as_sent)
            }
            None => {
                let target = tab.target().ok_or("no target")?.clone();
                (target, draft.clone(), None, false)
            }
        };
        if request.is_empty() {
            return Err("empty request");
        }
        // A selection is a highlight only over the pinned bytes.
        let highlight = match self.panes.focus() {
            REQUEST => source::selection_highlight(&ui.request, Side::Request, request.as_bytes()),
            RESPONSE => response.as_ref().and_then(|r| {
                source::selection_highlight(&ui.response, Side::Response, r.as_bytes())
            }),
            _ => None,
        };
        let src = FindingSource::new(
            SourceExchange::Bytes {
                request: request.clone(),
                response,
            },
            request.as_bytes(),
            target,
            OriginKind::Recast,
            format!("Recast #{}", tab.id().0),
        );
        Ok(src.with_highlight(highlight).with_as_sent(as_sent))
    }

    fn payload_note(&self) -> Option<String> {
        let id = self.set.active_id()?;
        Some(format!("Recast #{}", id.0))
    }
}

impl crate::tools::TutorialFacts for Recast {
    fn panes_stacked_at(&self, width: u16) -> bool {
        self.active_ui().is_some() && self.layout.stacks_at(width)
    }

    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        let Some((tab, ui)) = self.active_ui() else {
            return crate::tutorial::check::ToolFacts::default();
        };
        // Practice (Q7): a group cast's members with an attempt, and an
        // edit made through Cast Settings.
        let group_attempts = self.set.group_of(tab.id()).map(|g| {
            g.members()
                .iter()
                .filter(|m| self.set.tab(m.tab).is_some_and(|t| !t.history().is_empty()))
                .count()
        });
        // Practice (P0.2): an attempt left a `{{name}}` as typed, a later
        // one filled its variables and left none.
        let first_withheld = tab.history().iter().position(|i| !i.withheld.is_empty());
        let withheld_then_filled = first_withheld.is_some_and(|at| {
            tab.history()
                .iter()
                .skip(at + 1)
                .any(|i| i.withheld.is_empty() && i.variables_filled())
        });
        crate::tutorial::check::ToolFacts {
            withheld: tab.shown_item().map(|i| i.withheld.len()),
            withheld_then_filled,
            request: Some(ui.request.message().as_bytes().to_vec()),
            response: tab.response().map(|m| m.as_bytes().to_vec()),
            attempts: Some(tab.history().len()),
            attempt_shown: match tab.view() {
                HistoryView::Entry(i) => Some(i + 1),
                HistoryView::Draft => None,
            },
            group_attempts,
            edits_applied: if self.settings_edits > 0 {
                vec!["cast settings".to_owned()]
            } else {
                Vec::new()
            },
            ..crate::tutorial::check::ToolFacts::default()
        }
    }
}

impl crate::tools::Modal for Recast {
    fn modal_open(&self) -> bool {
        self.dialog_open()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        match self.asked.answer(id) {
            Some(Asked::Close(tab)) if confirmed => self.close(tab, cx),
            Some(Asked::CloseOthers(keep)) if confirmed => self.close_others(keep, cx),
            Some(Asked::CastGroupAnyway(group, targets)) if confirmed => {
                self.cast_group(Some((group, targets)), cx);
            }
            Some(Asked::DeleteGroup(group)) if confirmed => self.delete_group(group, cx),
            Some(Asked::FollowRedirect(tab, consent, accepted)) if confirmed => {
                let target = consent.target.clone();
                self.follow_confirmed(tab, &target, Some(consent), accepted, cx);
            }
            Some(Asked::FollowOutOfScope(tab, target, consent)) if confirmed => {
                self.follow_confirmed(tab, &target, consent, Some(target.clone()), cx);
            }
            Some(Asked::CastOutOfScope(tab, target)) if confirmed => {
                self.cast_out_of_scope(tab, target, false, cx);
            }
            _ => {}
        }
        self.note_change(cx);
    }

    fn on_dialog_extra(&mut self, id: DialogId, n: u8, cx: &mut ToolCx) {
        match self.asked.answer(id) {
            Some(Asked::CastOutOfScope(tab, target)) if n == crate::scope_gate::TURN_OFF_BUTTON => {
                self.cast_out_of_scope(tab, target, true, cx);
            }
            Some(Asked::FollowOutOfScope(tab, target, consent))
                if n == crate::scope_gate::TURN_OFF_BUTTON =>
            {
                cx.request(AppRequest::ScopeEnforcementOff);
                self.follow_confirmed(tab, &target, consent, Some(target.clone()), cx);
            }
            _ => {}
        }
        self.note_change(cx);
    }
}

impl crate::tools::Lifecycle for Recast {
    fn deadline(&self) -> Option<Instant> {
        [
            self.tick_due,
            self.save_due,
            self.name_due.values().map(|(t, _)| *t).min(),
            self.group_ui.deadline(),
            self.render.deadline(),
            self.settings.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn render_config(
        &mut self,
        enabled: bool,
        timeout: std::time::Duration,
        renderers: hexe_core::render::Choices,
        cx: &mut ToolCx,
    ) {
        self.render.configure(enabled, timeout, renderers, cx);
    }

    fn on_hide(&mut self, cx: &mut ToolCx) {
        self.render.on_hidden(cx);
    }

    fn on_reselect(&mut self) {
        // Recast picked on the rail that `← Places` brought back: its tab
        // list returns (real-app run 2026-12-21: the click did nothing).
        self.list.places = false;
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        // `← Places` holds until the view changes (§8.2).
        self.list.places = false;
        // R5 QA-543: re-render what a left tab cancelled.
        self.render.attach(cx);
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.render.on_tick(now, cx);
        if self.settings.deadline().is_some_and(|d| d <= now) {
            self.sync_settings(cx);
        }
        if self.save_due.is_some_and(|d| d <= now) {
            self.save_due = None;
            self.persist(cx, false);
        }
        if self.group_ui.deadline().is_some_and(|d| d <= now) {
            self.land_marks(now);
        }
        let due: Vec<(TabId, u8)> = self
            .name_due
            .iter()
            .filter(|(_, (t, _))| *t <= now)
            .map(|(id, (_, n))| (*id, *n))
            .collect();
        for (id, tries) in due {
            self.name_due.remove(&id);
            self.ask_name(id, tries, now, cx);
        }
        if self.tick_due.is_some_and(|d| d <= now) {
            for ui in self.tabs.values_mut() {
                ui.request.tick();
                ui.response.tick();
            }
            self.tick_due = None;
            self.arm_tick(now);
        }
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        self.render.attach(cx);
        let restored = cx.engine().and_then(|e| e.take_restored_recast());
        self.on_restored(restored, cx);
        self.sync_render(cx);
    }

    fn on_quit(&mut self, cx: &mut ToolCx) {
        self.persist(cx, true);
    }

    fn config_applied(&mut self, config: &std::sync::Arc<crate::config::Config>, _cx: &mut ToolCx) {
        self.url_template = config.settings.target.url_template;
        self.fold = config.settings.ui.fold_list();
        self.set_layout(config.settings.ui.recast_layout());
    }
}

impl Recast {
    /// Playtest E3: draws request and response in `layout` from the next
    /// frame: the `PaneSet`'s axis and whether it stacks when narrow
    /// follow it; the divider's share is kept.
    pub(crate) fn set_layout(&mut self, layout: layout::RecastLayout) {
        use layout::RecastLayout as L;
        self.layout = layout;
        let (axis, narrow_stack) = match layout {
            L::Auto => (Orientation::Cols, true),
            L::Side => (Orientation::Cols, false),
            L::Stacked | L::Single => (Orientation::Rows, true),
        };
        // A tab never turned already draws `Cols`: applying the default
        // leaves it unturned, so a config reload changes nothing there.
        if self.panes.orientation().unwrap_or(Orientation::Cols) != axis {
            self.panes.set_orientation(axis);
        }
        self.panes.set_narrow_stack(narrow_stack);
    }
}

impl crate::tools::LensData for Recast {
    fn space_tool_rows(&self) -> Vec<(Action, &'static str)> {
        // UX-03-08 #5: the tab menu (rename, duplicate, close…) first.
        let mut rows = vec![(Action::RecastTabMenu, "tab…")];
        rows.push((Action::Tag(crate::tags::TagCmd::Edit), "tag…"));
        rows.extend_from_slice(&crate::tools::SCRY_SPACE_ROWS);
        rows
    }

    fn context_line<'a>(
        &'a self,
        cx: &super::RenderCx,
    ) -> crate::shell::context_line::ContextLine<'a> {
        model::context_line(self, cx)
    }

    fn strip_row(&self) -> bool {
        true
    }

    fn recast_layout(&self) -> Option<layout::RecastLayout> {
        Some(self.layout)
    }

    fn set_recast_layout(&mut self, layout: layout::RecastLayout) {
        self.set_layout(layout);
    }
}

impl crate::tools::Resizable for Recast {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    fn split_ratio(&self) -> Vec<u16> {
        let mut v = self.panes.current_ratio();
        v.push(self.settings_split.pct());
        v
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        let n = self.panes.current_ratio().len();
        let _ = self.panes.set_ratio(ratio.get(..n).unwrap_or(ratio));
        if let Some(p) = ratio.get(n) {
            self.settings_split.apply(Some(*p));
        }
    }

    fn split_boundary_horizontal(&self, boundary: usize, area: Rect) -> bool {
        boundary == render::SETTINGS_BOUNDARY || self.panes.stacked_at(area)
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if boundary == render::SETTINGS_BOUNDARY {
            self.resize_settings(delta_cells, area);
        } else {
            self.panes.resize_boundary(boundary, delta_cells, area);
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        if self.settings.open && self.settings.focused {
            // Growing the pane shrinks the response above it.
            self.resize_settings(-delta_cells, area);
        } else {
            self.panes.resize_focused(delta_cells, area);
        }
    }

    // PL2: a hand-rolled layout, saved as its `orientation`/`ratio` pair.
    fn view_tree(&self, _view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        None
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    // E3: the arrangement is `[ui] recast_layout`; `[layout.recast]`
    // keeps the shares only (an old `orientation` there is not read).
    fn split_persist(&self) -> (Option<Orientation>, Option<Vec<u16>>) {
        let ratio = match (self.panes.ratio(), self.settings_split.value()) {
            (r, None) => r.map(<[u16]>::to_vec),
            (_, Some(p)) => Some(self.split_ratio().into_iter().take(2).chain([p]).collect()),
        };
        (None, ratio)
    }

    fn apply_split(&mut self, _orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        let n = self.panes.current_ratio().len();
        match ratio {
            Some(r) if r.len() == n + 1 => {
                self.panes.apply_layout(None, r.get(..n));
                self.settings_split.apply(r.get(n).copied());
            }
            r => self.panes.apply_layout(None, r),
        }
    }

    // E3: a turn picks the other fixed layout, through the layout action
    // (so it is saved as `[ui] recast_layout`).
    fn toggle_split(&mut self) {
        let stacked = self.layout == layout::RecastLayout::Stacked;
        self.set_layout(layout::RecastLayout::turned(stacked));
    }

    fn turn_command(&self, area: Option<Rect>) -> Option<crate::shell::quick_menu::ShellCmd> {
        let stacked = area.map_or(self.layout == layout::RecastLayout::Stacked, |a| {
            self.panes.stacked_at(a)
        });
        Some(layout::RecastLayout::turned(stacked).command())
    }

    fn reset_split(&mut self, boundary: usize) {
        if boundary == render::SETTINGS_BOUNDARY {
            self.settings_split.reset();
        } else {
            self.panes.reset_boundary(boundary);
        }
    }
}

impl crate::tools::Marks for Recast {
    fn bench_count(&self) -> usize {
        self.set.len()
    }

    fn marks_supported(&self) -> bool {
        // Q3: Mark rows over Recast's items (`shell.md` L22) groups the
        // marked ones; the shown item is the cursor.
        !self.set.is_empty()
            && self.modal.is_none()
            && self.group_dialog.is_none()
            && self.target_edit.is_none()
    }

    fn marked_count(&self) -> usize {
        self.marks.len()
    }

    fn mark(&mut self, cmd: super::MarkCmd) -> Option<String> {
        match cmd {
            super::MarkCmd::Toggle => self.mark_toggle(),
            super::MarkCmd::All => {
                self.marks = self.set.tabs().iter().map(RecastTab::id).collect();
            }
            super::MarkCmd::Clear => self.marks.clear(),
        }
        None
    }

    fn mark_advances(&self) -> bool {
        true
    }

    fn marked_menu(&self) -> Option<Menu> {
        let n = self.marks.len();
        if n == 0 {
            return None;
        }
        let s = if n == 1 { "" } else { "s" };
        let mut menu = Menu::new(vec![Item::new(Action::RecastGroup(
            group_actions::GroupCmd::GroupMarked,
        ))
        .label(format!("Group {n} item{s}…"))
        .into()]);
        menu.title = Some(format!("Act on {n} marked"));
        Some(menu)
    }
}

impl Recast {
    /// The tabs the engine restored at attach (V0), merged with any opened
    /// meanwhile.
    fn on_restored(&mut self, saved: Option<RecastSet>, cx: &mut ToolCx) {
        let Some(saved) = saved else {
            return;
        };
        if self.set.is_empty() {
            self.restore(saved);
            // What was just loaded needs no save.
            self.saved = Some(print_of(&self.set));
            self.save_due = None;
            return;
        }
        // Tabs opened while the engine started go after the saved ones.
        let mut merged = saved;
        for tab in self.set.tabs() {
            merged.open(tab.clone());
        }
        self.restore(merged);
        self.note_change(cx);
    }

    /// True while the Cast Settings pane is open.
    pub(crate) fn settings_open(&self) -> bool {
        self.settings.open
    }

    /// Shows attempt `index` of the active tab (the draft for `None`): a
    /// click in the attempts strip (Q2).
    fn history_select(&mut self, index: Option<usize>, cx: &mut ToolCx) {
        let Some(tab) = self.set.active_mut() else {
            cx.toast("No Recast tab yet", ToastLevel::Info);
            return;
        };
        let id = tab.id();
        if index.is_none() && !tab.has_draft() {
            return;
        }
        if tab.show(index) {
            self.target_edit = None;
            self.show_attempt(id);
        }
    }

    /// The user picked an attempt (or the draft) to look at: the last
    /// group cast's `not sent` state gives way to it (QA-1924: that state
    /// stands alone in the response pane, the attempts stay a click away).
    fn show_attempt(&mut self, id: TabId) {
        if let Some(ui) = self.tabs.get_mut(&id) {
            ui.not_sent = None;
        }
        self.refresh(id);
    }

    /// True while the request pane shows the read-only brief view (lens).
    pub(crate) fn brief_shown(&self) -> bool {
        self.req_view == super::peek::MsgView::Brief
    }

    /// The fold list of the brief view (`[ui] brief_fold_headers`).
    pub(crate) fn fold(&self) -> &hexe_core::http::brief::FoldList {
        &self.fold
    }

    /// Brief lines of the request scrolled away.
    pub(crate) fn req_scroll(&self) -> usize {
        self.req_scroll
    }

    /// Switches the request pane's view (U4). Hex is the editor's read-only
    /// hex mode; brief draws over the same bytes and never edits them.
    fn set_req_view(&mut self, view: super::peek::MsgView) {
        self.req_view = view;
        self.req_scroll = 0;
        self.brief_lines.clear();
        self.sync_request_views();
    }

    /// Puts every request editor in the request view, and (QA-1725) makes
    /// it read-only while the pane shows brief: the editor itself refuses
    /// any edit then, present or future, and [`Self::route_editor`] turns
    /// that refusal into the switch to raw. One place, no list of edits.
    fn sync_request_views(&mut self) {
        let view = self.req_view;
        let guard = self.brief_shown();
        for ui in self.tabs.values_mut() {
            sync_request_view(&mut ui.request, view, guard);
        }
    }

    /// Lens shell (U4): the view switch, and every action while the request
    /// shows the brief view. The brief is read-only: scrolling, Copy (the
    /// raw bytes it shows) and Enter (raw) work; anything that would edit
    /// switches to raw instead and says so, the key not applied.
    fn view_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        use super::peek::{BriefKey, MsgView};
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if let Action::View(crate::action::ViewCmd::Decoded) = action {
            self.set_decoded(!self.resp_decoded, cx);
            return Some(Handled::Yes);
        }
        if let Action::ResponseDecoded(on) = action {
            self.panes.set_focus(RESPONSE);
            self.set_decoded(*on, cx);
            return Some(Handled::Yes);
        }
        if let Action::MessageView { response, view } = action {
            self.panes
                .set_focus(if *response { RESPONSE } else { REQUEST });
            return self.view_action(&Action::View(*view), cx);
        }
        if let Action::View(cmd) = action {
            let view = MsgView::of(*cmd)?;
            // The response has raw, decoded, pretty and the render; brief
            // and hex are the request's whatever has the focus.
            let response = self.panes.focus() == RESPONSE
                && (view == MsgView::Pretty || (view == MsgView::Raw && self.resp_pretty));
            if response {
                self.set_resp_pretty(view == MsgView::Pretty && !self.resp_pretty, cx);
                return Some(Handled::Yes);
            }
            self.set_req_view(self.req_view.ask(view));
            if view == MsgView::Pretty {
                let ed = self
                    .set
                    .active_id()
                    .and_then(|id| self.tabs.get(&id))
                    .map(|ui| &ui.request);
                cx.toast(super::peek::pretty_toast(ed), ToastLevel::Info);
            }
            return Some(Handled::Yes);
        }
        if !self.brief_shown() || self.panes.focus() != REQUEST {
            return None;
        }
        let ui = self.set.active_id().and_then(|id| self.tabs.get(&id))?;
        match action {
            Action::Copy => {
                let bytes = super::brief::shown_bytes(ui.request.message(), &self.fold);
                cx.request(AppRequest::Copy {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    what: "brief view",
                });
                return Some(Handled::Yes);
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if at.target.as_ref().and_then(HitTarget::pane).map(|p| p.1) == Some(REQUEST) =>
            {
                return Some(Handled::Yes);
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. }
                if from.target.as_ref().and_then(HitTarget::pane).map(|p| p.1) == Some(REQUEST) =>
            {
                return Some(Handled::Yes);
            }
            _ => {}
        }
        match super::peek::brief_key(action) {
            BriefKey::Scroll(d) => {
                let lines = self
                    .set
                    .active_id()
                    .map_or(0, |id| self.brief_line_count(id));
                super::peek::scroll_lines(&mut self.req_scroll, d, lines);
                Some(Handled::Yes)
            }
            BriefKey::Raw => {
                self.set_req_view(MsgView::Raw);
                Some(Handled::Yes)
            }
            // Everything else goes the usual way: the request editor is
            // read-only while brief is shown, so an edit (any edit) is
            // refused by the editor and `route_editor` switches to raw
            // (QA-1725: structural, no list of edit actions here).
            BriefKey::Back | BriefKey::Other => None,
        }
    }

    /// The brief line count of tab `id`'s request (cached, QA-1727).
    fn brief_line_count(&mut self, id: TabId) -> usize {
        let Some(ui) = self.tabs.get(&id) else {
            return 0;
        };
        self.brief_lines
            .lines(id.0, 0, ui.request.message(), &self.fold)
    }

    /// The editor refused an edit as read-only: while brief is shown that
    /// is the brief guard (QA-1725), so the pane switches to raw and says
    /// so; the edit is not applied (the editor changed nothing).
    fn brief_refused(&mut self, pane: usize, cx: &mut ToolCx) -> bool {
        if pane != REQUEST || !self.brief_shown() {
            return false;
        }
        self.set_req_view(super::peek::MsgView::Raw);
        cx.toast(BRIEF_READ_ONLY, ToastLevel::Info);
        true
    }

    /// Shows the active tab's response (full) in the Render view.
    fn sync_render(&mut self, cx: &mut ToolCx) {
        self.sync_decoded(cx);
        self.read_back(cx);
        let tab = self.set.active();
        let msg = tab.and_then(RecastTab::response).cloned();
        // The exchange the response came from gives the page its URL.
        let url = tab.and_then(RecastTab::response_item).and_then(|item| {
            let (target, request, _) = item.final_exchange();
            hexe_core::render::document_url_of(target, request)
        });
        self.render.set_subject_at(msg.as_ref(), url, cx);
    }

    /// E6: brings the active tab's response viewer in line with the
    /// decoded-view switch (one switch for the tool, a view per tab).
    fn sync_decoded(&mut self, cx: &mut ToolCx) {
        // The pretty view reads the document, so its codings are undone too.
        let pretty = self.resp_pretty;
        let on = self.resp_decoded || pretty;
        let engine = cx.engine().cloned();
        let (Some(tab), Some(ui)) = (
            self.set.active(),
            self.set.active_id().and_then(|id| self.tabs.get_mut(&id)),
        ) else {
            return;
        };
        super::peek::apply_view(
            &mut ui.response,
            if pretty {
                super::peek::MsgView::Pretty
            } else {
                super::peek::MsgView::Raw
            },
        );
        ui.decoded.set(on);
        ui.decoded.sync(
            tab.response(),
            tab.response().is_some().then_some(&mut ui.response),
            engine.as_ref(),
            usize::MAX,
        );
    }

    /// E6: the response's decoded view on or off, with a word on what
    /// happened (`view.decoded` toggles it, the rule's switch sets it).
    fn set_decoded(&mut self, on: bool, cx: &mut ToolCx) {
        use super::decoded as dv;
        if self.set.active().and_then(RecastTab::response).is_none() {
            cx.toast("No response yet · cast the request first", ToastLevel::Info);
            return;
        }
        if on && self.render.rendering() {
            self.render.run(crate::render_view::RenderCmd::ShowRaw, cx);
        }
        self.resp_decoded = on;
        self.resp_pretty = false;
        self.sync_decoded(cx);
        let nothing = self.active_ui().is_some_and(|(tab, ui)| {
            tab.response()
                .is_some_and(|m| ui.decoded.nothing_to_decode(m))
        });
        let text = match (on, nothing) {
            (false, _) => dv::OFF_TOAST,
            (true, true) => dv::NOTHING_TOAST,
            (true, false) => dv::ON_TOAST,
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// P-DE-8: the response's pretty view on or off, with a word on what
    /// is shown.
    fn set_resp_pretty(&mut self, on: bool, cx: &mut ToolCx) {
        if self.set.active().and_then(RecastTab::response).is_none() {
            cx.toast("No response yet · cast the request first", ToastLevel::Info);
            return;
        }
        let rendering = self.render.rendering();
        if rendering {
            self.render.run(crate::render_view::RenderCmd::ShowRaw, cx);
        }
        self.resp_pretty = on || rendering;
        self.resp_decoded = false;
        self.sync_decoded(cx);
        let ed = self
            .set
            .active_id()
            .and_then(|id| self.tabs.get(&id))
            .map(|ui| &ui.response);
        cx.toast(super::peek::pretty_toast(ed), ToastLevel::Info);
    }

    /// QA-2324: the shown response kept only its head in `recast.json`;
    /// read the whole one back from its history row, off the UI thread.
    fn read_back(&mut self, cx: &mut ToolCx) {
        let Some(tab) = self.set.active() else {
            return;
        };
        let Some(row) = tab.shown_not_kept().and_then(|n| n.row) else {
            return;
        };
        if self.read_asked.contains(&row) {
            return;
        }
        let Some(engine) = cx.engine() else {
            return;
        };
        self.read_asked.insert(row);
        let request = engine.load_history(hexe_core::history::HistoryId(row));
        self.reading_back.insert(request, (tab.id(), row));
    }

    /// The answer of [`Self::read_back`]: the response goes back in its
    /// slot (cut to what the UI keeps of any response), or the title says
    /// the body is not kept.
    fn read_back_done(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<Option<Box<hexe_core::history::HistoryRecord>>, String>,
    ) -> bool {
        let Some((tab, row)) = self.reading_back.remove(&request) else {
            return false;
        };
        let response = match result {
            Ok(Some(rec)) => rec.response.clone(),
            _ => None,
        };
        let Some(mut response) = response else {
            self.read_failed.insert(row);
            return true;
        };
        let cap = crate::engine::UI_RESPONSE_CAP;
        if response.len() > cap {
            let kept = response.as_bytes().get(..cap).unwrap_or_default();
            response = HttpMessage::response(kept.to_vec());
        }
        if let Some(t) = self.set.tab_mut(tab) {
            if t.restore_response(row, response) {
                self.refresh(tab);
            }
        }
        true
    }

    /// What the response rule says about a body `recast.json` did not
    /// keep (QA-2324), while it is not read back.
    pub(crate) fn not_kept_note(&self, tab: &RecastTab) -> Option<(u64, String)> {
        let n = tab.shown_not_kept()?;
        let text = match n.row {
            Some(r) if self.read_failed.contains(&r) => format!("body not kept · Traffic #{r}"),
            Some(r) if !self.read_asked.contains(&r) => format!("body in Traffic #{r}"),
            Some(r) => format!("reading Traffic #{r}…"),
            None => "body not kept".to_owned(),
        };
        Some((n.len, text))
    }

    /// Render view actions, and scrolling while the Response pane shows a
    /// render; `None` for everything else (and while a modal or the target
    /// field is open).
    fn render_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        // E6: the switch's `raw` is the bytes as received.
        if matches!(
            action,
            Action::Render(crate::render_view::RenderCmd::ShowRaw)
        ) {
            self.resp_decoded = false;
            self.resp_pretty = false;
        }
        self.sync_render(cx);
        if let Action::Render(cmd) = action {
            if !self.render.has_subject() {
                return Some(crate::render_view::no_response(cx, true));
            }
            return self.render.run(*cmd, cx).then_some(Handled::Yes);
        }
        let focused = self.panes.focus() == RESPONSE;
        if let Some(h) =
            crate::render_view::selection_action(&mut self.render, RESPONSE, focused, action, cx)
        {
            return Some(h);
        }
        if self.panes.focus() != RESPONSE || !self.render.rendering() {
            return None;
        }
        crate::render_view::scroll_action(&mut self.render, action).then_some(Handled::Yes)
    }

    /// Something may have changed the tabs: save them within
    /// [`SAVE_DEBOUNCE`] (an armed save is not pushed back). Without an
    /// engine there is nowhere to save to and no timer: attaching merges
    /// and saves what was opened meanwhile.
    fn note_change(&mut self, cx: &ToolCx) {
        if self.save_due.is_none() && cx.engine().is_some() {
            self.save_due = Some(cx.now() + SAVE_DEBOUNCE);
        }
    }

    /// AP6 §17.4: after a cast, the namer may title tab `id` once the
    /// debounce is over (nothing is scheduled with the namer off, or for a
    /// tab the operator named).
    fn schedule_name(&mut self, id: TabId, cx: &ToolCx) {
        let operator = self
            .set
            .tab(id)
            .is_none_or(|t| t.title_by() == hexe_core::recast::TitleBy::Operator);
        let enabled = cx.engine().is_some_and(|e| e.apprentice().namer_enabled());
        if operator || !enabled {
            return;
        }
        self.name_due
            .insert(id, (cx.now() + NAME_DEBOUNCE, NAME_RETRIES));
    }

    /// The debounce of tab `id` is over: ask the namer, from a bounded
    /// digest of its request (method, host, path, parameter names), unless
    /// the operator named it or its request did not change since the last
    /// name. A busy model or the rate limit: ask again later, a few times.
    fn ask_name(&mut self, id: TabId, tries: u8, now: Instant, cx: &ToolCx) {
        use crate::engine::apprentice::NameOutcome;
        let Some(engine) = cx.engine() else {
            return;
        };
        let Some(tab) = self.set.tab(id) else {
            return;
        };
        if tab.title_by() == hexe_core::recast::TitleBy::Operator {
            return;
        }
        let digest = hexe_core::apprentice::namer::TabDigest::of(tab.draft(), tab.target());
        if tab.named_for() == Some(digest.fingerprint()) {
            return;
        }
        match engine.apprentice().name_tab(id.0, digest) {
            NameOutcome::Busy | NameOutcome::Limited if tries > 0 => {
                self.name_due.insert(id, (now + NAME_RETRY, tries - 1));
            }
            _ => {}
        }
    }

    /// AP6 §17.5: applies the titles the namer chose, re-checking at apply
    /// time that the operator has not named the tab since (refused then);
    /// only the title changes.
    fn apply_names(&mut self, cx: &ToolCx) {
        let Some(engine) = cx.engine() else {
            return;
        };
        let api = engine.apprentice();
        let names = api.take_tab_names();
        if names.is_empty() {
            return;
        }
        for n in names {
            let r = self
                .set
                .rename_by_apprentice(TabId(n.tab), &n.title, n.fingerprint);
            api.tab_name_applied(n.tab, r.err().map(|e| e.to_string()));
        }
        self.note_change(cx);
    }

    /// Hands a snapshot of the tabs to the engine to save, unless nothing
    /// changed since the last one (`force`: regardless). Without an engine
    /// the save waits for the next change after it attaches.
    fn persist(&mut self, cx: &ToolCx, force: bool) {
        let Some(engine) = cx.engine() else {
            return;
        };
        let print = print_of(&self.set);
        if !force && self.saved.as_ref() == Some(&print) {
            return;
        }
        engine.save_recast(self.set.clone());
        self.saved = Some(print);
    }

    /// Schedules the app timer while an editor's highlighting is pending
    /// (the editor itself waits for a pause in typing).
    fn arm_tick(&mut self, now: Instant) {
        let pending = self
            .tabs
            .values()
            .any(|u| u.request.highlight_pending() || u.response.highlight_pending());
        if !pending {
            self.tick_due = None;
        } else if self.tick_due.is_none() {
            self.tick_due = Some(now + TICK_EVERY);
        }
    }

    /// [`ToolView::handle`] proper.
    fn handle_action(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if self.modal.is_some() {
            // Quit and the palette still work (the palette's actions come
            // back here and are trapped like keys).
            if matches!(action, Action::Quit | Action::CommandPalette) {
                return Handled::No;
            }
            self.handle_modal(action, cx);
            return Handled::Yes;
        }
        if let Some(handled) = self.handle_target_edit(action, cx) {
            return handled;
        }
        let focus = self.panes.focus();
        match action {
            Action::RecastTabNext | Action::RecastTabPrev => {
                self.step_tab(*action == Action::RecastTabNext, cx);
                Handled::Yes
            }
            Action::RecastSelectTab(i) => {
                if let Some(id) = self.set.tabs().get(*i).map(RecastTab::id) {
                    self.set.activate(id);
                }
                Handled::Yes
            }
            Action::Message(cmd) => {
                let response = cmd.response(self.message_shown() == RESPONSE);
                self.focus_pane(if response { RESPONSE } else { REQUEST });
                Handled::Yes
            }
            Action::RecastNewTab => {
                self.open(RecastTab::blank());
                self.panes.set_focus(REQUEST);
                Handled::Yes
            }
            Action::RecastCloseTab => {
                self.close_or_confirm(None, cx);
                Handled::Yes
            }
            Action::RecastCloseTabAt(i) => {
                if let Some(id) = self.set.tabs().get(*i).map(RecastTab::id) {
                    self.close_or_confirm(Some(id), cx);
                }
                Handled::Yes
            }
            Action::RecastReopenTab => {
                self.reopen(cx);
                Handled::Yes
            }
            // UX-03-08 #5: the tab strip's menu, by keyboard.
            Action::RecastTabMenu => {
                if self.set.active().is_some() {
                    cx.request(AppRequest::OpenMenu(self.tab_menu().entries().to_vec()));
                } else {
                    cx.toast("No Recast tab", ToastLevel::Info);
                }
                Handled::Yes
            }
            Action::RecastRenameTab => {
                self.start_rename(cx);
                Handled::Yes
            }
            Action::RecastDuplicateTab => {
                self.duplicate(cx);
                Handled::Yes
            }
            Action::RecastTitleRestore => {
                let restored = self
                    .set
                    .active_id()
                    .is_some_and(|id| self.set.restore_title(id));
                if restored {
                    self.note_change(cx);
                    cx.toast(
                        "Automatic title restored · the Apprentice leaves this tab alone",
                        ToastLevel::Info,
                    );
                } else {
                    cx.toast("This tab's title is not the Apprentice's", ToastLevel::Info);
                }
                Handled::Yes
            }
            Action::RecastCloseOtherTabs => {
                self.close_others_or_confirm(None, cx);
                Handled::Yes
            }
            Action::RecastEditTarget => {
                // A target belongs to a request: with none, say how to make
                // one (creating stays an explicit action).
                if self.set.is_empty() {
                    cx.toast_keys(EMPTY, ToastLevel::Info);
                } else {
                    self.start_target_edit();
                }
                Handled::Yes
            }
            Action::CastRequest => {
                self.send(None, cx);
                Handled::Yes
            }
            Action::RecastCancelSend => {
                if !self.cancel_send() {
                    cx.toast("Nothing is sending", ToastLevel::Info);
                }
                Handled::Yes
            }
            Action::Cancel if self.cancel_send() => Handled::Yes,
            Action::RecastHistorySelect(index) => {
                self.history_select(*index, cx);
                Handled::Yes
            }
            Action::RecastHistoryNext | Action::RecastHistoryPrev => {
                self.history_step(*action == Action::RecastHistoryPrev, cx);
                Handled::Yes
            }
            Action::SendToRecast => {
                self.send_to_new_tab(cx);
                Handled::Yes
            }
            Action::SendUrlToRitual {
                url,
                host_id,
                method,
            } => {
                let pick = hexe_core::recast::template::TemplatePick::Auto(self.url_template);
                let ask = crate::engine::template::TemplateAsk {
                    url: url.clone(),
                    host_id: *host_id,
                    pick,
                    method: Some(*method),
                };
                self.ask_template(ask, template::Asked::Ritual, cx);
                Handled::Yes
            }
            Action::SendUrlToRecast {
                url,
                host_id,
                method,
            } => {
                let pick = hexe_core::recast::template::TemplatePick::Auto(self.url_template);
                let ask = crate::engine::template::TemplateAsk {
                    url: url.clone(),
                    host_id: *host_id,
                    pick,
                    method: *method,
                };
                self.ask_template(ask, template::Asked::Open, cx);
                Handled::Yes
            }
            Action::RecastTemplateChange => {
                self.change_template(cx);
                Handled::Yes
            }
            Action::RecastTemplatePick(pick) => {
                self.pick_template(*pick, cx);
                Handled::Yes
            }
            Action::Replay(cmd) if cmd.is_from_elsewhere() => {
                self.replay_as(*cmd == crate::action::ReplayCmd::IdentityFrom, cx);
                Handled::Yes
            }
            Action::SendToRitual => {
                self.send_to_ritual(cx);
                Handled::Yes
            }
            Action::CopyAsCurl | Action::CopyUrl | Action::CopyAsHttp => {
                self.copy(action, cx);
                Handled::Yes
            }
            Action::RecastPasteAsTab => {
                self.modal = Some(Modal::PasteAsTab);
                Handled::Yes
            }
            Action::RecastAutoContentLength => {
                self.toggle_auto_length(cx);
                Handled::Yes
            }
            Action::RecastMethodMenu => {
                self.open_method_menu(cx);
                Handled::Yes
            }
            Action::RecastSetMethod(pick) => {
                self.pick_method(*pick, cx);
                Handled::Yes
            }
            // Only the request is editable, whichever pane has focus.
            Action::FixContentLength if self.set.active().is_some() => {
                self.route_editor(REQUEST, action, cx)
            }
            Action::RecastMakeVariable if self.set.active().is_some() => {
                self.make_variable(cx);
                Handled::Yes
            }
            // The empty tool: a whole request or a curl command is an import
            // the user asked for and opens as an item; any other text
            // creates nothing.
            Action::Paste(text) if self.set.is_empty() => {
                if !self.smart_paste(text, true, cx) {
                    cx.toast_keys(EMPTY, ToastLevel::Info);
                }
                Handled::Yes
            }
            // Smart paste replaces the request without the editor, so it is
            // not offered while the read-only brief is shown (the editor
            // refuses the paste and the pane switches to raw).
            Action::Paste(text)
                if focus == REQUEST && self.request_is_blank() && !self.brief_shown() =>
            {
                if !self.smart_paste(text, true, cx) {
                    return self.route_editor(REQUEST, action, cx);
                }
                Handled::Yes
            }
            // Typing into the empty tool creates nothing either.
            Action::Key(chord) if self.set.is_empty() && chord.text().is_some() => {
                cx.toast_keys(EMPTY, ToastLevel::Info);
                Handled::Yes
            }
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                // The app focused the pane; the editor acts on the same click.
                match self.pane_at(at) {
                    Some(pane) if self.set.active().is_some() => {
                        self.route_editor(pane, action, cx);
                        Handled::Yes
                    }
                    _ => handle_pane_navigation(&mut self.panes, action),
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => match self.pane_at(from) {
                Some(pane) => self.route_editor(pane, action, cx),
                None => Handled::No,
            },
            _ if self.set.active().is_some() => self.route_editor(focus, action, cx),
            _ => handle_pane_navigation(&mut self.panes, action),
        }
    }
}

/// The `Content-Length` mismatch Recast warns about (C5). HTTP/2 and
/// HTTP/3 frame the body themselves, so a missing `Content-Length` there is
/// normal and not shown; a wrong value still is (QA C5 low finding).
pub(crate) fn shown_mismatch(msg: &HttpMessage) -> Option<hexe_core::http::LengthMismatch> {
    use hexe_core::http::{DeclaredLength, HttpVersion};
    let m = msg.content_length_mismatch()?;
    let framed = matches!(msg.version(), Some(HttpVersion::Http2 | HttpVersion::Http3));
    (!(framed && m.declared == DeclaredLength::Missing)).then_some(m)
}

/// `s` made safe to draw in at most `cells` cells: characters that must not
/// reach the terminal raw (controls, bidi and zero-width formatting,
/// combining marks) become `·`, then it is cut with `…`. Tab titles, the
/// target, engine errors and paste warnings all go through here: they come
/// from traffic, pasted text or project files.
fn display_text(s: &str, cells: u16) -> String {
    // Every kept character is one or two cells wide, so `cells + 1` of
    // them always overflow: never look further (pastes can be megabytes).
    let clean: String = s
        .chars()
        .take(usize::from(cells).saturating_add(1))
        .map(|c| if is_hidden_char(c) { '·' } else { c })
        .collect();
    ellipsize(&clean, cells)
}

/// True if `a` and `b` hold the same bytes; cheap when they share a buffer
/// (the editors and the tab share theirs, so this skips a memcmp of a large
/// response on every keystroke).
fn same_bytes(a: &HttpMessage, b: &HttpMessage) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    (a.as_ptr() == b.as_ptr() && a.len() == b.len()) || a == b
}

/// Bytes as `1,234 B`: exact (testers compare lengths), with thousands
/// separators, in the same unit as the editor's status (`0/97 B`).
fn bytes_label(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 2);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out.push_str(" B");
    out
}

/// A duration as `87 ms` or `12.3 s`.
fn time_label(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms < 10_000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", d.as_secs_f64())
    }
}

/// What the history part of the request title says: `3/7` while entry 3
/// of 7 is shown; for the draft, `draft (from 3/7)` after an edit based it
/// on entry 3, else `draft` once something was sent. (`#n` is kept for tab
/// ids, as in `Sent to Recast #3`.)
#[cfg(test)]
fn history_label(tab: &RecastTab, ui: &TabUi) -> Option<String> {
    let total = tab.history().len();
    match tab.view() {
        HistoryView::Entry(i) => Some(format!("{}/{total}", i + 1)),
        HistoryView::Draft => match ui.forked_from {
            Some(from) => Some(format!("draft (from {}/{total})", from + 1)),
            None if total > 0 => Some("draft".to_owned()),
            None => None,
        },
    }
}

/// Strip titles: each tab's title cut to `max` cells, except that tabs
/// whose automatic titles would read the same (`GET /echo` for
/// `/echo?i=0` and `/echo?i=1`) end in a short query hint (QA-22).
fn strip_titles(tabs: &[RecastTab], max: u16, hint_cells: u16) -> Vec<String> {
    let base: Vec<String> = tabs
        .iter()
        .map(|t| display_text(&shown_title(t), max))
        .collect();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for b in &base {
        *counts.entry(b.as_str()).or_default() += 1;
    }
    tabs.iter()
        .zip(&base)
        .map(|(tab, b)| {
            let dup = counts.get(b.as_str()).is_some_and(|n| *n > 1);
            match query_hint(tab.draft()).filter(|_| dup && !tab.has_custom_title()) {
                Some(q) => {
                    let q = display_text(&q, hint_cells);
                    let room = max.saturating_sub(crate::ui::width(&q));
                    format!("{}{q}", display_text(&shown_title(tab), room))
                }
                None => b.clone(),
            }
        })
        .collect()
}

/// A tab's caption wherever a title is shown (the strip, the bench, the
/// group dialog and menu, the close-tab dialog): an Apprentice title behind
/// [`APPRENTICE_TITLE_MARK`] (AP6 §17.2), so it is told apart without
/// colour (QA-2162). The rename field edits the bare title.
pub(crate) fn shown_title(t: &RecastTab) -> String {
    if t.title_by() == hexe_core::recast::TitleBy::Apprentice {
        format!("{APPRENTICE_TITLE_MARK}{}", t.shown_title())
    } else {
        t.shown_title()
    }
}

/// `?query` of a request's target (without the fragment), if it has one.
fn query_hint(request: &HttpMessage) -> Option<String> {
    let line = request.request_line()?;
    let target = request.span_bytes(line.target?);
    let q = target.iter().position(|&b| b == b'?')?;
    let rest = target.get(q..)?;
    let end = rest.iter().position(|&b| b == b'#').unwrap_or(rest.len());
    let query = rest.get(..end)?;
    // At most a screenful: the hint is a dozen cells.
    let query = query.get(..query.len().min(256)).unwrap_or(query);
    (query.len() > 1).then(|| String::from_utf8_lossy(query).into_owned())
}
