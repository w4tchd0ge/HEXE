//! Plugin API (I1): the small, versioned boundary a plugin registers against.
//!
//! HEXE's extension model is **a native Rust trait base plus a sandboxed
//! [Rhai](https://rhai.rs) scripting bridge** (CLAUDE.md "Plugins (I1)"). Both
//! produce plugins that are indistinguishable to the engine: a Rhai script
//! registers through the exact same boundary as native Rust (see
//! [`rhai_bridge`]).
//!
//! The boundary holds to the whole-crate architecture rules:
//!
//! - **Engine ⟂ TUI (rule 1).** A plugin acts on the core model (raw bytes,
//!   parsed fields with byte spans, [`findings`](crate::findings)) and only
//!   *declares* UI surfaces ([`MenuItem`], [`PluginEffect`]); it never draws
//!   and never touches the terminal. I2 renders the declared surfaces.
//! - **Raw bytes are authoritative (rule 2).** A plugin reads
//!   [`HttpMessage`](crate::http::HttpMessage) and returns byte-range
//!   [`Annotation`]s / [`Highlight`](Annotation::span)s; it never mutates the
//!   authoritative bytes.
//! - **Registry-with-handles (rule 8).** Every registration returns a
//!   [`Registration`] handle that deregisters on drop; unloading a plugin
//!   drops all of its handles ([`PluginHost::unload`]).
//!
//! ## Versioning
//!
//! The boundary carries an [`ApiVersion`] ([`API_VERSION`]) that is **not** the
//! crate semver: it is bumped only when the boundary types change. A plugin
//! declaring an incompatible major version is refused at load with a clear
//! reason ([`PluginError::IncompatibleApi`]).
//!
//! ## Safety
//!
//! - A hook that panics is caught at the boundary ([`crate::contain`]); it
//!   never trips HEXE's terminal-restore panic hook (rule 6) and never brings
//!   down the engine. The offending plugin is disabled and the panic surfaced
//!   as a [`PluginFault`]; every other plugin keeps running.
//! - Rhai scripts run under an operation **and** time budget; a runaway script
//!   is stopped, not allowed to hang the engine.
//! - A plugin never receives a raw [`net`](crate::net) client or
//!   [`oast`](crate::oast) handle, so it cannot bypass scope, rate limits or
//!   the request budget.

use std::fmt;

mod access;
pub mod capability;
pub mod command;
mod detectors;
pub mod fetch;
pub mod grants;
pub mod graph;
pub mod graph_driver;
mod host;
pub mod install;
mod intern;
pub mod manifest;
pub mod oracle;
pub mod package;
mod registry;
pub mod rhai_bridge;
mod rhai_graph;
pub mod scanner;
pub mod settings;
pub mod store;
mod surface;
pub mod tool;
pub mod view;

pub mod demo;
pub mod faulty;
mod rhai_commands;
mod rhai_fields;
mod rhai_ops;
mod rhai_oracle;
mod rhai_tools;
mod rhai_views;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_ops;
#[cfg(test)]
mod tests_pc2;
#[cfg(test)]
mod tests_pc3;
#[cfg(test)]
mod tests_tv5;

pub use access::{AccessKind, AccessRefusal, DeclaredField, PluginAccess};
pub use capability::Capability;
pub use command::{
    clean_text, is_budget_fault, valid_command_id, CommandDecl, CommandError, CommandProvider,
    RefusedCommand, RegisteredCommand, MAX_COMMANDS_PER_PLUGIN, MAX_PLUGIN_COMMANDS,
};
pub use graph::{
    ChangeKind, GraphComponent, GraphCx, GraphInterest, GraphOps, GraphPivotProvider,
    GraphRelation, GraphSystem, PivotItem, PluginChange,
};
pub use graph_driver::{GraphDriver, GraphOrigin, Submission};
pub use host::{LoadedPlugin, PendingRegister, PluginHost, PluginState, PluginView, Registered};
pub use oracle::{OracleCx, OracleProvider, OracleProviderInfo, OracleProviderMeta};
pub use registry::op_namespace;
pub use registry::{
    discover_all_points_with_builtins, DetectedPoints, GraphStats, GraphSystemEntry, GraphWake,
    PluginFault, PluginPivots, PluginRegistry, PointSource, RefusedOperation, RefusedView,
    RegisteredOperation, RegisteredView, Registrar, Registration, Surface, ViewCallError,
    ViewNotifier, MAX_OP_NAME, MAX_PLUGIN_OPERATIONS, PLUGIN_UNLOADED,
};
pub use scanner::{
    register_builtin_detectors, BuiltinInsertionDetector, DetectedPoint, GraphqlDetector,
    InsertionDetector, InsertionDetectorMeta, JwtDetector, MultipartMetaDetector,
    NestedEncodingDetector, XmlDetector, BUILTIN_DETECTOR_PLUGIN, MAX_DETECTED_POINTS,
    MAX_NESTED_DEPTH,
};
pub use settings::{
    plugin_key, RefusedSettings, RegisteredSettings, SettingsHandle, SettingsProblem,
    SettingsSection,
};
pub use store::{PluginStore, StoreError, StoreInfo, StoreProblem, StoreScope};
pub use tool::{
    valid_tool_id, RefusedTool, RegisteredTool, ToolArgs, ToolCallError, ToolDecl, ToolError,
    ToolInput, ToolInputData, ToolOutput, ToolProvider, MAX_OUTPUT_LINES, MAX_OUTPUT_LINE_BYTES,
    MAX_PLUGIN_TOOLS, MAX_TOOLS_PER_PLUGIN, MAX_TOOL_HINT, MAX_TOOL_ID, MAX_TOOL_TITLE,
};
pub use view::{
    ViewEffect, ViewEvent, ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec,
    VIEW_API_VERSION,
};

pub use surface::{
    Annotation, ContextMenuContributor, FindingSide, HttpHandler, HttpOutcome, MenuContext,
    MenuItem, MenuSurface, NoteLevel, ObservedExchange, PassiveCheck, PassiveHit, PassiveInput,
    PluginEffect, PluginFinding, Selection, SurfaceMeta, PLUGIN_FINDING_CONFIDENCE,
};

/// The current plugin-boundary version.
///
/// Bumped **only** when the boundary types change, independently of the crate
/// version. 1.1 (EG6) added the entity-graph surfaces ([`graph`]); the TV5
/// plugin lifecycle and Rhai views kept 1.0 (defaulted additions), so the
/// merged boundary is one value, 1.1. 1.2 (TX-T10) added transmutation
/// operations ([`Registrar::operation`], [`Surface::Operation`]): additive,
/// so a 1.0 or 1.1 plugin still loads. 1.3 (SC2) added the passive check's
/// graded [`PassiveCheck::observe`] hook (a defaulted method over `inspect`)
/// with [`PassiveInput`] and [`PassiveHit`]: additive, so an older plugin's
/// `inspect` is filed as firm hits and it still loads. 1.4 (PC2) added
/// settings ([`Registrar::settings`], [`Plugin::on_settings_changed`],
/// [`Surface::Settings`]) and storage ([`Registrar::store`]), with the Rhai
/// functions `settings()`, `setting(key)`, `store_get` / `store_set` and
/// `on_settings_changed(keys)`: additive again (a defaulted trait method, new
/// registrar calls), so a 1.0 to 1.3 plugin loads and behaves as before.
/// 1.5 (PC3) added global commands ([`Registrar::command`],
/// [`CommandProvider`], [`CommandDecl`], [`Surface::Command`]) with the
/// Rhai functions `commands()` and `run_command(id, cx)`: additive (a new
/// registrar call and a new surface), so a 1.0 to 1.4 plugin loads and
/// behaves as before. 1.6 (PC6) added directory plugins with a
/// `plugin.toml` ([`manifest`], [`package`]), [`Capability`] with the
/// defaulted [`Plugin::capabilities`], the user's grants pinned to a hash
/// of the plugin's files ([`grants`]) and the gate a gated use passes
/// ([`PluginRegistry::gate`]): additive (a defaulted trait method, new
/// types), so a 1.0 to 1.5 plugin loads and behaves as before. A bare
/// `.rhai` script is API 1.2 forever (design D9) and holds no capability.
/// 1.7 (PC7) added Oracle providers ([`Registrar::oracle_provider`],
/// [`OracleProvider`], [`Surface::Oracle`]), the host-performed fetch
/// ([`fetch`]) and the Rhai functions `oracle_providers()`,
/// `oracle_register`, `oracle_payload`, `oracle_poll` and `oracle_parse`:
/// additive (a new registrar call, a new surface), so a 1.0 to 1.6 plugin
/// loads and behaves as before.
/// 1.8 (PC10) added plugin tools ([`Registrar::tool`], [`ToolProvider`],
/// [`ToolDecl`], [`Surface::Tool`]) with the Rhai functions `tools()` and
/// `tool_run(id, input, args)`: additive (a new registrar call, a new
/// surface), so a 1.0 to 1.7 plugin loads and behaves as before. Tool dispatch
/// requires an explicit scope policy, and the Rhai functions use an isolated
/// empty-scope pure-data call with no hidden settings, stores, state or views.
/// 1.9 (ST6) added the view kit's `Rows` pane ([`view::PaneKind::Rows`],
/// [`view::PaneModel::Rows`], [`view::RowsPane`], [`view::RowDecl`]: rows
/// with the plugin's key, an entity ref and row actions) and the row events
/// [`ViewEvent::RowSelect`], [`ViewEvent::RowActivate`] and
/// [`ViewEvent::RowInvoke`], sent only about a `Rows` pane, with the Rhai
/// pane kind `"rows"` and event kinds `row_select`, `row_activate` and
/// `row_invoke`: additive (new variants of `#[non_exhaustive]` enums, new
/// types), so a 1.0 to 1.8 plugin loads and behaves as before.
/// Bump the major on a breaking change (a trait method removed or made
/// required, a boundary type reshaped); bump the minor on a purely additive
/// change.
pub const API_VERSION: ApiVersion = ApiVersion { major: 1, minor: 9 };

/// A plugin-boundary version: `major.minor`, independent of the crate semver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ApiVersion {
    /// Breaking boundary changes bump this.
    pub major: u32,
    /// Additive boundary changes bump this.
    pub minor: u32,
}

impl ApiVersion {
    /// Creates a version.
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }

    /// True if a plugin built against `self` can load into `host`.
    ///
    /// Same major, and the plugin's minor is not newer than the host's (the
    /// host may add surfaces the plugin does not know about, but a plugin must
    /// not require a surface the host does not provide).
    pub const fn compatible_with(self, host: ApiVersion) -> bool {
        self.major == host.major && self.minor <= host.minor
    }
}

impl fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// Where a plugin's code comes from (shown by the Extensions tab, I2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginSource {
    /// Native Rust, compiled into hexe.
    Native,
    /// A [Rhai](https://rhai.rs) script loaded from disk.
    Rhai,
}

impl PluginSource {
    /// Short lower-case label for the Extensions tab.
    pub const fn label(self) -> &'static str {
        match self {
            PluginSource::Native => "native",
            PluginSource::Rhai => "Rhai",
        }
    }
}

impl fmt::Display for PluginSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Static description of a loaded plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMeta {
    /// Stable, namespaced id (`vendor.name`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// The plugin's own version string (free-form).
    pub version: String,
    /// The boundary version the plugin was built against.
    pub api_version: ApiVersion,
    /// One-line description for the Extensions tab (I2).
    pub description: String,
}

/// Which tool/pane a hook is running on behalf of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Source {
    /// The intercepting proxy / proxy history.
    Proxy,
    /// The Recast tool.
    Recast,
    /// The Ritual tool.
    Ritual,
    /// A context not otherwise named.
    Other,
}

/// What a plugin may do during a native [`Plugin::register`] call, and the
/// read-only context a hook runs with.
///
/// Intentionally minimal: a plugin acts on the model passed to its hook and
/// may log. It gets no `net`/`oast`/filesystem handle (rule-respecting
/// isolation — the engine owns all sending).
#[derive(Debug, Clone)]
pub struct PluginContext {
    /// Which tool invoked the hook.
    pub source: Source,
}

impl PluginContext {
    /// A context for `source`.
    pub fn new(source: Source) -> Self {
        Self { source }
    }

    /// Records a diagnostic line (goes to the log file, never the terminal).
    pub fn log(&self, plugin_id: &str, message: &str) {
        tracing::debug!(plugin = plugin_id, ?self.source, "{message}");
    }
}

/// The lifecycle contract: construct → [`meta`](Plugin::meta) →
/// [`register`](Plugin::register) → (handles dropped on unload).
///
/// Object-safe so a boxed native plugin and the Rhai bridge are the same type.
pub trait Plugin: Send + Sync {
    /// Static description; cheap, no I/O.
    fn meta(&self) -> PluginMeta;

    /// Where the plugin's code comes from (native Rust by default; the Rhai
    /// bridge overrides it). Shown by the Extensions tab (I2).
    fn source(&self) -> PluginSource {
        PluginSource::Native
    }

    /// One-time setup: register handlers on the surfaces this plugin wants.
    /// Each `registrar` call returns a handle the host keeps; dropping the
    /// handles (on unload) removes every handler.
    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError>;

    /// Called before `register` on a **reload** (never on a first load or
    /// an enable): forget what was kept between calls, so the plugin
    /// starts from scratch. The default keeps everything; the Rhai bridge
    /// empties the script's store. Runs contained, with no lock held.
    fn forget_state(&self) {}

    /// Called after the user changed some of the plugin's settings
    /// ([`Registrar::settings`]): `keys` are the fields whose value is
    /// another now. The values are read through the
    /// [`SettingsHandle`]. Runs contained on the plugin's worker thread,
    /// never on the UI thread; the default does nothing (API 1.4).
    fn on_settings_changed(&self, _keys: &[String]) {}

    /// The capabilities the plugin asks for (PC6, API 1.6). A native
    /// plugin declares them here and goes through the same grant as a
    /// manifest; a directory plugin's code may declare only what its
    /// `plugin.toml` requests (more is refused, `not declared in
    /// plugin.toml`). The default asks for nothing: everything a plugin
    /// could do before 1.6 needs no grant.
    fn capabilities(&self) -> Vec<Capability> {
        Vec::new()
    }
}

/// Why a plugin could not be loaded or a surface could not be registered.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// The plugin's boundary major version is incompatible with the host.
    #[error("plugin '{id}' needs plugin API v{needs}, host provides v{host}")]
    IncompatibleApi {
        /// The plugin (or surface) id.
        id: String,
        /// The version the plugin requires.
        needs: ApiVersion,
        /// The version the host provides.
        host: ApiVersion,
    },
    /// A plugin with this id is already loaded.
    #[error("a plugin with id '{0}' is already loaded")]
    Duplicate(String),
    /// A Rhai script failed to compile or declared nothing to register.
    #[error("rhai plugin '{id}': {reason}")]
    Script {
        /// The plugin id.
        id: String,
        /// The compile/validation reason.
        reason: String,
    },
    /// A surface registration was rejected.
    #[error("plugin registration rejected: {0}")]
    Registration(String),
    /// The plugin's `register` is still running: only an unload is taken.
    #[error("plugin '{0}' is busy: it is still registering")]
    Busy(String),
}
