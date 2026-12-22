//! Map sources (MAP-SRC): the file browser as tree nodes (`docs/ux/map.md`
//! §32.4). Under `Lens(map)`, in place of the rows and the card:
//!
//! - `Toolbar "Path"` (`share-path`): `Services` (back), the host as a
//!   `Label`, then one `Button` per folder of the path from the share
//!   down (the shown one `EXPANDED`, the toolbar role's "on"), each going to its folder.
//! - `Toolbar "Entries shown"` (`share-show`): the chips with their
//!   counts (the chosen one `EXPANDED`) and the account as a `Label`.
//! - `Toolbar "Share actions"` (`share-verbs`): re-list, find, download,
//!   copy path.
//! - `List "Beside"` (`share-beside`): the folders beside the shown one
//!   (at a share's top: the service's shares).
//! - `Region "Share browser"` holding `Table "Listing"`: a header row and
//!   one `Row` per entry of the window, each with a `Cell` per column
//!   (flag, name, size, modified); an open find field is its `SearchBox`.
//! - `DescriptionList "Details"` (`share-details`): `Term`/`Definition`
//!   pairs about the selected entry.
//!
//! Share, folder and file names, sizes, times and server statuses are the
//! target's (`Origin::Target`). **No action here is offered to agents**:
//! opening a folder may list it on the target.

use hexe_core::tree::{ActionKind, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText};

use super::actions::{ShareChip, ShareCmd};
use super::nodes::{act, at, chain, ctx, focusable, nest, nest_id, owned, slot, Built, Ids};
use super::shares::{Browser, Flag, SHARE_LIST, SHARE_PARENT};
use super::{Target, SURF_TREE};
use crate::action::{Action, TargetCmd};
use crate::keymap::Context;
use crate::tools::proxy::columns::clean;

/// The path toolbar's key.
pub(super) const PATH: &str = "share-path";
/// The chips' key.
pub(super) const SHOW: &str = "share-show";
/// The verbs' key.
pub(super) const VERBS: &str = "share-verbs";
/// The parent column's key.
pub(super) const BESIDE: &str = "share-beside";
/// The details' key.
pub(super) const DETAILS: &str = "share-details";
/// The open confirmation's text.
pub(super) const ASK: &str = "share-ask";
/// Most rows of the parent column in the tree.
const BESIDE_MAX: usize = 400;

/// A part's node id under the lens.
pub(super) fn id(key: &'static str) -> NodeId {
    Ids::lens().child(&slot(key))
}

/// The listing table's node id.
pub(super) fn table_id(t: &Target) -> NodeId {
    nest_id(
        Ids::lens(),
        "shares",
        &chain(t, SURF_TREE),
        &slot("listing"),
    )
}

fn share(c: ShareCmd) -> Action {
    Action::Target(TargetCmd::Share(c))
}

/// The browser's nodes, in reading order.
pub(super) fn build(
    t: &Target,
    br: &Browser,
    window: (usize, usize),
    b: &mut Built,
    on: bool,
) -> Vec<NodeSpec> {
    let on = on && !t.keys_on_page();
    let mut out = vec![
        path(br, b),
        show(br, b),
        verbs(br, b),
        beside(br, b),
        listing(t, br, window, b, on),
        details(br),
    ];
    out.extend(br.asking.as_ref().map(question));
    out
}

/// The open confirmation, in words (MAP-SRC2): what the dialog asks, as
/// whom, what the source says about the run (an FTP login is not
/// encrypted; what else nxc does on an NFS call) and the exact command.
/// The dialog itself is an overlay outside the tree; this node is how an
/// agent or a screen reader gets its text. It offers no action: the
/// answer is the user's, in the dialog.
fn question(a: &super::shares::Asking) -> NodeSpec {
    let mut lines = a.question.iter();
    let title = lines.next().cloned().unwrap_or_default();
    let mut node = NodeSpec::new(
        slot(ASK),
        Role::AlertDialog,
        TreeText::target(clean(&title)),
    );
    for (i, line) in lines.enumerate() {
        node = node.child(NodeSpec::new(
            owned(format!("ask-line-{i}")),
            Role::Paragraph,
            TreeText::target(clean(line)),
        ));
    }
    node.child(
        NodeSpec::new(slot("ask-command"), Role::Code, TreeText::hexe("Command"))
            .value(TreeText::target(clean(&a.prepared.display_command()))),
    )
}

fn path(br: &Browser, b: &mut Built) -> NodeSpec {
    let bar = id(PATH);
    let mut toolbar = NodeSpec::new(slot(PATH), Role::Toolbar, TreeText::hexe("Path"));
    toolbar = toolbar.child(
        NodeSpec::new(slot("back"), Role::Button, TreeText::hexe("Services")).action(act(
            &mut b.resolve,
            at(bar, &slot("back")),
            share(ShareCmd::Close),
            ActionKind::Secondary,
        )),
    );
    toolbar = toolbar.child(NodeSpec::new(
        slot("host"),
        Role::Label,
        TreeText::target(br.host_label.clone()),
    ));
    let names = std::iter::once(br.share_name()).chain(br.path.iter().map(String::as_str));
    let last = br.path.len();
    for (n, name) in names.enumerate() {
        let key = owned(format!("crumb-{n}"));
        let nid = at(bar, &key);
        let mut crumb =
            NodeSpec::new(key, Role::Button, TreeText::target(clean(name))).action(act(
                &mut b.resolve,
                nid,
                share(ShareCmd::Crumb(u16::try_from(n).unwrap_or(u16::MAX))),
                ActionKind::Secondary,
            ));
        if n == last {
            crumb = crumb.state(NodeState::EXPANDED);
        }
        toolbar = toolbar.child(crumb);
    }
    toolbar
}

fn show(br: &Browser, b: &mut Built) -> NodeSpec {
    let bar = id(SHOW);
    let mut toolbar = NodeSpec::new(slot(SHOW), Role::Toolbar, TreeText::hexe("Entries shown"));
    let root = br.share();
    let chips = ShareChip::BAR
        .into_iter()
        .chain((br.chip == ShareChip::Find).then_some(ShareChip::Find));
    for chip in chips {
        let key = slot(chip.word());
        let nid = at(bar, &key);
        let mut n = NodeSpec::new(key, Role::Button, TreeText::hexe(chip.word())).action(act(
            &mut b.resolve,
            nid,
            share(ShareCmd::Show(chip)),
            ActionKind::Secondary,
        ));
        let count = match chip {
            ShareChip::All => None,
            ShareChip::Changed => root.map(|r| r.changed),
            ShareChip::Interesting => root.map(|r| r.interesting),
            ShareChip::NotOpened => root.map(|r| r.unopened),
            ShareChip::Find => Some(br.hits.len() as u64),
        };
        if let Some(c) = count {
            n = n.value(TreeText::hexe(c.to_string()));
        }
        if br.chip == chip {
            n = n.state(NodeState::EXPANDED);
        }
        toolbar = toolbar.child(n);
    }
    let mut who = format!("as {}", clean(&br.account_label));
    if let Some(a) = br.access_word() {
        who.push_str(" · ");
        who.push_str(a);
    }
    toolbar.child(NodeSpec::new(
        slot("account"),
        Role::Label,
        TreeText::target(who),
    ))
}

fn verbs(br: &Browser, b: &mut Built) -> NodeSpec {
    let bar = id(VERBS);
    let mut toolbar = NodeSpec::new(slot(VERBS), Role::Toolbar, TreeText::hexe("Share actions"));
    let file = br
        .selected()
        .is_some_and(|n| n.kind != hexe_core::rtree::EntryKind::Dir && !n.gone());
    let items: [(&'static str, &str, Action, bool); 4] = [
        ("relist", "Re-list", share(ShareCmd::Relist), br.flat()),
        (
            "find",
            "Find",
            Action::Find(crate::action::FindCmd::Open),
            false,
        ),
        ("download", "Download…", share(ShareCmd::Download), !file),
        (
            "copy",
            "Copy path",
            share(ShareCmd::CopyPath),
            br.selected().is_none(),
        ),
    ];
    for (key, label, action, off) in items {
        let nid = at(bar, &slot(key));
        let mut n = NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label));
        if off {
            n = n.state(NodeState::DISABLED);
        } else {
            n = n.action(act(&mut b.resolve, nid, action, ActionKind::Secondary));
        }
        toolbar = toolbar.child(n);
    }
    toolbar
}

/// The rows of the parent column: `(name, a folder, the shown one)`.
pub(super) fn beside_rows(br: &Browser) -> Vec<(String, bool, bool)> {
    match br.path.last() {
        None => br
            .roots
            .iter()
            .map(|r| (clean(&r.name), true, r.id == br.root))
            .collect(),
        Some(cur) => br
            .beside
            .iter()
            .map(|n| {
                let dir = n.kind == hexe_core::rtree::EntryKind::Dir;
                (clean(&n.name), dir, dir && n.name == *cur)
            })
            .collect(),
    }
}

fn beside(br: &Browser, b: &mut Built) -> NodeSpec {
    let list_id = id(BESIDE);
    let rows = beside_rows(br);
    let mut list = NodeSpec::new(slot(BESIDE), Role::List, TreeText::hexe("Beside")).count(Count {
        total: rows.len() as u64,
        first_shown: 0,
    });
    for (i, (name, dir, current)) in rows.into_iter().enumerate().take(BESIDE_MAX) {
        let key = NodeKey::Slot(format!("beside-{i}").into());
        let nid = at(list_id, &key);
        let row = u64::try_from(i).unwrap_or(u64::MAX);
        b.rows.insert((SHARE_PARENT, row), nid);
        let mut n = NodeSpec::new(key, Role::ListItem, TreeText::target(name));
        if dir {
            n = n.action(act(
                &mut b.resolve,
                nid,
                share(ShareCmd::Parent(row)),
                ActionKind::Primary,
            ));
        }
        if current {
            n = n.state(NodeState::SELECTED);
        }
        list = list.child(n);
    }
    list
}

fn listing(t: &Target, br: &Browser, window: (usize, usize), b: &mut Built, on: bool) -> NodeSpec {
    let c = chain(t, SURF_TREE);
    let tid = table_id(t);
    let total = br.len();
    let first = window.0.min(total.saturating_sub(1));
    let mut table = NodeSpec::new(slot("listing"), Role::Table, TreeText::hexe("Listing"))
        .value(TreeText::target(clean(&super::shares::location(
            br.kind(),
            &br.address,
            br.share_name(),
            &br.path,
        ))))
        .count(Count {
            total: total as u64,
            first_shown: first as u64,
        });
    let mut header = NodeSpec::new(
        crate::ui::roles::table::header_key(),
        Role::Row,
        TreeText::hexe("Columns"),
    );
    for (key, label) in [
        ("flag", "Flag"),
        ("name", "Name"),
        ("size", "Size"),
        ("modified", "Modified"),
    ] {
        header = header.child(NodeSpec::new(
            slot(key),
            Role::ColumnHeader,
            TreeText::hexe(label),
        ));
    }
    table = table.child(header);
    let typing = br.find.is_some();
    let mut row_focused = false;
    for i in first..first.saturating_add(window.1).min(total) {
        let (Some((node, _)), Some(shown)) = (br.entry(i), br.shown(i)) else {
            break;
        };
        let key = owned(format!("entry-{}", node.id.0));
        let rid = at(tid, &key);
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        b.rows.insert((SHARE_LIST, row_no), rid);
        let mut row =
            NodeSpec::new(key, Role::Row, TreeText::target(shown.name.clone())).action(act(
                &mut b.resolve,
                rid,
                share(ShareCmd::Select(row_no)),
                ActionKind::Primary,
            ));
        if let Some(c) = shown.mark {
            row = row.value(TreeText::hexe(super::shares::change_word(c)));
        }
        let flag = match shown.flag {
            Flag::None => "",
            Flag::Interest => "interesting",
            Flag::Downloaded => "downloaded",
        };
        for (key, text) in [
            ("flag", TreeText::hexe(flag)),
            ("name", TreeText::target(shown.name)),
            ("size", TreeText::target(shown.size)),
            ("modified", TreeText::target(shown.modified)),
        ] {
            row = row.child(NodeSpec::new(slot(key), Role::Cell, TreeText::hexe("")).value(text));
        }
        if br.sel == i {
            let mut st = NodeState::SELECTED;
            if on && !typing {
                st |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
            row = row.state(st);
        }
        table = table.child(row);
    }
    let mut ts = NodeState::FOCUSABLE;
    if on && !row_focused && !typing {
        ts |= NodeState::FOCUSED;
    }
    if let Some(f) = &br.find {
        table = table.child(
            NodeSpec::new(slot("find"), Role::SearchBox, TreeText::hexe("Find"))
                .value(TreeText::hexe(f.text().to_owned()))
                .context(ctx(Context::TextInput))
                .state(focusable(on)),
        );
    }
    let (region, id) = nest(Ids::lens(), "shares", "Share browser", &c, table.state(ts));
    b.panes.insert(SURF_TREE, id);
    region
}

fn details(br: &Browser) -> NodeSpec {
    let (title, lines) = br.details();
    let mut list = NodeSpec::new(
        slot(DETAILS),
        Role::DescriptionList,
        TreeText::hexe("Details"),
    )
    .value(TreeText::target(title));
    for (i, d) in lines.into_iter().enumerate() {
        list = list
            .child(NodeSpec::new(
                owned(format!("term-{i}")),
                Role::Term,
                TreeText::hexe(d.label),
            ))
            .child(NodeSpec::new(
                owned(format!("def-{i}")),
                Role::Definition,
                TreeText::target(d.value),
            ));
    }
    list
}
