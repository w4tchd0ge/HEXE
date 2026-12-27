//! Operations as a page on the left bar (F9, `transmuter-recipe.md` §2.1):
//! `← Places` to go back, then the title with the count, the search, the
//! list (favourites first, then every group) and the highlighted
//! operation's help at the foot.
//!
//! The list itself is the one the picker shows
//! ([`super::render::draw_catalog_body`]) and the nodes are the catalog's
//! ([`super::tree::catalog`]), under the bar's entry instead of the view's
//! place, so an operation has the same row, keys and actions wherever
//! Operations stands. While a step is dragged the page is where it goes
//! back to: over the recipe its search row says so, and once the step has
//! left the recipe the list steps aside and the whole page is the target.

use hexe_core::tree::{ActionKind, BarEdge, NodeId, NodeSpec, Role, SlotPos, TreeText};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::cmd::RecipeCmd;
use super::render::{draw_catalog_body, Catalog, Skin};
use super::{rc, RecipeView, CATALOG, SLOT_PAGE};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::bars::{def, entry_key, EntryDef, SidePage};
use crate::tools::transmuter::tree::{act, ctx, slot, Resolve};
use crate::tools::{RenderCx, ToolId};
use crate::ui::roles::reorder::Carried;
use crate::ui::roles::Part;

/// The bar's `← Places` entry.
const BACK: &str = "transmuter-back";
/// The bar's Operations entry.
const OPERATIONS: &str = "transmuter-operations";
/// Cells the page asks of the left bar.
const WIDTH: u16 = 30;

/// The page's entries.
const ENTRIES: [EntryDef; 2] = [
    def(BACK, BarEdge::Left, SlotPos::Start, 10),
    def(OPERATIONS, BarEdge::Left, SlotPos::Mid, 10),
];

/// The page, while the view offers it.
pub(crate) fn side_page(v: &RecipeView) -> Option<SidePage> {
    v.page_offered().then(|| SidePage {
        entries: ENTRIES.to_vec(),
        width: Some(WIDTH),
    })
}

/// The page's list has the keys.
fn has_keys(v: &RecipeView) -> bool {
    v.panes().focus() == CATALOG && !v.modal_open()
}

/// The node of the page's entry `id` at `at`.
pub(crate) fn side_entry(
    v: &RecipeView,
    id: &str,
    at: NodeId,
    resolve: &mut Resolve,
) -> Option<NodeSpec> {
    match id {
        BACK => {
            let a = act(
                resolve,
                at,
                "Show places",
                rc(RecipeCmd::Places),
                ActionKind::Primary,
            );
            Some(NodeSpec::new(entry_key(id), Role::Button, TreeText::hexe("Places")).action(a))
        }
        OPERATIONS => {
            let catalog =
                super::tree::catalog(v, false, has_keys(v), at.child(&slot("catalog")), resolve);
            Some(
                NodeSpec::new(
                    entry_key(id),
                    Role::Region,
                    TreeText::hexe("Operations page"),
                )
                .context(ctx(Context::TransmuterRecipe))
                .child(catalog),
            )
        }
        _ => None,
    }
}

/// How the page's entry `id` draws.
pub(crate) fn side_item<'a>(
    v: &'a RecipeView,
    id: &str,
    node: &'a crate::tree::Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<crate::ui::roles::bar::BarItem<'a>> {
    use crate::ui::roles::bar::{BarItem, Form, Size};
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            buf.set_stringn(
                rect.x.saturating_add(1),
                rect.y,
                "← Places",
                usize::from(rect.width.saturating_sub(1)),
                cx.theme.muted(),
            );
            let press = HitTarget::Button(Box::new(rc(RecipeCmd::Places)));
            hits.place_node(rect, node.id, Part::Body, Some(press));
        }),
        OPERATIONS => Form::draw(Size::Fill { min: 6 }, 0, move |rect, buf, hits| {
            draw(v, node.id, view, rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

fn draw(
    v: &RecipeView,
    entry: NodeId,
    view: &crate::dispatch::View,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if rect.height < 4 || rect.width < 12 {
        return;
    }
    let theme = cx.theme;
    let tool = ToolId::Transmuter.tab();
    let focused = cx.show_focus && has_keys(v);
    let title_row = Rect { height: 1, ..rect };
    let (mark, colour) = if focused {
        ("▸ ", theme.accent)
    } else {
        ("  ", theme.text)
    };
    let title = format!("{mark}{}", super::render::catalog_title(v, "Operations"));
    buf.set_stringn(
        rect.x,
        rect.y,
        &title,
        usize::from(rect.width),
        Style::default().fg(colour).add_modifier(Modifier::BOLD),
    );
    // The page is the pane's rows: the wheel scrolls them wherever the
    // pointer is, a press on the title or the search gives them the keys.
    let whole = HitTarget::Pane {
        tool,
        pane: CATALOG,
    };
    hits.place_node(rect, entry, Part::Body, Some(whole));
    let to_search = || HitTarget::Button(Box::new(rc(RecipeCmd::AddOp)));
    hits.push(title_row, to_search());
    let body = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    let base = entry.child(&slot("catalog"));
    let caret = draw_catalog_body(
        v,
        &Catalog {
            tool,
            base,
            has: &|id| view.tree().get(id).is_some(),
            skin: Skin::Page,
            focused,
        },
        body,
        buf,
        hits,
        cx,
    );
    hits.place_node(
        Rect { height: 1, ..body },
        base.child(&slot("search")),
        Part::Body,
        Some(to_search()),
    );
    if let Some(at) = caret {
        hits.note(
            crate::shell::rail::RAIL_NOTE,
            crate::shell::rail::CARET_SLOT,
            LayoutNote::Area(Rect::new(at.x, at.y, 1, 1)),
        );
    }
    way_out(v, body, buf, cx);
    super::render::draw_held(v, buf, theme);
}

/// Where a dragged step can be let go to leave the recipe.
fn way_out(v: &RecipeView, body: Rect, buf: &mut Buffer, cx: &RenderCx) {
    let theme = cx.theme;
    let Some(held) = v
        .in_hand()
        .filter(|h| matches!(h.what, Carried::Item(_)) && body.height > 2)
    else {
        return;
    };
    let mut line = |y: u16, text: &str, style: Style| {
        let r = Rect::new(body.x, y, body.width, 1);
        let blank = " ".repeat(usize::from(r.width));
        buf.set_style(r, theme.base());
        buf.set_stringn(r.x, r.y, &blank, usize::from(r.width), theme.base());
        buf.set_stringn(r.x, r.y, text, usize::from(r.width), style);
    };
    if held.gap.is_some() {
        line(body.y, " ✕ drop here to take it out", theme.muted());
        return;
    }
    let style = Style::default()
        .fg(theme.danger)
        .add_modifier(Modifier::BOLD);
    let mid = body.y + body.height / 3;
    for y in body.y..body.bottom() {
        let text = match y.checked_sub(mid) {
            Some(0) => "✕ Drop the step here",
            Some(1) => "to take it out",
            _ => "",
        };
        line(
            y,
            &format!("{text:^w$}", w = usize::from(body.width)),
            style,
        );
    }
}

/// Records that the left bar shows the page (the body draws first or
/// last; [`RecipeView::on_layout`] reads it).
pub(super) fn note_page(hits: &mut HitMap, area: Rect) {
    hits.note(ToolId::Transmuter.tab(), SLOT_PAGE, LayoutNote::Area(area));
}
