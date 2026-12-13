//! Plugin commands (PC3, `docs/arch/plugin-contributions.md` §6.5,
//! `docs/ux/plugin-views.md` §12): the engine side.
//!
//! A command runs on **its plugin's worker thread**, the one that serves
//! the plugin's views and settings ([`super::plugin_views`]): never the UI
//! thread. What reaches the UI:
//!
//! - [`EngineNotice::PluginCommands`]: the commands registered (with each
//!   plugin's fault or loading state) and the ones refused, after a load,
//!   enable, disable, unload or fault. Delivered; sent only when the set
//!   changed.
//! - [`EngineNotice::PluginCommandDone`]: how one run ended: its effects
//!   (carried out by the app like a view's), the panic or budget text, or
//!   [`CommandOutcome::Dropped`] for an answer nobody may act on any more
//!   (the plugin was disabled, unloaded or reloaded meanwhile).
//!
//! [`EngineNotice::PluginCommands`]: super::EngineNotice::PluginCommands
//! [`EngineNotice::PluginCommandDone`]: super::EngineNotice::PluginCommandDone

use hexe_core::plugin::{MenuContext, PluginRegistry, ViewEffect};

use super::notice::RequestId;
use super::plugins::PluginRow;
use super::EngineHandle;

/// One registered command, as the UI learns of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRow {
    /// The plugin's id.
    pub plugin: String,
    /// The command's id within the plugin.
    pub id: String,
    /// Its title, cleaned in core.
    pub title: String,
    /// Its hint, cleaned in core (may be empty).
    pub hint: String,
    /// The key the plugin suggests (raw text, never bound by hexe).
    pub key: Option<String>,
    /// Which registration this is (another number after a reload).
    pub generation: u64,
    /// Why the plugin is faulted; its commands are not run while it is.
    pub fault: Option<String>,
    /// The plugin is still registering.
    pub loading: bool,
}

/// A command refused at registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedCommandRow {
    /// The plugin's id.
    pub plugin: String,
    /// The id it offered, cleaned.
    pub id: String,
    /// Why, in the words the Extensions tab shows.
    pub reason: String,
}

/// The plugin commands that exist now ([`EngineNotice::PluginCommands`]).
///
/// [`EngineNotice::PluginCommands`]: super::EngineNotice::PluginCommands
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandsUpdate {
    /// Every command of an enabled or faulted plugin, in registration
    /// order.
    pub commands: Vec<CommandRow>,
    /// The commands that were refused.
    pub refused: Vec<RefusedCommandRow>,
}

/// How a command run ended ([`EngineNotice::PluginCommandDone`]).
///
/// [`EngineNotice::PluginCommandDone`]: super::EngineNotice::PluginCommandDone
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// It answered; these are its effects, clamped in core (maybe none).
    Done(Vec<ViewEffect>),
    /// It panicked, raised a script error or ran over its budget: the
    /// plugin is faulted. The text says why.
    Failed(String),
    /// The answer is nobody's any more (the plugin was disabled, unloaded
    /// or reloaded): nothing is carried out and nothing is said.
    Dropped,
    /// Not run: the plugin workers' queue was full. Said as a second run
    /// is (`◇ <plugin>: busy · still running`), never silent.
    Busy,
}

/// The commands of `registry` as the UI is told of them; `rows` are the
/// plugin host's rows, for the fault text and the loading state (empty
/// when the host was busy).
pub(super) fn commands_update(registry: &PluginRegistry, rows: &[PluginRow]) -> CommandsUpdate {
    let row = |plugin: &str| rows.iter().find(|r| r.id == plugin);
    let commands = registry
        .commands()
        .into_iter()
        .map(|c| {
            let fault = c.faulted.then(|| {
                row(&c.plugin_id)
                    .and_then(|r| r.fault.clone())
                    .unwrap_or_else(|| "the plugin stopped".to_owned())
            });
            CommandRow {
                loading: row(&c.plugin_id).is_some_and(|r| r.state == "LOADING"),
                plugin: c.plugin_id,
                id: c.decl.id,
                title: c.decl.title,
                hint: c.decl.hint,
                key: c.decl.key,
                generation: c.generation,
                fault,
            }
        })
        .collect();
    let refused = registry
        .command_refusals()
        .into_iter()
        .map(|r| RefusedCommandRow {
            plugin: r.plugin_id,
            id: r.id,
            reason: r.reason.to_string(),
        })
        .collect();
    CommandsUpdate { commands, refused }
}

/// Request-id access to plugin commands ([`EngineHandle::plugin_commands`]).
#[derive(Debug, Clone, Copy)]
pub struct CommandsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> CommandsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    /// Runs command `command` of `plugin` (the registration numbered
    /// `generation`) with `cx`, the selection of the tab on screen.
    /// Returns at once; the plugin is called on its own worker, never
    /// here, and how it ended arrives as
    /// [`EngineNotice::PluginCommandDone`] with the returned id.
    ///
    /// [`EngineNotice::PluginCommandDone`]: super::EngineNotice::PluginCommandDone
    pub fn run(&self, plugin: &str, command: &str, generation: u64, cx: MenuContext) -> RequestId {
        let request = self.handle.next_request();
        self.handle
            .inner
            .plugin_views
            .run_command(plugin, command, cx, generation, request);
        request
    }
}
