//! The tab registry: every top-level tab the app shows, keyed and slotted.
//!
//! A tab has a stable [`TabKey`] (what it is: a built-in tool or a plugin's
//! view) and a [`TabId`] (where it lives this session: a slot number that is
//! never handed out twice). A built-in's slot is its [`ToolId::index`];
//! plugin tabs get slots from [`FIRST_PLUGIN_SLOT`] up. Because a slot is
//! never reused, a stale hit target or queued action naming a removed tab
//! resolves to `None` and does nothing.
//!
//! `AppState.active`, `HitTarget { tool }` and `Action::SelectTab` carry a
//! [`TabId`] (`docs/arch/tabs-and-views.md`, decision D1). [`TabRegistry`]
//! also keeps the slice-like surface the app used while the tools were a
//! plain `Vec` (`len`, `iter`, `get`/`get_mut` and indexing by slot number)
//! for code that walks the slots or reaches a built-in by its
//! [`ToolId::index`].

use std::fmt;
use std::ops::{Index, IndexMut};
use std::str::FromStr;

use super::descriptor::TabDescriptor;
use super::{ToolId, ToolView};

/// First slot a plugin tab can get; built-ins sit below it.
pub const FIRST_PLUGIN_SLOT: u32 = 16;
/// Most plugin tabs registered at once.
pub const MAX_PLUGIN_TABS: usize = 32;
/// Longest plugin id in a [`TabKey`] (`[a-z0-9_.-]`: plugin ids are
/// `vendor.name`).
pub const MAX_PLUGIN_NAME: usize = hexe_core::plugin::view::MAX_PLUGIN_ID;
/// Longest view id in a [`TabKey`] (`[a-z0-9_]`).
pub const MAX_NAME: usize = hexe_core::plugin::view::MAX_VIEW_ID;

/// Prefix of a plugin tab's string form.
const PLUGIN_PREFIX: &str = "plugin:";

// Every built-in slot must sit below the first plugin slot.
const _: () = assert!(ToolId::ALL.len() <= FIRST_PLUGIN_SLOT as usize);

/// Why a tab key or a registration is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TabError {
    /// A string that is neither a built-in id nor `plugin:<plugin>/<view>`.
    #[error("unknown tab \"{0}\"")]
    UnknownKey(String),
    /// A plugin id outside `[a-z0-9_.-]{1,64}` or a view id outside
    /// `[a-z0-9_]{1,32}`.
    #[error(
        "bad tab name \"{0}\": a plugin id is 1 to {MAX_PLUGIN_NAME} of a-z, 0-9, _ . and -, \
         a view id 1 to {MAX_NAME} of a-z, 0-9 and _"
    )]
    BadName(String),
    /// A tab with this key is already registered.
    #[error("tab {0} is already registered")]
    Duplicate(TabKey),
    /// [`MAX_PLUGIN_TABS`] plugin tabs are registered already.
    #[error("no more than {MAX_PLUGIN_TABS} plugin tabs")]
    TooManyPluginTabs,
    /// The session has handed out every slot number.
    #[error("no tab slots left in this session")]
    SlotsExhausted,
}

/// What a tab is, stable across sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabKey {
    /// One of the built-in tools.
    Builtin(ToolId),
    /// A view a plugin registered.
    Plugin {
        /// The plugin's id.
        plugin: String,
        /// The view's id within that plugin.
        view: String,
    },
}

impl TabKey {
    /// A plugin tab's key: the plugin id is `[a-z0-9_.-]{1,64}`, the view
    /// id `[a-z0-9_]{1,32}` (the same rules as core's
    /// [`valid_plugin_id`](hexe_core::plugin::view::valid_plugin_id) and
    /// [`valid_view_id`](hexe_core::plugin::view::valid_view_id)).
    pub fn plugin(plugin: &str, view: &str) -> Result<Self, TabError> {
        check_plugin(plugin)?;
        check_name(view)?;
        Ok(TabKey::Plugin {
            plugin: plugin.to_owned(),
            view: view.to_owned(),
        })
    }

    /// The built-in tool this key names, if it is one.
    pub fn as_builtin(&self) -> Option<ToolId> {
        match self {
            TabKey::Builtin(id) => Some(*id),
            TabKey::Plugin { .. } => None,
        }
    }

    /// The bare TOML key of the tab's config tables: a built-in's layout
    /// key (`proxy`), a plugin tab's `plugin-<plugin>-<view>` with every
    /// `.` of the plugin id written `-` (decision D3). `None` for a plugin
    /// key whose names are not valid.
    // The plugin keymap table (TV4) and saved layouts (TV5) use it; until
    // then the engine's row carries the same key and only the tests ask.
    #[allow(dead_code)]
    pub fn config_key(&self) -> Option<String> {
        match self {
            TabKey::Builtin(id) => Some(id.config_id().to_owned()),
            TabKey::Plugin { plugin, view } => hexe_core::plugin::view::config_key(plugin, view),
        }
    }

    /// Checks the names of a plugin key (a built-in key is always valid).
    fn validate(&self) -> Result<(), TabError> {
        match self {
            TabKey::Builtin(_) => Ok(()),
            TabKey::Plugin { plugin, view } => {
                check_plugin(plugin)?;
                check_name(view)
            }
        }
    }
}

/// A hostile name for a message: short and printable.
fn shown(name: &str, max: usize) -> String {
    name.chars()
        .take(max)
        .flat_map(char::escape_default)
        .collect()
}

/// Refuses a view id outside `[a-z0-9_]{1,32}`.
fn check_name(name: &str) -> Result<(), TabError> {
    if hexe_core::plugin::view::valid_view_id(name) {
        Ok(())
    } else {
        Err(TabError::BadName(shown(name, MAX_NAME)))
    }
}

/// Refuses a plugin id outside `[a-z0-9_.-]{1,64}`.
fn check_plugin(name: &str) -> Result<(), TabError> {
    if hexe_core::plugin::view::valid_plugin_id(name) {
        Ok(())
    } else {
        Err(TabError::BadName(shown(name, MAX_PLUGIN_NAME)))
    }
}

impl fmt::Display for TabKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TabKey::Builtin(id) => f.write_str(id.config_id()),
            TabKey::Plugin { plugin, view } => write!(f, "{PLUGIN_PREFIX}{plugin}/{view}"),
        }
    }
}

/// Old built-in tab keys and the key each is now (the compare tool's tab
/// was `comparer` before it was named Scry). Read, never written.
const LEGACY_KEYS: &[(&str, &str)] = &[("comparer", "scry")];

impl FromStr for TabKey {
    type Err = TabError;

    /// The inverse of `Display`: `proxy` or `plugin:<plugin>/<view>`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(rest) = s.strip_prefix(PLUGIN_PREFIX) {
            let Some((plugin, view)) = rest.split_once('/') else {
                return Err(TabError::BadName(
                    rest.chars()
                        .take(MAX_NAME)
                        .flat_map(char::escape_default)
                        .collect(),
                ));
            };
            return TabKey::plugin(plugin, view);
        }
        // A built-in's old key reads as its current one.
        let s = LEGACY_KEYS
            .iter()
            .find(|(old, _)| *old == s)
            .map_or(s, |(_, new)| *new);
        ToolId::ALL
            .iter()
            .find(|id| id.config_id() == s)
            .map(|id| TabKey::Builtin(*id))
            .ok_or_else(|| {
                TabError::UnknownKey(
                    s.chars()
                        .take(2 * MAX_NAME)
                        .flat_map(char::escape_default)
                        .collect(),
                )
            })
    }
}

/// A tab's slot number, never reused within a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u32);

impl TabId {
    /// The slot number as a `usize` (an index into the registry's slots).
    pub fn slot(self) -> usize {
        self.0 as usize
    }

    /// The id for a slot number (`None` beyond `u32`).
    pub fn from_slot(slot: usize) -> Option<Self> {
        u32::try_from(slot).ok().map(TabId)
    }
}

impl From<TabId> for usize {
    /// The slot number ([`TabId::slot`]).
    fn from(id: TabId) -> usize {
        id.slot()
    }
}

/// One registered tab.
#[derive(Debug)]
pub struct TabEntry {
    id: TabId,
    key: TabKey,
    /// What the app knows about the tab: title, keymap context, layout
    /// key, lens placements, menu rows.
    pub desc: TabDescriptor,
    /// The tab's view.
    pub view: Box<dyn ToolView>,
}

impl TabEntry {
    /// The tab's slot.
    pub fn id(&self) -> TabId {
        self.id
    }

    /// What the tab is.
    pub fn key(&self) -> &TabKey {
        &self.key
    }
}

/// What [`TabRegistry::get`] takes: a slot number (the view, as the old
/// `Vec` gave it) or a [`TabId`] (the whole entry).
pub trait TabIndex {
    /// What the lookup yields.
    type Output: ?Sized;
    /// The tab in `tabs`, or `None` when it is not registered.
    fn get(self, tabs: &TabRegistry) -> Option<&Self::Output>;
    /// Mutable [`TabIndex::get`].
    fn get_mut(self, tabs: &mut TabRegistry) -> Option<&mut Self::Output>;
}

impl TabIndex for TabId {
    type Output = TabEntry;

    fn get(self, tabs: &TabRegistry) -> Option<&TabEntry> {
        tabs.slots.get(self.slot())?.as_ref()
    }

    fn get_mut(self, tabs: &mut TabRegistry) -> Option<&mut TabEntry> {
        tabs.slots.get_mut(self.slot())?.as_mut()
    }
}

impl TabIndex for usize {
    type Output = Box<dyn ToolView>;

    fn get(self, tabs: &TabRegistry) -> Option<&Box<dyn ToolView>> {
        tabs.slots.get(self)?.as_ref().map(|e| &e.view)
    }

    fn get_mut(self, tabs: &mut TabRegistry) -> Option<&mut Box<dyn ToolView>> {
        tabs.slots.get_mut(self)?.as_mut().map(|e| &mut e.view)
    }
}

/// Every tab of the session, indexed by slot.
#[derive(Debug)]
pub struct TabRegistry {
    /// `slots[n]` is the tab in slot `n`; `None` was never used or is gone.
    slots: Vec<Option<TabEntry>>,
    /// The slot the next plugin tab gets; only ever grows.
    next_plugin: u32,
}

impl Default for TabRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TabRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            next_plugin: FIRST_PLUGIN_SLOT,
        }
    }

    /// Adds a tab described by `desc`: every tab, a plugin's too, comes
    /// with its own descriptor. A built-in takes the slot of its
    /// [`ToolId::index`], a plugin tab the next unused slot from
    /// [`FIRST_PLUGIN_SLOT`] up.
    pub fn register_with(
        &mut self,
        key: TabKey,
        desc: TabDescriptor,
        view: Box<dyn ToolView>,
    ) -> Result<TabId, TabError> {
        key.validate()?;
        if self.by_key(&key).is_some() {
            return Err(TabError::Duplicate(key));
        }
        let id = match &key {
            TabKey::Builtin(tool) => tool.tab(),
            TabKey::Plugin { .. } => {
                if self.plugin_tabs() >= MAX_PLUGIN_TABS {
                    return Err(TabError::TooManyPluginTabs);
                }
                let id = TabId(self.next_plugin);
                self.next_plugin = self
                    .next_plugin
                    .checked_add(1)
                    .ok_or(TabError::SlotsExhausted)?;
                id
            }
        };
        if self.slots.len() <= id.slot() {
            self.slots.resize_with(id.slot() + 1, || None);
        }
        if let Some(slot) = self.slots.get_mut(id.slot()) {
            *slot = Some(TabEntry {
                id,
                key,
                desc,
                view,
            });
        }
        Ok(id)
    }

    /// Removes a tab and returns it; its slot is never used again. Empty
    /// slots at the end are dropped, so the slots do not grow with every
    /// plugin tab the session ever had (the next plugin slot still only
    /// grows, so no number comes back).
    pub fn unregister(&mut self, id: TabId) -> Option<TabEntry> {
        let entry = self.slots.get_mut(id.slot())?.take();
        while self.slots.len() > FIRST_PLUGIN_SLOT as usize
            && self.slots.last().is_some_and(Option::is_none)
        {
            self.slots.pop();
        }
        entry
    }

    /// The tab at `index`: a slot number gives the view, a [`TabId`] the
    /// entry. `None` when nothing is registered there.
    pub fn get<I: TabIndex>(&self, index: I) -> Option<&I::Output> {
        index.get(self)
    }

    /// Mutable [`TabRegistry::get`].
    pub fn get_mut<I: TabIndex>(&mut self, index: I) -> Option<&mut I::Output> {
        index.get_mut(self)
    }

    /// The view of tab `id`, or `None` when it is not registered.
    pub fn view(&self, id: TabId) -> Option<&dyn ToolView> {
        self.get(id).map(|e| &*e.view)
    }

    /// Mutable [`TabRegistry::view`].
    pub fn view_mut(&mut self, id: TabId) -> Option<&mut (dyn ToolView + 'static)> {
        self.get_mut(id).map(|e| &mut *e.view)
    }

    /// The descriptor of the tab in `slot` (a [`TabId`] or a slot number).
    pub fn desc(&self, slot: impl Into<usize>) -> Option<&TabDescriptor> {
        self.slots.get(slot.into())?.as_ref().map(|e| &e.desc)
    }

    /// The slot of the tab with `key`.
    pub fn by_key(&self, key: &TabKey) -> Option<TabId> {
        match key {
            // A built-in can only sit in its own slot.
            TabKey::Builtin(tool) => self.get(tool.tab()).filter(|e| e.key == *key).map(|e| e.id),
            TabKey::Plugin { .. } => self.iter_ordered().find(|e| e.key == *key).map(|e| e.id),
        }
    }

    /// The built-in tool `id`'s view.
    // Typed dispatch moves to it with the plugin tabs (TV3); until then
    // only the tests use it.
    #[allow(dead_code)]
    pub fn builtin(&self, id: ToolId) -> Option<&dyn ToolView> {
        let entry = self.get(id.tab())?;
        (entry.key == TabKey::Builtin(id)).then_some(&*entry.view)
    }

    /// Mutable [`TabRegistry::builtin`].
    pub fn builtin_mut(&mut self, id: ToolId) -> Option<&mut (dyn ToolView + 'static)> {
        let entry = self.get_mut(id.tab())?;
        if entry.key == TabKey::Builtin(id) {
            Some(&mut *entry.view)
        } else {
            None
        }
    }

    /// The registered tabs in tab-bar order: built-ins, then plugin tabs in
    /// the order they were registered.
    pub fn iter_ordered(&self) -> Entries<'_> {
        self.slots.iter().flatten()
    }

    /// Where the tab sits in the tab bar (its place in
    /// [`TabRegistry::iter_ordered`]).
    pub fn position(&self, id: TabId) -> Option<usize> {
        self.get(id)?;
        Some(
            self.slots
                .iter()
                .take(id.slot())
                .filter(|s| s.is_some())
                .count(),
        )
    }

    /// The tab after (`forward`) or before `from`, in tab-bar order,
    /// wrapping. A `from` that is no tab steps from where it would sit; an
    /// empty registry gives `from` back.
    pub fn step(&self, from: TabId, forward: bool) -> TabId {
        let slot = from.slot();
        let found = if forward {
            self.iter_ordered()
                .find(|e| e.id.slot() > slot)
                .or_else(|| self.iter_ordered().next())
        } else {
            self.iter_ordered()
                .rev()
                .find(|e| e.id.slot() < slot)
                .or_else(|| self.iter_ordered().next_back())
        };
        found.map_or(from, |e| e.id)
    }

    /// The built-in tool tab `id` is, or `None` for a plugin tab or no tab:
    /// what the registry says the tab is, never what its view answers
    /// ([`ToolView::id`] has no value for a plugin tab).
    pub fn builtin_id(&self, id: TabId) -> Option<ToolId> {
        self.get(id)?.key.as_builtin()
    }

    /// The registered plugin tabs, in tab-bar order.
    pub fn plugin_entries(&self) -> impl Iterator<Item = &TabEntry> {
        self.iter_ordered().filter(|e| e.key.as_builtin().is_none())
    }

    /// How many plugin tabs are registered.
    pub fn plugin_tabs(&self) -> usize {
        self.iter_ordered()
            .filter(|e| e.key.as_builtin().is_none())
            .count()
    }

    /// How many tabs are registered.
    // Plugin tabs use it (TV3); until then only the tests do.
    #[allow(dead_code)]
    pub fn count(&self) -> usize {
        self.iter_ordered().count()
    }

    /// The number of slots: one past the highest slot ever used, so
    /// `0..len()` visits every tab by slot (a removed tab's slot gives
    /// `None`). Equal to the number of tabs while only built-ins exist.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// True when no tab is registered.
    // Plugin tabs use it (TV3); until then only the tests do.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.iter_ordered().next().is_none()
    }

    /// The registered views in tab-bar order.
    pub fn iter(&self) -> Views<'_> {
        Views(self.iter_ordered())
    }

    /// Mutable [`TabRegistry::iter`].
    pub fn iter_mut(&mut self) -> ViewsMut<'_> {
        ViewsMut(self.slots.iter_mut().flatten())
    }
}

/// [`TabRegistry::iter_ordered`]'s iterator.
pub type Entries<'a> = std::iter::Flatten<std::slice::Iter<'a, Option<TabEntry>>>;

/// [`TabRegistry::iter`]'s iterator. The item is `&Box` because that is what
/// the `Vec` this replaces gave its callers (D1: they compile unchanged).
#[derive(Debug)]
pub struct Views<'a>(Entries<'a>);

impl<'a> Iterator for Views<'a> {
    type Item = &'a Box<dyn ToolView>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| &e.view)
    }
}

impl DoubleEndedIterator for Views<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|e| &e.view)
    }
}

/// [`TabRegistry::iter_mut`]'s iterator.
#[derive(Debug)]
pub struct ViewsMut<'a>(std::iter::Flatten<std::slice::IterMut<'a, Option<TabEntry>>>);

impl<'a> Iterator for ViewsMut<'a> {
    type Item = &'a mut Box<dyn ToolView>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| &mut e.view)
    }
}

impl DoubleEndedIterator for ViewsMut<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|e| &mut e.view)
    }
}

/// The owning iterator: the views in tab-bar order.
#[derive(Debug)]
pub struct IntoViews(std::iter::Flatten<std::vec::IntoIter<Option<TabEntry>>>);

impl Iterator for IntoViews {
    type Item = Box<dyn ToolView>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| e.view)
    }
}

impl Index<usize> for TabRegistry {
    type Output = Box<dyn ToolView>;

    /// The view in `slot`. Panics on an empty slot, as the `Vec` this
    /// replaces did out of range: tests only, other code uses `get`.
    fn index(&self, slot: usize) -> &Self::Output {
        match self.get(slot) {
            Some(view) => view,
            None => panic!("no tab in slot {slot}"),
        }
    }
}

impl Index<TabId> for TabRegistry {
    type Output = Box<dyn ToolView>;

    /// The view of tab `id`. Panics when it is not registered: tests only,
    /// other code uses `view`.
    fn index(&self, id: TabId) -> &Self::Output {
        &self[id.slot()]
    }
}

impl IndexMut<TabId> for TabRegistry {
    fn index_mut(&mut self, id: TabId) -> &mut Self::Output {
        &mut self[id.slot()]
    }
}

impl IndexMut<usize> for TabRegistry {
    fn index_mut(&mut self, slot: usize) -> &mut Self::Output {
        match self.get_mut(slot) {
            Some(view) => view,
            None => panic!("no tab in slot {slot}"),
        }
    }
}

// No `IntoIterator` for `&TabRegistry` / `&mut TabRegistry`: an impl of a
// foreign trait on a reference counts as exported, which makes every type the
// views mention reachable (`missing_debug_implementations` then fires on
// engine types). Use `iter()` / `iter_mut()`.

impl IntoIterator for TabRegistry {
    type Item = Box<dyn ToolView>;
    type IntoIter = IntoViews;

    /// The views in tab-bar order.
    fn into_iter(self) -> Self::IntoIter {
        IntoViews(self.slots.into_iter().flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Context;
    use crate::tools::{all_tools, PaneSet, PaneSpec, Split};

    const PANES: &[PaneSpec] = &[PaneSpec {
        title: "Probe",
        context: Context::List,
        empty: &["probe"],
        hints: &[],
    }];

    /// The smallest view: a stand-in for a plugin's tab.
    #[derive(Debug)]
    struct Probe(PaneSet);

    impl ToolView for Probe {
        fn id(&self) -> ToolId {
            ToolId::Extensions
        }
        fn panes(&self) -> &PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut PaneSet {
            &mut self.0
        }
    }

    fn probe() -> Box<dyn ToolView> {
        Box::new(Probe(PaneSet::new(PANES, Split::Rows(&[100]))))
    }

    /// The id of slot `slot`.
    fn tab(slot: usize) -> TabId {
        match TabId::from_slot(slot) {
            Some(id) => id,
            None => panic!("slot {slot}"),
        }
    }

    fn key(plugin: &str, view: &str) -> TabKey {
        match TabKey::plugin(plugin, view) {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        }
    }

    /// A descriptor for a test tab (the one of the tool `Probe` says it is).
    fn desc() -> TabDescriptor {
        ToolId::Extensions.desc().clone()
    }

    fn add(tabs: &mut TabRegistry, plugin: &str, view: &str) -> TabId {
        match tabs.register_with(key(plugin, view), desc(), probe()) {
            Ok(id) => id,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn builtins_register_in_all_order_with_slot_equal_to_index() {
        let tabs = all_tools();
        assert_eq!(tabs.len(), 16);
        assert_eq!(tabs.count(), 16);
        assert_eq!(tabs.plugin_tabs(), 0);
        assert!(!tabs.is_empty());
        let order: Vec<TabKey> = tabs.iter_ordered().map(|e| e.key().clone()).collect();
        let want: Vec<TabKey> = ToolId::ALL.iter().map(|t| TabKey::Builtin(*t)).collect();
        assert_eq!(order, want);
        for (pos, tool) in ToolId::ALL.iter().enumerate() {
            let id = TabId(pos as u32);
            let entry = tabs.get(id).map(|e| (e.id(), e.view.id()));
            assert_eq!(entry, Some((id, *tool)), "{tool:?}");
            assert_eq!(id.slot(), tool.index());
            assert_eq!(tabs.position(id), Some(pos));
            assert_eq!(tabs.get(pos).map(|v| v.id()), Some(*tool));
            assert_eq!(tabs[pos].id(), *tool);
        }
        let views: Vec<ToolId> = tabs.iter().map(|v| v.id()).collect();
        assert_eq!(views, ToolId::ALL);
    }

    #[test]
    fn tab_keys_round_trip_through_their_string_form() {
        for tool in ToolId::ALL {
            let k = TabKey::Builtin(tool);
            assert_eq!(k.to_string(), tool.config_id());
            assert_eq!(k.to_string().parse::<TabKey>(), Ok(k));
        }
        let k = key("jwt_tools", "claims_2");
        assert_eq!(k.to_string(), "plugin:jwt_tools/claims_2");
        assert_eq!("plugin:jwt_tools/claims_2".parse::<TabKey>(), Ok(k));
    }

    /// The Scry tab's key was `comparer`: still read, written as `scry`.
    #[test]
    fn the_old_comparer_key_reads_as_the_scry_tab() {
        let k = TabKey::Builtin(ToolId::Scry);
        assert_eq!("comparer".parse::<TabKey>(), Ok(k.clone()));
        assert_eq!(k.to_string(), "scry");
    }

    #[test]
    fn plugin_ids_with_dots_and_dashes_round_trip_and_give_a_bare_config_key() {
        // TV3: plugin ids are `vendor.name`; the view id stays `[a-z0-9_]`.
        for (plugin, view, text, config) in [
            (
                "hexe.demo",
                "hosts",
                "plugin:hexe.demo/hosts",
                "plugin-hexe-demo-hosts",
            ),
            (
                "script.my-notes_2",
                "v_1",
                "plugin:script.my-notes_2/v_1",
                "plugin-script-my-notes_2-v_1",
            ),
        ] {
            let k = key(plugin, view);
            assert_eq!(k.to_string(), text);
            assert_eq!(text.parse::<TabKey>(), Ok(k.clone()));
            assert_eq!(k.config_key().as_deref(), Some(config));
        }
        assert!(TabKey::plugin(&"p".repeat(MAX_PLUGIN_NAME), "v").is_ok());
        assert!(TabKey::plugin(&"p".repeat(MAX_PLUGIN_NAME + 1), "v").is_err());
        assert!(TabKey::plugin("a.b", "v.w").is_err());
        // A built-in's config key is its layout key; a hand-built bad key
        // has none.
        assert_eq!(
            TabKey::Builtin(ToolId::Proxy).config_key().as_deref(),
            Some("proxy")
        );
        let raw = TabKey::Plugin {
            plugin: "Bad".into(),
            view: "v".into(),
        };
        assert_eq!(raw.config_key(), None);
    }

    #[test]
    fn slots_do_not_grow_with_every_tab_ever_registered() {
        let mut tabs = all_tools();
        let mut last = None;
        for _ in 0..50 {
            let id = add(&mut tabs, "demo", "one");
            // A new number every time: a stale id never names the new tab.
            assert!(last.is_none_or(|l| id > l));
            last = Some(id);
            assert!(tabs.unregister(id).is_some());
            assert!(tabs.get(id).is_none());
            assert_eq!(tabs.len(), ToolId::ALL.len());
        }
        // A hole below a live tab stays (slots are positions).
        let a = add(&mut tabs, "demo", "one");
        let b = add(&mut tabs, "demo", "two");
        tabs.unregister(a);
        assert_eq!(tabs.len(), b.slot() + 1);
        assert_eq!(tabs.builtin_id(b), None);
        assert_eq!(tabs.builtin_id(ToolId::Logger.tab()), Some(ToolId::Logger));
        assert_eq!(
            tabs.plugin_entries().map(TabEntry::id).collect::<Vec<_>>(),
            [b]
        );
    }

    #[test]
    fn bad_tab_key_strings_are_refused() {
        let long = "a".repeat(MAX_NAME + 1);
        let long_plugin = "a".repeat(MAX_PLUGIN_NAME + 1);
        for bad in [
            "",
            "Proxy",
            "nope",
            " proxy",
            "plugin:",
            "plugin:a",
            "plugin:/v",
            "plugin:a/",
            "plugin:A/v",
            "plugin:a/v/w",
            "plugin:a b/v",
            "plugin:a/v\u{202e}",
            "plugin:a/v-w",
            "plugin:a/v.w",
            &format!("plugin:{long_plugin}/v"),
            &format!("plugin:a/{long}"),
        ] {
            assert!(bad.parse::<TabKey>().is_err(), "{bad:?}");
        }
        assert!(TabKey::plugin("a", &"b".repeat(MAX_NAME)).is_ok());
        // The refusal never echoes control characters.
        let err = match "plugin:a\u{1b}[2J/v".parse::<TabKey>() {
            Err(e) => e.to_string(),
            Ok(k) => panic!("{k}"),
        };
        assert!(!err.contains('\u{1b}'), "{err:?}");
        // A key built by hand is checked at registration too.
        let mut tabs = TabRegistry::new();
        let raw = TabKey::Plugin {
            plugin: "Bad".into(),
            view: "v".into(),
        };
        assert_eq!(
            tabs.register_with(raw, desc(), probe()),
            Err(TabError::BadName("Bad".into()))
        );
        assert!(tabs.is_empty());
    }

    #[test]
    fn a_plugin_tab_goes_after_the_builtins_and_its_slot_is_never_reused() {
        let mut tabs = all_tools();
        let a = add(&mut tabs, "demo", "one");
        assert!(a.0 >= FIRST_PLUGIN_SLOT);
        assert_eq!(a, TabId(16));
        assert_eq!(tabs.iter_ordered().last().map(TabEntry::id), Some(a));
        assert_eq!(tabs.position(a), Some(16));
        assert_eq!(tabs.count(), 17);
        assert_eq!(tabs.plugin_tabs(), 1);
        assert_eq!(tabs.len(), 17);
        assert!(tabs.get(a.slot()).is_some());

        let gone = tabs.unregister(a);
        assert_eq!(gone.map(|e| e.key().clone()), Some(key("demo", "one")));
        assert!(tabs.get(a).is_none());
        assert!(tabs.get(a.slot()).is_none());
        assert!(tabs.get_mut(a).is_none());
        assert!(tabs.get_mut(a.slot()).is_none());
        assert_eq!(tabs.position(a), None);
        assert_eq!(tabs.by_key(&key("demo", "one")), None);
        assert!(tabs.unregister(a).is_none());
        assert_eq!(tabs.count(), 16);

        // The same key again gets a new slot; the old id stays dead.
        let b = add(&mut tabs, "demo", "one");
        assert_eq!(b, TabId(17));
        assert!(tabs.get(a).is_none());
        assert_eq!(tabs.position(b), Some(16));
        let c = add(&mut tabs, "demo", "two");
        assert_eq!(c, TabId(18));
        let order: Vec<TabId> = tabs.iter_ordered().skip(16).map(TabEntry::id).collect();
        assert_eq!(order, [b, c]);
        assert_eq!(tabs.iter().count(), 18);
        assert_eq!(tabs.iter_mut().count(), 18);
    }

    #[test]
    fn stale_and_out_of_range_ids_resolve_to_none() {
        let mut tabs = all_tools();
        for id in [TabId(16), TabId(99), TabId(u32::MAX)] {
            assert!(tabs.get(id).is_none());
            assert!(tabs.get_mut(id).is_none());
            assert!(tabs.unregister(id).is_none());
            assert_eq!(tabs.position(id), None);
        }
        assert!(tabs.get(usize::MAX).is_none());
        assert!(tabs.get_mut(16usize).is_none());
        assert_eq!(TabId::from_slot(usize::MAX), None);
        // A removed built-in leaves a hole, not a shifted neighbour.
        let proxy = TabId(ToolId::Proxy.index() as u32);
        assert!(tabs.unregister(proxy).is_some());
        assert!(tabs.builtin(ToolId::Proxy).is_none());
        assert!(tabs.builtin_mut(ToolId::Proxy).is_none());
        assert_eq!(tabs.by_key(&TabKey::Builtin(ToolId::Proxy)), None);
        assert_eq!(
            tabs.builtin(ToolId::Recast).map(|v| v.id()),
            Some(ToolId::Recast)
        );
        assert_eq!(tabs.position(TabId(ToolId::Recast.index() as u32)), Some(1));
        assert_eq!(tabs.len(), 16, "slots stay");
        assert_eq!(tabs.count(), 15);
    }

    #[test]
    fn the_plugin_tab_cap_is_refused() {
        let mut tabs = all_tools();
        let mut ids = Vec::new();
        for i in 0..MAX_PLUGIN_TABS {
            ids.push(add(&mut tabs, "many", &format!("v{i}")));
        }
        assert_eq!(
            tabs.register_with(key("many", "over"), desc(), probe()),
            Err(TabError::TooManyPluginTabs)
        );
        assert_eq!(tabs.plugin_tabs(), MAX_PLUGIN_TABS);
        // The cap counts live tabs: removing one makes room again.
        assert!(ids.first().is_some_and(|id| tabs.unregister(*id).is_some()));
        let again = add(&mut tabs, "many", "over");
        assert_eq!(again.slot(), 16 + MAX_PLUGIN_TABS);
    }

    #[test]
    fn a_key_registers_once() {
        let mut tabs = all_tools();
        let dup = TabKey::Builtin(ToolId::Proxy);
        assert_eq!(
            tabs.register_with(dup.clone(), desc(), probe()),
            Err(TabError::Duplicate(dup))
        );
        add(&mut tabs, "demo", "one");
        assert_eq!(
            tabs.register_with(key("demo", "one"), desc(), probe()),
            Err(TabError::Duplicate(key("demo", "one")))
        );
        assert_eq!(tabs.count(), 17);
    }

    #[test]
    fn by_key_and_builtin_find_their_tabs() {
        let mut tabs = all_tools();
        for tool in ToolId::ALL {
            let id = tabs.by_key(&TabKey::Builtin(tool));
            assert_eq!(id.map(TabId::slot), Some(tool.index()));
            assert_eq!(tabs.builtin(tool).map(|v| v.id()), Some(tool));
            assert_eq!(tabs.builtin_mut(tool).map(|v| v.id()), Some(tool));
        }
        let a = add(&mut tabs, "demo", "one");
        assert_eq!(tabs.by_key(&key("demo", "one")), Some(a));
        assert_eq!(tabs.by_key(&key("demo", "two")), None);
        assert_eq!(
            tabs.get(a).and_then(|e| e.key().as_builtin()),
            None,
            "a plugin tab is no built-in"
        );
    }

    #[test]
    fn step_walks_the_ordered_tabs_and_wraps() {
        let mut tabs = all_tools();
        // Built-ins only: the same arithmetic as the old `Vec`.
        let n = ToolId::ALL.len();
        for i in 0..n {
            assert_eq!(tabs.step(tab(i), true), tab((i + 1) % n));
            assert_eq!(tabs.step(tab(i), false), tab((i + n - 1) % n));
        }
        let a = add(&mut tabs, "demo", "one");
        let b = add(&mut tabs, "demo", "two");
        let c = add(&mut tabs, "demo", "three");
        assert!(tabs.unregister(b).is_some());
        assert_eq!(tabs.step(tab(n - 1), true), a);
        assert_eq!(tabs.step(a, true), c, "skips the hole");
        assert_eq!(tabs.step(c, true), TabId(0));
        assert_eq!(tabs.step(TabId(0), false), c);
        assert_eq!(tabs.step(c, false), a);
        // From a removed tab's slot: its neighbours.
        assert_eq!(tabs.step(b, true), c);
        assert_eq!(tabs.step(b, false), a);
        assert_eq!(TabRegistry::new().step(TabId(3), true), TabId(3));
    }

    #[test]
    fn views_can_be_replaced_and_walked_by_slot() {
        let mut tabs = all_tools();
        tabs[ToolId::Logger.index()] = probe();
        assert_eq!(tabs[ToolId::Logger.index()].id(), ToolId::Extensions);
        // The key says what the tab is, whatever view sits in it.
        assert_eq!(
            tabs.by_key(&TabKey::Builtin(ToolId::Logger))
                .map(TabId::slot),
            Some(ToolId::Logger.index())
        );
        let mut seen = 0;
        for view in tabs.iter_mut() {
            view.focus_next();
            seen += 1;
        }
        assert_eq!(seen, 16);
        assert_eq!(tabs.iter().rev().count(), 16);
        assert_eq!(tabs.into_iter().count(), 16);
    }
}

/// The registry through the real app: tab bar, hit-test and `Action`s with
/// plugin slots and a hole after an unregister (QA review of TV1).
#[cfg(test)]
mod app_tests {
    use super::*;
    use crate::action::Action;
    use crate::hit::HitTarget;
    use crate::keymap::Context;
    use crate::testkit::App;
    use crate::tools::{PaneSet, PaneSpec, Split};

    const PANES: &[PaneSpec] = &[PaneSpec {
        title: "Probe",
        context: Context::List,
        empty: &["probe"],
        hints: &[],
    }];

    #[derive(Debug)]
    struct Probe(PaneSet);

    impl ToolView for Probe {
        fn id(&self) -> ToolId {
            ToolId::Extensions
        }
        fn panes(&self) -> &PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut PaneSet {
            &mut self.0
        }
    }

    /// The app with slot 16 registered then removed and slot 17 live.
    fn app_with_hole(w: u16) -> (App, TabId, TabId) {
        let mut app = App::sized(w, 30);
        let mut add = |view: &str| -> TabId {
            let key = match TabKey::plugin("demo", view) {
                Ok(k) => k,
                Err(e) => panic!("{e}"),
            };
            let probe = Box::new(Probe(PaneSet::new(PANES, Split::Rows(&[100]))));
            let desc = ToolId::Extensions.desc().clone();
            match app.state.tools.register_with(key, desc, probe) {
                Ok(id) => id,
                Err(e) => panic!("{e}"),
            }
        };
        let gone = add("gone");
        let live = add("live");
        assert!(app.state.tools.unregister(gone).is_some());
        app.act(Action::SelectTab(TabId(0)));
        (app, gone, live)
    }

    #[test]
    fn the_tab_bar_names_plugin_tabs_by_slot_and_skips_the_hole() {
        // ST0.b: classic-only, delete with the classic shell
        let (mut app, gone, live) = app_with_hole(400);
        app.classic();
        assert!(app
            .hits()
            .regions()
            .iter()
            .all(|(_, t)| *t != HitTarget::Tab(gone)));
        let at = app.find(|t| *t == HitTarget::Tab(live));
        app.click(at.0, at.1);
        assert_eq!(app.state.active, live, "a click selects the slot");
        // A stale or never-used slot does nothing.
        app.act(Action::SelectTab(gone));
        assert_eq!(app.state.active, live);
        app.act(Action::SelectTab(TabId(999)));
        assert_eq!(app.state.active, live);
        // Next/previous walk the bar's order, skipping the hole, wrapping.
        app.act(Action::TabNext);
        assert_eq!(app.state.active, TabId(0));
        app.act(Action::TabPrev);
        assert_eq!(app.state.active, live);
        app.act(Action::TabPrev);
        assert_eq!(app.state.active.slot(), ToolId::ALL.len() - 1);
        app.act(Action::TabNext);
        assert_eq!(app.state.active, live);
    }

    #[test]
    fn an_overflowing_tab_bar_keeps_a_plugin_tab_after_a_hole_visible() {
        // ST0.b: classic-only, delete with the classic shell
        let (mut app, _gone, live) = app_with_hole(80);
        app.classic();
        app.act(Action::SelectTab(live));
        assert_eq!(app.state.active, live);
        // The strip counts positions (slot 17 is position 16), so the
        // active plugin tab is on screen and the first tab scrolled away.
        let at = app.find(|t| *t == HitTarget::Tab(live));
        assert_eq!(at.1, 0);
        assert!(app
            .hits()
            .regions()
            .iter()
            .all(|(_, t)| *t != HitTarget::Tab(TabId(0))));
        app.click(at.0, at.1);
        assert_eq!(app.state.active, live);
    }

    #[test]
    fn a_hostile_tab_name_is_refused_with_short_printable_text() {
        let hostile = format!("plugin:{}\u{202e}\u{1b}[2J\u{0}é/v", "x".repeat(10_000));
        let err = match hostile.parse::<TabKey>() {
            Err(e) => e.to_string(),
            Ok(k) => panic!("{k}"),
        };
        assert!(err.len() < 512, "{} bytes", err.len());
        assert!(
            !err.chars()
                .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}')),
            "{err:?}"
        );
        for bad in ["\u{202e}", "é", "a\u{0}", "\u{1b}"] {
            let err = match TabKey::plugin(bad, "v") {
                Err(e) => e.to_string(),
                Ok(k) => panic!("{k}"),
            };
            assert!(!err.chars().any(char::is_control), "{err:?}");
            assert!(!err.contains('\u{202e}') && !err.contains('é'), "{err:?}");
        }
        let unknown = match "\u{1b}]52;c;AAAA\u{7}".repeat(100).parse::<TabKey>() {
            Err(e) => e.to_string(),
            Ok(k) => panic!("{k}"),
        };
        assert!(unknown.len() < 1024 && !unknown.chars().any(char::is_control));
    }
}
