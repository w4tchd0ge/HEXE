//! Signals › canary as a semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/oracle.md` §20): a pure
//! function of the Canary tool's state. Under the window root sits
//! `Lens(signals)`, and under it the four panes as regions (the token
//! list, the forms strip, the hits table, the detail viewer) and, while
//! open, the new / rename / add-form dialog.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: the rows
//! of the last frame's window) and the frame's ([`build`] with the
//! windows the frame draws), so the drawing reads its titles, rows and
//! controls from the nodes and places each click region as its node.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly (pinned
//! in the tests): the list `list` → `canary_list` → `canary`, the forms
//! `canary_forms` → `canary`, the hits `list` → `canary_hits` → `canary`,
//! the viewer `editor` → `canary`, the open dialog `text_input` →
//! `canary`.
//!
//! **Keys.** No core `NodeKey` names a canary or a hit, so their keys are
//! slots spelled from the domain ids: a token row is its canary id
//! (`cnry_…`), a hit row `hit-<txn>-<req|resp>-<start>-<form>` (the core's
//! dedupe identity).
//!
//! **Origins (§12).** A hit's exchange (method, host, path) is the
//! target's (`Origin::Target`); token labels and form names are the
//! user's own. In the browser DOM view (BX7, `docs/ux/hexglass.md`
//! §10.6) the table's rows are the selected canary's sightings, keyed
//! `sighting-<n>`, and their page URL is page-reported (`Origin::Target`);
//! the viewer is the sighting's text detail. A canary paired with an
//! Oracle payload says so in its row's description (`active · paired`,
//! drawn `⇄`); the pairing itself is the dialog's `Pair` field. Nothing
//! here is offered to agents but a sort, which only reorders what the view
//! shows: the form chips and the dialog's buttons are `Never`, the hit
//! table's sort headings `Read` ([`crate::shell::tree::exposure`]).

use std::borrow::Cow;

use hexe_core::canary::sightings::Sighting;
use hexe_core::canary::CanaryHit;
use hexe_core::findings::Side;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::render::HitCol;
use super::{Canary, CanaryCmd, DETAIL, FORMS, HITS, LIST};
use crate::action::Action;
use crate::keymap::Context;
use crate::tools::proxy::columns;
use crate::tools::ToolView as _;
use crate::ui::roles::message;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// The rows a frame shows: `(first, how many)` of the token list and of
/// the filtered hits.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Windows {
    pub list: (usize, usize),
    pub hits: (usize, usize),
    /// The hits table shows its time column.
    pub time: bool,
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("signals"))
    }
    pub fn pane(pane: usize) -> NodeId {
        Self::lens().child(&slot(match pane {
            LIST => "canaries",
            FORMS => "forms",
            HITS => "hits",
            _ => "detail",
        }))
    }
    pub fn list() -> NodeId {
        Self::pane(LIST).child(&slot("list"))
    }
    pub fn chip(index: usize) -> NodeId {
        Self::pane(FORMS).child(&chip_key(index))
    }
    pub fn table() -> NodeId {
        Self::pane(HITS).child(&slot("table"))
    }
    pub fn viewer() -> NodeId {
        Self::pane(DETAIL).child(&slot("viewer"))
    }
    pub fn dialog() -> NodeId {
        Self::lens().child(&slot("dialog"))
    }
    pub fn dialog_button(confirm: bool) -> NodeId {
        Self::dialog().child(&slot(if confirm { "confirm" } else { "cancel" }))
    }
}

fn token_key(id: &hexe_core::canary::CanaryId) -> NodeKey {
    NodeKey::Slot(Cow::Owned(id.as_str().to_owned()))
}

fn chip_key(index: usize) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("form-{}", index + 1)))
}

fn sighting_key(s: &Sighting) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("sighting-{}", s.n)))
}

fn hit_key(h: &CanaryHit) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!(
        "hit-{}-{}-{}-{}",
        h.txn.0,
        side_word(h.side),
        h.byte_range.start,
        h.form_index
    )))
}

/// `req` / `resp`, as the hits table shows the side.
pub(super) fn side_word(side: Side) -> &'static str {
    match side {
        Side::Request => "req",
        Side::Response => "resp",
    }
}

/// The sightings table's columns (browser DOM view, BX7 §10.6): key,
/// heading.
pub(super) const SIGHT_COLUMNS: [(&str, &str); 5] = [
    ("when", "when"),
    ("where", "where"),
    ("page", "page"),
    ("link", "link"),
    ("count", "×"),
];

/// A page URL without its `http(s)://` (the sightings' page cell).
fn short_url(url: &str) -> &str {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
}

/// A sighting's time in ms since the epoch as a `SystemTime`.
fn at_ms(ms: i64) -> std::time::SystemTime {
    let ms = u64::try_from(ms).unwrap_or(0);
    std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms)
}

/// The tree and its resolve table.
pub(super) struct Built {
    pub spec: NodeSpec,
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The node action for `action` on node `id`, recorded in `resolve`.
fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a =
        NodeAction::new(name, action.title(), kind).agent(crate::shell::tree::exposure(&action));
    resolve.push((id, ActionName::new(name), action));
    a
}

/// The list pane's drawn title.
pub(super) fn list_title(c: &Canary) -> String {
    if c.unseen() > 0 {
        format!("Canaries · {} new", c.unseen())
    } else {
        "Canaries".to_owned()
    }
}

/// The hits pane's drawn title.
fn hits_title(c: &Canary, shown: usize) -> String {
    if c.dom() {
        return format!("Hits ({shown}) · browser DOM");
    }
    let src = super::SOURCES
        .get(c.source)
        .and_then(Clone::clone)
        .map_or("all".to_owned(), |s| s.to_string().to_lowercase());
    format!("Hits ({shown}) · src {src}")
}

/// The viewer's drawn title.
fn detail_title(c: &Canary) -> String {
    if c.dom() {
        return "Sighting".to_owned();
    }
    let side = match c.shown_side {
        Side::Request => "request",
        Side::Response => "response",
    };
    // A hit past the viewer's cap cannot be shown; say so instead of
    // leaving the caret at the end with no reason (UA2 review).
    if c.past_cap {
        format!(
            "Hit detail · {side} · match past the first {} KiB shown",
            super::VIEW_CAP / 1024
        )
    } else {
        format!("Hit detail · {side}")
    }
}

/// The exchange cell: `GET 127.0.0.1:23651/wide/cnry_…`, cleaned (the path
/// is target-controlled).
pub(super) fn hit_exchange(hit: &CanaryHit) -> String {
    let ex = &hit.exchange;
    if ex.method.is_empty() {
        columns::clean(&format!("{}{}", ex.host, ex.path))
    } else {
        columns::clean(&format!("{} {}{}", ex.method, ex.host, ex.path))
    }
}

/// Builds the Canary tree. `show_focus`: mark the focused pane's node
/// `FOCUSED` (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(c: &Canary, w: Windows, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let typing = c.field.is_some();
    let focus = c.panes().focus();
    let on = |pane: usize| show_focus && !typing && focus == pane;
    let mut lens = NodeSpec::new(
        slot("signals"),
        Role::Lens(Cow::Borrowed("signals")),
        TreeText::hexe("Signals"),
    )
    .value(TreeText::hexe("canary"))
    .context(ctx(Context::Canary));

    // The token list.
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Canary list"))
        .context(ctx(Context::List))
        .count(Count {
            total: c.canaries.len() as u64,
            first_shown: w.list.0 as u64,
        });
    let mut row_focused = false;
    for (i, t) in c.canaries.iter().enumerate().skip(w.list.0).take(w.list.1) {
        let mut item = NodeSpec::new(
            token_key(&t.id),
            Role::ListItem,
            TreeText::hexe(t.id.as_str()),
        )
        .value(TreeText::hexe(t.label.clone()))
        .description(TreeText::hexe(token_state(t)));
        if i == c.sel_canary {
            item = item.state(NodeState::SELECTED);
            if on(LIST) {
                item = item.state(NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        list = list.child(item);
    }
    let mut state = NodeState::FOCUSABLE;
    if on(LIST) && !row_focused {
        state |= NodeState::FOCUSED;
    }
    list = list.state(state);
    let mut region = NodeSpec::new(slot("canaries"), Role::Region, TreeText::hexe("Canaries"))
        .context(ctx(Context::CanaryList))
        .child(list);
    let title = list_title(c);
    if title != "Canaries" {
        region = region.value(TreeText::hexe(title));
    }
    lens = lens.child(region);

    // The forms strip: one check box per form of the selected canary.
    let mut forms = NodeSpec::new(slot("forms"), Role::Region, TreeText::hexe("Forms"))
        .context(ctx(Context::CanaryForms));
    if on(FORMS) {
        forms = forms.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
    } else {
        forms = forms.state(NodeState::FOCUSABLE);
    }
    let counts = super::render::form_counts(&c.hits, c);
    for (label, idx, shown) in c.form_chips() {
        let id = Ids::chip(idx);
        let count = counts.get(idx).copied().unwrap_or(0);
        let mut chip = NodeSpec::new(chip_key(idx), Role::CheckBox, TreeText::hexe(label))
            .value(TreeText::hexe(count.to_string()));
        if shown {
            chip = chip.state(NodeState::SELECTED);
        }
        // Only the first nine forms have a toggle action (and a digit).
        if idx < usize::from(super::actions::MAX_FORM_DIGIT) {
            let n = u8::try_from(idx + 1).unwrap_or(1);
            chip = chip.action(act(
                &mut resolve,
                id,
                Action::Canary(CanaryCmd::FormToggle(n)),
                ActionKind::Primary,
            ));
        }
        forms = forms.child(chip);
    }
    lens = lens.child(forms);

    // The hits table (the sightings in the browser DOM view).
    if c.dom() {
        lens = lens.child(sightings_region(c, w, on(HITS)));
        lens = lens.child(detail_region(c, on(DETAIL), &mut resolve));
        return finish(c, lens, resolve, show_focus);
    }
    let shown = c.filtered_hits();
    // The header row: a press on a sortable heading sorts by it (again:
    // reverses); the sorted column carries its direction (roles-tables).
    let sort = c.hit_sort;
    let columns: Vec<crate::ui::roles::table::HeaderColumn<'_>> = HitCol::ALL
        .iter()
        .map(|col| crate::ui::roles::table::HeaderColumn {
            key: slot(col.key()),
            label: col.header(),
            action: Some(Action::Canary(CanaryCmd::SortBy(*col))),
            sort: (sort.column == *col).then_some(sort.dir),
            hidden: *col == HitCol::Time && !w.time,
        })
        .collect();
    let header = crate::ui::roles::table::sort_header(
        Ids::table().child(&crate::ui::roles::table::header_key()),
        &columns,
        &mut resolve,
        AgentExposure::Read,
    );
    let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("Hit list"))
        .context(ctx(Context::List))
        .count(Count {
            total: shown.len() as u64,
            first_shown: w.hits.0 as u64,
        })
        .child(header);
    let mut row_focused = false;
    for (i, h) in shown.iter().enumerate().skip(w.hits.0).take(w.hits.1) {
        let mut row = NodeSpec::new(
            hit_key(h),
            Role::Row,
            TreeText::hexe(format!("#{}", h.txn.0)),
        );
        if i == c.sel_hit {
            row = row.state(NodeState::SELECTED);
            if on(HITS) {
                row = row.state(NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        let time = c.hit_time(h).map(columns::clock).unwrap_or_default();
        let values = [
            TreeText::hexe(format!("#{}", h.txn.0)),
            TreeText::hexe(h.source.to_string()),
            TreeText::hexe(side_word(h.side)),
            TreeText::hexe(columns::clean(&h.form_label)),
            TreeText::target(hit_exchange(h)),
            TreeText::hexe(time),
        ];
        for (col, value) in HitCol::ALL.into_iter().zip(values) {
            let mut cell = NodeSpec::new(slot(col.key()), Role::Cell, TreeText::hexe(col.header()))
                .value(value);
            if col == HitCol::Time && !w.time {
                cell = cell.state(NodeState::HIDDEN);
            }
            row = row.child(cell);
        }
        table = table.child(row);
    }
    let mut state = NodeState::FOCUSABLE;
    if on(HITS) && !row_focused {
        state |= NodeState::FOCUSED;
    }
    table = table.state(state);
    lens = lens.child(
        NodeSpec::new(slot("hits"), Role::Region, TreeText::hexe("Hits"))
            .value(TreeText::hexe(hits_title(c, shown.len())))
            .context(ctx(Context::CanaryHits))
            .child(table),
    );

    lens = lens.child(detail_region(c, on(DETAIL), &mut resolve));
    finish(c, lens, resolve, show_focus)
}

/// A token row's description: `active` / `inactive`, then `· paired`
/// when it is paired with an Oracle payload (BX7, drawn `⇄`).
fn token_state(t: &hexe_core::canary::Canary) -> String {
    let base = if t.active { "active" } else { "inactive" };
    if t.oast.is_some() {
        format!("{base} · paired")
    } else {
        base.to_owned()
    }
}

/// The detail region: the hit's viewer, or the sighting's text (BX7).
fn detail_region(
    c: &Canary,
    focused: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let mut viewer = if !c.dom() && c.hit_record().is_some() {
        // A hit's exchange: the message role's node (view switch, verbs).
        message::spec(
            &c.detail,
            slot("viewer"),
            "Hit detail",
            Ids::viewer(),
            focused,
            &c.exchange(),
            resolve,
        )
    } else {
        let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
        if focused {
            state |= NodeState::FOCUSED;
        }
        NodeSpec::new(slot("viewer"), Role::Document, TreeText::hexe("Hit detail"))
            .context(ctx(Context::Editor))
            .state(state)
    };
    // The pane's drawn title (which side, a match past the cut).
    viewer = viewer.value(TreeText::hexe(detail_title(c)));
    if c.dom() {
        if let Some(s) = c.selected_sighting() {
            viewer = viewer.description(TreeText::hexe(format!("sighting {}", s.n)));
        }
    } else if let Some(txn) = c.detail_txn {
        viewer = viewer.description(TreeText::hexe(format!("#{}", txn.0)));
    }
    NodeSpec::new(slot("detail"), Role::Region, TreeText::hexe("Hit detail")).child(viewer)
}

/// The hits region in the browser DOM view (BX7, §10.6): the selected
/// canary's sightings, newest first. The page URL is page-reported.
fn sightings_region(c: &Canary, w: Windows, focused: bool) -> NodeSpec {
    let shown = c.shown_sightings();
    let mut header = NodeSpec::new(
        crate::ui::roles::table::header_key(),
        Role::Row,
        TreeText::hexe("Columns"),
    );
    for (key, label) in SIGHT_COLUMNS {
        header = header.child(NodeSpec::new(
            slot(key),
            Role::ColumnHeader,
            TreeText::hexe(label),
        ));
    }
    let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("Hit list"))
        .context(ctx(Context::List))
        .count(Count {
            total: shown.len() as u64,
            first_shown: w.hits.0 as u64,
        })
        .child(header);
    let mut row_focused = false;
    for (i, s) in shown.iter().enumerate().skip(w.hits.0).take(w.hits.1) {
        let mut row = NodeSpec::new(
            sighting_key(s),
            Role::Row,
            TreeText::hexe(format!("sighting {}", s.n)),
        );
        if i == c.sel_hit {
            row = row.state(NodeState::SELECTED);
            if focused {
                row = row.state(NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        let values = [
            TreeText::hexe(columns::clock(at_ms(s.last_ms))),
            TreeText::hexe(s.sink.as_str()),
            TreeText::target(columns::clean(short_url(&s.url))),
            TreeText::hexe(if s.page.is_some() { "page" } else { "" }),
            TreeText::hexe(s.count.to_string()),
        ];
        for ((key, label), value) in SIGHT_COLUMNS.into_iter().zip(values) {
            row =
                row.child(NodeSpec::new(slot(key), Role::Cell, TreeText::hexe(label)).value(value));
        }
        table = table.child(row);
    }
    let mut state = NodeState::FOCUSABLE;
    if focused && !row_focused {
        state |= NodeState::FOCUSED;
    }
    table = table.state(state);
    NodeSpec::new(slot("hits"), Role::Region, TreeText::hexe("Hits"))
        .value(TreeText::hexe(hits_title(c, shown.len())))
        .context(ctx(Context::CanaryHits))
        .child(table)
}

/// Adds the open dialog to `lens` and hands the tree out.
fn finish(
    c: &Canary,
    mut lens: NodeSpec,
    mut resolve: Vec<(NodeId, ActionName, Action)>,
    show_focus: bool,
) -> Built {
    // The one-line field's dialog (new / rename / add a form).
    if let Some(field) = &c.field {
        let mut input = NodeSpec::new(
            slot("field"),
            Role::TextInput,
            TreeText::hexe(field.prompt()),
        )
        .value(TreeText::hexe(field.text.text().to_owned()))
        .context(ctx(Context::TextInput))
        .state(NodeState::FOCUSABLE);
        if show_focus {
            input = input.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        let confirm = NodeSpec::new(slot("confirm"), Role::Button, TreeText::hexe(field.verb()))
            .action(act(
                &mut resolve,
                Ids::dialog_button(true),
                Action::Confirm,
                ActionKind::Primary,
            ));
        let cancel =
            NodeSpec::new(slot("cancel"), Role::Button, TreeText::hexe("Cancel")).action(act(
                &mut resolve,
                Ids::dialog_button(false),
                Action::Cancel,
                ActionKind::Primary,
            ));
        lens = lens.child(
            NodeSpec::new(slot("dialog"), Role::Dialog, TreeText::hexe(field.title()))
                .state(NodeState::MODAL)
                .child(input)
                .child(confirm)
                .child(cancel),
        );
    }
    Built {
        spec: lens,
        resolve,
    }
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the last frame's windows, focus as logic.
pub(super) fn lens_tree(c: &Canary) -> crate::dispatch::LensTree {
    let list_rows = usize::from(c.list_rows);
    let hit_rows = usize::from(c.hits_rows);
    let w = Windows {
        list: (
            super::render::window_top(c.list_top, c.canaries.len(), c.list_rows),
            list_rows,
        ),
        hits: (
            super::render::window_top(c.hits_top, c.hit_rows(), c.hits_rows),
            hit_rows,
        ),
        time: true,
    };
    let built = build(c, w, true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}
