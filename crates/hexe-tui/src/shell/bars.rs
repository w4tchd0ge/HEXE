//! Bar slots (F13, `docs/arch/semantic-tree.md` §8.2): the top bar and the
//! left bar (the rail) each have three slots, and every entry declares a
//! default slot and order here, once, for the tree builder and the
//! renderer alike. `[ui.bars]` moves, reorders and hides entries by id
//! ([`BarLayout::from_config`]); the `Bar` role packs each slot
//! ([`crate::ui::roles::bar`]), so adding or removing an entry snaps.
//!
//! An entry's node id never includes its slot (the `BarSlot` node is
//! transparent for ids, [`crate::tree::build::transparent`]), so a config
//! move keeps `#stats/findings`.

use std::collections::{BTreeMap, HashMap};

use hexe_core::tree::{BarEdge, SlotPos};
use serde::Deserialize;

/// One bar entry's defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryDef {
    /// The node key and the `[ui.bars]` key: `findings`.
    pub id: &'static str,
    /// The bar it sits on.
    pub edge: BarEdge,
    /// Its default slot.
    pub slot: SlotPos,
    /// Its default order in the slot, ascending.
    pub order: i16,
}

/// An [`EntryDef`] (const).
pub const fn def(id: &'static str, edge: BarEdge, slot: SlotPos, order: i16) -> EntryDef {
    EntryDef {
        id,
        edge,
        slot,
        order,
    }
}

/// The built-in entries of both bars (F11, F12: Findings right, the
/// Apprentice at the rail's bottom; F3: no proxy block).
pub const ENTRIES: &[EntryDef] = &[
    def("intercept", BarEdge::Top, SlotPos::Start, 10),
    def("held", BarEdge::Top, SlotPos::Start, 20),
    def("rules", BarEdge::Top, SlotPos::Start, 30),
    def("upstream", BarEdge::Top, SlotPos::Start, 35),
    def("ext", BarEdge::Top, SlotPos::Start, 40),
    def("traffic", BarEdge::Top, SlotPos::Mid, 10),
    def("ram", BarEdge::Top, SlotPos::Mid, 20),
    def("findings", BarEdge::Top, SlotPos::End, 10),
    def("project", BarEdge::Top, SlotPos::End, 20),
    def("clock", BarEdge::Top, SlotPos::End, 30),
    def("project", BarEdge::Left, SlotPos::Start, 10),
    def("lenses", BarEdge::Left, SlotPos::Start, 20),
    def("bench", BarEdge::Left, SlotPos::Start, 30),
    def("apprentice", BarEdge::Left, SlotPos::End, 10),
];

/// The built-in entry `id` of `edge`.
pub fn entry(edge: BarEdge, id: &str) -> Option<EntryDef> {
    ENTRIES
        .iter()
        .find(|e| e.edge == edge && e.id == id)
        .copied()
}

/// The node key of `edge`'s bar under the window root: `stats`, `rail`.
pub fn bar_key(edge: BarEdge) -> &'static str {
    match edge {
        BarEdge::Top => "stats",
        BarEdge::Left => "rail",
    }
}

/// The id of `edge`'s bar node.
pub fn bar_id(edge: BarEdge) -> hexe_core::tree::NodeId {
    hexe_core::tree::NodeId::root(&crate::dispatch::root_key())
        .child(&hexe_core::tree::NodeKey::slot(bar_key(edge)))
}

/// The id of entry `id` on `edge`'s bar: the bar's id and the entry's key,
/// whatever slot it sits in (the slot is transparent for ids).
pub fn entry_id(edge: BarEdge, id: &str) -> hexe_core::tree::NodeId {
    bar_id(edge).child(&entry_key(id))
}

/// The node key of entry `id`: a plugin's `plugin:<id>:<key>`, else the
/// id as a slot.
pub fn entry_key(id: &str) -> hexe_core::tree::NodeKey {
    hexe_core::tree::NodeKey::Slot(id.to_owned().into())
}

/// A view's own left-bar page (F9, §8.2): its entries and the width it
/// asks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidePage {
    /// Its entries (edge `Left`; ids unique to the view, never a slot
    /// name).
    pub entries: Vec<EntryDef>,
    /// Cells the page asks for; `None`: the bar's own
    /// ([`crate::shell::levels::RAIL`]).
    pub width: Option<u16>,
}

/// The left bar's width in a terminal `screen` cells wide: the page's ask
/// clamped to `RAIL ..= screen / 3`, else [`crate::shell::levels::RAIL`].
pub fn side_width(page: Option<&SidePage>, screen: u16) -> u16 {
    let base = crate::shell::levels::RAIL;
    match page.and_then(|p| p.width) {
        Some(w) => w.min(screen / 3).max(base),
        None => base,
    }
}

/// Where an entry sits after `[ui.bars]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Its slot.
    pub slot: SlotPos,
    /// Its order in the slot.
    pub order: i16,
    /// `hide = true`: the node stays in the tree `HIDDEN`, nothing drawn.
    pub hidden: bool,
}

/// One entry's override, as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Override {
    slot: Option<SlotPos>,
    order: Option<i16>,
    hide: bool,
}

/// The bars' placement after `[ui.bars]` (built once per config load).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BarLayout {
    overrides: HashMap<(BarEdge, String), Override>,
}

/// The bar a `[ui.bars]` table names.
fn edge_named(name: &str) -> Option<BarEdge> {
    [BarEdge::Top, BarEdge::Left]
        .into_iter()
        .find(|e| e.name() == name)
}

/// The slot names of `edge`, for a warning: `left, mid or right`.
fn slot_words(edge: BarEdge) -> String {
    let [a, b, c] = SlotPos::ALL.map(|p| p.name(edge));
    format!("{a}, {b} or {c}")
}

/// Whether `id` may name an entry on `edge`: a built-in, a view page's
/// (the left bar takes any id that is not a slot name: a view's entries
/// are not known at load), or a plugin's (`plugin:<id>:<key>`, reserved).
fn known_id(edge: BarEdge, id: &str) -> bool {
    entry(edge, id).is_some()
        || id.starts_with("plugin:")
        || (edge == BarEdge::Left && SlotPos::parse(edge, id).is_none() && !id.is_empty())
}

impl BarLayout {
    /// Reads `[ui.bars]`; every problem (an unknown bar, entry, slot or
    /// field, a wrong type) is one line in `warn` and leaves that entry at
    /// its default. Never panics.
    pub fn from_config(cfg: &BarsConfig, warn: &mut Vec<String>) -> Self {
        let mut overrides = HashMap::new();
        for (bar, table) in &cfg.0 {
            let Some(edge) = edge_named(bar) else {
                warn.push(format!(
                    "[ui.bars] unknown bar `{bar}` ignored (top or left)"
                ));
                continue;
            };
            let BarTable::Entries(table) = table else {
                warn.push(format!("[ui.bars.{bar}] is not a table; ignored"));
                continue;
            };
            for (id, value) in table {
                if !known_id(edge, id) {
                    warn.push(format!("[ui.bars.{bar}] unknown entry `{id}` ignored"));
                    continue;
                }
                if let Some(o) = read_entry(edge, bar, id, value, warn) {
                    overrides.insert((edge, id.clone()), o);
                }
            }
        }
        Self { overrides }
    }

    /// Where `def` sits after the overrides.
    pub fn place(&self, def: &EntryDef) -> Placement {
        let o = self
            .overrides
            .get(&(def.edge, def.id.to_owned()))
            .copied()
            .unwrap_or_default();
        // An entry moved to another slot without an order packs last there.
        let moved = o.slot.is_some_and(|s| s != def.slot);
        let order = match o.order {
            Some(n) => n,
            None if moved => i16::MAX,
            None => def.order,
        };
        Placement {
            slot: o.slot.unwrap_or(def.slot),
            order,
            hidden: o.hide,
        }
    }

    /// Sorts `items` (each with its entry def) into the three slots in
    /// packed order: by order (one moved in without an order packs last),
    /// then default order, then id. Hidden entries
    /// come back in the second list (their nodes stay, `HIDDEN`).
    #[allow(clippy::type_complexity)] // three slots and the hidden ones
    pub fn arrange<T>(
        &self,
        items: Vec<(EntryDef, T)>,
    ) -> ([Vec<(EntryDef, T)>; 3], Vec<(EntryDef, T)>) {
        let mut placed: Vec<(Placement, EntryDef, T)> = Vec::with_capacity(items.len());
        let mut hidden = Vec::new();
        for (d, t) in items {
            let p = self.place(&d);
            if p.hidden {
                hidden.push((d, t));
            } else {
                placed.push((p, d, t));
            }
        }
        placed.sort_by(|(a, da, _), (b, db, _)| {
            (a.order, da.order, da.id).cmp(&(b.order, db.order, db.id))
        });
        let mut slots: [Vec<(EntryDef, T)>; 3] = Default::default();
        for (p, d, t) in placed {
            let i = SlotPos::ALL.iter().position(|s| *s == p.slot).unwrap_or(0);
            if let Some(s) = slots.get_mut(i) {
                s.push((d, t));
            }
        }
        (slots, hidden)
    }
}

/// Reads one entry's value: `"right"` or `{ slot, order, hide }`.
fn read_entry(
    edge: BarEdge,
    bar: &str,
    id: &str,
    value: &EntryValue,
    warn: &mut Vec<String>,
) -> Option<Override> {
    let mut o = Override::default();
    let slot = |word: &str, warn: &mut Vec<String>| {
        let s = SlotPos::parse(edge, word);
        if s.is_none() {
            warn.push(format!(
                "[ui.bars.{bar}] `{id}`: slot `{word}` is not {}; default kept",
                slot_words(edge)
            ));
        }
        s
    };
    match value {
        EntryValue::Slot(word) => o.slot = Some(slot(word, warn)?),
        EntryValue::Fields(fields) => {
            for (field, v) in fields {
                match (field.as_str(), v) {
                    ("slot", Scalar::Str(word)) => o.slot = slot(word, warn),
                    ("order", Scalar::Int(n)) => match i16::try_from(*n) {
                        Ok(n) => o.order = Some(n),
                        Err(_) => warn.push(format!(
                            "[ui.bars.{bar}] `{id}`: order {n} is out of range; default kept"
                        )),
                    },
                    ("hide", Scalar::Bool(b)) => o.hide = *b,
                    ("slot" | "order" | "hide", _) => warn.push(format!(
                        "[ui.bars.{bar}] `{id}`: `{field}` has the wrong type; ignored"
                    )),
                    _ => warn.push(format!(
                        "[ui.bars.{bar}] `{id}`: unknown key `{field}` ignored"
                    )),
                }
            }
        }
        EntryValue::Other(_) => {
            warn.push(format!(
                "[ui.bars.{bar}] `{id}` is not a slot name or {{ slot, order, hide }}; ignored"
            ));
            return None;
        }
    }
    Some(o)
}

/// `[ui.bars]` as written: one table per bar.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(transparent)]
pub struct BarsConfig(pub BTreeMap<String, BarTable>);

/// `[ui.bars.<bar>]`, or anything else (a warning).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum BarTable {
    /// Entry id → value.
    Entries(BTreeMap<String, EntryValue>),
    /// Not a table.
    Other(Ignored),
}

/// One entry's value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum EntryValue {
    /// A bare slot name.
    Slot(String),
    /// `{ slot, order, hide }` (checked field by field).
    Fields(BTreeMap<String, Scalar>),
    /// Anything else (a warning).
    Other(Ignored),
}

/// A field's value, of whatever type was written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Scalar {
    /// A string.
    Str(String),
    /// An integer.
    Int(i64),
    /// A boolean.
    Bool(bool),
    /// Anything else.
    Other(Ignored),
}

/// A value of any shape, read and dropped (it only yields a warning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ignored;

impl<'de> Deserialize<'de> for Ignored {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(d).map(|_| Ignored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(text: &str) -> (BarLayout, Vec<String>) {
        #[derive(Deserialize)]
        struct Ui {
            bars: BarsConfig,
        }
        let ui: Ui = toml::from_str(text).expect("parses");
        let mut warn = Vec::new();
        (BarLayout::from_config(&ui.bars, &mut warn), warn)
    }

    fn placed(l: &BarLayout, edge: BarEdge, id: &str) -> Placement {
        l.place(&entry(edge, id).expect("entry"))
    }

    #[test]
    fn defaults_place_findings_right_and_the_apprentice_at_the_bottom() {
        let l = BarLayout::default();
        assert_eq!(
            placed(&l, BarEdge::Top, "findings").slot,
            SlotPos::End,
            "F12"
        );
        assert_eq!(
            placed(&l, BarEdge::Left, "apprentice").slot,
            SlotPos::End,
            "F11"
        );
        assert!(entry(BarEdge::Left, "proxy").is_none(), "F3");
    }

    #[test]
    fn no_entry_is_keyed_like_a_slot_of_its_bar() {
        for e in ENTRIES {
            assert!(SlotPos::parse(e.edge, e.id).is_none(), "{} collides", e.id);
        }
    }

    #[test]
    fn config_moves_orders_and_hides() {
        let (l, warn) = layout(
            r#"
            [bars.top]
            findings = "left"
            clock = { hide = true }
            traffic = { slot = "right", order = 5 }
            [bars.left]
            apprentice = { slot = "top", order = -1 }
            recast-tabs = "mid"
            "#,
        );
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(placed(&l, BarEdge::Top, "findings").slot, SlotPos::Start);
        assert!(placed(&l, BarEdge::Top, "clock").hidden);
        assert_eq!(
            placed(&l, BarEdge::Top, "traffic"),
            Placement {
                slot: SlotPos::End,
                order: 5,
                hidden: false
            }
        );
        let items = ENTRIES
            .iter()
            .filter(|e| e.edge == BarEdge::Left)
            .map(|e| (*e, e.id))
            .collect();
        let ([top, mid, bottom], hidden) = l.arrange(items);
        fn ids<'s>(v: &[(EntryDef, &'s str)]) -> Vec<&'s str> {
            v.iter().map(|(_, s)| *s).collect()
        }
        assert_eq!(ids(&top), ["apprentice", "project", "lenses", "bench"]);
        assert!(mid.is_empty() && bottom.is_empty() && hidden.is_empty());
        // A view's entry is placed by the same overrides.
        let tabs = def("recast-tabs", BarEdge::Left, SlotPos::Start, 10);
        assert_eq!(l.place(&tabs).slot, SlotPos::Mid);
    }

    #[test]
    fn bad_config_warns_and_keeps_defaults() {
        let (l, warn) = layout(
            r#"
            [bars]
            right = { x = 1 }
            bottom = 3
            left = 4
            [bars.top]
            nope = "left"
            findings = "bottom"
            held = { slot = 7, order = 99999, colour = "red" }
            clock = [1, 2]
            "#,
        );
        let all = warn.join("\n");
        for want in [
            "unknown bar `right`",
            "unknown bar `bottom`",
            "[ui.bars.left] is not a table",
            "unknown entry `nope`",
            "slot `bottom` is not left, mid or right",
            "`slot` has the wrong type",
            "order 99999 is out of range",
            "unknown key `colour`",
            "`clock` is not a slot name",
        ] {
            assert!(all.contains(want), "missing {want:?} in\n{all}");
        }
        for id in ["findings", "held", "clock"] {
            let d = entry(BarEdge::Top, id).expect("entry");
            assert_eq!(
                l.place(&d),
                Placement {
                    slot: d.slot,
                    order: d.order,
                    hidden: false
                },
                "{id} keeps its default"
            );
        }
        let (_, warn) = layout("[bars.left]\napprentice = \"left\"\n");
        assert!(
            warn[0].contains("slot `left` is not top, mid or bottom"),
            "{warn:?}"
        );
    }

    #[test]
    fn a_page_width_is_clamped_to_a_third_of_the_screen() {
        let page = |w| SidePage {
            entries: Vec::new(),
            width: w,
        };
        assert_eq!(side_width(None, 200), 17);
        assert_eq!(side_width(Some(&page(None)), 200), 17);
        assert_eq!(side_width(Some(&page(Some(36))), 150), 36);
        assert_eq!(side_width(Some(&page(Some(36))), 100), 33);
        assert_eq!(side_width(Some(&page(Some(500))), 120), 40);
        assert_eq!(side_width(Some(&page(Some(5))), 200), 17, "never narrower");
        assert_eq!(side_width(Some(&page(Some(36))), 30), 17);
    }
}
