//! Dashboard: task progress and the event log.
//!
//! **Tree (ST5, `docs/arch/semantic-tree.md` §16 WP-T5, schema in
//! `docs/ux/shell.md` "Dashboard tree schema").** Under the window root
//! sits `Place(dashboard)`, and under it one `Region` per pane (keyed
//! `tasks`, `log`) whose value is the pane's headline; the pane's context
//! (`list`) is on its region, so the focus path's chain is the pane chain
//! exactly. The frame draws each pane's title from its region and places
//! the pane as its node (press: the pane's focus, as before). Nothing here
//! is offered to agents.

use std::borrow::Cow;

use hexe_core::tree::{ContextName, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText};
use ratatui::layout::Rect;
use ratatui::Frame;

use super::{Hint, PaneSet, PaneSpec, RenderCx, Split, ToolId, ToolView};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Tasks",
        context: Context::List,
        empty: &["No tasks yet", "Scans, attacks and tool runs report here"],
        hints: &[Hint::new(Action::Help, "help")],
    },
    PaneSpec {
        title: "Event log",
        context: Context::List,
        empty: &[
            "Welcome to hexe",
            "{proxy.status}",
            "CA certificate: {proxy.cert_url}",
            "CA file: {ca.cert_path}",
            "{app.palette} lists every action · {app.help} shows keys",
            "Hold Shift to use your terminal's own selection",
        ],
        hints: &[Hint::new(Action::Help, "help")],
    },
];

/// The Dashboard tool.
#[derive(Debug)]
pub struct Dashboard {
    panes: PaneSet,
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[45, 55])),
        }
    }
}

/// What the app knows about the Dashboard tab: its title, keymap context,
/// `[layout.dashboard]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Tabs,
            0,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        // QA-2767: the navigation menu's row, first of the app's own pages
        // (ties keep tab order, so it leads Settings and Extensions).
        PaletteEntry::new(
            GoList::Pages,
            4,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        // QA-2767: named like the other places of the App group.
        PaletteEntry::new(
            GoList::AppLens,
            0,
            "dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        PaletteEntry::new(
            GoList::Place,
            4,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Dashboard"),
        keymap_context: None,
        layout_key: Cow::Borrowed("dashboard"),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

/// The pane keys, in pane order.
const KEYS: [&str; 2] = ["tasks", "log"];

/// Node ids the frame places.
pub(crate) struct Ids;

impl Ids {
    /// `Place(dashboard)`.
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&NodeKey::slot("dashboard"))
    }

    /// Pane `pane`'s region.
    pub fn pane(pane: usize) -> NodeId {
        Self::place().child(&NodeKey::slot(KEYS.get(pane).copied().unwrap_or("log")))
    }
}

/// The Dashboard's place subtree: one region per pane, `FOCUSED` on the
/// focused one when `show_focus`.
fn place(d: &Dashboard, show_focus: bool) -> NodeSpec {
    let mut place = NodeSpec::new(
        NodeKey::slot("dashboard"),
        Role::Place(Cow::Borrowed("dashboard")),
        TreeText::hexe("Dashboard"),
    );
    let focus = d.panes.focus();
    for (i, (spec, key)) in d.panes.specs().iter().zip(KEYS).enumerate() {
        let mut state = NodeState::FOCUSABLE;
        if show_focus && i == focus {
            state |= NodeState::FOCUSED;
        }
        let mut region =
            NodeSpec::new(NodeKey::slot(key), Role::Region, TreeText::hexe(spec.title))
                .context(ContextName::new(spec.context.name()))
                .state(state);
        if let Some(head) = spec.empty.first() {
            region = region.value(TreeText::hexe(*head));
        }
        place = place.child(region);
    }
    place
}

/// The Dashboard's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state.tools.get(ToolId::Dashboard.index())?.tree();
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

impl ToolView for Dashboard {
    fn id(&self) -> ToolId {
        ToolId::Dashboard
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the Dashboard is drawn from its tree.
        crate::dispatch::LensTree {
            spec: place(self, true),
            resolve: Vec::new(),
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
        let root = NodeSpec::new(
            crate::dispatch::root_key(),
            Role::Window,
            TreeText::hexe("HEXE"),
        )
        .child(place(self, cx.show_focus));
        let nodes = Nodes::new(root, Vec::new());
        let panes = self.panes();
        let rects = panes.rects_in(area, cx.theme.shell.geometry());
        for (i, rect) in rects.iter().copied().enumerate() {
            let id = Ids::pane(i);
            let title = nodes.get(id).map_or("", |n| n.label.text.as_str());
            let chain = self.pane_chain(i);
            super::render_placeholder_titled(panes, i, title, &chain, rect, frame, cx);
            nodes.place_as(
                hits,
                rect,
                id,
                HitTarget::Pane {
                    tool: index,
                    pane: i,
                },
            );
        }
        crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
        super::note_pane_gutters(hits, index, panes, area);
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }
}

#[cfg(test)]
mod tree_tests {
    //! ST5: the Dashboard's tree (chain = pane chain, no agent exposure,
    //! every click region a node).
    use hexe_core::tree::AgentExposure;

    use crate::hit::HitTarget;
    use crate::tools::ToolId;

    fn app() -> crate::testkit::App {
        let mut app = crate::testkit::App::sized(120, 40);
        app.lens();
        app.act(crate::action::Action::SelectTab(ToolId::Dashboard.tab()));
        app.settle();
        app
    }

    #[test]
    fn tree_dashboard() {
        let mut app = app();
        let Some(tool) = app.state.tools.get(ToolId::Dashboard.index()) else {
            panic!("no dashboard")
        };
        let lens = tool.tree();
        let view = crate::dispatch::View::ported(lens);
        assert_eq!(
            view.chain(),
            tool.focus_chain(),
            "chain from the focus path"
        );
        for n in view.tree().nodes() {
            for a in &n.actions {
                assert_eq!(a.agent, AgentExposure::Never);
            }
        }
        let Some(text) = super::snapshot_of(&app.state) else {
            panic!("no tree")
        };
        insta::assert_snapshot!("tree__dashboard__stub", text);
        // Every pane region drawn is its node.
        let tab = ToolId::Dashboard.tab();
        let hits = app.hits();
        for (r, t) in hits.regions() {
            if let HitTarget::Pane { tool, .. } = t {
                assert!(*tool != tab, "pane at {r:?} is not a node");
            }
        }
        assert_eq!(
            hits.layout()
                .iter()
                .filter(|(_, id, _)| *id == super::Ids::pane(0) || *id == super::Ids::pane(1))
                .count(),
            2
        );
        // Focus follows the pane (Tab moves it to the log).
        app.keys("tab");
        app.settle();
        let Some(tool) = app.state.tools.get(ToolId::Dashboard.index()) else {
            panic!("no dashboard")
        };
        let lens = tool.tree();
        let view = crate::dispatch::View::ported(lens);
        assert_eq!(view.chain(), tool.focus_chain());
    }
}
