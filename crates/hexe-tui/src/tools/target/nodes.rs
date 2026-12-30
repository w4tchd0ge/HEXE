//! Target (the Map lens and its Scope, Credentials and Services views) as
//! a semantic tree (ST5, `docs/arch/semantic-tree.md` §16 WP-T5, schema in
//! `docs/ux/map.md` "Tree schema"): a pure function of Target's state.
//! (The site-map *model* the Map draws is [`super::tree`]; this is the
//! UI's node tree.)
//!
//! Under the window root sits `Lens(map)` (context `target`) and under it
//! one `Region` per pane of the shown view. Each pane's nodes nest so that
//! their contexts, read from the focused node up, are the pane's chain
//! exactly ([`ToolView::focus_chain`], pinned in the tests): the Map tree
//! `map_tree` → `list` → `sitemap` → `services` → `target`, the card and
//! the preview `map_card` → `list` → `target`, the opened exchange
//! `editor` → `map_card` → `list` → `target`, Services `list` →
//! `services` (its URL table `service_urls` → `list` → `services`), Scope
//! `list` → `scope_rules`, Credentials `list` → `credentials`; an open
//! filter field is a focused `TextInput` (`text_input`) under its list,
//! an open modal a `MODAL` `Dialog` (`text_input`) under the lens.
//!
//! **Rows** are keyed by their identities: a Map row by a hash of its
//! host, port, path and method (`row-<hash>`), a card line by a hash of
//! its stable key, a Services row by a hash of its host / service key, a
//! URL by its id, a scope rule by its place (`include-<n>`,
//! `exclude-<n>`), a credential by its id.
//!
//! **Controls the frame discovers** (the Settings pattern, §5 "As built
//! (ST5 lane C · Transmuter, Extensions, Settings)"): the buttons Target
//! draws inside laid-out text (the card's crumbs, Show in Traffic, filter
//! chips, a modal's fields and buttons, sort headings, …) are read back
//! after each frame ([`Target::on_layout`]) and listed by the next
//! frame's and the dispatcher's tree under `Toolbar "Controls"`, keyed by
//! their action (`control_key`); every press the frame records is placed
//! as the node registered for it ([`Placer`]).
//!
//! **Origins (§12).** Host names, paths, URLs and card values are the
//! target's (`Origin::Target`). **Nothing is offered to agents** bar the
//! URL table's sort headings, which only reorder what the view shows
//! (the lane B decision: sort is `Read`, `shell::tree::exposure`);
//! running a tool, a scan or changing scope never passes `a11y::allow`.

use std::borrow::Cow;
use std::collections::HashMap;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};
use ratatui::layout::Rect;

use super::{
    Modal, Target, View, CREDS, EX_REQUEST, EX_RESPONSE, RULES, SURF_CARD, SURF_PREVIEW, SURF_TREE,
    SVC_TREE,
};
use crate::action::{Action, TargetCmd};
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;
use crate::tools::ToolView as _;

/// Most discovered controls a tree lists.
pub(super) const MAX_CONTROLS: usize = 256;
/// Most rows of a list without a window (scope rules, credentials).
const MAX_ROWS: usize = 1_000;
/// Rows around a selection in the dispatcher's tree.
const PAGE: usize = 48;

pub(super) fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

pub(super) fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

pub(super) fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// FNV-1a over `bytes` (a short stable name for a key holding target
/// text).
pub(crate) fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A discovered control's key: its action id and a hash of the whole
/// action (two `FormField`s differ by their argument).
pub(super) fn control_key(action: &Action) -> NodeKey {
    owned(format!(
        "{}-{:08x}",
        action.id(),
        fnv(format!("{action:?}").as_bytes()) as u32
    ))
}

/// True for a press the Map lens's tree lists as a discovered control.
pub(super) fn is_control(action: &Action) -> bool {
    matches!(
        action,
        Action::Target(_) | Action::Confirm | Action::Cancel | Action::Search
    )
}

/// The rows a frame shows: `(first, how many)` of the Map tree, the
/// Services tree and the URL table.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Windows {
    pub map: (usize, usize),
    pub hosts: (usize, usize),
    pub urls: (usize, usize),
    /// MAP-SRC: the file browser's listing.
    pub shares: (usize, usize),
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    /// `Lens(map)`.
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("map"))
    }
    /// The open modal.
    pub fn modal() -> NodeId {
        Self::lens().child(&slot("modal"))
    }
    /// The chips over the rows (`all · • visited N · ◌ found N`).
    pub fn seen() -> NodeId {
        Self::lens().child(&slot("seen"))
    }
    /// The action row over the card.
    pub fn actions() -> NodeId {
        Self::lens().child(&slot("actions"))
    }
    /// The discovered control running `action`.
    pub fn control(action: &Action) -> NodeId {
        Self::lens()
            .child(&slot("controls"))
            .child(&control_key(action))
    }
}

/// The tree, its resolve table and the press → node registry the frame
/// places by.
pub(super) struct Built {
    /// `Lens(map)`.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// Pane press → node.
    pub panes: HashMap<usize, NodeId>,
    /// Row press `(pane, row)` → node.
    pub rows: HashMap<(usize, u64), NodeId>,
    /// Any other press (toggles, the modal's frame) → node.
    pub presses: Vec<(HitTarget, NodeId)>,
}

/// The node action for `action` on node `id`, recorded in `resolve`.
pub(super) fn act(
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

/// A node's id under `parent`.
pub(super) fn at(parent: NodeId, key: &NodeKey) -> NodeId {
    parent.child(key)
}

/// `FOCUSABLE`, and `FOCUSED` when `on`.
pub(super) fn focusable(on: bool) -> NodeState {
    if on {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    }
}

/// The pane chain without a modal and without an open field (the field
/// is a child of its list), `target` dropped (it is on the lens).
pub(super) fn chain(t: &Target, pane: usize) -> Vec<Context> {
    let mut c = if t.surface_on() {
        t.surface_chain(pane)
    } else {
        super::base_chain(t, pane)
    };
    c.retain(|x| *x != Context::Target && *x != Context::TextInput);
    c
}

/// Wraps `content` (keyed and labelled by the caller) in one node per
/// context of `chain` (innermost first): `content` takes `chain[0]`, a
/// `Group` per further context, the outermost a `Region` keyed `key`.
/// Returns the region and the content's id (so the caller can place it).
/// The id [`nest`] gives the content keyed `content` (for a child that
/// needs its own id while it is built).
pub(super) fn nest_id(
    parent: NodeId,
    key: &'static str,
    chain: &[Context],
    content: &NodeKey,
) -> NodeId {
    let mut id = at(parent, &slot(key));
    for c in chain.iter().skip(1).rev().skip(1) {
        id = at(id, &owned(c.name().to_owned()));
    }
    at(id, content)
}

pub(super) fn nest(
    parent: NodeId,
    key: &'static str,
    label: &str,
    chain: &[Context],
    content: NodeSpec,
) -> (NodeSpec, NodeId) {
    // Wrappers between the region and the content, outermost first.
    let wrappers: Vec<Context> = chain.iter().skip(1).rev().skip(1).copied().collect();
    let id = nest_id(parent, key, chain, &content.key);
    let mut node = match chain.first() {
        Some(c) => content.context(ctx(*c)),
        None => content,
    };
    for c in wrappers.iter().rev() {
        node = NodeSpec::new(
            owned(c.name().to_owned()),
            Role::Group,
            TreeText::hexe(label.to_owned()),
        )
        .context(ctx(*c))
        .child(node);
    }
    let mut region = NodeSpec::new(slot(key), Role::Region, TreeText::hexe(label.to_owned()))
        .state(NodeState::FOCUSABLE)
        .child(node);
    if chain.len() > 1 {
        if let Some(c) = chain.last() {
            region = region.context(ctx(*c));
        }
    }
    (region, id)
}

/// Builds the lens. `show_focus`: mark the focused node `FOCUSED` (the
/// dispatcher always does). `controls`: the controls the last frame drew.
pub(super) fn build(t: &Target, w: &Windows, show_focus: bool, controls: &[Action]) -> Built {
    let mut b = Built {
        spec: NodeSpec::new(
            slot("map"),
            Role::Lens(Cow::Borrowed("map")),
            TreeText::hexe("Map"),
        )
        .context(ctx(Context::Target)),
        resolve: Vec::new(),
        panes: HashMap::new(),
        rows: HashMap::new(),
        presses: Vec::new(),
    };
    let lens = Ids::lens();
    let modal = t.modal.is_some();
    let focus = t.panes().focus();
    let on = |pane: usize| show_focus && !modal && focus == pane;
    let view = match t.view {
        View::Scope => "scope",
        View::Credentials => "credentials",
        View::Services => "services",
        View::SiteMap => "site map",
        View::Graph => "graph",
    };
    let mut spec = std::mem::replace(
        &mut b.spec,
        NodeSpec::new(slot("map"), Role::Group, TreeText::hexe("")),
    )
    .value(TreeText::hexe(view));
    let theme = crate::theme::Theme::default();

    // The opened exchange, or the preview out of its glance: the message
    // role's request and response.
    let previewed = t.surface_on() && !t.card.exchange && t.card.preview_panes().is_some();
    if (t.surface_on() && t.card.exchange) || previewed {
        if previewed {
            spec = spec.child(seen_bar(t, &mut b));
            spec = spec.child(map_tree(t, w, &mut b, on(SURF_TREE)));
            if let Some(bar) = actions_bar(t, &mut b) {
                spec = spec.child(bar);
            }
            spec = spec.child(card(t, &mut b, on(SURF_CARD)));
        }
        let (region_key, region_label) = if previewed {
            ("preview", "Preview")
        } else {
            ("exchange", "Exchange")
        };
        let mut article = NodeSpec::new(
            slot("lines"),
            Role::Article,
            TreeText::hexe(if previewed {
                "Request preview"
            } else {
                "Exchange"
            }),
        );
        let ids_base = |pane: usize| {
            (
                pane,
                if pane == EX_REQUEST {
                    "request"
                } else {
                    "response"
                },
            )
        };
        let mut docs = Vec::new();
        // `editor` is on each message; the article holds the rest.
        let rest: Vec<Context> = chain(t, if previewed { SURF_PREVIEW } else { focus })
            .iter()
            .skip(1)
            .copied()
            .collect();
        let article_at = nest_id(lens, region_key, &rest, &slot("lines"));
        for pane in [EX_REQUEST, EX_RESPONSE] {
            let (_, key) = ids_base(pane);
            let focused = show_focus
                && !modal
                && (!previewed || focus == SURF_PREVIEW)
                && t.card.exchange_pane == pane - EX_REQUEST;
            docs.push((pane, key, focused));
            let bare = NodeSpec::new(
                slot(key),
                if pane == EX_REQUEST {
                    Role::RequestView { editable: false }
                } else {
                    Role::ResponseView
                },
                TreeText::hexe(if pane == EX_REQUEST {
                    "Request"
                } else {
                    "Response"
                }),
            )
            .context(ctx(Context::Editor))
            .state(focusable(focused) | NodeState::READ_ONLY);
            // Loaded, it is the message role's node (its summary, the view
            // switch, the exchange verbs); its id is the article's child.
            let loaded = t.card.subject().and_then(|id| t.card.loaded_for(id));
            let shown = loaded.and_then(|l| {
                if pane == EX_REQUEST {
                    Some((&l.request, l))
                } else {
                    l.response.as_ref().map(|p| (p, l))
                }
            });
            article = article.child(match shown {
                Some((p, l)) => crate::ui::roles::message::spec(
                    p,
                    slot(key),
                    if pane == EX_REQUEST {
                        "Request"
                    } else {
                        "Response"
                    },
                    at(article_at, &slot(key)),
                    focused,
                    &l.exchange(),
                    &mut b.resolve,
                ),
                None => bare,
            });
        }
        let (region, article_id) = nest(lens, region_key, region_label, &rest, article);
        for (pane, key, _) in docs {
            b.panes.insert(pane, at(article_id, &slot(key)));
        }
        if previewed {
            b.panes.insert(SURF_PREVIEW, article_id);
        }
        spec = spec.child(region);
    } else if let Some(br) = t.browser.as_deref().filter(|_| t.browsing()) {
        // MAP-SRC: the file browser stands in the rows' and the card's place.
        for node in super::shares_nodes::build(t, br, w.shares, &mut b, on(SURF_TREE)) {
            spec = spec.child(node);
        }
    } else if t.surface_on() {
        spec = spec.child(seen_bar(t, &mut b));
        spec = spec.child(map_tree(t, w, &mut b, on(SURF_TREE)));
        if let Some(bar) = actions_bar(t, &mut b) {
            spec = spec.child(bar);
        }
        spec = spec.child(card(t, &mut b, on(SURF_CARD)));
        let doc = NodeSpec::new(
            slot("request"),
            Role::Document,
            TreeText::hexe("Request preview"),
        )
        .state(focusable(on(SURF_PREVIEW)) | NodeState::READ_ONLY);
        let (region, id) = nest(lens, "preview", "Preview", &chain(t, SURF_PREVIEW), doc);
        b.panes.insert(SURF_PREVIEW, id);
        spec = spec.child(region);
    } else {
        match t.view {
            View::Scope => spec = spec.child(rules(t, &mut b, on(RULES), &theme)),
            View::Credentials => spec = spec.child(creds(t, &mut b, on(CREDS))),
            View::Services | View::SiteMap | View::Graph => {
                for (pane, _) in t.services_panes.specs().iter().enumerate() {
                    let node = if t.services.urls.is_some() && pane == t.services.table_pane() {
                        urls(t, w, &mut b, pane, on(pane))
                    } else if pane == SVC_TREE {
                        hosts(t, w, &mut b, on(pane), &theme)
                    } else {
                        let doc = NodeSpec::new(
                            slot("detail"),
                            Role::Document,
                            TreeText::hexe("Service detail"),
                        )
                        .state(focusable(on(pane)) | NodeState::READ_ONLY);
                        let (region, id) = nest(lens, "detail", "Detail", &chain(t, pane), doc);
                        b.panes.insert(pane, id);
                        region
                    };
                    spec = spec.child(node);
                }
            }
        }
    }

    // The controls the last frame drew.
    if !controls.is_empty() {
        let bar = at(lens, &slot("controls"));
        let mut toolbar =
            NodeSpec::new(slot("controls"), Role::Toolbar, TreeText::hexe("Controls"));
        let mut seen = std::collections::HashSet::new();
        for a in controls.iter().take(MAX_CONTROLS) {
            let key = control_key(a);
            if !seen.insert(key.clone()) {
                continue;
            }
            let id = at(bar, &key);
            toolbar = toolbar.child(
                NodeSpec::new(key, Role::Button, TreeText::hexe(a.title())).action(act(
                    &mut b.resolve,
                    id,
                    a.clone(),
                    ActionKind::Primary,
                )),
            );
        }
        spec = spec.child(toolbar);
    }

    // An open modal, last so it holds the focus.
    if let Some(m) = &t.modal {
        let mut state = NodeState::MODAL;
        if show_focus {
            state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
        }
        let kind = match m {
            Modal::Path(_) => "path",
            Modal::Args(_) | Modal::Edit(_) => "command",
            Modal::Scan(_) => "scan",
            Modal::Origins(_) => "origins",
            Modal::Remove(_) => "remove",
            Modal::Api(_) => "api",
            Modal::Rule(_) => "rule",
            Modal::Cred(_) => "credential",
        };
        let mut dialog = NodeSpec::new(
            slot("modal"),
            Role::Dialog,
            TreeText::hexe(t.focused_title()),
        )
        .value(TreeText::hexe(kind))
        .context(ctx(Context::TextInput))
        .state(state);
        if let Modal::Path(p) = m {
            // Rule 12: the prompt's field is a `Field(Path)`; Tab
            // completes it because of its role.
            let mut field = NodeSpec::new(
                slot("path"),
                crate::ui::roles::field::PATH,
                TreeText::hexe("Path"),
            )
            .state(NodeState::FOCUSABLE);
            if !p.input.text().is_empty() {
                // The user's text.
                field = field.value(TreeText::target(p.input.text().to_owned()));
            }
            if show_focus {
                field = field.state(NodeState::FOCUSED);
            }
            field = crate::ui::roles::field::with_note(field, p.matches());
            dialog = dialog.child(crate::ui::roles::field::with_complete(
                field,
                Ids::modal().child(&slot("path")),
                &mut b.resolve,
            ));
        }
        if let Modal::Api(f) = m {
            dialog = super::api_form::nodes(f, dialog, show_focus, &mut b.resolve);
        }
        spec = spec.child(dialog);
        b.presses.push((HitTarget::Overlay, Ids::modal()));
    }
    b.spec = spec;
    b
}

/// The chips over the rows (MAP-E2, F6): which paths are listed, each
/// with its count (the shown host's while the hosts stand on the page).
/// The chosen one is `EXPANDED` (the toolbar role's "on" look).
fn seen_bar(t: &Target, b: &mut Built) -> NodeSpec {
    use super::kinds::Seen;
    let s = &t.surface;
    let counts = if s.host_only() {
        s.selected()
            .and_then(|i| s.seen_counts(i))
            .unwrap_or_default()
    } else {
        s.seen_total()
    };
    let bar = Ids::seen();
    let mut toolbar = NodeSpec::new(slot("seen"), Role::Toolbar, TreeText::hexe("Paths shown"));
    // After `← Places`: the way back to the hosts page.
    if t.page.places {
        let id = at(bar, &slot("hosts"));
        toolbar = toolbar.child(
            NodeSpec::new(slot("hosts"), Role::Button, TreeText::hexe("Hosts")).action(act(
                &mut b.resolve,
                id,
                Action::Target(TargetCmd::MapHosts),
                ActionKind::Secondary,
            )),
        );
    }
    for seen in Seen::ALL {
        let key = slot(seen.word());
        let id = at(bar, &key);
        let mut n = NodeSpec::new(key, Role::Button, TreeText::hexe(seen.word())).action(act(
            &mut b.resolve,
            id,
            Action::Target(TargetCmd::MapSeen(seen)),
            ActionKind::Secondary,
        ));
        match seen {
            Seen::All => {}
            Seen::Visited => n = n.value(TreeText::hexe(counts.visited.to_string())),
            Seen::Found => n = n.value(TreeText::hexe(counts.found.to_string())),
        }
        if t.tree.filter.seen == seen {
            n = n.state(NodeState::EXPANDED);
        }
        toolbar = toolbar.child(n);
    }
    toolbar
}

/// The keys of the action row's buttons, in order.
pub(super) const ACTION_KEYS: [&str; 10] = [
    "recast", "ritual", "traffic", "copy", "scope", "run", "points", "tag", "note", "browse",
];

/// The action row over the card (MAP-E2, `map.md` §31.4): what the
/// selected row offers, most used first. `None` with nothing selected,
/// on a group header or cap row, and while the card is drilled in (the
/// verbs act on the tree's selected row).
fn actions_bar(t: &Target, b: &mut Built) -> Option<NodeSpec> {
    use super::surface::{Mark, RowKind};
    let row = t.surface.selected_row()?;
    if !t.card.trail.is_empty() {
        return None;
    }
    if let RowKind::Share { .. } = row.kind {
        // MAP-SRC: a share has one verb, its file browser.
        let id = at(Ids::actions(), &slot("browse"));
        return Some(
            NodeSpec::new(slot("actions"), Role::Toolbar, TreeText::hexe("Actions")).child(
                NodeSpec::new(slot("browse"), Role::Button, TreeText::hexe("Browse")).action(act(
                    &mut b.resolve,
                    id,
                    Action::Target(TargetCmd::Share(super::actions::ShareCmd::Open)),
                    ActionKind::Primary,
                )),
            ),
        );
    }
    let (host, service, path) = match row.kind {
        RowKind::Host(_) => (true, false, false),
        RowKind::Service(..) => (false, true, false),
        RowKind::Path { .. } => (false, false, true),
        _ => return None,
    };
    let web = match row.kind {
        RowKind::Service(h, sv) => t
            .surface
            .tree()
            .hosts
            .get(h)
            .and_then(|h| h.services.get(sv))
            .is_some_and(|sv| super::kinds::Kind::of(sv) == super::kinds::Kind::Http),
        _ => path,
    };
    let bar = Ids::actions();
    let mut toolbar = NodeSpec::new(slot("actions"), Role::Toolbar, TreeText::hexe("Actions"));
    let mut button = |key: &'static str,
                      label: &str,
                      action: Action,
                      kind: ActionKind,
                      off: bool,
                      toolbar: NodeSpec| {
        let id = at(bar, &slot(key));
        let mut n = NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label.to_owned()));
        if off {
            n = n.state(NodeState::DISABLED);
        } else {
            n = n.action(act(&mut b.resolve, id, action, kind));
        }
        toolbar.child(n)
    };
    if path {
        toolbar = button(
            "recast",
            "→ Recast",
            Action::SendToRecast,
            ActionKind::Primary,
            false,
            toolbar,
        );
        toolbar = button(
            "ritual",
            "→ Ritual",
            Action::SendToRitual,
            ActionKind::Secondary,
            false,
            toolbar,
        );
    }
    toolbar = button(
        "traffic",
        "Traffic",
        Action::Target(TargetCmd::MapShowInTraffic),
        ActionKind::Secondary,
        row.unseen || row.req.is_none(),
        toolbar,
    );
    if web {
        toolbar = button(
            "copy",
            "Copy URL",
            Action::CopyUrl,
            ActionKind::Secondary,
            false,
            toolbar,
        );
    }
    let (label, cmd) = if row.scope == Some(Mark::In) {
        ("Exclude", TargetCmd::Exclude)
    } else {
        ("Include", TargetCmd::Include)
    };
    toolbar = button(
        "scope",
        label,
        Action::Target(cmd),
        ActionKind::Secondary,
        false,
        toolbar,
    );
    if host || service {
        toolbar = button(
            "run",
            "Run…",
            Action::Target(TargetCmd::RunAction),
            ActionKind::Secondary,
            false,
            toolbar,
        );
    }
    if path {
        toolbar = button(
            "points",
            "Points",
            Action::Target(TargetCmd::MapInsertionPoints),
            ActionKind::Secondary,
            t.points_request().is_none(),
            toolbar,
        );
    }
    // The way into an empty `Tags` or `Note` (the card gives them no
    // line, §31.5); a filled one is its own row in Facts.
    let ways = t
        .card
        .shown
        .as_ref()
        .map_or((false, false), |s| (s.tag_way, s.note_way));
    use crate::entity_edit::GraphEditCmd;
    for (way, key, label, cmd) in [
        (ways.0, "tag", "Tag…", GraphEditCmd::TagAdd),
        (ways.1, "note", "Note…", GraphEditCmd::NoteEdit),
    ] {
        if way {
            toolbar = button(
                key,
                label,
                Action::GraphEdit(cmd),
                ActionKind::Secondary,
                false,
                toolbar,
            );
        }
    }
    Some(toolbar)
}

/// The Map tree pane: the tree's rows (a toggle on each that has
/// children) and an open filter field. With the hosts on the left bar
/// (MAP-E2) it lists the shown host's rows only.
fn map_tree(t: &Target, w: &Windows, b: &mut Built, on: bool) -> NodeSpec {
    let s = &t.surface;
    let rows = s.rows();
    let (lo, hi) = s.bounds();
    let first = w.map.0.clamp(lo, hi);
    let mut tree =
        NodeSpec::new(slot("rows"), Role::Tree, TreeText::hexe("Map tree")).count(Count {
            total: (hi - lo) as u64,
            first_shown: (first - lo) as u64,
        });
    let c = chain(t, SURF_TREE);
    let (_, tree_id) = nest(Ids::lens(), "tree", "Map", &c, tree.clone());
    // The hosts page has the keys: no row here is the focus.
    let on = on && !t.keys_on_page();
    let mut row_focused = false;
    for i in first..first.saturating_add(w.map.1).min(hi) {
        let Some(row) = rows.get(i) else { break };
        let key = super::page::row_key(row, i);
        let id = at(tree_id, &key);
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        b.rows.insert((SURF_TREE, row_no), id);
        // A service reads `smb 445`, as its row does.
        let label = match row.kind {
            super::surface::RowKind::Service(h, sv) => s
                .tree()
                .hosts
                .get(h)
                .and_then(|h| h.services.get(sv))
                .map_or_else(|| row.label.clone(), super::surface::svc_title),
            _ => row.label.clone(),
        };
        let mut item = NodeSpec::new(key, Role::TreeItem, TreeText::target(label));
        if !row.detail.is_empty() {
            item = item.value(TreeText::target(row.detail.clone()));
        }
        let mut state = NodeState::EMPTY;
        // F6: a requested path is `VISITED`; one only found lacks it (and
        // says who found it in its value).
        if super::surface_render::seen_of(row) == Some(true) {
            state |= NodeState::VISITED;
        }
        if row.has_children {
            state |= if row.expanded {
                NodeState::EXPANDED
            } else {
                NodeState::COLLAPSED
            };
            let tid = at(id, &slot("toggle"));
            let action = Action::Target(TargetCmd::ToggleRow(row_no));
            b.presses
                .push((HitTarget::Button(Box::new(action.clone())), tid));
            item = item.child(
                NodeSpec::new(
                    slot("toggle"),
                    Role::Button,
                    TreeText::hexe(if row.expanded { "Collapse" } else { "Expand" }),
                )
                .action(act(&mut b.resolve, tid, action, ActionKind::Primary)),
            );
        }
        if s.selected() == Some(i) {
            state |= NodeState::SELECTED;
            if on && t.filter.is_none() {
                state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
        }
        tree = tree.child(item.state(state));
    }
    let mut ts = NodeState::FOCUSABLE;
    if on && !row_focused && t.filter.is_none() {
        ts |= NodeState::FOCUSED;
    }
    if let Some(f) = &t.filter {
        tree = tree.child(
            NodeSpec::new(slot("filter"), Role::TextInput, TreeText::hexe("Filter"))
                .value(TreeText::hexe(f.text().to_owned()))
                .context(ctx(Context::TextInput))
                .state(focusable(on)),
        );
    }
    let (region, id) = nest(Ids::lens(), "tree", "Map", &c, tree.state(ts));
    b.panes.insert(SURF_TREE, id);
    region
}

/// The card pane: the shown node's lines (rules as headings, facts as
/// text, rows as items).
fn card(t: &Target, b: &mut Built, on: bool) -> NodeSpec {
    let mut article = NodeSpec::new(slot("lines"), Role::Article, TreeText::hexe("Card"));
    let c = chain(t, SURF_CARD);
    let (_, article_id) = nest(Ids::lens(), "card", "Card", &c, article.clone());
    let mut row_focused = false;
    // MAP-SRC: a share's card is its facts from the store.
    let share = t.share_row().is_some() && t.card.trail.is_empty();
    if share {
        let facts = super::surface_render::card_of(t)
            .map(|v| v.facts)
            .unwrap_or_default();
        for (i, (label, value, _)) in facts.into_iter().enumerate() {
            article = article.child(
                NodeSpec::new(
                    owned(format!("share-fact-{i}")),
                    Role::Paragraph,
                    TreeText::hexe(label),
                )
                .value(TreeText::target(value)),
            );
        }
    }
    if let Some(shown) = t.card.shown.as_ref().filter(|_| !share) {
        for (i, line) in shown.lines.iter().enumerate().take(MAX_ROWS) {
            let key = owned(format!(
                "line-{:016x}",
                fnv(shown.keys.get(i).map_or(b"", |k| k.as_bytes()))
            ));
            let node = match line {
                super::card::Line::Rule { title, count, .. } => {
                    let mut n = NodeSpec::new(key, Role::Heading, TreeText::hexe(*title));
                    if let Some(c) = count {
                        n = n.value(TreeText::hexe(c.clone()));
                    }
                    n
                }
                super::card::Line::Fact { label, value, .. } => {
                    NodeSpec::new(key, Role::Paragraph, TreeText::hexe(*label))
                        .value(TreeText::target(value.clone()))
                }
                super::card::Line::Issue { severity, text } => {
                    NodeSpec::new(key, Role::Paragraph, TreeText::hexe(severity.label()))
                        .value(TreeText::target(text.clone()))
                }
                super::card::Line::Row { segs, .. } => {
                    let id = at(article_id, &key);
                    b.rows
                        .insert((SURF_CARD, super::card::row_hit(t.card.gen, i)), id);
                    let text: Vec<&str> = segs.iter().map(|s| s.text.as_str()).collect();
                    let mut n =
                        NodeSpec::new(key, Role::ListItem, TreeText::target(text.join(" ")));
                    if t.card.sel == Some(i) {
                        let mut st = NodeState::SELECTED;
                        if on {
                            st |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                            row_focused = true;
                        }
                        n = n.state(st);
                    }
                    n
                }
            };
            article = article.child(node);
        }
    }
    let mut st = NodeState::FOCUSABLE | NodeState::READ_ONLY;
    if on && !row_focused {
        st |= NodeState::FOCUSED;
    }
    let (region, id) = nest(Ids::lens(), "card", "Card", &c, article.state(st));
    b.panes.insert(SURF_CARD, id);
    region
}

/// The Services tree pane: one item per row of the window (a toggle on
/// each that has children) and an open filter field.
fn hosts(
    t: &Target,
    w: &Windows,
    b: &mut Built,
    on: bool,
    theme: &crate::theme::Theme,
) -> NodeSpec {
    let s = &t.services;
    let rows = s.rows();
    let mut list =
        NodeSpec::new(slot("hosts"), Role::List, TreeText::hexe("Service tree")).count(Count {
            total: rows.len() as u64,
            first_shown: w.hosts.0 as u64,
        });
    let c = chain(t, SVC_TREE);
    let (_, list_id) = nest(Ids::lens(), "services", "Services", &c, list.clone());
    let mut row_focused = false;
    for i in w.hosts.0..w.hosts.0.saturating_add(w.hosts.1) {
        let Some(row) = rows.get(i).copied() else {
            break;
        };
        let key = owned(format!(
            "row-{:016x}",
            fnv(format!("{:?}", row.key).as_bytes())
        ));
        let id = at(list_id, &key);
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        b.rows.insert((SVC_TREE, row_no), id);
        let line = super::services::render::row_line(s, row, false, 200, theme);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let mut item = NodeSpec::new(
            key,
            Role::ListItem,
            TreeText::target(text.trim().to_owned()),
        );
        let mut state = NodeState::EMPTY;
        if row.has_children {
            state |= if row.expanded {
                NodeState::EXPANDED
            } else {
                NodeState::COLLAPSED
            };
            let tid = at(id, &slot("toggle"));
            let action = Action::Target(TargetCmd::ServicesToggleRow(row_no));
            b.presses
                .push((HitTarget::Button(Box::new(action.clone())), tid));
            item = item.child(
                NodeSpec::new(
                    slot("toggle"),
                    Role::Button,
                    TreeText::hexe(if row.expanded { "Collapse" } else { "Expand" }),
                )
                .action(act(&mut b.resolve, tid, action, ActionKind::Primary)),
            );
        }
        if s.selected() == Some(i) {
            state |= NodeState::SELECTED;
            if on && s.field.is_none() {
                state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
        }
        list = list.child(item.state(state));
    }
    let mut ls = NodeState::FOCUSABLE;
    if on && !row_focused && s.field.is_none() {
        ls |= NodeState::FOCUSED;
    }
    if let Some(f) = &s.field {
        list = list.child(
            NodeSpec::new(slot("filter"), Role::TextInput, TreeText::hexe("Filter"))
                .value(TreeText::hexe(f.text().to_owned()))
                .context(ctx(Context::TextInput))
                .state(focusable(on)),
        );
    }
    let (region, id) = nest(Ids::lens(), "services", "Services", &c, list.state(ls));
    b.panes.insert(SVC_TREE, id);
    region
}

/// The URL table pane: one row per URL (or group) of the window and an
/// open filter field.
fn urls(t: &Target, w: &Windows, b: &mut Built, pane: usize, on: bool) -> NodeSpec {
    let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("URL table"));
    let mut c = chain(t, pane);
    let field = t.services.urls.as_ref().and_then(|u| u.field.as_ref());
    if field.is_some() {
        // The field takes the keys: the table adds no `service_urls`.
        c.retain(|x| *x != Context::ServiceUrls);
        c.insert(0, Context::List);
        c.dedup();
    }
    // With the field open the chain is `list` → `services` (the region
    // keeps `services`, the table `list`).
    let (_, table_id) = nest(Ids::lens(), "urls", "URLs", &c, table.clone());
    // The header row (roles-tables): one `ColumnHeader` per drawn
    // column, each carrying its sort as `Primary`. The sorted column is
    // `SELECTED`; newest sorts on no column of its own, so Path carries
    // it with the word the drawn label shows (`Path · newest▾`). A
    // column the width sheds stays in the tree, `HIDDEN` (§18).
    let sort = t.services.urls.as_ref().map(|u| u.sort);
    let header_id = at(table_id, &crate::ui::roles::table::header_key());
    let mut header = NodeSpec::new(
        crate::ui::roles::table::header_key(),
        Role::Row,
        TreeText::hexe("Columns"),
    );
    for col in super::services::url_render::tree_cols(t.urls_area.map(|r| r.width)) {
        let mut h = NodeSpec::new(slot(col.key), Role::ColumnHeader, TreeText::hexe(col.label));
        let active = sort.is_some_and(|s| {
            s == col.sort
                || (s == super::actions::UrlSort::Newest
                    && col.sort == super::actions::UrlSort::Path)
        });
        if active {
            h = h.state(NodeState::SELECTED);
            if sort == Some(super::actions::UrlSort::Newest) {
                h = h.value(TreeText::hexe(super::actions::UrlSort::Newest.label()));
            }
        }
        h = h.action(act(
            &mut b.resolve,
            at(header_id, &slot(col.key)),
            Action::Target(TargetCmd::UrlsSortBy(col.sort)),
            ActionKind::Primary,
        ));
        if col.hidden {
            h = h.state(NodeState::HIDDEN);
        }
        header = header.child(h);
    }
    table = table.child(header);
    let mut row_focused = false;
    if let Some(u) = &t.services.urls {
        let list = t.services.table_urls();
        table = table.count(Count {
            total: u.rows().len() as u64,
            first_shown: w.urls.0 as u64,
        });
        for i in w.urls.0..w.urls.0.saturating_add(w.urls.1) {
            let Some(row) = u.rows().get(i) else { break };
            let (key, label) = match row {
                super::services::urls::UrlRow::Url { index, .. } => match list.get(*index) {
                    Some(d) => (
                        owned(format!("url-{}", d.id)),
                        TreeText::target(d.url.clone()),
                    ),
                    None => (owned(format!("url-at-{index}")), TreeText::hexe("")),
                },
                super::services::urls::UrlRow::Group { members, .. } => (
                    owned(format!(
                        "group-{}",
                        members
                            .first()
                            .and_then(|m| list.get(*m))
                            .map_or(-1, |d| d.id)
                    )),
                    TreeText::hexe(format!("{} URLs", members.len())),
                ),
            };
            let id = at(table_id, &key);
            b.rows
                .insert((pane, u64::try_from(i).unwrap_or(u64::MAX)), id);
            let mut n = NodeSpec::new(key, Role::Row, label);
            if u.selected() == Some(i) {
                let mut st = NodeState::SELECTED;
                if on && field.is_none() {
                    st |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                    row_focused = true;
                }
                n = n.state(st);
            }
            table = table.child(n);
        }
    }
    let mut ts = NodeState::FOCUSABLE;
    if on && !row_focused && field.is_none() {
        ts |= NodeState::FOCUSED;
    }
    if let Some(f) = field {
        table = table.child(
            NodeSpec::new(slot("filter"), Role::TextInput, TreeText::hexe("Filter"))
                .value(TreeText::hexe(f.text().to_owned()))
                .context(ctx(Context::TextInput))
                .state(focusable(on)),
        );
    }
    let (region, id) = nest(Ids::lens(), "urls", "URLs", &c, table.state(ts));
    b.panes.insert(pane, id);
    region
}

/// The Scope view: one item per rule (includes, then excludes).
fn rules(t: &Target, b: &mut Built, on: bool, theme: &crate::theme::Theme) -> NodeSpec {
    let scope = t.scope();
    let mut list = NodeSpec::new(slot("rules"), Role::List, TreeText::hexe("Rules")).count(Count {
        total: super::scope::rule_count(scope) as u64,
        first_shown: 0,
    });
    let c = chain(t, RULES);
    let (_, list_id) = nest(Ids::lens(), "scope", "Scope", &c, list.clone());
    let mut row_focused = false;
    let inc = scope.include.len();
    let all = scope
        .include
        .iter()
        .enumerate()
        .map(|(i, r)| (i, format!("include-{}", i + 1), r))
        .chain(
            scope
                .exclude
                .iter()
                .enumerate()
                .map(|(i, r)| (inc + i, format!("exclude-{}", i + 1), r)),
        );
    for (i, key, rule) in all.take(MAX_ROWS) {
        let key = owned(key);
        let id = at(list_id, &key);
        b.rows
            .insert((RULES, u64::try_from(i).unwrap_or(u64::MAX)), id);
        let line = super::render::rule_line(rule, false, 200, theme);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let mut n = NodeSpec::new(key, Role::ListItem, TreeText::hexe(text.trim().to_owned()));
        // The `[x]` box toggles the rule.
        let tid = at(id, &slot("toggle"));
        let action = Action::Target(TargetCmd::RuleToggleAt(
            u64::try_from(i).unwrap_or(u64::MAX),
        ));
        b.presses
            .push((HitTarget::Button(Box::new(action.clone())), tid));
        n = n.child(
            NodeSpec::new(slot("toggle"), Role::CheckBox, TreeText::hexe("Enabled"))
                .value(TreeText::hexe(if rule.enabled { "on" } else { "off" }))
                .action(act(&mut b.resolve, tid, action, ActionKind::Primary)),
        );
        if t.rules.selected == Some(i) {
            let mut st = NodeState::SELECTED;
            if on {
                st |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
            n = n.state(st);
        }
        list = list.child(n);
    }
    let mut ls = NodeState::FOCUSABLE;
    if on && !row_focused {
        ls |= NodeState::FOCUSED;
    }
    let (region, id) = nest(Ids::lens(), "scope", "Scope", &c, list.state(ls));
    b.panes.insert(RULES, id);
    region
}

/// The Credentials view: one item per credential reference (never a
/// secret: the label, kind and whether one is stored).
fn creds(t: &Target, b: &mut Built, on: bool) -> NodeSpec {
    let refs = &t.creds.refs;
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Credential list"))
        .count(Count {
            total: refs.len() as u64,
            first_shown: 0,
        });
    let c = chain(t, CREDS);
    let (_, list_id) = nest(Ids::lens(), "credentials", "Credentials", &c, list.clone());
    let mut row_focused = false;
    for (k, r) in refs.iter().enumerate().take(MAX_ROWS) {
        let key = owned(format!("cred-{}", r.id));
        let id = at(list_id, &key);
        b.rows
            .insert((CREDS, u64::try_from(k).unwrap_or(u64::MAX)), id);
        let [label, kind, ..] = super::creds::row_cells(r);
        let mut n = NodeSpec::new(key, Role::ListItem, TreeText::hexe(label))
            .value(TreeText::hexe(kind))
            .description(TreeText::hexe(if r.has_secret {
                "secret set"
            } else {
                "secret not set"
            }));
        if t.creds.list.selected == Some(k) {
            let mut st = NodeState::SELECTED;
            if on {
                st |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
            n = n.state(st);
        }
        list = list.child(n);
    }
    let mut ls = NodeState::FOCUSABLE;
    if on && !row_focused {
        ls |= NodeState::FOCUSED;
    }
    let (region, id) = nest(
        Ids::lens(),
        "credentials",
        "Credentials",
        &c,
        list.state(ls),
    );
    b.panes.insert(CREDS, id);
    region
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the rows around each selection, the controls the last frame drew.
pub(super) fn lens_tree(t: &Target) -> crate::dispatch::LensTree {
    // The shown page, or one around a selection off it.
    let around = |sel: Option<usize>, offset: usize| {
        let first = match sel {
            Some(s) if s < offset || s >= offset + PAGE => s.saturating_sub(PAGE / 2),
            _ => offset,
        };
        (first, PAGE)
    };
    let w = Windows {
        map: around(t.surface.selected(), t.surface.offset()),
        hosts: around(t.services.selected(), t.services.offset()),
        urls: t
            .services
            .urls
            .as_ref()
            .map_or((0, 0), |u| around(u.selected(), u.offset())),
        shares: t
            .browser
            .as_ref()
            .map_or((0, 0), |b| around(Some(b.sel), b.offset)),
    };
    let built = build(t, &w, true, &t.controls);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// The hit map with the frame's tree for Target's drawing: every press
/// the frame records is placed as the node registered for it (a pane, a
/// row, a toggle, the modal's frame, a discovered control), the rest
/// (notes, names, the backdrop, scroll bars, gutters) reaches the map as
/// before.
pub(crate) struct Placer<'a> {
    map: &'a mut HitMap,
    nodes: &'a Nodes,
    built: &'a Built,
    tool: TabId,
}

impl<'a> Placer<'a> {
    /// A placer over `map` for `tool`'s frame tree.
    pub(super) fn new(
        map: &'a mut HitMap,
        nodes: &'a Nodes,
        built: &'a Built,
        tool: TabId,
    ) -> Self {
        Self {
            map,
            nodes,
            built,
            tool,
        }
    }

    /// Records `target` at `rect`, as its node when the tree has one.
    pub(crate) fn push(&mut self, rect: Rect, target: HitTarget) {
        match self.node_for(&target) {
            Some(id) => self.nodes.place_as(self.map, rect, id, target),
            None => self.map.push(rect, target),
        }
    }

    /// Records a one-line text field drawn in `rect`.
    pub(crate) fn text_field(&mut self, rect: Rect) {
        self.map.text_field(rect);
    }

    /// Places the regions pushed since `from` (a [`HitMap::mark`]) as
    /// their nodes (a modal drawn by shared code that records into the
    /// bare map).
    pub(crate) fn adopt_since(&mut self, from: usize) {
        let (built, tool) = (self.built, self.tool);
        self.nodes
            .adopt_since(self.map, from, |t| node_for(built, tool, t));
    }

    fn node_for(&self, target: &HitTarget) -> Option<NodeId> {
        node_for(self.built, self.tool, target)
    }

    /// Draws the chips over the rows (the `seen` toolbar) in the one-row
    /// `rect` through the toolbar role; returns the cells they take.
    pub(crate) fn seen_bar(
        &mut self,
        rect: Rect,
        frame: &mut ratatui::Frame,
        cx: &crate::tools::RenderCx,
    ) -> u16 {
        use crate::ui::roles::toolbar::{self, Hint, Hints, Weight};
        let tree = self.nodes.tree();
        let Some(bar) = tree.get(Ids::seen()) else {
            return 0;
        };
        let plain = !cx.theme.glyphs.minimap();
        let mut hints = Hints::new();
        // The chips start under the rows' labels.
        let mut used = 1u16;
        for n in tree.children(bar) {
            let count = n.value.as_ref().map_or("", |v| v.text.as_str());
            let text = match n.label.text.as_str() {
                "visited" => format!(
                    "{} visited {count}",
                    super::surface_render::seen_glyph(true, plain)
                ),
                "found" => format!(
                    "{} found {count}",
                    super::surface_render::seen_glyph(false, plain)
                ),
                "Hosts" => "‹ Hosts".to_owned(),
                other => other.to_owned(),
            };
            used = used
                .saturating_add(crate::ui::width(&text))
                .saturating_add(toolbar::GAP);
            hints.insert(
                n.id,
                Hint {
                    weight: Weight::Flat,
                    drop: None,
                    text: Some(text),
                    ..Hint::default()
                },
            );
        }
        toolbar::draw(
            tree,
            bar,
            &hints,
            self.nodes.actions(),
            rect,
            frame,
            self.map,
            cx.theme,
        );
        used.min(rect.width)
    }

    /// Draws the action row (the `actions` toolbar) in the one-row `rect`
    /// through the toolbar role: `→ Recast` the filled one with its key,
    /// the rest plain text.
    pub(crate) fn actions_bar(
        &mut self,
        rect: Rect,
        frame: &mut ratatui::Frame,
        cx: &crate::tools::RenderCx,
    ) {
        use crate::ui::roles::toolbar::{self, Hint, Hints, Weight};
        if rect.area() == 0 {
            return;
        }
        let tree = self.nodes.tree();
        let Some(bar) = tree.get(Ids::actions()) else {
            return;
        };
        let plain = !cx.theme.glyphs.minimap();
        let chain = super::card_render::card_chain();
        let mut hints = Hints::new();
        for n in tree.children(bar) {
            let label = n.label.text.as_str();
            let key = match &n.key {
                NodeKey::Slot(k) => k.as_ref(),
                _ => "",
            };
            // Give-way ranks: the lowest goes first; Recast never drops.
            let hint = match key {
                "browse" => {
                    let chord = cx.labels.primary_compact(&Action::Confirm, &chain);
                    Hint {
                        weight: Weight::Wide,
                        drop: None,
                        text: Some(match &chord {
                            Some(k) => format!(" {label} {k} "),
                            None => format!(" {label} "),
                        }),
                        ..Hint::default()
                    }
                }
                "recast" => {
                    let chord = cx.labels.primary_compact(&Action::SendToRecast, &chain);
                    Hint {
                        weight: Weight::Wide,
                        drop: None,
                        text: Some(match &chord {
                            Some(k) => format!(" {label} {k} "),
                            None => format!(" {label} "),
                        }),
                        shorter: vec![(60, format!(" {label} "))],
                        ..Hint::default()
                    }
                }
                "scope" => {
                    let mark = match (label, plain) {
                        ("Exclude", false) => "×",
                        ("Exclude", true) => "x",
                        (_, false) => "●",
                        (_, true) => "*",
                    };
                    Hint {
                        weight: Weight::Flat,
                        drop: Some(40),
                        text: Some(format!("{mark} {label}")),
                        ..Hint::default()
                    }
                }
                other => Hint {
                    weight: Weight::Flat,
                    drop: Some(match other {
                        "ritual" => 50,
                        "run" => 45,
                        "traffic" => 30,
                        "copy" => 20,
                        "points" => 10,
                        "tag" => 8,
                        _ => 6,
                    }),
                    shorter: if other == "copy" {
                        vec![(25, "Copy".to_owned())]
                    } else {
                        Vec::new()
                    },
                    ..Hint::default()
                },
            };
            hints.insert(n.id, hint);
        }
        toolbar::draw(
            tree,
            bar,
            &hints,
            self.nodes.actions(),
            rect,
            frame,
            self.map,
            cx.theme,
        );
    }

    /// The frame's tree.
    pub(crate) fn tree(&self) -> &crate::tree::Tree {
        self.nodes.tree()
    }

    /// Draws toolbar node `id` in the one-row `rect` through the toolbar
    /// role.
    pub(crate) fn toolbar(
        &mut self,
        id: NodeId,
        hints: &crate::ui::roles::toolbar::Hints,
        rect: Rect,
        frame: &mut ratatui::Frame,
        theme: &crate::theme::Theme,
    ) {
        let tree = self.nodes.tree();
        if let Some(bar) = tree.get(id) {
            crate::ui::roles::toolbar::draw(
                tree,
                bar,
                hints,
                self.nodes.actions(),
                rect,
                frame,
                self.map,
                theme,
            );
        }
    }

    /// Draws table node `id` in `rect` through the table role; the rows'
    /// area.
    pub(crate) fn table(
        &mut self,
        id: NodeId,
        look: &crate::ui::roles::table::Look,
        rect: Rect,
        frame: &mut ratatui::Frame,
        theme: &crate::theme::Theme,
    ) -> Option<Rect> {
        self.nodes.table(id, look, rect, frame, self.map, theme)
    }

    /// Draws the message viewer of pane `pane` as its node (the message
    /// role): the view switch in the rule on `rule`'s top row, `p`'s bytes
    /// in `content`. Returns the editor's view for the layout note.
    pub(crate) fn message(
        &mut self,
        pane: usize,
        p: &crate::ui::roles::message::Pane,
        rule: Rect,
        content: Rect,
        frame: &mut ratatui::Frame,
        theme: &crate::theme::Theme,
    ) -> Option<crate::editor::EditorView> {
        use crate::ui::roles::message;
        let node = self
            .built
            .panes
            .get(&pane)
            .and_then(|id| self.nodes.get(*id))?;
        let (tree, actions) = (self.nodes.tree(), self.nodes.actions());
        message::draw_switch(tree, node, &actions, rule, frame, self.map, theme);
        message::draw_pane(tree, node, p, content, frame, self.map, theme)
    }

    /// Draws the bytes of pane `pane`'s message viewer as its node, with
    /// no switch of its own (the preview has one switch on its rule for
    /// both messages).
    pub(crate) fn message_body(
        &mut self,
        pane: usize,
        p: &crate::ui::roles::message::Pane,
        content: Rect,
        frame: &mut ratatui::Frame,
        theme: &crate::theme::Theme,
    ) -> Option<crate::editor::EditorView> {
        let node = self
            .built
            .panes
            .get(&pane)
            .and_then(|id| self.nodes.get(*id))?;
        crate::ui::roles::message::draw_pane(
            self.nodes.tree(),
            node,
            p,
            content,
            frame,
            self.map,
            theme,
        )
    }
}

/// The node `built` registered for a press of `tool`'s frame.
fn node_for(built: &Built, tool: TabId, target: &HitTarget) -> Option<NodeId> {
    match target {
        HitTarget::Pane { tool: t, pane } if *t == tool => built.panes.get(pane).copied(),
        HitTarget::Row { tool: t, pane, row } if *t == tool => {
            built.rows.get(&(*pane, *row)).copied()
        }
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => built
            .presses
            .iter()
            .find(|(p, _)| p == target)
            .map(|(_, id)| *id)
            .or_else(|| is_control(a).then(|| Ids::control(a))),
        other => built
            .presses
            .iter()
            .find(|(p, _)| p == other)
            .map(|(_, id)| *id),
    }
}

impl std::ops::Deref for Placer<'_> {
    type Target = HitMap;
    fn deref(&self) -> &HitMap {
        self.map
    }
}

impl std::ops::DerefMut for Placer<'_> {
    fn deref_mut(&mut self) -> &mut HitMap {
        self.map
    }
}

/// The controls a frame drew inside `area` (read back after the frame):
/// every button press the Map lens lists as a control, in order, once.
pub(super) fn discovered(hits: &HitMap, area: Rect) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    // MAP-E2: the chips and the action row are toolbars of the tree
    // already; their buttons are not discovered a second time.
    let own: Vec<NodeId> = ACTION_KEYS
        .iter()
        .map(|k| at(Ids::actions(), &slot(k)))
        .chain(
            super::kinds::Seen::ALL
                .iter()
                .map(|s| at(Ids::seen(), &slot(s.word()))),
        )
        .chain(std::iter::once(at(Ids::seen(), &slot("hosts"))))
        .collect();
    for ((r, t), (_, raw)) in hits.lowered().zip(hits.regions().iter()) {
        if r.intersection(area).is_empty() {
            continue;
        }
        if matches!(raw, HitTarget::Node(id) if own.contains(id)) {
            continue;
        }
        let (HitTarget::Button(a) | HitTarget::ReleaseButton(a)) = t else {
            continue;
        };
        if !is_control(a) || out.contains(a) {
            continue;
        }
        // A toggle of a row is the row's own node.
        if matches!(
            **a,
            Action::Target(
                TargetCmd::ToggleRow(_)
                    | TargetCmd::ServicesToggleRow(_)
                    | TargetCmd::RuleToggleAt(_)
            )
        ) {
            continue;
        }
        out.push((**a).clone());
        if out.len() >= MAX_CONTROLS {
            break;
        }
    }
    out
}

/// The Map lens's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Target.index())?
        .tree();
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens.spec);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(root),
    ))
}
