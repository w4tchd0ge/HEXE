//! The keymap editor (J2, `docs/ux/settings.md` §11.1): Settings › Keymap
//! lists every action per keymap context with its live keys, rebinds an
//! action by capturing the next key the terminal delivers, and writes the
//! user's `keymap.toml` through the same pipeline as every other setting
//! (span-level edits, the loader's dry run, one write queue, undo).
//!
//! A context inherits Global's keys: in `[recast]` the rows bound in
//! Global are listed under *From Global*, and giving one a key there adds
//! an entry to `[recast]` only (the Global keys keep working). A key bound
//! to another action **in the same context** is a conflict the loader
//! refuses, so the capture offers to unbind the other action in the same
//! write; a key that hides (or is hidden by) a binding of an outer or
//! inner context is legitimate and only reported, with the same offer.
//!
//! The pure part (rows, analysis of a captured chord, the edits that give
//! an action its keys) takes no `Settings`, so the property test drives it
//! directly; the `impl Settings` block at the end is the UI around it.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::action::{Action, Category};
use crate::config::edit::{self, ApplyError, EditValue, KeyEdit};
use crate::config::KeyLabels;
use crate::keymap::{label, legacy, levels, Context, KeyChord, Keymap, KNOWN_CHAINS};
use crate::tools::recast::input::LineInput;

/// The shipped defaults, parsed once (the editor compares with them to
/// remove an entry instead of writing the default back).
pub fn default_keymap() -> Option<&'static Keymap> {
    static DEFAULTS: OnceLock<Option<Keymap>> = OnceLock::new();
    DEFAULTS.get_or_init(|| Keymap::defaults().ok()).as_ref()
}

/// Every action a keymap can bind (no mouse actions), in palette order.
pub fn bindable() -> Vec<Action> {
    Action::all()
        .into_iter()
        .filter(|a| a.category() != Category::Mouse)
        .collect()
}

/// Which group a binding row is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// The context has an entry for the action (bound, or `[]`).
    Here,
    /// Bound in Global and inherited here (only for other contexts).
    Global,
    /// Bound nowhere this context can see.
    Unbound,
    /// Bound in another context (search results only).
    Elsewhere,
}

impl Group {
    /// The heading above the group.
    pub fn title(self) -> &'static str {
        match self {
            Group::Here => "Bound here",
            Group::Global => "From Global",
            Group::Unbound => "Not bound",
            Group::Elsewhere => "In other contexts",
        }
    }
}

/// One binding row: an action in a context.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyRow {
    /// The context the row edits.
    pub ctx: Context,
    /// The action.
    pub action: Action,
    /// Its group.
    pub group: Group,
}

/// An entry of the user's `keymap.toml`, as the editor reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserEntry {
    /// 1-based line of its value (the current spelling's when there are
    /// several).
    pub line: usize,
    /// Every spelling in the file, `(table, id)`: the current one and old
    /// names (`[repeater] "repeater.send"`) read as this entry.
    pub spellings: Vec<(String, String)>,
}

/// The user's entries by (context, current action id); old table and id
/// names are read as the loader reads them ([`legacy`]). Entries the
/// loader would drop (unknown names) are skipped.
pub fn user_entries(text: Option<&str>) -> HashMap<(Context, String), UserEntry> {
    let mut out: HashMap<(Context, String), UserEntry> = HashMap::new();
    let Some(text) = text else { return out };
    let Ok(doc) = toml_edit::ImDocument::parse(text) else {
        return out;
    };
    for (table_name, item) in doc.as_table().iter() {
        let Some(table) = item.as_table_like() else {
            continue;
        };
        let Some(ctx) =
            legacy::legacy_context(table_name).or_else(|| Context::from_name(table_name))
        else {
            continue;
        };
        for (key, value) in table.iter() {
            let ctx = legacy::moved_context(table_name, key).unwrap_or(ctx);
            let id = legacy::legacy_id(key).unwrap_or_else(|| key.to_owned());
            if Action::from_id(&id).is_none() {
                continue;
            }
            let line = value
                .span()
                .map_or(0, |s| crate::config::Location::of(text, s.start).line);
            let current = table_name == ctx.name() && key == id;
            let e = out.entry((ctx, id)).or_default();
            if current || e.line == 0 {
                e.line = line;
            }
            e.spellings.push((table_name.to_owned(), key.to_owned()));
        }
    }
    out
}

/// `chords` as one TOML value: a string for one chord, else an array
/// (`[]` unbinds).
pub fn chords_value(chords: &[KeyChord]) -> EditValue {
    let items: Vec<String> = chords
        .iter()
        .map(|c| edit::basic_string(&c.to_string()))
        .collect();
    EditValue::Raw(match items.as_slice() {
        [one] => one.clone(),
        _ => format!("[{}]", items.join(", ")),
    })
}

/// The edits that give `action` exactly `chords` in `ctx`: its entry set,
/// or removed when `chords` are the defaults (an editor never writes a
/// default back), then every old spelling of the entry removed (so the new
/// name never meets the old one, which the loader would warn about).
pub fn entry_edits(
    user: &HashMap<(Context, String), UserEntry>,
    ctx: Context,
    action: &Action,
    chords: &[KeyChord],
) -> Vec<KeyEdit> {
    let id = action.id();
    let table = [ctx.name()];
    let is_default = default_keymap().is_some_and(|d| d.declared(ctx, action) == chords);
    let mut out = vec![if is_default {
        KeyEdit::remove(&table, id)
    } else {
        KeyEdit::set(&table, id, chords_value(chords))
    }];
    if let Some(e) = user.get(&(ctx, id.to_owned())) {
        for (t, k) in &e.spellings {
            if !(t == ctx.name() && k == id) {
                out.push(KeyEdit::remove(&[t.as_str()], k));
            }
        }
    }
    out
}

/// The edits that reset `action` in `ctx` to its default keys.
pub fn reset_edits(
    user: &HashMap<(Context, String), UserEntry>,
    ctx: Context,
    action: &Action,
) -> Vec<KeyEdit> {
    let chords = default_keymap()
        .map(|d| d.declared(ctx, action).to_vec())
        .unwrap_or_default();
    entry_edits(user, ctx, action, &chords)
}

/// `text` with `edits` applied in order. Keymap edits, so an emptied
/// `[context]` header is dropped (QA-265: byte-exact undo of a first bind).
pub fn candidate(text: &str, edits: &[KeyEdit]) -> Result<String, ApplyError> {
    let mut next = text.to_owned();
    for e in edits {
        next = edit::apply_keymap(&next, e)?;
    }
    Ok(next)
}

/// Where a captured key goes in the action's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Replaces key `n`.
    Replace(usize),
    /// Is added after the others.
    Add,
}

/// The action's keys after `chord` lands in `slot` (no duplicates).
pub fn desired(current: &[KeyChord], slot: Slot, chord: KeyChord) -> Vec<KeyChord> {
    let mut v = current.to_vec();
    match slot {
        Slot::Replace(i) if i < v.len() => {
            if let Some(c) = v.get_mut(i) {
                *c = chord;
            }
        }
        _ => v.push(chord),
    }
    let mut out: Vec<KeyChord> = Vec::with_capacity(v.len());
    for c in v {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// What binding `chord` to an action in a context would do.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// The chord.
    pub chord: KeyChord,
    /// It is already one of the action's keys here.
    pub already: bool,
    /// Another action has it in the same context: one of the two would
    /// never fire, so the loader refuses the pair.
    pub same: Option<Action>,
    /// Bindings of outer contexts it hides wherever the context is
    /// focused (`[global] tab.next` under `[recast]`).
    pub hides: Vec<(Context, Action)>,
    /// Bindings of inner contexts that win over it there.
    pub hidden_by: Vec<(Context, Action)>,
    /// Text fields inside the context where the key types instead.
    pub types_in: Vec<Context>,
    /// The context is a text field and the key types there: binding it
    /// takes the character away from typing.
    pub steals_typing: bool,
    /// Only the kitty keyboard protocol delivers it.
    pub kitty: bool,
    /// What a terminal without the protocol sends instead (`Tab` for
    /// `Ctrl+I`); `None` with `kitty` means nothing arrives.
    pub collapse: Option<KeyChord>,
    /// Kitty-only chords a legacy terminal delivers as this one.
    pub twins: Vec<KeyChord>,
    /// Windows' AltGr arrives as this chord on some layouts (it types a
    /// character there).
    pub altgr: bool,
}

impl Analysis {
    /// The other binding the capture offers to unbind, if any: the
    /// same-context conflict first, then an inner binding that hides this
    /// one, then the outer one it hides.
    pub fn offer(&self, ctx: Context) -> Option<(Context, Action)> {
        if let Some(a) = &self.same {
            return Some((ctx, a.clone()));
        }
        self.hidden_by
            .first()
            .or_else(|| self.hides.first())
            .cloned()
    }
}

fn push_unique<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

/// Analyses `chord` for `action` in `ctx` against the live `keymap` and
/// every focus chain the UI produces ([`KNOWN_CHAINS`]).
pub fn analyse(keymap: &Keymap, ctx: Context, action: &Action, chord: KeyChord) -> Analysis {
    let already = keymap.declared(ctx, action).contains(&chord);
    let same = keymap.bound(ctx, &chord).filter(|a| *a != action).cloned();
    let mut hides = Vec::new();
    let mut hidden_by = Vec::new();
    let mut types_in = Vec::new();
    let typing = chord.is_text_input();
    for chain in KNOWN_CHAINS {
        let lv: Vec<Context> = levels(chain).collect();
        let Some(i) = lv.iter().position(|c| *c == ctx) else {
            continue;
        };
        let mut reached = true;
        for inner in lv.iter().take(i) {
            if let Some(other) = keymap.bound(*inner, &chord) {
                if other != action {
                    push_unique(&mut hidden_by, (*inner, other.clone()));
                }
                reached = false;
                break;
            }
            if inner.is_text_entry() && typing {
                push_unique(&mut types_in, *inner);
                reached = false;
                break;
            }
        }
        if !reached {
            continue;
        }
        for outer in lv.iter().skip(i + 1) {
            if let Some(other) = keymap.bound(*outer, &chord) {
                if other != action {
                    push_unique(&mut hides, (*outer, other.clone()));
                }
                break;
            }
        }
    }
    let kitty = chord.needs_enhanced_keyboard();
    Analysis {
        chord,
        already,
        same,
        hides,
        hidden_by,
        types_in,
        steals_typing: ctx.is_text_entry() && typing,
        kitty,
        collapse: if kitty { chord.legacy_collapse() } else { None },
        twins: chord.legacy_twins(),
        altgr: chord.mods.ctrl && chord.mods.alt && chord.text().is_some(),
    }
}

/// The search word that keeps only [`alt_only`] bindings.
pub const ALT_ONLY: &str = "alt-only";

/// True if `chords` lean on Alt alone (`docs/ux/keymap-no-alt.md`): every
/// key is an Alt chord, and the first is not a kitty-only chord (a
/// kitty-only primary with an Alt fallback is the decided rule, not a
/// problem).
pub fn alt_only(chords: &[KeyChord]) -> bool {
    let Some(first) = chords.first() else {
        return false;
    };
    !first.needs_enhanced_keyboard() && chords.iter().all(|c| c.mods.alt)
}

/// True for a key that types in a text field (a character, Space, Enter,
/// Tab): it may be pasted text when the terminal has no bracketed paste
/// (QA-266).
pub fn typed(chord: KeyChord) -> bool {
    chord.is_text_input()
        || chord == KeyChord::new(crate::keymap::Mods::NONE, crate::keymap::chord::Key::Tab)
}

/// True if `action` / `chords` match every word of `query` (lowercase):
/// in its title, its id, or a key (`ctrl+e`, `Ctrl+E`); the word
/// [`ALT_ONLY`] keeps only [`alt_only`] bindings.
pub fn matches(action: &Action, chords: &[KeyChord], query: &str, labels: KeyLabels) -> bool {
    let title = action.title().to_lowercase();
    let id = action.id();
    let keys: Vec<String> = chords
        .iter()
        .flat_map(|c| [c.to_string(), label::full(c, labels).to_lowercase()])
        .collect();
    query.split_whitespace().all(|w| {
        let w = w.strip_prefix('/').unwrap_or(w);
        if w == ALT_ONLY {
            return alt_only(chords);
        }
        title.contains(w) || id.contains(w) || keys.iter().any(|k| k.contains(w))
    })
}

/// The binding rows of `ctx` (see the module docs), filtered by `query`.
/// Without a query a context other than Global lists what it binds and
/// what it inherits; the search adds the actions bound nowhere here and
/// the matches of the other contexts.
pub fn rows(keymap: &Keymap, ctx: Context, query: &str, labels: KeyLabels) -> Vec<KeyRow> {
    let all = bindable();
    let order: HashMap<&'static str, usize> =
        all.iter().enumerate().map(|(i, a)| (a.id(), i)).collect();
    let rank = |a: &Action| {
        (
            a.category(),
            order.get(a.id()).copied().unwrap_or(usize::MAX),
        )
    };
    let q = query.trim().to_lowercase();
    let ok = |a: &Action, chords: &[KeyChord]| q.is_empty() || matches(a, chords, &q, labels);
    let mut out: Vec<KeyRow> = Vec::new();
    let push_group = |group: Group, mut v: Vec<(Context, Action)>, out: &mut Vec<KeyRow>| {
        v.sort_by_key(|(c, a)| (*c, rank(a)));
        out.extend(
            v.into_iter()
                .map(|(ctx, action)| KeyRow { ctx, action, group }),
        );
    };
    let here: Vec<(Context, Action)> = keymap
        .entries_in(ctx)
        .into_iter()
        .filter(|(a, chords)| a.category() != Category::Mouse && ok(a, chords))
        .map(|(a, _)| (ctx, a.clone()))
        .collect();
    push_group(Group::Here, here, &mut out);
    if ctx != Context::Global {
        let inherited: Vec<(Context, Action)> = keymap
            .declared_in(Context::Global)
            .into_iter()
            .filter(|(a, chords)| !keymap.has_entry(ctx, a) && ok(a, chords))
            .map(|(a, _)| (ctx, a.clone()))
            .collect();
        push_group(Group::Global, inherited, &mut out);
    }
    if ctx == Context::Global || !q.is_empty() {
        let unbound: Vec<(Context, Action)> = all
            .iter()
            .filter(|a| !keymap.has_entry(ctx, a))
            .filter(|a| ctx == Context::Global || keymap.declared(Context::Global, a).is_empty())
            .filter(|a| ok(a, &[]))
            .map(|a| (ctx, a.clone()))
            .collect();
        push_group(Group::Unbound, unbound, &mut out);
    }
    if !q.is_empty() {
        let elsewhere: Vec<(Context, Action)> = keymap
            .contexts()
            .filter(|c| *c != ctx && *c != Context::Global)
            .flat_map(|c| {
                keymap
                    .declared_in(c)
                    .into_iter()
                    .filter(|(a, chords)| ok(a, chords))
                    .map(move |(a, _)| (c, a.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        push_group(Group::Elsewhere, elsewhere, &mut out);
    }
    out
}

/// A button of the capture panel.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureButton {
    /// Bind the captured key.
    Bind,
    /// Bind it and unbind the other action's binding of it (in that
    /// context), in one write.
    BindUnbinding(Context, Action),
    /// Capture another key.
    Retry,
    /// Close the panel.
    Cancel,
}

/// The capture panel after a key arrived.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    /// What the terminal reported.
    pub raw: String,
    /// The chord, if hexe can bind the key.
    pub chord: Option<KeyChord>,
    /// What binding it would do.
    pub analysis: Option<Analysis>,
    /// The buttons, each with the dry run's verdict (`Err`: why the loader
    /// would refuse it).
    pub buttons: Vec<(CaptureButton, Result<(), String>)>,
    /// The selected button.
    pub selected: usize,
}

/// Where a capture is.
#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// Waiting for the key: keys arrive raw ([`Action::CapturedKey`]).
    Waiting,
    /// Showing what arrived.
    Review(Box<Review>),
}

/// An open capture: the key for `action` in `ctx`.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    /// The context written.
    pub ctx: Context,
    /// The action.
    pub action: Action,
    /// Replace a key or add one.
    pub slot: Slot,
    /// Waiting or reviewing.
    pub stage: Stage,
}

/// The keymap editor's state inside Settings.
#[derive(Debug, Clone)]
pub struct Keys {
    /// The context shown.
    pub ctx: Context,
    /// The search text (applied).
    pub query: String,
    /// The search field while it is open.
    pub search: Option<LineInput>,
    /// The binding rows (rebuilt when the keymap, context or search
    /// changes).
    pub rows: Vec<KeyRow>,
    /// The selected key chip of the selected row (its last chip is
    /// `+ add`).
    pub chip: usize,
    /// The open capture.
    pub capture: Option<Capture>,
    /// The user's entries in `keymap.toml`.
    pub user: HashMap<(Context, String), UserEntry>,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            ctx: Context::Global,
            query: String::new(),
            search: None,
            rows: Vec::new(),
            chip: 0,
            capture: None,
            user: HashMap::new(),
        }
    }
}

impl Keys {
    /// Rebuilds the rows from `keymap` and the user's entries from `text`.
    pub fn rebuild(&mut self, keymap: &Keymap, text: Option<&str>, labels: KeyLabels) {
        self.user = user_entries(text);
        self.refilter(keymap, labels);
    }

    /// Rebuilds the rows only (context or search changed).
    pub fn refilter(&mut self, keymap: &Keymap, labels: KeyLabels) {
        self.rows = rows(keymap, self.ctx, &self.query, labels);
    }

    /// True if `keymap.toml` has an entry for `action` in `ctx`.
    pub fn overridden(&self, ctx: Context, action: &Action) -> bool {
        self.user.contains_key(&(ctx, action.id().to_owned()))
    }

    /// The line of that entry.
    pub fn line(&self, ctx: Context, action: &Action) -> Option<usize> {
        self.user
            .get(&(ctx, action.id().to_owned()))
            .map(|e| e.line)
            .filter(|l| *l > 0)
    }

    /// True while a capture waits for its key.
    pub fn waiting(&self) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|c| c.stage == Stage::Waiting)
    }
}

/// The keys of `row` the user can select and change (the inherited Global
/// keys of a *From Global* row are edited in Global).
pub fn editable_chords<'a>(keymap: &'a Keymap, row: &KeyRow) -> &'a [KeyChord] {
    match row.group {
        Group::Here | Group::Elsewhere => keymap.declared(row.ctx, &row.action),
        Group::Global | Group::Unbound => &[],
    }
}

/// The keys of `action` in `ctx` without `chord` (the other side of a
/// conflict, unbound).
pub fn without(keymap: &Keymap, ctx: Context, action: &Action, chord: KeyChord) -> Vec<KeyChord> {
    keymap
        .declared(ctx, action)
        .iter()
        .copied()
        .filter(|c| *c != chord)
        .collect()
}

/// Actions that keep, in Global, a key every terminal sends (QA-260):
/// without Quit a keyboard user cannot leave, without the command palette
/// nothing else (Settings › Keymap included) is reachable by keyboard to
/// put a key back.
pub fn essential() -> [Action; 2] {
    [Action::Quit, Action::CommandPalette]
}

/// True if `action` has a Global key that needs no kitty protocol.
fn reachable(keymap: &Keymap, action: &Action) -> bool {
    keymap
        .declared(Context::Global, action)
        .iter()
        .any(|c| !c.needs_enhanced_keyboard())
}

/// Why going from `before` to `after` locks the keyboard out: an
/// [`essential`] action that had a Global key every terminal sends has
/// none left (a file that already lacks one is not judged again).
pub fn stranded(before: &Keymap, after: &Keymap) -> Option<String> {
    let a = essential()
        .into_iter()
        .find(|a| reachable(before, a) && !reachable(after, a))?;
    // QA-332: lead with the reason, so when the status-bar toast is cut at
    // 80 columns the kind of key still needed stays readable (the action
    // name is what gets trimmed, not the "non-kitty" part).
    Some(if after.declared(Context::Global, &a).is_empty() {
        format!("needs any key · {}", a.title())
    } else {
        format!("needs a non-kitty key · {}", a.title())
    })
}

/// The edits a capture button writes (`None` for Retry / Cancel).
pub fn button_edits(
    keymap: &Keymap,
    user: &HashMap<(Context, String), UserEntry>,
    cap: &Capture,
    chord: KeyChord,
    button: &CaptureButton,
) -> Option<Vec<KeyEdit>> {
    let current = keymap.declared(cap.ctx, &cap.action);
    let mine = desired(current, cap.slot, chord);
    let mut edits = entry_edits(user, cap.ctx, &cap.action, &mine);
    match button {
        CaptureButton::Bind => {}
        CaptureButton::BindUnbinding(ctx, other) => {
            let rest = without(keymap, *ctx, other, chord);
            edits.extend(entry_edits(user, *ctx, other, &rest));
        }
        CaptureButton::Retry | CaptureButton::Cancel => return None,
    }
    Some(edits)
}

/// The buttons of a review of `chord` (each `Bind…` still to be dry-run).
pub fn buttons_for(ctx: Context, a: &Analysis) -> Vec<CaptureButton> {
    let mut out = Vec::new();
    if !a.already {
        if a.same.is_none() {
            out.push(CaptureButton::Bind);
        }
        if let Some((c, other)) = a.offer(ctx) {
            out.push(CaptureButton::BindUnbinding(c, other));
        }
    }
    out.push(CaptureButton::Retry);
    out.push(CaptureButton::Cancel);
    out
}

#[cfg(test)]
mod tests;
