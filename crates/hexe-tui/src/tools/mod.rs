//! Top-level tools (the main tabs) and the [`ToolView`]
//! trait they implement.
//!
//! A tool owns a [`PaneSet`]: its focusable panes in reading order, which
//! pane is focused, and per-pane scroll offsets. The focus chain the keymap
//! sees comes from the focused pane (`[List, Proxy]` for the Proxy history),
//! so per-context bindings are real. Each tool keeps its own focus and
//! scroll, so switching tools restores them (UX spec section 7).
//!
//! Until the real tools land, every pane renders an informative empty state
//! (shell spec section 6) whose key hints come from the live keymap
//! (`{action.id}` placeholders) and whose values come from the config and
//! the live engine (`{proxy.listener}`, `{proxy.status}`, `{proxy.cert_url}`,
//! `{ca.cert_path}`, `{config.dir}`); nothing is hard-coded.
//!
//! Tools talk to the rest of the app through [`ToolCx`]: `cx.engine()` for
//! the engine (with asynchronous requests answered via
//! [`ToolView::on_engine`]) and `cx.request(..)` for app-level effects
//! ([`AppRequest`]: send-to-tool, overlays, toasts).

pub mod apprentice;
pub mod border;
pub mod brief;
pub mod canary;
pub mod cast_settings;
pub mod deck;
pub mod decoded;
pub mod descriptor;
pub mod duration;
pub mod evidence;
pub mod extensions;
pub mod findings;
pub mod insertion;
pub mod jobs;
pub mod layout;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod lens_data_pins;
pub(crate) mod lens_tree;
#[cfg(test)]
mod lifecycle_pins;
pub mod list_nav;
pub mod live;
pub mod logger;
#[cfg(test)]
mod marks_pins;
#[cfg(test)]
mod modal_pins;
pub mod oracle;
pub mod peek;
pub mod plugin_tab;
pub mod proxy;
pub mod quick_cast;
pub mod quick_cast_form;
pub(crate) mod recast;
pub mod replay;
#[cfg(test)]
mod resize_pins;
pub mod ritual;
pub mod scanner;
pub mod scry;
pub mod settings;
pub mod signals;
#[cfg(test)]
mod sources_pins;
pub mod tab;
#[cfg(test)]
mod tab_pins;
pub mod target;
pub mod traffic_layout;
pub mod traffic_view;
pub mod transmuter;
#[cfg(test)]
mod tutorial_facts_pins;

use std::fmt;
use std::ops::Range;
use std::time::{Duration, Instant};

use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Wrap};
use ratatui::Frame;

use self::descriptor::TabDescriptor;
use self::tab::TabId;
use crate::action::{Action, MouseAt, ScrollDir};
use crate::app::Overlay;
use crate::config::EditorContext;
use crate::dialog::{Dialog, DialogId};
use crate::editor::Editor;
use crate::engine::{EngineHandle, EngineNotice};
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::label::Labeler;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Menu, MenuTarget};
use crate::theme::Theme;
use crate::toast::ToastLevel;

/// Lines moved by `nav.page_up` / `nav.page_down` in placeholder panes.
pub(crate) const PAGE_LINES: i32 = 10;

/// Below this body width a side-by-side split stacks top to bottom: two
/// panes of about 28 cells are too narrow for a request line (shell spec
/// section 1).
pub const STACK_BELOW: u16 = 80;

/// Marker drawn before the focused pane's title, next to its thick border.
pub const FOCUS_MARKER: &str = "▸ ";

/// The built-in tabs, one line each: `Variant => module::View`. From it come
/// the [`ToolId`] variants, [`ToolId::ALL`] (the tab-bar order),
/// [`ToolId::desc`] (the module's `DESCRIPTOR`) and [`all_tools`] (the
/// registration). A new built-in is its module plus one line here, appended
/// last so every `tab.select.N` keeps its tool; this is the one place that
/// lists the tools to build them.
macro_rules! builtin_tabs {
    ($( $(#[$doc:meta])* $variant:ident => $module:ident :: $view:ident ),+ $(,)?) => {
        /// Every top-level tool, in tab-bar order.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ToolId {
            $( $(#[$doc])* $variant, )+
        }

        impl ToolId {
            /// Every tool in tab-bar order.
            pub const ALL: [ToolId; [$( ToolId::$variant ),+].len()] = [$( ToolId::$variant ),+];

            /// What the app knows about the tool's tab: the `DESCRIPTOR`
            /// its module holds.
            pub const fn desc(self) -> &'static TabDescriptor {
                match self {
                    $( ToolId::$variant => &$module::DESCRIPTOR, )+
                }
            }
        }

        /// One instance of every tool, registered in tab-bar order with
        /// its descriptor.
        pub fn all_tools() -> tab::TabRegistry {
            let mut tabs = tab::TabRegistry::new();
            $(
                // Cannot fail: the macro names each built-in once, so no
                // key is registered twice, and built-ins are not counted
                // against a cap.
                let registered = tabs.register_with(
                    tab::TabKey::Builtin(ToolId::$variant),
                    $module::DESCRIPTOR.clone(),
                    Box::new($module::$view::default()),
                );
                debug_assert!(registered.is_ok(), "{registered:?}");
            )+
            tabs
        }
    };
}

/// The slot of the first built-in tab. Slot 0 was the Dashboard's; it
/// stays empty so every other tab keeps its slot and its `tab.select.N`.
pub const FIRST_BUILTIN_SLOT: usize = 1;

builtin_tabs! {
    /// Intercepting proxy and HTTP history.
    Proxy => proxy::Proxy,
    /// Manual request editing and re-sending.
    Recast => recast::Recast,
    /// Payload attacks.
    Ritual => ritual::Ritual,
    /// Site map and scope.
    Target => target::Target,
    /// Passive and active checks.
    Scanner => scanner::Scanner,
    /// Encoding transforms.
    Transmuter => transmuter::Transmuter,
    /// Diffs.
    Scry => scry::Scry,
    /// Every request from every tool.
    Logger => logger::Logger,
    /// Recorded vulnerabilities with pinned evidence (V2).
    Findings => findings::Findings,
    /// External FOSS tools (nmap, ffuf, subfinder).
    Tools => jobs::Jobs,
    /// What was planted (Oracle payloads, canaries) and what came back.
    Oast => signals::Signals,
    /// Plugins.
    Extensions => extensions::Extensions,
    /// Preferences.
    Settings => settings::Settings,
    /// The Apprentice lens (AP3): inbox, thread, activity, cage. Appended
    /// last so every `tab.select.N` keeps its tool.
    Apprentice => apprentice::ApprenticeLens,
    /// Replay as (BK 1.1): one request sent as several identities. After
    /// the Apprentice, for the same reason.
    Replay => replay::Replay,
}

impl ToolId {
    /// Tab title.
    pub const fn title(self) -> &'static str {
        descriptor::text(&self.desc().title)
    }

    /// The tool's slot number: its place in the tab bar, counted from
    /// [`FIRST_BUILTIN_SLOT`].
    pub const fn index(self) -> usize {
        // The variants are declared in `ALL` order, without values.
        self as usize + FIRST_BUILTIN_SLOT
    }

    /// The tool's tab: the slot a built-in always sits in.
    pub const fn tab(self) -> TabId {
        // The variants are declared in `ALL` order, without values, and
        // there are far fewer than `u32::MAX` of them.
        TabId(self as u32 + FIRST_BUILTIN_SLOT as u32)
    }

    /// Stable lowercase id used for the `[layout.<id>]` config table (split
    /// pane persistence). Independent of the display title, so a tool rename
    /// never moves a saved layout.
    pub const fn config_id(self) -> &'static str {
        descriptor::text(&self.desc().layout_key)
    }

    /// The `{tab.select.N}` key placeholder of the action that goes to the
    /// tool's tab (a toast's `… goes there` hint).
    pub fn select_placeholder(self) -> String {
        format!("{{tab.select.{}}}", self.index() + 1)
    }
}

/// A context menu's `Edit` group (EG5b, [`Sources::menu_edit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuEdit {
    /// Why its `Tags…` row is disabled (`pick one method`, `saved by a
    /// newer HEXE`), when it is.
    pub tags: Option<&'static str>,
    /// Why its `Note…` row is disabled, when it is.
    pub note: Option<&'static str>,
}

/// Whether a tool consumed an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled {
    /// Consumed; stop routing.
    Yes,
    /// Not for this tool; the app handles it (or it is a no-op).
    No,
    /// The tool-local action had nowhere to go; the app runs this action
    /// instead. Shadowed navigation never dead-ends (shell spec section 3):
    /// Next Recast tab past the last tab becomes Next tool.
    Instead(Action),
}

/// What `Run again from here…` runs (playtest F3): a job's service
/// action on its service, started in a found URL's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFrom {
    /// The service action (`http.ffuf.common`).
    pub action_id: String,
    /// The asset host the job ran on.
    pub host: hexe_core::assets::HostId,
    /// The asset service the job ran on.
    pub service: hexe_core::assets::ServiceId,
    /// The folder (`{path}`), checked by the sender and by the prepare.
    pub path: String,
}

/// Something a tool asks the app to do (the app carries it out after the
/// tool returns, so tools never reach into each other or the overlays).
#[derive(Debug, Clone)]
pub enum AppRequest {
    /// Settings: test the match-and-replace rule (MR) on this request, the
    /// one selected in Traffic (`None`: nothing selected there).
    RuleTest(Option<Box<crate::tools::settings::rules::Sample>>),
    /// Go to the tab of `plugin`'s `view` (TV5): a click or Enter on a
    /// view's row in the Extensions tab. The app selects the tab, or says
    /// why there is none (the plugin is not enabled).
    ShowPluginView {
        /// The plugin's id.
        plugin: String,
        /// The view's id.
        view: String,
    },
    /// Run an Extensions command on plugin `plugin` (TV5): what a plugin
    /// tab asks for its owner (`Reload this plugin`) and what the app
    /// turns `Disable plugin` and its like into while a plugin tab is the
    /// one on screen. The Extensions tab takes it: it selects the
    /// plugin's row and asks the engine.
    ExtensionsPlugin {
        /// What to do.
        cmd: extensions::actions::ExtensionsCmd,
        /// The plugin's id.
        plugin: String,
    },
    /// PC3: run a plugin's command (an Extensions row's click or Enter):
    /// the app applies [`Action::PluginCommand`](crate::action::Action),
    /// the one route every command takes.
    RunPluginCommand {
        /// The plugin's id.
        plugin: String,
        /// The command's id.
        command: String,
    },
    /// PC6: open the consent dialog for a user's enable or review of a
    /// directory plugin that asks (`plugin-views.md` §13.4). Sent only by
    /// the Extensions tab's handler of the user's enable, reload or
    /// review action; the app refuses it while the tutorial runs.
    PluginConsent(Box<crate::engine::plugin_packages::ConsentInfo>),
    /// PC3: put the two `keymap.toml` lines that bind a plugin command on
    /// the clipboard and say so (`◇ <plugin>: keymap line copied`).
    CopyCommandKey {
        /// The plugin's id.
        plugin: String,
        /// The command's id.
        command: String,
    },
    /// Open the tag or note dialog on this entity (EG5b: a click on a
    /// card's `Tags` / `Note` row).
    EditEntity {
        /// Which dialog.
        cmd: crate::entity_edit::GraphEditCmd,
        /// The entity it edits.
        entity: hexe_core::graph::view::EntityRef,
    },
    /// Open the note window on this history row, which has `note` now.
    NoteRow {
        /// The row.
        target: crate::tags::TagTarget,
        /// Its note (empty: none yet).
        note: String,
    },
    /// Open a preloaded Recast tab (never sends; rule 9).
    #[allow(dead_code)] // fields read by the Recast UI (D1)
    SendToRecast {
        /// The request bytes.
        request: HttpMessage,
        /// Where it goes.
        target: Target,
    },
    /// [`AppRequest::SendToRecast`] into a tab named `title`, with the
    /// toast `Recast #<n> · <caution>` (Info) instead of the usual one
    /// (an Oracle callback, `oracle.md` §4.2 R2).
    SendToRecastAs {
        /// The request bytes.
        request: HttpMessage,
        /// Where it goes.
        target: Target,
        /// The tab's name.
        title: String,
        /// What the toast says after the tab number.
        caution: &'static str,
    },
    /// BX5: a request from HEXE's browser into a preloaded Recast or Ritual
    /// tab that says where it came from (`docs/ux/hexglass.md` §8.4); never
    /// sent (rule 9).
    SendFromBrowser {
        /// Recast or Ritual.
        tool: crate::engine::bridge::SendTool,
        /// The request, its target and its provenance.
        prepared: Box<crate::engine::bridge::Prepared>,
    },
    /// Open a preloaded Ritual tab with these payload positions (byte
    /// ranges into `request`); never starts an attack (rule 9).
    SendToRitual {
        /// The request bytes.
        request: HttpMessage,
        /// Where it goes.
        target: Target,
        /// Payload positions.
        positions: Vec<Range<usize>>,
    },
    /// SC7 §5: a point from the insertion reveal to Ritual (explicit, never
    /// Auto): `new_tab` opens a tab with it as the one position; otherwise
    /// it is added to the Ritual tab holding `request`, replacing the
    /// carrier point it overlaps (one undo step), or a new tab when none
    /// does. Never sends (rule 9).
    AddPointToRitual {
        /// The request bytes the point belongs to.
        request: HttpMessage,
        /// Where it goes.
        target: Target,
        /// The point (a layered one keeps its chain encoding).
        point: Box<hexe_core::insertion::InsertionPoint>,
        /// Always a new tab.
        new_tab: bool,
    },
    /// Quick Cast (QC1): open a new Ritual tab named `title` preloaded from
    /// `config` and **start it at once** through Ritual's ordinary Start
    /// (scope confirmation included). The one deliberate exception to rule 9:
    /// the operator picked "fire this Cast now" from the Quick Cast menu.
    RunCast {
        /// The compiled attack.
        config: Box<hexe_core::ritual::AttackConfig>,
        /// The saved Cast's name: the tab is `Quick Cast: <name>`, the
        /// toasts and the scope question name it.
        name: String,
    },
    /// Open an overlay (ignored while another one is open).
    #[allow(dead_code)] // tests; tool-owned overlays (J2)
    OpenOverlay(Box<Overlay>),
    /// Open a confirmation dialog; the answer comes back through
    /// [`Modal::on_dialog`] with the dialog's id. While another overlay
    /// is open it is not shown and is answered "not confirmed" at once.
    Confirm(Box<Dialog>),
    /// Open a confirmation dialog as soon as no other overlay is open (the
    /// privacy notice arrives from the engine at any time).
    ConfirmWhenFree(Box<Dialog>),
    /// Put text on the clipboard (OSC 52, native and hexe's own copy, per
    /// `[clipboard]`); `what` names it in the toast (`Copied URL`).
    Copy {
        /// The text.
        text: String,
        /// What it is, for the toast.
        what: &'static str,
    },
    /// Put the Render view's selected text on the clipboard as [`Self::Copy`]
    /// does; the toast counts it as shown: `Copied 12 ch (as shown)` (UX E6
    /// fold 5: a hex dump copies the dump, not the bytes).
    CopyShown {
        /// The text as displayed.
        text: String,
    },
    /// Put these bytes into Transmuter's input (the selection or the whole
    /// message; never transformed automatically beyond the existing chain).
    SendToTransmuter {
        /// The bytes.
        bytes: Vec<u8>,
        /// Sent from one of Transmuter's own panels (the toast then names the
        /// input, not the key that goes to Transmuter).
        from_transmuter: bool,
    },
    /// Load a recipe's steps into Transmuter as its chain over `input` (the
    /// Apprentice's Open in Transmuter, AP2): the panels are rebuilt, the
    /// chain runs on the input like any edit; nothing is sent anywhere.
    LoadTransmuterChain {
        /// The input bytes (the recipe's sample).
        input: Vec<u8>,
        /// The transforms, in order (at most the panels allow).
        steps: Vec<hexe_core::transmuter::Transform>,
    },
    /// The Transmuter's favourite operations changed (the star, its menu
    /// row or action): the app saves the list and says `said`.
    TransmuterFavourites {
        /// The list as it is now (operation ids, in order).
        list: Vec<String>,
        /// What changed, in words.
        said: String,
    },
    /// Show Transmuter's recipe view with `input` as its Input and, when
    /// given, `recipe` as its recipe (TX-T9, To Transmuter): both undoable
    /// there; nothing runs anywhere but the view's own bake.
    OpenRecipe {
        /// The saved recipe to open, as itself (its file and stamp: clean
        /// until edited, Save writes back to it); `None` keeps the working
        /// one.
        recipe: Option<Box<hexe_core::recipe::ShelfRecipe>>,
        /// The Input bytes.
        input: Vec<u8>,
    },
    /// Add these bytes to Scry's items (H3; never compares by itself).
    SendToScry(CompareSource),
    /// Show Replay as on this request (BK 1.1); sends nothing.
    ReplayAs {
        /// The request.
        source: Box<crate::engine::replay::ReplaySource>,
        /// Open the form that makes an identity of it.
        identity: bool,
        /// Where the request came from when not from HEXE's own views
        /// (`the browser · page #12`). Shown escaped; may be target text.
        from: Option<String>,
    },
    /// Open an exchange another view made in a Recast tab and go there
    /// (never sends).
    OpenExchange(Box<Exchange>),
    /// Open the Scry overlay comparing `a` (left) with `b` (right), over
    /// whatever tool is shown (ignored while another overlay is open).
    #[allow(dead_code)] // the entry point for Scanner / Ritual results (next step) and tests
    OpenScry {
        /// Item A.
        a: Box<crate::scry::ScryItem>,
        /// Item B.
        b: Box<crate::scry::ScryItem>,
    },
    /// Create a draft finding from this source (V3; never switches tools).
    CreateFinding(Box<findings::source::FindingSource>),
    /// Pin this source as evidence of a finding the user picks (V3).
    AddEvidence(Box<findings::source::FindingSource>),
    /// Open the Oracle tab's interactions filtered to this payload
    /// (a Ritual result row's Oracle payload, K6).
    ShowOastPayload(hexe_core::oast::PayloadId),
    /// Open Signals with this hit selected (the waiting line). The user's
    /// filter stays: when it hides the hit, a toast says how many new ones it
    /// hides and names the way to clear it.
    ShowOastHit {
        /// The payload that was called.
        payload: hexe_core::oast::PayloadId,
        /// The hit.
        seq: hexe_core::oast::OastSeq,
        /// The newest hit the user has seen: those after it are new.
        after: i64,
    },
    /// Open Target › Graph focused on this node (M9b: a `FocusNode`/
    /// `FocusService` pivot). The app switches to Target and hands it off.
    ShowGraphNode(Box<hexe_core::graph::NodeId>),
    /// Orchestration-from-node (M9c): fire a service action on the carried
    /// host/service through Target's **existing** Run ▸ runner
    /// (scope-confirmed, argv-reviewed). The app switches to Target and hands
    /// it off; never a new unreviewed-argv path.
    OrchestrateRun(Box<hexe_core::graph::OrchestrateTarget>),
    /// Take the shown toast away if it is exactly this text (CQ-7: a form
    /// field's error once a valid value is entered). Any other toast stays.
    DismissToast(String),
    /// Add this host (taken literally, host-wide) to the project scope
    /// through Target's scope path: the first include asks, the change is
    /// undoable there (Q10: a host HEXE's browser refused).
    IncludeHost(String),
    /// G2 (BX4): HEXE's browser asks to add a host, or a host and its
    /// subdomains (`Exact` + `*.` rules), to the scope. Target **always**
    /// asks (the browser is not the operator's own hand in HEXE), answers
    /// the ask at once and the operator's decision once given; the change
    /// is undoable like any other.
    IncludeHostFromBrowser(Box<crate::engine::bridge::ScopeAsk>),
    /// Hexglass offers a token (BX6, `credential.offer`): Target ›
    /// Credentials opens its add form prefilled and answers the ask.
    CredentialFromBrowser(Box<crate::engine::bridge::CredAsk>),
    /// SCOPE-MAN: a tool's `[ Turn enforcement off ]` — manual scope
    /// enforcement off at once and `[scope] manual_enforcement = false`
    /// written through the J5 queue. The tool sends what it asked about
    /// itself, with the target as accepted.
    ScopeEnforcementOff,
    /// Open the Logger filtered by this structured-filter text (M9b: a
    /// `FilterHistory` pivot — "→ requests carrying this param"). The app
    /// switches to Logger and hands it off.
    ShowLoggerFilter(String),
    /// Open Traffic's every-tool list (the Logger) with a `host:` term for
    /// this host added to its filter (BX3: `hexe.go traffic` from HEXE's
    /// browser). The user's own filter stays; the term is the chip.
    TrafficHost(String),
    /// Show the Map on this host's entity (BX3: `hexe.go map` from HEXE's
    /// browser): selected when the Map has it, else the Map stays where it
    /// is and the toast says `not mapped yet`. Never creates an entity.
    MapHost(String),
    /// Read the API description in this history row's response and ask
    /// where its operations go (OPENAPI; sends nothing).
    ImportApi(hexe_core::history::HistoryId),
    /// Open Traffic's every-tool list (the Logger) with history row `id`
    /// selected and shown (UA2: a scan issue's, a finding's or a canary
    /// hit's exchange). `filter` narrows the list first (`scan:<id>`);
    /// `mark` opens the exchange on that side with those bytes highlighted.
    ShowInTraffic {
        /// The row.
        id: hexe_core::history::HistoryId,
        /// The structured filter to apply first, if any.
        filter: Option<String>,
        /// The side and byte range to highlight.
        mark: Option<(hexe_core::findings::Side, Range<usize>)>,
    },
    /// The Recast tab just opened comes from a tagged request: its casts
    /// carry these tags (TAGS).
    OriginTags(Vec<String>),
    /// A tag was renamed, or deleted (`to` is `None`), everywhere.
    Retagged {
        /// What it was.
        from: String,
        /// What it is.
        to: Option<String>,
    },
    /// Select and open a finding by its id (M9b: an `OpenFinding` pivot —
    /// evidence → finding). The app switches to Findings and hands it off.
    ShowFinding(hexe_core::findings::FindingId),
    /// Open Findings on its list with this undecided finding selected (the
    /// waiting line). The user's filter stays: when it hides the finding,
    /// a toast says so and names the way to clear it.
    ShowNewFinding(hexe_core::findings::FindingId),
    /// Run an action as if the user had (a tool's keyboard path to another
    /// tool's command, e.g. Jobs' Show in Services, L1).
    Run(Box<Action>),
    /// Settings previewed a change during the tutorial's Settings chapter
    /// (Q8): apply this config in memory only. Nothing was written.
    PreviewConfig(std::sync::Arc<crate::config::Config>),
    /// Open a small menu of these rows where the user is: under the
    /// pointer when the mouse asked, else at the focused editor's caret (a
    /// find bar's mode menu).
    OpenMenuHere(Vec<crate::menu::Entry>),
    /// Open the menu of saved recipes for a find bar's recipe replace
    /// (feedback F5b): the app has the library list; a row is an
    /// [`Action::FindPick`] the focused pane's bar takes. `current`: the
    /// recipe picked now.
    FindRecipes {
        /// The library name of the recipe picked now.
        current: Option<String>,
    },
    /// Open a small menu of these rows under the pointer when it is on the
    /// context line, else under the line's left edge (U3: the lens Traffic
    /// list's crumb menu).
    OpenMenu(Vec<crate::menu::Entry>),
    /// The Apprentice lens's new data (AP3): the snapshot and what its cards
    /// read, handed over when the app stores a snapshot.
    ApprenticeLens(std::sync::Arc<apprentice::LensData>),
    /// Show a status-bar toast.
    Toast(String, ToastLevel),
    /// Show a status-bar toast whose `{action.id}` placeholders become the
    /// live key labels (`Sent to Recast #3 · {recast.switch_to} to go
    /// there`). Only the tool's own copy goes here, never engine text.
    ToastWithKeys(String, ToastLevel),
    /// Save `choice` as `[render.renderer] <category>` in config.toml (R2
    /// "Save renderer as default for <category>"); the app writes it off the UI
    /// thread and the config reload applies it.
    SaveRenderDefault {
        /// The category.
        category: hexe_core::render::Category,
        /// The renderer (or `auto` / `off`).
        choice: hexe_core::render::Choice,
    },
    /// Open the Tools tab's Run a tool form with `tool` chosen and
    /// `target` filled in (playtest I4). Nothing runs: the form reviews,
    /// checks scope and confirms as always.
    RunToolForm {
        /// The tool's id (`subfinder`).
        tool: &'static str,
        /// The target text (checked by the sender; the form checks again).
        target: String,
    },
    /// Run service action `action_id` again from a folder (playtest F3,
    /// Jobs › Results `Run again from here…`): Target opens its typed
    /// Edit command on it, the folder editable; the confirm follows.
    RunFromHere(Box<RunFrom>),
    /// Show job `0` in Jobs (playtest F4: a Map card's job row): the job
    /// selected, its output in the lower pane. A job the list does not
    /// hold says so.
    ShowJob(hexe_core::jobs::JobId),
    /// The end toasts of a batch's jobs are its own summary's (L10): the
    /// Tools tab's Jobs panel stays quiet about them.
    QuietJobEnds(Box<crate::tools::jobs::notify::JobQuiet>),
    /// The Scanner's scans changed: the Jobs view lists them beside its
    /// jobs (`docs/ux/jobs.md` §13).
    ScanFeed(Box<crate::tools::scanner::feed::ScanFeed>),
    /// Select scan `number` in the Scanner and run `cmd` on it, whichever
    /// view is shown (the Jobs view's buttons). The Scanner asks and checks
    /// scope as it does for its own.
    ScanTask {
        /// The scan's number (`#3`).
        number: u32,
        /// What to do with it (`None`: select it only).
        cmd: Option<crate::tools::scanner::ScannerCmd>,
    },
    /// Save `[wordlists] <name> = "<path>"` in config.toml through the J5
    /// writer (L3 "Use <found path>" / "Choose file…"): checked against
    /// the file (`replace`: the key may hold an unusable path, else it
    /// must be absent), dry-run through the loader, written off the UI
    /// thread, then the config is reloaded so the Run rows follow.
    SaveWordlist {
        /// The `[wordlists]` name.
        name: String,
        /// The path to write (absolute, checked to be a file).
        path: String,
        /// Overwrite whatever the key holds (an unusable entry).
        replace: bool,
    },
    /// Show a status-bar toast followed by ` · {key} {verb}`, where `key`
    /// is the live label of `action` in the active tool's focus chain
    /// (`In scope · shop.test · u undoes`); the suffix is dropped while the
    /// action has no deliverable key there, or when it would push the
    /// toast past [`crate::toast::BUDGET`].
    ToastWithKey {
        /// The toast without the suffix.
        text: String,
        /// Its level.
        level: ToastLevel,
        /// The action whose key the suffix names.
        action: Box<Action>,
        /// What the key does (`undoes`).
        verb: &'static str,
    },
    /// Show the first of `texts` that fits the toast budget with
    /// ` · {key} {verb}`, else the first that fits without it, else the
    /// last cut to fit ([`crate::toast::first_fit`]). Lets a toast keep
    /// its key by naming something shorter (`Queued ffuf · M-Sh-J shows
    /// it` for a long action label, L2).
    ToastFit {
        /// Candidates, the preferred first.
        texts: Vec<String>,
        /// Its level.
        level: ToastLevel,
        /// The action whose key the suffix names.
        action: Box<Action>,
        /// What the key does (`shows it`).
        verb: &'static str,
        /// No suffix while this tool is shown (the key would go where
        /// the user already is).
        quiet_on: Option<ToolId>,
        /// Not caused by what the user just did (a job ended, an import
        /// finished): it never replaces a weightier toast or one shown
        /// for less than [`crate::toast::BACKGROUND_HOLD`]; it waits
        /// instead, the newest waiting one replacing an older one
        /// (`toast::background_may_show`).
        background: bool,
    },
}

/// Which message of a list row Send to Scry takes (H3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparePart {
    /// The request (`Send to Scry`).
    Request,
    /// The response (`Send response to Scry`).
    Response,
}

/// A param or cookie name selected in a request editor (EG5, spec P3), for
/// the pivot popup to resolve against the world off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphSelection {
    /// The request as the editor shows it (raw bytes).
    pub message: hexe_core::http::HttpMessage,
    /// The selected bytes.
    pub span: hexe_core::http::Span,
    /// Where the request was (or would be) sent: host and port; `None` when
    /// it has no target.
    pub target: Option<(String, u16)>,
}

impl GraphSelection {
    /// The selection of `span` in `message` when it stands on a param or
    /// cookie **name** (a value keeps its old value node, spec P3: values
    /// stay what they are today).
    pub fn of(
        message: &hexe_core::http::HttpMessage,
        span: hexe_core::http::Span,
        target: Option<(String, u16)>,
    ) -> Option<Self> {
        use hexe_core::graph::NodeId;
        match hexe_core::graph::node_for_selection(message, span)? {
            NodeId::ParamName(_) | NodeId::Cookie(_) => Some(Self {
                message: message.clone(),
                span,
                target,
            }),
            _ => None,
        }
    }
}

/// Bytes on their way to Scry, with where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareSource {
    /// The bytes (a whole message or a selection).
    pub bytes: HttpMessage,
    /// Where they came from, for the item lists (`Proxy #12 · response`).
    pub label: String,
    /// The stored exchange they were taken from, if any (UA2: a Scry
    /// item leads back to its Traffic row and sends on from it).
    pub origin: Option<CompareOrigin>,
    /// The bytes are pasted text (or a copy of a pasted item), so they
    /// have no exchange to lead back to.
    pub pasted: bool,
}

/// A sent request and its answer, on their way to a Recast tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The tab's title.
    pub title: String,
    /// The request as it was sent.
    pub request: HttpMessage,
    /// Where it went.
    pub target: Target,
    /// The answer.
    pub response: HttpMessage,
    /// When it was sent.
    pub at: std::time::SystemTime,
    /// How long it took.
    pub elapsed: Duration,
    /// Its history row.
    pub row: Option<hexe_core::history::HistoryId>,
}

/// The stored exchange a Scry item came from (UA2, SCRY-02).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareOrigin {
    /// Its history row (Traffic › all lists every tool's).
    pub id: hexe_core::history::HistoryId,
    /// The tool that recorded it, when the sender knows (findings
    /// evidence keeps only the row).
    pub source: Option<hexe_core::history::ToolSource>,
}

/// What a tool gets while handling an action or an engine notice: access to
/// the engine and a queue of [`AppRequest`]s for the app.
#[derive(Debug)]
pub struct ToolCx {
    engine: Option<EngineHandle>,
    requests: Vec<AppRequest>,
    now: Instant,
    /// What the app knows the user is in the middle of (EG5, spec P6
    /// rule 4): a mouse button held down, a menu or a dialog of the app's
    /// open. A tool cannot see these; its live lists fold them in.
    held: live::Gesture,
    /// The plugin registry, for discovery that runs plugin detectors
    /// (Ritual's Auto points, SC7 review M1); `None` without plugins.
    plugins: Option<hexe_core::plugin::PluginRegistry>,
}

impl Default for ToolCx {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ToolCx {
    /// A context with `engine` (`None` while it is still starting), at the
    /// current time.
    pub fn new(engine: Option<EngineHandle>) -> Self {
        Self::at(engine, Instant::now())
    }

    /// A context at an explicit time (tests drive debounce timers with it).
    pub fn at(engine: Option<EngineHandle>, now: Instant) -> Self {
        Self {
            engine,
            requests: Vec::new(),
            now,
            held: live::Gesture::IDLE,
            plugins: None,
        }
    }

    /// This context with the plugin registry (`None`: hexe's detectors only).
    pub fn with_plugins(mut self, plugins: Option<hexe_core::plugin::PluginRegistry>) -> Self {
        self.plugins = plugins;
        self
    }

    /// The plugin registry, when the app has one.
    pub fn plugins(&self) -> Option<&hexe_core::plugin::PluginRegistry> {
        self.plugins.as_ref()
    }

    /// The context with what the app knows the user is in the middle of
    /// (see [`Self::held`]).
    pub fn holding(mut self, held: live::Gesture) -> Self {
        self.held = held;
        self
    }

    /// What the app knows the user is in the middle of (a mouse button
    /// down, a menu or dialog of the app's open), for a view's live
    /// [`live::Gesture`]; [`live::Gesture::IDLE`] when nothing is.
    pub fn held(&self) -> live::Gesture {
        self.held
    }

    /// The time this action or notice is handled at (for debouncing).
    pub fn now(&self) -> Instant {
        self.now
    }

    /// The engine: intercept, scope, history and client handles plus
    /// asynchronous requests whose results arrive via
    /// [`ToolView::on_engine`]. `None` until startup completes.
    pub fn engine(&self) -> Option<&EngineHandle> {
        self.engine.as_ref()
    }

    /// Queues a request for the app.
    pub fn request(&mut self, request: AppRequest) {
        self.requests.push(request);
    }

    /// Queues a status-bar toast.
    pub fn toast(&mut self, text: impl Into<String>, level: ToastLevel) {
        self.request(AppRequest::Toast(text.into(), level));
    }

    /// Queues a toast naming live keys (see [`AppRequest::ToastWithKeys`]).
    pub fn toast_keys(&mut self, text: impl Into<String>, level: ToastLevel) {
        self.request(AppRequest::ToastWithKeys(text.into(), level));
    }

    /// The queued requests, oldest first.
    pub fn take_requests(&mut self) -> Vec<AppRequest> {
        std::mem::take(&mut self.requests)
    }
}

/// Live values empty states can name (`{proxy.listener}`, `{config.dir}`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values<'a> {
    /// Proxy listener address (bound, or `[proxy] listen` until then).
    pub listener: &'a str,
    /// Directory the config files live in, for display.
    pub config_dir: &'a str,
    /// One line on the proxy's state (`Proxy listening on …`).
    pub proxy_status: &'a str,
    /// Where the proxy serves the CA certificate (`http://…/cert`).
    pub cert_url: &'a str,
    /// The CA certificate file, for display.
    pub ca_path: &'a str,
    /// Why the proxy is not listening (`port in use`), while it is stopped.
    /// `{proxy.listener}` and `{proxy.cert_url}` then name no address:
    /// hexe does not own it, another program may (CQ-3).
    pub proxy_down: Option<&'a str>,
}

/// `{proxy.listener}` while the proxy is stopped.
pub const LISTENER_STOPPED: &str = "the proxy (stopped)";
/// `{proxy.cert_url}` while the proxy is stopped.
pub const CERT_URL_STOPPED: &str = "the proxy once it runs";

impl Values<'_> {
    /// Names a value placeholder can use.
    #[allow(dead_code)] // tests check every placeholder names something real
    pub const NAMES: [&'static str; 5] = [
        "proxy.listener",
        "config.dir",
        "proxy.status",
        "proxy.cert_url",
        "ca.cert_path",
    ];

    /// The value named `name`, if there is one.
    pub fn get(&self, name: &str) -> Option<&str> {
        match name {
            "proxy.listener" if self.proxy_down.is_some() => Some(LISTENER_STOPPED),
            "proxy.cert_url" if self.proxy_down.is_some() => Some(CERT_URL_STOPPED),
            "proxy.listener" => Some(self.listener),
            "config.dir" => Some(self.config_dir),
            "proxy.status" => Some(self.proxy_status),
            "proxy.cert_url" => Some(self.cert_url),
            "ca.cert_path" => Some(self.ca_path),
            _ => None,
        }
    }
}

/// What rendering needs besides the tool itself.
#[derive(Debug, Clone, Copy)]
pub struct RenderCx<'a> {
    /// Colours.
    pub theme: &'a Theme,
    /// Live key labels.
    pub labels: Labeler<'a>,
    /// Whether the focused pane is drawn as focused. False while an
    /// overlay owns focus, so only one thick frame is on screen.
    pub show_focus: bool,
    /// Values for `{proxy.listener}`, `{config.dir}` and the rest.
    pub values: Values<'a>,
    /// Pictures for the Render view (R3): the encoded store and the mode.
    pub images: crate::render_view::image::ImageCx<'a>,
    /// The lens shell's width level of the terminal (U5, shell.md L3):
    /// whether an exchange column sits beside a list.
    pub level: crate::shell::levels::Level,
    /// The wall clock for "is this timestamp from today" ([`wall_now`]; a
    /// fixed day in tests), so a header can print `11-17 13:46 UTC`.
    pub now: std::time::SystemTime,
    /// `[scope] manual_enforcement` in effect (SCOPE-MAN): off draws the
    /// muted `scope not enforced` marker on the Recast bar.
    pub scope_enforced: bool,
    /// The left bar draws the shown view's own page this frame (§8.2,
    /// [`ToolView::side_page`]): from 100 cells, while the bar is not
    /// hidden. A view whose page is not drawn offers its own way to what
    /// the page holds.
    pub side_page: bool,
    /// The left bar is drawn this frame: it carries the view's title and the
    /// way to the navigation menu, so the view draws neither.
    pub rail: bool,
}

/// The wall clock a frame is drawn with: now, or in tests a fixed
/// 2026-11-18 14:00:00 UTC (the mock session's day), so timestamps print
/// the same on any day.
pub fn wall_now() -> std::time::SystemTime {
    #[cfg(test)]
    {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_795_010_400)
    }
    #[cfg(not(test))]
    {
        std::time::SystemTime::now()
    }
}

/// How a tool's area is divided between its panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Stacked top to bottom, percentages per pane.
    Rows(&'static [u16]),
    /// Side by side left to right, percentages per pane; stacked like
    /// `Rows` (same percentages and order) when narrower than
    /// [`STACK_BELOW`].
    Cols(&'static [u16]),
}

/// A runtime override of a [`PaneSet`]'s split direction (the keyboard
/// [`Action::SplitToggle`] or a persisted `[layout]` entry). `None` keeps the
/// static [`Split`] direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Side by side, left to right (still auto-stacks below [`STACK_BELOW`]).
    Cols,
    /// Stacked, top to bottom.
    Rows,
}

impl Orientation {
    /// `"cols"` / `"rows"` for `[layout]` persistence.
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Cols => "cols",
            Orientation::Rows => "rows",
        }
    }

    /// Parses a persisted `"cols"` / `"rows"` value (case-insensitive); any
    /// other text is `None` and the static split is kept.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cols" | "col" | "columns" => Some(Orientation::Cols),
            "rows" | "row" => Some(Orientation::Rows),
            _ => None,
        }
    }
}

/// Smallest a pane may be made along the split axis by a resize: columns when
/// side by side. A drag or key that would push either neighbour below this is
/// clamped so no pane vanishes.
pub const MIN_PANE_COLS: u16 = 6;
/// Smallest a pane may be made when panes are stacked (rows), like
/// [`MIN_PANE_COLS`].
pub const MIN_PANE_ROWS: u16 = 3;

/// Slot used by [`note_pane_gutters`] to record a tool's current pane-layout
/// area in the hit map, so the app can turn a gutter drag or a resize key
/// into a percentage along the right axis. Deliberately `usize::MAX` so it
/// never collides with a per-pane editor-view slot.
pub const PANES_AREA_NOTE: usize = usize::MAX;

/// A status-bar quick action offered while a pane is focused (shell spec
/// section 4). Shown only when the action has a deliverable binding in the
/// pane's focus chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// What a click on the hint runs.
    pub action: Action,
    /// Short lowercase verb after the key (`filter`, `send`).
    pub verb: &'static str,
    /// Canonical chord to show when it is bound and deliverable (the
    /// layout-independent `alt+right` for history); otherwise the first
    /// deliverable binding is shown.
    pub prefer: Option<&'static str>,
    /// `prefer` is a key an open text field reads itself (Enter commits a
    /// filter or an inline field): the keymap's text-entry rule hides its
    /// binding there, so it is shown whether or not the chain binds it.
    pub typed: bool,
    /// A second chord appended after the shown one (`M-N/F6`) when it is
    /// bound and deliverable and different: a non-Alt alternate for a
    /// terminal that swallows Alt chords (R5 MUST#1).
    pub also: Option<&'static str>,
    /// Kept while room allows, like the pinned `^P palette` (it gives way
    /// only when not even it fits): the way out of a state the pane is in
    /// (`v close peek`, U4 review).
    pub keep: bool,
    /// Under the lens, ranked with the pane's primary action and second
    /// hint, so it outlasts `^G go to · F8 mode` (L12; the Map's `a
    /// include` and `r run`, U8 review).
    pub lead: bool,
    /// Outranks the pinned `^P palette`: when it does not fit, the palette
    /// hint gives way first (Ritual's `o outlier` / `b vs baseline` at 80
    /// columns, QC3 review U1).
    pub over_palette: bool,
}

impl Hint {
    /// A hint showing the action's first deliverable binding.
    pub const fn new(action: Action, verb: &'static str) -> Self {
        Self {
            action,
            verb,
            prefer: None,
            typed: false,
            also: None,
            keep: false,
            lead: false,
            over_palette: false,
        }
    }

    /// This hint, ranked with the pane's primary action ([`Self::lead`]).
    pub const fn lead(mut self) -> Self {
        self.lead = true;
        self
    }

    /// This hint, kept like a pinned one ([`Self::keep`]).
    pub const fn kept(mut self) -> Self {
        self.keep = true;
        self
    }

    /// This hint, kept before the pinned `^P palette` ([`Self::over_palette`]).
    pub const fn over_palette(mut self) -> Self {
        self.over_palette = true;
        self
    }

    /// A hint that shows `chord` when it is bound and deliverable.
    pub const fn with_key(action: Action, verb: &'static str, chord: &'static str) -> Self {
        Self {
            action,
            verb,
            prefer: Some(chord),
            typed: false,
            also: None,
            keep: false,
            lead: false,
            over_palette: false,
        }
    }

    /// A hint that shows `chord`, and `also` appended after it (`M-N/F6`)
    /// when it too is bound and deliverable (R5 MUST#1).
    pub const fn with_keys(
        action: Action,
        verb: &'static str,
        chord: &'static str,
        also: &'static str,
    ) -> Self {
        Self {
            action,
            verb,
            prefer: Some(chord),
            typed: false,
            also: Some(also),
            keep: false,
            lead: false,
            over_palette: false,
        }
    }

    /// A hint for a key an open single-line field handles itself (QA-134:
    /// `Enter save` while the field has focus); a click runs `action`.
    pub const fn typed(action: Action, verb: &'static str, chord: &'static str) -> Self {
        Self {
            action,
            verb,
            prefer: Some(chord),
            typed: true,
            also: None,
            keep: false,
            lead: false,
            over_palette: false,
        }
    }
}

/// `Enter <verb>` in an open single-line field (filter, inline edit,
/// comment): Enter is typed into the field, which commits on it.
pub const fn hint_field_enter(verb: &'static str) -> Hint {
    Hint::typed(Action::Confirm, verb, "enter")
}

/// `/ filter` in lists.
pub const HINT_FILTER: Hint = Hint::new(Action::Search, "filter");
/// `^R Recast` on messages.
pub const HINT_TO_RECAST: Hint = Hint::new(Action::SendToRecast, "Recast");
/// `^T intercept` anywhere in Proxy.
pub const HINT_INTERCEPT: Hint = Hint::new(Action::ToggleIntercept, "intercept");
/// `. pivot` on any row/host/finding: the headline entity-graph gesture
/// (M9b), shown high in the hint order wherever a node can be stood on.
pub const HINT_PIVOT: Hint = Hint::new(Action::PivotOpen, "pivot");

/// Static description of one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneSpec {
    /// Title in the border.
    pub title: &'static str,
    /// Keybinding context of the focused widget inside (List, Editor, …).
    pub context: Context,
    /// Empty-state text, one entry per line: a headline, then teaching
    /// lines. `{action.id}` is replaced by that action's live key label,
    /// `{proxy.listener}` / `{config.dir}` by live values.
    pub empty: &'static [&'static str],
    /// Status-bar hints while the pane is focused, highest priority first.
    /// The pinned palette and quit hints are added by the status bar.
    pub hints: &'static [Hint],
}

/// A tool's panes plus focus and scroll state, and the view's layout tree
/// ([`layout::LayoutTree`], PL1): rects, gutters, resizes and turns are the
/// tree's. The flat [`Split`] constructor builds a one-level tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSet {
    specs: &'static [PaneSpec],
    focus: usize,
    scroll: Vec<u16>,
    /// Panes by when they were last focused, latest first (decks show the
    /// member focused last, [`PaneSet::shown_in`]).
    recent: Vec<usize>,
    /// The layout tree (default + the user's resizes and turns).
    layout: layout::LayoutTree,
}

impl PaneSet {
    /// Panes in reading order; the first is focused. Laid out flat by
    /// `split`.
    pub fn new(specs: &'static [PaneSpec], split: Split) -> Self {
        let (axis, pcts) = match split {
            Split::Rows(p) => (Orientation::Rows, p),
            Split::Cols(p) => (Orientation::Cols, p),
        };
        let ids: Vec<String> = specs.iter().map(|s| layout::pane_id(s.title)).collect();
        Self::with_layout(
            specs,
            layout::LayoutTree::flat(axis, pcts, specs.len()).with_ids(&ids),
        )
    }

    /// Panes laid out by a tree (a nested arrangement: Scanner, Canary).
    /// The tree's leaves index `specs`.
    pub fn with_layout(specs: &'static [PaneSpec], layout: layout::LayoutTree) -> Self {
        Self {
            specs,
            focus: 0,
            scroll: vec![0; specs.len()],
            recent: vec![0],
            layout,
        }
    }

    /// The layout tree.
    pub fn layout(&self) -> &layout::LayoutTree {
        &self.layout
    }

    /// The layout tree, mutably.
    pub fn layout_mut(&mut self) -> &mut layout::LayoutTree {
        &mut self.layout
    }

    /// Records that `i` has focus now.
    fn focused_now(&mut self, i: usize) {
        self.recent.retain(|p| *p != i);
        self.recent.insert(0, i);
    }

    /// The member a deck of `members` shows ([`deck`]): the focused pane
    /// if it is one, else the member focused last, else the first.
    pub fn shown_in(&self, members: &[usize]) -> usize {
        self.recent
            .iter()
            .copied()
            .find(|p| members.contains(p))
            .or_else(|| members.first().copied())
            .unwrap_or(self.focus)
    }

    /// Makes `i` the member a deck shows ([`Self::shown_in`]) while the
    /// focus stays where it is.
    pub fn show(&mut self, i: usize) {
        if i < self.specs.len() {
            self.focused_now(i);
        }
    }

    /// Pane descriptions.
    pub fn specs(&self) -> &'static [PaneSpec] {
        self.specs
    }

    /// Index of the focused pane.
    pub fn focus(&self) -> usize {
        self.focus
    }

    /// Focuses pane `i`; false (and no change) if out of range.
    pub fn set_focus(&mut self, i: usize) -> bool {
        if i < self.specs.len() {
            self.focus = i;
            self.focused_now(i);
            true
        } else {
            false
        }
    }

    /// Next pane in reading order, wrapping.
    pub fn focus_next(&mut self) {
        let n = self.specs.len().max(1);
        self.focus = (self.focus + 1) % n;
        self.focused_now(self.focus);
    }

    /// Previous pane in reading order, wrapping.
    pub fn focus_prev(&mut self) {
        let n = self.specs.len().max(1);
        self.focus = (self.focus + n - 1) % n;
        self.focused_now(self.focus);
    }

    /// Scroll offset of pane `i` (0 if out of range).
    pub fn scroll(&self, i: usize) -> u16 {
        self.scroll.get(i).copied().unwrap_or(0)
    }

    /// Scrolls pane `i` by `delta` lines, clamped to its content.
    pub fn scroll_by(&mut self, i: usize, delta: i32) {
        let max = self
            .specs
            .get(i)
            .map_or(0, |s| s.empty.len().saturating_sub(1));
        let max = i64::try_from(max).unwrap_or(i64::MAX);
        if let Some(off) = self.scroll.get_mut(i) {
            let next = (i64::from(*off) + i64::from(delta)).clamp(0, max);
            *off = u16::try_from(next).unwrap_or(u16::MAX);
        }
    }

    /// Pane rectangles inside `area`, in reading order, edge to edge
    /// ([`crate::shell::Geometry::Flush`]), from the layout tree: the user's
    /// shares and turns over the default, side-by-side splits stacked below
    /// [`STACK_BELOW`].
    pub fn rects(&self, area: Rect) -> Vec<Rect> {
        self.fit(area, crate::shell::Geometry::Flush).rects
    }

    /// [`Self::rects`] in `geo`: drawn, side-by-side panes leave one cell
    /// for the `│` separator between them
    /// ([`crate::shell::Geometry::carve_cols`]); stacked panes are
    /// unchanged.
    pub fn rects_in(&self, area: Rect, geo: crate::shell::Geometry) -> Vec<Rect> {
        self.fit(area, geo).rects
    }

    /// The whole layout at `area` in `geo` (rects, gutters, splits).
    pub fn fit(&self, area: Rect, geo: crate::shell::Geometry) -> layout::Fitted {
        let mut f = self.layout.fit(area, geo);
        f.rects.resize(self.specs.len(), Rect::default());
        f
    }

    /// True when the root split is stacked top-to-bottom at `area`: a
    /// static (or turned) `Rows` split, or a `Cols` one auto-stacked because
    /// `area` is narrower than [`STACK_BELOW`].
    pub fn stacked_at(&self, area: Rect) -> bool {
        self.layout.root_axis_at(area) == Orientation::Rows
    }

    /// The root split's percentages in effect (the user's or the default),
    /// for persistence and tests.
    pub fn current_ratio(&self) -> Vec<u16> {
        self.layout.root_shares()
    }

    /// The root split's runtime ratio override, if one is set.
    pub fn ratio(&self) -> Option<&[u16]> {
        self.layout.root_override()
    }

    /// The root split's runtime orientation override, if one is set.
    pub fn orientation(&self) -> Option<Orientation> {
        self.layout.root_turned()
    }

    /// Sets the root split's shares; `false` (and no change) when `pcts`
    /// does not have one percentage per child. Normalised to sum 100.
    pub fn set_ratio(&mut self, pcts: &[u16]) -> bool {
        self.layout.set_root_shares(pcts)
    }

    /// Sets the root split's orientation.
    pub fn set_orientation(&mut self, orientation: Orientation) {
        self.layout.set_root_axis(orientation);
    }

    /// Whether a side-by-side root split stacks below [`STACK_BELOW`]
    /// (`true`, the default) or stays side by side at every width
    /// (playtest E3, Recast's `side` layout).
    pub fn set_narrow_stack(&mut self, on: bool) {
        self.layout.set_root_narrow_stack(on);
    }

    /// Turns the root split (keyboard [`Action::SplitToggle`]); the first
    /// toggle moves off the static direction.
    pub fn toggle_orientation(&mut self) {
        let _ = self.layout.turn_root();
    }

    /// Puts `boundary` back to its default share (Q1 Resize panes `0`): the
    /// two panes keep their combined size, the others are untouched. Out of
    /// range: no-op.
    pub fn reset_boundary(&mut self, boundary: usize) {
        let _ = self.layout.reset(boundary);
    }

    /// Applies a persisted `[layout.<tool>]` pair: an orientation and/or a
    /// ratio. A ratio of the wrong arity (or a tool whose pane count
    /// changed) is ignored, never a panic.
    pub fn apply_layout(&mut self, orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        self.layout.legacy_apply(orientation, ratio);
    }

    /// Moves `boundary` by `delta_cells` along its split's axis (positive
    /// grows the earlier pane), clamped so neither neighbour drops below
    /// [`MIN_PANE_COLS`] / [`MIN_PANE_ROWS`]. An unknown `boundary` is a
    /// no-op.
    pub fn resize_boundary(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        let _ = self.layout.resize(boundary, delta_cells, area);
    }

    /// Grows (positive) or shrinks (negative) the focused pane by
    /// `delta_cells` along its nearest resizable split: the boundary on its
    /// trailing side, or its leading side when it is the last child.
    pub fn resize_focused(&mut self, delta_cells: i32, area: Rect) {
        let _ = self.layout.resize_pane(self.focus, delta_cells, area);
    }

    /// The thin (1-cell) boundary rectangles between panes inside `area`,
    /// each tagged with its boundary number. A boundary next to a zero-size
    /// pane (a hidden deck member) is skipped: there is nothing to grab.
    #[cfg(test)]
    pub fn gutters(&self, area: Rect) -> Vec<(usize, Rect)> {
        self.gutters_in(area, crate::shell::Geometry::Flush)
    }

    /// [`Self::gutters`] in `geo` ([`Self::rects_in`]): drawn, the lens
    /// shell's `│` separator and the lower pane's header rule.
    pub fn gutters_in(&self, area: Rect, geo: crate::shell::Geometry) -> Vec<(usize, Rect)> {
        self.layout.fit(area, geo).gutter_rects()
    }
}

/// Boundaries from here up are the right edges of a table's columns, not
/// splits between panes: they drag, move in Resize panes and are saved the
/// same way ([`Resizable::saved_columns`]).
pub const COLUMN_BOUNDARY: usize = 100;

/// Records tool `tool`'s pane gutters into `hits` and notes the pane-layout
/// `area` (see [`PANES_AREA_NOTE`]), to be called right after a tool draws
/// its panes with [`PaneSet::rects`]. Single-pane sets add no gutter.
pub fn note_pane_gutters(hits: &mut HitMap, tool: TabId, panes: &PaneSet, area: Rect) {
    note_gutters(
        hits,
        tool,
        area,
        &panes.gutters_in(area, crate::shell::Geometry::Drawn),
    );
}

/// Records the pane-layout `area` (so the app can map a resize delta) and one
/// [`HitTarget::PaneGutter`] per `(boundary, rect)` for a tool whose layout is
/// hand-rolled rather than a flat [`PaneSet::rects`] (Proxy, Logger, …). Empty
/// gutter rects are skipped by the hit map. A stacked splitter is the lower
/// pane's header rule, which also carries controls (view switches, deck
/// titles, badges): the gutter takes only the rule cells no control already
/// claims ([`HitMap::push_beneath_controls`]).
pub fn note_gutters(hits: &mut HitMap, tool: TabId, area: Rect, gutters: &[(usize, Rect)]) {
    hits.note(tool, PANES_AREA_NOTE, crate::hit::LayoutNote::Area(area));
    for &(boundary, rect) in gutters {
        let target = HitTarget::PaneGutter { tool, boundary };
        if rect.height == 1 {
            hits.push_beneath_controls(rect, target);
        } else {
            hits.push(rect, target);
        }
    }
}

/// [`note_gutters`] for a tool that records its gutters after its panes drew
/// (PL: Jobs, Ritual), when each pane has already pushed a region over its
/// whole rect, border or rule row included: a one-row gutter takes only the
/// cells no control claimed ([`HitMap::push_beneath_controls`]), so a
/// button on that row keeps its click.
pub fn note_gutters_late(hits: &mut HitMap, tool: TabId, area: Rect, gutters: &[(usize, Rect)]) {
    hits.note(tool, PANES_AREA_NOTE, crate::hit::LayoutNote::Area(area));
    for &(boundary, rect) in gutters {
        hits.push_beneath_controls(rect, HitTarget::PaneGutter { tool, boundary });
    }
}

/// One resizable boundary of a hand-rolled layout (Proxy/Logger/Scanner/…):
/// the first part's percentage of the split axis, with a runtime override on
/// top of a static default. Reused by the bespoke tools so each needs only to
/// place the gutter and call [`SplitPct::resize`]; the flat [`PaneSet`] handles
/// its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitPct {
    default: u16,
    pct: Option<u16>,
}

impl SplitPct {
    /// A split whose first part is `default` percent until resized.
    pub const fn new(default: u16) -> Self {
        Self { default, pct: None }
    }

    /// The first part's percentage in effect (override or default).
    pub fn pct(&self) -> u16 {
        self.pct.unwrap_or(self.default)
    }

    /// The override, if the user resized it (persistence).
    pub fn value(&self) -> Option<u16> {
        self.pct
    }

    /// Moves the boundary by `delta_cells` along an axis of `span` cells, so
    /// neither part drops below `min` cells (clamped). `span == 0` is a no-op.
    pub fn resize(&mut self, delta_cells: i32, span: u16, min: u16) {
        let span = i64::from(span);
        if span <= 0 {
            return;
        }
        let min_pct = (i64::from(min) * 100).div_euclid(span).min(50);
        let delta_pct = layout::cells_as_pct(delta_cells, span);
        let next = (i64::from(self.pct()) + delta_pct).clamp(min_pct, 100 - min_pct);
        self.pct = Some(u16::try_from(next).unwrap_or(self.default));
    }

    /// Back to the default share (Q1 Resize panes `0`): no override, so the
    /// saved key is removed rather than set to the default (PL2).
    pub fn reset(&mut self) {
        self.pct = None;
    }

    /// Sets the override to `pct` (clamped to 1..=99); ignores `None`.
    pub fn apply(&mut self, pct: Option<u16>) {
        if let Some(p) = pct {
            self.pct = Some(p.clamp(1, 99));
        }
    }
}

/// What Quick Cast fires at (QC1, [`Sources::quick_cast_source`]): the
/// focused request editor's message, its selection (an empty span is the
/// caret) and where the request goes.
#[derive(Debug, Clone)]
pub struct QuickCastSource {
    /// The request as shown (edits included).
    pub message: HttpMessage,
    /// The selected bytes, or an empty span at the caret.
    pub span: hexe_core::http::Span,
    /// Where the cast's requests go.
    pub target: Target,
    /// The discovered insertion point it fires at (the insertion dropdown,
    /// QC2): its span is [`Self::span`] and `encoding = "context"` uses its
    /// own encoding. `None` for a manual selection (classified on compile).
    pub point: Option<hexe_core::insertion::InsertionPoint>,
    /// The history row the request was loaded from
    /// ([`Sources::insertion_base_row`]): a check row's scan task names it.
    pub base_row: Option<hexe_core::history::HistoryId>,
}

/// Why Quick Cast cannot run on the focused pane: not a request editor.
/// Toasts read `Quick Cast · <why>` ([`quick_cast_toast`]); menu rows show
/// the bare reason.
pub const QUICK_CAST_NO_REQUEST: &str = "focus a request first";
/// Why Quick Cast cannot run: the request has no known destination.
pub const QUICK_CAST_NO_TARGET: &str = "this request has no target — set one in Recast first";
/// [`QUICK_CAST_NO_TARGET`] in Recast, whose target bar sets it.
pub const QUICK_CAST_NO_TARGET_RECAST: &str =
    "this request has no target — set one in the target bar first";
/// [`QUICK_CAST_NO_TARGET`] in a Ritual tab.
pub const QUICK_CAST_NO_TARGET_RITUAL: &str =
    "this request has no target — set the tab's target first";
/// Why a `wrap` cast (or a check) needs bytes, not a caret.
pub const QUICK_CAST_NEEDS_SELECTION: &str = "select the bytes to fuzz first";

/// `Quick Cast · <why>`: the one toast pattern of Quick Cast (sentence
/// case after the prefix).
pub fn quick_cast_toast(why: &str) -> String {
    format!("Quick Cast · {why}")
}

impl QuickCastSource {
    /// The source for request editor `editor` going to `target`: its
    /// selection, else its caret. Refuses a non-request or empty message and
    /// a missing target.
    pub fn from_editor(editor: &Editor, target: Option<Target>) -> Result<Self, &'static str> {
        let message = editor.message();
        if message.kind() != hexe_core::http::MessageKind::Request || message.is_empty() {
            return Err(QUICK_CAST_NO_REQUEST);
        }
        let target = target.ok_or(QUICK_CAST_NO_TARGET)?;
        let span = editor
            .selection()
            .unwrap_or_else(|| hexe_core::http::Span::empty(editor.cursor()));
        Ok(Self {
            message: message.clone(),
            span,
            target,
            point: None,
            base_row: None,
        })
    }
}

/// A tool's focused message editor (see [`ToolView::focused_editor`]).
#[derive(Debug, Clone, Copy)]
pub struct FocusedEditor<'a> {
    /// The editor.
    pub editor: &'a Editor,
    /// Which `[editors]` entry applies.
    pub context: EditorContext,
    /// Temp file name for an external editor, without `.http`
    /// (`recast-request`).
    pub stem: &'static str,
}

/// What `go to id…` found (U6, shell.md L11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoTo {
    /// The row is selected and in view.
    Found,
    /// The row is not among the rows the current filter shows.
    NotInFilter,
    /// The store is asked where the row is; the list selects it or says it
    /// is not in the filter when the answer arrives.
    Pending,
    /// The focused view has no rows with ids.
    Unsupported,
}

/// A Mark rows command on the focused list (Q1, shell.md L22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkCmd {
    /// Mark or unmark the cursor row.
    Toggle,
    /// Mark every row shown (capped at [`MARK_CAP`]).
    All,
    /// Drop every mark.
    Clear,
}

/// Most rows Mark rows marks at once (`a`, shell.md L22).
pub const MARK_CAP: usize = 500;

/// A tool's palette rows for now ([`ToolView::palette_rows`]): titles by
/// action id, and disabled rows by action id with their reason.
pub type PaletteRows = (
    Vec<(&'static str, String)>,
    Vec<(&'static str, &'static str)>,
);

/// A top-level tool. Implementors supply identity and panes; focus
/// traversal, scrolling and empty-state rendering have defaults.
pub trait ToolView: fmt::Debug {
    /// Which tool this is.
    fn id(&self) -> ToolId;

    /// The tool's name where the app names the active tool (the status
    /// line's `Tool › Pane`). A built-in's is its tab title; a plugin tab's
    /// is a runtime string that also names its plugin.
    fn title(&self) -> &str {
        self.id().title()
    }

    /// What the plugin declared, when this is a plugin's tab; `None` for
    /// every built-in. A plugin tab has no [`ToolId`] of its own
    /// ([`ToolView::id`] answers with Extensions for it), so code that
    /// must tell the two apart asks here or, better, the tab registry's
    /// key.
    fn plugin_spec(&self) -> Option<&hexe_core::plugin::ViewSpec> {
        None
    }

    /// The plugin tab this is, when it is one (TV4): the app binds its
    /// keymap context, reads its actions for the palette and the help,
    /// and nothing else of the app needs to know the type.
    fn plugin_tab(&self) -> Option<&plugin_tab::PluginTab> {
        None
    }

    /// [`ToolView::plugin_tab`], mutably.
    fn plugin_tab_mut(&mut self) -> Option<&mut plugin_tab::PluginTab> {
        None
    }

    /// Tool-level keybinding context (`[proxy]`, `[recast]`, …), if any.
    fn tool_context(&self) -> Option<Context> {
        None
    }

    /// The tool's panes.
    fn panes(&self) -> &PaneSet;

    /// The tool's panes, mutably.
    fn panes_mut(&mut self) -> &mut PaneSet;

    /// Pane rectangles inside `area`, in reading order.
    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        self.panes().rects(area)
    }

    /// The tab's resizable splits and saved layouts (TV6a). The default is
    /// the tab's own [`PaneSet`], which resizes as one flat split; a tab
    /// with a layout of its own implements [`Resizable`] and answers with
    /// itself ([`resizable_self`]).
    fn resizable(&self) -> &dyn Resizable {
        self.panes()
    }

    /// [`ToolView::resizable`], mutably.
    fn resizable_mut(&mut self) -> &mut dyn Resizable {
        self.panes_mut()
    }

    // ---- Q1: Mark rows, bench, navigation-menu counts ----------------------

    /// The tab's Mark rows and bench answers (TV6b). `None` (the default)
    /// is a tab with neither: no marks and an empty bench ([`marks_of`]
    /// gives those defaults). A tab with either implements [`Marks`] and
    /// answers with itself ([`marks_self`]).
    fn marks(&self) -> Option<&dyn Marks> {
        None
    }

    /// [`ToolView::marks`], mutably.
    fn marks_mut(&mut self) -> Option<&mut dyn Marks> {
        None
    }

    // ---- U2/U5/U6: the lens shell's data ------------------------------------

    /// The tab's lens shell data (TV6d): its context line, exchange line,
    /// width level, navigation-menu count and Space menu rows. `None` (the
    /// default) is a tab with none of its own: the old defaults (its name in
    /// the context line's chip through [`context_line_of`], no count, no
    /// strip row, no go-to-id). A tab with any implements [`LensData`] and
    /// answers with itself ([`lens_data_self`]).
    fn lens_data(&self) -> Option<&dyn LensData> {
        None
    }

    /// [`ToolView::lens_data`], mutably.
    fn lens_data_mut(&mut self) -> Option<&mut dyn LensData> {
        None
    }

    /// The tab's lifecycle hooks (TV6e): attach, show, hide, its timer,
    /// quit, and the config and project notices. `None` (the default) is a
    /// tab with none of its own: every hook is a no-op and it has no timer.
    /// A tab with any implements [`Lifecycle`] and answers with itself
    /// ([`lifecycle_self`]).
    fn lifecycle(&self) -> Option<&dyn Lifecycle> {
        None
    }

    /// [`ToolView::lifecycle`], mutably.
    fn lifecycle_mut(&mut self) -> Option<&mut dyn Lifecycle> {
        None
    }

    /// The tab's own modals and dialog answers (TV6f): the keys and window
    /// it names in the status line, whether it captures keys, what quitting
    /// would stop, the answers to the dialogs it asked and a context menu
    /// opening. `None` (the default) is a tab with none of its own: no
    /// modal (`None`, `false`), nothing held, and a dialog answer or a
    /// menu opening is dropped. A tab with any implements [`Modal`] and
    /// answers with itself ([`modal_self`]).
    fn modal(&self) -> Option<&dyn Modal> {
        None
    }

    /// [`ToolView::modal`], mutably.
    fn modal_mut(&mut self) -> Option<&mut dyn Modal> {
        None
    }

    /// What the tab tells the tutorial (TV6g): the facts its named checks
    /// read, whether an intrusive row is on screen for the live tip, and
    /// the Settings chapter's preview and tip rows. `None` (the default) is
    /// a tab with nothing to tell: [`ToolFacts::default`] (read through
    /// [`tutorial_facts_of`]), no intrusive row, and the preview and rows
    /// are dropped. A tab with any implements [`TutorialFacts`] and answers
    /// with itself ([`tutorial_self`]).
    ///
    /// [`ToolFacts::default`]: crate::tutorial::check::ToolFacts
    fn tutorial(&self) -> Option<&dyn TutorialFacts> {
        None
    }

    /// [`ToolView::tutorial`], mutably.
    fn tutorial_mut(&mut self) -> Option<&mut dyn TutorialFacts> {
        None
    }

    /// What the tab offers as a source (TV6c): the request editor that
    /// hosts insertion mode and its target, what Send to Scry, Render,
    /// Create finding, Quick Cast and Scry take from the focused pane, the
    /// graph node its selection stands on, and an Oracle payload's note.
    /// `None` (the default) is a tab that offers none: every `Option` is
    /// `None`, Create finding and Quick Cast say why not, and Scry's anchor
    /// and the pivots are left alone ([`sources_of`] gives those defaults).
    /// A tab with any implements [`Sources`] and answers with itself
    /// ([`sources_self`]).
    fn sources(&self) -> Option<&dyn Sources> {
        None
    }

    /// [`ToolView::sources`], mutably.
    fn sources_mut(&mut self) -> Option<&mut dyn Sources> {
        None
    }

    /// The node of the selected row of the view's tab list, when it has
    /// one drawn (eye candy fades the row the selection moved to).
    fn selected_row(&self) -> Option<hexe_core::tree::NodeId> {
        None
    }

    /// True when `Tab` (`forward`) or `Shift+Tab` would leave the tool's last
    /// (first) focusable pane: with the rail shown the app then focuses the
    /// rail instead (Tab order rail → list → exchange, L2).
    fn focus_at_edge(&self, forward: bool) -> bool {
        let panes = self.panes();
        let n = panes.specs().len();
        if forward {
            panes.focus() + 1 >= n
        } else {
            panes.focus() == 0
        }
    }

    /// Focuses the tool's first (`first`) or last focusable pane: the rail
    /// handed focus on with `Tab` (or back with `Shift+Tab`).
    fn focus_edge(&mut self, first: bool) {
        let n = self.panes().specs().len();
        let pane = if first { 0 } else { n.saturating_sub(1) };
        let _ = self.focus_pane(pane);
    }

    /// Focus chain (innermost first) when pane `pane` is focused.
    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = Vec::with_capacity(2);
        if let Some(spec) = self.panes().specs().get(pane) {
            chain.push(spec.context);
        }
        chain.extend(self.tool_context());
        chain
    }

    /// The view's subtree of the window's semantic tree and its resolve
    /// table, for the dispatcher (ST3, `semantic-tree.md` §7, §14): its
    /// `Place` / `Lens` node keyed under the window root. Required (ST6.2:
    /// the `Opaque` shim is gone), so a view without a tree does not
    /// compile (rule 10).
    fn tree(&self) -> crate::dispatch::LensTree;

    /// The view's own page on the left bar while it is shown (F9,
    /// `semantic-tree.md` §8.2): its entries and the width it asks for.
    /// `None` (the default): the rail's places page.
    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        None
    }

    /// The subtree of the page's entry `id` (keyed `id`), its actions
    /// resolved under `at` (the entry's id: the rail's id and `id`, never
    /// the slot). Its nodes may be `FOCUSED` and carry a context: they join
    /// the focus path and the keymap chain like the view's own nodes.
    fn side_entry(
        &self,
        _id: &str,
        _at: hexe_core::tree::NodeId,
        _resolve: &mut Vec<(
            hexe_core::tree::NodeId,
            hexe_core::tree::ActionName,
            crate::action::Action,
        )>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        None
    }

    /// Moves the keys into the view's page on the left bar
    /// (`shell.rail_focus` while the page shows: the bar's content is the
    /// page, and `Tab` at the view's edge stays in the view). False when
    /// the page takes no keys.
    fn side_focus(&mut self) -> bool {
        false
    }

    /// The wheel over the page scrolls the view's own pane under the pointer
    /// (its rows carry the pane). False (the default): the page keeps the
    /// wheel and nothing moves.
    fn side_wheel(&self) -> bool {
        false
    }

    /// How the page's entry `id` draws (its forms for the bar role, pure),
    /// from its `node` in `view`, the rail's tree and resolve table (the
    /// entry's children and their presses), with the frame's `cx` (theme,
    /// key labels, whether focus is drawn).
    fn side_item<'a>(
        &'a self,
        _id: &str,
        _node: &'a crate::tree::Node,
        _view: &'a crate::dispatch::View,
        _cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        None
    }

    /// Focus chain of the focused pane, innermost first (`global` implicit).
    fn focus_chain(&self) -> Vec<Context> {
        self.pane_chain(self.panes().focus())
    }

    /// Title of the focused pane (status bar: `Tool › Pane`). A built-in's
    /// is a constant; a plugin tab's comes from its view.
    fn focused_title(&self) -> &str {
        let panes = self.panes();
        panes.specs().get(panes.focus()).map_or("", |s| s.title)
    }

    /// The one-line text field with the keys, if one has them: the app
    /// opens it in the larger editor (PT042-A, rule 12: the field role's
    /// [`crate::ui::roles::field::EXPAND`]) and writes the text back
    /// here, then sends an empty [`Action::Paste`] so the view reacts as to
    /// any edit. A view with a text field in its tree has this (the
    /// vocabulary test `field_editor::tests` fails on one that does not).
    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        None
    }

    /// The message editor in the focused pane, if it has one; app-level
    /// editor actions (Open in external editor, C4) act on it. The app
    /// then sends the result back as an [`Action`] through
    /// [`ToolView::handle`], which must route it to this same editor.
    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        None
    }

    /// A right press at `at` (E3), before [`ToolView::context_menu`]: the
    /// app has focused the pane under the pointer; the tool moves its
    /// caret, row or tab selection there unless the press is inside the
    /// current selection, so the menu acts on what is under the pointer.
    fn point_at(&mut self, _at: &MouseAt, _cx: &mut ToolCx) {}

    /// The context menu for `at` (E3): the focused pane's for
    /// [`MenuTarget::Keyboard`] (anchored at its caret or selected row),
    /// or for what lies under the pointer (the app anchors it there).
    /// Every item must be a palette action. `None`: no menu here.
    fn context_menu(&self, _at: &MenuTarget) -> Option<Menu> {
        None
    }

    /// The focused list's column menu (UX-01-02: sort, show or hide
    /// columns), titled with the column it starts on; what a right press on
    /// the list's header opens. `None`: the focused pane has no header.
    fn column_menu(&self) -> Option<(String, Menu)> {
        None
    }

    /// The row a keyboard-opened context menu starts on when it is
    /// enabled (UA2: the Scry's Show in Traffic), instead of the first
    /// row. The default starts on the first row.
    fn menu_default(&self) -> Option<Action> {
        None
    }

    /// UX-03-03 #3: whether a hint for `action` is a promise this pane can
    /// keep now (a hint is drawn only when its action is enabled here).
    fn hint_enabled(&self, _action: &Action) -> bool {
        true
    }

    /// What a click on the hint for `action` runs, where that is `action`
    /// aimed at the thing on screen (the held message): a second click then
    /// never acts on the next one. `None`: the action itself.
    fn aimed(&self, _action: &Action) -> Option<Action> {
        None
    }

    /// Status-bar hints for the focused pane, highest priority first.
    fn hints(&self) -> &'static [Hint] {
        let panes = self.panes();
        panes.specs().get(panes.focus()).map_or(&[], |s| s.hints)
    }

    /// Moves focus to the next pane (Tab).
    fn focus_next(&mut self) {
        self.panes_mut().focus_next();
    }

    /// Moves focus to the previous pane (Shift+Tab).
    fn focus_prev(&mut self) {
        self.panes_mut().focus_prev();
    }

    /// What the palette shows for this tool's actions now (PC6 §13.13):
    /// titles that name what an action would act on, and the actions
    /// that cannot run with the reason their row is disabled with, each
    /// by action id. The default changes no row.
    fn palette_rows(&self) -> PaletteRows {
        PaletteRows::default()
    }

    /// The tool itself, for tests that inspect a concrete tool's state
    /// inside a running app (`None` unless the tool opts in).
    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// [`Self::as_any`], mutably.
    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }

    /// Focuses pane `pane` (click); false if there is no such pane.
    fn focus_pane(&mut self, pane: usize) -> bool {
        self.panes_mut().set_focus(pane)
    }

    /// Scrolls `pane` by `delta` lines without moving focus (wheel over
    /// it; `wheel` is the `Action::Scroll` itself, for panes that map the
    /// pointer, like an embedded editor).
    fn scroll_pane(&mut self, pane: usize, delta: i32, _wheel: &Action, _cx: &mut ToolCx) {
        self.panes_mut().scroll_by(pane, delta);
    }

    /// Layout feedback recorded by this tool's last render (see
    /// [`crate::hit::LayoutNote`]). Returns true if that changed what the
    /// tool would draw (the app then redraws once).
    fn on_layout(&mut self, _hits: &HitMap, _index: TabId) -> bool {
        false
    }

    /// Sees every engine notice (history rows, intercept queue changes,
    /// replies to this tool's [`EngineHandle`] requests), whether or not
    /// the tool is active. Must be quick: start slow work through
    /// `cx.engine()` and wait for its reply notice.
    fn on_engine(&mut self, _notice: &EngineNotice, _cx: &mut ToolCx) {}

    /// Takes a request routed to this tool (`SendToRecast` goes to
    /// Recast, `SendToRitual` to Ritual). False if the tool cannot
    /// take it yet; the app then says so.
    fn receive(&mut self, _request: &AppRequest, _cx: &mut ToolCx) -> bool {
        false
    }

    /// Transmuter's working recipe (TX-T9, the `Current recipe` row of
    /// Transmute with recipe…); `None` for every other tool.
    fn working_recipe(&self) -> Option<&hexe_core::recipe::Recipe> {
        None
    }

    /// The number the item taken last by [`ToolView::receive`] got
    /// (Scry's `#N`), so a caller can name it. Default: none.
    fn received_id(&self) -> Option<u32> {
        None
    }

    /// Handles an action routed to this tool while it is active.
    fn handle(&mut self, action: &Action, _cx: &mut ToolCx) -> Handled {
        match action {
            Action::FocusNext => {
                self.focus_next();
                Handled::Yes
            }
            Action::FocusPrev => {
                self.focus_prev();
                Handled::Yes
            }
            _ => handle_pane_navigation(self.panes_mut(), action),
        }
    }

    /// Draws the tool into `area` and records its hit regions. `index` is
    /// the tool's position in the tab bar.
    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        let panes = self.panes();
        let area_for_panes = panes.rects_in(area, cx.theme.shell.geometry());
        for (i, rect) in area_for_panes.iter().copied().enumerate() {
            let chain = self.pane_chain(i);
            render_placeholder_pane(panes, i, &chain, rect, frame, cx);
            hits.push(
                rect,
                HitTarget::Pane {
                    tool: index,
                    pane: i,
                },
            );
        }
        crate::shell::draw_separators(frame.buffer_mut(), &area_for_panes, cx.theme);
        note_pane_gutters(hits, index, panes, area);
    }
}

/// The resizable splits of a tab and the layouts it saves per view (TV6a):
/// what a gutter drag, the resize keys, Resize panes and `[layout.<tab>]`
/// ask of it. Reached through [`ToolView::resizable`], never by type.
///
/// [`PaneSet`] implements it (the flat split every provided method
/// drives), and a tab hands out its `PaneSet` by default, so a tab that
/// implements nothing still resizes. A tab with a layout of its own
/// implements the trait and points the accessors at itself
/// ([`resizable_self`]).
pub trait Resizable {
    /// The `PaneSet` the provided methods drive: the tab's own
    /// ([`ToolView::panes`]).
    fn split_panes(&self) -> &PaneSet;

    /// [`Resizable::split_panes`], mutably.
    fn split_panes_mut(&mut self) -> &mut PaneSet;

    // ---- resizable split panes ---------------------------------------------
    //
    // The default implementations drive the flat `PaneSet` (Recast, Extensions,
    // Target › Services, Oracle). Tools with a hand-rolled, multi-level layout
    // (Proxy, Logger, Scanner, Findings, Canary, Scry) override them to
    // resize their own `SplitPct` boundaries; `boundary` indices match the
    // `HitTarget::PaneGutter` they record while rendering.

    /// Snapshot of this tool's split ratio(s) at a drag's start, so each drag
    /// event resizes from the origin (no drift). Opaque; paired with
    /// [`Resizable::restore_split_ratio`].
    fn split_ratio(&self) -> Vec<u16> {
        self.split_panes().layout().snapshot()
    }

    /// Restores a [`Resizable::split_ratio`] snapshot before re-resizing.
    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        self.split_panes_mut().layout_mut().restore(ratio);
    }

    /// True when a drag on `boundary` is read along the vertical (row) axis at
    /// `area` — a horizontal divider.
    fn split_boundary_horizontal(&self, boundary: usize, area: Rect) -> bool {
        self.split_panes()
            .layout()
            .boundary_horizontal(boundary, area)
    }

    /// Moves `boundary` by `delta_cells` within the layout `area`.
    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        self.split_panes_mut()
            .resize_boundary(boundary, delta_cells, area);
    }

    /// Keyboard grow (`+`) / shrink (`-`) of the focused (or primary) pane.
    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        self.split_panes_mut().resize_focused(delta_cells, area);
    }

    /// Turns the focused pane's nearest split (keyboard `SplitToggle`).
    fn toggle_split(&mut self) {
        let focus = self.split_panes().focus();
        let _ = self.split_panes_mut().layout_mut().turn_pane(focus);
    }

    /// Turns the split owning `boundary` (Resize panes' turn). A tool with a
    /// hand-rolled layout keeps its own [`Resizable::toggle_split`].
    fn toggle_split_at(&mut self, _boundary: usize) {
        self.toggle_split();
    }

    /// The shell command a turn runs instead of [`Self::toggle_split`]
    /// (playtest E3: Recast's turn picks a layout and saves it); `area` is
    /// the pane-layout area the last frame drew. `None` (the default):
    /// the split itself turns.
    fn turn_command(&self, _area: Option<Rect>) -> Option<crate::shell::quick_menu::ShellCmd> {
        None
    }

    /// The layout to persist to `[layout.<id>]`: `(orientation, ratio)`, each
    /// `None` until the user resized this tool.
    fn split_persist(&self) -> (Option<Orientation>, Option<Vec<u16>>) {
        self.split_panes().layout().legacy_persist()
    }

    /// Applies a persisted `[layout.<id>]` at startup (bad/stale values
    /// ignored, never a panic).
    fn apply_split(&mut self, orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        self.split_panes_mut().apply_layout(orientation, ratio);
    }

    /// Puts split `boundary` back to its default (Q1 Resize panes `0`).
    fn reset_split(&mut self, boundary: usize) {
        self.split_panes_mut().reset_boundary(boundary);
    }

    // ---- PL2: layouts saved per view ---------------------------------------
    //
    // `[layout.<tool>]` holds the default view's old `orientation`/`ratio`
    // pair (read only, for a tree-backed view); `[layout.<tool>.<view>]`
    // each view's own table: `tree` for a view laid out by a layout tree,
    // the pair for a hand-rolled one. Every view is saved and restored, not
    // only the one shown.

    /// The views of this tool whose layout is saved, the default view first
    /// (its id names `[layout.<tool>.<view>]`; the old `[layout.<tool>]`
    /// pair is read as its own).
    fn layout_views(&self) -> &'static [&'static str] {
        &[layout::MAIN_VIEW]
    }

    /// The layout tree of view `view`, when it is laid out by one (saved as
    /// `tree`); `None` for a hand-rolled layout, saved as its pair
    /// ([`Resizable::view_pair`]).
    fn view_tree(&self, view: usize) -> Option<&layout::LayoutTree> {
        (view == 0).then(|| self.split_panes().layout())
    }

    /// [`Resizable::view_tree`], mutably (restore).
    fn view_tree_mut(&mut self, view: usize) -> Option<&mut layout::LayoutTree> {
        if view == 0 {
            Some(self.split_panes_mut().layout_mut())
        } else {
            None
        }
    }

    /// The `orientation`/`ratio` pair of a hand-rolled view `view` (`None`s:
    /// its default, nothing to keep).
    fn view_pair(&self, view: usize) -> (Option<Orientation>, Option<Vec<u16>>) {
        if view == 0 {
            self.split_persist()
        } else {
            (None, None)
        }
    }

    /// Applies a saved pair to view `view` (the old `[layout.<tool>]` one
    /// for the default view, a hand-rolled view's own otherwise).
    fn apply_view_pair(
        &mut self,
        view: usize,
        orientation: Option<Orientation>,
        ratio: Option<&[u16]>,
    ) {
        if view == 0 {
            self.apply_split(orientation, ratio);
        }
    }

    /// The column widths to keep in `[layout.<tool>] columns`: `None` for a
    /// tool whose columns have no set widths, `Some(None)` while all are at
    /// their defaults (the key is removed).
    fn saved_columns(&self) -> Option<Option<String>> {
        None
    }

    /// Applies saved column widths ([`Resizable::saved_columns`]).
    fn apply_columns(&mut self, _text: &str) {}

    /// Why Resize panes is refused when the tool drew no gutter (shell.md
    /// L21: `one pane here`); a tool whose view has a split elsewhere says
    /// how to reach it.
    fn no_split_reason(&self) -> &'static str {
        "one pane here"
    }
}

impl Resizable for PaneSet {
    fn split_panes(&self) -> &PaneSet {
        self
    }

    fn split_panes_mut(&mut self) -> &mut PaneSet {
        self
    }
}

/// The two [`ToolView`] accessors of a tab that implements [`Resizable`]
/// itself; one line in its `ToolView` impl. Both come from here so that a
/// tab cannot answer reads itself and writes through its `PaneSet`.
macro_rules! resizable_self {
    () => {
        fn resizable(&self) -> &dyn $crate::tools::Resizable {
            self
        }

        fn resizable_mut(&mut self) -> &mut dyn $crate::tools::Resizable {
            self
        }
    };
}
pub(crate) use resizable_self;

/// Mark rows (shell.md L22) and the bench of a tab (TV6b): the marked set
/// of its focused list and how many items it holds for its Bench row. Reached
/// through [`ToolView::marks`], never by type; every method keeps the old
/// default, so a tab implements only what it answers.
pub trait Marks {
    /// True while the focused pane is a list that takes marks (Mark rows,
    /// shell.md L22). `false` by default: the mode row is then disabled.
    fn marks_supported(&self) -> bool {
        false
    }

    /// How many rows are marked.
    fn marked_count(&self) -> usize {
        0
    }

    /// Runs a mark command on the focused list; a toast to show, if any
    /// (`a` over the cap).
    fn mark(&mut self, _cmd: MarkCmd) -> Option<String> {
        None
    }

    /// True when [`MarkCmd::Toggle`] already moves the cursor to the next
    /// row itself (Recast's bench, Q3), so the app does not scroll after it.
    fn mark_advances(&self) -> bool {
        false
    }

    /// True when row `row` of pane `pane` (as its [`HitTarget::Row`]) is
    /// marked: the app draws the `+` cue on it.
    fn is_marked_row(&self, _pane: usize, _row: u64) -> bool {
        false
    }

    /// `Act on N marked`: the list's menu for the marked set; `None` with
    /// nothing marked.
    fn marked_menu(&self) -> Option<Menu> {
        None
    }

    /// How many items a Bench tool holds (Recast requests, Ritual attacks,
    /// scan tasks): the count on its rail row. At zero the shell draws the
    /// shared empty state instead of the tool
    /// ([`crate::shell::bench::render_empty`]).
    fn bench_count(&self) -> usize {
        0
    }

    /// True while the tab has something of its own to show, so the shared
    /// empty state must not stand in for it. The items by default; a tab
    /// that lists more than its items (Scanner: issues of the passive
    /// checks, with no scan task) says so here. The Bench row's number
    /// stays [`Marks::bench_count`].
    fn bench_has_content(&self) -> bool {
        self.bench_count() > 0
    }
}

/// The [`Marks`] answers of a tab without the capability: the provided
/// defaults (no marks, an empty bench).
struct NoMarks;

impl Marks for NoMarks {}

/// `tool`'s [`Marks`] answers, or the old defaults when it has none: the
/// one place the fallback is written.
pub fn marks_of(tool: &dyn ToolView) -> &dyn Marks {
    tool.marks().unwrap_or(&NoMarks)
}

/// The two [`ToolView`] accessors of a tab that implements [`Marks`]; one
/// line in its `ToolView` impl, so both name the same object.
macro_rules! marks_self {
    () => {
        fn marks(&self) -> Option<&dyn $crate::tools::Marks> {
            Some(self)
        }

        fn marks_mut(&mut self) -> Option<&mut dyn $crate::tools::Marks> {
            Some(self)
        }
    };
}
pub(crate) use marks_self;

/// The lens shell's data of a tab (TV6d): the context line (U2, L7), the
/// exchange line and width level (U5), the navigation-menu count (Q1) and
/// the Space menu's Find and Act rows (U6, U8). Reached through
/// [`ToolView::lens_data`], never by type; every method but
/// [`LensData::context_line`] keeps the old default, so a tab implements
/// only what it answers.
/// UX-01-05: the Scry rows (mark the shown response as A, compare with
/// A) a tool showing responses offers in the Space menu.
pub const SCRY_SPACE_ROWS: [(Action, &str); 2] = [
    (
        Action::ScryOverlay(crate::scry::ScryOverlayCmd::Anchor),
        "mark response as A",
    ),
    (
        Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare),
        "compare with A",
    ),
];

pub trait LensData {
    /// The lens shell's context line for this tool (U2, `shell.md` L7):
    /// its chip, views, filter, chips and count, as data built from state
    /// (never a scan). A tab without [`LensData`] shows its name in the
    /// chip (a tool with no lens, L13; [`context_line_of`]).
    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a>;

    /// Lens shell (U2): true when the tool's first row is a sub-tab strip
    /// that the context line replaces. The app then hands the tool an area
    /// that starts on the context line's row, so the tool's layout (and
    /// every geometry it derives from that area) keeps that row, and the
    /// tool leaves it undrawn.
    fn strip_row(&self) -> bool {
        false
    }

    /// The count the navigation menu shows beside this tool or its lens
    /// (hosts, findings, running jobs); `None` for none.
    fn menu_count(&self) -> Option<u64> {
        None
    }

    // ---- U6: the Space menu's Find rows ---------------------------------

    /// True when the focused view is a Traffic list whose rows have ids,
    /// so `go to id…` and `search bodies` apply (Proxy history, the Logger).
    fn goes_to_id(&self) -> bool {
        false
    }

    /// Selects row `id` in the focused Traffic list (`go to id…`, U6).
    fn go_to_id(&mut self, _id: hexe_core::history::HistoryId, _cx: &mut ToolCx) -> GoTo {
        GoTo::Unsupported
    }

    /// Opens the Traffic filter with body search on (`search bodies`, U6);
    /// false when the focused view has no such filter.
    fn search_bodies(&mut self, _cx: &mut ToolCx) -> bool {
        false
    }

    // ---- U5: width levels and the rail -------------------------------------

    /// The exchange column's header (`#id · source · time of day`, L7) for
    /// the exchange shown beside the list or opened; drawn by the app over
    /// the column the tool noted under [`crate::shell::levels::EXCHANGE_SLOT`].
    fn exchange_line(
        &self,
        _now: std::time::SystemTime,
    ) -> Option<crate::shell::exchange_line::ExchangeLine> {
        None
    }

    /// The terminal's width level (U5, L3), told before every layout
    /// feedback ([`ToolView::on_layout`]) so event handling lays out as the
    /// frame did. No-op by default.
    fn set_level(&mut self, _level: crate::shell::levels::Level) {}

    /// Playtest E3: the Traffic layout this view draws (`None`: not a
    /// Traffic view).
    fn traffic_layout(&self) -> Option<crate::tools::traffic_layout::TrafficLayout> {
        None
    }

    /// Playtest E3: draw with Traffic layout `layout` from the next frame
    /// (the config's on every reload, the layout action's at once). No-op
    /// by default.
    fn set_traffic_layout(&mut self, _layout: crate::tools::traffic_layout::TrafficLayout) {}

    /// Playtest E3: Recast's layout (`None`: not Recast).
    fn recast_layout(&self) -> Option<crate::tools::recast::layout::RecastLayout> {
        None
    }

    /// Playtest E3: draw Recast in `layout` from the next frame (the
    /// config's on every reload, the layout action's at once). No-op by
    /// default.
    fn set_recast_layout(&mut self, _layout: crate::tools::recast::layout::RecastLayout) {}

    /// The Space menu's Act rows for this tool's selection, when they are not
    /// the request verbs (U8: the Map's host, service and path rows, `map.md`
    /// §6). Each is still looked up in the selection's own menu for its
    /// disabled reason. `None` (the default): the request verbs.
    fn space_act_rows(&self) -> Option<Vec<(Action, &'static str)>> {
        None
    }

    /// UX-01-05: actions of this tool reached only from the palette before,
    /// drawn in the Space menu's App column under the tool's name (no
    /// letters; arrows, Tab, Enter and the mouse). At most four.
    fn space_tool_rows(&self) -> Vec<(Action, &'static str)> {
        Vec::new()
    }

    // ---- UX-01-03: back to the top ----------------------------------------

    /// UX-03-03 #2: makes a request the insertion host (the selected row's
    /// exchange, its request focused); true if that changed anything.
    fn open_for_insertion(&mut self) -> bool {
        false
    }

    /// Returns the shown view to its top state (an opened exchange or a
    /// peek closes, focus back on the list); false when it already is
    /// there. Re-selecting the lens shown and `‹ back` run it.
    fn pop_top(&mut self) -> bool {
        false
    }

    /// True while the shown view is drilled in (an opened exchange), so the
    /// exchange line draws `‹ back`.
    fn drilled_in(&self) -> bool {
        false
    }
}

/// `tool`'s context line, or the old default when it has no [`LensData`]:
/// its name in the chip (a tool with no lens, L13). The one place that
/// fallback is written; the other [`LensData`] defaults are `None`, `false`
/// or a no-op.
pub fn context_line_of<'a>(
    tool: &'a dyn ToolView,
    cx: &RenderCx,
) -> crate::shell::context_line::ContextLine<'a> {
    match tool.lens_data() {
        Some(l) => l.context_line(cx),
        None => crate::shell::context_line::ContextLine::chip(tool.id().title()),
    }
}

/// The two [`ToolView`] accessors of a tab that implements [`LensData`];
/// one line in its `ToolView` impl, so both name the same object.
macro_rules! lens_data_self {
    () => {
        fn lens_data(&self) -> Option<&dyn $crate::tools::LensData> {
            Some(self)
        }

        fn lens_data_mut(&mut self) -> Option<&mut dyn $crate::tools::LensData> {
            Some(self)
        }
    };
}
pub(crate) use lens_data_self;

/// The lifecycle hooks of a tab (TV6e): the engine coming up, the tab
/// shown and hidden, its timer, quit, and the config and project notices.
/// Reached through [`ToolView::lifecycle`] / [`ToolView::lifecycle_mut`],
/// never by type; every method keeps the old no-op default, so a tab
/// implements only the hooks it answers.
pub trait Lifecycle {
    /// When the tool next wants [`Lifecycle::on_tick`] (a debounce timer).
    fn deadline(&self) -> Option<Instant> {
        None
    }

    /// Called once `now` reaches [`Lifecycle::deadline`].
    fn on_tick(&mut self, _now: Instant, _cx: &mut ToolCx) {}

    /// The engine just became available (`cx.engine()` is `Some`); tools
    /// that missed notices while it started can query now.
    fn on_attach(&mut self, _cx: &mut ToolCx) {}

    /// The `[render]` settings or the terminal graphics changed (config
    /// reload, end of the startup probe): response panes drop their render
    /// results and render again what they show (R2). `enabled` is
    /// `[render] enabled`; `timeout` is the hard render timeout shown
    /// while pending (R5); `renderers` is `[render.renderer]`, kept so a
    /// pinned renderer can be named in a fresh render's pending label
    /// (QA-620).
    fn render_config(
        &mut self,
        _enabled: bool,
        _timeout: Duration,
        _renderers: hexe_core::render::Choices,
        _cx: &mut ToolCx,
    ) {
    }

    /// The tool stopped being the active one (another tab was selected):
    /// response panes cancel an in-flight render so a slow one does not
    /// burn CPU unseen (R5 QA-543).
    fn on_hide(&mut self, _cx: &mut ToolCx) {}

    /// The service actions or `[wordlists]` changed (config reload, S3):
    /// what was asked of the engine about them is stale.
    fn actions_config(&mut self, _cx: &mut ToolCx) {}

    /// The `[findings]` settings, at startup and on every config reload
    /// (V4: the duplicate-hint threshold).
    fn findings_config(&mut self, _settings: &crate::config::settings::FindingsSettings) {}

    /// The config hexe runs with: at startup and after every reload that
    /// changed it (J5: Settings shows it and edits its `config.toml`).
    fn config_applied(
        &mut self,
        _config: &std::sync::Arc<crate::config::Config>,
        _cx: &mut ToolCx,
    ) {
    }

    /// A reload failed; the last good config stays in effect (J5: Settings
    /// shows the problem).
    fn config_failed(&mut self, _error: &crate::config::ConfigError, _cx: &mut ToolCx) {}

    /// The open project (name, directory), at startup and on a switch (J5:
    /// Settings lists the project layer).
    fn project_shown(&mut self, _name: &str, _dir: Option<&std::path::Path>) {}

    /// hexe is about to exit (quit or project switch): hand what must be
    /// saved to the engine now (V0); its shutdown waits for the write.
    fn on_quit(&mut self, _cx: &mut ToolCx) {}

    /// The tool just became the active one.
    fn on_show(&mut self, _cx: &mut ToolCx) {}

    /// The tool was picked again while it is the active one (its row on
    /// the rail, the navigation menu). No-op by default.
    fn on_reselect(&mut self) {}

    /// This session is the example project (Q7): what the tool starts new
    /// items with may differ (Recast's tabs fix `Content-Length` on cast,
    /// QA-2050). No-op by default.
    fn example_project(&mut self) {}
}

/// The two [`ToolView`] accessors of a tab that implements [`Lifecycle`];
/// one line in its `ToolView` impl, so both name the same object.
macro_rules! lifecycle_self {
    () => {
        fn lifecycle(&self) -> Option<&dyn $crate::tools::Lifecycle> {
            Some(self)
        }

        fn lifecycle_mut(&mut self) -> Option<&mut dyn $crate::tools::Lifecycle> {
            Some(self)
        }
    };
}
pub(crate) use lifecycle_self;

/// The modals and dialogs of a tab (TV6f): what its own modal puts in the
/// status line, whether it reads keys raw, what quitting would stop in it,
/// and the answers to the dialogs it asked. Reached through
/// [`ToolView::modal`] / [`ToolView::modal_mut`], never by type; every
/// method keeps the old default, so a tab implements only what it answers.
pub trait Modal {
    /// The keys of a tool-drawn modal for the status bar (`⏎ add · Space
    /// toggle · A all · Esc skip all`; the short form when `wide` is
    /// false), shown ahead of any toast (QA-404). `None` by default.
    fn modal_keys(&self, _wide: bool) -> Option<&'static str> {
        None
    }

    /// A tool-drawn modal that names itself in the status line like a
    /// window (`Rerun scan │ Intercept off   Tab next field · …`, mock 4):
    /// its title and its hints, whose keys come from the live keymap. Takes
    /// precedence over [`Modal::modal_keys`]. `None` by default.
    fn modal_window(&self) -> Option<(&'static str, &'static [Hint])> {
        None
    }

    /// What quitting would stop in this tool, one line each (`2 Ritual
    /// attacks will stop`), for the quit dialog.
    fn held(&self) -> Vec<String> {
        Vec::new()
    }

    /// True while the tool draws a modal of its own (Recast's rename
    /// dialog): the status bar then shows no hints at all, as for the
    /// app's dialogs (the modal prints its own keys).
    fn modal_open(&self) -> bool {
        false
    }

    /// True while the open modal is one the tutorial's cards may light
    /// (the typed Edit command, playtest G2): its tour and tip show over
    /// it. Every other modal hides them (`tour.md` §11).
    fn modal_hosts_cards(&self) -> bool {
        false
    }

    /// True while the tool wants the next key raw, before the keymap (the
    /// keymap editor's capture, J2): it then arrives as
    /// [`Action::CapturedKey`].
    fn captures_keys(&self) -> bool {
        false
    }

    /// The answer to the dialog `id` this tool opened with
    /// [`AppRequest::Confirm`] or [`AppRequest::ConfirmWhenFree`]. Match
    /// it by id ([`crate::dialog::Questions`]), never by order: dialogs
    /// open and close out of turn. One the app could not show arrives
    /// here as not confirmed.
    fn on_dialog(&mut self, _id: DialogId, _confirmed: bool, _cx: &mut ToolCx) {}

    /// [`Self::on_dialog`] for a dialog with a checkbox
    /// ([`crate::dialog::DialogCheck`]), saying whether it was ticked.
    /// Defaults to `on_dialog`, ignoring the box.
    fn on_dialog_checked(
        &mut self,
        id: DialogId,
        confirmed: bool,
        _checked: bool,
        cx: &mut ToolCx,
    ) {
        self.on_dialog(id, confirmed, cx);
    }

    /// Extra button `n` of dialog `id` ([`crate::dialog::DialogExtra`])
    /// was pressed: the dialog closed, the tool takes the next step
    /// (`Choose file…`, `Edit command…`). Defaults to a cancel.
    fn on_dialog_extra(&mut self, id: DialogId, _n: u8, cx: &mut ToolCx) {
        self.on_dialog(id, false, cx);
    }

    /// A context menu of this tool is about to open (QA-145): a chance to
    /// ask the engine again for what may have changed outside hexe (a tool
    /// installed, a wordlist file created). The menu is rebuilt when the
    /// answer arrives.
    fn menu_opening(&mut self, _cx: &mut ToolCx) {}
}

/// The two [`ToolView`] accessors of a tab that implements [`Modal`]; one
/// line in its `ToolView` impl, so both name the same object.
macro_rules! modal_self {
    () => {
        fn modal(&self) -> Option<&dyn $crate::tools::Modal> {
            Some(self)
        }

        fn modal_mut(&mut self) -> Option<&mut dyn $crate::tools::Modal> {
            Some(self)
        }
    };
}
pub(crate) use modal_self;

/// What a tab tells the tutorial (TV6g): the facts its named checks and
/// live tips read, an intrusive row on screen, and the Settings chapter's
/// preview and tip rows. Reached through [`ToolView::tutorial`] /
/// [`ToolView::tutorial_mut`], never by type; every method keeps the old
/// default, so a tab implements only what it answers.
pub trait TutorialFacts {
    /// What the tutorial's named checks read (Q6, `tour.md` §6.2): the
    /// tool's view below its lens, its selection, its list, the request and
    /// response it shows, attempts, findings. Read after a state change,
    /// never in render; the default reports nothing.
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        crate::tutorial::check::ToolFacts::default()
    }

    /// The tutorial's Settings chapter started (`true`) or ended (Q8): while
    /// on, the tool applies its changes in memory only
    /// ([`AppRequest::PreviewConfig`]) and writes nothing. Only Settings
    /// acts on it.
    fn tutorial_preview(&mut self, _on: bool) {}

    /// A tutorial chapter started (`true`) or ended (SC2): the Scanner lists
    /// active issues only while one runs. Only the Scanner acts on it.
    fn tutorial_running(&mut self, _on: bool) {}

    /// Settings › Tutorial's rows besides the mode (Q8): the tips with their
    /// boxes. Only Settings acts on it.
    fn tutorial_rows(&mut self, _rows: crate::tutorial::SettingsRows) {}

    /// True while the tool lists an out-of-band scan task that is listening
    /// for late hits or was reopened by one (SC3, the Scanner's first-visit
    /// card). Read after a state change, never in render.
    fn oob_task_on_screen(&self) -> bool {
        false
    }

    /// True while the tool shows an intrusive action row (U9: the Map
    /// card's Next row marked `!`), for the live tip. Read after a state
    /// change, never in render.
    fn intrusive_on_screen(&self) -> bool {
        false
    }

    /// True while the tool shows the card of a host with five or more
    /// requests and no tags (EG5b, the tags live tip). Read after a state
    /// change, never in render.
    fn untagged_busy_host_on_screen(&self) -> bool {
        false
    }

    /// True while the Transmuter's recipe view shows an empty recipe over
    /// some input (TX-T17, the Suggest live tip). Read after a state
    /// change, never in render.
    fn empty_recipe_over_input(&self) -> bool {
        false
    }

    /// True while the Scanner's Issue detail shows a pair issue's strip
    /// (SC5, the pair live tip). Read after a state change, never in
    /// render.
    fn pair_issue_on_screen(&self) -> bool {
        false
    }

    /// True while the Proxy history list is shown and its hide list alone
    /// hides rows (playtest B8, the `assets` live tip). Read after a state
    /// change, never in render.
    fn assets_hidden_on_screen(&self) -> bool {
        false
    }

    /// True while Traffic › proxy is filtered by words alone, the filter
    /// field closed (playtest E9, the filter-language live tip). Read
    /// after a state change, never in render.
    fn plain_filter_on_screen(&self) -> bool {
        false
    }

    /// True while Traffic › proxy's filter field is open (playtest E9, the
    /// filter tour). Read after a state change, never in render.
    fn filter_field_open(&self) -> bool {
        false
    }

    /// True while a Traffic view shows its peek under the list (playtest
    /// E3, the `peek-resize` live tip). Read after a state change, never
    /// in render.
    fn peek_on_screen(&self) -> bool {
        false
    }

    /// True while the tool shows its request above its response in an
    /// area `width` cells wide (playtest E3, Recast's `recast-layout` live
    /// tip). Read after a state change, never in render.
    fn panes_stacked_at(&self, _width: u16) -> bool {
        false
    }

    /// True while Settings shows a match-and-replace rule selected and no
    /// form over it (MR, the `match-replace` tour). Read after a state
    /// change, never in render.
    fn rule_row_selected(&self) -> bool {
        false
    }
}

/// `tool`'s tutorial facts: its own answer, else the old default
/// ([`crate::tutorial::check::ToolFacts::default`]) for a tab without
/// [`TutorialFacts`]. The one fallback, so a call site stays one line.
pub fn tutorial_facts_of(tool: &dyn ToolView) -> crate::tutorial::check::ToolFacts {
    tool.tutorial()
        .map_or_else(crate::tutorial::check::ToolFacts::default, |t| {
            t.tutorial_facts()
        })
}

/// The two [`ToolView`] accessors of a tab that implements
/// [`TutorialFacts`]; one line in its `ToolView` impl, so both name the
/// same object.
macro_rules! tutorial_self {
    () => {
        fn tutorial(&self) -> Option<&dyn $crate::tools::TutorialFacts> {
            Some(self)
        }

        fn tutorial_mut(&mut self) -> Option<&mut dyn $crate::tools::TutorialFacts> {
            Some(self)
        }
    };
}
pub(crate) use tutorial_self;

/// The request insertion mode (M6) is on. Its points, marks, bytes and target
/// belong to this one only, so the mode ends when the tool shows another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointsOn {
    /// A row of Traffic.
    Row(hexe_core::history::HistoryId),
    /// A Recast tab.
    Tab(hexe_core::recast::TabId),
}

/// What a tab offers as a source (TV6c): the request editor that hosts
/// insertion mode (M6) with its target and history row, what Send to
/// Scry (H3), the Render view's sends (E6), Create finding (V3), Quick
/// Cast (QC1) and Scry take from the focused pane, the entity its
/// selection stands on in the graph (M9b, EG5) and an Oracle payload's
/// note (K6). Reached through [`ToolView::sources`] /
/// [`ToolView::sources_mut`], never by type; every method keeps the old
/// default, so a tab implements only what it answers.
pub trait Sources {
    /// The request a match-and-replace rule test runs on (MR): the row
    /// selected in Traffic, as the client sent it. `None` by default.
    fn rule_test_source(&self) -> Option<crate::tools::settings::rules::Sample> {
        None
    }

    /// The focused **request** and its editor, for insertion-reveal mode (M6)
    /// to open on: shown as text and given the keys. `None` (the default)
    /// means this tool cannot host insertion mode from its focused pane right
    /// now (a response pane, a non-request tool). Must return the same editor
    /// [`ToolView::focused_editor`] reports, so the point hit regions line up
    /// with the overlays.
    fn insertion_host(&mut self) -> Option<(PointsOn, &mut Editor)> {
        None
    }

    /// The request whose points can be on screen right now: the one a request
    /// pane shows as text and with the keys. `None` (the default): there is
    /// none, and insertion mode ends.
    fn points_shown(&self) -> Option<PointsOn> {
        None
    }

    /// The editor holding request `on`, whatever is on screen: insertion mode
    /// paints its marks there and takes them off again.
    fn points_editor(&mut self, _on: PointsOn) -> Option<&mut Editor> {
        None
    }

    /// Where a quick scan fired from this tool's focused request should go
    /// (M6): the request's destination ([`hexe_core::net::Target`]). `None`
    /// when the tool cannot host insertion mode or does not know a target.
    /// The scan is scope-checked against this target by the engine.
    fn insertion_target(&self) -> Option<hexe_core::net::Target> {
        None
    }

    /// What Quick Cast (QC1) fires at from the focused pane: a **request**
    /// editor's message, selection (or caret) and target, built with
    /// [`QuickCastSource::from_editor`] over the same editor
    /// [`ToolView::focused_editor`] reports. `Err` says why not (the default:
    /// [`QUICK_CAST_NO_REQUEST`], for response panes and non-HTTP editors).
    fn quick_cast_source(&self) -> Result<QuickCastSource, &'static str> {
        Err(QUICK_CAST_NO_REQUEST)
    }

    /// The history row the insertion-mode request was loaded from (Q5: a
    /// scan task names it, `Request #14`). `None` (the default) for a
    /// request with no row (a Recast draft); the scan keeps a copy of the
    /// bytes either way.
    fn insertion_base_row(&self) -> Option<hexe_core::history::HistoryId> {
        None
    }

    /// Writes what is still being typed in a field over part of this tab's
    /// message, before something reads the message. False: it was refused,
    /// the field stays open and says why. `true` by default: no such field.
    fn settle_field(&mut self, _cx: &mut ToolCx) -> bool {
        true
    }

    /// What Save to file (E7) takes: the shown exchange's messages as
    /// stored, whole (never a viewer's cut or decoded bytes), and its URL
    /// for the suggested name. `None` (the default): nothing to save here.
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        None
    }

    /// What Send to Scry (`part`) takes from the focused pane when it
    /// is a message list (H3): the selected row's request or response.
    /// `None` (the default) lets the app take the focused editor's
    /// selection or message instead, so editors need no override.
    fn compare_source(&self, _part: ComparePart) -> Option<CompareSource> {
        None
    }

    /// What Scry's *Mark response as A* / *Compare with A* take from this
    /// tool: the shown request/response pair, with a label and a key naming
    /// it. `None` (the default): this tool has nothing to compare.
    fn scry_source(&self) -> Option<crate::scry::ScryItem> {
        None
    }

    /// Scry's anchor A changed: `key` is the anchored item's
    /// [`ScryItem::key`](crate::scry::ScryItem::key) (`None`: no anchor), so
    /// the tool can badge what is anchored. Default: nothing to badge.
    fn scry_anchor_changed(&mut self, _key: Option<&str>) {}

    /// The rows marked to compare, for a tool whose lists mark rows
    /// (SCRY2: Scanner; the app decides what `scry.compare` does with two,
    /// one or no marks). `None` (the default): no row marks, the anchor
    /// flow applies.
    fn scry_marks(&self) -> Option<crate::scry::marks::ScryMarks> {
        None
    }

    /// What Send to Transmuter and Send to Scry take from the focused
    /// pane when it shows a Render view (E6): its selected text as shown,
    /// else the response. `None` (the default): no Render view is focused,
    /// so the app takes the focused editor's selection or message.
    fn render_source(&self) -> Option<crate::render_view::RenderSource> {
        None
    }

    /// What Create finding from this and Add as evidence take from the
    /// focused pane (V3): the selected row or the shown exchange, with the
    /// focused editor's selection as the first highlight. `Err` says why
    /// there is nothing (a menu row's reason: `no request selected`,
    /// toasted as `Nothing to record · …`); an `Err` that starts upper
    /// case is a whole toast, shown as is (S7: `No SMB result yet · …`).
    fn finding_source(&self) -> Result<findings::source::FindingSource, &'static str> {
        Err(findings::source::NO_SOURCE)
    }

    /// The toast when Send response to Scry finds no response here
    /// (H3; Recast has no rows, so it says to send first).
    fn no_response_toast(&self) -> &'static str {
        "No response here · select a row with one"
    }

    /// What the tool's **current selection** stands on in the entity graph
    /// (M9b, EG5): the request, host, port, endpoint, param, credential or
    /// finding, as the most specific world ref the tool knows (a Map method
    /// row is its method endpoint, not the path; a request-editor token its
    /// old param, cookie or value node until the world resolves it, see
    /// [`Sources::graph_selection`]). The pivot popup asks the world for
    /// its pivots to lead the context menu (menu-layout §7.2); the Act
    /// menu's title and the Apprentice window's "about" read it too.
    /// Resolved from the selected row / focused pane, not the pointer cell
    /// (the app has already moved the selection under a right press via
    /// [`ToolView::point_at`]). `None` (the default) when nothing under the
    /// cursor is in the graph. Pure: the app queries the engine off the UI
    /// thread.
    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        None
    }

    /// A param or cookie name selected in a request editor, with where the
    /// request was sent (EG5, spec P3): the popup resolves it against the
    /// world off the UI thread, to the param of that request's endpoint or
    /// the whole-project name. `None` (the default) when the selection is no
    /// param or cookie name; [`Sources::graph_node`] is used then.
    fn graph_selection(&self) -> Option<GraphSelection> {
        None
    }

    /// The history rows `tag.edit` tags (TAGS): the marked rows, else the
    /// selected one; a Recast attempt's. `None` by default.
    fn tag_target(&self) -> Option<crate::tags::TagTarget> {
        None
    }

    /// Why this tool, whose requests take tags, has nothing to tag now;
    /// `None`: it has no requests of its own.
    fn no_tag_target(&self) -> Option<&'static str> {
        None
    }

    /// The tags new casts of a request sent on from here should carry: the
    /// selected row's (TAGS).
    fn origin_tags(&self) -> Vec<String> {
        Vec::new()
    }

    /// How many times a tag was picked in the left panel, once the list
    /// shows the last one's rows (none while it reads them).
    fn tag_found(&self) -> Option<u32> {
        None
    }

    /// The one tag the list is filtered by, if it is by one.
    fn filter_tag(&self) -> Option<String> {
        None
    }

    /// What `graph.tag_add` / `graph.tag_remove` / `graph.note_edit` edit
    /// (EG5b): the entity on screen that is selected. The default is
    /// [`Sources::graph_node`]; the Map edits the card on screen and the
    /// Graph view its standing entity.
    fn edit_entity(&self) -> Option<hexe_core::graph::view::EntityRef> {
        self.graph_node()
    }

    /// The context menu's `Edit` group (EG5b, spec P5b): `Some` only where
    /// the menu is an entity's own (the Map's card and tree, the Graph
    /// view), never on an action list such as Services' `Run ▸`. Carries
    /// why its rows are disabled, when they are. The default has none.
    fn menu_edit(&self) -> Option<MenuEdit> {
        None
    }

    /// Adjusts the pivots the world answered for `entity` before the menu
    /// shows them (QA-2222: the Map widens "requests under" to every traffic
    /// name its row counts). The default keeps them as answered.
    fn adjust_pivots(
        &self,
        _entity: &hexe_core::graph::view::EntityRef,
        _pivots: &mut [hexe_core::graph::Pivot],
    ) {
    }

    /// Where an Oracle payload inserted into the focused editor goes,
    /// as the payload's note (`Recast #3`, `Intercept · shop.test`; K6).
    /// Built from local state only.
    fn payload_note(&self) -> Option<String> {
        None
    }
}

/// The [`Sources`] answers of a tab without the capability: the provided
/// defaults (no source of any kind, the default reasons and toast).
struct NoSources;

impl Sources for NoSources {}

/// `tool`'s [`Sources`] answers, or the old defaults when it has none: the
/// one place the fallback for the reads is written. The two writes
/// ([`Sources::insertion_host`], [`Sources::scry_anchor_changed`]) go
/// through [`ToolView::sources_mut`], where `None` is the old default (no
/// host, nothing to badge).
pub fn sources_of(tool: &dyn ToolView) -> &dyn Sources {
    tool.sources().unwrap_or(&NoSources)
}

/// What `tool`'s selection stands on in the entity graph: its own
/// [`Sources::graph_node`], else the nearest entity on its tree's focus
/// path (ST6.4, `semantic-tree.md` §6: a node with an `entity`, such as a
/// plugin's `Rows` row, pivots with no code of its view's own). What the
/// pivot popup, the Act menu and the Apprentice's "about" ask.
pub fn graph_node_of(tool: &dyn ToolView) -> Option<hexe_core::graph::view::EntityRef> {
    sources_of(tool)
        .graph_node()
        .or_else(|| crate::dispatch::View::ported(tool.tree()).focus_entity())
}

/// The two [`ToolView`] accessors of a tab that implements [`Sources`];
/// one line in its `ToolView` impl, so both name the same object.
macro_rules! sources_self {
    () => {
        fn sources(&self) -> Option<&dyn $crate::tools::Sources> {
            Some(self)
        }

        fn sources_mut(&mut self) -> Option<&mut dyn $crate::tools::Sources> {
            Some(self)
        }
    };
}
pub(crate) use sources_self;

/// Default handling shared by placeholder panes: focus cycling, keyboard
/// scrolling of the focused pane, click-to-focus.
pub fn handle_pane_navigation(panes: &mut PaneSet, action: &Action) -> Handled {
    let focus = panes.focus();
    let scroll = |panes: &mut PaneSet, d: i32| {
        panes.scroll_by(focus, d);
        Handled::Yes
    };
    match action {
        Action::FocusNext => {
            panes.focus_next();
            Handled::Yes
        }
        Action::FocusPrev => {
            panes.focus_prev();
            Handled::Yes
        }
        Action::ScrollUp => scroll(panes, -1),
        Action::ScrollDown => scroll(panes, 1),
        Action::PageUp => scroll(panes, -PAGE_LINES),
        Action::PageDown => scroll(panes, PAGE_LINES),
        // Home/End on a placeholder pane (roles-tables §2.2): the same
        // clamp `scroll_by` uses.
        Action::ScrollTop => {
            if let Some(off) = panes.scroll.get_mut(focus) {
                *off = 0;
            }
            Handled::Yes
        }
        Action::ScrollBottom => {
            let max = panes
                .specs
                .get(focus)
                .map_or(0, |s| s.empty.len().saturating_sub(1));
            if let Some(off) = panes.scroll.get_mut(focus) {
                *off = u16::try_from(max).unwrap_or(u16::MAX);
            }
            Handled::Yes
        }
        // Editors get arrows as typed keys (text-entry rule).
        Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
            Key::Up => scroll(panes, -1),
            Key::Down => scroll(panes, 1),
            Key::PageUp => scroll(panes, -PAGE_LINES),
            Key::PageDown => scroll(panes, PAGE_LINES),
            _ => Handled::No,
        },
        Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
            match at.target.as_ref().and_then(HitTarget::pane) {
                Some((_, pane)) if panes.set_focus(pane) => Handled::Yes,
                _ => Handled::No,
            }
        }
        _ => Handled::No,
    }
}

/// Wheel delta in lines for `dir` (horizontal wheels do nothing yet).
pub fn wheel_delta(dir: ScrollDir, lines: u16) -> i32 {
    match dir {
        ScrollDir::Up => -i32::from(lines),
        ScrollDir::Down => i32::from(lines),
        ScrollDir::Left | ScrollDir::Right => 0,
    }
}

/// A pane's chrome: the header rule only ([`lens_block`], U1).
pub fn pane_block<'a>(title: &'a str, focused: bool, theme: &Theme) -> PaneBlock<'a> {
    pane_block_marked(title, focused, false, theme)
}

/// A pane's chrome from [`pane_block`]: a [`Block`], plus (lens shell) the
/// header rule's title, drawn at render time so it is cut to the rule's
/// width with `…` (shell.md L5, QA-1529) instead of clipping silently.
#[derive(Debug, Clone)]
pub struct PaneBlock<'a> {
    block: Block<'a>,
    /// Lens: the rule's title (rule cell, name, meta), drawn by `render`.
    title: Option<Line<'a>>,
    /// Lens: cells before the title's text (rule cell, space, marker).
    lead: u16,
    /// Lens: cells right-aligned top titles take (they are never covered).
    right: u16,
}

impl<'a> PaneBlock<'a> {
    /// A lens header rule: `block` (no title of its own) with `title` drawn
    /// over its rule, cut to fit; `lead` cells of it are never cut.
    pub fn rule(block: Block<'a>, title: Line<'a>, lead: u16) -> Self {
        Self {
            block,
            title: Some(title),
            lead,
            right: 0,
        }
    }

    /// The area inside the chrome (as [`Block::inner`]).
    pub fn inner(&self, area: Rect) -> Rect {
        self.block.inner(area)
    }

    /// Adds a top title (as [`Block::title`]); a right-aligned one is kept
    /// clear of the lens title.
    #[must_use]
    pub fn title<T: Into<Line<'a>>>(mut self, title: T) -> Self {
        let line: Line<'a> = title.into();
        if self.title.is_some() && line.alignment == Some(Alignment::Right) {
            let w = u16::try_from(line.width()).unwrap_or(u16::MAX);
            self.right = self.right.saturating_add(w);
        }
        self.block = self.block.title(line);
        self
    }
}

impl<'a> From<Block<'a>> for PaneBlock<'a> {
    fn from(block: Block<'a>) -> Self {
        Self {
            block,
            title: None,
            lead: 0,
            right: 0,
        }
    }
}

impl ratatui::widgets::Widget for PaneBlock<'_> {
    fn render(self, area: Rect, buf: &mut ratatui::buffer::Buffer) {
        self.block.render(area, buf);
        let Some(title) = self.title else {
            return;
        };
        if area.is_empty() {
            return;
        }
        // The closing rule cell (or the right-aligned titles) stays clear.
        let avail = area.width.saturating_sub(self.right.max(1));
        let spans = cut_rule_title(title.spans, avail, self.lead);
        buf.set_line(area.x, area.y, &Line::from(spans), area.width);
    }
}

/// Fewest cells a cut rule title keeps (shell.md L5: "not below 6 cells").
pub const MIN_RULE_TITLE: u16 = 6;

/// A lens rule title's `spans` (the last one the trailing space) cut to
/// `max` cells with `…` at the cut, cell-width aware; `lead` cells (the
/// rule cell, a space, the focus marker) are never cut, and the title text
/// keeps at least [`MIN_RULE_TITLE`] cells (the area clips the rest).
pub(crate) fn cut_rule_title(spans: Vec<Span<'_>>, max: u16, lead: u16) -> Vec<Span<'_>> {
    let cells = |s: &Span| crate::ui::width(&s.content);
    let total = spans.iter().map(cells).fold(0u16, u16::saturating_add);
    if total <= max || spans.is_empty() {
        return spans;
    }
    let max = max.max(lead.saturating_add(MIN_RULE_TITLE).saturating_add(1));
    let mut spans = spans;
    let tail = spans.pop();
    // Text cells: everything but the trailing space.
    let mut left = max.saturating_sub(tail.as_ref().map_or(0, cells));
    let mut out = Vec::with_capacity(spans.len().saturating_add(1));
    for s in spans {
        let w = cells(&s);
        if w < left {
            left -= w;
            out.push(s);
            continue;
        }
        // Two extra cells make sure the cut ends in `…` even when the span
        // alone would just fit (more text follows it).
        let cut = crate::ui::ellipsize(&format!("{}  ", s.content), left);
        out.push(Span::styled(cut, s.style));
        break;
    }
    out.extend(tail);
    out
}

/// [`pane_block`] for a pane whose editor has a caveat (binary, encoded,
/// chunked, a `Content-Length` mismatch, …): under the lens shell, while the
/// pane is not focused, its rule shows a `!` in `warn` right after the
/// title's name (`Request ! · 275 B`, shell.md L9), since the status line
/// only carries the focused editor's caveat.
pub fn pane_block_marked<'a>(
    title: &'a str,
    focused: bool,
    caveat: bool,
    theme: &Theme,
) -> PaneBlock<'a> {
    lens_block(title, focused, caveat && !focused, theme)
}

/// Cells a control right-aligned in a pane's top rule keeps clear of the
/// pane's right edge: the one closing rule cell (shell.md L5).
pub const RULE_END_INSET: u16 = 1;

/// Cells the lens caveat marker adds to a title ([`pane_block_marked`]): 2
/// (` !`) when it is drawn, else 0. For callers that place rule controls
/// after the title from its width.
pub fn caveat_mark_width(caveat: bool, focused: bool, _theme: &Theme) -> u16 {
    if caveat && !focused {
        2
    } else {
        0
    }
}

/// The lens shell's pane chrome (shell.md L5, L6): the header rule only, so
/// `inner` loses the top row and no column. One rule cell, then the title
/// one cell in (`rect.x + 1`, so title-relative
/// control math is shared), the fill, and one rule cell at the right edge.
/// Focused: `━` in `border_focus`, `▸ Title` bold accent; otherwise `─` in
/// `border`, title `text`. The meta after the title's first ` · ` is
/// `text_muted`; `mark` adds the unfocused caveat `!` in `warn`.
fn lens_block<'a>(title: &str, focused: bool, mark: bool, theme: &Theme) -> PaneBlock<'a> {
    let (glyph, border_type, rule) = if focused {
        (
            crate::shell::RULE_FOCUS,
            BorderType::Thick,
            Style::default().fg(theme.border_focus),
        )
    } else {
        (
            crate::shell::RULE,
            BorderType::Plain,
            Style::default().fg(theme.border),
        )
    };
    let (name, meta) = match title.split_once(" · ") {
        Some((name, meta)) => (name, Some(meta)),
        None => (title, None),
    };
    let name_style = if focused {
        theme.accented()
    } else {
        Style::default().fg(theme.text)
    };
    let mut spans = vec![Span::styled(glyph, rule)];
    if focused {
        spans.push(Span::styled(format!(" {FOCUS_MARKER}{name}"), name_style));
    } else {
        spans.push(Span::styled(format!(" {name}"), name_style));
    }
    if mark {
        spans.push(Span::styled(" !", Style::default().fg(theme.warn)));
    }
    if let Some(meta) = meta {
        spans.push(Span::styled(format!(" · {meta}"), theme.muted()));
    }
    spans.push(Span::styled(" ", name_style));
    let lead = crate::ui::width(glyph)
        .saturating_add(1)
        .saturating_add(if focused {
            crate::ui::width(FOCUS_MARKER)
        } else {
            0
        });
    PaneBlock::rule(
        Block::default()
            .borders(Borders::TOP)
            .border_type(border_type)
            .border_style(rule)
            .style(theme.base()),
        Line::from(spans),
        lead,
    )
}

/// Characters after which an over-long word (a path, a URL) may break.
const WORD_BREAKS: &[char] = &['/', '\\', '-', '_', '.', '?', '&', '=', ':', ','];

/// `lines` ready for a centred, word-wrapped empty state `width` cells wide
/// (QA-2106): a line holding a word wider than `width` (a file path) is
/// wrapped here, at spaces and then after a separator (`/`, `-`, `.` …), so
/// `…/ca/hexe-ca-cert.pem` breaks before the file name, not inside it; only
/// a run with no separator at all is cut. Every other line is left to the
/// paragraph's own word wrap, unchanged.
pub(crate) fn wrap_empty_lines(lines: Vec<Line<'static>>, width: u16) -> Vec<Line<'static>> {
    let w = usize::from(width);
    if w == 0 {
        return lines;
    }
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        if !text
            .split_whitespace()
            .any(|word| usize::from(crate::ui::width(word)) > w)
        {
            out.push(line);
            continue;
        }
        // (char, style) cells, then break tokens: a run of spaces, or a run
        // of other characters cut after each separator.
        let cells: Vec<(char, Style)> = line
            .spans
            .iter()
            .flat_map(|s| s.content.chars().map(move |c| (c, s.style)))
            .collect();
        let mut tokens: Vec<Vec<(char, Style)>> = Vec::new();
        let mut cur: Vec<(char, Style)> = Vec::new();
        for cell in cells {
            let space = cell.0.is_whitespace();
            if cur
                .last()
                .is_some_and(|(p, _)| p.is_whitespace() != space || WORD_BREAKS.contains(p))
            {
                tokens.push(std::mem::take(&mut cur));
            }
            cur.push(cell);
        }
        if !cur.is_empty() {
            tokens.push(cur);
        }
        let cell_w = |c: char| usize::from(crate::ui::width(c.encode_utf8(&mut [0; 4])));
        let mut rows: Vec<Vec<(char, Style)>> = vec![Vec::new()];
        let mut used = 0usize;
        for token in tokens {
            let space = token.first().is_some_and(|(c, _)| c.is_whitespace());
            let tw: usize = token.iter().map(|(c, _)| cell_w(*c)).sum();
            if space {
                // Spaces never start a row; at the end of one they drop.
                if used > 0 && used + tw <= w {
                    used += tw;
                    if let Some(r) = rows.last_mut() {
                        r.extend(token);
                    }
                } else if used > 0 {
                    rows.push(Vec::new());
                    used = 0;
                }
                continue;
            }
            if used + tw > w && used > 0 {
                // A row never ends in the spaces before a break.
                if let Some(r) = rows.last_mut() {
                    while r.last().is_some_and(|(c, _)| c.is_whitespace()) {
                        let _ = r.pop();
                    }
                }
                rows.push(Vec::new());
                used = 0;
            }
            for cell in token {
                let cw = cell_w(cell.0);
                if used + cw > w && used > 0 {
                    rows.push(Vec::new());
                    used = 0;
                }
                used += cw;
                if let Some(r) = rows.last_mut() {
                    r.push(cell);
                }
            }
        }
        for row in rows.into_iter().filter(|r| !r.is_empty()) {
            let mut spans: Vec<Span<'static>> = Vec::new();
            for (c, style) in row {
                match spans.last_mut() {
                    Some(s) if s.style == style => s.content.to_mut().push(c),
                    _ => spans.push(Span::styled(c.to_string(), style)),
                }
            }
            let mut wrapped = Line::from(spans).style(line.style);
            wrapped.alignment = line.alignment;
            out.push(wrapped);
        }
    }
    out
}

/// Draws pane `i` of `panes` with its empty state.
fn render_placeholder_pane(
    panes: &PaneSet,
    i: usize,
    chain: &[Context],
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let Some(spec) = panes.specs().get(i) else {
        return;
    };
    render_placeholder_titled(panes, i, spec.title, chain, rect, frame, cx);
}

/// [`render_placeholder_pane`] under `title` (ST5: a ported view draws
/// its pane's title from the pane's node).
pub(crate) fn render_placeholder_titled(
    panes: &PaneSet,
    i: usize,
    title: &str,
    chain: &[Context],
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let Some(spec) = panes.specs().get(i) else {
        return;
    };
    let block = pane_block(title, cx.show_focus && panes.focus() == i, cx.theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let skip = usize::from(panes.scroll(i));
    // A line naming an action with no key here is dropped rather than read
    // `(unbound)` (`{recast.tab_new} opens a blank request`); the headline
    // always stays.
    let lines: Vec<Line> = spec
        .empty
        .iter()
        .enumerate()
        .filter(|(n, text)| *n == 0 || !names_unbound(text, chain, &cx.labels, &cx.values))
        .map(|(_, text)| text)
        .skip(skip)
        .enumerate()
        .map(|(n, text)| {
            let filled = fill_marked(text, chain, &cx.labels, &cx.values);
            // The first line is the headline; the rest explain.
            let style = if n == 0 && skip == 0 {
                Style::default()
                    .fg(cx.theme.text)
                    .add_modifier(Modifier::BOLD)
            } else {
                cx.theme.muted()
            };
            filled.line(style, cx.theme)
        })
        .collect();
    let lines = wrap_empty_lines(lines, inner.width);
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

/// Replaces value placeholders ([`Values::NAMES`]) in `text` with their
/// live values and `{action.id}` with the action's live full label under
/// `chain`; unbound actions read `(unbound)`, unknown names stay literal.
pub fn fill_placeholders(
    text: &str,
    chain: &[Context],
    labels: &Labeler,
    values: &Values,
) -> String {
    fill_marked(text, chain, labels, values).text
}

/// [`fill_placeholders`] for a toast: a ` · ` part naming an action with
/// no key under `chain` is dropped (`Sent to Scry #4 · {tab.select.8}
/// goes there` reads `Sent to Scry #4 · goes to Scry` while Go to Scry is
/// unbound) instead of reading `(unbound)`. The first part always stays.
///
/// UX-03-01 #3: a part that names a place (`{recast.switch_to} shows
/// it`) still names it in words when its action has no key (`goes to
/// Recast`), so a link toast always says where its click goes.
pub fn fill_toast(text: &str, chain: &[Context], labels: &Labeler, values: &Values) -> String {
    let kept: Vec<String> = text
        .split(" · ")
        .enumerate()
        .filter_map(|(i, part)| {
            if i == 0 || !names_unbound(part, chain, labels, values) {
                Some(part.to_owned())
            } else {
                place_words(part)
            }
        })
        .collect();
    fill_placeholders(&kept.join(" · "), chain, labels, values)
}

/// `goes to <Place>` for a toast part whose link names a `Go to <Place>`
/// action (`{recast.switch_to} shows it` → `goes to Recast`), else `None`.
fn place_words(part: &str) -> Option<String> {
    let action = crate::toast::link_of(part)?;
    let place = action.title().strip_prefix("Go to ")?;
    Some(format!("goes to {place}"))
}

/// True when `text` names an `{action.id}` with no key under `chain` (a
/// value placeholder or an unknown name never counts).
pub(crate) fn names_unbound(
    text: &str,
    chain: &[Context],
    labels: &Labeler,
    values: &Values,
) -> bool {
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = rest.get(open + 1..).unwrap_or_default();
        let Some(close) = after.find('}') else {
            return false;
        };
        let id = after.get(..close).unwrap_or_default();
        if values.get(id).is_none()
            && Action::from_id(id).is_some_and(|a| labels.primary_full(&a, chain).is_none())
        {
            return true;
        }
        rest = after.get(close + 1..).unwrap_or_default();
    }
    false
}

/// Text from [`fill_marked`]: the filled string plus the byte ranges of
/// the key labels in it, which render in the `key` token (theme.md §3.1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filled {
    /// The filled text.
    pub text: String,
    /// Byte ranges of key labels in `text`, in order, non-overlapping.
    pub keys: Vec<std::ops::Range<usize>>,
}

impl From<String> for Filled {
    fn from(text: String) -> Self {
        Self {
            text,
            keys: Vec::new(),
        }
    }
}

impl From<&str> for Filled {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl Filled {
    /// A line in `base`, key labels in [`Theme::key_label`] (on `base`'s
    /// background).
    pub fn line(&self, base: Style, theme: &Theme) -> Line<'static> {
        let mut spans = Vec::with_capacity(self.keys.len() * 2 + 1);
        let mut at = 0;
        for k in &self.keys {
            if let Some(before) = self.text.get(at..k.start).filter(|s| !s.is_empty()) {
                spans.push(Span::styled(before.to_owned(), base));
            }
            if let Some(key) = self.text.get(k.clone()) {
                spans.push(Span::styled(key.to_owned(), base.patch(theme.key_label())));
            }
            at = k.end;
        }
        if let Some(rest) = self.text.get(at..).filter(|s| !s.is_empty()) {
            spans.push(Span::styled(rest.to_owned(), base));
        }
        Line::from(spans)
    }
}

/// [`fill_placeholders`], remembering where the key labels went.
pub fn fill_marked(text: &str, chain: &[Context], labels: &Labeler, values: &Values) -> Filled {
    let mut out = Filled {
        text: String::with_capacity(text.len()),
        keys: Vec::new(),
    };
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        out.text.push_str(before);
        let Some(close) = after.find('}') else {
            out.text.push_str(after);
            return out;
        };
        let id = after.get(1..close).unwrap_or_default();
        if let Some(value) = values.get(id) {
            out.text.push_str(value);
            rest = after.get(close + 1..).unwrap_or_default();
            continue;
        }
        match Action::from_id(id) {
            Some(action) => match labels.primary_full(&action, chain) {
                Some(label) => {
                    let start = out.text.len();
                    out.text.push_str(&label);
                    out.keys.push(start..out.text.len());
                }
                None => out.text.push_str("(unbound)"),
            },
            None => out.text.push_str(after.get(..=close).unwrap_or_default()),
        }
        rest = after.get(close + 1..).unwrap_or_default();
    }
    out.text.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::label::KeyLabels;
    use crate::keymap::{Keymap, KNOWN_CHAINS};

    fn keymap() -> Keymap {
        match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn tools_are_in_expected_order_and_match_their_ids() {
        let tools = all_tools();
        assert_eq!(tools.count(), ToolId::ALL.len());
        for (i, t) in tools.iter().enumerate() {
            assert_eq!(t.id(), ToolId::ALL[i]);
            assert_eq!(t.id().index(), i + FIRST_BUILTIN_SLOT);
            assert!(!t.panes().specs().is_empty(), "{}", t.title());
        }
        let titles: Vec<&str> = tools.iter().map(|t| t.title()).collect();
        assert_eq!(
            titles,
            [
                "Proxy",
                "Recast",
                "Ritual",
                "Target",
                "Scanner",
                "Transmuter",
                "Scry",
                "Logger",
                "Findings",
                "Tools",
                "Signals",
                "Extensions",
                "Settings",
                "Apprentice",
                "Replay as"
            ]
        );
    }

    #[test]
    fn every_pane_chain_is_a_known_chain() {
        for t in all_tools() {
            for i in 0..t.panes().specs().len() {
                let chain = t.pane_chain(i);
                assert!(
                    KNOWN_CHAINS.contains(&chain.as_slice()),
                    "{} pane {i}: {chain:?} missing from KNOWN_CHAINS",
                    t.title()
                );
            }
        }
    }

    #[test]
    fn proxy_chain_follows_the_focused_pane() {
        let mut tools = all_tools();
        let proxy = &mut tools[ToolId::Proxy.index()];
        assert_eq!(
            proxy.focus_chain(),
            [Context::List, Context::History, Context::Proxy]
        );
        proxy.focus_next();
        assert_eq!(proxy.focus_chain(), [Context::Editor, Context::Proxy]);
        proxy.focus_next();
        assert_eq!(proxy.focus_chain(), [Context::Editor, Context::Proxy]);
        proxy.focus_next();
        assert_eq!(
            proxy.focus_chain(),
            [Context::List, Context::History, Context::Proxy]
        );
        proxy.focus_prev();
        assert_eq!(proxy.focus_chain(), [Context::Editor, Context::Proxy]);
        assert!(!proxy.focus_pane(9));
        assert!(proxy.focus_pane(0));
        assert_eq!(proxy.panes().focus(), 0);
    }

    #[test]
    fn side_by_side_panes_stack_below_80_columns() {
        let tools = all_tools();
        let recast = &tools[ToolId::Recast.index()];
        let wide = recast.panes().rects(Rect::new(0, 1, STACK_BELOW, 22));
        assert_eq!(wide[0].y, wide[1].y, "side by side at 80: {wide:?}");
        assert!(wide[0].x < wide[1].x);
        let narrow = recast.panes().rects(Rect::new(0, 1, STACK_BELOW - 1, 22));
        assert_eq!(narrow[0].x, narrow[1].x, "stacked at 79: {narrow:?}");
        assert!(narrow[0].y < narrow[1].y, "reading order kept");
        assert_eq!(narrow[0].width, STACK_BELOW - 1);
        assert_eq!(narrow[0].height + narrow[1].height, 22);
        // Rows splits are unaffected.
        let proxy = &tools[ToolId::Proxy.index()];
        let r = proxy.pane_rects(Rect::new(0, 1, 60, 14));
        assert!(r[0].y < r[1].y);
    }

    // ---- resizable split panes --------------------------------------------

    const RESIZE_SPECS: &[PaneSpec] = &[
        PaneSpec {
            title: "A",
            context: Context::Editor,
            empty: &[],
            hints: &[],
        },
        PaneSpec {
            title: "B",
            context: Context::Editor,
            empty: &[],
            hints: &[],
        },
    ];

    fn two_col() -> PaneSet {
        PaneSet::new(RESIZE_SPECS, Split::Cols(&[50, 50]))
    }

    #[test]
    fn resize_boundary_moves_the_split_and_renormalises() {
        let mut p = two_col();
        let area = Rect::new(0, 0, 100, 20);
        p.resize_boundary(0, 20, area); // +20 cells of 100 → +20%
        assert_eq!(p.current_ratio(), vec![70, 30]);
        let rects = p.rects(area);
        assert_eq!(rects[0].width, 70);
        assert_eq!(rects[1].width, 30);
        assert_eq!(rects[0].width + rects[1].width, 100);
    }

    #[test]
    fn resize_boundary_honours_the_minimum_pane() {
        let mut p = two_col();
        let area = Rect::new(0, 0, 100, 20);
        // Drag far past the edge: pane B must keep at least MIN_PANE_COLS.
        p.resize_boundary(0, 1000, area);
        let rects = p.rects(area);
        assert!(
            rects[1].width >= MIN_PANE_COLS,
            "B kept a minimum: {rects:?}"
        );
        assert!(rects[0].width >= MIN_PANE_COLS, "A kept a minimum");
        // The other direction too.
        p.resize_boundary(0, -1000, area);
        let rects = p.rects(area);
        assert!(
            rects[0].width >= MIN_PANE_COLS,
            "A kept a minimum: {rects:?}"
        );
    }

    #[test]
    fn resize_boundary_out_of_range_is_a_no_op() {
        let mut p = two_col();
        let area = Rect::new(0, 0, 100, 20);
        let before = p.current_ratio();
        p.resize_boundary(1, 20, area); // last pane: no boundary after it
        p.resize_boundary(9, 20, area); // out of range
        assert_eq!(p.current_ratio(), before);
        assert!(p.ratio().is_none(), "no override from a no-op");
    }

    #[test]
    fn resize_on_degenerate_geometry_never_panics() {
        let mut p = two_col();
        // Zero-width/height areas and a one-column terminal.
        for area in [
            Rect::new(0, 0, 0, 0),
            Rect::new(0, 0, 1, 1),
            Rect::new(0, 0, 100, 0),
        ] {
            p.resize_boundary(0, 50, area);
            let _ = p.rects(area);
            let _ = p.gutters(area);
        }
    }

    #[test]
    fn gutters_sit_on_the_shared_border() {
        let p = two_col();
        let area = Rect::new(0, 0, 100, 20);
        let gutters = p.gutters(area);
        assert_eq!(gutters.len(), 1, "one boundary between two panes");
        let (boundary, rect) = gutters[0];
        assert_eq!(boundary, 0);
        let rects = p.rects(area);
        // A vertical 1-cell strip on pane A's right border.
        assert_eq!(rect.width, 1);
        assert_eq!(rect.height, rects[0].height);
        assert_eq!(rect.x, rects[0].right() - 1);
    }

    #[test]
    fn gutters_run_horizontally_when_stacked() {
        let mut p = two_col();
        p.set_orientation(Orientation::Rows);
        let area = Rect::new(0, 0, 100, 20);
        let (_, rect) = p.gutters(area)[0];
        assert_eq!(rect.height, 1, "horizontal divider");
        assert!(rect.width > 1);
    }

    #[test]
    fn single_pane_has_no_gutter() {
        let specs = &RESIZE_SPECS[..1];
        let p = PaneSet::new(specs, Split::Rows(&[100]));
        assert!(p.gutters(Rect::new(0, 0, 40, 20)).is_empty());
    }

    #[test]
    fn toggle_orientation_swaps_the_axis() {
        let mut p = two_col();
        assert_eq!(p.orientation(), None);
        p.toggle_orientation();
        assert_eq!(p.orientation(), Some(Orientation::Rows));
        let rects = p.rects(Rect::new(0, 0, 120, 20));
        assert_eq!(rects[0].x, rects[1].x, "stacked after toggle");
        assert!(rects[0].y < rects[1].y);
        p.toggle_orientation();
        assert_eq!(p.orientation(), Some(Orientation::Cols));
    }

    #[test]
    fn apply_layout_ignores_a_ratio_of_the_wrong_arity() {
        let mut p = two_col();
        p.apply_layout(Some(Orientation::Rows), Some(&[10, 20, 70]));
        // The bad ratio is ignored; the orientation still applied.
        assert_eq!(p.orientation(), Some(Orientation::Rows));
        assert!(p.ratio().is_none(), "wrong arity ignored");
        p.apply_layout(None, Some(&[30, 70]));
        assert_eq!(p.ratio(), Some(&[30u16, 70][..]));
    }

    #[test]
    fn set_ratio_normalises_to_one_hundred() {
        let mut p = two_col();
        assert!(p.set_ratio(&[30, 30])); // sums to 60
        let r = p.current_ratio();
        assert_eq!(r.iter().map(|v| u32::from(*v)).sum::<u32>(), 100);
        assert!(!p.set_ratio(&[1, 2, 3]), "wrong arity refused");
    }

    #[test]
    fn split_pct_resizes_clamps_and_never_panics_on_zero_span() {
        let mut s = SplitPct::new(55);
        assert_eq!(s.pct(), 55);
        assert_eq!(s.value(), None);
        s.resize(20, 100, MIN_PANE_ROWS); // +20% of 100 cells
        assert_eq!(s.pct(), 75);
        assert_eq!(s.value(), Some(75));
        // Clamped so neither part drops below the minimum.
        s.resize(1000, 20, MIN_PANE_ROWS);
        assert!(s.pct() <= 100 - (100 * MIN_PANE_ROWS) / 20);
        s.resize(-1000, 20, MIN_PANE_ROWS);
        assert!(s.pct() >= (100 * MIN_PANE_ROWS) / 20);
        // A zero span is a no-op, not a divide-by-zero.
        let before = s.pct();
        s.resize(50, 0, MIN_PANE_ROWS);
        assert_eq!(s.pct(), before);
    }

    /// The grow and shrink keys (3 cells) and Resize panes' arrows (2):
    /// the step back undoes the step, and both move at any width.
    #[test]
    fn a_split_pct_step_back_undoes_the_step() {
        for span in [40, 86, 113, 160, 199, 201, 320, 700] {
            for cells in [2, 3] {
                let mut s = SplitPct::new(50);
                s.resize(cells, span, MIN_PANE_COLS);
                assert!(s.pct() > 50, "{cells} of {span}: {}", s.pct());
                s.resize(-cells, span, MIN_PANE_COLS);
                assert_eq!(s.pct(), 50, "{cells} of {span}");
                s.resize(-cells, span, MIN_PANE_COLS);
                assert!(s.pct() < 50, "{cells} of {span}: {}", s.pct());
            }
        }
    }

    #[test]
    fn split_pct_apply_ignores_none_and_clamps() {
        let mut s = SplitPct::new(50);
        s.apply(None);
        assert_eq!(s.value(), None);
        s.apply(Some(200));
        assert_eq!(s.pct(), 99, "clamped into range");
        s.apply(Some(0));
        assert_eq!(s.pct(), 1);
    }

    #[test]
    fn scrolling_is_clamped_to_content() {
        let mut tools = all_tools();
        let target = &mut tools[ToolId::Target.index()];
        let max = target.panes().specs()[1].empty.len().saturating_sub(1);
        target.panes_mut().scroll_by(1, 1000);
        assert_eq!(usize::from(target.panes().scroll(1)), max);
        target.panes_mut().scroll_by(1, -1000);
        assert_eq!(target.panes().scroll(1), 0);
        target.panes_mut().scroll_by(99, 3); // no such pane: ignored
        assert_eq!(target.panes().scroll(99), 0);
    }

    const VALUES: Values<'static> = Values {
        listener: "10.0.0.5:9090",
        config_dir: "~/.config/hexe",
        proxy_status: "Proxy stopped (address not available)",
        cert_url: "http://10.0.0.5:9090/cert",
        ca_path: "~/.local/state/hexe/ca/hexe-ca-cert.pem",
        proxy_down: None,
    };

    #[test]
    fn placeholders_use_live_labels_and_values() {
        let km = keymap();
        let labels = Labeler::new(&km, false, KeyLabels::Physical);
        let chain = [Context::List, Context::Proxy];
        let fill = |t: &str| fill_placeholders(t, &chain, &labels, &VALUES);
        assert_eq!(fill("{proxy.intercept_toggle} toggles"), "Ctrl+T toggles");
        assert_eq!(fill("{recast.cast} x"), "(unbound) x");
        assert_eq!(fill("{nope} {unclosed"), "{nope} {unclosed");
        // Toasts drop a part whose key is unbound, never the first.
        let toast = |t: &str| fill_toast(t, &chain, &labels, &VALUES);
        assert_eq!(
            toast("Sent to Scry #4 · {tab.select.8} goes there"),
            "Sent to Scry #4 · goes to Scry"
        );
        assert_eq!(
            toast("Held · {proxy.intercept_toggle} toggles · {recast.cast} casts · at {proxy.listener}"),
            "Held · Ctrl+T toggles · at 10.0.0.5:9090"
        );
        assert_eq!(toast("{recast.cast} x"), "(unbound) x");
        assert_eq!(fill("é{}ü"), "é{}ü");
        assert_eq!(
            fill("at {proxy.listener} in {config.dir}"),
            "at 10.0.0.5:9090 in ~/.config/hexe"
        );
        // A value containing braces is not expanded again.
        let odd = Values {
            listener: "{app.quit}",
            ..VALUES
        };
        assert_eq!(
            fill_placeholders("{proxy.listener}", &chain, &labels, &odd),
            "{app.quit}"
        );
        // CQ-3: a stopped proxy owns no address; none is named.
        let down = Values {
            proxy_down: Some("port in use"),
            ..VALUES
        };
        assert_eq!(
            fill_placeholders(
                "Browse through {proxy.listener} · CA at {proxy.cert_url}",
                &chain,
                &labels,
                &down
            ),
            "Browse through the proxy (stopped) · CA at the proxy once it runs"
        );
    }

    /// QA-2106: a path wider than the pane breaks after a separator, never
    /// inside the file name; lines that fit are untouched.
    #[test]
    fn empty_state_paths_wrap_at_separators() {
        let text = |l: &Line| -> String { l.spans.iter().map(|s| s.content.as_ref()).collect() };
        let line = Line::from(vec![
            Span::raw("CA file: "),
            Span::styled(
                "/home/someone/.local/share/hexe/ca/hexe-ca-cert.pem",
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ]);
        let out = wrap_empty_lines(vec![line, Line::from("Welcome to hexe")], 30);
        let rows: Vec<String> = out.iter().map(text).collect();
        for r in &rows {
            assert!(crate::ui::width(r) <= 30, "{rows:?}");
            assert!(!r.starts_with(' ') && !r.ends_with(' '), "{rows:?}");
        }
        assert!(
            rows.iter().any(|r| r.ends_with("hexe-ca-cert.pem")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|r| r.ends_with("/ca/") || r.ends_with('/')),
            "{rows:?}"
        );
        assert_eq!(rows.last().map(String::as_str), Some("Welcome to hexe"));
        // The text is all there, in order (spaces at breaks aside).
        let joined: String = rows[..rows.len() - 1].concat();
        assert_eq!(
            joined.replace(' ', ""),
            "CAfile:/home/someone/.local/share/hexe/ca/hexe-ca-cert.pem"
        );
        // A word with no separator is cut; nothing panics at width 1.
        let cut = wrap_empty_lines(vec![Line::from("abcdefghij")], 4);
        assert_eq!(
            cut.iter().map(text).collect::<Vec<_>>(),
            ["abcd", "efgh", "ij"]
        );
        assert_eq!(wrap_empty_lines(vec![Line::from("a/b c")], 1).len(), 4);
    }

    /// Shell spec section 6: no literal listener address in the copy, and
    /// every line fits its pane at 80x24 with the 1-cell padding of shell
    /// spec section 1 on each side (kitty or not, with a typical config
    /// directory).
    #[test]
    fn empty_states_fit_at_80x24_and_name_no_literal_address() {
        let km = keymap();
        let body = Rect::new(0, 1, 80, 22);
        for kitty in [false, true] {
            let labels = Labeler::new(&km, kitty, KeyLabels::Physical);
            for t in all_tools() {
                let rects = t.pane_rects(body);
                for (i, spec) in t.panes().specs().iter().enumerate() {
                    // A pane not drawn at this size has no empty state to
                    // fit (the Map's card and preview below 100 columns).
                    if rects.get(i).is_none_or(|r| r.area() == 0) {
                        continue;
                    }
                    // Border plus 1 cell of padding on each side.
                    let inner = rects[i].width.saturating_sub(4);
                    let rows = rects[i].height.saturating_sub(2);
                    assert!(
                        usize::from(rows) >= spec.empty.len(),
                        "{} › {}: {} lines in {rows} rows",
                        t.title(),
                        spec.title,
                        spec.empty.len()
                    );
                    for line in spec.empty {
                        assert!(!line.contains("127.0.0.1"), "{line}");
                        assert!(!line.ends_with('.'), "no trailing period: {line}");
                        let text = fill_placeholders(line, &t.pane_chain(i), &labels, &VALUES);
                        let w = Line::raw(text.as_str()).width();
                        assert!(
                            w <= usize::from(inner),
                            "{} › {} (kitty {kitty}): {text:?} is {w} cells, pane has {inner}",
                            t.title(),
                            spec.title
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_empty_state_placeholder_names_a_real_action() {
        for t in all_tools() {
            for spec in t.panes().specs() {
                for line in spec.empty {
                    let mut rest: &str = line;
                    while let Some(open) = rest.find('{') {
                        let after = &rest[open + 1..];
                        let close = after.find('}').unwrap_or(after.len());
                        let id = &after[..close];
                        assert!(
                            Action::from_id(id).is_some() || Values::NAMES.contains(&id),
                            "{}: {{{id}}}",
                            t.title()
                        );
                        rest = &after[close.min(after.len())..];
                    }
                }
            }
        }
    }
}
