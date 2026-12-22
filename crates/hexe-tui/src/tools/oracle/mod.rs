//! The Oracle tool (K5 tab, K6 insert payload, K7 warnings and the
//! privacy notice), per `docs/ux/oracle.md`.
//!
//! # Views
//!
//! - **Interactions** (default): a table of every DNS, HTTP and SMTP hit on
//!   your payloads (newest last, live, with kind and payload chips, follow
//!   mode and the "N new" badge) above a read-only C3 viewer of the selected
//!   interaction (facts row; HTTP request/response chips; the DNS query as
//!   text or hex; the SMTP transcript).
//! - **Payloads**: every payload made, with its note and hit count; `Enter`
//!   shows its interactions, `n` makes one with custom data, `c` edits the
//!   note.
//! - **Off**: one teaching pane when no backend is configured (or the
//!   privacy notice was declined for this session).
//!
//! Above the views: a strip with both view labels and the server status
//! (`oast.fun ✓ 22:23:32 UTC [ Poll now ]`, updated by the engine's poll
//! heartbeat), and a payload bar showing the payload last copied in full,
//! so a terminal selection can lift it.
//!
//! # Hostile content
//!
//! Interaction text is server-controlled: every string drawn in a cell goes
//! through [`text::clean`], the viewer escapes bytes itself, and toasts
//! carry only counts, kinds and local names (`oracle.md` §9).
//!
//! # Engine
//!
//! Through [`OracleApi`] ([`EngineHandle`] in the app, a fake in tests):
//! queries answer as `Oast*` notices tagged with a request id. The privacy
//! notice and "Start a new client" are dialogs this tool opens; their
//! answers come back through [`Modal::on_dialog`](crate::tools::Modal::on_dialog).

pub mod actions;
mod api;
mod render;
mod table;
pub mod text;
mod tree;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime};

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::oast::{
    HttpProtocol, InteractionKind, InteractionSummary, OastError, OastSeq, PayloadId,
    PayloadSummary, SmtpProtocol, StoredInteraction,
};
use ratatui::layout::Rect;
use ratatui::Frame;

pub use self::actions::OastCmd;
pub use self::api::OracleApi;
use self::table::Table;
use super::{
    AppRequest, FocusedEditor, Handled, Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, ToolId,
    ToolView, HINT_TO_RECAST,
};
use crate::action::{Action, MouseAt};
use crate::config::{EditorContext, OracleConfig};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOptions};
use crate::engine::{EngineHandle, EngineNotice, OastHealth, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::line_input::LineInput;
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::ui::roles::message::{self, Exchange, Kind, Pane};

/// Interactions view: the table pane.
pub const TABLE: usize = 0;
/// Interactions view: the detail pane.
pub const DETAIL: usize = 1;
/// Layout slot of the table's row area.
const SLOT_ROWS: usize = 0;
/// Layout slot of the detail editor.
const SLOT_EDITOR: usize = 1;
/// Layout slot of the payload list's row area.
const SLOT_PAYLOADS: usize = 2;
/// Messages over this are shown cut (`proxy-history.md` §8).
/// Longest custom data.
const MAX_CUSTOM: usize = 16;
/// Payloads one list load brings (the store's default page).
const PAYLOAD_PAGE: usize = 500;

/// Most payload ids looked up at once (QA-111).
const MAX_LOOKUP: usize = 500;

/// Payload ids remembered as looked up before the set is reset.
const MAX_KNOWN: usize = 100_000;

/// Longest note typed in the field.
const MAX_NOTE: usize = 200;

const COPY_HINT: Hint = Hint::new(Action::Oast(OastCmd::CopyPayload), "copy payload");
const POLL_HINT: Hint = Hint::new(Action::OastPollNow, "poll");

const ROWS_HINTS: &[Hint] = &[
    COPY_HINT,
    POLL_HINT,
    Hint::new(Action::Oast(OastCmd::FilterPayload), "by payload"),
];
const FILTERED_HINTS: &[Hint] = &[
    COPY_HINT,
    POLL_HINT,
    Hint::new(Action::Oast(OastCmd::FilterPayload), "by payload"),
    Hint::new(Action::Oast(OastCmd::FilterClear), "clear"),
];
const EMPTY_HINTS: &[Hint] = &[COPY_HINT, POLL_HINT];
const REQUEST_HINTS: &[Hint] = &[
    Hint::with_key(Action::Oast(OastCmd::ViewNext), "response", "ctrl+shift+."),
    COPY_HINT,
    HINT_TO_RECAST,
];
const RESPONSE_HINTS: &[Hint] = &[
    Hint::with_key(Action::Oast(OastCmd::ViewPrev), "request", "ctrl+shift+,"),
    COPY_HINT,
    HINT_TO_RECAST,
];
const DETAIL_HINTS: &[Hint] = &[COPY_HINT];
/// The response while it shows a render (R4 UX review).
const RENDERING_HINTS: &[Hint] = &[
    Hint::with_key(Action::Oast(OastCmd::ViewPrev), "request", "ctrl+shift+,"),
    crate::render_view::HINT_SHOW_RAW,
    crate::render_view::HINT_CYCLE,
    COPY_HINT,
];
const PAYLOAD_HINTS: &[Hint] = &[
    Hint::new(Action::Oast(OastCmd::FilterPayload), "interactions"),
    Hint::new(Action::Oast(OastCmd::CopyPayload), "new payload"),
    Hint::new(Action::Oast(OastCmd::CopyPayloadCustom), "custom data"),
    Hint::new(Action::Oast(OastCmd::PayloadNote), "note"),
];
const PAYLOADS_EMPTY_HINTS: &[Hint] =
    &[Hint::new(Action::Oast(OastCmd::CopyPayload), "new payload")];
const CUSTOM_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("copy"),
    Hint::new(Action::Cancel, "cancel"),
];
const NOTE_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("save"),
    Hint::new(Action::Cancel, "cancel"),
];

const INTERACTION_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Interactions",
        context: Context::List,
        empty: &[
            "No interactions yet",
            "DNS, HTTP and SMTP callbacks to your payloads appear here",
        ],
        hints: ROWS_HINTS,
    },
    PaneSpec {
        title: "Interaction",
        context: Context::Editor,
        empty: &["No interaction selected", "Select one in Interactions"],
        hints: DETAIL_HINTS,
    },
];

const PAYLOAD_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Payloads",
    context: Context::List,
    empty: &[
        "No payloads yet",
        "{oast.copy_payload} copies one · {oast.insert_payload} inserts one in an editor",
    ],
    hints: PAYLOAD_HINTS,
}];

const OFF_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Oracle",
    context: Context::Oracle,
    empty: &[
        "Oracle is off",
        "Turn it on in Settings › Oracle (or config.toml), then restart hexe",
    ],
    hints: &[],
}];

/// Input discarded after the privacy notice appears (§12.2 R1).
pub const CONSENT_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// Quiet time after a hit toast before the next one (§11 rule 2).
pub const HIT_TOAST_QUIET: std::time::Duration = std::time::Duration::from_secs(60);

/// Coalesces the hit toasts shown outside the Oracle tool
/// (`oracle.md` §11): while one shows, new hits update its count in
/// place without restarting its timer; after it, at most one per
/// [`HIT_TOAST_QUIET`]. The app keeps the indicator count either way.
#[derive(Debug, Clone, Default)]
pub struct HitToasts {
    count: u64,
    text: Option<String>,
    quiet_until: Option<Instant>,
}

impl HitToasts {
    /// Whether `toast` (the status bar's text) is the last hit toast.
    pub fn is_showing(&self, toast: &str) -> bool {
        self.text.as_deref() == Some(toast)
    }

    /// `n` hits at `now`; `showing` says whether the hit toast is still on
    /// screen. Returns the count to show and whether it is a new toast, or
    /// `None` while quiet.
    pub fn hit(&mut self, now: Instant, showing: bool, n: u64) -> Option<(u64, bool)> {
        if showing {
            self.count = self.count.saturating_add(n);
            return Some((self.count, false));
        }
        if self.quiet_until.is_some_and(|q| now < q) {
            return None;
        }
        self.count = n;
        self.quiet_until = Some(now + ToastLevel::Info.duration() + HIT_TOAST_QUIET);
        Some((n, true))
    }

    /// Records the text shown for the current count.
    pub fn shown(&mut self, text: String) {
        self.text = Some(text);
    }
}

/// `[oracle]` as read at startup (it applies at startup only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    /// A backend is configured.
    pub configured: bool,
    /// The configured server URL, as written.
    pub server_url: String,
    /// The server as the header names it (cleaned).
    pub server: String,
    /// Seconds between polls.
    pub poll_secs: u64,
    /// `server_url` is plain http to another machine.
    pub plain_http: bool,
    /// `accept_invalid_certs` is on.
    pub no_cert_check: bool,
}

impl Setup {
    /// The setup `[oracle]` describes.
    pub fn from_config(c: &OracleConfig) -> Self {
        let configured = !c.backend.is_off();
        // The URL and cert settings are the built-in backends' only.
        let builtin = c.backend.plugin().is_none();
        let url = c.server_url.clone().unwrap_or_default();
        Self {
            configured,
            // A plugin provider is named by its plugin (PC7): the server
            // is the provider's business.
            server: match c.backend.plugin() {
                Some((plugin, _)) => format!("◇ {plugin}"),
                None => text::server_host(&url),
            },
            plain_http: configured && builtin && text::plain_http_remote(&url),
            no_cert_check: configured && builtin && c.accept_invalid_certs,
            server_url: url,
            poll_secs: c.poll_interval_secs,
        }
    }

    /// The startup warning (§12.1): the toast and one log line per
    /// insecure setting.
    pub fn warning(&self) -> Option<(&'static str, Vec<&'static str>)> {
        let mut log = Vec::new();
        if self.plain_http {
            log.push(text::LOG_PLAIN_HTTP);
        }
        if self.no_cert_check {
            log.push(text::LOG_NO_CERT_CHECK);
        }
        let toast = match (self.plain_http, self.no_cert_check) {
            (true, true) => text::INSECURE_BOTH,
            (true, false) => text::INSECURE_HTTP,
            (false, true) => text::INSECURE_TLS,
            (false, false) => return None,
        };
        Some((toast, log))
    }
}

/// The view shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Interactions table and detail.
    Interactions,
    /// The payload list.
    Payloads,
}

/// Which part of an HTTP interaction the viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The request.
    Request,
    /// What the server answered.
    Response,
}

/// What one of this tool's dialogs asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// The privacy notice.
    Consent,
    /// Start a new client.
    NewClient,
}

/// A loaded interaction with its viewers.
#[derive(Debug)]
pub struct Loaded {
    /// The interaction.
    pub record: StoredInteraction,
    /// The request / DNS query / SMTP transcript (`None`: no details).
    pub main: Option<Pane>,
    /// The HTTP response (`None`: none recorded).
    pub response: Option<Pane>,
}

/// The detail pane's state.
#[derive(Debug, Default)]
pub struct Detail {
    /// The interaction wanted (the selection).
    pub seq: Option<OastSeq>,
    request: Option<RequestId>,
    /// The loaded interaction, if it is `seq`.
    pub loaded: Option<Loaded>,
    /// A failed load.
    pub error: Option<(OastSeq, String)>,
    /// HTTP part shown.
    pub part: Option<Part>,
}

impl Detail {
    /// The message pane shown, if any.
    pub fn pane(&self) -> Option<&Pane> {
        let l = self.loaded.as_ref()?;
        match self.part {
            Some(Part::Response) => l.response.as_ref(),
            _ => l.main.as_ref(),
        }
    }

    fn pane_mut(&mut self) -> Option<&mut Pane> {
        let part = self.part;
        let l = self.loaded.as_mut()?;
        match part {
            Some(Part::Response) => l.response.as_mut(),
            _ => l.main.as_mut(),
        }
    }

    /// The editor shown, if any.
    pub fn editor(&self) -> Option<&Editor> {
        self.pane().map(Pane::editor)
    }
}

/// The payload list.
#[derive(Debug, Default)]
pub struct Payloads {
    /// Payloads with hit counts, newest first.
    pub rows: Vec<PayloadSummary>,
    /// Selected row.
    pub selected: usize,
    /// First row shown.
    pub top: usize,
    view_rows: usize,
    request: Option<RequestId>,
    /// The list has been loaded once.
    pub loaded: bool,
    /// The last load error.
    pub error: Option<String>,
    /// Payloads made here that no answer listed yet (their record is
    /// written in the background, so a reload can miss them).
    fresh: Vec<PayloadSummary>,
    /// The store's page was full: older payloads exist that the list does
    /// not show (QA-111: say so instead of a silent `500`).
    pub more: bool,
}

impl Payloads {
    /// The count as shown: `500+` when older payloads are not listed.
    pub fn count_label(&self) -> String {
        if self.more {
            format!("{}+", self.rows.len())
        } else {
            self.rows.len().to_string()
        }
    }

    fn select(&mut self, i: usize) {
        if self.rows.is_empty() {
            self.selected = 0;
            return;
        }
        self.selected = i.min(self.rows.len() - 1);
        let rows = self.view_rows.max(1);
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
    }

    /// The selected payload.
    pub fn current(&self) -> Option<&PayloadSummary> {
        self.rows.get(self.selected)
    }

    fn reload(&mut self, api: Option<&dyn OracleApi>) {
        if let Some(api) = api {
            self.request = Some(api.payloads());
        }
    }
}

/// What the one-line field is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    /// Custom data for a new payload.
    Custom,
    /// A payload's note.
    Note(PayloadId),
}

/// The one-line field in the Payloads view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// What it edits.
    pub kind: FieldKind,
    /// The text typed.
    pub text: LineInput,
}

impl Field {
    /// Whether the custom data is acceptable (letters and digits, ≤ 16).
    pub fn valid(&self) -> bool {
        match self.kind {
            FieldKind::Custom => {
                self.text.chars().count() <= MAX_CUSTOM
                    && self.text.chars().all(|c| c.is_ascii_alphanumeric())
            }
            FieldKind::Note(_) => true,
        }
    }
}

/// The Oracle tool.
#[derive(Debug)]
pub struct Oracle {
    /// `[oracle]` from startup.
    pub setup: Setup,
    /// Health as the engine reports it.
    pub health: OastHealth,
    /// "Keep it off" was chosen for this session.
    pub declined: bool,
    /// The view shown.
    pub view: View,
    interaction_panes: PaneSet,
    payload_panes: PaneSet,
    off_panes: PaneSet,
    /// The interactions table.
    pub table: Table,
    /// The detail pane.
    pub detail: Detail,
    /// The payload list.
    pub payloads: Payloads,
    /// Notes of known payloads (the table's Note column, the facts row).
    pub notes: HashMap<PayloadId, String>,
    /// Full payload strings of known payloads.
    pub full: HashMap<PayloadId, String>,
    /// Payloads whose record was read (from the list or looked up by id),
    /// with or without a note: never asked for again (QA-111).
    known: HashSet<PayloadId>,
    /// The lookup of interactions' payloads outside the list's page that
    /// is out, with the ids asked for.
    records: Option<(RequestId, Vec<PayloadId>)>,
    /// The field open in the Payloads view.
    pub field: Option<Field>,
    /// What the payload bar shows: the payload last copied.
    pub last_copied: Option<String>,
    /// The last successful poll of this run.
    pub last_ok: Option<SystemTime>,
    /// A requested poll has not reported yet.
    pub polling: bool,
    /// Hits that arrived while the Payloads view was shown.
    pub unseen_view: u64,
    /// Dialogs this tool asked for and not had answered, by dialog id (a
    /// deferred privacy notice can queue behind an open New-client
    /// dialog; each answer names its own dialog).
    pending: Questions<Pending>,
    /// The server named in a privacy notice waiting for an answer.
    pub consent: Option<String>,
    /// A fixed "now" for dates (tests); `None` reads the clock.
    pub clock: Option<SystemTime>,
    /// Raw | Render of an HTTP interaction's response (R2).
    pub render: crate::render_view::RenderPane,
}

impl Default for Oracle {
    fn default() -> Self {
        Self {
            setup: Setup::default(),
            health: OastHealth::Off,
            declined: false,
            view: View::Interactions,
            interaction_panes: PaneSet::new(INTERACTION_PANES, Split::Rows(&[55, 45])),
            payload_panes: PaneSet::new(PAYLOAD_PANES, Split::Rows(&[100])),
            off_panes: PaneSet::new(OFF_PANES, Split::Rows(&[100])),
            table: Table::default(),
            detail: Detail::default(),
            payloads: Payloads {
                view_rows: 10,
                ..Payloads::default()
            },
            notes: HashMap::new(),
            full: HashMap::new(),
            known: HashSet::new(),
            records: None,
            field: None,
            last_copied: None,
            last_ok: None,
            polling: false,
            unseen_view: 0,
            pending: Questions::default(),
            consent: None,
            clock: None,
            render: crate::render_view::RenderPane::default(),
        }
    }
}

/// The engine as an [`OracleApi`].
fn api_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

impl Oracle {
    /// A tool for `setup` (health `Starting` when a backend is configured).
    pub fn with_setup(setup: Setup) -> Self {
        Self {
            health: if setup.configured {
                OastHealth::Starting
            } else {
                OastHealth::Off
            },
            setup,
            ..Self::default()
        }
    }

    /// Now, for "is this row from today" (a fixed time in tests).
    pub fn now(&self) -> SystemTime {
        self.clock.unwrap_or_else(SystemTime::now)
    }

    /// True while the Off pane is shown.
    pub fn is_off(&self) -> bool {
        self.health == OastHealth::Off
    }

    /// True once a client can make payloads (as far as the UI knows).
    pub fn ready(&self) -> bool {
        matches!(self.health, OastHealth::Ok | OastHealth::Unreachable { .. })
    }

    fn panes_ref(&self) -> &PaneSet {
        if self.is_off() {
            &self.off_panes
        } else {
            match self.view {
                View::Interactions => &self.interaction_panes,
                View::Payloads => &self.payload_panes,
            }
        }
    }

    fn panes_mut_ref(&mut self) -> &mut PaneSet {
        if self.is_off() {
            &mut self.off_panes
        } else {
            match self.view {
                View::Interactions => &mut self.interaction_panes,
                View::Payloads => &mut self.payload_panes,
            }
        }
    }

    /// Focused pane of the Interactions view.
    pub fn focus(&self) -> usize {
        self.panes_ref().focus()
    }

    // ---- actions ----------------------------------------------------------

    /// Handles `action` with `api` as the engine (tests pass a fake).
    pub fn act(
        &mut self,
        action: &Action,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        if self.field.is_some() {
            if let Some(h) = self.field_action(action, api, cx) {
                return h;
            }
        }
        match action {
            Action::Oast(cmd) => return self.command(*cmd, api, cx),
            Action::OastPollNow => {
                self.poll_now(api, cx);
                return Handled::Yes;
            }
            Action::OastNewClient => {
                self.new_client(cx);
                return Handled::Yes;
            }
            Action::FocusNext => {
                self.panes_mut_ref().focus_next();
                return Handled::Yes;
            }
            Action::FocusPrev => {
                self.panes_mut_ref().focus_prev();
                return Handled::Yes;
            }
            _ => {}
        }
        if self.is_off() {
            return Handled::No;
        }
        if let Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) = action {
            if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
                let double = !matches!(action, Action::Click(_));
                return self.row_click(*pane, *row, double, api, cx);
            }
        }
        // A drag that began in the viewer, and a view switch item, are the
        // message pane's whatever has the focus.
        let viewer = match action {
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                matches!(from.target, Some(HitTarget::Pane { pane: DETAIL, .. }))
            }
            Action::MessageView { .. } => true,
            // A press on the viewer's bottom bar: the keys go there.
            Action::PaneFind { .. } => {
                self.panes_mut_ref().set_focus(DETAIL);
                true
            }
            _ => false,
        };
        if viewer && self.view == View::Interactions {
            return self.detail_action(action, cx);
        }
        match self.view {
            View::Payloads => self.payloads_action(action, api, cx),
            View::Interactions if self.focus() == TABLE => self.table_action(action, api, cx),
            View::Interactions => self.detail_action(action, cx),
        }
    }

    fn command(&mut self, cmd: OastCmd, api: Option<&dyn OracleApi>, cx: &mut ToolCx) -> Handled {
        match cmd {
            OastCmd::CopyPayload => self.copy_new(None, false, text::COPIED, None, api, cx),
            OastCmd::CopyPayloadUrl => {
                self.copy_new(None, true, text::COPIED_URL, None, api, cx);
            }
            OastCmd::CopyInstead => {
                let instead = Some(text::READ_ONLY);
                self.copy_new(None, false, text::COPIED, instead, api, cx);
            }
            OastCmd::CopyPayloadCustom => {
                if self.is_off() {
                    cx.toast(crate::engine::OAST_OFF, ToastLevel::Warn);
                } else {
                    self.show_view(View::Payloads, api);
                    self.field = Some(Field {
                        kind: FieldKind::Custom,
                        text: LineInput::capped(MAX_CUSTOM * 4),
                    });
                }
            }
            // Only the detail viewer is an editor here, and it is
            // read-only: the insert falls through to a copy (§8).
            OastCmd::InsertPayload | OastCmd::InsertPayloadUrl => {
                if self.view == View::Interactions && self.focus() == DETAIL {
                    let instead = Some(text::READ_ONLY);
                    self.copy_new(None, false, text::COPIED, instead, api, cx);
                } else {
                    cx.toast_keys(text::NO_EDITOR, ToastLevel::Info);
                }
            }
            OastCmd::Show => {}
            // UA2 (ORACLE-01): the payloads view does not exist while Oracle
            // is off; say so like the other Oracle actions instead of nothing.
            OastCmd::ShowPayloads if self.is_off() => {
                cx.toast(crate::engine::OAST_OFF, ToastLevel::Warn);
            }
            OastCmd::ShowPayloads => self.show_view(View::Payloads, api),
            OastCmd::ShowInteractions => self.show_view(View::Interactions, api),
            OastCmd::ViewNext => self.set_part(Part::Response),
            OastCmd::ViewPrev => self.set_part(Part::Request),
            OastCmd::FilterPayload => match self.view {
                View::Payloads => {
                    if let Some(p) = self.payloads.current() {
                        let id = p.record.payload.id().clone();
                        self.table.set_payload(Some(id), api);
                        self.show_view(View::Interactions, api);
                        self.interaction_panes.set_focus(TABLE);
                    }
                }
                View::Interactions => {
                    if self.table.filter().payload.is_some() {
                        self.table.set_payload(None, api);
                    } else if let Some(row) = self.table.selected_row() {
                        let id = row.payload_id.clone();
                        self.table.set_payload(Some(id), api);
                    } else {
                        cx.toast("Select an interaction first", ToastLevel::Info);
                    }
                    self.after_selection(api);
                }
            },
            OastCmd::FilterClear => {
                self.table.clear(api);
                self.after_selection(api);
            }
            OastCmd::FilterKind(kind) => {
                self.table.toggle_kind(kind, api);
                self.after_selection(api);
            }
            OastCmd::SelectNewest => {
                self.show_view(View::Interactions, api);
                self.table.select_newest();
                self.after_selection(api);
            }
            OastCmd::SortBy(col) => {
                self.show_view(View::Interactions, api);
                if self.table.sort_by(col) {
                    self.after_selection(api);
                }
            }
            OastCmd::PayloadNote => {
                self.show_view(View::Payloads, api);
                match self.payloads.current() {
                    Some(p) => {
                        self.field = Some(Field {
                            kind: FieldKind::Note(p.record.payload.id().clone()),
                            text: {
                                let mut input = LineInput::capped(MAX_NOTE);
                                input.insert(p.record.note.as_deref().unwrap_or_default());
                                input
                            },
                        });
                    }
                    None => cx.toast("No payload selected", ToastLevel::Info),
                }
            }
        }
        Handled::Yes
    }

    fn show_view(&mut self, view: View, api: Option<&dyn OracleApi>) {
        if self.view != view {
            self.view = view;
            self.field = None;
            if view == View::Payloads {
                self.payloads.reload(api);
            } else {
                self.unseen_view = 0;
            }
        }
    }

    fn set_part(&mut self, part: Part) {
        let http = self
            .detail
            .loaded
            .as_ref()
            .is_some_and(|l| l.record.interaction.kind == InteractionKind::Http);
        if http {
            self.detail.part = Some(part);
        }
    }

    /// Makes a payload (with `custom` data) and copies it; the app toasts
    /// `Copied <what>` (E2), then `toast` replaces that if given (the
    /// read-only fall-through says why it copied).
    fn copy_new(
        &mut self,
        custom: Option<&str>,
        url: bool,
        what: &'static str,
        toast: Option<&'static str>,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) {
        let note = if url { "Copied as URL" } else { "Copied" };
        let result = match api {
            Some(api) if !self.is_off() => api.generate(custom, Some(note.to_owned())),
            Some(_) => Err(OastError::Disabled),
            None if self.is_off() => Err(OastError::Disabled),
            None => Err(OastError::Unreachable("no engine".into())),
        };
        match result {
            Ok(p) => {
                let shown = if url {
                    format!("http://{p}")
                } else {
                    p.to_string()
                };
                self.full.insert(p.id().clone(), p.to_string());
                self.notes.insert(p.id().clone(), note.to_owned());
                let fresh = PayloadSummary {
                    record: hexe_core::oast::PayloadRecord {
                        payload: p.clone(),
                        created: SystemTime::now(),
                        note: Some(note.to_owned()),
                    },
                    hits: 0,
                };
                self.payloads.rows.insert(0, fresh.clone());
                self.payloads.fresh.push(fresh);
                self.last_copied = Some(shown.clone());
                cx.request(AppRequest::Copy { text: shown, what });
                if let Some(t) = toast {
                    cx.toast(t, ToastLevel::Success);
                }
                self.payloads.reload(api);
            }
            Err(OastError::Disabled) => cx.toast(crate::engine::OAST_OFF, ToastLevel::Warn),
            Err(OastError::InvalidCustomData(_)) => {
                cx.toast(text::CUSTOM_INVALID, ToastLevel::Warn);
            }
            Err(_) => cx.toast(text::NOT_READY_COPY, ToastLevel::Warn),
        }
    }

    fn poll_now(&mut self, api: Option<&dyn OracleApi>, cx: &mut ToolCx) {
        match (&self.health, api) {
            (OastHealth::Off, _) => cx.toast(crate::engine::OAST_OFF, ToastLevel::Warn),
            (OastHealth::Starting, _) | (_, None) => cx.toast(text::STARTING, ToastLevel::Info),
            (OastHealth::Stopped { .. }, Some(_)) => {
                cx.toast("Oracle stopped · see header", ToastLevel::Info);
            }
            (_, Some(api)) => {
                if !self.polling {
                    self.polling = true;
                    api.poll_now();
                }
            }
        }
    }

    /// "Start a new Oracle client": always the destructive dialog
    /// (§6.6, QA-27), whether a client runs or the saved one is unusable;
    /// old payloads stop reporting either way. It is irreversible, so it
    /// is answered like the privacy notice: `Cancel` is the default, no
    /// letter and not the action's own chord confirm, and input in the
    /// first [`CONSENT_GRACE`] is discarded. It waits its turn behind an
    /// open overlay (`ConfirmWhenFree`).
    fn new_client(&mut self, cx: &mut ToolCx) {
        let saved_unusable = match &self.health {
            OastHealth::Off => {
                cx.toast(crate::engine::OAST_OFF, ToastLevel::Warn);
                return;
            }
            OastHealth::Stopped {
                new_client: true, ..
            } => true,
            OastHealth::Stopped { .. } | OastHealth::Starting => {
                cx.toast(text::STARTING, ToastLevel::Info);
                return;
            }
            OastHealth::Ok | OastHealth::Unreachable { .. } => false,
        };
        if self.pending.any(|p| *p == Pending::NewClient) {
            return; // one is open or queued
        }
        let first = if saved_unusable {
            "Payloads of the saved client stop reporting"
        } else {
            "Payloads you already used stop reporting"
        };
        let mut dialog = Dialog::confirm(
            ToolId::Oast,
            "Start a new Oracle client?",
            vec![
                first.to_owned(),
                "Interactions received so far are kept".to_owned(),
            ],
            "Tab, Enter starts it · Esc keeps the current one".to_owned(),
            "New client",
            true,
        );
        dialog.selected = crate::dialog::Button::Cancel;
        dialog.accelerators = false;
        dialog.grace = CONSENT_GRACE;
        self.pending.ask(&dialog, Pending::NewClient);
        cx.request(AppRequest::ConfirmWhenFree(Box::new(dialog)));
    }

    /// The privacy notice (§12.2) for `server`.
    ///
    /// Answer safety (R1): it arrives on its own while the user may be
    /// typing, and accepting shares data with a third party, so `Keep it
    /// off` is the default, no letter answers it, and input in the first
    /// [`CONSENT_GRACE`] is discarded. The body is two paragraphs the
    /// dialog word-wraps (never cut with `…`).
    pub fn consent_dialog(server_url: &str) -> Dialog {
        // A plugin provider (PC7) arrives as `◇ <id> (<granted hosts>)`:
        // shown whole (the paragraph wraps), since the hosts are what the
        // user agrees to; it is not a URL to shorten or classify.
        let provider = server_url.starts_with("◇ ");
        let host = if provider {
            text::fit(&text::clean(server_url), 160)
        } else {
            text::fit(&text::server_host(server_url), 30)
        };
        let public = !provider && text::is_public(server_url);
        let (label, who, self_host) = if provider {
            ("", "The server's operator", "")
        } else if public {
            (
                "public interactsh server",
                "Whoever runs it",
                " Self-host for sensitive engagements.",
            )
        } else {
            // Already self-hosted: no advice to self-host.
            ("your server", "The server's operator", "")
        };
        let mut d = Dialog::confirm(
            ToolId::Oast,
            "Turn on Oracle?",
            Vec::new(),
            "Tab, Enter turns it on · Esc keeps it off".to_owned(),
            "Turn on",
            false,
        );
        d.cancel = "Keep it off".to_owned();
        d.selected = crate::dialog::Button::Cancel;
        d.accelerators = false;
        d.grace = CONSENT_GRACE;
        d.paragraphs = true;
        d.message = vec![
            if label.is_empty() {
                format!("Server: {host}")
            } else {
                format!("Server: {host} ({label})")
            },
            format!(
                "{who} sees every hit on your payloads: the IP addresses of the \
                 systems you test and of their DNS resolvers, and full HTTP \
                 requests and SMTP sessions.{self_host} Test only systems you \
                 are authorised to test."
            ),
        ];
        d
    }

    fn table_action(
        &mut self,
        action: &Action,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let page = i32::try_from(self.table.view_rows().max(1)).unwrap_or(i32::MAX);
        match action {
            Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                // Home/End/page through the shared list navigation
                // (roles-tables §2.2); the detail reload stays here,
                // with the caller's api, as the arms had it.
                let handled = super::list_nav::handle_list_nav(self, action, page, cx);
                self.after_selection(api);
                handled
            }
            Action::Confirm => {
                if self.table.selected().is_some() {
                    self.interaction_panes.set_focus(DETAIL);
                }
                Handled::Yes
            }
            Action::Copy => {
                let Some(row) = self.table.selected_row() else {
                    return Handled::No;
                };
                let full = self.payload_string(row);
                cx.request(AppRequest::Copy {
                    text: full,
                    what: text::COPIED_ROW,
                });
                Handled::Yes
            }
            Action::SendToRecast => self.send_to_recast(cx),
            _ => Handled::No,
        }
    }

    fn detail_action(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if *action == Action::SendToRecast {
            return self.send_to_recast(cx);
        }
        // The message role: the view switch, caret, selection, mouse; a
        // selection's copy is the app's, through `focused_editor`.
        if self.detail.pane_mut().is_some_and(|p| p.handle(action, cx))
            || self.exchange().run(action, cx)
        {
            return Handled::Yes;
        }
        Handled::No
    }

    /// What the shown interaction's exchange verbs act on: an HTTP
    /// callback's request and the Oracle server that recorded it (so
    /// nothing reaches the original target). Oracle has no Traffic row.
    pub(crate) fn exchange(&self) -> Exchange {
        let Some(l) = self.detail.loaded.as_ref() else {
            return Exchange::default();
        };
        let Some(http) = l.record.interaction.http.as_ref() else {
            return Exchange::default();
        };
        Exchange {
            target: self.callback_target(&l.record.interaction, http.protocol),
            request: Some(http.request.clone()),
            response: http.response.clone(),
            ..Exchange::default()
        }
    }

    fn payloads_action(
        &mut self,
        action: &Action,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let page = i32::try_from(self.payloads.view_rows.max(1)).unwrap_or(i32::MAX);
        match action {
            Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                // Home/End/page through the shared list navigation
                // (roles-tables §2.2); the payloads' edges are the plain
                // edge rows (the default `nav_edge`).
                return super::list_nav::handle_list_nav(self, action, page, cx);
            }
            Action::Confirm => {
                return self.command(OastCmd::FilterPayload, api, cx);
            }
            Action::Cancel => return self.command(OastCmd::ShowInteractions, api, cx),
            Action::Copy => {
                let Some(p) = self.payloads.current() else {
                    return Handled::No;
                };
                let s = p.record.payload.to_string();
                self.last_copied = Some(s.clone());
                cx.request(AppRequest::Copy {
                    text: s,
                    what: text::COPIED_ROW,
                });
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// A key, paste or command while the field is open; `None` lets the
    /// action through (navigation the field does not use).
    fn field_action(
        &mut self,
        action: &Action,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        let field = self.field.as_mut()?;
        let max = match field.kind {
            FieldKind::Custom => MAX_CUSTOM * 4,
            FieldKind::Note(_) => MAX_NOTE,
        };
        match action {
            Action::Cancel | Action::Oast(OastCmd::ShowInteractions) => {
                self.field = None;
            }
            Action::Confirm => self.submit_field(api, cx),
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE && *key == Key::Enter => {
                self.submit_field(api, cx);
            }
            // The shared one-line input (E8): typing, word deletes,
            // select all, a paste.
            Action::Key(_) | Action::Paste(_) | Action::SelectAll => {
                field.text.limit(max);
                field.text.handle(action);
            }
            // Focus changes and clicks elsewhere close it.
            Action::FocusNext | Action::FocusPrev | Action::Click(_) => {
                self.field = None;
                return None;
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    fn submit_field(&mut self, api: Option<&dyn OracleApi>, cx: &mut ToolCx) {
        let Some(field) = self.field.clone() else {
            return;
        };
        match field.kind {
            FieldKind::Custom => {
                if !field.valid() {
                    return; // the error line says why
                }
                self.field = None;
                let custom = field.text.to_ascii_lowercase();
                let custom = (!custom.is_empty()).then_some(custom);
                let what = if custom.is_some() {
                    text::COPIED_CUSTOM
                } else {
                    text::COPIED
                };
                self.copy_new(custom.as_deref(), false, what, None, api, cx);
            }
            FieldKind::Note(id) => {
                self.field = None;
                let note = field.text.trim().to_owned();
                let note = (!note.is_empty()).then_some(note);
                if let Some(api) = api {
                    api.set_note(id.clone(), note.clone());
                }
                match &note {
                    Some(n) => self.notes.insert(id.clone(), n.clone()),
                    None => self.notes.remove(&id),
                };
                for p in &mut self.payloads.rows {
                    if *p.record.payload.id() == id {
                        p.record.note = note.clone();
                    }
                }
            }
        }
    }

    fn row_click(
        &mut self,
        pane: usize,
        row: u64,
        double: bool,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        match self.view {
            View::Interactions if pane == TABLE => {
                self.interaction_panes.set_focus(TABLE);
                self.table.select(row);
                self.after_selection(api);
                if double {
                    self.interaction_panes.set_focus(DETAIL);
                }
            }
            View::Payloads => {
                self.payloads.select(row);
                if double {
                    return self.command(OastCmd::FilterPayload, api, cx);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// The HTTP response shown in the detail pane (full, from the loaded
    /// record), if the Response chip is on.
    pub fn shown_response(&self) -> Option<&HttpMessage> {
        if self.is_off()
            || self.view != View::Interactions
            || self.detail.part != Some(Part::Response)
        {
            return None;
        }
        let l = self.detail.loaded.as_ref()?;
        l.record.interaction.http.as_ref()?.response.as_ref()
    }

    /// Hands the shown response to the Render view.
    fn sync_render(&mut self, cx: &mut ToolCx) {
        let msg = self.shown_response().cloned();
        self.render.set_subject(msg.as_ref(), cx);
    }

    /// Render view actions, and scrolling while the detail pane shows a
    /// render; `None` for everything else.
    fn render_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.field.is_some() {
            return None;
        }
        self.sync_render(cx);
        if let Action::Render(cmd) = action {
            if !self.render.has_subject() {
                return Some(crate::render_view::no_response(cx, false));
            }
            return self.render.run(*cmd, cx).then_some(Handled::Yes);
        }
        // The detail pane's number means something else in Payloads.
        if self.view == View::Interactions {
            let focused = self.focus() == DETAIL;
            if let Some(h) =
                crate::render_view::selection_action(&mut self.render, DETAIL, focused, action, cx)
            {
                return Some(h);
            }
        }
        if self.focus() != DETAIL || !self.render.rendering() {
            return None;
        }
        crate::render_view::scroll_action(&mut self.render, action).then_some(Handled::Yes)
    }

    fn send_to_recast(&mut self, cx: &mut ToolCx) -> Handled {
        let Some(l) = self.detail.loaded.as_ref() else {
            cx.toast("Select an HTTP interaction first", ToastLevel::Info);
            return Handled::Yes;
        };
        let Some(http) = l.record.interaction.http.as_ref() else {
            cx.toast("Only HTTP interactions go to Recast", ToastLevel::Info);
            return Handled::Yes;
        };
        let Some(target) = self.callback_target(&l.record.interaction, http.protocol) else {
            cx.toast("No Oracle server to send to", ToastLevel::Info);
            return Handled::Yes;
        };
        // §4.2 R2: the Host still names the payload, so Send records a hit
        // from the tester; the tab and the toast say so. Nothing is sent.
        cx.request(AppRequest::SendToRecastAs {
            request: http.request.clone(),
            target,
            title: format!("Oracle #{}", l.record.seq.0),
            caution: text::RECAST_CAUTION,
        });
        Handled::Yes
    }

    /// Where a Recast copy of an HTTP callback goes: the Oracle
    /// server that recorded it (so nothing reaches the original target),
    /// from the record's server, else the configured `server_url`; never
    /// parsed back out of display text. The port is the protocol's
    /// default unless the configured URL names that host with this scheme
    /// on another port (a self-hosted server).
    pub fn callback_target(
        &self,
        i: &hexe_core::oast::Interaction,
        protocol: HttpProtocol,
    ) -> Option<Target> {
        let (scheme, https, default) = match protocol {
            HttpProtocol::Http => (Scheme::Http, false, 80),
            HttpProtocol::Https => (Scheme::Https, true, 443),
        };
        let (url_https, url_host, url_port) = text::server_endpoint(&self.setup.server_url);
        let host = match &i.server {
            Some(s) if !s.address.is_empty() => s.address.clone(),
            _ if !url_host.is_empty() => url_host.clone(),
            _ => return None,
        };
        let port = if host.eq_ignore_ascii_case(&url_host) && url_https == https {
            url_port
        } else {
            default
        };
        Some(Target::new(scheme, host, port))
    }

    /// Loads the selected interaction if it is not the one shown.
    fn after_selection(&mut self, api: Option<&dyn OracleApi>) {
        let want = self.table.selected();
        if want == self.detail.seq {
            return;
        }
        self.detail.seq = want;
        self.detail.loaded = None;
        self.detail.error = None;
        self.detail.part = None;
        self.detail.request = match (want, api) {
            (Some(seq), Some(api)) => Some(api.load(seq)),
            _ => None,
        };
    }

    /// The full payload string of `row` (from the payload list when known).
    pub fn payload_string(&self, row: &InteractionSummary) -> String {
        if let Some(full) = self.full.get(&row.payload_id) {
            return full.clone();
        }
        let base = match &row.custom_data {
            Some(c) => format!("{}.{}", c, row.payload_id),
            None => row.payload_id.to_string(),
        };
        match &row.server {
            Some(s) => format!("{base}.{}", s.address),
            None => base,
        }
    }

    /// Asks the store for the records of interactions' payloads that the
    /// payload list (the newest 500) did not
    /// bring, so every Note resolves (QA-111: a 3,000-request Ritual
    /// attack's early payloads showed an empty Note). One lookup at a time,
    /// at most [`MAX_LOOKUP`] ids; only once the list itself has loaded.
    fn resolve_notes(&mut self, api: Option<&dyn OracleApi>) {
        let Some(api) = api else {
            return;
        };
        if self.records.is_some() || !self.payloads.loaded {
            return;
        }
        if self.known.len() > MAX_KNOWN {
            // Bounded: forgetting only costs a lookup again.
            self.known.clear();
            self.known.extend(self.notes.keys().cloned());
        }
        let mut ids: Vec<PayloadId> = Vec::new();
        for row in self.table.rows() {
            let id = &row.payload_id;
            if !self.known.contains(id) && !self.notes.contains_key(id) && !ids.contains(id) {
                ids.push(id.clone());
                if ids.len() >= MAX_LOOKUP {
                    break;
                }
            }
        }
        if ids.is_empty() {
            return;
        }
        let request = api.records(ids.clone());
        self.records = Some((request, ids));
    }

    // ---- engine notices ---------------------------------------------------

    /// Handles a notice with `api` for follow-up requests.
    pub fn notice(&mut self, notice: &EngineNotice, api: Option<&dyn OracleApi>, cx: &mut ToolCx) {
        match notice {
            EngineNotice::OastStatus(h) => {
                let was_ready = self.ready();
                self.health = h.clone();
                if *h == OastHealth::Off && self.setup.configured && self.consent.is_some() {
                    self.declined = true;
                }
                if !matches!(h, OastHealth::Starting) {
                    self.consent = None;
                }
                if self.ready() && !was_ready {
                    if !self.table.loaded() {
                        self.table.requery(api);
                    }
                    self.payloads.reload(api);
                }
            }
            EngineNotice::OastInteraction(s) => {
                self.table.on_added(s);
                if !self.known.contains(&s.payload_id) && !self.notes.contains_key(&s.payload_id) {
                    self.resolve_notes(api);
                }
                for p in &mut self.payloads.rows {
                    if *p.record.payload.id() == s.payload_id {
                        p.hits = p.hits.saturating_add(1);
                    }
                }
                if self.view == View::Payloads {
                    self.unseen_view = self.unseen_view.saturating_add(1);
                }
                // The first hit selects nothing: no record loads for a stream.
            }
            // The engine coalesced a flood: read the store again.
            EngineNotice::OastResync { .. } => {
                self.table.requery(api);
                self.payloads.reload(api);
            }
            EngineNotice::OastPage { request, result } => {
                if self.table.on_page(*request, result) {
                    self.after_selection(api);
                    self.resolve_notes(api);
                }
            }
            EngineNotice::OastPayloadRecords { request, result } => {
                let Some((asked, ids)) = self.records.take() else {
                    return;
                };
                if asked != *request {
                    self.records = Some((asked, ids));
                    return;
                }
                match result {
                    Ok(found) => {
                        for r in found {
                            let id = r.payload.id().clone();
                            self.full.insert(id.clone(), r.payload.to_string());
                            if let Some(n) = &r.note {
                                self.notes.insert(id, n.clone());
                            }
                        }
                        // Unknown ids (another client's, damaged rows) are
                        // not asked for again either.
                        self.known.extend(ids);
                        self.resolve_notes(api);
                    }
                    Err(e) => {
                        tracing::warn!(target: "hexe::oast", error = %e, "payload notes not loaded");
                        self.known.extend(ids);
                    }
                }
            }
            EngineNotice::OastCount { request, result } => {
                self.table.on_count(*request, result);
            }
            EngineNotice::OastRecord { request, result } => {
                if self.detail.request != Some(*request) {
                    return;
                }
                self.detail.request = None;
                let Some(seq) = self.detail.seq else {
                    return;
                };
                match result {
                    Ok(Some(r)) => {
                        self.detail.loaded = Some(load(r));
                        self.detail.part =
                            (r.interaction.kind == InteractionKind::Http).then_some(Part::Request);
                    }
                    Ok(None) => self.detail.error = Some((seq, "not found".to_owned())),
                    Err(e) => self.detail.error = Some((seq, e.clone())),
                }
            }
            EngineNotice::OastPayloads { request, result } => {
                if self.payloads.request != Some(*request) {
                    return;
                }
                self.payloads.request = None;
                self.payloads.loaded = true;
                match result {
                    Ok(rows) => {
                        self.payloads.error = None;
                        for p in rows {
                            let id = p.record.payload.id().clone();
                            self.known.insert(id.clone());
                            self.full.insert(id.clone(), p.record.payload.to_string());
                            match &p.record.note {
                                Some(n) => self.notes.insert(id, n.clone()),
                                None => self.notes.remove(&id),
                            };
                        }
                        if self.last_copied.is_none() {
                            self.last_copied =
                                rows.iter().find_map(|p| match p.record.note.as_deref() {
                                    Some("Copied") => Some(p.record.payload.to_string()),
                                    Some("Copied as URL") => {
                                        Some(format!("http://{}", p.record.payload))
                                    }
                                    _ => None,
                                });
                        }
                        self.payloads.more = rows.len() >= PAYLOAD_PAGE;
                        let mut rows = rows.clone();
                        self.payloads
                            .fresh
                            .retain(|f| !rows.iter().any(|r| r.record.payload == f.record.payload));
                        for f in self.payloads.fresh.iter().rev() {
                            rows.insert(0, f.clone());
                        }
                        self.payloads.rows = rows;
                        let sel = self.payloads.selected;
                        self.payloads.select(sel);
                        self.resolve_notes(api);
                    }
                    Err(e) => self.payloads.error = Some(e.clone()),
                }
            }
            EngineNotice::OastPolled(r) => {
                if r.last_ok.is_some() {
                    self.last_ok = r.last_ok;
                }
                if r.requested && self.polling {
                    self.polling = false;
                    if !r.ok {
                        cx.toast(text::POLL_FAILED, ToastLevel::Warn);
                    } else if r.new == 0 {
                        cx.toast(text::POLLED_NONE, ToastLevel::Info);
                    }
                }
            }
            EngineNotice::OastConsent { server } => {
                self.consent = Some(server.clone());
                // One notice at a time: the engine waits for one answer.
                if !self.pending.any(|p| *p == Pending::Consent) {
                    let dialog = Self::consent_dialog(server);
                    self.pending.ask(&dialog, Pending::Consent);
                    cx.request(AppRequest::ConfirmWhenFree(Box::new(dialog)));
                }
            }
            _ => {}
        }
    }

    /// The answer to the dialog `id` this tool opened.
    pub fn answer(&mut self, id: DialogId, confirmed: bool, api: Option<&dyn OracleApi>) {
        match self.pending.answer(id) {
            Some(Pending::Consent) => {
                if !confirmed {
                    self.declined = true;
                }
                if let Some(api) = api {
                    api.consent(confirmed);
                }
            }
            Some(Pending::NewClient) if confirmed => {
                // The old client's payloads stop reporting: the bar must
                // not offer one of them.
                self.last_copied = None;
                if let Some(api) = api {
                    api.reset_client();
                }
            }
            Some(Pending::NewClient) | None => {}
        }
    }
}

/// Builds the viewers for a loaded interaction.
fn load(r: &StoredInteraction) -> Loaded {
    let i = &r.interaction;
    let (main, response) = match i.kind {
        InteractionKind::Http => match &i.http {
            Some(h) => (
                Some(h.request.as_bytes().to_vec()),
                h.response.as_ref().map(|m| m.as_bytes().to_vec()),
            ),
            None => (None, None),
        },
        InteractionKind::Dns => (i.dns.as_ref().map(|d| dns_view(&d.raw_query)), None),
        InteractionKind::Smtp => (
            i.smtp.as_ref().map(|s| s.conversation.as_bytes().to_vec()),
            None,
        ),
    };
    let kind = if i.kind == InteractionKind::Http {
        Kind::Http
    } else {
        Kind::Bytes
    };
    let viewer = |bytes: Vec<u8>, response: bool| {
        let msg = if response {
            HttpMessage::response(bytes)
        } else {
            HttpMessage::request(bytes)
        };
        let mut pane = Pane::new(
            kind,
            EditorOptions {
                line_numbers: false,
                wrap: true,
                read_only: true,
                show_status: false,
                ..EditorOptions::default()
            },
        );
        pane.set_message(&msg);
        pane
    };
    let main = main.map(|b| viewer(b, false));
    let response = response.map(|b| viewer(b, true));
    Loaded {
        record: r.clone(),
        main,
        response,
    }
}

/// The DNS query as shown: text when it is text (interactsh sends a
/// dig-style dump), else a one-line head and the packet as a body, which
/// the viewer shows as read-only hex.
fn dns_view(raw: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(raw).is_ok_and(|s| {
        s.chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'))
    });
    if text {
        return raw.to_vec();
    }
    let mut out = format!("; binary DNS query, {} bytes\r\n\r\n", raw.len()).into_bytes();
    out.extend_from_slice(raw);
    out
}

/// The protocol word of the detail title (`HTTPS`, `SMTPS`).
pub fn protocol_word(i: &hexe_core::oast::Interaction) -> &'static str {
    match i.kind {
        InteractionKind::Dns => "DNS",
        InteractionKind::Http => match i.http.as_ref().map(|h| h.protocol) {
            Some(HttpProtocol::Https) => "HTTPS",
            _ => "HTTP",
        },
        InteractionKind::Smtp => match i.smtp.as_ref().map(|s| s.protocol) {
            Some(SmtpProtocol::Smtps) => "SMTPS",
            _ => "SMTP",
        },
    }
}

/// A DNS row that is likely a resolver's NS lookup (QNAME minimisation):
/// `NS` with no custom data (§3.4).
pub fn is_ns_minimisation(row: &InteractionSummary) -> bool {
    row.kind == InteractionKind::Dns && row.detail == "NS query" && row.custom_data.is_none()
}

/// What the app knows about the Oracle tab: its title, keymap context,
/// `[layout.oast]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::OastCmd;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[
        LensPlacement::home(
            Lens::Signals,
            Action::Oast(OastCmd::Show),
            Count::OastUnseen,
        ),
        LensPlacement::view(
            Lens::Signals,
            LensView::Oracle,
            "oracle",
            Action::Oast(OastCmd::Show),
        ),
    ];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        6,
        "Oracle",
        Action::Oast(OastCmd::Show),
        Count::OastUnseen,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Oracle"),
        keymap_context: Some(Context::Oracle),
        layout_key: Cow::Borrowed("oast"),
        category: Some(Category::Oracle),
        settings_section: Some(SectionId::Oracle),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Oracle {
    fn id(&self) -> ToolId {
        ToolId::Oast
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        self.panes_ref()
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        self.panes_mut_ref()
    }

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the lens is drawn from its tree (`tree.rs`).
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        use Context::*;
        if self.is_off() {
            return vec![Oracle];
        }
        match (self.view, pane) {
            (View::Interactions, TABLE) => vec![List, Interactions, Oracle],
            // The viewer's find field has the keys.
            (View::Interactions, _) if self.detail.pane().is_some_and(Pane::typing) => {
                vec![TextInput, Oracle]
            }
            (View::Interactions, _) => vec![Editor, Oracle],
            (View::Payloads, _) if self.field.is_some() => {
                vec![TextInput, List, Payloads, Oracle]
            }
            (View::Payloads, _) => vec![List, Payloads, Oracle],
        }
    }

    fn focused_title(&self) -> &'static str {
        if self.is_off() {
            return "Off";
        }
        let panes = self.panes_ref();
        panes.specs().get(panes.focus()).map_or("", |s| s.title)
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        // A row: select it, as a click would.
        if matches!(at.target, Some(HitTarget::Row { .. })) {
            self.handle(&Action::Click(at.clone()), cx);
        }
    }

    /// The Oracle menu (E3): the selected payload's actions, the
    /// three ways to copy a new payload (the URL and custom-data variants
    /// live here and in the palette, `oracle.md` §7), then the view.
    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        // As the hints: nothing to offer until the client is up.
        let up = matches!(self.health, OastHealth::Ok | OastHealth::Unreachable { .. });
        if self.is_off() || self.field.is_some() || !up {
            return None;
        }
        if let MenuTarget::Pointer(p) = at {
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        // E6: the Render view copies its own text, not the hidden editor's.
        if self.view == View::Interactions && self.focus() == DETAIL && self.render.rendering() {
            // Oracle sends an interaction to Recast only.
            let send = vec![Item::new(Action::SendToRecast).into()];
            return Some(Menu::new(crate::render_view::menu_entries(
                &self.render,
                send,
            )));
        }
        let (has, none) = match self.view {
            View::Payloads => (self.payloads.current().is_some(), "no payload selected"),
            View::Interactions => (
                self.table.selected_row().is_some(),
                "no interaction selected",
            ),
        };
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Copy)
                .label("Copy payload")
                .enabled_if(has, none)
                .into(),
            Item::new(Action::Oast(OastCmd::FilterPayload))
                .enabled_if(has, none)
                .into(),
        ];
        if self.view == View::Payloads {
            entries.push(
                Item::new(Action::Oast(OastCmd::PayloadNote))
                    .enabled_if(has, none)
                    .into(),
            );
        }
        entries.push(Entry::Separator);
        entries.extend([
            Item::new(Action::Oast(OastCmd::CopyPayload)).into(),
            Item::new(Action::Oast(OastCmd::CopyPayloadUrl)).into(),
            Item::new(Action::Oast(OastCmd::CopyPayloadCustom)).into(),
            Entry::Separator,
        ]);
        if self.view == View::Interactions && self.focus() == DETAIL {
            // The viewer: its own rows, then the message role's.
            if let Some(p) = self.detail.pane() {
                entries.extend([
                    Item::new(Action::OastPollNow).into(),
                    Item::new(Action::Oast(OastCmd::ShowPayloads)).into(),
                ]);
                return Some(message::menu(p, &self.exchange(), entries));
            }
        }
        match self.view {
            View::Payloads => {
                entries.push(Item::new(Action::Oast(OastCmd::ShowInteractions)).into());
            }
            View::Interactions => entries.extend([
                Item::new(Action::OastPollNow).into(),
                Item::new(Action::Oast(OastCmd::SelectNewest)).into(),
                Item::new(Action::Oast(OastCmd::FilterClear)).into(),
                Item::new(Action::Oast(OastCmd::ShowPayloads)).into(),
            ]),
        }
        Some(Menu::new(entries))
    }

    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        if self.is_off() || self.view != View::Interactions || self.focus() != DETAIL {
            return None;
        }
        // The Render view hides the response editor.
        if self.render.rendering() {
            return None;
        }
        Some(FocusedEditor {
            editor: self.detail.editor()?,
            context: EditorContext::Other,
            stem: "oracle-interaction",
        })
    }

    fn hints(&self) -> &'static [Hint] {
        if self.is_off() || !matches!(self.health, OastHealth::Ok | OastHealth::Unreachable { .. })
        {
            return &[];
        }
        if let Some(f) = &self.field {
            return match f.kind {
                FieldKind::Custom => CUSTOM_HINTS,
                FieldKind::Note(_) => NOTE_HINTS,
            };
        }
        match self.view {
            View::Payloads if self.payloads.rows.is_empty() => PAYLOADS_EMPTY_HINTS,
            View::Payloads => PAYLOAD_HINTS,
            View::Interactions if self.focus() == TABLE => {
                if self.table.rows().is_empty() {
                    EMPTY_HINTS
                } else if self.table.filter().active() {
                    FILTERED_HINTS
                } else {
                    ROWS_HINTS
                }
            }
            View::Interactions => match self.detail.part {
                Some(Part::Request) => REQUEST_HINTS,
                Some(Part::Response) if self.render.rendering() => RENDERING_HINTS,
                Some(Part::Response) => RESPONSE_HINTS,
                None => DETAIL_HINTS,
            },
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if self.is_off() {
            return;
        }
        match (self.view, pane) {
            (View::Interactions, TABLE) => self.table.scroll_by(delta),
            (View::Interactions, _) if self.render.rendering() => self.render.wheel(delta, wheel),
            (View::Interactions, _) => {
                if let Some(p) = self.detail.pane_mut() {
                    p.handle(wheel, _cx);
                }
            }
            (View::Payloads, _) => {
                let rows = self.payloads.rows.len();
                let max = rows.saturating_sub(self.payloads.view_rows.max(1));
                let top = i64::try_from(self.payloads.top).unwrap_or(0) + i64::from(delta);
                self.payloads.top = usize::try_from(top.max(0)).unwrap_or(0).min(max);
            }
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_ROWS, LayoutNote::Area(r)) => {
                    changed |= self.table.set_view_rows(usize::from(r.height));
                }
                (SLOT_PAYLOADS, LayoutNote::Area(r)) => {
                    let rows = usize::from(r.height).max(1);
                    if rows != self.payloads.view_rows {
                        self.payloads.view_rows = rows;
                        let sel = self.payloads.selected;
                        self.payloads.select(sel);
                        changed = true;
                    }
                }
                (SLOT_EDITOR, LayoutNote::Editor(view)) => {
                    if let Some(p) = self.detail.pane_mut() {
                        changed |= p.set_layout(view);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        let api = api_of(cx);
        self.notice(notice, api.as_ref().map(|a| a as &dyn OracleApi), cx);
        self.render.on_engine(notice);
        if let Some(l) = self.detail.loaded.as_mut() {
            for p in [l.main.as_mut(), l.response.as_mut()].into_iter().flatten() {
                p.on_engine(notice);
            }
        }
        self.sync_render(cx);
    }

    /// Show interactions for a payload from another tool (a Ritual
    /// result row, K6): the Interactions view filtered to it.
    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        let AppRequest::ShowOastPayload(id) = request else {
            return false;
        };
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn OracleApi);
        self.table.set_payload(Some(id.clone()), api);
        self.show_view(View::Interactions, api);
        self.interaction_panes.set_focus(TABLE);
        self.after_selection(api);
        true
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if let Some(h) = self.render_action(action, cx) {
            return h;
        }
        let api = api_of(cx);
        let handled = self.act(action, api.as_ref().map(|a| a as &dyn OracleApi), cx);
        self.sync_render(cx);
        handled
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Oracle {
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // The shown exchange's messages as stored (the message role).
        self.exchange().save_source()
    }

    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use super::findings::source::{self, FindingSource, SourceExchange};
        use hexe_core::findings::{OriginKind, Side};
        // V3: an HTTP callback (request and response as recorded).
        if self.is_off() || self.view != View::Interactions {
            return Err("no interaction selected");
        }
        let l = self
            .detail
            .loaded
            .as_ref()
            .ok_or("no interaction selected")?;
        let http = l.record.interaction.http.as_ref().ok_or("not HTTP")?;
        let target = self
            .callback_target(&l.record.interaction, http.protocol)
            .ok_or("no server")?;
        let highlight = if self.focus() == DETAIL {
            match self.detail.part {
                Some(Part::Response) => l
                    .response
                    .as_ref()
                    .map(Pane::editor)
                    .zip(http.response.as_ref())
                    .and_then(|(ed, r)| {
                        source::selection_highlight(ed, Side::Response, r.as_bytes())
                    }),
                _ => l.main.as_ref().map(Pane::editor).and_then(|ed| {
                    source::selection_highlight(ed, Side::Request, http.request.as_bytes())
                }),
            }
        } else {
            None
        };
        let src = FindingSource::new(
            SourceExchange::Bytes {
                request: http.request.clone(),
                response: http.response.clone(),
            },
            http.request.as_bytes(),
            target,
            OriginKind::Oracle,
            format!("Oracle #{}", l.record.seq.0),
        );
        Ok(src.with_highlight(highlight))
    }

    fn render_source(&self) -> Option<crate::render_view::RenderSource> {
        if self.is_off() || self.view != View::Interactions || self.focus() != DETAIL {
            return None;
        }
        self.render.source()
    }
}

impl crate::tools::Modal for Oracle {
    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let api = api_of(cx);
        self.answer(id, confirmed, api.as_ref().map(|a| a as &dyn OracleApi));
    }
}

impl crate::tools::Lifecycle for Oracle {
    fn deadline(&self) -> Option<Instant> {
        [
            self.detail.editor().and_then(Editor::next_deadline),
            self.render.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.render.on_tick(now, cx);
        if let Some(p) = self.detail.pane_mut() {
            p.editor_mut().tick();
        }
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

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn OracleApi);
        if self.ready() {
            self.table.requery(api);
            self.payloads.reload(api);
        }
        self.render.attach(cx);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn OracleApi);
        if self.ready() {
            self.payloads.reload(api);
            if !self.table.loaded() {
                self.table.requery(api);
            }
        }
        // R5 QA-543: re-render what a left tab cancelled.
        self.render.attach(cx);
    }
}

impl crate::tools::LensData for Oracle {
    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self, cx)
    }

    fn strip_row(&self) -> bool {
        // The off state draws no strip (one centred notice).
        !self.is_off()
    }
}

impl crate::tools::Resizable for Oracle {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // PL2: one saved view, Interactions (a layout tree), whichever pane
    // `panes()` shows now (restored while Oracle is off too).
    fn layout_views(&self) -> &'static [&'static str] {
        &["interactions"]
    }

    fn view_tree(&self, view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        (view == 0).then(|| self.interaction_panes.layout())
    }

    fn view_tree_mut(&mut self, view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        if view == 0 {
            Some(self.interaction_panes.layout_mut())
        } else {
            None
        }
    }

    // PL: Interactions' table│detail is Oracle's only split, so
    // `[layout.oast]` is always that split's: kept while Oracle starts off
    // (or on Payloads) and drawn once Interactions shows.
    fn split_persist(&self) -> (Option<crate::tools::Orientation>, Option<Vec<u16>>) {
        (
            self.interaction_panes.orientation(),
            self.interaction_panes.ratio().map(<[u16]>::to_vec),
        )
    }

    fn apply_split(
        &mut self,
        orientation: Option<crate::tools::Orientation>,
        ratio: Option<&[u16]>,
    ) {
        self.interaction_panes.apply_layout(orientation, ratio);
    }
}

/// The focused list's navigation (roles-tables §2.2): the payloads in
/// their view, the interactions table while it has the keys. The
/// table's End is `select_last` (the unseen badge cleared, follow back
/// on). The detail reload (`after_selection`) stays in `table_action`,
/// with the caller's api.
impl super::list_nav::ListNav for Oracle {
    fn nav_len(&self) -> usize {
        match self.view {
            View::Payloads => self.payloads.rows.len(),
            View::Interactions if self.focus() == TABLE => self.table.rows().len(),
            _ => 0,
        }
    }

    fn nav_selected(&self) -> Option<usize> {
        match self.view {
            View::Payloads => Some(self.payloads.selected),
            View::Interactions if self.focus() == TABLE => self.table.selected_index(),
            _ => None,
        }
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        match self.view {
            View::Payloads => self.payloads.select(i),
            View::Interactions if self.focus() == TABLE => self.table.select(i),
            _ => {}
        }
    }

    fn nav_edge(&mut self, edge: super::list_nav::NavEdge, cx: &mut ToolCx) {
        use super::list_nav::NavEdge;
        match (self.view, edge) {
            (View::Interactions, NavEdge::Bottom) if self.focus() == TABLE => {
                self.table.select_last();
            }
            _ => {
                let Some(last) = self.nav_len().checked_sub(1) else {
                    return;
                };
                let i = if edge == NavEdge::Top { 0 } else { last };
                self.nav_select(i, cx);
            }
        }
    }
}
