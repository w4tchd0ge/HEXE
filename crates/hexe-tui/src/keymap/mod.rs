//! Keymap: per-context chord → [`Action`] bindings.
//!
//! Bindings live in TOML: one `[context]` table per [`Context`], mapping an
//! action id to a chord string or an array of chord strings:
//!
//! ```toml
//! [recast]
//! "recast.cast" = ["ctrl+space", "f5"]
//! ```
//!
//! The defaults are embedded from `assets/keymap.default.toml`; user files
//! are layered on top with [`Keymap::merge`].
//!
//! # Context chains
//!
//! Focus is a path, given innermost first, e.g. `[Editor, Recast]` for the
//! Recast request editor; `global` is always implicitly last. Lookup walks
//! the chain outward and the first level binding the chord wins. A
//! text-entry level ([`Context::is_text_entry`]) stops unmodified typing keys
//! ([`KeyChord::is_text_input`]): after its own bindings they go to the
//! widget as typed text and never reach outer levels. So `ctrl+space` still
//! reaches `[recast]` from the request editor while `?` and `j` are text.
//!
//! `[editor_vim]` is a closed level ([`Context::is_closed`]): the message
//! editor in vim mode owns every key, so past it only the doors out
//! ([`is_door`]) are looked up and any other chord goes to the editor.
//!
//! Chord syntax and the canonical form are documented in [`chord`].

pub mod chord;
pub mod label;
pub mod legacy;
pub mod plugin;
pub mod plugin_cmd;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use serde::Deserialize;

use crate::action::Action;
pub use chord::{ChordParseError, KeyChord, Mods};

/// The shipped default keymap.
pub const DEFAULT_KEYMAP_TOML: &str = include_str!("../../assets/keymap.default.toml");

/// The default bindings that deliberately have no key a legacy terminal can
/// send, as `(context, action id)`. Exactly one: Redraw the screen is
/// `ctrl+shift+l` only (user decision 2026-11-30; without the kitty
/// keyboard protocol it is run from the palette). The start-up warning
/// about kitty-only keys leaves these out, and the test
/// `defaults_have_no_kitty_only_actions` holds the list to what the
/// defaults really are. Nothing else may be added without such a decision.
pub const KITTY_ONLY_BY_DECISION: &[(Context, &str)] = &[(Context::Global, "app.redraw")];

/// A keybinding context: which part of the UI has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Context {
    /// Fallback for every context.
    #[default]
    Global,
    /// Proxy tab (intercept, history).
    Proxy,
    /// Recast tab.
    Recast,
    /// Ritual tab.
    Ritual,
    /// A focused text/message editor.
    Editor,
    /// The same editor in vim mode, in front of `Editor`
    /// (`docs/ux/editor-vim.md`): `editor_vim > editor > <tool> > global`.
    EditorVim,
    /// A focused single-line text field (search/filter, settings, payloads).
    TextInput,
    /// A focused list or table.
    List,
    /// The command palette.
    Palette,
    /// A history table (Proxy HTTP history, the Logger): row actions such
    /// as highlight, comment and delete. Sits between the tool and `list`:
    /// `global > proxy > history > list`.
    History,
    /// An open context menu (a modal overlay, like the palette).
    Menu,
    /// The Oracle tool (K5): poll, view switches.
    Oracle,
    /// The Oracle interactions table: `global > oracle >
    /// interactions > list`.
    Interactions,
    /// The Oracle payload list: `global > oracle > payloads >
    /// list`.
    Payloads,
    /// The Ritual results table: `global > ritual > results > list`.
    Results,
    /// The Target tool (G1): site map and scope.
    Target,
    /// The site map tree: `global > target > sitemap > list`.
    Sitemap,
    /// The scope rule list: `global > target > scope > list`.
    ScopeRules,
    /// The Services tree and detail (S2): `global > target > services >
    /// list`.
    Services,
    /// The Credentials list (S6): `global > target > credentials > list`.
    Credentials,
    /// The discovered-URL table of a service (L6): `global > target >
    /// services > list > service_urls`, inside `list` so its letters
    /// (`g` group, `s` sort) win over the list's and the tree's.
    ServiceUrls,
    /// The Transmuter tool (G2): `global > transmuter > editor`.
    Transmuter,
    /// Transmuter's recipe view (TX-T8, `transmuter-recipe.md` §7.1): the
    /// outer level of every recipe-view chain (the panels view's
    /// `[transmuter]` is not on it).
    TransmuterRecipe,
    /// The recipe's step rows: `global > transmuter_recipe >
    /// transmuter_steps > list`.
    TransmuterSteps,
    /// An expanded step's argument form (text entry): `global >
    /// transmuter_recipe > transmuter_args`.
    TransmuterArgs,
    /// The operation picker, pane or overlay (text entry: its search):
    /// `global > transmuter_recipe > transmuter_catalog`.
    TransmuterCatalog,
    /// The Scry tool (H3): `global > scry > list` (the item lists)
    /// or `global > scry > editor` (the compared items).
    Scry,
    /// The Logger tool (G3): `global > logger > history > list` (the log
    /// table) or `global > logger > editor` (the message panes).
    Logger,
    /// The Findings tool (V2): `global > findings > …`.
    Findings,
    /// The findings list: `global > findings > finding_list > list`.
    FindingList,
    /// A finding's detail rows: `global > findings > finding_detail > list`.
    FindingDetail,
    /// The Proxy WebSockets history table (B5): `global > proxy >
    /// websockets > list`.
    WebSockets,
    /// The Proxy WebSockets message viewer (B5): `global > proxy >
    /// websocket_message > editor`. Modified chords only: the read-only
    /// editor keeps the typing keys.
    WsMessage,
    /// The Tools tab's Jobs panel (S4): `global > jobs > list` (the jobs
    /// table), `global > jobs` (the output pane).
    Jobs,
    /// The Extensions tool (I2): plugin load/enable/disable/unload.
    Extensions,
    /// The Settings tool (J5): modified chords (undo).
    Settings,
    /// The Settings Sections list: `global > settings > settings_sections
    /// > list`.
    SettingsSections,
    /// The Settings fields: `global > settings > settings_fields > list`
    /// (`> text_input` while a value is typed).
    SettingsFields,
    /// The Canary tool (M7): cross-surface token tracking.
    Canary,
    /// The Canary token list: `global > canary > canary_list > list`.
    CanaryList,
    /// The Canary forms toggle strip: `global > canary > canary_forms`.
    CanaryForms,
    /// The Canary hits table: `global > canary > canary_hits > list`.
    CanaryHits,
    /// The Scanner tool (M6): scan tasks, issues, issue detail.
    Scanner,
    /// Insertion-reveal mode (M6): a **modal** context that swaps out the
    /// `Editor` while a request pane shows its discovered insertion points.
    /// Not a text-entry context — the buffer is read-only and bare keys drive
    /// the mode (`tab` next point, `enter` dropdown, `s` quick scan, `m`
    /// mark). Chain: `insertion > <tool> > global`.
    Insertion,
    /// The Apprentice window (AP2): its handoff cards (import, copy, open in
    /// Transmuter, note review, the Tier-2 confirm). Chain: `apprentice >
    /// global` — never the active tool's context.
    Apprentice,
    /// The Apprentice prompt line (a text field, AP6): `apprentice_prompt >
    /// text_input > apprentice > global`. It sits in front of the field so
    /// its `enter` (send), `shift+enter` (newline) and `up`/`down` (history)
    /// win over typing; bare letters still stop at `text_input`, so the
    /// card keys of `[apprentice]` never fire from the prompt.
    ApprenticePrompt,
    /// The Apprentice lens (AP3): its inbox list and the other views
    /// (`apprentice_inbox > list > apprentice > global`), and its detail
    /// card (`apprentice_inbox > apprentice > global`). Holds what differs
    /// from the window: `enter` opens, `v` peeks, the view switch.
    ApprenticeInbox,
    /// The Apprentice's Tier-3 run panel (AT9): its own keys (approve, deny,
    /// pause, stop, message, goal, the views). Chain: `apprentice_run >
    /// global`; never `[apprentice]` (its card letters mean other things
    /// there). While a line is typed (`message>` / `goal>`) the chain is
    /// `text_input > global`, so every printable key reaches the field.
    ApprenticeRun,
    /// The navigation menu (Q1, ` Go to `): a modal quick menu whose rows'
    /// letters live here. Chain: `go_menu > global`.
    GoMenu,
    /// The mode menu (Q1, ` Mode `): `mode_menu > global`.
    ModeMenu,
    /// The Space menu (U6, ` Space `, shell.md L11/L24): a modal quick menu
    /// whose rows' letters live here. Chain: `leader > global`.
    Leader,
    /// Mark rows mode (Q1, shell.md L22): **modal** and innermost over the
    /// focused list with its text-entry contexts swapped out, so `space`
    /// marks. Chain: `mark_rows > list > … > <tool> > global`.
    MarkRows,
    /// Resize panes mode (Q1, shell.md L23): **modal**; arrows move the
    /// active split. Chain: `resize > global`.
    Resize,
    /// The Cast Settings pane (Q4, recast.md §C): list-like, not text entry,
    /// so bare letters drive it. Chain: `cast_settings > recast > global`
    /// (`text_input > cast_settings > recast` while a dialog's field is
    /// open).
    CastSettings,
    /// Recast's `[ Group… ]` dialog off its text fields (Q3, recast.md
    /// §B.4): reorder and remove the selected item. Chain: `recast_group >
    /// recast > global` (`text_input > recast` while a field is typed in,
    /// so `delete` edits the text there).
    RecastGroup,
    /// The lens rail with focus (U5, shell.md L10): a list of lenses and
    /// bench items. Chain: `list > rail > global`, so the list moves and
    /// bare `space` opens the Space menu (U6).
    Rail,
    /// The tutorial (Q6, `tour.md`): innermost only while a Look step, the
    /// closing line or a tutorial card is on screen (C44), so its
    /// `tutorial.next` key never shadows a list's or an editor's own key on
    /// a Press or Do step. Chain: `tutorial > <the focused chain>`.
    Tutorial,
    /// A live tip or a first-visit tour (Q8, `tour.md` §13): innermost only
    /// while one is on screen, so a key bound to `tip.ok` /
    /// `tip.dismiss_forever` does nothing at any other time. No default
    /// chord (the user decides the layout, `keybindings.md` §3.11).
    Tip,
    /// The Map lens's surface tree (U8, `map.md` §4): innermost over the
    /// site map's and the Services tree's keys (chain `map_tree`, `list`,
    /// `sitemap`, `services`, `target`), so rebinds of the old contexts
    /// keep working.
    MapTree,
    /// The Map lens's card (U8): `global > target > list > map_card`.
    MapCard,
    /// The Replay-as view: `global > replay > list` or `editor`.
    Replay,
    /// The Scry comparison overlay: step differences, switch layout, words
    /// or bytes and request or response. Not text entry, so bare keys drive
    /// it. Chain: `scry_overlay > global`.
    ScryOverlay,
    /// The findings menu under the stats bar (lens shell): a modal list
    /// of the scanner's issues with a detail view. Not text entry, so bare
    /// keys drive it. Chain: `findings_menu > global`.
    FindingsMenu,
    /// HEXE's browser's Chrome shortcuts (BX3, `docs/ux/hexglass.md` §3):
    /// a **remote** context. No chain holds it, so the TUI never resolves
    /// its keys; they are written into Hexglass's manifest at launch.
    Browser,
    /// The HEXE menu's letters in HEXE's browser (BX3): a **remote**
    /// context, sent to the popup in `status.menu`.
    BrowserMenu,
    /// A plugin view's own table (TV4): `[plugin-<plugin>-<view>]`, behind
    /// the pane's context in the chain of a focused plugin pane. The slot
    /// is an interned id; [`plugin`] owns the table from slot to name.
    /// Not in [`Context::ALL`]: [`Keymap::contexts`] lists the built-in
    /// contexts and the live plugin ones.
    PluginView(plugin::CtxSlot),
}

impl Context {
    /// Every built-in context, `Global` first. A plugin view's context
    /// ([`Context::PluginView`]) exists only while its tab does, so it is
    /// not here: code that means "every context there is now" iterates
    /// [`Keymap::contexts`].
    pub const ALL: [Context; 65] = [
        Context::Global,
        Context::Proxy,
        Context::Recast,
        Context::Ritual,
        Context::Editor,
        Context::EditorVim,
        Context::TextInput,
        Context::List,
        Context::Palette,
        Context::History,
        Context::Menu,
        Context::Oracle,
        Context::Interactions,
        Context::Payloads,
        Context::Results,
        Context::Target,
        Context::Sitemap,
        Context::ScopeRules,
        Context::Services,
        Context::Credentials,
        Context::ServiceUrls,
        Context::Transmuter,
        Context::TransmuterRecipe,
        Context::TransmuterSteps,
        Context::TransmuterArgs,
        Context::TransmuterCatalog,
        Context::Scry,
        Context::Replay,
        Context::Logger,
        Context::Findings,
        Context::FindingList,
        Context::FindingDetail,
        Context::WebSockets,
        Context::WsMessage,
        Context::Jobs,
        Context::Extensions,
        Context::Settings,
        Context::SettingsSections,
        Context::SettingsFields,
        Context::Canary,
        Context::CanaryList,
        Context::CanaryForms,
        Context::CanaryHits,
        Context::Scanner,
        Context::Insertion,
        Context::Apprentice,
        Context::ApprenticePrompt,
        Context::ApprenticeInbox,
        Context::ApprenticeRun,
        Context::GoMenu,
        Context::ModeMenu,
        Context::Leader,
        Context::MarkRows,
        Context::Resize,
        Context::CastSettings,
        Context::RecastGroup,
        Context::Rail,
        Context::Tutorial,
        Context::Tip,
        Context::MapTree,
        Context::MapCard,
        Context::ScryOverlay,
        Context::FindingsMenu,
        Context::Browser,
        Context::BrowserMenu,
    ];

    /// Table name in `keymap.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Context::Global => "global",
            Context::Proxy => "proxy",
            Context::Recast => "recast",
            Context::Ritual => "ritual",
            Context::Editor => "editor",
            Context::EditorVim => "editor_vim",
            Context::TextInput => "text_input",
            Context::List => "list",
            Context::Palette => "palette",
            Context::History => "history",
            Context::Menu => "menu",
            Context::Oracle => "oracle",
            Context::Interactions => "interactions",
            Context::Payloads => "payloads",
            Context::Results => "results",
            Context::Target => "target",
            Context::Sitemap => "sitemap",
            Context::ScopeRules => "scope",
            Context::Services => "services",
            Context::Credentials => "credentials",
            Context::ServiceUrls => "service_urls",
            Context::Transmuter => "transmuter",
            Context::TransmuterRecipe => "transmuter_recipe",
            Context::TransmuterSteps => "transmuter_steps",
            Context::TransmuterArgs => "transmuter_args",
            Context::TransmuterCatalog => "transmuter_catalog",
            Context::Scry => "scry",
            Context::Replay => "replay",
            Context::Logger => "logger",
            Context::Findings => "findings",
            Context::FindingList => "finding_list",
            Context::FindingDetail => "finding_detail",
            Context::WebSockets => "websockets",
            Context::WsMessage => "websocket_message",
            Context::Jobs => "jobs",
            Context::Extensions => "extensions",
            Context::Settings => "settings",
            Context::SettingsSections => "settings_sections",
            Context::SettingsFields => "settings_fields",
            Context::Canary => "canary",
            Context::CanaryList => "canary_list",
            Context::CanaryForms => "canary_forms",
            Context::CanaryHits => "canary_hits",
            Context::Scanner => "scanner",
            Context::Insertion => "insertion",
            Context::Apprentice => "apprentice",
            Context::ApprenticePrompt => "apprentice_prompt",
            Context::ApprenticeInbox => "apprentice_inbox",
            Context::ApprenticeRun => "apprentice_run",
            Context::GoMenu => "go_menu",
            Context::ModeMenu => "mode_menu",
            Context::Leader => "leader",
            Context::MarkRows => "mark_rows",
            Context::Resize => "resize",
            Context::CastSettings => "cast_settings",
            Context::RecastGroup => "recast_group",
            Context::Rail => "rail",
            Context::Tutorial => "tutorial",
            Context::Tip => "tip",
            Context::MapTree => "map_tree",
            Context::MapCard => "map_card",
            Context::ScryOverlay => "scry_overlay",
            Context::FindingsMenu => "findings_menu",
            Context::Browser => "browser",
            Context::BrowserMenu => "browser_menu",
            Context::PluginView(slot) => plugin::name(slot),
        }
    }

    /// Human name for the help overlay and palette (`in Recast`).
    pub fn title(self) -> &'static str {
        match self {
            Context::Global => "Global",
            Context::Proxy => "Proxy",
            Context::Recast => "Recast",
            Context::Ritual => "Ritual",
            Context::Editor => "Editor",
            Context::EditorVim => "Editor (vim mode)",
            Context::TextInput => "Text field",
            Context::List => "List",
            Context::Palette => "Command palette",
            Context::History => "History table",
            Context::Menu => "Context menu",
            Context::Oracle => "Oracle",
            Context::Interactions => "Interactions",
            Context::Payloads => "Payloads",
            Context::Results => "Ritual results",
            Context::Target => "Target",
            Context::Sitemap => "Site map",
            Context::ScopeRules => "Scope rules",
            Context::Services => "Services",
            Context::Credentials => "Credentials",
            Context::ServiceUrls => "Discovered URLs",
            Context::Transmuter => "Transmuter",
            Context::TransmuterRecipe => "Transmuter recipe",
            Context::TransmuterSteps => "Recipe steps",
            Context::TransmuterArgs => "Step arguments",
            Context::TransmuterCatalog => "Operations",
            Context::Scry => "Scry",
            Context::Replay => "Replay as",
            Context::Logger => "Logger",
            Context::Findings => "Findings",
            Context::FindingList => "Findings list",
            Context::FindingDetail => "Finding detail",
            Context::WebSockets => "WebSockets history",
            Context::WsMessage => "WebSocket message",
            Context::Jobs => "Jobs",
            Context::Extensions => "Extensions",
            Context::Settings => "Settings",
            Context::SettingsSections => "Settings sections",
            Context::SettingsFields => "Settings fields",
            Context::Canary => "Canary",
            Context::CanaryList => "Canary tokens",
            Context::CanaryForms => "Canary forms",
            Context::CanaryHits => "Canary hits",
            Context::Scanner => "Scanner",
            Context::Insertion => "Insertion mode",
            Context::Apprentice => "Apprentice",
            Context::ApprenticePrompt => "Apprentice prompt",
            Context::ApprenticeInbox => "Apprentice lens",
            Context::ApprenticeRun => "Apprentice run panel",
            Context::GoMenu => "Go to menu",
            Context::ModeMenu => "Mode menu",
            Context::Leader => "Space menu",
            Context::MarkRows => "Mark rows",
            Context::Resize => "Resize panes",
            Context::CastSettings => "Cast Settings",
            Context::RecastGroup => "Recast group dialog",
            Context::Rail => "Rail",
            Context::Tutorial => "Tutorial",
            Context::Tip => "Live tip",
            Context::MapTree => "Map tree",
            Context::MapCard => "Map card",
            Context::ScryOverlay => "Scry overlay",
            Context::FindingsMenu => "Findings menu",
            Context::Browser => "HEXE's browser",
            Context::BrowserMenu => "HEXE's browser menu",
            // The table's name: hexe's own word for a plugin's place, never
            // a title the plugin chose.
            Context::PluginView(slot) => plugin::name(slot),
        }
    }

    /// Parses a table name: a built-in context's, or that of a plugin
    /// view that has been registered in this session.
    pub fn from_name(name: &str) -> Option<Context> {
        Self::ALL
            .into_iter()
            .find(|c| c.name() == name)
            .or_else(|| plugin::find(name).map(Context::PluginView))
    }

    /// True for widget contexts any tool can have (lists, editors, text
    /// fields, the palette, menus), as opposed to a tool's own contexts;
    /// the help lists a tool's own groups first.
    pub fn is_generic(self) -> bool {
        matches!(
            self,
            Context::List
                | Context::Editor
                | Context::EditorVim
                | Context::TextInput
                | Context::Palette
                | Context::Menu
        )
    }

    /// True for focused widgets the user types into: unmodified typing
    /// keys stop at this level instead of falling through to outer ones.
    pub fn is_text_entry(self) -> bool {
        matches!(
            self,
            Context::Editor
                | Context::Palette
                | Context::TextInput
                | Context::TransmuterArgs
                | Context::TransmuterCatalog
        )
    }

    /// True for a level that owns every key: past its own bindings only the
    /// doors ([`is_door`]) are looked up, the rest is the widget's.
    pub fn is_closed(self) -> bool {
        self == Context::EditorVim
    }

    /// True for the remote contexts (`[browser]`, `[browser_menu]`): keys
    /// of HEXE's browser, never resolved in the TUI and in no chain.
    pub fn is_remote(self) -> bool {
        matches!(self, Context::Browser | Context::BrowserMenu)
    }

    /// True for the quick menus (`[go_menu]`, `[mode_menu]`, `[leader]`),
    /// whose keys are the letters of their rows.
    pub fn is_quick_menu(self) -> bool {
        matches!(self, Context::GoMenu | Context::ModeMenu | Context::Leader)
    }
}

/// Focus paths the UI can produce, innermost first (`global` implicit).
/// [`Keymap::check`] is run over these at startup and in tests; a test in
/// [`crate::app`] asserts every chain the tools and overlays produce is
/// listed here.
pub const KNOWN_CHAINS: &[&[Context]] = &[
    &[],
    &[Context::Proxy],
    &[Context::List, Context::Proxy],
    &[Context::List, Context::History, Context::Proxy],
    &[Context::Editor, Context::Proxy],
    &[Context::EditorVim, Context::Editor, Context::Proxy],
    &[
        Context::TextInput,
        Context::List,
        Context::History,
        Context::Proxy,
    ],
    &[Context::Recast],
    &[Context::Editor, Context::Recast],
    &[Context::EditorVim, Context::Editor, Context::Recast],
    &[Context::TextInput, Context::Recast],
    &[Context::Ritual],
    &[Context::Editor, Context::Ritual],
    &[Context::EditorVim, Context::Editor, Context::Ritual],
    &[Context::List, Context::Ritual],
    &[Context::List, Context::Results, Context::Ritual],
    &[Context::TextInput, Context::Ritual],
    &[Context::List],
    &[Context::TextInput, Context::List],
    &[Context::Editor],
    &[Context::TextInput],
    // A message pane's bottom bar (F5): its find or replace field has the
    // keys, in whichever tool shows the message.
    &[Context::TextInput, Context::Editor, Context::Recast],
    &[Context::TextInput, Context::Proxy],
    &[Context::TextInput, Context::WsMessage, Context::Proxy],
    &[Context::TextInput, Context::Logger],
    &[Context::TextInput, Context::Oracle],
    &[Context::TextInput, Context::Findings],
    &[Context::TextInput, Context::Scanner],
    &[Context::Palette],
    &[Context::Menu],
    &[Context::Oracle],
    &[Context::Target],
    &[Context::List, Context::Sitemap, Context::Target],
    &[
        Context::MapTree,
        Context::List,
        Context::Sitemap,
        Context::Services,
        Context::Target,
    ],
    &[
        Context::TextInput,
        Context::MapTree,
        Context::List,
        Context::Sitemap,
        Context::Services,
        Context::Target,
    ],
    &[Context::MapCard, Context::List, Context::Target],
    &[
        Context::TextInput,
        Context::List,
        Context::Sitemap,
        Context::Target,
    ],
    &[Context::List, Context::Target],
    &[Context::Editor, Context::Target],
    &[Context::List, Context::ScopeRules, Context::Target],
    &[Context::List, Context::Services, Context::Target],
    &[Context::List, Context::Credentials, Context::Target],
    &[
        Context::ServiceUrls,
        Context::List,
        Context::Services,
        Context::Target,
    ],
    &[
        Context::TextInput,
        Context::List,
        Context::Services,
        Context::Target,
    ],
    &[Context::TextInput, Context::Target],
    &[Context::Transmuter],
    &[Context::Editor, Context::Transmuter],
    &[Context::TransmuterRecipe],
    &[
        Context::List,
        Context::TransmuterSteps,
        Context::TransmuterRecipe,
    ],
    &[Context::TransmuterArgs, Context::TransmuterRecipe],
    &[Context::TransmuterCatalog, Context::TransmuterRecipe],
    &[Context::Editor, Context::TransmuterRecipe],
    &[Context::TextInput, Context::TransmuterRecipe],
    // The Replay-as view: its list and buttons, its two messages.
    &[Context::List, Context::Replay],
    &[Context::Editor, Context::Replay],
    &[Context::Scry],
    &[Context::List, Context::Scry],
    &[Context::Editor, Context::Scry],
    &[Context::List, Context::History, Context::Logger],
    &[
        Context::TextInput,
        Context::List,
        Context::History,
        Context::Logger,
    ],
    &[Context::Editor, Context::Logger],
    &[Context::Findings],
    &[Context::List, Context::FindingList, Context::Findings],
    &[
        Context::TextInput,
        Context::List,
        Context::FindingList,
        Context::Findings,
    ],
    &[Context::List, Context::FindingDetail, Context::Findings],
    &[
        Context::TextInput,
        Context::List,
        Context::FindingDetail,
        Context::Findings,
    ],
    &[Context::Editor, Context::Findings],
    &[Context::List, Context::WebSockets, Context::Proxy],
    &[Context::Editor, Context::WsMessage, Context::Proxy],
    &[
        Context::TextInput,
        Context::List,
        Context::WebSockets,
        Context::Proxy,
    ],
    &[Context::List, Context::Jobs],
    &[Context::Jobs],
    &[Context::TextInput, Context::Jobs],
    &[Context::List, Context::Extensions],
    &[Context::Extensions],
    &[Context::List, Context::SettingsSections, Context::Settings],
    &[Context::List, Context::SettingsFields, Context::Settings],
    &[
        Context::TextInput,
        Context::SettingsFields,
        Context::Settings,
    ],
    // The Signals view: a row of its list is a payload or a canary, a hit
    // or not, so the keys of all four lists work on it.
    &[
        Context::List,
        Context::CanaryList,
        Context::CanaryForms,
        Context::CanaryHits,
        Context::Canary,
        Context::Interactions,
        Context::Payloads,
        Context::Oracle,
    ],
    &[Context::Editor, Context::Canary, Context::Oracle],
    &[
        Context::TextInput,
        Context::Editor,
        Context::Canary,
        Context::Oracle,
    ],
    // Scanner tool (M6): tasks/issues lists and the issue-detail editor.
    &[Context::Scanner],
    &[Context::List, Context::Scanner],
    &[Context::Editor, Context::Scanner],
    // Insertion-reveal mode (M6): the modal `[insertion]` context (the host
    // editor is swapped out; see `AppState::chain`).
    &[Context::Insertion],
    // The Scry comparison overlay (app-level, like insertion mode).
    &[Context::ScryOverlay],
    &[Context::FindingsMenu],
    // The Apprentice window (AP2): its cards, and the prompt line (a text
    // field, enabled in AP6). Never a tool's context (C11).
    &[Context::Apprentice],
    &[
        Context::ApprenticePrompt,
        Context::TextInput,
        Context::Apprentice,
    ],
    // The Apprentice lens (AP3): the inbox (and every other view), the
    // detail's card, and the activity filter field.
    &[Context::ApprenticeInbox, Context::List, Context::Apprentice],
    &[Context::ApprenticeInbox, Context::Apprentice],
    &[
        Context::TextInput,
        Context::ApprenticeInbox,
        Context::List,
        Context::Apprentice,
    ],
    // The Apprentice's Tier-3 run panel (AT9); its typed line is a bare
    // text field over `[global]`.
    &[Context::ApprenticeRun],
    // Quick menus (Q1): modal overlays with their own letter contexts.
    &[Context::GoMenu],
    &[Context::ModeMenu],
    // The Space menu (U6): its letters, then `[global]`.
    &[Context::Leader],
    // Mark rows (Q1) over the lists that take marks (text entry swapped out).
    &[
        Context::MarkRows,
        Context::List,
        Context::History,
        Context::Proxy,
    ],
    // Resize panes (Q1): the mode owns the keys while it is on.
    &[Context::Resize],
    // Cast Settings (Q4): the pane, and a dialog's field over it.
    &[Context::CastSettings, Context::Recast],
    &[Context::TextInput, Context::CastSettings, Context::Recast],
    // The Recast group dialog (Q3) off its text fields.
    &[Context::RecastGroup, Context::Recast],
    // The lens rail with focus (U5): a list.
    &[Context::List, Context::Rail],
    // The tutorial (Q6): a card, or a Look step over the focused list.
    &[Context::Tutorial],
    &[
        Context::Tutorial,
        Context::List,
        Context::History,
        Context::Proxy,
    ],
    // A live tip or a first-visit tour on screen (Q8, `tour.md` §13):
    // `[tip]` in front of whatever has the keys.
    &[Context::Tip],
    &[
        Context::Tip,
        Context::List,
        Context::History,
        Context::Proxy,
    ],
    &[Context::Tip, Context::Editor, Context::Recast],
    &[Context::Tip, Context::Editor, Context::Ritual],
    &[
        Context::Tip,
        Context::EditorVim,
        Context::Editor,
        Context::Recast,
    ],
    &[
        Context::Tip,
        Context::EditorVim,
        Context::Editor,
        Context::Proxy,
    ],
    &[
        Context::Tip,
        Context::EditorVim,
        Context::Editor,
        Context::Ritual,
    ],
    &[Context::Tip, Context::Tutorial],
    &[
        Context::Tip,
        Context::Tutorial,
        Context::List,
        Context::History,
        Context::Proxy,
    ],
];

/// The actions whose chords still work past a closed level (vim mode, spec
/// decision F): the switch back, the ways to every HEXE verb (palette, Space
/// menu, context menu, help), leaving the pane, and the Apprentice's kill
/// switch, which nothing may take away.
const DOORS: &[&str] = &[
    "editor.mode_toggle",
    "app.palette",
    "leader.open",
    "nav.context_menu",
    "app.help",
    "focus.next",
    "focus.prev",
    "apprentice.halt",
];

/// The action whose default chords give way to the user's own bindings
/// (TAGS): it came later than many a `keymap.toml`.
const TAG_EDIT: &str = "tag.edit";

/// True for an action a closed level lets through ([`Context::is_closed`]).
pub fn is_door(action: &Action) -> bool {
    DOORS.contains(&action.id())
}

/// The levels of `chain` in lookup order: innermost first, `global` exactly
/// once and last.
pub fn levels(chain: &[Context]) -> impl Iterator<Item = Context> + '_ {
    chain
        .iter()
        .copied()
        .filter(|c| *c != Context::Global)
        .chain(std::iter::once(Context::Global))
}

/// Renders a chain outermost first, as the UI shows it:
/// `global > recast > editor`.
pub fn chain_label(chain: &[Context]) -> String {
    let mut names: Vec<&str> = levels(chain).map(Context::name).collect();
    names.reverse();
    names.join(" > ")
}

impl fmt::Display for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One binding value: a chord or a list of chords (empty list = unbind).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum ChordSpec {
    /// `"ctrl+q"`
    One(String),
    /// `["ctrl+space", "f5"]`
    Many(Vec<String>),
}

impl ChordSpec {
    pub(crate) fn strings(&self) -> &[String] {
        match self {
            ChordSpec::One(s) => std::slice::from_ref(s),
            ChordSpec::Many(v) => v,
        }
    }
}

/// The `[keymap]` options table of the removed key-sequence feature
/// (`leader`, `sequence_timeout_ms`). Still read so an old `keymap.toml`
/// loads: its values are skipped and it is kept as an empty table under
/// this name, which [`crate::config::keymap::layer`] warns about.
pub const SEQUENCE_OPTIONS_TABLE: &str = "keymap";

/// A parsed but unvalidated keymap file: context → action id → chords.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeymapFile(pub BTreeMap<String, BTreeMap<String, ChordSpec>>);

impl KeymapFile {
    /// Parses TOML text (syntax only; ids and chords are validated by
    /// [`Keymap::merge`]).
    pub fn parse(text: &str) -> Result<Self, KeymapError> {
        toml::from_str(text).map_err(|e| KeymapError::Toml(Box::new(e)))
    }
}

impl<'de> Deserialize<'de> for KeymapFile {
    /// Reads every table as a context, except [`SEQUENCE_OPTIONS_TABLE`],
    /// whose values (integers too) are skipped. One pass over the
    /// deserializer, so a shape error still carries its TOML span.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = KeymapFile;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("keymap tables")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<KeymapFile, A::Error> {
                let mut out = KeymapFile::default();
                while let Some(key) = map.next_key::<String>()? {
                    if key == SEQUENCE_OPTIONS_TABLE {
                        map.next_value::<serde::de::IgnoredAny>()?;
                        out.0.insert(key, BTreeMap::new());
                    } else {
                        let table = map.next_value()?;
                        out.0.insert(key, table);
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(Visitor)
    }
}

/// True if `s` is a key sequence of the removed feature (`"ctrl+g x"`,
/// `"leader p"`, `"g g"`): two or more space-separated keys, each a chord
/// or `leader`. Such bindings are not supported.
pub fn is_key_sequence(s: &str) -> bool {
    let mut parts = s.split_ascii_whitespace();
    let mut n = 0;
    for part in parts.by_ref() {
        if !part.eq_ignore_ascii_case("leader") && part.parse::<KeyChord>().is_err() {
            return false;
        }
        n += 1;
    }
    n >= 2
}

/// Why a keymap could not be loaded or merged.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum KeymapError {
    /// The TOML was malformed or had the wrong shape.
    #[error("invalid keymap TOML: {0}")]
    Toml(Box<toml::de::Error>),
    /// A table name is not a known context.
    #[error("unknown keymap context `[{}]`", crate::cli::safe_text(.0))]
    UnknownContext(String),
    /// An action id is not known.
    #[error("unknown action `{}` in `[{context}]`", crate::cli::safe_text(id))]
    UnknownAction {
        /// Context table.
        context: Context,
        /// Offending id.
        id: String,
    },
    // QA-82: the offending chord and id come from the user's `keymap.toml`,
    // so they are escaped (`crate::cli::safe_text`): a zero-width, bidi or
    // combining character in a chord shows as `U+200B`/`U+0301` instead of
    // vanishing (a bad `ctrl+<U+200B>q` looked like a valid `ctrl+q`) or
    // piling up on the surrounding text.
    /// A chord string failed to parse.
    #[error(
        "bad chord `{}` for `{}` in `[{context}]`: {source}",
        crate::cli::safe_text(chord),
        crate::cli::safe_text(id)
    )]
    BadChord {
        /// Context table.
        context: Context,
        /// Action id.
        id: String,
        /// Offending chord string.
        chord: String,
        /// Parser error.
        source: ChordParseError,
    },
    /// A chord string in a plugin view's table failed to parse.
    #[error(
        "bad chord `{}` for `{}` in `[{}]`: {source}",
        crate::cli::safe_text(chord),
        crate::cli::safe_text(id),
        crate::cli::safe_text(table)
    )]
    BadPluginChord {
        /// The `[plugin-…]` table.
        table: String,
        /// The id it was written for.
        id: String,
        /// Offending chord string.
        chord: String,
        /// Parser error.
        source: ChordParseError,
    },
}

/// How serious a [`KeymapIssue`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth showing, not wrong.
    Info,
    /// One of the bindings can never fire.
    Error,
}

/// A problem found by [`Keymap::check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeymapIssue {
    /// The same chord is bound to two actions in one context.
    Conflict {
        /// Context.
        context: Context,
        /// Chord.
        chord: KeyChord,
        /// Action that wins the lookup.
        winner: &'static str,
        /// Action that can never fire through this chord.
        loser: &'static str,
    },
    /// In some focus chain, an inner binding hides a different binding of
    /// the same chord in an outer context.
    Shadow {
        /// Inner context doing the shadowing.
        context: Context,
        /// Chord.
        chord: KeyChord,
        /// Action bound in `context`.
        action: &'static str,
        /// Outer context whose binding is hidden.
        outer: Context,
        /// Hidden outer action.
        outer_action: &'static str,
    },
}

impl KeymapIssue {
    /// Conflicts are errors; shadowing is informational.
    pub fn severity(&self) -> Severity {
        match self {
            KeymapIssue::Conflict { .. } => Severity::Error,
            KeymapIssue::Shadow { .. } => Severity::Info,
        }
    }
}

impl fmt::Display for KeymapIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeymapIssue::Conflict {
                context,
                chord,
                winner,
                loser,
            } => write!(
                f,
                "[{context}] `{chord}` is bound to both `{winner}` and `{loser}`; `{loser}` never fires"
            ),
            KeymapIssue::Shadow {
                context,
                chord,
                action,
                outer,
                outer_action,
            } => write!(
                f,
                "[{context}] `{chord}` → `{action}` shadows [{outer}] `{outer_action}`"
            ),
        }
    }
}

/// Bindings of one context, keyed by action id for stable ordering.
type Table = BTreeMap<&'static str, (Action, Vec<KeyChord>)>;

/// Per-context bindings with a fast chord index.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    tables: BTreeMap<Context, Table>,
    index: HashMap<Context, HashMap<KeyChord, Action>>,
    /// The default chords of [`TAG_EDIT`] the user has not set: they give way
    /// to any chord in `users`.
    yields: BTreeSet<(Context, KeyChord)>,
    /// The chords the user's files bind.
    users: BTreeSet<(Context, KeyChord)>,
    /// The `[plugin-…]` tables of the layered files, as written (TV4):
    /// kept whether or not the plugin is loaded.
    plugin_user: plugin::UserTables,
    /// The live plugin views; their bindings are in `index` under their
    /// [`Context::PluginView`].
    plugin_views: BTreeMap<plugin::CtxSlot, plugin::PluginKeys>,
    /// The `[plugincmd-…]` tables of the layered files, as written (PC3):
    /// kept whether or not the plugin is loaded.
    plugin_user_cmds: plugin_cmd::CmdTables,
    /// The command tables decided on their chords, and the commands
    /// registered now; the live ones' chords are in `index` under
    /// `[global]`.
    plugin_cmds: plugin_cmd::CmdKeys,
}

impl Keymap {
    /// An empty keymap (nothing bound).
    pub fn empty() -> Self {
        Self::default()
    }

    /// The shipped defaults from `assets/keymap.default.toml`.
    pub fn defaults() -> Result<Self, KeymapError> {
        let mut km = Self::empty();
        km.merge(&KeymapFile::parse(DEFAULT_KEYMAP_TOML)?)?;
        km.users.clear();
        for (ctx, table) in &km.tables {
            if let Some((_, chords)) = table.get(TAG_EDIT) {
                km.yields.extend(chords.iter().map(|c| (*ctx, *c)));
            }
        }
        Ok(km)
    }

    /// Layers `overrides` on top: each `(context, action)` entry replaces
    /// that action's chords in that context (an empty list unbinds it).
    ///
    /// Atomic: everything is validated first, and on error `self` is
    /// unchanged.
    ///
    /// A `[plugin-…]` table ([`plugin::is_table_name`]) belongs to a plugin
    /// view that may not be loaded: only its chords are checked here, its
    /// entries are kept under the table's name, and they take effect when
    /// the view registers ([`Keymap::register_plugin_view`]).
    pub fn merge(&mut self, overrides: &KeymapFile) -> Result<(), KeymapError> {
        let mut staged = Vec::new();
        let mut staged_plugin = Vec::new();
        let mut staged_cmds = Vec::new();
        for (ctx_name, entries) in &overrides.0 {
            if plugin_cmd::is_table_name(ctx_name) {
                for (id, spec) in entries {
                    let mut chords: Vec<KeyChord> = Vec::new();
                    for s in spec.strings() {
                        let chord = s.parse().map_err(|source| KeymapError::BadPluginChord {
                            table: ctx_name.clone(),
                            id: id.clone(),
                            chord: s.clone(),
                            source,
                        })?;
                        if !chords.contains(&chord) {
                            chords.push(chord);
                        }
                    }
                    staged_cmds.push((ctx_name.clone(), id.clone(), chords));
                }
                continue;
            }
            if plugin::is_table_name(ctx_name) {
                for (id, spec) in entries {
                    let mut chords: Vec<KeyChord> = Vec::new();
                    for s in spec.strings() {
                        let chord = s.parse().map_err(|source| KeymapError::BadPluginChord {
                            table: ctx_name.clone(),
                            id: id.clone(),
                            chord: s.clone(),
                            source,
                        })?;
                        if !chords.contains(&chord) {
                            chords.push(chord);
                        }
                    }
                    staged_plugin.push((ctx_name.clone(), id.clone(), chords));
                }
                continue;
            }
            let context = Context::from_name(ctx_name)
                .ok_or_else(|| KeymapError::UnknownContext(ctx_name.clone()))?;
            for (id, spec) in entries {
                let action = Action::from_id(id).ok_or_else(|| KeymapError::UnknownAction {
                    context,
                    id: id.clone(),
                })?;
                let mut chords: Vec<KeyChord> = Vec::new();
                for s in spec.strings() {
                    let chord = s.parse().map_err(|source| KeymapError::BadChord {
                        context,
                        id: id.clone(),
                        chord: s.clone(),
                        source,
                    })?;
                    if !chords.contains(&chord) {
                        chords.push(chord);
                    }
                }
                staged.push((context, action, chords));
            }
        }
        for (context, action, _) in &staged {
            if action.id() == TAG_EDIT {
                self.yields.retain(|(c, _)| c != context);
            }
        }
        for (_, _, chords) in &staged_cmds {
            // A plugin command's keys are `[global]` ones.
            self.users
                .extend(chords.iter().map(|c| (Context::Global, *c)));
        }
        for (context, action, chords) in staged {
            for chord in &chords {
                self.users.insert((context, *chord));
                if self.yields.remove(&(context, *chord)) {
                    let table = self.tables.entry(context).or_default();
                    if let Some((_, mine)) = table.get_mut(TAG_EDIT) {
                        mine.retain(|c| c != chord);
                    }
                }
            }
            self.tables
                .entry(context)
                .or_default()
                .insert(action.id(), (action, chords));
        }
        for (table, id, chords) in staged_plugin {
            self.plugin_user
                .entry(table)
                .or_default()
                .insert(id, chords);
        }
        for (table, id, chords) in staged_cmds {
            self.plugin_user_cmds
                .entry(table)
                .or_default()
                .insert(id, chords);
        }
        self.reindex();
        Ok(())
    }

    fn reindex(&mut self) {
        self.index.clear();
        self.reindex_tables();
        // PC3: the plugin commands' chords are `[global]` ones, decided
        // against the tables just indexed.
        self.rebuild_plugin_commands();
        // The plugin views' tables depend on `[global]` and the pane
        // contexts just indexed.
        self.rebuild_plugin_views();
    }

    fn reindex_tables(&mut self) {
        for (ctx, table) in &self.tables {
            let idx = self.index.entry(*ctx).or_default();
            // Ids iterate in sorted order; on a conflict the first id wins
            // (reported by `check`).
            for (action, chords) in table.values() {
                for chord in chords {
                    idx.entry(*chord).or_insert_with(|| action.clone());
                }
            }
        }
    }

    /// Binding for `chord` under focus `chain` (innermost first, `global`
    /// implicit). See the module docs for the text-entry rule.
    pub fn lookup(&self, chain: &[Context], chord: &KeyChord) -> Option<&Action> {
        let mut closed = false;
        // A default that gives way: found, unless the user bound its chord
        // further out.
        let mut soft = None;
        for ctx in levels(chain) {
            let bound = self.index.get(&ctx).and_then(|m| m.get(chord));
            if soft.is_some() && !self.users.contains(&(ctx, *chord)) {
                continue;
            }
            if let Some(a) = bound {
                if self.yields.contains(&(ctx, *chord)) {
                    soft = Some(a);
                    continue;
                }
                if closed && !is_door(a) {
                    return soft;
                }
                return Some(a);
            }
            closed |= ctx.is_closed();
            if ctx.is_text_entry() && chord.is_text_input() {
                return soft;
            }
        }
        soft
    }

    /// Chords that trigger `action` under `chain`, innermost declarations
    /// first, excluding chords shadowed or blocked by the text-entry rule.
    pub fn bindings_for(&self, action: &Action, chain: &[Context]) -> Vec<KeyChord> {
        let mut out = Vec::new();
        for ctx in levels(chain) {
            for chord in self.declared(ctx, action) {
                if !out.contains(chord) && self.lookup(chain, chord) == Some(action) {
                    out.push(*chord);
                }
            }
        }
        out
    }

    /// Actions with chords declared in exactly `context` (no fallback), by
    /// id; an action unbound there with `[]` is left out.
    pub fn declared_in(&self, context: Context) -> Vec<(&Action, &[KeyChord])> {
        self.tables
            .get(&context)
            .map(|t| {
                t.values()
                    .filter(|(_, chords)| !chords.is_empty())
                    .map(|(a, chords)| (a, chords.as_slice()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every entry of exactly `context`, by id, including actions unbound
    /// there with `[]` (the keymap editor lists those as "unbound here").
    pub fn entries_in(&self, context: Context) -> Vec<(&Action, &[KeyChord])> {
        self.tables
            .get(&context)
            .map(|t| {
                t.values()
                    .map(|(a, chords)| (a, chords.as_slice()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// True if `context` has an entry for `action` (bound or `[]`).
    pub fn has_entry(&self, context: Context, action: &Action) -> bool {
        self.tables
            .get(&context)
            .is_some_and(|t| t.contains_key(action.id()))
    }

    /// Contexts outside `chain` (never `global`) that declare chords for
    /// `action`, with those chords: where an action has keys when it has
    /// none here (the palette's `Ctrl+Space in Recast`).
    pub fn elsewhere(&self, action: &Action, chain: &[Context]) -> Vec<(Context, Vec<KeyChord>)> {
        let here: Vec<Context> = levels(chain).collect();
        self.contexts()
            .filter(|c| !here.contains(c))
            .filter_map(|c| {
                let chords = self.declared(c, action);
                (!chords.is_empty()).then(|| (c, chords.to_vec()))
            })
            .collect()
    }

    /// Chords declared for `action` in exactly `context` (no fallback).
    /// In a plugin view's context: the live chords of the plugin action
    /// (for that view's tab) or of hexe's own action in its table.
    pub fn declared(&self, context: Context, action: &Action) -> &[KeyChord] {
        // PC3: a plugin command's keys are the user's `[plugincmd-…]`
        // entry, live in `[global]` while the command is registered.
        if let Action::PluginCommand { plugin, command } = action {
            return if context == Context::Global {
                self.plugin_command_chords(plugin, command)
            } else {
                &[]
            };
        }
        if let Some(keys) = self.plugin_keys(context) {
            return match action {
                Action::PluginView { tab, action } if *tab == keys.tab => keys.chords(action),
                Action::PluginView { .. } => &[],
                other => keys.host_chords(other),
            };
        }
        self.tables
            .get(&context)
            .and_then(|t| t.get(action.id()))
            .map_or(&[][..], |(_, chords)| chords.as_slice())
    }

    /// Sets `action`'s chords in exactly `context` (the loader's lint
    /// restoring a default; empty unbinds it there).
    pub fn replace_entry(&mut self, context: Context, action: &Action, chords: Vec<KeyChord>) {
        self.tables
            .entry(context)
            .or_default()
            .insert(action.id(), (action.clone(), chords));
        self.reindex();
    }

    /// Action bound to `chord` in exactly `context`.
    pub fn bound(&self, context: Context, chord: &KeyChord) -> Option<&Action> {
        self.index.get(&context).and_then(|m| m.get(chord))
    }

    /// Bindings no legacy terminal can deliver: per context, each action
    /// all of whose chords there need the kitty keyboard protocol, with
    /// those chords. Without the protocol such an action has no working key
    /// in that context.
    pub fn kitty_only(&self) -> Vec<(Context, &Action, Vec<KeyChord>)> {
        let mut out = Vec::new();
        for (ctx, table) in &self.tables {
            for (action, chords) in table.values() {
                if !chords.is_empty() && chords.iter().all(KeyChord::needs_enhanced_keyboard) {
                    out.push((*ctx, action, chords.clone()));
                }
            }
        }
        out
    }

    /// Reports conflicts in every context (errors) and, for each focus
    /// chain in `chains`, every outer binding an inner one hides (info).
    /// Sorted and deduplicated.
    pub fn check(&self, chains: &[&[Context]]) -> Vec<KeymapIssue> {
        let mut issues = Vec::new();
        for (ctx, table) in &self.tables {
            let mut seen: BTreeMap<KeyChord, &'static str> = BTreeMap::new();
            for (id, (_, chords)) in table {
                for chord in chords {
                    if let Some(winner) = seen.get(chord) {
                        // Q1: the navigation menu draws the lens rows under
                        // the lens shell and the tool rows under classic; a
                        // letter shared across the two sets is never shown
                        // twice (`t` Traffic / `t` Target).
                        if !crate::shell::quick_menu::share_a_menu(*ctx, winner, id) {
                            continue;
                        }
                        issues.push(KeymapIssue::Conflict {
                            context: *ctx,
                            chord: *chord,
                            winner,
                            loser: id,
                        });
                    } else {
                        seen.insert(*chord, id);
                    }
                }
            }
        }
        for chain in chains {
            let lv: Vec<Context> = levels(chain).collect();
            for (i, inner) in lv.iter().enumerate() {
                let Some(index) = self.index.get(inner) else {
                    continue;
                };
                for (chord, action) in index {
                    // Unreachable bindings shadow nothing.
                    if self.lookup(chain, chord) != Some(action) {
                        continue;
                    }
                    for (j, outer) in lv.iter().enumerate().skip(i + 1) {
                        // Outer levels past a text-entry level never see
                        // typing keys, so nothing there is hidden.
                        let blocked = lv[i..j]
                            .iter()
                            .any(|c| c.is_text_entry() && chord.is_text_input());
                        if blocked {
                            break;
                        }
                        let closed = lv[i..j].iter().any(|c| c.is_closed());
                        if let Some(other) = self
                            .bound(*outer, chord)
                            // A closed level keeps it out by design.
                            .filter(|o| !closed || is_door(o))
                        {
                            if other.id() != action.id() {
                                issues.push(KeymapIssue::Shadow {
                                    context: *inner,
                                    chord: *chord,
                                    action: action.id(),
                                    outer: *outer,
                                    outer_action: other.id(),
                                });
                            }
                        }
                    }
                }
            }
        }
        issues.sort_by_key(|i| match i {
            KeymapIssue::Conflict {
                context,
                chord,
                winner,
                loser,
            } => (0, *context, *chord, *winner, *loser, Context::Global),
            KeymapIssue::Shadow {
                context,
                chord,
                action,
                outer,
                outer_action,
            } => (1, *context, *chord, *action, *outer_action, *outer),
        });
        issues.dedup();
        issues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(s: &str) -> KeyChord {
        match s.parse() {
            Ok(c) => c,
            Err(e) => panic!("{s:?}: {e}"),
        }
    }

    fn file(toml: &str) -> KeymapFile {
        match KeymapFile::parse(toml) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        }
    }

    fn keymap(toml: &str) -> Keymap {
        let mut km = Keymap::empty();
        if let Err(e) = km.merge(&file(toml)) {
            panic!("{e}");
        }
        km
    }

    fn defaults() -> Keymap {
        match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("default keymap failed to load: {e}"),
        }
    }

    #[test]
    fn default_keymap_loads_without_conflicts() {
        let km = defaults();
        let errors: Vec<_> = km
            .check(KNOWN_CHAINS)
            .into_iter()
            .filter(|i| i.severity() == Severity::Error)
            .map(|i| i.to_string())
            .collect();
        assert!(errors.is_empty(), "conflicts: {errors:#?}");
        // Intended shadowing: in the discovered-URL table `g` groups,
        // `n` goes to the next new URL and `s` sorts (L6; Home is still
        // top, Show in Site map is in its menu, Scan with nmap… (L9) is in
        // the palette). Recast's tab switch takes the tool switch
        // chords inside Recast (UX spec section 3); in an
        // editor Alt+C / Ctrl+Shift+Y insert an Oracle payload instead of
        // copying one (oracle.md §8; read-only editors fall through to the
        // copy). In Settings,
        // Ctrl+E copies the config.toml path (no message editor there) and
        // Enter edits the selected setting (settings.md §10.1). The No-ALT
        // remap (2026-11-10) reuses a few Ctrl+Shift letters a global also
        // took: Ctrl+Shift+T is the global send-to-Transmuter, but inside
        // Recast it reopens a tab, inside Transmuter / Scry it cycles the
        // view and in the WebSocket message viewer it toggles hex; inside
        // Transmuter Ctrl+Shift+E/H encode/hash and hide the global render
        // toggle / go-to-history; inside Scry Ctrl+Shift+W compares words
        // (hides go-to-WebSockets) and Ctrl+Shift+B compares bytes (hides the
        // global create-finding). All are harmless: the shadowed global is a
        // go-to / send-to / toggle that makes no sense in that tool, and the
        // menu or palette still reaches it.
        let infos: Vec<String> = km
            .check(KNOWN_CHAINS)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            infos,
            [
                "[recast] `alt+,` → `recast.tab_prev` shadows [global] `tab.prev`",
                "[recast] `alt+.` → `recast.tab_next` shadows [global] `tab.next`",
                "[recast] `ctrl+,` → `recast.tab_prev` shadows [global] `tab.prev`",
                "[recast] `ctrl+.` → `recast.tab_next` shadows [global] `tab.next`",
                "[recast] `ctrl+shift+t` → `recast.tab_reopen` shadows [global] `transmuter.send_to`",
                "[ritual] `alt+,` → `ritual.tab_prev` shadows [global] `tab.prev`",
                "[ritual] `alt+.` → `ritual.tab_next` shadows [global] `tab.next`",
                "[ritual] `ctrl+,` → `ritual.tab_prev` shadows [global] `tab.prev`",
                "[ritual] `ctrl+.` → `ritual.tab_next` shadows [global] `tab.next`",
                // M10: Open the Apprentice drawer (`ctrl+shift+a`) is deliberately
                // shadowed by Add insertion point inside Ritual; alt+shift+a / the
                // palette reach the drawer there.
                "[ritual] `ctrl+shift+a` → `ritual.add_point` shadows [global] `apprentice.toggle`",
                // C6: Go to Canary (`ctrl+shift+m`) is deliberately shadowed by
                // Pause inside Ritual; alt+shift+m / tab bar / chip reach Canary
                // there.
                "[ritual] `ctrl+shift+m` → `ritual.pause` shadows [global] `canary.show`",
                "[editor] `alt+c` → `oast.insert_payload` shadows [global] `oast.copy_payload`",
                "[editor] `ctrl+shift+y` → `oast.insert_payload` shadows [global] `oast.copy_payload`",
                // U8 (`map.md` §4): in the Map lens's tree chain the site
                // map's keys win over the Services tree's; the tool resolves
                // each by the selected row's kind (one key, the existing ids).
                "[sitemap] `*` → `target.expand_all` shadows [services] `target.services.expand_all`",
                "[sitemap] `a` → `target.scope.include` shadows [services] `target.scope.include_host`",
                "[sitemap] `e` → `target.scope.exclude` shadows [services] `target.scope.exclude_host`",
                "[sitemap] `h` → `target.collapse` shadows [services] `target.services.collapse`",
                "[sitemap] `l` → `target.expand` shadows [services] `target.services.expand`",
                "[sitemap] `x` → `target.filter.clear` shadows [services] `target.services.filter.clear`",
                "[sitemap] `left` → `target.collapse` shadows [services] `target.services.collapse`",
                "[sitemap] `right` → `target.expand` shadows [services] `target.services.expand`",
                "[service_urls] `space` → `target.urls.mark` shadows [services] `leader.open`",
                "[service_urls] `g` → `target.urls.group` shadows [list] `nav.top`",
                "[service_urls] `n` → `target.urls.next_new` shadows [services] `target.services.scan`",
                "[service_urls] `s` → `target.urls.sort` shadows [services] `target.services.show_in_site_map`",
                "[transmuter] `ctrl+shift+e` → `transmuter.encode_as` shadows [global] `render.toggle`",
                "[transmuter] `ctrl+shift+h` → `transmuter.hash` shadows [global] `proxy.show_history`",
                // C5: Go to Scanner (`ctrl+shift+s`) is shadowed by smart decode
                // inside Transmuter; alt+shift+s / tab bar / chip reach Scanner.
                "[transmuter] `ctrl+shift+s` → `transmuter.smart_decode` shadows [global] `scanner.show`",
                "[transmuter] `ctrl+shift+t` → `transmuter.view_cycle` shadows [global] `transmuter.send_to`",
                "[scry] `ctrl+shift+b` → `scry.bytes` shadows [global] `findings.create_from`",
                "[scry] `ctrl+shift+t` → `scry.view_cycle` shadows [global] `transmuter.send_to`",
                "[scry] `ctrl+shift+w` → `scry.words` shadows [global] `proxy.show_websockets`",
                "[websocket_message] `ctrl+shift+t` → `websockets.hex` shadows [global] `transmuter.send_to`",
                "[settings] `ctrl+e` → `settings.open_file` shadows [global] `editor.external`",
                "[settings_fields] `enter` → `settings.edit` shadows [global] `nav.confirm`",
                // Signals: one list for payloads and canaries. A key that both
                // had does the same to the selected token; `n` makes a canary
                // there (`docs/ux/signals.md` section 8).
                "[canary] `alt+left` → `canary.view_prev` shadows [oracle] `oast.view_prev`",
                "[canary] `alt+right` → `canary.view_next` shadows [oracle] `oast.view_next`",
                "[canary] `ctrl+<` → `canary.view_prev` shadows [oracle] `oast.view_prev`",
                "[canary] `ctrl+>` → `canary.view_next` shadows [oracle] `oast.view_next`",
                "[canary_list] `space` → `canary.toggle_active` shadows [interactions] `leader.open`",
                "[canary_list] `space` → `canary.toggle_active` shadows [payloads] `leader.open`",
                "[canary_list] `space` → `canary.toggle_active` shadows [canary_hits] `leader.open`",
                "[canary_list] `n` → `canary.new` shadows [payloads] `oast.copy_payload_custom`",
                "[canary_hits] `x` → `canary.filter.clear` shadows [interactions] `oast.filter.clear`",
                // The hits table reads Enter to open the selected hit, as the
                // Payloads and Settings-fields lists read it for their rows.
                "[canary_hits] `enter` → `canary.hit.open` shadows [global] `nav.confirm`",
                "[canary_hits] `enter` → `canary.hit.open` shadows [payloads] `oast.filter.payload`",
                // M6: the Scanner issue/task list reads Enter to open the detail.
                "[scanner] `enter` → `scanner.open` shadows [global] `nav.confirm`",
                // M6: insertion-reveal mode is modal — its bare keys deliberately
                // shadow the globals they replace (Enter opens the dropdown, Tab /
                // Shift+Tab move between points).
                "[insertion] `enter` → `insertion.open` shadows [global] `nav.confirm`",
                "[insertion] `tab` → `insertion.next` shadows [global] `focus.next`",
                "[insertion] `backtab` → `insertion.prev` shadows [global] `focus.prev`",
            "[apprentice_inbox] `enter` → `apprentice.open` shadows [global] `nav.confirm`",
                // Q1: the modes own their keys while they are on.
                "[mark_rows] `space` → `mark.toggle` shadows [history] `leader.open`",
                "[mark_rows] `.` → `mark.act` shadows [list] `graph.pivot_open`",
                "[mark_rows] `c` → `mark.clear` shadows [history] `history.comment`",
                "[mark_rows] `enter` → `mark.act` shadows [global] `nav.confirm`",
                "[resize] `tab` → `resize.next` shadows [global] `focus.next`",
                "[resize] `backtab` → `resize.prev` shadows [global] `focus.prev`",
                // Q4: the Cast Settings pane runs its row and steps back.
                "[cast_settings] `enter` → `cast_settings.activate` shadows [global] `nav.confirm`",
                "[cast_settings] `esc` → `cast_settings.back` shadows [global] `nav.cancel`",
                // Q6: on a Look step `[tutorial]` is innermost; Enter goes on.
                "[tutorial] `enter` → `tutorial.next` shadows [global] `nav.confirm`",
                // Scry: the overlay has one pane, so Tab / Shift+Tab switch
                // request ⇄ response instead of focus.
                "[scry_overlay] `tab` → `scry_overlay.part` shadows [global] `focus.next`",
                "[scry_overlay] `backtab` → `scry_overlay.part` shadows [global] `focus.prev`",
            ]
        );
    }

    /// Windows delivers AltGr characters as ctrl+alt+char, and
    /// `KeyChord::text` types those in the editor when unbound. A default
    /// binding on such a chord would steal that character (e.g. `{` or `@`
    /// on a German layout) in every text field (QA C3).
    #[test]
    fn default_keymap_binds_no_altgr_text_chords() {
        let km = defaults();
        for (ctx, chords) in &km.index {
            for chord in chords.keys() {
                assert!(
                    !(chord.mods.ctrl && chord.mods.alt && chord.text().is_some()),
                    "[{}] binds `{chord}`, which AltGr types as text",
                    ctx.name()
                );
            }
        }
    }

    #[test]
    fn default_keymap_has_spec_bindings_and_alternates() {
        use crate::action::RitualCmd;
        let km = defaults();
        let cases: &[(Context, &str, Action)] = &[
            (Context::Global, "ctrl+q", Action::Quit),
            (Context::Global, "ctrl+shift+p", Action::CommandPalette),
            (Context::Global, "?", Action::Help),
            (Context::Global, "ctrl+r", Action::SendToRecast),
            (Context::Global, "ctrl+shift+r", Action::SwitchToRecast),
            (Context::Global, "alt+shift+r", Action::SwitchToRecast),
            (Context::Global, "ctrl+i", Action::SendToRitual),
            (Context::Global, "alt+i", Action::SendToRitual),
            (
                Context::Global,
                "alt+y",
                Action::Replay(crate::action::ReplayCmd::As),
            ),
            (Context::Global, "ctrl+e", Action::OpenExternalEditor),
            (Context::Recast, "ctrl+space", Action::CastRequest),
            (Context::Recast, "f5", Action::CastRequest),
            (Context::Recast, "ctrl+shift+.", Action::RecastHistoryNext),
            (Context::Recast, "ctrl+shift+,", Action::RecastHistoryPrev),
            (Context::Recast, "alt+shift+.", Action::RecastHistoryNext),
            (Context::Recast, "alt+<", Action::RecastHistoryPrev),
            (Context::Recast, "alt+right", Action::RecastHistoryNext),
            (Context::Recast, "alt+left", Action::RecastHistoryPrev),
            (Context::Global, "alt+m", Action::ContextMenu),
            (Context::Global, "shift+f10", Action::ContextMenu),
            (Context::Recast, "ctrl+.", Action::RecastTabNext),
            (Context::Recast, "ctrl+,", Action::RecastTabPrev),
            (Context::Recast, "alt+.", Action::RecastTabNext),
            (Context::Recast, "alt+,", Action::RecastTabPrev),
            // Global (intercept spec section 7): Ctrl+T acts anywhere,
            // Ctrl+D acts in Proxy and says where to go elsewhere.
            (Context::Global, "ctrl+t", Action::ToggleIntercept),
            (Context::Global, "ctrl+d", Action::Drop),
            // User decision 2026-12-21: Ctrl+F is Find everywhere, and
            // Forward is the cast chord, in Proxy.
            (
                Context::Global,
                "ctrl+f",
                Action::Find(crate::action::FindCmd::Open),
            ),
            (Context::Proxy, "ctrl+space", Action::Forward),
            (Context::Recast, "ctrl+space", Action::CastRequest),
            (Context::List, "/", Action::Search),
            (Context::Proxy, "ctrl+q", Action::Quit),
            (
                Context::Global,
                "alt+c",
                Action::Oast(crate::action::OastCmd::CopyPayload),
            ),
            (
                Context::Editor,
                "alt+c",
                Action::Oast(crate::action::OastCmd::InsertPayload),
            ),
            (
                Context::Global,
                "alt+shift+c",
                Action::Oast(crate::action::OastCmd::Show),
            ),
            (Context::Oracle, "f5", Action::OastPollNow),
            (Context::Ritual, "f4", Action::Ritual(RitualCmd::Start)),
            (
                Context::Ritual,
                "ctrl+enter",
                Action::Ritual(RitualCmd::Start),
            ),
            (
                Context::Ritual,
                "alt+a",
                Action::Ritual(RitualCmd::AddPoint),
            ),
            (Context::Ritual, "alt+k", Action::Ritual(RitualCmd::Cancel)),
            (Context::Results, "s", Action::Ritual(RitualCmd::SortNext)),
        ];
        for (ctx, c, want) in cases {
            assert_eq!(km.lookup(&[*ctx], &chord(c)), Some(want), "[{ctx}] {c}");
        }
        // The intercept keys reach every tool, typing panes included
        // (QA-21), and so does Find (user decision 2026-12-21): no context
        // shadows Ctrl+F, and it no longer forwards anywhere.
        for chain in KNOWN_CHAINS {
            // Vim mode has the editor's keys to itself (`editor-vim.md` §4 F).
            if chain.contains(&Context::Palette) || chain.contains(&Context::EditorVim) {
                continue;
            }
            for (c, want) in [
                ("ctrl+t", Action::ToggleIntercept),
                ("ctrl+f", Action::Find(crate::action::FindCmd::Open)),
                ("ctrl+d", Action::Drop),
            ] {
                assert_eq!(km.lookup(chain, &chord(c)), Some(&want), "{chain:?} {c}");
            }
            // Forward is the cast chord wherever Proxy has the keys (the
            // held queue, its message, Traffic, sockets); Recast keeps it
            // for Cast; no other tool forwards on it.
            let space = km.lookup(chain, &chord("ctrl+space"));
            if chain.contains(&Context::Proxy) {
                assert_eq!(space, Some(&Action::Forward), "{chain:?}");
            } else if chain.contains(&Context::Recast) {
                assert_eq!(space, Some(&Action::CastRequest), "{chain:?}");
            } else {
                assert_ne!(space, Some(&Action::Forward), "{chain:?}");
            }
        }
        // Bare `q` must not quit anywhere, except as the Space menu's
        // visible `q quit` row (U6, mock 7), which opens the quit confirm.
        for ctx in Context::ALL.into_iter().filter(|c| *c != Context::Leader) {
            assert_ne!(km.lookup(&[ctx], &chord("q")), Some(&Action::Quit), "{ctx}");
        }
    }

    /// Every action remapped by the No-ALT change (user decision 2026-11-10)
    /// resolves from both its kitty-only `Ctrl+Shift+…` primary and the
    /// `Alt+` chord kept as its fallback, in the right context.
    #[test]
    fn no_alt_remap_resolves_from_primary_and_fallback() {
        let km = defaults();
        // (context name, action id, primary chord, alt fallback chord)
        let cases: &[(&str, &str, &str, &str)] = &[
            // [global] go-to / cross-tool actions.
            (
                "global",
                "proxy.show_intercept",
                "ctrl+shift+i",
                "alt+shift+i",
            ),
            (
                "global",
                "proxy.show_history",
                "ctrl+shift+h",
                "alt+shift+h",
            ),
            (
                "global",
                "proxy.show_websockets",
                "ctrl+shift+w",
                "alt+shift+w",
            ),
            (
                "global",
                "transmuter.send_to",
                "ctrl+shift+t",
                "alt+shift+d",
            ),
            ("global", "oast.copy_payload", "ctrl+shift+y", "alt+c"),
            ("global", "oast.show", "ctrl+shift+o", "alt+shift+c"),
            ("global", "findings.create_from", "ctrl+shift+b", "alt+f"),
            // Q1: findings.show gave ctrl+shift+g to the navigation menu.
            ("global", "shell.go_menu", "ctrl+g", "ctrl+shift+g"),
            ("global", "jobs.show", "ctrl+shift+j", "alt+shift+j"),
            ("global", "render.toggle", "ctrl+shift+e", "alt+r"),
            // [proxy] / [recast].
            (
                "proxy",
                "editor.fix_content_length",
                "ctrl+shift+k",
                "alt+k",
            ),
            (
                "recast",
                "editor.fix_content_length",
                "ctrl+shift+k",
                "alt+k",
            ),
            ("recast", "recast.tab_reopen", "ctrl+shift+t", "alt+shift+t"),
            // [ritual].
            ("ritual", "ritual.pause", "ctrl+shift+m", "alt+p"),
            ("ritual", "ritual.cancel", "ctrl+shift+k", "alt+k"),
            ("ritual", "ritual.add_point", "ctrl+shift+a", "alt+a"),
            ("ritual", "ritual.clear_points", "ctrl+shift+x", "alt+x"),
            ("ritual", "ritual.auto_points", "ctrl+shift+u", "alt+u"),
            ("ritual", "ritual.view_next", "ctrl+shift+.", "alt+right"),
            ("ritual", "ritual.view_prev", "ctrl+shift+,", "alt+left"),
            // [editor].
            (
                "editor",
                "editor.expand_selection",
                "ctrl+shift+up",
                "alt+up",
            ),
            (
                "editor",
                "editor.shrink_selection",
                "ctrl+shift+down",
                "alt+down",
            ),
            ("editor", "editor.toggle_wrap", "ctrl+shift+n", "alt+z"),
            // Not line numbers: `ctrl+shift+l` went to Redraw the screen
            // (2026-11-30); `alt+l` is its only key, tested below.
            ("editor", "oast.insert_payload", "ctrl+shift+y", "alt+c"),
            // [websocket_message], [transmuter], [scry], [oracle], [findings], [jobs].
            (
                "websocket_message",
                "websockets.hex",
                "ctrl+shift+t",
                "alt+t",
            ),
            (
                "transmuter",
                "transmuter.decode_as",
                "ctrl+shift+k",
                "alt+d",
            ),
            (
                "transmuter",
                "transmuter.encode_as",
                "ctrl+shift+e",
                "alt+e",
            ),
            ("transmuter", "transmuter.hash", "ctrl+shift+h", "alt+h"),
            (
                "transmuter",
                "transmuter.smart_decode",
                "ctrl+shift+s",
                "alt+s",
            ),
            (
                "transmuter",
                "transmuter.view_cycle",
                "ctrl+shift+t",
                "alt+t",
            ),
            ("scry", "scry.words", "ctrl+shift+w", "alt+w"),
            ("scry", "scry.bytes", "ctrl+shift+b", "alt+b"),
            ("scry", "scry.view_cycle", "ctrl+shift+t", "alt+t"),
            ("scry", "scry.next_diff", "ctrl+shift+.", "alt+right"),
            ("scry", "scry.prev_diff", "ctrl+shift+,", "alt+left"),
            ("oracle", "oast.view_next", "ctrl+shift+.", "alt+right"),
            ("oracle", "oast.view_prev", "ctrl+shift+,", "alt+left"),
            (
                "findings",
                "findings.view_next",
                "ctrl+shift+.",
                "alt+right",
            ),
            ("findings", "findings.view_prev", "ctrl+shift+,", "alt+left"),
            ("jobs", "jobs.toggle_wrap", "ctrl+shift+n", "alt+z"),
        ];
        for (ctx_name, id, primary, fallback) in cases {
            let ctx = Context::from_name(ctx_name).unwrap_or_else(|| panic!("ctx {ctx_name}"));
            let want = Action::from_id(id).unwrap_or_else(|| panic!("id {id}"));
            assert_eq!(
                km.lookup(&[ctx], &chord(primary)),
                Some(&want),
                "[{ctx_name}] primary {primary} → {id}"
            );
            assert_eq!(
                km.lookup(&[ctx], &chord(fallback)),
                Some(&want),
                "[{ctx_name}] fallback {fallback} → {id}"
            );
            // The primary is declared first, so it leads help / palette /
            // status labels (bindings_for keeps declaration order).
            let chords = km.bindings_for(&want, &[ctx]);
            assert_eq!(
                chords.first(),
                Some(&chord(primary)),
                "[{ctx_name}] {id}: primary must be listed first"
            );
        }
    }

    /// No context may bind `Ctrl+Shift+P` to anything but the command
    /// palette: the No-ALT remap must never steal the palette chord.
    #[test]
    fn no_context_steals_ctrl_shift_p_from_palette() {
        let km = defaults();
        let cs_p = chord("ctrl+shift+p");
        for ctx in Context::ALL {
            if let Some(a) = km.bound(ctx, &cs_p) {
                assert_eq!(
                    a.id(),
                    "app.palette",
                    "[{ctx}] binds ctrl+shift+p to {} (not the palette)",
                    a.id()
                );
            }
            // And it resolves to the palette from every focus chain.
            assert_eq!(
                km.lookup(&[ctx], &cs_p).map(Action::id),
                Some("app.palette"),
                "{ctx}"
            );
        }
    }

    #[test]
    fn context_falls_back_to_global() {
        let km = keymap(
            r#"
            [global]
            "app.quit" = "ctrl+q"
            "nav.cancel" = "esc"
            [recast]
            "recast.cast" = "ctrl+space"
            "#,
        );
        assert_eq!(
            km.lookup(&[Context::Recast], &chord("ctrl+space")),
            Some(&Action::CastRequest)
        );
        assert_eq!(
            km.lookup(&[Context::Recast], &chord("ctrl+q")),
            Some(&Action::Quit)
        );
        assert_eq!(km.lookup(&[Context::Global], &chord("ctrl+space")), None);
        assert_eq!(km.lookup(&[Context::Proxy], &chord("ctrl+space")), None);
    }

    #[test]
    fn text_entry_contexts_do_not_inherit_typing_keys() {
        let km = keymap(
            r#"
            [global]
            "app.help" = "?"
            "nav.confirm" = "enter"
            "nav.cancel" = "esc"
            "app.quit" = "ctrl+q"
            "#,
        );
        assert_eq!(
            km.lookup(&[Context::List], &chord("?")),
            Some(&Action::Help)
        );
        assert_eq!(km.lookup(&[Context::Editor], &chord("?")), None);
        assert_eq!(km.lookup(&[Context::Editor], &chord("enter")), None);
        assert_eq!(
            km.lookup(&[Context::Editor], &chord("esc")),
            Some(&Action::Cancel)
        );
        assert_eq!(
            km.lookup(&[Context::Palette], &chord("ctrl+q")),
            Some(&Action::Quit)
        );
    }

    #[test]
    fn merge_overrides_replace_and_unbind() {
        let mut km = defaults();
        let overrides = file(
            r#"
            [global]
            "app.quit" = ["ctrl+x", "f10"]
            [recast]
            "recast.cast" = []
            "#,
        );
        assert_eq!(km.merge(&overrides), Ok(()));
        assert_eq!(km.lookup(&[Context::Global], &chord("ctrl+q")), None);
        assert_eq!(
            km.lookup(&[Context::Global], &chord("f10")),
            Some(&Action::Quit)
        );
        assert_eq!(
            km.bindings_for(&Action::Quit, &[Context::Global]),
            vec![chord("ctrl+x"), chord("f10")]
        );
        assert_eq!(km.lookup(&[Context::Recast], &chord("ctrl+space")), None);
        assert!(km
            .bindings_for(&Action::CastRequest, &[Context::Recast])
            .is_empty());
    }

    #[test]
    fn merge_errors_are_typed_and_atomic() {
        let mut km = defaults();
        let err = km.merge(&file(
            r#"
            [global]
            "app.quit" = "ctrl+x"
            "no.such.action" = "ctrl+y"
            "#,
        ));
        assert_eq!(
            err,
            Err(KeymapError::UnknownAction {
                context: Context::Global,
                id: "no.such.action".into()
            })
        );
        // Atomic: the valid entry in the same file was not applied.
        assert_eq!(
            km.lookup(&[Context::Global], &chord("ctrl+q")),
            Some(&Action::Quit)
        );

        assert_eq!(
            km.merge(&file("[nowhere]\n\"app.quit\" = \"q\"")),
            Err(KeymapError::UnknownContext("nowhere".into()))
        );
        assert!(matches!(
            km.merge(&file("[global]\n\"app.quit\" = \"ctrl+bogus\"")),
            Err(KeymapError::BadChord {
                source: ChordParseError::UnknownKey(_),
                ..
            })
        ));
        assert!(matches!(
            KeymapFile::parse("[global]\n\"app.quit\" = 5"),
            Err(KeymapError::Toml(_))
        ));
        assert!(matches!(
            KeymapFile::parse("not toml ["),
            Err(KeymapError::Toml(_))
        ));
    }

    #[test]
    fn conflicts_and_shadowing_are_reported() {
        let km = keymap(
            r#"
            [global]
            "app.quit" = "ctrl+q"
            "app.help" = "f1"
            [proxy]
            "proxy.forward" = "ctrl+f"
            "proxy.drop" = ["ctrl+f", "ctrl+d"]
            "proxy.intercept_toggle" = "ctrl+q"
            "app.help" = "f1"
            "#,
        );
        let issues = km.check(&[&[Context::Proxy]]);
        assert_eq!(
            issues,
            vec![
                KeymapIssue::Conflict {
                    context: Context::Proxy,
                    chord: chord("ctrl+f"),
                    winner: "proxy.drop",
                    loser: "proxy.forward",
                },
                KeymapIssue::Shadow {
                    context: Context::Proxy,
                    chord: chord("ctrl+q"),
                    action: "proxy.intercept_toggle",
                    outer: Context::Global,
                    outer_action: "app.quit",
                },
            ]
        );
        assert_eq!(issues[0].severity(), Severity::Error);
        assert_eq!(issues[1].severity(), Severity::Info);
        // Lookup is deterministic: the winner fires.
        assert_eq!(
            km.lookup(&[Context::Proxy], &chord("ctrl+f")),
            Some(&Action::Drop)
        );
    }

    #[test]
    fn conflicting_chord_spellings_are_detected() {
        // `ctrl+shift+.` and `ctrl+>` are the same canonical chord.
        let km = keymap(
            r#"
            [recast]
            "recast.history_next" = "ctrl+shift+."
            "recast.tab_next" = "ctrl+>"
            "#,
        );
        assert!(matches!(
            km.check(&[&[Context::Recast]]).as_slice(),
            [KeymapIssue::Conflict { .. }]
        ));
    }

    #[test]
    fn bindings_for_includes_unshadowed_global_chords() {
        let km = keymap(
            r#"
            [global]
            "tab.next" = ["ctrl+.", "ctrl+pagedown"]
            [recast]
            "recast.tab_next" = "ctrl+."
            "#,
        );
        assert_eq!(
            km.bindings_for(&Action::TabNext, &[Context::Global]),
            vec![chord("ctrl+."), chord("ctrl+pagedown")]
        );
        assert_eq!(
            km.bindings_for(&Action::TabNext, &[Context::Recast]),
            vec![chord("ctrl+pagedown")]
        );
        assert_eq!(
            km.bindings_for(&Action::RecastTabNext, &[Context::Recast]),
            vec![chord("ctrl+.")]
        );
    }

    #[test]
    fn chains_resolve_innermost_first_with_text_entry_stop() {
        use Context::*;
        let km = defaults();
        let key = |chain: &[Context], c: &str| km.lookup(chain, &chord(c)).cloned();
        assert_eq!(
            key(&[Editor, Recast], "ctrl+space"),
            Some(Action::CastRequest)
        );
        assert_eq!(key(&[Editor, Recast], "?"), None);
        assert_eq!(key(&[List, Proxy], "ctrl+t"), Some(Action::ToggleIntercept));
        assert_eq!(
            key(&[Editor, Proxy], "ctrl+t"),
            Some(Action::ToggleIntercept)
        );
        assert_eq!(key(&[List, Proxy], "j"), Some(Action::ScrollDown));
        assert_eq!(key(&[TextInput, List, Proxy], "j"), None);
        assert_eq!(key(&[TextInput, List, Proxy], "?"), None);
        assert_eq!(key(&[TextInput, List, Proxy], "esc"), Some(Action::Cancel));
        assert_eq!(key(&[Palette], "ctrl+q"), Some(Action::Quit));
        assert_eq!(key(&[Palette], "enter"), Some(Action::Confirm));
        // `global` in the chain is ignored until its implicit last slot.
        assert_eq!(
            key(&[Global, Recast], "ctrl+."),
            Some(Action::RecastTabNext)
        );
        assert_eq!(key(&[], "ctrl+."), Some(Action::TabNext));
    }

    #[test]
    fn text_entry_stop_applies_at_any_depth() {
        use Context::*;
        // A typing key bound in an outer, non-global context must not leak
        // through an inner text-entry level either.
        let km = keymap(
            r#"
            [proxy]
            "proxy.forward" = "f"
            [text_input]
            "nav.confirm" = "enter"
            "#,
        );
        assert_eq!(
            km.lookup(&[List, Proxy], &chord("f")),
            Some(&Action::Forward)
        );
        assert_eq!(km.lookup(&[TextInput, List, Proxy], &chord("f")), None);
        assert_eq!(
            km.lookup(&[TextInput, List, Proxy], &chord("enter")),
            Some(&Action::Confirm)
        );
        assert!(Context::TextInput.is_text_entry());
        assert!(Context::Editor.is_text_entry());
        assert!(Context::Palette.is_text_entry());
        assert!(!Context::List.is_text_entry());
    }

    #[test]
    fn bindings_for_follows_the_chain() {
        use Context::*;
        let km = defaults();
        let shown = |a: &Action, chain: &[Context]| -> Vec<String> {
            km.bindings_for(a, chain)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(
            shown(&Action::CastRequest, &[Editor, Recast]),
            ["ctrl+space", "f5"]
        );
        assert!(shown(&Action::CastRequest, &[Editor, Proxy]).is_empty());
        // `?` is text inside the editor, so only f1 opens help there.
        assert_eq!(shown(&Action::Help, &[Editor, Recast]), ["f1"]);
        assert_eq!(shown(&Action::Help, &[]), ["?", "f1"]);
        // Inside Recast, ctrl+. is the Recast tab switch.
        assert_eq!(shown(&Action::TabNext, &[Recast]), ["ctrl+pagedown"]);
    }

    #[test]
    fn shadowing_is_reported_against_every_outer_level() {
        use Context::*;
        let km = keymap(
            r#"
            [global]
            "app.quit" = "ctrl+x"
            [proxy]
            "proxy.drop" = "ctrl+x"
            [list]
            "proxy.forward" = "ctrl+x"
            "#,
        );
        // In [List, Proxy] only the effective (List) binding hides anything;
        // the Proxy one is reported via the [Proxy] chain.
        assert_eq!(km.check(&[&[List, Proxy]]).len(), 2);
        let issues = km.check(&[&[List, Proxy], &[Proxy]]);
        let shadow = |context, action, outer, outer_action| KeymapIssue::Shadow {
            context,
            chord: chord("ctrl+x"),
            action,
            outer,
            outer_action,
        };
        assert_eq!(
            issues,
            vec![
                shadow(Proxy, "proxy.drop", Global, "app.quit"),
                shadow(List, "proxy.forward", Global, "app.quit"),
                shadow(List, "proxy.forward", Proxy, "proxy.drop"),
            ]
        );
        assert!(issues.iter().all(|i| i.severity() == Severity::Info));
    }

    #[test]
    fn typing_keys_in_text_entry_shadow_nothing() {
        use Context::*;
        let km = keymap(
            r#"
            [global]
            "app.help" = "?"
            [editor]
            "nav.search" = "?"
            "#,
        );
        // The editor's own `?` is reachable but the global one never would
        // be from inside the editor, so nothing is hidden.
        assert!(km.check(&[&[Editor]]).is_empty());
    }

    #[test]
    fn every_context_name_round_trips() {
        for c in Context::ALL {
            assert_eq!(Context::from_name(c.name()), Some(c));
        }
    }

    /// The A3 debug-only context cycler is gone in every build (A4).
    #[test]
    fn debug_cycler_is_gone() {
        let km = defaults();
        assert_eq!(Action::from_id("debug.cycle_context"), None);
        // F2 now renames a Recast tab (UX recast.md §6) and edits a
        // scope rule (target.md); nothing it resolves to anywhere is a
        // debug action.
        for chain in KNOWN_CHAINS {
            if let Some(a) = km.lookup(chain, &chord("f2")) {
                assert!(!a.id().starts_with("debug."), "{chain:?}: {a:?}");
                // Ritual's tabs use the same key (ritual.md §8).
                let want = if chain.contains(&Context::Ritual) {
                    Action::Ritual(crate::action::RitualCmd::TabRename)
                } else if chain.contains(&Context::ScopeRules) {
                    Action::Target(crate::action::TargetCmd::RuleEdit)
                } else if chain.contains(&Context::Credentials) {
                    Action::Target(crate::action::TargetCmd::CredEdit)
                } else if chain.contains(&Context::CanaryList) {
                    Action::Canary(crate::action::CanaryCmd::Rename)
                } else {
                    Action::RecastRenameTab
                };
                assert_eq!(*a, want, "{chain:?}");
            }
        }
        assert_eq!(
            km.lookup(&[], &chord("f2")),
            None,
            "F2 is not bound outside Recast and Ritual"
        );
        assert!(matches!(
            km.clone()
                .merge(&file("[global]\n\"debug.cycle_context\" = \"f2\"")),
            Err(KeymapError::UnknownAction { .. })
        ));
    }

    /// Vim mode's level is closed (`editor-vim.md` §6): the doors open, in
    /// all three hosts, and no other chord gets past it, plain or not.
    #[test]
    fn vim_mode_is_a_closed_level() {
        let km = defaults();
        for host in [Context::Recast, Context::Proxy, Context::Ritual] {
            let vim = [Context::EditorVim, Context::Editor, host];
            assert!(KNOWN_CHAINS.contains(&&vim[..]), "{host:?}");
            for (c, want) in [
                ("f7", "editor.mode_toggle"),
                ("esc", "editor.vim_normal"),
                ("ctrl+shift+p", "app.palette"),
                ("alt+;", "leader.open"),
                ("alt+m", "nav.context_menu"),
                ("f1", "app.help"),
                ("tab", "focus.next"),
                ("backtab", "focus.prev"),
                ("shift+f9", "apprentice.halt"),
            ] {
                assert_eq!(
                    km.lookup(&vim, &chord(c)).map(Action::id),
                    Some(want),
                    "{c}"
                );
            }
            for (_, (_, chords)) in km.tables.values().flat_map(|t| t.iter()) {
                for c in chords {
                    if let Some(a) = km.lookup(&vim, c) {
                        assert!(is_door(a) || *a == Action::VimNormal, "{c}: {a:?}");
                    }
                }
            }
            // The switch answers from HEXE mode too, where `Esc` is Cancel.
            let hexe = [Context::Editor, host];
            assert_eq!(
                km.lookup(&hexe, &chord("f7")),
                Some(&Action::EditorModeToggle)
            );
            assert_eq!(km.lookup(&hexe, &chord("esc")), Some(&Action::Cancel));
        }
        // `?` is vim's search key, not help.
        let vim = [Context::EditorVim, Context::Editor, Context::Recast];
        assert_eq!(km.lookup(&vim, &chord("?")), None);
        assert_eq!(km.bound(Context::Global, &chord("f7")), None);
        // No default chord for the rest (the user's call).
        for a in [
            Action::VimInsert,
            Action::DeleteToEol,
            Action::OpenLine { above: false },
            Action::OpenLine { above: true },
            Action::JoinLine,
        ] {
            for chain in KNOWN_CHAINS {
                assert_eq!(km.bindings_for(&a, chain), vec![], "{a:?}");
            }
        }
    }

    #[test]
    fn debug_ids_never_reach_the_palette_list() {
        assert!(Action::all().iter().all(|a| !a.id().starts_with("debug.")));
    }

    mod chain_props {
        use super::*;
        use proptest::prelude::*;

        fn arb_chord() -> impl Strategy<Value = KeyChord> {
            // Bias towards chords the defaults actually bind, plus noise.
            let bound: Vec<KeyChord> = {
                let km = defaults();
                let mut v: Vec<KeyChord> = km
                    .tables
                    .values()
                    .flat_map(|t| t.values().flat_map(|(_, c)| c.iter().copied()))
                    .collect();
                v.extend(["a", "q", "space", "backspace", "insert", "tab"].map(chord));
                v
            };
            prop_oneof![
                3 => proptest::sample::select(bound),
                1 => (any::<[bool; 4]>(), (0x20u8..0x7f)).prop_map(|([c, a, s, u], b)| {
                    KeyChord::new(
                        Mods { ctrl: c, alt: a, shift: s, super_: u },
                        chord::Key::Char(char::from(b)),
                    )
                }),
            ]
        }

        proptest! {
            /// Reference model of chain lookup, checked against the real
            /// one for arbitrary chains (any depth, `global` anywhere):
            /// walk non-global levels then `global`; the first level binding
            /// the chord wins; a typing key stops after the first
            /// text-entry level.
            #[test]
            fn lookup_matches_reference_model(
                chain in proptest::collection::vec(
                    proptest::sample::select(Context::ALL.to_vec()),
                    0..5,
                ),
                c in arb_chord(),
            ) {
                let km = defaults();
                let mut expected = None;
                let mut levels: Vec<Context> =
                    chain.iter().copied().filter(|x| *x != Context::Global).collect();
                levels.push(Context::Global);
                let mut closed = false;
                for ctx in levels {
                    if let Some(a) = km.bound(ctx, &c) {
                        expected = Some(a).filter(|a| !closed || is_door(a));
                        break;
                    }
                    closed |= ctx == Context::EditorVim;
                    if ctx.is_text_entry() && c.is_text_input() {
                        break;
                    }
                }
                prop_assert_eq!(km.lookup(&chain, &c), expected, "{:?} {}", chain, c);

                // And the headline property: past a text-entry level, a
                // typing key never resolves to an outer-only binding.
                if let Some(k) = chain.iter().position(|x| x.is_text_entry()) {
                    if c.is_text_input() {
                        let got = km.lookup(&chain, &c);
                        let inner_ok = chain[..=k].iter().any(|x| km.bound(*x, &c) == got);
                        prop_assert!(got.is_none() || inner_ok, "{:?} {} -> {:?}", chain, c, got);
                    }
                }
            }

            /// `bindings_for` agrees with `lookup` on every chain.
            #[test]
            fn bindings_for_agrees_with_lookup(
                chain in proptest::collection::vec(
                    proptest::sample::select(Context::ALL.to_vec()),
                    0..4,
                ),
            ) {
                let km = defaults();
                for a in Action::all() {
                    for c in km.bindings_for(&a, &chain) {
                        prop_assert_eq!(km.lookup(&chain, &c), Some(&a), "{:?} {}", chain, c);
                    }
                }
            }
        }
    }

    fn legacy_collapse(c: &KeyChord) -> Option<KeyChord> {
        c.legacy_collapse()
    }

    /// Actions whose accidental trigger sends traffic or cannot be undone.
    fn consequential(id: &str) -> bool {
        matches!(
            id,
            "proxy.forward"
                | "proxy.drop"
                | "proxy.forward_all"
                | "proxy.forward_item"
                | "proxy.drop_item"
                | "proxy.forward_all_upto"
                | "proxy.forward_kind"
                | "proxy.forward_kind_upto"
                | "proxy.drop_kind"
                | "proxy.drop_kind_upto"
                | "proxy.discard_edit"
                | "proxy.discard_item"
                | "proxy.restart"
                | "recast.cast"
                | "ritual.start" // Delete line is one undo step (Ctrl+K, user decision 2026-12;
                                 // the legacy twin is accepted, `keybindings.md` §3.11).
        ) || (id.contains("delete") && id != "editor.delete_line")
            || id.contains("remove")
            || (id.contains("clear") && !id.contains("filter.clear"))
    }

    /// Regression (V2/V3 QA, docs/ux/findings.md section 8 decision 1):
    /// `ctrl+shift+f` (Create finding) arrived as `ctrl+f` and forwarded
    /// the held message in Proxy > Intercept. No default chord may, as a
    /// legacy terminal delivers it, run a consequential action that is
    /// not its own, in any known focus chain.
    #[test]
    fn no_default_chord_collapses_into_a_consequential_action() {
        let km = defaults();
        let mut bad = Vec::new();
        for ctx in Context::ALL {
            for (action, chords) in km.declared_in(ctx) {
                for c in chords {
                    if !c.needs_enhanced_keyboard() {
                        continue;
                    }
                    let Some(legacy) = legacy_collapse(c) else {
                        continue;
                    };
                    for chain in KNOWN_CHAINS {
                        if let Some(hit) = km.lookup(chain, &legacy) {
                            if hit.id() != action.id() && consequential(hit.id()) {
                                bad.push(format!(
                                    "[{}] {c} ({}) arrives as {legacy} -> {} in {}",
                                    ctx.name(),
                                    action.id(),
                                    hit.id(),
                                    chain_label(chain)
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// The guard above would catch a chord that collapses into Forward
    /// (`ctrl+space` in Proxy since 2026-12-21); `ctrl+shift+f`, the old
    /// offender, now only reaches Find.
    #[test]
    fn the_guard_catches_a_collapse_into_forward() {
        let km = defaults();
        let csf = chord("ctrl+shift+f");
        let legacy = legacy_collapse(&csf).unwrap_or(csf);
        assert_eq!(legacy, chord("ctrl+f"));
        assert_eq!(
            km.lookup(&[Context::Editor, Context::Proxy], &legacy)
                .map(Action::id),
            Some("find.open")
        );
        assert_eq!(
            km.lookup(&[Context::Editor, Context::Proxy], &chord("ctrl+space"))
                .map(Action::id),
            Some("proxy.forward")
        );
        assert!(consequential("proxy.forward"));
        assert_eq!(legacy_collapse(&chord("ctrl+enter")), Some(chord("enter")));
        assert_eq!(legacy_collapse(&chord("ctrl+i")), Some(chord("tab")));
    }

    /// Create finding's every default chord, sent with or without kitty,
    /// never reaches Forward / Drop (or any consequential action) in any
    /// chain (Proxy > Intercept included); `ctrl+shift+f` is not a default
    /// anywhere; `alt+f` creates a finding in the Intercept view.
    ///
    /// The No-ALT remap (2026-11-10) gives Create finding a kitty-only
    /// `ctrl+shift+b` primary (alt+f fallback). A `ctrl+shift+letter`
    /// collapses to `ctrl+letter` on a legacy terminal, which is never the
    /// Create-finding action itself, so the check is that the chord as sent
    /// fires Create finding and its legacy twin fires nothing consequential.
    #[test]
    fn create_finding_never_forwards() {
        use crate::tools::findings::actions::FindingsCmd;
        let km = defaults();
        let create = Action::Findings(FindingsCmd::CreateFrom);
        let csf = chord("ctrl+shift+f");
        for ctx in Context::ALL {
            assert_ne!(
                km.bound(ctx, &csf).map(Action::id),
                Some(create.id()),
                "{}",
                ctx.name()
            );
        }
        for chain in KNOWN_CHAINS {
            for c in km.bindings_for(&create, chain) {
                // The chord itself fires Create finding.
                assert_eq!(
                    km.lookup(chain, &c).map(Action::id),
                    Some(create.id()),
                    "{c} in {}",
                    chain_label(chain)
                );
                // Its legacy twin must not run a consequential action that is
                // not Create finding (the V2/V3 Forward/Drop regression).
                if let Some(legacy) = legacy_collapse(&c) {
                    if let Some(hit) = km.lookup(chain, &legacy) {
                        assert!(
                            hit.id() == create.id() || !consequential(hit.id()),
                            "{c} arrives as {legacy} -> {} in {}",
                            hit.id(),
                            chain_label(chain)
                        );
                    }
                }
            }
        }
        for chain in [
            &[Context::Editor, Context::Proxy][..],
            &[Context::List, Context::Proxy][..],
            &[Context::Proxy][..],
        ] {
            assert_eq!(
                km.lookup(chain, &chord("alt+f")).map(Action::id),
                Some("findings.create_from")
            );
        }
    }

    #[test]
    fn kitty_only_lists_actions_without_a_legacy_key() {
        let km = keymap(
            r#"
            [global]
            "app.help" = "ctrl+shift+h"
            "app.palette" = ["ctrl+shift+p", "ctrl+p"]
            "app.quit" = ["ctrl+.", "super+q"]
            "#,
        );
        let found: Vec<(Context, &str, Vec<String>)> = km
            .kitty_only()
            .into_iter()
            .map(|(ctx, a, c)| (ctx, a.id(), c.iter().map(ToString::to_string).collect()))
            .collect();
        assert_eq!(
            found,
            [
                (Context::Global, "app.help", vec!["ctrl+shift+h".to_owned()]),
                (
                    Context::Global,
                    "app.quit",
                    vec!["ctrl+.".to_owned(), "super+q".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn key_sequences_of_the_removed_feature_are_recognised() {
        for s in [
            "ctrl+g x",
            "leader p",
            "g g",
            " leader  shift+x ",
            "ctrl+g ctrl+.",
        ] {
            assert!(is_key_sequence(s), "{s:?}");
        }
        // Chords (spaces around `+` are allowed) and typos are not.
        for s in ["ctrl+g", "ctrl + q", "page down", "leader", "", "x"] {
            assert!(!is_key_sequence(s), "{s:?}");
        }
        // The old options table parses (integers too) as an empty table.
        let f = file("[keymap]\nleader = \"ctrl+g\"\nsequence_timeout_ms = 5000\n");
        assert_eq!(f.0.get(SEQUENCE_OPTIONS_TABLE), Some(&BTreeMap::new()));
    }

    /// Every default action keeps a key a legacy terminal can send, except
    /// the ones a user decision exempts by name ([`KITTY_ONLY_BY_DECISION`]:
    /// only `app.redraw`, 2026-11-30, reachable from the palette there).
    /// The list cannot rot: an entry that is no longer kitty-only fails too.
    #[test]
    fn defaults_have_no_kitty_only_actions() {
        let km = defaults();
        let found: Vec<(Context, &str)> = km
            .kitty_only()
            .into_iter()
            .map(|(ctx, a, _)| (ctx, a.id()))
            .collect();
        let unexpected: Vec<_> = found
            .iter()
            .filter(|f| !KITTY_ONLY_BY_DECISION.contains(f))
            .collect();
        assert!(
            unexpected.is_empty(),
            "defaults without a legacy-safe key: {unexpected:?}"
        );
        let stale: Vec<_> = KITTY_ONLY_BY_DECISION
            .iter()
            .filter(|e| !found.contains(e))
            .collect();
        assert!(stale.is_empty(), "exempt but not kitty-only: {stale:?}");
        assert_eq!(
            KITTY_ONLY_BY_DECISION,
            &[(Context::Global, "app.redraw")],
            "a new exemption needs a user decision"
        );
    }

    /// The exemption is by name: any other kitty-only default still fails
    /// the check above, and so does the exempt action under another context.
    #[test]
    fn the_kitty_only_exemption_covers_nothing_else() {
        let km = keymap(
            r#"
            [global]
            "app.redraw" = "ctrl+shift+l"
            "app.help" = "ctrl+shift+h"
            [editor]
            "app.redraw" = "ctrl+shift+k"
            "#,
        );
        let unexpected: Vec<(Context, &str)> = km
            .kitty_only()
            .into_iter()
            .map(|(ctx, a, _)| (ctx, a.id()))
            .filter(|f| !KITTY_ONLY_BY_DECISION.contains(f))
            .collect();
        assert_eq!(
            unexpected,
            [
                (Context::Global, "app.help"),
                (Context::Editor, "app.redraw")
            ]
        );
    }

    /// User decision 2026-11-30: `ctrl+shift+l` redraws the screen from
    /// every context (a dialog reads the bare `[global]` keys), and line
    /// numbers keep `alt+l` only.
    #[test]
    fn ctrl_shift_l_redraws_everywhere_and_alt_l_toggles_line_numbers() {
        let km = defaults();
        let csl = chord("ctrl+shift+l");
        let chains: &[&[Context]] = &[
            &[],
            &[Context::Global],
            &[Context::List, Context::History, Context::Proxy],
            &[Context::Editor, Context::Proxy],
            &[Context::Editor, Context::Recast],
            &[Context::Editor, Context::Ritual],
            &[Context::TextInput, Context::Recast],
            &[Context::Palette],
            &[Context::Menu],
        ];
        for chain in chains {
            assert_eq!(km.lookup(chain, &csl), Some(&Action::Redraw), "{chain:?}");
        }
        // No context binds the chord itself, so nothing shadows the global.
        for ctx in Context::ALL.into_iter().filter(|c| *c != Context::Global) {
            assert_eq!(km.bound(ctx, &csl), None, "{}", ctx.name());
        }
        for chain in KNOWN_CHAINS {
            // Vim mode is a closed level (`editor-vim.md` §6).
            let want = (!chain.contains(&Context::EditorVim)).then_some(&Action::Redraw);
            assert_eq!(km.lookup(chain, &csl), want, "{chain:?}");
        }
        assert_eq!(
            km.bindings_for(&Action::Redraw, &[]),
            vec![csl],
            "one chord, no alternate"
        );
        let numbers = Action::from_id("editor.toggle_line_numbers").unwrap_or(Action::Help);
        assert_eq!(numbers.id(), "editor.toggle_line_numbers");
        for chain in [
            &[Context::Editor, Context::Proxy][..],
            &[Context::Editor, Context::Recast],
        ] {
            assert_eq!(
                km.lookup(chain, &chord("alt+l")),
                Some(&numbers),
                "{chain:?}"
            );
            assert_eq!(km.bindings_for(&numbers, chain), vec![chord("alt+l")]);
        }
        // As a legacy terminal delivers it (`ctrl+l`): Edit target in Recast
        // and Ritual, nothing elsewhere, and never a consequential action.
        let legacy = legacy_collapse(&csl).unwrap_or(csl);
        assert_eq!(legacy, chord("ctrl+l"));
        assert_eq!(
            km.lookup(&[Context::Recast], &legacy).map(Action::id),
            Some("recast.edit_target")
        );
        assert_eq!(
            km.lookup(&[Context::Ritual], &legacy).map(Action::id),
            Some("ritual.edit_target")
        );
        assert_eq!(km.lookup(&[Context::List, Context::Proxy], &legacy), None);
        assert_eq!(km.lookup(&[], &legacy), None);
    }

    /// A `keymap.toml` from before the change that binds `ctrl+shift+l` to
    /// line numbers in `[editor]` keeps working: the user's entry replaces
    /// the default for that action and the inner context wins, so editors
    /// toggle line numbers and everything else redraws. No migration.
    #[test]
    fn a_hash_tags_in_lists_and_gives_way_to_the_users_own() {
        let km = |user: &str| {
            let mut km = defaults();
            km.merge(&file(user)).expect("merges");
            km
        };
        let hit = |km: &Keymap, chain: &[Context]| km.lookup(chain, &chord("#")).map(Action::id);
        let row = [Context::List, Context::History, Context::Proxy];
        assert_eq!(hit(&defaults(), &row), Some("tag.edit"));
        let editor = [Context::Editor, Context::Recast];
        assert_eq!(hit(&defaults(), &editor), None, "text in an editor");
        // Bound by the user: in the same table (no conflict, so the loader
        // does not drop it), further out, for the whole app.
        let same = km("[list]\n\"nav.top\" = \"#\"");
        assert_eq!(hit(&same, &row), Some("nav.top"));
        let issues = same.check(KNOWN_CHAINS);
        assert!(issues.iter().all(|i| i.severity() != Severity::Error));
        let outer = km("[history]\n\"history.comment\" = \"#\"");
        assert_eq!(hit(&outer, &row), Some("history.comment"));
        assert_eq!(hit(&outer, &[Context::List]), Some("tag.edit"));
        let tag = Action::Tag(crate::tags::TagCmd::Edit);
        assert_eq!(outer.bindings_for(&tag, &row), []);
        let all = km("[global]\n\"app.quit\" = \"#\"");
        assert_eq!(hit(&all, &row), Some("app.quit"));
        let own = km("[list]\n\"tag.edit\" = \"f3\"");
        assert_eq!(hit(&own, &row), None);
        assert_eq!(own.bindings_for(&tag, &row), [chord("f3")]);
    }

    /// Tags did not take Alt+T from anything.
    #[test]
    fn alt_t_does_what_it_did() {
        let km = defaults();
        for (chain, want) in [
            (
                &[Context::List, Context::WebSockets, Context::Proxy][..],
                "websockets.hex",
            ),
            (
                &[Context::Editor, Context::Recast],
                "recast.template_change",
            ),
            (&[Context::Transmuter], "transmuter.view_cycle"),
            (&[Context::Scry], "scry.view_cycle"),
            (&[Context::Browser], "glass.intercept"),
        ] {
            assert_eq!(
                km.lookup(chain, &chord("alt+t")).map(Action::id),
                Some(want)
            );
        }
    }

    #[test]
    fn a_user_binding_of_ctrl_shift_l_to_line_numbers_still_wins() {
        let mut km = defaults();
        let overrides = file(
            r#"
            [editor]
            "editor.toggle_line_numbers" = ["ctrl+shift+l", "alt+l"]
            "#,
        );
        assert_eq!(km.merge(&overrides), Ok(()));
        let csl = chord("ctrl+shift+l");
        let numbers = Action::from_id("editor.toggle_line_numbers").unwrap_or(Action::Help);
        for chain in [
            &[Context::Editor, Context::Proxy][..],
            &[Context::Editor, Context::Recast],
        ] {
            assert_eq!(km.lookup(chain, &csl), Some(&numbers), "{chain:?}");
            assert_eq!(
                km.lookup(chain, &chord("alt+l")),
                Some(&numbers),
                "{chain:?}"
            );
        }
        assert_eq!(km.lookup(&[], &csl), Some(&Action::Redraw));
        assert_eq!(
            km.lookup(&[Context::List, Context::History, Context::Proxy], &csl),
            Some(&Action::Redraw)
        );
        // The shadow is reported as information, never as a conflict.
        assert!(
            !km.check(KNOWN_CHAINS)
                .iter()
                .any(|i| i.severity() == Severity::Error),
            "{:?}",
            km.check(KNOWN_CHAINS)
        );
    }
}
