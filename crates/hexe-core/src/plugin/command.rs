//! Global plugin commands (PC3, `docs/arch/plugin-contributions.md` §6.5):
//! things a user can run from anywhere (`Scan hosts`, `Clean cache`), not
//! tied to one tab.
//!
//! The plugin side is a [`CommandProvider`] registered with
//! [`Registrar::command`]: it declares its commands once
//! ([`CommandDecl`]) and answers a run with a [`ViewResponse`] whose
//! effects hexe carries out like a view's (the user asked, so effects are
//! allowed; the model is dropped, a command has no view). The host side is
//! on [`PluginRegistry`]: the commands registered
//! ([`PluginRegistry::commands`]), the ones refused and why
//! ([`PluginRegistry::command_refusals`]) and the call itself
//! ([`PluginRegistry::run_command`]), contained like every hook.
//!
//! Everything a plugin declares is untrusted. A title and a hint are
//! cleaned here ([`clean_text`]: hidden characters and box-drawing become
//! `·`, whitespace collapses, a leading run of mark glyphs is stripped)
//! and cut, never refused; an id that is not `[a-z0-9_]{1,32}`, a repeated
//! id and the commands past the caps ([`MAX_COMMANDS_PER_PLUGIN`],
//! [`MAX_PLUGIN_COMMANDS`]) are refused with a recorded reason, not a
//! fault: the plugin's other commands and surfaces stand. A suggested key
//! is kept as text and never bound by hexe: the front end shows it.

use std::sync::Arc;

use crate::contain::contained;

use super::registry::{PluginRegistry, Registrar, Registration, Surface, ViewCallError};
use super::surface::MenuContext;
use super::view::{valid_plugin_id, valid_view_id, ActionId, ViewEvent, ViewResponse};
use super::PluginError;

/// Most commands one plugin may register.
pub const MAX_COMMANDS_PER_PLUGIN: usize = 16;
/// Most plugin commands registered at once, over all plugins.
pub const MAX_PLUGIN_COMMANDS: usize = 128;
/// Longest command id, in bytes.
pub const MAX_COMMAND_ID: usize = 32;
/// Longest command title, in characters (more is cut at registration).
pub const MAX_COMMAND_TITLE: usize = 32;
/// Longest command hint, in characters (more is cut at registration).
pub const MAX_COMMAND_HINT: usize = 80;
/// Longest suggested key, in bytes (more is cut).
pub const MAX_COMMAND_KEY: usize = 32;
/// Most refused commands remembered per plugin (the Extensions tab shows
/// three and counts the rest).
const MAX_REFUSALS: usize = 64;

/// Glyphs a row of hexe's starts with: a leading run of them is stripped
/// from a plugin's text, so a title cannot start like a hexe row or a
/// second marker.
const MARKS: &[char] = &[
    '◇', '◆', '▸', '◂', '•', '✓', '✗', '!', '↻', '~', '…', '▶', '·',
];

/// A command a plugin declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDecl {
    /// The command's id within the plugin: `[a-z0-9_]{1,32}`.
    pub id: String,
    /// What the palette and the menus call it (cleaned, at most
    /// [`MAX_COMMAND_TITLE`] characters after registration).
    pub title: String,
    /// One line on what it does (cleaned, at most [`MAX_COMMAND_HINT`]
    /// characters after registration); may be empty.
    pub hint: String,
    /// A key the plugin suggests (`"f5"`, `"ctrl+k"`). Shown, **never
    /// bound** by hexe: only the user binds a command, in `keymap.toml`.
    pub key: Option<String>,
}

impl CommandDecl {
    /// A command `id` called `title`, with no hint and no key.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            hint: String::new(),
            key: None,
        }
    }

    /// The same command with a hint.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// The same command suggesting `key`.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// Why a command was refused at registration. The text is what the
/// Extensions tab shows (`docs/ux/plugin-views.md` §12.5), word for word.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    /// The id is empty, longer than 32 bytes, or has another character.
    #[error("bad id (use a-z, 0-9, _ up to 32)")]
    BadId,
    /// The plugin already registered this id.
    #[error("duplicate id")]
    Duplicate,
    /// The plugin already has [`MAX_COMMANDS_PER_PLUGIN`] commands.
    #[error("too many commands (16 per plugin)")]
    TooManyCommands,
    /// [`MAX_PLUGIN_COMMANDS`] plugin commands are registered already.
    #[error("too many plugin commands (128)")]
    TooManyPluginCommands,
    /// The plugin's own id is not `[a-z0-9_.-]{1,64}`.
    #[error("bad plugin id (use a-z, 0-9, _ . - up to 64)")]
    BadPluginId,
    /// Another plugin whose id folds to the same config key (`a.b` and
    /// `a-b`) registered commands first: its `[plugincmd-<key>]` table is
    /// that plugin's (design §14 item 9, the settings section's refusal).
    #[error("config key taken by {0}")]
    KeyTaken(String),
}

/// The commands of one plugin. Object-safe, so native Rust and the Rhai
/// bridge implement the same trait.
///
/// [`run`](Self::run) is called on the plugin's own worker thread, never
/// on the UI thread, under [`crate::contain::contained`]: a panic disables
/// the plugin and shows as its fault.
pub trait CommandProvider: Send + Sync {
    /// The commands this provider offers. Called once, at registration.
    fn commands(&self) -> Vec<CommandDecl>;

    /// The commands this provider would have offered but could not put
    /// into a [`CommandDecl`] (the Rhai bridge: an entry that is no map or
    /// has no id), each with the id it was given and why. Listed as
    /// refused, never dropped silently. The default has none.
    fn refused_commands(&self) -> Vec<(String, CommandError)> {
        Vec::new()
    }

    /// The user ran command `id`. `cx` is what a context menu of the tab
    /// on screen would get (its selection, if any). The answer's effects
    /// are carried out; its model is ignored.
    fn run(&self, id: &str, cx: &MenuContext) -> ViewResponse;
}

/// A command a plugin registered, as the engine lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredCommand {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// What the plugin declared, cleaned and cut.
    pub decl: CommandDecl,
    /// Which registration this is: a number no other registration in this
    /// registry has (a reloaded plugin's commands come back with another),
    /// so a late answer of the old one can be told apart.
    pub generation: u64,
    /// The plugin was disabled by a contained panic: the command is listed
    /// (with the fault) but never called until the plugin is reloaded.
    pub faulted: bool,
}

/// A command refused at registration (reported, never dropped silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedCommand {
    /// The plugin that offered it.
    pub plugin_id: String,
    /// The id it offered, cleaned and cut.
    pub id: String,
    /// Why.
    pub reason: CommandError,
}

/// One registered provider with the commands it was granted.
pub(super) struct CommandSlot {
    slot_id: u64,
    plugin_id: String,
    provider: Arc<dyn CommandProvider>,
    decls: Vec<CommandDecl>,
}

/// The registry's command store.
#[derive(Default)]
pub(super) struct CommandState {
    slots: Vec<CommandSlot>,
    refused: Vec<RefusedCommand>,
}

impl CommandState {
    /// Removes the provider registered as `slot_id` (its handle dropped).
    pub(super) fn remove(&mut self, slot_id: u64) {
        self.slots.retain(|s| s.slot_id != slot_id);
    }

    fn total(&self) -> usize {
        self.slots.iter().map(|s| s.decls.len()).sum()
    }

    fn own<'a>(&'a self, plugin_id: &'a str) -> impl Iterator<Item = &'a CommandDecl> + 'a {
        self.slots
            .iter()
            .filter(move |s| s.plugin_id == plugin_id)
            .flat_map(|s| s.decls.iter())
    }
}

/// True for a command id: `[a-z0-9_]{1,32}` (the rule a view id follows).
pub fn valid_command_id(id: &str) -> bool {
    id.len() <= MAX_COMMAND_ID && valid_view_id(id)
}

/// A plugin's text for hexe's chrome (`docs/ux/plugin-views.md` §12.2,
/// the chrome rule of `settings.md` §18.7): control, bidi and zero-width
/// characters, box-drawing and block characters (U+2500–U+259F) and the
/// plugin marks `◇`/`◆` become `·`; runs of whitespace collapse to one
/// space; the ends are trimmed; a leading run of mark glyphs is stripped;
/// the result is cut to `max` characters. Idempotent; never panics.
pub fn clean_text(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(4 * max));
    let mut gap = false;
    for c in text.chars() {
        // A line break is a hidden character here, not a space: a title
        // is one line and shows where it was broken.
        if c.is_whitespace() && !c.is_control() {
            gap = !out.is_empty();
            continue;
        }
        let c = match c {
            '\u{2500}'..='\u{259f}' | '◇' | '◆' => '·',
            c if crate::http::display::is_hidden_char(c) => '·',
            c => c,
        };
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    let start = out.trim_start_matches(|c: char| MARKS.contains(&c) || c == ' ');
    let mut kept: String = start.chars().take(max).collect();
    let trimmed = kept.trim_end().len();
    kept.truncate(trimmed);
    kept
}

/// `id` cut to [`MAX_COMMAND_ID`] bytes on a character boundary and
/// cleaned, for a refusal row.
fn shown_id(id: &str) -> String {
    let mut cut = id.len().min(MAX_COMMAND_ID);
    while !id.is_char_boundary(cut) {
        cut -= 1;
    }
    let shown = clean_text(id.get(..cut).unwrap_or_default(), MAX_COMMAND_ID);
    if shown.is_empty() {
        "?".to_owned()
    } else {
        shown
    }
}

/// `decl` cleaned and cut to the limits (the id is checked before).
fn clamp(mut decl: CommandDecl) -> CommandDecl {
    decl.title = clean_text(&decl.title, MAX_COMMAND_TITLE);
    if decl.title.is_empty() {
        decl.title.clone_from(&decl.id);
    }
    decl.hint = clean_text(&decl.hint, MAX_COMMAND_HINT);
    decl.key = decl.key.and_then(|k| {
        let mut k: String = k.chars().filter(|c| !c.is_control()).collect();
        let mut cut = k.len().min(MAX_COMMAND_KEY);
        while !k.is_char_boundary(cut) {
            cut -= 1;
        }
        k.truncate(cut);
        let k = k.trim().to_owned();
        (!k.is_empty()).then_some(k)
    });
    decl
}

/// True for a fault text that says a script ran out of its budget (the
/// Rhai bridge's time or operation limit), so the front end can say
/// `over 250 ms budget` rather than `failed`.
pub fn is_budget_fault(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("budget exceeded") || m.contains("too many operations")
}

impl PluginRegistry {
    /// Registers `plugin_id`'s command provider; the handle deregisters on
    /// drop. [`CommandProvider::commands`] is called once, here,
    /// contained. Each command is checked on its own: one that is refused
    /// (a bad id, a repeated id, a cap) is recorded
    /// ([`PluginRegistry::command_refusals`]) and the others stand.
    pub fn register_command(
        &self,
        plugin_id: &str,
        provider: Arc<dyn CommandProvider>,
    ) -> Result<Registration, PluginError> {
        let (offered, unreadable) =
            contained(|| (provider.commands(), provider.refused_commands()))
                .map_err(|msg| PluginError::Registration(format!("commands panicked: {msg}")))?;
        let slot_id = {
            let mut inner = self.lock();
            let mut refused: Vec<RefusedCommand> = unreadable
                .into_iter()
                .map(|(id, reason)| RefusedCommand {
                    plugin_id: plugin_id.to_owned(),
                    id: shown_id(&id),
                    reason,
                })
                .collect();
            let mut accepted: Vec<CommandDecl> = Vec::new();
            let plugin_ok = valid_plugin_id(plugin_id);
            // Two ids that fold to one key never share its keymap table:
            // the plugin that registered commands first keeps it.
            let fold = super::view::fold_plugin_id(plugin_id);
            let taken = inner
                .commands
                .slots
                .iter()
                .find(|s| {
                    s.plugin_id != plugin_id
                        && !s.decls.is_empty()
                        && super::view::fold_plugin_id(&s.plugin_id) == fold
                })
                .map(|s| s.plugin_id.clone());
            for decl in offered {
                let state = &inner.commands;
                let reason = if !plugin_ok {
                    Some(CommandError::BadPluginId)
                } else if !valid_command_id(&decl.id) {
                    Some(CommandError::BadId)
                } else if let Some(other) = &taken {
                    Some(CommandError::KeyTaken(other.clone()))
                } else if state
                    .own(plugin_id)
                    .chain(accepted.iter())
                    .any(|d| d.id == decl.id)
                {
                    Some(CommandError::Duplicate)
                } else if state.own(plugin_id).count() + accepted.len() >= MAX_COMMANDS_PER_PLUGIN {
                    Some(CommandError::TooManyCommands)
                } else if state.total() + accepted.len() >= MAX_PLUGIN_COMMANDS {
                    Some(CommandError::TooManyPluginCommands)
                } else {
                    None
                };
                match reason {
                    Some(reason) => refused.push(RefusedCommand {
                        plugin_id: plugin_id.to_owned(),
                        id: shown_id(&decl.id),
                        reason,
                    }),
                    None => {
                        let mut decl = clamp(decl);
                        // Two of one plugin with one title: the later says
                        // its id (ids are `a-z0-9_`, so it imitates
                        // nothing).
                        let clash = state
                            .own(plugin_id)
                            .chain(accepted.iter())
                            .any(|d| d.title == decl.title);
                        if clash {
                            decl.title = format!("{} · {}", decl.title, decl.id);
                        }
                        accepted.push(decl);
                    }
                }
            }
            if !refused.is_empty() {
                tracing::warn!(
                    plugin = plugin_id,
                    refused = refused.len(),
                    "plugin commands refused"
                );
            }
            let kept = inner
                .commands
                .refused
                .iter()
                .filter(|r| r.plugin_id == plugin_id)
                .count();
            let room = MAX_REFUSALS.saturating_sub(kept);
            inner
                .commands
                .refused
                .extend(refused.into_iter().take(room));
            let slot_id = Self::next_id(&mut inner);
            inner.commands.slots.push(CommandSlot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                provider,
                decls: accepted,
            });
            slot_id
        };
        Ok(self.handle(Surface::Command, slot_id))
    }

    /// Every registered command, in registration order: those of enabled
    /// plugins and, marked [`RegisteredCommand::faulted`], those of
    /// plugins a contained panic disabled.
    pub fn commands(&self) -> Vec<RegisteredCommand> {
        let inner = self.lock();
        inner
            .commands
            .slots
            .iter()
            .flat_map(|s| {
                let faulted = inner.is_disabled(&s.plugin_id);
                s.decls.iter().map(move |d| RegisteredCommand {
                    plugin_id: s.plugin_id.clone(),
                    decl: d.clone(),
                    generation: s.slot_id,
                    faulted,
                })
            })
            .collect()
    }

    /// The commands refused at registration, for every plugin that
    /// registered again since or is still loaded.
    pub fn command_refusals(&self) -> Vec<RefusedCommand> {
        self.lock().commands.refused.clone()
    }

    /// Forgets `plugin_id`'s refused commands (it registers again, or was
    /// unloaded).
    pub(in crate::plugin) fn clear_command_refusals(&self, plugin_id: &str) {
        self.lock()
            .commands
            .refused
            .retain(|r| r.plugin_id != plugin_id);
    }

    /// The registration command `id` of `plugin_id` belongs to, while the
    /// plugin is enabled ([`RegisteredCommand::generation`]).
    pub fn command_generation(&self, plugin_id: &str, id: &str) -> Option<u64> {
        let inner = self.lock();
        if inner.is_disabled(plugin_id) {
            return None;
        }
        inner
            .commands
            .slots
            .iter()
            .find(|s| s.plugin_id == plugin_id && s.decls.iter().any(|d| d.id == id))
            .map(|s| s.slot_id)
    }

    /// Runs command `id` of `plugin_id` ([`CommandProvider::run`]) and
    /// returns its answer, contained and clamped as the answer to a user
    /// action is ([`ViewResponse::clamp_for`]); the model is dropped. A
    /// command that is not registered, or whose plugin is disabled, is
    /// [`ViewCallError::Gone`] without calling anything. A panic (a Rhai
    /// script's error or budget overrun among them) disables the plugin,
    /// records a [`PluginFault`](super::PluginFault) on
    /// [`Surface::Command`] and comes back as [`ViewCallError::Panicked`].
    /// May take as long as the plugin does: never call it on a thread
    /// that must not wait.
    pub fn run_command(
        &self,
        plugin_id: &str,
        id: &str,
        cx: &MenuContext,
    ) -> Result<ViewResponse, ViewCallError> {
        let provider = {
            let inner = self.lock();
            if inner.is_disabled(plugin_id) {
                None
            } else {
                inner
                    .commands
                    .slots
                    .iter()
                    .find(|s| s.plugin_id == plugin_id && s.decls.iter().any(|d| d.id == id))
                    .map(|s| Arc::clone(&s.provider))
            }
        };
        let Some(provider) = provider else {
            return Err(ViewCallError::Gone);
        };
        // A command id is an action id (`[a-z0-9_]{1,32}`): the run is an
        // event the user made on purpose, so effects are kept.
        let event = ViewEvent::Invoke {
            action: ActionId(id.to_owned()),
        };
        match contained(|| {
            let mut response = provider.run(id, cx);
            response.model = None;
            let dropped = response.clamp_for(&event);
            (response, dropped)
        }) {
            Ok((response, dropped)) => {
                if dropped > 0 {
                    tracing::debug!(
                        plugin = plugin_id,
                        dropped,
                        "plugin command effects dropped"
                    );
                }
                Ok(response)
            }
            Err(msg) => {
                self.record_fault(plugin_id, Surface::Command, msg.clone());
                Err(ViewCallError::Panicked(msg))
            }
        }
    }
}

impl Registrar<'_> {
    /// Registers a [`CommandProvider`]: commands the user can run from
    /// anywhere (API 1.5). A command that is refused does not fail the
    /// call; the Extensions tab lists it with why. Fails only when the
    /// provider's [`CommandProvider::commands`] panicked.
    pub fn command(&self, provider: Arc<dyn CommandProvider>) -> Result<(), PluginError> {
        let reg = self
            .registry()
            .register_command(self.plugin_id(), provider)?;
        self.keep(reg, Surface::Command);
        Ok(())
    }
}
