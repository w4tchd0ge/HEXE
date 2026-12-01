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

pub mod actions;
mod render;

#[cfg(test)]
mod tests;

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
    }

    /// Moves the selection to row `i` (clamped).
    fn select(&mut self, i: usize) {
        if self.plugins.is_empty() {
            self.selected = 0;
        } else {
            self.selected = i.min(self.plugins.len() - 1);
        }
        self.detail_scroll = 0;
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
    }

    /// Records a hook's output in the activity log.
    fn push_activity(&mut self, activity: &PluginActivity) {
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

    /// Runs an Extensions command through the engine, on the selected
    /// plugin. Every call returns at once: the engine answers with the
    /// list (or with why not, as a toast).
    fn command(&mut self, cmd: ExtensionsCmd, cx: &mut ToolCx) -> Handled {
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
            return handle_pane_navigation(&mut self.panes, action);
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
        bench: false,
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

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if pane == LIST {
            vec![Context::List, Context::Extensions]
        } else {
            vec![Context::Extensions]
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::Plugins { result, .. } => match result {
                Ok(PluginsReply::List(rows)) => self.apply_rows(rows.clone()),
                // A busy plugin: the app says it, attributed like every
                // toast about a plugin (`◇ <plugin>: busy · still
                // starting`; it knows the theme's marker).
                Err(PluginsFailure::Busy(_)) => {}
                Err(e) => cx.toast(format!("Plugins · {e}"), ToastLevel::Warn),
            },
            EngineNotice::PluginsChanged(rows) => self.apply_rows(rows.clone()),
            EngineNotice::PluginActivity(activity) => self.push_activity(activity),
            EngineNotice::HookFlagsDropped(n) => self.flags_dropped = *n,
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
                self.command_on(*cmd, plugin, cx);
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
            // TV5: Enter goes to the selected plugin's (first) view.
            Action::Confirm if self.selected_row().is_some() => self.go_to_view(0, cx),
            Action::Click(at) => self.on_click(at, false, cx),
            Action::DoubleClick(at) => self.on_click(at, true, cx),
            Action::TripleClick(at) => self.on_click(at, false, cx),
            _ => self.navigate(action),
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if pane == LIST {
            self.move_selection(delta.signum());
        } else {
            let _ = wheel;
            let next = i64::from(self.detail_scroll) + i64::from(delta);
            self.detail_scroll = u16::try_from(next.max(0)).unwrap_or(u16::MAX);
        }
    }

    fn context_menu(&self, target: &MenuTarget) -> Option<Menu> {
        // Keyboard menu anchors at the selection; a pointer menu at the row
        // under it (the app has already moved the selection there).
        let _ = target;
        let mut entries: Vec<Entry> =
            vec![Item::new(Action::Extensions(ExtensionsCmd::Load)).into()];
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
