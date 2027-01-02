//! [`Action`]: the single vocabulary for everything the user can do.
//!
//! Keyboard input reaches feature code only as an `Action` (via the keymap),
//! and mouse input only as an `Action` (via hit-testing); see [`crate::input`].
//! Each action has stable metadata ([`Action::id`], [`Action::title`],
//! [`Action::category`]) from which the command palette and the help overlay
//! are generated. Ids are the names used in `keymap.toml`.

use std::fmt;

use hexe_core::transmuter::{Base64Variant, Transform, UrlEncodeMode};

pub use crate::apprentice::ApprenticeCmd;
pub use crate::external_editor::EditedBytes;
use crate::hit::{HitTarget, PointerAt};
use crate::keymap::{KeyChord, Mods};
pub use crate::onboarding::WalkCmd;
pub use crate::render_view::RenderCmd;
pub use crate::scry::ScryOverlayCmd;
pub use crate::tools::canary::actions::CanaryCmd;
pub use crate::tools::cast_settings::actions::CastSettingsCmd;
pub use crate::tools::extensions::actions::ExtensionsCmd;
pub use crate::tools::findings::actions::FindingsCmd;
pub use crate::tools::insertion::actions::InsertionCmd;
pub use crate::tools::jobs::actions::JobsCmd;
pub use crate::tools::jobs::browser::BrowserCmd;
pub use crate::tools::logger::actions::LoggerCmd;
pub use crate::tools::oracle::actions::OastCmd;
pub use crate::tools::proxy::actions::{HistoryAction, InterceptCmd};
pub use crate::tools::recast::group_actions::{DialogButton, DialogPress, GroupCmd};
pub use crate::tools::recast::list_actions::ListCmd;
pub use crate::tools::replay::actions::ReplayCmd;
pub use crate::tools::ritual::actions::RitualCmd;
pub use crate::tools::scanner::actions::ScannerCmd;
pub use crate::tools::scry::actions::ScryCmd;
pub use crate::tools::settings::actions::SettingsCmd;
pub use crate::tools::settings::browser_ext_actions::BrowserExtCmd;
pub use crate::tools::settings::rules_actions::RulesCmd;
pub use crate::tools::signals::actions::SignalsCmd;
use crate::tools::tab::TabId;
pub use crate::tools::target::actions::TargetCmd;
pub use crate::tools::transmuter::actions::TransmuterCmd;
pub use crate::ui::roles::table_state::TableCmd;

/// Where a mouse action happened, and what was under the pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseAt {
    /// Zero-based terminal column.
    pub column: u16,
    /// Zero-based terminal row.
    pub row: u16,
    /// Topmost hit-test target at that cell, if any.
    pub target: Option<HitTarget>,
    /// Modifiers held (e.g. shift-click to extend a selection).
    pub mods: Mods,
}

/// A key read raw while the keymap editor waits for a new chord (J2): what
/// the terminal delivered, before any binding could claim it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedKey {
    /// The canonical chord; `None` for keys hexe cannot bind (a bare
    /// modifier, a media key).
    pub chord: Option<KeyChord>,
    /// What the terminal reported, as crossterm decoded it (`'i' + Ctrl`,
    /// `Tab`).
    pub raw: String,
}

/// Mouse wheel direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDir {
    /// Wheel up.
    Up,
    /// Wheel down.
    Down,
    /// Horizontal wheel left.
    Left,
    /// Horizontal wheel right.
    Right,
}

/// Grouping used by the command palette and help overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// Application-wide (quit, palette, help).
    App,
    /// Focus, tabs, scrolling, dialogs.
    Navigation,
    /// Proxy intercept.
    Proxy,
    /// Recast.
    Recast,
    /// Ritual.
    Ritual,
    /// Oracle (OAST).
    Oracle,
    /// Canary: cross-surface token tracking (M7).
    Canary,
    /// Scanner: insertion mode, checks and scan results (M6).
    Scanner,
    /// Target: site map and scope.
    Target,
    /// Transmuter: transforms, smart decode, JWT view.
    Transmuter,
    /// Scry: word and byte diffs.
    Scry,
    /// Logger: every tool's traffic.
    Logger,
    /// Findings: recorded vulnerabilities (V2).
    Findings,
    /// Tools: external tool jobs (S4).
    Tools,
    /// Settings: the config editor (J5).
    Settings,
    /// Extensions: plugin load/enable/disable/unload (I2).
    Extensions,
    /// Apprentice: the local MCP analyst drawer and agent-note review (M10).
    Apprentice,
    /// Cross-tool sends invoked from any message view.
    Message,
    /// Message editing.
    Editor,
    /// Text input forwarded to the focused widget.
    Input,
    /// Pointer actions.
    Mouse,
    /// Terminal-level notifications.
    Terminal,
}

impl Category {
    /// Human-readable name.
    pub fn title(self) -> &'static str {
        match self {
            Category::App => "Application",
            Category::Navigation => "Navigation",
            Category::Proxy => "Proxy",
            Category::Recast => "Recast",
            Category::Ritual => "Ritual",
            Category::Oracle => "Oracle",
            Category::Canary => "Canary",
            Category::Scanner => "Scanner",
            Category::Target => "Target",
            Category::Transmuter => "Transmuter",
            Category::Scry => "Scry",
            Category::Logger => "Logger",
            Category::Findings => "Findings",
            Category::Tools => "Tools",
            Category::Settings => "Settings",
            Category::Extensions => "Extensions",
            Category::Apprentice => "Apprentice",
            Category::Message => "Message",
            Category::Editor => "Editor",
            Category::Input => "Input",
            Category::Mouse => "Mouse",
            Category::Terminal => "Terminal",
        }
    }
}

/// Everything the user can do. The only thing feature code ever handles.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Quit hexe.
    Quit,
    /// Open the command palette.
    CommandPalette,
    /// Show the keybinding help overlay.
    Help,
    /// Clear the terminal and paint the whole screen again (CQ-9): for a
    /// screen another program or a lost escape sequence wrote over.
    Redraw,
    /// Jump mode (`docs/ux/jump.md`): a label on every place on screen.
    Jump(crate::jump::JumpCmd),
    /// Turn eye candy (`[ui] eyecandy`) on or off for this session.
    EyecandyToggle,
    /// The first-run walkthrough (J3): open it, or one of its controls.
    Walkthrough(WalkCmd),
    /// "Your terminal" (Q9): open it, or one of its controls.
    Terminal(crate::onboarding::terminal::TermCmd),
    /// "Your colours": open it, or one of its controls.
    Colours(crate::onboarding::colours::ColCmd),
    /// "Your setup" (FIRSTRUN): open it, or one of its controls.
    Setup(crate::setup::SetupCmd),
    /// The Messages panel: this session's errors and warnings.
    Messages(crate::messages::MessagesCmd),
    /// The waiting line: what waits in a project opened again.
    Waiting(crate::shell::waiting::WaitingCmd),
    /// The tutorial (Q6): start, leave, next, back, skip, show me, take me
    /// back, reset, and the cards' buttons.
    Tutorial(crate::tutorial::TutorialCmd),
    /// Create a project and restart hexe in it (V0).
    ProjectNew,
    /// Open another project (restarts hexe in it).
    ProjectOpen,
    /// Pick one of the recently opened projects.
    ProjectRecent,
    /// Save the temporary project under a name or path (restarts hexe in
    /// it).
    ProjectSaveAs,
    /// Open the example project with the demo shop (Q7; restarts hexe in a
    /// fresh temporary example project, the user's project comes back
    /// when it is closed).
    ExampleOpen,
    /// Close the example project and go back to the project it was
    /// opened from (restarts hexe).
    ExampleClose,

    /// Move focus to the next pane.
    FocusNext,
    /// Move focus to the previous pane.
    FocusPrev,
    /// Complete the typed path of the focused `Field(Path)` (rule 12: the
    /// role's own action; `Tab` on such a field runs it,
    /// [`crate::dispatch::ROLE_KEYS`]).
    FieldComplete,
    /// Open the focused one-line text field in the larger editor over the
    /// view (PT042-A; the role's own action, a double click on the field).
    FieldExpand,
    /// Which of a request and its response is shown where only one fits
    /// (PT042-A P14); where both are, the one with the focus.
    Message(MessageCmd),
    /// Grow the focused pane (resize the adjacent split boundary).
    PaneGrow,
    /// Shrink the focused pane (resize the adjacent split boundary).
    PaneShrink,
    /// Swap the focused tool's split orientation (rows ⇄ columns).
    SplitToggle,
    /// Next top-level tab.
    TabNext,
    /// Previous top-level tab.
    TabPrev,
    /// Select top-level tab by zero-based index.
    SelectTab(TabId),
    /// Go to a lens of the lens shell (`Go to Traffic`, U2): runs the
    /// lens's opening action from the lens table (`shell::lens`).
    GoLens(crate::shell::lens::Lens),
    /// Open the lens menu (the context line's chip, U2): the lenses and
    /// the tools without a lens.
    LensMenu,
    /// Open the menu of the active tool's views or tabs (a collapsed view
    /// switcher on the context line, U2).
    ViewMenu,
    /// Open the focused list's column menu (sort, show or hide columns;
    /// UX-01-02): what a right press on its header opens, by keyboard.
    ColumnMenu,
    /// A shell command (Q1): the navigation and mode menus, their extra
    /// rows, and the Mark rows / Resize panes modes with their keys.
    Shell(crate::shell::quick_menu::ShellCmd),
    /// Lens shell (U4): the Traffic peek and the message view switches.
    View(ViewCmd),
    /// Save a part of the shown request or response to a file (playtest
    /// E7): opens the path prompt; writes nothing until it is confirmed.
    Save(SaveCmd),
    /// Scroll / move selection up one line.
    ScrollUp,
    /// Scroll / move selection down one line.
    ScrollDown,
    /// Move to the first item (top).
    ScrollTop,
    /// Move to the last item (bottom).
    ScrollBottom,
    /// Scroll up one page.
    PageUp,
    /// Scroll down one page.
    PageDown,
    /// Accept / activate the focused item.
    Confirm,
    /// Cancel / close the topmost overlay.
    Cancel,
    /// Open the context menu for the focused item (keyboard equivalent of
    /// right-click).
    ContextMenu,
    /// Search / filter the focused list.
    Search,

    /// Send the current Recast request.
    CastRequest,
    /// Next entry in the Recast tab's send history.
    RecastHistoryNext,
    /// Previous entry in the Recast tab's send history.
    RecastHistoryPrev,
    /// Next Recast tab.
    RecastTabNext,
    /// Previous Recast tab.
    RecastTabPrev,
    /// Open an empty Recast tab.
    RecastNewTab,
    /// Close the active Recast tab (asks first if it has unsent edits).
    RecastCloseTab,
    /// Reopen the most recently closed Recast tab (the last ten are kept).
    RecastReopenTab,
    /// Open the active Recast tab's menu (rename, duplicate, close, close
    /// others, reopen) by keyboard (UX-03-08 #5).
    RecastTabMenu,
    /// Rename the active Recast tab.
    RecastRenameTab,
    /// Duplicate the active Recast tab (request, response, target).
    RecastDuplicateTab,
    /// Put back the automatic title of a tab the Apprentice named (AP6
    /// §17); from then on the Apprentice leaves that tab's title alone.
    RecastTitleRestore,
    /// Close every Recast tab but the active one (asks first if any has
    /// unsent edits; all can be reopened).
    RecastCloseOtherTabs,
    /// Edit the active Recast tab's target (`https://host:port`).
    RecastEditTarget,
    /// Cancel the active Recast tab's send in flight.
    RecastCancelSend,
    /// Turn the next paste into a new Recast tab via smart paste (raw
    /// request or curl command).
    RecastPasteAsTab,
    /// Toggle the active Recast tab's `Content-Length` fix (on by default) on
    /// send (C5): applied in the editor, visibly, before the request goes.
    RecastAutoContentLength,
    /// Open the method picker of the active Recast tab's request (playtest
    /// K1): `GET`, `POST`, … and a custom one.
    RecastMethodMenu,
    /// Make a `{{name}}` that came with the request (and is sent as text) a
    /// variable of the user's: the one at the caret, else the first.
    RecastMakeVariable,
    /// Set the active Recast tab's request method (a picker row; K1).
    RecastSetMethod(MethodPick),
    /// Set the shown response's view to decoded (`true`) or back to the
    /// bytes as received (playtest E6; a rule's switch item, mouse only:
    /// the palette's `view.decoded` toggles).
    ResponseDecoded(bool),
    /// Set the view of a message pane (`response`: which side's pane): a
    /// view switch item of the message role, mouse only, so a click names
    /// its own pane; the keys' `view.*` act on the focused pane.
    MessageView {
        /// The response pane's switch (else the request's).
        response: bool,
        /// The view to show.
        view: ViewCmd,
    },
    /// A find bar command on the focused message pane (the message
    /// role's bottom bar, feedback F5 / F5b).
    Find(FindCmd),
    /// A find bar command on the message pane of one side (`response`):
    /// a press on a pane's own bar, mouse only, so a click names its pane
    /// (the keys' `find.*` act on the focused one).
    PaneFind {
        /// The response pane's bar (else the request's).
        response: bool,
        /// What was pressed.
        cmd: FindCmd,
    },
    /// A row of a find bar's mode or recipe menu: a runtime menu row, not
    /// bindable; the focused pane's bar takes it.
    FindPick(FindPick),
    /// Activate Recast tab `i` (zero-based display index; mouse only).
    RecastSelectTab(usize),
    /// Show attempt `n` (zero-based) of the active Recast tab, or its
    /// unsent draft for `None` (a click in the attempts strip, Q2).
    RecastHistorySelect(Option<usize>),
    /// A Cast Settings pane command (Q2/Q4).
    CastSettings(CastSettingsCmd),
    /// A Recast group command (Q3): cast the group, the dialog, the chip.
    RecastGroup(GroupCmd),
    /// A command of Recast's tab list and its search (F7, F9, F14).
    RecastList(ListCmd),
    /// Follow the shown `3xx` attempt's redirect by hand: the next hop as a
    /// new attempt, after the scope check (Q4; "Follow redirects" off).
    RecastFollowRedirect,
    /// Close Recast tab `i` (zero-based display index; middle click on
    /// its label). Asks first if it has unsent edits.
    RecastCloseTabAt(usize),
    /// Send the selected message to a new Recast tab (never auto-sends).
    SendToRecast,
    /// Open a Recast tab with a request for `url`, a URL a tool found on
    /// asset host `host_id` (L6 discovered-URL table; never sends). L7
    /// builds the request from a session template; until then the Target
    /// tool answers it with the service's example request for the path.
    SendUrlToRecast {
        /// The discovered URL (validated, canonical).
        url: String,
        /// The asset host it was found on.
        host_id: hexe_core::assets::HostId,
        /// Open what an API description says of this method there, with
        /// its example values (OPENAPI); `None`: the ordinary template.
        method: Option<hexe_core::graph::world::Method>,
    },
    /// Open a Ritual tab with the operation an API description names at
    /// `url`, its values as positions (OPENAPI; never starts).
    SendUrlToRitual {
        /// The described URL.
        url: String,
        /// The asset host it is on.
        host_id: hexe_core::assets::HostId,
        /// The method.
        method: hexe_core::graph::world::Method,
    },
    /// Pick another template for the active Recast tab (L7: same-origin
    /// history requests or `Plain GET`).
    RecastTemplateChange,
    /// Rebuild the active Recast tab from this history entry (`None`:
    /// `Plain GET (no session)`; the template picker's rows).
    RecastTemplatePick(Option<hexe_core::history::HistoryId>),
    /// Switch to the Recast tool.
    SwitchToRecast,
    /// Send to Ritual; the current selection becomes an injection point.
    SendToRitual,
    /// A Ritual action (F2–F5 UI: tabs, positions, attack, results).
    Ritual(RitualCmd),
    /// Quick Cast (QC1, the P0.1 selection verb `scan.quick_cast`): open the
    /// one fuzz menu for the focused request editor's selection (or caret):
    /// saved Casts, the checks for its context, New Cast…. Sends nothing.
    QuickCast,
    /// Run the Cast with id `cast` against the selection captured when the
    /// Quick Cast menu opened (QC1). A runtime menu row (carries the cast
    /// id), so it is not bindable; reached only from that menu.
    QuickCastRun {
        /// The cast's id in the engine's registry.
        cast: String,
    },
    /// Run the check with id `check` at the selection Quick Cast captured
    /// (QC2: the `Checks for <context>` rows of the Quick Cast menu), through
    /// the scope-attached quick scan. A runtime menu row, not bindable.
    QuickCastScan {
        /// The check's id.
        check: String,
    },
    /// New Cast from file… (QC2): a path prompt that fires a one-off Cast
    /// reading that wordlist at the captured selection (and can save it).
    QuickCastFromFile,
    /// New Cast… (QC2): the configurator form for a Cast fired at the
    /// captured selection (and optionally saved).
    QuickCastNew,
    /// Ask Apprentice… (QC4): hand the built-in Apprentice the captured
    /// selection, its request and its insertion context in a new task; its
    /// `propose_cast` card opens in the configurator (nothing runs by
    /// itself).
    QuickCastAsk,
    /// Stop the running "Ask Apprentice…" (QC4): its task's answer stops,
    /// no Cast comes. Palette (and Esc in the Apprentice window).
    QuickCastAskCancel,
    /// A click inside an open Quick Cast form (QC2): its hit regions carry
    /// these. Runtime only, not bindable.
    CastForm(crate::tools::quick_cast_form::CastFormClick),
    /// Send the editor selection (or the whole message) to Transmuter's input.
    SendToTransmuter,
    /// A Transmuter action (G2: pickers, smart decode, views).
    Transmuter(TransmuterCmd),
    /// Add the editor selection (or the whole message, or the selected
    /// row's request) to Scry's items (H3).
    SendToScry,
    /// Add the selected row's response to Scry's items (H3).
    SendResponseToScry,
    /// Show the exchange a message viewer holds as its row in Traffic
    /// (the message role's verb; the one id for "this exchange").
    ShowInTraffic,
    /// Pipe to shell (P0.4): send the selection (or the whole message) to
    /// a command's stdin; opens the command prompt, runs nothing by itself.
    PipeToShell,
    /// Set variable from selection (P0.2): the selected text becomes a
    /// project variable; opens the name prompt.
    SetVarFromSelection,
    /// Variables… (P0.2): the variables that apply to the focused request,
    /// by scope, with a reload of the variables files.
    VarsShow,
    /// Hooks… (P0.3): the menu of the loaded pre-send and post-receive
    /// hooks in run order, each a toggle, with a reload of the files.
    HooksShow,
    /// Re-read both hooks files (after an edit outside HEXE).
    HooksReload,
    /// Turn one hook on or off: a row of the Hooks menu (runtime payload,
    /// never bound; the palette reaches it through Hooks…).
    HookToggle {
        /// The file the hook is in.
        origin: hexe_core::hooks::HookOrigin,
        /// The hook's id.
        id: String,
    },
    /// A Scry action (H3: compare, differences, views, items).
    Scry(ScryCmd),
    /// A Replay-as action (BK 1.1).
    Replay(ReplayCmd),
    /// A control of the focused table (P0.6: its headings and their menu).
    Table(TableCmd),
    /// A Scry action: mark / compare with anchor A, or a key of the open
    /// Scry overlay.
    ScryOverlay(ScryOverlayCmd),
    /// A Logger action (G3: pause, clear, source filters).
    Logger(LoggerCmd),
    /// A Findings action (V2/V3: create from anywhere, edit, filter).
    Findings(FindingsCmd),
    /// A Jobs action (S4: run a tool, cancel, re-run, results).
    Jobs(JobsCmd),
    /// HEXE's managed browser (Q10): open (after the confirm), close,
    /// reset its profile, show its strip.
    Browser(BrowserCmd),
    /// A key of HEXE's browser (BX3, `[browser]` / `[browser_menu]`):
    /// listed in help and the palette, not runnable here (running it says
    /// where it works).
    Glass(crate::glass::GlassCmd),
    /// Show or hide a dialog's group of flags (`docs/ux/browser.md`,
    /// "Hexglass flags as one group"); the dialog's own `x` and a click on
    /// the token do the same.
    DialogExpandGroup,
    /// A Settings action (J5: edit, step, reset, undo, reveal).
    Settings(SettingsCmd),
    /// The proxy's match-and-replace rules (MR): the list, the form, the
    /// test and Traffic's sent / original switch.
    Rules(RulesCmd),
    /// The user's extensions in HEXE's browser (BX-E): the list under
    /// Settings › Browser, on/off per project, allow, remove.
    BrowserExt(BrowserExtCmd),
    /// An Extensions action (I2: load, enable, disable, unload, reload).
    Extensions(ExtensionsCmd),
    /// Run a plugin-contributed context-menu item (I2). Carries the plugin
    /// id, the plugin-local item id and the label; the app routes it back to
    /// the contributor through the registry. Not bindable (runtime payload);
    /// reached only from the context menu.
    PluginMenuItem {
        /// The contributing plugin's id.
        plugin: String,
        /// The plugin-local menu-item id.
        item: String,
        /// The label the menu showed.
        label: String,
    },
    /// Run an action of the plugin view in tab `tab` (TV4): the one
    /// action every plugin action is. Carries the tab and the plugin's own
    /// action id, so it is not bindable as such: a key reaches it through
    /// the view's keymap table (`[plugin-<plugin>-<view>]`), and the
    /// palette lists it as runtime rows. A stale tab (its slot is never
    /// used again) or an action the view no longer has does nothing.
    PluginView {
        /// The plugin view's tab.
        tab: TabId,
        /// The action's id within the view (`[a-z0-9_]{1,32}`).
        action: String,
    },
    /// Run a view action on one row of a `Rows` pane of the plugin view in
    /// tab `tab` (ST6, plugin API 1.9): the row's node action, its menu row
    /// and its palette row. Not bindable (it carries the row's key). The
    /// row must still have that key and offer the action, else nothing is
    /// sent. Never offered to agents (O3).
    PluginRow {
        /// The plugin view's tab.
        tab: TabId,
        /// The pane.
        pane: usize,
        /// The row's key (the plugin's).
        key: String,
        /// The action's id within the view.
        action: String,
    },
    /// Run a plugin's global command (PC3, `plugin-views.md` §12): the one
    /// action every plugin command is. Carries the plugin and the
    /// command's id, so it is not bindable as such: a key reaches it
    /// through the user's `[plugincmd-<key>]` table, and the palette, the
    /// Space menu, help and Extensions list it as runtime rows. A command
    /// that is not registered does nothing. An empty `plugin` is the Space
    /// menu's `more in the palette` row: it opens the palette on the
    /// plugin commands.
    PluginCommand {
        /// The plugin's id.
        plugin: String,
        /// The command's id within the plugin (`[a-z0-9_]{1,32}`).
        command: String,
    },
    /// Open the active plugin view's actions menu (TV4).
    PluginViewActions,
    /// Reload the plugin that owns the active plugin view (TV4; offered by
    /// its error pane).
    PluginViewReload,
    /// A Render view action on the shown response (R2: Raw | Render,
    /// quick switch, save as default).
    Render(RenderCmd),
    /// Open the entity-graph **pivot popup** (M9b) for the node under the
    /// caret / selected row: the context menu with the pivots as its first
    /// section (menu-layout §7.2). Bound to `.` on list/read-only panes.
    PivotOpen,
    /// Run an entity-graph **pivot** (M9b): navigate / filter / send per the
    /// derived [`PivotAction`](hexe_core::graph::PivotAction). Carries the
    /// runtime pivot payload, so it is not bindable; reached only from the
    /// pivot popup or the Target › Graph view.
    Pivot(Box<hexe_core::graph::PivotAction>),
    /// Edit the selected entity's tags or note (EG5b: `graph.tag_add`,
    /// `graph.tag_remove`, `graph.note_edit`; no default chord).
    GraphEdit(crate::entity_edit::GraphEditCmd),
    /// Tags of requests, and of the whole project (TAGS: `tag.edit`,
    /// `tag.list`, `tag.rename`, `tag.delete`; no default chord).
    Tag(crate::tags::TagCmd),
    /// A click inside the tag or note dialog (EG5b). Runtime only, not
    /// bindable.
    EntityEditClick(crate::entity_edit::EditClick),
    /// The "port in use" dialog (playtest C1): `proxy.choose_port` opens
    /// it; the rest are its mouse paths.
    PortPrompt(crate::port_prompt::PortCmd),
    /// A click inside the scan params form (SC5). Runtime only, not
    /// bindable.
    ScanParamsClick(crate::scan_params::ParamsClick),
    /// The release inside a button of the plugin consent dialog (PC6,
    /// `plugin-views.md` §13.4): `0` Cancel, `1` Enable without these, `2`
    /// Grant. Runtime only, not bindable.
    ConsentButton(u8),

    /// Toggle proxy interception on/off.
    ToggleIntercept,
    /// Forward the intercepted message.
    Forward,
    /// Drop the intercepted message.
    Drop,
    /// Stop the proxy listener if it runs and start it again (after a
    /// busy port was freed, or the CA was fixed).
    RestartProxy,

    /// Poll the Oracle server now.
    OastPollNow,
    /// Replace the Oracle client (a saved one that does not match the
    /// server is kept as a backup; a running one is deregistered).
    OastNewClient,
    /// Show the Oracle status (the indicator's click inside the
    /// Oracle tool).
    OastShowStatus,
    /// A Target action (G1: site map, scope rules).
    Target(TargetCmd),
    /// An Oracle action (K5/K6: payloads, views, filters).
    Oast(OastCmd),
    /// A Canary action (M7: tokens, form toggles, hit pivot).
    Canary(CanaryCmd),
    /// A command of the Signals view: its list, its returns.
    Signals(SignalsCmd),
    /// An insertion-mode command (M6: reveal, navigate points, mark, scan).
    Insertion(InsertionCmd),
    /// Open the checks∩context dropdown at point `index` of the active
    /// insertion view (M6): a click on a point, or a dynamic dropdown anchor.
    InsertionOpenAt(usize),
    /// Run check `check` (index into the hot point's matched-check list) at
    /// the hot insertion point (M6): a "Quick scan for …" dropdown row.
    InsertionScan {
        /// Index into the matched-check list the dropdown was built from.
        check: usize,
    },
    /// Arm a saved recipe for the insertion dropdown's quick scans (TX-T9,
    /// the `with recipe ▸` rows): `None` disarms. A runtime menu row (it
    /// carries the library name), not bindable.
    InsertionRecipe {
        /// The recipe's library name.
        recipe: Option<String>,
    },
    /// A row of the `Transmute with recipe…` menu (TX-T9): bake the
    /// captured selection with this recipe and preview it, or open it in
    /// the recipe view. A runtime menu row, not bindable.
    TransmuteWith(RecipePick),
    /// A Scanner-tab action (M6: open/cancel/re-run a scan, step detail views).
    Scanner(ScannerCmd),

    /// Edit the current message in the configured external editor.
    OpenExternalEditor,
    /// Copy the current selection to the clipboard.
    Copy,
    /// Cut the editor selection to the clipboard (editable editors).
    Cut,
    /// Paste from the clipboard: the native one when in use, else hexe's
    /// own copy (the terminal's paste arrives as [`Action::Paste`]).
    PasteClipboard,
    /// Copy the selected message's URL.
    CopyUrl,
    /// Copy the selected request as a curl command.
    CopyAsCurl,
    /// Copy the selected request as raw HTTP text.
    CopyAsHttp,
    /// Convert the editor selection in place (one undo step).
    Convert(Conversion),
    /// A Proxy history action (sort, filter, annotate).
    History(HistoryAction),
    /// A Proxy intercept queue command (forward all, views, buttons).
    Intercept(InterceptCmd),
    /// Undo the last edit (typing is grouped).
    Undo,
    /// Redo the last undone edit.
    Redo,
    /// Grow the selection: token → line → section → whole message.
    ExpandSelection,
    /// Undo the last selection expansion.
    ShrinkSelection,
    /// Select the whole message.
    SelectAll,
    /// Delete the caret's whole line with its line end; with a selection,
    /// every line it touches (K3). One undo step.
    DeleteLine,
    /// Delete from the caret to the line's end; the line end stays.
    DeleteToEol,
    /// Open an empty line below (or above) the caret's and go to it.
    OpenLine {
        /// Above the caret's line instead of below it.
        above: bool,
    },
    /// Join the next line onto the caret's, one space between them; with a
    /// selection, every line it touches.
    JoinLine,
    /// The mode switch (`docs/ux/editor-vim.md`): HEXE's keys or vim's, in
    /// every editable message editor at once.
    EditorModeToggle,
    /// Vim mode: back to Normal (drops a pending count or operator).
    VimNormal,
    /// Vim mode: start inserting at the caret.
    VimInsert,
    /// Toggle soft line wrap in the message editor.
    ToggleWrap,
    /// Toggle line numbers in the message editor.
    ToggleLineNumbers,
    /// Rewrite the focused request's (or intercepted message's)
    /// `Content-Length` to its body length, as one undoable edit (C5).
    FixContentLength,

    /// Bracketed paste.
    Paste(String),
    /// Literal text for the focused editor to insert at the caret (or over
    /// the selection) as one undoable edit (K6; sent by the app).
    InsertText(String),
    /// What the external editor saved, for the focused editor to apply as
    /// one undoable edit (C4; sent by the app after the round trip).
    ExternalEdited(EditedBytes),
    /// Bytes for the focused editor to put over its selection, byte-exact,
    /// as one undoable edit that leaves them selected (P0.4 Pipe to
    /// shell's `[ Replace selection ]`, QA-2438; sent by the app).
    ReplaceSelection(EditedBytes),
    /// A key with no binding in the active context; text-entry widgets
    /// consume it as typed input, everything else ignores it.
    Key(KeyChord),
    /// A key read raw for the keymap editor's capture (J2): no binding was
    /// looked up, so even `Ctrl+Q` arrives here.
    CapturedKey(CapturedKey),

    /// Left click (first click of a sequence).
    Click(MouseAt),
    /// Second left click on the same cell within the multi-click interval.
    DoubleClick(MouseAt),
    /// Third left click on the same cell within the multi-click interval.
    TripleClick(MouseAt),
    /// Left-button drag in progress from `from` to `to`.
    Drag {
        /// Where the button went down.
        from: MouseAt,
        /// Current pointer position.
        to: MouseAt,
    },
    /// Left-button drag finished (button released) at `to`.
    DragEnd {
        /// Where the button went down.
        from: MouseAt,
        /// Where the button was released.
        to: MouseAt,
    },
    /// Mouse wheel.
    Scroll {
        /// Pointer position.
        at: MouseAt,
        /// Wheel direction.
        dir: ScrollDir,
    },
    /// A scroll bar of the overlay on top was dragged or paged (playtest
    /// A3): show `offset` in its scrolling part `part`. Panes are scrolled
    /// through `ToolView::scroll_pane` instead, as by the wheel.
    ScrollTo {
        /// Which of the overlay's scrolling parts
        /// ([`crate::hit::ScrollOwner::Overlay`]).
        part: usize,
        /// The first row to show.
        offset: usize,
        /// How many rows the part shows.
        view: usize,
    },
    /// Right click: open the context menu at a position.
    ContextMenuAt(MouseAt),
    /// The pointer moved (no button held): hover highlight (E5). Floods
    /// are coalesced by the event loop; state changes only when the
    /// highlighted region does.
    PointerMoved(PointerAt),
    /// Run row `i` of the open list overlay: a left release on the same
    /// palette row the press began on. Carries the row so what runs is the
    /// row that was pressed, whatever the selection did meanwhile.
    ActivateRow(usize),
    /// Run row `row` of level `level` (0 = root) of the open context menu:
    /// a left release on the row the press began on.
    ActivateMenuRow {
        /// Menu level (submenus are 1).
        level: usize,
        /// Row within that level.
        row: usize,
    },
    /// Scroll level `level` of the open context menu a page, independently
    /// of the highlight (a click on its `▾ n more` / `▴ n above` cue): row
    /// `top` becomes the first shown (clamped to the content), and the
    /// highlight moves onto an enabled row of the new page if it has one.
    MenuPage {
        /// Menu level (submenus are 1).
        level: usize,
        /// The first row to show.
        top: usize,
        /// Rows the list shows at once.
        visible: usize,
    },

    /// The terminal was resized.
    Resize {
        /// New width in columns.
        width: u16,
        /// New height in rows.
        height: u16,
    },
    /// The terminal window gained (`true`) or lost (`false`) focus.
    FocusChanged(bool),

    /// Apprentice drawer (M10): toggle, start/halt the MCP server, review a
    /// quarantined agent note.
    Apprentice(ApprenticeCmd),
}

/// A row of Recast's method picker (playtest K1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodPick {
    /// One of the common methods (`GET`, `POST`, …).
    Named(&'static str),
    /// Ask for a method in a one-line field.
    Custom,
}

/// Lens shell (U4, `docs/ux/shell.md` L4, L5, L8): the Traffic peek and the
/// view switch of a message pane (`brief  raw  hex`; a response's `raw` and
/// `render` are [`RenderCmd`]s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewCmd {
    /// Open or close the peek under the Traffic list.
    Peek,
    /// Show the brief view (read-only: start line, kept headers, the fold
    /// line, the body).
    Brief,
    /// Show the raw bytes.
    Raw,
    /// Show the bytes as a hex dump.
    Hex,
    /// Show a response with its transfer and content codings undone
    /// (playtest E6, `docs/ux/message-views.md` §1): a view, the stored
    /// bytes stay; again: raw.
    Decoded,
    /// Show a JSON or XML body indented (P-DE-8,
    /// `docs/ux/message-views.md` §1.6): the same bytes on other lines, a
    /// response's codings undone first; again: raw.
    Pretty,
}

/// A command of a message pane's find bar (feedback F5 / F5b,
/// `docs/ux/message-views.md` §5). None has a default chord: the bar
/// opens by a click and from the palette (the defaults are the user's
/// call, `docs/ux/keybindings.md` §3.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindCmd {
    /// Open the bar with the keys in the find field (seeded from a
    /// one-line selection).
    Open,
    /// Open the bar with the keys in the replace field.
    ReplaceField,
    /// Close the bar; the keys go back to the message.
    Close,
    /// Go to the next match.
    Next,
    /// Go to the previous match.
    Prev,
    /// Open the mode menu (plain, regex, escape sequences, recipe).
    Mode,
    /// Toggle match case.
    Case,
    /// Toggle selection only.
    Selection,
    /// Replace the current match.
    Replace,
    /// Replace every match, as one undo step.
    ReplaceAll,
    /// Pick the saved recipe a recipe replace runs.
    Recipe,
}

impl FindCmd {
    /// Every command, in palette order.
    pub fn all() -> [FindCmd; 11] {
        [
            Self::Open,
            Self::ReplaceField,
            Self::Next,
            Self::Prev,
            Self::Mode,
            Self::Case,
            Self::Selection,
            Self::Replace,
            Self::ReplaceAll,
            Self::Recipe,
            Self::Close,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("find.open", "Find in message"),
            Self::ReplaceField => ("find.replace_field", "Find and replace in message"),
            Self::Close => ("find.close", "Find: close"),
            Self::Next => ("find.next", "Find: next match"),
            Self::Prev => ("find.prev", "Find: previous match"),
            Self::Mode => ("find.mode", "Find: mode…"),
            Self::Case => ("find.case", "Find: match case"),
            Self::Selection => ("find.selection", "Find: selection only"),
            Self::Replace => ("find.replace", "Find: replace match"),
            Self::ReplaceAll => ("find.replace_all", "Find: replace all"),
            Self::Recipe => ("find.recipe", "Find: pick recipe…"),
        }
    }

    /// True for the commands that change the message.
    pub fn edits(self) -> bool {
        matches!(self, Self::Replace | Self::ReplaceAll)
    }
}

/// What a row of a find bar's menus sets.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FindPick {
    /// How the fields are read.
    Mode(hexe_core::find::Mode),
    /// The saved recipe of this library name.
    Recipe(String),
}

/// What `save.*` takes (playtest E7, `docs/ux/message-views.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaveCmd {
    /// The response (else the request).
    pub response: bool,
    /// Which part of it.
    pub part: hexe_core::http::save::SavePart,
}

impl SaveCmd {
    /// Every command, in palette order: the response's four, the request's.
    pub fn all() -> [SaveCmd; 8] {
        use hexe_core::http::save::SavePart as P;
        let of = |response, part| SaveCmd { response, part };
        [
            of(true, P::Whole),
            of(true, P::Headers),
            of(true, P::Body),
            of(true, P::BodyDecoded),
            of(false, P::Whole),
            of(false, P::Headers),
            of(false, P::Body),
            of(false, P::BodyDecoded),
        ]
    }

    /// Stable id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        use hexe_core::http::save::SavePart as P;
        match (self.response, self.part) {
            (true, P::Whole) => ("save.response", "Save response to file…"),
            (true, P::Headers) => ("save.response_headers", "Save response headers to file…"),
            (true, P::Body) => (
                "save.response_body",
                "Save response body to file… (as received)",
            ),
            (true, P::BodyDecoded) => (
                "save.response_body_decoded",
                "Save response body to file… (decoded)",
            ),
            (false, P::Whole) => ("save.request", "Save request to file…"),
            (false, P::Headers) => ("save.request_headers", "Save request headers to file…"),
            (false, P::Body) => (
                "save.request_body",
                "Save request body to file… (as received)",
            ),
            (false, P::BodyDecoded) => (
                "save.request_body_decoded",
                "Save request body to file… (decoded)",
            ),
        }
    }

    /// Puts the `Save to file` submenu into a message pane's menu: in a
    /// group of its own before the menu's last group (the editor's view
    /// toggles stay last).
    pub fn add_to(entries: &mut Vec<crate::menu::Entry>, response: bool) {
        let at = entries
            .iter()
            .rposition(|e| matches!(e, crate::menu::Entry::Separator))
            .unwrap_or(entries.len());
        entries.insert(at, Self::menu(response));
        entries.insert(at, crate::menu::Entry::Separator);
    }

    /// The `Save to file` submenu of a message pane: the four parts of its
    /// side. The whole request is not among them: it has its row beside
    /// `Copy as` ([`crate::menu::add_save_request`]).
    pub fn menu(response: bool) -> crate::menu::Entry {
        let rows = SaveCmd::all()
            .into_iter()
            .filter(|c| c.response == response && *c != crate::menu::SAVE_REQUEST)
            .map(|c| {
                crate::menu::Item::new(Action::Save(c))
                    .label(match c.part {
                        hexe_core::http::save::SavePart::Whole => "Whole message…",
                        hexe_core::http::save::SavePart::Headers => "Headers…",
                        hexe_core::http::save::SavePart::Body => "Body as received…",
                        hexe_core::http::save::SavePart::BodyDecoded => "Body, decoded…",
                    })
                    .into()
            })
            .collect();
        crate::menu::Entry::Submenu(crate::menu::Submenu::new("Save to file", rows))
    }
}

/// `message.*`: which of a request and its response is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageCmd {
    /// The other one.
    Switch,
    /// The request.
    Request,
    /// The response.
    Response,
}

impl MessageCmd {
    /// True when the response is shown next, `response` being shown now.
    pub fn response(self, response: bool) -> bool {
        match self {
            Self::Switch => !response,
            Self::Request => false,
            Self::Response => true,
        }
    }
}

impl ViewCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> [ViewCmd; 6] {
        [
            Self::Peek,
            Self::Brief,
            Self::Raw,
            Self::Pretty,
            Self::Hex,
            Self::Decoded,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Peek => ("traffic.peek", "Peek / close peek"),
            Self::Brief => ("view.brief", "View: brief"),
            Self::Raw => ("view.raw", "View: raw"),
            Self::Hex => ("view.hex", "View: hex"),
            Self::Decoded => ("view.decoded", "View: decoded (content coding undone)"),
            Self::Pretty => ("view.pretty", "View: pretty (JSON and XML indented)"),
        }
    }
}

/// An in-place conversion of the editor selection through a core
/// [`Transform`] (the editor menu's Convert selection submenu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Conversion {
    /// Percent-decode (lenient: malformed escapes stay).
    UrlDecode,
    /// Percent-encode URL key characters.
    UrlEncode,
    /// Base64-decode (either alphabet, padding optional).
    Base64Decode,
    /// Base64-encode (standard alphabet, padded).
    Base64Encode,
}

impl Conversion {
    /// Every conversion, in menu order.
    pub const ALL: [Conversion; 4] = [
        Self::UrlDecode,
        Self::UrlEncode,
        Self::Base64Decode,
        Self::Base64Encode,
    ];

    /// The core transform it applies.
    pub fn transform(self) -> Transform {
        match self {
            Self::UrlDecode => Transform::UrlDecode {
                strict: false,
                form: false,
            },
            Self::UrlEncode => Transform::UrlEncode {
                mode: UrlEncodeMode::KeyChars,
            },
            Self::Base64Decode => Transform::Base64Decode,
            Self::Base64Encode => Transform::Base64Encode {
                variant: Base64Variant::Standard,
            },
        }
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::UrlDecode => ("editor.url_decode", "URL-decode selection"),
            Self::UrlEncode => ("editor.url_encode", "URL-encode selection"),
            Self::Base64Decode => ("editor.base64_decode", "Base64-decode selection"),
            Self::Base64Encode => ("editor.base64_encode", "Base64-encode selection"),
        }
    }
}

/// The tab slots `tab.select.1`..9 name. Slot 0 (`tab.select.1`) was the
/// Dashboard's: no tab is there, the id is read as `messages.show`
/// (`keymap::legacy`) and is not bindable.
pub const SELECT_TAB_SLOTS: usize = 9;

const SELECT_TAB_IDS: [&str; SELECT_TAB_SLOTS] = [
    "tab.select.1",
    "tab.select.2",
    "tab.select.3",
    "tab.select.4",
    "tab.select.5",
    "tab.select.6",
    "tab.select.7",
    "tab.select.8",
    "tab.select.9",
];

/// Titles of `tab.select.N`, named after the tool in that slot
/// ([`crate::tools::ToolId::tab`]; a test keeps the two in sync).
const SELECT_TAB_TITLES: [&str; SELECT_TAB_SLOTS] = [
    "Go to tab",
    "Go to Proxy",
    "Go to Recast",
    "Go to Ritual",
    "Go to Target",
    "Go to Scanner",
    "Go to Transmuter",
    "Go to Scry",
    "Go to Logger",
];

/// What a `Transmute with recipe…` menu row runs (TX-T9).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RecipePick {
    /// The recipe view's working recipe.
    Current,
    /// The saved recipe of this library name.
    Saved(String),
    /// No recipe: the selection becomes the recipe view's Input.
    Open,
}

impl Action {
    /// Every bindable action (no runtime payload), in palette order.
    /// Includes `SelectTab(1..9)`: slot 0 was the Dashboard's and stays
    /// empty, so every other `tab.select.N` keeps its tool.
    pub fn all() -> Vec<Action> {
        use Action::*;
        let mut v = vec![Quit, CommandPalette, Help];
        v.extend(WalkCmd::all().into_iter().map(Walkthrough));
        v.extend(
            crate::onboarding::terminal::TermCmd::all()
                .into_iter()
                .map(Terminal),
        );
        v.extend(
            crate::onboarding::colours::ColCmd::all()
                .into_iter()
                .map(Colours),
        );
        v.extend(crate::setup::SetupCmd::all().into_iter().map(Setup));
        v.extend(
            crate::messages::MessagesCmd::all()
                .into_iter()
                .map(Messages),
        );
        v.extend(
            crate::shell::waiting::WaitingCmd::all()
                .into_iter()
                .map(Waiting),
        );
        v.extend(
            crate::tutorial::TutorialCmd::all()
                .into_iter()
                .map(Tutorial),
        );
        v.extend([
            ProjectNew,
            ProjectOpen,
            ProjectRecent,
            ProjectSaveAs,
            ExampleOpen,
            ExampleClose,
            Redraw,
            Jump(crate::jump::JumpCmd::Start),
            EyecandyToggle,
            FocusNext,
            FocusPrev,
            FieldComplete,
            FieldExpand,
            Message(MessageCmd::Switch),
            Message(MessageCmd::Request),
            Message(MessageCmd::Response),
            PaneGrow,
            PaneShrink,
            SplitToggle,
            TabNext,
            TabPrev,
        ]);
        v.extend(
            (crate::tools::FIRST_BUILTIN_SLOT..SELECT_TAB_SLOTS)
                .filter_map(TabId::from_slot)
                .map(SelectTab),
        );
        v.extend(
            crate::shell::lens::Lens::ALL
                .into_iter()
                .map(crate::shell::lens::Lens::go_action)
                .filter(|a| matches!(a, GoLens(_))),
        );
        v.extend([LensMenu, ViewMenu, ColumnMenu]);
        v.extend(
            crate::shell::quick_menu::ShellCmd::all()
                .into_iter()
                .map(Shell),
        );
        v.extend(ViewCmd::all().map(View));
        v.extend(SaveCmd::all().map(Save));
        v.extend(FindCmd::all().map(Find));
        v.extend([
            ScrollUp,
            ScrollDown,
            ScrollTop,
            ScrollBottom,
            PageUp,
            PageDown,
            Confirm,
            Cancel,
            ContextMenu,
            PivotOpen,
            DialogExpandGroup,
        ]);
        v.extend(crate::entity_edit::GraphEditCmd::ALL.map(GraphEdit));
        v.extend(crate::tags::TagCmd::ALL.map(Tag));
        v.extend([
            Search,
            CastRequest,
            RecastHistoryNext,
            RecastHistoryPrev,
            RecastTabNext,
            RecastTabPrev,
            RecastNewTab,
            RecastCloseTab,
            RecastReopenTab,
            RecastTabMenu,
            RecastRenameTab,
            RecastDuplicateTab,
            RecastTitleRestore,
            RecastCloseOtherTabs,
            RecastEditTarget,
            RecastCancelSend,
            RecastPasteAsTab,
            RecastAutoContentLength,
            RecastMethodMenu,
            RecastMakeVariable,
            RecastTemplateChange,
            RecastFollowRedirect,
            SendToRecast,
            SwitchToRecast,
            SendToRitual,
            SendToTransmuter,
            PipeToShell,
            SetVarFromSelection,
            VarsShow,
            HooksShow,
            HooksReload,
            SendToScry,
            SendResponseToScry,
            ShowInTraffic,
            ToggleIntercept,
            Forward,
            Drop,
            RestartProxy,
            OpenExternalEditor,
            Copy,
            Cut,
            PasteClipboard,
            Undo,
            Redo,
            ExpandSelection,
            ShrinkSelection,
            SelectAll,
            DeleteLine,
            DeleteToEol,
            OpenLine { above: false },
            OpenLine { above: true },
            JoinLine,
            EditorModeToggle,
            VimNormal,
            VimInsert,
            ToggleWrap,
            ToggleLineNumbers,
            FixContentLength,
            CopyUrl,
            CopyAsCurl,
            CopyAsHttp,
            Convert(Conversion::UrlDecode),
            Convert(Conversion::UrlEncode),
            Convert(Conversion::Base64Decode),
            Convert(Conversion::Base64Encode),
            OastPollNow,
            OastNewClient,
            OastShowStatus,
        ]);
        v.extend(OastCmd::all().into_iter().map(Oast));
        v.extend(SignalsCmd::all().into_iter().map(Signals));
        v.extend(CanaryCmd::all().into_iter().map(Canary));
        v.extend(InsertionCmd::all().into_iter().map(Insertion));
        // P0.1: Quick Cast sits with the scan-point actions.
        v.extend([
            QuickCast,
            QuickCastFromFile,
            QuickCastNew,
            QuickCastAsk,
            QuickCastAskCancel,
        ]);
        v.extend(CastSettingsCmd::all().into_iter().map(CastSettings));
        v.extend(GroupCmd::all().into_iter().map(RecastGroup));
        v.extend(ListCmd::all().into_iter().map(RecastList));
        v.extend(ScannerCmd::all().into_iter().map(Scanner));
        v.extend(TargetCmd::all().into_iter().map(Target));
        v.extend(TransmuterCmd::all().into_iter().map(Transmuter));
        v.extend(ScryCmd::all().into_iter().map(Scry));
        v.extend(ReplayCmd::all().into_iter().map(Replay));
        v.extend(ScryOverlayCmd::all().into_iter().map(ScryOverlay));
        v.extend(LoggerCmd::all().into_iter().map(Logger));
        v.extend(FindingsCmd::all().into_iter().map(Findings));
        v.extend(JobsCmd::all().into_iter().map(Jobs));
        v.extend(SettingsCmd::all().into_iter().map(Settings));
        v.extend(ExtensionsCmd::all().into_iter().map(Extensions));
        v.extend([PluginViewActions, PluginViewReload]);
        v.extend(ApprenticeCmd::all().into_iter().map(Apprentice));
        v.extend(RenderCmd::all().into_iter().map(Render));
        // Ritual's own actions follow Send to Ritual.
        let after_send = v
            .iter()
            .position(|a| *a == SendToRitual)
            .map_or(v.len(), |i| i + 1);
        v.splice(
            after_send..after_send,
            RitualCmd::all().into_iter().map(Ritual),
        );
        // History actions sit with the other Proxy actions (palette order).
        let after_proxy = v
            .iter()
            .position(|a| *a == RestartProxy)
            .map_or(v.len(), |i| i + 1);
        v.splice(
            after_proxy..after_proxy,
            InterceptCmd::all()
                .into_iter()
                .map(Intercept)
                .chain(HistoryAction::all().into_iter().map(History))
                .chain(InterceptCmd::ws_all().into_iter().map(Intercept))
                // HEXE's managed browser (Q10) sits with the Proxy actions,
                // and the keys of its Hexglass menu (BX3) after it.
                .chain(BrowserCmd::all().into_iter().map(Browser))
                // BX-E: the user's browser extensions, with the browser.
                .chain(BrowserExtCmd::all().into_iter().map(BrowserExt))
                // MR: match and replace sits with the Proxy actions.
                .chain(RulesCmd::all().into_iter().map(Rules))
                .chain(crate::glass::GlassCmd::all().into_iter().map(Glass))
                // The "port in use" dialog (playtest C1) too.
                .chain(
                    crate::port_prompt::PortCmd::all()
                        .into_iter()
                        .map(PortPrompt),
                ),
        );
        v
    }

    /// Looks up a bindable action by its keymap id.
    pub fn from_id(id: &str) -> Option<Action> {
        Self::all().into_iter().find(|a| a.id() == id)
    }

    /// True if the action can appear in a keymap (no runtime payload).
    #[allow(dead_code)] // consumed by the keymap editor (J2) and tests
    pub fn is_bindable(&self) -> bool {
        match self {
            Action::SelectTab(n) => {
                (crate::tools::FIRST_BUILTIN_SLOT..SELECT_TAB_SLOTS).contains(&n.slot())
            }
            other => Self::all().contains(other),
        }
    }

    /// True when `self` and `other` are one button drawn twice, each time
    /// for the set it stood for then (`Forward these 44`, then 45): a
    /// release on the second is a click on the first
    /// ([`crate::hit::ClickTracker`]).
    pub fn same_button(&self, other: &Action) -> bool {
        match (self, other) {
            (Action::Intercept(a), Action::Intercept(b)) => a.same_button(*b),
            _ => false,
        }
    }

    /// Stable id used in `keymap.toml` (e.g. `"recast.cast"`).
    pub fn id(&self) -> &'static str {
        self.meta().0
    }

    /// Human-readable title for the palette and help overlay.
    pub fn title(&self) -> &'static str {
        self.meta().1
    }

    /// Palette / help grouping.
    pub fn category(&self) -> Category {
        self.meta().2
    }

    /// Pure navigation primitives (`nav.up`, `nav.confirm`, …): listed in
    /// help but ranked last in the palette, which holds focus while open.
    pub fn is_navigation_primitive(&self) -> bool {
        self.id().starts_with("nav.")
            && !matches!(self, Action::ContextMenu | Action::Search | Action::Jump(_))
    }

    fn meta(&self) -> (&'static str, &'static str, Category) {
        use Action::*;
        use Category as C;
        match self {
            Quit => ("app.quit", "Quit hexe", C::App),
            CommandPalette => ("app.palette", "Open command palette", C::App),
            Help => ("app.help", "Show keyboard shortcuts", C::App),
            Redraw => ("app.redraw", "Redraw the screen", C::App),
            Jump(c) => c.meta(),
            EyecandyToggle => ("ui.eyecandy.toggle", "Toggle eye candy", C::App),
            Walkthrough(c) => c.meta(),
            Terminal(c) => c.meta(),
            Colours(c) => c.meta(),
            Setup(c) => c.meta(),
            Messages(c) => c.meta(),
            Waiting(c) => c.meta(),
            Tutorial(c) => c.meta(),
            ProjectNew => ("app.project_new", "New project…", C::App),
            ProjectOpen => ("app.project_open", "Open project…", C::App),
            ProjectRecent => ("app.project_recent", "Recent projects", C::App),
            ProjectSaveAs => ("app.project_save_as", "Save project as…", C::App),
            ExampleOpen => ("example.open", "Open example project", C::App),
            ExampleClose => ("example.close", "Close example project", C::App),
            FocusNext => ("focus.next", "Focus next pane", C::Navigation),
            FocusPrev => ("focus.prev", "Focus previous pane", C::Navigation),
            FieldComplete => ("field.complete", "Complete path", C::Navigation),
            FieldExpand => ("field.expand", "Open larger", C::Navigation),
            Message(MessageCmd::Switch) => (
                "message.switch",
                "Switch between request and response",
                C::Navigation,
            ),
            Message(MessageCmd::Request) => ("message.request", "Show the request", C::Navigation),
            Message(MessageCmd::Response) => {
                ("message.response", "Show the response", C::Navigation)
            }
            PaneGrow => ("layout.pane_grow", "Grow focused pane", C::Navigation),
            PaneShrink => ("layout.pane_shrink", "Shrink focused pane", C::Navigation),
            SplitToggle => (
                "layout.split_toggle",
                "Toggle split orientation",
                C::Navigation,
            ),
            TabNext => ("tab.next", "Next tool", C::Navigation),
            TabPrev => ("tab.prev", "Previous tool", C::Navigation),
            SelectTab(n) => match (
                SELECT_TAB_IDS.get(n.slot()),
                SELECT_TAB_TITLES.get(n.slot()),
            ) {
                (Some(id), Some(title)) => (id, title, C::Navigation),
                _ => ("tab.select", "Go to tool", C::Navigation),
            },
            GoLens(lens) => {
                let (id, title) = crate::shell::lens::go_meta(*lens);
                (id, title, C::Navigation)
            }
            LensMenu => ("shell.lens_menu", "Open lens menu", C::Navigation),
            ViewMenu => ("shell.view_menu", "Open view menu", C::Navigation),
            ColumnMenu => ("list.column_menu", "Columns and sort…", C::Navigation),
            Shell(c) => c.meta(),
            View(c) => {
                let (id, title) = c.meta();
                (id, title, C::Navigation)
            }
            Save(c) => {
                let (id, title) = c.meta();
                (id, title, C::Message)
            }
            ScrollUp => ("nav.up", "Move up", C::Navigation),
            ScrollDown => ("nav.down", "Move down", C::Navigation),
            ScrollTop => ("nav.top", "Move to top", C::Navigation),
            ScrollBottom => ("nav.bottom", "Move to bottom", C::Navigation),
            PageUp => ("nav.page_up", "Page up", C::Navigation),
            PageDown => ("nav.page_down", "Page down", C::Navigation),
            Confirm => ("nav.confirm", "Confirm", C::Navigation),
            Cancel => ("nav.cancel", "Cancel or close", C::Navigation),
            ContextMenu => ("nav.context_menu", "Open context menu", C::Navigation),
            Search => ("nav.search", "Search or filter", C::Navigation),
            CastRequest => ("recast.cast", "Cast request", C::Recast),
            RecastHistoryNext => ("recast.history_next", "Next request in history", C::Recast),
            RecastHistoryPrev => (
                "recast.history_prev",
                "Previous request in history",
                C::Recast,
            ),
            RecastTabNext => ("recast.tab_next", "Next Recast tab", C::Recast),
            RecastTabPrev => ("recast.tab_prev", "Previous Recast tab", C::Recast),
            RecastNewTab => ("recast.tab_new", "New Recast tab", C::Recast),
            RecastCloseTab => ("recast.tab_close", "Close Recast tab", C::Recast),
            RecastReopenTab => ("recast.tab_reopen", "Reopen closed tab", C::Recast),
            RecastTabMenu => ("recast.tab_menu", "Tab menu…", C::Recast),
            RecastRenameTab => ("recast.tab_rename", "Rename Recast tab", C::Recast),
            RecastDuplicateTab => ("recast.tab_duplicate", "Duplicate Recast tab", C::Recast),
            // QA-2172: the palette and the tab menu use one title.
            RecastTitleRestore => ("recast.title_restore", "Restore automatic title", C::Recast),
            RecastCloseOtherTabs => (
                "recast.tab_close_others",
                "Close other Recast tabs",
                C::Recast,
            ),
            RecastEditTarget => ("recast.edit_target", "Edit target", C::Recast),
            RecastCancelSend => ("recast.cancel", "Cancel sending", C::Recast),
            RecastPasteAsTab => ("recast.paste_as_tab", "Paste as new Recast tab", C::Recast),
            RecastAutoContentLength => (
                "recast.auto_content_length",
                "Auto length: fix Content-Length on cast (this tab)",
                C::Recast,
            ),
            RecastMethodMenu => ("recast.method_menu", "Change method…", C::Recast),
            RecastMakeVariable => (
                "recast.make_variable",
                "Make the recorded {{name}} a variable",
                C::Recast,
            ),
            RecastSetMethod(_) => ("mouse.recast_method", "Set method", C::Mouse),
            ResponseDecoded(_) => ("mouse.response_decoded", "Response view: decoded", C::Mouse),
            MessageView { .. } => ("mouse.message_view", "Message view", C::Mouse),
            Find(c) => {
                let (id, title) = c.meta();
                (id, title, C::Message)
            }
            PaneFind { .. } => ("mouse.find", "Find bar", C::Mouse),
            FindPick(_) => ("mouse.find_pick", "Find: set mode or recipe", C::Mouse),
            RecastSelectTab(_) => ("mouse.recast_tab", "Select Recast tab", C::Mouse),
            RecastHistorySelect(_) => ("recast.history_select", "Show attempt", C::Mouse),
            CastSettings(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Recast })
            }
            RecastGroup(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Recast })
            }
            RecastList(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Recast })
            }
            RecastFollowRedirect => ("recast.follow_redirect", "Follow redirect", C::Recast),
            RecastCloseTabAt(_) => ("mouse.recast_tab_close", "Close Recast tab", C::Mouse),
            SendToRecast => ("recast.send_to", "Send to Recast", C::Message),
            SendUrlToRecast { .. } => ("recast.send_url_to", "Send URL to Recast", C::Message),
            SendUrlToRitual { .. } => ("ritual.send_url_to", "Send URL to Ritual", C::Message),
            RecastTemplateChange => (
                "recast.template_change",
                "Change request template",
                C::Recast,
            ),
            RecastTemplatePick(_) => ("mouse.recast_template_pick", "Use template", C::Mouse),
            SwitchToRecast => ("recast.switch_to", "Go to Recast", C::Navigation),
            SendToRitual => (
                "ritual.send_to",
                "Send to Ritual (selection becomes a payload position)",
                C::Message,
            ),
            Ritual(c) => {
                let (id, title) = c.meta();
                let category = match c {
                    RitualCmd::SelectTab(_) | RitualCmd::CloseTabAt(_) => C::Mouse,
                    _ => C::Ritual,
                };
                (id, title, category)
            }
            SendToTransmuter => ("transmuter.send_to", "Send to Transmuter", C::Message),
            PipeToShell => ("pipe.to_shell", "Pipe to shell command…", C::Message),
            SetVarFromSelection => (
                "vars.set_from_selection",
                "Set variable from selection…",
                C::Message,
            ),
            VarsShow => ("vars.show", "Variables…", C::Message),
            HooksShow => ("hooks.show", "Hooks…", C::App),
            HooksReload => ("hooks.reload", "Reload hooks", C::App),
            HookToggle { .. } => ("hooks.toggle", "Turn a hook on or off", C::App),
            Transmuter(c) => c.meta(),
            SendToScry => ("scry.send_to", "Send to Scry", C::Message),
            QuickCast => (
                "scan.quick_cast",
                "Quick Cast… (fuzz or scan the selection)",
                C::Scanner,
            ),
            QuickCastRun { .. } => ("cast.run", "Run saved Cast", C::Message),
            QuickCastScan { .. } => ("cast.scan", "Quick scan the selection", C::Message),
            QuickCastFromFile => (
                "cast.from_file",
                "New Cast from file… (fuzz selection)",
                C::Message,
            ),
            QuickCastNew => ("cast.new", "New Cast… (fuzz selection)", C::Message),
            QuickCastAsk => (
                "cast.ask_apprentice",
                "Ask Apprentice… (propose a Cast for the selection)",
                C::Message,
            ),
            QuickCastAskCancel => (
                "cast.ask_cancel",
                "Cancel Cast ask (stop asking the Apprentice for a Cast)",
                C::Message,
            ),
            CastForm(_) => ("cast.form", "Quick Cast form", C::Message),
            SendResponseToScry => ("scry.send_response_to", "Send response to Scry", C::Message),
            ShowInTraffic => (
                "exchange.show_in_traffic",
                "Show this exchange in Traffic",
                C::Message,
            ),
            Scry(c) => c.meta(),
            Replay(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Message })
            }
            Table(c) => {
                let (id, title) = c.meta();
                (id, title, C::Mouse)
            }
            ScryOverlay(c) => c.meta(),
            Logger(c) => c.meta(),
            Findings(c) => c.meta(),
            Jobs(c) => c.meta(),
            Browser(c) => c.meta(),
            Glass(c) => c.meta(),
            DialogExpandGroup => (
                "dialog.expand_group",
                "Show or hide a group of flags",
                C::Navigation,
            ),
            Settings(c) => c.meta(),
            Rules(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Proxy })
            }
            BrowserExt(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Proxy })
            }
            Extensions(c) => c.meta(),
            Apprentice(c) => {
                let (id, title) = c.meta();
                (id, title, c.category())
            }
            PluginMenuItem { .. } => ("plugin.menu_item", "Plugin action", C::Extensions),
            PluginView { .. } => ("plugin_view.run", "Plugin view action", C::Extensions),
            PluginRow { .. } => ("plugin_view.row", "Plugin row action", C::Extensions),
            PluginCommand { .. } => ("plugin.command", "Plugin command", C::Extensions),
            PluginViewActions => ("plugin_view.actions", "Plugin actions", C::Extensions),
            PluginViewReload => ("plugin_view.reload", "Reload this plugin", C::Extensions),
            PivotOpen => ("graph.pivot_open", "Pivot (next actions)", C::Navigation),
            Pivot(_) => ("graph.pivot", "Pivot", C::Navigation),
            GraphEdit(c) => c.meta(),
            Tag(c) => c.meta(),
            PortPrompt(c) => c.meta(),
            EntityEditClick(_) => ("graph.edit_dialog", "Tags and note dialog", C::Navigation),
            ScanParamsClick(_) => ("mouse.scan_params", "Scan parameters form", C::Scanner),
            ConsentButton(_) => (
                "mouse.plugin_consent",
                "Plugin consent button",
                C::Extensions,
            ),
            Render(c) => {
                let (id, title) = c.meta();
                (id, title, C::Message)
            }
            ToggleIntercept => ("proxy.intercept_toggle", "Toggle intercept", C::Proxy),
            Forward => ("proxy.forward", "Forward intercepted message", C::Proxy),
            Drop => ("proxy.drop", "Drop intercepted message", C::Proxy),
            RestartProxy => ("proxy.restart", "Restart proxy", C::Proxy),
            Target(c) => c.meta(),
            OastPollNow => ("oast.poll_now", "Poll Oracle now", C::Oracle),
            OastNewClient => ("oast.new_client", "Start a new Oracle client", C::Oracle),
            OastShowStatus => ("oast.status", "Show Oracle status", C::Oracle),
            Oast(c) => {
                let (id, title) = c.meta();
                let category = if *c == OastCmd::Show {
                    C::Navigation
                } else {
                    C::Oracle
                };
                (id, title, category)
            }
            Canary(c) => {
                let (id, title) = c.meta();
                let category = if *c == CanaryCmd::Show {
                    C::Navigation
                } else {
                    C::Canary
                };
                (id, title, category)
            }
            Signals(c) => {
                let (id, title) = c.meta();
                (id, title, if c.is_mouse() { C::Mouse } else { C::Oracle })
            }
            Insertion(c) => {
                let (id, title) = c.meta();
                (id, title, C::Scanner)
            }
            InsertionOpenAt(_) => ("mouse.insertion_point", "Open insertion point", C::Mouse),
            InsertionScan { .. } => ("insertion.scan", "Scan for selected check", C::Scanner),
            InsertionRecipe { .. } => (
                "insertion.recipe",
                "Quick scan with a saved recipe",
                C::Scanner,
            ),
            TransmuteWith(_) => (
                "transmuter.recipe.with",
                "Transmute with this recipe",
                C::Message,
            ),
            Scanner(c) => {
                let (id, title) = c.meta();
                let category = if *c == ScannerCmd::Show {
                    C::Navigation
                } else if c.is_mouse() {
                    C::Mouse
                } else {
                    C::Scanner
                };
                (id, title, category)
            }
            OpenExternalEditor => ("editor.external", "Open in external editor", C::Editor),
            Copy => ("editor.copy", "Copy selection", C::Editor),
            Cut => ("editor.cut", "Cut selection", C::Editor),
            PasteClipboard => ("editor.paste", "Paste from clipboard", C::Editor),
            Undo => ("editor.undo", "Undo edit", C::Editor),
            Redo => ("editor.redo", "Redo edit", C::Editor),
            ExpandSelection => ("editor.expand_selection", "Expand selection", C::Editor),
            ShrinkSelection => ("editor.shrink_selection", "Shrink selection", C::Editor),
            SelectAll => ("editor.select_all", "Select all", C::Editor),
            DeleteLine => ("editor.delete_line", "Delete line", C::Editor),
            DeleteToEol => ("editor.delete_to_eol", "Delete to line end", C::Editor),
            OpenLine { above: false } => ("editor.open_line", "Open line below", C::Editor),
            OpenLine { above: true } => ("editor.open_line_above", "Open line above", C::Editor),
            JoinLine => ("editor.join_line", "Join line", C::Editor),
            EditorModeToggle => (
                "editor.mode_toggle",
                "Toggle vim / HEXE editor mode",
                C::Editor,
            ),
            VimNormal => ("editor.vim_normal", "Vim: normal mode", C::Editor),
            VimInsert => ("editor.vim_insert", "Vim: insert mode", C::Editor),
            ToggleWrap => ("editor.toggle_wrap", "Toggle line wrap", C::Editor),
            ToggleLineNumbers => (
                "editor.toggle_line_numbers",
                "Toggle line numbers",
                C::Editor,
            ),
            FixContentLength => (
                "editor.fix_content_length",
                "Fix Content-Length now",
                C::Editor,
            ),
            CopyUrl => ("message.copy_url", "Copy URL", C::Message),
            CopyAsCurl => ("message.copy_curl", "Copy as curl command", C::Message),
            CopyAsHttp => ("message.copy_http", "Copy as HTTP request", C::Message),
            Convert(c) => {
                let (id, title) = c.meta();
                (id, title, C::Editor)
            }
            History(h) => {
                let (id, title) = h.meta();
                (id, title, C::Proxy)
            }
            Intercept(c) => {
                let (id, title) = c.meta();
                let category = if c.shows_view() {
                    C::Navigation
                } else {
                    C::Proxy
                };
                (id, title, category)
            }
            Paste(_) => ("input.paste", "Paste", C::Input),
            InsertText(_) => ("input.insert", "Insert text", C::Input),
            ExternalEdited(_) => ("input.external_edited", "Apply external edit", C::Input),
            ReplaceSelection(_) => ("input.replace_selection", "Replace selection", C::Input),
            Key(_) => ("input.key", "Key input", C::Input),
            CapturedKey(_) => ("input.captured_key", "Captured key", C::Input),
            Click(_) => ("mouse.click", "Click", C::Mouse),
            DoubleClick(_) => ("mouse.double_click", "Double-click", C::Mouse),
            TripleClick(_) => ("mouse.triple_click", "Triple-click", C::Mouse),
            Drag { .. } => ("mouse.drag", "Drag", C::Mouse),
            DragEnd { .. } => ("mouse.drag_end", "Drag end", C::Mouse),
            Scroll { .. } => ("mouse.scroll", "Scroll", C::Mouse),
            ScrollTo { .. } => ("mouse.scroll_to", "Drag scroll bar", C::Mouse),
            ContextMenuAt(_) => ("mouse.context_menu", "Context menu", C::Mouse),
            PointerMoved(_) => ("mouse.pointer_moved", "Pointer moved", C::Mouse),
            ActivateRow(_) => ("mouse.activate_row", "Activate row", C::Mouse),
            ActivateMenuRow { .. } => ("mouse.activate_menu_row", "Run menu item", C::Mouse),
            MenuPage { .. } => ("mouse.menu_page", "Scroll menu", C::Mouse),
            Resize { .. } => ("terminal.resize", "Resize", C::Terminal),
            FocusChanged(_) => ("terminal.focus", "Focus change", C::Terminal),
        }
    }
}

/// Compact human summary, e.g. `Cast request`, `click (3,4)`,
/// `paste (12 bytes)`. Used for status text, never parsed.
impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn pos(f: &mut fmt::Formatter<'_>, verb: &str, at: &MouseAt) -> fmt::Result {
            write!(f, "{verb} ({},{})", at.column, at.row)?;
            if let Some(t) = &at.target {
                write!(f, " on {t}")?;
            }
            Ok(())
        }
        match self {
            Action::Paste(s) => write!(f, "paste ({} bytes)", s.len()),
            Action::InsertText(s) => write!(f, "insert ({} bytes)", s.len()),
            Action::ExternalEdited(b) => write!(f, "external edit ({} bytes)", b.0.len()),
            Action::ReplaceSelection(b) => write!(f, "replace selection ({} bytes)", b.0.len()),
            Action::Key(chord) => write!(f, "unbound key {chord}"),
            Action::CapturedKey(k) => write!(f, "captured key {}", k.raw),
            Action::Click(at) => pos(f, "click", at),
            Action::DoubleClick(at) => pos(f, "double-click", at),
            Action::TripleClick(at) => pos(f, "triple-click", at),
            Action::ContextMenuAt(at) => pos(f, "right-click", at),
            Action::PointerMoved(p) => {
                write!(f, "pointer ({},{})", p.column, p.row)?;
                match &p.region {
                    Some(r) => write!(f, " over {}", r.target),
                    None => Ok(()),
                }
            }
            Action::ActivateRow(i) => write!(f, "activate row {}", i.saturating_add(1)),
            Action::Drag { from, to } => write!(
                f,
                "drag ({},{}) → ({},{})",
                from.column, from.row, to.column, to.row
            ),
            Action::DragEnd { from, to } => write!(
                f,
                "drag end ({},{}) → ({},{})",
                from.column, from.row, to.column, to.row
            ),
            Action::Scroll { at, dir } => {
                let d = match dir {
                    ScrollDir::Up => "up",
                    ScrollDir::Down => "down",
                    ScrollDir::Left => "left",
                    ScrollDir::Right => "right",
                };
                pos(f, &format!("scroll {d}"), at)
            }
            Action::Resize { width, height } => write!(f, "resize {width}x{height}"),
            Action::FocusChanged(true) => f.write_str("focus gained"),
            Action::FocusChanged(false) => f.write_str("focus lost"),
            other => f.write_str(other.title()),
        }
    }
}

impl From<crate::glass::GlassCmd> for Action {
    fn from(c: crate::glass::GlassCmd) -> Self {
        Action::Glass(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_round_trip() {
        let all = Action::all();
        let ids: HashSet<_> = all.iter().map(Action::id).collect();
        assert_eq!(ids.len(), all.len(), "duplicate action ids");
        for a in &all {
            assert_eq!(Action::from_id(a.id()).as_ref(), Some(a));
            assert!(a.is_bindable());
            assert!(!a.title().is_empty());
        }
        assert_eq!(Action::from_id("nope"), None);
    }

    #[test]
    fn spec_section_9_actions_are_bindable() {
        for id in [
            "recast.cast",
            "recast.history_next",
            "recast.history_prev",
            "recast.tab_next",
            "recast.tab_prev",
            "recast.send_to",
            "recast.switch_to",
            "ritual.send_to",
            "proxy.intercept_toggle",
            "proxy.forward",
            "proxy.drop",
            "app.palette",
            "app.help",
            "editor.external",
            "nav.search",
            "app.quit",
        ] {
            assert!(Action::from_id(id).is_some(), "{id}");
        }
    }

    #[test]
    fn payload_actions_are_not_bindable() {
        let at = MouseAt {
            column: 0,
            row: 0,
            target: None,
            mods: Mods::NONE,
        };
        assert!(!Action::Paste("x".into()).is_bindable());
        assert!(!Action::InsertText("x".into()).is_bindable());
        assert!(!Action::Oast(OastCmd::CopyInstead).is_bindable());
        assert!(!Action::Click(at).is_bindable());
        // E5: pointer motion is mouse-only, never a palette row.
        let moved = Action::PointerMoved(PointerAt {
            column: 1,
            row: 2,
            region: None,
        });
        assert!(!moved.is_bindable());
        assert_eq!(moved.category(), Category::Mouse);
        assert_eq!(moved.to_string(), "pointer (1,2)");
        assert!(!Action::SelectTab(TabId(SELECT_TAB_SLOTS as u32)).is_bindable());
        assert!(!Action::RecastSelectTab(0).is_bindable());
        assert!(!Action::RecastCloseTabAt(0).is_bindable());
        assert_eq!(Action::SelectTab(TabId(42)).id(), "tab.select");
        assert_eq!(Action::SelectTab(TabId(0)).id(), "tab.select.1");
    }

    #[test]
    fn titles_and_categories_follow_ux_spec() {
        use Category as C;
        for (action, title, category) in [
            (Action::CommandPalette, "Open command palette", C::App),
            (Action::Help, "Show keyboard shortcuts", C::App),
            (Action::Quit, "Quit hexe", C::App),
            (Action::TabNext, "Next tool", C::Navigation),
            (Action::SelectTab(TabId(2)), "Go to Recast", C::Navigation),
            (Action::ScrollUp, "Move up", C::Navigation),
            (Action::ScrollDown, "Move down", C::Navigation),
            (Action::ContextMenu, "Open context menu", C::Navigation),
            (Action::Search, "Search or filter", C::Navigation),
            (Action::SwitchToRecast, "Go to Recast", C::Navigation),
            (Action::SendToRecast, "Send to Recast", C::Message),
            (
                Action::SendToRitual,
                "Send to Ritual (selection becomes a payload position)",
                C::Message,
            ),
            (
                Action::RecastHistoryNext,
                "Next request in history",
                C::Recast,
            ),
            (Action::Forward, "Forward intercepted message", C::Proxy),
            (Action::Drop, "Drop intercepted message", C::Proxy),
            (Action::RestartProxy, "Restart proxy", C::Proxy),
        ] {
            assert_eq!(action.title(), title);
            assert_eq!(action.category(), category, "{title}");
        }
    }

    #[test]
    fn select_tab_titles_name_the_tool_in_that_slot() {
        use crate::tools::ToolId;
        // Slot 0 was the Dashboard's.
        assert!(!Action::SelectTab(TabId(0)).is_bindable());
        for (i, tool) in ToolId::ALL
            .iter()
            .take(SELECT_TAB_SLOTS - 1)
            .enumerate()
            .map(|(i, t)| (i + 1, t))
        {
            assert_eq!(
                Action::SelectTab(TabId(i as u32)).title(),
                format!("Go to {}", tool.title())
            );
        }
    }

    #[test]
    fn navigation_primitives_are_the_nav_ids_except_menu_and_search() {
        let nav: Vec<&str> = Action::all()
            .iter()
            .filter(|a| a.is_navigation_primitive())
            .map(Action::id)
            .collect();
        assert_eq!(
            nav,
            [
                "nav.up",
                "nav.down",
                "nav.top",
                "nav.bottom",
                "nav.page_up",
                "nav.page_down",
                "nav.confirm",
                "nav.cancel"
            ]
        );
    }

    #[test]
    fn display_is_compact() {
        let at = MouseAt {
            column: 3,
            row: 4,
            target: Some(HitTarget::Button(Box::new(Action::SelectTab(TabId(1))))),
            mods: Mods::NONE,
        };
        assert_eq!(
            Action::Click(at).to_string(),
            "click (3,4) on button \"Go to Proxy\""
        );
        assert_eq!(Action::Paste("é".repeat(5)).to_string(), "paste (10 bytes)");
        assert_eq!(Action::CastRequest.to_string(), "Cast request");
    }
}
