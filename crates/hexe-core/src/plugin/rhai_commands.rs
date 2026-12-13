//! Commands declared by a Rhai script (PC3): the script's maps become the
//! same core types a native plugin builds ([`CommandDecl`],
//! [`ViewResponse`]), and from there on the same code checks and clamps
//! them.
//!
//! ```text
//! fn commands()             -> [ #{ id, title, hint, key } ]
//! fn run_command(id, cx)    -> #{ effects: [ effect ] } | ()
//! ```
//!
//! `cx` is the map `context_menu(cx)` gets (`surface`, and `selection`
//! with `text`, `start`, `end` when there is one); an effect is one of
//! the maps `on_view_event` may answer with (`rhai_views`).
//!
//! - `commands()` failing or not returning an array fails the load, as a
//!   broken `views()` does. An entry that is no map or has no text `id`
//!   is refused with its reason; the script's other commands stand.
//! - `run_command` raising an error, running over its budget or
//!   returning something that is not a map or `()` panics inside the
//!   containment the registry runs every command under: the plugin is
//!   disabled and the fault names why.

use rhai::{Array, Dynamic, Map};

use super::command::{CommandDecl, CommandError, CommandProvider, MAX_COMMANDS_PER_PLUGIN};
use super::rhai_bridge::{get_string, menu_context_map, Script};
use super::surface::MenuContext;
use super::view::ViewResponse;

/// Most entries read from one `commands()` answer: the cap per plugin and
/// room for the refusals that are worth showing.
const MAX_DECLARED: usize = MAX_COMMANDS_PER_PLUGIN + 48;

/// A script's commands.
pub(super) struct RhaiCommands {
    script: Script,
    decls: Vec<CommandDecl>,
    refused: Vec<(String, CommandError)>,
}

impl RhaiCommands {
    /// Calls the script's `commands()` and reads what it declares; the
    /// error is the reason the load fails.
    pub(super) fn new(script: Script) -> Result<Self, String> {
        let value = script.call("commands", (), true)?;
        let arr = value
            .try_cast::<Array>()
            .ok_or_else(|| "commands() must return an array".to_owned())?;
        let (decls, refused) = parse_decls(arr);
        Ok(Self {
            script,
            decls,
            refused,
        })
    }
}

impl CommandProvider for RhaiCommands {
    fn commands(&self) -> Vec<CommandDecl> {
        self.decls.clone()
    }

    fn refused_commands(&self) -> Vec<(String, CommandError)> {
        self.refused.clone()
    }

    fn run(&self, id: &str, cx: &MenuContext) -> ViewResponse {
        let map = menu_context_map(cx, self.script.budget);
        let value = match self.script.call("run_command", (id.to_owned(), map), true) {
            Ok(v) => v,
            // Contained by the registry: the plugin's fault.
            Err(e) => panic!("rhai run_command: {e}"),
        };
        match super::rhai_views::parse_effects(value) {
            Ok(effects) => ViewResponse {
                model: None,
                effects,
            },
            Err(e) => panic!("rhai run_command: {e}"),
        }
    }
}

/// Reads the entries `commands()` returned: the declarations and, with
/// the id each was given, the entries that are not one.
fn parse_decls(arr: Array) -> (Vec<CommandDecl>, Vec<(String, CommandError)>) {
    let mut decls = Vec::new();
    let mut refused = Vec::new();
    for entry in arr.into_iter().take(MAX_DECLARED) {
        match decl(entry) {
            Ok(d) => decls.push(d),
            Err(id) => refused.push((id, CommandError::BadId)),
        }
    }
    (decls, refused)
}

/// One declaration; the error is the id to list it under.
fn decl(entry: Dynamic) -> Result<CommandDecl, String> {
    let Some(map) = entry.try_cast::<Map>() else {
        return Err("?".to_owned());
    };
    let id = get_string(&map, "id").ok_or_else(|| "?".to_owned())?;
    let text = |key: &str| get_string(&map, key).unwrap_or_default();
    Ok(CommandDecl {
        title: text("title"),
        hint: text("hint"),
        key: get_string(&map, "key").filter(|k| !k.trim().is_empty()),
        id,
    })
}
