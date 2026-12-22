//! The `Rows` pane (plugin API 1.9, ST6.3, `docs/arch/plugin-view-kit-v2.md`
//! §3.2): a list (no columns) or a table (columns) whose rows have
//! **identity**. Each row carries the plugin's own key, optionally the
//! entity it stands for (an entity ref text, `host:a.example`) and the ids
//! of the view's actions it offers.
//!
//! What the plugin sends is untrusted, as every pane is. [`RowsPane::clamp`]
//! (run by [`ViewModel::clamp`](super::ViewModel::clamp)) cuts it to the
//! view caps and fixes what cannot stand, counting each fix in
//! [`RowRejects`] so the pane can say so:
//!
//! - a **key** that is empty, longer than [`MAX_ROW_KEY`] bytes, holds a
//!   control character or repeats an earlier row's is cleared: the row stays
//!   (shown, never hidden), keyed by its index in the tree, and the plugin
//!   hears nothing about it ([`RowRejects::keys`]);
//! - an **entity** that is longer than [`MAX_ENTITY_BYTES`] or does not
//!   parse as an [`EntityRef`] is dropped ([`RowRejects::entities`]);
//! - a **row action** that names no action of the model, repeats, or comes
//!   after [`MAX_ROW_ACTIONS`] is dropped ([`RowRejects::actions`]).
//!
//! A pivot from a row's entity is HEXE's: the plugin gets no event and no
//! data back from it (user decision O2, 2026-12-20).

use std::collections::HashSet;

use crate::graph::view::EntityRef;

use super::{
    clamp_title, cut_bytes, note, valid_action_id, ActionDecl, ActionId, Column, StyledLine,
    Truncation, MAX_CELL_BYTES, MAX_COLUMNS, MAX_PANE_TITLE_CHARS, MAX_ROWS,
};

/// Longest row key, in bytes (the tree's plugin key cap).
pub const MAX_ROW_KEY: usize = crate::tree::MAX_PLUGIN_KEY;
/// Longest entity ref text on a row, in bytes.
pub const MAX_ENTITY_BYTES: usize = 256;
/// Most actions one row offers.
pub const MAX_ROW_ACTIONS: usize = 8;

/// True for a usable row key: 1 to [`MAX_ROW_KEY`] bytes of UTF-8 without
/// a control character.
pub fn valid_row_key(key: &str) -> bool {
    (1..=MAX_ROW_KEY).contains(&key.len()) && !key.chars().any(char::is_control)
}

/// The entity `text` names, when it is short enough and parses.
pub fn parse_entity(text: &str) -> Option<EntityRef> {
    if text.len() > MAX_ENTITY_BYTES {
        return None;
    }
    text.parse().ok()
}

/// What [`RowsPane::clamp`] fixed, counted. Shown by the front end as the
/// pane's notice (`2 rows without a usable key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub struct RowRejects {
    /// Rows whose key was missing, bad or repeated (now empty).
    pub keys: usize,
    /// Entity refs dropped (too long, or not a ref).
    pub entities: usize,
    /// Row actions dropped (unknown, repeated, or past the cap).
    pub actions: usize,
}

impl RowRejects {
    /// True when nothing was fixed.
    pub fn is_empty(&self) -> bool {
        self.keys == 0 && self.entities == 0 && self.actions == 0
    }
}

/// One row with identity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RowDecl {
    /// The plugin's id for the row, unique in the pane (1 to
    /// [`MAX_ROW_KEY`] bytes). Empty after the clamp when it was unusable.
    pub key: String,
    /// One cell per column (one for a list).
    pub cells: Vec<StyledLine>,
    /// The entity the row stands for, as ref text (`host:a.example`,
    /// `request:42`, `entity:<durable key>`).
    pub entity: Option<String>,
    /// The ids of the view's actions this row offers (at most
    /// [`MAX_ROW_ACTIONS`]).
    pub actions: Vec<ActionId>,
}

impl RowDecl {
    /// A row keyed `key` with `cells`.
    pub fn new(key: impl Into<String>, cells: Vec<StyledLine>) -> Self {
        Self {
            key: key.into(),
            cells,
            entity: None,
            actions: Vec::new(),
        }
    }

    /// `self` standing for `entity`.
    #[must_use]
    pub fn entity(mut self, entity: &EntityRef) -> Self {
        self.entity = Some(entity.to_string());
        self
    }

    /// `self` standing for the entity ref text `text` (checked by the
    /// clamp).
    #[must_use]
    pub fn entity_text(mut self, text: impl Into<String>) -> Self {
        self.entity = Some(text.into());
        self
    }

    /// `self` offering the view action `id`.
    #[must_use]
    pub fn action(mut self, id: impl Into<String>) -> Self {
        self.actions.push(ActionId(id.into()));
        self
    }

    /// True when the row has a usable key (the plugin hears about it).
    pub fn is_keyed(&self) -> bool {
        !self.key.is_empty()
    }

    /// The row's entity, parsed.
    pub fn entity_ref(&self) -> Option<EntityRef> {
        self.entity.as_deref().and_then(parse_entity)
    }
}

/// A list or a table whose rows have keys. New in plugin API 1.9.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RowsPane {
    /// Replaces the declared pane title.
    pub title: Option<String>,
    /// The columns; empty for a list (one cell per row).
    pub columns: Vec<Column>,
    /// The rows.
    pub rows: Vec<RowDecl>,
    /// The empty state's second line (under HEXE's `Nothing to show`).
    pub empty: Option<StyledLine>,
    /// What the clamp cut.
    pub truncated: Option<Truncation>,
    /// What the clamp fixed.
    pub rejected: RowRejects,
}

impl RowsPane {
    /// A list of `rows` (one cell each).
    pub fn list(rows: Vec<RowDecl>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }

    /// A table of `rows` under `columns`.
    pub fn table(columns: Vec<Column>, rows: Vec<RowDecl>) -> Self {
        Self {
            columns,
            rows,
            ..Self::default()
        }
    }

    /// `self` titled `title`.
    #[must_use]
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// `self` with `line` as its empty state.
    #[must_use]
    pub fn when_empty(mut self, line: StyledLine) -> Self {
        self.empty = Some(line);
        self
    }

    /// True for a table (it has columns).
    pub fn is_table(&self) -> bool {
        !self.columns.is_empty()
    }

    /// Cells a row may hold: the columns, or one for a list.
    fn width(&self) -> usize {
        self.columns.len().max(1)
    }

    /// The index of the row keyed `key` (never an empty key).
    pub fn position(&self, key: &str) -> Option<usize> {
        if key.is_empty() {
            return None;
        }
        self.rows.iter().position(|r| r.key == key)
    }

    /// Cuts the pane to the caps and fixes keys and entities (the row
    /// actions are checked against the model by
    /// [`RowsPane::clamp_actions`]). Never panics; idempotent.
    pub(super) fn clamp(&mut self) {
        clamp_title(&mut self.title);
        if self.columns.len() > MAX_COLUMNS {
            self.columns.truncate(MAX_COLUMNS);
            note(&mut self.truncated, Truncation::Columns);
        }
        for column in &mut self.columns {
            if cut_bytes(&mut column.header, MAX_CELL_BYTES) {
                note(&mut self.truncated, Truncation::Cells);
            }
        }
        if self.rows.len() > MAX_ROWS {
            self.rows.truncate(MAX_ROWS);
            note(&mut self.truncated, Truncation::Rows);
        }
        if let Some(empty) = &mut self.empty {
            if empty.clamp(MAX_CELL_BYTES) {
                note(&mut self.truncated, Truncation::Cells);
            }
        }
        let width = self.width();
        let mut seen: HashSet<String> = HashSet::with_capacity(self.rows.len());
        let mut unkeyed = 0;
        for row in &mut self.rows {
            // A row's cells beyond the columns (beyond the one a list
            // shows) have nowhere to go, as in a v1 table.
            row.cells.truncate(width);
            for cell in &mut row.cells {
                if cell.clamp(MAX_CELL_BYTES) {
                    note(&mut self.truncated, Truncation::Cells);
                }
            }
            if !valid_row_key(&row.key) || !seen.insert(row.key.clone()) {
                row.key.clear();
                unkeyed += 1;
            }
            if row
                .entity
                .as_deref()
                .is_some_and(|e| parse_entity(e).is_none())
            {
                row.entity = None;
                self.rejected.entities += 1;
            }
        }
        // Counted afresh: a cleared key stays empty, so a second clamp
        // counts the same rows.
        self.rejected.keys = unkeyed;
    }

    /// Drops the row actions that name no action of `actions`, repeat, or
    /// come after [`MAX_ROW_ACTIONS`], counting them.
    pub(super) fn clamp_actions(&mut self, actions: &[ActionDecl]) {
        for row in &mut self.rows {
            let before = row.actions.len();
            let mut kept: Vec<ActionId> = Vec::with_capacity(before.min(MAX_ROW_ACTIONS));
            for id in row.actions.drain(..) {
                let known = valid_action_id(&id.0) && actions.iter().any(|a| a.id == id);
                if known && kept.len() < MAX_ROW_ACTIONS && !kept.contains(&id) {
                    kept.push(id);
                }
            }
            self.rejected.actions += before - kept.len();
            row.actions = kept;
        }
    }

    /// True when the pane is within every cap and needs no fix (what
    /// [`RowsPane::clamp`] and [`RowsPane::clamp_actions`] guarantee).
    pub(super) fn within_limits(&self, actions: &[ActionDecl]) -> bool {
        let line_ok = |l: &StyledLine| {
            l.spans.len() <= super::MAX_SPANS
                && l.spans.iter().all(|s| !s.text.is_empty())
                && l.len() <= MAX_CELL_BYTES
        };
        let width = self.width();
        let mut seen = HashSet::with_capacity(self.rows.len());
        let mut unkeyed = 0;
        let rows_ok = self.rows.iter().all(|r| {
            if r.key.is_empty() {
                unkeyed += 1;
            } else if !valid_row_key(&r.key) || !seen.insert(r.key.as_str()) {
                return false;
            }
            let mut ids = HashSet::with_capacity(r.actions.len());
            r.cells.len() <= width
                && r.cells.iter().all(line_ok)
                && r.entity
                    .as_deref()
                    .is_none_or(|e| parse_entity(e).is_some())
                && r.actions.len() <= MAX_ROW_ACTIONS
                && r.actions
                    .iter()
                    .all(|id| ids.insert(id.as_str()) && actions.iter().any(|a| a.id == *id))
        });
        rows_ok
            && unkeyed == self.rejected.keys
            && self
                .title
                .as_ref()
                .is_none_or(|t| t.chars().count() <= MAX_PANE_TITLE_CHARS)
            && self.columns.len() <= MAX_COLUMNS
            && self
                .columns
                .iter()
                .all(|c| c.header.len() <= MAX_CELL_BYTES)
            && self.rows.len() <= MAX_ROWS
            && self.empty.as_ref().is_none_or(line_ok)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::{PaneModel, StyleRole, ViewModel, MAX_SPANS};
    use super::*;

    fn cell(s: &str) -> Vec<StyledLine> {
        vec![StyledLine::plain(s)]
    }

    fn model(pane: RowsPane, actions: &[&str]) -> ViewModel {
        let mut m = ViewModel::new(1, vec![PaneModel::Rows(pane)]);
        m.actions = actions.iter().map(|a| ActionDecl::new(*a, *a)).collect();
        m
    }

    fn rows_of(m: &ViewModel) -> &RowsPane {
        match m.panes.first() {
            Some(PaneModel::Rows(r)) => r,
            other => panic!("a rows pane: {other:?}"),
        }
    }

    #[test]
    fn keys_entities_and_actions_are_fixed_and_counted() {
        let pane = RowsPane::list(vec![
            RowDecl::new("a.example", cell("a"))
                .entity_text("host:a.example")
                .action("scan")
                .action("nope")
                .action("scan"),
            RowDecl::new("", cell("no key")),
            RowDecl::new("a.example", cell("twin")),
            RowDecl::new("x\u{7}y", cell("control")),
            RowDecl::new("k".repeat(MAX_ROW_KEY + 1), cell("long")),
            RowDecl::new("ok", cell("bad link")).entity_text("nonsense"),
            RowDecl::new("ok2", cell("huge link"))
                .entity_text(format!("host:{}", "h".repeat(MAX_ENTITY_BYTES))),
        ]);
        let mut m = model(pane, &["scan"]);
        assert!(!m.within_limits());
        m.clamp();
        assert!(m.within_limits());
        let r = rows_of(&m);
        let keys: Vec<&str> = r.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["a.example", "", "", "", "", "ok", "ok2"]);
        assert_eq!(r.rows.len(), 7, "no row is hidden");
        assert_eq!(r.rows[0].actions, [ActionId("scan".to_owned())]);
        assert_eq!(r.rows[0].entity.as_deref(), Some("host:a.example"));
        assert!(r.rows[0].entity_ref().is_some());
        assert_eq!(r.rows[5].entity, None);
        assert_eq!(r.rows[6].entity, None);
        assert_eq!(
            r.rejected,
            RowRejects {
                keys: 4,
                entities: 2,
                actions: 2
            }
        );
        // Idempotent: a second clamp counts the same.
        let once = m.clone();
        m.clamp();
        assert_eq!(m, once);
    }

    #[test]
    fn a_disabled_action_still_names_one_and_past_eight_is_cut() {
        let mut row = RowDecl::new("r", cell("r"));
        let ids: Vec<String> = (0..12).map(|i| format!("a{i}")).collect();
        for id in &ids {
            row = row.action(id.clone());
        }
        let mut m = model(
            RowsPane::list(vec![row]),
            &ids.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        m.actions[0] = ActionDecl::new("a0", "A").disabled("busy");
        m.clamp();
        let r = rows_of(&m);
        assert_eq!(r.rows[0].actions.len(), MAX_ROW_ACTIONS);
        assert_eq!(r.rows[0].actions[0].as_str(), "a0");
        assert_eq!(r.rejected.actions, 4);
    }

    #[test]
    fn table_rows_are_cut_to_the_columns_and_caps() {
        let columns = vec![Column::new("h".repeat(600)); MAX_COLUMNS + 1];
        let rows = vec![RowDecl::new(
            "r",
            vec![StyledLine::plain("x".repeat(600)); 20],
        )];
        let mut m = model(
            RowsPane::table(columns, rows).when_empty(StyledLine::plain("e".repeat(900))),
            &[],
        );
        m.clamp();
        let r = rows_of(&m);
        assert_eq!(r.columns.len(), MAX_COLUMNS);
        assert_eq!(r.rows[0].cells.len(), MAX_COLUMNS);
        assert!(r.rows[0].cells.iter().all(|c| c.len() == MAX_CELL_BYTES));
        assert_eq!(r.empty.as_ref().map(StyledLine::len), Some(MAX_CELL_BYTES));
        assert_eq!(r.truncated, Some(Truncation::Columns));
        assert!(m.within_limits());
        // A list keeps one cell.
        let mut m = model(
            RowsPane::list(vec![RowDecl::new("r", vec![StyledLine::plain("a"); 3])]),
            &[],
        );
        m.clamp();
        assert_eq!(rows_of(&m).rows[0].cells.len(), 1);
        // Silently, as a v1 table row's extra cells: nothing was too big.
        assert_eq!(rows_of(&m).truncated, None);
    }

    #[test]
    fn rows_over_the_cap_are_flagged() {
        let rows = (0..=MAX_ROWS)
            .map(|i| RowDecl::new(i.to_string(), cell("r")))
            .collect();
        let mut m = model(RowsPane::list(rows), &[]);
        m.clamp();
        assert_eq!(m.panes[0].len(), MAX_ROWS);
        assert_eq!(m.panes[0].truncated(), Some(Truncation::Rows));
    }

    #[test]
    fn position_finds_keys_never_the_empty_one() {
        let mut m = model(
            RowsPane::list(vec![
                RowDecl::new("", cell("a")),
                RowDecl::new("b", cell("b")),
            ]),
            &[],
        );
        m.clamp();
        let r = rows_of(&m);
        assert_eq!(r.position("b"), Some(1));
        assert_eq!(r.position(""), None);
    }

    fn any_key() -> impl Strategy<Value = String> {
        prop_oneof![
            3 => "[a-c]{1,2}",
            1 => ".{0,4}",
            1 => ".{60,70}",
            1 => Just(String::new()),
        ]
    }

    fn any_entity() -> impl Strategy<Value = Option<String>> {
        proptest::option::of(prop_oneof![
            Just("host:a.example".to_owned()),
            Just("request:42".to_owned()),
            "[a-z]{1,8}:.{0,20}",
            ".{0,30}",
            ".{250,300}",
        ])
    }

    fn any_line() -> impl Strategy<Value = StyledLine> {
        proptest::collection::vec((".{0,8}", Just(StyleRole::Plain)), 0..(MAX_SPANS + 3)).prop_map(
            |spans| StyledLine {
                spans: spans
                    .into_iter()
                    .map(|(t, r)| super::super::StyledSpan::new(t, r))
                    .collect(),
            },
        )
    }

    fn any_row() -> impl Strategy<Value = RowDecl> {
        (
            any_key(),
            proptest::collection::vec(any_line(), 0..5),
            any_entity(),
            proptest::collection::vec("[a-d_.]{0,4}", 0..12),
        )
            .prop_map(|(key, cells, entity, actions)| RowDecl {
                key,
                cells,
                entity,
                actions: actions.into_iter().map(ActionId).collect(),
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn the_rows_clamp_never_panics_and_always_fits(
            columns in proptest::collection::vec(".{0,6}", 0..4),
            rows in proptest::collection::vec(any_row(), 0..40),
            actions in proptest::collection::vec("[a-d_]{1,3}", 0..6),
        ) {
            let pane = RowsPane::table(columns.into_iter().map(Column::new).collect(), rows);
            let before = pane.clone();
            let mut m = model(pane, &actions.iter().map(String::as_str).collect::<Vec<_>>());
            m.clamp();
            prop_assert!(m.within_limits());
            let r = rows_of(&m);
            // No row is hidden.
            prop_assert_eq!(r.rows.len(), before.rows.len());
            // Keys unique; the count matches the rows left without one.
            let keyed: Vec<&str> = r.rows.iter().filter(|r| r.is_keyed()).map(|r| r.key.as_str()).collect();
            let unique: HashSet<&str> = keyed.iter().copied().collect();
            prop_assert_eq!(keyed.len(), unique.len());
            prop_assert_eq!(r.rejected.keys, r.rows.len() - keyed.len());
            // Every dropped entity and action is counted.
            let dropped_entities = before.rows.iter().zip(&r.rows)
                .filter(|(b, a)| b.entity.is_some() && a.entity.is_none()).count();
            prop_assert_eq!(r.rejected.entities, dropped_entities);
            let dropped_actions: usize = before.rows.iter().zip(&r.rows)
                .map(|(b, a)| b.actions.len() - a.actions.len()).sum();
            prop_assert_eq!(r.rejected.actions, dropped_actions);
            // Idempotent.
            let once = m.clone();
            m.clamp();
            prop_assert_eq!(&m, &once);
        }

        #[test]
        fn entity_parsing_never_panics(text in ".{0,300}") {
            let _ = parse_entity(&text);
            let _ = valid_row_key(&text);
        }
    }
}
