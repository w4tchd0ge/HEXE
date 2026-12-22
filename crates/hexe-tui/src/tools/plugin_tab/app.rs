//! Plugin tabs in the app (TV3, TV4): the tab registry follows the
//! engine's set of plugin views ([`EngineNotice::PluginViews`]), the
//! app's lists of places gain a row per plugin tab, each tab's keymap
//! context is registered with the keymap, and what a view asks hexe to do
//! in its answer to a user event ([`EngineNotice::PluginViewEffects`]) is
//! carried out here, through the paths hexe's own actions use.
//!
//! [`EngineNotice::PluginViews`]: crate::engine::EngineNotice::PluginViews
//! [`EngineNotice::PluginViewEffects`]: crate::engine::EngineNotice::PluginViewEffects

use std::borrow::Cow;

use hexe_core::plugin::ViewEffect;

use super::AppState;
use crate::engine::plugin_views::{ViewRow, ViewUpdate, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::toast::ToastLevel;
use crate::tools::plugin_tab::{self, PluginTab, PLUGIN_CELLS};
use crate::tools::tab::{TabId, TabKey};
use crate::tools::{AppRequest, ToolCx, ToolId, ToolView};

/// A plugin tab as the menus list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginPlace {
    /// The tab.
    pub id: TabId,
    /// Its cleaned title.
    pub title: String,
    /// The plugin that owns it.
    pub plugin: String,
    /// The plugin's id for the view (the tab key's second half).
    pub view: String,
    /// The lens whose view switcher lists it too, when its view asks for
    /// one that exists (TV5).
    pub lens: Option<crate::shell::lens::Lens>,
}

impl AppState {
    /// The built-in tool whose tab is active; `None` while a plugin tab is
    /// (it has no [`ToolId`] of its own, and must not be taken for the one
    /// its view answers with).
    pub(crate) fn active_builtin(&self) -> Option<ToolId> {
        self.tools.builtin_id(self.active)
    }

    /// The registered plugin tabs, in tab-bar order.
    pub(crate) fn plugin_places(&self) -> Vec<PluginPlace> {
        self.tools
            .plugin_entries()
            .filter_map(|e| match e.key() {
                TabKey::Plugin { plugin, view } => Some(PluginPlace {
                    id: e.id(),
                    title: e.desc.title.to_string(),
                    plugin: plugin.clone(),
                    view: view.clone(),
                    lens: e.view.plugin_tab().and_then(PluginTab::lens),
                }),
                TabKey::Builtin(_) => None,
            })
            .collect()
    }

    /// The items a lens's view switcher gains (TV5, `plugin-views.md`
    /// section 7): one `◇ Title` per plugin tab whose view asks for
    /// `lens`, in tab order, after the lens's own views. A press runs the
    /// tab's one `Go to <Title>` action, so keymap, palette and switcher
    /// share a route. The item is never the active one: on the plugin tab
    /// the context line is the tab's own.
    pub(crate) fn hinted_views(
        &self,
        lens: crate::shell::lens::Lens,
    ) -> Vec<crate::shell::context_line::Item> {
        let marker = plugin_tab::marker(&self.theme);
        self.plugin_places()
            .into_iter()
            .filter(|p| p.lens == Some(lens))
            .map(|p| {
                crate::shell::context_line::Item::view(
                    format!(
                        "{marker} {}",
                        crate::ui::ellipsize(&p.title, plugin_tab::TITLE_CELLS)
                    ),
                    false,
                    crate::action::Action::SelectTab(p.id),
                )
            })
            .collect()
    }

    /// The palette's runtime rows: one `Go to <Title>` per plugin tab,
    /// under `Plugin · <plugin>` so a search for the plugin's id finds it,
    /// and, while a plugin tab is the one on screen, one row per action of
    /// its view (TV4). A row that cannot run says why and, chosen anyway,
    /// only says it again.
    pub(crate) fn plugin_palette_rows(&self) -> Vec<(crate::action::Action, String)> {
        let marker = plugin_tab::marker(&self.theme);
        let mut rows: Vec<(crate::action::Action, String)> = self
            .plugin_places()
            .into_iter()
            .map(|p| {
                let label = format!(
                    "{marker} Plugin · {}: Go to {}",
                    plugin_tab::clean_title(&p.plugin, 64),
                    p.title
                );
                (crate::action::Action::SelectTab(p.id), label)
            })
            .collect();
        if let Some(tab) = self.active_plugin_tab() {
            let plugin = plugin_tab::clean_title(tab.plugin(), 64);
            for a in tab.actions() {
                let Some(action) = tab.run_action(&a.id) else {
                    continue;
                };
                let label = match &a.blocked {
                    Some(reason) => format!(
                        "{marker} Plugin · {plugin}: {} (unavailable · {reason})",
                        a.label
                    ),
                    None => format!("{marker} Plugin · {plugin}: {}", a.label),
                };
                rows.push((action, label));
            }
            // ST6.4: the selected row's own actions (a `Rows` pane).
            for (action, a) in tab.selected_row_actions() {
                let label = match &a.blocked {
                    Some(reason) => format!(
                        "{marker} Plugin · {plugin}: {} on the row (unavailable · {reason})",
                        a.label
                    ),
                    None => format!("{marker} Plugin · {plugin}: {} on the row", a.label),
                };
                rows.push((action, label));
            }
        }
        rows
    }

    /// The plugin view tab `id` shows, if it is a plugin tab.
    pub(crate) fn plugin_tab(&self, id: TabId) -> Option<&PluginTab> {
        self.tools.view(id).and_then(|v| v.plugin_tab())
    }

    /// Tells the plugin tab on screen which marker the theme draws (`◇`,
    /// or `~` in plain glyphs), before it handles an action: its toasts
    /// and menu headings are built where no theme is at hand.
    pub(crate) fn sync_plugin_marker(&mut self) {
        let plain = self.theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
        let active = self.active;
        if let Some(tab) = self.tools.view_mut(active).and_then(|v| v.plugin_tab_mut()) {
            tab.set_plain_glyphs(plain);
        }
    }

    /// Goes to the tab of `plugin`'s `view`: the one route a click or
    /// Enter on a view's row in Extensions takes (`Go to <Title>`). With
    /// no such tab (the plugin is disabled or still loading) it says so,
    /// attributed.
    pub(crate) fn show_plugin_view(&mut self, plugin: &str, view: &str) {
        match self.plugin_view_tab(plugin, view) {
            Some(id) => self.select_tool(id),
            None => {
                let text = plugin_tab::attributed(
                    plugin_tab::marker(&self.theme),
                    plugin,
                    Some(&crate::ui::escape::escaped_text(view)),
                    "· plugin not enabled",
                );
                self.toast(text, ToastLevel::Info);
            }
        }
    }

    /// An Extensions command from outside the Extensions tab (the
    /// palette, a key, a menu; TV5). `Load plugins` runs where the user
    /// is. The others only ever act on a plugin the user can see: on a
    /// plugin tab the plugin that **owns the tab**; on the Extensions tab
    /// its selected row; from any other tab nothing runs (QA-2585: the
    /// row selected in Extensions is not on screen there): Extensions is
    /// shown, its selection untouched, and a toast says to pick the
    /// plugin there.
    pub(crate) fn extensions_action(
        &mut self,
        cmd: crate::tools::extensions::actions::ExtensionsCmd,
    ) {
        use crate::tools::extensions::actions::ExtensionsCmd;
        let action = crate::action::Action::Extensions(cmd);
        // PC3: the keymap line of the command selected in Extensions.
        if matches!(
            cmd,
            ExtensionsCmd::Load | ExtensionsCmd::CopyCommandKey | ExtensionsCmd::Rescan
        ) {
            self.run_in(ToolId::Extensions, &action);
            return;
        }
        let Some(plugin) = self.active_plugin_tab().map(|t| t.plugin().to_owned()) else {
            if self.active_builtin() == Some(ToolId::Extensions) {
                self.run_in(ToolId::Extensions, &action);
                return;
            }
            self.select_tool(ToolId::Extensions.tab());
            let say = match cmd {
                ExtensionsCmd::DeleteProjectStore | ExtensionsCmd::DeleteUserStore => {
                    crate::tools::extensions::pick_a_plugin_for(cmd)
                }
                _ => format!(
                    "{}: {}",
                    action.title(),
                    crate::tools::extensions::PICK_A_PLUGIN
                ),
            };
            self.toast(say, ToastLevel::Info);
            return;
        };
        match cmd {
            ExtensionsCmd::Disable => self.plugin_closing = Some((plugin.clone(), "disabled")),
            ExtensionsCmd::Unload => self.plugin_closing = Some((plugin.clone(), "unloaded")),
            _ => {}
        }
        self.run_requests(vec![AppRequest::ExtensionsPlugin { cmd, plugin }], 0);
    }

    /// The plugin tab on screen, if the active tab is one.
    pub(crate) fn active_plugin_tab(&self) -> Option<&PluginTab> {
        self.plugin_tab(self.active)
    }

    /// The tab of `plugin`'s `view`, if it is registered.
    fn plugin_view_tab(&self, plugin: &str, view: &str) -> Option<TabId> {
        let key = TabKey::plugin(plugin, view).ok()?;
        self.tools.by_key(&key)
    }

    /// What the help overlay says about the plugin tab on screen
    /// (`docs/ux/plugin-views.md` section 5.5): its actions with their
    /// live keys, the keys that were suggested and lost, and the way to
    /// the actions menu. `None` while no plugin tab is active.
    pub(crate) fn plugin_help(&self) -> Option<crate::help::PluginHelp> {
        use crate::keymap::plugin::{KeyOrigin, LostWhy};
        let tab = self.active_plugin_tab()?;
        let labels = self.labeler();
        let chain = self.tool_chain();
        let keys = tab
            .keymap_context()
            .and_then(|c| self.keymap.plugin_keys(c));
        let mut rows = Vec::new();
        // Whose keys these are, once: a suggestion is the plugin's, and
        // the user's own binding wins over it.
        if keys.is_some_and(|k| {
            !k.lost.is_empty() || k.bound.iter().any(|b| b.origin == KeyOrigin::Suggested)
        }) {
            rows.push(crate::help::PluginHelpRow {
                title: "Keys here are the plugin's suggestions · yours win".to_owned(),
                ..Default::default()
            });
        }
        for a in tab.actions() {
            let action = tab.run_action(&a.id)?;
            let chords = labels.chords(&action, &chain);
            let shown: Vec<String> = chords.iter().map(|c| labels.full(c)).collect();
            let suggested = keys.and_then(|k| k.origin(&a.id)) == Some(KeyOrigin::Suggested);
            rows.push(crate::help::PluginHelpRow {
                title: a.label.clone(),
                aside: match (shown.is_empty(), suggested) {
                    (true, _) => Some("no key · its button, the actions menu".to_owned()),
                    (false, true) => Some("suggested".to_owned()),
                    (false, false) => None,
                },
                keys: shown,
                ..Default::default()
            });
        }
        // The keys that were asked for and are not live: never silent.
        for lost in keys.into_iter().flat_map(|k| k.lost.iter()) {
            let label = tab
                .actions()
                .into_iter()
                .find(|a| a.id == lost.action)
                .map_or_else(|| lost.action.clone(), |a| a.label);
            let key = lost.chord.map_or_else(
                || crate::ui::escape::escaped_text(&lost.key),
                |c| labels.full(&c),
            );
            // The key is in the row's words, never in the key column:
            // there it would read as bound.
            let why = match &lost.why {
                LostWhy::UsedBy { title, .. } => format!("{key} taken by {title}"),
                LostWhy::UsedByAction(other) => format!("{key} taken by {other}"),
                LostWhy::BadChord => format!("{key} is not a key"),
            };
            rows.push(crate::help::PluginHelpRow {
                title: format!("{label} · {why}"),
                ..Default::default()
            });
        }
        let open = crate::action::Action::PluginViewActions;
        rows.push(crate::help::PluginHelpRow {
            title: "List the view's actions".to_owned(),
            keys: labels
                .chords(&open, &chain)
                .iter()
                .map(|c| labels.full(c))
                .collect(),
            aside: Some("the [ ⋯ ] button · the palette".to_owned()),
            ..Default::default()
        });
        Some(crate::help::PluginHelp {
            heading: format!(
                "{} {} · {}",
                plugin_tab::marker(&self.theme),
                crate::ui::ellipsize(&plugin_tab::clean_title(tab.plugin(), 64), PLUGIN_CELLS),
                self.tools
                    .get(self.active)
                    .map(|e| e.desc.title.to_string())
                    .unwrap_or_default()
            ),
            rows,
        })
    }

    /// TV4: what a notice about a plugin view asks of the app, before the
    /// tabs hear it. A model tells the keymap which actions the view has
    /// (what a user binding is measured against); an answer's effects are
    /// carried out; an event the engine could not queue is said.
    pub(super) fn plugin_view_notice(&mut self, notice: &EngineNotice) {
        match notice {
            // A lifecycle request that was not carried out. A busy plugin
            // is said here, attributed like every toast about a plugin
            // (the Extensions tab, which hears the notice too, has no
            // theme to read the marker from). The tab it was to close
            // stays, so the reason kept for its closing toast is dropped
            // (QA-2585: a later, unrelated close said `disabled`).
            EngineNotice::Plugins {
                result: Err(failure),
                ..
            } => match failure {
                crate::engine::plugins::PluginsFailure::Busy(plugin) => {
                    if self
                        .plugin_closing
                        .as_ref()
                        .is_some_and(|(p, _)| p == plugin)
                    {
                        self.plugin_closing = None;
                    }
                    let text = plugin_tab::attributed(
                        plugin_tab::marker(&self.theme),
                        plugin,
                        None,
                        "busy · still starting",
                    );
                    self.toast(text, ToastLevel::Warn);
                }
                crate::engine::plugins::PluginsFailure::Other(_) => self.plugin_closing = None,
                // PC6: a directory plugin's enable, grant, revoke or
                // autoload; the consent dialog may be waiting on it.
                crate::engine::plugins::PluginsFailure::Package(f) => {
                    self.plugin_closing = None;
                    let f = (**f).clone();
                    self.plugin_package_failure(f);
                }
            },
            EngineNotice::PluginView {
                plugin,
                view,
                model: ViewUpdate::Model(model),
                ..
            } => {
                let ctx = self
                    .plugin_view_tab(plugin, view)
                    .and_then(|id| self.plugin_tab(id))
                    .and_then(PluginTab::keymap_context);
                if let Some(ctx) = ctx {
                    let ids = model
                        .actions
                        .iter()
                        .map(|a| a.id.as_str().to_owned())
                        .collect();
                    if self.keymap.set_plugin_actions(ctx, ids) {
                        self.dirty = true;
                    }
                }
            }
            EngineNotice::PluginViewEffects {
                plugin,
                view,
                effects,
                ..
            } => self.run_view_effects(plugin, view, effects),
            EngineNotice::PluginViewDropped { plugin, view, .. } => {
                // Said only to the user who is looking at that view.
                if self.plugin_view_tab(plugin, view) == Some(self.active) {
                    let text = plugin_tab::attributed(
                        plugin_tab::marker(&self.theme),
                        plugin,
                        None,
                        "busy · not run, try again",
                    );
                    self.toast(text, ToastLevel::Warn);
                }
            }
            _ => {}
        }
    }

    /// Carries out what `view` of `plugin` asked for in its answer to a
    /// user event, through the paths hexe's own actions use: a preloaded
    /// Recast tab (never sent, rule 9), the exchange opened where
    /// exchanges are read, a finding draft in the Extensions activity
    /// log, a toast that says which plugin speaks. Only for the tab on
    /// screen: hexe does not act for a view the user is not looking at.
    /// One Recast tab and one exchange per answer; the rest of those are
    /// dropped.
    fn run_view_effects(&mut self, plugin: &str, view: &str, effects: &[ViewEffect]) {
        let Some(id) = self.plugin_view_tab(plugin, view) else {
            return;
        };
        if id != self.active {
            tracing::debug!(
                plugin,
                view,
                "effects of a plugin view not on screen dropped"
            );
            return;
        }
        self.carry_out_effects(plugin, effects);
    }

    /// Carries out `effects` a plugin asked for in its answer to something
    /// the user did (a view's event, PC3: a command), through the paths
    /// hexe's own actions use: a preloaded Recast tab (never sent, rule
    /// 9), the exchange opened where exchanges are read, a finding draft
    /// in the Extensions activity log, a toast that says which plugin
    /// speaks. One Recast tab and one exchange per answer.
    pub(crate) fn carry_out_effects(&mut self, plugin: &str, effects: &[ViewEffect]) {
        let marker = plugin_tab::marker(&self.theme);
        // Every toast about a plugin starts with the marker and its id:
        // a plugin cannot post one that reads as hexe's own.
        let attributed = |text: &str| plugin_tab::notice(marker, plugin, text);
        let mut requests = Vec::new();
        let (mut recast, mut exchange) = (false, false);
        for effect in effects.iter().take(hexe_core::plugin::view::MAX_EFFECTS) {
            match effect {
                ViewEffect::SendToRecast(r) if !recast && r.is_valid() => {
                    recast = true;
                    let scheme = if r.tls {
                        hexe_core::net::Scheme::Https
                    } else {
                        hexe_core::net::Scheme::Http
                    };
                    requests.push(AppRequest::SendToRecast {
                        request: hexe_core::http::HttpMessage::request(r.request.clone()),
                        target: hexe_core::net::Target::new(scheme, r.host.clone(), r.port),
                    });
                }
                ViewEffect::OpenExchange(row) if !exchange => {
                    exchange = true;
                    requests.push(AppRequest::ShowInTraffic {
                        id: *row,
                        filter: None,
                        mark: None,
                    });
                }
                ViewEffect::EmitFinding(finding) => {
                    self.plugin_view_finding(finding);
                    // Only hexe's own words are a template: the plugin's
                    // title is never read for `{action.id}` or `{value}`
                    // placeholders (QA-2550).
                    let text = attributed(&format!("finding draft · {}", finding.title));
                    let key = self.fill_toast_keys("{extensions.show}");
                    let text = if key.is_empty() || key == "(unbound)" {
                        text
                    } else {
                        format!("{text} · {key}")
                    };
                    requests.push(AppRequest::Toast(text, ToastLevel::Info));
                }
                ViewEffect::Notify(text) => {
                    requests.push(AppRequest::Toast(attributed(text), ToastLevel::Info));
                }
                // A second Recast tab or exchange, or an effect a newer
                // core adds: not carried out.
                _ => {}
            }
        }
        // A fresh chain: depth 0 (QA-2531: never a tab's slot).
        self.run_requests(requests, 0);
    }

    /// Hands a finding draft a plugin view raised to the Extensions
    /// activity log: the path a passive check's findings take. A draft is
    /// the user's to promote; nothing is written to the findings store.
    fn plugin_view_finding(&mut self, finding: &hexe_core::plugin::PluginFinding) {
        let activity = crate::engine::plugins::PluginActivity {
            source: "view",
            notes: Vec::new(),
            annotations: 0,
            findings: vec![finding.clone()],
            hook: None,
            row: None,
        };
        let notice = EngineNotice::PluginActivity(Box::new(activity));
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(ext) = self.tools.view_mut(ToolId::Extensions.tab()) {
            ext.on_engine(&notice, &mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
    }

    /// Makes the registered plugin tabs the views `update` lists: a view
    /// that is new gets a tab (after the built-ins, in the order the
    /// engine lists them), a view that is gone loses its tab, and a view
    /// whose declaration changed gets a new tab under the same key. A tab
    /// that was active when it went hands over to Extensions through the
    /// ordinary hide and show; one replaced under the same key keeps the
    /// focus.
    pub(super) fn sync_plugin_tabs(&mut self, update: &ViewsUpdate) {
        let wanted: Vec<(TabKey, &ViewRow)> = update
            .views
            .iter()
            .filter_map(|row| match TabKey::plugin(&row.plugin, &row.view) {
                Ok(key) => Some((key, row)),
                Err(e) => {
                    // The engine only lists views whose ids it checked.
                    tracing::warn!(error = %e, "plugin view with a bad key ignored");
                    None
                }
            })
            .collect();
        let registered: Vec<(TabId, TabKey)> = self
            .tools
            .plugin_entries()
            .map(|e| (e.id(), e.key().clone()))
            .collect();
        let mut refocus: Option<TabKey> = None;
        for (id, key) in registered {
            let row = wanted.iter().find(|(k, _)| *k == key).map(|(_, r)| *r);
            // The same declaration **and** the same registration: a
            // reloaded plugin's view is another provider's, so nothing
            // the old tab holds (its model, its `rev`) applies to it.
            let same = row.is_some_and(|r| {
                self.plugin_tab(id).is_some_and(|tab| {
                    tab.plugin_spec() == Some(&r.spec) && tab.generation() == r.generation
                })
            });
            if same {
                continue;
            }
            let replaced = self.active == id && row.is_some();
            if replaced {
                refocus = Some(key);
            }
            self.remove_plugin_tab(id, replaced);
        }
        for (key, row) in wanted {
            if self.tools.by_key(&key).is_some() {
                continue;
            }
            let title = plugin_tab::display_title(&row.spec);
            let tab = Box::new(PluginTab::new(row));
            match self
                .tools
                .register_with(key.clone(), plugin_tab::descriptor(row), tab)
            {
                Ok(id) => {
                    if let Some(entry) = self.tools.get_mut(id) {
                        entry.desc.palette = Cow::Owned(vec![plugin_tab::place_row(&title, id)]);
                    }
                    // TV4: the view's keymap context: its table is built
                    // from the plugin's suggestions and the user's
                    // `[plugin-…]` table, behind hexe's own keys.
                    let ctx = self.keymap.register_plugin_view(
                        &row.key,
                        id,
                        &row.spec.keys,
                        plugin_tab::PANE_CONTEXTS,
                    );
                    if ctx
                        .and_then(|c| self.keymap.plugin_keys(c))
                        .is_some_and(crate::keymap::plugin::PluginKeys::suggestion_lost)
                    {
                        self.plugin_key_lost = true;
                    }
                    if let Some(tab) = self.tools.view_mut(id).and_then(|v| v.plugin_tab_mut()) {
                        tab.bind(id, ctx);
                    }
                    // TV5: the layout the user left this view with, from
                    // `[layout.plugin-<plugin>-<view>]`.
                    if let Some(config) = self.config.clone() {
                        self.apply_tab_layout(id, &config.settings.layout);
                    }
                    if refocus.as_ref() == Some(&key) {
                        self.select_tool(id);
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "plugin tab not registered");
                    // The title is the plugin's: the toast says whose.
                    let text = plugin_tab::attributed(
                        plugin_tab::marker(&self.theme),
                        &row.plugin,
                        Some(&title),
                        &format!("tab not added · {e}"),
                    );
                    self.toast(text, ToastLevel::Warn);
                }
            }
        }
        self.note_refused(update);
        self.dirty = true;
    }

    /// Removes plugin tab `id`. If it is the active tab, Extensions takes
    /// over first, through the same path as any tab switch, and a toast
    /// says why the tab went (`◇ <plugin>: unloaded · its tab closed`)
    /// unless it is `replaced` by a new tab under the same key.
    fn remove_plugin_tab(&mut self, id: TabId, replaced: bool) {
        if self.tools.builtin_id(id).is_some() {
            return;
        }
        let owner = self
            .plugin_tab(id)
            .map(|t| t.plugin().to_owned())
            .unwrap_or_default();
        // Why the user closed it, if they did: read once, for this
        // plugin only, and never kept past the tab it was about (a tab
        // that goes while another is on screen says nothing).
        let asked = match &self.plugin_closing {
            Some((p, why)) if *p == owner && !replaced => Some(*why),
            _ => None,
        };
        if asked.is_some() {
            self.plugin_closing = None;
        }
        if self.active == id {
            self.select_tool(ToolId::Extensions.tab());
            // Said only to the user who was looking at the tab, and only
            // when it is gone for good (a replaced tab keeps the focus
            // and says nothing).
            if !replaced {
                let plugin = owner;
                let why = asked.unwrap_or("stopped");
                let text = plugin_tab::attributed(
                    plugin_tab::marker(&self.theme),
                    &plugin,
                    None,
                    &format!("{why} · its tab closed"),
                );
                self.toast(text, ToastLevel::Info);
            }
        }
        // Nothing of the app may keep naming the tab: a stale id resolves
        // to no tab at all (its slot is never used again).
        if self.active == id {
            // `select_tool` declined (it never does for Extensions).
            self.active = ToolId::Extensions.tab();
        }
        // Its keys stop resolving with it (the user's table stays).
        if let Some(ctx) = self.plugin_tab(id).and_then(PluginTab::keymap_context) {
            self.keymap.unregister_plugin_view(ctx);
        }
        self.tools.unregister(id);
    }

    /// Says once per change that a plugin had views refused: `◇ <plugin>:
    /// N view(s) refused · <key>`, the key being the live one that opens
    /// Extensions (the part is left out while none is bound). Where the
    /// toast would pass the toast budget, the plugin's name is cut, never
    /// the key ([`plugin_tab::attributed`]).
    fn note_refused(&mut self, update: &ViewsUpdate) {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for r in &update.refused {
            match counts.iter_mut().find(|(p, _)| *p == r.plugin) {
                Some((_, n)) => *n += 1,
                None => counts.push((r.plugin.clone(), 1)),
            }
        }
        let fresh = counts
            .iter()
            .find(|c| !self.plugin_refused.contains(c))
            .cloned();
        self.plugin_refused = counts;
        if let Some((plugin, n)) = fresh {
            let views = if n == 1 { "view" } else { "views" };
            // Only hexe's own words are a template (QA-2550): the
            // plugin's name is never read for placeholders.
            let said = self.fill_toast_keys(&format!("{n} {views} refused · {{extensions.show}}"));
            let text =
                plugin_tab::attributed(plugin_tab::marker(&self.theme), &plugin, None, &said);
            self.toast(text, ToastLevel::Warn);
        }
    }
}
