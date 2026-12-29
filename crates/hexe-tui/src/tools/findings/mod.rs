//! Findings (V2/V3): the tab where testers record, classify and prove
//! vulnerabilities (`docs/ux/findings.md`, design `docs/design/findings.md`).
//!
//! Layout (picked 2026-12-22, "B, Page"): the **list** stands on the left
//! bar as this view's page ([`side`]), by severity; the body shows the open
//! finding as a **page** ([`page`]): the decision, the user's note
//! ([`note`]), and the places it was seen at with the lines that prove it.
//! `Details…` puts the rare fields there instead (**Detail**, and the
//! **Viewer** with a Markdown text or an evidence item), `whole message`
//! the Viewer alone; `Esc` goes back. Without the left bar (under 100
//! columns, or hidden) the list and the content share the body, one at a
//! time.
//!
//! Everything goes through the engine's request-id calls ([`api`]); the
//! UI never touches SQLite. The list is **virtualised**: it holds a window
//! of at most [`WINDOW`] rows around the viewport and fetches the next
//! window as the viewport nears an edge. Edits are applied to a local
//! draft at once and saved one update at a time with the version they are
//! based on; a **conflict** reloads the finding and says so, it never
//! overwrites (§11).
//!
//! "Create finding from this" (V3) arrives as [`AppRequest::CreateFinding`]
//! with a [`source::FindingSource`] the active tool built; the finding is
//! created without switching tools, a toast names the key that goes here,
//! and a duplicate probe may add a non-blocking hint row.
//!
//! Duplicate hints (V4) are asked for on create and, debounced, on open
//! and after a title, asset or reference edit; a hint offers Open,
//! **Merge evidence** (copies this finding's evidence into the other, then
//! offers to delete this one, Cancel by default) and **Dismiss**
//! (remembered per pair in the store). Nothing is ever merged without a click. Export and Import
//! findings (V5) open a dialog ([`transfer`]); the engine writes or reads
//! the file.

pub mod actions;
pub mod api;
pub mod detail;
mod note;
mod page;
pub(crate) mod render;
use crate::tools::tab::TabId;
pub(crate) use render::severity_style;
pub mod side;
pub mod source;
#[cfg(test)]
pub(crate) mod tests;
pub mod transfer;
pub(crate) mod tree;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hexe_core::findings::export::{default_redact_headers, ExportFormat, ExportOptions};
use hexe_core::findings::{
    BlobRef, Cvss4, DuplicateHint, DuplicateProbe, Evidence, EvidenceKind, Exchange, Finding,
    FindingDraft, FindingId, FindingSummary, FindingTally, FindingsEvent, FindingsQuery,
    NewEvidence, NewEvidenceKind, Selection, Side, SortDir, Status, DEFAULT_TITLE_SIMILARITY,
};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::Target;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::Frame;

use self::actions::{new_word, FindingColumn, FindingsCmd};
use self::api::FindingsCalls;
use self::detail::{Row, Shape, TextField};
use self::source::{FindingSource, SourceExchange};
use self::transfer::{Field, Scope, TransferForm, TransferKind};
use super::deck::{self, Slot};
use super::evidence::SendTo;
use super::proxy::filter::LineInput;
use super::{
    AppRequest, Handled, Hint, Orientation, PaneSet, PaneSpec, RenderCx, Split, SplitPct, ToolCx,
    ToolId, ToolView, HINT_FILTER, HINT_PIVOT, MIN_PANE_ROWS,
};
use crate::action::{Action, MouseAt};
use crate::app::Overlay;
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOptions, EditorOutcome, OverlayKind, ViewMode};
use crate::engine::findings::{is_conflict, FindingsReply};
use crate::engine::{EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget, Submenu};
use crate::toast::ToastLevel;
use crate::ui::roles::message::{self, Pane};

/// Pane indices.
pub const LIST: usize = 0;
/// The open finding's rows.
pub const DETAIL: usize = 1;
/// Text or evidence.
pub const VIEWER: usize = 2;
/// The open finding as a page.
pub const PAGE: usize = 3;

/// Layout-note slot of the list's row area.
const SLOT_LIST_ROWS: usize = 3;
/// Layout-note slot of the detail's row area.
const SLOT_DETAIL_ROWS: usize = 4;
/// Layout-note slot of the list's entry while the left bar draws it.
const SLOT_SIDE: usize = 5;
/// Layout-note slot of the page's note.
const SLOT_NOTE: usize = 6;
/// Layout-note slot of the page's places.
const SLOT_PLACES: usize = 7;

/// Content cells and rows under which Detail and Viewer share one slot.
const DECK_COLS: u16 = 44;
/// See [`DECK_COLS`].
const DECK_ROWS: u16 = 18;

/// Most list rows held at once.
pub const WINDOW: usize = 256;
/// Rows kept beyond the viewport before the window moves.
const MARGIN: usize = 32;
/// Findings the Add as evidence picker offers.
const PICKS: usize = 12;
/// Evidence rows whose request line is fetched up front (their titles).
const PREFETCH_ITEMS: usize = 20;
/// Largest request fetched up front just for its first line.
const PREFETCH_BYTES: u64 = 256 * 1024;
/// How long typing in the filter waits before it re-queries.
const TEXT_DEBOUNCE: Duration = Duration::from_millis(150);
/// Quiet time after a title, asset or reference edit before the duplicate
/// probe runs again (V4).
const DUP_DEBOUNCE: Duration = Duration::from_millis(400);

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Findings",
        context: Context::List,
        empty: &[
            "No findings yet",
            "Right-click a request in any tool",
            // Shortened so the longer Ctrl+Shift+ key label (No-ALT remap)
            // still fits the narrow list pane at 80 columns.
            "› Create finding ({findings.create_from})",
            "{findings.new} starts a blank one",
            "Select one · {graph.pivot_open} pivots",
        ],
        hints: LIST_HINTS,
    },
    PaneSpec {
        title: "Detail",
        context: Context::List,
        empty: &["No finding selected", "Select one in Findings"],
        hints: DETAIL_EDIT_HINTS,
    },
    PaneSpec {
        title: "Viewer",
        context: Context::Editor,
        empty: &["Nothing open", "Select text or evidence in Detail"],
        hints: TEXT_HINTS,
    },
    PaneSpec {
        title: "Finding",
        context: Context::List,
        empty: &["No finding selected", "Select one in the list"],
        hints: PAGE_HINTS,
    },
];

const LIST_HINTS: &[Hint] = &[
    HINT_FILTER,
    HINT_PIVOT,
    Hint::new(Action::Findings(FindingsCmd::New), "new"),
    Hint::new(Action::Findings(FindingsCmd::SetStatusMenu), "status"),
];
const PAGE_HINTS: &[Hint] = &[
    Hint::new(Action::Cancel, "back"),
    H_STATUS,
    Hint::new(Action::SendToRecast, "recast"),
    Hint::new(Action::Findings(FindingsCmd::Note), "note"),
];
const NOTE_HINTS: &[Hint] = &[
    Hint::new(Action::Cancel, "done"),
    Hint::new(Action::OpenExternalEditor, "$EDITOR"),
];
const EMPTY_LIST_HINTS: &[Hint] = &[Hint::new(Action::Findings(FindingsCmd::New), "new")];
// Detail hints follow the selected row (docs/ux/findings.md section 9):
// no hint for a key that does nothing there, always ending in `s status`.
const H_STATUS: Hint = Hint::new(Action::Findings(FindingsCmd::SetStatusMenu), "status");
const H_NEXT: Hint = Hint::new(Action::Findings(FindingsCmd::StepNext), "next");
const H_PREV: Hint = Hint::new(Action::Findings(FindingsCmd::StepPrev), "prev");
const H_REMOVE: Hint = Hint::new(Action::Findings(FindingsCmd::Remove), "remove");
const DETAIL_EDIT_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "edit"), H_STATUS];
const DETAIL_EDIT_REMOVE_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "edit"), H_REMOVE, H_STATUS];
const DETAIL_ADD_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "add"), H_STATUS];
const DETAIL_STATUS_HINTS: &[Hint] =
    &[Hint::new(Action::Confirm, "menu"), H_NEXT, H_PREV, H_STATUS];
const DETAIL_STEP_HINTS: &[Hint] = &[H_NEXT, H_PREV, H_STATUS];
const DETAIL_ONLY_STATUS: &[Hint] = &[H_STATUS];
const DETAIL_CVSS_SET_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "metrics"), H_STATUS];
const DETAIL_CVSS_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "metrics"),
    Hint::new(Action::Findings(FindingsCmd::Remove), "clear"),
    H_STATUS,
];
const DETAIL_CVSS_OPEN_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "close"),
    Hint::new(Action::Findings(FindingsCmd::Remove), "clear"),
    H_STATUS,
];
const DETAIL_METRIC_HINTS: &[Hint] = &[
    H_NEXT,
    H_PREV,
    Hint::new(Action::Findings(FindingsCmd::Remove), "clear"),
    H_STATUS,
];
const DETAIL_MORE_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "toggle"), H_STATUS];
const DETAIL_WRITE_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "write"), H_STATUS];
const DETAIL_OPEN_HINTS: &[Hint] = &[Hint::new(Action::Confirm, "open"), H_STATUS];
const DETAIL_EVIDENCE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::SendToRecast, "recast"),
    H_REMOVE,
    H_STATUS,
];
const DETAIL_DUPLICATE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Findings(FindingsCmd::MergeDuplicate), "merge"),
    Hint::new(Action::Findings(FindingsCmd::Remove), "dismiss"),
    H_STATUS,
];
const DETAIL_MORE_DUPLICATES_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "list"),
    Hint::new(Action::Findings(FindingsCmd::Remove), "dismiss"),
    H_STATUS,
];
const DETAIL_NOTICE_HINTS: &[Hint] = &[
    Hint::new(Action::Findings(FindingsCmd::Remove), "dismiss"),
    H_STATUS,
];
const TEXT_HINTS: &[Hint] = &[
    Hint::new(Action::Findings(FindingsCmd::Save), "save"),
    Hint::new(Action::OpenExternalEditor, "$EDITOR"),
];
const EVIDENCE_HINTS: &[Hint] = &[
    Hint::new(Action::Findings(FindingsCmd::ViewNext), "response"),
    Hint::new(Action::Findings(FindingsCmd::ViewPrev), "request"),
    Hint::new(Action::SendToRecast, "recast"),
];
const FILTER_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("apply"),
    Hint::new(Action::Cancel, "cancel"),
];
const FIELD_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("save"),
    Hint::new(Action::Cancel, "cancel"),
];

/// A single-line field that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Input {
    /// The list's text filter.
    Filter(LineInput),
    /// A detail row being edited.
    Field(Row, LineInput),
}

/// The list's filters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
    /// Severities shown (empty: all).
    pub severities: Vec<hexe_core::findings::Severity>,
    /// Statuses shown (empty: all).
    pub statuses: Vec<hexe_core::findings::Status>,
    /// The text filter as typed (`host:` and `tag:` terms included).
    pub text: String,
}

impl Filter {
    /// True if anything narrows the list.
    pub fn is_active(&self) -> bool {
        !self.severities.is_empty() || !self.statuses.is_empty() || !self.text.trim().is_empty()
    }

    /// Fills `q`'s filter fields.
    fn apply(&self, q: &mut FindingsQuery) {
        q.severities = self.severities.clone();
        q.statuses = self.statuses.clone();
        let mut words = Vec::new();
        for word in self.text.split_whitespace() {
            if let Some(h) = word.strip_prefix("host:").filter(|h| !h.is_empty()) {
                q.host = Some(h.to_owned());
            } else if let Some(t) = word.strip_prefix("tag:").filter(|t| !t.is_empty()) {
                q.tag = Some(t.to_owned());
            } else {
                words.push(word);
            }
        }
        q.text = (!words.is_empty()).then(|| words.join(" "));
    }
}

fn toggle<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if let Some(i) = v.iter().position(|y| *y == x) {
        v.remove(i);
    } else {
        v.push(x);
    }
}

/// What the body shows of the open finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Content {
    /// The finding as a page.
    #[default]
    Page,
    /// The rare fields and the Viewer.
    Details,
    /// The Viewer alone.
    Whole,
}

/// What the viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// A Markdown field.
    Text(TextField),
    /// Evidence item `i` (an exchange shows `side`).
    Evidence(usize, Side),
}

/// The viewer's state.
#[derive(Debug, Default)]
struct Viewer {
    shown: Option<Shown>,
    /// The editor over the text or the note.
    editor: Option<Editor>,
    /// The shown side of an exchange: the message role's pane (it and
    /// `editor` are never both set).
    pane: Option<Pane>,
    /// The pane the shown one replaces, kept for its view (raw, hex)
    /// until the new side's bytes are at hand. Never drawn.
    was: Option<Pane>,
    /// The text editor has unsaved edits.
    dirty: bool,
    /// The shown side opens at its first mark, once its bytes are here.
    to_mark: bool,
}

impl Viewer {
    /// The editor shown, whichever kind of content it is over.
    fn ed(&self) -> Option<&Editor> {
        self.pane
            .as_ref()
            .map(Pane::editor)
            .or(self.editor.as_ref())
    }

    /// [`Self::ed`], to change it.
    fn ed_mut(&mut self) -> Option<&mut Editor> {
        match self.pane.as_mut() {
            Some(p) => Some(p.editor_mut()),
            None => self.editor.as_mut(),
        }
    }
}

/// The open finding: the stored copy and the local draft.
#[derive(Debug, Clone)]
struct Open {
    /// As last stored (its version is what the next update is based on).
    finding: Finding,
    /// What the detail shows (edits apply here first).
    draft: FindingDraft,
    /// Its evidence, in order (`None` until loaded).
    evidence: Option<Vec<Evidence>>,
    /// Its exchanges, cut to what proves it.
    places: page::Places,
    /// The update in flight.
    saving: Option<RequestId>,
    /// What the newest update carried.
    sent: Option<FindingDraft>,
    /// The draft changed since the last update was sent.
    dirty: bool,
    /// The version-conflict notice, if one is shown.
    notice: Option<String>,
}

/// A request waiting for its reply.
#[derive(Debug, Clone)]
enum Pending {
    /// The unfiltered count (`3 of 12`).
    Count,
    /// Every undecided finding, `shown` of them in the filtered list.
    New { shown: u64 },
    /// A finding load.
    Load(FindingId),
    /// An evidence load.
    Evidence(FindingId),
    /// The places of a finding.
    Places(FindingId),
    /// A Markdown copy.
    Markdown,
    /// A create (`blank`: New finding, opened for editing; `as_sent`: the
    /// evidence is the request as sent, not the edited one).
    Create { blank: bool, as_sent: bool },
    /// A duplicate probe for the finding just created.
    Duplicates(FindingId),
    /// Blob bytes.
    Blob(BlobRef),
    /// The Add as evidence picker's rows.
    Picker,
    /// Evidence added to `F-seq` (`as_sent` as for `Create`).
    AddedTo { seq: u32, as_sent: bool },
    /// `F-seq` deleted.
    Deleted(FindingId, u32),
    /// An evidence item removed.
    Removed,
    /// An export (its request is kept to repeat with overwrite).
    Export(Box<ExportCall>),
    /// An import.
    Import,
    /// `F-from_seq`'s evidence merged into `F-into_seq`.
    Merged {
        /// The finding merged from (offered for deletion).
        from: FindingId,
        /// Its number.
        from_seq: u32,
        /// The target's number.
        into_seq: u32,
    },
    /// A dismissed pair remembered.
    Dismissed,
}

/// An export as asked, to send again with `overwrite` after a confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExportCall {
    selection: Selection,
    statuses: Vec<Status>,
    options: ExportOptions,
    path: PathBuf,
    /// How many findings the project has, if known (`Exported 3 of 5`).
    of: Option<u64>,
}

/// What a confirmation dialog asked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Delete this finding.
    Delete(FindingId, u32),
    /// Remove this evidence item.
    RemoveEvidence(hexe_core::findings::EvidenceId),
    /// Replace an existing export file.
    Overwrite(Box<ExportCall>),
    /// Merge this finding's evidence into another (UX-01-04: asked first,
    /// naming the target; the delete question is a separate one after).
    Merge {
        /// The finding merged from.
        from: FindingId,
        /// Its number.
        from_seq: u32,
        /// The finding merged into.
        into: FindingId,
        /// Its number.
        into_seq: u32,
    },
}

/// The Findings tool.
#[derive(Debug)]
pub struct Findings {
    panes: PaneSet,
    /// The list's share of the body before it moved to the left bar: kept
    /// so that a saved `[layout.findings]` keeps its two numbers.
    list_split: SplitPct,
    /// PL: Detail's share of the Detail │ Viewer column (on a small
    /// terminal they are one deck).
    detail_split: SplitPct,
    filter: Filter,
    sort: FindingColumn,
    dir: SortDir,
    /// The window: rows `start..start + rows.len()` of the filtered list.
    rows: Vec<FindingSummary>,
    start: usize,
    /// Rows matching the filter, once known.
    total: Option<u64>,
    /// Every finding (shown as `3 of 12` while filtered).
    everything: Option<u64>,
    /// The filtered findings by severity and status (the list's headings),
    /// with those the list hides.
    tally: Vec<FindingTally>,
    /// List what is not real too.
    show_rejected: bool,
    /// What the body shows.
    content: Content,
    /// The page's state.
    page: page::PageState,
    /// `← Places` was pressed: the left bar shows the places.
    bar_places: bool,
    /// The left bar drew the list in the last frame.
    on_bar: bool,
    /// A finding was just created: reveal it in the content on the next
    /// layout, once the width is known (narrow shares the body, so the
    /// content must be focused to show; wide shows it beside the list).
    reveal: bool,
    /// Selected row (absolute index) and its finding.
    selected: Option<usize>,
    /// The finding shown. It stays when its row leaves the list
    /// (`selected` is `None` then), until the user goes to another one.
    selected_id: Option<FindingId>,
    /// Where its row was when it left the list: the arrows go on from there.
    gap: usize,
    /// First line on screen (headings are lines too: [`side::Lines`]).
    top: usize,
    /// List lines on screen (from the last frame).
    view_rows: usize,
    /// The list query in flight (and its window start).
    list_req: Option<(RequestId, usize)>,
    /// Another list query is wanted when the one in flight answers.
    list_again: bool,
    /// Select this finding once a list reply has it.
    select_after: Option<FindingId>,
    /// The undecided finding the list is searched for, window by window
    /// ([`Self::show_new`]).
    seek: Option<FindingId>,
    input: Option<Input>,
    filter_before: String,
    text_due: Option<Instant>,
    open: Option<Open>,
    /// Findings left (another one opened, or none) while an update was in
    /// flight: their reply is still awaited, edits queued meanwhile are
    /// sent after it, and a failure is toasted, never dropped silently.
    parked: Vec<Open>,
    detail_row: usize,
    detail_top: usize,
    detail_view: usize,
    cvss_open: bool,
    cvss_more: bool,
    /// UX-01-04: the vector the CVSS pickers show on a finding that has
    /// none yet; nothing is written until a metric is picked.
    cvss_preview: Option<Cvss4>,
    viewer: Viewer,
    pending: Vec<(RequestId, Pending)>,
    blobs: HashMap<BlobRef, Bytes>,
    /// Duplicate hints by finding (dismissed ones are removed).
    hints: BTreeMap<FindingId, Vec<DuplicateHint>>,
    /// Evidence waiting for the picker's choice, and the picker's rows.
    pick: Option<(Box<FindingSource>, Vec<FindingSummary>)>,
    /// Open the title for editing once this new finding is open.
    edit_title_of: Option<FindingId>,
    asked: Questions<Ask>,
    /// Findings the user chose to delete here, with what is on them.
    deleted_here: Vec<FindingId>,
    list_area: Option<Rect>,
    detail_area: Option<Rect>,
    /// Author recorded on new findings.
    author: String,
    /// The export or import dialog, while open.
    transfer: Option<TransferForm>,
    /// `[findings] duplicate_title_similarity`.
    dup_threshold: f32,
    /// When the debounced duplicate probe of this finding runs.
    dup_due: Option<(Instant, FindingId)>,
    /// A Send to Recast / Ritual waiting for its request blob (UA2).
    send_after: Option<(BlobRef, SendTo, Target, Vec<std::ops::Range<usize>>)>,
}

impl Default for Findings {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Cols(&[50, 50, 0, 0])),
            list_split: SplitPct::new(50),
            detail_split: SplitPct::new(55),
            filter: Filter::default(),
            sort: FindingColumn::Seq,
            dir: SortDir::Desc,
            rows: Vec::new(),
            start: 0,
            total: None,
            everything: None,
            tally: Vec::new(),
            show_rejected: false,
            content: Content::default(),
            page: page::PageState::default(),
            bar_places: false,
            on_bar: false,
            reveal: false,
            selected: None,
            selected_id: None,
            gap: 0,
            top: 0,
            view_rows: 10,
            list_req: None,
            list_again: false,
            select_after: None,
            seek: None,
            input: None,
            filter_before: String::new(),
            text_due: None,
            open: None,
            parked: Vec::new(),
            detail_row: 0,
            detail_top: 0,
            detail_view: 8,
            cvss_open: false,
            cvss_preview: None,
            cvss_more: false,
            viewer: Viewer::default(),
            pending: Vec::new(),
            blobs: HashMap::new(),
            hints: BTreeMap::new(),
            pick: None,
            edit_title_of: None,
            asked: Questions::default(),
            deleted_here: Vec::new(),
            list_area: None,
            detail_area: None,
            author: std::env::var("USER").unwrap_or_default(),
            transfer: None,
            dup_threshold: DEFAULT_TITLE_SIMILARITY,
            dup_due: None,
            send_after: None,
        }
    }
}

/// The engine as the findings API, if attached.
fn api_of(cx: &ToolCx) -> Option<crate::engine::EngineHandle> {
    cx.engine().cloned()
}

/// `text` cut to `max` characters with `…`.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}

/// The tail of a create / add success toast (§7): where the finding is,
/// or, when the evidence is the request as sent rather than the edited
/// draft, that fact instead (`Created F-12 · as sent, not as edited`).
fn success_tail(as_sent: bool) -> &'static str {
    if as_sent {
        "as sent, not as edited"
    } else {
        "{findings.show} goes there"
    }
}

/// An engine error for a toast after `lead` (`Not saved · …`), within the
/// toast budget.
fn error_toast(lead: &str, error: &str) -> String {
    let room = crate::toast::BUDGET.saturating_sub(lead.chars().count() + 3);
    // Error text can quote input (a pasted vector): never raw controls.
    let error = crate::tools::proxy::columns::clean(error);
    format!("{lead} · {}", clip(&error, room.max(8)))
}

/// `Exported 3 of 5 findings · ~/r/findings.md · redacted`: the subset
/// when findings were left out of `of`, ` · redacted` when values were
/// masked, the path cut from the left to the toast budget (§16 fold 13).
fn exported_toast(w: &hexe_core::findings::export::ExportWritten, of: Option<u64>) -> String {
    let n = w.findings;
    let lead = match of.filter(|of| u64::try_from(n).is_ok_and(|n| n < *of)) {
        Some(of) => format!("Exported {n} of {of} findings"),
        None if n == 1 => "Exported 1 finding".to_owned(),
        None => format!("Exported {n} findings"),
    };
    let redacted = if w.redacted > 0 { " · redacted" } else { "" };
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    let path = display_path(&w.path, home.as_deref());
    let room =
        crate::toast::BUDGET.saturating_sub(lead.chars().count() + 3 + redacted.chars().count());
    let shown = clip_left(&crate::tools::proxy::columns::clean(&path), room);
    format!("{lead} · {shown}{redacted}")
}

/// The typed export / import path as sent (§17 request 19): `~` and `~/`
/// expanded, a relative path made absolute against the launch directory
/// (`std::path::absolute`: no file-system I/O), so the toast, the errors
/// and the Replace confirm name where the file really is. `~name/` is
/// refused: a literal `~root` directory is never what was meant.
fn resolve_path(typed: &str) -> Result<std::path::PathBuf, String> {
    if typed.starts_with('~') && typed != "~" && !typed.starts_with("~/") {
        let user: String = typed.chars().take_while(|c| *c != '/').collect();
        let user = clip(&crate::tools::proxy::columns::clean(&user), 20);
        return Err(format!("{user}/ is not supported · use ~/ or a full path"));
    }
    let expanded = crate::engine::scope_file::expand_home(typed);
    Ok(std::path::absolute(&expanded).unwrap_or(expanded))
}

/// `text` cut from the left to `max` characters (`…` first), so a path
/// keeps its file name.
fn clip_left(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_owned();
    }
    let keep: String = text.chars().skip(n + 1 - max.max(2)).collect();
    format!("…{keep}")
}

/// `path` as the engine names it in errors and as the user reads it
/// (`~/…`), both cleaned of controls.
fn sent_paths(path: &Path) -> (String, String) {
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    let clean = crate::tools::proxy::columns::clean;
    (
        clean(&path.display().to_string()),
        clean(&display_path(path, home.as_deref())),
    )
}

/// What deleting `d` after a merge loses (merge copies evidence only):
/// `Only evidence was copied · its text, 2 assets and CVSS go with it`
/// (the list at most 60 cells, else `its details`; the dialog wraps the
/// line), or `None` when there is nothing but evidence and a title (§16
/// request 6).
fn lost_on_delete(d: &FindingDraft) -> Option<String> {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let text = [&d.description, &d.note, &d.risk, &d.remediation]
        .iter()
        .any(|t| !t.trim().is_empty());
    let parts: Vec<String> = [
        text.then(|| "its text".to_owned()),
        count(d.assets.len(), "asset", "assets"),
        count(d.references.len(), "reference", "references"),
        count(d.tags.len(), "tag", "tags"),
        d.cvss.is_some().then(|| "CVSS".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    // `goes` for one singular item (`its text`, `1 tag`, `CVSS`), else
    // `go` (QA-168).
    let list = match parts.as_slice() {
        [] => return None,
        [one] if one.starts_with("1 ") || !one.starts_with(|c: char| c.is_ascii_digit()) => {
            format!("{one} goes with it")
        }
        [one] => format!("{one} go with it"),
        [init @ .., last] => format!("{} and {last} go with it", init.join(", ")),
    };
    let list = if list.chars().count() <= 60 {
        list
    } else {
        "its details go with it".to_owned()
    };
    Some(format!("Only evidence was copied · {list}"))
}

/// `path` with the home directory written `~`.
fn display_path(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

impl Findings {
    /// The layout slots (`docs/ux/findings.md` section 3): with the list
    /// on the left bar (`on_bar`) the body is the content's, else the list
    /// and the content are one slot and the focus says which is shown.
    /// Detail stands over Viewer; in a small body they are one deck.
    pub fn slots_in(&self, area: Rect, _geo: crate::shell::Geometry, on_bar: bool) -> Vec<Slot> {
        if !on_bar && self.panes.focus() == LIST {
            return vec![Slot::single(area, LIST)];
        }
        match self.content {
            Content::Page => vec![Slot::single(area, PAGE)],
            Content::Whole => vec![Slot::single(area, VIEWER)],
            Content::Details if area.width < DECK_COLS || area.height < DECK_ROWS => {
                vec![Slot::deck(area, &[DETAIL, VIEWER])]
            }
            Content::Details => {
                let pct = self.detail_split.pct();
                let [d, v] = Layout::vertical([
                    Constraint::Percentage(pct),
                    Constraint::Percentage(100 - pct),
                ])
                .areas(area);
                vec![Slot::single(d, DETAIL), Slot::single(v, VIEWER)]
            }
        }
    }

    /// The pane rectangles as last laid out (a pane that is not shown gets
    /// an empty one).
    pub fn rects(&self, area: Rect) -> [Rect; 4] {
        self.rects_in(area, crate::shell::Geometry::Flush, self.on_bar)
    }

    /// [`Self::rects`] for `shell`'s chrome ([`Self::slots_in`]).
    pub fn rects_in(&self, area: Rect, geo: crate::shell::Geometry, on_bar: bool) -> [Rect; 4] {
        let v = deck::member_rects(&self.panes, &self.slots_in(area, geo, on_bar), PANES.len());
        [LIST, DETAIL, VIEWER, PAGE].map(|i| v.get(i).copied().unwrap_or_default())
    }

    /// The Detail │ Viewer resize gutter (boundary 1), while both show. The
    /// list has none: its width is the left bar's.
    pub fn gutters(&self, area: Rect, geo: crate::shell::Geometry) -> Vec<(usize, Rect)> {
        let [_, det, view, _] = self.rects_in(area, geo, self.on_bar);
        if det.area() == 0 || view.area() == 0 {
            return Vec::new();
        }
        vec![(1, Rect::new(det.x, geo.hgutter_y(det, view), det.width, 1))]
    }

    /// Focuses `pane` and shows the content it belongs to.
    fn focus(&mut self, pane: usize) {
        match pane {
            PAGE => self.content = Content::Page,
            DETAIL => self.content = Content::Details,
            VIEWER if self.content == Content::Page => self.content = Content::Details,
            _ => {}
        }
        if pane != PAGE {
            self.page.note_keys = false;
        }
        self.panes.set_focus(pane);
    }

    /// The first pane of what the body shows.
    fn content_pane(&self) -> usize {
        match self.content {
            Content::Page => PAGE,
            Content::Details => DETAIL,
            Content::Whole => VIEWER,
        }
    }

    /// `Tab`: the list, then the stops of what the body shows (the page's
    /// places and its note, Detail and Viewer, the message), around.
    fn step_focus(&mut self, forward: bool) {
        let stops: &[(usize, bool)] = match self.content {
            Content::Page => &[(LIST, false), (PAGE, false), (PAGE, true)],
            Content::Details => &[(LIST, false), (DETAIL, false), (VIEWER, false)],
            Content::Whole => &[(LIST, false), (VIEWER, false)],
        };
        let here = (self.panes.focus(), self.page.note_keys);
        let at = stops.iter().position(|s| *s == here).unwrap_or(0);
        let next = if forward {
            (at + 1) % stops.len()
        } else {
            (at + stops.len() - 1) % stops.len()
        };
        if let Some((pane, note)) = stops.get(next).copied() {
            self.focus(pane);
            self.page.note_keys = note && self.page.note.is_some();
        }
    }

    // ---- list ---------------------------------------------------------------

    /// The query for the window starting at `start`.
    fn query(&self, start: usize) -> FindingsQuery {
        let mut q = FindingsQuery {
            sort: self.sort.sort(),
            dir: self.dir,
            grouped: true,
            hidden: self.hidden_statuses(),
            offset: start,
            limit: WINDOW,
            ..FindingsQuery::default()
        };
        self.filter.apply(&mut q);
        q
    }

    /// The selected row, if it is in the window.
    pub fn selected_row(&self) -> Option<&FindingSummary> {
        let i = self.selected?.checked_sub(self.start)?;
        self.rows.get(i)
    }

    /// Row `i` (absolute), if it is in the window.
    fn row_at(&self, i: usize) -> Option<&FindingSummary> {
        self.rows.get(i.checked_sub(self.start)?)
    }

    /// Asks for the window around the viewport and the selection if the
    /// one held does not cover them (`force`: always, after a change).
    fn fetch(&mut self, api: Option<&dyn FindingsCalls>, force: bool) {
        let Some(api) = api else { return };
        let first = self.lines().row_from(self.top);
        let lo = first.min(self.selected.unwrap_or(first));
        let hi = (first + self.view_rows).max(self.selected.map_or(0, |s| s + 1));
        let total = self
            .total
            .map_or(usize::MAX, |t| usize::try_from(t).unwrap_or(usize::MAX));
        let held = self.start..self.start + self.rows.len();
        let covered = self.total.is_some()
            && lo >= held.start
            && (hi.min(total) <= held.end || held.end >= total);
        if covered && !force {
            return;
        }
        if self.list_req.is_some() {
            self.list_again = true;
            return;
        }
        let start = lo.saturating_sub(MARGIN);
        let req = api.list(self.query(start));
        self.list_req = Some((req, start));
        if self.filter.is_active() {
            let count = FindingsQuery {
                limit: 0,
                ..FindingsQuery::default()
            };
            self.pending.push((api.list(count), Pending::Count));
        } else {
            self.everything = None;
        }
    }

    /// Re-reads the list after a change (filters, sort, the store).
    fn refresh(&mut self, api: Option<&dyn FindingsCalls>) {
        self.fetch(api, true);
    }

    fn on_page(
        &mut self,
        start: usize,
        rows: Vec<FindingSummary>,
        total: u64,
        api: Option<&dyn FindingsCalls>,
    ) {
        self.rows = rows;
        self.start = start;
        self.total = Some(total);
        let n = usize::try_from(total).unwrap_or(usize::MAX);
        let at = |id: FindingId| self.rows.iter().position(|r| r.id == id);
        let (after, shown) = (
            self.select_after.and_then(at),
            self.selected_id.and_then(at),
        );
        if let Some(id) = self.select_after {
            if let Some(i) = after {
                self.select_after = None;
                self.selected = Some(self.start + i);
                self.selected_id = Some(id);
                self.scroll_to_selected();
            } else if self.start > 0 {
                // It may sit before this window: look from the top.
                self.top = 0;
                self.leave_row();
                self.list_again = true;
            } else {
                // Further down than a window reaches, or a filter hides
                // it: it opens without its row.
                self.select_after = None;
                self.leave_row();
                self.selected_id = Some(id);
            }
        } else if let Some(i) = shown {
            self.selected = Some(self.start + i);
        } else if self.holds_selected() {
            // The finding on screen left the list (a decision, a filter it
            // no longer matches). It stays: another one under the pointer
            // or the keys would get what was meant for it.
            self.leave_row();
        } else {
            self.selected = (n > 0).then(|| self.selected.unwrap_or(self.gap).min(n - 1));
            self.selected_id = self.selected_row().map(|r| r.id);
        }
        self.top = self.top.min(self.lines().len().saturating_sub(1));
        if self.list_again {
            self.list_again = false;
            self.fetch(api, true);
        }
    }

    /// No row is selected any more; [`Self::gap`] is where it was.
    fn leave_row(&mut self) {
        if let Some(at) = self.selected.take() {
            self.gap = at;
        }
    }

    /// Whether the selected finding is open or on its way.
    fn holds_selected(&self) -> bool {
        self.selected_id.is_some_and(|id| {
            self.open.as_ref().is_some_and(|o| o.finding.id == id)
                || self
                    .pending
                    .iter()
                    .any(|(_, p)| matches!(p, Pending::Load(l) if *l == id))
        })
    }

    fn scroll_to_selected(&mut self) {
        let Some(s) = self.selected else { return };
        self.top = self.lines().follow(self.top, s, self.view_rows.max(1));
    }

    /// Moves the selection by `delta` rows.
    fn move_by(&mut self, delta: isize, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(total) = self.total.filter(|t| *t > 0) else {
            return;
        };
        let last = usize::try_from(total - 1).unwrap_or(usize::MAX);
        // Beside a row that left the list, the one below stands in its
        // place already.
        let next = match self.selected {
            Some(at) => at.saturating_add_signed(delta),
            None => self
                .gap
                .saturating_add_signed(if delta > 0 { delta - 1 } else { delta }),
        }
        .min(last);
        self.select(next, api, cx);
    }

    /// Selects row `i` (absolute).
    fn select(&mut self, i: usize, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        // The user went somewhere else: the search stops, and the window it
        // has on its way is not the one to show.
        if self.seek.take().is_some() {
            self.list_again = true;
        }
        let last = self
            .total
            .and_then(|t| usize::try_from(t).ok())
            .unwrap_or(0)
            .saturating_sub(1);
        self.selected = Some(i.min(last));
        self.selected_id = self.selected_row().map(|r| r.id);
        self.scroll_to_selected();
        self.fetch(api, false);
        self.sync_open(api, cx);
    }

    // ---- the open finding ----------------------------------------------------

    /// Opens the selected finding if it is not the open one (saving the
    /// open one's text first).
    fn sync_open(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let want = self.selected_id;
        let open_id = self.open.as_ref().map(|o| o.finding.id);
        if want == open_id {
            return;
        }
        self.save_text(api, cx);
        self.save_note(api);
        let loading = self
            .pending
            .iter()
            .any(|(_, p)| matches!(p, Pending::Load(id) if Some(*id) == want));
        let Some(id) = want else {
            self.leave_note(api, cx);
            self.park_open();
            self.close_open();
            return;
        };
        if loading {
            return;
        }
        // Evidence is asked for once the finding is open
        // ([`Self::on_loaded`]): its reply could otherwise arrive first
        // and find nothing open to attach to.
        if let Some(api) = api {
            self.pending.push((api.get(id), Pending::Load(id)));
        }
    }

    /// Keeps the open finding's in-flight update (and edits queued behind
    /// it) when it stops being the open one, so they are neither lost nor
    /// their failure unreported ([`Self::on_parked_reply`]).
    fn park_open(&mut self) {
        self.cvss_preview = None;
        if let Some(o) = self.open.take() {
            if o.saving.is_some() {
                self.parked.push(o);
            }
        }
    }

    /// The reply to a parked finding's update: a success sends what was
    /// edited meanwhile on top of it; a failure says what was not saved.
    fn on_parked_reply(
        &mut self,
        i: usize,
        result: &Result<FindingsReply, String>,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        let mut o = self.parked.remove(i);
        o.saving = None;
        match result {
            Ok(FindingsReply::Saved(f)) => {
                o.finding = (**f).clone();
                if o.dirty {
                    if let Some(api) = api {
                        o.dirty = false;
                        o.sent = Some(o.draft.clone());
                        o.saving =
                            Some(api.update(o.finding.id, o.finding.version, o.draft.clone()));
                        self.parked.push(o);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                let label = o.finding.label();
                let note = self.keep_parked_note(&o);
                let text = if note {
                    format!("{label}: note not saved · open it again")
                } else if is_conflict(e) {
                    format!("{label} changed elsewhere · last edit not saved")
                } else {
                    error_toast(&format!("{label} not saved"), e)
                };
                cx.toast(text, ToastLevel::Warn);
            }
        }
    }

    /// Finding `id` is deleted: with what is written on it when that was
    /// the user's answer here, else its unsaved note is kept.
    fn forget(&mut self, id: FindingId, cx: &mut ToolCx) {
        if self.deleted_here.contains(&id) {
            self.page.kept.remove(&id);
        } else {
            self.keep_deleted_note(id, cx);
        }
        self.parked.retain(|p| p.finding.id != id);
    }

    fn close_open(&mut self) {
        self.open = None;
        self.page.note = None;
        self.page.note_keys = false;
        self.page.copy_due = false;
        self.page.place = 0;
        if self.content == Content::Whole {
            self.content = Content::Page;
            if self.panes.focus() == VIEWER {
                self.panes.set_focus(PAGE);
            }
        }
        self.cvss_preview = None;
        self.send_after = None;
        self.viewer = Viewer::default();
        self.detail_row = 0;
        self.detail_top = 0;
        if self
            .input
            .as_ref()
            .is_some_and(|i| matches!(i, Input::Field(..)))
        {
            self.input = None;
        }
    }

    /// Reloads the open finding and its evidence.
    fn reload(&mut self, api: Option<&dyn FindingsCalls>) {
        let (Some(api), Some(o)) = (api, self.open.as_ref()) else {
            return;
        };
        let id = o.finding.id;
        self.pending.push((api.get(id), Pending::Load(id)));
        self.pending.push((api.evidence(id), Pending::Evidence(id)));
    }

    fn on_loaded(
        &mut self,
        finding: Option<Box<Finding>>,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        let Some(f) = finding else {
            // Deleted meanwhile (by another HEXE: no event says so).
            let gone = self.selected_id.take();
            match gone.filter(|id| self.open.as_ref().is_some_and(|o| o.finding.id == *id)) {
                Some(id) => self.forget(id, cx),
                None => {
                    self.leave_note(api, cx);
                    self.park_open();
                }
            }
            self.close_open();
            self.refresh(api);
            return;
        };
        if Some(f.id) != self.selected_id {
            return;
        }
        let same = self.open.as_ref().is_some_and(|o| o.finding.id == f.id);
        if same {
            // An update in flight (and edits queued behind it) decides: its
            // reply carries the stored copy, a conflict reloads.
            if self
                .open
                .as_ref()
                .is_some_and(|o| o.saving.is_some() || o.dirty)
            {
                return;
            }
            // A preview opened from a list row carries no evidence yet; the
            // load that fills it in asks for it (a plain reload keeps what it
            // already had).
            let id = f.id;
            let needs_evidence = self.open.as_ref().is_some_and(|o| o.evidence.is_none())
                && !self
                    .pending
                    .iter()
                    .any(|(_, p)| matches!(p, Pending::Evidence(e) if *e == id));
            self.patch_row(&f);
            if let Some(o) = self.open.as_mut() {
                o.draft = f.draft.clone();
                o.finding = *f;
            }
            self.note_stored(false, cx.now());
            self.refresh_viewer_text();
            if needs_evidence {
                if let Some(api) = api {
                    self.pending.push((api.evidence(id), Pending::Evidence(id)));
                }
            }
        } else {
            let id = f.id;
            self.leave_note(api, cx);
            self.park_open();
            // Back to a finding whose update is still in flight: carry on
            // with its local draft (the reply settles the version).
            let open = match self.parked.iter().position(|p| p.finding.id == id) {
                Some(i) => {
                    let mut p = self.parked.remove(i);
                    p.notice = None;
                    p.evidence = None;
                    p.places = page::Places::Reading;
                    p
                }
                None => Open {
                    draft: f.draft.clone(),
                    finding: *f,
                    evidence: None,
                    places: page::Places::Reading,
                    saving: None,
                    sent: None,
                    dirty: false,
                    notice: None,
                },
            };
            self.open = Some(open);
            self.cvss_preview = None;
            // A send asked on the finding left behind is not this one's.
            self.send_after = None;
            self.detail_row = 0;
            self.detail_top = 0;
            self.viewer = Viewer::default();
            self.page.place = 0;
            self.page.copy_due = false;
            self.open_note(cx.now());
            // Another finding opens as a page; its details stay open for
            // who compares them from one finding to the next.
            if self.content == Content::Whole {
                self.content = Content::Page;
                if self.panes.focus() == VIEWER {
                    self.panes.set_focus(PAGE);
                }
            }
            // A finding that carries evidence opens on its details, where the
            // evidence rows and the rare fields are (docs/ux/findings.md §5.2);
            // its page, with the same exchanges shown as places, is a step
            // away (`Details…`, Esc). One with none opens as its page (§5).
            // The summary's count decides before the evidence is loaded, so a
            // just-created finding lands the same way it reloads. Only a page
            // is promoted: details stay open across a switch (above).
            if self.content == Content::Page
                && self.rows.iter().any(|r| r.id == id && r.evidence_count > 0)
            {
                self.content = Content::Details;
            }
            // Pinned bytes are cached for the open finding only.
            self.blobs.clear();
            self.show(Shown::Text(TextField::Description), None);
            if let Some(api) = api {
                self.pending.push((api.evidence(id), Pending::Evidence(id)));
            }
            // Opening asks for duplicates too (§17 request 22: imported
            // findings and a new session have no hints otherwise), after
            // the same quiet time as edits so arrowing through the list
            // does not probe every row. A cached list shows meanwhile.
            let asking = self
                .pending
                .iter()
                .any(|(_, p)| matches!(p, Pending::Duplicates(d) if *d == id));
            if !asking {
                self.dup_due = Some((cx.now() + DUP_DEBOUNCE, id));
            }
            if self.edit_title_of == Some(id) {
                self.edit_title_of = None;
                self.focus(DETAIL);
                self.select_detail(Row::Title);
                self.activate(None, cx);
            }
        }
        self.rebuild_viewer();
    }

    /// The status-bar hints for the selected detail row (section 9).
    fn detail_hints(&self) -> &'static [Hint] {
        let (Some(o), Some(row)) = (&self.open, self.current_row()) else {
            return DETAIL_ONLY_STATUS;
        };
        let d = &o.draft;
        match row {
            Row::Title => DETAIL_EDIT_HINTS,
            Row::Asset(_) | Row::Reference(_) => DETAIL_EDIT_REMOVE_HINTS,
            Row::Tags if d.tags.is_empty() => DETAIL_EDIT_HINTS,
            Row::Tags => DETAIL_EDIT_REMOVE_HINTS,
            Row::AddAsset | Row::AddReference => DETAIL_ADD_HINTS,
            Row::Status => DETAIL_STATUS_HINTS,
            Row::Severity if d.cvss.is_some() => DETAIL_ONLY_STATUS,
            Row::Severity => DETAIL_STEP_HINTS,
            Row::Cvss if d.cvss.is_none() => DETAIL_CVSS_SET_HINTS,
            Row::Cvss if self.cvss_open => DETAIL_CVSS_OPEN_HINTS,
            Row::Cvss => DETAIL_CVSS_HINTS,
            Row::Metric(_) => DETAIL_METRIC_HINTS,
            Row::MoreMetrics => DETAIL_MORE_HINTS,
            Row::Text(t) if t.get(d).trim().is_empty() => DETAIL_WRITE_HINTS,
            Row::Text(_) => DETAIL_OPEN_HINTS,
            Row::Evidence(_) => DETAIL_EVIDENCE_HINTS,
            Row::Duplicate(_) => DETAIL_DUPLICATE_HINTS,
            Row::MoreDuplicates => DETAIL_MORE_DUPLICATES_HINTS,
            Row::Notice => DETAIL_NOTICE_HINTS,
        }
    }

    /// The vector the CVSS pickers show: the finding's, else the preview
    /// of one not set yet (UX-01-04).
    pub(crate) fn shown_cvss(&self) -> Option<&Cvss4> {
        self.open
            .as_ref()
            .and_then(|o| o.draft.cvss.as_ref())
            .or(self.cvss_preview.as_ref())
    }

    /// Closes a previewed (not set) CVSS editor; nothing was written.
    fn close_cvss_preview(&mut self) {
        self.cvss_preview = None;
        self.cvss_open = false;
        let rows = self.detail_rows();
        if let Some(i) = rows.iter().position(|r| *r == Row::Cvss) {
            self.detail_row = i;
        }
    }

    /// The detail rows of the open finding.
    fn detail_rows(&self) -> Vec<Row> {
        let Some(o) = &self.open else {
            return Vec::new();
        };
        let shape = Shape {
            evidence: o.evidence.as_ref().map_or(0, Vec::len),
            hints: self.hints.get(&o.finding.id).map_or(0, Vec::len),
            notice: o.notice.is_some(),
            cvss_open: self.cvss_open,
            cvss_more: self.cvss_more,
            cvss_preview: self.cvss_preview.is_some() && o.draft.cvss.is_none(),
        };
        detail::rows(&o.draft, shape)
    }

    fn current_row(&self) -> Option<Row> {
        self.detail_rows().get(self.detail_row).copied()
    }

    fn select_detail(&mut self, row: Row) {
        if let Some(i) = self.detail_rows().iter().position(|r| *r == row) {
            self.detail_row = i;
            self.scroll_detail();
        }
    }

    fn scroll_detail(&mut self) {
        let rows = self.detail_view.max(1);
        // Never scrolled further than the rows need (the pane grew).
        let n = self.detail_rows().len();
        self.detail_top = self.detail_top.min(n.saturating_sub(rows));
        if self.detail_row < self.detail_top {
            self.detail_top = self.detail_row;
        } else if self.detail_row >= self.detail_top + rows {
            self.detail_top = self.detail_row + 1 - rows;
        }
    }

    fn clamp_detail(&mut self) {
        let n = self.detail_rows().len();
        self.detail_row = self.detail_row.min(n.saturating_sub(1));
        self.scroll_detail();
    }

    /// Applies `edit` to the open draft if the result validates, then
    /// saves. Refused edits toast why and change nothing.
    fn edit(
        &mut self,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
        edit: impl FnOnce(&mut FindingDraft),
    ) -> bool {
        let Some(o) = self.open.as_mut() else {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return false;
        };
        let mut next = o.draft.clone();
        edit(&mut next);
        match next.normalise() {
            Ok(n) => {
                if n != o.draft {
                    o.draft = n;
                    o.dirty = true;
                }
            }
            Err(e) => {
                cx.toast(error_toast("Not saved", &e.to_string()), ToastLevel::Warn);
                return false;
            }
        }
        self.commit(api);
        self.clamp_detail();
        true
    }

    /// Sends the draft if it changed and no update is in flight.
    fn commit(&mut self, api: Option<&dyn FindingsCalls>) {
        let (Some(api), Some(o)) = (api, self.open.as_mut()) else {
            return;
        };
        if !o.dirty || o.saving.is_some() {
            return;
        }
        o.dirty = false;
        o.sent = Some(o.draft.clone());
        o.saving = Some(api.update(o.finding.id, o.finding.version, o.draft.clone()));
    }

    /// Brings the list row of `f` (if in the window) up to date with the
    /// stored copy: a conflict reload happens without a store event, so
    /// the list would keep the old title and severity (QA-132).
    fn patch_row(&mut self, f: &Finding) {
        let Some(r) = self.rows.iter_mut().find(|r| r.id == f.id) else {
            return;
        };
        if r.version > f.version {
            return;
        }
        let d = &f.draft;
        r.title = d.title.clone();
        r.status = d.status;
        r.severity = d.severity;
        r.cvss_tenths = d.cvss.as_ref().map(Cvss4::score_tenths);
        r.host = d.assets.first().map(|a| a.host.clone());
        r.tags = d.tags.iter().cloned().collect();
        r.updated_at = f.updated_at;
        r.version = f.version;
    }

    fn on_saved(
        &mut self,
        request: RequestId,
        f: Box<Finding>,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        self.patch_row(&f);
        let Some(o) = self.open.as_mut().filter(|o| o.saving == Some(request)) else {
            return;
        };
        o.saving = None;
        let dirty = o.dirty;
        if !dirty {
            o.draft = f.draft.clone();
        }
        o.finding = *f;
        if dirty {
            self.commit(api);
        }
        self.note_stored(true, cx.now());
        self.copy_if_saved(api);
    }

    fn on_save_failed(
        &mut self,
        request: RequestId,
        error: &str,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        let Some(o) = self.open.as_mut().filter(|o| o.saving == Some(request)) else {
            return;
        };
        o.saving = None;
        o.dirty = false;
        let label = o.finding.label();
        // Only the note was in it: its own rule says what became of it.
        let mut others = o.draft.clone();
        others.note.clone_from(&o.finding.draft.note);
        let note_only = others == o.finding.draft && o.draft.note != o.finding.draft.note;
        // Markdown text in the viewer that is not what is stored stays
        // there marked unsaved (`•`), so it can be saved again on purpose.
        if let (Some(Shown::Text(field)), Some(ed)) = (self.viewer.shown, &self.viewer.editor) {
            if ed.message().as_bytes() != field.get(&o.finding.draft).as_bytes() {
                self.viewer.dirty = true;
            }
        }
        self.note_failed((!is_conflict(error)).then_some(error));
        if std::mem::take(&mut self.page.copy_due) {
            cx.toast("Not copied · the last edit is not saved", ToastLevel::Warn);
        }
        let Some(o) = self.open.as_mut() else { return };
        // Nothing of it is stored. Left in the draft it would pass for sent
        // when the finding is left before its reload answers.
        o.draft = o.finding.draft.clone();
        if is_conflict(error) && note_only {
            self.reload(api);
        } else if is_conflict(error) {
            o.notice = Some(format!("{label} changed elsewhere · reloaded"));
            cx.toast(
                format!("{label} changed elsewhere · edit again"),
                ToastLevel::Warn,
            );
            self.reload(api);
        } else if !note_only {
            cx.toast(error_toast("Not saved", error), ToastLevel::Warn);
        }
        self.clamp_detail();
    }

    // ---- viewer ----------------------------------------------------------------

    /// Shows `what` in the viewer (saving open text first).
    fn show(&mut self, what: Shown, api: Option<&dyn FindingsCalls>) {
        if self.viewer.shown != Some(what) {
            self.viewer = Viewer {
                shown: Some(what),
                editor: None,
                pane: None,
                was: self.viewer.pane.take().or(self.viewer.was.take()),
                dirty: false,
                to_mark: self.viewer.to_mark,
            };
        }
        self.rebuild_viewer();
        self.want_blobs(api);
    }

    /// Builds the viewer's editor for what it shows, when its bytes are
    /// at hand (text always; evidence once the blob arrived).
    fn rebuild_viewer(&mut self) {
        let Some(o) = &self.open else {
            self.viewer = Viewer::default();
            return;
        };
        match self.viewer.shown {
            Some(Shown::Text(field)) => {
                self.viewer.pane = None;
                if self.viewer.editor.is_none() {
                    let text = field.get(&o.draft).as_bytes().to_vec();
                    self.viewer.editor = Some(text_editor(text, false));
                    self.viewer.dirty = false;
                }
            }
            Some(Shown::Evidence(i, side)) => {
                let ev = o.evidence.as_ref().and_then(|e| e.get(i));
                let was = self.viewer.pane.take().or(self.viewer.was.take());
                self.viewer.pane =
                    ev.and_then(|ev| evidence_pane(ev, side, &self.blobs, was.as_ref()));
                match self.viewer.pane.as_mut() {
                    Some(p) if std::mem::take(&mut self.viewer.to_mark) => {
                        let mark = ev.and_then(|ev| first_mark(ev, side));
                        if let Some(at) = mark.filter(|at| *at < p.editor().message().len()) {
                            p.editor_mut().set_cursor(at);
                        }
                    }
                    Some(_) => {}
                    None => self.viewer.was = was,
                }
                self.viewer.editor = ev.and_then(evidence_note);
            }
            None => {
                self.viewer.editor = None;
                self.viewer.pane = None;
            }
        }
    }

    /// After the open finding was reloaded: Markdown text in the viewer
    /// with no unsaved edits shows the stored text (someone else's edit);
    /// unsaved text is kept as typed.
    fn refresh_viewer_text(&mut self) {
        let (Some(o), Some(Shown::Text(field))) = (&self.open, self.viewer.shown) else {
            return;
        };
        if self.viewer.dirty {
            return;
        }
        let stored = field.get(&o.draft).as_bytes();
        if self
            .viewer
            .editor
            .as_ref()
            .is_some_and(|e| e.message().as_bytes() != stored)
        {
            self.viewer.editor = None;
        }
    }

    /// Asks for the blob the shown evidence needs.
    fn want_blobs(&mut self, api: Option<&dyn FindingsCalls>) {
        let Some(api) = api else { return };
        let Some(Shown::Evidence(i, side)) = self.viewer.shown else {
            return;
        };
        let Some(ev) = self
            .open
            .as_ref()
            .and_then(|o| o.evidence.as_ref())
            .and_then(|e| e.get(i))
        else {
            return;
        };
        let want = match (&ev.kind, side) {
            (EvidenceKind::Exchange(x), Side::Request) => Some(x.request),
            (EvidenceKind::Exchange(x), Side::Response) => x.response,
            (EvidenceKind::Attachment { blob, .. }, _) => Some(*blob),
            _ => None,
        };
        let Some(b) = want else { return };
        let asked = self
            .pending
            .iter()
            .any(|(_, p)| matches!(p, Pending::Blob(x) if *x == b));
        if !self.blobs.contains_key(&b) && !asked {
            self.pending.push((api.blob(b), Pending::Blob(b)));
        }
    }

    /// Asks for the small request blobs of the first evidence items, so
    /// their rows read `GET /path` rather than the host alone.
    fn prefetch_request_lines(&mut self, list: &[Evidence], api: Option<&dyn FindingsCalls>) {
        let Some(api) = api else { return };
        for ev in list.iter().take(PREFETCH_ITEMS) {
            let EvidenceKind::Exchange(x) = &ev.kind else {
                continue;
            };
            let b = x.request;
            let asked = self
                .pending
                .iter()
                .any(|(_, p)| matches!(p, Pending::Blob(y) if *y == b));
            if b.len <= PREFETCH_BYTES && !asked && !self.blobs.contains_key(&b) {
                self.pending.push((api.blob(b), Pending::Blob(b)));
            }
        }
    }

    /// Saves the viewer's text into the draft if it was edited.
    fn save_text(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(Shown::Text(field)) = self.viewer.shown else {
            return;
        };
        if !self.viewer.dirty {
            return;
        }
        let Some(bytes) = self.viewer.editor.as_ref().map(|e| e.message().as_bytes()) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(bytes).map(str::to_owned) else {
            cx.toast("Not saved · the text is not UTF-8", ToastLevel::Warn);
            return;
        };
        if self.edit(api, cx, |d| field.set(d, text)) {
            self.viewer.dirty = false;
        }
    }

    fn evidence_at(&self, i: usize) -> Option<&Evidence> {
        self.open.as_ref()?.evidence.as_ref()?.get(i)
    }

    // ---- detail activation -----------------------------------------------------

    /// Enter on the current detail row.
    fn activate(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(row) = self.current_row() else {
            return;
        };
        let Some(o) = &self.open else { return };
        let prefill = match row {
            Row::Title => Some(o.draft.title.clone()),
            Row::Asset(i) => Some(
                o.draft
                    .assets
                    .get(i)
                    .map(detail::asset_text)
                    .unwrap_or_default(),
            ),
            Row::AddAsset | Row::AddReference => Some(String::new()),
            Row::Reference(i) => Some(
                o.draft
                    .references
                    .get(i)
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            ),
            Row::Tags => Some(detail::tags_text(&o.draft.tags)),
            _ => None,
        };
        let has_cvss = o.draft.cvss.is_some();
        let duplicate = match row {
            Row::Duplicate(i) => self
                .hints
                .get(&o.finding.id)
                .and_then(|h| h.get(i))
                .map(|h| (h.id, h.seq)),
            _ => None,
        };
        if let Some(text) = prefill {
            self.input = Some(Input::Field(row, LineInput::with_text(&text)));
            return;
        }
        match row {
            Row::Status => self.status_menu(cx),
            Row::Cvss if has_cvss => self.cvss_open = !self.cvss_open,
            // UX-01-04: opening the editor is never a write. The pickers
            // show the zero vector as a preview; the vector, severity and
            // version change only when a metric is picked.
            Row::Cvss if self.cvss_preview.is_some() => self.close_cvss_preview(),
            Row::Cvss => match Cvss4::parse(detail::ZERO_VECTOR) {
                Ok(c) => {
                    self.cvss_open = true;
                    self.cvss_preview = Some(c);
                }
                Err(e) => cx.toast(
                    error_toast("Bad CVSS vector", &e.to_string()),
                    ToastLevel::Warn,
                ),
            },
            Row::MoreMetrics => self.cvss_more = !self.cvss_more,
            Row::Text(f) => {
                self.save_text(api, cx);
                self.show(Shown::Text(f), api);
                self.focus(VIEWER);
            }
            Row::Evidence(i) => {
                self.save_text(api, cx);
                self.show(Shown::Evidence(i, Side::Request), api);
                // Section 3: opening a row focuses the viewer (below 80
                // columns the deck flips to it).
                self.focus(VIEWER);
            }
            Row::Duplicate(_) => {
                if let Some((id, seq)) = duplicate {
                    self.go_to(id, seq, api, cx);
                }
            }
            Row::MoreDuplicates => self.duplicates_menu(cx),
            _ => {}
        }
        self.clamp_detail();
    }

    /// Every duplicate hint of the open finding as a centred menu (the
    /// `+ n more` row, QA-131); choosing one goes there.
    fn duplicates_menu(&self, cx: &mut ToolCx) {
        let Some(hints) = self
            .open
            .as_ref()
            .and_then(|o| self.hints.get(&o.finding.id))
        else {
            return;
        };
        let entries: Vec<Entry> = hints
            .iter()
            .map(|h| {
                Item::new(Action::Findings(FindingsCmd::Open(h.seq)))
                    .label(format!(
                        "{:<6} {:<16} {}",
                        format!("F-{}", h.seq),
                        render::duplicate_reason(&h.reason),
                        clip(&crate::tools::proxy::columns::clean(&h.title), 40)
                    ))
                    .into()
            })
            .collect();
        let mut m = Menu::new(entries);
        m.select_first();
        cx.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(m))));
    }

    /// Selects and opens finding `id` (M9b: the `OpenFinding` pivot), clearing
    /// filters that would hide it and selecting it when the list reloads.
    fn show_by_id(&mut self, id: FindingId, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        if let Some(i) = self.rows.iter().position(|r| r.id == id) {
            self.select(self.start + i, api, cx);
            self.focus(LIST);
            return;
        }
        self.select_after = Some(id);
        self.show_rejected = true;
        self.filter = Filter::default();
        self.refresh(api);
        cx.toast("Showing finding · filters cleared", ToastLevel::Info);
    }

    /// Shows the list, wherever it stands, with the undecided finding `id`
    /// selected (the waiting line). The filter is the user's and stays: when
    /// it hides `id`, the finding shown stays too and a toast says how many
    /// undecided ones it hides.
    fn show_new(&mut self, id: FindingId, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        // The export or import dialog holds the view.
        if self.transfer.is_some() {
            return;
        }
        // As when the user leaves the pane: a note typed in it is saved.
        self.leave_pane(api, cx);
        self.bar_places = false;
        self.focus(LIST);
        self.select_after = None;
        self.seek = None;
        let held = self.rows.iter().position(|r| r.id == id);
        match held.filter(|_| self.list_req.is_none()) {
            Some(i) => {
                self.select(self.start + i, api, cx);
                // Show the finding the word names at once, even while its full
                // load is on its way, so a follow-up (Enter to its page) lands
                // on it and not on whatever was open before. The load, when it
                // arrives, fills the preview in ([`Self::on_loaded`]). The one
                // that was open is parked first, so a save in flight on it is
                // not lost (as when [`Self::on_loaded`] switches findings).
                if self.open.as_ref().is_none_or(|o| o.finding.id != id) {
                    if let Some(s) = self.rows.iter().find(|r| r.id == id).cloned() {
                        self.park_open();
                        self.preview_open(&s);
                    }
                }
            }
            None => {
                self.seek = Some(id);
                self.seek_from(0, api);
            }
        }
    }

    /// Asks for the window at `start` to look for [`Self::seek`] in. A list
    /// query already on its way is not waited for: this one is newer.
    fn seek_from(&mut self, start: usize, api: Option<&dyn FindingsCalls>) {
        let Some(api) = api else {
            self.seek = None;
            return;
        };
        self.list_again = false;
        self.list_req = Some((api.list(self.query(start)), start));
    }

    /// A window of the list arrived while [`Self::seek`] is looked for.
    /// True: it is not the one to show, another query is on its way.
    fn seek_on(
        &mut self,
        start: usize,
        rows: &[FindingSummary],
        total: u64,
        api: Option<&dyn FindingsCalls>,
    ) -> bool {
        let Some(id) = self.seek else { return false };
        if self.select_after.is_some() {
            // Another finding was asked for since: that one it is.
            self.seek = None;
            self.fetch(api, true);
            return true;
        }
        if self.list_again {
            // The filter, the sort or the findings changed meanwhile.
            self.seek_from(0, api);
            return true;
        }
        if rows.iter().any(|r| r.id == id) {
            self.seek = None;
            self.select_after = Some(id);
            // The window around it follows when this one starts further down.
            self.list_again = start > 0;
            return false;
        }
        let next = start.saturating_add(rows.len());
        if !rows.is_empty() && u64::try_from(next).is_ok_and(|n| n < total) {
            self.seek_from(next, api);
            return true;
        }
        self.seek = None;
        let shown = self
            .tally
            .iter()
            .filter(|t| t.status == Status::Draft)
            .map(|t| t.count)
            .sum();
        if let Some(api) = api {
            let every = FindingsQuery {
                statuses: vec![Status::Draft],
                limit: 0,
                ..FindingsQuery::default()
            };
            self.pending.push((api.list(every), Pending::New { shown }));
        }
        self.fetch(api, true);
        true
    }

    /// Says that the filter hides `n` undecided findings (0: the one looked
    /// for was decided or deleted meanwhile, nothing is hidden).
    fn say_hidden(n: u64, cx: &mut ToolCx) {
        if n == 0 {
            return;
        }
        let what = if n == 1 { "finding" } else { "findings" };
        let new = new_word!(lower);
        cx.toast_keys(
            format!("The filter hides {n} {new} {what} · {{findings.filter.clear}} clears it"),
            ToastLevel::Info,
        );
    }

    /// Opens `s` straight from its list summary, as a finding whose body is
    /// still loading: enough for the detail header and the known fields
    /// while the full load is on its way (or stands in for it when there is
    /// no engine to answer).
    fn preview_open(&mut self, s: &FindingSummary) {
        // Start from a clean slate so the finding left behind leaves no note
        // editor, viewer or scroll of its own on screen (as switching
        // findings does in [`Self::on_loaded`]).
        self.close_open();
        self.blobs.clear();
        let mut draft = FindingDraft::titled(s.title.clone());
        draft.severity = s.severity;
        draft.status = s.status;
        let finding = Finding {
            id: s.id,
            seq: s.seq,
            draft: draft.clone(),
            evidence: Vec::new(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            version: s.version,
        };
        self.open = Some(Open {
            draft,
            finding,
            evidence: None,
            places: page::Places::Reading,
            saving: None,
            sent: None,
            dirty: false,
            notice: None,
        });
    }

    /// Selects finding `id` in the list (clearing filters if they hide it).
    fn go_to(&mut self, id: FindingId, seq: u32, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        if let Some(i) = self.rows.iter().position(|r| r.id == id) {
            self.select(self.start + i, api, cx);
            self.focus(LIST);
            // With no engine to load it (a detached view, headless tests)
            // the selection alone leaves the old finding on screen; show the
            // chosen one from what the list already knows. With an engine the
            // load ([`Self::sync_open`]) brings the full finding instead.
            if api.is_none() && self.open.as_ref().is_none_or(|o| o.finding.id != id) {
                if let Some(s) = self.rows.iter().find(|r| r.id == id).cloned() {
                    self.preview_open(&s);
                }
            }
            return;
        }
        self.select_after = Some(id);
        self.show_rejected = true;
        self.filter = Filter::default();
        self.refresh(api);
        cx.toast(
            format!("Showing F-{seq} · filters cleared"),
            ToastLevel::Info,
        );
    }

    /// Applies the open single-line field.
    fn apply_field(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(Input::Field(row, field)) = self.input.clone() else {
            return;
        };
        let text = field.text().trim().to_owned();
        let before = self.open.as_ref().map(|o| o.draft.clone());
        let ok = match row {
            Row::Title => self.edit(api, cx, |d| d.title = text),
            Row::Tags => match detail::parse_tags(&text) {
                Ok(tags) => self.edit(api, cx, |d| d.tags = tags),
                Err(why) => {
                    cx.toast(why, ToastLevel::Warn);
                    false
                }
            },
            Row::AddAsset | Row::Asset(_) => match detail::parse_asset(&text) {
                Ok(a) => self.edit(api, cx, |d| match row {
                    Row::Asset(i) => {
                        if let Some(slot) = d.assets.get_mut(i) {
                            *slot = a;
                        }
                    }
                    _ => d.assets.push(a),
                }),
                Err(_) if text.is_empty() && row == Row::AddAsset => true,
                Err(why) => {
                    cx.toast(why, ToastLevel::Warn);
                    false
                }
            },
            Row::AddReference | Row::Reference(_) => match detail::parse_reference(&text) {
                Ok(r) => self.edit(api, cx, |d| match row {
                    Row::Reference(i) => {
                        if let Some(slot) = d.references.get_mut(i) {
                            *slot = r;
                        }
                    }
                    _ => d.references.push(r),
                }),
                Err(_) if text.is_empty() && row == Row::AddReference => true,
                Err(why) => {
                    cx.toast(why, ToastLevel::Warn);
                    false
                }
            },
            _ => true,
        };
        if ok {
            self.input = None;
            // Only a real change asks for duplicates again.
            if self.open.as_ref().map(|o| &o.draft) != before.as_ref() {
                self.dup_probe_after_edit(row, cx);
            }
        }
    }

    /// A title, asset or reference edit asks for duplicates again (V4),
    /// once the edits pause for [`DUP_DEBOUNCE`].
    fn dup_probe_after_edit(&mut self, row: Row, cx: &ToolCx) {
        let relevant = matches!(
            row,
            Row::Title | Row::AddAsset | Row::Asset(_) | Row::AddReference | Row::Reference(_)
        );
        if let (true, Some(o)) = (relevant, &self.open) {
            self.dup_due = Some((cx.now() + DUP_DEBOUNCE, o.finding.id));
        }
    }

    /// Asks the engine for possible duplicates of the open finding `id`
    /// (as its draft reads now).
    fn probe_duplicates(&mut self, id: FindingId, api: Option<&dyn FindingsCalls>) {
        let (Some(api), Some(o)) = (api, self.open.as_ref().filter(|o| o.finding.id == id)) else {
            return;
        };
        let mut probe = DuplicateProbe::of(&o.draft);
        probe.exclude = Some(id);
        probe.threshold = self.dup_threshold;
        self.pending
            .push((api.duplicates(probe), Pending::Duplicates(id)));
    }

    /// ←/→ on a chip row.
    fn step_row(&mut self, delta: i32, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) -> bool {
        let Some(row) = self.current_row() else {
            return false;
        };
        match row {
            Row::Status => {
                self.edit(api, cx, |d| d.status = detail::step_status(d.status, delta));
            }
            Row::Severity => {
                if self.open.as_ref().is_some_and(|o| o.draft.cvss.is_some()) {
                    cx.toast(
                        "Severity follows CVSS · clear the vector first",
                        ToastLevel::Info,
                    );
                } else {
                    self.edit(api, cx, |d| {
                        d.severity = detail::step_severity(d.severity, delta)
                    });
                }
            }
            Row::Metric(i) => {
                let next = self.shown_cvss().map(|c| detail::step_metric(c, i, delta));
                match next {
                    Some(Ok(c)) => {
                        self.cvss_preview = None;
                        self.edit(api, cx, |d| d.cvss = Some(c));
                    }
                    Some(Err(e)) => cx.toast(
                        error_toast("Bad CVSS vector", &e.to_string()),
                        ToastLevel::Warn,
                    ),
                    None => {}
                }
            }
            Row::Evidence(i) => {
                let side = if delta < 0 {
                    Side::Request
                } else {
                    Side::Response
                };
                self.show(Shown::Evidence(i, side), api);
            }
            _ => return false,
        }
        true
    }

    /// Del on the current detail row.
    fn remove(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let row = if self.panes.focus() == PAGE {
            // On the page the selected item is a place.
            self.place_evidence().map(Row::Evidence)
        } else {
            self.current_row()
        };
        let Some(row) = row else {
            cx.toast("Nothing to remove", ToastLevel::Info);
            return;
        };
        match row {
            Row::Asset(i) => {
                if self.edit(api, cx, |d| {
                    if i < d.assets.len() {
                        d.assets.remove(i);
                    }
                }) {
                    self.dup_probe_after_edit(row, cx);
                }
            }
            Row::Reference(i) => {
                if self.edit(api, cx, |d| {
                    if i < d.references.len() {
                        d.references.remove(i);
                    }
                }) {
                    self.dup_probe_after_edit(row, cx);
                }
            }
            Row::Tags => {
                self.edit(api, cx, |d| d.tags.clear());
            }
            Row::Cvss | Row::Metric(_) | Row::MoreMetrics if self.cvss_preview.is_some() => {
                self.close_cvss_preview();
            }
            Row::Cvss | Row::Metric(_) | Row::MoreMetrics => {
                self.cvss_open = false;
                self.edit(api, cx, |d| d.cvss = None);
            }
            Row::Notice | Row::Duplicate(_) | Row::MoreDuplicates => self.dismiss(api, cx),
            Row::Evidence(i) => {
                let Some(ev) = self.evidence_at(i) else {
                    return;
                };
                let id = ev.id;
                let what = evidence_line(ev, i, &self.blobs);
                let dialog = Dialog::destructive(
                    ToolId::Findings,
                    "Remove this evidence?",
                    vec![
                        crate::tools::proxy::columns::clean(&clip(&what, 60)),
                        "Its pinned bytes go too, unless other evidence uses them".into(),
                    ],
                    ("removes", "keeps it"),
                    "Remove",
                    Action::Findings(FindingsCmd::Remove),
                );
                self.asked.ask(&dialog, Ask::RemoveEvidence(id));
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            _ => cx.toast("Nothing to remove here", ToastLevel::Info),
        }
    }

    /// Dismisses what the selected detail row shows (§16 request 5): on a
    /// possible-duplicate row that pair, on `+ n more` every hint (both
    /// remembered by the store, so they never hint again); anywhere else
    /// only the version notice, which is session state. Pairs are never
    /// dismissed in bulk from a row that does not show them.
    fn dismiss(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(id) = self.open.as_ref().map(|o| o.finding.id) else {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        };
        let hints = self.hints.get(&id).cloned().unwrap_or_default();
        match self.current_row() {
            Some(Row::Duplicate(i)) => {
                let which: Vec<DuplicateHint> = hints.get(i).cloned().into_iter().collect();
                self.dismiss_pairs(id, &which, api, cx);
            }
            Some(Row::MoreDuplicates) => self.dismiss_pairs(id, &hints, api, cx),
            _ => match self.open.as_mut().and_then(|o| o.notice.take()) {
                Some(_) => cx.toast("Notice dismissed", ToastLevel::Info),
                None => cx.toast(
                    "No notice here · select a possible duplicate",
                    ToastLevel::Info,
                ),
            },
        }
        self.clamp_detail();
    }

    /// The Detail menu's dismiss row, named for what it will do there.
    fn dismiss_item(&self) -> Entry {
        let item = Item::new(Action::Findings(FindingsCmd::DismissHint));
        let Some(o) = self.open.as_ref() else {
            return item
                .label("Dismiss notice")
                .enabled_if(false, "no finding selected")
                .into();
        };
        let hints = self.hints.get(&o.finding.id);
        match self.current_row() {
            Some(Row::Duplicate(_)) => match self.hint_at_row(self.current_row()) {
                Some(h) => item
                    .label(format!("Don't suggest F-{} again", h.seq))
                    .into(),
                None => item
                    .label("Dismiss notice")
                    .enabled_if(false, "select a possible duplicate")
                    .into(),
            },
            Some(Row::MoreDuplicates) => item
                .label(format!(
                    "Don't suggest these {} again",
                    hints.map_or(0, Vec::len)
                ))
                .into(),
            _ => item
                .label("Dismiss notice")
                .enabled_if(o.notice.is_some(), "select a possible duplicate")
                .into(),
        }
    }

    /// Forgets `which` as duplicates of `id`, here and in the store.
    fn dismiss_pairs(
        &mut self,
        id: FindingId,
        which: &[DuplicateHint],
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        if which.is_empty() {
            return;
        }
        if let Some(list) = self.hints.get_mut(&id) {
            list.retain(|h| !which.iter().any(|w| w.id == h.id));
            if list.is_empty() {
                self.hints.remove(&id);
            }
        }
        if let Some(api) = api {
            for h in which {
                self.pending
                    .push((api.dismiss_duplicate(id, h.id), Pending::Dismissed));
            }
        }
        let text = match which {
            [one] => format!("F-{} is no longer suggested here", one.seq),
            many => format!("{} duplicates no longer suggested", many.len()),
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// The hint at detail row `row`, if it is a duplicate row.
    fn hint_at_row(&self, row: Option<Row>) -> Option<DuplicateHint> {
        let Some(Row::Duplicate(i)) = row else {
            return None;
        };
        let o = self.open.as_ref()?;
        self.hints.get(&o.finding.id)?.get(i).cloned()
    }

    /// The open finding's hint for `F-seq`.
    fn hint_for(&self, seq: u32) -> Option<DuplicateHint> {
        let o = self.open.as_ref()?;
        self.hints
            .get(&o.finding.id)?
            .iter()
            .find(|h| h.seq == seq)
            .cloned()
    }

    /// Merge evidence (V4), first asked (UX-01-04, F-KB-16): `Merge
    /// evidence into F-N?` names the target, Cancel the default; a yes
    /// copies the evidence ([`Ask::Merge`]) and only then is deleting this
    /// finding asked, separately. With no duplicate row selected the
    /// candidates are offered first.
    fn ask_merge(&mut self, into: Option<DuplicateHint>, cx: &mut ToolCx) {
        let Some(o) = &self.open else {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        };
        let Some(h) = into else {
            if self.hints.get(&o.finding.id).is_some_and(|h| !h.is_empty()) {
                self.duplicates_menu(cx);
            } else {
                cx.toast("Select a possible duplicate row first", ToastLevel::Info);
            }
            return;
        };
        let (from, from_seq) = (o.finding.id, o.finding.seq);
        let mut dialog = Dialog::confirm(
            ToolId::Findings,
            format!("Merge evidence into F-{}?", h.seq),
            vec![
                crate::tools::proxy::columns::clean(&clip(&h.title, 60)),
                format!("Copies F-{from_seq}'s evidence there · F-{from_seq} stays"),
            ],
            "Tab, Enter merges · Esc cancels".to_owned(),
            "Merge",
            false,
        );
        dialog.selected = crate::dialog::Button::Cancel;
        self.asked.ask(
            &dialog,
            Ask::Merge {
                from,
                from_seq,
                into: h.id,
                into_seq: h.seq,
            },
        );
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn on_merged(
        &mut self,
        from: FindingId,
        from_seq: u32,
        into_seq: u32,
        out: &hexe_core::findings::MergeOutcome,
        cx: &mut ToolCx,
    ) {
        let text = match out.copied {
            0 => format!("F-{into_seq} already has this evidence"),
            1 => format!("Copied 1 evidence item to F-{into_seq}"),
            n => format!("Copied {n} evidence items to F-{into_seq}"),
        };
        cx.toast(text, ToastLevel::Success);
        // Then offer to delete this one; Cancel is the default.
        let draft = self
            .open
            .as_ref()
            .filter(|o| o.finding.id == from)
            .map(|o| &o.draft);
        let title = draft.map(|d| d.title.clone()).unwrap_or_default();
        let lost = draft.and_then(lost_on_delete).unwrap_or_else(|| {
            format!("Its evidence is in F-{into_seq} now · F-{into_seq} stays as it is")
        });
        let dialog = Dialog::destructive(
            ToolId::Findings,
            format!("Delete F-{from_seq} now?"),
            vec![crate::tools::proxy::columns::clean(&clip(&title, 60)), lost],
            ("deletes", "keeps it"),
            "Delete",
            Action::Findings(FindingsCmd::Delete),
        );
        // What is lost can be longer than a line: wrapped, never cut.
        let mut dialog = dialog;
        dialog.paragraphs = true;
        self.asked.ask(&dialog, Ask::Delete(from, from_seq));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    // ---- export and import (V5) ------------------------------------------------

    /// Opens the export dialog.
    fn open_export(&mut self) {
        // What the list hides is exported when its status is chosen.
        let hides = !self.hidden_statuses().is_empty();
        let hidden = if hides { self.rejected() } else { 0 };
        let listed = self.total.map(|t| t.saturating_add(hidden));
        let (filtered, all) = if self.filter.is_active() {
            (Some(listed.unwrap_or(0)), self.everything)
        } else {
            (None, listed)
        };
        let selected = self.open.as_ref().map(|o| o.finding.seq);
        self.input = None;
        self.transfer = Some(TransferForm::export(all, filtered, selected));
    }

    /// Opens the import dialog.
    fn open_import(&mut self) {
        self.input = None;
        self.transfer = Some(TransferForm::import());
    }

    /// Feeds the open dialog an action (it takes every action while open).
    fn transfer_action(&mut self, action: &Action, api: Option<&dyn FindingsCalls>) {
        let Some(form) = self.transfer.as_mut() else {
            return;
        };
        if form.waiting.is_some() {
            // Only Esc while the engine works: the reply still lands.
            if matches!(action, Action::Cancel) {
                self.transfer = None;
            }
            return;
        }
        // Rule 12: Tab on the path row completes it through the engine (off
        // the UI thread); the other rows still step with Tab.
        if matches!(action, Action::FieldComplete) {
            if form.focus == Field::Path {
                let text = form.path.text().to_owned();
                form.path_complete
                    .ask(&text, |t| api.and_then(|a| a.complete_path(t)));
            }
            return;
        }
        match form.handle(action) {
            transfer::Outcome::Submit => self.submit_transfer(api),
            transfer::Outcome::Cancel => self.transfer = None,
            transfer::Outcome::Edited | transfer::Outcome::Ignored => {}
        }
    }

    /// Validates the dialog and hands the work to the engine.
    fn submit_transfer(&mut self, api: Option<&dyn FindingsCalls>) {
        let mut query = self.query(0);
        // What the list leaves out is up to the dialog's statuses.
        query.hidden.clear();
        let open = self.open.as_ref().map(|o| o.finding.id);
        let Some(form) = self.transfer.as_mut() else {
            return;
        };
        let typed = form.path.text().trim().to_owned();
        if typed.is_empty() {
            form.error = Some("Type a path".to_owned());
            return;
        }
        let Some(api) = api else {
            form.error = Some("The engine is still starting".to_owned());
            return;
        };
        let path = match resolve_path(&typed) {
            Ok(p) => p,
            Err(e) => {
                form.error = Some(e);
                return;
            }
        };
        let (raw, shown) = sent_paths(&path);
        form.sent(raw, shown);
        if form.kind == TransferKind::Import {
            let req = api.import(path);
            form.waiting = Some(req);
            self.pending.push((req, Pending::Import));
            return;
        }
        let statuses = form.chosen_statuses();
        if statuses.is_empty() {
            form.error = Some("Choose at least one status".to_owned());
            return;
        }
        let selection = match form.scope {
            Scope::All => Selection::All,
            Scope::Filtered => Selection::Matching(query),
            Scope::Selected => match open {
                Some(id) => Selection::Ids(vec![id]),
                None => {
                    form.error = Some("No finding is selected".to_owned());
                    return;
                }
            },
        };
        let call = ExportCall {
            selection,
            statuses,
            options: ExportOptions {
                format: form.format,
                include_bytes: form.include_bytes,
                redact: form.redact.then(default_redact_headers),
                overwrite: false,
            },
            path,
            of: form.counts.0,
        };
        self.send_export(call, api);
    }

    fn send_export(&mut self, call: ExportCall, api: &dyn FindingsCalls) {
        let req = api.export(
            call.selection.clone(),
            call.statuses.clone(),
            call.options.clone(),
            call.path.clone(),
        );
        if let Some(form) = self.transfer.as_mut() {
            form.waiting = Some(req);
            form.error = None;
        }
        self.pending.push((req, Pending::Export(Box::new(call))));
    }

    /// The dialog's request `request` failed with `error`: shown in it
    /// (or toasted when it was closed meanwhile).
    fn transfer_failed(&mut self, request: RequestId, lead: &str, error: &str, cx: &mut ToolCx) {
        match self
            .transfer
            .as_mut()
            .filter(|f| f.waiting == Some(request))
        {
            Some(form) => form.set_failure(lead, error),
            None => cx.toast(error_toast(lead, error), ToastLevel::Warn),
        }
    }

    /// Closes the dialog if `request` is its own.
    fn transfer_done(&mut self, request: RequestId) {
        if self
            .transfer
            .as_ref()
            .is_some_and(|f| f.waiting == Some(request))
        {
            self.transfer = None;
        }
    }

    /// Opens the status menu for the open finding.
    fn status_menu(&mut self, cx: &mut ToolCx) {
        let Some(o) = &self.open else {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        };
        let mut m = Menu::new(status_entries(o.draft.status));
        m.select_first();
        cx.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(m))));
    }

    /// Opens the severity menu for the open finding.
    fn severity_menu(&mut self, cx: &mut ToolCx) {
        let Some(o) = &self.open else {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        };
        if o.draft.cvss.is_some() {
            cx.toast(
                "Severity follows CVSS · clear the vector first",
                ToastLevel::Info,
            );
            return;
        }
        let mut m = Menu::new(self.severity_entries());
        m.select_first();
        cx.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(m))));
    }

    // ---- creating ----------------------------------------------------------------

    /// Creates a draft finding from `src` (V3).
    pub fn create_from(
        &mut self,
        src: &FindingSource,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast("Findings are not available yet", ToastLevel::Info);
            return;
        };
        let draft = src.draft(&self.author);
        let highlights: Vec<_> = src.highlight.iter().cloned().collect();
        let req = match &src.exchange {
            SourceExchange::History(row) => api.create_from_history(draft, *row, highlights),
            SourceExchange::Bytes { request, response } => api.create(
                draft,
                vec![bytes_evidence(src, request, response.as_ref(), highlights)],
            ),
            SourceExchange::Job { job_id, caption } => {
                api.create(draft, vec![job_evidence(*job_id, caption)])
            }
            // BX7: a paired canary sighting, the page's exchange first.
            SourceExchange::Paired {
                row: Some(row),
                extra,
            } => api.create_from_history_with(draft, *row, highlights, extra.clone()),
            SourceExchange::Paired { row: None, extra } => api.create(draft, extra.clone()),
        };
        let as_sent = src.as_sent;
        self.pending.push((
            req,
            Pending::Create {
                blank: false,
                as_sent,
            },
        ));
    }

    /// Starts a blank finding and opens its title for editing.
    fn new_finding(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast("Findings are not available yet", ToastLevel::Info);
            return;
        };
        let mut d = FindingDraft::titled("New finding");
        d.author = self.author.clone();
        let req = api.create(d, Vec::new());
        self.pending.push((
            req,
            Pending::Create {
                blank: true,
                as_sent: false,
            },
        ));
    }

    fn on_created(
        &mut self,
        f: &Finding,
        blank: bool,
        as_sent: bool,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        self.select_after = Some(f.id);
        if blank {
            self.edit_title_of = Some(f.id);
            self.filter = Filter::default();
        } else {
            // The finding just made is the one to look at, with the evidence
            // it was built from: open its details and reveal it in the content
            // on the next layout (the focus choice needs the width, which the
            // layout knows: under 100 columns the list and the content share
            // the body, docs/ux/findings.md §3).
            self.content = Content::Details;
            self.reveal = true;
            cx.toast_keys(
                format!("Created {} · {}", f.label(), success_tail(as_sent)),
                ToastLevel::Success,
            );
        }
        self.refresh(api);
        if let Some(api) = api {
            let mut probe = DuplicateProbe::of(&f.draft);
            probe.exclude = Some(f.id);
            probe.threshold = self.dup_threshold;
            self.pending
                .push((api.duplicates(probe), Pending::Duplicates(f.id)));
        }
    }

    /// Keeps `src` for the picker and asks for the most recent findings.
    pub fn add_evidence(
        &mut self,
        src: FindingSource,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast("Findings are not available yet", ToastLevel::Info);
            return;
        };
        let q = FindingsQuery {
            sort: hexe_core::findings::FindingSort::Updated,
            dir: SortDir::Desc,
            limit: PICKS,
            ..FindingsQuery::default()
        };
        self.pick = Some((Box::new(src), Vec::new()));
        self.pending.push((api.list(q), Pending::Picker));
    }

    fn on_picks(&mut self, rows: Vec<FindingSummary>, cx: &mut ToolCx) {
        if rows.is_empty() {
            self.pick = None;
            cx.toast_keys(
                "No findings yet · {findings.create_from} creates one",
                ToastLevel::Info,
            );
            return;
        }
        let entries: Vec<Entry> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                Item::new(Action::Findings(FindingsCmd::AddEvidenceTo(i)))
                    .label(format!(
                        "{:<5} {:<8} {}",
                        r.label(),
                        r.severity.label(),
                        clip(&crate::tools::proxy::columns::clean(&r.title), 48)
                    ))
                    .into()
            })
            .collect();
        if let Some(p) = self.pick.as_mut() {
            p.1 = rows;
        }
        let mut m = Menu::new(entries);
        m.select_first();
        cx.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(m))));
    }

    fn add_to(&mut self, i: usize, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some((src, rows)) = self.pick.take() else {
            cx.toast("Nothing to add · pick a request first", ToastLevel::Info);
            return;
        };
        let (Some(api), Some(row)) = (api, rows.get(i)) else {
            return;
        };
        let highlights: Vec<_> = src.highlight.iter().cloned().collect();
        let req = match &src.exchange {
            SourceExchange::History(h) => api.add_evidence_from_history(row.id, *h, highlights),
            SourceExchange::Bytes { request, response } => api.add_evidence(
                row.id,
                bytes_evidence(&src, request, response.as_ref(), highlights),
            ),
            SourceExchange::Job { job_id, caption } => {
                api.add_evidence(row.id, job_evidence(*job_id, caption))
            }
            // BX7: added to a finding, a paired sighting is its page's
            // exchange, else its note (one item per add).
            SourceExchange::Paired { row: Some(h), .. } => {
                api.add_evidence_from_history(row.id, *h, highlights)
            }
            SourceExchange::Paired { row: None, extra } => match extra.first() {
                Some(e) => api.add_evidence(row.id, e.clone()),
                None => return,
            },
        };
        self.pending.push((
            req,
            Pending::AddedTo {
                seq: row.seq,
                as_sent: src.as_sent,
            },
        ));
    }

    // ---- input -------------------------------------------------------------------

    fn open_filter(&mut self) {
        self.focus(LIST);
        self.filter_before = self.filter.text.clone();
        self.input = Some(Input::Filter(LineInput::with_text(&self.filter.text)));
    }

    fn close_filter(&mut self, apply: bool, api: Option<&dyn FindingsCalls>) {
        if !matches!(self.input, Some(Input::Filter(_))) {
            return;
        }
        self.input = None;
        if !apply {
            self.filter.text = std::mem::take(&mut self.filter_before);
        }
        self.text_due = None;
        self.refresh(api);
    }

    /// A key while a field is open; false if the field does not take it.
    fn input_key(
        &mut self,
        chord: &KeyChord,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        if chord.mods == Mods::NONE && chord.key == Key::Enter {
            match self.input {
                Some(Input::Filter(_)) => self.close_filter(true, api),
                Some(Input::Field(..)) => self.apply_field(api, cx),
                None => {}
            }
            return true;
        }
        match &mut self.input {
            Some(Input::Filter(f)) => match f.key(chord) {
                Some(changed) => {
                    if changed {
                        self.filter.text = f.text().to_owned();
                        self.text_due = Some(cx.now() + TEXT_DEBOUNCE);
                    }
                    true
                }
                None => false,
            },
            Some(Input::Field(_, f)) => f.key(chord).is_some(),
            None => false,
        }
    }

    // ---- dispatch ----------------------------------------------------------------

    /// Everything the tool does, with `api` (the engine, or a fake).
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> Handled {
        if self.dispatch(action, api, cx) {
            Handled::Yes
        } else {
            Handled::No
        }
    }

    fn command(
        &mut self,
        cmd: FindingsCmd,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        match cmd {
            // In Findings itself, "create from this" starts a blank one.
            FindingsCmd::CreateFrom | FindingsCmd::New => self.new_finding(api, cx),
            FindingsCmd::AddEvidence => {
                cx.toast("Select a request in another tool first", ToastLevel::Info)
            }
            FindingsCmd::Show => {}
            FindingsCmd::Delete => self.ask_delete(cx),
            FindingsCmd::SetStatusMenu => self.status_menu(cx),
            FindingsCmd::SetStatus(s) => {
                let label = self.open.as_ref().map(|o| o.finding.label());
                if self.edit(api, cx, |d| d.status = s)
                    && s == Status::FalsePositive
                    && self.hidden_statuses().contains(&s)
                {
                    // It leaves the list: say where it went.
                    let label = label.unwrap_or_default();
                    cx.toast(
                        format!("{label} is not real · out of the list"),
                        ToastLevel::Info,
                    );
                }
            }
            FindingsCmd::SetSeverity(s) => {
                if self.open.as_ref().is_some_and(|o| o.draft.cvss.is_some()) {
                    cx.toast(
                        "Severity follows CVSS · clear the vector first",
                        ToastLevel::Info,
                    );
                } else {
                    self.edit(api, cx, |d| d.severity = s);
                }
            }
            FindingsCmd::FilterSeverity(s) => {
                toggle(&mut self.filter.severities, s);
                self.refresh(api);
            }
            FindingsCmd::FilterStatus(s) => {
                toggle(&mut self.filter.statuses, s);
                self.refresh(api);
            }
            FindingsCmd::ClearFilters => {
                if !self.filter.is_active() {
                    cx.toast("No filters to clear", ToastLevel::Info);
                }
                self.filter = Filter::default();
                if let Some(Input::Filter(f)) = &mut self.input {
                    *f = LineInput::default();
                }
                self.refresh(api);
            }
            FindingsCmd::SortBy(c) => {
                if self.sort == c {
                    self.dir = flip(self.dir);
                } else {
                    self.sort = c;
                    self.dir = if c.starts_descending() {
                        SortDir::Desc
                    } else {
                        SortDir::Asc
                    };
                }
                self.refresh(api);
            }
            FindingsCmd::ToggleSortDir => {
                self.dir = flip(self.dir);
                self.refresh(api);
            }
            FindingsCmd::Remove => self.remove(api, cx),
            FindingsCmd::Save => {
                if matches!(self.viewer.shown, Some(Shown::Text(_))) && self.viewer.dirty {
                    self.save_text(api, cx);
                } else {
                    cx.toast("Nothing to save · edits save as you go", ToastLevel::Info);
                }
            }
            FindingsCmd::ViewNext | FindingsCmd::ViewPrev => {
                let Some(Shown::Evidence(i, _)) = self.viewer.shown else {
                    cx.toast("No exchange open · select evidence", ToastLevel::Info);
                    return true;
                };
                let side = if cmd == FindingsCmd::ViewNext {
                    Side::Response
                } else {
                    Side::Request
                };
                self.show(Shown::Evidence(i, side), api);
            }
            FindingsCmd::DismissHint => self.dismiss(api, cx),
            FindingsCmd::ShowPane(p) => {
                let p = usize::from(p);
                if p < PANES.len() {
                    if p != self.panes.focus() {
                        self.leave_pane(api, cx);
                    }
                    self.focus(p);
                }
            }
            FindingsCmd::StepNext | FindingsCmd::StepPrev => {
                let delta = if cmd == FindingsCmd::StepNext { 1 } else { -1 };
                if self.panes.focus() == DETAIL && self.input.is_none() {
                    self.step_row(delta, api, cx);
                }
            }
            FindingsCmd::AddEvidenceTo(i) => self.add_to(i, api, cx),
            FindingsCmd::CvssSet { metric, value } => {
                let next = self
                    .shown_cvss()
                    .map(|c| detail::set_metric(c, usize::from(metric), usize::from(value)));
                if let Some(Ok(c)) = next {
                    self.focus(DETAIL);
                    self.select_detail(Row::Metric(usize::from(metric)));
                    self.cvss_preview = None;
                    self.edit(api, cx, |d| d.cvss = Some(c));
                }
            }
            FindingsCmd::Open(seq) => {
                let listed = self.rows.iter().find(|r| r.seq == seq).map(|r| r.id);
                let hint = listed.or_else(|| {
                    self.hints
                        .values()
                        .flatten()
                        .find(|h| h.seq == seq)
                        .map(|h| h.id)
                });
                if let Some(id) = hint {
                    self.go_to(id, seq, api, cx);
                }
            }
            FindingsCmd::ListDuplicates => {
                self.focus(DETAIL);
                self.select_detail(Row::MoreDuplicates);
                self.duplicates_menu(cx);
            }
            FindingsCmd::Export => self.open_export(),
            FindingsCmd::ShowInTraffic => self.show_in_traffic(cx),
            FindingsCmd::ShowOnMap => self.show_on_map(cx),
            FindingsCmd::CopyMarkdown => self.copy_markdown(api, cx),
            FindingsCmd::Details => self.toggle_details(api, cx),
            FindingsCmd::WholeMessage => self.whole_message(api, cx),
            FindingsCmd::Note => self.focus_note(cx),
            FindingsCmd::NoteKeep => self.note_keep(api, cx),
            FindingsCmd::NoteTake => self.note_take(cx),
            FindingsCmd::ShowRejected => {
                self.show_rejected = !self.show_rejected;
                self.refresh(api);
            }
            FindingsCmd::SetSeverityMenu => self.severity_menu(cx),
            FindingsCmd::Places => {
                self.bar_places = true;
                if self.panes.focus() == LIST {
                    self.leave_pane(api, cx);
                    self.focus(self.content_pane());
                }
            }
            FindingsCmd::List => {
                self.leave_pane(api, cx);
                self.bar_places = false;
                self.focus(LIST);
            }
            FindingsCmd::ListScroll(down) => {
                self.scroll_list(if down { 1 } else { -1 });
                self.fetch(api, false);
            }
            FindingsCmd::Place { at, verb } => self.press_place(at, verb, api, cx),
            FindingsCmd::Import => self.open_import(),
            FindingsCmd::MergeDuplicate => {
                let hint = if self.panes.focus() == PAGE {
                    // The one the page names (`Looks like F-3`).
                    let open = self.open.as_ref().map(|o| o.finding.id);
                    open.and_then(|id| self.hints.get(&id)?.first().cloned())
                } else {
                    self.hint_at_row(self.current_row())
                };
                self.ask_merge(hint, cx);
            }
            FindingsCmd::MergeInto(seq) => {
                let hint = self.hint_for(seq);
                self.ask_merge(hint, cx);
            }
            FindingsCmd::DismissDuplicate(seq) => {
                if let (Some(id), Some(h)) =
                    (self.open.as_ref().map(|o| o.finding.id), self.hint_for(seq))
                {
                    self.dismiss_pairs(id, &[h], api, cx);
                    self.clamp_detail();
                }
            }
            // Only the open dialog has controls to pick.
            FindingsCmd::TransferPick { .. } => {}
        }
        true
    }

    fn ask_delete(&mut self, cx: &mut ToolCx) {
        let Some(o) = &self.open else {
            cx.toast("No finding selected", ToastLevel::Info);
            return;
        };
        let label = o.finding.label();
        let dialog = Dialog::destructive(
            ToolId::Findings,
            format!("Delete {label}?"),
            vec![
                crate::tools::proxy::columns::clean(&clip(&o.draft.title, 60)),
                "Its evidence and pinned bytes are deleted for good".into(),
            ],
            ("deletes", "keeps it"),
            "Delete",
            Action::Findings(FindingsCmd::Delete),
        );
        self.asked
            .ask(&dialog, Ask::Delete(o.finding.id, o.finding.seq));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn dispatch(
        &mut self,
        action: &Action,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.transfer.is_some() {
            // The dialog is modal: it takes every action routed here.
            self.transfer_action(action, api);
            return true;
        }
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                return self.click(action, at, api, cx);
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                if self.on_note(from) {
                    return self.note_action(action, cx);
                }
                if let Some(HitTarget::Pane { pane: VIEWER, .. }) = from.target {
                    return self.viewer_action(action, cx);
                }
                return false;
            }
            Action::Findings(cmd) => return self.command(*cmd, api, cx),
            // The message role's view switch, and its one id for "this
            // exchange in Traffic".
            Action::MessageView { .. } => return self.viewer_action(action, cx),
            // A press on the evidence viewer's bottom bar: the keys go there.
            Action::PaneFind { .. } if self.viewer.pane.is_some() => {
                self.leave_pane(api, cx);
                self.focus(VIEWER);
                return self.viewer_action(action, cx);
            }
            Action::ShowInTraffic if self.input.is_none() => {
                self.show_in_traffic(cx);
                return true;
            }
            // UA2 (FINDINGS-02): the pinned request goes to Recast / Ritual
            // from the list row, an Evidence row and the viewer.
            Action::SendToRecast if self.input.is_none() => {
                self.send_evidence(SendTo::Recast, api, cx);
                return true;
            }
            Action::SendToRitual if self.input.is_none() => {
                self.send_evidence(SendTo::Ritual, api, cx);
                return true;
            }
            _ => {}
        }
        if matches!(action, Action::FocusNext | Action::FocusPrev) {
            self.leave_pane(api, cx);
            self.step_focus(*action == Action::FocusNext);
            return true;
        }
        match self.panes.focus() {
            LIST if matches!(self.input, Some(Input::Filter(_))) => match action {
                Action::Key(chord) => self.input_key(chord, api, cx),
                Action::Paste(text) => {
                    if let Some(Input::Filter(f)) = &mut self.input {
                        f.insert_str(text.lines().next().unwrap_or_default());
                        self.filter.text = f.text().to_owned();
                        self.text_due = Some(cx.now() + TEXT_DEBOUNCE);
                    }
                    true
                }
                Action::Cancel => {
                    self.close_filter(false, api);
                    true
                }
                Action::Confirm => {
                    self.close_filter(true, api);
                    true
                }
                Action::ScrollUp => {
                    self.move_by(-1, api, cx);
                    true
                }
                Action::ScrollDown => {
                    self.move_by(1, api, cx);
                    true
                }
                _ => false,
            },
            LIST => {
                let page = isize::try_from(self.view_rows.max(1)).unwrap_or(1);
                match action {
                    Action::ScrollUp => self.move_by(-1, api, cx),
                    Action::ScrollDown => self.move_by(1, api, cx),
                    Action::PageUp => self.move_by(-page, api, cx),
                    Action::PageDown => self.move_by(page, api, cx),
                    Action::ScrollTop => self.select(0, api, cx),
                    Action::ScrollBottom => self.select(usize::MAX, api, cx),
                    Action::Search => self.open_filter(),
                    // Enter opens the selected finding's content, even while
                    // its full load is still on its way (the content pane
                    // shows it loading, then filled in).
                    Action::Confirm if self.open.is_some() || self.selected_id.is_some() => {
                        self.focus(self.content_pane());
                    }
                    _ => return false,
                }
                true
            }
            DETAIL if matches!(self.input, Some(Input::Field(..))) => match action {
                Action::Key(chord) => self.input_key(chord, api, cx),
                Action::Paste(text) => {
                    if let Some(Input::Field(_, f)) = &mut self.input {
                        f.insert_str(text.lines().next().unwrap_or_default());
                    }
                    true
                }
                Action::Cancel => {
                    self.input = None;
                    true
                }
                Action::Confirm => {
                    self.apply_field(api, cx);
                    true
                }
                _ => false,
            },
            // UX-01-04: Esc closes a previewed CVSS editor, the finding as
            // it was.
            DETAIL if *action == Action::Cancel && self.cvss_preview.is_some() => {
                self.close_cvss_preview();
                true
            }
            DETAIL if *action == Action::Cancel => {
                // Back to the page.
                self.focus(PAGE);
                true
            }
            DETAIL => self.detail_action(action, api, cx),
            PAGE => self.page_action(action, api, cx),
            _ => {
                if self.viewer_action(action, cx) {
                    true
                } else if *action == Action::Cancel {
                    // Esc goes back to Detail (it flips the deck below 80
                    // columns); the text is saved on the way.
                    self.leave_pane(api, cx);
                    self.focus(if self.content == Content::Whole {
                        PAGE
                    } else {
                        DETAIL
                    });
                    true
                } else {
                    false
                }
            }
        }
    }

    fn detail_action(
        &mut self,
        action: &Action,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.open.is_none() {
            return false;
        }
        let n = self.detail_rows().len();
        let page = self.detail_view.max(1);
        match action {
            Action::ScrollUp => self.detail_row = self.detail_row.saturating_sub(1),
            Action::ScrollDown => self.detail_row = (self.detail_row + 1).min(n.saturating_sub(1)),
            Action::PageUp => self.detail_row = self.detail_row.saturating_sub(page),
            Action::PageDown => self.detail_row = (self.detail_row + page).min(n.saturating_sub(1)),
            Action::ScrollTop => self.detail_row = 0,
            Action::ScrollBottom => self.detail_row = n.saturating_sub(1),
            Action::Confirm => {
                self.activate(api, cx);
                return true;
            }
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => {
                return match key {
                    Key::Left => self.step_row(-1, api, cx),
                    Key::Right => self.step_row(1, api, cx),
                    _ => false,
                };
            }
            Action::Paste(text) if self.current_row() == Some(Row::Cvss) => {
                match Cvss4::parse(text) {
                    Ok(c) => {
                        self.edit(api, cx, |d| d.cvss = Some(c));
                    }
                    Err(e) => cx.toast(
                        error_toast("Bad CVSS vector", &e.to_string()),
                        ToastLevel::Warn,
                    ),
                }
                return true;
            }
            _ => return false,
        }
        self.scroll_detail();
        self.follow_detail(api);
        true
    }

    /// Moving onto a text or evidence row shows it in the viewer.
    fn follow_detail(&mut self, api: Option<&dyn FindingsCalls>) {
        match self.current_row() {
            Some(Row::Text(f)) if !self.viewer.dirty => self.show(Shown::Text(f), api),
            Some(Row::Evidence(i)) if !self.viewer.dirty => {
                let side = match self.viewer.shown {
                    Some(Shown::Evidence(j, s)) if j == i => s,
                    _ => Side::Request,
                };
                self.show(Shown::Evidence(i, side), api);
            }
            _ => {}
        }
    }

    /// Hands `action` to the viewer's editor.
    fn viewer_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if let Some(p) = self.viewer.pane.as_mut() {
            // An exchange side: the message role's caret, selection,
            // scrolling and view switch.
            return p.handle(action, cx);
        }
        let Some(ed) = self.viewer.editor.as_mut() else {
            return false;
        };
        match ed.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled => true,
            EditorOutcome::Edited => {
                self.viewer.dirty = true;
                true
            }
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// Focus leaves the focused pane: a filter keeps its text, an open
    /// field is cancelled, viewer text is saved.
    fn leave_pane(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        match self.input {
            Some(Input::Filter(_)) => self.close_filter(true, api),
            Some(Input::Field(..)) => self.input = None,
            None => {}
        }
        match self.panes.focus() {
            VIEWER => self.save_text(api, cx),
            PAGE => self.save_note(api),
            _ => {}
        }
    }

    /// Whether a press at `at` is on the page's note.
    fn on_note(&self, at: &MouseAt) -> bool {
        matches!(at.target, Some(HitTarget::Pane { pane: PAGE, .. }))
            && self
                .page
                .note_area
                .is_some_and(|r| r.contains(Position::new(at.column, at.row)))
    }

    /// A left press (`action`: click, double or triple click) at `at`.
    fn click(
        &mut self,
        action: &Action,
        at: &MouseAt,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        let double = !matches!(action, Action::Click(_));
        let Some(target) = &at.target else {
            return false;
        };
        let (pane, row) = match target {
            HitTarget::Row { pane, row, .. } => (*pane, Some(*row)),
            HitTarget::Pane { pane, .. } => (*pane, None),
            _ => return false,
        };
        if pane != self.panes.focus() {
            self.leave_pane(api, cx);
        }
        self.focus(pane);
        match (pane, row) {
            (PAGE, _) => {
                self.page.note_keys = self.on_note(at) && self.page.note.is_some();
                if self.page.note_keys {
                    self.note_action(action, cx);
                }
            }
            (LIST, Some(r)) => {
                self.select(usize::try_from(r).unwrap_or(usize::MAX), api, cx);
                if double && self.open.is_some() {
                    self.focus(self.content_pane());
                }
            }
            (DETAIL, Some(r)) => {
                self.input = None;
                self.detail_row = usize::try_from(r).unwrap_or(0);
                self.clamp_detail();
                self.follow_detail(api);
                if double {
                    self.activate(api, cx);
                }
            }
            // E6: the press as it came, so a double click selects the
            // token and a triple click the line (E1).
            (VIEWER, _) => {
                self.viewer_action(action, cx);
            }
            _ => {}
        }
        true
    }

    /// [`crate::tools::Lifecycle::on_tick`] with an explicit API (tests): the text
    /// filter's and the duplicate probe's debounce timers.
    pub fn tick_with(&mut self, now: Instant, api: Option<&dyn FindingsCalls>) {
        if let Some(ed) = self.viewer.ed_mut() {
            ed.tick();
        }
        if let Some(n) = self.page.note.as_mut() {
            n.editor.tick();
            if n.due.is_some_and(|d| d <= now) {
                self.save_note(api);
            }
        }
        if self.text_due.is_some_and(|d| d <= now) {
            self.text_due = None;
            self.refresh(api);
        }
        if let Some((_, id)) = self.dup_due.filter(|(at, _)| *at <= now) {
            self.dup_due = None;
            self.probe_duplicates(id, api);
        }
    }

    /// Engine notices, with `api` for follow-ups.
    pub fn on_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        match notice {
            EngineNotice::Findings { request, result } => self.on_reply(*request, result, api, cx),
            EngineNotice::FindingsChanged(event) => {
                self.refresh(api);
                match event {
                    FindingsEvent::Updated { id, version } => {
                        let stale = self.open.as_ref().is_some_and(|o| {
                            o.finding.id == *id
                                && o.saving.is_none()
                                && *version > o.finding.version
                        });
                        if stale {
                            self.reload(api);
                        }
                    }
                    FindingsEvent::Deleted(id) => {
                        self.hints.remove(id);
                        // Nor is it anyone's duplicate any more (a merge
                        // then delete, V4).
                        for list in self.hints.values_mut() {
                            list.retain(|h| h.id != *id);
                        }
                        self.hints.retain(|_, list| !list.is_empty());
                        self.forget(*id, cx);
                        if self.open.as_ref().is_some_and(|o| o.finding.id == *id) {
                            self.close_open();
                        }
                    }
                    _ => {}
                }
            }
            EngineNotice::FindingsResync => {
                self.refresh(api);
                self.reload(api);
            }
            // Rule 12: a Tab completion of the export/import path landed;
            // the field takes it when its text still matches.
            EngineNotice::Assets { request, result } => {
                if let Some(form) = self.transfer.as_mut() {
                    form.path_complete
                        .on_notice(*request, result, &mut form.path);
                }
            }
            _ => {}
        }
    }

    fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<FindingsReply, String>,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        if let Some((id, start)) = self.list_req {
            if id == request {
                self.list_req = None;
                match result {
                    Ok(FindingsReply::Page { rows, total, tally }) => {
                        self.tally.clone_from(tally);
                        if self.seek_on(start, rows, *total, api) {
                            return;
                        }
                        self.on_page(start, rows.clone(), *total, api);
                        self.sync_open(api, cx);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.seek = None;
                        cx.toast(error_toast("Findings list failed", e), ToastLevel::Error);
                    }
                }
                return;
            }
        }
        if self
            .open
            .as_ref()
            .is_some_and(|o| o.saving == Some(request))
        {
            match result {
                Ok(FindingsReply::Saved(f)) => self.on_saved(request, f.clone(), api, cx),
                Ok(_) => {}
                Err(e) => self.on_save_failed(request, e, api, cx),
            }
            return;
        }
        if let Some(i) = self.parked.iter().position(|p| p.saving == Some(request)) {
            self.on_parked_reply(i, result, api, cx);
            return;
        }
        let Some(i) = self.pending.iter().position(|(r, _)| *r == request) else {
            return;
        };
        let (_, what) = self.pending.remove(i);
        match (what, result) {
            (Pending::Count, Ok(FindingsReply::Page { total, .. })) => {
                self.everything = Some(*total)
            }
            (Pending::New { shown }, Ok(FindingsReply::Page { total, .. })) => {
                Self::say_hidden(total.saturating_sub(shown), cx);
            }
            (Pending::Load(id), Ok(FindingsReply::Finding(f))) => {
                if Some(id) == self.selected_id {
                    self.on_loaded(f.clone(), api, cx);
                }
            }
            (Pending::Load(id), Err(e)) => {
                self.note_unread(id, e);
                cx.toast(error_toast("Findings", e), ToastLevel::Warn);
            }
            (Pending::Evidence(id), Ok(FindingsReply::Evidence(list))) => {
                if let Some(o) = self.open.as_mut().filter(|o| o.finding.id == id) {
                    // The cut-outs cost a read of every message: only for
                    // evidence that is new here.
                    let ids = |l: &[Evidence]| l.iter().map(|e| e.id).collect::<Vec<_>>();
                    let changed = o.evidence.as_ref().is_none_or(|old| ids(old) != ids(list));
                    if let (true, Some(api)) = (changed, api) {
                        self.pending.push((api.places(id), Pending::Places(id)));
                    }
                    o.evidence = Some(list.clone());
                    self.clamp_detail();
                    self.rebuild_viewer();
                    self.want_blobs(api);
                    self.prefetch_request_lines(list, api);
                }
            }
            (Pending::Places(id), result) => {
                if let Some(o) = self.open.as_mut().filter(|o| o.finding.id == id) {
                    o.places = match result {
                        Ok(FindingsReply::Places(p)) => page::Places::Here(p.clone()),
                        _ => page::Places::Failed,
                    };
                    let n = o.places.list().len();
                    self.page.place = self.page.place.min(n.saturating_sub(1));
                }
            }
            (Pending::Markdown, Ok(FindingsReply::Markdown { copy, .. })) => {
                Self::on_markdown(copy, cx);
            }
            (Pending::Markdown, Err(e)) => {
                cx.toast(error_toast("Not copied", e), ToastLevel::Warn);
            }
            (Pending::Create { blank, as_sent }, Ok(FindingsReply::Saved(f))) => {
                self.on_created(f, blank, as_sent, api, cx);
            }
            (Pending::Create { .. }, Err(e)) => {
                cx.toast(error_toast("Not created", e), ToastLevel::Warn);
            }
            (Pending::Duplicates(id), Ok(FindingsReply::Duplicates(h))) => {
                if h.is_empty() {
                    self.hints.remove(&id);
                } else {
                    self.hints.insert(id, h.clone());
                }
                self.clamp_detail();
            }
            (Pending::Blob(b), Ok(FindingsReply::Blob(Some(bytes)))) => {
                self.blobs.insert(b, bytes.clone());
                self.rebuild_viewer();
                if self.send_after.as_ref().is_some_and(|(x, ..)| *x == b) {
                    if let Some((_, to, target, positions)) = self.send_after.take() {
                        send_request(bytes, to, target, positions, cx);
                    }
                }
            }
            // A queued Send to never fires later from an unrelated read of
            // the same blob (QA review): the miss ends it, and says so.
            (Pending::Blob(b), Ok(FindingsReply::Blob(None))) => {
                if self.send_after.as_ref().is_some_and(|(x, ..)| *x == b) {
                    self.send_after = None;
                    cx.toast("That request is no longer stored", ToastLevel::Info);
                }
            }
            (Pending::Blob(b), Err(e)) => {
                if self.send_after.as_ref().is_some_and(|(x, ..)| *x == b) {
                    self.send_after = None;
                }
                cx.toast(error_toast("Findings", e), ToastLevel::Warn);
            }
            (Pending::Picker, Ok(FindingsReply::Page { rows, .. })) => {
                self.on_picks(rows.clone(), cx)
            }
            (Pending::AddedTo { seq, as_sent }, Ok(_)) => cx.toast_keys(
                format!("Added to F-{seq} · {}", success_tail(as_sent)),
                ToastLevel::Success,
            ),
            (Pending::AddedTo { .. }, Err(e)) => {
                cx.toast(error_toast("Not added", e), ToastLevel::Warn)
            }
            (Pending::Deleted(_, seq), Ok(FindingsReply::Deleted(true))) => {
                cx.toast(format!("Deleted F-{seq}"), ToastLevel::Success);
            }
            (Pending::Deleted(id, seq), Err(e)) => {
                // It is still there, and so is what is written on it.
                self.deleted_here.retain(|d| *d != id);
                cx.toast(
                    error_toast(&format!("F-{seq} not deleted"), e),
                    ToastLevel::Warn,
                );
            }
            (Pending::Picker, Err(e)) => {
                self.pick = None;
                cx.toast(error_toast("Findings list failed", e), ToastLevel::Error);
            }
            (Pending::Export(call), Ok(FindingsReply::Exported(w))) => {
                self.transfer_done(request);
                cx.toast(exported_toast(w, call.of), ToastLevel::Success);
            }
            (Pending::Export(call), Ok(FindingsReply::ExportExists(path))) => {
                if let Some(form) = self.transfer.as_mut() {
                    form.waiting = None;
                }
                let clean = crate::tools::proxy::columns::clean;
                let name_of = |p: &Path| {
                    p.file_name()
                        .map(|n| clean(&n.to_string_lossy()))
                        .unwrap_or_default()
                };
                let name = name_of(path);
                // `~/…`, cut from the left so the file or folder name
                // stays, as in the errors and the toast (§17 request 20).
                let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
                let shown = |p: &Path| clip_left(&clean(&display_path(p, home.as_deref())), 60);
                // A folder export may replace several files: the folder is
                // named, and files from earlier exports are left alone.
                let (title, body) = if call.options.format == ExportFormat::MarkdownDir {
                    (
                        format!("Replace files in {}/?", clip(&name_of(&call.path), 40)),
                        vec![
                            shown(&call.path),
                            format!(
                                "{} and other files exist · other files in the folder stay",
                                clip(&name, 20)
                            ),
                        ],
                    )
                } else {
                    (
                        format!("Replace {}?", clip(&name, 40)),
                        vec![shown(path), "It exists · the export replaces it".into()],
                    )
                };
                let dialog = Dialog::destructive(
                    ToolId::Findings,
                    title,
                    body,
                    ("replaces it", "keeps it"),
                    "Replace",
                    Action::Findings(FindingsCmd::Export),
                );
                // The folder line is longer than the dialog: wrapped.
                let mut dialog = dialog;
                dialog.paragraphs = true;
                self.asked.ask(&dialog, Ask::Overwrite(call));
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            (Pending::Export(_), Err(e)) => self.transfer_failed(request, "Not exported", e, cx),
            (Pending::Import, Ok(FindingsReply::Imported(o))) => {
                self.transfer_done(request);
                let mut text = match o.imported {
                    1 => "Imported 1 finding".to_owned(),
                    n => format!("Imported {n} findings"),
                };
                if o.renumbered > 0 {
                    text.push_str(&format!(" · {} renumbered", o.renumbered));
                }
                cx.toast(text, ToastLevel::Success);
                // Any finding here may have gained a duplicate: cached
                // hints are dropped and the open one asks again
                // (§17 request 22); the others ask when opened.
                self.hints.clear();
                if let Some(o) = &self.open {
                    self.dup_due = Some((cx.now() + DUP_DEBOUNCE, o.finding.id));
                }
                self.clamp_detail();
                self.refresh(api);
            }
            (Pending::Import, Err(e)) => self.transfer_failed(request, "Not imported", e, cx),
            (
                Pending::Merged {
                    from,
                    from_seq,
                    into_seq,
                },
                Ok(FindingsReply::Merged(out)),
            ) => self.on_merged(from, from_seq, into_seq, out, cx),
            (Pending::Merged { .. }, Err(e)) => {
                cx.toast(error_toast("Not merged", e), ToastLevel::Warn)
            }
            (_, Err(e)) => cx.toast(error_toast("Findings", e), ToastLevel::Warn),
            _ => {}
        }
    }

    /// A dialog's answer.
    pub fn on_dialog_with(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn FindingsCalls>,
    ) {
        let Some(ask) = self.asked.answer(id) else {
            return;
        };
        let (true, Some(api)) = (confirmed, api) else {
            return;
        };
        match ask {
            Ask::Overwrite(call) => {
                let mut call = *call;
                call.options.overwrite = true;
                self.send_export(call, api);
            }
            Ask::Delete(fid, seq) => {
                self.deleted_here.push(fid);
                self.pending
                    .push((api.delete(fid), Pending::Deleted(fid, seq)));
            }
            Ask::Merge {
                from,
                from_seq,
                into,
                into_seq,
            } => self.pending.push((
                api.merge_evidence(from, into),
                Pending::Merged {
                    from,
                    from_seq,
                    into_seq,
                },
            )),
            Ask::RemoveEvidence(eid) => {
                self.viewer = Viewer::default();
                self.pending
                    .push((api.remove_evidence(eid), Pending::Removed));
            }
        }
    }

    // ---- evidence out (UA2) -----------------------------------------------------

    /// The exchange evidence the user means: the one shown in the viewer, the
    /// selected Evidence row, else (the list, another detail row) the
    /// finding's first exchange. `Err` says why there is none.
    fn exchange_evidence(&self) -> Result<(usize, &Exchange), &'static str> {
        let Some(o) = &self.open else {
            return Err("No finding selected");
        };
        let Some(list) = &o.evidence else {
            return Err("Evidence still loading · try again");
        };
        let at = match (self.panes.focus(), self.viewer.shown, self.current_row()) {
            (VIEWER, Some(Shown::Evidence(i, _)), _) => Some(i),
            (DETAIL, _, Some(Row::Evidence(i))) => Some(i),
            (PAGE, ..) => self.place_evidence(),
            _ => None,
        };
        let pick = |i: usize| match list.get(i).map(|e| &e.kind) {
            Some(EvidenceKind::Exchange(x)) => Some((i, x)),
            _ => None,
        };
        match at {
            Some(i) => pick(i).ok_or("That evidence holds no request"),
            None => (0..list.len())
                .find_map(pick)
                .ok_or("No request in this finding"),
        }
    }

    /// Send to Recast / Ritual (UA2, FINDINGS-02): the pinned request, as
    /// pinned, in a new tab (never sent); its bytes are read first when they
    /// are not at hand. Ritual takes the viewer's selection as its position.
    fn send_evidence(&mut self, to: SendTo, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let (i, x) = match self.exchange_evidence() {
            Ok(v) => v,
            Err(why) => {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        };
        let (blob, target) = (x.request, x.target.clone());
        let positions = match (self.panes.focus(), self.viewer.shown) {
            (VIEWER, Some(Shown::Evidence(j, Side::Request))) if j == i => self
                .viewer
                .ed()
                .and_then(Editor::selection)
                .map(|s| s.start..s.end)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if let Some(bytes) = self.blobs.get(&blob) {
            send_request(bytes, to, target, positions, cx);
            return;
        }
        let Some(api) = api else {
            cx.toast("Findings are not available", ToastLevel::Info);
            return;
        };
        let asked = self
            .pending
            .iter()
            .any(|(_, p)| matches!(p, Pending::Blob(b) if *b == blob));
        if !asked {
            self.pending.push((api.blob(blob), Pending::Blob(blob)));
        }
        self.send_after = Some((blob, to, target, positions));
    }

    /// Show evidence in Traffic (UA2): the exchange's history row selected,
    /// on the side the viewer shows, its first highlight marked.
    fn show_in_traffic(&mut self, cx: &mut ToolCx) {
        let (i, x) = match self.exchange_evidence() {
            Ok(v) => v,
            Err(why) => {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        };
        let Some(id) = x.source_history else {
            cx.toast("Pinned without a history row", ToastLevel::Info);
            return;
        };
        let side = match self.viewer.shown {
            Some(Shown::Evidence(j, side)) if j == i => Some(side),
            _ => None,
        };
        let mark = x
            .highlights
            .iter()
            .find(|h| side.is_none_or(|s| s == h.side))
            .map(|h| (h.side, h.range.start as usize..h.range.end as usize))
            .or_else(|| side.map(|s| (s, 0..0)));
        // An empty filter clears Traffic's, so the pinned row is reachable.
        cx.request(AppRequest::ShowInTraffic {
            id,
            filter: Some(String::new()),
            mark,
        });
    }

    /// What the viewer's exchange verbs act on (the message role): the
    /// pinned request once its bytes are at hand, where it went, its
    /// Traffic row and the first highlight as the mark there.
    pub(crate) fn exchange(&self) -> message::Exchange {
        let Ok((_, x)) = self.exchange_evidence() else {
            return message::Exchange::default();
        };
        message::Exchange {
            history: x.source_history,
            target: Some(x.target.clone()),
            request: self
                .blobs
                .get(&x.request)
                .map(|b| HttpMessage::request(b.clone())),
            response: x
                .response
                .and_then(|r| self.blobs.get(&r))
                .map(|b| HttpMessage::response(b.clone())),
            positions: Vec::new(),
            mark: x
                .highlights
                .first()
                .map(|h| (h.side, h.range.start as usize..h.range.end as usize)),
        }
    }

    /// Why Send to / Show in Traffic cannot act here (menu rows), if so.
    fn evidence_out_blocker(&self, traffic: bool) -> Option<&'static str> {
        match self.exchange_evidence() {
            Err("No finding selected") => Some("no finding selected"),
            Err("Evidence still loading · try again") => Some("loading…"),
            Err(_) => Some("no request"),
            Ok((_, x)) if traffic && x.source_history.is_none() => Some("no history row"),
            Ok(_) => None,
        }
    }

    /// The send rows of a menu (UA2, FINDINGS-03).
    fn evidence_out_entries(&self) -> Vec<Entry> {
        let send = self.evidence_out_blocker(false);
        let traffic = self.evidence_out_blocker(true);
        vec![
            Item::new(Action::SendToRecast)
                .enabled_if(send.is_none(), send.unwrap_or_default())
                .into(),
            Item::new(Action::SendToRitual)
                .enabled_if(send.is_none(), send.unwrap_or_default())
                .into(),
            Item::new(Action::SendToScry)
                .enabled_if(
                    self.compare_bytes(Side::Request).is_some(),
                    send.unwrap_or("not read yet"),
                )
                .into(),
            Item::new(Action::Findings(FindingsCmd::ShowInTraffic))
                .label("Show in Traffic")
                .enabled_if(traffic.is_none(), traffic.unwrap_or_default())
                .into(),
            Item::new(Action::Findings(FindingsCmd::ShowOnMap))
                .label("Show on the Map")
                .enabled_if(send.is_none(), send.unwrap_or_default())
                .into(),
        ]
    }

    /// The chosen exchange's `side` bytes, when they are at hand.
    fn compare_bytes(&self, side: Side) -> Option<HttpMessage> {
        let (_, x) = self.exchange_evidence().ok()?;
        let (blob, msg): (BlobRef, fn(Bytes) -> HttpMessage) = match side {
            Side::Request => (x.request, HttpMessage::request),
            Side::Response => (x.response?, HttpMessage::response),
        };
        self.blobs.get(&blob).map(|b| msg(b.clone()))
    }

    // ---- menus -------------------------------------------------------------------

    fn list_menu(&self) -> Menu {
        let has = self.open.is_some();
        let why = "no finding selected";
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Findings(FindingsCmd::New)).into(),
            Entry::Separator,
            Submenu::new(
                "Set status",
                self.open
                    .as_ref()
                    .map_or_else(Vec::new, |o| status_entries(o.draft.status)),
            )
            .enabled_if(has, why)
            .into(),
            Submenu::new("Set severity", self.severity_entries())
                .enabled_if(has, why)
                .enabled_if(
                    !self.open.as_ref().is_some_and(|o| o.draft.cvss.is_some()),
                    "follows CVSS",
                )
                .into(),
            Item::new(Action::Findings(FindingsCmd::Delete))
                .enabled_if(has, why)
                .into(),
            Entry::Separator,
        ];
        entries.extend(self.evidence_out_entries());
        entries.push(self.copy_entry());
        entries.push(Entry::Separator);
        // The filters and the order, which had chips and headers before the
        // list moved to the left bar.
        entries.push(Submenu::new("Filter", self.filter_entries()).into());
        entries.push(
            Item::new(Action::Findings(FindingsCmd::ClearFilters))
                .enabled_if(self.filter.is_active(), "no filters")
                .into(),
        );
        entries.push(Submenu::new("Sort", self.sort_entries()).into());
        entries.push(
            Item::new(Action::Findings(FindingsCmd::ShowRejected))
                .label("Show not real")
                .checked(self.show_rejected)
                .into(),
        );
        entries.push(Entry::Separator);
        entries.push(Item::new(Action::Findings(FindingsCmd::Export)).into());
        entries.push(Item::new(Action::Findings(FindingsCmd::Import)).into());
        Menu::new(entries)
    }

    /// `Copy as Markdown`.
    fn copy_entry(&self) -> Entry {
        Item::new(Action::Findings(FindingsCmd::CopyMarkdown))
            .label("Copy as Markdown")
            .enabled_if(self.open.is_some(), "no finding selected")
            .into()
    }

    fn filter_entries(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = vec![Item::new(Action::Search).label("By text…").into()];
        out.push(Entry::Separator);
        out.extend(actions::SEVERITY_CHIPS.into_iter().map(|s| {
            Item::new(Action::Findings(FindingsCmd::FilterSeverity(s)))
                .label(s.label())
                .checked(self.filter.severities.contains(&s))
                .into()
        }));
        out.push(Entry::Separator);
        out.extend(Status::ALL.into_iter().map(|s| {
            Item::new(Action::Findings(FindingsCmd::FilterStatus(s)))
                .label(actions::status_word(s))
                .checked(self.filter.statuses.contains(&s))
                .into()
        }));
        out
    }

    /// The order inside a severity (`Severity` turns the severities).
    fn sort_entries(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = FindingColumn::ALL
            .into_iter()
            .map(|col| {
                let name = match col {
                    FindingColumn::Seq => "Number",
                    FindingColumn::Severity => "Severity",
                    other => other.header(),
                };
                Item::new(Action::Findings(FindingsCmd::SortBy(col)))
                    .label(format!("Sort by {name}"))
                    .checked(self.sort == col)
                    .into()
            })
            .collect();
        entries.push(Entry::Separator);
        entries.push(Item::new(Action::Findings(FindingsCmd::ToggleSortDir)).into());
        entries
    }

    /// The page's menu: the finding, then the selected place.
    fn page_menu(&self) -> Menu {
        let (has, why) = (self.open.is_some(), "no finding selected");
        let place = self.place_evidence().is_some();
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Findings(FindingsCmd::Note))
                .label("Write a note")
                .enabled_if(has, why)
                .into(),
            self.copy_entry(),
            Item::new(Action::Findings(FindingsCmd::Details))
                .label("Details…")
                .enabled_if(has, why)
                .into(),
            Submenu::new(
                "Set status",
                self.open
                    .as_ref()
                    .map_or_else(Vec::new, |o| status_entries(o.draft.status)),
            )
            .enabled_if(has, why)
            .into(),
            Submenu::new("Set severity", self.severity_entries())
                .enabled_if(has, why)
                .enabled_if(
                    !self.open.as_ref().is_some_and(|o| o.draft.cvss.is_some()),
                    "follows CVSS",
                )
                .into(),
            Entry::Separator,
        ];
        entries.extend(self.evidence_out_entries());
        entries.push(
            Item::new(Action::Findings(FindingsCmd::WholeMessage))
                .enabled_if(place, "no request")
                .into(),
        );
        entries.push(
            Item::new(Action::Findings(FindingsCmd::Remove))
                .label("Remove this place…")
                .enabled_if(place, "no request")
                .into(),
        );
        entries.push(Entry::Separator);
        entries.push(Item::new(Action::Findings(FindingsCmd::Delete)).into());
        entries.push(Item::new(Action::Findings(FindingsCmd::Export)).into());
        Menu::new(entries)
    }

    fn severity_entries(&self) -> Vec<Entry> {
        let current = self.open.as_ref().map(|o| o.draft.severity);
        actions::SEVERITY_CHIPS
            .into_iter()
            .map(|s| {
                Item::new(Action::Findings(FindingsCmd::SetSeverity(s)))
                    .label(s.label())
                    .checked(current == Some(s))
                    .into()
            })
            .collect()
    }

    fn detail_menu(&self) -> Menu {
        let row = self.current_row();
        let removable = matches!(
            row,
            Some(
                Row::Asset(_)
                    | Row::Reference(_)
                    | Row::Tags
                    | Row::Cvss
                    | Row::Metric(_)
                    | Row::Evidence(_)
                    | Row::Notice
                    | Row::Duplicate(_)
                    | Row::MoreDuplicates
            )
        );
        let status = self
            .open
            .as_ref()
            .map_or_else(Vec::new, |o| status_entries(o.draft.status));
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Confirm)
                .label("Edit or open")
                .enabled_if(self.open.is_some(), "no finding selected")
                .into(),
            Item::new(Action::Findings(FindingsCmd::Remove))
                .enabled_if(removable, "nothing to remove")
                .into(),
            Entry::Separator,
        ];
        if matches!(row, Some(Row::Evidence(_))) {
            entries.extend(self.evidence_out_entries());
            entries.push(Entry::Separator);
        }
        entries.extend(vec![
            Submenu::new("Set status", status)
                .enabled_if(self.open.is_some(), "no finding selected")
                .into(),
            Submenu::new("Set severity", self.severity_entries())
                .enabled_if(self.open.is_some(), "no finding selected")
                .into(),
            Entry::Separator,
            match self.hint_at_row(row) {
                Some(h) => Item::new(Action::Findings(FindingsCmd::MergeDuplicate))
                    .label(format!("Merge evidence into F-{}…", h.seq))
                    .into(),
                // Short enough that label and reason both fit (QA-168).
                None => Item::new(Action::Findings(FindingsCmd::MergeDuplicate))
                    .label("Merge evidence…")
                    .enabled_if(false, "select a possible duplicate")
                    .into(),
            },
            self.dismiss_item(),
            Entry::Separator,
            Item::new(Action::Findings(FindingsCmd::Export)).into(),
        ]);
        Menu::new(entries)
    }

    fn viewer_menu(&self) -> Menu {
        if let Some(p) = &self.viewer.pane {
            // An exchange side: its side switch, then the
            // message role's rows (send, copy, Show in Traffic, the view).
            let own = vec![
                Item::new(Action::Findings(FindingsCmd::ViewPrev)).into(),
                Item::new(Action::Findings(FindingsCmd::ViewNext)).into(),
            ];
            return message::menu(p, &self.exchange(), own);
        }
        let text = matches!(self.viewer.shown, Some(Shown::Text(_)));
        let exchange = matches!(self.viewer.shown, Some(Shown::Evidence(..)));
        let selected = self.viewer.ed().is_some_and(|e| e.selection().is_some());
        let mut entries: Vec<Entry> = Vec::new();
        if text {
            entries.push(
                Item::new(Action::Findings(FindingsCmd::Save))
                    .enabled_if(self.viewer.dirty, "saved")
                    .into(),
            );
            entries.push(Item::new(Action::OpenExternalEditor).into());
            entries.push(Entry::Separator);
        }
        if exchange {
            entries.push(Item::new(Action::Findings(FindingsCmd::ViewPrev)).into());
            entries.push(Item::new(Action::Findings(FindingsCmd::ViewNext)).into());
            entries.push(Entry::Separator);
            entries.extend(self.evidence_out_entries());
            entries.push(Entry::Separator);
        }
        entries.extend([
            Item::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, crate::menu::NO_SELECTION)
                .into(),
            Item::new(Action::SelectAll).into(),
            Item::new(Action::ExpandSelection).into(),
        ]);
        Menu::new(entries)
    }
}

/// Opens `bytes` (a pinned request) in Recast or Ritual (never sent).
fn send_request(
    bytes: &Bytes,
    to: SendTo,
    target: Target,
    positions: Vec<std::ops::Range<usize>>,
    cx: &mut ToolCx,
) {
    let request = HttpMessage::request(bytes.clone());
    let positions = positions
        .into_iter()
        .filter(|r| r.start < r.end && r.end <= request.len())
        .collect();
    cx.request(match to {
        SendTo::Recast => AppRequest::SendToRecast { request, target },
        SendTo::Ritual => AppRequest::SendToRitual {
            request,
            target,
            positions,
        },
    });
}

/// The five statuses, the current one checked.
fn status_entries(current: hexe_core::findings::Status) -> Vec<Entry> {
    hexe_core::findings::Status::ALL
        .into_iter()
        .map(|s| {
            Item::new(Action::Findings(FindingsCmd::SetStatus(s)))
                .label(actions::status_word(s))
                .checked(s == current)
                .into()
        })
        .collect()
}

fn flip(d: SortDir) -> SortDir {
    match d {
        SortDir::Asc => SortDir::Desc,
        SortDir::Desc => SortDir::Asc,
    }
}

/// An editable plain-text editor over `bytes` (Markdown source).
fn text_editor(bytes: Vec<u8>, read_only: bool) -> Editor {
    Editor::new(HttpMessage::request(bytes)).with_options(EditorOptions {
        mode: ViewMode::Text,
        wrap: true,
        line_numbers: false,
        show_status: false,
        read_only,
        // No message: vim mode is for those.
        modal: false,
        ..EditorOptions::default()
    })
}

/// The exchange a tool hands over as bytes (Recast, Intercept,
/// Oracle). The tool holds them whole; a message over the blob cap
/// is pinned cut to it and marked truncated rather than refused (QA-136).
fn bytes_evidence(
    src: &FindingSource,
    request: &HttpMessage,
    response: Option<&HttpMessage>,
    highlights: Vec<hexe_core::findings::Highlight>,
) -> NewEvidence {
    NewEvidence {
        kind: NewEvidenceKind::Exchange {
            request: request.raw().clone(),
            response: response.map(|r| r.raw().clone()),
            target: src.target.clone(),
            source_history: None,
            request_truncated: false,
            response_truncated: false,
            highlights,
        },
        caption: None,
    }
    .capped()
}

/// A job run as evidence (S5), by id.
fn job_evidence(job_id: i64, caption: &str) -> NewEvidence {
    NewEvidence {
        kind: NewEvidenceKind::JobRun {
            job_id: job_id.to_string(),
        },
        caption: (!caption.is_empty()).then(|| caption.to_owned()),
    }
}

/// The viewer pane for the exchange `ev` on `side`, once its bytes are in
/// `blobs`: the message role's pane, the finding's highlights marked. It
/// keeps the view (raw, hex) of `was`, the pane it replaces.
fn evidence_pane(
    ev: &Evidence,
    side: Side,
    blobs: &HashMap<BlobRef, Bytes>,
    was: Option<&Pane>,
) -> Option<Pane> {
    let EvidenceKind::Exchange(x) = &ev.kind else {
        return None;
    };
    let blob = match side {
        Side::Request => Some(x.request),
        Side::Response => x.response,
    }?;
    let bytes = blobs.get(&blob)?;
    let msg = match side {
        Side::Request => HttpMessage::request(bytes.clone()),
        Side::Response => HttpMessage::response(bytes.clone()),
    };
    let mut pane = Pane::viewer();
    pane.set_message(&msg);
    if let Some(was) = was {
        pane.keep_view_of(was);
    }
    let shown = pane.editor().message().len();
    let overlays = x
        .highlights
        .iter()
        .filter(|h| h.side == side)
        .filter_map(|h| {
            let start = usize::try_from(h.range.start).ok()?;
            let end = usize::try_from(h.range.end).ok()?.min(shown);
            (start < end).then_some(crate::editor::Overlay {
                span: Span { start, end },
                kind: OverlayKind::Insertion,
            })
        })
        .collect();
    pane.set_overlays(overlays);
    Some(pane)
}

/// Where the first mark on `side` of `ev` starts.
fn first_mark(ev: &Evidence, side: Side) -> Option<usize> {
    let EvidenceKind::Exchange(x) = &ev.kind else {
        return None;
    };
    x.highlights
        .iter()
        .filter(|h| h.side == side)
        .filter_map(|h| usize::try_from(h.range.start).ok())
        .min()
}

/// The viewer editor for a note (attachments are drawn as metadata, no
/// editor; an exchange has [`evidence_pane`]).
fn evidence_note(ev: &Evidence) -> Option<Editor> {
    match &ev.kind {
        EvidenceKind::Note { text } => Some(text_editor(text.as_bytes().to_vec(), true)),
        _ => None,
    }
}

/// One line describing evidence item `i` (`1 Exchange GET /a → 200`).
pub fn evidence_line(ev: &Evidence, i: usize, blobs: &HashMap<BlobRef, Bytes>) -> String {
    let n = i + 1;
    let caption = ev
        .caption
        .as_deref()
        .map(|c| format!(" · {c}"))
        .unwrap_or_default();
    match &ev.kind {
        EvidenceKind::Exchange(x) => {
            let line = blobs
                .get(&x.request)
                .and_then(|b| source::request_line(b))
                .map(|(m, t)| source::title_for(&m, &t))
                .unwrap_or_else(|| x.target.authority());
            let marks = match x.highlights.len() {
                0 => String::new(),
                1 => " · 1 highlight".to_owned(),
                k => format!(" · {k} highlights"),
            };
            let resp = if x.response.is_some() {
                ""
            } else {
                " · no response"
            };
            let cut = if x.request_truncated || x.response_truncated {
                " · truncated"
            } else {
                ""
            };
            format!("{n} Exchange {line}{resp}{cut}{marks}{caption}")
        }
        EvidenceKind::Note { text } => {
            format!(
                "{n} Note {}{caption}",
                text.lines().next().unwrap_or_default()
            )
        }
        EvidenceKind::Attachment {
            name,
            media_type,
            blob,
            ..
        } => format!(
            "{n} Attachment {name} {media_type} {}{caption}",
            crate::tools::proxy::columns::size(blob.len)
        ),
        EvidenceKind::JobRun { job_id } => format!("{n} Job {job_id}{caption}"),
    }
}

/// What the app knows about the Findings tab: its title, keymap context,
/// `[layout.findings]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::FindingsCmd;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[LensPlacement::home(
        Lens::Findings,
        Action::Findings(FindingsCmd::Show),
        Count::Tool,
    )];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        5,
        "Findings",
        Action::Findings(FindingsCmd::Show),
        Count::Tool,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Findings"),
        keymap_context: Some(Context::Findings),
        layout_key: Cow::Borrowed("findings"),
        category: Some(Category::Findings),
        settings_section: Some(SectionId::Findings),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Findings {
    fn id(&self) -> ToolId {
        ToolId::Findings
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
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

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        self.rects(area).to_vec()
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        if pane >= PANES.len() {
            return false;
        }
        self.focus(pane);
        true
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        (!self.bar_places).then(|| crate::shell::bars::SidePage {
            entries: side::ENTRIES.to_vec(),
        })
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        side::entry(self, id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.transfer.is_some() {
            return false;
        }
        self.bar_places = false;
        self.focus(LIST);
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        side::item(self, id, node, view, cx)
    }

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // Focus as logic, not as drawn (ST3): an overlay of the app hides
        // the focus mark, never the keys' place.
        let built = tree::build(self, true);
        crate::dispatch::LensTree::from_window(built.spec, built.resolve)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if self.transfer.is_some() {
            return vec![Context::TextInput, Context::Findings];
        }
        let mut chain = match pane {
            LIST if matches!(self.input, Some(Input::Filter(_))) => {
                vec![Context::TextInput, Context::List, Context::FindingList]
            }
            LIST => vec![Context::List, Context::FindingList],
            DETAIL if matches!(self.input, Some(Input::Field(..))) => {
                vec![Context::TextInput, Context::List, Context::FindingDetail]
            }
            DETAIL => vec![Context::List, Context::FindingDetail],
            // The evidence viewer's find field has the keys.
            VIEWER if self.viewer.pane.as_ref().is_some_and(|p| p.typing()) => {
                vec![Context::TextInput]
            }
            VIEWER => vec![Context::Editor],
            PAGE if self.page.note_keys => vec![Context::Editor],
            PAGE => vec![Context::List, Context::FindingDetail],
            _ => Vec::new(),
        };
        chain.push(Context::Findings);
        chain
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if let Some(t) = &mut self.transfer {
            return (t.focus == transfer::Field::Path)
                .then(|| TextField::new(&mut t.path, help::PATH));
        }
        match (self.panes.focus(), self.input.as_mut()) {
            (VIEWER, _) => self.viewer.pane.as_mut()?.text_field(),
            (LIST, Some(Input::Filter(f))) => Some(TextField::new(f, help::SEARCH)),
            (_, Some(Input::Field(_, f))) => Some(f.into()),
            _ => None,
        }
    }

    fn focused_title(&self) -> &'static str {
        if let Some(t) = &self.transfer {
            return t.title();
        }
        match self.panes.focus() {
            VIEWER => match self.viewer.shown {
                Some(Shown::Text(f)) => f.label(),
                Some(Shown::Evidence(..)) => "Evidence",
                None => "Viewer",
            },
            PAGE if self.page.note_keys => "Note",
            i => PANES.get(i).map_or("", |s| s.title),
        }
    }

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        if self.panes.focus() == PAGE && self.page.note_keys {
            return Some(super::FocusedEditor {
                editor: &self.page.note.as_ref()?.editor,
                context: crate::config::EditorContext::Other,
                stem: "finding-note",
            });
        }
        if self.panes.focus() != VIEWER {
            return None;
        }
        let stem = match self.viewer.shown? {
            Shown::Text(TextField::Description) => "finding-description",
            Shown::Text(TextField::Risk) => "finding-risk",
            Shown::Text(TextField::Remediation) => "finding-remediation",
            Shown::Evidence(..) => "finding-evidence",
        };
        Some(super::FocusedEditor {
            editor: self.viewer.ed()?,
            context: crate::config::EditorContext::Other,
            stem,
        })
    }

    fn hints(&self) -> &'static [Hint] {
        if self.transfer.is_some() {
            return &[];
        }
        match (self.panes.focus(), &self.input) {
            (LIST, Some(Input::Filter(_))) => FILTER_HINTS,
            (DETAIL, Some(Input::Field(..))) => FIELD_HINTS,
            (LIST, _) if self.total == Some(0) && !self.filter.is_active() => EMPTY_LIST_HINTS,
            (LIST, _) => LIST_HINTS,
            (DETAIL, _) if self.open.is_some() => self.detail_hints(),
            (PAGE, _) if self.page.note_keys => NOTE_HINTS,
            (PAGE, _) if self.open.is_some() => PAGE_HINTS,
            (VIEWER, _) => match self.viewer.shown {
                Some(Shown::Text(_)) => TEXT_HINTS,
                Some(Shown::Evidence(..)) => EVIDENCE_HINTS,
                None => &[],
            },
            _ => &[],
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        match &at.target {
            Some(HitTarget::Row { .. }) => {
                self.click(&Action::Click(at.clone()), at, api, cx);
            }
            Some(HitTarget::Pane { pane: VIEWER, .. }) => {
                if let Some(ed) = self.viewer.ed_mut() {
                    ed.point_at(at.column, at.row);
                }
            }
            // A right click on a place: its menu is about that one.
            Some(HitTarget::Button(a)) => {
                if let Action::Findings(FindingsCmd::Place { at, .. }) = **a {
                    self.press_place(at, actions::PlaceVerb::Select, api, cx);
                }
            }
            _ => {}
        }
    }

    fn column_menu(&self) -> Option<(String, Menu)> {
        if self.input.is_some() || self.transfer.is_some() || self.panes.focus() != LIST {
            return None;
        }
        Some((
            self.sort.header().to_owned(),
            Menu::new(self.sort_entries()),
        ))
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.input.is_some() || self.transfer.is_some() {
            return None;
        }
        if let MenuTarget::Pointer(p) = at {
            if let Some(HitTarget::Button(a)) = &p.target {
                return match **a {
                    Action::Findings(FindingsCmd::Place { .. }) => Some(self.page_menu()),
                    _ => None,
                };
            }
        }
        let m = match self.panes.focus() {
            LIST => self.list_menu(),
            DETAIL => self.detail_menu(),
            PAGE => self.page_menu(),
            _ => self.viewer_menu(),
        };
        let cell = match self.panes.focus() {
            LIST => self.list_area.and_then(|a| {
                let s = self.lines().line_of(self.selected?).checked_sub(self.top)?;
                let s = u16::try_from(s).ok().filter(|s| *s < a.height)?;
                Some(Position::new(a.x.saturating_add(2), a.y + s))
            }),
            DETAIL => self.detail_area.and_then(|a| {
                let s = self.detail_row.checked_sub(self.detail_top)?;
                let s = u16::try_from(s).ok().filter(|s| *s < a.height)?;
                Some(Position::new(a.x.saturating_add(2), a.y + s))
            }),
            PAGE if self.page.note_keys => {
                self.page.note.as_ref().and_then(|n| n.editor.caret_cell())
            }
            PAGE => None,
            _ => self.viewer.ed().and_then(Editor::caret_cell),
        };
        Some(match cell {
            Some(p) => m.at(p),
            None => m,
        })
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        self.handle_with(action, api, cx)
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        match request {
            AppRequest::CreateFinding(src) => self.create_from(src, api, cx),
            AppRequest::AddEvidence(src) => self.add_evidence((**src).clone(), api, cx),
            // M9b: an `OpenFinding` pivot — select and open the exact row.
            AppRequest::ShowFinding(id) => self.show_by_id(*id, api, cx),
            AppRequest::ShowNewFinding(id) => self.show_new(*id, api, cx),
            _ => return false,
        }
        true
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        match pane {
            LIST => {
                self.scroll_list(isize::try_from(delta).unwrap_or(0));
                self.fetch(api, false);
            }
            PAGE => {
                // Over the note its text scrolls; else the places walk by.
                let note = matches!(wheel, Action::Scroll { .. })
                    && self.page.note_keys
                    && self.note_action(wheel, cx);
                if !note {
                    self.step_place(if delta < 0 { -1 } else { 1 });
                }
            }
            DETAIL => {
                let n = self.detail_rows().len();
                let max = n.saturating_sub(self.detail_view.max(1));
                let d = isize::try_from(delta).unwrap_or(0);
                self.detail_top = self.detail_top.saturating_add_signed(d).min(max);
            }
            _ => {
                self.viewer_action(wheel, cx);
            }
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        // Whether the left bar drew the list: then the body is the
        // content's, and the list's nodes are the bar's.
        let on_bar = hits.notes_for(index).any(|(slot, _)| slot == SLOT_SIDE);
        changed |= on_bar != self.on_bar;
        self.on_bar = on_bar;
        // Reveal a just-created finding now that the width is known: when the
        // list and the content share the body (narrow), focus the content so
        // the finding shows; wide, leave the list focused (it shows beside it).
        if self.reveal {
            self.reveal = false;
            if !self.on_bar && self.open.is_some() {
                self.focus(self.content_pane());
                changed = true;
            }
        }
        self.page.note_area = None;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_NOTE, LayoutNote::Area(r)) => self.page.note_area = Some(r),
                (SLOT_PLACES, LayoutNote::Area(r)) => self.page.rows = r.height,
                (PAGE, LayoutNote::Editor(view)) => {
                    if let Some(n) = self.page.note.as_mut() {
                        n.editor.set_view(view);
                    }
                }
                (SLOT_LIST_ROWS, LayoutNote::Area(r)) => {
                    let rows = usize::from(r.height);
                    if rows != self.view_rows {
                        changed = true;
                        self.view_rows = rows;
                        self.scroll_to_selected();
                    }
                    self.list_area = Some(r);
                }
                (SLOT_DETAIL_ROWS, LayoutNote::Area(r)) => {
                    let rows = usize::from(r.height);
                    if rows != self.detail_view {
                        self.detail_view = rows;
                        self.scroll_detail();
                        changed = true;
                    }
                    self.detail_area = Some(r);
                }
                (VIEWER, LayoutNote::Editor(view)) => {
                    if let Some(p) = self.viewer.pane.as_mut() {
                        changed |= p.set_layout(view);
                    } else if let Some(ed) = self.viewer.editor.as_mut() {
                        ed.set_view(view);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        // What the evidence viewer asked for (a decoded view, a find).
        if let Some(p) = self.viewer.pane.as_mut() {
            p.on_engine(notice);
        }
        self.on_notice(notice, api, cx);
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

impl crate::tools::Sources for Findings {
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // The shown exchange's messages as stored (the message role).
        self.exchange().save_source()
    }

    fn finding_source(&self) -> Result<FindingSource, &'static str> {
        // UA2: the send rows bring the app's Create finding / Add as
        // evidence pair; here the exchange already is a finding's evidence.
        Err("already evidence here")
    }

    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        // UA2: the chosen exchange evidence, once its bytes are read.
        let (side, what) = match part {
            super::ComparePart::Request => (Side::Request, "request"),
            super::ComparePart::Response => (Side::Response, "response"),
        };
        let bytes = self.compare_bytes(side)?;
        let seq = self.open.as_ref().map_or(0, |o| o.finding.seq);
        Some(super::CompareSource {
            bytes,
            label: format!("F-{seq} evidence · {what}"),
            // The evidence keeps its history row (not the tool that recorded
            // it): enough for the Scry's way back through Traffic › all.
            origin: self
                .exchange_evidence()
                .ok()
                .and_then(|(_, x)| x.source_history)
                .map(|id| super::CompareOrigin { id, source: None }),
            pasted: false,
        })
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // The selected finding is a finding entity (M9b): its pivots reach
        // the request behind it and the finding detail.
        self.selected_id.map(|id| {
            hexe_core::graph::view::EntityRef::from_node(hexe_core::graph::NodeId::Finding(id))
        })
    }
}

impl crate::tools::TutorialFacts for Findings {
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        crate::tutorial::check::ToolFacts {
            findings: self.total.and_then(|n| usize::try_from(n).ok()),
            ..crate::tutorial::check::ToolFacts::default()
        }
    }
}

impl crate::tools::Modal for Findings {
    fn modal_open(&self) -> bool {
        self.transfer.is_some()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        self.on_dialog_with(id, confirmed, api);
    }
}

impl crate::tools::Lifecycle for Findings {
    fn findings_config(&mut self, settings: &crate::config::settings::FindingsSettings) {
        // A finite 0.0..=1.0 value (checked when the config was read).
        self.dup_threshold = settings.duplicate_title_similarity as f32;
    }

    fn deadline(&self) -> Option<Instant> {
        let ed = self.viewer.ed().and_then(Editor::next_deadline);
        let note = self.page.note.as_ref();
        [
            self.text_due,
            ed,
            self.dup_due.map(|(at, _)| at),
            note.and_then(|n| n.due),
            note.and_then(|n| n.editor.next_deadline()),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        self.tick_with(now, api);
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        self.refresh(api);
    }

    fn on_quit(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn FindingsCalls);
        // Not through `update`: its reply would come too late, and the
        // engine's shutdown waits for this one.
        let left = self.left_edits();
        if let (Some(api), false) = (api, left.is_empty()) {
            api.keep(left);
        }
    }

    fn on_reselect(&mut self) {
        // Findings picked on the rail that `← Places` brought back: its
        // list returns (as Recast's does).
        self.bar_places = false;
    }

    fn on_show(&mut self, _cx: &mut ToolCx) {
        // `← Places` holds until the view changes.
        self.bar_places = false;
    }
}

impl crate::tools::LensData for Findings {
    fn menu_count(&self) -> Option<u64> {
        self.total
    }

    fn context_line<'a>(&'a self, _cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Count};
        use crate::shell::lens::Lens;
        let mut line = ContextLine::lens(Lens::Findings, None);
        if let Some(n) = self.total {
            line.count = Some(Count {
                shown: n,
                total: self.everything,
                noun: "findings",
            });
            // No position while the finding shown is not in the list.
            if self.selected.is_some() || n == 0 {
                let at = self.selected.map_or(0, |i| i.saturating_add(1));
                line.position = Some(crate::ui::position(at as u64, n));
            }
        }
        line
    }
}

impl crate::tools::Resizable for Findings {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Boundary 1 (PL) is Detail │ Viewer. Boundary 0 was the list's width;
    // the list is on the left bar now. Persisted `[list%, detail%]`, so a
    // saved layout and an old `[list%]` still load.
    fn split_ratio(&self) -> Vec<u16> {
        vec![self.list_split.pct(), self.detail_split.pct()]
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        self.list_split.apply(ratio.first().copied());
        self.detail_split.apply(ratio.get(1).copied());
    }

    fn split_boundary_horizontal(&self, _boundary: usize, _area: Rect) -> bool {
        // Detail over Viewer: a horizontal divider.
        true
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if boundary == 1 {
            self.detail_split
                .resize(delta_cells, area.height, MIN_PANE_ROWS);
        }
    }

    fn reset_split(&mut self, boundary: usize) {
        match boundary {
            0 => self.list_split.reset(),
            1 => self.detail_split.reset(),
            _ => {}
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        match self.panes.focus() {
            DETAIL => self.resize_split(1, delta_cells, area),
            VIEWER if self.content == Content::Details => self.resize_split(1, -delta_cells, area),
            _ => {}
        }
    }

    fn toggle_split(&mut self) {
        // Detail always stands over Viewer: no orientation to toggle.
    }

    // PL2: a hand-rolled layout, saved as its `orientation`/`ratio` pair.
    fn view_tree(&self, _view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        None
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    fn split_persist(&self) -> (Option<Orientation>, Option<Vec<u16>>) {
        let ratio = match (self.list_split.value(), self.detail_split.value()) {
            (None, None) => None,
            (list, None) => list.map(|p| vec![p]),
            (_, Some(d)) => Some(vec![self.list_split.pct(), d]),
        };
        (None, ratio)
    }

    fn apply_split(&mut self, _orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        if let Some(r) = ratio {
            self.list_split.apply(r.first().copied());
            self.detail_split.apply(r.get(1).copied());
        }
    }
}
