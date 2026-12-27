//! The Jobs view's **hosts page** on the left bar and the *Running now*
//! line (`docs/ux/jobs.md` §12.1, §12.2):
//!
//! ```text
//!  ← Places        Jobs by host     back to the places
//!
//!   Run a tool…
//!
//! ▸ shop.localhost       ●2  7      the hosts: what runs, how many
//!   files.localhost      ✗1  3
//!   No host                  1
//!
//!   Passive checks  12 issues ›     the Scans view
//! ```
//!
//! The page is not drawn under 100 columns, while the left bar is hidden
//! and after `← Places`; the sections' rule then has `‹ ›` to step through
//! the hosts. Every control is a node of the left bar's tree ([`entry`])
//! and its press is that node's action; the drawing ([`item`]) reads the
//! nodes. Host names are untrusted.

use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, SlotPos,
    TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget as _};
use ratatui::Frame;

use super::actions::JobsCmd;
use super::hosts::{HostKey, HostRow, Item};
use super::tree::Ids;
use super::{Jobs, SLOT_PAGE};
use crate::action::Action;
use crate::dispatch::View;
use crate::hit::{HitMap, LayoutNote};
use crate::keymap::Context;
use crate::shell::bars::{def, EntryDef};
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::columns;
use crate::tools::scanner::ScannerCmd;
use crate::tools::{RenderCx, ToolId};
use crate::tree::Node;
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::Part;
use crate::ui::width;

/// `← Places`.
const BACK: &str = "jobs-back";
/// `Run a tool…`.
const RUN: &str = "jobs-run";
/// The host list.
const HOSTS: &str = "jobs-hosts";
/// The passive issues' line.
const PASSIVE: &str = "jobs-passive";

/// The page's entries.
pub(super) const ENTRIES: [EntryDef; 4] = [
    def(BACK, BarEdge::Left, SlotPos::Start, 10),
    def(RUN, BarEdge::Left, SlotPos::Start, 20),
    def(HOSTS, BarEdge::Left, SlotPos::Mid, 10),
    def(PASSIVE, BarEdge::Left, SlotPos::End, 5),
];

/// Cells the page asks of the left bar.
pub(super) const WIDTH: u16 = 28;
/// Most host rows a tree lists beyond the page's own.
const TREE_ROWS: usize = 50;

/// Resolved actions, as a tree builder collects them.
type Resolve = Vec<(NodeId, ActionName, Action)>;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn act(
    resolve: &mut Resolve,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> hexe_core::tree::NodeAction {
    let name = action.id();
    let a = hexe_core::tree::NodeAction::new(name, action.title(), kind)
        .agent(hexe_core::tree::AgentExposure::Never);
    resolve.push((id, ActionName::new(name), action));
    a
}

/// A host row's name as text of its origin.
fn host_label(h: &HostRow) -> TreeText {
    let name = columns::clean(h.key.name());
    match h.key {
        HostKey::Named(_) => TreeText::target(name),
        _ => TreeText::hexe(name),
    }
}

/// `7 jobs · 2 running · 1 failed · 1 stopped`.
pub(super) fn host_words(h: &HostRow) -> String {
    let mut s = if h.total == 1 {
        "1 job".to_owned()
    } else {
        format!("{} jobs", h.total)
    };
    if h.running > 0 {
        s.push_str(&format!(" · {} running", h.running));
    }
    if h.failed > 0 {
        s.push_str(&format!(" · {} failed", h.failed));
    }
    if h.stopped > 0 {
        s.push_str(&format!(" · {} stopped", h.stopped));
    }
    s
}

fn list_key() -> NodeKey {
    slot("hosts")
}

/// The page's entry `id` as a node, its actions resolved into `resolve`.
pub(super) fn entry(j: &Jobs, id: &str, at: NodeId, resolve: &mut Resolve) -> Option<NodeSpec> {
    let button = |key, label, action, resolve: &mut Resolve| {
        NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(act(
            resolve,
            at,
            action,
            ActionKind::Primary,
        ))
    };
    match id {
        BACK => Some(button(
            BACK,
            "Places",
            Action::Jobs(JobsCmd::Places),
            resolve,
        )),
        RUN => Some(button(
            RUN,
            "Run a tool",
            Action::Jobs(JobsCmd::New),
            resolve,
        )),
        PASSIVE => (j.by.passive > 0).then(|| {
            button(
                PASSIVE,
                "Passive checks",
                Action::Scanner(ScannerCmd::Show),
                resolve,
            )
            .value(TreeText::hexe(passive_words(j.by.passive)))
        }),
        HOSTS => {
            let lid = at.child(&list_key());
            let rows = usize::from(j.by.page_rows.max(1));
            let chosen = j.host_at();
            let keys = j.keys_on_page() && j.form.is_none() && j.editing.is_none();
            let mut list = NodeSpec::new(list_key(), Role::List, TreeText::hexe("Hosts"))
                .context(hexe_core::tree::ContextName::new(Context::List.name()))
                .count(Count {
                    total: j.by.hosts.len() as u64,
                    first_shown: j.by.page_top as u64,
                });
            for down in [true, false] {
                list = list.action(act(
                    resolve,
                    lid,
                    Action::Jobs(JobsCmd::HostsScroll(down)),
                    ActionKind::Navigation,
                ));
            }
            let window = j.by.page_top..j.by.page_top.saturating_add(rows.max(TREE_ROWS));
            for (i, h) in j.by.hosts.iter().enumerate() {
                if !window.contains(&i) && chosen != Some(i) {
                    continue;
                }
                let key = host_key(&h.key);
                let nid = lid.child(&key);
                let mut n = NodeSpec::new(key, Role::ListItem, TreeText::hexe("Host"))
                    .value(host_label(h))
                    .description(TreeText::hexe(host_words(h)))
                    .action(act(
                        resolve,
                        nid,
                        Action::Jobs(JobsCmd::Host(u32::try_from(i).unwrap_or(u32::MAX))),
                        ActionKind::Primary,
                    ));
                if chosen == Some(i) {
                    n = n.state(if keys {
                        NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED
                    } else {
                        NodeState::SELECTED
                    });
                }
                list = list.child(n);
            }
            let mut st = NodeState::FOCUSABLE;
            if keys && chosen.is_none() {
                st |= NodeState::FOCUSED;
            }
            Some(
                NodeSpec::new(slot(HOSTS), Role::Region, TreeText::hexe("Jobs by host"))
                    .child(list.state(st)),
            )
        }
        _ => None,
    }
}

/// A host row's key: a hash of its name (it is target text).
fn host_key(k: &HostKey) -> NodeKey {
    match k {
        HostKey::Named(h) => NodeKey::Slot(
            format!(
                "host-{:016x}",
                crate::tools::target::nodes::fnv(h.as_bytes())
            )
            .into(),
        ),
        HostKey::Several => slot("several"),
        HostKey::NoHost => slot("none"),
    }
}

fn passive_words(n: usize) -> String {
    if n == 1 {
        "1 issue".to_owned()
    } else {
        format!("{n} issues")
    }
}

/// `left` … `right` in `cols` cells, the left part cut first.
fn two_ends(left: Vec<Span<'static>>, right: Vec<Span<'static>>, cols: u16) -> Line<'static> {
    let w = |v: &[Span<'_>]| v.iter().map(|s| width(&s.content)).sum::<u16>();
    let room = cols.saturating_sub(w(&right) + 1);
    let mut used = 0;
    let mut out = Vec::new();
    for s in left {
        let text = columns::fit(&s.content, room.saturating_sub(used));
        used += width(&text);
        out.push(Span::styled(text, s.style));
    }
    out.push(Span::raw(
        " ".repeat(usize::from(cols.saturating_sub(used + w(&right)))),
    ));
    out.extend(right);
    Line::from(out)
}

/// Records `rect` as node `n` with its press.
fn place(hits: &mut HitMap, n: &Node, view: &View, rect: Rect) {
    let press = crate::dispatch::gesture(n, view.actions(), false);
    hits.place_node(rect, n.id, Part::Body, press);
}

/// How the page's entry `id` draws.
pub(super) fn item<'a>(
    j: &'a Jobs,
    id: &str,
    node: &'a Node,
    view: &'a View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let theme = cx.theme;
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            two_ends(
                vec![
                    Span::styled(" ← ", theme.accented()),
                    Span::styled("Places", theme.base()),
                ],
                vec![Span::styled(
                    "Jobs by host ",
                    theme.base().add_modifier(Modifier::BOLD),
                )],
                rect.width,
            )
            .render(rect, buf);
            let back = Rect {
                width: rect.width.min(10),
                ..rect
            };
            place(hits, node, view, back);
        }),
        RUN => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let label = " Run a tool… ";
            let r = Rect {
                x: rect.x + 1,
                width: width(label).min(rect.width.saturating_sub(1)),
                ..rect
            };
            Line::from(Span::styled(label, theme.button(false, false))).render(r, buf);
            place(hits, node, view, r);
        }),
        PASSIVE => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let value = node.value.as_ref().map_or("", |v| v.text.as_str());
            two_ends(
                vec![Span::styled("  Passive checks", theme.base())],
                vec![Span::styled(format!("{value} › "), theme.muted())],
                rect.width,
            )
            .render(rect, buf);
            place(hits, node, view, rect);
        }),
        HOSTS => Form::draw(Size::Fill { min: 3 }, 0, move |rect, buf, hits| {
            draw_hosts(j, node, view, rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

fn draw_hosts(
    j: &Jobs,
    entry: &Node,
    view: &View,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.note(ToolId::Tools.tab(), SLOT_PAGE, LayoutNote::Area(rect));
    let Some(list) = view.tree().get(entry.id.child(&list_key())) else {
        return;
    };
    hits.place_node(rect, list.id, Part::Body, None);
    let nav = view.actions().all_of_kind(list, ActionKind::Navigation);
    if let [down, up] = nav.as_slice() {
        hits.wheel_node(list.id, (*up).clone(), (*down).clone());
    }
    let keys = cx.show_focus && j.keys_on_page() && j.form.is_none();
    let fit = usize::from(rect.height);
    let top = j.by.page_top.min(j.by.hosts.len().saturating_sub(fit));
    for (k, h) in j.by.hosts.iter().skip(top).take(fit).enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        let r = Rect {
            y: rect.y + k,
            height: 1,
            ..rect
        };
        host_line(h, j.by.host.as_ref() == Some(&h.key), keys, r.width, theme).render(r, buf);
        if let Some(n) = view.tree().get(list.id.child(&host_key(&h.key))) {
            place(hits, n, view, r);
        }
    }
}

/// One host: `▸ shop.localhost  ●2  7`.
fn host_line(h: &HostRow, chosen: bool, keys: bool, cols: u16, theme: &Theme) -> Line<'static> {
    let band = chosen && keys;
    let base = if band { theme.selected() } else { theme.base() };
    let tint = |c| theme.tint(base, c, band);
    let marker = if keys {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    let name = match (chosen, &h.key) {
        (true, _) => base.add_modifier(Modifier::BOLD),
        (false, HostKey::Named(_)) => base,
        _ => tint(theme.text_muted),
    };
    let mut right = Vec::new();
    for (n, glyph, colour) in [
        (h.running, "●", theme.info),
        (h.failed, "✗", theme.danger),
        (h.stopped, "■", theme.warn),
    ] {
        if n > 0 {
            if !right.is_empty() {
                right.push(Span::styled(" ", base));
            }
            right.push(Span::styled(format!("{glyph}{n}"), tint(colour)));
        }
    }
    right.push(Span::styled(
        format!(" {:>3} ", h.total),
        if band { base } else { tint(theme.text_muted) },
    ));
    let mut line = two_ends(
        vec![
            Span::styled(if chosen { "▸ " } else { "  " }, marker),
            Span::styled(columns::clean(h.key.name()), name),
        ],
        right,
        cols,
    );
    line.style = base;
    line
}

// ---- running now ---------------------------------------------------------------

impl Jobs {
    /// `nmap shop.localhost 48%`: one entry of the *Running now* line, its
    /// name and host untrusted.
    pub(super) fn running_words(&self, item: Item) -> String {
        match item {
            Item::Job(id) => {
                let Some(r) = self.rows.iter().find(|r| r.id == id) else {
                    return String::new();
                };
                let host = super::hosts::host_of_job(r);
                let done = match self.live.get(&id).and_then(|l| l.progress.as_ref()) {
                    Some(p) => format!(" {}%", p.percent()),
                    None if r.state == hexe_core::jobs::JobState::Queued => " waiting".to_owned(),
                    None => String::new(),
                };
                format!(
                    "{} {}{done}",
                    columns::fit(&columns::clean(&r.label), 18),
                    columns::fit(&columns::clean(host.name()), 22)
                )
            }
            Item::Scan(n) => {
                let Some(l) = self.scan_line(n) else {
                    return String::new();
                };
                format!(
                    "{} {} {}/{}",
                    columns::fit(&columns::clean(&l.task.spec.check_name), 18),
                    columns::fit(&columns::clean(&l.task.spec.target.host), 22),
                    l.task.requests_sent,
                    l.task.budget
                )
            }
        }
    }
}

/// Draws *Running now*: what runs on every host, one entry each; the ones
/// without room are the `+N` at its end, which steps through them.
pub(super) fn draw_running(
    j: &Jobs,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let label = " Running now ";
    let mut spans = vec![Span::styled(label, theme.muted())];
    let mut x = rect.x + width(label);
    let n = j.by.running.len();
    for (i, it) in j.by.running.iter().enumerate() {
        let words = j.running_words(*it);
        let w = 3 + width(&words) + 1;
        let left = n - i;
        // Room for `+N` unless this is the last one.
        let keep = if left > 1 { 6 } else { 0 };
        if x + w + keep > rect.right() {
            let more = format!(" +{left} ");
            let r = Rect::new(x, rect.y, width(&more), 1);
            if r.right() <= rect.right() {
                spans.push(Span::styled(more, Style::default().fg(theme.key)));
                nodes.place(hits, r, Ids::running_more());
            }
            break;
        }
        let name = if j.picked() == Some(*it) {
            theme.base().add_modifier(Modifier::BOLD)
        } else {
            theme.base()
        };
        spans.push(Span::styled(" ● ", Style::default().fg(theme.info)));
        spans.push(Span::styled(format!("{words} "), name));
        if let Some(id) = j.running_id(*it) {
            nodes.place(hits, Rect::new(x, rect.y, w, 1), id);
        }
        x += w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
}
