//! Extensions (I2): load, list, enable, disable, unload and reload plugins
//! through the engine's [`PluginHost`](hexe_core::plugin::PluginHost).
//!
//! The tab is a pure view over the engine's plugin host: it never holds plugin
//! logic. It asks the engine (`cx.engine().plugins()`) to load/enable/disable/
//! unload and renders the [`PluginRow`]s the engine answers with
//! ([`EngineNotice::Plugins`] / [`EngineNotice::PluginsChanged`]); a plugin's
//! live hook output arrives as [`EngineNotice::PluginActivity`] and fills a
//! small activity log. Everything is driven by [`Action`]s (rule 3) and the
//! engine owns the host (rule 1).

pub(crate) mod access;
pub mod actions;
mod render;
mod render_access;
pub(crate) mod tree;
#[cfg(test)]
mod tree_tests;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_pc6;

use std::collections::VecDeque;

use ratatui::layout::Rect;
use ratatui::Frame;

use crate::action::{Action, MouseAt};
use crate::engine::plugin_views::{RefusedRow, ViewRow};
use crate::engine::plugins::{PluginActivity, PluginRow, PluginsFailure, PluginsReply};
use crate::engine::EngineNotice;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;

use self::actions::ExtensionsCmd;
use super::{
    handle_pane_navigation, Handled, Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, ToolId,
    ToolView,
};

/// The plugins list pane.
pub(crate) const LIST: usize = 0;
/// The detail pane.
pub(crate) const DETAIL: usize = 1;

/// What the row menu says Reload does (a muted note beside the label).
pub(crate) const RELOAD_NOTE: &str = "re-read scripts";
/// Why a disabled plugin is not reloaded.
pub(crate) const RELOAD_DISABLED: &str = "enable first";
/// What a lifecycle command says when it was run from a tab that shows
/// no plugin to act on (the user is taken to Extensions to pick one).
pub(crate) const PICK_A_PLUGIN: &str = "select a plugin here first";

/// The store a delete command is about.
fn delete_scope(cmd: ExtensionsCmd) -> hexe_core::plugin::StoreScope {
    match cmd {
        ExtensionsCmd::DeleteProjectStore => hexe_core::plugin::StoreScope::Project,
        _ => hexe_core::plugin::StoreScope::User,
    }
}

/// What a delete command says when no plugin is selected
/// (`Delete project data · pick a plugin first`).
pub(crate) fn pick_a_plugin_for(cmd: ExtensionsCmd) -> String {
    let (_, title, _) = cmd.meta();
    format!("{} · pick a plugin first", title.trim_end_matches('…'))
}

/// How many activity entries the log keeps.
const ACTIVITY_CAP: usize = 100;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Extensions",
        context: Context::List,
        empty: &[
            "No plugins loaded",
            "{extensions.load} loads plugins",
            "scripts live in the plugins dir",
        ],
        hints: &[],
    },
    PaneSpec {
        title: "Details",
        context: Context::Extensions,
        empty: &["No plugin selected", "Select one for details"],
        hints: &[],
    },
];

/// One line of the plugin activity log (I2): what a plugin's hooks reported
/// for one proxied exchange. All text is from the plugin, never from traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityEntry {
    /// Which tool observed the exchange.
    pub source: &'static str,
    /// A one-line summary (`2 notes · 1 finding`).
    pub summary: String,
}

/// The Extensions tool.
#[derive(Debug)]
pub struct Extensions {
    panes: PaneSet,
    plugins: Vec<PluginRow>,
    selected: usize,
    activity: VecDeque<ActivityEntry>,
    /// Asked the engine for the list at least once.
    requested: bool,
    /// Scroll offset of the detail pane.
    detail_scroll: u16,
    /// Hook flags (P0.3) that never reached the log (QA-2446).
    flags_dropped: u64,
    /// The plugin views that exist (TV3), as the engine last said.
    views: Vec<ViewRow>,
    /// The plugin views that were refused, with why.
    refused: Vec<RefusedRow>,
    /// The action labels of each view's newest model (TV4): the keys
    /// block names an action by its label, cleaned.
    labels: Vec<ViewLabels>,
    /// Plugin settings and stored data (PC2), as the engine last said.
    stored: crate::engine::plugin_settings::SettingsUpdate,
    /// The delete confirms that are open: config key, plugin id, scope.
    asked: crate::dialog::Questions<(String, hexe_core::plugin::StoreScope)>,
    /// Plugin commands (PC3), as the engine last said.
    commands: crate::engine::plugin_commands::CommandsUpdate,
    /// The command row of the selected plugin the detail pane's cursor is
    /// on (PC3: Enter runs it, `Copy keymap line` copies its lines).
    cmd_cursor: Option<usize>,
    /// The cursor moved by a key: the next frame scrolls the detail pane
    /// so its row shows (PC3 review U1). The wheel never sets it.
    reveal: bool,
    /// The access row of the selected plugin the detail cursor is on
    /// (PC6 §13.6: Enter presses its button).
    access_cursor: Option<usize>,
    /// Requests whose success is said in a toast: request, plugin, what.
    pending: Vec<(crate::engine::notice::RequestId, String, String)>,
    /// Plugins whose refused registrations this load were already said
    /// (PC6 §13.9: once per load), with the count.
    refusals_said: std::collections::HashMap<String, usize>,
    /// The list's room in rows at the last frame (ST5: the dispatcher
    /// tree's window).
    list_rows: u16,
    /// The Details pane's buttons the last frame placed, in drawing order
    /// (ST5: the dispatcher tree's `controls`).
    controls: Vec<Action>,
}

/// The cleaned action labels of one plugin view: the plugin, the view,
/// and `(action id, label)` pairs.
type ViewLabels = (String, String, Vec<(String, String)>);

impl Default for Extensions {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Cols(&[45, 55])),
            plugins: Vec::new(),
            selected: 0,
            activity: VecDeque::new(),
            requested: false,
            detail_scroll: 0,
            flags_dropped: 0,
            views: Vec::new(),
            refused: Vec::new(),
            labels: Vec::new(),
            stored: crate::engine::plugin_settings::SettingsUpdate::default(),
            asked: crate::dialog::Questions::default(),
            commands: crate::engine::plugin_commands::CommandsUpdate::default(),
            cmd_cursor: None,
            reveal: false,
            access_cursor: None,
            pending: Vec::new(),
            refusals_said: std::collections::HashMap::new(),
            list_rows: 0,
            controls: Vec::new(),
        }
    }
}

impl Extensions {
    /// The selected plugin row, if any.
    pub(crate) fn selected_row(&self) -> Option<&PluginRow> {
        self.plugins.get(self.selected)
    }

    /// Index of the selected plugin (0 when empty).
    pub(crate) fn selected_index(&self) -> usize {
        self.selected
    }

    /// Scroll offset of the detail pane.
    pub(crate) fn detail_offset(&self) -> u16 {
        self.detail_scroll
    }

    /// The activity log, newest last.
    pub(crate) fn activity(&self) -> &VecDeque<ActivityEntry> {
        &self.activity
    }

    /// Hook flags that never reached the log (the engine's running total).
    pub(crate) fn flags_dropped(&self) -> u64 {
        self.flags_dropped
    }

    /// The loaded plugins.
    pub(crate) fn plugins(&self) -> &[PluginRow] {
        &self.plugins
    }

    /// The views plugin `id` registered (TV3).
    pub(crate) fn views_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a ViewRow> {
        self.views.iter().filter(move |v| v.plugin == id)
    }

    /// What the keys block calls action `action` of `view` of `plugin`:
    /// its cleaned label once a model named it, else its id.
    pub(crate) fn action_label(&self, plugin: &str, view: &str, action: &str) -> String {
        self.labels
            .iter()
            .find(|(p, v, _)| p == plugin && v == view)
            .and_then(|(_, _, labels)| labels.iter().find(|(id, _)| id == action))
            .map_or_else(|| action.to_owned(), |(_, label)| label.clone())
    }

    /// The commands plugin `id` registered (PC3), in declared order.
    pub(crate) fn commands_of<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = &'a crate::engine::plugin_commands::CommandRow> {
        self.commands
            .commands
            .iter()
            .filter(move |c| c.plugin == id)
    }

    /// The commands plugin `id` offered that were refused (PC3).
    pub(crate) fn refused_commands_of<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = &'a crate::engine::plugin_commands::RefusedCommandRow> {
        self.commands.refused.iter().filter(move |c| c.plugin == id)
    }

    /// The command row the detail cursor is on (PC3).
    pub(crate) fn command_cursor(&self) -> Option<usize> {
        self.cmd_cursor
    }

    /// The selected plugin's command the cursor is on; with no cursor, the
    /// plugin and an empty id (the app resolves it to what the bind line
    /// names); `None` when the plugin has no command.
    fn cursor_command(&self) -> Option<(String, String)> {
        let plugin = self.selected_row()?.id.clone();
        let id = {
            let mut rows = self.commands_of(&plugin);
            match self.cmd_cursor {
                Some(n) => rows.nth(n)?.id.clone(),
                // No cursor: an empty id, the app picks the command the
                // bind line names (it knows the keymap; the first unbound
                // one).
                None => {
                    rows.next()?;
                    String::new()
                }
            }
        };
        Some((plugin, id))
    }

    /// Moves the detail pane's command cursor by `delta` (PC3); false
    /// when it did not move (no command, already at that end, or up with
    /// no cursor yet), so the key or the wheel scrolls the pane instead
    /// and the blocks below the commands stay reachable.
    fn move_cmd_cursor(&mut self, delta: i32) -> bool {
        let Some(plugin) = self.selected_row().map(|r| r.id.clone()) else {
            return false;
        };
        let n = self.commands_of(&plugin).count();
        if n == 0 {
            return false;
        }
        let next = match self.cmd_cursor {
            None if delta > 0 => 0,
            None => return false,
            Some(at) => (i64::try_from(at).unwrap_or(0) + i64::from(delta))
                .clamp(0, i64::try_from(n - 1).unwrap_or(0)),
        };
        let next = usize::try_from(next).ok();
        if next == self.cmd_cursor {
            return false;
        }
        self.cmd_cursor = next;
        self.reveal = true;
        true
    }

    /// Scrolls the detail pane by `delta` lines (keys past the command
    /// rows, the wheel, pages); the frame clamps it to the content.
    fn scroll_detail(&mut self, delta: i32) {
        self.reveal = false;
        let next = i64::from(self.detail_scroll) + i64::from(delta);
        self.detail_scroll = u16::try_from(next.max(0)).unwrap_or(u16::MAX);
    }

    /// The views of plugin `id` that were refused, with why.
    pub(crate) fn refused_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a RefusedRow> {
        self.refused.iter().filter(move |v| v.plugin == id)
    }

    /// Asks the engine for the current plugin list.
    fn refresh(&mut self, cx: &mut ToolCx) {
        if let Some(engine) = cx.engine() {
            engine.plugins().list();
            // TV3: and the views they registered (said only if it is news).
            engine.plugin_views().refresh();
            self.requested = true;
        }
    }

    /// Replaces the list, keeping the selection on the same id when it can.
    fn apply_rows(&mut self, rows: Vec<PluginRow>) {
        let keep = self.selected_row().map(|r| r.id.clone());
        self.plugins = rows;
        self.selected = keep
            .and_then(|id| self.plugins.iter().position(|r| r.id == id))
            .unwrap_or_else(|| self.selected.min(self.plugins.len().saturating_sub(1)));
        if self.plugins.is_empty() {
            self.selected = 0;
        }
        self.detail_scroll = 0;
        let n = self.selected_access().len();
        self.access_cursor = self.access_cursor.filter(|c| *c < n);
    }

    /// Takes the access info of `rows` for the plugins listed (QA-2732),
    /// keeping the selection, the scroll and the cursors.
    fn apply_refusals(&mut self, rows: &[PluginRow]) {
        for row in &mut self.plugins {
            if let Some(fresh) = rows.iter().find(|r| r.id == row.id) {
                row.pkg.clone_from(&fresh.pkg);
            }
        }
        let n = self.selected_access().len();
        self.access_cursor = self.access_cursor.filter(|c| *c < n);
    }

    /// Moves the selection to row `i` (clamped).
    fn select(&mut self, i: usize) {
        if self.plugins.is_empty() {
            self.selected = 0;
        } else {
            self.selected = i.min(self.plugins.len() - 1);
        }
        self.detail_scroll = 0;
        self.cmd_cursor = None;
        self.access_cursor = None;
    }

    /// Moves the selection by `delta` rows.
    fn move_selection(&mut self, delta: i32) {
        let n = self.plugins.len();
        if n == 0 {
            return;
        }
        let cur = i64::try_from(self.selected).unwrap_or(0);
        let next = (cur + i64::from(delta)).clamp(0, i64::try_from(n - 1).unwrap_or(0));
        self.selected = usize::try_from(next).unwrap_or(0);
        self.detail_scroll = 0;
        self.cmd_cursor = None;
        self.access_cursor = None;
    }

    /// Records a hook's output in the activity log.
    fn push_activity(&mut self, activity: &PluginActivity) {
        // A host-performed fetch (PC7) is its own line.
        if activity.source == crate::engine::plugins::FETCH_SOURCE {
            if let Some(line) = activity.notes.first() {
                self.activity.push_back(ActivityEntry {
                    source: activity.source,
                    summary: crate::ui::escape::escaped_text(line),
                });
                while self.activity.len() > ACTIVITY_CAP {
                    self.activity.pop_front();
                }
            }
            return;
        }
        // A hook's flag (P0.3) names the hook, the finding and the history
        // row it was raised on (Go to id… opens it).
        if let (Some(hook), Some(row)) = (&activity.hook, activity.row) {
            // A script hook's fault (P0.5) has a note instead of a finding.
            let title = activity
                .findings
                .first()
                .map(|f| format!(" · {} · {}", f.severity.label(), f.title))
                .or_else(|| activity.notes.first().map(|n| format!(" · ! {n}")))
                .unwrap_or_default();
            self.activity.push_back(ActivityEntry {
                source: activity.source,
                summary: crate::ui::escape::escaped_text(&format!("{hook}{title} · #{}", row.0)),
            });
            while self.activity.len() > ACTIVITY_CAP {
                self.activity.pop_front();
            }
            return;
        }
        let mut parts = Vec::new();
        if !activity.notes.is_empty() {
            parts.push(count(activity.notes.len(), "note"));
        }
        if activity.annotations > 0 {
            parts.push(count(activity.annotations, "annotation"));
        }
        if !activity.findings.is_empty() {
            parts.push(count(activity.findings.len(), "finding"));
        }
        if parts.is_empty() {
            return;
        }
        self.activity.push_back(ActivityEntry {
            source: activity.source,
            summary: parts.join(" · "),
        });
        while self.activity.len() > ACTIVITY_CAP {
            self.activity.pop_front();
        }
    }

    /// What the engine last said of plugin settings and stores (PC2).
    pub(crate) fn stored(&self) -> &crate::engine::plugin_settings::SettingsUpdate {
        &self.stored
    }

    /// Asks before deleting what plugin `id` stored in `scope` (PC2,
    /// `docs/ux/settings.md` section 18.11). Cancel is the default. The
    /// stores are looked up by plugin id, never by the folded config key,
    /// so `a.b` never offers `a-b`'s data.
    fn ask_delete_store(
        &mut self,
        id: &str,
        scope: hexe_core::plugin::StoreScope,
        cx: &mut ToolCx,
    ) {
        use crate::ui::kit::form;
        use hexe_core::plugin::StoreScope;
        let say = |cx: &mut ToolCx, what: &str| {
            cx.toast(
                crate::tools::settings::plugin::plugin_toast(id, what),
                ToastLevel::Info,
            );
        };
        if scope == StoreScope::Project && !self.stored.project_open {
            say(cx, "no project open");
            return;
        }
        let store = self
            .stored
            .stores
            .iter()
            .find(|s| s.plugin == id && s.scope == scope && s.keys > 0);
        let problem = self
            .stored
            .store_problems
            .iter()
            .find(|s| s.plugin == id && s.scope == scope);
        let running = self
            .plugins
            .iter()
            .any(|r| r.id == id && r.state == "ENABLED");
        let word = scope.label();
        let who = form::chrome(id, 16);
        let (title, body, button) = match (store, problem) {
            // Another plugin's file: never deleted for this one, so not
            // offered (QA-2709).
            (_, Some(p)) if hexe_core::plugin::StoreProblem::is_foreign(&p.reason) => {
                say(cx, "another plugin's file · kept");
                return;
            }
            (_, Some(p)) => (
                format!("Delete unreadable {word} data of {}?", form::chrome(id, 20)),
                format!(
                    "store.json is not a store HEXE can read ({}). Deleting removes the \
                     file; the plugin starts with an empty store.",
                    form::chrome(&p.reason, 40)
                ),
                "Delete file",
            ),
            (Some(s), None) => (
                format!("Delete {word} data of {}?", form::chrome(id, 20)),
                format!(
                    "Removes the {} ({}) {who} stored for {}. {} This cannot be undone.",
                    render::keys_text(s.keys),
                    render::size_text(s.bytes),
                    if scope == StoreScope::Project {
                        "this project"
                    } else {
                        "all your projects"
                    },
                    if running {
                        "It sees an empty store at once."
                    } else {
                        "It starts with an empty store."
                    }
                ),
                "Delete data",
            ),
            (None, None) => {
                say(cx, "nothing stored");
                return;
            }
        };
        // As the §5.4 guards: Cancel the default, no letter confirms it,
        // the body wrapped (QA-2703, QA-2704).
        let mut d = crate::dialog::Dialog::confirm(
            ToolId::Extensions,
            title,
            vec![body],
            "Tab, Enter delete · Esc cancels".to_owned(),
            button,
            true,
        );
        d.paragraphs = true;
        d.selected = crate::dialog::Button::Cancel;
        d.accelerators = false;
        self.asked.ask(&d, (id.to_owned(), scope));
        cx.request(super::AppRequest::Confirm(Box::new(d)));
    }
    /// Runs an Extensions command through the engine, on the selected
    /// plugin. Every call returns at once: the engine answers with the
    /// list (or with why not, as a toast).
    fn command(&mut self, cmd: ExtensionsCmd, cx: &mut ToolCx) -> Handled {
        if cmd == ExtensionsCmd::CopyCommandKey {
            match self.cursor_command() {
                Some((plugin, command)) => {
                    cx.request(super::AppRequest::CopyCommandKey { plugin, command });
                }
                None => cx.toast(
                    "Copy keymap line · no plugin command here",
                    ToastLevel::Info,
                ),
            }
            return Handled::Yes;
        }
        match cmd {
            ExtensionsCmd::DeleteProjectStore | ExtensionsCmd::DeleteUserStore => {
                match self.selected_row().map(|r| r.id.clone()) {
                    Some(id) => self.ask_delete_store(&id, delete_scope(cmd), cx),
                    None => cx.toast(pick_a_plugin_for(cmd), ToastLevel::Info),
                }
                return Handled::Yes;
            }
            _ => {}
        }
        if cmd == ExtensionsCmd::Rescan {
            match cx.engine() {
                Some(engine) => {
                    engine.plugins().rescan();
                }
                None => cx.toast(
                    "Plugins unavailable · hexe is still starting",
                    ToastLevel::Warn,
                ),
            }
            return Handled::Yes;
        }
        if cmd == ExtensionsCmd::Load {
            match cx.engine() {
                Some(engine) => {
                    engine.plugins().load();
                    cx.toast("Loading plugins…", ToastLevel::Info);
                }
                None => cx.toast(
                    "Plugins unavailable · hexe is still starting",
                    ToastLevel::Warn,
                ),
            }
            return Handled::Yes;
        }
        match self.selected_row().map(|r| r.id.clone()) {
            Some(id) => self.command_on(cmd, &id, cx),
            None => cx.toast("No plugin selected", ToastLevel::Info),
        }
        Handled::Yes
    }

    /// Runs `cmd` on plugin `id`.
    fn command_on(&mut self, cmd: ExtensionsCmd, id: &str, cx: &mut ToolCx) {
        // PC6: a row that is not loaded is enabled from its folder or
        // file (asking first when it asks); access and autoload.
        if let Some(row) = self.plugins.iter().find(|r| r.id == id).cloned() {
            if self.access_command(cmd, &row, cx) {
                return;
            }
            if cmd == ExtensionsCmd::Enable && self.enable_unloaded(&row, cx) {
                return;
            }
            if matches!(row.state, "UNLOADED" | "INVALID")
                && matches!(
                    cmd,
                    ExtensionsCmd::Disable | ExtensionsCmd::Reload | ExtensionsCmd::Unload
                )
            {
                cx.toast(
                    crate::tools::settings::plugin::plugin_toast(id, "not loaded"),
                    ToastLevel::Info,
                );
                return;
            }
        }
        // A disabled plugin is enabled, not reloaded (a reload would
        // switch it on as a side effect): the menu row says the same.
        if cmd == ExtensionsCmd::Reload
            && self
                .plugins
                .iter()
                .any(|r| r.id == id && r.state == "DISABLED")
        {
            cx.toast(
                format!("Reload plugin: {RELOAD_DISABLED}"),
                ToastLevel::Info,
            );
            return;
        }
        let Some(engine) = cx.engine() else {
            cx.toast(
                "Plugins unavailable · hexe is still starting",
                ToastLevel::Warn,
            );
            return;
        };
        let id = id.to_owned();
        match cmd {
            ExtensionsCmd::Load => {
                engine.plugins().load();
            }
            ExtensionsCmd::Enable => {
                engine.plugins().enable(id);
            }
            ExtensionsCmd::Reload => {
                engine.plugins().reload(id);
            }
            ExtensionsCmd::Disable => {
                engine.plugins().disable(id);
            }
            ExtensionsCmd::Unload => {
                engine.plugins().unload(id);
            }
            // Asked about first, in `command`; copied there; PC6's above.
            ExtensionsCmd::DeleteProjectStore
            | ExtensionsCmd::DeleteUserStore
            | ExtensionsCmd::CopyCommandKey
            | ExtensionsCmd::ReviewAccess
            | ExtensionsCmd::Revoke
            | ExtensionsCmd::Autoload
            | ExtensionsCmd::Rescan
            | ExtensionsCmd::AccessRow(_) => {}
        }
    }

    /// Goes to the tab of view `n` of the selected plugin (TV5: a click
    /// or Enter on its row in the views block). Says so when the plugin
    /// has no views.
    fn go_to_view(&mut self, n: usize, cx: &mut ToolCx) -> Handled {
        let Some(plugin) = self.selected_row().map(|r| r.id.clone()) else {
            return Handled::No;
        };
        let view = self.views_of(&plugin).nth(n).map(|v| v.view.clone());
        match view {
            Some(view) => cx.request(super::AppRequest::ShowPluginView { plugin, view }),
            None => cx.toast("This plugin has no view to go to", ToastLevel::Info),
        }
        Handled::Yes
    }

    /// Moves the selection to plugin `id`, when it is listed.
    fn select_plugin(&mut self, id: &str) {
        if let Some(i) = self.plugins.iter().position(|r| r.id == id) {
            self.select(i);
        }
    }

    /// Row selection / detail scroll for the focused pane.
    fn navigate(&mut self, action: &Action) -> Handled {
        if self.panes.focus() != LIST {
            // PC3: arrows move over the selected plugin's command rows.
            let delta = match action {
                Action::ScrollUp | Action::Key(KeyChord { key: Key::Up, .. }) => Some(-1),
                Action::ScrollDown | Action::Key(KeyChord { key: Key::Down, .. }) => Some(1),
                _ => None,
            };
            if let Some(d) = delta {
                if !self.move_detail_cursor(d) {
                    // At either end of the rows (or with none): the pane
                    // scrolls, so the blocks below stay reachable.
                    self.scroll_detail(d);
                }
                return Handled::Yes;
            }
            let page = super::PAGE_LINES;
            return match action {
                Action::PageUp
                | Action::Key(KeyChord {
                    key: Key::PageUp, ..
                }) => {
                    self.scroll_detail(-page);
                    Handled::Yes
                }
                Action::PageDown
                | Action::Key(KeyChord {
                    key: Key::PageDown, ..
                }) => {
                    self.scroll_detail(page);
                    Handled::Yes
                }
                Action::ScrollTop => {
                    self.scroll_detail(-i32::from(u16::MAX));
                    Handled::Yes
                }
                Action::ScrollBottom => {
                    self.scroll_detail(i32::from(u16::MAX));
                    Handled::Yes
                }
                _ => handle_pane_navigation(&mut self.panes, action),
            };
        }
        match action {
            Action::ScrollUp => {
                self.move_selection(-1);
                Handled::Yes
            }
            Action::ScrollDown => {
                self.move_selection(1);
                Handled::Yes
            }
            Action::PageUp => {
                self.move_selection(-super::PAGE_LINES);
                Handled::Yes
            }
            Action::PageDown => {
                self.move_selection(super::PAGE_LINES);
                Handled::Yes
            }
            Action::ScrollTop => {
                self.select(0);
                Handled::Yes
            }
            Action::ScrollBottom => {
                self.select(usize::MAX);
                Handled::Yes
            }
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
                Key::Up => {
                    self.move_selection(-1);
                    Handled::Yes
                }
                Key::Down => {
                    self.move_selection(1);
                    Handled::Yes
                }
                _ => Handled::No,
            },
            _ => handle_pane_navigation(&mut self.panes, action),
        }
    }

    /// A click on a plugin row selects it.
    fn on_click(&mut self, at: &MouseAt, double: bool, cx: &mut ToolCx) -> Handled {
        if let Some(HitTarget::Row {
            pane: LIST, row, ..
        }) = &at.target
        {
            self.panes.set_focus(LIST);
            self.select(usize::try_from(*row).unwrap_or(usize::MAX));
            if double {
                // Double-click toggles the selected plugin.
                return self.toggle_selected(cx);
            }
            return Handled::Yes;
        }
        // TV5: a view's row in the detail pane goes to its tab.
        if let Some(HitTarget::Row {
            pane: DETAIL, row, ..
        }) = &at.target
        {
            self.panes.set_focus(DETAIL);
            return self.go_to_view(usize::try_from(*row).unwrap_or(usize::MAX), cx);
        }
        handle_pane_navigation(&mut self.panes, &Action::Click(at.clone()))
    }

    /// Enable a disabled/faulted plugin, or disable an enabled one.
    fn toggle_selected(&mut self, cx: &mut ToolCx) -> Handled {
        match self.selected_row().map(|r| r.state) {
            Some("ENABLED") => self.command(ExtensionsCmd::Disable, cx),
            Some(_) => self.command(ExtensionsCmd::Enable, cx),
            None => Handled::Yes,
        }
    }
}

/// `n thing` / `n things`.
fn count(n: usize, thing: &str) -> String {
    if n == 1 {
        format!("1 {thing}")
    } else {
        format!("{n} {thing}s")
    }
}

/// What the app knows about the Extensions tab: its title, keymap context,
/// `[layout.extensions]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::keymap::Context;
    use crate::shell::quick_menu::ShellCmd;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Pages,
            5,
            "Extensions",
            Action::Shell(ShellCmd::Extensions),
        ),
        PaletteEntry::new(
            GoList::App,
            0,
            "extensions",
            Action::Shell(ShellCmd::Extensions),
        ),
        PaletteEntry::new(
            GoList::Place,
            5,
            "Extensions",
            Action::SelectTab(ToolId::Extensions.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Extensions"),
        keymap_context: Some(Context::Extensions),
        layout_key: Cow::Borrowed("extensions"),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Extensions {
    fn id(&self) -> ToolId {
        ToolId::Extensions
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn palette_rows(&self) -> crate::tools::PaletteRows {
        self.access_palette_rows()
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the tab is drawn from its tree.
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if pane == LIST {
            vec![Context::List, Context::Extensions]
        } else {
            vec![Context::Extensions]
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::Plugins { request, result } => match result {
                Ok(PluginsReply::List(rows)) => {
                    self.apply_rows(rows.clone());
                    if let Some(said) = self.done(*request) {
                        cx.toast(said, ToastLevel::Info);
                    }
                    self.warn_refusals(cx);
                }
                // A busy plugin: the app says it, attributed like every
                // toast about a plugin (`◇ <plugin>: busy · still
                // starting`; it knows the theme's marker). A package
                // failure (PC6) is said by the app too.
                Err(PluginsFailure::Busy(_) | PluginsFailure::Package(_)) => {
                    self.failed(*request);
                }
                Err(e) => {
                    self.failed(*request);
                    cx.toast(format!("Plugins · {e}"), ToastLevel::Warn);
                }
            },
            EngineNotice::PluginsChanged(rows) => {
                self.apply_rows(rows.clone());
                self.warn_refusals(cx);
            }
            // PC6 (QA-2732): refusals counted while the plugin runs show
            // at once: only the access info changes, nothing moves.
            EngineNotice::PluginRefusals(rows) => {
                self.apply_refusals(rows);
                self.warn_refusals(cx);
            }
            EngineNotice::PluginActivity(activity) => self.push_activity(activity),
            EngineNotice::HookFlagsDropped(n) => self.flags_dropped = *n,
            // PC2: settings sections and stored data, for the detail.
            EngineNotice::PluginSettings(update) => self.stored = (**update).clone(),
            EngineNotice::PluginStoreDeleted {
                plugin: id,
                scope,
                result,
                ..
            } => {
                let (what, level) = match result {
                    Ok(()) => (
                        format!("{} data deleted", scope.label()),
                        ToastLevel::Success,
                    ),
                    Err(why) => (
                        crate::ui::ellipsize(&format!("not deleted · {why}"), 30),
                        ToastLevel::Error,
                    ),
                };
                cx.toast(
                    crate::tools::settings::plugin::plugin_toast(id, &what),
                    level,
                );
            }
            EngineNotice::PluginCommands(update) => {
                self.commands = (**update).clone();
                let n = self
                    .selected_row()
                    .map_or(0, |r| self.commands_of(&r.id).count());
                self.cmd_cursor = self.cmd_cursor.filter(|c| *c < n);
            }
            EngineNotice::PluginViews(update) => {
                self.views = update.views.clone();
                self.refused = update.refused.clone();
                // Nothing is kept about a view that is gone.
                self.labels.retain(|(p, v, _)| {
                    update.views.iter().any(|r| r.plugin == *p && r.view == *v)
                });
            }
            // TV4: what a view's actions are called, for the keys block.
            EngineNotice::PluginView {
                plugin,
                view,
                model: crate::engine::plugin_views::ViewUpdate::Model(model),
                ..
            } => {
                let labels: Vec<(String, String)> = model
                    .actions
                    .iter()
                    .map(|a| {
                        let label = crate::tools::plugin_tab::clean_label(&a.label, 64);
                        let label = if label.is_empty() {
                            a.id.as_str().to_owned()
                        } else {
                            label
                        };
                        (a.id.as_str().to_owned(), label)
                    })
                    .collect();
                self.labels.retain(|(p, v, _)| !(p == plugin && v == view));
                if self
                    .views
                    .iter()
                    .any(|r| r.plugin == *plugin && r.view == *view)
                {
                    self.labels.push((plugin.clone(), view.clone(), labels));
                }
            }
            _ => {}
        }
    }

    fn receive(&mut self, request: &super::AppRequest, cx: &mut ToolCx) -> bool {
        match request {
            // TV5: a command on a plugin named by its tab (or by the app,
            // for the tab on screen): its row is selected, so the user
            // who comes here finds it.
            super::AppRequest::ExtensionsPlugin { cmd, plugin } => {
                self.select_plugin(plugin);
                match cmd {
                    // Asked about first, as from the list.
                    ExtensionsCmd::DeleteProjectStore | ExtensionsCmd::DeleteUserStore => {
                        self.ask_delete_store(plugin, delete_scope(*cmd), cx);
                    }
                    _ => self.command_on(*cmd, plugin, cx),
                }
                true
            }
            _ => false,
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        match action {
            Action::Extensions(cmd) => self.command(*cmd, cx),
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            // PC3: in the detail pane, Enter runs the command under the
            // cursor (the one route every command takes).
            // PC6: Enter presses the button of the access row under the
            // cursor.
            Action::Confirm if self.panes.focus() == DETAIL && self.access_cursor.is_some() => {
                if let Some(row) = self.selected_row().cloned() {
                    self.press_access(&row, cx);
                }
                Handled::Yes
            }
            Action::Confirm if self.panes.focus() == DETAIL && self.cmd_cursor.is_some() => {
                if let Some((plugin, command)) = self.cursor_command() {
                    cx.request(super::AppRequest::RunPluginCommand { plugin, command });
                }
                Handled::Yes
            }
            // TV5: Enter goes to the selected plugin's (first) view.
            Action::Confirm if self.selected_row().is_some() => self.go_to_view(0, cx),
            Action::Click(at) => self.on_click(at, false, cx),
            Action::DoubleClick(at) => self.on_click(at, true, cx),
            Action::TripleClick(at) => self.on_click(at, false, cx),
            _ => self.navigate(action),
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        let bar = crate::ui::kit::scrollbar::asked(wheel);
        if let (LIST, Some((to, view))) = (pane, bar) {
            // A3: the list shows the rows that end at its selection, so its
            // bar moves the selection.
            let n = self.plugins.len();
            let sel = crate::ui::kit::scrollbar::select_for(self.selected, to, view, n);
            let by = i64::try_from(sel).unwrap_or(0) - i64::try_from(self.selected).unwrap_or(0);
            if by != 0 {
                self.move_selection(i32::try_from(by).unwrap_or(0));
            }
        } else if pane == LIST {
            self.move_selection(delta.signum());
        } else {
            // The wheel always scrolls the pane, never the cursor (PC3
            // review U1).
            let _ = wheel;
            self.scroll_detail(delta);
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        // The offset the frame drew (clamped to the content, moved to
        // show the cursor's row) becomes the stored one, so the next key
        // or wheel step starts from what is on screen.
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (render::SCROLL_NOTE, crate::hit::LayoutNote::Area(r)) => {
                    self.detail_scroll = r.y;
                    self.reveal = false;
                }
                (render::ROWS_NOTE, crate::hit::LayoutNote::Area(r)) => self.list_rows = r.height,
                _ => {}
            }
        }
        // The Details buttons this frame placed, for the dispatcher's tree.
        // (At most `MAX_CONTROLS`: a Details pane never draws that many.)
        let placed: std::collections::HashSet<_> =
            hits.layout().iter().map(|(_, n, _)| *n).collect();
        self.controls = (0..tree::MAX_CONTROLS)
            .map(tree::Ids::control)
            .filter(|id| placed.contains(id))
            .filter_map(|id| match hits.lower(&HitTarget::Node(id)) {
                HitTarget::Button(a) => Some((**a).clone()),
                _ => None,
            })
            .collect();
        false
    }

    /// A right press on a command row puts the detail cursor on it, so
    /// the menu's `Copy keymap line` copies that command (QA-2717, §12.9
    /// "right-click the row"); elsewhere the cursor stays.
    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        let Some(HitTarget::Button(action)) = &at.target else {
            return;
        };
        let Action::PluginCommand { plugin, command } = &**action else {
            return;
        };
        if self.selected_row().map(|r| r.id.as_str()) != Some(plugin.as_str()) {
            return;
        }
        let at = self.commands_of(plugin).position(|c| &c.id == command);
        if let Some(n) = at {
            self.panes.set_focus(DETAIL);
            self.cmd_cursor = Some(n);
            self.reveal = true;
        }
    }

    fn context_menu(&self, target: &MenuTarget) -> Option<Menu> {
        // Keyboard menu anchors at the selection; a pointer menu at the row
        // under it (the app has already moved the selection there).
        let _ = target;
        let mut entries: Vec<Entry> =
            vec![Item::new(Action::Extensions(ExtensionsCmd::Load)).into()];
        if self.selected_row().is_some_and(|r| r.state == "INVALID") {
            // PC6 §13.3: never loadable.
            entries.push(Entry::Separator);
            entries.push(
                Item::new(Action::Extensions(ExtensionsCmd::Enable))
                    .enabled_if(false, "invalid manifest")
                    .into(),
            );
            return Some(Menu::new(entries));
        }
        if let Some(row) = self.selected_row().filter(|r| r.state == "UNLOADED") {
            // PC6 §13.11: a row that is not loaded is enabled (asking
            // first when it asks); nothing else runs on it.
            entries.push(Entry::Separator);
            let asks = row.pkg.as_deref().is_some_and(|p| p.asks());
            let mut enable = Item::new(Action::Extensions(ExtensionsCmd::Enable));
            if asks {
                enable = enable.label("Enable…");
            }
            entries.push(enable.into());
            if row.pkg.as_deref().is_some_and(|p| p.is_directory()) {
                entries.push(
                    Item::new(Action::Extensions(ExtensionsCmd::Autoload))
                        .label("Autoload on")
                        .enabled_if(false, "enable it first")
                        .into(),
                );
            }
            return Some(Menu::new(entries));
        }
        if let Some(row) = self.selected_row() {
            entries.push(Entry::Separator);
            let enabled = row.state == "ENABLED";
            // Its `register` has not returned: only an unload is taken.
            let loading = row.state == "LOADING";
            let (on, why_on) = match (loading, enabled) {
                (true, _) => (false, "still starting"),
                (false, true) => (false, "already enabled"),
                (false, false) => (true, ""),
            };
            entries.push(
                Item::new(Action::Extensions(ExtensionsCmd::Enable))
                    .enabled_if(on, why_on)
                    .into(),
            );
            entries.push(
                Item::new(Action::Extensions(ExtensionsCmd::Disable))
                    .enabled_if(
                        enabled,
                        if loading {
                            "still starting"
                        } else {
                            "not enabled"
                        },
                    )
                    .into(),
            );
            // A reload registers the plugin again (a script is read again
            // from its file, which the row's note says); a disabled one
            // is enabled first.
            let (reload, why_reload) = match row.state {
                "LOADING" => (false, "still starting"),
                "DISABLED" => (false, RELOAD_DISABLED),
                _ => (true, ""),
            };
            // The note only on an enabled row: on a disabled one a note
            // replaces the short reason (`menu::Item::note`), and the row
            // must say why it is disabled.
            let mut reload_item = Item::new(Action::Extensions(ExtensionsCmd::Reload));
            if reload {
                reload_item = reload_item.note(RELOAD_NOTE);
            }
            entries.push(reload_item.enabled_if(reload, why_reload).into());
            entries.push(Item::new(Action::Extensions(ExtensionsCmd::Unload)).into());
            // PC3: the keymap lines of the command under the cursor (or
            // the first one), for `keymap.toml`.
            if self.commands_of(&row.id).next().is_some() {
                entries.push(Item::new(Action::Extensions(ExtensionsCmd::CopyCommandKey)).into());
            }
            // PC6 §13.11: access and autoload of a directory plugin.
            if let Some(pkg) = row.pkg.as_deref().filter(|p| p.is_directory()) {
                let rows = access::access_rows(row);
                if rows.iter().any(|r| r.1 == access::AccessState::Refused) {
                    entries.push(Item::new(Action::Extensions(ExtensionsCmd::ReviewAccess)).into());
                }
                for (n, (cap, _)) in rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.1 == access::AccessState::Granted)
                    .take(8)
                {
                    let n = u8::try_from(n).unwrap_or(u8::MAX);
                    entries.push(
                        Item::new(Action::Extensions(ExtensionsCmd::AccessRow(n)))
                            .label(format!("Revoke {cap}"))
                            .into(),
                    );
                }
                let (label, ok, why) = if pkg.autoload {
                    ("Autoload off", true, "")
                } else if !enabled {
                    ("Autoload on", false, "enable it first")
                } else if pkg.changed_since_load() {
                    ("Autoload on", false, "reload to review first")
                } else {
                    ("Autoload on", true, "")
                };
                entries.push(
                    Item::new(Action::Extensions(ExtensionsCmd::Autoload))
                        .label(label)
                        .enabled_if(ok, why)
                        .into(),
                );
            }
        }
        Some(Menu::new(entries))
    }

    fn hints(&self) -> &'static [Hint] {
        const LIST_HINTS: &[Hint] = &[
            Hint::new(Action::Extensions(ExtensionsCmd::Load), "load"),
            Hint::new(Action::Extensions(ExtensionsCmd::Enable), "enable"),
            Hint::new(Action::Extensions(ExtensionsCmd::Unload), "unload"),
        ];
        if self.panes.focus() == LIST {
            LIST_HINTS
        } else {
            &[]
        }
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

impl crate::tools::Modal for Extensions {
    fn on_dialog(&mut self, id: crate::dialog::DialogId, confirmed: bool, cx: &mut ToolCx) {
        if let Some((plugin, scope)) = self.asked.answer(id) {
            if !confirmed {
                return;
            }
            match cx.engine() {
                Some(engine) => {
                    engine.plugin_settings().delete_store(plugin, scope);
                }
                None => cx.toast(
                    crate::tools::settings::plugin::plugin_toast(&plugin, "not deleted"),
                    ToastLevel::Warn,
                ),
            }
        }
    }
}

impl crate::tools::Lifecycle for Extensions {
    fn on_attach(&mut self, cx: &mut ToolCx) {
        self.refresh(cx);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        if !self.requested {
            self.refresh(cx);
        }
    }
}
