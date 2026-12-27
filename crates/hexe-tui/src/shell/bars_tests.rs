//! Bar slots in the running app (F13, `semantic-tree.md` §8.2): ids that
//! survive a `[ui.bars]` move, the rail's proxy block gone with Held still
//! reachable (F3), and a view's own rail page (F9): its width, the widths
//! it shows at, and its focused entry on the focus path and keymap chain.

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, BarEdge, ContextName, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, SlotPos, TreeText,
};
use ratatui::layout::Rect;
use ratatui::text::Span;
use ratatui::Frame;

use super::bars::{self, BarLayout, BarsConfig, EntryDef, SidePage};
use crate::action::{Action, InterceptCmd};
use crate::hit::HitMap;
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::{PaneSet, PaneSpec, RenderCx, Split, ToolId, ToolView};
use crate::tree::Node;
use crate::ui::roles::bar::{BarItem, Form, Size};

/// `[ui.bars]` from TOML text (the `bars` table of `[ui]`).
fn layout(text: &str) -> BarLayout {
    #[derive(serde::Deserialize)]
    struct Ui {
        bars: BarsConfig,
    }
    let ui: Ui = toml::from_str(text).unwrap_or_else(|e| panic!("{e}"));
    let mut warn = Vec::new();
    let l = BarLayout::from_config(&ui.bars, &mut warn);
    assert!(warn.is_empty(), "{warn:?}");
    l
}

/// The parent's key of node `id` in the app's window tree.
fn slot_of(app: &App, id: NodeId) -> Option<String> {
    let view = app.state.window_view()?;
    let tree = view.tree();
    let node = tree.get(id)?;
    let parent = tree.parent(node)?;
    matches!(parent.role, Role::BarSlot(_)).then(|| parent.key.to_string())
}

#[test]
fn moving_an_entry_keeps_its_id() {
    let mut app = App::sized(160, 40);
    app.lens();
    // The places page has the entry at the top; a view's page only keeps
    // what stands at the bottom.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let findings = bars::entry_id(BarEdge::Top, "findings");
    let apprentice = bars::entry_id(BarEdge::Left, "apprentice");
    assert_eq!(slot_of(&app, findings).as_deref(), Some("right"), "F12");
    assert_eq!(slot_of(&app, apprentice).as_deref(), Some("bottom"), "F11");
    app.state.bars = layout(
        "[bars.top]\nfindings = \"left\"\n[bars.left]\napprentice = { slot = \"top\", order = 1 }\n",
    );
    app.state.dirty = true;
    app.settle();
    assert_eq!(slot_of(&app, findings).as_deref(), Some("left"), "same id");
    assert_eq!(slot_of(&app, apprentice).as_deref(), Some("top"), "same id");
    let view = app.state.window_view().expect("view");
    let node = view.tree().get(findings).expect("findings");
    assert_eq!(
        view.tree().path(node),
        [
            NodeKey::slot("root"),
            NodeKey::slot("stats"),
            NodeKey::slot("findings")
        ],
        "the id path leaves the slot out"
    );
    assert!(view.tree().by_path(&view.tree().path(node)).is_some());
    // The drawn bar moved it too: findings now reads from the left.
    let bar = app.screen().lines().nth(1).unwrap_or_default().to_owned();
    assert!(
        bar.starts_with(" intercept off │ held 0 │ findings 0"),
        "{bar:?}"
    );
}

#[test]
fn a_hidden_entry_stays_in_the_tree_and_its_action_resolves() {
    let mut app = App::sized(160, 40);
    app.lens();
    app.state.bars = layout("[bars.top]\nheld = { hide = true }\n");
    app.state.dirty = true;
    app.settle();
    let row0 = app.screen().lines().next().unwrap_or_default().to_owned();
    assert!(!row0.contains("held"), "{row0:?}");
    let view = app.state.window_view().expect("view");
    let held = bars::entry_id(BarEdge::Top, "held");
    let node = view.tree().get(held).expect("held stays");
    assert!(node.state.contains(NodeState::HIDDEN));
    assert_eq!(
        view.resolve(held, "proxy.show_intercept"),
        Some(&Action::Intercept(InterceptCmd::ShowIntercept))
    );
}

/// F3: the rail draws no proxy block, and what it offered (Go to Held)
/// is still a node action, on the top bar's Held entry.
#[test]
fn the_proxy_block_is_gone_and_held_stays_reachable() {
    let mut app = App::sized(160, 40);
    app.lens();
    let screen = app.screen();
    for line in screen.lines() {
        let rail: String = line.chars().take(17).collect();
        assert!(
            !rail.contains("Proxy") && !rail.contains("Intercept"),
            "{rail:?}\n{screen}"
        );
    }
    let view = app.state.window_view().expect("view");
    assert!(view
        .tree()
        .get(bars::entry_id(BarEdge::Left, "proxy"))
        .is_none());
    let offered = view.tree().preorder().any(|n| {
        view.resolve(n.id, "proxy.show_intercept")
            == Some(&Action::Intercept(InterceptCmd::ShowIntercept))
    });
    assert!(offered, "Go to Held is still a node action");
}

const PANES: &[PaneSpec] = &[PaneSpec {
    title: "Paged",
    context: crate::keymap::Context::List,
    empty: &["paged"],
    hints: &[],
}];

/// A view with its own rail page: a back button at the top and a list in
/// the middle that holds the focus (context `editor`).
#[derive(Debug)]
struct Paged {
    id: ToolId,
    panes: PaneSet,
    width: Option<u16>,
}

const BACK: EntryDef = bars::def("probe-back", BarEdge::Left, SlotPos::Start, 10);
const LIST: EntryDef = bars::def("probe-list", BarEdge::Left, SlotPos::Mid, 10);

impl ToolView for Paged {
    fn tree(&self) -> crate::dispatch::LensTree {
        crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
    }

    fn id(&self) -> ToolId {
        self.id
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn render(&self, _: TabId, _: Rect, _: &mut Frame, _: &mut HitMap, _: &RenderCx) {}

    fn side_page(&self) -> Option<SidePage> {
        Some(SidePage {
            entries: vec![BACK, LIST],
            width: self.width,
        })
    }

    fn side_entry(
        &self,
        id: &str,
        at: NodeId,
        resolve: &mut Vec<(NodeId, ActionName, Action)>,
    ) -> Option<NodeSpec> {
        match id {
            "probe-back" => Some(NodeSpec::new(
                NodeKey::slot("probe-back"),
                Role::Button,
                TreeText::hexe("Places"),
            )),
            "probe-list" => {
                // The focused list: `app.help` on it runs the palette, so a
                // key resolved on it is told apart from the keymap's.
                resolve.push((at, ActionName::new("app.help"), Action::CommandPalette));
                Some(
                    NodeSpec::new(
                        NodeKey::slot("probe-list"),
                        Role::List,
                        TreeText::hexe("Tabs"),
                    )
                    .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
                    .context(ContextName::new("editor"))
                    .action(NodeAction {
                        name: ActionName::new("app.help"),
                        label: TreeText::hexe("Help"),
                        kind: ActionKind::Secondary,
                        agent: AgentExposure::Never,
                    }),
                )
            }
            _ => None,
        }
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a Node,
        _view: &'a crate::dispatch::View,
        _cx: &'a RenderCx<'a>,
    ) -> Option<BarItem<'a>> {
        let size = if id == "probe-list" {
            Size::Fill { min: 2 }
        } else {
            Size::Rows(1)
        };
        Some(BarItem {
            id: node.id,
            forms: vec![Form::draw(size, 0, move |r, buf, _| {
                buf.set_span(r.x, r.y, &Span::raw(node.label.text.clone()), r.width);
            })],
        })
    }
}

fn paged(w: u16, width: Option<u16>) -> App {
    let mut app = App::sized(w, 40);
    app.lens();
    let id = app.active();
    app.install(Box::new(Paged {
        id,
        panes: PaneSet::new(PANES, Split::Rows(&[100])),
        width,
    }));
    app.state.dirty = true;
    app.settle();
    app
}

#[test]
fn a_page_shows_the_rail_from_100_columns_at_its_clamped_width() {
    for (w, shown) in [(99, false), (100, true), (149, true), (150, true)] {
        let app = paged(w, Some(36));
        assert_eq!(app.state.rail_shown(), shown, "{w}");
        if shown {
            let want = 36u16.min(w / 3);
            assert_eq!(app.state.rail_cols(w), want + 1, "{w}");
            let rail = app
                .hits()
                .notes_for(super::rail::RAIL_NOTE)
                .find_map(|(_, n)| match n {
                    crate::hit::LayoutNote::Area(r) => Some(r),
                    _ => None,
                })
                .expect("rail drawn");
            assert_eq!(rail.width, want, "{w}");
            let screen = app.screen();
            let rows: Vec<&str> = screen.lines().collect();
            let first = rows[usize::from(app.state.context_row())];
            assert!(first.starts_with("Places"), "{w}: {first:?}");
            assert!(screen.contains("Tabs"), "{w}\n{screen}");
            assert!(
                !screen.lines().any(|l| l.starts_with("▸ Traffic")),
                "the places entries make way"
            );
        }
    }
    // No width asked: the rail's own 17 cells.
    let app = paged(160, None);
    assert_eq!(app.state.rail_cols(160), 18);
}

#[test]
fn a_focused_page_entry_is_on_the_focus_path_and_its_keys_resolve() {
    let mut app = paged(160, Some(36));
    let view = app.state.ui_view().expect("view");
    let list = bars::entry_id(BarEdge::Left, "probe-list");
    let path = view.focus_path();
    assert_eq!(
        path,
        [
            NodeKey::slot("root"),
            NodeKey::slot("rail"),
            NodeKey::slot("probe-list")
        ]
    );
    assert_eq!(view.focus().last().map(|n| n.id), Some(list));
    assert_eq!(
        view.chain().first(),
        Some(&crate::keymap::Context::Editor),
        "its context leads the chain"
    );
    assert_eq!(view.key(Action::Help), Action::CommandPalette);
    // Moved by `[ui.bars.left]`, it keeps its id and focus finds it again.
    let old = view.tree().clone();
    app.state.bars = layout("[bars.left]\nprobe-list = \"top\"\n");
    let moved = app.state.ui_view().expect("view");
    assert_eq!(moved.focus_path(), path);
    assert_eq!(
        crate::dispatch::restore(&old, moved.tree(), &path),
        path,
        "restore by id"
    );
    // Under 100 columns the rail hides, and with it the page's focus.
    let narrow = paged(99, Some(36));
    let view = narrow.state.ui_view().expect("view");
    assert_ne!(view.focus().last().map(|n| n.id), Some(list));
}
