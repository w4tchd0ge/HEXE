//! Keymap contexts of plugin views (TV4, `docs/arch/tabs-and-views.md`
//! section 6.4).
//!
//! Every built-in context is a variant of [`Context`]; a plugin view's is
//! [`Context::PluginView`] carrying a [`CtxSlot`], a small interned id.
//! The table from slot to name lives here ([`intern`], [`name`]): the name
//! is the view's bare config key, `plugin-<plugin>-<view>`
//! (`hexe_core::plugin::view::config_key`), which is also the name of its
//! table in `keymap.toml`. A name is leaked once per distinct key, at most
//! [`MAX_NAMES`] of them in a session; past that a view gets no context of
//! its own and keeps the pane keys.
//!
//! What a plugin view's table holds, lowest layer first:
//!
//! 1. the keys the **plugin suggests** for its actions (`ViewSpec::keys`);
//! 2. hexe's own keys for every plugin view ([`HOST_KEYS`]);
//! 3. the **user's** `[plugin-<plugin>-<view>]` table, where an id without
//!    a `.` names an action of the plugin and one with a `.` an action of
//!    hexe (`"refresh" = "r"`, `"plugin_view.actions" = "a"`); an empty
//!    list unbinds.
//!
//! A plugin cannot take a key from hexe or from the user: a suggestion
//! whose chord is bound in `[global]` or in the pane's own context
//! (`[list]`), or which the user or hexe bound to something else in the
//! table, **loses** and is kept as a [`LostKey`], so the Extensions tab
//! and the help can list it; it is never dropped in silence. A user
//! binding is the user's: it may shadow a `[global]` key, as in any other
//! context, but one the pane's context already takes can never fire and
//! is listed as lost too. A user binding for an action the plugin does not
//! declare is kept and listed as unresolved ([`PluginKeys::unresolved`]);
//! a `[plugin-…]` table of a plugin that is not loaded is kept as written
//! and is no error.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use hexe_core::plugin::view::{valid_action_id, KeyHint};

use super::{Context, KeyChord, Keymap};
use crate::action::Action;
use crate::tools::tab::TabId;

/// Most distinct plugin view names interned in a session (each is leaked
/// once; 32 views can exist at a time).
pub const MAX_NAMES: usize = 256;
/// The prefix of a plugin view's table name.
pub const TABLE_PREFIX: &str = "plugin-";
/// Longest table name: the prefix, a 64-byte plugin id, `-`, a 32-byte
/// view id.
const MAX_TABLE_NAME: usize = TABLE_PREFIX.len() + 64 + 1 + 32;

/// hexe's own keys in every plugin view's table: the Space menu on plain
/// `space`, as in every list-like tool context (QA-2541; the same
/// provisional key the built-in tables carry, `keybindings.md` §3.11). A
/// user's table may rebind or unbind it; a plugin's suggestion cannot.
pub const HOST_KEYS: &[(&str, &str)] = &[("leader.open", "space")];

/// The interned id of a plugin view's keymap context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CtxSlot(u16);

/// Slot → name. Only ever grows; a name is never moved or removed, so a
/// slot stays valid for the whole session.
static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// True for the name of a plugin view's table: `plugin-` followed by
/// lower-case letters, digits, `_` and `-` (a bare TOML key).
pub fn is_table_name(name: &str) -> bool {
    name.len() <= MAX_TABLE_NAME
        && name.strip_prefix(TABLE_PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
}

/// The slot of the plugin view whose config key is `key`, interned if it
/// is new. `None` when `key` is not a plugin table name or the session
/// has seen [`MAX_NAMES`] different ones.
pub fn intern(key: &str) -> Option<CtxSlot> {
    if !is_table_name(key) {
        return None;
    }
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(at) = names.iter().position(|n| *n == key) {
        return u16::try_from(at).ok().map(CtxSlot);
    }
    if names.len() >= MAX_NAMES {
        tracing::warn!(key, "too many plugin view names; no keymap context");
        return None;
    }
    let slot = u16::try_from(names.len()).ok().map(CtxSlot)?;
    // Leaked on purpose: `Context::name` is `&'static str`, and the names
    // are bounded by `MAX_NAMES`.
    names.push(Box::leak(key.to_owned().into_boxed_str()));
    Some(slot)
}

/// The slot `name` was interned under, if it was.
pub fn find(name: &str) -> Option<CtxSlot> {
    let names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    names
        .iter()
        .position(|n| *n == name)
        .and_then(|at| u16::try_from(at).ok())
        .map(CtxSlot)
}

/// The name of `slot`: the view's config key. A slot this module did not
/// hand out reads `plugin`.
pub fn name(slot: CtxSlot) -> &'static str {
    let names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    names.get(usize::from(slot.0)).copied().unwrap_or("plugin")
}

/// Where a binding of a plugin action comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyOrigin {
    /// The plugin suggested it.
    Suggested,
    /// The user's `[plugin-…]` table.
    User,
}

/// The live keys of one plugin action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBinding {
    /// The action's id within the view.
    pub action: String,
    /// Its chords, in the order written.
    pub chords: Vec<KeyChord>,
    /// Who chose them.
    pub origin: KeyOrigin,
}

/// Why a key is not bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LostWhy {
    /// hexe binds the chord in `context` to the action titled `title`.
    UsedBy {
        /// `[global]` or the pane's context.
        context: Context,
        /// The winning action's palette title.
        title: &'static str,
    },
    /// The view's own table already gives the chord to this plugin action.
    UsedByAction(String),
    /// The text is not a chord.
    BadChord,
}

/// A key that was suggested (or bound by the user) and is not live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostKey {
    /// The key as written by the plugin, or the chord's canonical text.
    pub key: String,
    /// The chord, when the text was one.
    pub chord: Option<KeyChord>,
    /// The plugin action it was meant for.
    pub action: String,
    /// Who asked for it.
    pub origin: KeyOrigin,
    /// Why it lost.
    pub why: LostWhy,
}

/// One live plugin view in the keymap: its context, its bindings and what
/// did not get bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginKeys {
    /// The tab the bindings run their actions in.
    pub tab: TabId,
    /// The table's name (the view's config key).
    pub name: &'static str,
    /// The contexts of the view's panes: a chord one of them binds is
    /// never the plugin's.
    panes: Vec<Context>,
    /// What the plugin suggested, as registered.
    hints: Vec<KeyHint>,
    /// The action ids of the view's newest model, once one arrived.
    actions: Option<Vec<String>>,
    /// The live keys of the plugin's actions, one entry per action.
    pub bound: Vec<PluginBinding>,
    /// The keys that are not live, in the order they were considered.
    pub lost: Vec<LostKey>,
    /// hexe's own actions bound in the table ([`HOST_KEYS`] and the
    /// user's dotted ids).
    host: Vec<(Action, Vec<KeyChord>)>,
    /// User entries naming a dotted id that is no action of hexe's.
    unknown_host: Vec<String>,
}

impl PluginKeys {
    /// The live chords of plugin action `id`.
    pub fn chords(&self, id: &str) -> &[KeyChord] {
        self.bound
            .iter()
            .find(|b| b.action == id)
            .map_or(&[][..], |b| b.chords.as_slice())
    }

    /// The live chords of hexe's `action` declared in this table.
    pub fn host_chords(&self, action: &Action) -> &[KeyChord] {
        self.host
            .iter()
            .find(|(a, _)| a == action)
            .map_or(&[][..], |(_, c)| c.as_slice())
    }

    /// Who chose the live keys of plugin action `id`.
    pub fn origin(&self, id: &str) -> Option<KeyOrigin> {
        self.bound.iter().find(|b| b.action == id).map(|b| b.origin)
    }

    /// The ids the user bound in the table that name nothing: a plugin
    /// action neither suggested nor in the newest model (empty until a
    /// model arrived, since only the model says what the view can run),
    /// and dotted ids that are no action of hexe's.
    pub fn unresolved(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        if let Some(actions) = &self.actions {
            for b in &self.bound {
                let known = actions.contains(&b.action)
                    || self.hints.iter().any(|h| h.action.as_str() == b.action);
                if b.origin == KeyOrigin::User && !known {
                    out.push(&b.action);
                }
            }
        }
        out.extend(self.unknown_host.iter().map(String::as_str));
        out
    }

    /// True when a suggested key lost to hexe or to the user (the moment
    /// the live tip waits for).
    pub fn suggestion_lost(&self) -> bool {
        self.lost.iter().any(|l| l.origin == KeyOrigin::Suggested)
    }
}

/// The user's `[plugin-…]` tables, as written: table name → id → chords.
pub(super) type UserTables = BTreeMap<String, BTreeMap<String, Vec<KeyChord>>>;

impl Keymap {
    /// Every context that can hold bindings now: the built-in ones
    /// ([`Context::ALL`], `Global` first) and then the context of each
    /// live plugin view. What lists, checks or documents "all contexts"
    /// iterates this, never `Context::ALL` alone.
    pub fn contexts(&self) -> impl Iterator<Item = Context> + '_ {
        Context::ALL.into_iter().chain(
            self.plugin_views
                .keys()
                .map(|slot| Context::PluginView(*slot)),
        )
    }

    /// The names of the `[plugin-…]` tables the user's files hold, loaded
    /// or not.
    #[cfg(test)]
    pub fn plugin_tables(&self) -> impl Iterator<Item = &str> {
        self.plugin_user.keys().map(String::as_str)
    }

    /// The user's entries of table `name`: id → chords.
    #[cfg(test)]
    pub(crate) fn plugin_table(&self, name: &str) -> Option<&BTreeMap<String, Vec<KeyChord>>> {
        self.plugin_user.get(name)
    }

    /// Registers the plugin view whose config key is `key`, shown in tab
    /// `tab`, with the keys the plugin `hints` at and the contexts of its
    /// panes. Returns the view's context: its table is built from the
    /// suggestions, hexe's own keys and the user's `[<key>]` table (see
    /// the module docs for who wins). Registering a key again replaces
    /// its entry. `None` when the view can have no context of its own
    /// ([`intern`]).
    pub fn register_plugin_view(
        &mut self,
        key: &str,
        tab: TabId,
        hints: &[KeyHint],
        panes: &[Context],
    ) -> Option<Context> {
        let slot = intern(key)?;
        let actions = self.plugin_views.remove(&slot).and_then(|old| old.actions);
        self.plugin_views.insert(
            slot,
            PluginKeys {
                tab,
                name: name(slot),
                panes: panes.to_vec(),
                hints: hints.to_vec(),
                actions,
                bound: Vec::new(),
                lost: Vec::new(),
                host: Vec::new(),
                unknown_host: Vec::new(),
            },
        );
        self.rebuild_plugin_view(slot);
        Some(Context::PluginView(slot))
    }

    /// Forgets the plugin view of `context`: its bindings stop resolving.
    /// The user's table stays.
    pub fn unregister_plugin_view(&mut self, context: Context) {
        if let Context::PluginView(slot) = context {
            self.plugin_views.remove(&slot);
            self.index.remove(&context);
        }
    }

    /// The live plugin view of `context`.
    pub fn plugin_keys(&self, context: Context) -> Option<&PluginKeys> {
        match context {
            Context::PluginView(slot) => self.plugin_views.get(&slot),
            _ => None,
        }
    }

    /// The live plugin view whose table is named `name`.
    pub fn plugin_keys_named(&self, name: &str) -> Option<&PluginKeys> {
        self.plugin_views.values().find(|k| k.name == name)
    }

    /// Records the action ids of the view's newest model (what
    /// [`PluginKeys::unresolved`] is measured against). True when that
    /// changed.
    pub fn set_plugin_actions(&mut self, context: Context, ids: Vec<String>) -> bool {
        let Context::PluginView(slot) = context else {
            return false;
        };
        match self.plugin_views.get_mut(&slot) {
            Some(keys) if keys.actions.as_ref() != Some(&ids) => {
                keys.actions = Some(ids);
                true
            }
            _ => false,
        }
    }

    /// Takes over the live plugin views of `old` (a keymap that was
    /// replaced by a reload): each is registered again, against this
    /// keymap's `[global]`, pane contexts and user tables.
    pub fn adopt_plugin_views(&mut self, old: &Keymap) {
        // PC3: the plugin commands registered now, too (their chords are
        // `[global]` ones the views are measured against).
        self.set_plugin_commands(old.plugin_cmds.live.clone());
        for (slot, keys) in &old.plugin_views {
            let mut keys = keys.clone();
            keys.bound.clear();
            keys.lost.clear();
            keys.host.clear();
            keys.unknown_host.clear();
            self.plugin_views.insert(*slot, keys);
        }
        self.rebuild_plugin_views();
    }

    /// Builds the tables of every live plugin view again.
    pub(super) fn rebuild_plugin_views(&mut self) {
        let slots: Vec<CtxSlot> = self.plugin_views.keys().copied().collect();
        for slot in slots {
            self.rebuild_plugin_view(slot);
        }
    }

    /// Builds the table of plugin view `slot`: who gets which chord.
    fn rebuild_plugin_view(&mut self, slot: CtxSlot) {
        let context = Context::PluginView(slot);
        let Some(mut keys) = self.plugin_views.remove(&slot) else {
            return;
        };
        keys.bound.clear();
        keys.lost.clear();
        keys.host.clear();
        keys.unknown_host.clear();
        let user = self.plugin_user.get(keys.name);

        // The plugin's actions: the suggestions, replaced per action by
        // the user's entry (an empty list unbinds).
        let mut wanted: Vec<(String, Vec<KeyChord>, KeyOrigin)> = Vec::new();
        for hint in &keys.hints {
            let id = hint.action.as_str();
            if !valid_action_id(id) || user.is_some_and(|u| u.contains_key(id)) {
                continue;
            }
            match hint.key.parse::<KeyChord>() {
                Ok(chord) => match wanted.iter_mut().find(|(a, _, _)| a == id) {
                    Some((_, chords, _)) if !chords.contains(&chord) => chords.push(chord),
                    Some(_) => {}
                    None => wanted.push((id.to_owned(), vec![chord], KeyOrigin::Suggested)),
                },
                Err(_) => keys.lost.push(LostKey {
                    key: hint.key.clone(),
                    chord: None,
                    action: id.to_owned(),
                    origin: KeyOrigin::Suggested,
                    why: LostWhy::BadChord,
                }),
            }
        }
        // hexe's own actions in the table: its defaults, replaced per
        // action by the user's dotted entries.
        let mut host: Vec<(Action, Vec<KeyChord>)> = Vec::new();
        for (id, chord) in HOST_KEYS {
            if user.is_some_and(|u| u.contains_key(*id)) {
                continue;
            }
            if let (Some(action), Ok(chord)) = (Action::from_id(id), chord.parse::<KeyChord>()) {
                host.push((action, vec![chord]));
            }
        }
        let mut user_plugin: Vec<(String, Vec<KeyChord>, KeyOrigin)> = Vec::new();
        for (id, chords) in user.into_iter().flatten() {
            if valid_action_id(id) {
                user_plugin.push((id.clone(), chords.clone(), KeyOrigin::User));
            } else if let Some(action) = Action::from_id(id) {
                host.push((action, chords.clone()));
            } else {
                keys.unknown_host.push(id.clone());
            }
        }

        // Who gets each chord: the user's and hexe's entries first, then
        // the suggestions, so a suggestion never takes a chord from either.
        let mut index: std::collections::HashMap<KeyChord, Action> =
            std::collections::HashMap::new();
        let mut owner: BTreeMap<KeyChord, String> = BTreeMap::new();
        for (action, chords) in host {
            let mut live = Vec::new();
            for chord in chords {
                // The pane's own binding is innermost: it would win.
                if keys.panes.iter().any(|p| self.bound(*p, &chord).is_some()) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(free) = index.entry(chord) {
                    free.insert(action.clone());
                    live.push(chord);
                }
            }
            keys.host.push((action, live));
        }
        user_plugin.extend(wanted);
        for (id, chords, origin) in user_plugin {
            let mut live = Vec::new();
            for chord in chords {
                let lose = |why: LostWhy| LostKey {
                    key: chord.to_string(),
                    chord: Some(chord),
                    action: id.clone(),
                    origin,
                    why,
                };
                let pane = keys
                    .panes
                    .iter()
                    .find_map(|p| self.bound(*p, &chord).map(|a| (*p, a.title())));
                if let Some((context, title)) = pane {
                    keys.lost.push(lose(LostWhy::UsedBy { context, title }));
                    continue;
                }
                // A plugin never shadows a `[global]` key; the user may.
                if origin == KeyOrigin::Suggested {
                    if let Some(a) = self.bound(Context::Global, &chord) {
                        keys.lost.push(lose(LostWhy::UsedBy {
                            context: Context::Global,
                            title: a.title(),
                        }));
                        continue;
                    }
                }
                if let Some(taken) = index.get(&chord) {
                    let why = match (taken, owner.get(&chord)) {
                        (_, Some(other)) if *other == id => continue,
                        (_, Some(other)) => LostWhy::UsedByAction(other.clone()),
                        (a, None) => LostWhy::UsedBy {
                            context,
                            title: a.title(),
                        },
                    };
                    keys.lost.push(lose(why));
                    continue;
                }
                index.insert(
                    chord,
                    Action::PluginView {
                        tab: keys.tab,
                        action: id.clone(),
                    },
                );
                owner.insert(chord, id.clone());
                live.push(chord);
            }
            // An entry with no live chord is still an entry of the user's
            // (`[]` unbinds; all of its keys lost): it is listed as theirs.
            if !live.is_empty() || origin == KeyOrigin::User {
                keys.bound.push(PluginBinding {
                    action: id,
                    chords: live,
                    origin,
                });
            }
        }
        self.index.insert(context, index);
        self.plugin_views.insert(slot, keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeymapFile;

    fn chord(s: &str) -> KeyChord {
        s.parse().unwrap()
    }

    fn keymap(user: &str) -> Keymap {
        let mut km = Keymap::defaults().unwrap();
        km.merge(&KeymapFile::parse(user).unwrap()).unwrap();
        km
    }

    fn run(tab: TabId, id: &str) -> Action {
        Action::PluginView {
            tab,
            action: id.to_owned(),
        }
    }

    const TAB: TabId = TabId(16);

    #[test]
    fn table_names_are_bare_keys_under_the_prefix() {
        for ok in ["plugin-hexe-demo-hosts", "plugin-a-b", "plugin-a_1-v_2"] {
            assert!(is_table_name(ok), "{ok}");
        }
        for bad in [
            "plugin-",
            "plugin",
            "plugins-x-y",
            "plugin-A-b",
            "plugin-a.b-v",
            "plugin-a b",
            "list",
            &format!("plugin-{}", "a".repeat(120)),
        ] {
            assert!(!is_table_name(bad), "{bad}");
            assert_eq!(intern(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_name_is_interned_once_and_reads_back() {
        let a = intern("plugin-t-intern-one").unwrap();
        let b = intern("plugin-t-intern-two").unwrap();
        assert_ne!(a, b);
        assert_eq!(intern("plugin-t-intern-one"), Some(a));
        assert_eq!(name(a), "plugin-t-intern-one");
        assert_eq!(find("plugin-t-intern-two"), Some(b));
        assert_eq!(find("plugin-t-intern-never"), None);
        let ctx = Context::PluginView(a);
        assert_eq!(ctx.name(), "plugin-t-intern-one");
        assert_eq!(Context::from_name("plugin-t-intern-one"), Some(ctx));
        assert!(!ctx.is_text_entry() && !ctx.is_generic() && !ctx.is_quick_menu());
    }

    #[test]
    fn a_suggested_key_is_live_in_the_views_chain_only() {
        let mut km = Keymap::defaults().unwrap();
        let hints = [KeyHint::new("n", "note"), KeyHint::new("ctrl+e", "export")];
        let ctx = km
            .register_plugin_view("plugin-t-live-hosts", TAB, &hints, &[Context::List])
            .unwrap();
        let chain = [Context::List, ctx];
        assert_eq!(km.lookup(&chain, &chord("n")), Some(&run(TAB, "note")));
        // Not from another tab's chain, and not from `[global]`.
        assert_eq!(km.lookup(&[Context::List], &chord("n")), None);
        assert_eq!(km.lookup(&[], &chord("n")), None);
        // The labels and the palette find it through the ordinary lookups.
        assert_eq!(km.bindings_for(&run(TAB, "note"), &chain), [chord("n")]);
        assert_eq!(km.declared(ctx, &run(TAB, "note")), [chord("n")]);
        assert!(km.declared(ctx, &run(TabId(99), "note")).is_empty());
        assert!(km.bindings_for(&run(TAB, "nope"), &chain).is_empty());
        let keys = km.plugin_keys(ctx).unwrap();
        assert_eq!(keys.origin("note"), Some(KeyOrigin::Suggested));
        // `ctrl+e` is `[global]`'s external editor: the suggestion loses
        // and is listed, and the key still does what it did.
        assert_eq!(
            km.lookup(&chain, &chord("ctrl+e")),
            Some(&Action::OpenExternalEditor)
        );
        assert_eq!(
            keys.lost,
            [LostKey {
                key: "ctrl+e".to_owned(),
                chord: Some(chord("ctrl+e")),
                action: "export".to_owned(),
                origin: KeyOrigin::Suggested,
                why: LostWhy::UsedBy {
                    context: Context::Global,
                    title: Action::OpenExternalEditor.title(),
                },
            }]
        );
        assert!(keys.suggestion_lost());
        assert!(keys.chords("export").is_empty());
        // hexe's own key of every plugin view.
        let space = Action::from_id("leader.open").unwrap();
        assert_eq!(km.lookup(&chain, &chord("space")), Some(&space));
        assert_eq!(km.declared(ctx, &space), [chord("space")]);
        // Gone with the view.
        km.unregister_plugin_view(ctx);
        assert_eq!(km.lookup(&chain, &chord("n")), None);
        assert_eq!(km.plugin_keys(ctx), None);
    }

    #[test]
    fn a_suggestion_loses_to_the_pane_context_and_to_hexes_own_keys() {
        let mut km = Keymap::defaults().unwrap();
        let hints = [
            KeyHint::new("g", "flag"),
            KeyHint::new("space", "mark"),
            KeyHint::new("not a key", "odd"),
            KeyHint::new("x", "one"),
            KeyHint::new("x", "two"),
            KeyHint::new("x", "one"),
        ];
        let ctx = km
            .register_plugin_view("plugin-t-lose-hosts", TAB, &hints, &[Context::List])
            .unwrap();
        let chain = [Context::List, ctx];
        // `g` stays the list's Go to top; `space` stays the Space menu.
        assert_eq!(km.lookup(&chain, &chord("g")), Some(&Action::ScrollTop));
        assert_eq!(
            km.lookup(&chain, &chord("space")),
            Action::from_id("leader.open").as_ref()
        );
        assert_eq!(km.lookup(&chain, &chord("x")), Some(&run(TAB, "one")));
        let keys = km.plugin_keys(ctx).unwrap();
        let lost: Vec<(&str, &str, &LostWhy)> = keys
            .lost
            .iter()
            .map(|l| (l.key.as_str(), l.action.as_str(), &l.why))
            .collect();
        assert_eq!(
            lost,
            [
                ("not a key", "odd", &LostWhy::BadChord),
                (
                    "g",
                    "flag",
                    &LostWhy::UsedBy {
                        context: Context::List,
                        title: Action::ScrollTop.title()
                    }
                ),
                (
                    "space",
                    "mark",
                    &LostWhy::UsedBy {
                        context: ctx,
                        title: "Open Space menu"
                    }
                ),
                ("x", "two", &LostWhy::UsedByAction("one".to_owned())),
            ]
        );
        // Only what is live is bound.
        assert_eq!(
            keys.bound,
            [PluginBinding {
                action: "one".to_owned(),
                chords: vec![chord("x")],
                origin: KeyOrigin::Suggested,
            }]
        );
    }

    #[test]
    fn the_users_table_wins_over_the_suggestions() {
        let mut km = keymap(
            r#"
            [plugin-t-user-hosts]
            "note" = "f7"
            "export" = []
            "ghost" = "f10"
            "plugin_view.actions" = "a"
            "leader.open" = []
            "no.such_action" = "f12"
            "#,
        );
        let hints = [
            KeyHint::new("n", "note"),
            KeyHint::new("e", "export"),
            // The user gave `f7` to `note`: this suggestion loses to it.
            KeyHint::new("f7", "refresh"),
        ];
        let ctx = km
            .register_plugin_view("plugin-t-user-hosts", TAB, &hints, &[Context::List])
            .unwrap();
        let chain = [Context::List, ctx];
        assert_eq!(km.lookup(&chain, &chord("f7")), Some(&run(TAB, "note")));
        // The suggested key of an action the user rebound is not bound.
        assert_eq!(km.lookup(&chain, &chord("n")), None);
        // `[]` unbinds.
        assert_eq!(km.lookup(&chain, &chord("e")), None);
        // A dotted id is an action of hexe's.
        assert_eq!(
            km.lookup(&chain, &chord("a")),
            Some(&Action::PluginViewActions)
        );
        // hexe's own default was unbound by the user.
        assert_eq!(km.lookup(&chain, &chord("space")), None);
        let keys = km.plugin_keys(ctx).unwrap();
        assert_eq!(keys.origin("note"), Some(KeyOrigin::User));
        assert_eq!(keys.chords("export"), []);
        assert_eq!(
            keys.lost
                .iter()
                .map(|l| (l.key.as_str(), l.action.as_str(), l.origin))
                .collect::<Vec<_>>(),
            [("f7", "refresh", KeyOrigin::Suggested)]
        );
        assert_eq!(keys.lost[0].why, LostWhy::UsedByAction("note".to_owned()));
        // Unresolved: the dotted id at once; `ghost` once a model said
        // what the view can run (`export` was suggested, so it is known).
        assert_eq!(keys.unresolved(), ["no.such_action"]);
        assert!(km.set_plugin_actions(ctx, vec!["note".to_owned(), "refresh".to_owned()]));
        assert!(!km.set_plugin_actions(ctx, vec!["note".to_owned(), "refresh".to_owned()]));
        assert_eq!(
            km.plugin_keys(ctx).unwrap().unresolved(),
            ["ghost", "no.such_action"]
        );
        // Bound all the same: the key runs the id, and the view answers
        // that it has no such action.
        assert_eq!(km.lookup(&chain, &chord("f10")), Some(&run(TAB, "ghost")));
        // The user may shadow a `[global]` key in the view's table, as in
        // any context; one the pane takes can never fire and is listed.
        let mut km = keymap(
            r#"
            [plugin-t-user-shadow]
            "note" = ["ctrl+e", "j"]
            "#,
        );
        let ctx = km
            .register_plugin_view("plugin-t-user-shadow", TAB, &[], &[Context::List])
            .unwrap();
        let chain = [Context::List, ctx];
        assert_eq!(km.lookup(&chain, &chord("ctrl+e")), Some(&run(TAB, "note")));
        assert_eq!(km.lookup(&chain, &chord("j")), Some(&Action::ScrollDown));
        let keys = km.plugin_keys(ctx).unwrap();
        assert_eq!(keys.lost.len(), 1);
        assert_eq!(keys.lost[0].origin, KeyOrigin::User);
        assert!(!keys.suggestion_lost());
    }

    #[test]
    fn a_table_of_a_plugin_that_is_not_loaded_is_kept_and_is_no_error() {
        let km = keymap(
            r#"
            [plugin-t-absent-view]
            "anything" = "f7"
            "leader.open" = "f10"
            "#,
        );
        assert!(km.plugin_tables().any(|t| t == "plugin-t-absent-view"));
        let table = km.plugin_table("plugin-t-absent-view").unwrap();
        assert_eq!(table.get("anything"), Some(&vec![chord("f7")]));
        // Nothing of it is live anywhere.
        assert_eq!(km.lookup(&[Context::List], &chord("f7")), None);
        // A later layer replaces per entry, like any other table.
        let mut km = km;
        km.merge(&KeymapFile::parse("[plugin-t-absent-view]\n\"anything\" = \"f8\"\n").unwrap())
            .unwrap();
        let table = km.plugin_table("plugin-t-absent-view").unwrap();
        assert_eq!(table.get("anything"), Some(&vec![chord("f8")]));
        assert_eq!(table.get("leader.open"), Some(&vec![chord("f10")]));
        // A bad chord in one is an error like in any table.
        let mut km = Keymap::defaults().unwrap();
        let bad = KeymapFile::parse("[plugin-t-absent-view]\n\"x\" = \"not a key\"\n").unwrap();
        assert!(matches!(
            km.merge(&bad),
            Err(crate::keymap::KeymapError::BadPluginChord { .. })
        ));
        // Another unknown table still is an unknown context.
        let other = KeymapFile::parse("[plugins]\n\"x\" = \"f6\"\n").unwrap();
        assert!(matches!(
            km.merge(&other),
            Err(crate::keymap::KeymapError::UnknownContext(_))
        ));
    }

    #[test]
    fn contexts_yields_the_live_plugin_contexts_after_the_built_ins() {
        let mut km = Keymap::defaults().unwrap();
        assert_eq!(km.contexts().count(), Context::ALL.len());
        let a = km
            .register_plugin_view("plugin-t-ctx-a", TAB, &[], &[Context::List])
            .unwrap();
        let b = km
            .register_plugin_view("plugin-t-ctx-b", TabId(17), &[], &[Context::List])
            .unwrap();
        let all: Vec<Context> = km.contexts().collect();
        assert_eq!(all.len(), Context::ALL.len() + 2);
        assert_eq!(all[..Context::ALL.len()], Context::ALL);
        assert!(all.contains(&a) && all.contains(&b));
        assert_eq!(
            km.plugin_keys_named("plugin-t-ctx-b").map(|k| k.tab),
            Some(TabId(17))
        );
        // `elsewhere` (the palette's "bound in …") sees plugin contexts.
        let mut km = Keymap::defaults().unwrap();
        let ctx = km
            .register_plugin_view(
                "plugin-t-ctx-c",
                TAB,
                &[KeyHint::new("n", "note")],
                &[Context::List],
            )
            .unwrap();
        assert_eq!(
            km.elsewhere(&run(TAB, "note"), &[Context::Proxy]),
            [(ctx, vec![chord("n")])]
        );
        km.unregister_plugin_view(ctx);
        assert_eq!(km.contexts().count(), Context::ALL.len());
    }

    #[test]
    fn a_reloaded_keymap_adopts_the_live_views() {
        let mut old = Keymap::defaults().unwrap();
        let hints = [KeyHint::new("n", "note")];
        let ctx = old
            .register_plugin_view("plugin-t-adopt-hosts", TAB, &hints, &[Context::List])
            .unwrap();
        old.set_plugin_actions(ctx, vec!["note".to_owned()]);
        // The user edits keymap.toml: `n` now belongs to the list, and the
        // view's table binds another key.
        let mut new = keymap(
            r#"
            [list]
            "nav.search" = ["/", "n"]
            [plugin-t-adopt-hosts]
            "other" = "f6"
            "#,
        );
        new.adopt_plugin_views(&old);
        let chain = [Context::List, ctx];
        assert_eq!(new.lookup(&chain, &chord("n")), Some(&Action::Search));
        assert_eq!(new.lookup(&chain, &chord("f6")), Some(&run(TAB, "other")));
        let keys = new.plugin_keys(ctx).unwrap();
        assert!(keys.suggestion_lost());
        assert_eq!(keys.unresolved(), ["other"]);
        // A registration under the same key again replaces the entry (a
        // tab re-registered in a new slot) and keeps what the model said.
        let again = new
            .register_plugin_view("plugin-t-adopt-hosts", TabId(21), &[], &[Context::List])
            .unwrap();
        assert_eq!(again, ctx);
        assert_eq!(
            new.lookup(&chain, &chord("f6")),
            Some(&run(TabId(21), "other"))
        );
        assert_eq!(new.plugin_keys(ctx).unwrap().unresolved(), ["other"]);
    }
}
