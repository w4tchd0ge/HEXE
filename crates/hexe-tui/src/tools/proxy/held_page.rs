//! Held's **kinds page** on the left bar (`docs/ux/intercept.md` §2; bar
//! slots, `docs/arch/semantic-tree.md` §8.2):
//!
//! ```text
//!  ← Places             Held     back to the places
//!
//!  Stopped            oldest     what is held, by kind
//! ▸ GET  /api/poll 44  2m 06s
//!  •POST /api/cart        9s
//!
//!  Passes by itself   so far     what does not stop: a checklist
//!  [x] GET /api/ping      31     a rule the user made: untick takes it back
//!  [x] static files      212
//!  [x] responses
//!  [x] sockets
//!  [ ] anything new
//!
//!  Forward all 45                everything held
//! ```
//!
//! Drawn from 100 columns while the left bar is shown and `← Places` was
//! not pressed; the kinds stand under the message otherwise, and
//! `proxy.passes` lists what passes in a menu.
//!
//! The checklist stands on the page's last rows, so kinds that come and go
//! above never move a switch under the pointer; a new rule comes in on top.
//!
//! Every control is a node of the left bar's tree ([`entry`]) and its
//! press is that node's action; the drawing ([`item`]) reads the nodes.

use hexe_core::tree::{
    ActionKind, BarEdge, ContextName, NodeId, NodeKey, NodeSpec, NodeState, Role, SlotPos, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::actions::InterceptCmd;
use super::columns;
use super::held::rule_text;
use super::intercept::{InterceptView, QUEUE, SLOT_PAGE};
use super::intercept_render::{act, draw_kinds, kinds_list, Resolve};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::bars::{def, SidePage};
use crate::tools::{RenderCx, ToolId};
use crate::tree::{Node, Tree};
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::{Actions, Part};

/// `← Places`.
const BACK: &str = "held-back";
/// The kinds and what passes (one entry: they read as one block).
const KINDS: &str = "held-kinds";
/// `Forward all`, at the bar's bottom, away from the other verbs.
const ALL: &str = "held-all";

/// Cells the page asks of the left bar (the shell clamps it to a third of
/// the terminal).
const WIDTH: u16 = 36;

/// The page's entries while Held is shown.
pub(super) fn side_page(v: &InterceptView) -> Option<SidePage> {
    v.page_offered().then(|| {
        SidePage {
            // `Forward all` has its row also with nothing to forward: the
            // checklist over it keeps its place.
            entries: vec![
                def(BACK, BarEdge::Left, SlotPos::Start, 10),
                def(KINDS, BarEdge::Left, SlotPos::Mid, 10),
                def(ALL, BarEdge::Left, SlotPos::End, 5),
            ],
            width: Some(WIDTH),
        }
    })
}

/// Something that passes without stopping, and the switch for it.
pub(super) struct PassRow {
    /// Its node key.
    pub key: NodeKey,
    /// What it is.
    pub label: String,
    /// The label names what a client wrote (a rule of the user's).
    pub rule: bool,
    /// It passes now.
    pub on: bool,
    /// How many passed so far.
    pub count: Option<u64>,
    /// Lets it pass, or stops it.
    pub cmd: InterceptCmd,
}

/// What can pass without stopping: the user's rules, the newest first, then
/// the fixed four.
pub(super) fn pass_rows(v: &InterceptView) -> Vec<PassRow> {
    let p = v.passing();
    let fixed = |key: &'static str, label: &str, on, count, cmd| PassRow {
        key: NodeKey::slot(key),
        label: label.to_owned(),
        rule: false,
        on,
        count,
        cmd,
    };
    let sockets = !v.ws_to_server() && !v.ws_to_client();
    let rules = p.rules.iter().rev().map(|r| PassRow {
        key: NodeKey::Slot(format!("pass-{}", r.id.0).into()),
        label: rule_text(&r.rule),
        rule: true,
        on: true,
        count: Some(r.passed),
        cmd: InterceptCmd::TakeBack(r.id),
    });
    let mut rows: Vec<PassRow> = rules.collect();
    rows.extend([
        fixed(
            "static",
            "static files",
            p.statics,
            Some(p.by_rules),
            InterceptCmd::StopStatic,
        ),
        fixed(
            "responses",
            "responses",
            !v.responses(),
            None,
            InterceptCmd::ToggleResponses,
        ),
        fixed("sockets", "sockets", sockets, None, InterceptCmd::ToggleWs),
        fixed(
            "new",
            "anything new",
            p.new_kinds,
            Some(p.passed_new),
            InterceptCmd::StopNew,
        ),
    ]);
    rows
}

/// The left bar's entry `id` as a node (keyed `id`, its id `at`), its
/// actions resolved into `resolve`.
pub(super) fn entry(
    v: &InterceptView,
    id: &str,
    at: NodeId,
    resolve: &mut Resolve,
) -> Option<NodeSpec> {
    let button = |key: &'static str, label: String, cmd: InterceptCmd, resolve: &mut Resolve| {
        NodeSpec::new(NodeKey::slot(key), Role::Button, TreeText::hexe(label)).action(act(
            resolve,
            at,
            Action::Intercept(cmd),
            ActionKind::Primary,
        ))
    };
    match id {
        BACK => Some(button(
            BACK,
            "Places".into(),
            InterceptCmd::HeldPlaces,
            resolve,
        )),
        ALL => {
            let n = v.waiting_count();
            let node = button(
                ALL,
                format!("Forward all {n}"),
                InterceptCmd::ForwardAll,
                resolve,
            );
            Some(if n == 0 {
                node.state(NodeState::DISABLED)
            } else {
                node
            })
        }
        KINDS => {
            let kinds = kinds_list(
                v,
                NodeKey::slot("kinds"),
                at.child(&NodeKey::slot("kinds")),
                (false, v.queue_rows()),
                v.panes().focus() == QUEUE && !v.queue().is_empty(),
                resolve,
            );
            let gid = at.child(&NodeKey::slot("passes"));
            let mut passes = NodeSpec::new(
                NodeKey::slot("passes"),
                Role::Group,
                TreeText::hexe("Passes by itself"),
            );
            for row in pass_rows(v) {
                let nid = gid.child(&row.key);
                let label = if row.rule {
                    TreeText::target(row.label)
                } else {
                    TreeText::hexe(row.label)
                };
                let mut n = NodeSpec::new(row.key, Role::CheckBox, label)
                    .value(TreeText::hexe(if row.on { "on" } else { "off" }))
                    .action(act(
                        resolve,
                        nid,
                        Action::Intercept(row.cmd),
                        ActionKind::Primary,
                    ));
                if let Some(c) = row.count {
                    n = n.description(TreeText::hexe(format!("{c} passed")));
                }
                passes = passes.child(n);
            }
            Some(
                NodeSpec::new(
                    NodeKey::slot(KINDS),
                    Role::Region,
                    TreeText::hexe("Held kinds"),
                )
                .context(ContextName::new(Context::Proxy.name()))
                .child(kinds)
                .child(passes),
            )
        }
        _ => None,
    }
}

/// `left` and `right` at the two ends of `width` cells; the left one is cut.
fn two_ends(left: Vec<Span<'static>>, right: Span<'static>, width: u16) -> Line<'static> {
    let rw = columns::cells(&right.content);
    let mut room = usize::from(width).saturating_sub(rw + 1);
    let mut spans = Vec::with_capacity(left.len() + 2);
    for sp in left {
        let text = columns::fit(&sp.content, u16::try_from(room).unwrap_or(u16::MAX));
        room = room.saturating_sub(columns::cells(&text));
        spans.push(Span::styled(text, sp.style));
    }
    spans.push(Span::raw(" ".repeat(room + 1)));
    spans.push(right);
    Line::from(spans)
}

/// How the left bar's entry `id` draws, from its `node` of the bar's tree.
pub(super) fn item<'a>(
    v: &'a InterceptView,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let theme = cx.theme;
            two_ends(
                vec![
                    Span::styled(" ← ", theme.accented()),
                    Span::styled("Places", Style::default().fg(theme.text)),
                ],
                Span::styled(
                    "Held ",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                rect.width,
            )
            .render(rect, buf);
            // The press is on `← Places`, not on the page's title.
            let back = Rect {
                width: rect.width.min(10),
                ..rect
            };
            let gesture = crate::dispatch::gesture(node, view.actions(), false);
            hits.place_node(back, node.id, Part::Body, gesture);
        }),
        ALL => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let text = format!("[ {} ]", node.label.text);
            let w = crate::ui::width(&text).min(rect.width.saturating_sub(1));
            let r = Rect {
                x: rect.x + 1,
                width: w,
                ..rect
            };
            let off = node.state.contains(NodeState::DISABLED);
            let style = if off || v.settling() {
                Style::default().fg(cx.theme.text_disabled)
            } else {
                cx.theme.button(false, false)
            };
            Line::styled(text, style).render(r, buf);
            // What is held now, not what comes until the release.
            let last = v.queue().last().filter(|_| !off);
            let gesture = last.map(|s| {
                let cmd = InterceptCmd::ForwardAllUpto(s.id);
                HitTarget::ReleaseButton(Box::new(Action::Intercept(cmd)))
            });
            hits.place_node(r, node.id, Part::Body, gesture);
        }),
        KINDS => Form::draw(Size::Fill { min: 4 }, 0, move |rect, buf, hits| {
            draw_page(v, node, view.tree(), view.actions(), rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// The kinds, then what passes on the last rows, as many as it needs (at
/// most half).
#[allow(clippy::too_many_arguments)] // tree, table, buffer, hit map
fn draw_page(
    v: &InterceptView,
    entry: &Node,
    tree: &Tree,
    actions: Actions<'_>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let tool = ToolId::Proxy.tab();
    hits.note(tool, SLOT_PAGE, LayoutNote::Area(area));
    if area.height < 3 {
        return;
    }
    let theme = cx.theme;
    let head = |left: &'static str, right: &'static str| {
        let bold = theme.muted().add_modifier(Modifier::BOLD);
        two_ends(
            vec![Span::styled(left, bold)],
            Span::styled(right, theme.muted()),
            area.width,
        )
    };
    let row_at = |y: u16| Rect {
        y,
        height: 1,
        ..area
    };
    let passes = tree
        .get(entry.id.child(&NodeKey::slot("passes")))
        .map(|g| tree.children(g))
        .unwrap_or_default();
    // A blank row and the header, the rows; the last ones give way.
    let want = u16::try_from(passes.len()).unwrap_or(u16::MAX);
    let passes_h = want.saturating_add(2).min(area.height / 2);
    let kinds = Rect {
        y: area.y + 1,
        height: area.height - passes_h - 1,
        ..area
    };
    let held = !v.queue().is_empty();
    head(" Stopped", if held { "oldest " } else { "" }).render(row_at(area.y), buf);
    if held {
        let id = entry.id.child(&NodeKey::slot("kinds"));
        let keys = cx.show_focus && v.panes().focus() == QUEUE;
        draw_kinds(v, id, false, keys, tool, kinds, buf, hits, theme);
    } else {
        let text = match (cx.values.proxy_down.is_some(), v.enabled()) {
            (true, _) => "  the proxy is not running",
            (false, true) => "  nothing waits",
            (false, false) => "  intercept is off",
        };
        Line::styled(text, theme.muted()).render(row_at(kinds.y), buf);
    }
    // A blank row stands between the two.
    let mut y = area.bottom() - passes_h + 1;
    if passes_h < 3 {
        return;
    }
    head(" Passes by itself", "so far ").render(row_at(y), buf);
    y += 1;
    let rows = usize::from(passes_h - 2);
    let mut skip = passes.len().saturating_sub(rows);
    if skip > 0 {
        // The rules that do not fit are in the menu of `proxy.passes`.
        skip += 1;
        let r = row_at(y);
        Line::styled(format!(" … {skip} more"), theme.muted()).render(r, buf);
        let menu = Action::Intercept(InterceptCmd::Passes);
        hits.push(r, HitTarget::Button(Box::new(menu)));
        y += 1;
    }
    for n in passes.iter().skip(skip) {
        let r = row_at(y);
        let on = n.value.as_ref().is_some_and(|v| v.text == "on");
        let count = n
            .description
            .as_ref()
            .and_then(|d| d.text.split(' ').next())
            .filter(|c| *c != "0")
            .unwrap_or("");
        let st = if on {
            Style::default().fg(theme.text)
        } else {
            theme.muted()
        };
        two_ends(
            vec![
                Span::styled(if on { " [x] " } else { " [ ] " }, st),
                Span::styled(n.label.text.clone(), st),
            ],
            Span::styled(format!("{count} "), theme.muted()),
            r.width,
        )
        .render(r, buf);
        let gesture = crate::dispatch::gesture(n, actions, false);
        hits.place_node(r, n.id, Part::Body, gesture);
        y += 1;
    }
}
