//! Application state, the action dispatcher and the async event loop.
//!
//! One `tokio::select!` loop multiplexes terminal input, the engine→TUI
//! notice channel, the engine's startup task, OS termination signals, a
//! panic wake-up and (only while a toast is showing or a tool has a
//! [`crate::tools::Lifecycle::deadline`]) a timer. Terminal input is
//! turned into an [`Action`] by
//! [`input::translate`] (the single input choke point) and only then
//! applied with [`AppState::apply`].
//!
//! Engine (W1): [`run`] spawns [`Engine::start`] and draws at once; when it
//! finishes, the loop attaches its [`EngineHandle`] to the state. Engine
//! [`EngineNotice`]s arrive on one bounded channel (see
//! [`crate::engine::notice`]); a burst is applied in one batch and drawn
//! once. On quit the engine is shut down (bounded by
//! [`engine::SHUTDOWN_BOUND`]) before the terminal is restored.
//!
//! Redraw on demand: there is no periodic tick. The loop draws after any
//! batch of events that left state dirty (input, resize, engine events,
//! toast expiry). Before a mouse event is resolved, a dirty state is drawn
//! first so the [`HitMap`] matches what is on screen (QA A3 review #3).
//! Wheel floods are coalesced: when everything that changed since the last
//! frame came from wheel events, a further wheel event resolves against the
//! current map without a redraw (scrolling never moves hit regions), so a
//! burst of wheel events costs one frame. Any other mouse event still
//! redraws first.
//!
//! Hover (E5): consecutive pointer-motion events already queued collapse
//! to the last one, and a [`Action::PointerMoved`] marks state dirty only
//! when the highlighted control changes. Like the wheel, hover changes
//! never move hit regions, so motion after them resolves against the
//! current map without a redraw: a motion flood costs one frame per
//! control the pointer crosses. Queued motion is skipped at most
//! [`MAX_MOTION_COALESCE`] at a time, so an endless flood still lets the
//! batch end and draw. The pointer is forgotten when the terminal loses
//! focus, on resize and after the external editor; an overlay opening over it hides the highlight because its
//! backdrop is the topmost region. `[mouse] hover = false` asks the
//! terminal for no motion at all ([`TerminalGuard::set_motion`]) and
//! ignores any that still arrives.
//!
//! Config: [`run`] takes the loaded [`Config`] and watches its directory;
//! a successful reload swaps the keymap, mouse and label settings in place
//! (warnings become a toast), a failed one is shown and changes nothing.
//!
//! Routing: an open overlay (palette, dialog) traps every action; otherwise
//! the active tool sees the action first and the app handles what it
//! leaves (tool switching, palette, quit, toasts for not-yet-built actions).
//!
//! External editor (C4): `Ctrl+E` only plans a round trip
//! ([`AppState::take_external`]). The loop then drops its [`InputReader`],
//! hands the terminal to the editor and awaits it on a blocking thread
//! (the loop is paused; engine tasks keep running and their notices queue),
//! takes the terminal back, recreates the stream, repaints everything and
//! applies the result through the tool ([`AppState::finish_external`]).

use std::io::{self, Stdout};
use std::path::PathBuf;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEventKind};
use futures::{Stream, StreamExt};
use ratatui::Terminal;
use tokio::sync::mpsc;

use crate::action::{Action, Category, FindingsCmd, InterceptCmd, OastCmd, SettingsCmd};
use crate::clipboard::{self, Clipboard, ClipboardEvent, Paste};
use crate::config::render::RenderOptions;
use crate::config::{Config, ConfigEvent, ConfigWatcher, EditorsConfig, MouseConfig};
use crate::dialog::{self, Dialog, DialogId};
use crate::engine::{
    self, notice, DataPaths, Engine, EngineHandle, EngineNotice, EngineOptions, ListenerState,
    OastHealth, ProjectRefusal, RequestId,
};
use crate::external_editor::{self, EditedBytes, Launch, Outcome};
use crate::help::{self, Help};
use crate::hit::{self, ClickTracker, Clock, HitMap, HitTarget, PointerAt, SystemClock};
use crate::input;
use crate::keymap::label::{KeyLabels, Labeler};
use crate::keymap::{Context, Keymap, Severity, KNOWN_CHAINS};
use crate::menu::{self, Menu, MenuTarget};
use crate::palette::{self, Palette};
use crate::project::ProjectInfo;
use crate::project_picker::{self, ProjectPicker};
use crate::render_view::{self, graphics::Graphics};
use crate::shell::panel_edge;
use crate::terminal::clamp::ClampedBackend;
use crate::terminal::probe::{GraphicsReplies, LateReplies, ProbeEvent, Queries};
use crate::terminal::reader::InputReader;
use crate::terminal::sgr::SgrWriter;
use crate::terminal::{self, TerminalGuard};
use crate::theme::color::Rgb;
use crate::theme::{TermEnv, Theme, ThemeChoice, ThemeInputs};
use crate::toast::{Toast, ToastLevel};
use crate::tools::oracle::{self, text as oast_text, HitToasts};
use crate::tools::proxy::intercept;
use crate::tools::tab::TabId;
use crate::tools::{
    self, AppRequest, ComparePart, CompareSource, Handled, ToolCx, ToolId, ToolView,
};
use crate::ui;
use hexe_core::http::HttpMessage;

/// `find.open` where nothing can be searched (no message, no list filter).
const NOTHING_TO_SEARCH: &str = "Nothing to search here";
/// Longest toast text taken from an engine event.
const MAX_EVENT_CHARS: usize = 160;
/// Most terminal events applied before a redraw (coalesces bursts without
/// starving the screen).
const MAX_BATCH: usize = 64;
/// Most coalesced wheel events (see [`process_event`]) applied before a
/// redraw. They cost no frame each, so a burst of thousands (QA-12) ends
/// in a handful of redraws instead of one per 64 events.
const MAX_WHEEL_BATCH: usize = 4096;

/// Most insertion quick scans waiting for their armed recipe at once
/// (TX-REV #4); one more is refused with a toast.
const MAX_ARMED_FIRES: usize = 16;
/// How long the shutdown waits for the tutorial's last progress write.
const TUTORIAL_FLUSH: std::time::Duration = std::time::Duration::from_secs(1);

/// Counts the events of one burst and says when to stop and draw.
#[derive(Debug, Default)]
struct Batch {
    events: usize,
    wheels: usize,
}

impl Batch {
    /// Records one applied event; `coalesced_wheel` when it was a wheel
    /// event that left only wheel changes pending. True once the batch is
    /// full and the loop should draw.
    fn note(&mut self, coalesced_wheel: bool) -> bool {
        if coalesced_wheel {
            self.wheels += 1;
        } else {
            self.events += 1;
        }
        self.events >= MAX_BATCH || self.wheels >= MAX_WHEEL_BATCH
    }
}
/// Tool shown at startup.
const START_TOOL: ToolId = ToolId::Proxy;

/// A modal overlay; it holds focus and traps every action while open.
// One overlay exists at a time; boxing the dialog would touch every place
// that builds or matches one for no measurable gain.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    /// The command palette.
    Palette(Palette),
    /// A confirm/cancel dialog.
    Dialog(Dialog),
    /// A context menu (E3).
    Menu(Menu),
    /// The project picker (V0): new, open, recent.
    Projects(ProjectPicker),
    /// The keybinding help (J1).
    Help(Help),
    /// The first-run walkthrough (J3).
    Walkthrough(crate::onboarding::Walkthrough),
    /// "Your terminal" (Q9): the first start's step, or `terminal.choose`.
    Terminal(crate::onboarding::terminal::TerminalChoice),
    /// "Your colours": the first start's card after "Your terminal", or
    /// `theme.choose` (`onboarding.md` §7).
    Colours(crate::onboarding::colours::ColoursChoice),
    /// "Your setup" (FIRSTRUN): the first start's card, or `setup.open`
    /// (`docs/ux/first-run.md`).
    Setup(Box<crate::setup::SetupCard>),
    /// The Apprentice window (AP2): a framed overlay in the bottom-right
    /// corner (a sheet above the status line under 100 cells) holding focus
    /// while shown; the panes underneath stay readable (not dimmed).
    Apprentice(crate::apprentice::Window),
    /// A quick menu (Q1): the navigation menu or the mode menu. Over the
    /// Apprentice window it stacks (the window waits beneath).
    Quick(crate::shell::quick_menu::QuickMenu),
    /// The `go to id…` prompt (U6, Space ▸ Find): a field above the status
    /// line that selects a row of the focused Traffic list by id.
    GoToId(crate::shell::quick_menu::GoToPrompt),
    /// A tutorial card (Q6): the tutorial map or the last card.
    Tutorial(crate::tutorial::Card),
    /// A Quick Cast form (QC2): New Cast from file… or New Cast….
    CastForm(Box<crate::tools::quick_cast_form::CastForm>),
    /// The tag or note dialog of an entity (EG5b).
    EntityEdit(Box<crate::entity_edit::EditDialog>),
    /// The scan params form (SC5): a check's `[check.params]` asked before
    /// its scan starts.
    ScanParams(Box<crate::scan_params::ParamsForm>),
    /// The "port in use" dialog (playtest C1, `docs/ux/proxy-port.md`):
    /// the proxy's port is held by other software; pick another.
    PortInUse(crate::port_prompt::PortPrompt),
    /// The findings menu under the stats bar (lens shell): the scanner's
    /// active and passive issues, a filter and a detail view.
    Findings(Box<crate::shell::findings_menu::FindingsMenu>),
    /// The Messages panel (`crate::messages`): this session's errors and
    /// warnings, a sheet above the status line. Chain: `list > global`.
    Messages(crate::messages::MessagesPanel),
    /// The plugin consent dialog (PC6, `plugin-views.md` §13.4): opened
    /// only by a user's enable or review of a plugin that asks
    /// (`consent_app`).
    Consent(Box<crate::consent::ConsentDialog>),
    /// The enlarged text field (PT042-A): a one-line field's text in a box
    /// over the view or over the prompt it is in.
    Field(Box<crate::field_editor::FieldEditor>),
}

impl Overlay {
    /// One of the first start's cards: nothing else asks for attention
    /// while it is open (the waiting line stays away).
    pub fn is_start_card(&self) -> bool {
        match self {
            Overlay::Walkthrough(_) | Overlay::Tutorial(_) => true,
            Overlay::Terminal(t) => t.first_start,
            Overlay::Colours(c) => c.first_start,
            Overlay::Setup(c) => c.first_start,
            _ => false,
        }
    }

    /// A small window in which the user only types or picks something: it
    /// opens and closes with the menus' motion (`theme.md` §11.3). A window
    /// opts in here and by recording its place (`HitMap::opens`); one that
    /// confirms, sends, changes scope or deletes never does.
    pub fn is_entry(&self) -> bool {
        matches!(self, Overlay::EntityEdit(_))
    }

    /// An entry window at a question (delete this tag? clear this note? discard it?):
    /// it stands still, coming and going.
    pub fn entry_asks(&self) -> bool {
        matches!(self, Overlay::EntityEdit(d) if d.asks())
    }

    /// QA-195: not drawn over the "terminal too small" notice — it is
    /// anchored to a layout that is not there; its state is kept for when
    /// the terminal grows. A Dialog still shows: it may need an answer (a
    /// quit confirm).
    pub fn hidden_when_too_small(&self) -> bool {
        matches!(
            self,
            Overlay::Menu(_)
                | Overlay::Palette(_)
                | Overlay::Help(_)
                | Overlay::Apprentice(_)
                | Overlay::Quick(_)
                | Overlay::GoToId(_)
                | Overlay::Tutorial(_)
                // QA-1884: "Your terminal" waits behind the too-small
                // screen (its words are never cut below 60×16).
                | Overlay::Terminal(_)
                | Overlay::Colours(_)
                | Overlay::Setup(_)
                | Overlay::Findings(_)
                | Overlay::Messages(_)
                | Overlay::Field(_)
        )
    }
}

/// A Cast waiting on its save before it runs (QC2).
#[derive(Debug, Clone)]
struct PendingCast {
    /// The Cast to save and then run.
    cast: hexe_core::cast::Cast,
    /// Where it is saved.
    dest: hexe_core::cast::SaveDest,
    /// The form, parked while the overwrite question is open.
    parked: Option<Box<crate::tools::quick_cast_form::CastForm>>,
}

/// Whether the proxy listener runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyRun {
    /// Not reported yet, or being (re)started.
    Starting,
    /// Accepting connections.
    Running,
    /// Not listening, with a short reason (`port in use`).
    Stopped(String),
}

/// Beside the proxy address in the example project, when `[proxy] listen`
/// names another one (CQ-14; the example's own address is `tour-demo.md`
/// §2).
pub const EXAMPLE_OWN_ADDRESS: &str = "the example project's own, not [proxy] listen";

/// Shown for `{ca.cert_path}` until the engine reports the CA.
const NO_CA_PATH: &str = "not created yet";

/// Proxy, intercept and history state shown in the status bar and empty
/// states: from `[proxy]` in the config until the engine reports (via
/// [`EngineNotice`]s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyStatus {
    /// Listener address (bound address once running).
    pub listener: String,
    /// `[proxy] listen` as configured, whatever the listener is bound to.
    pub configured: String,
    /// The example project runs its proxy on its own address
    /// (`tour-demo.md` §2), which is not the configured one: said where
    /// the address is named (CQ-14).
    pub example_own: bool,
    /// Starting again after it was stopped (a retry on a port that may
    /// still be taken): until it is bound, no address is named (CQ-3).
    pub retrying: bool,
    /// Listener state.
    pub run: ProxyRun,
    /// Whether intercept is on.
    pub intercept: bool,
    /// Items parked in the intercept queue.
    pub pending: usize,
    /// WebSocket messages to servers are intercepted (armed even while
    /// intercept is off; the status bar shows it, `websockets.md` §7 #1).
    pub ws_to_server: bool,
    /// WebSocket messages to clients are intercepted (likewise).
    pub ws_to_client: bool,
    /// Rows in the history, once the engine has counted them.
    pub history: Option<u64>,
    /// Engine notices dropped because the UI fell behind.
    pub dropped: u64,
    /// The CA certificate file, for display.
    pub ca_path: String,
    /// `{proxy.status}`: one line on the listener.
    pub status_line: String,
    /// `{proxy.cert_url}`: where the proxy serves the CA certificate.
    pub cert_url: String,
    /// The CA certificate file as is (absolute), for the walkthrough's
    /// commands; `None` until the engine reports it.
    pub ca_file: Option<String>,
    /// What came through the proxy this session (the walkthrough's Check
    /// step, J3).
    pub seen: crate::onboarding::ProxySeen,
    /// Clients that refused HEXE's certificate this session (QA-2356): the
    /// status chip's count and the last host, coalesced.
    pub tls_refused: TlsRefused,
}

/// Clients that refused HEXE's certificate this session (QA-2356): counted
/// on a status chip, toasted at most once per [`TlsRefused::TOAST_EVERY`],
/// never once per connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TlsRefused {
    /// Refusals this session.
    pub count: u64,
    /// The last host (escaped, short).
    pub host: Option<String>,
    /// When the last toast was shown.
    pub toasted: Option<Instant>,
}

impl TlsRefused {
    /// Shortest gap between two toasts about it.
    pub const TOAST_EVERY: Duration = Duration::from_secs(60);

    /// Records one refusal of `host`; true when a toast is due.
    pub fn record(&mut self, host: Option<&str>, now: Instant) -> bool {
        self.count = self.count.saturating_add(1);
        if let Some(h) = host {
            self.host = Some(crate::ui::ellipsize(
                &crate::ui::escape::escaped_text(h),
                32,
            ));
        }
        let due = self
            .toasted
            .is_none_or(|t| now.saturating_duration_since(t) >= Self::TOAST_EVERY);
        if due {
            self.toasted = Some(now);
        }
        due
    }
}

impl ProxyStatus {
    /// Status for `listener` before the engine reports.
    pub fn new(listener: String, intercept: bool) -> Self {
        let mut s = Self {
            configured: listener.clone(),
            example_own: false,
            retrying: false,
            listener,
            run: ProxyRun::Starting,
            intercept,
            pending: 0,
            ws_to_server: false,
            ws_to_client: false,
            history: None,
            dropped: 0,
            ca_path: NO_CA_PATH.to_owned(),
            status_line: String::new(),
            cert_url: String::new(),
            ca_file: None,
            seen: crate::onboarding::ProxySeen::default(),
            tls_refused: TlsRefused::default(),
        };
        s.refresh();
        s
    }

    /// Recomputes the derived display strings.
    fn refresh(&mut self) {
        self.status_line = match &self.run {
            ProxyRun::Starting => format!("Proxy starting on {}", self.listener),
            ProxyRun::Running if self.example_own => format!(
                "Proxy listening on {} · {EXAMPLE_OWN_ADDRESS}",
                self.listener
            ),
            ProxyRun::Running => format!("Proxy listening on {}", self.listener),
            ProxyRun::Stopped(why) => format!("Proxy stopped ({why}) · palette: Restart proxy"),
        };
        self.cert_url = format!("http://{}/cert", self.listener);
    }

    /// True while the listener accepts connections.
    pub fn is_running(&self) -> bool {
        self.run == ProxyRun::Running
    }

    /// Why the listener is not listening, while it is stopped.
    pub fn down_reason(&self) -> Option<&str> {
        match &self.run {
            ProxyRun::Stopped(why) => Some(why),
            ProxyRun::Starting if self.retrying => Some("starting again"),
            _ => None,
        }
    }
}

impl Default for ProxyStatus {
    fn default() -> Self {
        let proxy = crate::config::ProxyConfig::default();
        Self::new(proxy.listen.to_string(), proxy.intercept_on_start)
    }
}

/// Most engine notices applied before a redraw.
const MAX_NOTICE_BATCH: usize = 256;
/// How deep app requests may trigger further requests (a tool receiving a
/// send that sends again); deeper ones are dropped and logged.
const MAX_REQUEST_DEPTH: usize = 4;

/// Cells a keyboard resize ([`Action::PaneGrow`]/[`Action::PaneShrink`])
/// moves the split each press.
const RESIZE_STEP_CELLS: i32 = 3;

/// Shown for `{config.dir}` when hexe runs without a config directory.
const NO_CONFIG_DIR: &str = "the config directory";

/// True if the help should mention macOS Option-as-Meta: hexe runs on
/// macOS (any terminal, also under tmux, which sets `TERM_PROGRAM=tmux`),
/// or `term_program` names Terminal.app or iTerm2 (hexe on a remote host
/// whose ssh forwards `TERM_PROGRAM`).
pub fn macos_terminal(term_program: Option<&str>, on_macos: bool) -> bool {
    on_macos || matches!(term_program, Some("Apple_Terminal" | "iTerm.app"))
}

/// `dir` for display, with the home directory written as `~`.
pub fn display_dir(dir: &std::path::Path, home: Option<&std::path::Path>) -> String {
    if dir.as_os_str().is_empty() {
        return NO_CONFIG_DIR.to_owned();
    }
    if let Some(rest) = home
        .filter(|h| !h.as_os_str().is_empty())
        .and_then(|h| dir.strip_prefix(h).ok())
    {
        if rest.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rest.display());
    }
    dir.display().to_string()
}

/// Toast: Cut refused for a selection that is not UTF-8 (44 cells max).
pub const BINARY_CUT: &str = "Binary selection · Cut would lose its bytes";
/// Toast: a selection that is not UTF-8 was copied lossily.
pub const BINARY_COPY: &str = "Copied · non-UTF-8 bytes became U+FFFD";

/// The focused editor's selection, for Copy and Cut.
struct Selected {
    /// As text; non-UTF-8 bytes became U+FFFD.
    text: String,
    /// True if `text` is not the selected bytes.
    lossy: bool,
    /// The message length before the action (did a Cut delete?).
    len: usize,
    /// The editor shows a decoded view (E6): not the bytes on the wire.
    decoded: bool,
}

/// A [`AppRequest::ToastFit`] held as fields (shown or waiting).
#[derive(Debug)]
struct FitToast {
    texts: Vec<String>,
    level: ToastLevel,
    /// The action whose key the suffix names; `None` names no key.
    action: Option<Box<Action>>,
    verb: &'static str,
    quiet_on: Option<ToolId>,
    background: bool,
}

/// The entity-graph pivots backing the open context menu (M9b): the node the
/// menu stands on, the in-flight request for its pivots, and the pivots once
/// they arrive. EG5: asked of the world (`entity_pivots`, or
/// `entity_select_pivots` for a request-editor selection).
#[derive(Debug, Clone)]
struct PivotState {
    /// The world ref the menu's pivot section pivots from (a selection's
    /// answer replaces it with what the selection resolved to): the title,
    /// `adjust_pivots` and `opens_itself` read it.
    entity: hexe_core::graph::view::EntityRef,
    /// The in-flight pivots request, to match its reply.
    request: RequestId,
    /// The pivots, once the reply arrives (`None` = still loading).
    pivots: Option<Vec<hexe_core::graph::Pivot>>,
}

/// The history id an id-bearing pivot acts on (M9b), if it is one.
fn pivot_history_id(pa: &hexe_core::graph::PivotAction) -> Option<hexe_core::history::HistoryId> {
    use hexe_core::graph::PivotAction as P;
    match pa {
        P::OpenRequest(id)
        | P::SendToRecast(id)
        | P::SendToRitual(id)
        | P::SendToScry(id)
        | P::RevealInsertion(id) => Some(*id),
        _ => None,
    }
}

/// A short, already-escaped label for an old node (M9b), the part of
/// [`pivot_entity_title`] for every ref that has one.
fn pivot_node_title(node: &hexe_core::graph::NodeId) -> String {
    use hexe_core::graph::NodeId;
    let raw = match node {
        // `HistoryId` displays as `#18` already (QA-2102: not `##18`).
        NodeId::Request(r) => format!("request {r}"),
        NodeId::Host(h) => h.clone(),
        NodeId::Service { host, port } => format!("{host}:{port}"),
        // QA-2227: the bare root reads `/`, never an empty name.
        NodeId::Endpoint { path, .. } if path.is_empty() => "/".to_owned(),
        NodeId::Endpoint { path, .. } => path.clone(),
        NodeId::ParamName(n) => format!("param {n}"),
        NodeId::ParamValue { name, value } => format!("{name}={value}"),
        NodeId::Cookie(n) => format!("cookie {n}"),
        NodeId::Jwt(_) => "JWT".to_owned(),
        NodeId::Cred(k) => format!("credential {k}"),
        // UA2 (CONV-20): never a raw UUID; the pivot reply names its `F-N`.
        NodeId::Finding(_) => "finding".to_owned(),
        NodeId::InsertionPoint { taxonomy, .. } => taxonomy.clone(),
        NodeId::Session(s) => format!("session {s}"),
    };
    crate::tools::proxy::columns::clean(&raw)
}

/// A short, already-escaped label for the ref a pivot popup stands on (M9b,
/// EG5): the menu's title reads `Pivot · <this>` (menu-layout §7.2) and the
/// Act menu's `Act on <this>`. A method endpoint reads `GET /login` (spec
/// P2: the method is never cut before the path), any other ref as its old
/// node does; a plugin's entity by its kind word.
pub(crate) fn pivot_entity_title(entity: &hexe_core::graph::view::EntityRef) -> String {
    use hexe_core::graph::world::Key;
    if let Some(Key::Endpoint { method, path, .. }) = entity.durable().map(|k| k.key()) {
        return crate::tools::proxy::columns::clean(&format!(
            "{} {}",
            method.as_str(),
            path.as_str()
        ));
    }
    match entity.to_node() {
        Some(node) => pivot_node_title(&node),
        None => entity.kind_word().to_owned(),
    }
}

/// True when `action` would open the very node the menu stands on, in the
/// tool that already shows it (UA2, MENU-01: `→ open the finding` on a
/// Findings row did nothing).
fn opens_itself(
    tool: ToolId,
    entity: &hexe_core::graph::view::EntityRef,
    action: &hexe_core::graph::PivotAction,
) -> bool {
    use hexe_core::graph::{NodeId, PivotAction};
    matches!(
        (tool, entity.to_node(), action),
        (ToolId::Findings, Some(NodeId::Finding(a)), PivotAction::OpenFinding(b)) if a == *b
    ) || matches!(
        // QA-2465: an item already in the Scry is not sent there again.
        (tool, action),
        (ToolId::Scry, PivotAction::SendToScry(_))
    )
}

#[cfg(test)]
mod ua2_tests {
    use super::*;
    use hexe_core::graph::{NodeId, PivotAction};

    /// UA2 (MENU-01): a finding's own `→ open the finding` is dropped in
    /// Findings only; the Graph view keeps it.
    #[test]
    fn open_the_finding_is_not_offered_on_itself() {
        let fid = hexe_core::findings::FindingId::from_bytes([1; 16]);
        let node = NodeId::Finding(fid);
        let entity = hexe_core::graph::view::EntityRef::from_node(node.clone());
        let open = PivotAction::OpenFinding(fid);
        assert!(opens_itself(ToolId::Findings, &entity, &open));
        assert!(!opens_itself(ToolId::Target, &entity, &open));
        let other = PivotAction::OpenFinding(hexe_core::findings::FindingId::from_bytes([2; 16]));
        // CONV-20: never a raw UUID in the title.
        assert_eq!(pivot_node_title(&node), "finding");
        assert_eq!(pivot_entity_title(&entity), "finding");
        assert!(!opens_itself(ToolId::Findings, &entity, &other));
    }

    /// EG5 review (P6 rule 4): a typed overlay holds live updates like a
    /// menu or a dialog does.
    #[test]
    fn a_typed_overlay_holds_live_updates() {
        let mut app = crate::testkit::App::sized(120, 40);
        assert!(!app.state.live_holds().holds());
        app.act(Action::CommandPalette);
        app.settle();
        assert!(matches!(app.state.overlay, Some(Overlay::Palette(_))));
        let held = app.state.live_holds();
        assert!(held.text_entry && held.holds(), "{held:?}");
        app.keys("esc");
        app.settle();
        assert!(!app.state.live_holds().holds());
    }

    /// EG5: the popup's title for a world ref: a method endpoint names its
    /// method before the path (spec P2), every other ref reads as its old
    /// node did.
    #[test]
    fn the_pivot_title_of_a_world_ref() {
        use hexe_core::graph::view::EntityRef;
        let get = EntityRef::parse("endpoint:GET https://shop.example/login").unwrap();
        assert_eq!(pivot_entity_title(&get), "GET /login");
        for node in [
            NodeId::Host("shop.example".into()),
            NodeId::Service {
                host: "shop.example".into(),
                port: 443,
            },
            NodeId::ParamName("id".into()),
            NodeId::Request(hexe_core::history::HistoryId(18)),
        ] {
            assert_eq!(
                pivot_entity_title(&EntityRef::from_node(node.clone())),
                pivot_node_title(&node)
            );
        }
    }

    /// UA2 (MENU-03): `→ its request in Traffic` goes to Traffic (the
    /// Logger) at once, no record load, and is not a send.
    #[test]
    fn show_in_traffic_pivot_goes_to_traffic() {
        let id = hexe_core::history::HistoryId(7);
        assert_eq!(pivot_history_id(&PivotAction::ShowInTraffic(id)), None);
        assert_eq!(
            crate::menu::pivot_equivalent(&PivotAction::ShowInTraffic(id)),
            None
        );
        let mut app = crate::testkit::App::sized(120, 40);
        app.act(Action::SelectTab(ToolId::Findings.tab()));
        app.act(Action::Pivot(Box::new(PivotAction::ShowInTraffic(id))));
        app.settle();
        assert_eq!(app.active(), ToolId::Logger, "{}", app.screen());
    }
}

/// A Logger structured-filter string for a `FilterHistory` pivot (M9b): the
/// host and method tokens the filter grammar understands, plus any free-text
/// substring (a `name=` param); session/lineage filters fall back to text.
fn pivot_filter_text(f: &hexe_core::graph::HistoryFilter) -> String {
    // QA-2222: one spelling for every "requests under" route.
    f.logger_text()
}

/// Everything the UI renders from.
#[derive(Debug)]
pub struct AppState {
    /// The project's tags as last read (TAGS).
    pub(crate) tags: tags_app::TagState,
    /// Active keybindings.
    pub keymap: Keymap,
    /// Colours, built from [`Self::theme_inputs`].
    pub theme: Theme,
    /// What the theme is built from: settings, `theme.toml`, environment
    /// and the terminal background probe.
    pub theme_inputs: ThemeInputs,
    /// Mouse settings (A5 loads them from `config.toml`).
    pub mouse: MouseConfig,
    /// Shifted-punctuation label style (`[ui] key_labels`).
    pub key_labels: KeyLabels,
    /// Whether the kitty keyboard protocol was negotiated.
    pub enhanced_keyboard: bool,
    /// The keyboard probe has answered ([`Self::keyboard_negotiated`]):
    /// a reloaded keymap is checked for kitty-only bindings again.
    pub keyboard_known: bool,
    /// Running on macOS or `TERM_PROGRAM` names a macOS terminal
    /// (Terminal.app, iTerm2; see [`macos_terminal`]): the help notes
    /// Option-as-Meta.
    pub macos_terminal: bool,
    /// The home directory, read at startup, for `~/…` paths (the help
    /// header's project directory).
    pub home_dir: Option<std::path::PathBuf>,
    /// Every tab, by slot (the built-in tools in tab-bar order first).
    pub tools: tools::tab::TabRegistry,
    /// The active tool's tab (a built-in's `ToolId::tab`).
    pub active: TabId,
    /// Open modal overlay, if any.
    pub overlay: Option<Overlay>,
    /// The Apprentice drawer's last-read snapshot (M10): server state, the
    /// tool-call activity log and the quarantined notes. Refreshed from the
    /// engine on an `EngineNotice::Apprentice` and when the drawer opens, so
    /// rendering stays a pure read (rule 4).
    pub apprentice_snapshot: crate::engine::apprentice::ApprenticeSnapshot,
    /// The Apprentice **Tier-3** autonomous-run snapshot (AT9): the run state,
    /// goals, plan/intents, activity, facts, coverage and parked approvals.
    /// Refreshed beside [`Self::apprentice_snapshot`] on the coalescing
    /// `EngineNotice::Apprentice(Changed)`, so the Tier-3 views stay a pure
    /// read (rule 4).
    pub tier3_snapshot: crate::engine::apprentice::Tier3Snapshot,
    /// The Apprentice window's UI-local state (AP2): the parked window, the
    /// window under a stacked overlay, the import in flight, the Transmuter
    /// chains, the last halt.
    pub apprentice: crate::apprentice::Extras,
    /// The entity-graph pivots for the node the open context menu stands on
    /// (M9b): requested off the UI thread when the menu opens, folded into its
    /// first section when the reply arrives. Cleared when the menu closes.
    pivot: Option<PivotState>,
    /// Status-bar toast, if one is showing.
    pub toast: Option<Toast>,
    /// Work in progress named on the status line's left, muted, until the
    /// work ends (UX-02-03 #3: progress is an indicator, not a toast).
    pub progress: Option<String>,
    /// UX-03-01 #3: a start-up note (`Temporary · …`) on the status line's
    /// left, muted, until the instant given; it takes no hint cells.
    pub start_note: Option<(String, Instant)>,
    /// Toasts shown so far (tests count them: one toast per event).
    #[cfg(test)]
    pub toasts_shown: usize,
    /// Rows a context or quick menu ran, in order (QA-2170: tests click
    /// every menu's rows and check the row's own action ran).
    #[cfg(test)]
    pub menu_runs: Vec<Action>,
    /// Every action [`Self::apply`] received, in order (UX-03-01 tests:
    /// the action sink).
    #[cfg(test)]
    pub applied: Vec<Action>,
    /// Proxy listener, intercept and history state.
    pub proxy: ProxyStatus,
    /// Whether HEXE's own browser can be offered (playtest B4): what the
    /// engine's look for a browser binary said, `Unknown` before it.
    pub browser_offer: crate::onboarding::BrowserOffer,
    /// Hexglass's menu data last sent to the engine (BX3).
    pub glass: glass_app::GlassState,
    /// The proxy's port is held by other software (playtest C1): what the
    /// engine said, and whether the dialog was shown for it. Cleared once
    /// the proxy runs.
    pub(crate) port_blocked: Option<port_prompt_app::PortBlocked>,
    /// The `[proxy] listen` write the dialog asked for, until answered.
    port_write: Option<(RequestId, std::net::SocketAddr)>,
    /// Oracle health (K4); [`OastHealth::Off`] hides the indicator.
    pub oast: OastHealth,
    /// Oracle hits that arrived while another tool was active (the
    /// indicator's count; cleared when Oracle is shown).
    pub oast_unseen: u64,
    /// Post-receive hook flags (P0.3) that arrived while the Extensions
    /// activity log was not shown (the `flags N` chip; cleared when it is).
    pub hook_flags_unseen: u64,
    /// Plugins with refused views and how many (TV3), as last announced:
    /// the `N views refused` toast is said once per change.
    plugin_refused: Vec<(String, usize)>,
    /// The plugin the user just disabled or unloaded from its own tab,
    /// with the word for it: what the toast says when the tab closes.
    plugin_closing: Option<(String, &'static str)>,
    /// A key a plugin suggested lost to one of hexe's or the user's
    /// (TV4): the live tip about it is offered once it can show.
    pub(crate) plugin_key_lost: bool,
    /// The plugin commands the engine announced and the run in flight
    /// per plugin (PC3).
    pub(crate) plugin_cmds: plugin_commands::CommandsState,
    /// Hook flags that never reached the UI (queues full; QA-2446): the
    /// engine's running total, shown as `N flags not shown`.
    pub hook_flags_dropped: u64,
    /// Coalesces the Oracle hit toasts (`oracle.md` §11).
    pub oast_toasts: HitToasts,
    /// Hits before the first poll of this run reported (`N hits while
    /// away`); `None` once it did.
    pub oast_away: Option<u64>,
    /// Dialogs asked for while another overlay was open, opened in turn.
    pub deferred: Vec<Dialog>,
    /// The engine, once startup completed (`None` before, and in tests that
    /// run without one).
    pub engine: Option<EngineHandle>,
    /// The shared plugin registry (I2), set on attach: the context-menu
    /// build collects plugin-contributed items through it.
    pub plugin_registry: Option<hexe_core::plugin::PluginRegistry>,
    /// Intercept state the user chose before the engine attached; applied
    /// on attach, and shown meanwhile even if a notice says otherwise.
    pub intercept_wish: Option<bool>,
    /// Config directory for display (`{config.dir}` in empty states).
    pub config_dir: String,
    /// Whether the terminal window has focus (per focus reporting).
    #[allow(dead_code)] // read by the theme system (A6) to dim when unfocused
    pub focused: bool,
    /// The clipboard (E2): OSC 52, native and hexe's own copy.
    pub clipboard: Clipboard,
    /// `[editors]`: which external editor `Ctrl+E` opens (C4).
    pub editors: EditorsConfig,
    /// Service actions and wordlists of the current config (S3), handed
    /// to the engine on attach and on every reload.
    pub action_setup: engine::actions::ActionSetup,
    /// The built-in model's `[apprentice]` keys (AP6), handed to the engine
    /// on attach and on every reload (applied at the next prompt).
    pub driver_setup: engine::apprentice::DriverConfig,
    /// `EDITOR` as read at startup (the `$EDITOR` fallback).
    pub env_editor: Option<String>,
    /// An external editor round trip the event loop has yet to run.
    pub external: Option<Launch>,
    /// `Redraw the screen` was asked for (CQ-9): the event loop clears the
    /// terminal and repaints every cell before the next frame.
    pub full_redraw: bool,
    /// A fixed "now" for input timing (dialog grace); `None` reads the
    /// clock. The test driver keeps it at its fake clock.
    pub clock: Option<Instant>,
    /// UX-03-01: the status line's buttons in the last frame, keyed
    /// `(rect, action)` ([`StatusKey`]). A press on one that took the cells
    /// of another key the user could aim at, younger than
    /// [`STATUS_SETTLE`], does nothing ([`Self::status_unsettled`]).
    status_keys: Vec<StatusKey>,
    /// Set while an action chosen in the palette runs (an insert from the
    /// palette explains itself instead of copying, `oracle.md` §8).
    from_palette: bool,
    /// `[render]`, validated (R2), already layered with the open project's
    /// override (R10).
    pub render: RenderOptions,
    /// The open project's `[render]` override table (`[settings.render]` in
    /// the manifest), layered over the global `[render]` (R10). Empty for no
    /// project or no override.
    pub project_render: toml::Table,
    /// What the open project sets for plugins (PC2, D11:
    /// `[settings.plugins.<key>]` in the manifest), handed to the engine
    /// with the config's own plugin tables. Empty for no project.
    pub project_plugins: Vec<(String, toml::Table)>,
    /// The terminal's graphics for the Render view (R2), from the probe.
    pub graphics: Graphics,
    /// The probe's graphics replies (`None`: not asked or not over), kept
    /// so a changed `[render] graphics` re-detects without asking again.
    pub graphics_replies: Option<GraphicsReplies>,
    /// The terminal's size in cells when the window-pixels reply in
    /// [`Self::graphics_replies`] came (what it is divided by).
    pub window_cells: Option<(u16, u16)>,
    /// One cell by the tty's own pixels (`TIOCGWINSZ`), read at startup
    /// and after each resize; `None` when the tty reports no pixels.
    pub tty_cell: Option<(u16, u16)>,
    /// A resize happened: the event loop measures the cell again
    /// ([`Self::take_remeasure`]).
    pub remeasure: bool,
    /// The size queries sent after a resize are not answered yet: the
    /// cell may have changed (a font zoom). iTerm2 pictures are then
    /// written to fill their cells exactly (run 4, R4-6).
    pub cell_pending: bool,
    /// The measured cell changed while pictures may be on screen: the
    /// event loop clears the terminal and draws everything again before
    /// the next frame ([`Self::take_clear_screen`]; renderer audit run 5,
    /// R5-2).
    pub clear_screen: bool,
    /// The `[render] cell_px` value the mismatch toast was shown for
    /// (once per value and session).
    pub cell_mismatch_noted: Option<(u16, u16)>,
    /// The "tmux passthrough is off" note was shown (once per session).
    pub tmux_passthrough_noted: bool,
    /// Encoded pictures for the Render view (R3).
    pub images: render_view::image::ImageStore,
    /// What the terminal shows besides ratatui's cells (builtin pixel
    /// protocols, R3); written after each frame by [`draw_frame`].
    pub image_layer: std::sync::Mutex<render_view::image::layer::ImageLayer>,
    /// `render.image_backend` picked from the palette for this session.
    pub image_session: Option<render_view::image::ImageBackend>,
    /// `render.image_protocol` picked from the palette for this session.
    pub protocol_session: Option<crate::config::render::GraphicsChoice>,
    /// The `Scaling the picture…` spinner (R3).
    pub scaling: render_view::image::ScalingClock,
    /// The last frame showed a picture (R3: session toasts are left out
    /// over pictures, as they would hold the pixels back).
    pub picture_shown: bool,
    /// `config.toml`, where "Save as default" writes (`None` in tests).
    pub config_file: Option<std::path::PathBuf>,
    /// Set when the loop should exit.
    pub should_quit: bool,
    /// The terminal's size: from the last frame, or a resize since. A
    /// review dialog is confirmable only while it fits (QA-154).
    pub screen: Option<ratatui::layout::Rect>,
    /// Eye candy (`[ui] eyecandy`): the effects drawn over each frame.
    pub eyecandy: crate::eyecandy::EyeCandy,
    /// The lens shell's stats bar: its samples and its timer.
    pub stats: crate::shell::stats_bar::StatsBar,
    /// This session's errors and warnings (the Messages panel).
    pub messages: crate::messages::Messages,
    /// The waiting line and where the project was left.
    pub waiting: crate::shell::waiting::WaitingState,
    /// Where the bars' entries sit (`[ui.bars]`, F13).
    pub bars: crate::shell::bars::BarLayout,
    /// Where the last frame drew the stats bar's `findings N` (the
    /// findings menu opens under it).
    findings_anchor: Option<ratatui::layout::Rect>,
    /// Set when state changed since the last frame.
    pub dirty: bool,
    /// Set while every change since the last frame came from wheel or
    /// pointer-motion events, which never move hit regions (see
    /// [`process_event`]).
    pub wheel_only_dirty: bool,
    /// Where the pointer is and the control it highlights (E5); `None`
    /// before any motion, after focus loss and with `[mouse] hover` off.
    pub pointer: Option<PointerAt>,
    /// A dialog swallowed a mouse press in its input grace: the click
    /// tracker drops that press, so its release fires nothing (QA-37).
    /// Read and cleared by [`process_event`] right after the action.
    pub drop_press: bool,
    /// The left mouse button is held down (the click tracker's word after
    /// each event): live views hold their updates (EG5, P6 rule 4).
    pub mouse_held: bool,
    /// Intercepted messages counted into the showing "intercepted" toast,
    /// so a burst updates it in place (see `intercepted_toast`).
    intercept_burst: Option<InterceptBurst>,
    /// The showing toast is a background one (L2 UX 5).
    toast_background: bool,
    /// The showing toast is a safety warning (live image fetching, …)
    /// that no warning or note replaces until the user acts or it
    /// expires; they are logged and counted on it instead (QA-2978).
    safety_toast: bool,
    /// A background toast waiting for the showing one (L2 UX 5).
    pending_toast: Option<FitToast>,
    /// The open project (V0): name for the tab bar, lists for the picker.
    pub project: ProjectInfo,
    /// A picked project being checked by the engine (request id, label).
    project_check: Option<PendingCheck>,
    /// A checked project waiting for the switch confirmation.
    switch_pending: Option<SwitchPending>,
    /// The project to restart into once the loop exits.
    pub switch_to: Option<PathBuf>,
    /// [`Self::switch_to`] is Save project as…: the temporary project
    /// moves there under this name first.
    pub save_as: Option<String>,
    /// This run is the example project (Q7).
    pub example: Option<example_app::ExampleState>,
    /// Enter or leave the example project once the loop exits (Q7).
    pub example_exit: Option<example_app::ExampleExit>,
    /// The open project's folder is known to be gone (CQ-1): nothing may
    /// claim the project is saved.
    pub project_gone: bool,
    /// `[scope] manual_enforcement` in effect (SCOPE-MAN): the config's,
    /// or off at once after the dialog's `Turn enforcement off`. The
    /// engine keeps a copy the tools read.
    pub manual_enforcement: bool,
    /// The quick scan waiting on its `<host> is out of scope` question.
    pub scope_scan: Option<Box<scope_gate_app::PendingScan>>,
    /// The intrusive quick scan waiting on its `Run <check> (changes
    /// server state)?` question (SC4 §5.3).
    pub intrusive_scan: Option<Box<crate::engine::ScanRequest>>,
    /// The `[scope] manual_enforcement = false` write in flight.
    pub scope_write: Option<crate::engine::RequestId>,
    /// Playtest E3: the `[ui] traffic_layout` write in flight.
    pub(crate) traffic_layout_write: Option<crate::engine::RequestId>,
    /// The `[proxy] intercept_update_content_length` write in flight
    /// (user request 2026-12-15).
    pub(crate) intercept_length_write: Option<crate::engine::RequestId>,
    /// Playtest E3: the `[ui] recast_layout` write in flight.
    pub(crate) recast_layout_write: Option<crate::engine::RequestId>,
    /// The `[editor] mode` write in flight (vim mode's switch).
    pub(crate) editor_mode_write: Option<crate::engine::RequestId>,
    /// `[editor] mode` as last read: true for vim.
    pub(crate) editor_mode_set: Option<bool>,
    /// The `[transmutations] favourites` write in flight.
    pub(crate) favourites_write: Option<crate::engine::RequestId>,
    /// The config in effect (J5: a reload with the same texts is a no-op,
    /// so Settings' explicit reload and the watcher's never apply twice).
    pub config: Option<Arc<Config>>,
    /// Config files that did not load and run on their built-in defaults
    /// (playtest #6): a reload that still has only these broken applies.
    pub config_broken: Vec<PathBuf>,
    /// `[mouse]` may have changed outside a watcher event (a reload Settings
    /// asked for): the loop updates the click tracker and pointer motion.
    pub mouse_changed: bool,
    /// `[wordlists]` writes the Target tool asked for (L3), by request,
    /// with the name for the toast.
    wordlist_saves: Vec<(RequestId, String)>,
    /// M9b: history-record loads a pivot asked for (Send to Recast/Ritual/
    /// Scry, Open request), by request, with the pivot to complete when
    /// the record arrives.
    pending_pivots: Vec<(RequestId, hexe_core::graph::PivotAction)>,
    /// `[startup] walkthrough_seen` (J3): the authorized-use statement
    /// was acknowledged (in the config, or this session).
    pub walkthrough_seen: bool,
    /// The acknowledgement still to be written (`None`: nothing to write);
    /// held while the engine starts.
    walkthrough_write: Option<WalkWrite>,
    /// The terminal environment and `[ui] terminal`/`multiplexer` (Q9).
    pub terminal: crate::terminal::profile::TerminalState,
    /// `[startup] terminal_seen` (Q9): the "Your terminal" step was
    /// answered (in the config, or this session).
    pub terminal_seen: bool,
    /// The step's answer still to be written (`None`: nothing to write).
    terminal_write: Option<terminal_app::TermWrite>,
    /// "Your colours"' write waiting for the engine or in flight.
    colours_write: Option<colours_app::ColWrite>,
    /// The colours `[ Use this ]` chose, kept over config reloads until
    /// their write is saved (so an older reload does not flash them back).
    colours_hold: Option<(ThemeChoice, crate::theme::accent::AccentChoice)>,
    /// `[startup] setup_seen` (FIRSTRUN): "Your setup" was answered or
    /// closed (in the config, or this session).
    pub setup_seen: bool,
    /// Tests of the first-start forms of "Your terminal" and "Your
    /// colours": the chain as it was before "Your setup" stood in for
    /// them (statement, terminal, colours, question).
    #[cfg(test)]
    pub chain_before_setup: bool,
    /// "Your setup"'s write waiting for the engine or in flight.
    setup_write: Option<setup_app::SetupWrite>,
    /// "Your setup", parked under "Your terminal" or "Your colours" it
    /// opened; it comes back when they close.
    setup_parked: Option<Box<crate::setup::SetupCard>>,
    /// What the user chose for the scanner on the card this session: it
    /// holds over reloads until `config.toml` says something new about
    /// those keys (a failed save must not turn active checks back on).
    setup_choice: Option<setup_app::SetupChoice>,
    /// `config.toml` did not load at some point of this session: active
    /// checks stay off until the user or the file says otherwise.
    active_held_off: bool,
    /// The statement was acknowledged at this first start and
    /// `walkthrough_seen` is not written yet: it is saved with the setup
    /// card's answer, so a first start cut short on the card starts over.
    walkthrough_unsaved: bool,
    /// The card's closing toast, held while a dialog covers the status
    /// line (FIRSTRUN).
    setup_toast_later: Option<(String, ToastLevel)>,
    /// The probe-disagreement note was shown this session (§6.2 rule 3).
    terminal_disagreement_noted: bool,
    /// The unconfirmed-iTerm2-pictures note was shown this session (QA-1702).
    terminal_pictures_noted: bool,
    /// Insertion-reveal mode (M6): `Some` while a request pane shows its
    /// discovered insertion points. Attached to a tool/pane; the host editor
    /// carries the candidate overlays and the app records the point hit
    /// regions and the legend.
    pub insertion: Option<crate::tools::insertion::InsertionView>,
    /// The check Quick Cast ran last (P0.1): its row leads the menu's
    /// `Checks for <context>` group next time.
    pub(crate) last_cast: Option<String>,
    /// The pipe-to-shell run in hand (P0.4): what is piped, the command
    /// while it runs, and its output while the result dialog is open.
    pub(crate) pipe: Option<verbs_app::PipeJob>,
    /// E7: the save the open path prompt is for.
    pub(crate) save: Option<save_file::SaveJob>,
    /// The `Transmute with recipe…` run in hand (TX-T9).
    pub(crate) recipe_sel: Option<recipe_app::RecipeSel>,
    /// Insertion quick scans waiting for their armed recipe's library
    /// read (TX-T9), each by its request id: a second scan fired before
    /// the first's read lands waits too (TX-REV #4).
    pub(crate) armed_fire: Vec<recipe_app::ArmedFire>,
    /// SC5 §2.5: the last scan parameters that ran, per check id (this
    /// session; a `secret` value is never kept).
    pub(crate) scan_params_memory:
        std::collections::BTreeMap<String, hexe_core::scanner::CheckParams>,
    /// The saved recipes as last read, for the recipe pickers (TX-T9).
    pub(crate) shelf: recipe_app::Shelf,
    /// The command line piped to last, offered again in the next prompt.
    pub(crate) last_pipe: Option<String>,
    /// The selected text waiting for its variable name (P0.2).
    pub(crate) var_value: Option<String>,
    /// A cast left a `{{name}}` as typed and the one-time notice of this
    /// session said so (QA-2431).
    pub(crate) vars_withheld_said: bool,
    /// `[ Reload ]` in the Variables view: the reload count when it was
    /// asked, so the view re-opens on that reload's notice (P0.2 UX).
    pub(crate) vars_reopen: Option<u64>,
    /// `Reload hooks` in the Hooks menu: the reload count when it was
    /// asked, so the menu re-opens on that reload's notice (P0.3).
    pub(crate) hooks_reopen: Option<u64>,
    /// The project proxy rules question waits for the engine or for an
    /// open dialog to close (MR review, [`Self::rules_consent_ask`]).
    pub(crate) rules_consent_pending: bool,
    /// The pointer cell a revealed insertion point was last made hot from, so
    /// a hover that has not physically moved cannot override Tab selection
    /// (UX 9). Set when the mode opens and on each hover-to-hot.
    insertion_hover: Option<(u16, u16)>,
    /// Quick Cast (QC1): the request, selection and target captured when the
    /// Quick Cast menu opened, so the chosen cast fires at them even if focus
    /// moved meanwhile. Taken when a row runs.
    quick_cast: Option<crate::tools::QuickCastSource>,
    /// QC2: the Cast a form saves before running it.
    cast_pending: Option<PendingCast>,
    /// QC2: the wordlist path New Cast from file… used last this session.
    cast_last_path: Option<String>,
    /// QC4: the Quick Cast "Ask Apprentice…" waiting for its Cast card.
    cast_ask: Option<quick_cast_ask::CastAsk>,
    /// QC4: what each recent ask was about, by the task thread that asked
    /// (newest last, at most [`crate::apprentice::CAST_SOURCES`]): its
    /// Cast card opens the configurator on this request and selection.
    cast_sources: Vec<(String, crate::tools::QuickCastSource)>,
    /// The Scry comparison overlay, while open (an app-level modal over the
    /// active tool, like insertion mode; not an [`Overlay`]: it holds
    /// editors). Dialogs, the palette and help still open on top of it.
    pub scry: Option<Box<crate::scry::ScryOverlay>>,
    /// Scry's anchor A: a copy of the item marked with `scry.anchor`. It
    /// survives navigation, tab switches and closes until cleared.
    pub scry_anchor: Option<crate::scry::ScryItem>,
    /// `A kept · …` was said once this session (closing a Scry opened from
    /// anchor A).
    scry_kept_told: bool,
    /// Tests without an engine: Scry's history loads get these request ids
    /// (counting up) instead of failing for want of an engine.
    #[cfg(test)]
    pub(crate) scry_fake_loads: Option<RequestId>,
    /// The active tool's pane-layout area from the last frame (resizable split
    /// panes): a gutter drag or a resize key turns a cell delta into a
    /// percentage along the right axis. `None` until the first frame.
    resize_area: Option<ratatui::layout::Rect>,
    /// The lens context line's chip, view-switcher and crumb cells from the
    /// last frame (U2, U3): the lens, view and crumb menus open under them.
    context_anchors: [Option<ratatui::layout::Rect>; crate::shell::context_line::ANCHOR_SLOTS],
    /// Where the last frame drew a plugin tab's `[ ⋯ ]` button (its
    /// actions menu opens under it, QA-2562).
    plugin_actions_anchor: Option<ratatui::layout::Rect>,
    /// An in-progress split pane resize drag: the gutter's fixed press
    /// origin, its boundary, and the ratio at the drag's start, so every drag
    /// event resizes from the origin (no frame-to-frame drift).
    gutter_drag: Option<GutterDrag>,
    /// The last frame's scroll bars and the one being dragged (A3).
    pub(crate) scroll_bars: scroll_bar::ScrollBars,
    /// Jump mode, while its labels are up or a button is held.
    pub jump: Option<crate::jump::Jump>,
    /// The Mark rows or Resize panes mode, while one is on (Q1).
    pub mode: Option<crate::shell::quick_menu::ShellMode>,
    /// The active tool's split gutters from the last frame (boundary, cell
    /// rect): what Resize panes can move.
    pub gutters: Vec<(usize, ratatui::layout::Rect)>,
    /// Where the last frame drew the topmost overlay box (a tool's modal
    /// dialog or Magic list): the wheel reaches it only from inside
    /// (TX-REV #5).
    overlay_rect: Option<ratatui::layout::Rect>,
    /// The lens shell's rail (U5): hidden, focused, bench scroll, where it
    /// was drawn.
    pub rail: crate::shell::rail::RailState,
    /// The accessibility export (ST4, `[a11y]`): off unless enabled and
    /// built with the `a11y` feature.
    pub a11y: crate::a11y::Export,
    /// The live tree watch (`[ui] tree_watch`, [`crate::watch`]): off
    /// unless enabled.
    pub watch: crate::watch::Watch,
    /// The tutorial (Q6): the runner, its mode, progress and the dead-key
    /// counter.
    pub tutorial: tutorial_app::TutorialState,
    /// ST0: the removed classic shell's notice was given this run.
    classic_noticed: bool,
}

/// An in-progress mouse resize of a split pane boundary (see
/// [`AppState::gutter_drag`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct GutterDrag {
    /// The press cell the drag started from (stable through the drag).
    origin: (u16, u16),
    /// Which boundary is being moved.
    boundary: usize,
    /// The effective ratio when the drag began; each event resizes from this.
    base: Vec<u16>,
}

/// Where the walkthrough's "seen" write stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WalkWrite {
    /// Waiting for the engine (and its write queue).
    Pending,
    /// Queued as this request.
    Sent(RequestId),
}

/// How [`run`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunExit {
    /// The user quit (or a signal arrived).
    Quit,
    /// The user switched projects: restart hexe in this directory.
    SwitchProject(PathBuf),
    /// Save project as…: move the temporary project to `dir`, name it
    /// `name`, and restart hexe in it.
    SaveAs {
        /// Where it goes (checked free just before the exit).
        dir: PathBuf,
        /// Its new name.
        name: String,
    },
    /// Restart into a fresh example project (Q7); the open project is
    /// kept (even a temporary one) and is the way back.
    EnterExample {
        /// Start the tutorial there.
        tutorial: bool,
    },
    /// Discard the example project and restart into the way back (Q7).
    LeaveExample,
}

/// What a run starts with: the open project's paths and its description.
#[derive(Debug, Clone, Default)]
pub struct SessionStart {
    /// Where the engine keeps its files (`None`: no data directory).
    pub paths: Option<DataPaths>,
    /// The open project, for the UI.
    pub info: ProjectInfo,
    /// This run is the restart of an in-app project switch.
    pub switched: bool,
    /// A start-up notice to toast (e.g. an in-app project switch).
    pub notice: Option<(String, ToastLevel)>,
    /// The open project's `[render]` override (`[settings.render]` in the
    /// manifest), layered over the global `[render]` (R10). Empty otherwise.
    pub project_render: toml::Table,
    /// What the open project sets for plugins (PC2, D11). Empty otherwise.
    pub project_plugins: Vec<(String, toml::Table)>,
    /// Show the first-run walkthrough if `[startup] walkthrough_seen` is
    /// false (J3): not for `--temp` runs or without a config directory.
    pub walkthrough: bool,
    /// This run is the example project (Q7).
    pub example: Option<ExampleStart>,
    /// `--fully-controlled` ([`crate::watch::control`]).
    pub fully_controlled: bool,
    /// Where machine-local state that is no project's lives (the
    /// tutorial's progress): the data directory, so `--data-dir` moves it
    /// with the rest (QA-2563). `None`: kept in memory.
    pub state_dir: Option<PathBuf>,
    /// The startup prompt's last frame, when its sign was moving: the
    /// first frames fade out of it ([`crate::eyecandy::outro`]).
    pub outro: Option<ratatui::buffer::Buffer>,
}

/// How the example project was entered (Q7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExampleStart {
    /// The project to go back to.
    pub previous: Option<PathBuf>,
    /// Start the tutorial once the session is recorded.
    pub tutorial: bool,
    /// The full engagement, not the tutorial's twenty requests.
    pub full: bool,
}

/// The "N requests intercepted" toast being coalesced.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InterceptBurst {
    /// Requests counted.
    requests: usize,
    /// Responses counted.
    responses: usize,
    /// WebSocket messages counted.
    ws: usize,
    /// The text last shown (the toast is still this burst's while equal).
    text: String,
}

/// The app-level actions that take the active tool's message (or its
/// selection) before the tool sees them.
fn reads_message(action: &Action) -> bool {
    matches!(
        action,
        Action::ScryOverlay(_)
            | Action::QuickCast
            | Action::QuickCastRun { .. }
            | Action::QuickCastScan { .. }
            | Action::QuickCastFromFile
            | Action::QuickCastNew
            | Action::QuickCastAsk
            | Action::TransmuteWith(_)
            | Action::Insertion(crate::action::InsertionCmd::Toggle)
    )
}

/// Whether `new` differs from `old` in its `[layout]` and nothing else.
fn layout_only(old: &Config, new: &Config) -> bool {
    let same_files = old.dir == new.dir
        && old.sources.keymap == new.sources.keymap
        && old.sources.theme == new.sources.theme;
    let mut settings = old.settings.clone();
    settings.layout = new.settings.layout.clone();
    same_files && old.settings.layout != new.settings.layout && settings == new.settings
}

impl AppState {
    /// Fresh state using `keymap`, with the Proxy tool active.
    ///
    /// A bare state has read no `[ui]` yet: it draws as `Theme::default()`
    /// does (the lens shell), as do its bare theme inputs, so a theme
    /// rebuild keeps it. [`Self::from_config`] applies `[ui] shell`, which
    /// is lens by default since U7.
    pub fn new(keymap: Keymap) -> Self {
        Self {
            keymap,
            theme: Theme::default(),
            theme_inputs: ThemeInputs::default(),
            mouse: MouseConfig::default(),
            key_labels: KeyLabels::default(),
            enhanced_keyboard: false,
            keyboard_known: false,
            macos_terminal: false,
            home_dir: None,
            tools: tools::all_tools(),
            active: START_TOOL.tab(),
            overlay: None,
            tags: tags_app::TagState::default(),
            apprentice_snapshot: crate::engine::apprentice::ApprenticeSnapshot::default(),
            tier3_snapshot: crate::engine::apprentice::Tier3Snapshot::default(),
            apprentice: crate::apprentice::Extras::default(),
            pivot: None,
            toast: None,
            progress: None,
            start_note: None,
            #[cfg(test)]
            toasts_shown: 0,
            #[cfg(test)]
            menu_runs: Vec::new(),
            #[cfg(test)]
            applied: Vec::new(),
            proxy: ProxyStatus::default(),
            browser_offer: crate::onboarding::BrowserOffer::Unknown,
            glass: glass_app::GlassState::default(),
            port_blocked: None,
            port_write: None,
            oast: OastHealth::Off,
            oast_unseen: 0,
            hook_flags_unseen: 0,
            plugin_refused: Vec::new(),
            plugin_closing: None,
            plugin_key_lost: false,
            plugin_cmds: plugin_commands::CommandsState::default(),
            hook_flags_dropped: 0,
            oast_toasts: HitToasts::default(),
            oast_away: Some(0),
            deferred: Vec::new(),
            engine: None,
            plugin_registry: None,
            intercept_wish: None,
            config_dir: NO_CONFIG_DIR.to_owned(),
            focused: true,
            clipboard: Clipboard::default(),
            editors: EditorsConfig::default(),
            action_setup: engine::actions::ActionSetup::default(),
            driver_setup: engine::apprentice::DriverConfig::default(),
            env_editor: None,
            external: None,
            full_redraw: false,
            clock: None,
            status_keys: Vec::new(),
            from_palette: false,
            render: RenderOptions::default(),
            project_render: toml::Table::new(),
            project_plugins: Vec::new(),
            graphics: Graphics::default(),
            graphics_replies: None,
            window_cells: None,
            tty_cell: None,
            remeasure: false,
            cell_pending: false,
            clear_screen: false,
            cell_mismatch_noted: None,
            tmux_passthrough_noted: false,
            images: render_view::image::ImageStore::default(),
            image_layer: std::sync::Mutex::default(),
            image_session: None,
            protocol_session: None,
            scaling: render_view::image::ScalingClock::default(),
            picture_shown: false,
            config_file: None,
            should_quit: false,
            screen: None,
            eyecandy: crate::eyecandy::EyeCandy::default(),
            stats: crate::shell::stats_bar::StatsBar::default(),
            messages: crate::messages::Messages::default(),
            waiting: crate::shell::waiting::WaitingState::default(),
            bars: crate::shell::bars::BarLayout::default(),
            findings_anchor: None,
            dirty: true,
            wheel_only_dirty: false,
            pointer: None,
            drop_press: false,
            mouse_held: false,
            intercept_burst: None,
            toast_background: false,
            safety_toast: false,
            pending_toast: None,
            project: ProjectInfo::default(),
            project_check: None,
            switch_pending: None,
            switch_to: None,
            save_as: None,
            example: None,
            example_exit: None,
            project_gone: false,
            manual_enforcement: true,
            scope_scan: None,
            intrusive_scan: None,
            scope_write: None,
            traffic_layout_write: None,
            intercept_length_write: None,
            recast_layout_write: None,
            editor_mode_write: None,
            editor_mode_set: None,
            favourites_write: None,
            config: None,
            config_broken: Vec::new(),
            mouse_changed: false,
            wordlist_saves: Vec::new(),
            pending_pivots: Vec::new(),
            walkthrough_seen: false,
            walkthrough_write: None,
            terminal: crate::terminal::profile::TerminalState::default(),
            terminal_seen: false,
            terminal_write: None,
            colours_write: None,
            setup_seen: false,
            #[cfg(test)]
            chain_before_setup: false,
            setup_write: None,
            setup_parked: None,
            setup_choice: None,
            active_held_off: false,
            walkthrough_unsaved: false,
            setup_toast_later: None,
            colours_hold: None,
            terminal_disagreement_noted: false,
            terminal_pictures_noted: false,
            insertion: None,
            last_cast: None,
            pipe: None,
            recipe_sel: None,
            armed_fire: Vec::new(),
            scan_params_memory: std::collections::BTreeMap::new(),
            shelf: recipe_app::Shelf::default(),
            last_pipe: None,
            save: None,
            var_value: None,
            vars_withheld_said: false,
            vars_reopen: None,
            hooks_reopen: None,
            rules_consent_pending: false,
            insertion_hover: None,
            quick_cast: None,
            cast_pending: None,
            cast_last_path: None,
            cast_ask: None,
            cast_sources: Vec::new(),
            scry: None,
            scry_anchor: None,
            scry_kept_told: false,
            #[cfg(test)]
            scry_fake_loads: None,
            resize_area: None,
            context_anchors: [None; crate::shell::context_line::ANCHOR_SLOTS],
            plugin_actions_anchor: None,
            gutter_drag: None,
            scroll_bars: scroll_bar::ScrollBars::default(),
            jump: None,
            mode: None,
            a11y: crate::a11y::Export::default(),
            watch: crate::watch::Watch::default(),
            gutters: Vec::new(),
            overlay_rect: None,
            rail: crate::shell::rail::RailState::default(),
            tutorial: tutorial_app::TutorialState::default(),
            classic_noticed: false,
        }
    }

    /// State built from a loaded config; its warnings become a toast.
    pub fn from_config(config: &Config) -> Self {
        let mut state = Self::new(config.keymap.clone());
        state.proxy = ProxyStatus::new(
            config.settings.proxy.listen.to_string(),
            config.settings.proxy.intercept_on_start,
        );
        let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
        state.config_dir = display_dir(&config.dir, home.as_deref());
        state.config_file = Some(config.dir.join(crate::config::CONFIG_FILE));
        state.home_dir = home;
        state.env_editor = std::env::var("EDITOR").ok();
        state.theme_inputs.env = TermEnv::from_env();
        state.terminal.env = crate::terminal::profile::Snapshot::from_env();
        state.terminal.caps = crate::terminal::profile::InputCaps::new(
            false,
            std::env::var_os(crate::launch::LAUNCHED_ENV).as_deref(),
        );
        state.macos_terminal = macos_terminal(
            std::env::var("TERM_PROGRAM").ok().as_deref(),
            cfg!(target_os = "macos"),
        );
        if oast_options(&config.settings.oracle).is_some() {
            state.oast = OastHealth::Starting;
        }
        state.clipboard = Clipboard::new(config.settings.clipboard, clipboard::Env::detect());
        let setup = oracle::Setup::from_config(&config.settings.oracle);
        let warning = setup.warning();
        if let Some(slot) = state.tools.get_mut(ToolId::Oast.index()) {
            *slot = Box::new(tools::signals::Signals::with_setup(setup));
        }
        let _ = state.apply_config(config);
        state.share_config(Arc::new(config.clone()));
        // K7: insecure Oracle settings, for as long as they hold.
        if let Some((toast, log)) = warning {
            for line in log {
                tracing::warn!(target: "hexe::oast", "{line}");
            }
            state.toast(toast, ToastLevel::Warn);
        }
        state
    }

    /// Applies a (re)loaded config: keymap, mouse and label settings, plus a
    /// toast for its warnings (config first, then theme contrast); true if
    /// it showed one. The click tracker's interval is updated by the caller
    /// (see [`hit::click_config`]).
    pub fn apply_config(&mut self, config: &Config) -> bool {
        self.apply_config_with(config, false)
    }

    /// Records `config` as the one in effect and hands it to the tools
    /// (Settings shows it, J5).
    fn share_config(&mut self, config: Arc<Config>) {
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::at(self.engine.clone(), self.now());
            if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                tool.config_applied(&config, &mut cx);
            }
            self.run_requests(cx.take_requests(), 0);
        }
        self.apply_layouts(&config);
        self.sync_manual_enforcement(config.settings.scope.manual_enforcement);
        // FIRSTRUN: active and intrusive checks as they are in effect.
        let (active, intrusive) = self.scan_classes_after_load(&config);
        // `[browser]` (Q10): the next launch reads it; a running browser's
        // block_out_of_scope changes at once.
        if let Some(e) = &self.engine {
            // `[proxy] intercept_update_content_length` applies at once.
            e.intercept()
                .set_update_content_length(config.settings.proxy.intercept_update_content_length);
            e.browser_configure(config.settings.browser.to_core());
            e.upstream_configure(config.upstream_after(&e.upstream().config()));
            // Playtest B4: `[browser] binary` may have changed what is found.
            // Not under test: the answer depends on the machine, and the
            // offers are drawn from it.
            #[cfg(not(test))]
            e.browser_probe();
            // `[transmutations]` (TX-T10): the operator's plugin opt-in.
            e.ops().set_plugins_outside_workbench(
                config.settings.transmutations.plugin_ops_outside_workbench,
            );
            // `[transmutations] process_steps`, `[transmutations.python]`
            // (PT-L3.3, PT-L2.2).
            e.set_process_steps(
                config.settings.transmutations.process_steps,
                &config.settings.transmutations.python.interpreter,
            );
            // `[scanner] passive` / `trusted_origins` (SC2): a reload applies
            // at once (the start applied them before the observer chain).
            e.configure_passive(
                config.settings.scanner.passive,
                config.settings.scanner.trusted_origins.clone(),
            );
            // `[scanner] active_checks` / `intrusive_checks` (FIRSTRUN):
            // the engine's one gate, applied at once.
            // What the file says is not all of it: an unanswered first
            // start, a config that did not load and a card answer that
            // could not be saved keep active checks off (or as chosen).
            e.configure_scan_classes(active, intrusive);
        }
        self.config = Some(config);
        self.setup_rebase();
        self.share_plugin_tables();
    }

    /// Hands the plugin tables of the config in effect (`[plugins.<key>]`)
    /// and of the open project to the engine (PC2): the registry checks
    /// them against each loaded plugin's fields, off the UI thread.
    fn share_plugin_tables(&self) {
        let (Some(e), Some(c)) = (&self.engine, &self.config) else {
            return;
        };
        let user = c
            .settings
            .plugins
            .tables
            .iter()
            .map(|(k, t)| (k.clone(), t.clone()))
            .collect();
        e.plugin_settings()
            .set_tables(user, self.project_plugins.clone());
    }

    /// Applies each tool's saved layouts (resizable split panes; PL2 per
    /// view, `docs/ux/panels.md` 11.1) to **every** view of the tool, not
    /// only the one shown: a view's own `[layout.<tool>.<view>]` (`tree` for
    /// a tree-backed view, else its pair), else for the default view the old
    /// `[layout.<tool>]` pair. A table from a newer hexe, an unknown pane or
    /// a bad tree is ignored whole (logged; the default stays), never a
    /// panic. At startup also the rail's hidden flag (`[layout.shell]`).
    fn apply_layouts(&mut self, config: &Config) {
        let layouts = &config.settings.layout;
        for i in 0..self.tools.len() {
            if let Some(id) = TabId::from_slot(i) {
                self.apply_tab_layout(id, layouts);
            }
        }
        // The rail's hidden flag and width are the user's at startup only: a
        // reload racing a change's own write must not flip it back.
        if self.config.is_none() {
            if let Some(hidden) = layouts.rail_hidden() {
                self.rail.hidden = hidden;
            }
            self.rail.width = layouts.rail_width();
        }
    }

    /// Applies tab `tab`'s saved layouts from `layouts`: the table its
    /// descriptor names, `[layout.<key>]`, and no other. A built-in tab's
    /// key is its tool's config id; a plugin tab's is its own
    /// `plugin-<plugin>-<view>` (TV5), so a plugin tab never reads a
    /// built-in's table and its layout is restored when the tab registers,
    /// at startup or on a later load.
    pub(crate) fn apply_tab_layout(
        &mut self,
        tab: TabId,
        layouts: &crate::config::settings::LayoutConfig,
    ) {
        // The tab's `[layout.<key>]` table, named by its descriptor.
        let Some(key) = self.tools.desc(tab).map(|d| d.layout_key.clone()) else {
            return;
        };
        let id: &str = &key;
        let Some(tool) = self.tools.view_mut(tab) else {
            return;
        };
        let entry = layouts.get(id);
        if let Some(text) = entry
            .filter(|e| !e.too_new())
            .and_then(|e| e.columns.as_ref())
        {
            tool.resizable_mut().apply_columns(text);
        }
        for (v, view) in tool.resizable().layout_views().iter().enumerate() {
            if let Some(own) = layouts.view(id, view) {
                if own.too_new() {
                    tracing::warn!(tool = id, view, "layout from a newer hexe ignored");
                    continue;
                }
                if let Some(text) = &own.tree {
                    let result = match tool.resizable_mut().view_tree_mut(v) {
                        Some(tree) => tree.apply_grammar(text).map_err(|e| e.to_string()),
                        None => Err("this view keeps a ratio, not a tree".to_owned()),
                    };
                    if let Err(e) = result {
                        tracing::warn!(tool = id, view, error = %e, "layout ignored (using the default)");
                    }
                    continue;
                }
                if own.orientation.is_some() || own.ratio.is_some() {
                    let o = own
                        .orientation
                        .as_deref()
                        .and_then(crate::tools::Orientation::parse);
                    tool.resizable_mut()
                        .apply_view_pair(v, o, own.ratio.as_deref());
                    continue;
                }
            }
            if v != 0 {
                continue;
            }
            let Some(entry) = entry.filter(|e| !e.too_new()) else {
                continue;
            };
            let o = entry
                .orientation
                .as_deref()
                .and_then(crate::tools::Orientation::parse);
            if o.is_some() || entry.ratio.is_some() {
                tool.resizable_mut()
                    .apply_view_pair(0, o, entry.ratio.as_deref());
            }
        }
    }

    /// Applies a reloaded config unless it is the one in effect (same
    /// texts); `quiet` (a reload Settings asked for after its own write)
    /// shows no toast: Settings' save toast is the feedback. True if it
    /// applied.
    pub fn config_loaded(&mut self, config: &Arc<Config>, quiet: bool) -> bool {
        if self
            .config
            .as_ref()
            .is_some_and(|c| c.sources == config.sources && c.dir == config.dir)
        {
            return false;
        }
        // The layout HEXE wrote itself (a dragged edge, a collapsed panel)
        // is on screen already: no toast for it.
        let own_layout = self.config.as_ref().is_some_and(|c| layout_only(c, config));
        let warned = self.apply_config_with(config, quiet);
        let kitty = self.keyboard_known
            && self.keyboard_negotiated(self.terminal.caps.enhanced, quiet || warned);
        if !warned && !kitty && !quiet && !own_layout {
            self.toast("Config reloaded", ToastLevel::Success);
        }
        self.mouse_changed = true;
        self.share_config(Arc::clone(config));
        true
    }

    /// Takes the [`Self::mouse_changed`] flag.
    pub fn take_mouse_changed(&mut self) -> bool {
        std::mem::take(&mut self.mouse_changed)
    }

    /// [`Self::apply_config`]; `quiet` drops the warnings toast (Settings
    /// lists them in Problems).
    fn apply_config_with(&mut self, config: &Config, quiet: bool) -> bool {
        // TV4: the live plugin views move over to the new keymap, where
        // their tables are built again against its `[global]`, its pane
        // contexts and the user's `[plugin-…]` tables.
        let old = std::mem::replace(&mut self.keymap, config.keymap.clone());
        self.keymap.adopt_plugin_views(&old);
        self.mouse = config.settings.mouse;
        if !self.mouse.hover {
            self.pointer = None;
        }
        self.key_labels = config.settings.ui.key_labels;
        self.editors = config.settings.editors.clone();
        self.editor_mode_configure(config.settings.editor.vim());
        // Never un-seen by a reload while this session acknowledged it.
        self.walkthrough_seen |= config.settings.startup.walkthrough_seen;
        self.terminal_seen |= config.settings.startup.terminal_seen;
        self.setup_seen |= config.settings.startup.setup_seen;
        self.tutorial.mode_set = config.settings.tutorial.mode.is_some();
        self.tutorial_mode(config.settings.tutorial.mode());
        self.a11y_configure(config.settings.a11y.enabled);
        self.watch_configure(config.settings.ui.tree_watch);
        self.terminal.terminal = config.settings.ui.terminal();
        self.terminal.multiplexer = config.settings.ui.multiplexer();
        self.theme_inputs.hints = self.terminal.theme_hints();
        let setup = engine::actions::ActionSetup {
            registry: Arc::clone(&config.actions),
            wordlists: config
                .settings
                .wordlists
                .iter()
                .map(|(k, v)| (k.clone(), engine::scope_file::expand_home(v)))
                .collect(),
        };
        let driver = driver_config(&config.settings.apprentice);
        if driver != self.driver_setup {
            self.driver_setup = driver;
            if let Some(e) = &self.engine {
                e.apprentice().set_driver_config(self.driver_setup.clone());
            }
        }
        if setup != self.action_setup {
            self.action_setup = setup;
            if let Some(e) = &self.engine {
                e.actions().configure(self.action_setup.clone());
            }
            // The Run rows say what the old config allowed (UX §15.11 #3).
            for i in 0..self.tools.len() {
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                    tool.actions_config(&mut cx);
                }
                self.run_requests(cx.take_requests(), 0);
            }
        }
        self.clipboard.set_config(config.settings.clipboard);
        for tool in self.tools.iter_mut().filter_map(|t| t.lifecycle_mut()) {
            tool.findings_config(&config.settings.findings);
        }
        self.theme_inputs.choice =
            ThemeChoice::parse(&config.settings.ui.theme).unwrap_or_default();
        self.theme_inputs.color = config.settings.ui.color;
        self.theme_inputs.accent = config.settings.ui.accent();
        self.theme_inputs.shell = config.settings.ui.shell();
        self.theme_inputs.glyphs = config.settings.ui.glyphs();
        self.theme_inputs.dim_unfocused = config.settings.ui.dim_unfocused;
        self.theme_inputs.menu_icons = config.settings.ui.menu_icons;
        // The loader reported `[ui.bars]`'s problems; read it quietly here.
        self.bars =
            crate::shell::bars::BarLayout::from_config(&config.settings.ui.bars, &mut Vec::new());
        self.eyecandy.configure(
            config.settings.ui.eyecandy && crate::eyecandy::from_config(),
            config.settings.ui.reduced_motion,
        );
        self.theme_inputs.overrides = config.theme.clone();
        // "Your colours": its live preview (or a choice still being
        // written) stays over what the file says.
        self.colours_over_config();
        let theme_warnings = self.rebuild_theme();
        // "Your setup": what it shows follows the file; its own preview
        // of eye candy stays over it while the card is open.
        self.setup_over_config();
        // R10: layer a project's `[render]` override over the global config
        // (global → project). Only the project's own override may opt into
        // live in-scope image loading. Project-specific warnings are logged;
        // the global ones already reached `config.warnings` at load.
        let (render, _) = if self.project_render.is_empty() {
            config.settings.render.resolve()
        } else {
            let global = config.settings.render.resolve().1;
            let (opts, warnings) = config.settings.render.layered(&self.project_render);
            for message in warnings.iter().filter(|m| !global.contains(m)) {
                tracing::warn!(target: "hexe::render", "project render override: {message}");
            }
            (opts, warnings)
        };
        if render != self.render {
            // An edited image setting wins over this session's pick.
            if render.image_backend != self.render.image_backend {
                self.image_session = None;
            }
            if render.graphics != self.render.graphics {
                self.protocol_session = None;
            }
            self.render = render;
            self.graphics = self.detect_graphics();
            self.push_render();
        } else {
            // Q9: a changed `[ui] terminal` may change the picture default.
            let graphics = self.detect_graphics();
            if graphics != self.graphics {
                self.graphics = graphics;
                self.push_render();
            }
        }
        if !quiet {
            self.note_pictures_unconfirmed();
            self.note_cell_mismatch();
            self.note_tmux_passthrough();
        }
        self.dirty = true;
        let mut warnings = config.warnings.iter();
        if quiet {
            return false;
        }
        if let Some(first) = warnings.next() {
            let more = warnings.count() + theme_warnings.len();
            // The file name only: an absolute dir would push the reason
            // out of the status bar (J5 UX §16.5).
            let first = first.short();
            let text = if more == 0 {
                format!("Config: {first}")
            } else {
                format!("Config: {first} (+{more} more in the log)")
            };
            self.toast(text, ToastLevel::Warn);
            true
        } else if let Some(first) = theme_warnings.first() {
            // theme.md §2: `Theme::validate` warnings show on load.
            let more = theme_warnings.len() - 1;
            let text = if more == 0 {
                format!("Theme: {first}")
            } else {
                format!("Theme: {first} (+{more} more in the log)")
            };
            self.toast(text, ToastLevel::Warn);
            true
        } else {
            false
        }
    }

    /// Rebuilds the theme from [`Self::theme_inputs`]; returns (and logs)
    /// its warnings.
    pub fn rebuild_theme(&mut self) -> Vec<String> {
        let (theme, warnings) = self.theme_inputs.build();
        for w in &warnings {
            tracing::warn!("theme: {w}");
        }
        if theme != self.theme {
            self.theme = theme;
            self.dirty = true;
            self.share_page_style();
        }
        warnings
    }

    /// Gives the pages HEXE serves to a browser the theme's colours
    /// (playtest D1/D2): called when the theme changes and when the engine
    /// is attached, so a reload re-colours the next page served.
    fn share_page_style(&self) {
        if let Some(engine) = &self.engine {
            engine
                .page_style()
                .set(crate::theme::page::page_style(&self.theme));
        }
    }

    /// The graphics from the terminal's replies, the tty's pixels, the
    /// environment, `[render] protocol` and `[render] cell_px`.
    fn detect_graphics(&self) -> Graphics {
        let env = render_view::graphics::GraphicsEnv {
            // Run 3 S1: the user's word that placeholders work here.
            kitty_placeholders: self.render.kitty_placeholders,
            ..render_view::graphics::GraphicsEnv::from_snapshot(&self.terminal.env)
        };
        render_view::graphics::detect_with(
            self.graphics_replies.as_ref(),
            &env,
            self.window_cells,
            self.protocol_session.unwrap_or(self.render.graphics),
            self.terminal.iterm2_pictures(),
            self.render.cell_px,
            self.tty_cell,
        )
    }

    /// Detects the graphics again and, when they changed, re-renders with
    /// them; says once when `[render] cell_px` is far from the measured
    /// cell.
    fn refresh_graphics(&mut self) {
        let g = self.detect_graphics();
        if g != self.graphics {
            // Run 5, R5-2: pictures already on screen were laid out for
            // the old cell; the terminal may have grown them past their
            // rect (WezTerm re-lays an iTerm2 picture at the new cell),
            // over rows whose text did not change and so is never written
            // again. A cell change is rare: everything is redrawn.
            if g.cell != self.graphics.cell
                && (g.protocol != hexe_core::render::GraphicsProtocol::Halfblocks
                    || self.graphics.protocol != hexe_core::render::GraphicsProtocol::Halfblocks)
            {
                self.clear_screen = true;
            }
            tracing::info!(
                protocol = g.protocol.key(),
                cell = ?g.cell,
                cell_source = g.cell_source,
                measured = ?g.measured,
                "render graphics measured again"
            );
            self.graphics = g;
            self.push_render();
        }
        self.note_cell_mismatch();
    }

    /// Audit D4: inside tmux pictures are half blocks because
    /// `allow-passthrough` is off. Logged, and said in one toast per
    /// session that names the tmux setting; the Render footer keeps
    /// saying it. True if it said it (shown now, or waiting behind a
    /// weightier toast).
    fn note_tmux_passthrough(&mut self) -> bool {
        if self.tmux_passthrough_noted || !self.graphics.passthrough_off {
            return false;
        }
        self.tmux_passthrough_noted = true;
        tracing::warn!(
            target: "hexe::render",
            protocol = self.graphics.protocol.key(),
            tmux_setting = ?self.graphics_replies.and_then(|r| r.tmux_passthrough),
            "tmux passthrough is off: pictures are drawn as half blocks; \
             `set -g allow-passthrough on` in tmux and restart hexe for kitty or iTerm2 pictures"
        );
        // A background toast: it waits until a weightier one showing now
        // (a start-up warning such as "History in memory only", QA-PS3-2)
        // has had its time, instead of replacing it.
        self.background_toast(FitToast {
            texts: vec![render_view::graphics::PASSTHROUGH_OFF_NOTE.to_owned()],
            level: ToastLevel::Info,
            action: None,
            verb: "",
            quiet_on: None,
            background: true,
        });
        true
    }

    /// Audit D2: `[render] cell_px` is more than 15 % away from what the
    /// terminal measured. Logged, and said in one toast per value, naming
    /// the measured cell (and which one is used).
    fn note_cell_mismatch(&mut self) {
        let g = self.graphics;
        let (Some(cfg), Some(m)) = (g.cell_mismatch, g.measured) else {
            return;
        };
        if self.cell_mismatch_noted == Some(cfg) {
            return;
        }
        self.cell_mismatch_noted = Some(cfg);
        let kept = g.cell == cfg;
        tracing::warn!(
            target: "hexe::render",
            configured = ?cfg,
            measured = ?m,
            used = ?g.cell,
            cell_source = g.cell_source,
            "[render] cell_px differs from the measured cell by more than 15 %"
        );
        let who = if g.tmux { "tmux" } else { "terminal" };
        let text = if kept {
            format!(
                "cell_px {}×{} kept · {who} says {}×{}",
                cfg.0, cfg.1, m.0, m.1
            )
        } else {
            format!(
                "cell_px {}×{} ignored · {who} says {}×{}",
                cfg.0, cfg.1, m.0, m.1
            )
        };
        self.toast(text, ToastLevel::Warn);
    }

    /// Takes the "clear the terminal and draw everything again" flag a
    /// change of the measured cell set (run 5, R5-2).
    pub fn take_clear_screen(&mut self) -> bool {
        std::mem::take(&mut self.clear_screen)
    }

    /// Takes the "measure the cell again" flag a resize set.
    pub fn take_remeasure(&mut self) -> bool {
        std::mem::take(&mut self.remeasure)
    }

    /// True when the terminal answered a size query at startup, so asking
    /// again after a resize gets an answer (and never prints garbage on a
    /// terminal that does not know the queries).
    pub fn answers_size_queries(&self) -> bool {
        self.graphics_replies
            .is_some_and(|r| r.cell.is_some() || r.window.is_some())
    }

    /// The tty's pixel size as read now (`None`: it reports none), with
    /// the terminal's size in cells: the fallback measurement, taken at
    /// startup and after every resize.
    pub fn set_tty_pixels(&mut self, px: Option<(u16, u16)>, cells: Option<(u16, u16)>) {
        let cell = render_view::graphics::per_cell(px, cells);
        if cell != self.tty_cell {
            self.tty_cell = cell;
            self.refresh_graphics();
        }
    }

    /// Size reports that came through the input reader (the answers to
    /// the queries sent after a resize): the cell is measured again, the
    /// pictures follow (audit D2). `cells` is the terminal's size now.
    pub fn size_reported(
        &mut self,
        reports: &[terminal::decode::SizeReport],
        cells: Option<(u16, u16)>,
    ) {
        use terminal::decode::SizeReport;
        // Only what was asked for: a terminal that was never probed for
        // graphics does not get them from an unasked report.
        let Some(mut r) = self.graphics_replies else {
            return;
        };
        for report in reports {
            match *report {
                SizeReport::Cell { width, height } => r.cell = Some((width, height)),
                SizeReport::Window { width, height } => {
                    r.window = Some((width, height));
                    self.window_cells = cells;
                }
            }
        }
        self.graphics_replies = Some(r);
        self.cell_pending = false;
        self.refresh_graphics();
    }

    /// How the Render view draws pictures now (R3): the backend that
    /// draws (setting or session pick, the build, tmux), the protocol, the
    /// theme's depth and background, and the note when the backend asked
    /// for is not the one drawing.
    pub fn image_cx(&self) -> render_view::image::ImageCx<'_> {
        use render_view::image::{select, ImageMode, RATATUI_IMAGE_COMPILED};
        let choice = self.image_session.unwrap_or(self.render.image_backend);
        let (backend, notice) = select(
            choice,
            RATATUI_IMAGE_COMPILED,
            self.graphics.tmux,
            self.render.allow_tmux_passthrough,
        );
        let light = self.theme.variant() == crate::theme::Variant::Light;
        // Audit D4: inside tmux a kitty picture placed at the cursor lands
        // at the outer terminal's cursor, so it is shown through
        // placeholder cells there (and wherever the user asks for them).
        let placeholders = backend == render_view::image::ImageBackend::Builtin
            && self.graphics.protocol == hexe_core::render::GraphicsProtocol::Kitty
            && (self.graphics.tmux || self.render.kitty_placeholders);
        render_view::image::ImageCx {
            store: Some(&self.images),
            mode: ImageMode {
                backend,
                protocol: self.graphics.protocol,
                depth: self.theme.depth(),
                cell: self.graphics.cell,
                bg: render_view::image::rgb_of(self.theme.bg, light),
                light,
                tmux: self.graphics.tmux,
                placeholders,
            },
            notice,
            why: self.graphics.why(),
            spin: self.scaling.frame(),
            covered: self.overlay.is_some(),
        }
    }

    /// Runs an app-level Render command (R3 image settings).
    fn image_command(&mut self, cmd: render_view::RenderCmd) {
        use crate::config::render::GraphicsChoice;
        use render_view::image::{ImageBackend, RATATUI_IMAGE_COMPILED};
        use render_view::RenderCmd;
        match cmd {
            RenderCmd::NextImageBackend => {
                let now = self.image_session.unwrap_or(self.render.image_backend);
                let next = match now {
                    ImageBackend::Builtin => ImageBackend::RatatuiImage,
                    ImageBackend::RatatuiImage => ImageBackend::Builtin,
                };
                // Toasts fit 48 cells: the pane's notice has the long form.
                if next == ImageBackend::RatatuiImage && !RATATUI_IMAGE_COMPILED {
                    self.toast("ratatui-image isn't in this build", ToastLevel::Info);
                    return;
                }
                self.image_session = Some(next);
                let drawn = self.image_cx();
                let text = match drawn.notice {
                    Some(_) => "ratatui-image needs tmux passthrough".to_owned(),
                    None => format!("Images: {} (session)", drawn.mode.label()),
                };
                // A toast over a picture holds its pixels back for as long
                // as it shows (`mark_occluded`); with a picture on screen
                // its footer and notice say the same live (UX R3 fold 15).
                if !self.picture_shown {
                    self.toast(text, ToastLevel::Info);
                }
                self.images.clear();
                self.dirty = true;
            }
            RenderCmd::NextImageProtocol => {
                let now = self.protocol_session.unwrap_or(self.render.graphics);
                let i = GraphicsChoice::ALL
                    .iter()
                    .position(|c| *c == now)
                    .unwrap_or(0);
                let next = GraphicsChoice::ALL
                    .get((i + 1) % GraphicsChoice::ALL.len())
                    .copied()
                    .unwrap_or_default();
                self.protocol_session = Some(next);
                self.graphics = self.detect_graphics();
                // Audit D4: a kitty or iTerm2 pick tmux will not let
                // through says why it is half blocks (once).
                let noted = self.note_tmux_passthrough();
                let shown = match next {
                    GraphicsChoice::Auto => format!("auto ({})", self.graphics.protocol.key()),
                    GraphicsChoice::Fixed(p) => p.key().to_owned(),
                };
                // Not over a shown picture: see NextImageBackend.
                if !self.picture_shown && !noted {
                    self.toast(
                        format!("Image protocol: {shown} (session)"),
                        ToastLevel::Info,
                    );
                }
                self.push_render();
            }
            RenderCmd::SaveImageDefaults => {
                let backend = self.image_session.unwrap_or(self.render.image_backend);
                let protocol = self.protocol_session.unwrap_or(self.render.graphics);
                match (&self.engine, &self.config_file) {
                    (Some(e), Some(path)) => e.save_image_defaults(
                        path.clone(),
                        backend.key().to_owned(),
                        protocol.key().to_owned(),
                    ),
                    _ => self.toast("Cannot save: no config file here", ToastLevel::Warn),
                }
            }
            _ => {}
        }
    }

    /// Asks for the encodings a frame needed and did not find (R3), at
    /// most `MAX_JOBS` per picture at a time.
    fn request_images(&mut self, hits: &HitMap) {
        let Some(engine) = &self.engine else { return };
        // Run 4, R4-1: the part a stand-in shows comes first (it is what
        // the pane shows until the new encoding lands).
        for p in hits.images() {
            let (Some(part), Some(s)) = (p.part_wanted(), p.stale.as_ref()) else {
                continue;
            };
            if self.images.can_start_part(&part) {
                self.images.start_part(part);
                engine.cut_image(part, Arc::clone(&s.enc));
            }
        }
        for p in hits.images() {
            if !p.wanted() || !self.images.can_start(&p.key) || self.images.is_failed(&p.key) {
                continue;
            }
            self.images.start(p.key);
            engine.encode_image(p.key, p.source.clone());
        }
    }

    /// The startup probe is over: take its graphics replies (`None` when
    /// graphics were not asked about) and re-render with them.
    pub fn set_graphics(&mut self, replies: Option<GraphicsReplies>) {
        self.graphics_replies = replies;
        self.window_cells = crossterm::terminal::size().ok();
        let g = self.detect_graphics();
        tracing::info!(
            protocol = g.protocol.key(),
            cell = ?g.cell,
            cell_source = g.cell_source,
            measured = ?g.measured,
            source = g.source,
            tmux = g.tmux,
            passthrough_off = g.passthrough_off,
            "render graphics"
        );
        if g != self.graphics {
            self.graphics = g;
            self.push_render();
        }
        self.note_pictures_unconfirmed();
        self.note_cell_mismatch();
        self.note_tmux_passthrough();
    }

    /// Hands `[render]` and the graphics to the engine and tells every
    /// tool to re-render what it shows (R2 hot reload).
    pub fn push_render(&mut self) {
        self.images.clear();
        if let Some(e) = &self.engine {
            e.configure_render(self.render.settings.clone(), self.graphics.env());
        }
        let enabled = self.render.enabled;
        let timeout = self.render.settings.limits.timeout;
        let renderers = self.render.settings.renderer.clone();
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::at(self.engine.clone(), self.now());
            if let Some(t) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                t.render_config(enabled, timeout, renderers.clone(), &mut cx);
            }
            self.run_requests(cx.take_requests(), 0);
        }
        self.dirty = true;
    }

    /// Applies the terminal's answer to the background probe (OSC 11):
    /// re-themes when `auto`/`ansi` now picks the other variant.
    pub fn set_background(&mut self, bg: Rgb) {
        self.theme_inputs.background = Some(bg);
        let _ = self.rebuild_theme();
    }

    /// Handles a config watcher event; returns the click thresholds to use
    /// when the mouse settings may have changed.
    pub fn handle_config_event(&mut self, event: ConfigEvent) -> Option<hit::ClickConfig> {
        match event {
            ConfigEvent::Reloaded(config) => {
                let applied = self.config_from_disk(&config, false);
                // After its own toast: the notice that ends is the news.
                self.config_repaired();
                if !applied {
                    return None;
                }
                self.mouse_changed = false;
                Some(hit::click_config(&self.mouse))
            }
            ConfigEvent::Partial { error, config } => {
                // Playtest #6: running on defaults for a broken file, a
                // reload that still has only those files broken loses
                // nothing (they were defaults already) and applies the rest.
                if !self.partial_applies(&config) {
                    return self.handle_config_event(ConfigEvent::Error(error));
                }
                let _ = self.config_from_disk(&config, true);
                self.config_still_broken(&config);
                self.mouse_changed = false;
                Some(hit::click_config(&self.mouse))
            }
            ConfigEvent::Error(e) => {
                self.toast(
                    format!("Config not reloaded: {}", e.short()),
                    ToastLevel::Error,
                );
                for i in 0..self.tools.len() {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                        tool.config_failed(&e, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), 0);
                }
                None
            }
        }
    }

    /// Key labels for the current keymap and terminal.
    pub fn labeler(&self) -> Labeler<'_> {
        Labeler::new(&self.keymap, self.enhanced_keyboard, self.key_labels)
            .with_multiplexer(self.terminal.effective_multiplexer())
            .with_konsole(self.terminal.konsole_shortcuts())
    }

    /// What the help overlay is generated from: the live keymap, the
    /// focused pane's chain and the terminal facts its notes mention.
    pub fn help_source(&self) -> help::Source<'_> {
        let no_color = (self.theme.depth() == crate::theme::Depth::None).then(|| {
            if self.theme_inputs.color == crate::theme::ColorSetting::Auto
                && self.theme_inputs.env.no_color
            {
                help::NoColor::Env
            } else {
                help::NoColor::Setting
            }
        });
        // `Project acme · ~/…/projects/acme` (`projects.md` §7).
        let project = (!self.project.name.is_empty()).then(|| help::ProjectLine {
            name: self.project.name.clone(),
            dir: self
                .project
                .dir
                .as_deref()
                .map(|d| display_dir(d, self.home_dir.as_deref())),
        });
        // Help opened over the Tier-3 run panel (AT9) lists that panel's
        // keys first: it is the surface the user asked about.
        let over_run_panel = self
            .apprentice
            .beneath
            .as_ref()
            .is_some_and(|w| w.tier3.is_some());
        // ST3 (§7): one view for the chain and the node groups.
        let view = self.ui_view();
        help::Source {
            labels: self.labeler(),
            chain: if over_run_panel {
                vec![Context::ApprenticeRun]
            } else {
                view.as_ref().map(|v| v.chain()).unwrap_or_default()
            },
            nodes: match (&view, over_run_panel) {
                (Some(v), false) => {
                    v.node_groups_marked(crate::tools::plugin_tab::marker(&self.theme))
                }
                _ => Vec::new(),
            },
            env: help::Env {
                macos: self.macos_terminal || self.terminal.option_meta_note(),
                no_color,
            },
            project,
            terminal: self.terminal_note(),

            plugin: self.plugin_help(),
            commands: self.plugin_commands_help(),
            quick_drawn: Some(self.quick_menu_ids()),
        }
    }

    /// The active tool.
    pub fn active_tool(&self) -> Option<&dyn ToolView> {
        self.tools.view(self.active)
    }

    /// The window's semantic tree as the dispatcher sees it (ST3,
    /// `semantic-tree.md` §7): the active view's subtree (every view has
    /// one since ST6.2). Overlays are not in it yet; [`Self::chain`] puts
    /// them in front.
    pub fn ui_view(&self) -> Option<crate::dispatch::View> {
        let tool = self.active_tool()?;
        let view = crate::dispatch::View::ported(tool.tree());
        // F9 / §8.2: a view's page on the rail may hold the focus, so its
        // entries are in the tree keys resolve against.
        Some(match crate::shell::tree::side_nodes(self) {
            Some(side) => view.with_shell(side),
            None => view,
        })
    }

    /// The command palette's node groups (ST3, §7): the focus path's
    /// nodes in [`crate::dispatch::View::node_groups`]' order, each titled like the help overlay's group
    /// (`Recast · Request`) with the ids of its own actions and of its
    /// context's bindings; a node's own action belongs to its node, any
    /// other id to the first group listing it.
    /// Empty for a view not drawn from the tree.
    pub(crate) fn palette_nodes(&self) -> Vec<(String, Vec<String>)> {
        let Some(view) = self.ui_view() else {
            return Vec::new();
        };
        // A node's own actions are its group's first (the help's rule).
        let groups = view.node_groups_marked(crate::tools::plugin_tab::marker(&self.theme));
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let own: Vec<Vec<String>> = groups
            .iter()
            .map(|g| {
                g.actions
                    .iter()
                    .map(|a| a.as_str().to_owned())
                    .filter(|i| seen.insert(i.clone()))
                    .collect()
            })
            .collect();
        groups
            .into_iter()
            .zip(own)
            .map(|(g, mut ids)| {
                if let Some(ctx) = g.context {
                    ids.extend(
                        self.keymap
                            .declared_in(ctx)
                            .into_iter()
                            .map(|(a, _)| a.id().to_owned()),
                    );
                }
                let own = ids.len();
                let mut at = 0;
                ids.retain(|i| {
                    at += 1;
                    at <= own || seen.insert(i.clone())
                });
                (g.title, ids)
            })
            .filter(|(_, ids)| !ids.is_empty())
            .collect()
    }

    /// The whole window's tree (ST3 part 2, `semantic-tree.md` §8.1): the
    /// view as [`Self::ui_view`] has it, then the shell's navigation
    /// ([`crate::shell::tree`]) with its actions in the resolve table. Its
    /// focus path, chain and keys are [`Self::ui_view`]'s (no shell node is
    /// focused), so keys skip the extra nodes.
    #[allow(dead_code)] // the export adapter (ST4); tree snapshots and captures
    pub fn window_view(&self) -> Option<crate::dispatch::View> {
        Some(self.ui_view()?.with_shell(crate::shell::tree::build(self)))
    }

    /// Focus chain of the active tool, innermost first (ignores overlays):
    /// the contexts along the tree's focus path (ST3).
    pub fn tool_chain(&self) -> Vec<Context> {
        self.ui_view().map(|v| v.chain()).unwrap_or_default()
    }

    /// True when keys go to the active view's focus path: no overlay, no
    /// Scry, no modal mode, no insertion mode, rail not focused (the
    /// `None => tool_chain()` case of [`Self::chain_inner`]).
    fn keys_reach_view(&self) -> bool {
        self.overlay.is_none()
            && self.scry.is_none()
            && self.mode.is_none()
            && self.insertion.is_none()
            && !self.rail_focused()
    }

    /// A key's action through the dispatcher (ST3, §7): while keys reach
    /// the view, the keymap's `action` runs on the deepest node of the
    /// focus path that offers it ([`crate::dispatch::View::key`]); else,
    /// and for a chord no node offers, it is the keymap's own.
    pub fn dispatch_key(&self, action: Action) -> Action {
        if !self.keys_reach_view() {
            return action;
        }
        let action = self.vim_escape(action);
        match self.ui_view() {
            Some(view) => view.key(action),
            None => action,
        }
    }

    /// True while the active tool reads keys raw (the keymap editor's
    /// capture, J2) and no overlay is open: keys then skip the keymap.
    pub fn capturing_keys(&self) -> bool {
        self.overlay.is_none()
            && self
                .active_tool()
                .and_then(|t| t.modal())
                .is_some_and(|m| m.captures_keys())
    }

    /// Focus chain keys are looked up in, innermost first: the palette's
    /// text entry, a dialog's bare `global`, or the focused pane's chain.
    pub fn chain(&self) -> Vec<Context> {
        // Q6: a Look step or the closing line puts `[tutorial]` in front
        // (its `tutorial.next` key), and only then (C44).
        // Q8: so does a first-visit tour on screen (its steps are Looks).
        // QA-1933: a tour that came up while the user typed (Ritual's on
        // the first typed byte) takes no typing key over a text-entry pane
        // (`Enter` stays a newline); its buttons and `Esc` still go on and
        // skip. A tour shown on arrival keeps `Enter` as its next.
        // QA-2304: a tour is one card and never modal: it takes no key
        // (`[tip]` below still carries its OK / Don't show again keys).
        let mut chain = self.chain_inner();
        if self.tutorial_on_look() {
            chain.insert(0, Context::Tutorial);
        }
        // Q8 (`tour.md` §13): `[tip]` is innermost only while a live tip
        // or a first-visit tour is on screen (its keys, if the user binds
        // any, do nothing at any other time).
        if self.tip_up() || self.tour_up() {
            chain.insert(0, Context::Tip);
        }
        chain
    }

    pub(crate) fn chain_inner(&self) -> Vec<Context> {
        match &self.overlay {
            // The help is the other filterable overlay: it reads keys
            // through `[palette]` too.
            Some(Overlay::Palette(_) | Overlay::Help(_)) => vec![Context::Palette],
            // The walkthrough reads the bare `[global]` keys, as a dialog.
            // PC6: the consent dialog too (its keys are its frame's own).
            Some(Overlay::Dialog(_) | Overlay::Walkthrough(_) | Overlay::Consent(_)) => Vec::new(),
            // "Your terminal" is a list: `[list]` moves, `[global]` the rest.
            Some(Overlay::Terminal(_)) => vec![Context::List],
            // "Your colours" is a list too, except while its hex field has
            // focus: a bare text field, so every printable key types.
            Some(Overlay::Colours(c)) if c.focus == crate::onboarding::colours::Focus::Custom => {
                vec![Context::TextInput]
            }
            Some(Overlay::Colours(_)) => vec![Context::List],
            // "Your setup" is a list as well; its filter is a text field.
            Some(Overlay::Setup(c)) if c.focus == crate::setup::Focus::Filter => {
                vec![Context::TextInput]
            }
            Some(Overlay::Setup(_)) => vec![Context::List],
            // The Tier-3 run panel (AT9) has its own keys (`[apprentice_run]`,
            // never the cards' `[apprentice]`); while a line is typed it is a
            // bare text field, so every printable key reaches the input.
            Some(Overlay::Apprentice(w)) if w.tier3.is_some() => {
                if w.tier3.as_ref().is_some_and(|p| p.compose.is_some()) {
                    vec![Context::TextInput]
                } else {
                    vec![Context::ApprenticeRun]
                }
            }
            // The Apprentice window reads `[apprentice]` keys (its cards),
            // then `[global]`; never the active tool's context (C11).
            // With the prompt focused (AP6) the field's chain: its own keys
            // (send, newline, history) in front of the text field, so bare
            // letters type and the card keys never fire.
            Some(Overlay::Apprentice(w))
                if crate::apprentice::prompt_focused(&self.apprentice_snapshot, w) =>
            {
                vec![
                    Context::ApprenticePrompt,
                    Context::TextInput,
                    Context::Apprentice,
                ]
            }
            Some(Overlay::Apprentice(_)) => vec![Context::Apprentice],
            // A Quick Cast form reads typed text (QC2), as a tool's form.
            Some(Overlay::CastForm(_)) => vec![Context::TextInput],
            // EG5b: the tag and note dialogs read typed text; their own
            // keys (Enter, Tab, arrows, Esc) are handled in the dialog.
            Some(Overlay::EntityEdit(_)) => vec![Context::TextInput],
            // The enlarged text field; Enter and Esc are its own.
            Some(Overlay::Field(_)) => vec![Context::TextInput],
            // SC5: the params form reads typed text; Tab/Enter/Esc are its own.
            Some(Overlay::ScanParams(_)) => vec![Context::TextInput],
            // C1: the port field reads typed text; Tab/Enter/Esc are its own.
            Some(Overlay::PortInUse(_)) => vec![Context::TextInput],
            Some(Overlay::Menu(_)) => vec![Context::Menu],
            Some(Overlay::Projects(_)) => vec![Context::Palette],
            // Quick menus (Q1): their letters, then `[global]`.
            Some(Overlay::Quick(q)) => vec![q.kind.context()],
            // The findings menu: `[findings_menu]`, then `[global]`.
            Some(Overlay::Findings(_)) => vec![Context::FindingsMenu],
            Some(Overlay::Messages(_)) => vec![Context::List],
            // `go to id…` (U6) is a text field over `[global]`.
            Some(Overlay::GoToId(_)) => vec![Context::TextInput],
            // A tutorial card (Q6): `[tutorial]`, then `[global]`.
            Some(Overlay::Tutorial(_)) => vec![Context::Tutorial],
            // The Scry overlay holds focus over the tool: `[scry_overlay]`, then
            // `[global]`.
            None if self.scry.is_some() => vec![Context::ScryOverlay],
            // Mark rows / Resize panes (Q1): modal like insertion mode.
            None if self.mode.is_some() => self.mode_chain().unwrap_or_default(),
            // Insertion-reveal mode (M6) is modal: it swaps the host editor's
            // text-entry contexts out (so bare keys drive the mode) and makes
            // `[insertion]` innermost. Chords still fall through to the tool and
            // `[global]`.
            None if self.insertion.is_some() => {
                let mut chain = self.tool_chain();
                chain.retain(|c| !c.is_text_entry());
                chain.insert(0, Context::Insertion);
                chain
            }
            // U5: the focused rail is a list (arrows, Enter, Home / End);
            // `[rail]` behind it opens the Space menu on bare `space` (U6).
            None if self.rail_focused() => vec![Context::List, Context::Rail],
            None => self.tool_chain(),
        }
    }

    /// The active tool's pane-layout area from the last frame (Q1: Resize
    /// panes reads the split position from it).
    pub fn screen_resize_area(&self) -> Option<ratatui::layout::Rect> {
        self.resize_area
    }

    /// Now, for input timing (see [`Self::clock`]).
    pub fn now(&self) -> Instant {
        self.clock.unwrap_or_else(Instant::now)
    }

    /// Opens `dialog` as the overlay and starts its input grace.
    fn show_dialog(&mut self, mut dialog: Dialog) {
        dialog.shown_at(self.now());
        self.overlay = Some(Overlay::Dialog(dialog));
        // A dialog asked for by a notice reply (S3's run confirmations)
        // has no input step behind it to mark the frame dirty.
        self.dirty = true;
    }

    /// Binds a dialog trigger's chords, as live in the chain that asked,
    /// as Confirm while it is open (and names the first in its key line).
    fn arm_dialog(&self, dialog: &mut Dialog) {
        if let Some(trigger) = dialog.trigger.clone() {
            let chain = self.tool_chain();
            let labels = self.labeler();
            let chords: Vec<_> = labels
                .chords(&trigger, &chain)
                .into_iter()
                .filter(|c| labels.deliverable(c))
                .collect();
            let label = chords.first().map(|c| labels.full(c));
            dialog.arm(chords, label);
        }
    }

    /// Shows `text` in the status bar until it expires.
    /// Drops the shown toast when `stale` says it describes something over
    /// (UX-02-03 #3); an error toast stays until it expires.
    pub fn clear_stale_toast(&mut self, stale: impl Fn(&str) -> bool) {
        if self
            .toast
            .as_ref()
            .is_some_and(|t| t.level != ToastLevel::Error && stale(&t.text))
        {
            self.toast = None;
            self.dirty = true;
        }
    }

    pub fn toast(&mut self, text: impl Into<String>, level: ToastLevel) {
        let text = text.into();
        self.keep_message(&text, level);
        if self.held_by_safety(level) {
            self.count_on_safety(&text);
            return;
        }
        self.show_toast(text, level);
    }

    /// Shows `text` now, over whatever shows (no safety hold).
    fn show_toast(&mut self, text: String, level: ToastLevel) {
        #[cfg(test)]
        {
            self.toasts_shown += 1;
        }
        self.toast = Some(Toast::new(text, level, Instant::now()));
        self.toast_background = false;
        self.safety_toast = false;
        self.dirty = true;
    }

    /// A toast of `level` must give way to the safety warning showing
    /// (QA-2978): only an error replaces it before the user acts.
    fn held_by_safety(&self, level: ToastLevel) -> bool {
        self.safety_toast
            && level != ToastLevel::Error
            && self
                .toast
                .as_ref()
                .is_some_and(|t| !t.is_expired(self.now()))
    }

    /// Logs `text` and counts it in the showing safety warning's
    /// `(+N more in the log)`, which stays.
    fn count_on_safety(&mut self, text: &str) {
        tracing::warn!("notice behind a safety warning: {text}");
        if let Some(t) = self.toast.as_mut() {
            let (was, more) = split_more(&t.text);
            t.text = with_more(was, more + 1);
            self.dirty = true;
        }
    }

    /// Shows `fit` now, its key named unless its tool is shown.
    fn show_fit(&mut self, fit: FitToast, now: Instant) {
        if self.held_by_safety(fit.level) {
            if let Some(text) = fit.texts.first() {
                self.count_on_safety(&text.clone());
            }
            return;
        }
        #[cfg(test)]
        {
            self.toasts_shown += 1;
        }
        let key = match &fit.action {
            Some(_) if fit.quiet_on.is_some_and(|t| t.tab() == self.active) => None,
            Some(action) => {
                let chain = self.tool_chain();
                self.labeler().compact_preferring(action, &chain, None)
            }
            None => None,
        };
        let text = match (&fit.action, fit.texts.first()) {
            // No key to fit beside it: the text as given, as `toast` shows it.
            (None, Some(t)) => t.clone(),
            _ => crate::toast::first_fit(&fit.texts, fit.level, key.as_deref(), fit.verb),
        };
        self.toast = Some(Toast::new(text, fit.level, now));
        self.toast_background = fit.background;
        self.safety_toast = false;
        self.dirty = true;
    }

    /// A background toast: shown now if nothing weightier or fresh is in
    /// the way, else kept until it is (the newest waiting one wins unless
    /// the waiting one is weightier).
    fn background_toast(&mut self, fit: FitToast) {
        if let Some(text) = fit.texts.first() {
            self.keep_message(&text.clone(), fit.level);
        }
        if self
            .pending_toast
            .as_ref()
            .is_none_or(|p| p.level <= fit.level)
        {
            self.pending_toast = Some(fit);
        }
        self.release_toast(self.now());
    }

    /// Shows the waiting background toast once it may.
    fn release_toast(&mut self, now: Instant) {
        let may = self.pending_toast.as_ref().is_some_and(|p| {
            !self.held_by_safety(p.level)
                && crate::toast::background_may_show(
                    self.toast.as_ref(),
                    self.toast_background,
                    p.level,
                    now,
                )
        });
        if let Some(fit) = self.pending_toast.take_if(|_| may) {
            self.show_fit(fit, now);
        }
    }

    /// When the waiting background toast may show.
    fn pending_toast_due(&self) -> Option<Instant> {
        let p = self.pending_toast.as_ref()?;
        let current = self.toast.as_ref();
        // Behind a safety warning a background toast waits it out.
        if self.held_by_safety(p.level) {
            return current.map(|t| t.expires);
        }
        Some(
            crate::toast::background_due(current, self.toast_background, p.level)
                .unwrap_or_else(|| current.map_or_else(|| self.now(), |t| t.shown_at())),
        )
    }

    /// Drops an expired toast; true (and dirty) if one was dropped.
    pub fn expire_toasts(&mut self, now: Instant) -> bool {
        if self
            .start_note
            .as_ref()
            .is_some_and(|(_, until)| now >= *until)
        {
            self.start_note = None;
            self.dirty = true;
        }
        let expired = self.toast.as_ref().is_some_and(|t| t.is_expired(now));
        if expired {
            self.toast = None;
            self.toast_background = false;
            self.safety_toast = false;
            self.dirty = true;
        }
        self.release_toast(now);
        self.setup_toast_release();
        expired
    }

    /// When the loop must wake up next without input: toast expiry or a
    /// tool's timer (debounced queries).
    pub fn next_deadline(&self) -> Option<Instant> {
        self.tools
            .iter()
            .filter_map(|t| t.lifecycle().and_then(|l| l.deadline()))
            .chain(self.toast.as_ref().map(|t| t.expires))
            .chain(self.start_note.as_ref().map(|(_, until)| *until))
            .chain(self.pending_toast_due())
            // FIRSTRUN: the setup card's closing toast shows as soon as no
            // dialog covers the status line.
            .chain(
                (self.setup_toast_later.is_some() && !self.setup_toast_covered())
                    .then(|| self.now()),
            )
            .chain(self.scaling.deadline())
            .chain(self.scry.as_ref().and_then(|s| s.deadline()))
            .chain(self.apprentice.spin_due)
            .chain(self.apprentice.tier3_tick_due)
            .chain(self.a11y_due())
            .chain(self.tutorial_deadline())
            .chain(self.plugin_command_deadline())
            .chain(self.stats_due())
            .chain(self.consent_armed_at())
            .chain(self.eyecandy.deadline())
            .min()
    }

    /// Runs what is due at `now`: expires the toast and fires tool timers.
    pub fn tick(&mut self, now: Instant) {
        self.expire_toasts(now);
        if self.scaling.tick(now) {
            self.dirty = true;
        }
        if let Some(s) = self.scry.as_mut() {
            if s.deadline().is_some_and(|d| d <= now) {
                s.tick();
                self.dirty = true;
            }
        }
        // PC3: a command's busy cue appears at 250 ms and turns to
        // waiting at 2 s.
        self.plugin_command_tick(now);
        // PC6: the consent dialog's grant buttons are drawn live at 400 ms.
        self.consent_tick(now);
        // MR review: a project rules question that came too early.
        self.rules_consent_tick();
        self.apprentice_spin(now);
        self.apprentice_tier3_tick(now);
        self.a11y_tick();
        self.stats_tick(now);
        // BX3: the HEXE menu's data, when it changed (once a second).
        self.glass_sync(now);
        self.tutorial_tick(now);
        self.eyecandy_tick(now);
        let mut ticked = false;
        for i in 0..self.tools.len() {
            let due = self
                .tools
                .get(i)
                .and_then(|t| t.lifecycle())
                .and_then(|l| l.deadline())
                .is_some_and(|d| d <= now);
            if !due {
                continue;
            }
            let mut cx = ToolCx::at(self.engine.clone(), now).holding(self.live_holds());
            if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                tool.on_tick(now, &mut cx);
            }
            self.dirty = true;
            ticked = true;
            self.run_requests(cx.take_requests(), 0);
        }
        if ticked {
            self.refresh_menu();
            self.tutorial_recheck();
            // EG5b: a live refresh lands on a tick (the Map card), so the
            // practice checks and the tags tip read the card it shows.
            self.practice_check();
            self.untagged_host_moment();
        }
    }

    /// What the user is in the middle of that only the app sees (EG5, spec
    /// P6 rule 4): the left mouse button held down, a menu (a context menu
    /// or a quick menu) or a dialog open. Handed to tools on their tick, so
    /// a live list never moves under a held pointer or behind a menu.
    pub(crate) fn live_holds(&self) -> crate::tools::live::Gesture {
        crate::tools::live::Gesture {
            button_down: self.mouse_held,
            menu: matches!(
                self.overlay,
                Some(
                    Overlay::Menu(_)
                        | Overlay::Quick(_)
                        | Overlay::Findings(_)
                        | Overlay::Messages(_)
                )
            ),
            dialog: matches!(self.overlay, Some(Overlay::Dialog(_) | Overlay::Consent(_))),
            // A typed overlay (the palette, the go-to-id prompt, the cast
            // form, the project picker) is text entry: the rows behind it
            // hold too (rule 4) and land once it closes.
            text_entry: matches!(
                self.overlay,
                Some(
                    Overlay::Palette(_)
                        | Overlay::GoToId(_)
                        | Overlay::CastForm(_)
                        | Overlay::EntityEdit(_)
                        | Overlay::ScanParams(_)
                        | Overlay::PortInUse(_)
                        | Overlay::Field(_)
                        | Overlay::Projects(_)
                )
            ),
            ..crate::tools::live::Gesture::IDLE
        }
    }

    /// Records that a frame was just drawn from this state.
    pub fn mark_drawn(&mut self) {
        self.dirty = false;
        self.wheel_only_dirty = false;
    }

    /// UX-03-01: keys the status line's buttons of `hits` by `(rect,
    /// action)`, keeping when each first showed. A new key must settle
    /// when it took cells a different key had shown on for at least
    /// [`STATUS_AIM`] (a click there was aimed at that key); one on cells
    /// nothing clickable had, or in the first frame, is live at once.
    fn note_status_keys(&mut self, hits: &HitMap) {
        let Some(status) = hits
            .notes_for(crate::ui::SCREEN_NOTE)
            .find_map(|(slot, n)| match n {
                hit::LayoutNote::Area(r) if slot == crate::ui::STATUS_SLOT => Some(r),
                _ => None,
            })
        else {
            return;
        };
        let now = self.now();
        let old = std::mem::take(&mut self.status_keys);
        self.status_keys = hits
            .regions()
            .iter()
            .filter_map(|(r, t)| match t {
                HitTarget::Button(a) if r.y == status.y && r.intersects(status) => {
                    let key = match old.iter().find(|k| k.rect == *r && k.action == **a) {
                        Some(k) => k.clone(),
                        None => StatusKey {
                            rect: *r,
                            action: (**a).clone(),
                            shown: now,
                            settles: old.iter().any(|k| {
                                k.rect.intersects(*r)
                                    && now.saturating_duration_since(k.shown) >= STATUS_AIM
                            }),
                        },
                    };
                    Some(key)
                }
                _ => None,
            })
            .collect();
    }

    /// UX-03-01: true when the press at `(column, row)` lands on a status
    /// line button that took another key's cells less than
    /// [`STATUS_SETTLE`] ago: the cell changed its action under the
    /// pointer, so the press does nothing (no toast). Every other target
    /// is live.
    pub fn status_unsettled(&self, hits: &HitMap, (column, row): (u16, u16)) -> bool {
        let Some((rect, HitTarget::Button(a))) = hits.region_at(column, row) else {
            return false;
        };
        let now = self.now();
        self.status_keys.iter().any(|k| {
            k.rect == rect
                && k.action == **a
                && k.settles
                && now.saturating_duration_since(k.shown) < STATUS_SETTLE
        })
    }

    /// Records a drawn frame and hands its layout feedback to the active
    /// tool (embedded editors learn their geometry this way). Stays dirty
    /// if that changed what the tool would draw.
    pub fn drawn(&mut self, hits: &HitMap) {
        self.mark_drawn();
        // ST4: the accessibility export publishes a changed window tree.
        self.a11y_drawn();
        // The tree watch: the frame's tree for its clients, and what changed.
        self.watch_drawn();
        // C1: the "port in use" dialog waits behind whatever was on screen.
        self.open_port_prompt_if_due();
        // QA-2262: which menu rows this frame showed where.
        if let Some(Overlay::Menu(m)) = self.overlay.as_mut() {
            // What was recorded before the last backdrop lies beneath the
            // menu (the Apprentice window).
            let regions = hits.regions();
            let own = regions
                .iter()
                .rposition(|(_, t)| matches!(t, HitTarget::Backdrop))
                .unwrap_or(0);
            let rows: Vec<(usize, u16, usize)> = regions
                .iter()
                .skip(own)
                .filter_map(|(r, t)| match t {
                    HitTarget::MenuRow { level, row } if r.width > 1 => Some((*level, r.y, *row)),
                    _ => None,
                })
                .collect();
            m.note_drawn(&rows);
            // QA-MENU-1: and the page of each list longer than it, as the
            // list's scroll bar has it.
            let int = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
            let pages: Vec<(usize, usize, usize)> = regions
                .iter()
                .skip(own)
                .filter_map(|(_, t)| t.scroll_bar())
                .filter_map(|bar| match bar.owner {
                    hit::ScrollOwner::Overlay { part } => {
                        Some((part, int(bar.offset), int(bar.view)))
                    }
                    hit::ScrollOwner::Pane { .. } => None,
                })
                .collect();
            m.note_pages(&pages);
        }
        self.jump_drawn(hits);
        self.note_status_keys(hits);
        self.scroll_bars_drawn(hits);
        self.request_images(hits);
        let waiting = hits
            .images()
            .iter()
            .any(|p| p.spinning() && !self.images.is_failed(&p.key));
        let now = self.now();
        self.scaling.drawn(waiting, now);
        self.picture_shown = !hits.images().is_empty();
        if let Some(screen) = hits
            .notes_for(crate::ui::SCREEN_NOTE)
            .find_map(|(slot, n)| match n {
                hit::LayoutNote::Area(r) if slot == 0 => Some(r),
                _ => None,
            })
        {
            self.screen = Some(screen);
        }
        // QA-2015: which card the Apprentice window showed with its focus
        // cue in this frame (none while the prompt had it, or when the
        // cards were not drawn at all).
        let cards_drawn = hits
            .notes_for(crate::ui::SCREEN_NOTE)
            .any(|(slot, _)| slot == crate::apprentice::CARDS_SLOT);
        if let Some(Overlay::Apprentice(win)) = &self.overlay {
            let seen = if cards_drawn {
                let (cards, _) =
                    crate::apprentice::cards::shown(&self.apprentice_snapshot, &self.apprentice);
                crate::apprentice::seen_card(&self.apprentice_snapshot, &cards, win)
            } else {
                None
            };
            if let Some(Overlay::Apprentice(win)) = &mut self.overlay {
                win.seen = seen;
            }
        }
        // Resizable split panes: remember the active tool's pane-layout area,
        // so a gutter drag or resize key maps a cell delta to a percentage.
        self.resize_area =
            hits.notes_for(self.active)
                .find_map(|(slot, note)| match (slot, note) {
                    (crate::tools::PANES_AREA_NOTE, hit::LayoutNote::Area(r)) => Some(r),
                    _ => None,
                });
        // Q1: the split gutters Resize panes can move.
        let active = self.active;
        self.gutters = hits
            .regions()
            .iter()
            .filter_map(|(r, t)| match t.gutter() {
                Some((_, panel_edge::EDGE | panel_edge::BUTTON)) => None,
                Some((tool, b)) if tool == active => Some((b, *r)),
                _ => None,
            })
            .collect();
        self.overlay_rect = hits
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| (*t == HitTarget::Overlay).then_some(*r));
        // U2: where the context line's chip and switcher are, for the menus
        // they open.
        self.context_anchors = [None; crate::shell::context_line::ANCHOR_SLOTS];
        for (slot, note) in hits.notes_for(crate::shell::context_line::CONTEXT_NOTE) {
            if let (Some(a), hit::LayoutNote::Area(r)) = (self.context_anchors.get_mut(slot), note)
            {
                *a = Some(r);
            }
        }
        // The stats bar's `findings N`, for the menu it opens.
        self.findings_anchor =
            hits.notes_for(crate::ui::SCREEN_NOTE)
                .find_map(|(slot, n)| match n {
                    hit::LayoutNote::Area(r) if slot == crate::shell::stats_bar::FINDINGS_SLOT => {
                        Some(r)
                    }
                    _ => None,
                });
        // TV5 (QA-2562): where a plugin tab's `[ ⋯ ]` button is, for the
        // actions menu it opens (ST6.1: placed as its node, so read
        // through the node's gesture).
        self.plugin_actions_anchor = hits.lowered().rev().find_map(|(r, t)| {
            matches!(t, HitTarget::Button(a) if **a == Action::PluginViewActions).then_some(r)
        });
        // The frame drew the highlight from its own map; the next motion
        // compares against what it drew.
        if let Some(p) = &mut self.pointer {
            p.region = hits.hover_at(p.column, p.row);
        }
        // The help overlay learns its body height and line count, so
        // scrolling stops at the last line and pages by what is shown.
        if let Some(Overlay::Help(h)) = &self.overlay {
            let body = hits
                .notes_for(crate::ui::help::HELP_NOTE)
                .find_map(|(_, n)| match n {
                    hit::LayoutNote::Area(r) => Some(r),
                    hit::LayoutNote::Editor(_) => None,
                });
            if let Some(body) = body {
                let lines = help::content(&self.help_source(), &h.query).len();
                if let Some(Overlay::Help(h)) = &mut self.overlay {
                    h.laid_out(lines, usize::from(body.height));
                }
            }
        }
        if let Some(Overlay::Walkthrough(w)) = &self.overlay {
            let body =
                hits.notes_for(crate::ui::onboarding::WALK_NOTE)
                    .find_map(|(_, n)| match n {
                        hit::LayoutNote::Area(r) => Some(r),
                        hit::LayoutNote::Editor(_) => None,
                    });
            if let Some(body) = body {
                let lines = crate::ui::onboarding::body(self, w, body.width).len();
                if let Some(Overlay::Walkthrough(w)) = &mut self.overlay {
                    w.laid_out(lines, usize::from(body.height));
                }
            }
        }
        let list = hits
            .notes_for(crate::ui::onboarding::terminal::TERM_NOTE)
            .find_map(|(_, n)| match n {
                hit::LayoutNote::Area(r) => Some(r),
                hit::LayoutNote::Editor(_) => None,
            });
        if let (Some(list), Some(Overlay::Terminal(t))) = (list, &mut self.overlay) {
            t.laid_out(usize::from(list.height));
        }
        // U5: where the rail was drawn (the wheel over its bench); a rail
        // not drawn holds no focus.
        self.rail.area = hits
            .notes_for(crate::shell::rail::RAIL_NOTE)
            .find_map(|(_, n)| match n {
                hit::LayoutNote::Area(r) => Some(r),
                hit::LayoutNote::Editor(_) => None,
            });
        if self.rail.area.is_none() {
            self.rail.focused = false;
        }
        self.tutorial_drawn(hits);
        let level = crate::shell::levels::Level::of(self.screen.map_or(0, |r| r.width));
        let active = self.active;
        if let Some(tool) = self.tools.view_mut(active) {
            if let Some(l) = tool.lens_data_mut() {
                l.set_level(level);
            }
            if tool.on_layout(hits, active) {
                self.dirty = true;
            }
        }
        if let Some(s) = self.scry.as_mut() {
            if s.on_layout(hits) {
                self.dirty = true;
            }
        }
        // Q8: the wrap tip reads the editor geometry just learned.
        self.live_drawn();
        // A tip counts as shown only once its strip was drawn.
        self.live_tip_drawn(hits);
        // A tutorial script's moves after its `wait` (QA-2051).
        self.tutorial_resume();
    }

    /// True while an action chosen in the palette runs (the tree watch
    /// names its source).
    pub(crate) fn in_palette_run(&self) -> bool {
        self.from_palette
    }

    /// Applies one action. The only way input changes state.
    pub fn apply(&mut self, action: Action) {
        #[cfg(test)]
        self.applied.push(action.clone());
        // CQ-9: a redraw is never held up (a dialog, a menu, the tutorial's
        // gate): it changes nothing but what the terminal shows.
        if action == Action::Redraw {
            self.full_redraw = true;
            self.dirty = true;
            return;
        }
        // QA-2978: once the user acts, the safety warning has been seen
        // and their own feedback may replace it.
        if !matches!(action, Action::Resize { .. } | Action::FocusChanged(_)) {
            self.safety_toast = false;
        }
        // Q8: a live tip closes when the user carries on (the action still
        // runs: a tip never takes a key); a tour takes `Esc` (skip).
        let (taken, live) = self.live_before(&action);
        if taken {
            return;
        }
        // Q6: the tutorial's gate sits here, at the one choke point: an
        // action the step on screen does not allow is not run.
        if self.tutorial_blocks(&action) {
            self.preview_sync();
            return;
        }
        // Q7: in the example project nothing that could leave the machine
        // runs.
        if self.example_refuses(&action) {
            return;
        }
        let watch = (self.tutorial.running() || self.tutorial.dead_keys > 0)
            .then(|| (action.clone(), self.tutorial_before(&action)));
        if watch.is_none() {
            self.tutorial.dead = false;
        }
        // What the live tips' moments compare (Q8): the action itself.
        let seen = live_app::seen(&action);
        // Typing, scrolling and pointing never change the place.
        let may_move = !matches!(
            action,
            Action::PointerMoved(_)
                | Action::Scroll { .. }
                | Action::Key(_)
                | Action::Resize { .. }
        );
        // The tree watch sees the action it is about to run (only the
        // outermost: an action that runs another is one event).
        self.watch_action(&action);
        self.watch.depth += 1;
        self.apply_action(action);
        self.watch.depth = self.watch.depth.saturating_sub(1);
        self.insertion_follow();
        // WebSocket toggles change in the engine (from the Proxy tool, a
        // menu or the palette); the status bar mirrors them.
        self.sync_ws_intercept();
        // FIRSTRUN: the setup card's closing toast shows with the action
        // that takes the tutorial question off the status line.
        self.setup_toast_release();
        // Outermost only: an action that runs another is one move.
        if may_move && self.watch.depth == 0 {
            self.waiting_after();
        }
        match watch {
            Some((action, before)) => self.tutorial_after(&action, before),
            None if std::mem::take(&mut self.tutorial.dead) => {
                self.tutorial.dead_keys = self.tutorial.dead_keys.saturating_add(1);
            }
            None => {}
        }
        self.live_after(&seen, live);
    }

    fn apply_action(&mut self, action: Action) {
        self.sync_plugin_marker();
        if !matches!(action, Action::Scroll { .. } | Action::PointerMoved(_)) {
            self.wheel_only_dirty = false;
        }
        match &action {
            Action::FocusChanged(focused) => {
                self.focused = *focused;
                // The pointer may be anywhere now (another window).
                if !*focused {
                    self.pointer = None;
                    // A split pane resize drag cannot continue once the button
                    // release is lost to another window.
                    self.gutter_drag = None;
                    self.rail.drag = None;
                    self.scroll_bars.release();
                    // A secret shown in Settings hides (J5 §4.8).
                    let _ = self.run_in(ToolId::Settings, &Action::FocusChanged(false));
                }
                self.dirty = true;
                return;
            }
            Action::PointerMoved(at) => {
                self.pointer_moved(at);
                return;
            }
            Action::Resize { width, height } => {
                // The pointer's cell is in the old geometry; forget it
                // rather than light whatever lands there (E5). A resize drag's
                // press cell is in the old geometry too: drop it.
                self.pointer = None;
                self.gutter_drag = None;
                self.rail.drag = None;
                self.scroll_bars.release();
                // Before the next frame: an Enter queued behind the resize
                // is judged against the new size (QA-154). The size is clamped
                // (QA-8) so an absurd terminal report never sizes a layout.
                let (width, height) = terminal::clamp::clamp_dim(*width, *height);
                self.screen = Some(ratatui::layout::Rect::new(0, 0, width, height));
                self.jump_lost();
                self.dirty = true;
                // The font may have changed with the size: the event loop
                // measures the cell again (audit D2).
                self.remeasure = true;
                self.scry_resized(width, height);
                // The run panel's rows moved: approves wait to settle again.
                self.apprentice_tier3_unsettle();
                // A key capture (J2) ends: the panel moved, and the user's
                // attention with it (QA-264).
                if self.capturing_keys() {
                    let _ = self.run_in(ToolId::Settings, &action);
                }
                return;
            }
            _ => {}
        }
        self.dirty = true;
        // Jump mode works over whatever is open; anything else done ends it.
        if let Action::Jump(cmd) = action {
            self.jump_command(cmd);
            return;
        }
        self.jump = None;
        // A3: a press on a scroll bar, and the drag that follows it, belong
        // to the bar whatever lies on top or under the pointer.
        if self.scroll_bar_mouse(&action) {
            return;
        }
        // Q6: the callout's buttons and the tutorial's keys work over the
        // overlays a step asked for (help, a menu); a tutorial card takes
        // its own.
        if let Action::Tutorial(cmd) = &action {
            if !matches!(self.overlay, Some(Overlay::Tutorial(_))) {
                self.tutorial_command(*cmd);
                return;
            }
        }
        // The field role's own action (rule 12): before the overlay and the
        // view, whose open field would take it for the end of its edit.
        if action == Action::FieldExpand && !matches!(self.overlay, Some(Overlay::Field(_))) {
            self.field_expand();
            return;
        }
        // QA-2442: a field holds one line; a paste of several is shown, and
        // never joined or cut in silence.
        if let Action::Paste(text) = &action {
            if self.paste_shown(text) {
                return;
            }
        }
        if self.overlay.is_some() {
            self.apply_overlay(action);
            return;
        }
        // The Scry overlay holds focus: its keys and the mouse go to it; the
        // anchor actions, Quit, the palette and help still work.
        if self.scry.is_some() {
            self.scry_action(action);
            return;
        }
        // The actions below read the active tool's message without asking
        // it first: a value still in its field is written before they do.
        if reads_message(&action) && !self.settle_field() {
            return;
        }
        // Scry's anchor actions are app-level, asked of the active tool;
        // intercepted before it so a catch-all cannot swallow them.
        if let Action::ScryOverlay(cmd) = action {
            self.scry_command(cmd);
            return;
        }
        // Mark rows / Resize panes (Q1) take their keys first; Esc leaves.
        if self.mode.is_some() && self.mode_handle(&action) {
            return;
        }
        // The Messages panel and the waiting line are the shell's too.
        match &action {
            Action::Messages(cmd) => {
                self.messages_command(*cmd);
                return;
            }
            Action::Waiting(cmd) => {
                self.waiting_action(*cmd);
                return;
            }
            // One switch for every message editor.
            Action::EditorModeToggle => {
                self.editor_mode_toggle();
                return;
            }
            _ => {}
        }
        // Shell commands (Q1: quick menus, modes) are app-level: a tool's
        // catch-all (Recast routes stray keys to its editor) never sees them.
        if let Action::Shell(cmd) = &action {
            self.shell_action(*cmd);
            return;
        }
        // U5: the rail's keys while it has focus, Tab at the tool's edge,
        // the wheel over its bench.
        if self.rail_handle(&action) {
            return;
        }
        let marked_before = self
            .active_tool()
            .map_or(0, |t| crate::tools::marks_of(t).marked_count());
        // Insertion-reveal mode (M6) intercepts its own actions before the
        // tool sees them, so bare keys drive the mode and Esc leaves it.
        if self.insertion.is_some() && self.insertion_handle(&action) {
            return;
        }
        if let Action::Render(cmd) = &action {
            if cmd.is_app_level() {
                self.image_command(*cmd);
                return;
            }
        }
        // Resizable split panes: the resize/toggle keys are handled app-side
        // (the tool does not know its on-screen pane area). Intercepted before
        // the tool so a catch-all (Recast routes stray keys to its editor)
        // cannot swallow them.
        if matches!(
            action,
            Action::PaneGrow | Action::PaneShrink | Action::SplitToggle
        ) {
            self.resize_panes(&action);
            return;
        }
        // Quick Cast (QC1) is app-level: it reads the active tool's focused
        // request through `Sources::quick_cast_source`, so every request
        // surface gets it, and a tool's catch-all cannot swallow it.
        match &action {
            Action::QuickCast => {
                self.run_verb(crate::verbs::Verb::QuickCast);
                return;
            }
            Action::InsertionRecipe { recipe } => {
                let recipe = recipe.clone();
                if let Some(v) = self.insertion.as_mut() {
                    v.set_recipe(recipe);
                }
                self.open_insertion_dropdown();
                return;
            }
            Action::TransmuteWith(pick) => {
                let pick = pick.clone();
                self.transmute_with(&pick);
                return;
            }
            Action::QuickCastRun { cast } => {
                let id = cast.clone();
                self.run_quick_cast(&id);
                return;
            }
            Action::QuickCastScan { check } => {
                let id = check.clone();
                self.quick_cast_scan(&id);
                return;
            }
            Action::QuickCastFromFile => {
                self.open_cast_form(crate::tools::quick_cast_form::FormMode::FromFile);
                return;
            }
            Action::QuickCastNew => {
                self.open_cast_form(crate::tools::quick_cast_form::FormMode::Build);
                return;
            }
            Action::QuickCastAsk => {
                self.ask_apprentice_cast();
                return;
            }
            Action::QuickCastAskCancel => {
                self.cancel_cast_ask();
                return;
            }
            // MR: the rule commands run in Settings, the sent / original
            // switch in Traffic, from anywhere.
            Action::Rules(cmd) => {
                self.rules_action(*cmd);
                return;
            }
            // BX-E: the extension commands run in Settings, from anywhere.
            Action::BrowserExt(cmd) => {
                if self.active != ToolId::Settings.tab() {
                    self.select_tool(ToolId::Settings.tab());
                }
                let _ = self.run_in(ToolId::Settings, &Action::BrowserExt(*cmd));
                return;
            }
            _ => {}
        }
        if self.route_mouse(&action) == Handled::Yes {
            return;
        }
        // Cut: the editor deletes the selection; the app owns the
        // clipboard, so it takes the text first and copies it once the
        // bytes are really gone (a read-only editor refuses).
        let cut = (action == Action::Cut)
            .then(|| self.focused_selection())
            .flatten();
        // Copies are text: a cut of bytes that are not UTF-8 would put
        // U+FFFD on the clipboard and delete the originals for good.
        if cut.as_ref().is_some_and(|c| c.lossy) {
            self.toast(BINARY_CUT, ToastLevel::Warn);
            return;
        }
        // `find.open` starts the search where the focus is (rule 12): the
        // tree says which node's search that is (a message pane's bottom
        // bar, a list's filter).
        let action = if action == Action::Find(crate::action::FindCmd::Open) {
            self.ui_view().and_then(|v| v.find_open()).unwrap_or(action)
        } else {
            action
        };
        let mut cx =
            ToolCx::at(self.engine.clone(), self.now()).with_plugins(self.plugin_registry.clone());
        let handled = match self.tools.view_mut(self.active) {
            Some(tool) => tool.handle(&action, &mut cx),
            None => Handled::No,
        };
        self.run_requests(cx.take_requests(), 0);
        if let Some(c) = cut {
            if self.focused_len() != Some(c.len) {
                self.copy_text(c.text, "Cut", "selection");
            }
        }
        match handled {
            Handled::Yes => {}
            Handled::No => self.apply_global(action),
            Handled::Instead(other) => self.apply_global(other),
        }
        self.after_mode_action(marked_before);
        self.editor_ask();
    }

    /// Has the active tool write a value still being typed over its message
    /// ([`crate::tools::Sources::settle_field`]); false when it was refused
    /// (its field says why) and what would read the message must not run.
    pub(crate) fn settle_field(&mut self) -> bool {
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        let done = self
            .tools
            .view_mut(self.active)
            .and_then(|t| t.sources_mut())
            .is_none_or(|s| s.settle_field(&mut cx));
        self.run_requests(cx.take_requests(), 0);
        done
    }

    /// Records pointer motion (E5); dirty only when the highlighted control
    /// changes. In a context menu the hovered enabled row also becomes the
    /// selected one, so Enter and the release run what is lit.
    fn pointer_moved(&mut self, at: &PointerAt) {
        if !self.mouse.hover {
            return;
        }
        let before = self.pointer.as_ref().and_then(|p| p.region.as_ref());
        let changed = before != at.region.as_ref();
        self.pointer = Some(at.clone());
        if !changed {
            return;
        }
        self.dirty = true;
        if let (Some(Overlay::Menu(m)), Some(r)) = (&mut self.overlay, &at.region) {
            if let HitTarget::MenuRow { level, row } = r.target {
                m.hover(level, row);
            }
        }
        // M6: hovering a revealed insertion point makes it hot (menu-layout
        // §4.2), but only once the pointer has physically moved from where the
        // mode opened or last set a point hot — a stale hover must not override
        // a Tab the user just pressed (UX 9).
        if self.overlay.is_none() && self.insertion.is_some() {
            let moved = self.insertion_hover != Some((at.column, at.row));
            if let Some(index) = at.region.as_ref().and_then(|r| r.target.point_index()) {
                if moved {
                    if let Some(v) = self.insertion.as_mut() {
                        v.set_hot(index);
                    }
                    self.insertion_hover = Some((at.column, at.row));
                    self.sync_insertion_overlays();
                }
            }
        }
    }

    /// Routes an action to the open overlay; overlays trap everything.
    /// When it closes, a deferred dialog opens next.
    pub(crate) fn apply_overlay(&mut self, action: Action) {
        self.overlay_action(action);
        if self.overlay.is_none() && !self.deferred.is_empty() {
            let d = self.deferred.remove(0);
            self.show_dialog(d);
        }
        // An overlay opened from the Apprentice window returns to it (AP2).
        if self.overlay.is_none() {
            self.apprentice_restore();
        }
    }

    fn overlay_action(&mut self, action: Action) {
        let scroll_lines = self.mouse.scroll_lines;
        // Q1: a quick menu's chord over a context menu swaps to it.
        if matches!(self.overlay, Some(Overlay::Menu(_)))
            && matches!(
                action,
                Action::Shell(
                    crate::shell::quick_menu::ShellCmd::GoMenu
                        | crate::shell::quick_menu::ShellCmd::ModeMenu
                        | crate::shell::quick_menu::ShellCmd::SpaceMenu
                )
            )
        {
            if let Action::Shell(cmd) = action {
                self.shell_action(cmd);
            }
            return;
        }
        match &mut self.overlay {
            Some(Overlay::Palette(p)) => match p.handle(&action, scroll_lines) {
                palette::Outcome::Open => {}
                palette::Outcome::Close => self.overlay = None,
                palette::Outcome::Quit => self.overlay = Some(Overlay::Dialog(self.quit_dialog())),
                // PC3: a command that cannot run says why; the palette
                // stays open.
                palette::Outcome::Run(Action::PluginCommand { plugin, command })
                    if p.command_disabled(&plugin, &command) =>
                {
                    self.run_plugin_command(&plugin, &command);
                }
                palette::Outcome::Run(run) if p.disabled_reason(&run).is_some() => {
                    // UX-03-03 #1: a disabled row says why; it never runs.
                    let why = p.disabled_reason(&run).unwrap_or_default();
                    let text = format!("{} · {why}", run.title());
                    self.overlay = None;
                    self.toast(text, ToastLevel::Info);
                }
                palette::Outcome::Run(run) => {
                    self.overlay = None;
                    self.apprentice_restore();
                    self.from_palette = true;
                    self.apply(run);
                    self.from_palette = false;
                }
            },
            Some(Overlay::Dialog(d)) => {
                let (purpose, id) = (d.purpose, d.id);
                let now = self.clock.unwrap_or_else(Instant::now);
                if d.in_grace(now)
                    && matches!(
                        action,
                        Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_)
                    )
                {
                    self.drop_press = true;
                }
                // A review dialog too tall to show at once scrolls its body
                // (QA-500/QA-531); below a usable viewport it only cancels
                // (fails closed). An unknown size (nothing drawn yet) counts
                // as too small.
                let view = if d.review {
                    self.screen
                        .map(crate::shell::top_panel::overlay_area)
                        .map_or(dialog::ReviewView::TooSmall, |area| {
                            crate::ui::overlay::review_view(d, area, &self.theme)
                        })
                } else {
                    dialog::ReviewView::Full
                };
                let group_was = d.group_expanded();
                let outcome = d.handle_reviewed(&action, now, view, scroll_lines);
                // A group of flags shown or hidden (`x`, a click on its
                // token) keeps its row in view.
                if group_was != d.group_expanded() {
                    if let Some(area) = self.screen.map(crate::shell::top_panel::overlay_area) {
                        if let dialog::ReviewView::Scroll { max, .. } =
                            crate::ui::overlay::review_view(d, area, &self.theme)
                        {
                            let row = crate::ui::overlay::group_body_row(d, area, &self.theme);
                            d.scroll = row.unwrap_or(0).min(max);
                        }
                    }
                }
                let checked = d.checked();
                match outcome {
                    dialog::Outcome::Open => {}
                    // An extra button (L3/L5): the dialog closes and the
                    // tool that asked takes the next step.
                    dialog::Outcome::Extra(n) => {
                        self.overlay = None;
                        if purpose == dialog::Purpose::Apprentice {
                            self.apprentice_answer(false);
                        }
                        if purpose == dialog::Purpose::Pipe {
                            self.pipe_answer(verbs_app::PipeAnswer::Extra(n));
                        }
                        if purpose == dialog::Purpose::TransmuteRecipe {
                            self.recipe_answer(recipe_app::RecipeAnswer::Extra(n));
                        }
                        if purpose == dialog::Purpose::ScopeScan {
                            self.scope_scan_answer(scope_gate_app::Answer::Extra(n));
                        }
                        if purpose == (dialog::Purpose::Example { tutorial: true }) {
                            self.walk_forget();
                            self.example_here();
                        }
                        if let dialog::Purpose::Tool(tool) = purpose {
                            let mut cx = ToolCx::at(self.engine.clone(), self.now());
                            if let Some(m) =
                                self.tools.get_mut(tool.index()).and_then(|t| t.modal_mut())
                            {
                                m.on_dialog_extra(id, n, &mut cx);
                            }
                            self.run_requests(cx.take_requests(), 0);
                        }
                    }
                    dialog::Outcome::Cancelled => {
                        self.overlay = None;
                        match purpose {
                            dialog::Purpose::Tool(tool) => self.answer_dialog(tool, id, false, 0),
                            dialog::Purpose::SwitchProject => self.switch_pending = None,
                            dialog::Purpose::OverwriteCast => self.overwrite_cast(false),
                            // QA-1935: Full's restart cancelled, the
                            // walkthrough the question held goes on.
                            dialog::Purpose::Example { .. } => self.walk_resume(),
                            dialog::Purpose::Quit
                            | dialog::Purpose::LeaveExample
                            | dialog::Purpose::TutorialReset
                            | dialog::Purpose::ConfigBroken
                            | dialog::Purpose::Notice => {}
                            dialog::Purpose::Apprentice => self.apprentice_answer(false),
                            dialog::Purpose::Pipe => {
                                self.pipe_answer(verbs_app::PipeAnswer::Close);
                            }
                            dialog::Purpose::Vars => {}
                            dialog::Purpose::TransmuteRecipe => {
                                self.recipe_answer(recipe_app::RecipeAnswer::Close);
                            }
                            dialog::Purpose::ScopeScan => {
                                self.scope_scan_answer(scope_gate_app::Answer::Cancel);
                            }
                            dialog::Purpose::IntrusiveScan => self.intrusive_scan_answer(false),
                        }
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Quit) => {
                        self.overlay = None;
                        // Quitting denies every pending send (fail closed);
                        // the engine's shutdown does too, this names it now.
                        self.apprentice_deny_pending(
                            hexe_core::apprentice::handoff::DenyReason::AppClosed,
                        );
                        // AT9: and every approval parked on the autonomous
                        // run, as hiding its panel does.
                        self.apprentice_tier3_deny_parked(
                            hexe_core::apprentice::handoff::DenyReason::AppClosed,
                        );
                        self.apprentice.beneath = None;
                        self.should_quit = true;
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::OverwriteCast) => {
                        self.overlay = None;
                        self.overwrite_cast(true);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Example { tutorial }) => {
                        self.overlay = None;
                        self.walk_forget();
                        self.example_confirmed(example_app::ExampleExit::Enter { tutorial });
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::LeaveExample) => {
                        self.overlay = None;
                        self.example_confirmed(example_app::ExampleExit::Leave);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::TutorialReset) => {
                        self.overlay = None;
                        self.tutorial_reset_confirmed();
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::ConfigBroken) => {
                        self.overlay = None;
                        self.show_settings_section(crate::config::schema::SectionId::Problems);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Notice) => {
                        self.overlay = None;
                    }

                    dialog::Outcome::Confirmed(dialog::Purpose::Apprentice) => {
                        self.overlay = None;
                        self.apprentice_answer(true);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Vars) => {
                        self.overlay = None;
                        self.vars_reload();
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::ScopeScan) => {
                        self.overlay = None;
                        self.scope_scan_answer(scope_gate_app::Answer::Once);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::IntrusiveScan) => {
                        self.overlay = None;
                        self.intrusive_scan_answer(true);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::TransmuteRecipe) => {
                        self.overlay = None;
                        self.recipe_answer(recipe_app::RecipeAnswer::Confirm);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Pipe) => {
                        self.overlay = None;
                        self.pipe_answer(verbs_app::PipeAnswer::Transmute);
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::SwitchProject) => {
                        self.overlay = None;
                        if let Some(pending) = self.switch_pending.take() {
                            self.confirm_switch(pending);
                        }
                    }
                    dialog::Outcome::Confirmed(dialog::Purpose::Tool(tool)) => {
                        self.overlay = None;
                        if checked {
                            self.answer_checked_dialog(tool, id, 0);
                        } else {
                            self.answer_dialog(tool, id, true, 0);
                        }
                    }
                }
            }
            Some(Overlay::Help(h)) => match h.handle(&action, scroll_lines) {
                help::Outcome::Open => {}
                help::Outcome::Close => self.overlay = None,
                help::Outcome::Run(run) => {
                    self.overlay = None;
                    self.apprentice_restore();
                    self.from_palette = true;
                    self.apply(run);
                    self.from_palette = false;
                }
            },
            Some(Overlay::Walkthrough(_)) => self.walkthrough_action(&action),
            Some(Overlay::Terminal(_)) => self.terminal_action(&action),
            Some(Overlay::Colours(_)) => self.colours_action(&action),
            Some(Overlay::Setup(_)) => self.setup_action(&action),
            Some(Overlay::Menu(m)) => match m.handle_at(&action, self.clock) {
                menu::Outcome::Open => {}
                menu::Outcome::Close => {
                    let then = m.on_close.take();
                    self.overlay = None;
                    self.pivot = None;
                    // QC1: a Quick Cast menu closed without a pick forgets
                    // what it captured.
                    self.quick_cast = None;
                    if let Some(a) = then {
                        self.apply(*a);
                    }
                }
                menu::Outcome::Run(run) => {
                    let own = m.chain.first() == Some(&Context::Apprentice);
                    // QA-2303: a row the tutorial step refuses keeps the
                    // menu open and runs nothing (a wrong scan check is
                    // never sent).
                    if self.tutorial_refuses_row(&run) {
                        return;
                    }
                    #[cfg(test)]
                    self.menu_runs.push(run.clone());
                    self.overlay = None;
                    self.pivot = None;
                    // QC2: a row that is not a Quick Cast one forgets the
                    // capture (a check row of the insertion dropdown).
                    let cast_row = matches!(
                        run,
                        Action::QuickCast
                            | Action::QuickCastRun { .. }
                            | Action::QuickCastScan { .. }
                            | Action::QuickCastFromFile
                            | Action::QuickCastNew
                            | Action::QuickCastAsk
                    );
                    if !cast_row {
                        self.quick_cast = None;
                    }
                    // A menu of the Apprentice window (the `about` line)
                    // returns to it before its row runs there; a pane's menu
                    // opened over it (QA-2173) runs its row on the pane, and
                    // the window returns once nothing else is open.
                    if own {
                        self.apprentice_restore();
                    }
                    self.apply(run);
                }
                menu::Outcome::Toast(text) => self.toast(text, ToastLevel::Info),
                menu::Outcome::Reopen(at) => {
                    self.overlay = None;
                    self.pivot = None;
                    self.apply(Action::ContextMenuAt(at));
                }
            },
            Some(Overlay::Projects(p)) => match p.handle(&action, &self.project, scroll_lines) {
                project_picker::Outcome::Open => {}
                project_picker::Outcome::Close => {
                    self.overlay = None;
                    // A check still running is answered into the void.
                    self.project_check = None;
                }
                project_picker::Outcome::Quit => {
                    self.project_check = None;
                    self.overlay = Some(Overlay::Dialog(self.quit_dialog()));
                }
                project_picker::Outcome::Pick(target) => {
                    let trigger = p.action();
                    self.check_project(target, trigger);
                }
            },
            Some(Overlay::Apprentice(_)) => self.apprentice_overlay_action(&action),
            Some(Overlay::CastForm(_)) => self.cast_form_action(&action),
            Some(Overlay::EntityEdit(_)) => self.entity_edit_action(&action),
            Some(Overlay::ScanParams(_)) => self.scan_params_action(&action),
            Some(Overlay::Field(_)) => self.field_action(action),
            Some(Overlay::PortInUse(_)) => self.port_prompt_action(&action),
            Some(Overlay::Quick(_)) => self.quick_action(action),
            Some(Overlay::Findings(_)) => self.findings_menu_action(action),
            Some(Overlay::Messages(_)) => self.messages_action(action),
            Some(Overlay::Consent(_)) => self.consent_action(&action),
            Some(Overlay::GoToId(_)) => self.go_to_id_action(action),
            Some(Overlay::Tutorial(_)) => self.tutorial_card_action(&action),
            None => {}
        }
    }

    // ---- Scry ------------------------------------------------------------

    /// Handles an action while the Scry overlay is open: its own keys and
    /// the mouse go to it; the anchor actions, Quit, the palette, help and
    /// the Apprentice halt still work; a palette pick of anything else
    /// closes the overlay and runs. Everything else is swallowed (the tool
    /// underneath does not see it).
    fn scry_action(&mut self, action: Action) {
        use crate::scry::Outcome;
        let engine = self.engine.clone();
        let lane = engine.as_ref().map(crate::scry::ScryLane);
        let api = lane.as_ref().map(|l| l as &dyn crate::tools::scry::ScryApi);
        let Some(scry) = self.scry.as_mut() else {
            return;
        };
        match scry.handle(&action, api) {
            Outcome::Handled => {}
            Outcome::Close => self.close_scry(),
            Outcome::Toast(text, level) => self.toast(text, level),
            Outcome::Copy(text) => self.copy_text(text, "Copied", "selection"),
            Outcome::ToTab => self.scry_to_tab(),
            Outcome::Ignored => match action {
                Action::ScryOverlay(cmd) => self.scry_command(cmd),
                Action::Quit
                | Action::CommandPalette
                | Action::Help
                | Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt) => {
                    self.apply_global(action);
                }
                _ if self.from_palette && action.is_bindable() => {
                    self.close_scry();
                    self.apply_action(action);
                }
                _ => {}
            },
        }
    }

    /// Scry's commands outside the overlay (and the anchor ones inside it).
    fn scry_command(&mut self, cmd: crate::scry::ScryOverlayCmd) {
        use crate::scry::ScryOverlayCmd as C;
        match cmd {
            C::Anchor => self.scry_mark_anchor(),
            C::Compare => self.scry_compare(),
            C::ClearAnchor => {
                let text = if self.scry_anchor.take().is_some() {
                    "Anchor A cleared"
                } else {
                    "No anchor A set"
                };
                self.toast(text, ToastLevel::Info);
                self.sync_scry_anchor();
            }
            _ if self.scry.is_none() => {
                let text = self.fill_toast_keys("Scry is not open · {scry.compare} opens it");
                self.toast(text, ToastLevel::Info);
            }
            _ => {}
        }
    }

    /// `scry.anchor`: marks the active tool's shown response as anchor A
    /// (a copy); the same one again clears it.
    fn scry_mark_anchor(&mut self) {
        let Some(item) = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).scry_source())
        else {
            self.toast(
                "Nothing to mark as A here · show a response",
                ToastLevel::Info,
            );
            return;
        };
        if item.response.is_none() {
            self.toast("No response yet · cast the request first", ToastLevel::Info);
            return;
        }
        if self
            .scry_anchor
            .as_ref()
            .is_some_and(|a| a.same_source(&item))
        {
            self.scry_anchor = None;
            self.toast("Anchor A cleared", ToastLevel::Info);
        } else {
            let label = crate::ui::ellipsize(&crate::ui::escape::escaped_text(&item.label), 22);
            let text = self.fill_toast_keys(&format!("A: {label} · {{scry.compare}} compares"));
            self.scry_anchor = Some(item);
            self.toast(text, ToastLevel::Success);
        }
        self.sync_scry_anchor();
    }

    /// `scry.compare`: opens Scry, anchor A against the shown response.
    fn scry_compare(&mut self) {
        // A tool with row marks answers with them (SCRY2).
        if let Some(marks) = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).scry_marks())
        {
            self.scry_compare_marks(marks);
            return;
        }
        let Some(a) = self.scry_anchor.clone() else {
            let text = self.fill_toast_keys("Mark a response as A first ({scry.anchor})");
            self.toast(text, ToastLevel::Info);
            return;
        };
        let Some(b) = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).scry_source())
            .filter(|b| b.response.is_some())
        else {
            self.toast(
                "Nothing to compare with A here · show a response",
                ToastLevel::Info,
            );
            return;
        };
        if a.same_source(&b) {
            self.toast(
                "This is A · show another response to compare",
                ToastLevel::Info,
            );
            return;
        }
        self.open_scry(a, b);
        if let Some(s) = self.scry.as_mut() {
            s.from_anchor = true;
        }
    }

    /// `scry.compare` in a tool with row marks: two marks compare A (marked
    /// first) with B; one compares the marked row with the selected one;
    /// none falls back to anchor A against the selected row, else says how
    /// to mark. Never guesses past two.
    fn scry_compare_marks(&mut self, marks: crate::scry::marks::ScryMarks) {
        use crate::scry::marks::ScryRow;
        // The mark action's key, else where it is (no default key on the
        // lens line: `space` is the Space menu there).
        let mark = self
            .labeler()
            .primary_full(&marks.mark, &self.chain())
            .unwrap_or_else(|| "row menu".to_owned());
        let say = |s: &mut Self, text: &str| {
            let text = s.fill_toast_keys(text);
            s.toast(text, ToastLevel::Info);
        };
        let mut marked = marks.marked.into_iter();
        match (marked.next(), marked.next(), marks.selected) {
            (Some(Err(why)), _, _) | (Some(Ok(_)), Some(Err(why)), _) => say(self, &why),
            (Some(Ok(a)), Some(Ok(b)), _) => {
                if a.same(&b) {
                    say(self, "Both marks are the same exchange · unmark one");
                } else {
                    self.open_scry_rows(a, b);
                }
            }
            (Some(Ok(_)), None, None) => {
                say(self, &format!("Mark a second row ({mark}) to compare"));
            }
            (Some(Ok(_)), None, Some(Err(why))) => say(self, &why),
            (Some(Ok(a)), None, Some(Ok(b))) => {
                if a.same(&b) {
                    say(
                        self,
                        &format!("Select another row or mark a second one ({mark})"),
                    );
                } else {
                    self.open_scry_rows(a, b);
                    if self.scry.is_some() {
                        self.toast("Comparing marked A with the selected row", ToastLevel::Info);
                    }
                }
            }
            (None, _, selected) => match (self.scry_anchor.clone(), selected) {
                (Some(a), Some(Ok(b))) => {
                    self.open_scry_rows(ScryRow::Item(Box::new(a)), b);
                    if let Some(s) = self.scry.as_mut() {
                        s.from_anchor = true;
                    }
                }
                _ => say(self, &format!("Mark two rows ({mark}) to compare")),
            },
        }
    }

    /// Opens Scry on two rows: an item in hand shows at once, a history
    /// row fills when its record arrives (`comparing…` / loading until
    /// then; a failed load is that side's inline error).
    fn open_scry_rows(&mut self, a: crate::scry::marks::ScryRow, b: crate::scry::marks::ScryRow) {
        let (a, load_a) = a.into_item();
        let (b, load_b) = b.into_item();
        self.open_scry(a, b);
        if self.scry.is_none() || (load_a.is_none() && load_b.is_none()) {
            return;
        }
        let requests = [load_a, load_b].map(|id| id.map(|id| self.scry_load(id)));
        let engine = self.engine.clone();
        let lane = engine.as_ref().map(crate::scry::ScryLane);
        let Some(scry) = self.scry.as_mut() else {
            return;
        };
        for (side, request) in requests.into_iter().enumerate() {
            if let Some(request) = request {
                scry.await_load(side, request);
            }
        }
        scry.start(lane.as_ref().map(|l| l as &dyn crate::tools::scry::ScryApi));
    }

    /// Asks the engine for history row `id` for Scry (`None`: no engine).
    fn scry_load(&mut self, id: hexe_core::history::HistoryId) -> Option<RequestId> {
        #[cfg(test)]
        if let Some(next) = self.scry_fake_loads.as_mut() {
            *next += 1;
            return Some(*next);
        }
        self.engine.as_ref().map(|e| e.load_history(id))
    }

    /// True if the terminal is below the size the layout (and the Scry
    /// overlay) is drawn at.
    pub(crate) fn screen_too_small(&self) -> bool {
        self.screen
            .is_some_and(|r| r.width < crate::ui::MIN_WIDTH || r.height < crate::ui::MIN_HEIGHT)
    }

    /// The terminal was resized: an open Scry follows the width (unless
    /// its layout was picked), or closes when it can no longer be drawn,
    /// so it never takes keys behind the "too small" notice.
    fn scry_resized(&mut self, width: u16, _height: u16) {
        if self.scry.is_none() {
            return;
        }
        if self.screen_too_small() {
            self.close_scry();
            self.toast("Scry closed · the terminal is too small", ToastLevel::Info);
        } else if let Some(s) = self.scry.as_mut() {
            s.resized(width);
        }
    }

    /// Opens the Scry overlay, `a` against `b`, and starts comparing
    /// (ignored while another overlay is open).
    pub fn open_scry(&mut self, a: crate::scry::ScryItem, b: crate::scry::ScryItem) {
        if self.overlay.is_some() {
            return;
        }
        if self.screen_too_small() {
            self.toast(
                "The terminal is too small for Scry · enlarge it",
                ToastLevel::Info,
            );
            return;
        }
        self.leave_insertion();
        let width = self.screen.map_or(120, |r| r.width);
        let mut scry = crate::scry::ScryOverlay::new(a, b, width);
        let engine = self.engine.clone();
        let lane = engine.as_ref().map(crate::scry::ScryLane);
        scry.start(lane.as_ref().map(|l| l as &dyn crate::tools::scry::ScryApi));
        self.scry = Some(Box::new(scry));
        self.dirty = true;
    }

    /// Closes the Scry overlay (anchor A stays) and cancels a comparison
    /// still running for it. The first time one opened from anchor A
    /// closes, says that A is kept and how to clear it.
    fn close_scry(&mut self) {
        let Some(scry) = self.scry.take() else {
            return;
        };
        self.dirty = true;
        if scry.pending_request().is_some() {
            if let Some(engine) = &self.engine {
                engine.cancel_scry_compare();
            }
        }
        if scry.from_anchor && self.scry_anchor.is_some() && !self.scry_kept_told {
            self.scry_kept_told = true;
            let text = self.fill_toast_keys("A kept · {scry.anchor} on A clears it");
            self.toast(text, ToastLevel::Info);
        }
    }

    /// Adds both messages of the shown part to the Scry tab's items.
    fn scry_to_tab(&mut self) {
        let Some(s) = self.scry.as_ref() else {
            return;
        };
        let part = s.part();
        let requests: Vec<AppRequest> = [("A", &s.a), ("B", &s.b)]
            .into_iter()
            .filter_map(|(name, item)| {
                item.part(part).map(|m| {
                    AppRequest::SendToScry(crate::tools::CompareSource {
                        bytes: m.clone(),
                        label: format!("Scry {name} · {} · {}", item.label, part.noun()),
                        // A Scry side is a copy without its row (UA2's
                        // way back to Traffic needs the stored exchange).
                        origin: None,
                        pasted: false,
                    })
                })
            })
            .collect();
        if requests.is_empty() {
            self.toast(format!("No {} to send", part.noun()), ToastLevel::Info);
            return;
        }
        // Handed to the Scry directly so the toast can name the item
        // numbers it gave them (its own per-item toasts are replaced).
        let mut ids = Vec::new();
        let mut follow = Vec::new();
        for request in &requests {
            let mut cx = ToolCx::at(self.engine.clone(), self.now());
            let Some(tool) = self.tools.get_mut(ToolId::Scry.index()) else {
                break;
            };
            if tool.receive(request, &mut cx) {
                ids.extend(tool.received_id());
            }
            follow.extend(
                cx.take_requests().into_iter().filter(|r| {
                    !matches!(r, AppRequest::Toast(..) | AppRequest::ToastWithKeys(..))
                }),
            );
        }
        self.run_requests(follow, 1);
        let go = format!("{{tab.select.{}}} goes there", ToolId::Scry.index() + 1);
        let text = match ids.as_slice() {
            [] => "Send to Scry: not available yet".to_owned(),
            [a, b] => format!("Sent A and B to Scry as items {a} and {b} · {go}"),
            [one] if requests.len() == 2 => {
                format!("Sent one side to Scry as item {one} · {go}")
            }
            [one] => format!("Sent the one side that has it to Scry as item {one} · {go}"),
            more => format!("Sent {} items to Scry · {go}", more.len()),
        };
        let text = self.fill_toast_keys(&text);
        self.toast(text, ToastLevel::Success);
    }

    /// True if the active tool shows the item that is anchor A.
    pub(crate) fn shows_scry_anchor(&self) -> bool {
        self.scry_anchor.as_ref().is_some_and(|a| {
            self.active_tool()
                .and_then(|t| crate::tools::sources_of(t).scry_source())
                .is_some_and(|s| a.same_source(&s))
        })
    }

    /// Tells every tool which item anchor A is, so it can badge it.
    fn sync_scry_anchor(&mut self) {
        let key = self.scry_anchor.as_ref().and_then(|a| a.key.clone());
        for tool in self.tools.iter_mut() {
            if let Some(sources) = tool.sources_mut() {
                sources.scry_anchor_changed(key.as_deref());
            }
        }
        self.dirty = true;
    }

    /// Records whether the kitty keyboard protocol is active (or HEXE's
    /// Konsole profile sends the same chords) and, when neither is, warns about actions only kitty-only keys are bound to (in
    /// the log, and in a toast unless `quiet`). True if it showed one.
    pub fn keyboard_negotiated(&mut self, enhanced: bool, quiet: bool) -> bool {
        self.terminal.caps.enhanced = enhanced;
        let enhanced = enhanced || self.terminal.csi_u_keys();
        self.enhanced_keyboard = enhanced;
        self.keyboard_known = true;
        self.dirty = true;
        if enhanced {
            return false;
        }
        let labels = self.labeler();
        let found: Vec<String> = self
            .keymap
            .kitty_only()
            .into_iter()
            .filter(|(_, a, _)| a.category() != Category::Input)
            // Kitty-only by decision (Redraw the screen: the palette runs
            // it here), so the shipped defaults still never warn.
            .filter(|(ctx, a, _)| !crate::keymap::KITTY_ONLY_BY_DECISION.contains(&(*ctx, a.id())))
            .map(|(ctx, action, keys)| {
                let keys: Vec<String> = keys.iter().map(|c| labels.full(c)).collect();
                format!(
                    "{} ({} in {})",
                    keys.join(", "),
                    action.title(),
                    ctx.title()
                )
            })
            .collect();
        for line in &found {
            tracing::warn!(
                "{line}: needs the kitty keyboard protocol, which this terminal did not enable"
            );
        }
        let text = match found.as_slice() {
            [] => return self.note_keyboard_disagreement(quiet),
            [one] => format!("{one} needs the kitty keyboard protocol · bind another key"),
            [first, rest @ ..] => format!(
                "{first} and {} more need the kitty keyboard protocol · see the log",
                rest.len()
            ),
        };
        if quiet {
            return false;
        }
        self.toast(text, ToastLevel::Warn);
        true
    }

    /// Opens the active tool's context menu for `target`; with none, says
    /// where the actions are.
    fn open_menu(&mut self, target: MenuTarget) {
        // QA-145: the tool may ask the engine again (a tool installed, a
        // wordlist created since); the open menu follows the answer.
        let active = self.active;
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(m) = self.tools.view_mut(active).and_then(|t| t.modal_mut()) {
            m.menu_opening(&mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
        // M9b: the node under the cursor leads the menu with its pivots. Ask
        // the engine off the UI thread; the reply folds in via `refresh_menu`.
        self.pivot = None;
        // EG5: the world answers. A param or cookie name selected in a
        // request editor is resolved there first (spec P3: that request's
        // endpoint param, else the whole-project name); anything else is
        // the tool's ref.
        let selection = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).graph_selection());
        // UX-01-08: a right press on a control (a column header, a chip, a
        // button) opens that control's menu, never the selected row's
        // pivots under the row's name.
        let on_control = matches!(
            &target,
            MenuTarget::Pointer(at) if matches!(at.target, Some(HitTarget::Button(_)))
        );
        let entity = self
            .active_tool()
            .and_then(crate::tools::graph_node_of)
            .filter(|_| !on_control);
        if let (Some(engine), Some(entity)) = (self.engine.as_ref(), entity) {
            if engine.graph().available() {
                let request = match selection {
                    Some(sel) => engine.entity_select_pivots(sel.message, sel.target, sel.span),
                    None => Some(engine.graph().entity_pivots(entity.clone())),
                };
                if let Some(request) = request {
                    self.pivot = Some(PivotState {
                        entity,
                        request,
                        pivots: None,
                    });
                }
            }
        }
        let Some(mut menu) = self.build_menu(&target) else {
            self.pivot = None;
            let palette = self.key_hint(&Action::CommandPalette);
            self.toast(
                format!("No menu here · {palette} lists actions"),
                ToastLevel::Info,
            );
            return;
        };
        menu.chain = self.tool_chain();
        menu.target = Some(target.clone());
        // M9b: name the node the menu stands on in its title, so it reads
        // `request #204` even while the pivots are still loading (UX-01-08:
        // the menu is titled with the thing it acts on; `Pivot` only on the
        // section).
        // A tool's own title (a scan task, UX-02-07) wins.
        if let Some(pivot) = self.pivot.as_ref().filter(|_| menu.title.is_none()) {
            menu.title = Some(pivot_entity_title(&pivot.entity));
        }
        match &target {
            MenuTarget::Pointer(at) => {
                menu.at_pointer(ratatui::layout::Position::new(at.column, at.row));
            }
            // From the keyboard the first row is highlighted, so Enter runs it;
            // a pointer-opened menu waits for the pointer. M9b safety (QA-1261):
            // while the pivots are still loading, leave a pivot menu unselected
            // so `.`+Enter can never default-activate a destructive tool row
            // (New finding / Run); `refresh_menu` lands on the first pivot once
            // the reply folds in.
            MenuTarget::Keyboard => {
                // UA2: a tool's own starting row (never a destructive one)
                // is safe to land on while the pivots load.
                let own = self
                    .active_tool()
                    .and_then(ToolView::menu_default)
                    .is_some_and(|a| menu.select_action(&a));
                if !own && self.pivot.is_none() {
                    menu.select_first();
                }
            }
        }
        self.overlay = Some(Overlay::Menu(menu));
    }

    // ---- Lens shell menus (U2) ---------------------------------------------

    /// The cell a context-line menu opens at: under its anchor `slot`, else
    /// under the line's left edge.
    fn context_anchor(&self, slot: usize) -> ratatui::layout::Position {
        // A slot the line does not draw (Recast's switcher while its tab
        // list is on the left bar) anchors where the view's own line
        // starts: beside the panel, never over it.
        let chip = crate::shell::context_line::CHIP_SLOT;
        let own = |slot: usize| self.context_anchors.get(slot).copied().flatten();
        let width = self.screen.map_or(0, |r| r.width);
        let r = own(slot).or_else(|| {
            own(chip).map(|r| ratatui::layout::Rect {
                x: r.x.max(self.panel_cols(width)),
                ..r
            })
        });
        let below = self.context_row().saturating_add(1);
        ratatui::layout::Position::new(
            r.map_or(0, |r| r.x),
            r.map_or(below, |r| r.y.saturating_add(1)),
        )
    }

    /// Opens a tool's small menu of `entries` (U3 crumb menu): under the
    /// crumb the pointer is on while it is on the context line (a click
    /// there opened it), else under the first crumb (the palette, a key),
    /// else under the switcher.
    pub(crate) fn open_rows_menu(&mut self, entries: Vec<crate::menu::Entry>) {
        use crate::shell::context_line::{CRUMB_SLOT, SWITCHER_SLOT};
        if entries.is_empty() {
            return;
        }
        let mut menu = Menu::new(entries);
        menu.chain = self.tool_chain();
        // TV5 (QA-2562): a plugin tab's actions menu opens under its
        // `[ ⋯ ]` button, whichever way it was asked for (the button, a
        // key, the palette): at the far left it was a screen away from
        // both the button and the pane. The menu is kept on screen.
        if let (Some(_), Some(button)) = (self.active_plugin_tab(), self.plugin_actions_anchor) {
            // The menu opens below its anchor cell: the button's own.
            menu.anchor = Some(ratatui::layout::Position::new(button.x, button.y));
            menu.select_first();
            self.overlay = Some(Overlay::Menu(menu));
            return;
        }
        let crumbs = self.context_anchors.get(CRUMB_SLOT..).unwrap_or_default();
        menu.anchor = Some(match self.pointer.as_ref() {
            Some(p) if p.row == self.context_row() => {
                let under = crumbs.iter().flatten().find(|r| {
                    r.y == p.row && p.column >= r.x && p.column < r.x.saturating_add(r.width)
                });
                ratatui::layout::Position::new(
                    under.map_or(p.column, |r| r.x),
                    p.row.saturating_add(1),
                )
            }
            _ if crumbs.first().copied().flatten().is_some() => self.context_anchor(CRUMB_SLOT),
            _ => self.context_anchor(SWITCHER_SLOT),
        });
        menu.select_first();
        // QA K1: a picker opens on its ticked row (the current choice).
        let ticked = menu.entries().iter().find_map(|e| match e {
            crate::menu::Entry::Item(i) if i.checked == Some(true) => Some(i.action.clone()),
            _ => None,
        });
        if let Some(action) = ticked {
            menu.select_action(&action);
        }
        self.overlay = Some(Overlay::Menu(menu));
        // A list that opens from an engine answer (Map › Restore removed
        // entries…) is not drawn by an input's redraw.
        self.dirty = true;
    }

    /// Opens the lens menu (the context line's chip, shell.md L7): `Go to`
    /// each lens, then the tools with no lens. The shown one is checked.
    fn open_lens_menu(&mut self) {
        use crate::menu::{Entry, Item};
        use crate::shell::lens::{self, Lens};
        // The registry's word on the active tab: a plugin tab is no
        // built-in, whatever its view answers.
        let active = self.active_builtin();
        let shown = self.lens_shown();
        let mut entries: Vec<Entry> = Lens::ALL
            .into_iter()
            .map(|l| Entry::Item(Item::new(l.go_action()).checked(shown == Some(l))))
            .collect();
        entries.push(Entry::Separator);
        for (tool, action, label) in lens::places() {
            entries.push(Entry::Item(
                Item::new(action)
                    .label(label)
                    .checked(shown.is_none() && active == Some(tool)),
            ));
        }
        // TV3: plugin tabs are places too, after the built-in ones.
        for place in self.plugin_places() {
            entries.push(Entry::Item(
                Item::new(Action::SelectTab(place.id))
                    .label(format!(
                        "{} {}",
                        crate::tools::plugin_tab::marker(&self.theme),
                        place.title
                    ))
                    .checked(self.active == place.id),
            ));
        }
        let mut menu = Menu::new(entries);
        menu.chain = self.tool_chain();
        menu.anchor = Some(self.context_anchor(crate::shell::context_line::CHIP_SLOT));
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// The lens the active tool shows, if any (from its context line).
    pub(crate) fn lens_shown(&self) -> Option<crate::shell::lens::Lens> {
        let tool = self.active_tool()?;
        // TV5: a plugin view listed under a lens counts as that lens
        // (the rail marks it, the lens menu checks it); its context line
        // stays the tab's own.
        if let Some(lens) = tool.plugin_tab().and_then(|t| t.lens()) {
            return Some(lens);
        }
        let cx = self.render_cx(false);
        crate::tools::context_line_of(tool, &cx).lens
    }

    /// The context the active tool renders with (`ui::render`); the lens
    /// menus build the context line from the same one.
    pub(crate) fn render_cx(&self, show_focus: bool) -> crate::tools::RenderCx<'_> {
        crate::tools::RenderCx {
            theme: &self.theme,
            labels: self.labeler(),
            show_focus,
            values: crate::tools::Values {
                listener: &self.proxy.listener,
                config_dir: &self.config_dir,
                proxy_status: &self.proxy.status_line,
                cert_url: &self.proxy.cert_url,
                ca_path: &self.proxy.ca_path,
                proxy_down: self.proxy.down_reason(),
            },
            images: self.image_cx(),
            level: crate::shell::levels::Level::of(self.screen.map_or(0, |r| r.width)),
            now: crate::tools::wall_now(),
            scope_enforced: self.manual_enforcement,
            side_page: self.rail_shown() && self.side_page().is_some(),
            rail: self.rail_shown(),
        }
    }

    /// Opens the menu of the active tool's views or tabs (a collapsed
    /// switcher on the context line): its items, then its inner views.
    fn open_view_menu(&mut self) {
        use crate::menu::{Entry, Item};
        let Some(tool) = self.active_tool() else {
            return;
        };
        let cx = self.render_cx(false);
        let line = crate::tools::context_line_of(tool, &cx);
        let mut entries: Vec<Entry> = Vec::new();
        let item = |i: &crate::shell::context_line::Item| {
            Entry::Item(
                Item::new(i.press.clone())
                    .label(i.label.clone())
                    .checked(i.active),
            )
        };
        if let Some(sw) = &line.switcher {
            entries.extend(sw.items.iter().map(item));
        }
        if !line.inner.is_empty() {
            if !entries.is_empty() {
                entries.push(Entry::Separator);
            }
            entries.extend(line.inner.iter().map(item));
        }
        // QA-2754: the filters that are on, each a checked row that turns
        // it off (the `● +N` chip of a short line opens this menu).
        let on: Vec<Entry> = line
            .chips
            .iter()
            .filter(|c| c.on && !c.command)
            .map(|c| {
                Entry::Item(
                    Item::new(c.action.clone())
                        .label(c.label.clone())
                        .checked(true),
                )
            })
            .collect();
        if !on.is_empty() {
            if !entries.is_empty() {
                entries.push(Entry::Separator);
            }
            entries.extend(on);
        }
        drop(line);
        if entries.is_empty() {
            self.toast("No other views here", ToastLevel::Info);
            return;
        }
        let mut menu = Menu::new(entries);
        menu.chain = self.tool_chain();
        menu.anchor = Some(self.context_anchor(crate::shell::context_line::SWITCHER_SLOT));
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// UX-01-02: the focused list's column menu, by keyboard (the header's
    /// right-press menu), titled with its column.
    fn open_column_menu(&mut self) {
        let Some((title, mut menu)) = self.active_tool().and_then(|t| t.column_menu()) else {
            self.toast("No columns here", ToastLevel::Info);
            return;
        };
        menu.chain = self.tool_chain();
        menu.title = Some(title);
        menu.anchor = Some(self.context_anchor(crate::shell::context_line::SWITCHER_SLOT));
        menu.select_first();
        self.pivot = None;
        self.overlay = Some(Overlay::Menu(menu));
    }

    // ---- Insertion-reveal mode (M6) --------------------------------------

    /// Gives insertion mode first refusal on an action. Returns true when it
    /// consumed it (so the tool never sees it).
    fn insertion_handle(&mut self, action: &Action) -> bool {
        match action {
            Action::Insertion(cmd) => {
                self.insertion_command(*cmd);
                true
            }
            Action::InsertionOpenAt(index) => {
                self.insertion_open_at(*index);
                true
            }
            Action::InsertionScan { check } => {
                self.insertion_scan(*check);
                true
            }
            // Esc leaves the mode first (keybindings §4.3).
            Action::Cancel => {
                self.leave_insertion();
                true
            }
            // A click on a point opens its dropdown; a click elsewhere leaves
            // the mode and falls through so the pane still focuses.
            Action::Click(at) | Action::DoubleClick(at) => {
                match at.target.as_ref().and_then(HitTarget::point_index) {
                    Some(index) => {
                        self.insertion_open_at(index);
                        true
                    }
                    // UX-03-06 #2: a click on the host request's other
                    // text keeps the mode and says why nothing opened.
                    None if self.insertion.as_ref().is_some_and(|v| {
                        at.target.as_ref().and_then(HitTarget::pane) == Some((v.tool(), v.pane()))
                    }) =>
                    {
                        self.toast("Not an insertion point · Esc leaves", ToastLevel::Info);
                        true
                    }
                    // The words of the tutorial's card, which lies over the
                    // app, are not elsewhere.
                    None if at.target == Some(HitTarget::Overlay) => true,
                    None => {
                        self.leave_insertion();
                        false
                    }
                }
            }
            _ => false,
        }
    }

    /// Toggles insertion-reveal mode on the focused request pane. Entering
    /// discovers the points, paints the candidate overlays on the host editor
    /// and makes `[insertion]` the innermost context; leaving clears them.
    fn toggle_insertion(&mut self) {
        if self.insertion.is_some() {
            self.leave_insertion();
            return;
        }
        // Q1: one mode at a time.
        self.leave_mode();
        let active = self.active;
        // UX-03-03 #2: from the Traffic list, the selected row's exchange
        // opens on its request first (one action, no `focus one`).
        if let Some(tool) = self.tools.view_mut(active) {
            let no_host = tool
                .sources_mut()
                .and_then(|s| s.insertion_host())
                .is_none();
            if no_host && tool.lens_data_mut().is_some_and(|l| l.open_for_insertion()) {
                self.dirty = true;
            }
        }
        // Three outcomes, kept apart so the toast is accurate (QA-1152): the
        // focused pane is not a request editor (`NoHost`), the request has no
        // insertion points (`NoPoints`), or the view is `Ready`.
        enum Reveal {
            NoHost,
            NoPoints,
            Ready(Box<crate::tools::insertion::InsertionView>),
        }
        let registry = self.plugin_registry.clone();
        let outcome = self.tools.view_mut(active).map(|tool| {
            let pane = tool.panes().focus();
            let Some((on, editor)) = tool.sources_mut().and_then(|s| s.insertion_host()) else {
                return Reveal::NoHost;
            };
            let msg = editor.message().clone();
            match crate::tools::insertion::InsertionView::discover_in(
                active,
                pane,
                &msg,
                registry.as_ref(),
            ) {
                Some(mut view) => {
                    editor.set_overlays(view.overlays());
                    // SC4: one row under the text for the Structural strip
                    // (SC7: and one for the Inside strip), and one more for
                    // the legend when the editor has no status row of its
                    // own (a bordered host), so the order stays text ·
                    // strips · legend.
                    let strip =
                        u16::from(!view.chips().is_empty()) + u16::from(!view.layered().is_empty());
                    let legend = u16::from(strip > 0 && editor.view().status.is_none());
                    editor.set_footer_rows(strip + legend);
                    view.set_on(on);
                    Reveal::Ready(Box::new(view))
                }
                None => Reveal::NoPoints,
            }
        });
        match outcome {
            Some(Reveal::Ready(view)) => {
                self.insertion = Some(*view);
                // Ignore a hover until the pointer actually moves, so a stale
                // pointer sitting over a point cannot steal the selection from
                // Tab the moment the mode opens (UX 9).
                self.insertion_hover = self.pointer.as_ref().map(|p| (p.column, p.row));
                self.dirty = true;
                self.toast(
                    "Insertion mode · Tab next · Enter for checks · Esc leaves",
                    ToastLevel::Info,
                );
            }
            Some(Reveal::NoPoints) => {
                self.toast("No insertion points in this request", ToastLevel::Info);
            }
            // No request editor is focused (a list, the Response pane, …), or
            // the selected row's request is still being read: reveal is a
            // request-pane feature (QA-1152, menu-layout §4.2). Kept within
            // the 48-cell built-in-toast budget (shell spec §5).
            Some(Reveal::NoHost) | None => {
                self.toast("Points need a loaded request · focus one", ToastLevel::Info)
            }
        }
    }

    /// Leaves insertion mode, clearing the host editor's candidate overlays.
    pub fn leave_insertion(&mut self) {
        let Some(view) = self.insertion.take() else {
            return;
        };
        self.insertion_hover = None;
        if let Some(editor) = points_editor(&mut self.tools, &view) {
            editor.set_overlays(Vec::new());
            editor.set_footer_rows(0);
        }
        self.dirty = true;
    }

    /// Insertion mode belongs to one request (QA-INS-3): its bytes, its
    /// points and its target. It ends as soon as another one is shown (a row,
    /// a tab, a lens), the keys go elsewhere, or the bytes are no longer those
    /// the points were found in. A list open at a point closes with it.
    fn insertion_follow(&mut self) {
        let Some(view) = &self.insertion else { return };
        let Some(on) = view.on() else { return };
        let tool = self.tools.view(view.tool());
        let shown = tool.and_then(|t| crate::tools::sources_of(t).points_shown());
        let same = shown == Some(on)
            && !self.rail_focused()
            && points_editor(&mut self.tools, view).is_some_and(|editor| {
                // The pane's message is the view's own copy until an edit.
                let (now, then) = (editor.message().as_bytes(), view.request().as_bytes());
                std::ptr::eq(now, then) || now == then
            });
        if same {
            return;
        }
        self.leave_insertion();
        let list = match &self.overlay {
            Some(Overlay::Menu(m)) => m.chain.first() == Some(&Context::Insertion),
            _ => false,
        };
        if list {
            self.overlay = None;
            self.quick_cast = None;
            self.toast(
                "The request changed · pick the point again",
                ToastLevel::Info,
            );
        }
    }

    /// Re-paints the host editor's candidate overlays after a hot/mark change.
    fn sync_insertion_overlays(&mut self) {
        let Some(view) = &self.insertion else { return };
        if let Some(editor) = points_editor(&mut self.tools, view) {
            editor.set_overlays(view.overlays());
        }
        self.dirty = true;
    }

    /// Runs an insertion-mode command (`[insertion]` keys).
    fn insertion_command(&mut self, cmd: crate::action::InsertionCmd) {
        use crate::action::InsertionCmd as C;
        match cmd {
            C::Toggle => self.toggle_insertion(),
            C::Leave => self.leave_insertion(),
            C::Open => self.open_insertion_dropdown(),
            C::QuickScan => self.insertion_quick_scan(),
            C::Families => self.open_structural_families(),
            C::InsidePoints => self.open_inside_points(),
            C::Inside => {
                let compact = self.structural_compact();
                let moved = self.insertion.as_mut().is_some_and(|v| v.jump_inside());
                if !moved {
                    self.toast("No points inside encoded values here", ToastLevel::Info);
                } else if compact
                    && self
                        .insertion
                        .as_ref()
                        .is_some_and(|v| v.hot_layered().is_some())
                {
                    // The compact strip shows no chips: pick a point.
                    self.sync_insertion_overlays();
                    self.open_inside_points();
                    return;
                }
                self.sync_insertion_overlays();
            }
            C::SendToRitual | C::AddToRitual => {
                self.insertion_to_ritual(cmd == C::SendToRitual);
            }
            C::Structural => {
                let compact = self.structural_compact();
                let moved = self.insertion.as_mut().is_some_and(|v| v.jump_structural());
                if !moved {
                    self.toast("No structural points in this request", ToastLevel::Info);
                } else if compact
                    && self
                        .insertion
                        .as_ref()
                        .is_some_and(|v| v.hot_structural().is_some())
                {
                    // The compact strip shows no chips: pick a family.
                    self.sync_insertion_overlays();
                    self.open_structural_families();
                    return;
                }
                self.sync_insertion_overlays();
            }
            C::Next | C::Prev | C::LineNext | C::LinePrev | C::Mark | C::ClearMarks => {
                if let Some(v) = self.insertion.as_mut() {
                    match cmd {
                        // SC4: Tab walks every point, the strip included.
                        C::Next => v.walk(true),
                        C::Prev => v.walk(false),
                        C::LineNext => v.step_line(true),
                        C::LinePrev => v.step_line(false),
                        C::Mark => v.toggle_mark(),
                        C::ClearMarks => v.clear_marks(),
                        _ => {}
                    }
                }
                self.sync_insertion_overlays();
            }
        }
    }

    /// True when the Structural strip draws its compact form (§3: the lens
    /// shell's one-column width).
    pub(crate) fn structural_compact(&self) -> bool {
        self.screen
            .is_some_and(|r| r.width < crate::shell::levels::TWO_COLUMNS)
    }

    /// Opens the Structural families menu (the strip label's click).
    fn open_structural_families(&mut self) {
        let Some(view) = self.insertion.as_ref() else {
            return;
        };
        if view.chips().is_empty() {
            return;
        }
        let mut menu = view.families_menu();
        menu.chain = self.chain();
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// Opens the menu of every layered point (the Inside label's click).
    fn open_inside_points(&mut self) {
        let Some(view) = self.insertion.as_ref() else {
            return;
        };
        if view.layered().is_empty() {
            return;
        }
        let mut menu = view.inside_menu();
        menu.chain = self.chain();
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// SC7 §5: the hot point to Ritual (explicit only, never Auto): a new
    /// tab holding it (`new_tab`), or added to the tab holding this
    /// request, replacing the carrier point it overlaps.
    fn insertion_to_ritual(&mut self, new_tab: bool) {
        if matches!(self.overlay, Some(Overlay::Menu(_))) {
            self.overlay = None;
        }
        let Some(view) = self.insertion.as_ref() else {
            return;
        };
        let Some(point) = view.hot_point().cloned() else {
            return;
        };
        // The request the reveal is on (SC7 review S6), not the focused
        // pane's: the points' spans index the bytes they were found in.
        let message = Some(view.request().clone());
        let target = self
            .tools
            .view(view.tool())
            .and_then(|t| crate::tools::sources_of(t).insertion_target());
        let (Some(target), Some(request)) = (target, message) else {
            self.toast("No target for this request", ToastLevel::Info);
            return;
        };
        self.run_requests(
            vec![AppRequest::AddPointToRitual {
                request,
                target,
                point: Box::new(point),
                new_tab,
            }],
            0,
        );
        self.dirty = true;
    }

    /// Selects point `index` (a click/hover) and opens its dropdown.
    fn insertion_open_at(&mut self, index: usize) {
        if let Some(v) = self.insertion.as_mut() {
            v.set_hot(index);
        }
        self.sync_insertion_overlays();
        self.open_insertion_dropdown();
    }

    /// Opens the checks∩context dropdown at the hot point (§4.5).
    fn open_insertion_dropdown(&mut self) {
        if self.tutorial.running() {
            if self.tutorial_point() {
                self.show_insertion_dropdown();
            }
            return;
        }
        // TX-T9: the recipe row's list is read again; the dropdown shows
        // it once it lands (`shelf_landed`).
        self.refresh_shelf();
        self.show_insertion_dropdown();
    }

    /// Builds and shows the dropdown (without reading the library).
    fn show_insertion_dropdown(&mut self) {
        let Some(menu) = self.insertion_dropdown() else {
            return;
        };
        self.overlay = Some(Overlay::Menu(menu));
        self.tutorial_select_lit();
        self.dirty = true;
    }

    /// The dropdown of the hot point, its first row lit. Quick Cast takes
    /// that point from here on.
    pub(crate) fn insertion_dropdown(&mut self) -> Option<Menu> {
        // The mode's own request, not the focused pane's: the point's span
        // is a place in those bytes.
        let view = self.insertion.as_ref()?;
        let (point, message) = (view.hot_point()?.clone(), view.request().clone());
        let checks = self
            .engine
            .as_ref()
            .map(|e| e.scanner_checks(&point))
            .unwrap_or_default();
        // QC2: the saved Casts fire at the hot point's span and the pane's
        // target, the point's own encoding standing in for `context`.
        let target = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).insertion_target());
        self.quick_cast = target.as_ref().map(|target| crate::tools::QuickCastSource {
            message,
            span: point.span,
            target: target.clone(),
            point: Some(point.clone()),
            base_row: self
                .active_tool()
                .and_then(|t| crate::tools::sources_of(t).insertion_base_row()),
        });
        let at = crate::tools::quick_cast::At::Point {
            point: &point,
            target: target.as_ref(),
        };
        let dir = self.casts_dir_label();
        // The tutorial teaches the checks: its callout keeps the room the
        // Saved Casts rows would take at 80x24 (its nudge line, QA-2303),
        // and its Scan step names a check row, so while it runs the
        // dropdown lists the checks flat and nothing else.
        let flat = self.tutorial.running();
        let casts = if flat {
            std::sync::Arc::new(hexe_core::cast::CastRegistry::new())
        } else {
            self.casts()
        };
        let ask = self.cast_ask_row();
        let mut menu =
            crate::tools::quick_cast::menu(at, &checks, false, &casts, &dir, ask.as_ref(), flat);
        // FIRSTRUN: with active checks off the menu says so (and where to
        // turn them on) instead of "No checks match".
        // (A point no check fits keeps its "No checks match".)
        if self
            .engine
            .as_ref()
            .is_some_and(|e| e.scanner_active_hidden(&point) > 0)
        {
            crate::tools::quick_cast::mark_active_off(&mut menu);
        }
        // SC7 §3: a plugin's point says whose it is, first.
        if let Some(id) = self
            .insertion
            .as_ref()
            .and_then(|v| v.plugin_of(&point).map(str::to_owned))
        {
            menu.prepend(vec![crate::menu::Entry::Header(format!(
                "point from plugin {} · built-in detectors found nothing here",
                crate::tools::proxy::columns::clean(&id)
            ))]);
        }
        // SC7 §4.6 / §5: a layered point goes to Ritual by explicit choice.
        if !flat && crate::tools::insertion::inside::is_layered(&point) {
            let row = |cmd: crate::action::InsertionCmd| {
                crate::menu::Entry::Item(
                    crate::menu::Item::new(Action::Insertion(cmd)).label(cmd.meta().1),
                )
            };
            menu.append(vec![
                crate::menu::Entry::Separator,
                row(crate::action::InsertionCmd::SendToRitual),
                row(crate::action::InsertionCmd::AddToRitual),
            ]);
        }
        // SC4 §5.3: at a structural point, the intrusive checks that match
        // but are off in Settings are named in one disabled row.
        let structural_hot = self
            .insertion
            .as_ref()
            .is_some_and(|v| v.hot_structural().is_some());
        let hidden = if structural_hot {
            self.engine
                .as_ref()
                .map_or(0, |e| e.scanner_intrusive_hidden(&point))
        } else {
            0
        };
        if hidden > 0 {
            menu.append(vec![
                crate::menu::Entry::Separator,
                crate::tools::quick_cast::intrusive_hidden_row(hidden),
            ]);
        }
        // TX-T9: a saved recipe for the check rows (not while the tutorial
        // lists the checks flat, and not when no check matches: U3).
        if !flat && !checks.is_empty() {
            let armed = self
                .insertion
                .as_ref()
                .and_then(|v| v.recipe().map(str::to_owned));
            menu.append(vec![
                crate::menu::Entry::Separator,
                self.insertion_recipe_row(armed.as_deref()),
            ]);
        }
        // SC3 §3: an out-of-band check with no Oracle backend is listed,
        // disabled, after the checks that can run; its row opens Settings
        // (where the Oracle is set).
        if !flat {
            let held = self
                .engine
                .as_ref()
                .map(|e| e.scanner_checks_need_oracle(&point))
                .unwrap_or_default();
            if !held.is_empty() {
                let mut rows = vec![crate::menu::Entry::Separator];
                rows.extend(held.iter().map(|c| {
                    crate::menu::Entry::Item(
                        crate::menu::Item::new(Action::Settings(
                            crate::tools::settings::actions::SettingsCmd::Show,
                        ))
                        .label(c.name())
                        .disabled_explained("needs Oracle")
                        .note("needs Oracle · opens Settings"),
                    )
                }));
                // Under the matching checks; at the root only when no check
                // matches (then there is no `Checks for …` list).
                if !menu.append_to_submenu("Checks for ", rows.clone()) {
                    menu.append(rows);
                }
            }
        }
        menu.chain = self.chain();
        menu.anchor = self.insertion_hot_cell();
        menu.select_first();
        Some(menu)
    }

    /// The top-left screen cell of the hot point in the host editor, so the
    /// dropdown opens anchored at it; `None` if it is off-screen.
    fn insertion_hot_cell(&self) -> Option<ratatui::layout::Position> {
        let view = self.insertion.as_ref()?;
        let span = view.hot_point()?.span;
        let fe = self.active_tool()?.focused_editor()?;
        let rect = fe.editor.point_cells(&[span]).into_iter().next()?.1;
        Some(ratatui::layout::Position::new(rect.x, rect.y))
    }

    /// `s` in insertion mode: re-run the last check on the hot point, or open
    /// the dropdown if none has run yet.
    fn insertion_quick_scan(&mut self) {
        let last = self
            .insertion
            .as_ref()
            .and_then(|v| v.last_check().map(str::to_owned));
        match last {
            Some(id) => self.insertion_scan_id(&id),
            None => self.open_insertion_dropdown(),
        }
    }

    /// Runs the check at `check_index` in the hot point's matched list (a
    /// "Quick scan for …" dropdown row).
    fn insertion_scan(&mut self, check_index: usize) {
        if matches!(self.overlay, Some(Overlay::Menu(_))) {
            self.overlay = None;
        }
        let Some(point) = self.insertion.as_ref().and_then(|v| v.hot_point()).cloned() else {
            return;
        };
        let checks = self
            .engine
            .as_ref()
            .map(|e| e.scanner_checks(&point))
            .unwrap_or_default();
        let Some(check) = checks.into_iter().nth(check_index) else {
            return;
        };
        self.fire_scan_armed(point, check);
    }

    /// Runs the check with id `id` on the hot point (quick-scan repeat).
    fn insertion_scan_id(&mut self, id: &str) {
        let Some(point) = self.insertion.as_ref().and_then(|v| v.hot_point()).cloned() else {
            return;
        };
        let check = self
            .engine
            .as_ref()
            .and_then(|e| e.scanner_registry().get(id).cloned());
        match check {
            Some(check) => self.fire_scan_armed(point, check),
            None => self.toast("That check is no longer loaded", ToastLevel::Info),
        }
    }

    /// Fires `check` at `point` with the insertion view's armed recipe, if
    /// any (TX-T9): a recipe that is gone or that payloads refuse fires
    /// nothing and says why.
    fn fire_scan_armed(
        &mut self,
        point: hexe_core::insertion::InsertionPoint,
        check: hexe_core::scanner::Check,
    ) {
        let view = self.insertion.as_ref();
        let on = view.and_then(|v| v.on());
        let Some(name) = view.and_then(|v| v.recipe().map(str::to_owned)) else {
            self.fire_scan(point, check);
            return;
        };
        // QA TX-T9 #5: the recipe is read from the library now, off the UI
        // thread; the check fires when it lands (`armed_resolved`).
        let Some(engine) = self.engine.as_ref() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        // Each waits for its own read (TX-REV #4); a pile-up is refused
        // out loud, never dropped.
        if self.armed_fire.len() >= MAX_ARMED_FIRES {
            self.toast(
                "Not scanned · still reading the recipe for earlier scans",
                ToastLevel::Warn,
            );
            return;
        }
        let request = engine
            .recipe_library(crate::engine::recipe_run::LibraryOp::Resolve { name: name.clone() });
        self.armed_fire.push(recipe_app::ArmedFire {
            request,
            on,
            point,
            check: Box::new(check),
            name,
        });
    }

    /// The library's answer for an armed insertion recipe: the check fires
    /// with it, if the same point of the same request is still the hot one;
    /// else nothing is sent and the toast says why.
    pub(crate) fn armed_resolved(
        &mut self,
        request: crate::engine::RequestId,
        resolved: Result<hexe_core::recipe::Recipe, String>,
    ) {
        let Some(at) = self.armed_fire.iter().position(|f| f.request == request) else {
            return;
        };
        let fire = self.armed_fire.remove(at);
        let view = self.insertion.as_ref().filter(|v| v.on() == fire.on);
        if view.and_then(|v| v.hot_point()) != Some(&fire.point) {
            self.toast(
                "Not scanned · the insertion point changed",
                ToastLevel::Warn,
            );
            return;
        }
        match recipe_app::armed_check(*fire.check, &fire.name, resolved) {
            Ok(check) => {
                if let Some(v) = self.insertion.as_mut() {
                    v.set_notice(None);
                }
                self.fire_scan(fire.point, check);
            }
            // QA-TX9-T1: a short toast (shown in the insertion bar) and
            // the whole reason in the legend under the pane and the log.
            Err(refusal) => {
                tracing::warn!(reason = %refusal.full, "insertion scan not sent");
                if let Some(v) = self.insertion.as_mut() {
                    v.set_notice(Some(refusal.full));
                }
                self.toast(refusal.toast, ToastLevel::Warn);
            }
        }
    }

    /// Fires `check` at `point` through the engine, **scope-checked**, and
    /// tells the user to watch the Scanner tab. Remembers the check for `s`.
    fn fire_scan(
        &mut self,
        point: hexe_core::insertion::InsertionPoint,
        check: hexe_core::scanner::Check,
    ) {
        let Some(engine) = self.engine.clone() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        let target = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).insertion_target());
        let Some(target) = target else {
            self.toast(
                "No target for this request · open it from Recast",
                ToastLevel::Info,
            );
            return;
        };
        let Some(template) = self.insertion.as_ref().map(|v| v.request().clone()) else {
            return;
        };
        let check_id = check.id().to_owned();
        let row = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).insertion_base_row())
            .map(|id| id.0);
        self.fire_scan_with(&engine, target, template, point, check, row);
        if let Some(v) = self.insertion.as_mut() {
            v.set_last_check(check_id);
        }
    }

    /// Fires `check` at `point` of `template` going to `target` through the
    /// engine's quick scan (**scope always attached**, `scan_quick`), and
    /// says where the results show. `row` is the history row the request
    /// came from (the scan task's base row), if any. SCOPE-MAN: a target
    /// out of scope asks first while manual enforcement is on
    /// ([`scope_gate_app`]); an excluded one is refused.
    fn fire_scan_with(
        &mut self,
        engine: &EngineHandle,
        target: hexe_core::net::Target,
        template: hexe_core::http::HttpMessage,
        point: hexe_core::insertion::InsertionPoint,
        check: hexe_core::scanner::Check,
        row: Option<i64>,
    ) {
        let request =
            crate::engine::ScanRequest::new(target, template, point, check).with_base_row(row);
        // SC5 §2.1: a check with parameters asks for them first (always,
        // even when every one has a default: one Enter confirms).
        if self.open_scan_params(engine, request.clone()) {
            return;
        }
        self.fire_scan_request(engine, request);
    }

    /// Fires a scan whose parameters are settled: an intrusive check asks
    /// first (SC4 §5.3, Cancel the default), then the scope gate.
    pub(crate) fn fire_scan_request(
        &mut self,
        engine: &EngineHandle,
        request: crate::engine::ScanRequest,
    ) {
        let intrusive = request
            .spec
            .check
            .as_ref()
            .is_some_and(hexe_core::scanner::Check::is_intrusive);
        if intrusive {
            self.ask_intrusive_scan(request);
        } else {
            self.gate_scan(engine, request);
        }
    }

    /// Starts `request` (its scope already settled), ends the insertion
    /// mode and says where the results show.
    fn launch_scan(&mut self, engine: &EngineHandle, request: crate::engine::ScanRequest) {
        engine.scan_quick(request);
        // UX-03-06 #2: the mode ends where the work starts. Not while an
        // armed quick scan still waits for its recipe (TX-REV #4): that one
        // fires at the mode's hot point when its read lands, and the mode
        // ends with the last of them.
        if self.armed_fire.is_empty() {
            self.leave_insertion();
        }
        let go = self.key_hint(&Action::Scanner(crate::action::ScannerCmd::Show));
        self.toast(
            format!("Scanning… · {go} watches results"),
            ToastLevel::Info,
        );
    }

    // ---- Quick Cast (QC1) ------------------------------------------------

    /// `scan.quick_cast` (the Quick Cast verb): captures the focused request
    /// editor's message, selection (or caret) and target, and opens the one
    /// fuzz menu (saved Casts, the checks for the selection's context, New
    /// Cast...). The capture is what a picked row fires at, whatever has
    /// focus by then.
    fn open_quick_cast(&mut self) {
        let source = match self
            .active_tool()
            .map(|t| crate::tools::sources_of(t).quick_cast_source())
        {
            Some(Ok(mut source)) => {
                source.base_row = self
                    .active_tool()
                    .and_then(|t| crate::tools::sources_of(t).insertion_base_row());
                source
            }
            Some(Err(why)) => {
                self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                return;
            }
            None => {
                let why = crate::tools::QUICK_CAST_NO_REQUEST;
                self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                return;
            }
        };
        let dir = self.casts_dir_label();
        let (checks, any) = self.selection_checks(&source);
        // QC4: the Apprentice row reads the driver's current state.
        let covered = self.overlay.is_some();
        self.refresh_apprentice();
        // That refresh may have opened a waiting ask's Cast form: it wins.
        if !covered && matches!(self.overlay, Some(Overlay::CastForm(_))) {
            return;
        }
        let ask = self.cast_ask_row();
        let at = crate::tools::quick_cast::At::Selection(&source);
        let mut menu = crate::tools::quick_cast::menu(
            at,
            &checks,
            any,
            &self.casts(),
            &dir,
            ask.as_ref(),
            false,
        );
        // FIRSTRUN: with active checks off the menu says so.
        if self.engine.as_ref().is_some_and(|e| !e.active_checks()) {
            crate::tools::quick_cast::mark_active_off(&mut menu);
        }
        menu.chain = self.chain();
        // Anchored at the caret of the focused editor, like a keyboard menu.
        menu.anchor = self
            .active_tool()
            .and_then(|t| t.focused_editor())
            .and_then(|fe| fe.editor.caret_cell());
        menu.select_first();
        self.quick_cast = Some(source);
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// What the open Quick Cast menu captured (tests).
    #[cfg(test)]
    pub(crate) fn quick_cast_capture(&self) -> Option<&crate::tools::QuickCastSource> {
        self.quick_cast.as_ref()
    }

    /// The user's casts folder as shown (home as `~`), for the teaching row
    /// of an empty Quick Cast menu.
    fn casts_dir_label(&self) -> String {
        self.engine
            .as_ref()
            .and_then(EngineHandle::casts_user_dir)
            .map_or_else(
                || "<config>/casts".to_owned(),
                |d| display_dir(&d, self.home_dir.as_deref()),
            )
    }

    /// The loaded casts: the engine's, or the built-ins before it is up (the
    /// menu can open; Ritual says the engine is starting if a row runs).
    fn casts(&self) -> std::sync::Arc<hexe_core::cast::CastRegistry> {
        match &self.engine {
            Some(engine) => engine.casts(),
            None => {
                std::sync::Arc::new(hexe_core::cast::CastRegistry::builtin().unwrap_or_default())
            }
        }
    }

    /// A Quick Cast menu row: compiles cast `id` against the captured
    /// request and hands the attack to Ritual, which opens a `Cast: <name>`
    /// tab and starts it (scope-checked by the engine as any attack).
    fn run_quick_cast(&mut self, id: &str) {
        let Some(source) = self.quick_cast.take() else {
            let key = self.key_hint(&Action::QuickCast);
            self.toast(
                crate::tools::quick_cast_toast(&format!("nothing captured — {key} opens it")),
                ToastLevel::Info,
            );
            return;
        };
        let registry = self.casts();
        let Some(cast) = registry.get(id) else {
            self.toast(
                crate::tools::quick_cast_toast("that saved Cast is no longer loaded"),
                ToastLevel::Info,
            );
            return;
        };
        self.run_cast(cast, source);
    }

    /// The checks for `source`'s selection (QC2): those its classified
    /// context matches through the engine join (intrusive gating applied),
    /// else (P0.1, `true`) every loaded check; none for a caret or before
    /// the engine is up.
    fn selection_checks(
        &self,
        source: &crate::tools::QuickCastSource,
    ) -> (Vec<hexe_core::scanner::Check>, bool) {
        let Some(engine) = &self.engine else {
            return (Vec::new(), false);
        };
        match hexe_core::insertion::InsertionPoint::from_selection(&source.message, source.span) {
            Ok(p) if !p.span.is_empty() => {
                let mut checks = if p.context == hexe_core::insertion::Context::Custom {
                    Vec::new()
                } else {
                    engine.scanner_checks(&p)
                };
                let any = checks.is_empty();
                if any {
                    checks = engine.scanner_checks_any();
                }
                // P0.1: the check Quick Cast ran last leads its group.
                if let Some(i) = self
                    .last_cast
                    .as_deref()
                    .and_then(|last| checks.iter().position(|c| c.id() == last))
                {
                    let last = checks.remove(i);
                    checks.insert(0, last);
                }
                (checks, any)
            }
            _ => (Vec::new(), false),
        }
    }

    /// A `Checks for <context>` row of the Quick Cast menu (QC2): fires
    /// check `id` at the captured selection through the quick scan.
    fn quick_cast_scan(&mut self, id: &str) {
        let Some(source) = self.quick_cast.take() else {
            return;
        };
        let Some(engine) = self.engine.clone() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        // QA-2419: a selection over the head's line breaks cannot frame a
        // probe either (the same rule as a Cast).
        let point = match hexe_core::insertion::InsertionPoint::from_selection(
            &source.message,
            source.span,
        )
        .map_err(hexe_core::cast::CastError::from)
        .and_then(|p| {
            hexe_core::cast::check_framing(&source.message, source.span)?;
            Ok(p)
        }) {
            Ok(p) => p,
            Err(e) => {
                self.toast(
                    crate::tools::quick_cast_toast(&e.to_string()),
                    ToastLevel::Warn,
                );
                return;
            }
        };
        // Through the join again, so the intrusive gate still holds (every
        // loaded check, gated the same way, when none matches the context).
        let (checks, _) = self.selection_checks(&source);
        match checks.into_iter().find(|c| c.id() == id) {
            Some(check) => {
                self.last_cast = Some(check.id().to_owned());
                let row = source.base_row.map(|id| id.0);
                self.fire_scan_with(&engine, source.target, source.message, point, check, row);
            }
            None => self.toast("That check is no longer loaded", ToastLevel::Info),
        }
    }

    /// Compiles `cast` against `source` (its discovered point if any, else
    /// the selection) and hands the attack to Ritual, which opens a
    /// `Quick Cast: <name>` tab and starts it (scope-checked by the engine
    /// as any attack).
    fn run_cast(&mut self, cast: &hexe_core::cast::Cast, source: crate::tools::QuickCastSource) {
        let compiled = match &source.point {
            Some(point) => cast.compile_at(source.target, &source.message, point),
            None => cast.compile(source.target, &source.message, source.span),
        };
        match compiled {
            Ok(config) => {
                self.run_requests(
                    vec![AppRequest::RunCast {
                        config: Box::new(config),
                        name: cast.name().to_owned(),
                    }],
                    0,
                );
            }
            Err(hexe_core::cast::CastError::WrapNeedsSelection) => {
                self.toast(
                    crate::tools::quick_cast_toast(crate::tools::QUICK_CAST_NEEDS_SELECTION),
                    ToastLevel::Info,
                );
            }
            Err(e) => {
                let text = crate::tools::proxy::columns::clean(&e.to_string());
                self.toast(
                    crate::tools::proxy::columns::fit(&crate::tools::quick_cast_toast(&text), 80),
                    ToastLevel::Warn,
                );
            }
        }
    }

    // ---- Quick Cast forms (QC2) ------------------------------------------

    /// New Cast from file… / New Cast…: opens the form over the selection
    /// the Quick Cast menu captured, or (from the palette) the focused one.
    fn open_cast_form(&mut self, mode: crate::tools::quick_cast_form::FormMode) {
        use crate::tools::quick_cast_form::{CastForm, FormMode};
        let source = match self.quick_cast.take() {
            Some(s) => s,
            None => match self
                .active_tool()
                .map(|t| crate::tools::sources_of(t).quick_cast_source())
            {
                Some(Ok(s)) => s,
                Some(Err(why)) => {
                    self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                    return;
                }
                None => {
                    let why = crate::tools::QUICK_CAST_NO_REQUEST;
                    self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                    return;
                }
            },
        };
        let dir = self.casts_dir_label();
        let home = self.home_dir.clone();
        let form = match mode {
            FormMode::FromFile => {
                CastForm::from_file(source, self.cast_last_path.as_deref(), home, dir)
            }
            FormMode::Build => CastForm::build(source, home, dir),
        };
        self.overlay = Some(Overlay::CastForm(Box::new(form)));
        self.dirty = true;
    }

    /// An action while a Quick Cast form is open.
    fn cast_form_action(&mut self, action: &Action) {
        use crate::tools::quick_cast_form::FormOutcome;
        let Some(Overlay::CastForm(form)) = &mut self.overlay else {
            return;
        };
        match form.handle(action) {
            FormOutcome::Submit => self.submit_cast_form(),
            FormOutcome::Cancel => {
                self.overlay = None;
                self.cast_pending = None;
            }
            FormOutcome::Edited | FormOutcome::Ignored => {}
        }
    }

    /// The open form, if it is one.
    fn cast_form_mut(&mut self) -> Option<&mut crate::tools::quick_cast_form::CastForm> {
        match &mut self.overlay {
            Some(Overlay::CastForm(f)) => Some(f),
            _ => None,
        }
    }

    /// Run (Enter on the last field, `[ Run ]`): the configurator builds
    /// its Cast and runs it (saving first when asked); the from-file
    /// prompt has the file checked off the UI thread first.
    fn submit_cast_form(&mut self) {
        use crate::tools::quick_cast_form::{Field, FormMode, Waiting};
        let engine = self.engine.clone();
        let Some(form) = self.cast_form_mut() else {
            return;
        };
        match form.mode {
            FormMode::FromFile => {
                let path = match form.file_path(Field::Path) {
                    Ok(p) => p,
                    Err(e) => {
                        form.error = Some((Field::Path, e));
                        return;
                    }
                };
                let Some(engine) = engine else {
                    form.error = Some((Field::Path, "the engine is still starting".into()));
                    return;
                };
                let req = engine.ritual_check_file(path);
                form.waiting = Some(Waiting::File(req));
            }
            FormMode::Build => {
                let cast = match form.build_cast() {
                    Ok(c) => c,
                    Err((field, e)) => {
                        form.focus = field;
                        form.error = Some((field, e));
                        return;
                    }
                };
                match form.save.dest() {
                    None => {
                        let source = form.source.clone();
                        self.overlay = None;
                        self.run_cast(&cast, source);
                    }
                    Some(dest) => self.save_then_run(cast, dest, false),
                }
            }
        }
    }

    /// Saves `cast` to `dest` (off the UI thread), the form waiting; it
    /// runs when the engine says it was written.
    fn save_then_run(
        &mut self,
        cast: hexe_core::cast::Cast,
        dest: hexe_core::cast::SaveDest,
        overwrite: bool,
    ) {
        use crate::tools::quick_cast_form::{Field, FormMode, Waiting};
        let engine = self.engine.clone();
        let Some(form) = self.cast_form_mut() else {
            return;
        };
        let field = if form.mode == FormMode::FromFile {
            Field::SaveAs
        } else {
            Field::Save
        };
        let Some(engine) = engine else {
            form.error = Some((field, "the engine is still starting".into()));
            return;
        };
        if dest == hexe_core::cast::SaveDest::Project && !engine.casts_project_open() {
            form.error = Some((field, "no project is open · save to config".into()));
            return;
        }
        let req = engine.cast_save(cast.clone(), dest, overwrite);
        form.waiting = Some(Waiting::Save(req));
        form.error = None;
        self.cast_pending = Some(PendingCast {
            cast,
            dest,
            parked: None,
        });
    }

    /// The from-file check came back (QC2).
    fn cast_file_checked(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<u64, String>,
    ) {
        use crate::tools::quick_cast_form::{Field, Waiting};
        let Some(form) = self.cast_form_mut() else {
            return;
        };
        if form.waiting != Some(Waiting::File(request)) {
            return;
        }
        form.waiting = None;
        let path = match form.file_path(Field::Path) {
            Ok(p) => p,
            Err(e) => {
                form.error = Some((Field::Path, e));
                return;
            }
        };
        let shown = crate::tools::proxy::columns::clean(&path.to_string_lossy());
        match result {
            Err(e) => form.error = Some((Field::Path, format!("{shown}: {e}"))),
            Ok(0) => form.error = Some((Field::Path, format!("{shown} is empty"))),
            Ok(_) => {
                let cast = match form.build_file_cast(&path) {
                    Ok(c) => c,
                    Err((f, e)) => {
                        form.error = Some((f, e));
                        return;
                    }
                };
                let typed = form.input(Field::Path).map(|i| i.text().to_owned());
                let save = form.save_as().is_some();
                let source = form.source.clone();
                self.cast_last_path = typed;
                if save {
                    self.save_then_run(cast, hexe_core::cast::SaveDest::User, false);
                } else {
                    self.overlay = None;
                    self.run_cast(&cast, source);
                }
            }
        }
    }

    /// The save came back (QC2): run the Cast, ask to overwrite, or say why.
    fn cast_saved(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<crate::engine::cast::CastSaved, hexe_core::cast::CastSaveError>,
    ) {
        use crate::tools::quick_cast_form::{Field, FormMode, Waiting};
        let ours = matches!(&self.overlay, Some(Overlay::CastForm(f))
            if f.waiting == Some(Waiting::Save(request)));
        if !ours {
            return;
        }
        let Some(Overlay::CastForm(mut form)) = self.overlay.take() else {
            return;
        };
        form.waiting = None;
        match result {
            Ok(saved) => {
                let Some(pending) = self.cast_pending.take() else {
                    return;
                };
                let path = display_dir(&saved.path, self.home_dir.as_deref());
                let mut text = format!(
                    "Saved Cast {} · {path}",
                    crate::tools::proxy::columns::fit(
                        &crate::tools::proxy::columns::clean(&saved.name),
                        32
                    )
                );
                if saved.shadows_builtin {
                    text.push_str(" · shadows the built-in");
                }
                self.toast(
                    crate::tools::proxy::columns::fit(&text, 100),
                    ToastLevel::Success,
                );
                self.run_cast(&pending.cast, form.source.clone());
            }
            Err(hexe_core::cast::CastSaveError::Exists(path)) => {
                let shown = display_dir(path, self.home_dir.as_deref());
                let mut d = Dialog::confirm(
                    ToolId::Ritual,
                    "Overwrite the saved Cast?",
                    vec![
                        format!("{shown} exists"),
                        "Overwriting replaces it; Cancel keeps it and the form".to_owned(),
                    ],
                    "Tab, Enter overwrites · Esc keeps it".to_owned(),
                    "Overwrite",
                    true,
                );
                d.purpose = dialog::Purpose::OverwriteCast;
                d.selected = dialog::Button::Cancel;
                if let Some(p) = self.cast_pending.as_mut() {
                    p.parked = Some(form);
                }
                self.show_dialog(d);
            }
            Err(e) => {
                let field = if form.mode == FormMode::FromFile {
                    Field::SaveAs
                } else {
                    Field::Save
                };
                form.error = Some((field, format!("not saved · {e}")));
                self.cast_pending = None;
                self.overlay = Some(Overlay::CastForm(form));
            }
        }
    }

    /// The overwrite question was answered (QC2): the form comes back and
    /// either saves over the file or waits for another name.
    fn overwrite_cast(&mut self, yes: bool) {
        use crate::tools::quick_cast_form::{Field, FormMode};
        let Some(mut pending) = self.cast_pending.take() else {
            return;
        };
        let Some(mut form) = pending.parked.take() else {
            return;
        };
        if !yes {
            let field = if form.mode == FormMode::FromFile {
                Field::SaveAs
            } else {
                Field::Name
            };
            form.focus = field;
            form.error = Some((field, "not saved · choose another name".into()));
            self.overlay = Some(Overlay::CastForm(form));
            return;
        }
        self.overlay = Some(Overlay::CastForm(form));
        self.save_then_run(pending.cast, pending.dest, true);
    }

    /// The active tool's context menu for `target` with the app-level rows
    /// added (V3's Create finding / Add as evidence), or `None` when there
    /// is no menu. [`AppState::open_menu`] and [`AppState::refresh_menu`] both build
    /// through here, so a rebuild never drops the app's rows (QA-130).
    fn build_menu(&self, target: &MenuTarget) -> Option<Menu> {
        let tool = self.active_tool()?;
        let base = tool.context_menu(target).filter(|m| !m.is_empty());
        // M9b: a node-only surface (the Graph view, QA-1260) has no tool menu;
        // its pivots ARE the menu. Start from an empty one so the pivots fill
        // it instead of falling back to a sibling view's dead rows.
        let mut menu = match (base, self.pivot.as_ref()) {
            (Some(menu), _) => menu,
            (None, Some(_)) => Menu::new(Vec::new()),
            (None, None) => return None,
        };
        // M9b: the entity-graph pivots lead the menu as its first section
        // (menu-layout §7.2). A `None` pivot set shows one muted `loading…`
        // row until the engine answers; `refresh_menu` folds in the real rows.
        if let Some(pivot) = &self.pivot {
            // Playtest #7: a pivot the tool menu already offers is listed
            // once, under the action's own title.
            let offered = menu.actions();
            // UA2 (MENU-01): `→ open the finding` is not offered on the
            // finding the Findings list already shows.
            let here = pivot.pivots.as_deref().map(|ps| {
                ps.iter()
                    .filter(|p| {
                        !self
                            .active_builtin()
                            .is_some_and(|t| opens_itself(t, &pivot.entity, &p.action))
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            });
            // UX-01-08: the section keeps a fixed height from the first
            // frame (rows fill in place when the pivots land).
            let alone = menu.is_empty();
            menu.prepend(menu::reserve_pivots(
                menu::pivot_entries_for(here.as_deref(), &offered),
                alone,
            ));
        }
        // A pivot-only menu whose pivots came back empty has nothing to show.
        if menu.is_empty() {
            return None;
        }
        Self::add_finding_rows(tool, &mut menu);
        // EG5b (spec P5b): the `Edit` group (`Tags…`, `Note…`) on an
        // entity's own menu; not in the Space menu's Act group. A row an
        // edit would refuse is disabled with the reason (review item 2).
        if let Some(edit) = crate::tools::sources_of(tool).menu_edit() {
            use crate::entity_edit::GraphEditCmd;
            // The entity's own reason first (`pick one method`), then the
            // project's.
            let open = self.engine.as_ref().is_some_and(|e| e.graph().available());
            let none = (!open).then_some(entity_edit_app::NO_PROJECT_SHORT);
            let row = |cmd, label: &str, blocked: Option<&'static str>| -> menu::Entry {
                let item = menu::Item::new(Action::GraphEdit(cmd)).label(label);
                match blocked.or(none) {
                    Some(why) => item.enabled_if(false, why),
                    None => item,
                }
                .into()
            };
            // QA-EG5b-1: a part whose saved row is kept untouched is
            // disabled on its own (`saved by a newer HEXE`).
            menu.append(vec![
                menu::Entry::Separator,
                menu::Entry::Header("Edit".to_owned()),
                row(GraphEditCmd::TagAdd, "Tags…", edit.tags),
                row(GraphEditCmd::NoteEdit, "Note…", edit.note),
            ]);
        }
        // I2: loaded plugins contribute context-menu items against the core
        // model. Their `items` hook runs contained (a panic disables only
        // that plugin), and each item becomes a `PluginMenuItem` action the
        // app routes back through the registry on activation.
        self.append_plugin_menu_items(&mut menu);
        // Rule 3 / interaction spec section 8: every menu item is a
        // palette action. Checked on every menu any test opens through the
        // app, not only the ones a test happens to inspect.
        #[cfg(test)]
        crate::menu::tests::assert_in_palette(&menu);
        Some(menu)
    }

    /// V3: message and row menus offer Create finding / Add as evidence
    /// after their send group, disabled with the tool's reason when there
    /// is nothing to record.
    fn add_finding_rows(tool: &dyn ToolView, menu: &mut Menu) {
        let why = crate::tools::sources_of(tool)
            .finding_source()
            .err()
            .unwrap_or_default();
        // A tool that places its own Create finding row (Target › Services'
        // `Create finding from TLS result`, S5) gets no second pair.
        let own = menu
            .actions()
            .contains(&Action::Findings(FindingsCmd::CreateFrom));
        if !own {
            menu.insert_after_sends(vec![
                menu::Item::new(Action::Findings(FindingsCmd::CreateFrom))
                    .enabled_if(why.is_empty(), why)
                    .into(),
                menu::Item::new(Action::Findings(FindingsCmd::AddEvidence))
                    .label("Add as evidence to…")
                    .enabled_if(why.is_empty(), why)
                    .into(),
            ]);
        }
        // QC1: the Quick Cast verb works only where the tool reports a
        // request with a target. The reason is the toast's wording; the row
        // explains itself (Enter on it toasts the whole reason), as a long
        // one is cut on the right.
        if menu.actions().contains(&Action::QuickCast) {
            if let Err(why) = crate::tools::sources_of(tool).quick_cast_source() {
                menu.disable_action(&Action::QuickCast, why);
                menu.explain_action(&Action::QuickCast);
            }
        }
    }

    /// The focused pane's context menu with the app's finding rows, without
    /// the pivots and plugin items (U6: the Space menu's Act group looks its
    /// verbs up here, so it offers and disables them exactly as the context
    /// menu does). Built per frame like [`ToolView::has_context_menu`].
    pub(crate) fn selection_menu(&self) -> Option<Menu> {
        let tool = self.active_tool()?;
        let mut menu = tool
            .context_menu(&MenuTarget::Keyboard)
            .filter(|m| !m.is_empty())?;
        Self::add_finding_rows(tool, &mut menu);
        Some(menu)
    }

    /// The [`MenuContext`](hexe_core::plugin::MenuContext) for the active
    /// tool's focused editor (I2): the current selection and whether it is a
    /// request or a response pane. `None` when no editor is focused.
    pub(crate) fn plugin_menu_context(&self) -> Option<hexe_core::plugin::MenuContext> {
        use hexe_core::plugin::{MenuContext, MenuSurface, Selection};
        let tool = self.active_tool()?;
        let focused = tool.focused_editor()?;
        let surface = if focused.stem.contains("request") {
            MenuSurface::Request
        } else {
            MenuSurface::Response
        };
        let selection = focused
            .editor
            .shared_selection()
            .map(|(span, bytes)| Selection {
                span,
                bytes: bytes.to_vec(),
            });
        Some(MenuContext { surface, selection })
    }

    /// Invokes a plugin's context-menu item (I2): runs the contributor's
    /// `invoke` through the registry (contained) and carries out the
    /// [`PluginEffect`](hexe_core::plugin::PluginEffect)s it asks for.
    fn run_plugin_menu_item(&mut self, plugin: &str, item: &str) {
        let (Some(registry), Some(ctx)) =
            (self.plugin_registry.clone(), self.plugin_menu_context())
        else {
            self.toast("Plugin action unavailable", ToastLevel::Info);
            return;
        };
        let effects = registry.invoke_menu(plugin, item, &ctx);
        self.run_plugin_effects(effects);
    }

    /// Carries out a selected plugin pivot (EG6): the row goes back to the
    /// plugin that offered it, and its effects run exactly as a plugin
    /// context-menu item's do.
    fn run_plugin_pivot(&mut self, plugin: &str, item: &str, entity_key: &str) {
        let Some(registry) = self.plugin_registry.clone() else {
            self.toast("Plugin action unavailable", ToastLevel::Info);
            return;
        };
        let effects = registry.invoke_graph_pivot(plugin, item, entity_key);
        self.run_plugin_effects(effects);
    }

    /// The front end's half of a plugin's effects (a notice, the clipboard,
    /// the Transmuter, a finding draft's toast).
    fn run_plugin_effects(&mut self, effects: Vec<hexe_core::plugin::PluginEffect>) {
        use hexe_core::plugin::PluginEffect;
        let mut requests = Vec::new();
        for effect in effects {
            match effect {
                PluginEffect::Notice(text) => {
                    requests.push(AppRequest::Toast(text, ToastLevel::Info));
                }
                PluginEffect::CopyToClipboard(bytes) => requests.push(AppRequest::Copy {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    what: "plugin output",
                }),
                PluginEffect::OpenTransmuter(bytes) => {
                    requests.push(AppRequest::SendToTransmuter {
                        bytes,
                        from_transmuter: false,
                    })
                }
                PluginEffect::Finding(finding) => requests.push(AppRequest::Toast(
                    format!("Plugin finding · {}", finding.title),
                    ToastLevel::Info,
                )),
                // A future effect kind this build does not know: ignore it
                // rather than mishandle it.
                _ => {}
            }
        }
        // A fresh chain: depth 0 (QA-2531: this once passed the active
        // tab's slot, so every effect was dropped from slot 4 up).
        self.run_requests(requests, 0);
    }

    /// Carries out a selected entity-graph pivot (M9b): navigation, a filter,
    /// or a send-to-tool. Id-bearing sends fetch the record off the UI thread
    /// and finish in [`AppState::complete_pivot`].
    fn run_pivot(&mut self, pa: hexe_core::graph::PivotAction) {
        use hexe_core::graph::{NodeId, PivotAction as P};
        match pa {
            P::FocusNode(node) => self.show_graph_node(node),
            P::FocusService { host, port } => {
                let node = match port {
                    Some(port) => NodeId::Service { host, port },
                    None => NodeId::Host(host),
                };
                self.show_graph_node(node);
                // UA2 (MENU-01, MAP-02): `→ run a tool on …` under the lens
                // shell lands on the Map row and opens its Run ▸ (or toasts
                // why nothing runs there), as `r` on that row does.
                self.run_requests(
                    vec![AppRequest::Run(Box::new(Action::Target(
                        crate::tools::target::actions::TargetCmd::RunAction,
                    )))],
                    0,
                );
            }
            P::Orchestrate(target) => {
                // M9c: fire the right tool on this node through Target's
                // existing scope-confirmed Run ▸ runner — never a new path.
                self.run_requests(vec![AppRequest::OrchestrateRun(target)], 0);
            }
            // QA-2263: an unseen path's card asks for its URL in Recast, the
            // discovered-URL table's own path (preloaded, never sent).
            P::SendUrlToRecast { url, host, method } => {
                self.run_requests(
                    vec![AppRequest::Run(Box::new(Action::SendUrlToRecast {
                        url,
                        host_id: host,
                        method,
                    }))],
                    0,
                );
            }
            // EG6: back to the plugin that offered it, like its menu items.
            P::Plugin {
                plugin,
                item,
                entity_key,
            } => self.run_plugin_pivot(&plugin, &item, &entity_key),
            P::OpenInTransmuter(text) => {
                self.run_requests(
                    vec![AppRequest::SendToTransmuter {
                        bytes: text.into_bytes(),
                        from_transmuter: false,
                    }],
                    0,
                );
            }
            P::OpenFinding(fid) => {
                // M9b (QA-1240): switch to Findings and open the exact row.
                self.select_tool(ToolId::Findings.tab());
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                let taken = self
                    .tools
                    .get_mut(ToolId::Findings.index())
                    .is_some_and(|t| t.receive(&AppRequest::ShowFinding(fid), &mut cx));
                self.run_requests(cx.take_requests(), 0);
                if !taken {
                    self.toast("Finding · open it in the list", ToastLevel::Info);
                }
            }
            // UA2 (MENU-03): the exchange behind a finding/point, selected
            // in Traffic › all (no record load needed).
            P::ShowInTraffic(id) => {
                self.run_requests(
                    vec![AppRequest::ShowInTraffic {
                        id,
                        filter: None,
                        mark: None,
                    }],
                    0,
                );
            }
            P::FilterHistory(filter) => {
                let text = pivot_filter_text(&filter);
                // M9b (QA-1241): session/lineage-only filters have no Logger
                // token, so they would open an unfiltered log. Say so instead
                // of silently showing everything.
                if text.is_empty() {
                    self.toast(
                        "Session/lineage filters aren't supported in Logger yet",
                        ToastLevel::Info,
                    );
                } else {
                    self.run_requests(vec![AppRequest::ShowLoggerFilter(text)], 0);
                }
            }
            // Id-bearing: fetch the record, then act when it arrives.
            ref id_based => {
                let Some(id) = pivot_history_id(id_based) else {
                    return;
                };
                let Some(engine) = self.engine.as_ref() else {
                    self.toast("History is not available", ToastLevel::Info);
                    return;
                };
                let request = engine.load_history(id);
                self.pending_pivots.push((request, pa));
            }
        }
    }

    /// Switches to Target and opens its Graph view focused on `node` (M9b).
    fn show_graph_node(&mut self, node: hexe_core::graph::NodeId) {
        self.select_tool(ToolId::Target.tab());
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        let taken = self
            .tools
            .get_mut(ToolId::Target.index())
            .is_some_and(|t| t.receive(&AppRequest::ShowGraphNode(Box::new(node)), &mut cx));
        self.run_requests(cx.take_requests(), 0);
        if !taken {
            self.toast("Graph: not available", ToastLevel::Info);
        }
    }

    /// Finishes a pivot whose history record just loaded (M9b): opens the
    /// request in Recast / Ritual / Scry, or navigates to it.
    fn complete_pivot(
        &mut self,
        pa: hexe_core::graph::PivotAction,
        record: &hexe_core::history::HistoryRecord,
    ) {
        use hexe_core::graph::PivotAction as P;
        let s = &record.summary;
        let request = record.request.clone();
        let target = hexe_core::net::Target::new(s.scheme, s.host.clone(), s.port);
        let label = format!("{} {}", s.method, s.host);
        match pa {
            P::SendToRecast(_) | P::OpenRequest(_) | P::RevealInsertion(_) => {
                let tags = AppRequest::OriginTags(s.tags.clone());
                self.run_requests(vec![AppRequest::SendToRecast { request, target }, tags], 0);
            }
            P::SendToRitual(_) => {
                self.run_requests(
                    vec![AppRequest::SendToRitual {
                        request,
                        target,
                        positions: Vec::new(),
                    }],
                    0,
                );
            }
            P::SendToScry(_) => {
                self.run_requests(
                    vec![AppRequest::SendToScry(crate::tools::CompareSource {
                        bytes: request,
                        label,
                        origin: Some(crate::tools::CompareOrigin {
                            id: s.id,
                            source: Some(s.source.clone()),
                        }),
                        pasted: false,
                    })],
                    0,
                );
            }
            _ => {}
        }
    }

    /// The world's answer to the open menu's pivot request (EG5): the
    /// pivots (widened by the active tool, QA-2222) fold into the menu's
    /// first section; a selection's answer also names what it resolved to
    /// (`Pivot · id · GET /user` or `id · any endpoint`, spec P3).
    fn pivots_arrived(&mut self, result: &Result<crate::engine::graph::EntityReply, String>) {
        use crate::engine::graph::EntityReply;
        let Some(pivot) = self.pivot.as_mut() else {
            return;
        };
        let title = match result {
            Ok(EntityReply::Pivots {
                entity,
                pivots,
                title,
                ..
            }) => {
                let mut p = pivots.clone();
                if let Some(tool) = self.tools.view(self.active) {
                    crate::tools::sources_of(tool).adjust_pivots(entity, &mut p);
                }
                // The labels carry traffic text (paths, param and cookie
                // names, tech values) and plugin words; the menu draws its
                // labels as given, so they pass the escape model here.
                for row in &mut p {
                    row.label = crate::tools::proxy::columns::clean(&row.label);
                }
                pivot.entity = entity.clone();
                pivot.pivots = Some(p);
                title.clone()
            }
            Ok(_) => return,
            Err(_) => {
                // The query failed: drop the loading row.
                pivot.pivots = Some(Vec::new());
                self.refresh_menu();
                return;
            }
        };
        // The row the menu stood on before the pivots folded in (they
        // shift every row).
        let kept = match &self.overlay {
            Some(Overlay::Menu(m)) => m.selected_action(),
            _ => None,
        };
        self.refresh_menu();
        let titled = match &self.overlay {
            Some(Overlay::Menu(m)) => m
                .target
                .as_ref()
                .and_then(|t| self.active_tool().and_then(|tool| tool.context_menu(t)))
                .is_some_and(|tm| tm.title.is_some()),
            _ => false,
        };
        if let (Some(t), Some(Overlay::Menu(m)), false) = (title, self.overlay.as_mut(), titled) {
            m.title = Some(crate::tools::proxy::columns::clean(&t));
        }
        // M9b (QA-1261): a keyboard menu held its selection back while the
        // pivots loaded; land it on the first pivot now, never a tool row.
        if let Some(Overlay::Menu(m)) = self.overlay.as_mut() {
            if m.target == Some(MenuTarget::Keyboard) && !kept.is_some_and(|a| m.select_action(&a))
            {
                m.select_first_if_unset();
            }
        }
    }

    /// Appends the loaded plugins' context-menu items to `menu` (I2).
    fn append_plugin_menu_items(&self, menu: &mut Menu) {
        let (Some(registry), Some(ctx)) = (&self.plugin_registry, self.plugin_menu_context())
        else {
            return;
        };
        let items = registry.context_menu_items(&ctx);
        if items.is_empty() {
            return;
        }
        let mut extra: Vec<crate::menu::Entry> = vec![crate::menu::Entry::Separator];
        for (plugin, item) in items {
            extra.push(
                crate::menu::Item::new(Action::PluginMenuItem {
                    plugin,
                    item: item.id,
                    label: item.label.clone(),
                })
                .label(item.label)
                .into(),
            );
        }
        menu.append(extra);
    }

    /// Rebuilds an open context menu from the active tool's current state
    /// (H3 QA-90): a row menu opened by the right press that also selected
    /// the row is built before the row's record loads, so its record-bound
    /// items (Send to Scry, Create finding, …) would stay `loading`
    /// while it is open. Built like [`AppState::open_menu`] (QA-130).
    fn refresh_menu(&mut self) {
        let Some(Overlay::Menu(open)) = &self.overlay else {
            return;
        };
        let Some(target) = open.target.clone() else {
            return;
        };
        let fresh = self.build_menu(&target);
        let clock = self.clock;
        if let (Some(fresh), Some(Overlay::Menu(open))) = (fresh, self.overlay.as_mut()) {
            open.clock = clock;
            if open.refresh(fresh) {
                self.dirty = true;
            }
        }
    }

    /// Writes `[wordlists] <name> = "<path>"` through the J5 queue (L3).
    fn save_wordlist(&mut self, name: String, path: String, replace: bool) {
        // Q8: chapter 7 previews; nothing is written (QA-1930).
        if self.previewing() {
            self.toast("Preview · nothing is saved", ToastLevel::Info);
            return;
        }
        let (Some(e), Some(config)) = (&self.engine, &self.config) else {
            self.toast("Not saved · hexe is still starting", ToastLevel::Warn);
            return;
        };
        let edit = crate::config::edit::KeyEdit::set(
            &["wordlists"],
            &name,
            crate::config::edit::EditValue::Str(path),
        );
        let mut edit = crate::config::edit::SettingsEdit::new(edit, None);
        // An unusable entry is replaced whatever it holds (the user chose
        // to); a missing one must still be missing (an edit made outside
        // hexe meanwhile is kept).
        edit.force = replace;
        let request = e.save_settings(config.dir.clone(), edit);
        self.wordlist_saves.push((request, name));
    }

    /// The answer to a [`Self::save_wordlist`]: a toast, and on success a
    /// reload so the Run rows see the new list.
    fn wordlist_saved(
        &mut self,
        request: RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        let Some(i) = self.wordlist_saves.iter().position(|(r, _)| *r == request) else {
            return;
        };
        let (_, name) = self.wordlist_saves.remove(i);
        let name = crate::tools::proxy::columns::clean(&name);
        match result {
            Ok(_) => {
                self.toast(
                    crate::ui::ellipsize(&format!("Saved wordlist {name} · config.toml"), 44),
                    ToastLevel::Success,
                );
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => self.toast(
                crate::ui::ellipsize(&format!("Not saved · {}", err.reason()), 44),
                ToastLevel::Error,
            ),
        }
    }

    /// Opens the first-run walkthrough (J3) unless another overlay is up.
    pub fn open_walkthrough(&mut self) {
        if self.overlay.is_none() {
            self.overlay = Some(Overlay::Walkthrough(crate::onboarding::Walkthrough::new(
                self.walkthrough_seen,
            )));
            self.dirty = true;
        }
    }

    /// Opens the walkthrough at start (after the project is chosen) when
    /// `[startup] walkthrough_seen` is false and `show` (not `--temp`).
    pub fn start_walkthrough(&mut self, show: bool) {
        if show && !self.walkthrough_seen {
            self.open_walkthrough();
        }
    }

    /// What the walkthrough's content is built from.
    pub fn walk_facts(&self) -> crate::onboarding::Facts {
        use crate::onboarding::Listener;
        crate::onboarding::Facts {
            ca_file: self.proxy.ca_file.clone(),
            listener: self.proxy.listener.clone(),
            run: match &self.proxy.run {
                ProxyRun::Starting => Listener::Starting,
                ProxyRun::Running => Listener::Running,
                ProxyRun::Stopped(why) => Listener::Stopped(why.clone()),
            },
            seen: self.proxy.seen.clone(),
            browser: self.browser_offer.clone(),
        }
    }

    /// Routes an action to the open walkthrough.
    fn walkthrough_action(&mut self, action: &Action) {
        use crate::onboarding::Outcome;
        let facts = self.walk_facts();
        let scroll_lines = self.mouse.scroll_lines;
        let Some(Overlay::Walkthrough(w)) = &mut self.overlay else {
            return;
        };
        match w.handle(action, &facts, scroll_lines) {
            Outcome::Open => {}
            Outcome::Close => {
                self.overlay = None;
                if !self.walkthrough_seen {
                    // Not acknowledged: it comes back at the next start.
                    self.toast(
                        "Walkthrough closed · it shows again next start",
                        ToastLevel::Info,
                    );
                }
            }
            Outcome::Acknowledged => {
                if !self.walkthrough_seen {
                    self.walkthrough_seen = true;
                    // FIRSTRUN: saved with the setup card's answer when
                    // that card comes next (`walkthrough_acknowledged`
                    // writes it at once when it does not).
                    self.walkthrough_unsaved = true;
                    // Q8: this is the first start; the tutorial question
                    // follows (an existing user reopening it is not asked).
                    self.tutorial.first_start = true;
                }
                // Q9: "Your terminal" comes next (§1 order).
                self.walkthrough_acknowledged();
            }
            Outcome::Copy(text, what) => self.copy_text(text, "Copied", what),
            Outcome::Run(run) => {
                self.overlay = None;
                self.apply(run);
            }
        }
    }

    /// Writes `[startup] walkthrough_seen = true` through the J5 queue,
    /// or holds it until the engine (and its queue) is up. Without a
    /// config directory nothing is written (the walkthrough is not shown
    /// at start there either).
    fn write_walkthrough_seen(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        if config.dir.as_os_str().is_empty() {
            self.walkthrough_write = None;
            return;
        }
        let Some(e) = &self.engine else {
            self.walkthrough_write = Some(WalkWrite::Pending);
            return;
        };
        let edit = crate::config::edit::KeyEdit::set(
            &["startup"],
            "walkthrough_seen",
            crate::config::edit::EditValue::Bool(true),
        );
        let mut edit = crate::config::edit::SettingsEdit::new(edit, None);
        // Whatever the file holds there (absent, or a `false` the user
        // set to see it again) becomes `true`.
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.walkthrough_write = Some(WalkWrite::Sent(request));
    }

    /// The answer to [`Self::write_walkthrough_seen`]: quiet on success
    /// (the hot reload picks it up), a toast if it failed.
    fn walkthrough_saved(
        &mut self,
        request: RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.walkthrough_write != Some(WalkWrite::Sent(request)) {
            return;
        }
        self.walkthrough_write = None;
        match result {
            // A reload of our own, quiet (like Settings'), so the
            // watcher's reload of the same file shows no toast either.
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "walkthrough_seen not saved");
                self.toast(
                    crate::ui::ellipsize(
                        &format!("Walkthrough not remembered · {}", err.reason()),
                        60,
                    ),
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// Hands the answer to dialog `id` to the tool that asked; the
    /// tool's follow-up requests run at `depth`.
    fn answer_dialog(&mut self, tool: ToolId, id: DialogId, confirmed: bool, depth: usize) {
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        // Q1 Mark rows (QA-1721): a confirm that used the marks ends the
        // mode; Cancel leaves it exactly as it was.
        let marked_before = if tool.tab() == self.active {
            self.active_tool()
                .map_or(0, |t| crate::tools::marks_of(t).marked_count())
        } else {
            0
        };
        if let Some(m) = self.tools.get_mut(tool.index()).and_then(|t| t.modal_mut()) {
            m.on_dialog(id, confirmed, &mut cx);
        }
        self.run_requests(cx.take_requests(), depth);
        if tool.tab() == self.active {
            self.after_mode_action(marked_before);
        }
    }

    /// [`Self::answer_dialog`] for a dialog confirmed with its checkbox
    /// ticked.
    fn answer_checked_dialog(&mut self, tool: ToolId, id: DialogId, depth: usize) {
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(m) = self.tools.get_mut(tool.index()).and_then(|t| t.modal_mut()) {
            m.on_dialog_checked(id, true, true, &mut cx);
        }
        self.run_requests(cx.take_requests(), depth);
    }

    /// Pointer actions on panes: wheel scrolls the hovered pane without
    /// moving focus (over the tab bar it switches tool instead); clicks
    /// focus the pane, then the tool acts on the same click; a right press
    /// focuses the pane, lets the tool move its caret or selection under
    /// the pointer, then opens the context menu there.
    fn route_mouse(&mut self, action: &Action) -> Handled {
        let pane_of = |target: &Option<HitTarget>| target.as_ref().and_then(HitTarget::pane);
        match action {
            Action::Scroll { at, dir } => {
                // Over a tool's own modal overlay (its rows are buttons,
                // not panes) the wheel goes to the overlay, never to the
                // pane behind it (QA-TX17-T2); from outside it (the status
                // bar) it moves nothing (TX-REV #5).
                let inside = self
                    .overlay_rect
                    .is_some_and(|r| r.contains(ratatui::layout::Position::new(at.column, at.row)));
                let overlay = || {
                    self.active_tool()
                        .and_then(|t| t.modal())
                        .is_some_and(|m| m.modal_open() && inside)
                        .then_some((self.active, 0))
                };
                if let Some((tool, pane)) = pane_of(&at.target).or_else(overlay) {
                    let delta = tools::wheel_delta(*dir, self.mouse.scroll_lines);
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.view_mut(tool) {
                        t.scroll_pane(pane, delta, action, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), 0);
                }
                Handled::Yes
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some((tool, pane)) = pane_of(&at.target) {
                    if tool == self.active {
                        if let Some(t) = self.tools.view_mut(tool) {
                            t.focus_pane(pane);
                        }
                    }
                    // Fall through so the tool acts on the same click.
                    return Handled::No;
                }
                Handled::Yes
            }
            Action::ContextMenuAt(at) => {
                match pane_of(&at.target) {
                    Some((tool, _)) if tool != self.active => return Handled::Yes,
                    Some((tool, pane)) => {
                        if let Some(t) = self.tools.view_mut(tool) {
                            t.focus_pane(pane);
                        }
                    }
                    // The project name has the project menu.
                    None if matches!(
                        &at.target,
                        Some(HitTarget::Button(a)) if **a == Action::ProjectOpen
                    ) =>
                    {
                        self.open_project_menu(at);
                        return Handled::Yes;
                    }
                    // The Apprentice chip has its own menu (apprentice.md §3.4).
                    None if matches!(
                        &at.target,
                        Some(HitTarget::Button(a))
                            if **a == Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle)
                    ) =>
                    {
                        self.open_apprentice_chip_menu(at);
                        return Handled::Yes;
                    }
                    // Nothing under the pointer has no menu; tool-drawn
                    // controls (a Recast tab label, a history header) may.
                    None if at.target.is_none() => {
                        return Handled::Yes;
                    }
                    None => {}
                }
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                if let Some(t) = self.tools.view_mut(self.active) {
                    t.point_at(at, &mut cx);
                }
                self.run_requests(cx.take_requests(), 0);
                if self.overlay.is_none() {
                    self.open_menu(MenuTarget::Pointer(at.clone()));
                }
                Handled::Yes
            }
            // Resizable split panes: a drag that began on a pane gutter moves
            // the split. Gated on the *press* target so it never starts a
            // text selection; a drag that began elsewhere falls through to
            // the tool (editor selection) as before.
            Action::Drag { from, to } => match from.target.as_ref().and_then(HitTarget::gutter) {
                Some((_, panel_edge::EDGE | panel_edge::BUTTON)) => {
                    self.drag_edge(from, to, false);
                    Handled::Yes
                }
                Some((tool, boundary)) => {
                    self.drag_gutter(tool, boundary, from, to, false);
                    Handled::Yes
                }
                None => Handled::No,
            },
            Action::DragEnd { from, to } => {
                match from.target.as_ref().and_then(HitTarget::gutter) {
                    Some((_, panel_edge::EDGE | panel_edge::BUTTON)) => {
                        self.drag_edge(from, to, true);
                        Handled::Yes
                    }
                    Some((tool, boundary)) => {
                        self.drag_gutter(tool, boundary, from, to, true);
                        Handled::Yes
                    }
                    None => Handled::No,
                }
            }
            _ => Handled::No,
        }
    }

    /// Carries out a keyboard split pane resize/toggle on the active tool
    /// (resizable split panes). Persists the result off the UI thread.
    fn resize_panes(&mut self, action: &Action) {
        // E3: a tool whose turn is a layout choice (Recast) runs that
        // instead, gutter or not (its split is drawn in every form).
        if *action == Action::SplitToggle {
            let area = self.resize_area;
            if let Some(cmd) = self
                .tools
                .view(self.active)
                .and_then(|t| t.resizable().turn_command(area))
            {
                self.shell_action(cmd);
                return;
            }
        }
        // PL: only a split the active tool drew last frame (a gutter) can be
        // resized or turned. Elsewhere the keys say why and write nothing, so
        // `[layout.<tool>]` never gets an orientation no render reads.
        let split = |(b, _): &(usize, _)| *b < crate::tools::COLUMN_BOUNDARY;
        if !self.gutters.iter().any(split) {
            let why = self.no_split_reason();
            let verb = if *action == Action::SplitToggle {
                "Turn split"
            } else {
                "Resize panes"
            };
            self.toast(format!("{verb} · {why}"), ToastLevel::Info);
            return;
        }
        let area = self.resize_area;
        let changed = match self.tools.view_mut(self.active) {
            Some(tool) => match action {
                Action::SplitToggle => {
                    let before = tool.resizable().split_persist();
                    tool.resizable_mut().toggle_split();
                    // A split whose axis follows the width (Scanner,
                    // Findings, …) does not turn: nothing to save.
                    tool.resizable().split_persist() != before
                }
                Action::PaneGrow => area
                    .map(|a| {
                        tool.resizable_mut()
                            .resize_focused_split(RESIZE_STEP_CELLS, a)
                    })
                    .is_some(),
                Action::PaneShrink => area
                    .map(|a| {
                        tool.resizable_mut()
                            .resize_focused_split(-RESIZE_STEP_CELLS, a)
                    })
                    .is_some(),
                _ => false,
            },
            None => false,
        };
        if changed {
            self.save_tool_layout(self.active);
            self.dirty = true;
        } else if *action == Action::SplitToggle {
            // A split whose axis follows the width (Scanner, Findings, …)
            // does not turn: nothing changed, nothing is saved.
            self.toast(
                "Turn split · this split follows the width",
                ToastLevel::Info,
            );
        }
    }

    /// Applies one frame of a mouse split pane resize. `base` (the ratio at
    /// the drag's start) is snapshotted on the first event and re-applied each
    /// frame, so the pointer's total offset from its press cell — not the
    /// per-frame delta — drives the split (no drift).
    fn drag_gutter(
        &mut self,
        tool: TabId,
        boundary: usize,
        from: &crate::action::MouseAt,
        to: &crate::action::MouseAt,
        end: bool,
    ) {
        if tool != self.active {
            return;
        }
        let Some(area) = self.resize_area else {
            return;
        };
        let origin = (from.column, from.row);
        let fresh = !matches!(
            &self.gutter_drag,
            Some(g) if g.origin == origin && g.boundary == boundary
        );
        let base = if fresh {
            match self.tools.view(self.active) {
                Some(t) => t.resizable().split_ratio(),
                None => return,
            }
        } else {
            self.gutter_drag
                .as_ref()
                .map(|g| g.base.clone())
                .unwrap_or_default()
        };
        let rows = self
            .tools
            .view(self.active)
            .is_none_or(|t| t.resizable().split_boundary_horizontal(boundary, area));
        let delta = if rows {
            i32::from(to.row) - i32::from(from.row)
        } else {
            i32::from(to.column) - i32::from(from.column)
        };
        if let Some(t) = self.tools.view_mut(self.active) {
            t.resizable_mut().restore_split_ratio(&base);
            t.resizable_mut().resize_split(boundary, delta, area);
        }
        if end {
            self.gutter_drag = None;
            self.save_tool_layout(self.active);
        } else {
            self.gutter_drag = Some(GutterDrag {
                origin,
                boundary,
                base,
            });
        }
        self.dirty = true;
    }

    /// Persists the given tool's split pane layouts to `config.toml`
    /// (resizable split panes), off the UI thread: every view of the tool in
    /// one write (PL2), a view back at its default removing its keys, so a
    /// reset leaves nothing stale. A no-op without an engine or config file.
    pub(crate) fn save_tool_layout(&self, tool: TabId) {
        // A plugin tab saves under its own key, `plugin-<plugin>-<view>`
        // (its descriptor's), never under a built-in's.
        let Some(desc) = self.tools.desc(tool) else {
            return;
        };
        let edits = self.tool_layout_edits(tool);
        self.save_layout_edits(&desc.layout_key, edits);
    }

    /// The `[layout.*]` edits that save tool `tool`'s layouts (every view).
    pub(crate) fn tool_layout_edits(&self, tool: TabId) -> Vec<crate::config::edit::LayoutEdit> {
        let (Some(t), Some(desc)) = (self.tools.view(tool), self.tools.desc(tool)) else {
            return Vec::new();
        };
        let id: &str = &desc.layout_key;
        let mut edits = Vec::new();
        for (v, view) in t.resizable().layout_views().iter().enumerate() {
            let save = match t.resizable().view_tree(v) {
                Some(tree) => crate::config::edit::ViewSave::Tree(
                    (!tree.is_default()).then(|| tree.to_grammar()),
                ),
                None => {
                    let (o, r) = t.resizable().view_pair(v);
                    crate::config::edit::ViewSave::Pair(o.map(|o| o.as_str().to_owned()), r)
                }
            };
            let mut own = crate::config::edit::view_edits(id, view, v == 0, save);
            if let Some(columns) = t.resizable().saved_columns().filter(|_| v == 0) {
                if let Some(last) = own.pop() {
                    let text = columns.map(crate::config::edit::EditValue::Str);
                    own.push(last.put("columns", text));
                }
            }
            edits.extend(own);
        }
        edits
    }

    /// `[layout.shell]` (PL2): `rail_hidden` while hidden, `rail_width` once
    /// the user set one.
    pub(crate) fn save_rail_layout(&self) {
        let edit = self.rail_layout_edit();
        self.save_layout_edits(crate::config::settings::SHELL_LAYOUT, vec![edit]);
    }

    /// The `[layout.shell]` edit for the rail's hidden flag and the width
    /// the user gave it.
    pub(crate) fn rail_layout_edit(&self) -> crate::config::edit::LayoutEdit {
        use crate::config::edit::EditValue;
        crate::config::edit::LayoutEdit::new(&["layout", crate::config::settings::SHELL_LAYOUT])
            .put(
                "rail_hidden",
                self.rail.hidden.then_some(EditValue::Bool(true)),
            )
            .put(
                "rail_width",
                self.rail.width.map(|w| EditValue::Int(i64::from(w))),
            )
    }

    /// Queues `edits` on the config write queue, unless a tutorial chapter,
    /// the Settings preview or the example project is on (their layout
    /// applies for the session; the user's `config.toml` stays, QA-1930,
    /// QA-2056).
    fn save_layout_edits(&self, id: &str, edits: Vec<crate::config::edit::LayoutEdit>) {
        if self.previewing() || self.tutorial.running() || self.in_example() {
            return;
        }
        let (Some(engine), Some(path)) = (&self.engine, &self.config_file) else {
            return;
        };
        engine.save_layout(path.clone(), id.to_owned(), edits);
    }

    /// Selects the tool in slot `i` (ignored if no tab is there) and tells it.
    fn select_tool(&mut self, i: TabId) {
        if self.tools.get(i).is_none() {
            return;
        }
        if i == self.active {
            if let Some(t) = self.tools.view_mut(i).and_then(|t| t.lifecycle_mut()) {
                t.on_reselect();
            }
            return;
        }
        // QA-2350: leaving the Apprentice lens while a request waits denies
        // it (§3.3), so ask first (Stay default) unless the user just chose
        // to leave, or the window over another tool still shows it.
        if self.active == ToolId::Apprentice.tab()
            && self.apprentice.leave_to != Some(i)
            && !self.apprentice_snapshot.pending.is_empty()
            && !matches!(self.overlay, Some(Overlay::Apprentice(_)))
        {
            self.apprentice_ask_leave(i);
            return;
        }
        // M6: leaving a tool leaves insertion mode (its overlays belong to the
        // host editor); Q1: and Mark rows / Resize panes.
        self.leave_insertion();
        self.leave_mode();
        // R5 QA-543: the tool being left cancels an in-flight render so a
        // slow one does not keep running unseen.
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self
            .tools
            .view_mut(self.active)
            .and_then(|t| t.lifecycle_mut())
        {
            t.on_hide(&mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
        let left_lens = self.active == ToolId::Apprentice.tab();
        self.active = i;
        // AP3: leaving the Apprentice lens denies what is pending now.
        if left_lens {
            self.apprentice_lens_left();
        }
        if i == ToolId::Oast.tab() {
            self.oast_unseen = 0;
        }
        // P0.3: the activity log is seen once Extensions is shown.
        if i == ToolId::Extensions.tab() {
            self.hook_flags_unseen = 0;
        }
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self.tools.view_mut(i).and_then(|t| t.lifecycle_mut()) {
            t.on_show(&mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
    }

    /// App-level handling of what the active tool left alone.
    pub(crate) fn apply_global(&mut self, action: Action) {
        match action {
            // BX3: keys of HEXE's browser are not runnable here.
            Action::Glass(_) => self.glass_not_here(),
            // Only a dialog with a group of flags takes it (it handles it
            // before this); anywhere else say where it works.
            Action::DialogExpandGroup => {
                self.toast("Only in a dialog with a group of flags", ToastLevel::Info)
            }
            // A tool's `Handled::Instead(scry.compare)` (QC3: Ritual's
            // Compare with baseline marks two rows, then asks for this).
            Action::ScryOverlay(cmd) => self.scry_command(cmd),
            Action::Quit => self.overlay = Some(Overlay::Dialog(self.quit_dialog())),
            // No node offered a search: a list whose tool still takes
            // `nav.search` itself gets that, else say so.
            Action::Find(crate::action::FindCmd::Open) => {
                if self.run_in_active(&Action::Search) != Handled::No {
                    return;
                }
                // No filter either: the first message in view.
                let any = self.ui_view().and_then(|v| v.find_any());
                if any.is_none_or(|a| self.run_in_active(&a) == Handled::No) {
                    self.toast(NOTHING_TO_SEARCH, ToastLevel::Info);
                }
            }
            Action::Find(_) | Action::PaneFind { .. } | Action::FindPick(_) => {
                self.toast(NOTHING_TO_SEARCH, ToastLevel::Info);
            }
            Action::ExampleOpen => self.example_open(false),
            Action::ExampleClose => self.example_close(),
            Action::EyecandyToggle => self.eyecandy_toggle(),
            Action::ProjectNew | Action::ProjectOpen | Action::ProjectRecent => {
                let mode = match action {
                    Action::ProjectNew => project_picker::Mode::New,
                    Action::ProjectOpen => project_picker::Mode::Open,
                    _ => project_picker::Mode::Recent,
                };
                self.overlay = Some(Overlay::Projects(ProjectPicker::new(mode)));
            }
            Action::ProjectSaveAs => {
                if self.project.temporary {
                    self.overlay = Some(Overlay::Projects(ProjectPicker::new(
                        project_picker::Mode::SaveAs,
                    )));
                } else if self.project.name.is_empty() {
                    self.toast("No project · history in memory", ToastLevel::Info);
                } else if self.project_is_gone() {
                    // QA-CQ4-T1: never "saved as it goes" once the folder
                    // is gone. Save project as… cannot rescue it (it only
                    // moves a temporary project's folder).
                    self.toast(PROJECT_GONE_SAVE_AS, ToastLevel::Error);
                } else {
                    let prefix = " is saved as it goes";
                    let room = 44u16.saturating_sub(crate::ui::width(prefix));
                    let name = crate::ui::ellipsize(&sanitize_line(&self.project.name), room);
                    self.toast(format!("{name}{prefix}"), ToastLevel::Info);
                }
            }
            Action::CommandPalette => {
                let home = self.tools.desc(self.active).and_then(|d| d.category);
                // Actions with no binding here rank after the ones bound
                // here (R13).
                let chain = self.tool_chain();
                let away: Vec<Action> = Action::all()
                    .into_iter()
                    .filter(|a| self.keymap.bindings_for(a, &chain).is_empty())
                    .collect();
                let drawn = self.quick_menu_ids();
                let elsewhere = away
                    .iter()
                    .filter(|a| !self.elsewhere_shown(a, &chain, &drawn).is_empty())
                    .map(Action::id)
                    .collect();
                let unbound = away.iter().map(Action::id).collect();
                let in_recipe = self.active_tool().and_then(|t| t.tool_context())
                    == Some(crate::keymap::Context::TransmuterRecipe);
                let mut runtime = self.plugin_palette_rows();
                // PC3: one row per plugin command, after the static rows.
                let commands = self.command_palette_rows();
                runtime.extend(commands.iter().map(|(c, l)| (c.action.clone(), l.clone())));
                // TX-T10: the loaded plugins' `Add step: …` rows (only for a
                // query in the recipe view, like the built-ins').
                if let (true, Some(engine)) = (in_recipe, &self.engine) {
                    runtime.extend(
                        crate::tools::transmuter::recipe::cmd::plugin_adds(
                            &engine.ops(),
                            crate::tools::plugin_tab::marker(&self.theme),
                        )
                        .into_iter()
                        .map(|(c, label)| {
                            (
                                Action::Transmuter(crate::action::TransmuterCmd::Recipe(c)),
                                label,
                            )
                        }),
                    );
                }
                // PC6 §13.13: the tool the palette opened over names what
                // its actions would act on (Extensions: the plugin and
                // the capability), or says why they cannot run.
                let (titles, off) = self
                    .active_tool()
                    .map(|t| t.palette_rows())
                    .unwrap_or_default();
                let mut disabled = self.disabled_actions();
                disabled.extend(off);
                self.overlay = Some(Overlay::Palette(
                    Palette::for_tool(home)
                        .with_unbound_here(unbound)
                        .with_bound_elsewhere(elsewhere)
                        .with_recipe_adds(in_recipe)
                        .with_runtime(runtime)
                        .with_commands(commands.into_iter().map(|(c, _)| c).collect())
                        .with_titles(titles)
                        .with_disabled(disabled)
                        .with_nodes(self.palette_nodes())
                        .with_view(self.ui_view().map(|v| v.own_actions()).unwrap_or_default()),
                ));
            }
            // UX-01-03: re-selecting the lens shown returns it to its top
            // (an opened exchange closes) instead of doing nothing.
            Action::GoLens(lens) => {
                // UX-02-03 #3: a toast about the lens left is stale on
                // another lens (an error stays until it expires).
                if self.lens_shown() != Some(lens) {
                    self.clear_stale_toast(|_| true);
                }
                if self.lens_shown() == Some(lens) && self.pop_lens_top() {
                    return;
                }
                self.apply_global(lens.opens());
            }
            Action::Shell(cmd) => self.shell_action(cmd),
            Action::LensMenu => self.open_lens_menu(),
            Action::ViewMenu => self.open_view_menu(),
            Action::ColumnMenu => self.open_column_menu(),
            Action::TabNext => self.select_tool(self.tools.step(self.active, true)),
            Action::TabPrev => self.select_tool(self.tools.step(self.active, false)),
            Action::SelectTab(i) => self.select_tool(i),
            Action::SwitchToRecast => self.select_tool(ToolId::Recast.tab()),
            // Ritual's own actions (from the palette elsewhere) run there.
            Action::Ritual(_) if self.active != ToolId::Ritual.tab() => {
                self.select_tool(ToolId::Ritual.tab());
                self.run_in(ToolId::Ritual, &action);
            }
            Action::ToggleIntercept => match self.engine.clone() {
                // The indicator follows the engine's InterceptToggled. The
                // Proxy tool toggles, so edited messages go with their
                // edits when intercept turns off.
                Some(engine) => {
                    if self.run_in(ToolId::Proxy, &action) == Handled::No {
                        engine.intercept().toggle();
                    }
                }
                None => {
                    // Applied to the engine when it attaches.
                    self.proxy.intercept = !self.proxy.intercept;
                    self.intercept_wish = Some(self.proxy.intercept);
                    self.proxy.refresh();
                    let state = if self.proxy.intercept { "on" } else { "off" };
                    self.toast(
                        format!("Intercept {state} · applies once the proxy starts"),
                        ToastLevel::Info,
                    );
                }
            },
            // Proxy handles these itself; from another tool (the palette)
            // they would act on a message the user cannot see, so they
            // only say where to go.
            Action::Forward | Action::Drop => {
                let go = self.labeler().primary_full(
                    &Action::Intercept(InterceptCmd::ShowIntercept),
                    &self.chain(),
                );
                let text = intercept::elsewhere_text(&action, self.proxy.pending, go.as_deref());
                self.toast(text, ToastLevel::Info);
            }
            // The engine's switch first, then Proxy mirrors it.
            Action::Intercept(InterceptCmd::ToggleAutoLength) => {
                if let Some(on) = self.toggle_intercept_length() {
                    self.run_in(
                        ToolId::Proxy,
                        &Action::Intercept(InterceptCmd::SetAutoLength(on)),
                    );
                }
            }
            // Queue commands run in Proxy without switching to it, except
            // the ones that show a Proxy view.
            Action::Intercept(cmd) => {
                if cmd.shows_proxy() {
                    self.select_tool(ToolId::Proxy.tab());
                }
                self.run_in(ToolId::Proxy, &action);
            }
            Action::RestartProxy => match &self.engine {
                Some(engine) => {
                    // QA-CQ4-T2: on the address configured now, so a port
                    // changed in Settings is the way out it is said to be.
                    let listen = self.config.as_ref().map(|c| c.settings.proxy.listen);
                    engine.restart_proxy_on(listen);
                    self.toast("Restarting the proxy", ToastLevel::Info);
                }
                None => self.toast("The proxy is still starting", ToastLevel::Info),
            },
            Action::OastPollNow | Action::OastNewClient | Action::OastShowStatus => {
                self.oracle_action(&action);
            }
            Action::Oast(cmd) => match cmd {
                OastCmd::InsertPayload => self.insert_payload(false),
                OastCmd::InsertPayloadUrl => self.insert_payload(true),
                OastCmd::Show => self.select_tool(ToolId::Oast.tab()),
                c if c.shows_tool() => {
                    self.select_tool(ToolId::Oast.tab());
                    self.run_in(ToolId::Oast, &action);
                }
                // Copying works from anywhere without switching tools.
                _ => {
                    self.run_in(ToolId::Oast, &action);
                }
            },
            // TX-T8: the view switch, `from_panels` and `on_selection` work
            // from any tool: Transmuter shows first.
            // TX-T9: `on_selection` is a selection verb: the menu of
            // recipes over the focused surface's selection, from any tool.
            Action::Transmuter(crate::action::TransmuterCmd::Recipe(
                crate::tools::transmuter::recipe::cmd::RecipeCmd::OnSelection,
            )) => self.run_verb(crate::verbs::Verb::Recipe),
            Action::Transmuter(cmd) if cmd.shows_tool() => {
                self.run_in(ToolId::Transmuter, &action);
                self.select_tool(ToolId::Transmuter.tab());
            }
            Action::Canary(cmd) => match cmd {
                crate::action::CanaryCmd::Show => self.select_tool(ToolId::Oast.tab()),
                c if c.shows_tool() => {
                    self.select_tool(ToolId::Oast.tab());
                    self.run_in(ToolId::Oast, &action);
                }
                _ => {
                    self.run_in(ToolId::Oast, &action);
                }
            },
            Action::Signals(_) => {
                self.select_tool(ToolId::Oast.tab());
                self.run_in(ToolId::Oast, &action);
            }
            Action::Scanner(cmd) => match cmd {
                crate::action::ScannerCmd::Show => self.select_tool(ToolId::Scanner.tab()),
                crate::action::ScannerCmd::ParamsForget => self.forget_scan_params(),
                // From the Jobs view's menu: its scans go, the view stays.
                crate::action::ScannerCmd::ClearFinished if self.active == ToolId::Tools.tab() => {
                    self.run_in(ToolId::Scanner, &action);
                }
                c if c.shows_tool() => {
                    self.select_tool(ToolId::Scanner.tab());
                    self.run_in(ToolId::Scanner, &action);
                }
                _ => {
                    self.run_in(ToolId::Scanner, &action);
                }
            },
            Action::Insertion(cmd) => self.insertion_command(cmd),
            Action::InsertionOpenAt(index) => self.insertion_open_at(index),
            Action::InsertionScan { check } => self.insertion_scan(check),
            Action::VarsShow => self.show_vars(),
            Action::HooksShow => self.show_hooks(),
            Action::HooksReload => self.hooks_reload(),
            Action::HookToggle { origin, id } => self.hook_toggle(origin, &id),
            Action::Copy => match self.focused_selection() {
                Some(c) if c.lossy => match self.clipboard.copy(c.text) {
                    // Said instead of `Copied selection`: what landed on
                    // the clipboard is not the selected bytes.
                    clipboard::Copied::System => self.toast(BINARY_COPY, ToastLevel::Warn),
                    // The warning wins; the OSC 52 note waits for the next.
                    clipboard::Copied::ViaOsc52 => {
                        self.clipboard.unannounce_osc52();
                        self.toast(BINARY_COPY, ToastLevel::Warn);
                    }
                    other => {
                        let (text, level) = other.toast("Copied", "selection");
                        self.toast(text, level);
                    }
                },
                // E6: the bytes shown, not the bytes on the wire.
                Some(c) if c.decoded => {
                    self.copy_text(c.text, "Copied", "selection (decoded view)")
                }
                Some(c) => self.copy_text(c.text, "Copied", "selection"),
                None => {
                    let quit = self.key_hint(&Action::Quit);
                    self.toast(format!("Nothing selected · {quit} quits"), ToastLevel::Info);
                }
            },
            // A focused editor took it (or refused); here nothing could.
            Action::Cut => self.toast("No message editor focused", ToastLevel::Info),
            Action::PasteClipboard => match self.clipboard.paste() {
                Paste::Now(text) => self.apply(Action::Paste(text)),
                Paste::Pending => {}
                Paste::Empty => self.toast(clipboard::NOTHING_TO_PASTE, ToastLevel::Info),
            },
            Action::SendToRecast => {
                let go = self.key_hint(&Action::SwitchToRecast);
                self.toast(
                    format!("Nothing to send · {go} goes to Recast"),
                    ToastLevel::Info,
                );
            }
            // L7: a discovered URL opens in Recast (asked of the engine,
            // never sent); the active tool stays (as Send to Recast).
            Action::SendUrlToRecast { .. } | Action::SendUrlToRitual { .. } => {
                self.run_in(ToolId::Recast, &action);
            }
            // P0.1: the selection verbs (Send to Transmuter, Quick Cast, …)
            // run the same way from every surface.
            ref a if crate::verbs::Verb::for_action(a).is_some() => {
                if let Some(verb) = crate::verbs::Verb::for_action(a) {
                    self.run_verb(verb);
                }
            }
            Action::SendToScry => self.send_to_scry(ComparePart::Request),
            Action::SendResponseToScry => self.send_to_scry(ComparePart::Response),
            // BK 1.1: on the request selected here, else in its own view.
            Action::Replay(cmd) if cmd.is_from_elsewhere() => {
                use hexe_core::graph::{view::EntityRef, NodeId};
                match self.active_tool().and_then(crate::tools::graph_node_of) {
                    Some(EntityRef::Node(NodeId::Request(id))) => {
                        let source = crate::engine::replay::ReplaySource::Row(id);
                        self.run_requests(
                            vec![AppRequest::ReplayAs {
                                source: Box::new(source),
                                identity: cmd == crate::action::ReplayCmd::IdentityFrom,
                                from: None,
                            }],
                            0,
                        );
                    }
                    _ if self.active == ToolId::Replay.tab() => {
                        self.toast("This is Replay as already", ToastLevel::Info);
                    }
                    _ => self.toast("Select a request first", ToastLevel::Info),
                }
            }
            Action::Replay(_) if self.active != ToolId::Replay.tab() => {
                self.select_tool(ToolId::Replay.tab());
                if action != Action::Replay(crate::action::ReplayCmd::Show) {
                    self.run_in(ToolId::Replay, &action);
                }
            }
            // Scry's own actions (from the palette elsewhere) run there.
            Action::Scry(_) if self.active != ToolId::Scry.tab() => {
                self.select_tool(ToolId::Scry.tab());
                self.run_in(ToolId::Scry, &action);
            }
            // Findings (V2/V3): create from anywhere, the rest in Findings.
            Action::Findings(cmd) => self.findings_action(cmd),
            // Go to Tools (the Jobs panel), from anywhere (S3 UX #4).
            // Settings (J5): go there, to the active tool's section, or run
            // a Settings action there.
            Action::Settings(cmd) => self.settings_action(cmd),
            // L2 UX 1: to the job the last end or queued toast named,
            // its Output shown.
            Action::Jobs(crate::tools::jobs::actions::JobsCmd::Show) => {
                self.select_tool(ToolId::Tools.tab());
                self.run_in(ToolId::Tools, &action);
            }
            // HEXE's managed browser (Q10): run in the Tools tab from
            // anywhere; Show goes there.
            Action::Browser(cmd) => {
                if cmd == crate::action::BrowserCmd::Show {
                    self.select_tool(ToolId::Tools.tab());
                }
                self.run_in(ToolId::Tools, &action);
            }
            // The Logger's own actions likewise run in the Logger (G3).
            Action::Logger(_) if self.active != ToolId::Logger.tab() => {
                self.select_tool(ToolId::Logger.tab());
                self.run_in(ToolId::Logger, &action);
            }
            Action::Help => self.overlay = Some(Overlay::Help(Help::new())),
            // The Apprentice (AP2): Toggle opens the window from anywhere;
            // Start brings the local MCP server up (opt-in); Halt stops it.
            Action::Apprentice(cmd) => self.apprentice_global(cmd),
            Action::Walkthrough(crate::onboarding::WalkCmd::Open) => self.open_walkthrough(),
            Action::Tutorial(cmd) => self.tutorial_command(cmd),
            // Its controls with no walkthrough open (a stale click).
            Action::Walkthrough(_) => {}
            // C1: the dialog again while the proxy's port is taken; its
            // other commands mean something only while it is open.
            Action::Save(cmd) => self.save_open(cmd),
            Action::PortPrompt(crate::port_prompt::PortCmd::Open) => self.reopen_port_prompt(),
            Action::PortPrompt(_) => {}
            Action::Terminal(crate::onboarding::terminal::TermCmd::Choose) => {
                self.open_terminal_choice(false)
            }
            // Its controls with the step closed (a stale click).
            Action::Terminal(_) => {}
            Action::Colours(crate::onboarding::colours::ColCmd::Choose) => {
                self.open_colours_choice(false)
            }
            // Its controls with the card closed (a stale click).
            Action::Colours(_) => {}
            Action::Setup(crate::setup::SetupCmd::Open) => self.open_setup(false),
            // Its controls with the card closed (a stale click).
            Action::Setup(_) => {}
            Action::ContextMenu => self.open_menu(MenuTarget::Keyboard),
            // M9b: `.` opens the pivot popup — the context menu led by the
            // node's pivots; it folds into the same menu widget.
            Action::PivotOpen => self.open_menu(MenuTarget::Keyboard),
            Action::Pivot(pa) => self.run_pivot(*pa),
            // EG5b: the tag and note dialogs on what is selected.
            Action::GraphEdit(cmd) => self.open_entity_edit(cmd, None),
            // TAGS: one tag action on whatever the shown tool has selected.
            Action::Tag(cmd) => self.tag_command(&cmd),
            // A dialog control with no dialog open (a stale click).
            Action::EntityEditClick(_) => {}
            // SC5 §3: the params form over a Rerun with changes… form.
            Action::ScanParamsClick(_) => {
                self.run_in(ToolId::Scanner, &action);
            }
            Action::PluginMenuItem { plugin, item, .. } => {
                self.run_plugin_menu_item(&plugin, &item)
            }
            // PC3: a plugin's global command, from any route.
            Action::PluginCommand { plugin, command } => self.run_plugin_command(&plugin, &command),
            // TV4: a plugin view's action its own tab did not take: the
            // tab is not the one on screen (a stale key or button) or is
            // gone. hexe never acts on a view the user is not looking at.
            Action::PluginView { .. } | Action::PluginRow { .. } => {}
            // TV5: the plugin lifecycle from anywhere (the palette, a
            // key): on a plugin tab it is about the plugin that owns it.
            Action::Extensions(cmd) => self.extensions_action(cmd),
            // With no plugin tab on screen there is nothing to list or
            // reload.
            Action::PluginViewActions | Action::PluginViewReload => {
                self.toast("No plugin tab here", ToastLevel::Info);
            }
            Action::Convert(_) => self.toast("No message editor focused", ToastLevel::Info),
            Action::OpenExternalEditor => self.open_external(),
            // Proxy history actions run from anywhere (the palette): go to
            // Proxy and run them there.
            Action::History(_) if self.active != ToolId::Proxy.tab() => {
                self.select_tool(ToolId::Proxy.tab());
                self.apply(action);
            }
            // Target actions likewise run in Target (G1).
            Action::Target(crate::action::TargetCmd::ImportApiResponse) => {
                use hexe_core::graph::{view::EntityRef, NodeId};
                let entity = self.active_tool().and_then(crate::tools::graph_node_of);
                match entity {
                    Some(EntityRef::Node(NodeId::Request(id))) => {
                        self.run_requests(vec![AppRequest::ImportApi(id)], 0);
                    }
                    _ => self.toast("Select a response first · in Traffic", ToastLevel::Info),
                }
            }
            Action::Target(_) if self.active != ToolId::Target.tab() => {
                self.select_tool(ToolId::Target.tab());
                self.apply(action);
            }
            // Typing, paste and navigation with nothing to act on: a key
            // that did nothing (Q6: three in a row light the help hint).
            Action::Key(_) | Action::Paste(_) | Action::Confirm | Action::Cancel => {
                self.tutorial.dead = true;
            }
            // Rule 12: only a focused path field completes (from the
            // palette elsewhere there is nothing to complete).
            Action::FieldComplete => {
                self.toast("Complete path · works in a path field", ToastLevel::Info);
            }
            Action::Message(_) => {
                self.toast("Works in Recast and Traffic", ToastLevel::Info);
            }
            Action::FocusNext
            | Action::FocusPrev
            | Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown => {}
            // A click on a search or filter that already has the keys.
            Action::Search
                if self
                    .tools
                    .view_mut(self.active)
                    .is_some_and(|t| t.text_field().is_some()) => {}
            // R2: no response pane took it: a tool (or Proxy sub-tab)
            // without a Render view.
            Action::Render(_) => {
                self.toast(render_view::NO_RENDER_VIEW, ToastLevel::Info);
            }
            // Recast's own actions (from the palette elsewhere): say where
            // they work and how to get there.
            other if other.is_bindable() && other.category() == Category::Recast => {
                let go = self.key_hint(&Action::SwitchToRecast);
                self.toast(
                    format!("Works in Recast · {go} goes there"),
                    ToastLevel::Info,
                );
            }
            other if other.is_bindable() => {
                // Toasts stay within 48 cells: drop a title's explanation
                // in parentheses.
                let title = other.title();
                let short = title.split(" (").next().unwrap_or(title);
                self.toast(format!("{short}: not available yet"), ToastLevel::Info);
            }
            _ => {}
        }
    }

    /// Send to Scry (H3) from any tool: the focused list's selected row
    /// (its request or response, [`crate::tools::Sources::compare_source`]),
    /// else the focused editor's selection, else its whole message. Never
    /// switches tools and never compares by itself.
    fn send_to_scry(&mut self, part: ComparePart) {
        let Some(tool) = self.active_tool() else {
            return;
        };
        let sources = crate::tools::sources_of(tool);
        let source = sources.compare_source(part).or_else(|| {
            if part == ComparePart::Response {
                return None;
            }
            let place = format!("{} › {}", tool.title(), tool.focused_title());
            // E6: a focused Render view: its selection as shown, else the
            // response.
            if let Some(r) = sources.render_source() {
                let label = if r.selection {
                    format!("{place} · selection")
                } else {
                    place
                };
                return Some(CompareSource {
                    bytes: r.bytes,
                    label,
                    origin: None,
                    pasted: false,
                });
            }
            let f = tool.focused_editor()?;
            let (bytes, label) = match f.editor.selection() {
                Some(_) => (
                    HttpMessage::request(f.editor.selected_bytes().to_vec()),
                    format!("{place} · selection"),
                ),
                None => (f.editor.message().clone(), place),
            };
            Some(CompareSource {
                bytes,
                label,
                origin: None,
                pasted: false,
            })
        });
        match source {
            Some(s) if !s.bytes.is_empty() => {
                self.run_requests(vec![AppRequest::SendToScry(s)], 0);
            }
            Some(_) => self.toast("Nothing to send · the message is empty", ToastLevel::Info),
            None if part == ComparePart::Response => {
                let text = crate::tools::sources_of(tool).no_response_toast();
                self.toast(text, ToastLevel::Info);
            }
            None => self.toast(
                "Nothing to send · select a message or a row",
                ToastLevel::Info,
            ),
        }
    }

    /// A Findings action the active tool left alone (V3): Create finding
    /// from this and Add as evidence take the active tool's
    /// [`crate::tools::Sources::finding_source`] and never switch tools;
    /// picker rows run in Findings where the user is; the rest go to
    /// Findings.
    fn findings_action(&mut self, cmd: FindingsCmd) {
        let action = Action::Findings(cmd);
        match cmd {
            FindingsCmd::CreateFrom | FindingsCmd::AddEvidence => {
                let Some(tool) = self.active_tool() else {
                    return;
                };
                match crate::tools::sources_of(tool).finding_source() {
                    Ok(src) => {
                        let src = Box::new(src);
                        let request = if cmd == FindingsCmd::CreateFrom {
                            AppRequest::CreateFinding(src)
                        } else {
                            AppRequest::AddEvidence(src)
                        };
                        self.run_requests(vec![request], 0);
                    }
                    // An upper-case reason is a whole toast (S7, UX §15.17 #3).
                    Err(why) if why.starts_with(char::is_uppercase) => {
                        self.toast(why, ToastLevel::Info);
                    }
                    Err(why) => self.toast(format!("Nothing to record · {why}"), ToastLevel::Info),
                }
            }
            FindingsCmd::Show => self.select_tool(ToolId::Findings.tab()),
            c if c.runs_in_place() => {
                self.run_in(ToolId::Findings, &action);
            }
            _ => {
                self.select_tool(ToolId::Findings.tab());
                self.run_in(ToolId::Findings, &action);
            }
        }
    }

    /// A Settings action the active tool left alone (J5).
    fn settings_action(&mut self, cmd: SettingsCmd) {
        let section = match cmd {
            // The section the active tab's descriptor names.
            SettingsCmd::ShowForTool => self
                .tools
                .desc(self.active)
                .and_then(|d| d.settings_section),
            _ => None,
        };
        self.select_tool(ToolId::Settings.tab());
        match (cmd, section) {
            (SettingsCmd::ShowForTool, None) => {}
            (SettingsCmd::ShowForTool, Some(s)) => self.show_settings_section(s),
            (cmd, _) => {
                let _ = self.run_in(ToolId::Settings, &Action::Settings(cmd));
            }
        }
    }

    /// Settings, on section `s` (a "change it there" route, QA-2171).
    fn show_settings_section(&mut self, s: crate::config::schema::SectionId) {
        self.select_tool(ToolId::Settings.tab());
        let _ = self.run_in(
            ToolId::Settings,
            &Action::Settings(SettingsCmd::OpenSection(s)),
        );
    }

    /// `Ctrl+E` that the focused editor did not refuse: plans the external
    /// editor round trip for the event loop ([`Self::take_external`]).
    fn open_external(&mut self) {
        let Some(focused) = self.active_tool().and_then(|t| t.focused_editor()) else {
            self.toast("No message editor focused", ToastLevel::Info);
            return;
        };
        if let Some(r) = focused.editor.external_refusal() {
            self.toast(r.message(), ToastLevel::Info);
            return;
        }
        let commands =
            external_editor::commands(&self.editors, focused.context, self.env_editor.as_deref());
        if commands.is_empty() {
            self.toast(
                "No external editor configured · see CONFIG.md",
                ToastLevel::Info,
            );
            return;
        }
        self.external = Some(Launch {
            tool: self.active,
            original: focused.editor.message().as_bytes().to_vec(),
            commands,
            stem: focused.stem,
            text: focused.editor.options().mode == crate::editor::ViewMode::Text,
        });
    }

    /// The focused editor's selection as text (lossy for non-UTF-8 bytes)
    /// and the editor's message length, if something is selected.
    fn focused_selection(&self) -> Option<Selected> {
        let focused = self.active_tool()?.focused_editor()?;
        let bytes = focused.editor.selected_bytes();
        (!bytes.is_empty()).then(|| {
            let text = String::from_utf8_lossy(bytes);
            Selected {
                lossy: matches!(text, std::borrow::Cow::Owned(_)),
                text: text.into_owned(),
                len: focused.editor.message().len(),
                decoded: focused.editor.message().body_is_decoded(),
            }
        })
    }

    /// The focused editor's message length, if an editor is focused.
    fn focused_len(&self) -> Option<usize> {
        self.active_tool()?
            .focused_editor()
            .map(|f| f.editor.message().len())
    }

    /// Puts `text` on the clipboard and says how far it got (`verb what`:
    /// `Copied URL`).
    pub fn copy_text(&mut self, text: String, verb: &str, what: &str) {
        let (toast, level) = self.clipboard.copy(text).toast(verb, what);
        self.toast(toast, level);
    }

    /// Applies what the native clipboard worker reported: pasted text goes
    /// where a terminal paste would; a failure turns the native clipboard
    /// off for the session (said once), and a failed read falls back to
    /// hexe's own copy.
    pub fn handle_clipboard(&mut self, event: ClipboardEvent) {
        self.dirty = true;
        match event {
            ClipboardEvent::Pasted(text) if !text.is_empty() => self.apply(Action::Paste(text)),
            ClipboardEvent::Pasted(_) => {
                self.toast(clipboard::NOTHING_TO_PASTE, ToastLevel::Info);
            }
            ClipboardEvent::ReadFailed(e) => {
                tracing::warn!(error = %e, "clipboard read failed; using hexe's copy");
                self.clipboard.native_failed();
                match self.clipboard.internal_paste() {
                    Paste::Now(text) => self.apply(Action::Paste(text)),
                    Paste::Pending | Paste::Empty => {
                        self.toast(clipboard::NOTHING_TO_PASTE, ToastLevel::Info);
                    }
                }
            }
            ClipboardEvent::WriteFailed(e) => {
                tracing::warn!(error = %e, "clipboard write failed");
                if self.clipboard.native_failed() {
                    self.toast("Native clipboard unavailable · see log", ToastLevel::Warn);
                }
            }
        }
    }

    /// The external editor round trip to run now, if one was requested.
    pub fn take_external(&mut self) -> Option<Launch> {
        self.external.take()
    }

    /// True once after `Redraw the screen` (CQ-9): the event loop then
    /// clears the terminal and sends every cell again.
    pub fn take_full_redraw(&mut self) -> bool {
        std::mem::take(&mut self.full_redraw)
    }

    /// Reports a finished round trip and applies a change to the editor it
    /// was started from, as one undoable edit (through the tool, so the
    /// host does its usual bookkeeping). Discarded if that editor is no
    /// longer focused or its bytes changed meanwhile.
    pub fn finish_external(&mut self, launch: &Launch, outcome: Outcome) {
        self.dirty = true;
        // The pointer went on moving over the editor unreported: wherever
        // it was before is stale (E5).
        self.pointer = None;
        let (text, level) = outcome.toast();
        let Outcome::Changed { bytes, .. } = outcome else {
            self.toast(text, level);
            return;
        };
        let same = |s: &Self, want: &[u8]| {
            s.active == launch.tool
                && s.active_tool()
                    .and_then(|t| t.focused_editor())
                    .is_some_and(|f| f.editor.message().as_bytes() == want)
        };
        if !same(self, &launch.original) {
            self.toast(
                "Message changed meanwhile · edit discarded",
                ToastLevel::Warn,
            );
            return;
        }
        self.toast = None;
        self.apply(Action::ExternalEdited(EditedBytes(bytes.clone())));
        if same(self, &bytes) {
            self.toast(text, level);
        } else if self.toast.is_none() {
            self.toast("Edit not applied", ToastLevel::Warn);
        }
    }

    /// What quitting would throw away, most severe first, for the quit
    /// dialog: parked intercept items (dropped on quit; their clients are
    /// disconnected), then the running proxy. Only the proxy running is not
    /// a loss on its own, so it is listed only after a real loss; alone it
    /// is the dialog's idle line. F4 (running attacks), H1 (scans) and G4
    /// (tool runs) add their lines here.
    pub fn held(&self) -> Vec<String> {
        let mut held = self.held_items();
        if !held.is_empty() && self.proxy.is_running() {
            held.push(self.proxy_stops());
        }
        held
    }

    /// What exiting throws away, without the proxy line: parked
    /// intercepts, running attacks, scans and tool runs.
    fn held_items(&self) -> Vec<String> {
        let mut held = Vec::new();
        if self.project.temporary {
            held.push(TEMPORARY_LOST.to_owned());
        }
        let n = self.proxy.pending;
        if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            held.push(format!("{n} intercepted message{s} will be dropped"));
        }
        // Running attacks (F4), scans and tool runs.
        for t in self.tools.iter() {
            if let Some(m) = t.modal() {
                held.extend(m.held());
            }
        }
        // The Apprentice's autonomous run (AT9): quitting stops it, and what
        // waits for an answer is denied (never sent).
        let run = &self.tier3_snapshot;
        if run.running || run.starting {
            held.push(match run.approvals.len() {
                0 => "The Apprentice's autonomous run will stop".to_owned(),
                1 => "Autonomous run stops · 1 waiting request denied".to_owned(),
                n => format!("Autonomous run stops · {n} waiting requests denied"),
            });
        }
        held
    }

    /// The quit dialog's line when nothing is held.
    fn idle_line(&self) -> String {
        match &self.proxy.run {
            ProxyRun::Stopped(_) => "The proxy is not running".to_owned(),
            _ => self.proxy_stops(),
        }
    }

    /// True once the open project's folder is gone: known from a failed
    /// write ([`EngineNotice::ProjectGone`]), or found missing now (one
    /// `stat`, in an action handler, never while drawing). Finding it
    /// tells the tools too, so the scope header stops saying "Saved to".
    fn project_is_gone(&mut self) -> bool {
        if !self.project_gone && self.project.dir.as_ref().is_some_and(|d| !d.is_dir()) {
            let dir = self.project.dir.clone().unwrap_or_default();
            self.handle_notice(EngineNotice::ProjectGone(format!(
                "Project folder is gone · {}",
                dir.display()
            )));
        }
        self.project_gone
    }

    /// `The proxy on <address> will stop`; in the example project, whose
    /// proxy is not on the configured address, that is said (CQ-14).
    fn proxy_stops(&self) -> String {
        if self.proxy.example_own {
            // The other address on screen is the demo shop's: named, so
            // the two are not taken for one another.
            let shop = self
                .example
                .as_ref()
                .and_then(|e| e.info.as_ref())
                .and_then(|i| i.shop);
            match shop {
                Some(shop) => format!(
                    "The example's own proxy on {} will stop (the shop is {shop})",
                    self.proxy.listener
                ),
                None => format!(
                    "The example's own proxy on {} will stop",
                    self.proxy.listener
                ),
            }
        } else {
            format!("The proxy on {} will stop", self.proxy.listener)
        }
    }

    /// The quit confirmation for the current state, with live key labels.
    /// In the example project it says what confirming really does (CQ-15):
    /// the example is discarded, and hexe goes back to the project it was
    /// entered from when there is one (`hexe --example` has none: it quits).
    fn quit_dialog(&self) -> Dialog {
        // Keys are looked up the way the open dialog will see them.
        let labels = self.labeler();
        let label = |a: &Action| labels.primary_full(a, &[]);
        let enter = label(&Action::Confirm).unwrap_or_else(|| "Enter".to_owned());
        let esc = label(&Action::Cancel).unwrap_or_else(|| "Esc".to_owned());
        let back = self.example_way_back();
        let verb = match &back {
            Some(name) => format!("goes back to {name}"),
            None => "quits".to_owned(),
        };
        let quits = match label(&Action::Quit) {
            Some(q) if q != enter => format!("{enter} or {q} {verb}"),
            _ => format!("{enter} {verb}"),
        };
        let mut held = self.held();
        if self.in_example() {
            for line in &mut held {
                if line == TEMPORARY_LOST {
                    EXAMPLE_LOST.clone_into(line);
                }
            }
        }
        let mut d = Dialog::quit(&held, &self.idle_line(), format!("{quits} · {esc} stays"));
        if back.is_some() {
            "Leave the example project?".clone_into(&mut d.title);
            "Go back".clone_into(&mut d.confirm);
            d.confirm_key = 'g';
        }
        d
    }

    /// The status toast for the Oracle indicator (at most 44 cells).
    pub fn oast_status_text(&self) -> String {
        let text = match &self.oast {
            OastHealth::Off => engine::OAST_OFF.to_owned(),
            OastHealth::Starting => "Oracle starting".to_owned(),
            OastHealth::Ok => "Oracle connected · polling".to_owned(),
            OastHealth::Unreachable { .. } => "Oracle unreachable · retrying".to_owned(),
            OastHealth::Stopped {
                new_client: true, ..
            } => "Oracle stopped · palette: New client".to_owned(),
            OastHealth::Stopped { reason, .. } => format!("Oracle stopped ({reason})"),
        };
        crate::ui::ellipsize(&text, 44)
    }

    /// Poll now and new client run in the Oracle tool (which owns
    /// the header and the destructive dialog); status is a toast here.
    fn oracle_action(&mut self, action: &Action) {
        if *action == Action::OastShowStatus || !self.oast.is_configured() {
            let text = self.oast_status_text();
            self.toast(text, ToastLevel::Info);
            return;
        }
        self.run_in(ToolId::Oast, action);
    }

    /// K6: a fresh payload into the focused editor, at the caret or over
    /// the selection, as one undo step. A read-only editor copies one
    /// instead (`oracle.md` §8). Without an editor the key copies
    /// one, as it does in every other tool (the global binding it shadows;
    /// QA-28); run from the palette it says how to copy.
    fn insert_payload(&mut self, url: bool) {
        let refusal = match self.active_tool().and_then(|t| t.focused_editor()) {
            None if self.from_palette => {
                let copy = self.copy_key_label();
                let text = oast_text::NO_EDITOR.replace("{oast.copy_payload}", &copy);
                self.toast(text, ToastLevel::Info);
                return;
            }
            None => {
                let copy = if url {
                    OastCmd::CopyPayloadUrl
                } else {
                    OastCmd::CopyPayload
                };
                self.run_in(ToolId::Oast, &Action::Oast(copy));
                return;
            }
            Some(f) => f.editor.insert_refusal(),
        };
        match refusal {
            Some(crate::editor::Rejection::ReadOnly) => {
                self.run_in(ToolId::Oast, &Action::Oast(OastCmd::CopyInstead));
                return;
            }
            Some(other) => {
                self.toast(other.message(), ToastLevel::Info);
                return;
            }
            None => {}
        }
        let note = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).payload_note());
        let result = match (&self.engine, &self.oast) {
            (_, OastHealth::Off) => Err(hexe_core::oast::OastError::Disabled),
            (Some(e), _) => e.oast_generate_payload_noted(None, note),
            (None, _) => Err(hexe_core::oast::OastError::Unreachable(String::new())),
        };
        match result {
            Ok(p) => {
                let text = if url {
                    format!("http://{p}")
                } else {
                    p.to_string()
                };
                let active = self.active;
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                let handled = self
                    .tools
                    .view_mut(active)
                    .map(|t| t.handle(&Action::InsertText(text), &mut cx));
                self.run_requests(cx.take_requests(), 0);
                if handled == Some(Handled::Yes) {
                    let done = if url {
                        oast_text::INSERTED_URL
                    } else {
                        oast_text::INSERTED
                    };
                    self.toast(done, ToastLevel::Success);
                }
            }
            Err(hexe_core::oast::OastError::Disabled) => {
                self.toast(engine::OAST_OFF, ToastLevel::Warn);
            }
            Err(_) => self.toast(oast_text::NOT_READY_INSERT, ToastLevel::Warn),
        }
    }

    /// The key that copies a new Oracle payload here: the global
    /// copy, or where an editor context shadows it, the insert key (which
    /// copies when no editable editor has focus); else the palette.
    fn copy_key_label(&self) -> String {
        let chain = self.chain();
        let labels = self.labeler();
        labels
            .primary_full(&Action::Oast(OastCmd::CopyPayload), &chain)
            .or_else(|| labels.primary_full(&Action::Oast(OastCmd::InsertPayload), &chain))
            .unwrap_or_else(|| "the command palette".to_owned())
    }

    /// Live values for placeholders.
    fn values(&self) -> tools::Values<'_> {
        tools::Values {
            listener: &self.proxy.listener,
            config_dir: &self.config_dir,
            proxy_status: &self.proxy.status_line,
            cert_url: &self.proxy.cert_url,
            ca_path: &self.proxy.ca_path,
            proxy_down: self.proxy.down_reason(),
        }
    }

    /// `text` with `{action.id}` placeholders as live keys.
    fn fill_keys(&self, text: &str) -> String {
        let chain = self.chain();
        let values = self.values();
        tools::fill_placeholders(text, &chain, &self.labeler(), &values)
    }

    /// [`Self::fill_keys`] for a toast: a ` · ` part naming an unbound
    /// action is dropped ([`tools::fill_toast`]).
    fn fill_toast_keys(&self, text: &str) -> String {
        let chain = self.chain();
        let values = self.values();
        tools::fill_toast(text, &chain, &self.labeler(), &values)
    }

    /// An Oracle hit (§11): counted for the indicator while another
    /// tool is shown, and toasted, coalesced, outside modals.
    fn oast_hit(&mut self, n: u64) {
        if self.active == ToolId::Oast.tab() {
            return;
        }
        self.oast_unseen = self.oast_unseen.saturating_add(n);
        if let Some(away) = self.oast_away.as_mut() {
            // Before the first poll reported: one "while away" toast then.
            *away = away.saturating_add(n);
            return;
        }
        if self.overlay.is_some() {
            return;
        }
        let now = Instant::now();
        let showing = self
            .toast
            .as_ref()
            .is_some_and(|t| self.oast_toasts.is_showing(&t.text));
        if let Some((n, fresh)) = self.oast_toasts.hit(now, showing, n) {
            let text = self.fill_toast_keys(&oast_text::hits_toast(n));
            self.oast_toasts.shown(text.clone());
            match (fresh, self.toast.as_mut()) {
                (false, Some(t)) => t.text = text,
                _ => self.toast(text, ToastLevel::Info),
            }
        }
    }

    /// Full label of `action`'s first binding in the current chain, or the
    /// palette as the way to reach it.
    fn key_hint(&self, action: &Action) -> String {
        self.labeler()
            .primary_full(action, &self.chain())
            .unwrap_or_else(|| "the command palette".to_owned())
    }

    /// Runs `action` in tool `tool` whether or not it is active (queue
    /// commands from the palette), then carries out its requests.
    fn run_in(&mut self, tool: ToolId, action: &Action) -> Handled {
        let mut cx =
            ToolCx::at(self.engine.clone(), self.now()).with_plugins(self.plugin_registry.clone());
        let handled = match self.tools.builtin_mut(tool) {
            Some(t) => t.handle(action, &mut cx),
            None => Handled::No,
        };
        self.run_requests(cx.take_requests(), 0);
        handled
    }

    /// Runs `action` in the shown tool, then carries out its requests.
    pub(crate) fn run_in_active(&mut self, action: &Action) -> Handled {
        let mut cx =
            ToolCx::at(self.engine.clone(), self.now()).with_plugins(self.plugin_registry.clone());
        let handled = match self.tools.view_mut(self.active) {
            Some(t) => t.handle(action, &mut cx),
            None => Handled::No,
        };
        self.run_requests(cx.take_requests(), 0);
        handled
    }

    /// The toast for a message parked while another tool is shown
    /// (nothing switches tools by itself).
    ///
    /// While that toast is still showing, later messages update it in place
    /// with a count (`3 requests intercepted · …`) and its timer is not
    /// restarted, so a burst cannot pin it to the bar (intercept spec
    /// section 9).
    fn intercepted_toast(&mut self, kind: hexe_core::intercept::InterceptKind) {
        use hexe_core::intercept::InterceptKind;
        if self.active == ToolId::Proxy.tab() {
            return;
        }
        let go = self.labeler().primary_full(
            &Action::Intercept(InterceptCmd::ShowIntercept),
            &self.chain(),
        );
        let now = Instant::now();
        let toast = self.toast.as_ref().filter(|t| !t.is_expired(now));
        let mut burst = match self.intercept_burst.take() {
            Some(b) if toast.is_some_and(|t| t.text == b.text) => b,
            _ => InterceptBurst {
                requests: 0,
                responses: 0,
                ws: 0,
                text: String::new(),
            },
        };
        match kind {
            InterceptKind::Request => burst.requests = burst.requests.saturating_add(1),
            InterceptKind::Response => burst.responses = burst.responses.saturating_add(1),
            InterceptKind::WsToServer | InterceptKind::WsToClient => {
                burst.ws = burst.ws.saturating_add(1);
            }
        }
        let text = intercept::intercepted_text_ws(
            burst.requests,
            burst.responses,
            burst.ws,
            go.as_deref(),
        );
        let coalesce = !burst.text.is_empty();
        match self.toast.as_mut() {
            // The same burst: new text, same expiry.
            Some(t) if coalesce => {
                t.text = text.clone();
                self.dirty = true;
            }
            _ => self.toast(text.clone(), ToastLevel::Info),
        }
        burst.text = text;
        self.intercept_burst = Some(burst);
    }

    /// Has the engine check a picked project off the UI thread; the answer
    /// ([`EngineNotice::ProjectChecked`]) opens the confirmation.
    /// The picker stays open showing `Checking…` meanwhile; `trigger` is
    /// the action that opened it (it confirms the switch, like a bound
    /// chord of it).
    fn check_project(&mut self, target: project_picker::Target, trigger: Action) {
        let Some(engine) = &self.engine else {
            self.overlay = None;
            self.toast("Still starting · try again in a moment", ToastLevel::Info);
            return;
        };
        let check = engine::ProjectCheck {
            path: target.path,
            mode: target.mode,
            parent_made_on_open: target.parent_made_on_open,
        };
        let request = engine.check_project(check.clone());
        if let Some(Overlay::Projects(p)) = &mut self.overlay {
            p.start_check();
        }
        self.project_check = Some(PendingCheck {
            request,
            label: target.label,
            trigger,
            check: Some(check),
            confirmed: false,
        });
    }

    /// The user confirmed the switch. The target is checked once more
    /// (QA-67): another hexe may have opened it while the dialog showed,
    /// and finding out after the shutdown would cost this session. Only a
    /// clean answer restarts; a refusal is a toast and hexe stays.
    fn confirm_switch(&mut self, pending: SwitchPending) {
        let (Some(engine), Some(check)) = (&self.engine, pending.check) else {
            self.switch_to = Some(pending.dir);
            self.save_as = pending.save.then_some(pending.label);
            self.should_quit = true;
            return;
        };
        let request = engine.check_project(check);
        self.project_check = Some(PendingCheck {
            request,
            label: pending.label,
            trigger: if pending.save {
                Action::ProjectSaveAs
            } else {
                Action::ProjectOpen
            },
            check: None,
            confirmed: true,
        });
    }

    /// The engine's answer to [`Self::check_project`]: asks to confirm the
    /// restart, or says why not (inline in the picker if it is still open,
    /// else as a toast).
    fn project_checked(
        &mut self,
        request: notice::RequestId,
        result: Result<PathBuf, ProjectRefusal>,
    ) {
        let check = match self.project_check.take() {
            Some(c) if c.request == request => c,
            other => {
                self.project_check = other;
                return;
            }
        };
        let save = check.trigger == Action::ProjectSaveAs;
        let dir = match result {
            Ok(dir) if check.confirmed => {
                // Still free right before the shutdown: restart into it.
                self.switch_to = Some(dir);
                self.save_as = save.then_some(check.label);
                self.should_quit = true;
                return;
            }
            Ok(dir) => dir,
            Err(why) => {
                tracing::info!(refusal = ?why, "project switch refused");
                match &mut self.overlay {
                    Some(Overlay::Projects(p)) if p.checking && !check.confirmed => {
                        p.refuse(project_picker::Refusal {
                            why,
                            label: check.label,
                        });
                    }
                    _ => {
                        let (text, level) = refusal_copy(&why, &check.label);
                        self.toast(text, level);
                    }
                }
                return;
            }
        };
        if matches!(&self.overlay, Some(Overlay::Projects(p)) if p.checking) {
            self.overlay = None;
        }
        if self.project.dir.as_deref() == Some(dir.as_path()) {
            self.toast(
                format!(
                    "{} is open already",
                    crate::ui::ellipsize(&sanitize_line(&self.project.name), 30)
                ),
                ToastLevel::Info,
            );
            return;
        }
        let mut d = if save {
            self.save_dialog(&check.label)
        } else {
            self.switch_dialog(&check.label, check.trigger)
        };
        self.arm_dialog(&mut d);
        if !d.destructive && d.trigger_chords.is_empty() {
            d.keys = if save {
                "Enter saves · Esc stays"
            } else {
                "Enter switches · Esc stays"
            }
            .to_owned();
        }
        self.switch_pending = Some(SwitchPending {
            dir,
            label: check.label,
            check: check.check,
            save,
        });
        if self.overlay.is_none() {
            self.show_dialog(d);
        } else {
            self.deferred.push(d);
        }
    }

    /// The switch confirmation (`docs/ux/projects.md` §5): destructive
    /// with Cancel selected when something is held, else affirmative.
    fn switch_dialog(&self, label: &str, trigger: Action) -> Dialog {
        let mut held = self.held_items();
        if !held.is_empty() && self.proxy.is_running() {
            held.push(format!("The proxy on {} restarts", self.proxy.listener));
        }
        let held = cap_held(held);
        let mut message = vec![format!(
            "hexe restarts in {}",
            crate::ui::ellipsize(&sanitize_line(label), 36)
        )];
        let tool = ToolId::Proxy;
        let keys = ("switches", "stays");
        let mut d = if held.is_empty() {
            message.push("History, scope and Recast are saved".to_owned());
            Dialog::affirm(tool, "Switch project?", message, keys, "Switch", trigger)
        } else {
            message.extend(held);
            Dialog::destructive(tool, "Switch project?", message, keys, "Switch", trigger)
        };
        d.purpose = dialog::Purpose::SwitchProject;
        d
    }

    /// The Save project as… confirmation: like the switch dialog (hexe
    /// restarts, held work is lost), but the temporary project is kept.
    fn save_dialog(&self, label: &str) -> Dialog {
        let mut held: Vec<String> = self
            .held_items()
            .into_iter()
            .filter(|h| h != TEMPORARY_LOST)
            .collect();
        if !held.is_empty() && self.proxy.is_running() {
            held.push(format!("The proxy on {} restarts", self.proxy.listener));
        }
        let held = cap_held(held);
        let mut message = vec![format!(
            "hexe restarts in {}",
            crate::ui::ellipsize(&sanitize_line(label), 36)
        )];
        let tool = ToolId::Proxy;
        let keys = ("saves", "stays");
        let trigger = Action::ProjectSaveAs;
        let mut d = if held.is_empty() {
            message.push("History, scope and Recast move there".to_owned());
            Dialog::affirm(tool, "Save project as?", message, keys, "Save", trigger)
        } else {
            message.extend(held);
            Dialog::destructive(tool, "Save project as?", message, keys, "Save", trigger)
        };
        d.purpose = dialog::Purpose::SwitchProject;
        d
    }

    /// Opens the project menu (a right click on the project name): the
    /// project actions, Save project as… enabled for a temporary project.
    fn open_project_menu(&mut self, at: &crate::action::MouseAt) {
        let mut menu = Menu::new(vec![
            menu::Item::new(Action::ProjectNew).into(),
            menu::Item::new(Action::ProjectOpen).into(),
            menu::Item::new(Action::ProjectRecent).into(),
            menu::Entry::Separator,
            menu::Item::new(Action::ProjectSaveAs)
                .enabled_if(self.project.temporary, "only a temporary project")
                .into(),
        ]);
        menu.chain = self.tool_chain();
        // No target: it is not the tool's menu, so `refresh_menu` leaves it.
        menu.target = None;
        menu.at_pointer(ratatui::layout::Position::new(at.column, at.row));
        #[cfg(test)]
        crate::menu::tests::assert_in_palette(&menu);
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// The Apprentice chip's right-click menu: Open window, Open lens and
    /// Halt, the same actions as their keys.
    fn open_apprentice_chip_menu(&mut self, at: &crate::action::MouseAt) {
        use crate::apprentice::ApprenticeCmd;
        let mut menu = Menu::new(vec![
            menu::Item::new(Action::Apprentice(ApprenticeCmd::Toggle))
                .label("Open window")
                .into(),
            menu::Item::new(Action::Apprentice(ApprenticeCmd::Show))
                .label("Open lens")
                .into(),
            menu::Item::new(Action::Apprentice(ApprenticeCmd::Halt))
                .label("Halt")
                .enabled_if(
                    self.apprentice_snapshot.running,
                    "the server is not running",
                )
                .into(),
        ]);
        menu.chain = self.tool_chain();
        // No target: it is not the tool's menu, so `refresh_menu` leaves it.
        menu.target = None;
        menu.at_pointer(ratatui::layout::Position::new(at.column, at.row));
        #[cfg(test)]
        crate::menu::tests::assert_in_palette(&menu);
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// Test hook: as if a picked project were being checked under `id`.
    #[cfg(test)]
    pub(crate) fn expect_project_check(&mut self, id: notice::RequestId, label: &str) {
        self.project_check = Some(PendingCheck {
            request: id,
            label: label.to_owned(),
            trigger: Action::ProjectOpen,
            check: None,
            confirmed: false,
        });
    }

    /// Test hook: as if a Save project as… target were being checked.
    #[cfg(test)]
    pub(crate) fn expect_save_check(&mut self, id: notice::RequestId, label: &str) {
        self.project_check = Some(PendingCheck {
            request: id,
            label: label.to_owned(),
            trigger: Action::ProjectSaveAs,
            check: None,
            confirmed: false,
        });
    }

    /// Shows what the user should know about the project this run opened:
    /// the opener's first note, else how to keep a temporary project, else
    /// `Opened project <name>` after an in-app switch (`switched`).
    pub fn start_project(&mut self, info: ProjectInfo, switched: bool) {
        if let Some(note) = info.notes.first() {
            self.start_notice(note.clone(), ToastLevel::Warn);
        } else if info.temporary {
            // The one thing to know about it, once: how to keep it. Not
            // over a warning already showing (CQ-19: a config value that
            // was ignored was only in the log, the hint replaced its toast).
            self.show_start_note(TEMPORARY_HINT);
        } else if switched && !info.name.is_empty() {
            let prefix = "Opened project ";
            let room = 44u16.saturating_sub(crate::ui::width(prefix));
            let name = crate::ui::ellipsize(&sanitize_line(&info.name), room);
            self.start_notice(format!("{prefix}{name}"), ToastLevel::Info);
        }
        for tool in self.tools.iter_mut().filter_map(|t| t.lifecycle_mut()) {
            tool.project_shown(&info.name, info.dir.as_deref());
        }
        let left = info.left.clone();
        self.project = info;
        self.open_where_left(left);
    }

    /// UX-03-03 #1: actions that cannot run here, by id, with the reason
    /// a menu or the palette shows on their disabled row.
    pub fn disabled_actions(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        if self.in_example() {
            out.push((Action::ProjectSaveAs.id(), EXAMPLE_NO_SAVE_AS));
        }
        out
    }

    /// UX-03-01 #3: shows `text` as the muted start-up note for
    /// [`START_NOTE_FOR`].
    pub fn show_start_note(&mut self, text: &str) {
        self.start_note = Some((text.to_owned(), self.now() + START_NOTE_FOR));
        self.dirty = true;
    }

    /// Says, once at start, which keys of the project's `[settings.render]`
    /// are not taken from a project (PT-L3.0: a project never names the
    /// program the Render view starts) and where to set them instead.
    pub fn note_project_render_refusals(&mut self) {
        let refused = crate::config::render::global_only_refusals(&self.project_render);
        for message in refused {
            self.start_notice(format!("Project: {message}"), ToastLevel::Warn);
        }
    }

    /// The Render view's start-up warnings: the project's refused keys,
    /// and (R10) that live in-scope image loading changes this project's
    /// zero-egress guarantee. The latter is a safety warning: no other
    /// start notice or engine warning replaces it, whatever their order
    /// (PT-L3.0 QA, QA-2978).
    pub fn start_render_notices(&mut self) {
        self.note_project_render_refusals();
        if self.render.settings.chromium.images.allows_live() {
            self.start_safety_notice(LIVE_IMAGES_NOTICE.to_owned());
        }
    }

    /// ST0: `[ui] shell = "classic"` names the removed classic shell. The
    /// loader takes it without a warning and lens is drawn; this says so
    /// once per run, through the start notices (never an error, never a
    /// dialog). Nothing for any other value.
    pub fn classic_shell_notice(&mut self, config: &Config) {
        if self.classic_noticed || config.settings.ui.shell != crate::shell::REMOVED_CLASSIC {
            return;
        }
        self.classic_noticed = true;
        tracing::info!(
            "config: [ui] shell = \"classic\": the classic shell was removed; using lens"
        );
        self.start_notice(
            crate::shell::CLASSIC_REMOVED_NOTICE.to_owned(),
            ToastLevel::Info,
        );
    }

    /// Toasts a start-up notice (e.g. an in-app project switch) unless a
    /// more severe toast (a config warning, a project note) is showing:
    /// only one toast is shown. Of two warnings the later one shows, and
    /// neither is lost without a word (CQ-19): the one that gives way is
    /// logged and counted in the toast's `(+N more in the log)`. A safety
    /// warning ([`Self::start_safety_notice`]) outranks every warning.
    pub fn start_notice(&mut self, text: String, level: ToastLevel) {
        self.start_notice_ranked(text, level, false);
    }

    /// A start-up safety warning (live image fetching: the project is no
    /// longer zero-egress): always logged, and shown over every other
    /// start notice and warning, which are counted on it instead; only an
    /// error replaces it (QA-2978).
    pub fn start_safety_notice(&mut self, text: String) {
        tracing::warn!("start notice: {text}");
        self.start_notice_ranked(text, ToastLevel::Warn, true);
    }

    /// [`Self::start_notice`], `safety` ranking a warning above the rest.
    fn start_notice_ranked(&mut self, text: String, level: ToastLevel, safety: bool) {
        self.keep_message(&text, level);
        let rank = |l: ToastLevel, safety: bool| match l {
            ToastLevel::Info | ToastLevel::Success => 0,
            ToastLevel::Warn if safety => 2,
            ToastLevel::Warn => 1,
            ToastLevel::Error => 3,
        };
        let Some(shown) = self.toast.as_ref().map(|t| (t.text.clone(), t.level)) else {
            self.show_toast(text, level);
            self.safety_toast = safety;
            return;
        };
        let shown_safety = self.safety_toast;
        let (old, new) = (rank(shown.1, shown_safety), rank(level, safety));
        if old == 0 && new == 0 {
            self.show_toast(text, level);
        } else if old <= new {
            // A warning gives way to a later or graver one.
            let (was, more) = split_more(&shown.0);
            // A safety warning was logged when it was given.
            if old > 0 && !shown_safety {
                tracing::warn!("start notice: {was}");
            }
            let more = more + usize::from(old > 0);
            self.show_toast(with_more(&text, more), level);
            self.safety_toast = safety;
        } else if new > 0 {
            // The graver toast stays; the warning is counted on it.
            if !safety {
                tracing::warn!("start notice: {text}");
            }
            let (was, more) = split_more(&shown.0);
            self.show_toast(with_more(was, more + 1), shown.1);
            self.safety_toast = shown_safety;
        }
    }

    /// Lets tools save what must survive the exit (Recast tabs) before
    /// the engine shuts down.
    pub fn before_exit(&mut self) {
        // The tree watch's socket goes first: nothing reads a closing HEXE.
        self.watch.configure(false);
        // The folder of a temporary project (the example's too) does not
        // outlive this session: text that cannot be saved is printed.
        if let Some(e) = &self.engine {
            if self.project.temporary || self.in_example() {
                e.findings().no_rescue_file();
            }
        }
        self.left_at_exit();
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::new(self.engine.clone());
            if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                tool.on_quit(&mut cx);
            }
        }
    }

    /// Mirrors the engine's WebSocket intercept toggles into the status bar.
    fn sync_ws_intercept(&mut self) {
        if let Some(engine) = &self.engine {
            let i = engine.intercept();
            self.proxy.ws_to_server = i.intercepts_ws(hexe_core::websocket::WsDirection::ToServer);
            self.proxy.ws_to_client = i.intercepts_ws(hexe_core::websocket::WsDirection::ToClient);
        }
    }

    /// Connects the started engine. An intercept toggle made while it was
    /// starting is applied now.
    pub fn attach_engine(&mut self, engine: EngineHandle) {
        if let Some(wish) = self.intercept_wish.take() {
            if engine.intercept().is_enabled() != wish {
                engine.intercept().set_enabled(wish);
            }
            self.proxy.intercept = wish;
        }
        engine.actions().configure(self.action_setup.clone());
        engine
            .apprentice()
            .set_driver_config(self.driver_setup.clone());
        engine.configure_render(self.render.settings.clone(), self.graphics.env());
        if let Some(c) = &self.config {
            engine.browser_configure(c.settings.browser.to_core());
            // Playtest B4: is there a browser to offer first? (Not under
            // test: the answer depends on the machine.)
            #[cfg(not(test))]
            engine.browser_probe();
            engine.ops().set_plugins_outside_workbench(
                c.settings.transmutations.plugin_ops_outside_workbench,
            );
            engine.set_process_steps(
                c.settings.transmutations.process_steps,
                &c.settings.transmutations.python.interpreter,
            );
            engine
                .intercept()
                .set_update_content_length(c.settings.proxy.intercept_update_content_length);
        }
        self.plugin_registry = Some(engine.plugin_registry());
        engine.set_manual_enforcement(self.manual_enforcement);
        engine
            .page_style()
            .set(crate::theme::page::page_style(&self.theme));
        self.engine = Some(engine);
        // PC2: the plugin tables of the config loaded before the engine.
        self.share_plugin_tables();
        self.dirty = true;
        self.sync_ws_intercept();
        // An acknowledgement made while the engine started.
        if self.walkthrough_write == Some(WalkWrite::Pending) {
            self.write_walkthrough_seen();
        }
        // The stats bar samples from now on (once a second).
        self.stats_arm();
        self.waiting_engine_up();
        self.terminal_engine_up();
        self.colours_engine_up();
        self.setup_engine_up();
        self.tutorial_mode_engine_up();
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::at(self.engine.clone(), self.now());
            if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                tool.on_attach(&mut cx);
            }
            self.run_requests(cx.take_requests(), 0);
        }
        // A Scry comparison that waited for the engine.
        if let (Some(scry), Some(engine)) = (self.scry.as_mut(), self.engine.as_ref()) {
            scry.dispatch(Some(&crate::scry::ScryLane(engine)));
        }
        // TX-T9: the recipe pickers' library list, read once now so the
        // first picker opens with it.
        self.refresh_shelf();
    }

    /// Applies an engine notice to state, then shows it to every tool.
    pub fn handle_notice(&mut self, notice: EngineNotice) {
        // "Your setup" waiting for the engine's checks looks again.
        self.setup_poll();
        // BX3: HEXE's browser asks to move the TUI; answered here, never
        // shown to the tools.
        match &notice {
            EngineNotice::BrowserGo(go) => {
                self.browser_go(go);
                return;
            }
            // BX4: intercept and scope from the browser, the same way.
            EngineNotice::BrowserIntercept(ask) => {
                self.browser_intercept(ask);
                return;
            }
            EngineNotice::BrowserScope(ask) => {
                self.browser_scope(ask);
                return;
            }
            // BX5: a page, link or form from the browser.
            EngineNotice::BrowserSend(ask) => {
                self.browser_send(ask);
                return;
            }
            // BX6: a token for a credential; a recorded capture is
            // toasted here and shown to the tools (the Map reloads).
            EngineNotice::BrowserCredential(ask) => {
                self.browser_credential(ask);
                return;
            }
            EngineNotice::BrowserCaptured(c) => self.browser_captured(c),
            // BX9: a login or tag kept is toasted here; the views follow
            // the identities' and the history's own notices.
            EngineNotice::BrowserKept(k) => self.browser_kept(k),
            // BX7: a new canary sighting is toasted; Signals reads the
            // store itself.
            EngineNotice::CanarySighted(s) => self.canary_sighted(s),
            _ => {}
        }
        // Playtest C1: a taken proxy port, and what became of the choice.
        match &notice {
            EngineNotice::ProxyPortInUse { addr, free } => self.port_in_use(*addr, *free),
            EngineNotice::Listener(state) => self.port_listener_changed(state),
            _ => {}
        }
        // BX-E: the `ext n` chip follows a launch or a close at once.
        if matches!(notice, EngineNotice::Browser(_) | EngineNotice::Upstream(_)) {
            self.rules_chip_follow();
        }
        // Playtest B4: what the look for a browser binary said, for the
        // tutorial's last card and the walkthrough.
        if let EngineNotice::Browser(crate::engine::browser::BrowserNotice::Probed(found)) = &notice
        {
            use crate::onboarding::BrowserOffer;
            self.browser_offer = match found {
                Ok(()) => BrowserOffer::Available,
                Err(why) => BrowserOffer::Unavailable(why.clone()),
            };
            self.dirty = true;
        }
        self.dirty = true;
        // The stats bar's findings count and the open findings menu.
        self.findings_notice(&notice);
        self.waiting_notice(&notice);
        // UX-02-03 #3: `Scanning…` goes when the scan it names ends.
        if let EngineNotice::Scan {
            update: crate::engine::ScanUpdate::Ended { .. } | crate::engine::ScanUpdate::Rejected(_),
            ..
        } = &notice
        {
            self.clear_stale_toast(|t| t.starts_with("Scanning…"));
        }
        // TX-T9 (QA #2): the bake of `Transmute with recipe…` is taken by
        // value (its output moves into the preview, never copied); no tool
        // owns that id.
        if let EngineNotice::RecipeBaked { request, .. } = &notice {
            if self.owns_recipe_bake(*request) {
                if let EngineNotice::RecipeBaked { request, result } = notice {
                    self.recipe_baked(request, result);
                }
                return;
            }
        }
        // QC2: the from-file prompt's check (Ritual's own checks carry
        // other ids, and the tools still see the notice below).
        if let EngineNotice::RitualFile { request, result } = &notice {
            self.cast_file_checked(*request, result);
        }
        if let (EngineNotice::Compared { request, result }, Some(scry)) =
            (&notice, self.scry.as_mut())
        {
            scry.on_compared(*request, result);
        }
        // A marked row's history record for the Scry overlay (SCRY2).
        if let (EngineNotice::HistoryRecord { request, result }, Some(scry)) =
            (&notice, self.scry.as_mut())
        {
            let engine = self.engine.clone();
            let lane = engine.as_ref().map(crate::scry::ScryLane);
            scry.on_history(
                *request,
                result,
                lane.as_ref().map(|l| l as &dyn crate::tools::scry::ScryApi),
            );
        }
        // Q8 (QA-2012): the intercept flag follows the engine's notice, not
        // the toggle action, so the "intercept on" moment is read here.
        let intercept_was = self.proxy.intercept;
        let in_example = self.example.is_some();
        let p = &mut self.proxy;
        match &notice {
            EngineNotice::Listener(state) => match state {
                ListenerState::Starting(addr) => {
                    p.listener = addr.to_string();
                    p.retrying = p.retrying || matches!(p.run, ProxyRun::Stopped(_));
                    p.run = ProxyRun::Starting;
                }
                ListenerState::Running(addr) => {
                    p.listener = addr.to_string();
                    p.retrying = false;
                    p.run = ProxyRun::Running;
                    // CQ-14: the example project never uses the configured
                    // address; where the address is named, that is said.
                    p.example_own = in_example && p.listener != p.configured;
                }
                ListenerState::Stopped { addr, reason } => {
                    p.listener = addr.to_string();
                    p.run = ProxyRun::Stopped(reason.clone());
                }
            },
            // Handled above (the "port in use" dialog, playtest C1).
            EngineNotice::ProxyPortInUse { .. } => {}
            EngineNotice::CaReady { cert_path } => {
                let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
                p.ca_path = display_dir(cert_path, home.as_deref());
                p.ca_file = Some(cert_path.to_string_lossy().into_owned());
            }
            EngineNotice::HistoryAdded { summary, total } => {
                p.history = Some(*total);
                if summary.source == hexe_core::history::ToolSource::Proxy {
                    p.seen.request(
                        &summary.host,
                        summary.scheme == hexe_core::net::Scheme::Https,
                    );
                }
            }
            EngineNotice::HistoryChanged { total } => p.history = Some(*total),
            EngineNotice::InterceptQueued { summary, pending } => {
                p.pending = *pending;
                // A held request came through the proxy too (J3 Check).
                if summary.kind == hexe_core::intercept::InterceptKind::Request {
                    p.seen.request(
                        &summary.target.host,
                        summary.target.scheme == hexe_core::net::Scheme::Https,
                    );
                }
            }
            EngineNotice::InterceptResolved { pending, .. } => p.pending = *pending,
            EngineNotice::ProxyError {
                kind: hexe_core::proxy::ProxyErrorKind::ClientTls,
                host,
                ..
            } => {
                p.seen.refused();
                // QA-2356: say it (coalesced): a client that does not trust
                // the CA otherwise leaves no trace in HEXE.
                if p.tls_refused.record(host.as_deref(), Instant::now()) {
                    let who = p
                        .tls_refused
                        .host
                        .clone()
                        .unwrap_or_else(|| "a client".into());
                    let text = format!("Client refused HEXE's certificate · {who}");
                    self.toast(truncate(&text), ToastLevel::Warn);
                }
            }
            EngineNotice::InterceptToggled { enabled, pending } => {
                p.intercept = self.intercept_wish.unwrap_or(*enabled);
                p.pending = *pending;
            }
            EngineNotice::Resync(snap) => {
                p.history = Some(snap.history);
                p.pending = snap.pending;
                p.intercept = self.intercept_wish.unwrap_or(snap.intercept);
                p.dropped = snap.dropped;
            }
            EngineNotice::Warning(text) => {
                let text = truncate(text);
                self.toast(text, ToastLevel::Warn);
            }
            EngineNotice::HistorySetAside { moved_to, fresh } => {
                self.history_set_aside(moved_to, *fresh);
            }
            EngineNotice::ProjectGone(text) => {
                self.project_gone = true;
                let text = truncate(text);
                self.toast(text, ToastLevel::Error);
            }
            EngineNotice::Error(text) => {
                let text = truncate(text);
                self.toast(text, ToastLevel::Error);
            }
            EngineNotice::Message(text) => {
                let text = truncate(text);
                self.toast(text, ToastLevel::Info);
            }
            EngineNotice::HistoryIngestFailed { count } => {
                let s = if *count == 1 { "" } else { "s" };
                self.toast(
                    format!("{count} history row{s} not saved · see log"),
                    ToastLevel::Error,
                );
            }
            EngineNotice::ImageEncoded { key, result } => {
                // Dropped when nobody waits for it (settings changed).
                self.images.finish(*key, result.clone());
            }
            EngineNotice::ImageCut { part, result } => {
                self.images.finish_part(*part, result.clone());
            }
            EngineNotice::ImageDefaultsSaved {
                backend,
                protocol,
                result,
            } => match result {
                Ok(()) => self.toast(
                    format!("Saved {backend} · {protocol} in config.toml"),
                    ToastLevel::Success,
                ),
                Err(e) => self.toast(format!("Not saved: {}", truncate(e)), ToastLevel::Error),
            },
            EngineNotice::SettingsSaved { request, result } => {
                self.wordlist_saved(*request, result);
                self.walkthrough_saved(*request, result);
                self.port_saved(*request, result);
                self.terminal_saved(*request, result);
                self.colours_saved(*request, result);
                self.setup_saved(*request, result);
                self.tutorial_mode_saved(*request, result);
                self.scope_enforcement_saved(*request, result);
                self.traffic_layout_saved(*request, result);
                self.intercept_length_saved(*request, result);
                self.recast_layout_saved(*request, result);
                self.editor_mode_saved(*request, result);
                self.favourites_saved(*request, result);
            }
            // Split pane layout persistence (resizable panes): silent on
            // success (the resize itself is the feedback), a quiet log on
            // failure so a read-only config never nags on every drag.
            EngineNotice::LayoutSaved { tool_id, result } => {
                if let Err(e) = result {
                    tracing::warn!(tool = %tool_id, error = %e, "layout not saved");
                }
            }
            EngineNotice::RenderDefaultSaved {
                category,
                choice,
                result,
                ..
            } => match result {
                Ok(()) => {
                    let text = render_view::RenderPane::saved_toast(*category, choice);
                    self.toast(text, ToastLevel::Success);
                }
                Err(e) => self.toast(format!("Not saved: {}", truncate(e)), ToastLevel::Error),
            },
            // Per-tool business.
            EngineNotice::OastStatus(health) => self.oast = health.clone(),
            EngineNotice::OastInteraction(_) => self.oast_hit(1),
            EngineNotice::OastPolled(_) => {
                if let Some(away) = self.oast_away.take() {
                    let shown = self.active == ToolId::Oast.tab();
                    if away > 0 && !shown && self.overlay.is_none() {
                        let text = self.fill_toast_keys(&oast_text::away_toast(away));
                        self.toast(text, ToastLevel::Info);
                    }
                }
            }
            // A coalesced flood counts like its hits (the tool re-queries).
            EngineNotice::OastResync { missed } => self.oast_hit(*missed),
            // M9b: a history record a pivot asked for loaded — finish the
            // send/open. (Tools still see this notice via the forward below.)
            EngineNotice::HistoryRecord { request, result } => {
                if let Some(pos) = self.pending_pivots.iter().position(|(r, _)| r == request) {
                    let (_, pa) = self.pending_pivots.remove(pos);
                    match result {
                        Ok(Some(record)) => {
                            let record = (**record).clone();
                            self.complete_pivot(pa, &record);
                        }
                        // M9b (QA-1263): the row was deleted since the graph
                        // cached it — say so, never silently navigate.
                        Ok(None) => self.toast("That request no longer exists", ToastLevel::Warn),
                        Err(e) => {
                            self.toast(format!("Pivot failed: {}", truncate(e)), ToastLevel::Error)
                        }
                    }
                }
            }
            // EG5: the pivots for the open menu's node arrived from the world
            // — fold them into the menu's first section (the views consume
            // their own replies via `on_engine`, below).
            EngineNotice::Tags { request, result } => self.tags_landed(*request, result),
            EngineNotice::Entity { request, result } => {
                let mine = self.pivot.as_ref().is_some_and(|p| p.request == *request);
                if mine {
                    self.pivots_arrived(result);
                }
                self.entity_edit_landed(*request, result);
            }
            #[cfg(test)]
            EngineNotice::OastPayloads { .. } => {}
            EngineNotice::ProxyError { .. }
            | EngineNotice::OastConsent { .. }
            | EngineNotice::OastResponses(_)
            | EngineNotice::Signals { .. }
            | EngineNotice::SignalExchange { .. }
            | EngineNotice::OastPage { .. }
            | EngineNotice::OastCount { .. }
            | EngineNotice::OastRecord { .. }
            // Taken above (`waiting_notice`).
            | EngineNotice::Waiting { .. }
            | EngineNotice::WsAdded(_)
            | EngineNotice::WsPage { .. }
            | EngineNotice::WsRecord { .. }
            | EngineNotice::OastHits { .. }
            | EngineNotice::HistoryPage { .. }
            | EngineNotice::HistoryCount { .. }
            | EngineNotice::HistoryFacets { .. }
            | EngineNotice::Rendered { .. }
            | EngineNotice::ScopeChanged
            | EngineNotice::Sitemap { .. }
            | EngineNotice::Surface { .. }
            | EngineNotice::SurfaceRows { .. }
            | EngineNotice::ScopeImported { .. }
            | EngineNotice::ScopeExported { .. }
            | EngineNotice::Recast(_)
            | EngineNotice::RecastTemplate { .. }
            | EngineNotice::Ritual { .. }
            | EngineNotice::RitualFile { .. }
            | EngineNotice::RitualWorked { .. }
            | EngineNotice::Scan { .. }
            | EngineNotice::ScanLate { .. }
            | EngineNotice::PassiveIssue { .. }
            | EngineNotice::PassiveSweep { .. }
            | EngineNotice::PassiveSwitched { .. }
            | EngineNotice::ScanTasks(_)
            | EngineNotice::ScanForm { .. }
            | EngineNotice::ScanIssueList { .. }
            | EngineNotice::Transmuted { .. }
            | EngineNotice::Compared { .. }
            | EngineNotice::Findings { .. }
            | EngineNotice::FindingsChanged(_)
            | EngineNotice::FindingsResync
            | EngineNotice::Actions { .. }
            | EngineNotice::Creds { .. }
            | EngineNotice::Jobs { .. }
            | EngineNotice::JobChanged(_)
            | EngineNotice::JobOutput { .. }
            | EngineNotice::JobImported { .. }
            | EngineNotice::JobLive { .. }
            | EngineNotice::PathStat { .. }
            // E6: the tool that asked takes its decoded view.
            | EngineNotice::DecodedView { .. }
            // F7: Recast takes its search's hits.
            | EngineNotice::RecastSearch { .. }
            // F5: the pane that asked takes its matches.
            | EngineNotice::Find { .. }
            | EngineNotice::Plugins { .. }
            | EngineNotice::PluginsChanged(_)
            // PC6: Extensions takes the new refusal counts.
            | EngineNotice::PluginRefusals(_)
            | EngineNotice::PluginViews(_)
            // PC6: one Warn toast for the plugins autoload skipped.
            | EngineNotice::PluginsAutoloadSkipped(_)
            | EngineNotice::PluginView { .. }
            | EngineNotice::PluginViewEffects { .. }
            | EngineNotice::PluginViewDropped { .. }
            // PC3: handled below, before the tools hear them.
            | EngineNotice::PluginCommands(_)
            | EngineNotice::PluginCommandDone { .. }
            // PC2: Settings and Extensions follow these in `on_engine`.
            | EngineNotice::PluginSettings(_)
            // The chip follows below; Settings takes the rest.
            | EngineNotice::Upstream(_)
            | EngineNotice::PluginSecretSaved { .. }
            | EngineNotice::PluginSecret { .. }
            | EngineNotice::PluginStoreDeleted { .. }
            | EngineNotice::Browser(_)
            | EngineNotice::BrowserGo(_)
            | EngineNotice::BrowserIntercept(_)
            | EngineNotice::BrowserScope(_)
            | EngineNotice::BrowserSend(_)
            | EngineNotice::BrowserCaptured(_)
            | EngineNotice::BrowserKept(_)
            | EngineNotice::BrowserCredential(_)
            // BX7: toasted above; the Canary tool takes its pairing.
            | EngineNotice::CanarySighted(_)
            | EngineNotice::CanaryPairing { .. }
            // EG5: the Graph view and the Map card follow the world live
            // through their own `on_engine` (`tools::live`).
            | EngineNotice::GraphChanged { .. }
            // CQ-5: the lists replace the row themselves (`on_notice`).
            | EngineNotice::HistoryUpdated { .. }
            | EngineNotice::HistoryAnnotated
            // TAGS: every list that shows the rows takes their tags.
            | EngineNotice::HistoryTagged(_)
            | EngineNotice::JobsResync
            // QA-2979: the Map card asks again in Target's `on_engine`.
            | EngineNotice::ToolsChecked => {}
            // M10: a coalescing "re-read the snapshot" signal; refresh the
            // drawer's stored snapshot so rendering stays a pure read.
            // P0.4: a piped command ended; show what it printed.
            EngineNotice::Piped { request, result } => self.on_piped(*request, result.clone()),
            // E7: the save prompt's write and its path completion (the
            // tools take their own completions in `on_engine`).
            EngineNotice::FileSaved { request, result } => self.on_file_saved(*request, result),
            EngineNotice::Assets { request, result } => {
                if let Ok(crate::engine::assets::AssetsReply::Completed { typed, completion }) =
                    result
                {
                    self.save_completed(*request, typed, completion);
                }
            }
            // MAP-SRC: the Map takes its remote-tree replies through the
            // forward to the tools.
            EngineNotice::Rtree { .. } => {}
            // TX-T9: a `Transmute with recipe…` bake and the library list
            // (the recipe view takes its own replies through the forward).
            EngineNotice::RecipeBaked { .. } | EngineNotice::MagicSuggested { .. } => {}
            EngineNotice::RecipeLibrary { request, reply } => self.shelf_landed(*request, reply),
            // P0.2: a reload asked from the Variables view shows it again.
            EngineNotice::VarsChanged => self.vars_changed(),
            // BK 1.1: the Replay-as view reads it.
            EngineNotice::Replay(_) => {}
            // P0.3: a reload asked from the Hooks menu shows it again.
            EngineNotice::HooksChanged => self.hooks_changed(),
            EngineNotice::ProxyRulesWaiting(_) => self.rules_consent_ask(),
            // BX-E: Settings › Browser reads them.
            EngineNotice::BrowserExtensions(_) => {}
            EngineNotice::BrowserExtensionsFailed(why) => {
                let why = crate::ui::escape::escaped_text(why);
                self.toast(crate::ui::ellipsize(&why, 60), ToastLevel::Warn);
            }
            EngineNotice::HookFlagsDropped(n) => {
                self.hook_flags_dropped = *n;
                self.dirty = true;
            }
            // P0.3: a post-receive hook flagged a recorded exchange.
            EngineNotice::PluginActivity(a) => self.hook_flagged(a),
            EngineNotice::Apprentice(n) => self.apprentice_notice(n.clone()),
            // Q7: the shop, the seed, the policy.
            EngineNotice::Example(u) => self.example_notice(u),
            // J5: the reload Settings asked for after a write.
            EngineNotice::ConfigLoaded { result, .. } => {
                if let Ok(config) = result {
                    let config = Arc::clone(config);
                    let _ = self.config_from_disk(&config, true);
                }
            }
            EngineNotice::ProjectChecked { request, result } => {
                let (request, result) = (*request, result.clone());
                self.project_checked(request, result);
            }
            // QC2: a Quick Cast form's save (Ritual ignores it).
            EngineNotice::CastSaved { request, result } => {
                let (request, result) = (*request, result.clone());
                self.cast_saved(request, &result);
            }
        }
        self.proxy.refresh();
        // TV3: the tabs follow the set of plugin views before the tabs
        // hear the notice, so a new tab hears it too (and asks for its
        // model) and a removed one hears nothing more.
        if let EngineNotice::PluginViews(update) = &notice {
            self.sync_plugin_tabs(update);
        }
        // TV4: what a view's answer asks of the app (its effects, the
        // action ids of its model) before the tabs hear the notice.
        // PC6: the consent dialog's answer (it closes or is rebuilt) and
        // the autoload skips; the dialog's answer is no failure to say
        // again.
        if !self.plugin_consent_notice(&notice) {
            self.plugin_view_notice(&notice);
        }
        // PC3: the commands follow the engine's set; a run's end is
        // carried out.
        self.plugin_commands_notice(&notice);
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::at(self.engine.clone(), self.now()).holding(self.live_holds());
            if let Some(tool) = self.tools.get_mut(i) {
                tool.on_engine(&notice, &mut cx);
            }
            self.run_requests(cx.take_requests(), 0);
        }
        self.insertion_follow();
        if let EngineNotice::InterceptQueued { summary, .. } = &notice {
            self.intercepted_toast(summary.kind);
        }
        if let EngineNotice::Recast(event) = &notice {
            self.vars_withheld_notice(event);
        }
        self.refresh_menu();
        // Q8: the moments, tours and practice a notice brings.
        self.live_notice(&notice, intercept_was);
    }

    /// Test hook (A8 testkit): runs `requests` as if a tool had made them.
    #[cfg(test)]
    pub(crate) fn run_requests_for_test(&mut self, requests: Vec<AppRequest>) {
        self.run_requests(requests, 0);
    }

    /// Carries out what tools asked for. `depth` bounds chains of requests
    /// triggered by requests.
    fn run_requests(&mut self, requests: Vec<AppRequest>, depth: usize) {
        for request in requests {
            if depth >= MAX_REQUEST_DEPTH {
                tracing::warn!(?request, "app request chain too deep; dropped");
                continue;
            }
            match request {
                AppRequest::Toast(text, level) => self.toast(text, level),
                AppRequest::DismissToast(text) => {
                    if self.toast.as_ref().is_some_and(|t| t.text == text) {
                        self.toast = None;
                        self.toast_background = false;
                        self.dirty = true;
                        self.release_toast(self.now());
                    }
                }
                // QC1: Ritual opens the Cast's tab and starts it; the app
                // shows Ritual so the results are in view.
                AppRequest::RunCast { .. } => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Ritual.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    if taken {
                        self.select_tool(ToolId::Ritual.tab());
                    } else {
                        self.toast(
                            crate::tools::quick_cast_toast("Ritual is not available yet"),
                            ToastLevel::Info,
                        );
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                // The app hands it to the lens; a tool never asks for it.
                AppRequest::ApprenticeLens(_) => {}
                // MR: the rule test, in Settings (`app_rules.rs`).
                AppRequest::RuleTest(_) => {
                    self.select_tool(ToolId::Settings.tab());
                    self.dirty = true;
                    let mut cx = ToolCx::at(self.engine.clone(), self.now())
                        .with_plugins(self.plugin_registry.clone());
                    if let Some(t) = self.tools.builtin_mut(ToolId::Settings) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                AppRequest::OpenMenu(entries) => self.open_rows_menu(entries),
                AppRequest::OpenMenuHere(entries) => self.open_menu_here(entries),
                AppRequest::FindRecipes { current } => self.open_find_recipes(current.as_deref()),
                AppRequest::ShowPluginView { plugin, view } => {
                    self.show_plugin_view(&plugin, &view);
                }
                AppRequest::RunPluginCommand { plugin, command } => {
                    self.apply_global(Action::PluginCommand { plugin, command });
                }
                AppRequest::CopyCommandKey { plugin, command } => {
                    self.copy_command_key(&plugin, &command);
                }
                // PC6: a user's enable or review of a plugin that asks.
                AppRequest::PluginConsent(info) => self.plugin_consent_request(*info),
                AppRequest::ExtensionsPlugin { .. } => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(ToolId::Extensions.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                AppRequest::SaveRenderDefault { .. } if self.previewing() => {
                    self.toast("Preview · nothing is saved", ToastLevel::Info);
                }
                AppRequest::SaveRenderDefault { category, choice } => {
                    match (&self.engine, &self.config_file) {
                        (Some(e), Some(path)) => {
                            e.save_render_default(path.clone(), category, choice);
                        }
                        _ => self.toast("Cannot save: no config file here", ToastLevel::Warn),
                    }
                }
                AppRequest::SaveWordlist {
                    name,
                    path,
                    replace,
                } => self.save_wordlist(name, path, replace),
                AppRequest::ToastWithKeys(text, level) => {
                    let link = crate::toast::link_of(&text);
                    let text = self.fill_toast_keys(&text);
                    self.toast(text, level);
                    if let Some(t) = self.toast.as_mut() {
                        t.link = link;
                    }
                }
                AppRequest::ToastWithKey {
                    text,
                    level,
                    action,
                    verb,
                } => {
                    let chain = self.tool_chain();
                    let key = self.labeler().compact_preferring(&action, &chain, None);
                    let text = crate::toast::with_key(&text, level, key.as_deref(), verb);
                    self.toast(text, level);
                }
                AppRequest::ToastFit {
                    texts,
                    level,
                    action,
                    verb,
                    quiet_on,
                    background,
                } => {
                    let fit = FitToast {
                        texts,
                        level,
                        action: Some(action),
                        verb,
                        quiet_on,
                        background,
                    };
                    if background {
                        self.background_toast(fit);
                    } else {
                        if let Some(text) = fit.texts.first() {
                            self.keep_message(&text.clone(), fit.level);
                        }
                        self.show_fit(fit, Instant::now());
                    }
                }
                AppRequest::ConfirmWhenFree(mut dialog) => {
                    // Armed now, with the chain that asked.
                    self.arm_dialog(&mut dialog);
                    if self.overlay.is_none() {
                        self.show_dialog(*dialog);
                    } else {
                        self.deferred.push(*dialog);
                    }
                }
                AppRequest::OpenOverlay(overlay) => {
                    if self.overlay.is_none() {
                        self.overlay = Some(*overlay);
                    }
                }
                AppRequest::Confirm(mut dialog) => {
                    if dialog.fill {
                        let filled: Vec<String> =
                            dialog.message.iter().map(|m| self.fill_keys(m)).collect();
                        dialog.message = filled;
                    }
                    if self.overlay.is_none() {
                        // The trigger's chords in the chain that asked
                        // confirm while the dialog is open.
                        self.arm_dialog(&mut dialog);
                        self.show_dialog(*dialog);
                    } else if let dialog::Purpose::Tool(tool) = dialog.purpose {
                        // Not shown: the tool hears "no" for this very
                        // dialog, so nothing waits on it.
                        self.answer_dialog(tool, dialog.id, false, depth + 1);
                    }
                }
                AppRequest::Copy { text, what } => self.copy_text(text, "Copied", what),
                AppRequest::CopyShown { text } => {
                    let what = format!("{} ch (as shown)", text.chars().count());
                    self.copy_text(text, "Copied", &what);
                }
                AppRequest::SendToScry(_) => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Scry.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Send to Scry: not available yet", ToastLevel::Info);
                    }
                }
                AppRequest::OpenScry { a, b } => self.open_scry(*a, *b),
                AppRequest::ReplayAs { .. } | AppRequest::OpenExchange(_) => {
                    let tool = match &request {
                        AppRequest::OpenExchange(_) => ToolId::Recast,
                        _ => ToolId::Replay,
                    };
                    self.select_tool(tool.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(tool.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                AppRequest::CreateFinding(_) | AppRequest::AddEvidence(_) => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Findings.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Findings: not available yet", ToastLevel::Info);
                    }
                }
                AppRequest::PreviewConfig(config) => self.preview_apply(config),
                AppRequest::EditEntity { cmd, entity } => self.open_entity_edit(cmd, Some(entity)),
                AppRequest::NoteRow { target, note } => self.open_row_note(target, &note),
                AppRequest::Run(action) => {
                    // Bounded like every nested request (an action that
                    // asks for itself again stops here).
                    if depth < 4 {
                        self.apply(*action);
                    }
                }
                AppRequest::RunToolForm { .. } => {
                    self.select_tool(ToolId::Tools.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(ToolId::Tools.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                // Playtest F4: a Map card's job row opens that job.
                AppRequest::ShowJob(_) => {
                    self.select_tool(ToolId::Tools.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Tools.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Jobs: not available", ToastLevel::Info);
                    }
                }
                AppRequest::ScanTask { .. } => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(ToolId::Scanner.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                AppRequest::QuietJobEnds(_) | AppRequest::ScanFeed(_) => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(ToolId::Tools.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                AppRequest::ShowOastPayload(_) | AppRequest::ShowOastHit { .. } => {
                    self.select_tool(ToolId::Oast.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Oast.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Oracle: not available", ToastLevel::Info);
                    }
                }
                // M9b: a FocusNode/FocusService pivot shows Target › Graph;
                // BX3: a host from HEXE's browser shows the Map on it.
                AppRequest::ShowGraphNode(_) | AppRequest::MapHost(_) => {
                    self.select_tool(ToolId::Target.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Target.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Graph: not available", ToastLevel::Info);
                    }
                }
                AppRequest::ImportApi(_) => {
                    self.select_tool(ToolId::Target.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.get_mut(ToolId::Target.index()) {
                        t.receive(&request, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), depth + 1);
                }
                // F3: `Run again from here…` goes through the same runner.
                AppRequest::RunFromHere(_) => {
                    self.select_tool(ToolId::Target.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Target.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Run again from here: not available", ToastLevel::Info);
                    }
                }
                // M9c: an Orchestrate pivot fires a tool through Target's
                // existing scope-confirmed Run ▸ runner.
                AppRequest::OrchestrateRun(_) => {
                    self.select_tool(ToolId::Target.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Target.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Orchestrate: not available", ToastLevel::Info);
                    }
                }
                // Q10: a host HEXE's browser refused goes into scope through
                // Target's scope path (asks first, undoable); the user stays
                // where the list was.
                AppRequest::ScopeEnforcementOff => self.turn_scope_enforcement_off(),
                // BX6: Target › Credentials, the add form prefilled.
                AppRequest::CredentialFromBrowser(_) => {
                    self.select_tool(ToolId::Target.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Target.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Credentials: not available", ToastLevel::Info);
                    }
                }
                AppRequest::IncludeHost(_) | AppRequest::IncludeHostFromBrowser(_) => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Target.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Scope: not available", ToastLevel::Info);
                    }
                }
                // M9b: a FilterHistory pivot narrows the Logger.
                AppRequest::ShowLoggerFilter(_)
                | AppRequest::ShowInTraffic { .. }
                | AppRequest::TrafficHost(_) => {
                    self.select_tool(ToolId::Logger.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Logger.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Logger: not available", ToastLevel::Info);
                    }
                }
                // M9b: an OpenFinding pivot selects the exact finding row, and
                // so does the waiting line.
                AppRequest::OriginTags(_) | AppRequest::Retagged { .. } => {
                    self.tell_recast(&request);
                }
                AppRequest::ShowFinding(_) | AppRequest::ShowNewFinding(_) => {
                    self.select_tool(ToolId::Findings.tab());
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Findings.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Findings: not available", ToastLevel::Info);
                    }
                }
                AppRequest::TransmuterFavourites { list, said } => {
                    self.save_favourites(&list, &said);
                }
                AppRequest::SendToTransmuter { .. }
                | AppRequest::LoadTransmuterChain { .. }
                | AppRequest::OpenRecipe { .. } => {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(ToolId::Transmuter.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast("Send to Transmuter: not available yet", ToastLevel::Info);
                    }
                }
                AppRequest::SendToRecast { .. }
                | AppRequest::SendToRecastAs { .. }
                | AppRequest::SendFromBrowser { .. }
                | AppRequest::SendToRitual { .. }
                | AppRequest::AddPointToRitual { .. } => {
                    let (tool, title) = match &request {
                        AppRequest::SendToRecast { .. }
                        | AppRequest::SendToRecastAs { .. }
                        | AppRequest::SendFromBrowser {
                            tool: crate::engine::bridge::SendTool::Recast,
                            ..
                        } => (ToolId::Recast, "Send to Recast"),
                        _ => (ToolId::Ritual, "Send to Ritual"),
                    };
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    let taken = self
                        .tools
                        .get_mut(tool.index())
                        .is_some_and(|t| t.receive(&request, &mut cx));
                    self.run_requests(cx.take_requests(), depth + 1);
                    if !taken {
                        self.toast(format!("{title}: not available yet"), ToastLevel::Info);
                    } else if matches!(request, AppRequest::SendToRecast { .. }) {
                        // TAGS: what is tried on a tagged request carries its
                        // tags. Not Ritual's runs: they would bury the lead.
                        let tool = self.active_tool().map(crate::tools::sources_of);
                        let tags = tool.map(|t| t.origin_tags()).unwrap_or_default();
                        if !tags.is_empty() {
                            self.tell_recast(&AppRequest::OriginTags(tags));
                        }
                    }
                }
            }
        }
    }
}

/// Cuts engine text to [`MAX_EVENT_CHARS`] chars (on a char boundary) plus `…`.
fn truncate(text: &str) -> String {
    match text.char_indices().nth(MAX_EVENT_CHARS) {
        Some((cut, _)) => format!("{}…", text.get(..cut).unwrap_or_default()),
        None => text.to_owned(),
    }
}

/// A picked project the engine is checking.
#[derive(Debug, Clone)]
struct PendingCheck {
    /// The request the answer carries.
    request: notice::RequestId,
    /// How the user named it (project name or the path as typed).
    label: String,
    /// The action that opened the picker (it confirms the switch).
    trigger: Action,
    /// What was asked (asked again once the switch is confirmed).
    check: Option<engine::ProjectCheck>,
    /// The switch is confirmed: a clean answer restarts hexe.
    confirmed: bool,
}

/// A checked project waiting for the switch confirmation.
#[derive(Debug, Clone)]
struct SwitchPending {
    /// Its directory, as the check answered.
    dir: PathBuf,
    /// How the user named it.
    label: String,
    /// The check, asked again on confirmation (`None` in tests).
    check: Option<engine::ProjectCheck>,
    /// Save project as… rather than a switch.
    save: bool,
}

/// Start-up toast of a temporary project (at most 44 cells).
pub const TEMPORARY_HINT: &str = "Temporary · Save project as… keeps it";

/// `text` with the `(+N more in the log)` tail of a start toast that
/// stands for `more` further warnings (none: `text` as it is).
fn with_more(text: &str, more: usize) -> String {
    if more == 0 {
        text.to_owned()
    } else {
        format!("{text} (+{more} more in the log)")
    }
}

/// A start toast without its `(+N more in the log)` tail, and that N.
fn split_more(text: &str) -> (&str, usize) {
    let parsed = text.strip_suffix(" more in the log)").and_then(|rest| {
        let (head, n) = rest.rsplit_once(" (+")?;
        Some((head, n.parse().ok()?))
    });
    parsed.unwrap_or((text, 0))
}

/// Start-up notice for a project that opted into live in-scope image
/// loading (R10): renders may fetch in-scope image resources, so this one
/// project is no longer zero-egress.
pub const LIVE_IMAGES_NOTICE: &str = "Live in-scope images ON · renders may fetch in-scope images";

/// Held line of a temporary project: quitting or switching deletes it.
pub const TEMPORARY_LOST: &str = "The temporary project will be deleted";

/// Save project as… once the project folder is gone (QA-CQ4-T1): nothing
/// is "saved as it goes" any more. A moved folder still receives the
/// traffic; a deleted one keeps it only until hexe quits. Save project as…
/// cannot move the open databases, so the way out is to reopen.
pub const PROJECT_GONE_SAVE_AS: &str =
    "Project folder is gone · not saved; traffic since is lost on quit if it was deleted";

/// UX-03-03 #1: why Save project as… is disabled in the example project.
pub const EXAMPLE_NO_SAVE_AS: &str = "not in the example project";

/// UX-03-01 #3: how long the start-up note shows.
pub const START_NOTE_FOR: Duration = Duration::from_secs(5);

/// UX-03-03 #1: the start-up note in the example project (never `Save
/// project as…`, which the example refuses).
pub const EXAMPLE_NOTE: &str = "Example project · changes are not kept";

/// [`TEMPORARY_LOST`] in the example project's quit dialog (CQ-15).
pub const EXAMPLE_LOST: &str = "The example project and its traffic are discarded";

/// Held lines for the switch dialog: three at most, the `and N more`
/// summary included.
fn cap_held(mut held: Vec<String>) -> Vec<String> {
    if held.len() > 3 {
        let more = held.len() - 2;
        held.truncate(2);
        held.push(format!("and {more} more"));
    }
    held
}

/// Hidden characters (controls, bidi, zero-width) as `·`: names and paths
/// come from the user or the disk.
fn sanitize_line(s: &str) -> String {
    s.chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                '·'
            } else {
                c
            }
        })
        .collect()
}

/// The words for a refused switch in a toast (44 cells).
fn refusal_copy(why: &ProjectRefusal, label: &str) -> (String, ToastLevel) {
    project_picker::refusal_copy(why, label, project_picker::REFUSAL_CELLS)
}

/// The terminal window title for the project `name` (`projects.md` §7):
/// `acme · hexe`, or `hexe` without a project. The guard sanitizes it.
fn window_title(name: &str) -> String {
    if name.is_empty() {
        "hexe".to_owned()
    } else {
        format!("{} · hexe", crate::ui::project_name(name, 48))
    }
}

/// True for pointer motion with no button held (hover, E5).
fn is_motion(event: &Event) -> bool {
    matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Moved)
}

/// The kind of run a pointer event may be merged in: plain motion, or a
/// drag with one button and one set of modifiers. `None` for every event
/// that must be handled itself (presses, releases, wheel, keys).
fn pointer_run(event: &Event) -> Option<(Option<MouseButton>, KeyModifiers)> {
    match event {
        Event::Mouse(m) => match m.kind {
            MouseEventKind::Moved => Some((None, KeyModifiers::NONE)),
            MouseEventKind::Drag(button) => Some((Some(button), m.modifiers)),
            _ => None,
        },
        _ => None,
    }
}

/// The editor holding the request `view` is on, whatever is on screen.
fn points_editor<'a>(
    tools: &'a mut tools::tab::TabRegistry,
    view: &crate::tools::insertion::InsertionView,
) -> Option<&'a mut crate::editor::Editor> {
    let tool = tools.view_mut(view.tool())?;
    tool.sources_mut()?.points_editor(view.on()?)
}

/// Esc, as an action or (in a text field) as the key.
fn is_escape(action: &Action) -> bool {
    match action {
        Action::Cancel => true,
        Action::Key(chord) => chord.key == crate::keymap::chord::Key::Esc,
        _ => false,
    }
}

/// True for wheel events.
fn is_wheel(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(m) if matches!(
            m.kind,
            MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
                | MouseEventKind::ScrollLeft
                | MouseEventKind::ScrollRight
        )
    )
}

/// UX-03-01: one status-line button of the last frame.
#[derive(Debug, Clone)]
struct StatusKey {
    /// Its cells.
    rect: ratatui::layout::Rect,
    /// What a press runs.
    action: Action,
    /// When this `(rect, action)` first showed.
    shown: Instant,
    /// It took the cells of a key shown long enough to be aimed at.
    settles: bool,
}

/// UX-03-01: how long a key must have shown before a click on its cells
/// counts as aimed at it (below this nobody could have aimed: a frame
/// that only flickered through does not arm the settle rule).
pub const STATUS_AIM: std::time::Duration = std::time::Duration::from_millis(100);

/// UX-03-01: how long a status-line button must have shown before a press
/// on it runs (a hint cell never changes its action in the half second
/// before it is clicked).
pub const STATUS_SETTLE: std::time::Duration = std::time::Duration::from_millis(600);

/// Handles one terminal event. A mouse event arriving while state is dirty
/// first redraws via `draw`, so it resolves against the HitMap of what is
/// actually on screen, not the previous frame's. The exception is a wheel
/// or motion event when only wheel and motion events changed state since
/// the last frame: scrolling moves content and hover restyles it, neither
/// moves hit regions, so the map is still right and a flood is applied
/// without a redraw per event. With `[mouse] hover` off motion is dropped
/// here.
pub fn process_event<C: Clock>(
    state: &mut AppState,
    event: Event,
    hits: &mut HitMap,
    clicks: &mut ClickTracker<C>,
    draw: &mut dyn FnMut(&AppState) -> io::Result<HitMap>,
) -> io::Result<()> {
    let motion = is_motion(&event);
    if motion && !state.mouse.hover {
        return Ok(());
    }
    let wheel = is_wheel(&event) || motion;
    // A key of jump mode is about the labels on screen, as a press is.
    let aimed = matches!(event, Event::Mouse(_)) || state.jump.is_some();
    if aimed && state.dirty && !(wheel && state.wheel_only_dirty) {
        *hits = draw(state)?;
        state.drawn(hits);
    }
    match state.jump_event(&event) {
        crate::jump::Taken::No => {}
        crate::jump::Taken::Drop => return Ok(()),
        crate::jump::Taken::Act(action) => {
            clicks.forget_press();
            state.apply(action);
            return Ok(());
        }
    }
    // UX-03-01: a press on a status-line button that just changed under
    // the pointer does nothing (the user aimed at what was there before).
    if let Event::Mouse(m) = &event {
        if matches!(m.kind, MouseEventKind::Down(_))
            && state.status_unsettled(hits, (m.column, m.row))
        {
            clicks.forget_press();
            return Ok(());
        }
    }
    let was_dirty = state.dirty;
    let chain = state.chain();
    let capture = state.capturing_keys();
    let key = matches!(event, Event::Key(_));
    // What can put another row under a pointer that holds still (a key too,
    // once it maps to an action).
    let mut moves_rows = is_wheel(&event) || matches!(event, Event::Resize(..));
    if state.watch.active() {
        state.watch.source = Some(match &event {
            Event::Mouse(m) => {
                crate::watch::Source::Mouse(crate::watch::node_under(hits, m.column, m.row))
            }
            _ => crate::watch::Source::Key,
        });
    }
    // Rule 12: a double click on a one-line text field opens it larger,
    // whatever its press does (the first click gave it the keys).
    let field = match &event {
        Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
            Some((m.column, m.row))
        }
        _ => None,
    };
    if let Some(action) = input::translate(event, &state.keymap, &chain, hits, clicks, capture) {
        moves_rows |= key;
        let action = match field {
            Some((x, y)) if clicks.presses() == 2 && state.field_at(hits, x, y) => {
                if state.text_field().is_some() {
                    Action::FieldExpand
                } else {
                    action
                }
            }
            _ => action,
        };
        // ST3: a key's action runs on a node of the focus path.
        let action = if key && !capture {
            state.dispatch_key(action)
        } else {
            action
        };
        // QA-2771: while the "terminal too small" notice is up a key does
        // not act on what is not drawn: it would open a modal the renderer
        // hides, or run the lit row of a hidden menu (QA-MENU-3). Quit,
        // which the notice names, still works, and Esc still closes an
        // overlay hidden behind the notice (QA-195).
        let hidden = match &state.overlay {
            Some(overlay) => overlay.hidden_when_too_small() && !is_escape(&action),
            None => true,
        };
        let behind_notice =
            key && hidden && state.screen_too_small() && !matches!(action, Action::Quit);
        // The Space menu's row `jump to…` closes the menu and labels what is
        // beneath; the action's key labels the menu itself.
        let row = field.is_some()
            && action == Action::Jump(crate::jump::JumpCmd::Start)
            && matches!(state.overlay, Some(Overlay::Quick(_)));
        if row {
            state.quick_action(action);
        } else if !behind_notice {
            state.apply(action);
        }
    }
    state.watch.source = None;
    if std::mem::take(&mut state.drop_press) {
        clicks.forget_press();
    }
    if moves_rows {
        clicks.forget_row_press(key);
    }
    // EG5 (P6 rule 4): live views hold their updates while a button is down.
    state.mouse_held = clicks.button_held();
    if wheel && state.dirty && !was_dirty {
        state.wheel_only_dirty = true;
    }
    Ok(())
}

/// OS termination signals (SIGINT, and SIGTERM and SIGHUP on unix).
///
/// Created *before* the terminal is set up: once a handler is registered the
/// default "die immediately" action is replaced, so a signal arriving during
/// setup (e.g. the keyboard capability query) is queued for the event loop
/// instead of killing the process with the terminal still raw.
///
/// SIGHUP (the terminal window was closed, an SSH link dropped) is handled
/// like SIGTERM: the orderly, bounded shutdown cancels every job and stores
/// it (QA-151). By then the terminal is usually gone: drawing and the
/// restore fail quietly, the jobs are what matters.
#[derive(Debug)]
struct Signals {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    hangup: tokio::signal::unix::Signal,
    // SIGQUIT (`kill -QUIT`): its default dumps core without restoring the
    // terminal (QA-942), so we handle it like SIGTERM — the orderly shutdown
    // restores every mode. In raw mode Ctrl+\ is a key, not a signal, so this
    // only ever comes from an explicit kill.
    #[cfg(unix)]
    quit: tokio::signal::unix::Signal,
    #[cfg(not(unix))]
    ctrl_c: tokio::signal::windows::CtrlC,
    /// SIGINTs before this instant are ignored (see `forget_interrupts`).
    ignore_interrupts_until: Option<Instant>,
}

impl Signals {
    /// Registers the handlers; registration takes effect immediately.
    fn install() -> anyhow::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            Ok(Self {
                interrupt: signal(SignalKind::interrupt())
                    .context("failed to install SIGINT handler")?,
                terminate: signal(SignalKind::terminate())
                    .context("failed to install SIGTERM handler")?,
                hangup: signal(SignalKind::hangup()).context("failed to install SIGHUP handler")?,
                quit: signal(SignalKind::quit()).context("failed to install SIGQUIT handler")?,
                ignore_interrupts_until: None,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                ctrl_c: tokio::signal::windows::ctrl_c()
                    .context("failed to install ctrl-c handler")?,
                ignore_interrupts_until: None,
            })
        }
    }

    /// Forgets SIGINTs from the external editor's run. A Ctrl+C typed while
    /// it owned the terminal in cooked mode goes to the whole foreground
    /// process group: it was meant for the editor, not for hexe. tokio may
    /// deliver it a little after the editor exited, so interrupts are also
    /// ignored for [`INTERRUPT_GRACE`] (raw mode is back by then, where
    /// Ctrl+C is a key, not a signal). SIGTERM and SIGHUP are never ignored.
    fn forget_interrupts(&mut self) {
        self.ignore_interrupts_until = Some(Instant::now() + INTERRUPT_GRACE);
        #[cfg(unix)]
        {
            use futures::FutureExt as _;
            while self.interrupt.recv().now_or_never().is_some() {}
        }
    }

    /// True while a SIGINT is to be ignored (see [`Self::forget_interrupts`]).
    fn ignoring_interrupts(&self) -> bool {
        self.ignore_interrupts_until
            .is_some_and(|t| Instant::now() < t)
    }

    /// Resolves when any termination signal arrives.
    async fn recv(&mut self) {
        loop {
            #[cfg(unix)]
            tokio::select! {
                _ = self.interrupt.recv() => {}
                _ = self.terminate.recv() => return,
                _ = self.quit.recv() => {
                    tracing::info!("SIGQUIT: shutting down (restoring the terminal)");
                    return;
                }
                _ = self.hangup.recv() => {
                    tracing::info!("SIGHUP: the terminal went away; shutting down");
                    terminal::detach_stderr_after_hangup();
                    return;
                }
            }
            #[cfg(not(unix))]
            self.ctrl_c.recv().await;
            if !self.ignoring_interrupts() {
                return;
            }
            tracing::info!("SIGINT right after the external editor ignored");
        }
    }
}

/// How long after an external editor run a SIGINT is ignored.
const INTERRUPT_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// The engine settings for `config`, keeping the project's files at
/// `paths` and machine-local ones (plugins' user stores) under
/// `data_dir`, the directory `--data-dir` names (else the platform
/// default the CA and the history use).
pub fn engine_options(
    config: &Config,
    paths: Option<DataPaths>,
    data_dir: Option<&std::path::Path>,
) -> EngineOptions {
    let proxy = &config.settings.proxy;
    EngineOptions {
        paths,
        listen: proxy.listen,
        intercept_on_start: proxy.intercept_on_start,
        upstream_tls_verify: proxy.upstream_tls_verify,
        oracle: oast_options(&config.settings.oracle),
        jobs: config.settings.jobs.to_config(),
        keychain: engine::creds::KeychainChoice::for_app(),
        // Rhai plugins are discovered under `<config>/plugins/` (I2).
        plugins_dir: Some(config.dir.join("plugins")),
        // PC2: plugins keep their user-scope stores under hexe's data
        // directory, the one `--data-dir` moves (QA-2701).
        data_dir: data_dir.map(std::path::Path::to_path_buf),
        // Scanner check files and the recipe library their named recipes
        // resolve from, next to `config.toml`.
        checks_dir: Some(config.dir.join("checks")),
        // Quick Cast files (QC1), likewise.
        casts_dir: Some(config.dir.join("casts")),
        recipes_dir: Some(config.dir.join("recipes")),
        vars_file: Some(config.dir.join(crate::engine::vars::VARS_FILE)),
        hooks_file: Some(config.dir.join(crate::engine::user_hooks::HOOKS_FILE)),
        intrusive_checks: config.settings.scanner.intrusive_checks,
        apprentice: apprentice_policy(&config.settings.apprentice),
        upstream: hexe_core::net::Upstream::new(config.upstream()),
        example: None,
    }
}

/// The built-in model driver's config from `[apprentice]` (AP6): no endpoint
/// unless the endpoint and the model are valid and no secret sits in the
/// file (the loader warned about each); budgets clamped; the remote rules
/// are applied by the engine (it shows `Refused`).
pub fn driver_config(c: &crate::config::ApprenticeConfig) -> engine::apprentice::DriverConfig {
    let usable = c.driver_usable();
    engine::apprentice::DriverConfig {
        endpoint: c.parsed_endpoint().and_then(Result::ok).filter(|_| usable),
        key_account: c
            .parsed_endpoint()
            .and_then(Result::ok)
            .filter(|_| !c.secret_in_config)
            .as_ref()
            .map(engine::apprentice::account_for),
        model: c.model.clone().filter(|_| usable),
        allow_remote: c.allow_remote,
        allow_remote_plaintext: c.allow_remote_plaintext,
        ca_file: c
            .ca_file
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(engine::scope_file::expand_home),
        use_api_key: c.use_api_key,
        budgets: engine::apprentice::Budgets::clamped(c.budget_values()),
        memory: c.memory.to_core(),
        memory_context_bytes: usize::try_from(
            engine::apprentice::MEMORY_CONTEXT_BYTES.clamp(c.memory_context_bytes),
        )
        .unwrap_or(usize::MAX),
        max_tasks: usize::try_from(engine::apprentice::MAX_TASKS.clamp(c.max_tasks)).unwrap_or(0),
        observe: c.observe,
        observe_interval_secs: engine::apprentice::OBSERVE_INTERVAL_SECS
            .clamp(c.observe_interval_secs),
        observe_remote: c.observe_remote,
        name_recast_tabs: c.name_recast_tabs,
    }
}

/// The engine's Apprentice send policy from `[apprentice]` (QA-1342/1344).
fn apprentice_policy(c: &crate::config::ApprenticeConfig) -> engine::apprentice::SendPolicy {
    use crate::config::ApprenticeConfirm;
    use engine::apprentice::ConfirmPolicy;
    let confirm = match c.confirm {
        ApprenticeConfirm::Mutations => ConfirmPolicy::Mutations,
        ApprenticeConfirm::All => ConfirmPolicy::All,
        ApprenticeConfirm::None => ConfirmPolicy::None,
    };
    engine::apprentice::SendPolicy::new(c.timeout_secs, confirm)
        .with_confirm_checks(c.confirm_checks)
}

/// The engine's Oracle settings from `[oracle]` (`None`: off).
fn oast_options(c: &crate::config::OracleConfig) -> Option<engine::OastOptions> {
    use crate::config::{OracleBackend, OracleSel};
    let backend = match &c.backend {
        OracleSel::Builtin(b) => *b,
        // PC7: a plugin's provider; the engine builds it from the plugin
        // registry and asks the privacy notice naming the plugin and its
        // granted hosts.
        OracleSel::Plugin { plugin, name } => {
            return Some(engine::OastOptions {
                backend: engine::OastBackendChoice::Plugin {
                    plugin: plugin.clone(),
                    name: name.clone(),
                },
                poll: hexe_core::oast::PollerConfig::from_secs(c.poll_interval_secs),
                consent: None,
            })
        }
    };
    match backend {
        OracleBackend::None => None,
        OracleBackend::Interactsh => Some(engine::OastOptions {
            backend: engine::OastBackendChoice::Interactsh(
                hexe_core::oast::interactsh::InteractshConfig {
                    server_url: c.server_url.clone(),
                    token: c.token.clone(),
                    accept_invalid_certs: c.accept_invalid_certs,
                    ..Default::default()
                },
            ),
            poll: hexe_core::oast::PollerConfig::from_secs(c.poll_interval_secs),
            // The privacy notice names this server (K7).
            consent: c.server_url.clone(),
        }),
        OracleBackend::HexeOracle => Some(engine::OastOptions {
            backend: engine::OastBackendChoice::HexeOracle(
                hexe_core::oast::hexe_oracle::HexeOracleConfig {
                    server_url: c.server_url.clone(),
                    token: c.token.clone(),
                    // QA-3066: the server's `domain` when its API is
                    // reached under another name or port.
                    payload_domain: c.payload_domain.clone(),
                    accept_invalid_certs: c.accept_invalid_certs,
                    ..Default::default()
                },
            ),
            poll: hexe_core::oast::PollerConfig::from_secs(c.poll_interval_secs),
            // Your own server still sees the targets' addresses (K7).
            consent: c.server_url.clone(),
        }),
    }
}

/// The state a run starts with: `config` applied, the open project of
/// `start`, the example project, the start notices and overlays (the
/// walkthrough, a pending question), the tutorial's remembered progress.
/// `enhanced`: the terminal reports keys in the kitty protocol. Shared by
/// [`run`] and the docs screenshots (`hexe docs-shots`), so both start the
/// same app.
pub(crate) fn start_state(config: &Config, start: &SessionStart, enhanced: bool) -> AppState {
    let mut state = AppState::from_config(config);
    state.enhanced_keyboard = enhanced;
    state.terminal.caps.enhanced = state.enhanced_keyboard;
    // R10: layer the open project's `[render]` override over the global
    // config now that the project is known (`from_config` ran with none).
    state.project_render = start.project_render.clone();
    state.project_plugins = start.project_plugins.clone();
    if !state.project_render.is_empty() {
        let _ = state.apply_config(config);
    }
    state.start_project(start.info.clone(), start.switched);
    if let Some(from) = &start.outro {
        state.eyecandy.set_outro(from.clone());
    }
    if let Some(ex) = &start.example {
        state.start_example(ex.previous.clone(), ex.tutorial);
    }
    if let Some((text, level)) = start.notice.clone() {
        state.start_notice(text, level);
    }
    state.start_render_notices();
    // Playtest #6: a config file on its defaults is said first.
    state.config_broken_at_start(config);
    // J3: after the project is chosen (the startup prompt ran before).
    state.start_walkthrough(start.walkthrough);
    // Q6: the tutorial's remembered progress (machine-local state dir).
    state.tutorial_load(crate::tutorial::progress::path_in(
        start.state_dir.as_deref(),
    ));
    // FIRSTRUN (D4): a user who had HEXE before "Your setup" existed is
    // told once where it is; never a modal.
    if start.walkthrough {
        state.setup_hint_at_start();
    }
    // Q8: a first-start question put off with `Esc` returns now (after the
    // walkthrough's statement, when that shows).
    if start.walkthrough && state.overlay.is_none() {
        state.question_at_start();
    }
    // ST0: `[ui] shell = "classic"` is read, ignored and said once.
    state.classic_shell_notice(config);
    state.live_share();
    state
}

/// The engine's options and passive-check settings for a run of `config`
/// that starts with `start` (the example project forces its own listener
/// and demo shop).
pub(crate) fn start_engine_config(
    config: &Config,
    start: &SessionStart,
) -> (EngineOptions, engine::PassiveConfig) {
    let mut options = engine_options(config, start.paths.clone(), start.state_dir.as_deref());
    if let Some(ex) = &start.example {
        options.example = Some(engine::example::ExampleOptions {
            full: ex.full,
            ..engine::example::ExampleOptions::default()
        });
        options.listen = engine::example::proxy_listen();
    }
    // SC2: `[scanner] passive` / `trusted_origins`, applied before the
    // passive runner joins the history observer chain.
    let passive = engine::PassiveConfig {
        enabled: config.settings.scanner.passive,
        trusted_origins: config.settings.scanner.trusted_origins.clone(),
        // Off for a new user and under a config that did not load
        // (`Config::active_checks_basis`).
        active: config.active_checks_basis().0,
    };
    (options, passive)
}

/// Sets up the terminal, starts the engine (files of the open project in
/// `start`), runs the loop with `config` (hot-reloading it from its
/// directory), shuts the engine down within [`engine::SHUTDOWN_BOUND`],
/// and restores the terminal. Says whether to restart in another project.
/// `guard`: the terminal as the startup prompt left it (else taken here).
pub async fn run(
    config: Config,
    start: SessionStart,
    guard: Option<TerminalGuard>,
) -> anyhow::Result<RunExit> {
    // Checked before touching the terminal so an error prints on a sane
    // screen.
    if let Some(issue) = config
        .keymap
        .check(KNOWN_CHAINS)
        .into_iter()
        .find(|i| i.severity() == Severity::Error)
    {
        anyhow::bail!("the keymap has a conflict: {issue}");
    }
    terminal::install_panic_hook();
    let mut signals = Signals::install()?;
    // Any-motion tracking only when hover is on (E5).
    terminal::set_motion_tracking(config.settings.mouse.hover);
    // Setup does not wait for the terminal (the capability probes run after
    // the first frame, see `terminal::probe`); raw-mode ioctls still block
    // briefly, so tell tokio.
    let mut guard = match guard {
        Some(g) => g,
        None => tokio::task::block_in_place(TerminalGuard::new)
            .context("failed to initialise the terminal")?,
    };
    // The one place the project name always shows (`projects.md` §7);
    // the guard puts the user's title back on exit and before a restart.
    if config.settings.ui.set_title {
        if let Err(e) = guard.set_title(&window_title(&start.info.name)) {
            tracing::warn!("window title not set: {e}");
        }
    }
    // crossterm drops every colour when `NO_COLOR` is non-empty, which would
    // override an explicit `[ui] color` (QA-36). The theme already honours
    // `NO_COLOR` (depth `none` emits no colour), so crossterm always writes
    // what the theme asks for.
    crossterm::style::force_color_output(true);
    // QA-32: indexed colours 0-15 go out as 3x/4x/9x/10x codes.
    let mut term = Terminal::new(ClampedBackend::new(SgrWriter::new(io::stdout())))
        .context("failed to create the terminal backend")?;
    // CQ-9: whatever is on the screen now (the startup prompt's last frame)
    // is not what this `Terminal` thinks is there.
    force_full_redraw(&mut term).context("failed to clear the terminal")?;
    // Without a config directory there is nothing to watch.
    let watch = if config.dir.as_os_str().is_empty() {
        None
    } else {
        match ConfigWatcher::spawn(config.dir.clone()) {
            Ok(w) => Some(w),
            Err(e) => {
                tracing::warn!("config hot reload disabled: {e}");
                None
            }
        }
    };
    let (_watcher, cfg_rx) = match watch {
        Some((w, rx)) => (Some(w), Some(rx)),
        None => (None, None),
    };
    let mut state = start_state(&config, &start, terminal::keyboard_enhanced());
    let control = start.fully_controlled.then(|| {
        tracing::warn!("--fully-controlled: a local agent can do everything in this run");
        let rx = state.watch.allow_control();
        state.watch_configure(true);
        rx
    });
    // Eye candy: a reduced-motion variable keeps it off (read once).
    state
        .eyecandy
        .set_env_reduced(crate::eyecandy::reduced_motion_env());

    // The engine starts on its own task (CA generation, binding, opening
    // the database) while the first frame is drawn.
    let (notice_tx, notice_rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    // The native clipboard worker reports reads and failures here.
    let (clip_tx, clip_rx) = mpsc::unbounded_channel();
    state.clipboard.set_events(clip_tx);
    let (options, passive) = start_engine_config(&config, &start);
    // Hidden QA aid (A8 pty tests): HEXE_TEST_ENGINE_DELAY_MS=N holds the
    // engine start for N ms, so a signal can land while it is starting.
    let delay = std::env::var("HEXE_TEST_ENGINE_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(std::time::Duration::from_millis);
    let start = tokio::spawn(async move {
        if let Some(d) = delay {
            tokio::time::sleep(d).await;
        }
        Engine::start_with(options, notice_tx, passive).await
    });
    let mut engine = EngineSlot::Starting(start);

    let result = event_loop(
        &mut term,
        &mut guard,
        &mut signals,
        &mut state,
        Channels {
            cfg: cfg_rx,
            notices: notice_rx,
            clipboard: clip_rx,
            control,
        },
        &mut engine,
    )
    .await;
    if result.is_ok() && !terminal::panicked() {
        let text = if state.save_as.is_some() {
            "Saving project…"
        } else if state.switch_to.is_some() {
            "Switching project…"
        } else {
            "Shutting down…"
        };
        state.toast(text, ToastLevel::Info);
        let _ = draw_frame(&mut term, &state);
    }
    // Tools hand over what must be saved; the engine shutdown waits for it.
    state.before_exit();
    // Q6 (QA-1867): the tutorial's last progress write finishes alongside
    // the engine's, joined off the UI loop and bounded.
    let tutorial_writer = state
        .tutorial_finish()
        .map(|t| tokio::task::spawn_blocking(move || t.join()));
    let unsaved = engine.shutdown(engine::SHUTDOWN_BOUND).await;
    if let Some(join) = tutorial_writer {
        if tokio::time::timeout(TUTORIAL_FLUSH, join).await.is_err() {
            tracing::warn!("tutorial progress: the last write did not finish in time");
        }
    }
    // The backend's own drop writes (it re-shows the cursor), so it goes
    // first: nothing may reach the terminal after the restore. Never
    // ratatui's own drop, which panics on a hung-up terminal (QA-290).
    terminal::release_backend(term);
    // Explicit so the screen is restored before any error is printed.
    drop(guard);
    // Text on a finding the project did not take: where it is. `writeln!`,
    // since `eprintln!` panics on a hung-up terminal (QA-290).
    if let Some(u) = unsaved {
        use std::io::Write as _;
        let _ = writeln!(io::stderr(), "{}", u.message());
    }
    state.example_on_quit();
    result.map(|()| {
        match (
            state.switch_to.take(),
            state.save_as.take(),
            state.example_exit.take(),
        ) {
            (Some(dir), Some(name), _) => RunExit::SaveAs { dir, name },
            (Some(dir), None, _) => RunExit::SwitchProject(dir),
            (None, _, Some(example_app::ExampleExit::Enter { tutorial })) => {
                RunExit::EnterExample { tutorial }
            }
            (None, _, Some(example_app::ExampleExit::Leave)) => RunExit::LeaveExample,
            (None, _, None) => RunExit::Quit,
        }
    })
}

/// The engine as the event loop sees it.
#[derive(Debug)]
enum EngineSlot {
    /// `Engine::start` is still running.
    Starting(tokio::task::JoinHandle<Result<Engine, hexe_core::intercept::RuleError>>),
    /// Started.
    Running(Box<Engine>),
    /// Failed to start or already shut down; the UI runs without it.
    Gone,
}

impl EngineSlot {
    /// Resolves when a still-starting engine finishes starting; never
    /// otherwise.
    async fn started(
        &mut self,
    ) -> Result<Result<Engine, hexe_core::intercept::RuleError>, tokio::task::JoinError> {
        match self {
            EngineSlot::Starting(task) => task.await,
            _ => std::future::pending().await,
        }
    }

    /// Shuts the engine down (waiting for a start in progress first),
    /// within `bound` in total. Returns the text on findings that is not
    /// in the project.
    async fn shutdown(
        &mut self,
        bound: std::time::Duration,
    ) -> Option<engine::findings_keep::Unsaved> {
        let deadline = tokio::time::Instant::now() + bound;
        let engine = match std::mem::replace(self, EngineSlot::Gone) {
            EngineSlot::Running(e) => *e,
            EngineSlot::Starting(mut task) => {
                match tokio::time::timeout_at(deadline, &mut task).await {
                    Ok(Ok(Ok(e))) => e,
                    Ok(_) => return None,
                    Err(_) => {
                        // Stop it at its next await rather than let it bind
                        // the port (and log) after the terminal is restored.
                        task.abort();
                        tracing::warn!("engine still starting at shutdown; abandoned");
                        return None;
                    }
                }
            }
            EngineSlot::Gone => return None,
        };
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let report = engine.shutdown(left).await;
        if report.parked > 0 {
            tracing::info!(parked = report.parked, "intercepted items dropped on quit");
        }
        report.unsaved
    }
}

/// Error returned when a panic elsewhere has already restored the terminal.
fn background_panic() -> anyhow::Error {
    anyhow::anyhow!("a background task panicked; hexe shut down (see message above)")
}

/// How long the shutdown waits for the panic hook to flush its message and
/// crash report before giving up and exiting anyway (QA-23).
const PANIC_HOOK_FLUSH: std::time::Duration = std::time::Duration::from_secs(2);

/// Waits (bounded) for the panic hook on the panicking thread to finish
/// writing the message, log line and crash report, then returns the
/// [`background_panic`] error. Without this the process could exit while the
/// worker thread is still inside the hook, losing the panic output (QA-23).
async fn background_panic_flushed() -> anyhow::Error {
    let _ = tokio::time::timeout(PANIC_HOOK_FLUSH, terminal::panic_hook_finished()).await;
    background_panic()
}

/// Most frames [`draw_settled`] draws in one turn of the loop.
const SETTLE_PASSES: usize = 3;

/// Draws a frame, hands its layout to the state, and draws again (at most
/// [`SETTLE_PASSES`] frames) while that left the state dirty.
///
/// QA-2302: [`AppState::drawn`] may change what is drawn — a tutorial
/// `wait` resumes there, after the layout it waited for, and opens the
/// checks menu; a tool's `on_layout` re-lays itself out. The loop drew once
/// per wake, so that change sat undrawn until the next unrelated wake (the
/// insertion-mode toast's expiry, ~4 s later): the Scan step showed nothing
/// to act on. Bounded, so a state that is dirty after every frame cannot
/// spin the loop.
pub(crate) fn draw_settled(
    state: &mut AppState,
    draw: &mut dyn FnMut(&AppState) -> io::Result<HitMap>,
) -> io::Result<HitMap> {
    state.eyecandy_before_draw();
    let mut hits = draw(state)?;
    state.drawn(&hits);
    for _ in 1..SETTLE_PASSES {
        if !state.dirty {
            break;
        }
        state.eyecandy_before_draw();
        hits = draw(state)?;
        state.drawn(&hits);
    }
    Ok(hits)
}

/// Draws one frame and returns its hit regions.
fn draw_frame(
    term: &mut Terminal<ClampedBackend<SgrWriter<Stdout>>>,
    state: &AppState,
) -> io::Result<HitMap> {
    let mut hits = HitMap::new();
    let mut area = ratatui::layout::Rect::default();
    let mut layer = state
        .image_layer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A resize clears the screen; that goes out now, so nothing of it is
    // still buffered when the pictures below are written.
    term.autoresize()?;
    io::Write::flush(term.backend_mut())?;
    let mut sent = Ok(());
    let completed = term.draw(|f| {
        hits = ui::render(state, f);
        area = f.area();
        // R3: pictures something was drawn over (an overlay's box, a
        // menu, a toast) get no pixels until uncovered; the ones beside it
        // stay (audit D5).
        settle_pictures(&mut hits, f.buffer_mut(), &state.images);
        // Audit D4: kitty images shown through placeholder cells are
        // transmitted before ratatui flushes those cells (right after
        // this closure), so the terminal knows them when it draws the
        // cells. Rendering is over; this is the terminal layer's step.
        let mut out = io::stdout().lock();
        sent = layer
            .sync_virtual(area, hits.images(), &state.images, &mut out)
            .and_then(|wrote| match wrote {
                true => io::Write::flush(&mut out),
                false => Ok(()),
            });
    })?;
    // Run 4, R4-3: the cells a Sixel or iTerm2 picture leaves may be
    // written again from this frame (below); kept only while one is shown.
    let flushed = layer.may_erase().then(|| completed.buffer.clone());
    sent?;
    // R3: builtin pixel protocols are written after the frame, by the
    // terminal layer (rendering stays pure).
    let writer = term.backend_mut();
    // Run 4, R4-6: until the cell is measured again after a resize, an
    // iTerm2 picture fills its cells exactly (never past them).
    layer.set_exact_box(state.remeasure || state.cell_pending);
    // Run 5, R5-2: and a picture made for another cell than the one now
    // (a stand-in while the new cell's render is pending).
    layer.set_cell(state.graphics.cell);
    // Run 4, R4-6: a resize (a font zoom step) that landed while this
    // frame was drawn makes its rects wrong for the terminal: a picture
    // sized for the old rows ran past the pane and was never erased. No
    // pixels then; the resize's own frame writes them again.
    let now = ratatui::backend::Backend::size(writer).ok();
    if now.is_some_and(|s| (s.width, s.height) != (area.width, area.height)) {
        if layer.reset(writer)? {
            io::Write::flush(writer)?;
        }
        return Ok(hits);
    }
    let started = std::time::Instant::now();
    let mut wrote = layer.sync(area, hits.images(), &state.images, writer)?;
    let repaint = layer.take_repaint();
    if let (Some(buf), false) = (flushed, repaint.is_empty()) {
        // The cursor (and its colours) stay where ratatui left them.
        io::Write::write_all(writer, b"\x1b7")?;
        let cells = repaint.iter().flat_map(|r| {
            let buf = &buf;
            r.positions()
                .filter_map(move |at| buf.cell(at).map(|c| (at.x, at.y, c)))
        });
        ratatui::backend::Backend::draw(writer, cells)?;
        io::Write::write_all(writer, b"\x1b8")?;
        wrote = true;
    }
    if wrote {
        io::Write::flush(writer)?;
        // Run 5, R5-6: where a refit's time goes (debug log).
        tracing::debug!(
            target: "hexe::render",
            ms = started.elapsed().as_millis(),
            "pictures written"
        );
    }
    Ok(hits)
}

/// After a frame is drawn: settles its pictures against what was drawn
/// over them ([`render_view::image::settle`]; the overlay boxes are the
/// frame's [`HitTarget::Overlay`] regions).
pub fn settle_pictures(
    hits: &mut HitMap,
    buf: &ratatui::buffer::Buffer,
    store: &render_view::image::ImageStore,
) {
    if hits.images().is_empty() {
        return;
    }
    let overlays: Vec<ratatui::layout::Rect> = hits
        .regions()
        .iter()
        .filter(|(_, t)| *t == HitTarget::Overlay)
        .map(|(r, _)| *r)
        .collect();
    render_view::image::settle(hits.images_mut(), &overlays, buf, store);
}

/// Next config event, or never when hot reload is off or the watcher quit.
async fn next_control(
    rx: &mut Option<mpsc::Receiver<crate::watch::control::Request>>,
) -> Option<crate::watch::control::Request> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn next_config_event(rx: &mut Option<mpsc::Receiver<ConfigEvent>>) -> ConfigEvent {
    if let Some(r) = rx {
        if let Some(ev) = r.recv().await {
            return ev;
        }
        *rx = None;
    }
    std::future::pending().await
}

/// The next item of `stream` if one is ready now, without waiting:
/// `Some(item)` when ready, `None` when it would block.
///
/// Polls with the *calling task's* waker, never a no-op one (so not
/// `now_or_never`): a stream may keep only the waker of its first pending
/// poll until it fired (crossterm's `EventStream` did), so a no-op waker
/// there swallows the wake-up for the next key and the UI freezes until
/// some other event arrives.
async fn try_next<S: Stream + Unpin>(stream: &mut S) -> Option<Option<S::Item>> {
    std::future::poll_fn(|cx| match stream.poll_next_unpin(cx) {
        Poll::Ready(item) => Poll::Ready(Some(item)),
        Poll::Pending => Poll::Ready(None),
    })
    .await
}

/// Most queued pointer-motion events [`coalesce_motion`] skips in one go.
/// A motion flood can arrive as fast as it is drained (a fast trackpad
/// reports at tens of kHz); the cap hands the latest one on so the batch
/// counts it, draws, and lets ticks, engine notices and signals in.
const MAX_MOTION_COALESCE: usize = 1024;

/// E5: when `next` is pointer motion, replaces it with the last of the
/// run of motion already queued behind it (at most
/// [`MAX_MOTION_COALESCE`] skipped). The first non-motion event read past
/// the run goes into `held`, to be handled right after, so the order of
/// everything but motion is kept.
///
/// Playtest A2: a run of drags (same button, same modifiers) collapses
/// the same way. A drag is where the pointer is now, measured from the
/// press, so the last of a run leaves the selection or the pane divider
/// where every one of them applied in turn would; a press, a release or
/// a drag of another kind ends the run and is never skipped. Only a drag
/// past an editor's top or bottom edge counts per event (a row each);
/// held there it keeps scrolling on the tick.
async fn coalesce_motion<S>(
    mut next: Option<io::Result<Event>>,
    stream: &mut S,
    held: &mut Option<Option<io::Result<Event>>>,
) -> Option<io::Result<Event>>
where
    S: Stream<Item = io::Result<Event>> + Unpin,
{
    let run = |e: &Option<io::Result<Event>>| match e {
        Some(Ok(e)) => pointer_run(e),
        _ => None,
    };
    let Some(kind) = run(&next) else {
        return next;
    };
    if held.is_some() {
        return next;
    }
    for _ in 0..MAX_MOTION_COALESCE {
        match try_next(stream).await {
            Some(ready) if run(&ready) == Some(kind) => next = ready,
            Some(ready) => {
                *held = Some(ready);
                break;
            }
            None => break,
        }
    }
    next
}

/// Applies the input event `first` and everything already queued behind
/// it in `events` (up to [`MAX_BATCH`]); the caller then draws once.
#[allow(clippy::too_many_arguments)] // the loop's own state, by reference
async fn apply_queued<S, C>(
    state: &mut AppState,
    first: Option<io::Result<Event>>,
    mut events: Option<&mut S>,
    held: &mut Option<Option<io::Result<Event>>>,
    late: &mut LateReplies,
    hits: &mut HitMap,
    clicks: &mut ClickTracker<C>,
    draw: &mut dyn FnMut(&AppState) -> io::Result<HitMap>,
) -> anyhow::Result<()>
where
    S: Stream<Item = io::Result<Event>> + Unpin,
    C: Clock,
{
    let mut next = first;
    let mut batch = Batch::default();
    loop {
        // E5, playtest A2: only the last of a run of queued pointer
        // motion or drags matters; the first other event waits in `held`.
        if let Some(stream) = events.as_deref_mut() {
            next = coalesce_motion(next, stream, held).await;
        }
        match next {
            Some(Ok(event)) => {
                for event in without_late_replies(late, state, event) {
                    process_event(state, event, hits, clicks, draw)?;
                }
            }
            Some(Err(e)) => return Err(e).context("failed to read terminal input"),
            None => state.should_quit = true,
        }
        let full = batch.note(state.dirty && state.wheel_only_dirty);
        // Keys typed after Ctrl+E stay queued until it is done.
        if state.should_quit || full || state.external.is_some() {
            break;
        }
        if let Some(ready) = held.take() {
            next = ready;
            continue;
        }
        let Some(stream) = events.as_deref_mut() else {
            break;
        };
        match try_next(stream).await {
            Some(ready) => next = ready,
            None => break,
        }
    }
    Ok(())
}

/// The next terminal event: one held back while coalescing motion first,
/// else from the stream, or never while there is no input stream (the
/// startup probe still owns stdin).
async fn next_input(
    events: &mut Option<InputReader>,
    held: &mut Option<Option<io::Result<Event>>>,
) -> Option<Result<Event, io::Error>> {
    if let Some(event) = held.take() {
        return event;
    }
    match events {
        Some(e) => e.next().await,
        None => std::future::pending().await,
    }
}

/// The next probe event, or never once the probe is over.
async fn next_probe(
    rx: &mut Option<tokio::sync::mpsc::UnboundedReceiver<ProbeEvent>>,
) -> ProbeEvent {
    if let Some(r) = rx {
        if let Some(ev) = r.recv().await {
            return ev;
        }
        // The reader died without `Done`: treat as no answers.
        return ProbeEvent::Done(terminal::probe::ProbeResult::default());
    }
    std::future::pending().await
}

/// Handles keys typed while the probe owned stdin (`bytes` in the legacy
/// encoding), in order. Stops at a quit or an external editor launch: the
/// keys after it were meant for what comes next, which cannot have them.
fn replay_typed<C: Clock>(
    state: &mut AppState,
    bytes: &[u8],
    hits: &mut HitMap,
    clicks: &mut ClickTracker<C>,
    draw: &mut dyn FnMut(&AppState) -> io::Result<HitMap>,
) -> io::Result<()> {
    for event in terminal::probe::typed_events(bytes) {
        if state.should_quit || state.external.is_some() {
            tracing::debug!("keys typed during the terminal probe dropped");
            break;
        }
        process_event(state, event, hits, clicks, draw)?;
    }
    Ok(())
}

/// Runs a terminal input event through the late-reply filter; returns the
/// events to handle (none while a possible reply is held back) and
/// applies a late background colour.
fn without_late_replies(late: &mut LateReplies, state: &mut AppState, event: Event) -> Vec<Event> {
    let out = late.push(event, Instant::now());
    if let Some(rgb) = out.background {
        state.set_background(rgb);
    }
    out.events
}

/// What to ask the terminal at startup: nothing when `TERM` says it
/// cannot answer (unset or `dumb`); else kitty support, and the background
/// only when the theme depends on it.
fn probe_queries(state: &AppState) -> Queries {
    let term = state.theme_inputs.env.term.as_deref().unwrap_or("");
    // Only unix has a reader for the replies (`probe::spawn_reader`);
    // elsewhere they would be left for crossterm to misparse.
    let answers = cfg!(unix) && terminal::term_may_support_kitty(term);
    let env = render_view::graphics::GraphicsEnv::from_snapshot(&state.terminal.env);
    Queries {
        kitty: answers,
        background: answers && state.theme_inputs.needs_background(),
        // When the Render view may draw pixels. R3: also with a forced
        // pixel protocol, which still needs the cell size (Sixel is drawn
        // at it) and keeps `auto` from the palette informed; not when only
        // half blocks are wanted.
        graphics: answers
            && state.render.enabled
            && state.render.graphics
                != crate::config::render::GraphicsChoice::Fixed(
                    hexe_core::render::GraphicsProtocol::Halfblocks,
                ),
        // Audit D4: inside tmux the terminal around it is asked too,
        // through passthrough, and tmux for its `allow-passthrough`.
        tmux: env.tmux(),
        tmux_server: env.tmux_var,
    }
}

/// Sleeps until `deadline`, or forever if there is none.
async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d.into()).await,
        None => std::future::pending().await,
    }
}

/// Applies `first` and whatever else is already queued (up to
/// [`MAX_NOTICE_BATCH`]), so a burst of notices costs one frame.
pub fn apply_notices(
    state: &mut AppState,
    first: EngineNotice,
    rx: &mut mpsc::Receiver<EngineNotice>,
) {
    state.handle_notice(first);
    for _ in 1..MAX_NOTICE_BATCH {
        match rx.try_recv() {
            Ok(n) => state.handle_notice(n),
            Err(_) => break,
        }
    }
    // Q6: an answer may have made the tutorial step's check hold.
    state.tutorial_recheck();
}

/// Runs an external editor round trip on a blocking thread while the event
/// loop waits (paused, its input stream already dropped by the caller).
/// `Err` when the terminal cannot be taken back or a panic hit the round
/// trip; the terminal is in its normal state either way.
async fn run_external(guard: &mut TerminalGuard, launch: Launch) -> anyhow::Result<Outcome> {
    let mut tty = guard.handover();
    let outcome = tokio::task::spawn_blocking(move || external_editor::run(&launch, &mut tty))
        .await
        .context("the external editor task failed")?
        .context("failed to take the terminal back from the external editor")?;
    Ok(outcome)
}

/// Clears the screen and forgets the last frame, so the next draw repaints
/// everything. Not `Terminal::clear`: that queries the cursor position,
/// which stalls for 2 s and fails on a terminal that does not answer
/// (QA C4), and whose reply would race typed keys on one that does.
///
/// Also the first thing the app does to a terminal (CQ-9): a new
/// `Terminal` believes the screen is blank, so cells of an earlier screen
/// (the startup prompt, drawn by its own `Terminal`) that the first frame
/// leaves at the default style would never be sent, and stay. With colours
/// every cell carries the theme's background and is sent; without
/// (`NO_COLOR`, `[ui] color = "none"`) most are not.
fn force_full_redraw<B: ratatui::backend::Backend>(term: &mut Terminal<B>) -> Result<(), B::Error> {
    use ratatui::backend::ClearType;
    term.backend_mut().clear_region(ClearType::All)?;
    // After a draw the current buffer is blank; swapping blanks the
    // previous frame too, so the next diff sends every cell.
    term.swap_buffers();
    Ok(())
}

/// The screen was cleared: pictures are written again with the next frame.
fn reset_pictures(
    term: &mut Terminal<ClampedBackend<SgrWriter<Stdout>>>,
    state: &AppState,
) -> anyhow::Result<()> {
    let mut layer = state
        .image_layer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let writer = term.backend_mut();
    if layer.reset(writer).context("failed to clear pictures")? {
        io::Write::flush(writer).context("failed to clear pictures")?;
    }
    Ok(())
}

/// The event loop's channels besides terminal input.
struct Channels {
    /// Config reloads (`None` without hot reload).
    cfg: Option<mpsc::Receiver<ConfigEvent>>,
    /// Engine notices.
    notices: mpsc::Receiver<EngineNotice>,
    /// Native clipboard reports (E2).
    clipboard: mpsc::UnboundedReceiver<ClipboardEvent>,
    /// An agent's requests (`--fully-controlled`).
    control: Option<mpsc::Receiver<crate::watch::control::Request>>,
}

async fn event_loop(
    term: &mut Terminal<ClampedBackend<SgrWriter<Stdout>>>,
    guard: &mut TerminalGuard,
    signals: &mut Signals,
    state: &mut AppState,
    channels: Channels,
    engine: &mut EngineSlot,
) -> anyhow::Result<()> {
    let Channels {
        cfg: mut cfg_rx,
        notices: mut notice_rx,
        clipboard: mut clip_rx,
        control: mut control_rx,
    } = channels;
    // Answered once the frame that shows what the request did is drawn.
    let mut answers = Vec::new();
    let mut hits;
    let mut clicks = ClickTracker::new(SystemClock, hit::click_config(&state.mouse));
    // An event read past a run of pointer motion while coalescing it; it
    // is handled next, before anything else is read.
    let mut held: Option<Option<io::Result<Event>>> = None;

    // Hidden QA aids, read once:
    // - HEXE_TEST_PANIC=1 panics on the UI thread right after the first
    //   frame, to confirm the panic hook restores the terminal.
    // - HEXE_TEST_TASK_PANIC=1 panics inside a spawned tokio task after the
    //   first frame, to confirm the UI notices, quits and exits non-zero.
    let env_on = |name: &str| std::env::var_os(name).is_some_and(|v| v == "1");
    let test_panic = env_on("HEXE_TEST_PANIC");
    let test_task_panic = env_on("HEXE_TEST_TASK_PANIC");

    state.eyecandy_before_draw();
    hits = draw_frame(term, state)?;
    state.drawn(&hits);
    tracing::debug!(
        kitty = terminal::keyboard_enhanced(),
        "first frame drawn; entering the event loop"
    );
    // QA-361: the startup prompt's reader may have read keys it never handled
    // before it stopped; they wait in the shared carry-over. Replay them now,
    // before the probe captures anything typed once the app owns the terminal,
    // so keys keep the order they were typed in.
    for carried in terminal::reader::take_carry() {
        if state.should_quit || state.external.is_some() {
            break;
        }
        match carried {
            Ok(event) => process_event(state, event, &mut hits, &mut clicks, &mut |s| {
                draw_frame(term, s)
            })?,
            Err(e) => return Err(e).context("failed to read terminal input"),
        }
    }
    // First frame is up: now ask the terminal (kitty keyboard, background
    // colour, graphics). While the probe reads stdin it hands typed keys
    // over as `ProbeEvent::Typed`; crossterm reads input only after it.
    let queries = probe_queries(state);
    // Replies that miss the probe's cap, kept out of the input (A6).
    let mut late = LateReplies::default();
    let mut probe = guard
        .start_probe(queries)
        .context("failed to query the terminal")?;
    let mut events = match probe {
        Some(_) => None,
        None => {
            state.set_tty_pixels(terminal::tty_pixels(), crossterm::terminal::size().ok());
            state.set_graphics(None);
            Some(InputReader::spawn().context("failed to start reading terminal input")?)
        }
    };
    if test_panic {
        panic!("HEXE_TEST_PANIC=1: deliberate panic after first frame");
    }
    if test_task_panic {
        tokio::spawn(async {
            panic!("HEXE_TEST_TASK_PANIC=1: deliberate panic in a spawned task");
        });
    }

    loop {
        let deadline = state.next_deadline();
        tokio::select! {
            maybe = next_input(&mut events, &mut held) => {
                apply_queued(
                    state,
                    maybe,
                    events.as_mut(),
                    &mut held,
                    &mut late,
                    &mut hits,
                    &mut clicks,
                    &mut |s| draw_frame(term, s),
                )
                .await?;
            }
            Some(notice) = notice_rx.recv() => apply_notices(state, notice, &mut notice_rx),
            Some(event) = clip_rx.recv() => state.handle_clipboard(event),
            Some(request) = next_control(&mut control_rx) => {
                let answer = state.control_run(
                    &request.input,
                    &mut hits,
                    &mut clicks,
                    &mut |s| draw_frame(term, s),
                )?;
                answers.push((request.reply, answer));
            }
            ev = next_probe(&mut probe) => match ev {
                ProbeEvent::Background(rgb) => state.set_background(rgb),
                // Keys typed while the probe owns stdin, as they come.
                ProbeEvent::Typed(bytes) => replay_typed(
                    state,
                    &bytes,
                    &mut hits,
                    &mut clicks,
                    &mut |s| draw_frame(term, s),
                )?,
                ProbeEvent::Done(result) => {
                    probe = None;
                    state.set_tty_pixels(terminal::tty_pixels(), crossterm::terminal::size().ok());
                    state.set_graphics(queries.graphics.then_some(result.graphics));
                    if let Some(rgb) = result.background {
                        state.set_background(rgb);
                    }
                    guard
                        .enable_keyboard(result.kitty)
                        .context("failed to enable keyboard enhancements")?;
                    let shown = state.toast.is_some();
                    state.keyboard_negotiated(terminal::keyboard_enhanced(), shown);
                    // Unanswered: a reply may still come, through crossterm.
                    // So may the outer terminal's answer through tmux
                    // (audit D4) when it missed the probe's grace.
                    let outer_due = queries.graphics
                        && queries.tmux
                        && !result.graphics.kitty_passthrough
                        && result.graphics.tmux_passthrough != Some(false);
                    if (!result.answered && (queries.background || queries.graphics))
                        || outer_due
                    {
                        late.arm(Instant::now());
                    }
                    events = Some(
                        InputReader::spawn().context("failed to start reading terminal input")?,
                    );
                    // The rest of the keys typed while the probe owned stdin.
                    replay_typed(
                        state,
                        &result.typed,
                        &mut hits,
                        &mut clicks,
                        &mut |s| draw_frame(term, s),
                    )?;
                }
            },
            () = sleep_until(late.deadline()) => {
                // Held back as a possible late reply, but it was not one.
                for event in late.flush() {
                    if state.should_quit || state.external.is_some() {
                        break;
                    }
                    process_event(
                        state,
                        event,
                        &mut hits,
                        &mut clicks,
                        &mut |s| draw_frame(term, s),
                    )?;
                }
            }
            started = engine.started() => match started {
                Ok(Ok(e)) => {
                    state.attach_engine(e.handle());
                    *engine = EngineSlot::Running(Box::new(e));
                }
                Ok(Err(e)) => {
                    tracing::error!(error = %e, "engine failed to start");
                    state.toast("Engine failed to start · see log", ToastLevel::Error);
                    *engine = EngineSlot::Gone;
                }
                Err(e) => {
                    tracing::error!(error = %e, "engine start task failed");
                    state.toast("Engine failed to start · see log", ToastLevel::Error);
                    *engine = EngineSlot::Gone;
                }
            },
            event = next_config_event(&mut cfg_rx) => {
                if let Some(c) = state.handle_config_event(event) {
                    clicks.set_config(c);
                    guard
                        .set_motion(state.mouse.hover)
                        .context("failed to switch pointer-motion tracking")?;
                }
            }
            () = sleep_until(deadline) => state.tick(Instant::now()),
            // QA-941: the terminal answered the kitty keyboard query after the
            // probe gave up (a slow link). Push the enhancement flags now so
            // the `Ctrl+Shift+,`/`.` chords stop arriving as plain `<`/`>`.
            () = terminal::late_kitty_keyboard_reply() => {
                match guard.enable_keyboard_late() {
                    Ok(true) => {
                        let shown = state.toast.is_some();
                        state.keyboard_negotiated(terminal::keyboard_enhanced(), shown);
                    }
                    Ok(false) => {}
                    Err(e) => {
                        return Err(e).context("failed to enable keyboard enhancements");
                    }
                }
            }
            // Audit D2: the answers to the size queries sent after a resize.
            reports = terminal::size_reports() => {
                state.size_reported(&reports, crossterm::terminal::size().ok());
            }
            () = terminal::panic_signalled() => {}
            () = signals.recv() => state.should_quit = true,
        }
        // Audit D2: after a resize the cell is measured again. The tty's
        // own pixels are read now (one ioctl); the terminal is asked again
        // only when it answered at startup, and only once the probe is over
        // and the input reader (which takes the answers) is running.
        if probe.is_none() && events.is_some() && state.take_remeasure() {
            state.set_tty_pixels(terminal::tty_pixels(), crossterm::terminal::size().ok());
            if state.answers_size_queries() {
                let out = term.backend_mut();
                io::Write::write_all(out, terminal::SIZE_QUERIES)
                    .and_then(|()| io::Write::flush(out))
                    .context("failed to query the terminal")?;
                state.cell_pending = true;
            }
        }
        // J5: a reload Settings asked for may have changed `[mouse]`.
        if state.take_mouse_changed() {
            clicks.set_config(hit::click_config(&state.mouse));
            guard
                .set_motion(state.mouse.hover)
                .context("failed to switch pointer-motion tracking")?;
        }

        // A panic on another thread has already restored the terminal; stop
        // before drawing onto the normal screen.
        if terminal::panicked() {
            return Err(background_panic_flushed().await);
        }
        if state.should_quit {
            return Ok(());
        }
        // The editor gets the terminal only once the probe stopped reading
        // stdin (at most its cap), so the two never race for keystrokes.
        let launch = if probe.is_none() {
            state.take_external()
        } else {
            None
        };
        if let Some(launch) = launch {
            // Stop reading input first: the editor must get the keys. The
            // engine keeps running; its notices wait in their channel.
            drop(events.take());
            let outcome = run_external(guard, launch.clone()).await;
            if terminal::panicked() {
                return Err(background_panic_flushed().await);
            }
            let outcome = outcome?;
            events = Some(InputReader::spawn().context("failed to start reading terminal input")?);
            force_full_redraw(term).context("failed to redraw after the external editor")?;
            reset_pictures(term, state)?;
            signals.forget_interrupts();
            state.finish_external(&launch, outcome);
        }
        // Run 5, R5-2: the measured cell changed. Pixels the terminal laid
        // out for the old cell may cover cells outside any picture's rect
        // (the key-hint row); ratatui would never write those again.
        if state.take_clear_screen() {
            force_full_redraw(term).context("failed to redraw after a cell change")?;
            reset_pictures(term, state)?;
            state.dirty = true;
        }
        // CQ-9: `Redraw the screen` clears the terminal and sends every
        // cell (and every picture) again. Not while the probe waits for its
        // answers; the request keeps until it is done.
        if probe.is_none() && state.take_full_redraw() {
            force_full_redraw(term).context("failed to redraw the screen")?;
            reset_pictures(term, state)?;
            state.dirty = true;
        }
        if state.dirty {
            let began = Instant::now();
            hits = draw_settled(state, &mut |s| draw_frame(term, s))?;
            // A slow terminal gets no effects: input goes first.
            let now = state.now();
            state.eyecandy.drew(began.elapsed(), now);
        }
        for (reply, answer) in answers.drain(..) {
            // The client may have given up waiting.
            let _ = reply.try_send(answer);
        }
        // Between frames, never inside one: the terminal sets its
        // clipboard from the queued OSC 52 sequence. Not while the A6
        // terminal probe is waiting for its answers (a copy queued then,
        // e.g. from an engine-driven toast path, waits for the next turn),
        // so the probe's queries and replies are never interleaved with it.
        if probe.is_none() {
            write_osc52(term.backend_mut(), state).context("failed to write to the terminal")?;
        }
    }
}

/// Writes the clipboard's queued OSC 52 sequence, if any, to `out`.
pub fn write_osc52(out: &mut impl io::Write, state: &mut AppState) -> io::Result<()> {
    if let Some(seq) = state.clipboard.take_osc52() {
        out.write_all(&seq)?;
        out.flush()?;
    }
    Ok(())
}

/// The scroll bar's app-side handling (playtest A3): the drag capture and
/// what a bar's owner is told.
#[path = "app_scroll_bar.rs"]
pub(crate) mod scroll_bar;

/// Start notices about broken files (playtest #6: a config file that does
/// not load, a history database that was set aside).
#[path = "config/app_notice.rs"]
mod config_notice;

/// The Apprentice lens's app-side handling (AP3).
#[path = "apprentice/app_lens.rs"]
mod apprentice_lens;
/// The Apprentice window's app-side handling (AP2), a child of this module
/// so it reaches the app's private helpers.
#[path = "apprentice/app_window.rs"]
mod apprentice_window;
/// The plugin consent dialog's app-side handling (PC6): opening it for a
/// user's enable or review, its keys and buttons, and the engine's answer.
#[path = "tools/extensions/consent_app.rs"]
pub(crate) mod consent_app;
/// Vim mode of the message editors, app side.
#[path = "app_editor_mode.rs"]
mod editor_mode_app;
/// The tag and note dialogs' app-side handling (EG5b).
#[path = "app_entity_edit.rs"]
pub(crate) mod entity_edit_app;
/// The Transmuter's favourite operations, app side.
#[path = "shell/app_favourites.rs"]
mod favourites_app;
#[path = "shell/app_findings.rs"]
mod findings_app;
#[path = "glass/app.rs"]
pub(crate) mod glass_app;
/// `[proxy] intercept_update_content_length`, app side (user request
/// 2026-12-15).
#[path = "app_intercept_length.rs"]
pub(crate) mod intercept_length_app;
/// The Messages panel, app side.
#[path = "app_messages.rs"]
mod messages_app;
#[path = "tools/plugin_tab/commands.rs"]
pub(crate) mod plugin_commands;
/// Plugin tabs (TV3): the registry follows the engine's set of views.
#[path = "tools/plugin_tab/app.rs"]
pub(crate) mod plugin_tabs;
/// The "port in use" dialog's app-side handling (playtest C1).
#[path = "port_prompt_app.rs"]
pub(crate) mod port_prompt_app;
/// Quick Cast's "Ask Apprentice…" (QC4): the ask, its waiting state and
/// the Cast card opened in the configurator.
#[path = "tools/quick_cast_ask.rs"]
pub(crate) mod quick_cast_ask;
#[path = "shell/app_quick.rs"]
mod quick_menus;
#[path = "shell/app_rail.rs"]
mod rail_app;
/// The Recast layout choice, app side (playtest E3).
#[path = "shell/app_recast_layout.rs"]
mod recast_layout_app;
/// Match and replace (MR), app side: where each rule command runs.
#[path = "app_rules.rs"]
pub(crate) mod rules_app;
/// The scan params form's app-side handling (SC5).
#[path = "app_scan_params.rs"]
pub(crate) mod scan_params_app;
/// Manual scope enforcement (SCOPE-MAN): the quick scan's question, the
/// setting's state and its write.
#[path = "scope_gate_app.rs"]
pub(crate) mod scope_gate_app;
/// Tags of requests and of the Map, app side.
#[path = "app_tags.rs"]
pub(crate) mod tags_app;
/// The Traffic layout choice, app side (playtest E3).
#[path = "shell/app_traffic.rs"]
mod traffic_app;
/// The selection verbs' app-side handling (P0.1): the focused surface's
/// subject and running a verb on it.
#[path = "verbs/app.rs"]
pub(crate) mod verbs_app;
/// The waiting line and where the project was left, app side.
#[path = "shell/app_waiting.rs"]
mod waiting_app;

#[path = "save_file.rs"]
pub(crate) mod save_file;

/// Transmute with recipe… and the library list the recipe pickers read
/// (TX-T9).
#[path = "verbs/recipe_app.rs"]
pub(crate) mod recipe_app;

#[cfg(test)]
#[path = "verbs/recipe_tests.rs"]
mod recipe_flow_tests;

/// The Hooks menu's app-side handling (P0.3): the toggles, the reload
/// and a hook's flag.
#[path = "hooks/app.rs"]
pub(crate) mod hooks_app;

/// "Your terminal" app-side handling (Q9), a child of this module so it
/// reaches the app's private state.
#[path = "onboarding/terminal_app.rs"]
mod terminal_app;

/// "Your colours" app-side handling, a child of this module so it reaches
/// the app's private state.
#[path = "onboarding/colours_app.rs"]
mod colours_app;

/// "Your setup" app-side handling (FIRSTRUN), a child of this module so it
/// reaches the app's private state.
#[path = "setup_app.rs"]
mod setup_app;
#[cfg(test)]
pub(crate) use setup_app::{
    DEFAULTS_TOAST as SETUP_DEFAULTS_TOAST, KEPT_TOAST as SETUP_KEPT_TOAST,
    NEW_TOAST as SETUP_NEW_TOAST, SAVED_TOAST as SETUP_SAVED_TOAST,
};

/// The tutorial's app-side handling (Q6): the gate at the action choke
/// point, the probe, scripts, cards and panic containment.
#[path = "tutorial/app_tutorial.rs"]
pub(crate) mod tutorial_app;

/// The example project's app-side handling (Q7): entering and leaving it,
/// its engine notices, and what it refuses.
#[path = "tutorial/app_example.rs"]
pub(crate) mod example_app;

/// Q8's app-side handling: the first-start question, live tips,
/// first-visit tours, practice and chapter 7's preview layer.
#[path = "tutorial/app_live.rs"]
pub(crate) mod live_app;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hit::tests::FakeClock;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    };
    use ratatui::backend::TestBackend;
    use std::path::Path;

    /// QA-2102: the pivot menu's title names a request once with its `#`.
    #[test]
    fn pivot_title_names_a_request_with_one_hash() {
        let node = hexe_core::graph::NodeId::Request(hexe_core::history::HistoryId(18));
        assert_eq!(pivot_node_title(&node), "request #18");
    }

    /// QA J1: the Option-as-Meta note follows the host OS, not only
    /// `TERM_PROGRAM` (tmux overwrites it; kitty, Alacritty and Ghostty on
    /// macOS need the same setting).
    #[test]
    fn macos_note_detection() {
        assert!(macos_terminal(Some("Apple_Terminal"), false));
        assert!(macos_terminal(Some("iTerm.app"), false));
        assert!(macos_terminal(Some("tmux"), true));
        assert!(macos_terminal(None, true));
        assert!(!macos_terminal(Some("tmux"), false));
        assert!(!macos_terminal(Some("vscode"), false));
        assert!(!macos_terminal(Some("apple_terminal "), false));
        assert!(!macos_terminal(None, false));
    }

    /// Without the kitty protocol, an action whose only keys need it is
    /// named in a warning toast; the defaults never warn.
    #[test]
    fn kitty_only_bindings_warn_without_the_protocol() {
        let defaults = match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let mut state = AppState::new(defaults.clone());
        assert!(!state.keyboard_negotiated(false, false));
        assert!(state.toast.is_none());
        assert!(state.keyboard_known);

        let mut km = defaults;
        let file = match crate::keymap::KeymapFile::parse(
            "[global]\n\"settings.show\" = \"ctrl+shift+s\"\n",
        ) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = km.merge(&file) {
            panic!("{e}");
        }
        let mut state = AppState::new(km);
        // With the protocol: nothing to say.
        assert!(!state.keyboard_negotiated(true, false));
        assert!(state.toast.is_none());
        // Quiet: logged only.
        assert!(!state.keyboard_negotiated(false, true));
        assert!(state.toast.is_none());
        assert!(state.keyboard_negotiated(false, false));
        let text = state.toast.as_ref().map(|t| t.text.clone());
        assert_eq!(
            text.as_deref(),
            Some(
                "Ctrl+Shift+S (Go to Settings in Global) needs the kitty keyboard protocol · bind another key"
            )
        );
    }

    /// The real dispatch path (translate → apply, redraw-before-mouse)
    /// against a test terminal, with a fake click clock.
    struct Harness {
        state: AppState,
        term: Terminal<TestBackend>,
        hits: HitMap,
        clock: FakeClock,
        clicks: ClickTracker<FakeClock>,
        /// Redraws done by `process_event` (before mouse events).
        draws: usize,
    }

    impl Harness {
        fn new() -> Self {
            Self::sized(120, 40)
        }

        fn sized(w: u16, h: u16) -> Self {
            let state = match Keymap::defaults() {
                Ok(k) => AppState::new(k),
                Err(e) => panic!("{e}"),
            };
            let clock = FakeClock::new();
            let clicks = ClickTracker::new(clock.clone(), hit::click_config(&state.mouse));
            let term = match Terminal::new(TestBackend::new(w, h)) {
                Ok(t) => t,
                Err(e) => panic!("{e}"),
            };
            let mut h = Self {
                state,
                term,
                hits: HitMap::new(),
                clock,
                clicks,
                draws: 0,
            };
            // The second frame uses the layout feedback of the first (the
            // rows of Traffic's page), as the event loop would.
            for _ in 0..3 {
                h.draw();
                if !h.state.dirty {
                    break;
                }
            }
            h
        }

        fn draw(&mut self) {
            let mut hits = HitMap::new();
            let state = &self.state;
            if let Err(e) = self.term.draw(|f| hits = ui::render(state, f)) {
                panic!("{e}");
            }
            self.state.drawn(&hits);
            self.hits = hits;
        }

        fn event(&mut self, event: Event) {
            let term = &mut self.term;
            let draws = &mut self.draws;
            let mut draw = |s: &AppState| -> io::Result<HitMap> {
                *draws += 1;
                let mut hits = HitMap::new();
                match term.draw(|f| hits = ui::render(s, f)) {
                    Ok(_) => Ok(hits),
                    Err(never) => match never {},
                }
            };
            if let Err(e) = process_event(
                &mut self.state,
                event,
                &mut self.hits,
                &mut self.clicks,
                &mut draw,
            ) {
                panic!("{e}");
            }
            self.clock.advance(1000);
        }

        fn key(&mut self, code: KeyCode, mods: KeyModifiers) {
            self.event(Event::Key(KeyEvent::new_with_kind_and_state(
                code,
                mods,
                KeyEventKind::Press,
                KeyEventState::empty(),
            )));
        }

        fn plain(&mut self, code: KeyCode) {
            self.key(code, KeyModifiers::NONE);
        }

        fn ctrl(&mut self, c: char) {
            self.key(KeyCode::Char(c), KeyModifiers::CONTROL);
        }

        fn typed(&mut self, s: &str) {
            for c in s.chars() {
                self.plain(KeyCode::Char(c));
            }
        }

        fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) {
            self.event(Event::Mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        }

        fn press(&mut self, at: (u16, u16)) {
            self.mouse(MouseEventKind::Down(MouseButton::Left), at);
        }

        fn release(&mut self, at: (u16, u16)) {
            self.mouse(MouseEventKind::Up(MouseButton::Left), at);
        }

        /// `events` as one burst already queued when the loop wakes: the
        /// loop's own batch path ([`apply_queued`]), coalescing included.
        fn queued(&mut self, events: Vec<Event>) {
            let mut events = events.into_iter().map(Ok);
            let first = events.next();
            let mut stream = futures::stream::iter(events);
            let mut held = None;
            let mut late = LateReplies::default();
            let term = &mut self.term;
            let draws = &mut self.draws;
            let mut draw = |s: &AppState| -> io::Result<HitMap> {
                *draws += 1;
                let mut hits = HitMap::new();
                match term.draw(|f| hits = ui::render(s, f)) {
                    Ok(_) => Ok(hits),
                    Err(never) => match never {},
                }
            };
            let done = futures::executor::block_on(apply_queued(
                &mut self.state,
                first,
                Some(&mut stream),
                &mut held,
                &mut late,
                &mut self.hits,
                &mut self.clicks,
                &mut draw,
            ));
            if let Err(e) = done {
                panic!("{e}");
            }
            assert!(held.is_none(), "nothing left held");
            assert!(
                futures::executor::block_on(stream.next()).is_none(),
                "the burst was drained"
            );
        }

        /// A cell inside the first region whose target satisfies `want`.
        fn find(&self, want: impl Fn(&HitTarget) -> bool) -> (u16, u16) {
            let area = self.term.backend().buffer().area;
            for y in 0..area.height {
                for x in 0..area.width {
                    if self.hits.hit(x, y).is_some_and(&want) {
                        return (x, y);
                    }
                }
            }
            panic!("no such hit target on screen");
        }

        /// [`Harness::find`] but `None` instead of a panic when nothing matches.
        fn find_opt(&self, want: impl Fn(&HitTarget) -> bool) -> Option<(u16, u16)> {
            let area = self.term.backend().buffer().area;
            for y in 0..area.height {
                for x in 0..area.width {
                    if self.hits.hit(x, y).is_some_and(&want) {
                        return Some((x, y));
                    }
                }
            }
            None
        }

        fn pane(&self, pane: usize) -> (u16, u16) {
            let tool = self.state.active;
            // Aim at the pane's interior, away from the border.
            let first = self.find(|t| *t == HitTarget::Pane { tool, pane });
            (first.0 + 2, first.1 + 2)
        }

        /// Goes to tool `index` as the palette's Go to <Tool> or a user
        /// `tab.select.N` binding does (no default key since 2026-11-08).
        fn go(&mut self, index: TabId) {
            self.state.apply(Action::SelectTab(index));
            self.draw();
        }

        fn proxy_focus(&self) -> usize {
            self.state.tools[ToolId::Proxy.index()].panes().focus()
        }

        fn toast(&self) -> String {
            self.state
                .toast
                .as_ref()
                .map(|t| t.text.clone())
                .unwrap_or_default()
        }
    }

    #[test]
    fn starts_on_proxy_with_the_history_focused() {
        let h = Harness::new();
        assert_eq!(h.state.active, ToolId::Proxy.tab());
        assert_eq!(
            h.state.chain(),
            [Context::List, Context::History, Context::Proxy]
        );
    }

    /// Resizable split panes: a drag that begins on a Recast pane gutter
    /// resizes the split and never starts a text selection in the request
    /// editor (it is gated on the press target).
    #[test]
    fn gutter_drag_resizes_and_does_not_select_text() {
        let mut h = Harness::new();
        h.go(ToolId::Recast.tab());
        // The panes are drawn once Recast holds an item.
        h.state.apply(Action::RecastNewTab);
        h.typed("GET / HTTP/1.1");
        h.draw();
        let recast = ToolId::Recast.index();
        assert!(
            h.state.tools[recast].panes().ratio().is_none(),
            "no override before a resize"
        );
        let recast_tab = ToolId::Recast.tab();
        let gutter = h.find(|t| t.gutter().is_some_and(|(t, _)| t == recast_tab));
        // Drag the vertical divider left: the request pane shrinks.
        let to = (gutter.0.saturating_sub(15), gutter.1);
        h.press(gutter);
        h.mouse(MouseEventKind::Drag(MouseButton::Left), to);
        h.release(to);
        let tool = &h.state.tools[recast];
        let ratio = tool.panes().ratio().expect("resize set an override");
        assert_eq!(ratio.iter().map(|v| u32::from(*v)).sum::<u32>(), 100);
        assert!(ratio[0] < 50, "request pane shrank: {ratio:?}");
        let fe = tool.focused_editor().expect("request editor");
        assert!(
            fe.editor.selection().is_none(),
            "a gutter drag must not select editor text"
        );
    }

    /// Resizable split panes: every wired tool exposes at least one gutter,
    /// a drag on it changes the tool's split and does not panic, and the
    /// keyboard grow key resizes without panic. Covers the six bespoke-layout
    /// tools (Proxy history, Logger, Scanner, Findings, Canary, Scry) and
    /// the flat ones (Recast, Extensions).
    #[test]
    fn every_wired_tool_resizes_by_drag_and_key() {
        for id in [
            ToolId::Proxy,
            ToolId::Logger,
            ToolId::Scanner,
            ToolId::Findings,
            ToolId::Oast,
            ToolId::Scry,
            ToolId::Recast,
            ToolId::Extensions,
        ] {
            let mut h = Harness::sized(140, 44);
            // A Bench tool draws its panes once it holds an item (empty, it
            // shows the shared empty state, which has no split).
            if id == ToolId::Scanner {
                h.state.tools[id.index()] = Box::new(crate::tools::scanner::tests::populated());
            }
            // Lens: Traffic's exchange column (and its `│`) shows beside a
            // selected row.
            if id == ToolId::Proxy {
                h.state.tools[id.index()] =
                    Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
            }
            if id == ToolId::Logger {
                h.state.tools[id.index()] = Box::new(crate::tools::logger::tests::one_selected());
            }
            if id == ToolId::Oast {
                crate::tools::signals::tests::fill(h.state.tools[id.index()].as_mut());
            }
            // Findings' divider is Detail over Viewer, an open finding's.
            if id == ToolId::Findings {
                h.state.tools[id.index()] =
                    Box::new(crate::tools::findings::tests::evidence_open(false));
            }
            h.go(id.tab());
            if id == ToolId::Recast {
                h.state.apply(Action::RecastNewTab);
            }
            h.draw();
            // QA-2741: Traffic's splitter is the list's `│` (boundary 0).
            let Some(gutter) = h.find_opt(|t| match t {
                HitTarget::PaneGutter { tool, boundary } => {
                    *tool == id.tab()
                        && (!matches!(id, ToolId::Proxy | ToolId::Logger) || *boundary == 0)
                }
                _ => false,
            }) else {
                panic!("{} has no resize gutter", id.title());
            };
            let before = h.state.tools[id.index()].resizable().split_ratio();
            // Drag the divider a few cells along its axis.
            let to = (
                gutter.0.saturating_sub(8).max(1),
                gutter.1.saturating_sub(6).max(2),
            );
            h.press(gutter);
            h.mouse(MouseEventKind::Drag(MouseButton::Left), to);
            h.release(to);
            let after = h.state.tools[id.index()].resizable().split_ratio();
            assert_ne!(before, after, "{} drag changed the split", id.title());
            // Keyboard grow does not panic and keeps the split valid.
            h.key(KeyCode::F(11), KeyModifiers::SHIFT);
            let ratio = h.state.tools[id.index()].resizable().split_ratio();
            assert!(
                ratio.iter().all(|p| *p <= 100),
                "{} ratio stayed valid: {ratio:?}",
                id.title()
            );
        }
    }

    /// Resizable split panes under the lens (QA-2742, a follow-up: the
    /// Traffic preview has no request/response gutter to drag yet). What
    /// it offers today: the resize keys move the list/exchange split, in
    /// both directions, and leave the request/response split alone; the
    /// list's `│` gutter is there to drag (QA-2741).
    #[test]
    fn proxy_history_request_response_divider_resizes() {
        let mut h = Harness::sized(140, 44);
        let proxy = ToolId::Proxy.index();
        h.state.tools[proxy] = Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
        // Without its page (which puts the pair under the list at 140).
        h.draw();
        h.state
            .apply(Action::History(crate::action::HistoryAction::Places));
        h.draw();
        h.draw();
        h.find(|t| matches!(t, HitTarget::PaneGutter { boundary: 0, .. }));
        let before = h.state.tools[proxy].resizable().split_ratio();
        // The list has the focus: grow makes it wider.
        h.key(KeyCode::F(11), KeyModifiers::SHIFT);
        h.draw();
        let grown = h.state.tools[proxy].resizable().split_ratio();
        assert_eq!(before[1], grown[1], "request/response split unchanged");
        assert_ne!(
            before[2], grown[2],
            "the list grew: {before:?} -> {grown:?}"
        );
        h.key(KeyCode::F(11), KeyModifiers::CONTROL);
        h.draw();
        let shrunk = h.state.tools[proxy].resizable().split_ratio();
        assert!(shrunk[2] < grown[2], "and shrinks: {grown:?} -> {shrunk:?}");
        // A key resize never selects text in a message viewer.
        if let Some(fe) = h.state.tools[proxy].focused_editor() {
            assert!(fe.editor.selection().is_none());
        }
    }

    /// Resizable split panes: the resize keys grow/shrink the focused pane
    /// and the toggle key swaps the split orientation, in any pane tool.
    #[test]
    fn resize_keys_grow_shrink_and_toggle() {
        let mut h = Harness::new();
        h.go(ToolId::Recast.tab());
        h.state.apply(Action::RecastNewTab);
        h.typed("x");
        h.draw();
        let recast = ToolId::Recast.index();
        // Focus is the request pane (0); grow it (Shift+F11).
        h.key(KeyCode::F(11), KeyModifiers::SHIFT);
        let grown = h.state.tools[recast].panes().current_ratio();
        assert!(grown[0] > 50, "Shift+F11 grew the focused pane: {grown:?}");
        h.key(KeyCode::F(11), KeyModifiers::CONTROL);
        let shrunk = h.state.tools[recast].panes().current_ratio();
        assert!(shrunk[0] < grown[0], "Ctrl+F11 shrank it back: {shrunk:?}");
        // Toggle the orientation (Ctrl+Shift+F11).
        assert_eq!(h.state.tools[recast].panes().orientation(), None);
        h.key(KeyCode::F(11), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        assert_eq!(
            h.state.tools[recast].panes().orientation(),
            Some(crate::tools::Orientation::Rows)
        );
    }

    #[test]
    fn tab_and_shift_tab_cycle_panes_and_the_chain_follows() {
        let mut h = Harness::new();
        h.plain(KeyCode::Tab);
        assert_eq!(h.proxy_focus(), 1);
        assert_eq!(h.state.chain(), [Context::Editor, Context::Proxy]);
        // Proxy bindings work from both panes; list bindings only in the list.
        h.ctrl('t');
        assert!(h.state.proxy.intercept);
        h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(h.proxy_focus(), 0);
        h.ctrl('t');
        assert!(!h.state.proxy.intercept);
        // Traffic's page stands before the list (`proxy-history.md` §19).
        h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(h.proxy_focus(), 0, "the page has the keys");
        h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(h.proxy_focus(), 2, "wraps");
    }

    #[test]
    fn switching_tools_restores_each_tools_focus() {
        let mut h = Harness::new();
        h.plain(KeyCode::Tab);
        h.go(TabId(2));
        assert_eq!(h.state.active, ToolId::Recast.tab());
        assert_eq!(h.state.chain(), [Context::Editor, Context::Recast]);
        h.go(TabId(1));
        assert_eq!(h.state.active, ToolId::Proxy.tab());
        assert_eq!(h.proxy_focus(), 1);
    }

    #[test]
    fn tool_selection_by_key_wraps_and_ignores_missing_slots() {
        let mut h = Harness::new();
        h.go(TabId(1));
        assert_eq!(h.state.active, TabId(1));
        h.key(KeyCode::Char(','), KeyModifiers::ALT);
        assert_eq!(
            h.state.active.slot(),
            ToolId::Replay.index(),
            "wraps backwards"
        );
        h.key(KeyCode::Char('.'), KeyModifiers::ALT);
        assert_eq!(h.state.active, TabId(1), "wraps forwards");
        h.key(KeyCode::PageDown, KeyModifiers::CONTROL);
        assert_eq!(h.state.active, TabId(2));
        // Slot 0 was the Dashboard's: nothing is there.
        h.state.apply(Action::SelectTab(TabId(0)));
        assert_eq!(h.state.active, TabId(2));
        h.go(TabId(8));
        assert_eq!(h.state.active, ToolId::Logger.tab());
        h.state.apply(Action::SelectTab(TabId(99)));
        assert_eq!(h.state.active, ToolId::Logger.tab());
        // Alt+1..9 have no default binding: nothing switches.
        h.key(KeyCode::Char('1'), KeyModifiers::ALT);
        assert_eq!(h.state.active, ToolId::Logger.tab());
        // alt+shift+r goes to Recast.
        h.key(KeyCode::Char('R'), KeyModifiers::ALT | KeyModifiers::SHIFT);
        assert_eq!(h.state.active, ToolId::Recast.tab());
    }

    #[test]
    fn next_tool_visits_every_tool_and_recast_actions_say_where_they_work() {
        // R6 (PT042-A): the tab keys of a view stay in it; Ctrl+PgDn is
        // the key that cycles the tools from anywhere.
        let mut h = Harness::new();
        h.go(TabId(2));
        let mut seen = vec![h.state.active];
        for _ in 0..ToolId::ALL.len() {
            h.key(KeyCode::PageDown, KeyModifiers::CONTROL);
            seen.push(h.state.active);
        }
        assert_eq!(seen.first(), seen.last());
        let mut unique = seen.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ToolId::ALL.len(), "{seen:?}");
        // Outside Recast the Recast actions (palette) say where they work.
        h.go(TabId(1));
        h.state.apply(Action::RecastTabNext);
        assert_eq!(h.toast(), "Works in Recast · Alt+Shift+R goes there");
    }

    // Migrated to the A8 testkit driver (same input path as `Harness`).

    #[test]
    fn click_focuses_the_pane_and_acts_in_the_same_click() {
        let mut h = Harness::new();
        let msg = h.pane(1);
        h.press(msg);
        assert_eq!(h.proxy_focus(), 1);
        assert_eq!(h.state.chain(), [Context::Editor, Context::Proxy]);
    }

    #[test]
    fn wheel_scrolls_the_hovered_pane_without_moving_focus() {
        let mut h = Harness::new();
        // Placeholder panes scroll their copy (Proxy's panes are real).
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        let msg = h.pane(1);
        h.mouse(MouseEventKind::ScrollDown, msg);
        let proxy = &h.state.tools[SCROLLS.index()];
        let lines = proxy.panes().specs()[1].empty.len() as u16 - 1;
        assert_eq!(
            proxy.panes().scroll(1),
            h.state.mouse.scroll_lines.min(lines)
        );
        assert_eq!(proxy.panes().scroll(0), 0);
        assert_eq!(
            h.state.tools[SCROLLS.index()].panes().focus(),
            0,
            "focus stays on the history"
        );
        h.mouse(MouseEventKind::ScrollUp, msg);
        assert_eq!(h.state.tools[SCROLLS.index()].panes().scroll(1), 0);
        // Keyboard scroll goes to the focused pane.
        h.plain(KeyCode::Char('j'));
        assert_eq!(h.state.tools[SCROLLS.index()].panes().scroll(0), 1);
    }

    #[test]
    fn wheel_uses_the_configured_step() {
        let mut h = Harness::new();
        // Placeholder panes scroll their copy (Proxy's panes are real).
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        h.state.mouse.scroll_lines = 1;
        let msg = h.pane(1);
        h.mouse(MouseEventKind::ScrollDown, msg);
        assert_eq!(h.state.tools[SCROLLS.index()].panes().scroll(1), 1);
    }

    /// QoL: the wheel scrolls the pane under it and leaves the tool alone.
    #[test]
    fn wheel_over_a_pane_scrolls_it_and_keeps_the_tool() {
        let mut h = Harness::new();
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        let msg = h.pane(1);
        h.mouse(MouseEventKind::ScrollDown, msg);
        assert_eq!(h.state.active, SCROLLS.tab());
        assert!(h.state.tools[SCROLLS.index()].panes().scroll(1) > 0);
    }

    #[test]
    fn right_click_focuses_then_opens_the_menu() {
        let mut h = Harness::new();
        let msg = h.pane(1);
        h.mouse(MouseEventKind::Down(MouseButton::Right), msg);
        assert_eq!(h.proxy_focus(), 1);
        let Some(Overlay::Menu(m)) = &h.state.overlay else {
            panic!("no menu: {:?}", h.state.overlay);
        };
        assert_eq!(
            m.anchor,
            Some(ratatui::layout::Position::new(msg.0, msg.1)),
            "anchored at the pointer"
        );
        assert_eq!(h.state.chain(), [Context::Menu]);
        // Esc closes; the keyboard equivalent opens it again.
        h.key(KeyCode::Esc, KeyModifiers::NONE);
        assert!(h.state.overlay.is_none());
        h.key(KeyCode::Char('m'), KeyModifiers::ALT);
        assert!(matches!(h.state.overlay, Some(Overlay::Menu(_))));
        // Alt+M again closes it.
        h.key(KeyCode::Char('m'), KeyModifiers::ALT);
        assert!(h.state.overlay.is_none());
    }

    #[test]
    fn panes_without_a_menu_say_where_the_actions_are() {
        let mut h = Harness::new();
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        let pane = h.pane(0);
        h.mouse(MouseEventKind::Down(MouseButton::Right), pane);
        assert!(h.state.overlay.is_none());
        assert!(h.toast().starts_with("No menu here"), "{}", h.toast());
    }

    #[test]
    fn ctrl_c_with_nothing_selected_names_the_quit_key() {
        let mut h = Harness::new();
        h.ctrl('c');
        assert_eq!(h.toast(), "Nothing selected · Ctrl+Q quits");
        assert!(!h.state.should_quit);
        assert!(h.state.overlay.is_none());
    }

    #[test]
    fn send_to_recast_with_nothing_selected_points_at_go_to_recast() {
        let mut h = Harness::new();
        h.ctrl('r');
        assert_eq!(h.toast(), "Nothing to send · Alt+Shift+R goes to Recast");
        assert_eq!(h.state.active, ToolId::Proxy.tab(), "never switches");
        h.state.enhanced_keyboard = true;
        h.ctrl('r');
        assert_eq!(h.toast(), "Nothing to send · Ctrl+Shift+R goes to Recast");
    }

    #[test]
    fn unbuilt_actions_say_so() {
        let mut h = Harness::new();
        h.ctrl('e');
        assert_eq!(h.toast(), "No message editor focused");
        h.state.toast = None;
        // Unbound keys and navigation with nothing to act on stay silent.
        h.plain(KeyCode::Char('x'));
        h.plain(KeyCode::Enter);
        h.plain(KeyCode::Esc);
        assert!(h.state.toast.is_none());
    }

    fn focused_bytes(h: &Harness) -> Vec<u8> {
        h.state
            .active_tool()
            .and_then(|t| t.focused_editor())
            .map(|f| f.editor.message().as_bytes().to_vec())
            .unwrap_or_default()
    }

    #[test]
    fn ctrl_e_plans_the_round_trip_and_applies_it_as_one_undo_step() {
        let mut h = Harness::new();
        h.go(TabId(2));
        h.state.apply(Action::Paste(
            "GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".into(),
        ));
        let original = focused_bytes(&h);
        assert!(original.starts_with(b"GET / HTTP/1.1\r\n"), "{original:?}");
        // Default config: the built-in editor, even with $EDITOR set.
        h.state.env_editor = Some("vi".into());
        h.ctrl('e');
        assert_eq!(h.toast(), "No external editor configured · see CONFIG.md");
        assert!(h.state.external.is_none());

        h.state.editors = match toml::from_str(r#"recast = "$EDITOR""#) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        h.ctrl('e');
        let Some(launch) = h.state.take_external() else {
            panic!("no launch planned; toast {:?}", h.toast());
        };
        assert_eq!(launch.tool, ToolId::Recast.tab());
        assert_eq!(launch.stem, "recast-request");
        assert_eq!(launch.original, original);
        let templates: Vec<_> = launch.commands.iter().map(|c| &c.template).collect();
        assert_eq!(templates, ["vi {file}"]);

        let edited = b"GET / HTTP/1.1\r\nX: 1\r\nHost: a.test\r\n\r\n".to_vec();
        let changed = |bytes: &[u8]| Outcome::Changed {
            bytes: bytes.to_vec(),
            editor: "vi".into(),
            notes: vec![],
            skipped: vec![],
        };
        h.state.finish_external(&launch, changed(&edited));
        assert_eq!(h.toast(), "Applied edit from vi");
        assert_eq!(focused_bytes(&h), edited);
        h.ctrl('z');
        assert_eq!(focused_bytes(&h), original, "one undo step back");
        h.ctrl('y');
        assert_eq!(focused_bytes(&h), edited);

        // The launch's bytes no longer match: nothing is applied.
        h.state
            .finish_external(&launch, changed(b"GET /other HTTP/1.1\r\n\r\n"));
        assert_eq!(h.toast(), "Message changed meanwhile · edit discarded");
        assert_eq!(focused_bytes(&h), edited);

        // Other outcomes only report.
        let mut fresh = launch.clone();
        fresh.original = edited.clone();
        h.state.finish_external(
            &fresh,
            Outcome::Discarded {
                message: "vi exited with 1 · changes discarded".into(),
            },
        );
        assert_eq!(h.toast(), "vi exited with 1 · changes discarded");
        assert_eq!(focused_bytes(&h), edited);

        // The read-only response viewer refuses through its host.
        h.plain(KeyCode::Tab);
        h.state.toast = None;
        h.ctrl('e');
        assert_eq!(h.toast(), "Read-only message");
        assert!(h.state.external.is_none());
    }

    /// Shell spec section 5: built-in toasts fit in 48 cells, so they are
    /// never cut at 80 columns, even with kitty's longer labels. One test per
    /// tool and keyboard: every action needs a fresh app, and in one test
    /// they took longer than all other tests of the suite together.
    mod built_in_toasts_fit_in_48_cells {
        use super::*;

        fn check(tool: ToolId, kitty: bool) {
            for action in Action::all() {
                let mut h = Harness::new();
                h.state.enhanced_keyboard = kitty;
                h.state.apply(Action::SelectTab(tool.tab()));
                h.state.toast = None;
                h.state.apply(action.clone());
                let t = h.toast();
                assert!(
                    ui::width(&t) <= 48,
                    "{action:?} in {tool:?}: {t:?} is {} cells",
                    ui::width(&t)
                );
            }
        }

        #[test]
        fn in_traffic() {
            check(ToolId::Proxy, false);
        }

        #[test]
        fn in_traffic_with_kitty_labels() {
            check(ToolId::Proxy, true);
        }

        #[test]
        fn in_recast() {
            check(ToolId::Recast, false);
        }

        #[test]
        fn in_recast_with_kitty_labels() {
            check(ToolId::Recast, true);
        }

        #[test]
        fn in_the_logger() {
            check(ToolId::Logger, false);
        }

        #[test]
        fn in_the_logger_with_kitty_labels() {
            check(ToolId::Logger, true);
        }
    }

    #[test]
    fn ctrl_q_asks_and_enter_quits() {
        let mut app = crate::testkit::App::new();
        app.keys("ctrl+q");
        assert!(!app.state.should_quit);
        assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
        assert!(app.chain().is_empty());
        app.keys("enter");
        assert!(app.state.should_quit);
    }

    #[test]
    fn quit_dialog_cancel_paths() {
        for cancel in [KeyCode::Esc, KeyCode::Char('n')] {
            let mut h = Harness::new();
            h.ctrl('q');
            h.plain(cancel);
            assert!(h.state.overlay.is_none(), "{cancel:?}");
            assert!(!h.state.should_quit);
        }
        // Tab to Cancel, then Enter cancels.
        let mut h = Harness::new();
        h.ctrl('q');
        h.plain(KeyCode::Tab);
        h.plain(KeyCode::Enter);
        assert!(h.state.overlay.is_none());
        assert!(!h.state.should_quit);
        assert_eq!(h.proxy_focus(), 0, "tab stayed in the dialog");
    }

    #[test]
    fn quit_dialog_y_and_second_ctrl_q_quit() {
        for (script, quits) in [
            ("ctrl+q y", true),
            ("ctrl+q shift+y", true),
            ("ctrl+q shift+n", false),
            ("ctrl+q ctrl+q", true),
        ] {
            let mut app = crate::testkit::App::new();
            app.keys(script);
            assert_eq!(app.state.should_quit, quits, "{script}");
            if !quits {
                assert!(app.state.overlay.is_none(), "{script} closes the dialog");
            }
        }
    }

    #[test]
    fn quit_dialog_names_the_listener_and_live_keys() {
        let mut h = Harness::new();
        h.ctrl('q');
        let Some(Overlay::Dialog(d)) = &h.state.overlay else {
            panic!("no dialog");
        };
        assert_eq!(d.message, ["The proxy on 127.0.0.1:8080 will stop"]);
        assert_eq!(d.keys, "Enter or Ctrl+Q quits · Esc stays");
        assert!(!d.destructive, "nothing is held");
        // Unbound quit: the key line does not invent a chord.
        let config = match config_from("", "[global]\n\"app.quit\" = []\n") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let _ = h.state.apply_config(&config);
        assert_eq!(h.state.quit_dialog().keys, "Enter quits · Esc stays");
    }

    #[test]
    fn dialog_traps_global_bindings() {
        let mut h = Harness::new();
        h.ctrl('q');
        h.key(KeyCode::Char('.'), KeyModifiers::ALT);
        h.ctrl('p');
        h.plain(KeyCode::Char('?'));
        assert_eq!(h.state.active, ToolId::Proxy.tab());
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
    }

    #[test]
    fn dialog_buttons_fire_on_release_only() {
        let mut h = Harness::new();
        h.ctrl('q');
        h.draw();
        let quit = h.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Confirm)));
        let cancel = h.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Cancel)));
        // Press then drag off: nothing.
        h.press(quit);
        assert!(!h.state.should_quit);
        h.mouse(MouseEventKind::Drag(MouseButton::Left), (0, 0));
        h.release((0, 0));
        assert!(!h.state.should_quit);
        assert!(h.state.overlay.is_some());
        // Cancel button: release closes.
        h.press(cancel);
        assert!(h.state.overlay.is_some(), "press alone does nothing");
        h.release(cancel);
        assert!(h.state.overlay.is_none());
        // Quit button: press arms, release inside quits.
        h.ctrl('q');
        h.press(quit);
        assert!(!h.state.should_quit);
        h.release(quit);
        assert!(h.state.should_quit);
    }

    #[test]
    fn clicks_outside_the_dialog_hit_the_backdrop() {
        let mut h = Harness::new();
        // The status line's `^P palette` hint, under the dialog's backdrop.
        let tab = h.find(|t| *t == HitTarget::Button(Box::new(Action::CommandPalette)));
        h.ctrl('q');
        h.press(tab);
        h.release(tab);
        assert_eq!(h.state.active, ToolId::Proxy.tab());
        assert!(h.state.overlay.is_some());
    }

    #[test]
    fn palette_filters_ranks_and_executes() {
        let mut h = Harness::new();
        h.ctrl('p');
        assert!(matches!(h.state.overlay, Some(Overlay::Palette(_))));
        assert_eq!(h.state.chain(), [Context::Palette]);
        // Typing keys are text in the palette, even `?` and `j`.
        h.typed("go to rec");
        let Some(Overlay::Palette(p)) = &h.state.overlay else {
            panic!("palette closed");
        };
        assert_eq!(p.query, "go to rec");
        // The tab switch and `recast.switch_to`, both `Go to Recast`, are one row (R13).
        let top = p.entries().into_iter().next();
        assert_eq!(
            top.as_ref().map(|e| (&e.action, &e.also)),
            Some((
                &Action::SelectTab(ToolId::Recast.tab()),
                &Some(Action::SwitchToRecast)
            )),
            "{top:?}"
        );
        h.plain(KeyCode::Enter);
        assert!(h.state.overlay.is_none());
        assert_eq!(h.state.active, ToolId::Recast.tab());
    }

    #[test]
    fn palette_traps_tab_and_restores_focus_on_close() {
        let mut h = Harness::new();
        h.key(
            KeyCode::Char('P'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(matches!(h.state.overlay, Some(Overlay::Palette(_))));
        h.plain(KeyCode::Tab);
        h.plain(KeyCode::Tab);
        assert_eq!(h.proxy_focus(), 0, "tab moved the palette selection only");
        let Some(Overlay::Palette(p)) = &h.state.overlay else {
            panic!("palette closed");
        };
        assert_eq!(p.selected, 2);
        h.plain(KeyCode::Esc);
        assert!(h.state.overlay.is_none());
        assert_eq!(
            h.state.chain(),
            [Context::List, Context::History, Context::Proxy]
        );
        // ctrl+p toggles.
        h.ctrl('p');
        h.ctrl('p');
        assert!(h.state.overlay.is_none());
    }

    #[test]
    fn palette_quit_opens_the_dialog() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.typed("quit");
        h.plain(KeyCode::Enter);
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
        assert!(!h.state.should_quit);
    }

    #[test]
    fn palette_rows_click_and_scroll_but_never_hover() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.draw();
        let sel = |h: &Harness| match &h.state.overlay {
            Some(Overlay::Palette(p)) => p.selected,
            _ => usize::MAX,
        };
        let entry = |h: &Harness, i: usize| match &h.state.overlay {
            Some(Overlay::Palette(p)) => p.entries()[i].action.clone(),
            _ => panic!("palette closed"),
        };
        // Pointer motion never selects (R1: no hover-select); it only
        // lights the row up (E5).
        let row3 = h.find(|t| *t == HitTarget::PaletteRow(3));
        h.mouse(MouseEventKind::Moved, row3);
        assert_eq!(sel(&h), 0);
        assert!(h.state.dirty, "the hover highlight moved");
        h.draw();
        h.mouse(MouseEventKind::Moved, (row3.0 + 1, row3.1));
        assert!(!h.state.dirty, "same row: nothing to redraw");
        // Wheel moves the selection by the configured step.
        h.mouse(MouseEventKind::ScrollDown, row3);
        assert_eq!(sel(&h), 3);
        // Press on a row leaves the selection (UX-01-11: the list never
        // scrolls under the pointer); release on it runs it.
        let row1 = h.find(|t| *t == HitTarget::PaletteRow(1));
        let want = entry(&h, 1);
        h.press(row1);
        assert_eq!(sel(&h), 3);
        // Opened over Traffic: its node rows come first (ST5: grouped by
        // node), row 1 is the list's Peek.
        assert_eq!(want, Action::View(crate::action::ViewCmd::Peek));
        h.release(row1);
        assert!(h.state.overlay.is_none());
    }

    /// UX-01-11 regression: with the list scrolled (the selection near the
    /// bottom), one click on a row higher up runs that row; the press used
    /// to select it, which scrolled the list so the release missed.
    #[test]
    fn one_click_runs_a_row_of_a_scrolled_palette() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.draw();
        for _ in 0..60 {
            h.plain(KeyCode::Down);
        }
        h.draw();
        let row = h.find(|t| matches!(t, HitTarget::PaletteRow(_)));
        let i = match h.hits.hit(row.0, row.1) {
            Some(HitTarget::PaletteRow(i)) => *i,
            other => panic!("{other:?}"),
        };
        let want = match &h.state.overlay {
            Some(Overlay::Palette(p)) => p.entries()[i].action.clone(),
            _ => panic!("palette closed"),
        };
        assert!(i > 0, "the list is scrolled");
        h.press(row);
        h.draw();
        assert_eq!(
            h.hits.hit(row.0, row.1),
            Some(&HitTarget::PaletteRow(i)),
            "the row stayed under the pointer"
        );
        h.release(row);
        assert!(
            !matches!(h.state.overlay, Some(Overlay::Palette(_))),
            "{want:?} ran on the first click"
        );
    }

    /// QA A4 review: the release runs the row that was pressed, even if the
    /// wheel moved the selection while the button was held.
    #[test]
    fn palette_release_runs_the_pressed_row_after_a_wheel() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.typed("go to");
        h.draw();
        let row0 = h.find(|t| *t == HitTarget::PaletteRow(0));
        let want = match &h.state.overlay {
            Some(Overlay::Palette(p)) => p.entries()[0].action.clone(),
            _ => panic!("palette closed"),
        };
        let Action::SelectTab(tool) = want else {
            panic!("expected a tool switch first, got {want:?}");
        };
        h.press(row0);
        h.mouse(MouseEventKind::ScrollDown, row0);
        h.release(row0);
        assert!(h.state.overlay.is_none());
        assert_eq!(h.state.active, tool);
    }

    /// QA-MENU-3: typing while the button is down makes the pressed row
    /// another entry; letting go runs nothing.
    #[test]
    fn palette_release_runs_nothing_after_a_typed_letter() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.draw();
        let row0 = h.find(|t| *t == HitTarget::PaletteRow(0));
        let first = |h: &Harness| match &h.state.overlay {
            Some(Overlay::Palette(p)) => p.entries()[0].action.clone(),
            other => panic!("the palette closed: {other:?}"),
        };
        let (was, tab) = (first(&h), h.state.active);
        h.press(row0);
        h.typed("go to");
        h.draw();
        assert_ne!(first(&h), was, "another entry took the row");
        h.release(row0);
        first(&h);
        assert_eq!(h.state.active, tab);
    }

    #[test]
    fn palette_click_outside_closes_it() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.press((0, 39));
        assert!(h.state.overlay.is_none());
        assert_eq!(h.state.active, ToolId::Proxy.tab());
    }

    fn moved(h: &mut Harness, at: (u16, u16)) {
        h.mouse(MouseEventKind::Moved, at);
    }

    fn hovered(h: &Harness) -> Option<HitTarget> {
        h.state
            .pointer
            .as_ref()
            .and_then(|p| p.region.as_ref())
            .map(|r| r.target.clone())
    }

    /// E5: moving onto a control lights it, moving off clears it, and
    /// neither runs, focuses nor selects anything.
    #[test]
    fn hover_follows_the_pointer_over_controls_only() {
        let mut h = Harness::new();
        // A control: the status line's `^P palette` hint.
        let hint = HitTarget::Button(Box::new(Action::CommandPalette));
        let at = h.find(|t| *t == hint);
        moved(&mut h, at);
        assert_eq!(hovered(&h), Some(hint));
        assert!(h.state.dirty);
        assert_eq!(h.state.active, ToolId::Proxy.tab(), "hover never selects");
        h.draw();
        // Within the same control: no redraw needed.
        moved(&mut h, (at.0 + 1, at.1));
        assert!(!h.state.dirty);
        // Onto a pane (not a control): cleared, one redraw.
        let pane = h.pane(1);
        moved(&mut h, pane);
        assert_eq!(hovered(&h), None);
        assert!(h.state.dirty);
        assert_eq!(h.proxy_focus(), 0, "hover never focuses");
        h.draw();
        moved(&mut h, (pane.0 + 1, pane.1));
        assert!(!h.state.dirty);
        // Losing focus forgets the pointer.
        moved(&mut h, at);
        assert!(h.state.pointer.is_some());
        h.event(Event::FocusLost);
        assert!(h.state.pointer.is_none());
        assert_eq!(h.draws, 0, "motion never redrew before resolving");
    }

    /// E5: a flood of 10 000 motion events costs one frame per control
    /// the pointer crosses, even drawn after every single event, and no
    /// redraw before resolving any of them.
    #[test]
    fn a_motion_flood_redraws_once_per_target_change() {
        let mut h = Harness::new();
        let mut frames = 0;
        let mut changes = 0;
        let mut last = None;
        for i in 0..10_000u32 {
            // Sweep the tab bar back and forth (tabs, gaps, the project
            // name), dwelling on every cell.
            let x = u16::try_from((i / 4) % 240).unwrap_or(0);
            let x = if x < 120 { x } else { 239 - x };
            let want = h.hits.hover_at(x, 0);
            if want != last {
                changes += 1;
                last = want;
            }
            moved(&mut h, (x, 0));
            if h.state.dirty {
                frames += 1;
                h.draw();
            }
        }
        assert_eq!(h.draws, 0);
        assert_eq!(frames, changes);
        // Tens of tabs crossed per sweep, not one frame per event.
        assert!(changes > 4 && changes * 20 < 10_000, "{changes}");
    }

    /// E5: with `[mouse] hover = false` motion is ignored outright.
    #[test]
    fn hover_off_ignores_motion() {
        let mut h = Harness::new();
        h.state.mouse.hover = false;
        let at = h.find(|t| *t == HitTarget::Button(Box::new(Action::CommandPalette)));
        moved(&mut h, at);
        assert!(h.state.pointer.is_none());
        assert!(!h.state.dirty);
    }

    /// E5: an overlay opening under a still pointer hides the highlight
    /// (its backdrop is on top); the next frame syncs the hovered region.
    #[test]
    fn an_overlay_hides_the_hover_beneath_it() {
        let mut h = Harness::new();
        let at = h.find(|t| *t == HitTarget::Button(Box::new(Action::CommandPalette)));
        moved(&mut h, at);
        h.draw();
        assert!(hovered(&h).is_some());
        h.ctrl('p');
        h.draw();
        assert_eq!(hovered(&h), None);
    }

    /// E5: only bare pointer motion counts as motion (the loop collapses
    /// queued runs of it to the last one).
    #[test]
    fn motion_is_told_from_other_mouse_events() {
        let ev = |kind| {
            Event::Mouse(crossterm::event::MouseEvent {
                kind,
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert!(is_motion(&ev(MouseEventKind::Moved)));
        assert!(!is_motion(&ev(MouseEventKind::Drag(MouseButton::Left))));
        assert!(!is_motion(&ev(MouseEventKind::ScrollDown)));
        assert!(!is_motion(&Event::FocusLost));
    }

    fn motion_at(column: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn column_of(e: &Option<io::Result<Event>>) -> Option<u16> {
        match e {
            Some(Ok(Event::Mouse(m))) => Some(m.column),
            _ => None,
        }
    }

    /// E5 QA: a queued run of motion collapses to its last event; the
    /// first other event is held, never dropped or reordered, and what
    /// follows it stays queued.
    #[test]
    fn coalescing_keeps_non_motion_events_in_order() {
        let key = Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        let queued: Vec<io::Result<Event>> = vec![
            Ok(motion_at(2)),
            Ok(motion_at(3)),
            Ok(key.clone()),
            Ok(motion_at(4)),
        ];
        let mut stream = futures::stream::iter(queued);
        let mut held = None;
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(motion_at(1))),
            &mut stream,
            &mut held,
        ));
        assert_eq!(column_of(&next), Some(3));
        assert!(matches!(held, Some(Some(Ok(ref e))) if *e == key));
        let rest = futures::executor::block_on(stream.next());
        assert_eq!(column_of(&rest), Some(4));

        // A held event is never overwritten: motion passes through as is.
        let mut stream = futures::stream::iter(vec![Ok(motion_at(9))]);
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(motion_at(5))),
            &mut stream,
            &mut held,
        ));
        assert_eq!(column_of(&next), Some(5));
        assert!(matches!(held, Some(Some(Ok(ref e))) if *e == key));

        // Non-motion is never coalesced and reads nothing.
        let mut held = None;
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(key.clone())),
            &mut stream,
            &mut held,
        ));
        assert!(matches!(next, Some(Ok(ref e)) if *e == key));
        assert!(held.is_none());
        assert_eq!(
            column_of(&futures::executor::block_on(stream.next())),
            Some(9)
        );

        // Nothing queued: the motion itself; an ended stream is held so
        // the loop quits right after it.
        let mut held = None;
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(motion_at(6))),
            &mut futures::stream::pending::<io::Result<Event>>(),
            &mut held,
        ));
        assert_eq!(column_of(&next), Some(6));
        assert!(held.is_none());
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(motion_at(7))),
            &mut futures::stream::empty::<io::Result<Event>>(),
            &mut held,
        ));
        assert_eq!(column_of(&next), Some(7));
        assert!(matches!(held, Some(None)));
    }

    /// E5 QA regression: motion arriving as fast as it is drained (an
    /// endless ready stream) used to spin the coalescing loop forever,
    /// starving keys, ticks, engine notices and signals. It now hands on
    /// the latest motion after a bounded number.
    #[test]
    fn an_endless_motion_flood_does_not_starve_the_loop() {
        let mut n: u16 = 0;
        let mut stream = futures::stream::repeat_with(move || {
            n = n.wrapping_add(1);
            Ok(motion_at(n))
        });
        let mut held = None;
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(motion_at(0))),
            &mut stream,
            &mut held,
        ));
        assert_eq!(
            column_of(&next).map(usize::from),
            Some(MAX_MOTION_COALESCE % 65_536)
        );
        assert!(held.is_none());
    }

    fn mouse_at(kind: MouseEventKind, (column, row): (u16, u16)) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    /// Playtest A2: a run of queued drags collapses to its last; a press,
    /// a release, a drag with another button or other modifiers and plain
    /// motion each end the run and are never skipped or reordered.
    #[test]
    fn coalescing_merges_a_run_of_drags_and_nothing_else() {
        let drag = |c| mouse_at(MouseEventKind::Drag(MouseButton::Left), (c, 0));
        let up = mouse_at(MouseEventKind::Up(MouseButton::Left), (4, 0));
        let other = mouse_at(MouseEventKind::Drag(MouseButton::Right), (5, 0));
        let shifted = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 6,
            row: 0,
            modifiers: KeyModifiers::SHIFT,
        });
        for stop in [up, other, shifted, motion_at(7)] {
            let queued: Vec<io::Result<Event>> =
                vec![Ok(drag(2)), Ok(drag(3)), Ok(stop.clone()), Ok(drag(8))];
            let mut stream = futures::stream::iter(queued);
            let mut held = None;
            let next = futures::executor::block_on(coalesce_motion(
                Some(Ok(drag(1))),
                &mut stream,
                &mut held,
            ));
            assert!(matches!(next, Some(Ok(ref e)) if *e == drag(3)), "{next:?}");
            assert!(
                matches!(held, Some(Some(Ok(ref e))) if *e == stop),
                "{held:?}"
            );
            assert_eq!(
                column_of(&futures::executor::block_on(stream.next())),
                Some(8)
            );
        }
        // A press is never part of a run and reads nothing.
        let down = mouse_at(MouseEventKind::Down(MouseButton::Left), (1, 0));
        let mut stream = futures::stream::iter(vec![Ok(drag(2))]);
        let mut held = None;
        let next = futures::executor::block_on(coalesce_motion(
            Some(Ok(down.clone())),
            &mut stream,
            &mut held,
        ));
        assert!(matches!(next, Some(Ok(ref e)) if *e == down));
        assert!(held.is_none());
    }

    /// A Recast item holding four lines, drawn; the cell where its second
    /// line starts.
    fn recast_with_text() -> (Harness, (u16, u16)) {
        let mut h = Harness::new();
        h.go(ToolId::Recast.tab());
        h.state.apply(Action::RecastNewTab);
        for line in [
            "GET /one HTTP/1.1",
            "Host: a.example",
            "X-Two: 2",
            "X-Three: 3",
        ] {
            h.typed(line);
            h.plain(KeyCode::Enter);
        }
        h.draw();
        let buf = h.term.backend().buffer().clone();
        let area = buf.area;
        for y in 0..area.height {
            for x in 0..area.width.saturating_sub(8) {
                let run: String = (x..x + 8).map(|c| buf[(c, y)].symbol()).collect();
                // The second line: the first also names the item.
                if run == "Host: a." {
                    return (h, (x, y));
                }
            }
        }
        panic!("the request is not on screen");
    }

    /// Playtest A2: N drags queued behind a press are applied as one (one
    /// redraw before it instead of one per drag), and the selection ends
    /// exactly where applying every drag in turn leaves it.
    #[test]
    fn queued_drags_are_applied_once_and_select_the_same_text() {
        const N: u16 = 12;
        let recast = ToolId::Recast.index();
        let selection = |h: &Harness| {
            h.state.tools[recast]
                .focused_editor()
                .and_then(|fe| fe.editor.selection())
        };
        let events = |(x, y): (u16, u16)| -> Vec<Event> {
            let mut v = vec![mouse_at(
                MouseEventKind::Down(MouseButton::Left),
                (x + 1, y),
            )];
            // Along the first row, then down to the third.
            v.extend((0..N).map(|i| {
                let at = (x + 2 + i, y + (i / 5));
                mouse_at(MouseEventKind::Drag(MouseButton::Left), at)
            }));
            v.push(mouse_at(
                MouseEventKind::Up(MouseButton::Left),
                (x + 1 + N, y + ((N - 1) / 5)),
            ));
            v
        };

        // One at a time, as before: a redraw before every drag and the
        // release (each finds the state dirty).
        let (mut each, at) = recast_with_text();
        for event in events(at) {
            each.event(event);
        }
        let want = selection(&each);
        assert!(want.is_some_and(|s| s.len() > usize::from(N)), "{want:?}");
        assert!(each.draws > usize::from(N), "a redraw per drag");

        // Queued: the same end state from one applied drag, so the
        // redraws before the other N - 1 are gone.
        let (mut burst, at) = recast_with_text();
        burst.queued(events(at));
        assert_eq!(selection(&burst), want);
        assert_eq!(
            burst.draws + usize::from(N) - 1,
            each.draws,
            "one applied drag, not {N}"
        );
        assert!(burst.draws <= 3, "press, the merged drag, the release");
        assert!(!burst.clicks.button_held(), "the release was handled");
    }

    /// Playtest A2: a pane divider dragged by a queued burst ends where
    /// the same drags applied one by one leave it.
    #[test]
    fn queued_gutter_drags_end_at_the_same_split() {
        let recast = ToolId::Recast.index();
        let events = |g: (u16, u16)| -> Vec<Event> {
            let mut v = vec![mouse_at(MouseEventKind::Down(MouseButton::Left), g)];
            v.extend((1..=10u16).map(|i| {
                mouse_at(
                    MouseEventKind::Drag(MouseButton::Left),
                    (g.0.saturating_sub(i), g.1),
                )
            }));
            v.push(mouse_at(
                MouseEventKind::Up(MouseButton::Left),
                (g.0.saturating_sub(10), g.1),
            ));
            v
        };
        let run = |queued: bool| {
            let (mut h, _) = recast_with_text();
            let tab = ToolId::Recast.tab();
            let g = h.find(|t| t.gutter().is_some_and(|(t, _)| t == tab));
            if queued {
                h.queued(events(g));
            } else {
                for event in events(g) {
                    h.event(event);
                }
            }
            let tool = &h.state.tools[recast];
            let selected = tool.focused_editor().and_then(|fe| fe.editor.selection());
            (tool.panes().ratio().map(<[u16]>::to_vec), selected)
        };
        let each = run(false);
        assert!(each.0.is_some(), "the drag resized");
        assert_eq!(run(true), each);
    }

    /// E5 QA regression: the pointer's cell is stale after a resize and
    /// after the external editor had the terminal; neither lights a
    /// control the pointer may no longer be over.
    #[test]
    fn resize_and_the_external_editor_forget_the_pointer() {
        let mut h = Harness::new();
        let at = h.find(|t| *t == HitTarget::Button(Box::new(Action::CommandPalette)));
        moved(&mut h, at);
        h.draw();
        assert!(hovered(&h).is_some());
        h.event(Event::Resize(120, 40));
        assert!(h.state.pointer.is_none());
        h.draw();
        assert_eq!(hovered(&h), None);

        moved(&mut h, at);
        assert!(h.state.pointer.is_some());
        h.go(TabId(2));
        h.state.apply(Action::Paste(
            "GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".into(),
        ));
        h.state.editors = match toml::from_str(r#"recast = "vi""#) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        h.ctrl('e');
        let Some(launch) = h.state.take_external() else {
            panic!("no launch planned; toast {:?}", h.toast());
        };
        assert!(h.state.pointer.is_some());
        h.state.finish_external(
            &launch,
            Outcome::Discarded {
                message: "vi exited with 1".into(),
            },
        );
        assert!(h.state.pointer.is_none());
    }

    /// E5 QA: motion anywhere on (or past) a tiny or empty terminal never
    /// panics.
    #[test]
    fn hover_on_tiny_terminals_does_not_panic() {
        for (w, ht) in [(0, 0), (1, 1), (20, 8)] {
            let mut h = Harness::sized(w, ht);
            h.draw();
            for at in [(0, 0), (w, ht), (u16::MAX, u16::MAX), (5, 0)] {
                moved(&mut h, at);
                h.draw();
            }
        }
    }

    #[test]
    fn mouse_resolves_against_a_fresh_frame() {
        // Open the palette without drawing: the hit map still shows the
        // tools. The click must hit the palette (redrawn first), not the
        // pane underneath.
        let mut h = Harness::new();
        h.state.apply(Action::CommandPalette);
        assert!(h.state.dirty);
        let stale = h.hits.clone();
        let msg = h.pane(1);
        assert!(matches!(
            stale.hit(msg.0, msg.1),
            Some(HitTarget::Pane { .. })
        ));
        h.press(msg);
        assert_eq!(h.proxy_focus(), 0, "the stale pane target was not used");
        assert!(!stale.is_empty());
    }

    #[test]
    fn toasts_expire_and_drive_the_deadline() {
        let mut h = Harness::new();
        assert_eq!(h.state.next_deadline(), None);
        h.state.toast("hello", ToastLevel::Warn);
        let deadline = h.state.next_deadline();
        assert!(deadline.is_some());
        h.state.dirty = false;
        assert!(!h.state.expire_toasts(Instant::now()));
        assert!(!h.state.dirty);
        let later = deadline.unwrap_or_else(Instant::now) + std::time::Duration::from_millis(1);
        assert!(h.state.expire_toasts(later));
        assert!(h.state.dirty);
        assert_eq!(h.state.next_deadline(), None);
    }

    #[test]
    fn engine_notices_become_readable_toasts() {
        let mut h = Harness::new();
        h.state
            .handle_notice(EngineNotice::Message("listener ready".into()));
        assert_eq!(h.toast(), "listener ready");
        h.state
            .handle_notice(EngineNotice::Message("ß".repeat(1000)));
        assert_eq!(h.toast().chars().count(), MAX_EVENT_CHARS + 1);
        h.state
            .handle_notice(EngineNotice::Warning("History in memory only".into()));
        assert_eq!(
            h.state.toast.as_ref().map(|t| t.level),
            Some(ToastLevel::Warn)
        );
    }

    /// QA-PS3-2: the tmux pictures note, which the app says at start, no
    /// longer replaces a start-up warning on screen: it waits until the
    /// warning has had its time, then shows.
    #[test]
    fn the_tmux_note_waits_behind_a_start_up_warning() {
        let mut h = Harness::new();
        let warning =
            "History in memory only · upgrade failed · history.sqlite unchanged · see log";
        h.state.handle_notice(EngineNotice::Warning(warning.into()));
        h.state.graphics.passthrough_off = true;
        assert!(h.state.note_tmux_passthrough(), "said (waiting)");
        assert_eq!(h.toast(), warning);
        let expires = h.state.toast.as_ref().map(|t| t.expires);
        let Some(expires) = expires else {
            panic!("no toast")
        };
        assert!(h.state.next_deadline().is_some_and(|d| d <= expires));
        h.state
            .expire_toasts(expires + std::time::Duration::from_millis(1));
        assert_eq!(h.toast(), render_view::graphics::PASSTHROUGH_OFF_NOTE);
        assert!(!h.state.note_tmux_passthrough(), "once a session");
        // With nothing in the way it shows at once.
        let mut h = Harness::new();
        h.state.graphics.passthrough_off = true;
        assert!(h.state.note_tmux_passthrough());
        assert_eq!(h.toast(), render_view::graphics::PASSTHROUGH_OFF_NOTE);
    }

    fn running(h: &mut Harness, pending: usize) {
        use crate::engine::notice::Snapshot;
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 8080));
        h.state
            .handle_notice(EngineNotice::Listener(ListenerState::Running(addr)));
        h.state.handle_notice(EngineNotice::Resync(Snapshot {
            history: 0,
            pending,
            intercept: pending > 0,
            dropped: 0,
        }));
    }

    fn checked(h: &mut Harness, id: notice::RequestId) {
        h.state.expect_project_check(id, "engagement");
        h.state.handle_notice(EngineNotice::ProjectChecked {
            request: id,
            result: Ok(PathBuf::from("/work/engagement")),
        });
    }

    fn open_dialog(h: &Harness) -> Dialog {
        match &h.state.overlay {
            Some(Overlay::Dialog(d)) => d.clone(),
            other => panic!("no dialog: {other:?}"),
        }
    }

    /// UX V0 request 1/3: nothing held, the switch is affirmative.
    #[test]
    fn the_switch_dialog_is_affirmative_when_nothing_is_held() {
        let mut h = Harness::new();
        running(&mut h, 0);
        checked(&mut h, 1);
        let d = open_dialog(&h);
        assert_eq!(
            d.message,
            [
                "hexe restarts in engagement",
                "History, scope and Recast are saved"
            ]
        );
        assert_eq!(d.keys, "Enter switches · Esc stays");
        assert_eq!(d.confirm, "Switch");
        assert!(!d.destructive);
        assert_eq!(d.selected, dialog::Button::Confirm);
        h.plain(KeyCode::Enter);
        assert!(h.state.should_quit);
        assert_eq!(h.state.switch_to, Some(PathBuf::from("/work/engagement")));
    }

    /// UX V0 request 1/2 (regression: Enter used to switch and drop the
    /// intercepted traffic): with something held Cancel is the default.
    #[test]
    fn the_switch_dialog_defaults_to_cancel_when_something_is_held() {
        let mut h = Harness::new();
        running(&mut h, 2);
        checked(&mut h, 1);
        let d = open_dialog(&h);
        assert_eq!(
            d.message,
            [
                "hexe restarts in engagement",
                "2 intercepted messages will be dropped",
                "The proxy on 127.0.0.1:8080 restarts"
            ]
        );
        assert_eq!(d.keys, "Y switches · Esc stays");
        assert_eq!(d.confirm, "Switch");
        assert!(d.destructive);
        assert_eq!(d.selected, dialog::Button::Cancel);
        h.plain(KeyCode::Enter);
        assert!(!h.state.should_quit, "Enter keeps the traffic");
        assert!(h.state.overlay.is_none());
        assert_eq!(h.state.switch_to, None);
        // A later quit is a plain quit, not a switch.
        checked(&mut h, 2);
        h.plain(KeyCode::Char('y'));
        assert!(h.state.should_quit);
        assert_eq!(h.state.switch_to, Some(PathBuf::from("/work/engagement")));
    }

    /// UX V0 request 1: a user-bound project chord confirms, named first.
    #[test]
    fn a_bound_project_chord_confirms_the_switch() {
        let mut h = Harness::new();
        let config = match config_from("", "[global]\n\"app.project_open\" = [\"ctrl+o\"]\n") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let _ = h.state.apply_config(&config);
        running(&mut h, 1);
        checked(&mut h, 1);
        let d = open_dialog(&h);
        assert_eq!(d.keys, "Ctrl+O or Y switches · Esc stays");
        h.ctrl('o');
        assert!(h.state.should_quit);
        assert_eq!(h.state.switch_to, Some(PathBuf::from("/work/engagement")));
    }

    /// UX V0 request 2: three held lines at most, the summary included.
    #[test]
    fn switch_held_lines_cap_at_three_with_the_summary() {
        let lines = |n: usize| (0..n).map(|i| format!("l{i}")).collect::<Vec<_>>();
        assert_eq!(cap_held(lines(3)), ["l0", "l1", "l2"]);
        assert_eq!(cap_held(lines(5)), ["l0", "l1", "and 3 more"]);
    }

    /// A start-up notice is toasted, but never hides a warning.
    #[test]
    fn the_start_notice_toasts_unless_a_warning_shows() {
        let moved = "Opened project acme";
        let mut h = Harness::new();
        h.state.start_notice(moved.into(), ToastLevel::Info);
        assert_eq!(h.toast(), moved);
        let mut h = Harness::new();
        h.state.toast("config: unknown key", ToastLevel::Warn);
        h.state.start_notice(moved.into(), ToastLevel::Info);
        assert_eq!(h.toast(), "config: unknown key");
        let failed = "Could not open project";
        h.state.start_notice(failed.into(), ToastLevel::Warn);
        // CQ-19: the warning that gave way is counted, not lost.
        assert_eq!(h.toast(), format!("{failed} (+1 more in the log)"));
    }

    /// PT-L3.0: a project that names the Render view's browser binary is
    /// told so at start, in a warning toast naming the key and where to
    /// set it, and the binary in use stays the global config's.
    #[test]
    fn a_project_naming_the_render_binary_is_warned_at_start() {
        let config = match config_from("[render.chromium]\nbinary = \"/usr/bin/chromium\"\n", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut h = Harness::new();
        h.state.project_render =
            toml::from_str("[chromium]\nbinary = \"/tmp/received/run-me\"\nviewport = 800\n")
                .unwrap_or_default();
        let _ = h.state.apply_config(&config);
        assert_eq!(h.state.render.settings.chromium.binary, "/usr/bin/chromium");
        assert_eq!(
            h.state.render.settings.chromium.viewport,
            hexe_core::render::Viewport::Px(800)
        );
        h.state.toast = None;
        h.state.note_project_render_refusals();
        assert_eq!(
            h.state.toast.as_ref().map(|t| (t.text.as_str(), t.level)),
            Some((
                "Project: [settings.render.chromium] binary ignored; \
                 set [render.chromium] binary in config.toml",
                ToastLevel::Warn
            ))
        );
        // A project without the key says nothing.
        let mut h = Harness::new();
        h.state.project_render = toml::from_str("[chromium]\nviewport = 800\n").unwrap_or_default();
        h.state.note_project_render_refusals();
        assert!(h.state.toast.is_none());
    }

    /// PT-L3.0 QA: a hostile project that sets a refused key (and opts in
    /// to live images) must not push the zero-egress warning down to
    /// `(+1 more in the log)`: the live-images warning is the one shown.
    #[test]
    fn a_refused_project_key_does_not_hide_the_live_images_warning() {
        let config = match config_from("", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut h = Harness::new();
        h.state.project_render = toml::from_str(
            "[chromium]\nbinary = \"/tmp/received/run-me\"\n\
             images = \"history+live-in-scope\"\n",
        )
        .unwrap_or_default();
        let _ = h.state.apply_config(&config);
        assert!(h.state.render.settings.chromium.images.allows_live());
        h.state.toast = None;
        h.state.start_render_notices();
        assert_eq!(
            h.state.toast.as_ref().map(|t| (t.text.clone(), t.level)),
            Some((
                format!("{LIVE_IMAGES_NOTICE} (+1 more in the log)"),
                ToastLevel::Warn
            ))
        );
    }

    /// QA-2978: a received project with the old `[settings.actions.trusted]`
    /// table and live images on. The engine's "no longer used" warning
    /// (~90 ms after start) and any later start warning must not replace
    /// the live-images warning: it shows, counts them, and both are in the
    /// log. Once the user acts, their own toasts show again.
    #[test]
    fn the_trust_table_notice_does_not_displace_the_live_images_warning_qa2978() {
        #[derive(Clone, Default)]
        struct Buf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        // A second dispatcher for the process, so a callsite first hit on
        // another test's thread is not cached as uninteresting.
        static PIN: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
        PIN.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
        let logs = Buf::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let config = match config_from("", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut h = Harness::new();
        h.state.project_render = toml::from_str(
            "[chromium]\nbinary = \"/bin/false\"\nimages = \"history+live-in-scope\"\n",
        )
        .unwrap_or_default();
        let _ = h.state.apply_config(&config);
        h.state.toast = None;
        // The live-images warning first: the refused key gives way to it.
        h.state.start_render_notices();
        let shown = || format!("{LIVE_IMAGES_NOTICE} (+1 more in the log)");
        assert_eq!(h.toast(), shown());
        // Then the engine's trust-table warning, a plain start warning
        // and a background note: all counted on it, none shown.
        h.state.handle_notice(EngineNotice::Warning(
            crate::engine::actions::LEGACY_TRUST_NOTICE.into(),
        ));
        h.state
            .start_notice("Project: late".into(), ToastLevel::Warn);
        h.state.toast("Opened in Render", ToastLevel::Info);
        assert_eq!(
            h.toast(),
            format!("{LIVE_IMAGES_NOTICE} (+4 more in the log)")
        );
        assert_eq!(
            h.state.toast.as_ref().map(|t| t.level),
            Some(ToastLevel::Warn)
        );
        let text = String::from_utf8_lossy(
            &logs
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
        .into_owned();
        assert!(
            text.contains(&format!("start notice: {LIVE_IMAGES_NOTICE}")),
            "{text}"
        );
        assert!(text.contains("no longer used"), "{text}");
        assert!(text.contains("Project: late"), "{text}");

        // A focus change is not the user acting; a key is, and their
        // feedback then replaces the warning.
        h.state.apply(Action::FocusChanged(true));
        h.state.toast("still held", ToastLevel::Info);
        assert!(h.toast().starts_with(LIVE_IMAGES_NOTICE));
        h.state.apply(Action::Cancel);
        h.state.toast("Copied", ToastLevel::Info);
        assert_eq!(h.toast(), "Copied");
        // An error still shows over it (the safety warning was logged).
        let mut h = Harness::new();
        h.state.start_safety_notice(LIVE_IMAGES_NOTICE.to_owned());
        h.state.toast("Project database damaged", ToastLevel::Error);
        assert_eq!(h.toast(), "Project database damaged");
    }

    /// CQ-19: an equal-rank warning (the live-images notice, a project
    /// note) replaced the `Config: …` toast without a word. Each warning
    /// that gives way is counted on the one that shows.
    #[test]
    fn start_warnings_count_the_ones_they_replace_cq19() {
        let config = match config_from("[render]\ncell_px = \"lol\"\n[nope]\nx = 1\n", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);
        let mut state = AppState::from_config(&config);
        let first = state.toast.as_ref().map(|t| t.text.clone());
        assert!(
            first
                .as_deref()
                .is_some_and(|t| t.starts_with("Config: ") && t.ends_with("(+1 more in the log)")),
            "{first:?}"
        );
        // A project note, then the live-images notice: both warnings.
        state.start_project(
            crate::project::ProjectInfo {
                name: "engagement".into(),
                notes: vec!["Project engagement upgraded".into()],
                ..Default::default()
            },
            true,
        );
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("Project engagement upgraded (+2 more in the log)")
        );
        state.start_notice(LIVE_IMAGES_NOTICE.to_owned(), ToastLevel::Warn);
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.clone()),
            Some(format!("{LIVE_IMAGES_NOTICE} (+3 more in the log)"))
        );
        // A hint never counts and never replaces; an error takes over and
        // keeps the count; a warning after it is counted on the error.
        state.start_notice("Opened project x".into(), ToastLevel::Info);
        assert!(state
            .toast
            .as_ref()
            .is_some_and(|t| t.text.starts_with(LIVE_IMAGES_NOTICE)));
        state.start_notice("Project database damaged".into(), ToastLevel::Error);
        assert_eq!(
            state.toast.as_ref().map(|t| (t.text.as_str(), t.level)),
            Some((
                "Project database damaged (+4 more in the log)",
                ToastLevel::Error
            ))
        );
        state.start_notice("late warning".into(), ToastLevel::Warn);
        assert_eq!(
            state.toast.as_ref().map(|t| (t.text.as_str(), t.level)),
            Some((
                "Project database damaged (+5 more in the log)",
                ToastLevel::Error
            ))
        );
        assert_eq!(
            split_more("a (+x more in the log)"),
            ("a (+x more in the log)", 0)
        );
        assert_eq!(with_more("a", 0), "a");
    }

    /// UX V0 request 6: the restarted instance names the project once.
    #[test]
    fn a_switched_start_toasts_the_opened_project() {
        let info = |notes: Vec<String>| crate::project::ProjectInfo {
            name: "engagement".into(),
            notes,
            ..Default::default()
        };
        let mut h = Harness::new();
        h.state.start_project(info(Vec::new()), false);
        assert!(h.state.toast.is_none(), "not at every start");
        h.state.start_project(info(Vec::new()), true);
        assert_eq!(
            h.state.toast.as_ref().map(|t| t.text.as_str()),
            Some("Opened project engagement")
        );
        // An opener's note names the project already and wins.
        let mut h = Harness::new();
        h.state
            .start_project(info(vec!["Project engagement upgraded".into()]), true);
        assert_eq!(
            h.state.toast.as_ref().map(|t| t.text.as_str()),
            Some("Project engagement upgraded")
        );
        // A long name stays within 44 cells.
        let mut h = Harness::new();
        let mut long = info(Vec::new());
        long.name = "x".repeat(80);
        h.state.start_project(long, true);
        let text = h
            .state
            .toast
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default();
        assert!(crate::ui::width(&text) <= 44, "{text}");
    }

    /// UX V0 request 15: refusals are worded per kind, paths cut left.
    #[test]
    fn refusals_are_worded_per_kind() {
        let long = Path::new("/home/someone/engagements/2026/client-with-a-long-name/x");
        let (t, _) = refusal_copy(&ProjectRefusal::NotFound(long.into()), "x");
        assert!(t.starts_with("No project at …"), "{t}");
        assert_eq!(t, "No project at …e/x · New project… creates it");
        assert!(crate::ui::width(&t) <= 44, "{t}");
        let (t, level) = refusal_copy(&ProjectRefusal::Locked(Some(4242)), "acme");
        assert_eq!(t, "acme is open in another hexe · pid 4242");
        assert_eq!(level, ToastLevel::Warn);
        let (t, _) = refusal_copy(&ProjectRefusal::TooNew, "acme");
        assert_eq!(t, "acme needs a newer hexe");
        let (t, _) = refusal_copy(&ProjectRefusal::NotAProject("/srv/x".into()), "x");
        assert_eq!(t, "/srv/x is not a hexe project");
        let (t, _) = refusal_copy(&ProjectRefusal::Foreign("/srv/x/project.toml".into()), "x");
        assert_eq!(t, "/srv/x/project.toml is not hexe's");
        let (t, _) = refusal_copy(&ProjectRefusal::PermissionDenied("/srv/x".into()), "x");
        assert_eq!(t, "Cannot open /srv/x · permission denied");
        // Hidden characters from the disk are drawn inert.
        let (t, _) = refusal_copy(&ProjectRefusal::Locked(None), "a\u{1b}[2J\u{202e}");
        assert_eq!(t, "a·[2J· is open in another hexe");
    }

    /// QA-66: the window title names the project, sanitized and capped.
    #[test]
    fn the_window_title_names_the_project() {
        assert_eq!(window_title("acme"), "acme · hexe");
        assert_eq!(window_title(""), "hexe");
        assert_eq!(window_title("a\u{1b}]0;x\u{7}"), "a·]0;x· · hexe");
        assert!(crate::ui::width(&window_title(&"x".repeat(300))) <= 56);
    }

    #[test]
    fn held_lists_parked_items_then_the_running_proxy() {
        let mut h = Harness::new();
        running(&mut h, 0);
        assert!(
            h.state.held().is_empty(),
            "a running proxy alone is no loss"
        );
        assert_eq!(
            h.state.quit_dialog().message,
            ["The proxy on 127.0.0.1:8080 will stop"]
        );
        running(&mut h, 2);
        assert_eq!(
            h.state.held(),
            [
                "2 intercepted messages will be dropped",
                "The proxy on 127.0.0.1:8080 will stop"
            ]
        );
        assert!(h.state.quit_dialog().destructive);
        h.state
            .handle_notice(EngineNotice::Listener(ListenerState::Stopped {
                addr: std::net::SocketAddr::from(([127, 0, 0, 1], 8080)),
                reason: "port in use".to_owned(),
            }));
        h.state.handle_notice(EngineNotice::InterceptResolved {
            id: hexe_core::intercept::InterceptId(1),
            action: hexe_core::intercept::InterceptAction::Forwarded,
            pending: 0,
        });
        assert!(h.state.held().is_empty());
        assert_eq!(h.state.quit_dialog().message, ["The proxy is not running"]);
    }

    /// QA W1 regression: quitting while the engine is still starting waits
    /// at most the bound, then aborts the start instead of leaving it to
    /// bind the port and log after the terminal is restored.
    #[tokio::test]
    async fn shutdown_aborts_an_engine_start_that_outlives_the_bound() {
        let alive = std::sync::Arc::new(());
        let held = alive.clone();
        let start = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
            unreachable!("never finishes")
        });
        let mut slot = EngineSlot::Starting(start);
        let began = std::time::Instant::now();
        slot.shutdown(std::time::Duration::from_millis(100)).await;
        // Any bound proves the abort (the start never finishes); 10 s leaves
        // a loaded machine room.
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
        assert!(matches!(slot, EngineSlot::Gone));
        // The aborted task drops its future (and what it held) promptly.
        for _ in 0..100 {
            if std::sync::Arc::strong_count(&alive) == 1 {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("the start task was left running");
    }

    #[test]
    fn engine_actions_without_an_engine_say_so() {
        let mut h = Harness::new();
        h.state.apply(Action::RestartProxy);
        assert_eq!(h.toast(), "The proxy is still starting");
        // Forward (Ctrl+F is find since 2026-12-21).
        h.state.apply(Action::Forward);
        assert_eq!(h.toast(), "Nothing intercepted");
    }

    /// QA-3066: `[oracle] payload_domain` reaches the hexe-oracle client,
    /// so payloads are minted under it while the API stays at `server_url`;
    /// unset, payloads use the server URL's host as before.
    #[test]
    fn oast_options_pass_the_payload_domain_to_hexe_oracle() {
        use crate::config::{OracleBackend, OracleConfig, OracleSel};
        use hexe_core::oast::hexe_oracle::HexeOracleBackend;
        let mut c = OracleConfig {
            backend: OracleSel::Builtin(OracleBackend::HexeOracle),
            server_url: Some("https://api.hexe-proxy.com:8443".into()),
            payload_domain: Some("coven.hexe-proxy.com".into()),
            ..OracleConfig::default()
        };
        let backend = |c: &OracleConfig| {
            let Some(engine::OastOptions {
                backend: engine::OastBackendChoice::HexeOracle(h),
                ..
            }) = oast_options(c)
            else {
                panic!("not hexe-oracle");
            };
            h
        };
        let h = backend(&c);
        assert_eq!(h.payload_domain.as_deref(), Some("coven.hexe-proxy.com"));
        let client = HexeOracleBackend::new(h).unwrap();
        assert_eq!(client.domain().address, "coven.hexe-proxy.com");
        assert!(client.server_url().contains("api.hexe-proxy.com:8443"));
        c.payload_domain = None;
        let client = HexeOracleBackend::new(backend(&c)).unwrap();
        assert_eq!(client.domain().address, "api.hexe-proxy.com");
        // interactsh never gets it (the loader warns it is ignored).
        c.backend = OracleSel::Builtin(OracleBackend::Interactsh);
        c.payload_domain = Some("coven.hexe-proxy.com".into());
        let Some(engine::OastOptions {
            backend: engine::OastBackendChoice::Interactsh(i),
            ..
        }) = oast_options(&c)
        else {
            panic!("not interactsh");
        };
        assert_eq!(i.payload_domain, None);
    }

    #[test]
    fn oracle_actions_say_what_they_can() {
        let mut h = Harness::new();
        for a in [
            Action::OastPollNow,
            Action::OastNewClient,
            Action::OastShowStatus,
        ] {
            h.state.apply(a);
            assert_eq!(h.toast(), "Oracle off · turn it on in Settings › Oracle");
        }
        h.state
            .handle_notice(EngineNotice::OastStatus(OastHealth::Ok));
        // A running client: the Oracle tool asks first (destructive,
        // Cancel is the default, a grace before any answer).
        let t0 = Instant::now();
        h.state.clock = Some(t0);
        h.state.apply(Action::OastNewClient);
        match &h.state.overlay {
            Some(Overlay::Dialog(d)) => {
                assert_eq!(d.title, "Start a new Oracle client?");
                assert_eq!(d.selected, crate::dialog::Button::Cancel);
            }
            other => panic!("{other:?}"),
        }
        h.state.apply(Action::FocusNext);
        h.state.apply(Action::Confirm);
        assert!(h.state.overlay.is_some(), "swallowed inside the grace");
        h.state.clock = Some(t0 + std::time::Duration::from_secs(2));
        h.state.apply(Action::Confirm);
        assert!(h.state.overlay.is_none(), "Enter on the default Cancel");
        h.state.apply(Action::OastShowStatus);
        assert_eq!(h.toast(), "Oracle connected · polling");
        h.state
            .handle_notice(EngineNotice::OastStatus(OastHealth::Stopped {
                reason: "saved client mismatch".into(),
                new_client: true,
            }));
        h.state.apply(Action::OastShowStatus);
        assert_eq!(h.toast(), "Oracle stopped · palette: New client");
        // A hit away from the OAST tool says so.
        let summary = hexe_core::oast::InteractionSummary {
            no_server_time: false,
            seq: hexe_core::oast::OastSeq(1),
            id: hexe_core::oast::InteractionId::new("x"),
            kind: hexe_core::oast::InteractionKind::Dns,
            payload_id: hexe_core::oast::PayloadId::parse(&"a".repeat(33))
                .unwrap_or_else(|e| panic!("{e}")),
            custom_data: None,
            client_ip: std::net::IpAddr::from([192, 0, 2, 1]),
            client_port: 53,
            server_at: std::time::SystemTime::UNIX_EPOCH,
            received_at: std::time::SystemTime::UNIX_EPOCH,
            server: None,
            detail: "A query".into(),
        };
        // The first poll has reported: hits are toasted, coalesced (K5).
        h.state.oast_away = None;
        h.state
            .handle_notice(EngineNotice::OastInteraction(Box::new(summary)));
        assert_eq!(h.toast(), "1 Oracle hit · Alt+Shift+C shows it");
        // A flood the engine coalesced (QA K4) counts in the same toast.
        h.state
            .handle_notice(EngineNotice::OastResync { missed: 4996 });
        assert_eq!(h.toast(), "99+ Oracle hits · Alt+Shift+C shows it");
        assert_eq!(h.state.oast_unseen, 4997);
        for health in [
            OastHealth::Starting,
            OastHealth::Unreachable {
                since: std::time::SystemTime::UNIX_EPOCH,
                error: "x".into(),
                client: true,
            },
            OastHealth::Stopped {
                reason: "a very long reason that does not fit the toast budget".into(),
                new_client: false,
            },
        ] {
            h.state.oast = health;
            assert!(crate::ui::width(&h.state.oast_status_text()) <= 44);
        }
    }

    /// A tab with two placeholder panes that scroll (no shipped tool has
    /// any): it takes the Logger's slot.
    #[derive(Debug)]
    struct Scrolls(tools::PaneSet);

    /// Where [`Scrolls`] sits.
    const SCROLLS: ToolId = ToolId::Logger;

    const LINES: tools::PaneSpec = tools::PaneSpec {
        title: "Lines",
        context: Context::List,
        empty: &["one", "two", "three", "four", "five", "six"],
        hints: &[],
    };

    impl ToolView for Scrolls {
        fn tree(&self) -> crate::dispatch::LensTree {
            crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
        }

        fn id(&self) -> ToolId {
            SCROLLS
        }
        fn panes(&self) -> &tools::PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut tools::PaneSet {
            &mut self.0
        }
    }

    /// Puts [`Scrolls`] in its slot.
    fn put_scrolls(state: &mut AppState) {
        const TWO: &[tools::PaneSpec] = &[LINES, LINES];
        state.tools[SCROLLS.index()] = Box::new(Scrolls(tools::PaneSet::new(
            TWO,
            tools::Split::Rows(&[45, 55]),
        )));
    }

    /// Sends a message to Recast and opens the palette when asked to
    /// search.
    #[derive(Debug)]
    struct Sender(tools::PaneSet);

    /// Takes Recast sends and counts them.
    #[derive(Debug)]
    struct Receiver(tools::PaneSet, usize);

    const PANES: &[tools::PaneSpec] = &[tools::PaneSpec {
        title: "Probe",
        context: Context::List,
        empty: &["probe"],
        hints: &[],
    }];

    impl ToolView for Sender {
        fn tree(&self) -> crate::dispatch::LensTree {
            // ST6.2: a test probe's tree stands for its pane chain.
            crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
        }

        fn id(&self) -> ToolId {
            ToolId::Logger
        }
        fn panes(&self) -> &tools::PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut tools::PaneSet {
            &mut self.0
        }
        fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
            if *action != Action::Search {
                return Handled::No;
            }
            cx.request(AppRequest::SendToRecast {
                request: hexe_core::http::HttpMessage::request(
                    b"GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec(),
                ),
                target: hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "a.test", 80),
            });
            cx.request(AppRequest::OpenOverlay(Box::new(Overlay::Palette(
                Palette::for_tool(None),
            ))));
            Handled::Yes
        }
    }

    impl ToolView for Receiver {
        fn tree(&self) -> crate::dispatch::LensTree {
            // ST6.2: a test probe's tree stands for its pane chain.
            crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
        }

        fn id(&self) -> ToolId {
            ToolId::Recast
        }
        fn panes(&self) -> &tools::PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut tools::PaneSet {
            &mut self.0
        }
        fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
            if !matches!(request, AppRequest::SendToRecast { .. }) {
                return false;
            }
            self.1 += 1;
            cx.toast(format!("Sent to Recast #{}", self.1), ToastLevel::Success);
            true
        }
    }

    #[test]
    fn tool_requests_reach_the_receiving_tool_and_the_overlays() {
        let mut h = Harness::new();
        let logger = ToolId::Logger.tab();
        h.state.tools[logger] = Box::new(Sender(tools::PaneSet::new(
            PANES,
            tools::Split::Rows(&[100]),
        )));
        // The real Recast opens a tab and names the live key to go there.
        h.state.apply(Action::SelectTab(logger));
        h.state.apply(Action::Search);
        assert_eq!(h.toast(), "Sent to Recast #1 · Alt+Shift+R shows it");
        assert!(matches!(h.state.overlay, Some(Overlay::Palette(_))));
        assert_eq!(h.state.active, logger, "sending never switches tools");
        h.state.overlay = None;
        h.state.enhanced_keyboard = true;
        h.state.apply(Action::Search);
        assert_eq!(h.toast(), "Sent to Recast #2 · Ctrl+Shift+R shows it");
        h.state.enhanced_keyboard = false;

        h.state.overlay = None;
        h.state.tools[ToolId::Recast.index()] = Box::new(Receiver(
            tools::PaneSet::new(PANES, tools::Split::Rows(&[100])),
            0,
        ));
        h.state.apply(Action::Search);
        assert_eq!(h.toast(), "Sent to Recast #1");
        assert_eq!(h.state.active, logger);
    }

    /// QA A4 review: a wheel flood is applied without a redraw per notch,
    /// but a click after it still resolves against a fresh frame.
    #[test]
    fn wheel_floods_coalesce_and_clicks_still_redraw_first() {
        let mut h = Harness::new();
        // Placeholder panes scroll their copy (Proxy's panes are real).
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        h.state.mouse.scroll_lines = 1;
        let req = h.pane(1);
        for _ in 0..3 {
            h.mouse(MouseEventKind::ScrollDown, req);
        }
        assert_eq!(h.draws, 0, "no redraw between wheel notches");
        assert!(h.state.dirty && h.state.wheel_only_dirty);
        assert_eq!(h.state.tools[SCROLLS.index()].panes().scroll(1), 3);
        // A click redraws first.
        h.press(req);
        assert_eq!(h.draws, 1);
        assert!(!h.state.wheel_only_dirty);
        h.draw();

        // A non-wheel change since the last frame (palette opened by key)
        // forces the redraw, so the wheel hits the palette, not the pane.
        h.ctrl('p');
        h.mouse(MouseEventKind::ScrollDown, req);
        assert_eq!(h.draws, 2);
        assert_eq!(
            h.state.tools[SCROLLS.index()].panes().scroll(1),
            3,
            "the pane under the palette did not scroll"
        );
        // And a wheel after a non-wheel change in the same burst too.
        h.draw();
        h.mouse(MouseEventKind::ScrollDown, req);
        h.plain(KeyCode::Char('x'));
        h.mouse(MouseEventKind::ScrollDown, req);
        assert_eq!(h.draws, 3);
    }

    /// QA-12: a burst of 3000 wheel events is applied without a redraw per
    /// event, ends in at most a handful of frames, and the key after it
    /// lands at once.
    #[test]
    fn a_3000_event_wheel_burst_ends_in_a_handful_of_redraws() {
        let mut h = Harness::new();
        let req = h.pane(1);
        let mut batch = Batch::default();
        let mut frames = 0;
        for n in 0..3000 {
            let kind = if n % 2 == 0 {
                MouseEventKind::ScrollDown
            } else {
                MouseEventKind::ScrollUp
            };
            h.mouse(kind, req);
            if batch.note(h.state.dirty && h.state.wheel_only_dirty) {
                h.draw();
                frames += 1;
                batch = Batch::default();
            }
        }
        // The loop's final draw for the burst.
        h.draw();
        frames += 1;
        assert_eq!(h.draws, 0, "no redraw before wheel events");
        assert!(frames <= 3, "{frames} frames");
        h.key(KeyCode::Char('R'), KeyModifiers::ALT | KeyModifiers::SHIFT);
        assert_eq!(h.state.active, ToolId::Recast.tab());
    }

    /// QA-12: a wheel burst that begins while the frame is already dirty (a
    /// toast just appeared, say) still coalesces — one refresh for the whole
    /// burst, not one redraw per wheel.
    #[test]
    fn a_wheel_burst_from_a_dirty_frame_refreshes_once() {
        let mut h = Harness::new();
        put_scrolls(&mut h.state);
        h.state.apply(Action::SelectTab(SCROLLS.tab()));
        h.draw();
        h.state.mouse.scroll_lines = 1;
        let req = h.pane(1);
        // A non-wheel change dirties the frame before the burst starts.
        h.state.toast("hi", ToastLevel::Info);
        assert!(h.state.dirty && !h.state.wheel_only_dirty);
        let before = h.draws;
        for _ in 0..500 {
            h.mouse(MouseEventKind::ScrollDown, req);
        }
        assert_eq!(h.draws, before + 1, "one refresh, not one per wheel");
        assert!(h.state.wheel_only_dirty);
    }

    #[test]
    fn batches_cap_ordinary_events_and_wheel_floods_separately() {
        let mut b = Batch::default();
        assert!((1..MAX_BATCH).all(|_| !b.note(false)));
        assert!(b.note(false));
        let mut b = Batch::default();
        assert!((1..MAX_WHEEL_BATCH).all(|_| !b.note(true)));
        assert!(b.note(true));
    }

    #[test]
    fn mouse_moves_do_not_dirty_state() {
        let mut h = Harness::new();
        h.mouse(MouseEventKind::Moved, (60, 30));
        assert!(!h.state.dirty);
        h.mouse(MouseEventKind::Moved, (60, 31));
        assert!(!h.state.dirty);
    }

    #[test]
    fn key_release_does_nothing() {
        let mut h = Harness::new();
        h.event(Event::Key(KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            KeyEventKind::Release,
            KeyEventState::empty(),
        )));
        assert!(h.state.overlay.is_none());
        assert!(!h.state.dirty);
    }

    #[test]
    fn focus_and_paste_are_recorded() {
        let mut h = Harness::new();
        h.event(Event::FocusLost);
        assert!(!h.state.focused);
        h.event(Event::FocusGained);
        assert!(h.state.focused);
        h.event(Event::Paste("é".repeat(10_000)));
        assert!(h.state.dirty);
    }

    fn config_from(config: &str, keymap: &str) -> Result<Config, crate::config::ConfigError> {
        crate::config::from_sources(
            std::path::Path::new("/nonexistent/hexe-test"),
            &crate::config::Sources {
                config: Some(config.to_owned()),
                keymap: Some(keymap.to_owned()),
                theme: None,
            },
        )
    }

    #[test]
    fn state_starts_from_the_loaded_config() {
        let config = match config_from(
            "[proxy]\nlisten = \"127.0.0.1:9090\"\nintercept_on_start = true\n[mouse]\nscroll_lines = 7\n",
            "",
        ) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let s = AppState::from_config(&config);
        assert_eq!(s.proxy.listener, "127.0.0.1:9090");
        assert!(s.proxy.intercept);
        assert_eq!(s.mouse.scroll_lines, 7);
    }

    /// QA-2701: plugins' user stores follow `--data-dir` (the directory
    /// the session start carries), never the platform folder on their own.
    #[test]
    fn plugin_user_stores_follow_the_data_dir() {
        let config = match config_from("", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let dir = Path::new("/tmp/qa-2631/data");
        let options = engine_options(&config, None, Some(dir));
        assert_eq!(options.data_dir.as_deref(), Some(dir));
        // No data directory: no user stores on disk at all.
        assert_eq!(engine_options(&config, None, None).data_dir, None);
    }

    #[test]
    fn config_dir_is_shown_with_a_tilde_for_home() {
        use std::path::Path;
        let home = Some(Path::new("/home/ana"));
        assert_eq!(
            display_dir(Path::new("/home/ana/.config/hexe"), home),
            "~/.config/hexe"
        );
        assert_eq!(display_dir(Path::new("/home/ana"), home), "~");
        assert_eq!(
            display_dir(Path::new("/home/anabel/x"), home),
            "/home/anabel/x"
        );
        assert_eq!(display_dir(Path::new("/etc/hexe"), None), "/etc/hexe");
        assert_eq!(display_dir(Path::new(""), home), NO_CONFIG_DIR);
        assert_eq!(
            display_dir(Path::new("/x"), Some(Path::new(""))),
            "/x",
            "an empty home matches nothing"
        );
    }

    #[test]
    fn empty_states_show_the_configured_listener() {
        let config = match config_from("[proxy]\nlisten = \"10.1.2.3:9999\"\n", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut h = Harness::new();
        h.state = AppState::from_config(&config);
        h.draw();
        let s = screen(&h);
        assert!(s.contains("or point your own at 10.1.2.3:9999"), "{s}");
        assert!(!s.contains("8080"), "{s}");
    }

    #[test]
    fn a_stopped_proxy_advertises_no_address_in_either_shell() {
        // CQ-3: `Proxy stopped (port in use)` in the status bar, and the
        // Traffic empty state still said `or point your own at
        // 127.0.0.1:8080` — a port another hexe (or program) owned.
        for shell in ["classic", "lens"] {
            let toml = format!("[proxy]\nlisten = \"10.1.2.3:9999\"\n[ui]\nshell = \"{shell}\"\n");
            let config = match config_from(&toml, "") {
                Ok(c) => c,
                Err(e) => panic!("{e}"),
            };
            let mut h = Harness::sized(80, 24);
            h.state = AppState::from_config(&config);
            h.state
                .handle_notice(EngineNotice::Listener(ListenerState::Stopped {
                    addr: std::net::SocketAddr::from(([10, 1, 2, 3], 9999)),
                    reason: "port in use".to_owned(),
                }));
            h.draw();
            let s = screen(&h);
            assert!(s.contains("Proxy stopped · port in use"), "{shell}: {s}");
            assert!(
                s.contains("hexe is not listening on 10.1.2.3:9999"),
                "{shell}: {s}"
            );
            assert!(
                s.contains("Settings › Proxy › Listen address changes the port"),
                "{shell}: {s}"
            );
            assert!(s.contains("Port 0 picks a free port"), "{shell}: {s}");
            assert!(s.contains("palette: Restart proxy retries"), "{shell}: {s}");
            assert!(!s.contains("point your own at"), "{shell}: {s}");
            assert!(!s.contains("/cert"), "{shell}: {s}");
            // Other empty states name no address either.
            let values = h.state.values();
            assert_eq!(values.get("proxy.listener"), Some(tools::LISTENER_STOPPED));
            assert_eq!(values.get("proxy.cert_url"), Some(tools::CERT_URL_STOPPED));
            // A retry on the same address: still none named until it is
            // bound (the port may still be taken).
            h.state
                .handle_notice(EngineNotice::Listener(ListenerState::Starting(
                    std::net::SocketAddr::from(([10, 1, 2, 3], 9999)),
                )));
            h.draw();
            let s = screen(&h);
            assert!(s.contains("Proxy stopped · starting again"), "{shell}: {s}");
            assert!(!s.contains("point your own at"), "{shell}: {s}");
            // Running again: the bound address is back.
            h.state
                .handle_notice(EngineNotice::Listener(ListenerState::Running(
                    std::net::SocketAddr::from(([10, 1, 2, 3], 4242)),
                )));
            h.draw();
            let s = screen(&h);
            assert!(
                s.contains("or point your own at 10.1.2.3:4242"),
                "{shell}: {s}"
            );
        }
    }

    /// [LEFTBAR] Collapsing the panel writes `[layout.shell]`; its reload
    /// says nothing, a reload that changes more still does.
    #[test]
    fn a_reload_of_only_the_layout_is_quiet() {
        let mut h = Harness::new();
        for (text, toast) in [
            ("[mouse]\nscroll_lines = 1\n", true),
            (
                "[mouse]\nscroll_lines = 1\n[layout.shell]\nrail_width = 30\n",
                false,
            ),
            (
                "[mouse]\nscroll_lines = 2\n[layout.shell]\nrail_width = 31\n",
                true,
            ),
        ] {
            h.state.toast = None;
            let config = config_from(text, "").unwrap_or_else(|e| panic!("{e}"));
            h.state
                .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(config)));
            assert_eq!(h.state.toast.is_some(), toast, "{text}");
        }
    }

    #[test]
    fn reloaded_config_swaps_keymap_mouse_and_labels() {
        let mut h = Harness::new();
        let config = match config_from(
            "[mouse]\ndouble_click_ms = 900\nscroll_lines = 1\n[ui]\nkey_labels = \"produced\"\n",
            "[global]\n\"app.quit\" = \"ctrl+x\"\n",
        ) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let clicks = h
            .state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(config)));
        assert_eq!(
            clicks.map(|c| c.interval),
            Some(std::time::Duration::from_millis(900))
        );
        assert_eq!(h.state.mouse.scroll_lines, 1);
        assert_eq!(h.state.key_labels, KeyLabels::Produced);
        assert_eq!(h.toast(), "Config reloaded");
        // The new binding is live; the old one is gone.
        h.ctrl('q');
        assert!(h.state.overlay.is_none());
        h.ctrl('x');
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
    }

    /// AP6: the built-in model keys are applied on reload (at the next
    /// prompt), without a restart.
    #[test]
    fn reloaded_config_updates_the_driver_setup() {
        let mut h = Harness::new();
        assert!(h.state.driver_setup.endpoint.is_none());
        let config = match config_from(
            "[apprentice]\nendpoint = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen\"\nanswer_timeout_secs = 300\n",
            "",
        ) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        h.state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(config)));
        let d = &h.state.driver_setup;
        assert_eq!(
            d.endpoint.as_ref().map(|e| e.label()),
            Some("127.0.0.1:11434".into())
        );
        assert_eq!(d.model.as_deref(), Some("qwen"));
        assert_eq!(
            d.budgets.answer_timeout,
            std::time::Duration::from_secs(300)
        );
    }

    fn screen(h: &Harness) -> String {
        let buf = h.term.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn reload_mid_palette_keeps_it_open_and_relabels_live() {
        let mut h = Harness::new();
        h.ctrl('p');
        h.typed("quit");
        let config = match config_from(
            "",
            "[global]\n\"app.quit\" = \"ctrl+x\"\n\"app.palette\" = \"f3\"\n",
        ) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        h.state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(config)));
        let Some(Overlay::Palette(p)) = &h.state.overlay else {
            panic!("reload closed the palette");
        };
        assert_eq!(p.query, "quit");
        h.state.toast = None;
        h.draw();
        let s = screen(&h);
        let bottom = s.lines().last().unwrap_or_default().to_owned();
        // R15: the open palette has no palette hint, old or new.
        assert!(bottom.contains("Esc close"), "{bottom}");
        assert!(!bottom.contains("^P") && !bottom.contains("F3"), "{bottom}");
        assert!(!s.contains("Ctrl+Q"), "stale label:\n{s}");
        assert!(s.contains("Ctrl+X"), "palette row relabelled:\n{s}");
        // The old toggle chord is plain input now; the new one closes.
        h.ctrl('p');
        assert!(h.state.overlay.is_some());
        h.plain(KeyCode::F(3));
        assert!(h.state.overlay.is_none());
        // Hints drop the old chords too.
        h.state.toast = None;
        h.draw();
        let bottom = screen(&h).lines().last().unwrap_or_default().to_owned();
        assert!(!bottom.contains("^Q") && !bottom.contains("^P"), "{bottom}");
        assert!(bottom.ends_with("F3 palette · Space menu "), "{bottom}");
    }

    /// Shell spec section 8 (B7 fix round): a destructive dialog opened
    /// from the history names and binds its trigger chord; Enter keeps.
    #[test]
    fn a_destructive_dialog_binds_its_trigger_chord() {
        use crate::keymap::chord::Key;
        use crate::keymap::{KeyChord, Mods};
        use crate::tools::proxy::actions::HistoryAction;
        let open = |h: &mut Harness| {
            let d = Dialog::destructive(
                ToolId::Proxy,
                "Delete history item?",
                vec!["#1 GET /".into()],
                ("deletes", "keeps it"),
                "Delete",
                Action::History(HistoryAction::Delete),
            );
            h.state
                .run_requests(vec![AppRequest::Confirm(Box::new(d))], 0);
        };
        let mut h = Harness::new();
        open(&mut h);
        let Some(Overlay::Dialog(d)) = &h.state.overlay else {
            panic!("the dialog opens");
        };
        assert!(
            d.keys.ends_with(" or Y deletes · Esc keeps it"),
            "{}",
            d.keys
        );
        assert!(!d.trigger_chords.is_empty());
        let mut copy = d.clone();
        assert_eq!(
            copy.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Delete))),
            dialog::Outcome::Confirmed(dialog::Purpose::Tool(ToolId::Proxy))
        );
        assert_eq!(copy.handle(&Action::Confirm), dialog::Outcome::Cancelled);
        h.plain(KeyCode::Delete);
        assert!(h.state.overlay.is_none(), "Del again answers it");
    }

    /// A tool that records the dialog answers it gets.
    #[derive(Debug)]
    struct Answers {
        panes: crate::tools::PaneSet,
        got: std::rc::Rc<std::cell::RefCell<Vec<(DialogId, bool)>>>,
    }

    const ANSWERS_PANES: &[crate::tools::PaneSpec] = &[crate::tools::PaneSpec {
        title: "Answers",
        context: crate::keymap::Context::List,
        empty: &["answers"],
        hints: &[],
    }];

    impl ToolView for Answers {
        fn tree(&self) -> crate::dispatch::LensTree {
            // ST6.2: a test probe's tree stands for its pane chain.
            crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
        }

        fn id(&self) -> ToolId {
            ToolId::Logger
        }

        fn panes(&self) -> &crate::tools::PaneSet {
            &self.panes
        }

        fn panes_mut(&mut self) -> &mut crate::tools::PaneSet {
            &mut self.panes
        }

        crate::tools::modal_self!();
    }

    impl crate::tools::Modal for Answers {
        fn on_dialog(&mut self, id: DialogId, confirmed: bool, _cx: &mut ToolCx) {
            self.got.borrow_mut().push((id, confirmed));
        }
    }

    /// F4 review: answers are routed by dialog id. A `Confirm` that cannot
    /// be shown (another overlay is open) is answered "no" at once with its
    /// own id; a deferred one and a later one, answered out of order, each
    /// carry their own id back.
    #[test]
    fn dialog_answers_carry_the_dialog_id() {
        let mut h = Harness::new();
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        h.state.tools[ToolId::Logger.index()] = Box::new(Answers {
            panes: crate::tools::PaneSet::new(ANSWERS_PANES, crate::tools::Split::Rows(&[100])),
            got: got.clone(),
        });
        let ask = |title: &str| {
            Dialog::confirm(
                ToolId::Logger,
                title.to_owned(),
                vec!["x".into()],
                "Enter does it · Esc keeps".into(),
                "Do it",
                false,
            )
        };
        let (dropped, deferred, shown) = (ask("dropped"), ask("deferred"), ask("shown"));
        assert!(dropped.id != deferred.id && deferred.id != shown.id);
        h.state.apply(Action::CommandPalette);
        assert!(matches!(h.state.overlay, Some(Overlay::Palette(_))));
        h.state.run_requests(
            vec![
                AppRequest::ConfirmWhenFree(Box::new(deferred.clone())),
                AppRequest::Confirm(Box::new(dropped.clone())),
            ],
            0,
        );
        assert_eq!(*got.borrow(), [(dropped.id, false)], "not shown: no");
        assert_eq!(h.state.deferred.len(), 1);
        // The palette closes; the deferred dialog opens. A Confirm asked
        // now is dropped as well, and the open dialog keeps its own id.
        h.state.apply(Action::Cancel);
        h.state
            .run_requests(vec![AppRequest::Confirm(Box::new(shown.clone()))], 0);
        assert_eq!(got.borrow().last(), Some(&(shown.id, false)));
        h.state.apply(Action::Confirm);
        assert_eq!(got.borrow().last(), Some(&(deferred.id, true)));
        assert!(h.state.overlay.is_none());
        assert_eq!(got.borrow().len(), 3);
    }

    #[test]
    fn reload_mid_dialog_keeps_it_trapping() {
        let mut h = Harness::new();
        h.ctrl('q');
        let config = match config_from("", "[global]\n\"app.quit\" = \"ctrl+x\"\n") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        h.state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(config)));
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
        h.key(KeyCode::Char('.'), KeyModifiers::ALT);
        assert_eq!(h.state.active, ToolId::Proxy.tab(), "still trapped");
        h.ctrl('x');
        assert!(h.state.should_quit, "the new quit chord confirms");
    }

    #[test]
    fn failed_reload_is_shown_and_changes_nothing() {
        let mut h = Harness::new();
        let err = match config_from("[mouse\n", "") {
            Ok(_) => panic!("bad TOML loaded"),
            Err(e) => e,
        };
        let before = h.state.mouse;
        assert_eq!(h.state.handle_config_event(ConfigEvent::Error(err)), None);
        assert!(
            h.toast().starts_with("Config not reloaded:"),
            "{}",
            h.toast()
        );
        assert_eq!(h.state.mouse, before);
        h.ctrl('q');
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
    }

    /// A6: `[ui] theme`/`color` and `theme.toml` rebuild the theme on
    /// (re)load; a late background answer re-themes `auto`; a user theme
    /// that breaks a contrast target warns instead of `Config reloaded`.
    #[test]
    fn theme_follows_config_reload_and_the_background_probe() {
        use crate::theme::{Depth, Variant};
        let mut h = Harness::new();
        let load = |config: &str, theme: Option<&str>| {
            crate::config::from_sources(
                std::path::Path::new("/nonexistent/hexe-test"),
                &crate::config::Sources {
                    config: Some(config.to_owned()),
                    keymap: None,
                    theme: theme.map(str::to_owned),
                },
            )
        };
        let Ok(c) = load("[ui]\ntheme = \"light\"\ncolor = \"truecolor\"\n", None) else {
            panic!("config");
        };
        let _ = h
            .state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(c)));
        // No `[ui] shell`: the default, lens (U7).
        let lens = crate::shell::Shell::Lens;
        assert_eq!(h.state.theme, Theme::light().with_shell(lens));
        assert_eq!(h.toast(), "Config reloaded");

        let Ok(c) = load("[ui]\ntheme = \"auto\"\ncolor = \"256\"\n", None) else {
            panic!("config");
        };
        let _ = h
            .state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(c)));
        assert_eq!(
            h.state.theme,
            Theme::builtin(Variant::Dark, Depth::C256).with_shell(lens)
        );
        h.state.dirty = false;
        h.state
            .set_background(crate::theme::color::Rgb(0xff, 0xff, 0xff));
        assert_eq!(
            h.state.theme,
            Theme::builtin(Variant::Light, Depth::C256).with_shell(lens)
        );
        assert!(h.state.dirty, "re-theme redraws");

        let Ok(c) = load(
            "[ui]\ntheme = \"dark\"\ncolor = \"truecolor\"\n",
            Some("[ui]\ntext = \"#202020\"\n"),
        ) else {
            panic!("config");
        };
        let _ = h
            .state
            .handle_config_event(ConfigEvent::Reloaded(std::sync::Arc::new(c)));
        let t = h.toast();
        assert!(t.starts_with("Theme: text on bg has contrast"), "{t}");
    }

    /// A6 review: a theme hot reload while an overlay is open re-themes the
    /// overlay in place (nothing caches styles) and leaves it open.
    #[test]
    fn theme_reload_under_an_open_overlay_rethemes_it_live() {
        let load = |theme: &str| {
            crate::config::from_sources(
                std::path::Path::new("/nonexistent/hexe-test"),
                &crate::config::Sources {
                    config: Some("[ui]\ntheme = \"dark\"\ncolor = \"truecolor\"\n".to_owned()),
                    keymap: None,
                    theme: Some(theme.to_owned()),
                },
            )
            .map(std::sync::Arc::new)
        };
        // More cells than the tab and status bars (2 rows of 120): the
        // overlay's body is painted in it too.
        let has_bg = |h: &Harness, c: ratatui::style::Color| {
            h.term
                .backend()
                .buffer()
                .content()
                .iter()
                .filter(|cell| cell.bg == c)
                .count()
                > 2 * 120
        };
        let surface = ratatui::style::Color::Rgb(0x12, 0x34, 0x56);
        for open in ["palette", "dialog"] {
            let mut h = Harness::new();
            match open {
                "palette" => {
                    h.ctrl('p');
                    h.typed("quit");
                }
                _ => h.ctrl('q'),
            }
            h.draw();
            assert!(!has_bg(&h, surface));
            let Ok(c) = load("[ui]\nsurface = \"#123456\"\n") else {
                panic!("theme.toml");
            };
            let _ = h.state.handle_config_event(ConfigEvent::Reloaded(c));
            match (open, &h.state.overlay) {
                ("palette", Some(Overlay::Palette(p))) => assert_eq!(p.query, "quit"),
                ("dialog", Some(Overlay::Dialog(_))) => {}
                (_, other) => panic!("{open}: reload changed the overlay: {other:?}"),
            }
            assert!(h.state.dirty, "{open}: re-theme redraws");
            h.draw();
            assert!(
                has_bg(&h, surface),
                "{open}: overlay drawn in the new theme"
            );
            // A broken theme.toml on reload keeps the current theme.
            let Err(e) = load("[ui]\nsurface = \"#12345\"\n") else {
                panic!("bad colour loaded");
            };
            let _ = h.state.handle_config_event(ConfigEvent::Error(e));
            h.draw();
            assert!(has_bg(&h, surface), "{open}: kept after a failed reload");
            assert!(h.state.overlay.is_some(), "{open}: still open");
        }
    }

    #[test]
    fn config_warnings_become_one_toast() {
        let mut h = Harness::new();
        let config = match config_from("[nope]\nx = 1\n[also_nope]\ny = 2\n", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        assert!(!config.warnings.is_empty(), "unknown tables should warn");
        let _ = h.state.apply_config(&config);
        let t = h.toast();
        assert!(t.starts_with("Config: "), "{t}");
        assert_eq!(
            h.state.toast.as_ref().map(|t| t.level),
            Some(ToastLevel::Warn)
        );
    }

    /// CQ-19: an ignored `[render] cell_px` is a config warning like any
    /// other, and the start's own hints (`Temporary · …`, `Opened project
    /// …`) do not replace its toast: it was only in the log file.
    #[test]
    fn an_ignored_cell_px_stays_on_screen_at_start_cq19() {
        for bad in [
            "\"lol\"",
            "[0, 0]",
            "[65, 65]",
            "[-1, 8]",
            "[8]",
            "[8, 16, 32]",
            "[1.5, 2.5]",
        ] {
            for (temporary, switched) in [(true, false), (false, true)] {
                let config = match config_from(&format!("[render]\ncell_px = {bad}\n"), "") {
                    Ok(c) => c,
                    Err(e) => panic!("{bad}: {e}"),
                };
                // As `run` does: the config, then the project.
                let mut state = AppState::from_config(&config);
                state.start_project(
                    crate::project::ProjectInfo {
                        name: "engagement".into(),
                        temporary,
                        ..Default::default()
                    },
                    switched,
                );
                let toast = state.toast.as_ref().map(|t| (t.text.clone(), t.level));
                let Some((text, level)) = toast else {
                    panic!("{bad}: nothing on screen");
                };
                assert!(text.starts_with("Config: "), "{bad}: {text}");
                assert!(text.contains("[render] cell_px"), "{bad}: {text}");
                assert!(text.contains("ignored; use \"auto\""), "{bad}: {text}");
                // What was ignored is said within the first 60 cells.
                let said = text.find("ignored").map(|i| crate::ui::width(&text[..i]));
                assert!(said.is_some_and(|w| w < 60), "{bad}: {text}");
                assert_eq!(level, ToastLevel::Warn, "{bad}");
            }
        }
        // Without a warning the hint shows as before (UX-03-01 #3: as the
        // muted start-up note, not a toast).
        let config = match config_from("", "") {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut state = AppState::from_config(&config);
        state.start_project(
            crate::project::ProjectInfo {
                temporary: true,
                ..Default::default()
            },
            false,
        );
        assert!(state.toast.is_none());
        assert_eq!(
            state.start_note.as_ref().map(|(t, _)| t.as_str()),
            Some(TEMPORARY_HINT)
        );
    }

    #[test]
    fn every_chain_the_ui_produces_is_known() {
        let mut h = Harness::new();
        let mut seen = Vec::new();
        for t in tools::FIRST_BUILTIN_SLOT..h.state.tools.len() {
            h.state.apply(Action::SelectTab(TabId(t as u32)));
            for _ in 0..h.state.tools[t].panes().specs().len() {
                seen.push(h.state.chain());
                h.state.apply(Action::FocusNext);
            }
        }
        h.state.apply(Action::CommandPalette);
        seen.push(h.state.chain());
        h.state.apply(Action::Quit);
        seen.push(h.state.chain());
        for chain in seen {
            assert!(
                KNOWN_CHAINS.contains(&chain.as_slice()),
                "{chain:?} missing from KNOWN_CHAINS"
            );
        }
    }

    /// A stream with crossterm `EventStream`'s waker contract: only the
    /// waker of the first pending poll is kept until it has been woken.
    #[derive(Clone, Default)]
    struct OnceWakerStream(std::sync::Arc<std::sync::Mutex<(Vec<u32>, Option<std::task::Waker>)>>);

    impl OnceWakerStream {
        fn push(&self, item: u32) {
            let waker = match self.0.lock() {
                Ok(mut g) => {
                    g.0.push(item);
                    g.1.take()
                }
                Err(e) => panic!("{e}"),
            };
            if let Some(w) = waker {
                w.wake();
            }
        }
    }

    impl Stream for OnceWakerStream {
        type Item = u32;
        fn poll_next(
            self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> Poll<Option<u32>> {
            let mut g = match self.0.lock() {
                Ok(g) => g,
                Err(e) => panic!("{e}"),
            };
            if !g.0.is_empty() {
                return Poll::Ready(Some(g.0.remove(0)));
            }
            if g.1.is_none() {
                g.1 = Some(cx.waker().clone());
            }
            Poll::Pending
        }
    }

    /// Regression (QA A4 review #1): draining a burst with `now_or_never`
    /// left a no-op waker in crossterm's `EventStream`, so the next key was
    /// never delivered and the UI froze after the first keypress.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn draining_a_burst_keeps_the_input_wakeup() {
        use std::time::Duration;
        let late_push = |s: &OnceWakerStream, item| {
            let s = s.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                s.push(item);
            })
        };

        // The mock reproduces the bug with a no-op waker...
        let mut broken = OnceWakerStream::default();
        assert_eq!(futures::FutureExt::now_or_never(broken.next()), None);
        let t = late_push(&broken, 1);
        // (Not `timeout`: it polls the inner future once more at the
        // deadline, which would find the item without any wake-up.)
        let lost = tokio::select! {
            biased;
            () = tokio::time::sleep(Duration::from_millis(300)) => true,
            _ = broken.next() => false,
        };
        assert!(lost, "mock should lose the wake-up");
        let _ = t.join();

        // ...and `try_next` keeps the task's waker, so the event arrives.
        let mut events = OnceWakerStream::default();
        events.push(1);
        assert_eq!(try_next(&mut events).await, Some(Some(1)));
        assert_eq!(try_next(&mut events).await, None);
        let t = late_push(&events, 2);
        let got = tokio::time::timeout(Duration::from_secs(5), events.next()).await;
        assert_eq!(got, Ok(Some(2)));
        let _ = t.join();
    }

    /// QA-154: an Enter queued right behind a shrink, before any redraw,
    /// is judged against the new size: a review dialog that no longer
    /// fits is not confirmed. Without a frame at all it is not either.
    #[test]
    fn a_review_dialog_is_judged_against_the_size_of_the_resize() {
        let review = || {
            let mut d = Dialog::confirm(
                crate::tools::ToolId::Tools,
                "Run nmap?".to_owned(),
                vec![
                    "nmap -sV 10.0.0.7".to_owned(),
                    "In scope: 10.0.0.7".to_owned(),
                ],
                "Enter runs it · Esc cancels".to_owned(),
                "Run",
                false,
            );
            d.paragraphs = true;
            d.review = true;
            d
        };
        let mut h = Harness::sized(120, 40);
        h.draw();
        h.state.show_dialog(review());
        h.state.apply(Action::Resize {
            width: 20,
            height: 8,
        });
        h.state.apply(Action::Confirm);
        assert!(
            matches!(h.state.overlay, Some(Overlay::Dialog(_))),
            "not confirmed"
        );
        h.state.apply(Action::Resize {
            width: 120,
            height: 40,
        });
        h.state.apply(Action::Confirm);
        assert!(h.state.overlay.is_none(), "confirmed once it fits");
        // Nothing drawn yet: the size is unknown, so it does not confirm.
        let mut h = Harness::sized(120, 40);
        h.state.screen = None;
        h.state.show_dialog(review());
        h.state.apply(Action::Confirm);
        assert!(matches!(h.state.overlay, Some(Overlay::Dialog(_))));
        h.state.apply(Action::Cancel);
        assert!(h.state.overlay.is_none(), "Esc always answers");
    }

    #[test]
    fn resize_redraws_and_tiny_sizes_do_not_panic() {
        let mut h = Harness::sized(20, 8);
        h.event(Event::Resize(20, 8));
        assert!(h.state.dirty);
        h.draw();
        h.ctrl('q');
        h.draw();
        h.press((1, 1));
    }

    /// QA-2771: while the "terminal too small" notice is up and nothing is
    /// open, M-v does not open the views menu behind the notice and M-t
    /// does nothing. Quit, which the notice names, still asks, and the
    /// drawn dialog takes its keys.
    #[test]
    fn keys_do_not_act_behind_the_too_small_notice() {
        let mut h = Harness::sized(50, 10);
        assert!(h.state.screen_too_small(), "the notice is up");
        let tab = h.state.active;
        h.key(KeyCode::Char('v'), KeyModifiers::ALT);
        h.key(KeyCode::Char('t'), KeyModifiers::ALT);
        assert!(
            h.state.overlay.is_none(),
            "a key opened an overlay behind the notice: {:?}",
            h.state.overlay
        );
        assert_eq!(h.state.active, tab, "a key acted behind the notice");
        // Quit still works: the quit confirm is a dialog, drawn even now.
        h.ctrl('q');
        assert!(
            matches!(h.state.overlay, Some(Overlay::Dialog(_))),
            "Quit still asks: {:?}",
            h.state.overlay
        );
        h.plain(KeyCode::Esc);
        assert!(h.state.overlay.is_none(), "the dialog takes its keys");
    }

    /// QA-MENU-3: a menu hidden behind the notice runs nothing (its lit row
    /// is not on the screen); Esc still closes it, a palette too.
    #[test]
    fn enter_runs_nothing_in_a_menu_behind_the_too_small_notice() {
        for (key, mods) in [('v', KeyModifiers::ALT), ('p', KeyModifiers::CONTROL)] {
            let mut h = Harness::sized(80, 24);
            h.key(KeyCode::Char(key), mods);
            assert!(h.state.overlay.is_some(), "{key}: it is open");
            h.term.backend_mut().resize(50, 10);
            h.event(Event::Resize(50, 10));
            h.draw();
            assert!(h.state.screen_too_small(), "the notice is up");
            let tab = h.state.active;
            for code in [KeyCode::Down, KeyCode::Enter] {
                h.plain(code);
            }
            assert!(h.state.menu_runs.is_empty(), "{:?}", h.state.menu_runs);
            assert!(h.state.overlay.is_some(), "{key}: it is still open");
            assert_eq!(h.state.active, tab);
            h.plain(KeyCode::Esc);
            assert!(h.state.overlay.is_none(), "{key}: Esc closes it");
        }
    }

    /// Audit D2: the measured cell wins over `[render] cell_px`, and the
    /// resolved cell is what image encoding and Chromium's viewport use;
    /// a `cell_px` far from it is said once, naming the measured value.
    #[test]
    fn the_measured_cell_reaches_images_and_chromium() {
        use crate::render_view::image::{target_px, ImageKey};
        let mut h = Harness::sized(80, 24);
        h.state.render.cell_px = Some((64, 64));
        let reply = GraphicsReplies {
            kitty: true,
            cell: Some((10, 20)),
            ..GraphicsReplies::default()
        };
        h.state.set_graphics(Some(reply));
        assert_eq!(h.state.graphics.cell, (10, 20));
        assert_eq!(h.state.graphics.cell_source, "reported");
        // `push_render` hands this env to the engine; Chromium's `auto`
        // viewport is pane cells × `cell_px.0`.
        assert_eq!(h.state.graphics.env().cell_px, (10, 20));
        let mode = h.state.image_cx().mode;
        let key = ImageKey {
            id: 1,
            cols: 10,
            rows: 5,
            mode,
            crop: None,
            clip: None,
        };
        assert_eq!(target_px(&key), (100, 100));
        // The mismatch is said once, with the measured value.
        let toast = h.state.toast.as_ref().map(|t| t.text.clone());
        assert_eq!(
            toast.as_deref(),
            Some("cell_px 64×64 ignored · terminal says 10×20")
        );
        let shown = h.state.toasts_shown;
        h.state.set_graphics(Some(reply));
        h.state.size_reported(
            &[terminal::decode::SizeReport::Cell {
                width: 10,
                height: 20,
            }],
            Some((80, 24)),
        );
        assert_eq!(h.state.toasts_shown, shown, "one toast per value");
        // Nothing measured: `cell_px` is the fallback (no toast).
        h.state.set_graphics(Some(GraphicsReplies::default()));
        assert_eq!(h.state.graphics.cell, (64, 64));
        assert_eq!(h.state.graphics.cell_source, "[render] cell_px");
        assert_eq!(h.state.toasts_shown, shown);
        // A close value is not a mismatch.
        let mut h = Harness::sized(80, 24);
        h.state.render.cell_px = Some((10, 21));
        h.state.set_graphics(Some(reply));
        assert_eq!(h.state.graphics.cell, (10, 20));
        assert!(h.state.toast.is_none());
        // Auto: the reply.
        h.state.render.cell_px = None;
        h.state.set_graphics(Some(GraphicsReplies {
            cell: Some((10, 20)),
            ..GraphicsReplies::default()
        }));
        assert_eq!(h.state.graphics.cell, (10, 20));
    }

    /// Audit D2 (foot scrolled its whole screen): with `cell_px` far too
    /// large, a Sixel picture is still encoded for the measured cell, so
    /// it is never wider than its rect or taller than its rows.
    #[test]
    fn a_sixel_picture_never_outgrows_its_cells() {
        use crate::render_view::image::{encode, ImageKey};
        use hexe_core::render::{GraphicsProtocol as G, PixelPage};
        let mut h = Harness::sized(80, 24);
        h.state.render.cell_px = Some((64, 64));
        h.state.render.graphics = crate::config::render::GraphicsChoice::Fixed(G::Sixel);
        h.state.set_graphics(Some(GraphicsReplies {
            sixel: true,
            cell: Some((8, 16)),
            ..GraphicsReplies::default()
        }));
        let page = PixelPage {
            id: 9,
            width: 300,
            height: 200,
            rgba: vec![200; 300 * 200 * 4],
            format: "PNG",
            source: (300, 200),
            text_not_drawn: false,
            page: None,
        };
        let (cols, rows) = (30u16, 7u16);
        let key = ImageKey {
            id: 9,
            cols,
            rows,
            mode: h.state.image_cx().mode,
            crop: None,
            clip: None,
        };
        let enc = encode(&page, &key);
        let seq = String::from_utf8(enc.escape.expect("a Sixel escape")).unwrap();
        // Raster attributes: `"1;1;<width>;<height>`.
        let raster = seq.split('"').nth(1).unwrap();
        let mut nums = raster
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse::<u32>().ok());
        let (_, _, w, hh) = (nums.next(), nums.next(), nums.next(), nums.next());
        assert_eq!((w, hh), (Some(240), Some(112)), "cols × 8, rows × 16");
        // The data has no more bands than the height needs.
        let bands = seq.matches('-').count() + 1;
        assert!(bands * 6 < 112 + 6, "{bands} bands");
    }

    /// Audit D2: a resize asks for a new measurement; the answers (through
    /// the input reader) and the tty's pixels replace the old cell, and a
    /// stale window size is never divided by the new cell count.
    #[test]
    fn a_resize_measures_the_cell_again() {
        use terminal::decode::SizeReport;
        let mut h = Harness::sized(80, 24);
        assert!(!h.state.answers_size_queries(), "not probed: never asked");
        h.state.set_graphics(Some(GraphicsReplies {
            kitty: true,
            cell: Some((10, 20)),
            ..GraphicsReplies::default()
        }));
        assert!(h.state.answers_size_queries());
        assert!(!h.state.take_remeasure());
        h.state.apply(Action::Resize {
            width: 100,
            height: 30,
        });
        assert!(h.state.take_remeasure(), "the loop asks again");
        assert!(!h.state.take_remeasure());
        // Run 4, R4-6: the loop marks the cell pending once it asked; the
        // answer ends that (iTerm2 pictures keep their aspect again).
        h.state.cell_pending = true;
        // The font grew with the resize: the new reply is used.
        h.state.size_reported(
            &[SizeReport::Cell {
                width: 16,
                height: 32,
            }],
            Some((100, 30)),
        );
        assert_eq!(h.state.graphics.cell, (16, 32));
        assert_eq!(h.state.image_cx().mode.cell, (16, 32));
        assert!(!h.state.cell_pending);
        // Run 5, R5-2: a new cell clears the terminal before the next
        // frame (once); the same cell reported again does not.
        assert!(h.state.take_clear_screen(), "the cell changed");
        assert!(!h.state.take_clear_screen());
        h.state.size_reported(
            &[SizeReport::Cell {
                width: 16,
                height: 32,
            }],
            Some((100, 30)),
        );
        assert!(!h.state.take_clear_screen(), "same cell");
        // A terminal that only reports its window: divided by the cells
        // it had when it answered, also after a later resize.
        let mut h = Harness::sized(80, 24);
        h.state.set_graphics(Some(GraphicsReplies::default()));
        h.state.window_cells = Some((80, 24));
        h.state.graphics_replies = Some(GraphicsReplies {
            window: Some((800, 480)),
            ..GraphicsReplies::default()
        });
        h.state.refresh_graphics();
        assert_eq!(h.state.graphics.cell, (10, 20));
        h.state.apply(Action::Resize {
            width: 160,
            height: 48,
        });
        h.state.set_tty_pixels(None, Some((160, 48)));
        h.state.refresh_graphics();
        assert_eq!(h.state.graphics.cell, (10, 20), "not 800 ÷ 160");
        h.state.size_reported(
            &[SizeReport::Window {
                width: 1920,
                height: 960,
            }],
            Some((160, 48)),
        );
        assert_eq!(
            (h.state.graphics.cell, h.state.graphics.cell_source),
            ((12, 20), "window")
        );
        // No reply at all: the tty's own pixels, re-read on resize.
        let mut h = Harness::sized(80, 24);
        h.state.set_graphics(Some(GraphicsReplies::default()));
        h.state.set_tty_pixels(Some((640, 384)), Some((80, 24)));
        assert_eq!(
            (h.state.graphics.cell, h.state.graphics.cell_source),
            ((8, 16), "tty")
        );
        h.state.set_tty_pixels(Some((1600, 768)), Some((80, 24)));
        assert_eq!(h.state.graphics.cell, (20, 32));
        // Unasked reports change nothing.
        let mut h = Harness::sized(80, 24);
        h.state.size_reported(
            &[SizeReport::Cell {
                width: 16,
                height: 32,
            }],
            None,
        );
        assert_eq!(h.state.graphics_replies, None);
    }

    /// R3: the image palette commands switch this session only, say so in
    /// a short toast, and the backend note follows the build and tmux.
    #[test]
    fn image_commands_switch_the_session() {
        use crate::config::render::GraphicsChoice;
        use crate::render_view::image::{
            ImageBackend, NEEDS_PASSTHROUGH, NOT_COMPILED, RATATUI_IMAGE_COMPILED,
        };
        use crate::render_view::RenderCmd;
        use hexe_core::render::GraphicsProtocol as G;
        let mut h = Harness::new();
        h.state.apply(Action::Render(RenderCmd::NextImageProtocol));
        assert_eq!(
            h.state.protocol_session,
            Some(GraphicsChoice::Fixed(G::Kitty))
        );
        assert_eq!(h.state.graphics.protocol, G::Kitty);
        assert_eq!(h.toast(), "Image protocol: kitty (session)");
        assert_eq!(h.state.image_cx().mode.protocol, G::Kitty);
        for _ in 0..4 {
            h.state.apply(Action::Render(RenderCmd::NextImageProtocol));
        }
        assert_eq!(h.state.protocol_session, Some(GraphicsChoice::Auto));
        assert_eq!(h.toast(), "Image protocol: auto (halfblocks) (session)");

        h.state.apply(Action::Render(RenderCmd::NextImageBackend));
        if RATATUI_IMAGE_COMPILED {
            assert_eq!(h.state.image_session, Some(ImageBackend::RatatuiImage));
        } else {
            assert_eq!(h.state.image_session, None);
            assert_eq!(h.toast(), "ratatui-image isn't in this build");
        }

        // The setting asks for ratatui-image: the note says why builtin
        // draws (not compiled; or tmux without passthrough).
        h.state.image_session = None;
        h.state.render.image_backend = ImageBackend::RatatuiImage;
        h.state.graphics.tmux = true;
        let cx = h.state.image_cx();
        assert_eq!(cx.mode.backend, ImageBackend::Builtin);
        let want = if RATATUI_IMAGE_COMPILED {
            NEEDS_PASSTHROUGH
        } else {
            NOT_COMPILED
        };
        assert_eq!(cx.notice, Some(want));
        h.state.render.allow_tmux_passthrough = true;
        assert_eq!(
            h.state.image_cx().mode.backend == ImageBackend::RatatuiImage,
            RATATUI_IMAGE_COMPILED
        );

        h.state.apply(Action::Render(RenderCmd::SaveImageDefaults));
        assert_eq!(h.toast(), "Cannot save: no config file here");
    }

    /// Audit D4: inside tmux (`$TMUX`) the outer terminal is asked through
    /// passthrough and tmux for its setting; with passthrough off pictures
    /// are half blocks and the tmux setting is named in one toast per
    /// session; with the outer terminal's answer kitty draws through
    /// placeholders, which outside tmux is opt-in.
    #[test]
    fn inside_tmux_passthrough_decides_and_is_said_once() {
        use crate::render_view::graphics::PASSTHROUGH_OFF_NOTE;
        use hexe_core::render::GraphicsProtocol as G;
        let mut h = Harness::sized(80, 24);
        h.state.theme_inputs.env.term = Some("xterm-256color".into());
        h.state.terminal.env.term = Some("xterm-256color".into());
        let q = probe_queries(&h.state);
        assert!(!q.tmux && !q.tmux_server);
        h.state.terminal.env.tmux = Some("/tmp/tmux-1000/default,4242,0".into());
        let q = probe_queries(&h.state);
        assert_eq!(
            (q.graphics, q.tmux, q.tmux_server),
            (cfg!(unix), true, true)
        );

        // tmux says off: half blocks, said once, also on a later detection.
        let off = GraphicsReplies {
            tmux_passthrough: Some(false),
            ..GraphicsReplies::default()
        };
        let shown = h.state.toasts_shown;
        h.state.set_graphics(Some(off));
        assert!(h.state.graphics.tmux && h.state.graphics.passthrough_off);
        assert_eq!(h.state.graphics.protocol, G::Halfblocks);
        assert_eq!(h.toast(), PASSTHROUGH_OFF_NOTE);
        // The footer's reason, for as long as it holds.
        assert_eq!(h.state.image_cx().why, Some("tmux passthrough off"));
        assert_eq!(h.state.toasts_shown, shown + 1);
        h.state.set_graphics(Some(off));
        h.state.refresh_graphics();
        assert_eq!(h.state.toasts_shown, shown + 1, "once");
        // A forced kitty is not sent into the void either.
        h.state.render.graphics = crate::config::render::GraphicsChoice::Fixed(G::Kitty);
        h.state.graphics = h.state.detect_graphics();
        assert_eq!(h.state.graphics.protocol, G::Halfblocks);
        assert!(!h.state.image_cx().mode.builtin_pixels());
        h.state.render.graphics = crate::config::render::GraphicsChoice::Auto;

        // The outer terminal answered through tmux and tmux says it is
        // kitty: kitty, as placeholders.
        use crate::terminal::tmux::{Client, Outer};
        let through = GraphicsReplies {
            kitty_passthrough: true,
            tmux_passthrough: Some(true),
            tmux_client: Some(Client {
                terminal: Outer::Kitty,
                sixel: false,
            }),
            ..GraphicsReplies::default()
        };
        h.state.set_graphics(Some(through));
        let mode = h.state.image_cx().mode;
        assert_eq!(mode.protocol, G::Kitty);
        assert!(mode.tmux && mode.kitty_placeholders());
        assert!(!h.state.graphics.passthrough_off);
        assert_eq!(h.state.image_cx().why, None);

        // Run 3 S1: WezTerm answers too, but has no placeholders: iTerm2
        // pictures through passthrough, never placeholder cells.
        let wezterm = GraphicsReplies {
            tmux_client: Some(Client {
                terminal: Outer::WezTerm,
                sixel: false,
            }),
            ..through
        };
        h.state.set_graphics(Some(wezterm));
        let mode = h.state.image_cx().mode;
        assert_eq!(mode.protocol, G::Iterm2);
        assert!(mode.tmux && !mode.kitty_placeholders() && mode.builtin_pixels());
        assert_eq!(h.state.image_cx().why, None);
        // A terminal tmux cannot name: half blocks, and the footer says why.
        let unknown = GraphicsReplies {
            tmux_client: None,
            ..through
        };
        let shown = h.state.toasts_shown;
        h.state.set_graphics(Some(unknown));
        let mode = h.state.image_cx().mode;
        assert_eq!(mode.protocol, G::Halfblocks);
        assert!(!mode.kitty_placeholders() && !mode.builtin_pixels());
        assert_eq!(
            h.state.image_cx().why,
            Some("kitty placeholders unconfirmed")
        );
        assert_eq!(h.state.toasts_shown, shown, "no passthrough toast");
        // The user's word turns them on there (as does a forced protocol).
        h.state.render.kitty_placeholders = true;
        h.state.refresh_graphics();
        let mode = h.state.image_cx().mode;
        assert_eq!(mode.protocol, G::Kitty);
        assert!(mode.kitty_placeholders());
        assert_eq!(h.state.image_cx().why, None);
        h.state.render.kitty_placeholders = false;
        h.state.render.graphics = crate::config::render::GraphicsChoice::Fixed(G::Kitty);
        h.state.refresh_graphics();
        assert!(h.state.image_cx().mode.kitty_placeholders());
        assert_eq!(h.state.image_cx().why, None);

        // Outside tmux: placed directly, unless the setting asks.
        let mut h = Harness::sized(80, 24);
        h.state.set_graphics(Some(GraphicsReplies {
            kitty: true,
            ..GraphicsReplies::default()
        }));
        let mode = h.state.image_cx().mode;
        assert_eq!(mode.protocol, G::Kitty);
        assert!(!mode.tmux && !mode.kitty_placeholders());
        assert!(h.state.toast.is_none(), "{}", h.toast());
        h.state.render.kitty_placeholders = true;
        assert!(h.state.image_cx().mode.kitty_placeholders());
        // Never for another protocol.
        h.state.set_graphics(Some(GraphicsReplies {
            sixel: true,
            ..GraphicsReplies::default()
        }));
        assert!(!h.state.image_cx().mode.kitty_placeholders());
    }

    /// CQ-9: the startup prompt is drawn by its own `Terminal`; the app's
    /// new one believes the screen is blank. Without colours most cells of
    /// the app's first frame are at the default style, so they equal that
    /// imagined blank screen and were never sent: the prompt stayed painted
    /// over the app. Taking the screen over clears it first.
    #[test]
    fn the_first_frame_replaces_what_the_startup_prompt_left_cq9() {
        use ratatui::widgets::{Paragraph, Wrap};
        let stale = |screen: &TestBackend| {
            let buf = screen.buffer();
            (0..buf.area.height)
                .flat_map(|y| (0..buf.area.width).map(move |x| (x, y)))
                .filter(|&at| buf[at].symbol() == "#")
                .count()
        };
        let mut state = match Keymap::defaults() {
            Ok(k) => AppState::new(k),
            Err(e) => panic!("{e}"),
        };
        for depth in [crate::theme::Depth::None, crate::theme::Depth::TrueColor] {
            state.theme_inputs.color = crate::theme::ColorSetting::Fixed(depth);
            state.rebuild_theme();
            assert_eq!(state.theme.depth(), depth);
            for take_over in [false, true] {
                // The prompt's last frame: every cell written.
                let mut prompt = match Terminal::new(TestBackend::new(80, 24)) {
                    Ok(t) => t,
                    Err(e) => panic!("{e}"),
                };
                let drawn = prompt.draw(|f| {
                    let fill = Paragraph::new("#".repeat(80 * 24)).wrap(Wrap { trim: false });
                    f.render_widget(fill, f.area());
                });
                assert!(drawn.is_ok());
                assert_eq!(stale(prompt.backend()), 80 * 24);
                // The app's own terminal over the same screen.
                let mut term = match Terminal::new(prompt.backend().clone()) {
                    Ok(t) => t,
                    Err(e) => panic!("{e}"),
                };
                if take_over {
                    assert!(force_full_redraw(&mut term).is_ok());
                }
                assert!(term.draw(|f| drop(ui::render(&state, f))).is_ok());
                let left = stale(term.backend());
                if take_over {
                    assert_eq!(left, 0, "{depth:?}: prompt cells survived");
                } else if depth == crate::theme::Depth::None {
                    // The cause, kept visible: without the clear they stay.
                    assert!(left > 0, "no-colour frame sent every cell?");
                }
            }
        }
    }

    /// CQ-9: `Redraw the screen` clears the terminal and sends every cell
    /// again, whatever is open; it is in the palette.
    #[test]
    fn redraw_asks_the_loop_for_a_full_repaint_cq9() {
        let mut h = Harness::sized(80, 24);
        assert!(Action::all().contains(&Action::Redraw));
        assert_eq!(Action::Redraw.id(), "app.redraw");
        assert!(!h.state.take_full_redraw());
        // Its default key (user decision 2026-11-30), from the list.
        h.key(
            KeyCode::Char('l'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(h.state.take_full_redraw(), "ctrl+shift+l redraws");
        // A legacy terminal is not warned about it at start: the palette
        // runs it there.
        h.state.toast = None;
        assert!(!h.state.keyboard_negotiated(false, false));
        assert!(h.state.toast.is_none(), "{}", h.toast());
        // Even under a dialog, by the key too.
        h.state.apply(Action::Quit);
        assert!(h.state.overlay.is_some());
        h.key(
            KeyCode::Char('l'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(h.state.overlay.is_some(), "the dialog stays");
        assert!(h.state.take_full_redraw(), "ctrl+shift+l under a dialog");
        h.state.apply(Action::Redraw);
        assert!(h.state.overlay.is_some(), "the dialog stays");
        assert!(h.state.dirty);
        assert!(h.state.take_full_redraw());
        assert!(!h.state.take_full_redraw(), "once");
        // What the loop then does: garbage on the screen is gone after the
        // next frame, also where the frame did not change.
        h.draw();
        let before = h.term.backend().buffer().clone();
        // Another program writes over the screen, behind ratatui's back.
        let junk = ratatui::buffer::Cell::new("#");
        let rows = before.area.height;
        let scribbled = {
            use ratatui::backend::Backend as _;
            h.term.backend_mut().draw((0..rows).map(|y| (0, y, &junk)))
        };
        assert!(scribbled.is_ok());
        h.draw();
        assert_ne!(
            *h.term.backend().buffer(),
            before,
            "an unchanged frame sends nothing"
        );
        assert!(force_full_redraw(&mut h.term).is_ok());
        h.draw();
        assert_eq!(*h.term.backend().buffer(), before);
    }
}
