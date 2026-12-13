//! Plugin commands in the app (PC3, `docs/ux/plugin-views.md` §12): the
//! set the engine announced, the one run in flight per plugin, and the
//! rows the palette, the Space menu, help and Extensions draw from it.
//!
//! Every route (a palette row, a Space menu row, a key the user bound in
//! `[plugincmd-<key>]`, an Extensions row) is one
//! [`Action::PluginCommand`] through `apply_global`
//! ([`AppState::run_plugin_command`]); the run itself happens on the
//! plugin's worker, never here. Nothing is ever bound by default and a
//! command runs only from a user action.

use std::time::{Duration, Instant};

use hexe_core::plugin::{is_budget_fault, MenuContext, MenuSurface};

use super::AppState;
use crate::action::Action;
use crate::engine::plugin_commands::{CommandOutcome, CommandRow, CommandsUpdate};
use crate::engine::{EngineNotice, RequestId};
use crate::keymap::{Context, KeyChord};
use crate::toast::ToastLevel;
use crate::tools::plugin_tab;
use crate::ui::{ellipsize, width};

/// How long a run may take before the status line says it is running.
pub(crate) const BUSY_AFTER: Duration = Duration::from_millis(250);
/// How long before the status line says it is waiting.
pub(crate) const WAITING_AFTER: Duration = Duration::from_secs(2);
/// Most command rows the Space menu's `◇ Plugins` group shows.
pub(crate) const SPACE_ROWS: usize = 6;
/// Cells the status line's running segment takes at most.
pub(crate) const SEGMENT_CELLS: u16 = 40;
/// Cells a plugin id takes in a palette row.
pub(crate) const ID_CELLS: u16 = 16;
/// The palette query the Space menu's cue opens with (after `Extensions: `
/// comes the marker).
pub(crate) const QUERY_PREFIX: &str = "Extensions: ";

/// The app's plugin commands.
#[derive(Debug, Default)]
pub(crate) struct CommandsState {
    /// The set the engine last announced.
    pub(crate) update: CommandsUpdate,
    /// The run in flight, one per plugin at most.
    pub(crate) running: Vec<Running>,
    /// Plugins whose refusals were said, with how many: said once per
    /// load (a plugin that comes back with refusals is said again).
    warned: Vec<(String, usize)>,
}

/// A command run the engine has not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Running {
    /// The plugin.
    pub(crate) plugin: String,
    /// The command's id.
    pub(crate) command: String,
    /// Its title, for the toasts and the status line.
    pub(crate) title: String,
    /// The engine's request id.
    pub(crate) request: RequestId,
    /// When it was started.
    pub(crate) started: Instant,
    /// Which registration it was asked of.
    pub(crate) generation: u64,
    /// The status line's stage last drawn: 0 none, 1 running, 2 waiting.
    pub(crate) drawn: u8,
}

/// Whether a command can run now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CmdState {
    /// It runs on Enter.
    Ready,
    /// A command of its plugin is in flight.
    Busy,
    /// Its plugin is still registering.
    Loading,
    /// Its plugin is faulted.
    Faulted,
}

impl CmdState {
    /// The reason a disabled row shows (`docs/ux/plugin-views.md` §12.2).
    pub(crate) fn reason(self) -> Option<&'static str> {
        match self {
            CmdState::Ready => None,
            CmdState::Busy => Some("busy · running"),
            CmdState::Loading => Some("loading"),
            CmdState::Faulted => Some("faulted, reload it"),
        }
    }
}

pub(crate) use crate::palette::PaletteCmd;

impl AppState {
    /// Every registered command with its state, in the palette's order:
    /// by cleaned plugin id (case-folded, then raw), each plugin's in the
    /// order it declared them.
    pub(crate) fn plugin_commands(&self) -> Vec<(&CommandRow, CmdState)> {
        let mut rows: Vec<&CommandRow> = self.plugin_cmds.update.commands.iter().collect();
        rows.sort_by_cached_key(|r| {
            (
                plugin_tab::clean_title(&r.plugin, 64).to_lowercase(),
                r.plugin.clone(),
            )
        });
        rows.into_iter()
            .map(|r| {
                let state = if r.fault.is_some() {
                    CmdState::Faulted
                } else if r.loading {
                    CmdState::Loading
                } else if self
                    .plugin_cmds
                    .running
                    .iter()
                    .any(|x| x.plugin == r.plugin)
                {
                    CmdState::Busy
                } else {
                    CmdState::Ready
                };
                (r, state)
            })
            .collect()
    }

    /// The registered command `command` of `plugin`.
    pub(crate) fn plugin_command(&self, plugin: &str, command: &str) -> Option<&CommandRow> {
        self.plugin_cmds
            .update
            .commands
            .iter()
            .find(|r| r.plugin == plugin && r.id == command)
    }

    /// The plugin's suggested key, when it is a chord no `[global]` key
    /// takes (a suggestion the keymap could not take is never shown as
    /// one, §12.2): never bound, only shown.
    pub(crate) fn command_suggestion(&self, row: &CommandRow) -> Option<KeyChord> {
        suggestion(&self.keymap, row).ok().flatten()
    }

    /// `◇ <plugin>` for a row (the id cleaned and cut to `cells`).
    pub(crate) fn command_owner(&self, plugin: &str, cells: u16) -> String {
        format!(
            "{} {}",
            plugin_tab::marker(&self.theme),
            ellipsize(&plugin_tab::clean_title(plugin, 64), cells)
        )
    }

    /// The palette's command rows: `Extensions: ◇ <plugin>: <title>`, with
    /// the hint, the suggestion and the state beside each.
    pub(crate) fn command_palette_rows(&self) -> Vec<(PaletteCmd, String)> {
        self.plugin_commands()
            .into_iter()
            .map(|(row, state)| {
                let label = format!(
                    "{QUERY_PREFIX}{}: {}",
                    self.command_owner(&row.plugin, ID_CELLS),
                    hexe_core::plugin::clean_text(&row.title, 64)
                );
                let bound = !self
                    .keymap
                    .plugin_command_chords(&row.plugin, &row.id)
                    .is_empty();
                let suggests = (!bound)
                    .then(|| self.command_suggestion(row))
                    .flatten()
                    .map(|c| format!("suggests {}", self.labeler().full(&c)));
                let cmd = PaletteCmd {
                    action: Action::PluginCommand {
                        plugin: row.plugin.clone(),
                        command: row.id.clone(),
                    },
                    hint: hexe_core::plugin::clean_text(&row.hint, 80),
                    suggests,
                    disabled: state.reason(),
                };
                (cmd, label)
            })
            .collect()
    }

    /// Runs `command` of `plugin` (`Action::PluginCommand` from any route):
    /// refused with a toast while the plugin is faulted, loading or busy;
    /// else handed to the engine with what is selected in the tab on
    /// screen. An empty `plugin` opens the palette on the commands (the
    /// Space menu's `more in the palette`). Below the minimum size (the
    /// "terminal too small" notice) nothing runs and nothing is said
    /// (acceptance 18, QA-2719): a bound key pressed there is dropped.
    pub(crate) fn run_plugin_command(&mut self, plugin: &str, command: &str) {
        if self.screen_too_small() {
            return;
        }
        if plugin.is_empty() {
            self.open_command_palette();
            return;
        }
        let Some(row) = self.plugin_command(plugin, command).cloned() else {
            // A stale key or click: the command is gone.
            return;
        };
        let marker = plugin_tab::marker(&self.theme);
        let title = hexe_core::plugin::clean_text(&row.title, 64);
        let refuse = |rest: &str| plugin_tab::attributed(marker, plugin, Some(&title), rest);
        if row.fault.is_some() {
            let text = refuse("· faulted, reload it");
            self.toast(text, ToastLevel::Warn);
            return;
        }
        if row.loading {
            let text = refuse("· loading");
            self.toast(text, ToastLevel::Warn);
            return;
        }
        if self.plugin_cmds.running.iter().any(|r| r.plugin == plugin) {
            let text = plugin_tab::attributed(marker, plugin, None, "busy · still running");
            self.toast(text, ToastLevel::Warn);
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.toast(
                "Plugins unavailable · hexe is still starting",
                ToastLevel::Warn,
            );
            return;
        };
        let cx = self.command_context();
        let request = engine
            .plugin_commands()
            .run(plugin, command, row.generation, cx);
        self.plugin_cmds.running.push(Running {
            plugin: plugin.to_owned(),
            command: command.to_owned(),
            title,
            request,
            started: self.now(),
            generation: row.generation,
            drawn: 0,
        });
        self.dirty = true;
    }

    /// Puts the `keymap.toml` lines `text` on the clipboard: `◇ <plugin>:
    /// keymap line copied`, or the clipboard's own warning.
    /// An empty `command` is the one the Extensions bind line names: the
    /// plugin's first command with no live key, else its first.
    pub(crate) fn copy_command_key(&mut self, plugin: &str, command: &str) {
        let row = if command.is_empty() {
            let mut own = self
                .plugin_cmds
                .update
                .commands
                .iter()
                .filter(|r| r.plugin == plugin);
            own.clone()
                .find(|r| self.keymap.plugin_command_chords(plugin, &r.id).is_empty())
                .or_else(|| own.next())
        } else {
            self.plugin_command(plugin, command)
        };
        let Some(text) = row.and_then(|row| key_lines(&self.keymap, row)) else {
            return;
        };
        let (said, level) = self.clipboard.copy(text).toast("Copied", "keymap line");
        // Every copy that reached a clipboard says the spec's words
        // (§12.7), whichever sink took it (QA-2718: a native copy said
        // `✓ Copied keymap line`); only the clipboard's warnings keep
        // their own text.
        if matches!(level, ToastLevel::Info | ToastLevel::Success) {
            let marker = plugin_tab::marker(&self.theme);
            let text = plugin_tab::attributed(marker, plugin, None, "keymap line copied");
            self.toast(text, ToastLevel::Info);
        } else {
            self.toast(said, level);
        }
    }

    /// The status line's title while the Space menu's cursor is on a
    /// plugin command row: `◇ <plugin> · <hint>` (`◇ <plugin>` with no
    /// hint).
    pub(crate) fn space_command_status(
        &self,
        q: &crate::shell::quick_menu::QuickMenu,
    ) -> Option<String> {
        let menu = self.quick_rows(q.kind);
        let row = menu.rows.get(menu.clamp(q.selected)?)?;
        let Action::PluginCommand { plugin, command } = &row.action else {
            return None;
        };
        let cmd = self.plugin_command(plugin, command)?;
        let owner = self.command_owner(plugin, ID_CELLS);
        // Cut so the menu's own keys keep their room.
        let hint = ellipsize(&hexe_core::plugin::clean_text(&cmd.hint, 80), 28);
        Some(if hint.is_empty() {
            owner
        } else {
            format!("{owner} · {hint}")
        })
    }

    /// What a command is handed: the context a menu of the tab on screen
    /// would get (its editor's selection, sanitised by the core), or a
    /// list row with nothing selected.
    fn command_context(&self) -> MenuContext {
        self.plugin_menu_context().unwrap_or(MenuContext {
            surface: MenuSurface::ListRow,
            selection: None,
        })
    }

    /// Opens the palette with the query that lists every command
    /// (`Extensions: ◇ `) and the first command row selected.
    pub(crate) fn open_command_palette(&mut self) {
        self.overlay = None;
        self.apply_global(Action::CommandPalette);
        let query = format!("{QUERY_PREFIX}{} ", plugin_tab::marker(&self.theme));
        if let Some(super::Overlay::Palette(p)) = &mut self.overlay {
            p.query = query.into();
            p.selected = p
                .entries()
                .iter()
                .position(|e| matches!(e.action, Action::PluginCommand { .. }))
                .unwrap_or(0);
        }
        self.dirty = true;
    }

    /// What a notice about plugin commands asks of the app: the set
    /// replaces the one known (the keymap's live commands follow it, a
    /// run of a command that is gone is forgotten, refusals are said once
    /// per load); a run's end is carried out.
    pub(crate) fn plugin_commands_notice(&mut self, notice: &EngineNotice) {
        match notice {
            EngineNotice::PluginCommands(update) => {
                self.plugin_cmds.update = (**update).clone();
                let live: Vec<(String, String)> = update
                    .commands
                    .iter()
                    .filter(|c| c.fault.is_none() && !c.loading)
                    .map(|c| (c.plugin.clone(), c.id.clone()))
                    .collect();
                self.keymap.set_plugin_commands(live);
                // A run whose registration is gone answers nobody.
                self.plugin_cmds.running.retain(|r| {
                    update.commands.iter().any(|c| {
                        c.plugin == r.plugin && c.generation == r.generation && c.fault.is_none()
                    })
                });
                self.say_refusals();
                self.dirty = true;
            }
            EngineNotice::PluginCommandDone {
                plugin,
                request,
                outcome,
                ..
            } => {
                let Some(at) = self
                    .plugin_cmds
                    .running
                    .iter()
                    .position(|r| r.request == *request && r.plugin == *plugin)
                else {
                    return;
                };
                let run = self.plugin_cmds.running.remove(at);
                self.dirty = true;
                self.command_done(&run, outcome);
            }
            _ => {}
        }
    }

    /// Carries out how `run` ended (§12.4 items 4 and 5).
    fn command_done(&mut self, run: &Running, outcome: &CommandOutcome) {
        let marker = plugin_tab::marker(&self.theme);
        match outcome {
            CommandOutcome::Dropped => {}
            // Not run (the workers' queue was full): said as a second run
            // is, so a command is never silent (PC3 review nit).
            CommandOutcome::Busy => {
                let text =
                    plugin_tab::attributed(marker, &run.plugin, None, "busy · still running");
                self.toast(text, ToastLevel::Warn);
            }
            CommandOutcome::Done(effects) if effects.is_empty() => {
                let text = plugin_tab::attributed(marker, &run.plugin, Some(&run.title), "· done");
                self.toast(text, ToastLevel::Info);
            }
            CommandOutcome::Done(effects) => self.carry_out_effects(&run.plugin, effects),
            CommandOutcome::Failed(why) => {
                let rest = if is_budget_fault(why) {
                    "· over 250 ms budget"
                } else {
                    "· failed"
                };
                let text = plugin_tab::attributed(marker, &run.plugin, Some(&run.title), rest);
                self.toast(text, ToastLevel::Error);
            }
        }
    }

    /// `◇ <plugin>: N commands refused · <key>` once per load of a plugin
    /// with refused commands.
    fn say_refusals(&mut self) {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for r in &self.plugin_cmds.update.refused {
            match counts.iter_mut().find(|(p, _)| *p == r.plugin) {
                Some((_, n)) => *n += 1,
                None => counts.push((r.plugin.clone(), 1)),
            }
        }
        // A plugin that has none now is said again when it comes back.
        self.plugin_cmds
            .warned
            .retain(|w| counts.iter().any(|c| c.0 == w.0));
        let key = self.fill_toast_keys("{extensions.show}");
        let marker = plugin_tab::marker(&self.theme);
        for (plugin, n) in counts {
            if self.plugin_cmds.warned.iter().any(|w| w.0 == plugin) {
                continue;
            }
            self.plugin_cmds.warned.push((plugin.clone(), n));
            let what = if n == 1 {
                "1 command refused".to_owned()
            } else {
                format!("{n} commands refused")
            };
            let text = if key.is_empty() || key == "(unbound)" {
                what
            } else {
                format!("{what} · {key}")
            };
            let text = plugin_tab::attributed(marker, &plugin, None, &text);
            self.toast(text, ToastLevel::Warn);
        }
    }

    /// The status line's segment for the run in flight longest, once it
    /// has run for [`BUSY_AFTER`]: `running ◇ <plugin>: <title>…`, or after
    /// [`WAITING_AFTER`] `◇ <plugin>: <title> · waiting…` (true: the warn
    /// colour). Cut to [`SEGMENT_CELLS`], the title first.
    pub(crate) fn plugin_command_segment(&self) -> Option<(String, bool)> {
        let now = self.now();
        let run = self
            .plugin_cmds
            .running
            .iter()
            .filter(|r| now.saturating_duration_since(r.started) >= BUSY_AFTER)
            .min_by_key(|r| r.started)?;
        let waiting = now.saturating_duration_since(run.started) >= WAITING_AFTER;
        let plain = self.theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
        let dots = if plain { "..." } else { "…" };
        let marker = plugin_tab::marker(&self.theme);
        let id = plugin_tab::clean_title(&run.plugin, 64);
        let build = |id_cells: u16, title_cells: u16| {
            let head = format!("{marker} {}: ", ellipsize(&id, id_cells));
            let title = ellipsize(&run.title, title_cells);
            if waiting {
                format!("{head}{title} · waiting{dots}")
            } else {
                format!("running {head}{title}{dots}")
            }
        };
        let mut id_cells = width(&id).min(ID_CELLS);
        let mut title_cells = width(&run.title);
        let mut text = build(id_cells, title_cells);
        let over = width(&text).saturating_sub(SEGMENT_CELLS);
        if over > 0 {
            title_cells = title_cells.saturating_sub(over).max(4.min(title_cells));
            text = build(id_cells, title_cells);
        }
        let over = width(&text).saturating_sub(SEGMENT_CELLS);
        if over > 0 {
            id_cells = id_cells.saturating_sub(over).max(2.min(id_cells));
            text = build(id_cells, title_cells);
        }
        Some((ellipsize(&text, SEGMENT_CELLS), waiting))
    }

    /// When the status line's segment next changes: a run reaching
    /// [`BUSY_AFTER`] or [`WAITING_AFTER`].
    pub(crate) fn plugin_command_deadline(&self) -> Option<Instant> {
        self.plugin_cmds
            .running
            .iter()
            .filter_map(|r| match r.drawn {
                0 => Some(r.started + BUSY_AFTER),
                1 => Some(r.started + WAITING_AFTER),
                _ => None,
            })
            .min()
    }

    /// Moves each run's status-line stage on at `now` (dirty when one
    /// changed): what [`plugin_command_deadline`](Self::plugin_command_deadline)
    /// woke the loop for.
    pub(crate) fn plugin_command_tick(&mut self, now: Instant) {
        for r in &mut self.plugin_cmds.running {
            let ran = now.saturating_duration_since(r.started);
            let stage = if ran >= WAITING_AFTER {
                2
            } else {
                u8::from(ran >= BUSY_AFTER)
            };
            if stage > r.drawn {
                r.drawn = stage;
                self.dirty = true;
            }
        }
    }

    /// The help overlay's `Plugin commands` section (§12.6): every
    /// registered command with its live key or `no key`, a usable
    /// suggestion, a lost chord, and the user's entries of plugins that
    /// are not loaded. `None` when there is nothing to list.
    pub(crate) fn plugin_commands_help(&self) -> Option<crate::help::PluginHelp> {
        use crate::help::PluginHelpRow;
        let labels = self.labeler();
        let mut rows: Vec<PluginHelpRow> = Vec::new();
        let commands = self.plugin_commands();
        for (row, _) in &commands {
            let title = format!(
                "{}: {}",
                self.command_owner(&row.plugin, ID_CELLS),
                hexe_core::plugin::clean_text(&row.title, 64)
            );
            let keys: Vec<String> = self
                .keymap
                .plugin_command_chords(&row.plugin, &row.id)
                .iter()
                .map(|c| labels.full(c))
                .collect();
            let lost = self
                .keymap
                .plugin_command_entry(&row.plugin, &row.id)
                .and_then(|e| e.lost.first().cloned());
            // One line a row (UX review U5): a lost chord is said after
            // the title with nothing in the key column (the §5.3 form);
            // an unbound one reads a muted `no key` there, its usable
            // suggestion after the title.
            let (note, no_key) = match (&lost, keys.is_empty()) {
                (Some((chord, why)), true) => (
                    Some(format!(
                        "{} taken by {}",
                        labels.full(chord),
                        lost_title(why)
                    )),
                    false,
                ),
                (_, false) => (None, false),
                (None, true) => (
                    self.command_suggestion(row)
                        .map(|c| format!("suggests {}", labels.full(&c))),
                    true,
                ),
            };
            rows.push(PluginHelpRow {
                title,
                keys,
                aside: None,
                note,
                no_key,
            });
        }
        // Kept tables of plugins that registered nothing now.
        for e in self.keymap.plugin_command_entries() {
            let known = commands.iter().any(|(r, _)| {
                crate::keymap::plugin_cmd::table_name(&r.plugin).as_deref() == Some(&e.table)
            });
            if known || e.chords.is_empty() {
                continue;
            }
            let plugin = e
                .table
                .strip_prefix(crate::keymap::plugin_cmd::TABLE_PREFIX)
                .unwrap_or(&e.table);
            rows.push(PluginHelpRow {
                title: format!(
                    "{}: {}",
                    self.command_owner(plugin, ID_CELLS),
                    plugin_tab::clean_title(&e.id, 32)
                ),
                keys: e.chords.iter().map(|c| labels.full(c)).collect(),
                note: Some("plugin not loaded".to_owned()),
                ..PluginHelpRow::default()
            });
        }
        (!rows.is_empty()).then(|| crate::help::PluginHelp {
            heading: "Plugin commands".to_owned(),
            rows,
        })
    }
}

/// The plugin's suggested key for `row`: `Ok(Some)` a chord no
/// `[global]` key takes (shown, never bound), `Ok(None)` none or not a
/// chord (the raw text is never shown), `Err` the chord and the title of
/// the `[global]` action that has it.
pub(crate) fn suggestion(
    keymap: &crate::keymap::Keymap,
    row: &CommandRow,
) -> Result<Option<KeyChord>, (KeyChord, &'static str)> {
    let Some(chord) = row.key.as_deref().and_then(|k| k.parse::<KeyChord>().ok()) else {
        return Ok(None);
    };
    match keymap.bound(Context::Global, &chord) {
        None => Ok(Some(chord)),
        Some(Action::PluginCommand { plugin, command })
            if *plugin == row.plugin && *command == row.id =>
        {
            Ok(Some(chord))
        }
        Some(a) => Err((chord, a.title())),
    }
}

/// The two `keymap.toml` lines that bind `row`: `[plugincmd-<key>]` and
/// `<id> = "<chord>"`, the chord the user bound, else the plugin's
/// suggestion, else the literal `<chord>`. `None` for a plugin id that has
/// no table name.
pub(crate) fn key_lines(keymap: &crate::keymap::Keymap, row: &CommandRow) -> Option<String> {
    let table = crate::keymap::plugin_cmd::table_name(&row.plugin)?;
    Some(format!(
        "[{table}]\n{} = \"{}\"",
        row.id,
        bind_chord(keymap, row)
    ))
}

/// The chord the bind line names for `row` (see [`key_lines`]).
pub(crate) fn bind_chord(keymap: &crate::keymap::Keymap, row: &CommandRow) -> String {
    keymap
        .plugin_command_entry(&row.plugin, &row.id)
        .and_then(|e| e.chords.first().or(e.lost.first().map(|(c, _)| c)))
        .copied()
        .or_else(|| row.key.as_deref().and_then(|k| k.parse::<KeyChord>().ok()))
        .map_or_else(|| "<chord>".to_owned(), |c| c.to_string())
}

/// The palette title of whoever won a chord a command entry lost.
pub(crate) fn lost_title(why: &crate::keymap::plugin_cmd::CmdLostWhy) -> String {
    match why {
        crate::keymap::plugin_cmd::CmdLostWhy::UsedBy { title, .. } => (*title).to_owned(),
        crate::keymap::plugin_cmd::CmdLostWhy::UsedByCommand { id, .. } => {
            plugin_tab::clean_title(id, 32)
        }
    }
}
