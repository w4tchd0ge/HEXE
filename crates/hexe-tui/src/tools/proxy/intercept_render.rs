//! Held drawn from the semantic tree (`docs/arch/semantic-tree.md` §16
//! WP-T5; layout and tree schema in `docs/ux/intercept.md`).
//!
//! A frame is [`model`] then [`draw`]: the model is the one place a frame
//! reads the view's state; it builds the tree ([`build`]), lays it out
//! ([`rects`]) and derives the looks: the bars' hints, a row's line, the
//! editors' paint. [`draw`] reads only the model. The same builder, without
//! a layout, is the dispatcher's tree ([`lens_tree`]). The left bar's page
//! is [`super::held_page`]; the kinds' rows are drawn here for both.
//!
//! **Chain.** The focus path's contexts are the view's pane chain exactly
//! (pinned in the tests): the messages add `editor` once one is loaded, the
//! lists `list`, the lens `proxy`.
//!
//! **Mouse.** Buttons that send or drop traffic fire on **release** inside
//! the same button ([`HitTarget::ReleaseButton`]), so dragging off cancels.
//! Forward and Drop carry the id of the message they were drawn for, the
//! buttons for a whole kind the kind and its last message then, Forward all
//! the last message then: none of them acts on a message the user could not
//! see, whatever came between press and release. The nodes offer the
//! bindable actions (`proxy.forward`, …), so help, the palette and keys are
//! unchanged; nothing here is offered to agents.
//!
//! **Origins (§12).** Methods, paths, hosts, the message summaries and the
//! change line are what a client or server wrote (`Origin::Target`).

use hexe_core::intercept::{InterceptId, InterceptKind, InterceptSummary};
use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget as _};
use ratatui::Frame;

use super::actions::InterceptCmd;
use super::columns;
use super::held::{self, LONG_WAIT};
use super::intercept::{
    target_note, InterceptView, Loaded, ANSWERS, MEMBERS, MESSAGE, QUEUE, SLOT_ANSWERS,
    SLOT_EDITOR, SLOT_MEMBERS, SLOT_QUEUE, SLOT_SEEN, SLOT_VIEW, WILL_CLOSE,
};
use super::render::empty_state;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{border, fill_marked, Filled, RenderCx};
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::message::pair;
use crate::ui::roles::toolbar::{self, Hint, Hints, Tone, Weight};
use crate::ui::roles::{message, rule, Actions, Paint, PaintItem, Part};

/// Columns beside the left bar from which a kind's messages stand beside
/// the shown one instead of under it.
const BESIDE_MIN: u16 = 130;

/// Where the parts of the view are; a part that is not drawn has no rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rects {
    /// Nothing held: the chooser has the whole area.
    pub chooser: Rect,
    /// The kinds list under the message (the left bar has it otherwise).
    pub kinds: Rect,
    /// Its verbs.
    pub kinds_bar: Rect,
    /// The rule over the members table.
    pub members_rule: Rect,
    /// The kind's verbs, by the members table.
    pub members_bar: Rect,
    /// The members table's rows.
    pub members: Rect,
    /// The line between the members and the message beside them.
    pub divider: Rect,
    /// The message's verbs.
    pub bar: Rect,
    /// Where the message really goes, when its URL says otherwise.
    pub note: Rect,
    /// The request a held response answers, with its rule.
    pub answers: Rect,
    /// The message, with its rule.
    pub message: Rect,
    /// What the edit changed.
    pub change: Rect,
}

/// Cuts `n` rows off the top of `rect`.
fn take(rect: &mut Rect, n: u16) -> Rect {
    let n = n.min(rect.height);
    let top = Rect { height: n, ..*rect };
    rect.y += n;
    rect.height -= n;
    top
}

/// Cuts `n` rows off the bottom of `rect`.
fn take_last(rect: &mut Rect, n: u16) -> Rect {
    let n = n.min(rect.height);
    rect.height -= n;
    Rect {
        y: rect.bottom(),
        height: n,
        ..*rect
    }
}

/// The view's parts inside `area`; `flat`: the kinds are not on the left
/// bar. Lists that share the message's column stand under it and their
/// verbs on the last row, so Forward and Drop, and the verbs of a kind,
/// keep their rows while the lists grow and shrink. A kind with one message has no table of its own: its row in the
/// kinds list says all of it.
pub fn rects(v: &InterceptView, area: Rect, flat: bool) -> Rects {
    let mut r = Rects::default();
    let Some(s) = v.current_summary() else {
        r.chooser = area;
        return r;
    };
    let mut rest = area;
    let members = v.group().map_or(0, |g| g.ids.len());
    let quarter = area.height / 4;
    if flat {
        let lines = u16::try_from(v.lines(true).len()).unwrap_or(u16::MAX);
        if v.queue().len() > 1 {
            r.kinds_bar = take_last(&mut rest, 1);
        }
        r.kinds = take_last(&mut rest, lines.min(quarter.clamp(3, 12)));
    } else if members > 1 {
        if rest.width >= BESIDE_MIN {
            let w = (rest.width * 2 / 5).clamp(44, 66);
            let mut left = Rect { width: w, ..rest };
            r.divider = Rect {
                x: rest.x + w,
                width: 1,
                ..rest
            };
            rest.x += w + 1;
            rest.width -= w + 1;
            r.members_rule = take(&mut left, 1);
            r.members_bar = take(&mut left, 1);
            take(&mut left, 1);
            r.members = left;
        } else {
            let rows = u16::try_from(members).unwrap_or(u16::MAX);
            r.members_bar = take_last(&mut rest, 1);
            r.members = take_last(&mut rest, rows.min(quarter.clamp(3, 10)));
            r.members_rule = take_last(&mut rest, 1);
        }
    }
    r.bar = take(&mut rest, 1);
    if target_note(s).is_some() {
        r.note = take(&mut rest, 1);
    }
    let loaded = v.current_loaded();
    if loaded.is_some_and(|l| l.change.is_some()) && rest.height > 4 {
        rest.height -= 1;
        r.change = Rect {
            y: rest.bottom(),
            height: 1,
            ..rest
        };
    }
    r.message = rest;
    if loaded.is_some_and(|l| l.answers.is_some()) {
        if !pair::one_fits(false, rest.height) {
            r.answers = {
                let rows = rest.height * 9 / 20;
                take(&mut rest, rows)
            };
            r.message = rest;
        } else if v.shows_request() {
            r.answers = rest;
            r.message = Rect { height: 0, ..rest };
        }
    }
    r
}

/// Each pane's rect, by pane index.
pub fn pane_rects(v: &InterceptView, area: Rect) -> Vec<Rect> {
    let r = rects(v, area, v.flat());
    let message = if r.chooser.area() > 0 {
        r.chooser
    } else {
        r.message
    };
    vec![message, r.kinds, r.members, r.answers]
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// The lens node's key (`root/held`).
const LENS: &str = "held";

/// Ids the draw needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ids {
    /// The lens.
    pub lens: NodeId,
    /// The kinds list under the message.
    pub kinds: NodeId,
    /// Its verbs.
    pub kinds_bar: NodeId,
    /// The shown kind (its rule, verbs and messages).
    pub kind: NodeId,
    /// Its verbs.
    pub kind_bar: NodeId,
    /// Its messages.
    pub members: NodeId,
    /// The message's verbs.
    pub bar: NodeId,
    /// The request a held response answers.
    pub answers: NodeId,
    /// The message view.
    pub message: NodeId,
    /// What the edit changed.
    pub change: NodeId,
    /// Its bar: the switch.
    pub start: NodeId,
    /// Its rows.
    pub seen: NodeId,
    /// Its other switches.
    pub also: NodeId,
}

impl Ids {
    fn new() -> Self {
        let lens = crate::dispatch::root_key();
        let lens = NodeId::root(&lens).child(&slot(LENS));
        let kind = lens.child(&slot("kind"));
        let chooser = lens.child(&slot("chooser"));
        Self {
            lens,
            kinds: lens.child(&slot("kinds")),
            kinds_bar: lens.child(&slot("kinds-bar")),
            kind,
            kind_bar: kind.child(&slot("bar")),
            members: kind.child(&slot("members")),
            bar: lens.child(&slot("bar")),
            answers: lens.child(&slot("answers")),
            message: lens.child(&slot("message")),
            change: lens.child(&slot("change")),
            start: chooser.child(&slot("start")),
            seen: chooser.child(&slot("seen")),
            also: chooser.child(&slot("also")),
        }
    }
}

/// Node actions and the [`Action`]s they run.
pub(super) type Resolve = Vec<(NodeId, ActionName, Action)>;

/// Offers `action` on node `id`.
pub(super) fn act(
    resolve: &mut Resolve,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let offer = NodeAction::new(name, action.title(), kind);
    resolve.push((id, ActionName::new(name), action));
    offer
}

/// A toolbar being built: its node, and how its children draw.
struct Bar<'a> {
    id: NodeId,
    node: NodeSpec,
    resolve: &'a mut Resolve,
    hints: &'a mut Hints,
}

impl Bar<'_> {
    fn button(&mut self, key: &'static str, label: &str, cmd: Action, live: bool, hint: Hint) {
        let id = self.id.child(&slot(key));
        let kind = if hint.weight == Weight::Wide {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let mut n = NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label.to_owned()))
            .action(act(self.resolve, id, cmd, kind));
        if !live {
            n = n.state(NodeState::DISABLED);
        }
        self.hints.insert(id, hint);
        self.add(n);
    }

    fn check(&mut self, key: &'static str, label: &str, on: bool, cmd: Action, hint: Hint) {
        let id = self.id.child(&slot(key));
        let n = NodeSpec::new(slot(key), Role::CheckBox, TreeText::hexe(label.to_owned()))
            .value(TreeText::hexe(if on { "on" } else { "off" }))
            .action(act(self.resolve, id, cmd, ActionKind::Secondary));
        let hint = Hint {
            weight: Weight::Flat,
            text: Some(format!("[{}] {label}", if on { "x" } else { " " })),
            ..hint
        };
        self.hints.insert(id, hint);
        self.add(n);
    }

    fn label(&mut self, key: &'static str, name: &'static str, text: TreeText, hint: Hint) {
        let hint = Hint {
            text: hint.text.or_else(|| Some(text.text.clone())),
            ..hint
        };
        self.hints.insert(self.id.child(&slot(key)), hint);
        self.add(NodeSpec::new(slot(key), Role::Label, TreeText::hexe(name)).value(text));
    }

    fn add(&mut self, n: NodeSpec) {
        let node = std::mem::replace(
            &mut self.node,
            NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("")),
        );
        self.node = node.child(n);
    }
}

fn icmd(cmd: InterceptCmd) -> Action {
    Action::Intercept(cmd)
}

fn release(cmd: InterceptCmd) -> Option<HitTarget> {
    Some(HitTarget::ReleaseButton(Box::new(icmd(cmd))))
}

/// The verbs of the shown kind (`Forward these 44`, `Let this kind pass`,
/// `Drop 44`); with `all` the whole queue's too.
fn kind_bar(v: &InterceptView, bar: &mut Bar<'_>, all: bool) {
    let Some(g) = v.group() else { return };
    let n = v.waiting(&g.ids).count();
    let dim = v.settling();
    if let (true, Some(upto)) = (g.ids.len() > 1, g.ids.last().copied()) {
        let group = g.id;
        bar.button(
            "forward-kind",
            &format!("Forward these {n}"),
            icmd(InterceptCmd::ForwardKind),
            n > 0,
            Hint {
                shorter: vec![(6, format!("[ Forward {n} ]"))],
                press: release(InterceptCmd::ForwardKindUpto { group, upto }),
                dim,
                ..Hint::default()
            },
        );
        pass_button(v, bar, 4);
        bar.button(
            "drop-kind",
            &format!("Drop {n}"),
            icmd(InterceptCmd::DropKind),
            n > 0,
            Hint {
                drop: Some(3),
                tone: Tone::Danger,
                press: release(InterceptCmd::DropKindUpto { group, upto }),
                dim,
                ..Hint::default()
            },
        );
    }
    if all {
        bar.button(
            "passes",
            "Passes",
            icmd(InterceptCmd::Passes),
            true,
            Hint {
                weight: Weight::Quiet,
                drop: Some(1),
                right: true,
                ..Hint::default()
            },
        );
        forward_all(v, bar, true);
    }
}

/// `Forward all 64`.
fn forward_all(v: &InterceptView, bar: &mut Bar<'_>, right: bool) {
    let n = v.waiting_count();
    let last = v.queue().last().map_or(InterceptId(0), |s| s.id);
    bar.button(
        "forward-all",
        &format!("Forward all {n}"),
        icmd(InterceptCmd::ForwardAll),
        n > 0,
        Hint {
            right,
            press: release(InterceptCmd::ForwardAllUpto(last)),
            dim: v.settling(),
            ..Hint::default()
        },
    );
}

/// `Let this kind pass`, or `Stop it again` when it does; and `wider`.
fn pass_button(v: &InterceptView, bar: &mut Bar<'_>, drop: u8) {
    let Some(g) = v.group() else { return };
    let passes = v.passing().rule_for(&g.kind).is_some();
    bar.button(
        "let-pass",
        if passes {
            "Stop this kind again"
        } else {
            "Let this kind pass"
        },
        icmd(InterceptCmd::LetPass),
        true,
        Hint {
            weight: Weight::Flat,
            drop: Some(drop),
            shorter: vec![(
                drop.saturating_sub(1),
                if passes { "Stop again" } else { "Let pass" }.to_owned(),
            )],
            // For this kind, in the state it was drawn for.
            press: release(InterceptCmd::LetPassOf {
                kind: g.id,
                pass: !passes,
            }),
            dim: v.settling(),
            ..Hint::default()
        },
    );
    if !passes {
        bar.button(
            "wider",
            "wider",
            icmd(InterceptCmd::LetPassWider),
            true,
            Hint {
                weight: Weight::Quiet,
                text: Some("wider ▾".to_owned()),
                drop: Some(0),
                ..Hint::default()
            },
        );
    }
}

/// The message's verbs. Drop keeps its cells whatever is shown: what stands
/// between it and Forward is as wide for a response as for a request.
fn message_bar(v: &InterceptView, s: &InterceptSummary, bar: &mut Bar<'_>) {
    let request = s.kind == InterceptKind::Request;
    let recast = |weight| Hint {
        weight,
        right: weight != Weight::Wide,
        drop: (weight != Weight::Wide).then_some(2),
        text: Some(if weight == Weight::Wide {
            "  → Recast  ".to_owned()
        } else {
            "→ Recast".to_owned()
        }),
        ..Hint::default()
    };
    if let Some(why) = v.kept(s.id) {
        // Nobody waits: the edit can go to Recast, or go.
        if request {
            bar.button(
                "recast",
                "Recast",
                Action::SendToRecast,
                true,
                recast(Weight::Wide),
            );
        }
        bar.button(
            "discard",
            "Discard the edit",
            icmd(InterceptCmd::DiscardEdit),
            true,
            Hint {
                press: release(InterceptCmd::DiscardItem(s.id)),
                dim: v.settling(),
                ..Hint::default()
            },
        );
        bar.label(
            "why",
            "Why it left",
            TreeText::hexe(why.sentence()),
            Hint {
                drop: Some(1),
                ..Hint::default()
            },
        );
        return;
    }
    let dim = v.settling();
    // While the message before the edit is on screen, the button says that
    // the edit is what goes; in the same cells.
    let before = v.current_loaded().is_some_and(|l| l.before.is_some());
    let (label, text) = if before {
        ("Forward the edit", " ▶ Send edit ")
    } else {
        ("Forward", "  ▶ Forward  ")
    };
    bar.button(
        "forward",
        label,
        Action::Forward,
        true,
        Hint {
            weight: Weight::Wide,
            text: Some(text.to_owned()),
            press: release(InterceptCmd::ForwardItem(s.id)),
            dim,
            ..Hint::default()
        },
    );
    if request {
        bar.check(
            "stop-response",
            "stop its response",
            v.stops_response(s.id),
            icmd(InterceptCmd::StopResponse),
            Hint {
                press: release(InterceptCmd::StopResponseOf {
                    id: s.id,
                    on: !v.stops_response(s.id),
                }),
                dim,
                ..Hint::default()
            },
        );
    } else {
        let what = if s.kind == InterceptKind::Response {
            "this is the response"
        } else {
            "a socket message"
        };
        bar.label(
            "what",
            "What it is",
            TreeText::hexe(what),
            Hint {
                // As wide as `[ ] stop its response`.
                text: Some(format!("{what:<21}")),
                ..Hint::default()
            },
        );
    }
    bar.button(
        "drop",
        "Drop",
        Action::Drop,
        true,
        Hint {
            tone: Tone::Danger,
            press: release(InterceptCmd::DropItem(s.id)),
            dim,
            ..Hint::default()
        },
    );
    if v.group().is_some_and(|g| g.ids.len() == 1) {
        pass_button(v, bar, 3);
    }
    if request {
        bar.button(
            "recast",
            "Recast",
            Action::SendToRecast,
            true,
            recast(Weight::Flat),
        );
    }
}

/// `1 change · line 10  "price":4200 → 1    before   Undo`; the change is
/// cut to what `width` leaves.
fn change_bar(l: &Loaded, width: u16, bar: &mut Bar<'_>) {
    let Some(change) = &l.change else { return };
    let head = change.head();
    let show = if l.before.is_some() {
        "Show the edit"
    } else {
        "Show before"
    };
    let used = crate::ui::width(&head) + crate::ui::width(show) + 4 + 4 * toolbar::GAP + 2;
    bar.label("places", "Changes", TreeText::hexe(head), Hint::default());
    let text = change.text();
    let fitted = columns::fit(&text, width.saturating_sub(used));
    bar.label(
        "change",
        "Change",
        TreeText::target(change.tree_text()),
        Hint {
            text: Some(fitted),
            drop: Some(0),
            ..Hint::default()
        },
    );
    let quiet = Hint {
        weight: Weight::Flat,
        right: true,
        ..Hint::default()
    };
    bar.button(
        "before",
        show,
        icmd(InterceptCmd::ShowBefore),
        true,
        Hint {
            drop: Some(1),
            spot: true,
            ..quiet.clone()
        },
    );
    bar.button("undo", "Undo", icmd(InterceptCmd::UndoEdit), true, quiet);
}

/// A row's direction arrow and its `what` (method, status, `ws:text`).
fn arrow_what(s: &InterceptSummary) -> (&'static str, String) {
    match s.kind {
        InterceptKind::Request => ("→", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::WsToClient => ("←", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::Response => (
            "←",
            s.status
                .map_or_else(|| "resp".to_owned(), |c| c.to_string()),
        ),
    }
}

/// One line of a list of held messages, as text.
struct Row {
    /// Its message, or the first of its group.
    id: Option<InterceptId>,
    /// `←` for what comes back from the server.
    back: bool,
    /// The method or status.
    what: String,
    /// The path.
    path: String,
    /// The host, where the list has more than one.
    host: String,
    /// How many wait, for a group of more than one.
    count: Option<usize>,
    /// How long, or why nobody does any more.
    wait: String,
    /// The wait is long.
    long: bool,
    edited: bool,
    /// Listed under its group's line.
    nested: bool,
}

impl Row {
    fn of_message(v: &InterceptView, s: &InterceptSummary, nested: bool) -> Self {
        let waited = held::waited(s.since, v.clock());
        let kept = v.kept(s.id);
        Self {
            id: Some(s.id),
            back: held::comes_back(s.kind),
            what: arrow_what(s).1,
            path: held::path_of(s),
            host: String::new(),
            count: None,
            wait: kept.map_or_else(|| held::wait_text(waited), |w| w.word().to_owned()),
            long: kept.is_none() && waited >= LONG_WAIT,
            edited: v.is_edited(s.id),
            nested,
        }
    }

    fn of_group(v: &InterceptView, g: &held::Group) -> Self {
        // One message: its own line, so the two never differ.
        if let [only] = g.ids.as_slice() {
            if let Some(s) = v.summary(*only) {
                let mut row = Self::of_message(v, s, false);
                row.host = host_note(v, g);
                if s.kind == InterceptKind::Response {
                    row.what = columns::clean(&s.method);
                }
                return row;
            }
        }
        let members = || v.waiting(&g.ids).filter_map(|id| v.summary(id));
        let oldest = members().map(|s| s.since).min();
        let waited = oldest.map(|t| held::waited(t, v.clock()));
        let what = if g.kind.ws { "WS" } else { &g.kind.method };
        Self {
            id: g.ids.first().copied(),
            back: members().next().is_some() && members().all(|s| held::comes_back(s.kind)),
            what: columns::clean(what),
            path: columns::clean(&g.kind.path),
            host: host_note(v, g),
            count: Some(v.waiting(&g.ids).count()),
            wait: waited.map_or_else(|| "gave up".to_owned(), held::wait_text),
            long: waited.is_some_and(|w| w >= LONG_WAIT),
            edited: g.ids.iter().any(|id| v.is_edited(*id)),
            nested: false,
        }
    }

    /// `GET /api/poll`, `← 200 /api/cart`.
    fn label(&self) -> String {
        let back = if self.back { "← " } else { "" };
        format!("{back}{} {}", self.what, self.path)
    }

    fn value(&self) -> String {
        match self.count {
            Some(n) => format!("{n} waiting, {}", self.wait),
            None => self.wait.clone(),
        }
    }

    /// The row `width` cells wide: marker, `•` for an unsent edit, method,
    /// path (cut), host (dropped first), count, wait.
    fn line(&self, selected: bool, keys: bool, width: u16, theme: &Theme) -> Line<'static> {
        let band = selected && keys;
        let base = if band {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let tint = |c| theme.tint(base, c, band);
        let muted = tint(if band {
            theme.selection_fg
        } else {
            theme.text_muted
        });
        let count = self.count.map(|n| format!(" {n}")).unwrap_or_default();
        let tail = format!(" {:>7} ", self.wait);
        let indent = if self.nested { "  " } else { "" };
        let back = if self.back { "← " } else { "" };
        let what = format!("{indent}{back}{:<4} ", self.what);
        let right = columns::cells(&count) + columns::cells(&tail);
        let room = usize::from(width).saturating_sub(2 + right);
        let what = columns::fit(&what, u16::try_from(room).unwrap_or(u16::MAX));
        let room = room.saturating_sub(columns::cells(&what));
        let path = columns::fit(&self.path, u16::try_from(room).unwrap_or(u16::MAX));
        let left = room.saturating_sub(columns::cells(&path));
        let host = if self.host.is_empty() || left < 10 {
            String::new()
        } else {
            let fitted = columns::fit(&self.host, u16::try_from(left - 2).unwrap_or(u16::MAX));
            format!("  {fitted}")
        };
        let pad = left.saturating_sub(columns::cells(&host));
        let bold = base.add_modifier(Modifier::BOLD);
        let wait = if self.long { tint(theme.warn) } else { muted };
        Line::from(vec![
            Span::styled(
                if selected { "▸" } else { " " },
                tint(if keys { theme.accent } else { theme.text_muted })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if self.edited { "•" } else { " " },
                tint(theme.warn).add_modifier(Modifier::BOLD),
            ),
            Span::styled(what, bold),
            Span::styled(path, if selected { bold } else { base }),
            Span::styled(host, muted),
            Span::styled(" ".repeat(pad), base),
            Span::styled(count, bold),
            Span::styled(tail, wait),
        ])
    }
}

/// The host of `g`, when the held kinds go to more than one.
fn host_note(v: &InterceptView, g: &held::Group) -> String {
    let list = v.groups().list();
    if list.iter().all(|o| o.kind.origin == g.kind.origin) {
        String::new()
    } else {
        columns::clean(g.kind.host())
    }
}

/// The key of group `id`'s row.
fn kind_key(id: u32) -> NodeKey {
    NodeKey::Slot(format!("kind-{id}").into())
}

/// The rows of the kinds list that are on screen: `(line, key, row,
/// selected)`.
fn kind_rows(
    v: &InterceptView,
    flat: bool,
    rows: usize,
) -> (usize, Vec<(usize, NodeKey, Row, bool)>) {
    let lines = v.lines(flat);
    let current = v.current_line(&lines);
    let shown = lines.iter().enumerate().skip(v.queue_top()).take(rows);
    let out = shown.filter_map(|(i, l)| {
        let g = v.groups().list().get(l.group)?;
        let (key, row) = match l.member {
            Some(id) => (
                NodeKey::Intercept(id),
                Row::of_message(v, v.summary(id)?, true),
            ),
            None => (kind_key(g.id), Row::of_group(v, g)),
        };
        Some((i, key, row, current == Some(i)))
    });
    let out = out.collect();
    (lines.len(), out)
}

/// The kinds list as a node keyed `key` whose id is `id`. `keys`: it has
/// the focus.
pub(super) fn kinds_list(
    v: &InterceptView,
    key: NodeKey,
    id: NodeId,
    (flat, window): (bool, usize),
    keys: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let (total, rows) = kind_rows(v, flat, window);
    let mut list = NodeSpec::new(key, Role::List, TreeText::hexe("Stopped"));
    for down in [true, false] {
        list = list.action(act(
            resolve,
            id,
            icmd(InterceptCmd::KindsScroll(down)),
            ActionKind::Navigation,
        ));
    }
    let rows = rows.into_iter().map(|(_, key, row, on)| {
        let cmd = match (&key, row.id) {
            (NodeKey::Intercept(id), _) => InterceptCmd::SelectItem(*id),
            _ => InterceptCmd::SelectKind(
                row.id
                    .and_then(|id| v.summary(id))
                    .and_then(|s| v.groups().position(&s.request_kind))
                    .and_then(|i| v.groups().list().get(i))
                    .map_or(0, |g| g.id),
            ),
        };
        (key, row, cmd, on)
    });
    finish_list(list, id, total, v.queue_top(), rows, keys, resolve)
}

/// A list node with its rows, count, state and `list` context.
fn finish_list(
    mut list: NodeSpec,
    id: NodeId,
    total: usize,
    top: usize,
    rows: impl Iterator<Item = (NodeKey, Row, InterceptCmd, bool)>,
    keys: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let mut focused = false;
    for (key, row, cmd, on) in rows {
        let rid = id.child(&key);
        let mut n = NodeSpec::new(key, Role::ListItem, TreeText::target(row.label()))
            .value(TreeText::hexe(row.value()))
            .action(act(resolve, rid, icmd(cmd), ActionKind::Primary));
        let mut notes = Vec::new();
        if !row.host.is_empty() {
            notes.push(row.host.clone());
        }
        if row.edited {
            notes.push("edited".to_owned());
        }
        if !notes.is_empty() {
            n = n.description(TreeText::target(notes.join(", ")));
        }
        if on {
            n = n.state(NodeState::SELECTED);
            if keys {
                n = n.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                focused = true;
            }
        }
        list = list.child(n);
    }
    let mut state = NodeState::FOCUSABLE;
    if keys && !focused {
        state |= NodeState::FOCUSED;
    }
    list.context(ContextName::new(Context::List.name()))
        .count(Count {
            total: total as u64,
            first_shown: top as u64,
        })
        .state(state)
}

/// Draws the kinds list (node `id`) into `rect`, under the message or on the
/// left bar.
#[allow(clippy::too_many_arguments)] // a drawing helper's inputs
pub(super) fn draw_kinds(
    v: &InterceptView,
    id: NodeId,
    flat: bool,
    keys: bool,
    tool: TabId,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    hits.note(tool, SLOT_QUEUE, LayoutNote::Area(rect));
    hits.place_node(rect, id, Part::Body, None);
    hits.wheel_node(
        id,
        icmd(InterceptCmd::KindsScroll(false)),
        icmd(InterceptCmd::KindsScroll(true)),
    );
    let (total, rows) = kind_rows(v, flat, usize::from(rect.height));
    let rows = rows
        .into_iter()
        .map(|(i, key, row, on)| (i as u64, id.child(&key), row, on))
        .collect();
    draw_rows(
        rows,
        (total, v.queue_top()),
        (tool, QUEUE),
        keys,
        rect,
        buf,
        hits,
        theme,
    );
}

/// Draws list rows and the scroll bar over the last column when there are
/// more: `at` is (rows in all, first shown).
#[allow(clippy::too_many_arguments)] // a drawing helper's inputs
fn draw_rows(
    rows: Vec<(u64, NodeId, Row, bool)>,
    at: (usize, usize),
    (tool, pane): (TabId, usize),
    keys: bool,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let scrolls = at.0 > usize::from(rect.height);
    for (k, (row_no, id, row, on)) in rows.into_iter().enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= rect.height {
            break;
        }
        let r = Rect {
            y: rect.y + k,
            height: 1,
            ..rect
        };
        let width = r.width.saturating_sub(u16::from(scrolls));
        row.line(on, keys, width, theme).render(r, buf);
        hits.place_node(
            r,
            id,
            Part::Body,
            Some(HitTarget::Row {
                tool,
                pane,
                row: row_no,
            }),
        );
        if on {
            hits.name(r, crate::tutorial::anchor::Region::SelectedRow);
        }
    }
    crate::ui::kit::scrollbar::pane(
        rect,
        (tool, pane),
        at.0 as u64,
        at.1 as u64,
        buf,
        hits,
        theme,
    );
}

/// One frame's (or the dispatcher's) Held tree.
pub(crate) struct Built {
    /// The lens subtree.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Resolve,
    /// How the bars' children draw.
    pub hints: Hints,
    /// Ids.
    pub ids: Ids,
}

/// What a frame knows that the state does not.
#[derive(Clone, Copy)]
pub(crate) struct Seen<'a> {
    /// The kinds list stands under the message.
    pub flat: bool,
    /// Focus is drawn (no overlay owns it).
    pub show_focus: bool,
    /// Why the proxy does not run.
    pub down: Option<&'a str>,
    /// Where the parts are (nothing has rows before the first frame).
    pub rects: Rects,
}

impl Seen<'_> {
    /// The rows of a list drawn in `rect`, else what it had last (`or`).
    fn rows(rect: Rect, or: usize) -> usize {
        match rect.height {
            0 => or,
            h => usize::from(h),
        }
    }
}

/// Builds the Held tree.
pub(crate) fn build(v: &InterceptView, seen: Seen<'_>) -> Built {
    let ids = Ids::new();
    let mut resolve = Vec::new();
    let mut hints = Hints::new();
    let focus = v.panes().focus();
    let on = |pane: usize| seen.show_focus && focus == pane;
    let toolbar = |key: &'static str, name: &'static str| {
        NodeSpec::new(slot(key), Role::Toolbar, TreeText::hexe(name))
    };

    let mut lens = NodeSpec::new(
        slot(LENS),
        Role::Lens(std::borrow::Cow::Borrowed(LENS)),
        TreeText::hexe("Held"),
    )
    .value(TreeText::hexe(if v.enabled() { "on" } else { "off" }))
    .context(ContextName::new(Context::Proxy.name()));

    let Some(s) = v.current_summary() else {
        let node = chooser(v, &ids, seen, &mut resolve, &mut hints);
        return Built {
            spec: lens.child(node),
            resolve,
            hints,
            ids,
        };
    };

    if seen.flat {
        let window = Seen::rows(seen.rects.kinds, v.queue_rows());
        lens = lens.child(kinds_list(
            v,
            slot("kinds"),
            ids.kinds,
            (true, window),
            on(QUEUE),
            &mut resolve,
        ));
        if v.queue().len() > 1 {
            let mut bar = Bar {
                id: ids.kinds_bar,
                node: toolbar("kinds-bar", "Kind actions"),
                resolve: &mut resolve,
                hints: &mut hints,
            };
            kind_bar(v, &mut bar, true);
            lens = lens.child(bar.node);
        }
    } else if let Some(g) = v.group().filter(|g| g.ids.len() > 1) {
        let mut bar = Bar {
            id: ids.kind_bar,
            node: toolbar("bar", "Kind actions"),
            resolve: &mut resolve,
            hints: &mut hints,
        };
        kind_bar(v, &mut bar, false);
        let bar = bar.node;
        let list = NodeSpec::new(slot("members"), Role::List, TreeText::hexe("Messages"));
        let top = v.members_top();
        let rows = g
            .ids
            .iter()
            .skip(top)
            .take(Seen::rows(seen.rects.members, v.members_rows()));
        let rows = rows.filter_map(|id| {
            let row = Row::of_message(v, v.summary(*id)?, false);
            let shown = v.current() == Some(*id);
            Some((
                NodeKey::Intercept(*id),
                row,
                InterceptCmd::SelectItem(*id),
                shown,
            ))
        });
        let list = finish_list(
            list,
            ids.members,
            g.ids.len(),
            top,
            rows,
            on(MEMBERS),
            &mut resolve,
        );
        lens = lens.child(
            NodeSpec::new(
                slot("kind"),
                Role::Region,
                TreeText::target(columns::clean(&g.kind.to_string())),
            )
            .value(TreeText::hexe(format!("{} held", g.ids.len())))
            .child(bar)
            .child(list),
        );
    }

    let mut bar = Bar {
        id: ids.bar,
        node: toolbar("bar", "Held actions"),
        resolve: &mut resolve,
        hints: &mut hints,
    };
    message_bar(v, s, &mut bar);
    lens = lens.child(bar.node).child(
        NodeSpec::new(slot("info"), Role::Label, TreeText::hexe("Held message"))
            .value(TreeText::target(info_text(s))),
    );

    let loaded = v.current_loaded();
    let r = &seen.rects;
    let answers = loaded.and_then(|l| l.answers.as_ref());
    // Before the first frame nothing has a place: both are there then.
    let laid_out = r.message.height > 0 || r.answers.height > 0;
    let one = laid_out && answers.is_some() && (r.answers.height == 0 || r.message.height == 0);
    if let Some(ed) = answers.filter(|_| !laid_out || r.answers.height > 0) {
        let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
        if on(ANSWERS) {
            state |= NodeState::FOCUSED;
        }
        let mut n = NodeSpec::new(
            slot("answers"),
            Role::RequestView { editable: false },
            TreeText::hexe("Request · as sent"),
        )
        .state(state)
        .context(ContextName::new(Context::Editor.name()))
        .value(crate::tools::traffic_view::summary(ed.message()));
        if one {
            n = n.child(pair::node(ids.answers, false, &mut resolve));
        }
        lens = lens.child(n);
    }
    if !laid_out || r.message.height > 0 {
        let mut node = message_node(v, s, &ids, on(MESSAGE), &mut resolve);
        if one {
            node = node.child(pair::node(ids.message, true, &mut resolve));
        }
        lens = lens.child(node);
    }
    if let Some(l) = loaded.filter(|l| l.change.is_some()) {
        let mut bar = Bar {
            id: ids.change,
            node: toolbar("change", "What the edit changed"),
            resolve: &mut resolve,
            hints: &mut hints,
        };
        change_bar(l, r.change.width, &mut bar);
        lens = lens.child(bar.node);
    }
    Built {
        spec: lens,
        resolve,
        hints,
        ids,
    }
}

/// The held message's node: its summary, its framing warning, the message
/// role's bottom bar.
fn message_node(
    v: &InterceptView,
    s: &InterceptSummary,
    ids: &Ids,
    focused: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let loaded = v.current_loaded();
    let before = loaded.is_some_and(|l| l.before.is_some());
    let role = if held::comes_back(s.kind) {
        Role::ResponseView
    } else {
        Role::RequestView {
            editable: loaded.is_some_and(|l| !l.too_large && !before),
        }
    };
    let mut state = NodeState::FOCUSABLE;
    // A field of the bottom bar has the keys: the bar's node is the focus.
    if focused && !loaded.is_some_and(|l| l.find.typing()) {
        state |= NodeState::FOCUSED;
    }
    if loaded.is_some_and(|l| l.too_large) || before {
        state |= NodeState::READ_ONLY;
    }
    let mut msg = NodeSpec::new(
        slot("message"),
        role.clone(),
        TreeText::hexe(message_title(v)),
    )
    .state(state);
    let Some(l) = loaded else { return msg };
    msg = msg
        .context(ContextName::new(Context::Editor.name()))
        .value(crate::tools::traffic_view::summary(l.current()));
    if let Some(w) = warning_text(l, None, v.auto_length()) {
        msg = msg.description(TreeText::hexe(w));
    }
    if !before {
        let views = v.switch();
        if !views.is_empty() {
            msg = msg.child(message::switch_node(ids.message, views, resolve));
        }
        // The bottom bar (the message role's): find and replace, the size.
        for c in message::find::nodes(
            &l.find,
            &l.bar_meta(),
            ids.message,
            focused,
            role == Role::ResponseView,
            !l.too_large,
            resolve,
        ) {
            msg = msg.child(c);
        }
        msg = message::vim::mode(msg, &l.editor, true, ids.message, resolve);
    }
    msg
}

/// Nothing held: what the browser asked for lately, each kind with a tick
/// for whether it stops, and the switch.
fn chooser(
    v: &InterceptView,
    ids: &Ids,
    seen: Seen<'_>,
    resolve: &mut Resolve,
    hints: &mut Hints,
) -> NodeSpec {
    let keys = seen.show_focus;
    let on = v.enabled();
    let headline = match (seen.down, on) {
        (Some(_), _) => "The proxy is not running",
        (None, true) => "Intercept is on",
        (None, false) => "Intercept is off",
    };
    let mut node = NodeSpec::new(slot("chooser"), Role::Region, TreeText::hexe("What stops"))
        .value(TreeText::hexe(headline));
    let mut bar = Bar {
        id: ids.start,
        node: NodeSpec::new(slot("start"), Role::Toolbar, TreeText::hexe("Intercept")),
        resolve,
        hints,
    };
    let wide = |text: &str| Hint {
        weight: Weight::Wide,
        text: Some(format!("  {text}  ")),
        right: true,
        ..Hint::default()
    };
    if let Some(why) = seen.down {
        bar.label(
            "headline",
            "State",
            TreeText::hexe(headline),
            Hint::default(),
        );
        bar.label(
            "why",
            "Why",
            TreeText::hexe(columns::clean(why)),
            Hint {
                drop: Some(0),
                ..Hint::default()
            },
        );
        bar.button(
            "proxy",
            "Start the proxy",
            Action::RestartProxy,
            true,
            wide("▶ Start the proxy"),
        );
    } else {
        let hint = if v.passing().seen.is_empty() {
            ""
        } else if on {
            "The next of the ticked ones stops here"
        } else {
            "Tick what should stop here"
        };
        bar.label(
            "headline",
            "State",
            TreeText::hexe(headline),
            Hint::default(),
        );
        if !hint.is_empty() {
            bar.label(
                "hint",
                "Hint",
                TreeText::hexe(hint),
                Hint {
                    drop: Some(0),
                    ..Hint::default()
                },
            );
        }
        let label = match (on, v.passing().seen.is_empty()) {
            (true, _) => "Turn off",
            (false, true) => "Turn on",
            (false, false) => "Stop these",
        };
        let look = if on {
            Hint {
                right: true,
                ..Hint::default()
            }
        } else {
            wide(&format!("▶ {label}"))
        };
        bar.button(
            "switch",
            label,
            Action::ToggleIntercept,
            true,
            Hint {
                press: release(InterceptCmd::SetEnabled(!on)),
                ..look
            },
        );
    }
    node = node.child(bar.node);

    let passing = v.passing();
    let (sel, top) = v.seen_at();
    if passing.seen.is_empty() {
        let mut state = NodeState::FOCUSABLE;
        if keys {
            state |= NodeState::FOCUSED;
        }
        node = node.child(
            NodeSpec::new(
                slot("empty"),
                Role::Status,
                TreeText::hexe("Nothing seen yet"),
            )
            .state(state),
        );
    } else {
        let mut list = NodeSpec::new(
            slot("seen"),
            Role::List,
            TreeText::hexe("What the browser asked for"),
        )
        .context(ContextName::new(Context::List.name()))
        .count(Count {
            total: passing.seen.len() as u64,
            first_shown: top as u64,
        })
        .state(NodeState::FOCUSABLE);
        let window = Seen::rows(seen.rects.chooser, v.seen_rows());
        for (i, (n, k)) in passing.seen.iter().enumerate().skip(top).take(window) {
            let key = kind_key(*n);
            let id = ids.seen.child(&key);
            let mut row = NodeSpec::new(
                key,
                Role::CheckBox,
                TreeText::target(columns::clean(&k.kind.to_string())),
            )
            .value(TreeText::hexe(if k.stops { "on" } else { "off" }))
            .description(TreeText::target(format!(
                "{}, seen {}",
                columns::clean(k.kind.host()),
                k.count
            )))
            .action(act(
                resolve,
                id,
                icmd(InterceptCmd::ToggleSeen(*n)),
                ActionKind::Primary,
            ));
            if i == sel {
                row = row.state(NodeState::SELECTED);
                if keys {
                    row = row.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                }
            }
            list = list.child(row);
        }
        node = node.child(list);
    }

    let mut bar = Bar {
        id: ids.also,
        node: NodeSpec::new(slot("also"), Role::Toolbar, TreeText::hexe("Also stops")),
        resolve,
        hints,
    };
    let keep = |rank| Hint {
        drop: Some(rank),
        ..Hint::default()
    };
    bar.check(
        "new",
        "anything new",
        !passing.new_kinds,
        icmd(InterceptCmd::StopNew),
        keep(4),
    );
    bar.check(
        "responses",
        "every response",
        v.responses(),
        icmd(InterceptCmd::ToggleResponses),
        keep(3),
    );
    bar.check(
        "sockets",
        "socket messages",
        v.ws_to_server() && v.ws_to_client(),
        icmd(InterceptCmd::ToggleWs),
        keep(2),
    );
    bar.check(
        "static",
        "static files",
        !passing.statics,
        icmd(InterceptCmd::StopStatic),
        keep(1),
    );
    bar.button(
        "passes",
        "Passes",
        icmd(InterceptCmd::Passes),
        true,
        Hint {
            weight: Weight::Quiet,
            right: true,
            drop: Some(0),
            ..Hint::default()
        },
    );
    node.child(bar.node)
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(v: &InterceptView) -> crate::dispatch::LensTree {
    let built = build(
        v,
        Seen {
            flat: v.flat(),
            show_focus: true,
            down: v.down(),
            rects: rects(v, v.area(), v.flat()),
        },
    );
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// One Held frame: the tree, its layout and the looks it is drawn with.
pub(crate) struct Model<'a> {
    v: &'a InterceptView,
    tree: Tree,
    resolve: Resolve,
    hints: Hints,
    ids: Ids,
    index: TabId,
    flat: bool,
    area: Rect,
    rects: Rects,
    /// Where the message really goes, when its URL says otherwise.
    note: Option<Line<'static>>,
    /// The framing caveat, live key filled in.
    caveats: Vec<String>,
    /// The editor's status (the status line's segment) and its caveat cue.
    status: Option<(crate::editor::EditorStatus, bool)>,
    /// The editors.
    paint: Paint<'a>,
    /// The bottom bar: what it says, whether the message can be edited,
    /// and whether the current match lies past what the editor shows.
    bar_look: Option<(message::find::Meta, bool, bool)>,
    /// What is said where nothing was ever seen.
    empty: Vec<Filled>,
}

/// The frame's model of `v` in `area` (the body under the context line).
pub(crate) fn model<'a>(
    v: &'a InterceptView,
    index: TabId,
    area: Rect,
    cx: &RenderCx,
) -> Model<'a> {
    let theme = cx.theme;
    let flat = !(cx.side_page && v.page_offered());
    let rects = rects(v, area, flat);
    let built = build(
        v,
        Seen {
            flat,
            show_focus: cx.show_focus,
            down: cx.values.proxy_down,
            rects,
        },
    );
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let tree = TreeBuilder::new().build(root);
    let ids = built.ids;

    let mut paint = Paint::new();
    let mut bar_look = None;
    let mut caveats = Vec::new();
    let mut status = None;
    if let Some(l) = v.current_loaded() {
        paint.put(ids.message, PaintItem::Editor(l.shown()));
        if let Some(ed) = &l.answers {
            paint.put(ids.answers, PaintItem::Editor(ed));
        }
        if l.before.is_none() {
            paint.put(
                ids.message.child(&message::find::bar_key()),
                PaintItem::Find(&l.find),
            );
            bar_look = Some((l.bar_meta(), !l.too_large, l.find.past_view(&l.editor)));
        }
        let fix =
            cx.labels
                .compact_preferring(&Action::FixContentLength, &v.pane_chain(MESSAGE), None);
        caveats.extend(warning_text(l, fix.as_deref(), v.auto_length()));
        // Lens (QA-2103, shell.md L9): an unfocused pane's caveat is the
        // `!` on its rule; the focused editor's status goes to the status
        // line.
        let caveat = l.warning.is_some() || l.editor.status().hint.is_some();
        let pane = v.panes().focus();
        let ed = v.shown_editor(pane).unwrap_or(&l.editor);
        status = Some((ed.status(), caveat));
    }
    let note = v.current_summary().and_then(target_note).map(|t| {
        Line::from(vec![
            Span::styled(" goes to ", theme.muted()),
            Span::styled(
                columns::fit(&t, area.width.saturating_sub(10)),
                Style::default().fg(theme.warn),
            ),
        ])
    });
    let chain = v.pane_chain(MESSAGE);
    let empty = match cx.values.proxy_down {
        Some(why) => super::stopped_lines(why, cx.values.listener, cx.values.ca_path),
        None => v
            .empty_lines()
            .iter()
            .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect(),
    };
    Model {
        v,
        tree,
        resolve: built.resolve,
        hints: built.hints,
        ids,
        index,
        flat,
        area,
        rects,
        note,
        caveats,
        status,
        paint,
        bar_look,
        empty,
    }
}

/// Draws the whole view from `m`.
pub(crate) fn draw(m: &Model, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let r = &m.rects;
    let theme = cx.theme;
    let tool = m.index;
    hits.note(tool, SLOT_VIEW, LayoutNote::Area(m.area));
    for (pane, rect) in [
        (MESSAGE, r.message),
        (ANSWERS, r.answers),
        (QUEUE, r.kinds),
        (MEMBERS, r.members),
    ] {
        if rect.area() > 0 {
            hits.push(rect, HitTarget::Pane { tool, pane });
        }
    }
    hits.place(m.area, m.ids.lens, Part::Body);
    if r.chooser.area() > 0 {
        draw_chooser(m, r.chooser, frame, hits, cx);
        return;
    }
    let bar = |id: NodeId, rect: Rect, frame: &mut Frame, hits: &mut HitMap| {
        if let Some(n) = m.tree.get(id) {
            let actions = Actions(&m.resolve);
            toolbar::draw(&m.tree, n, &m.hints, actions, rect, frame, hits, theme);
        }
    };
    let focus = |pane: usize| cx.show_focus && m.v.panes().focus() == pane;
    if r.kinds.area() > 0 {
        let keys = focus(QUEUE);
        let buf = frame.buffer_mut();
        draw_kinds(
            m.v,
            m.ids.kinds,
            m.flat,
            keys,
            tool,
            r.kinds,
            buf,
            hits,
            theme,
        );
    }
    bar(m.ids.kinds_bar, r.kinds_bar, frame, hits);
    if let Some(kind) = m.tree.get(m.ids.kind) {
        let titles = kind_titles(m.v);
        rule::draw(
            kind,
            &titles,
            &[],
            false,
            r.members_rule,
            frame,
            hits,
            theme,
        );
        bar(m.ids.kind_bar, r.members_bar, frame, hits);
        draw_members(m, r.members, focus(MEMBERS), frame, hits, theme);
        for y in r.divider.y..r.divider.bottom() {
            if let Some(cell) = frame.buffer_mut().cell_mut((r.divider.x, y)) {
                cell.set_symbol("│");
                cell.set_style(Style::default().fg(theme.border));
            }
        }
    }
    bar(m.ids.bar, r.bar, frame, hits);
    if let Some(note) = &m.note {
        frame.render_widget(Paragraph::new(note.clone()), r.note);
    }
    if let (Some(n), true) = (m.tree.get(m.ids.answers), r.answers.height > 0) {
        draw_message(m, n, r.answers, frame, hits, theme);
    }
    if let (Some(n), true) = (m.tree.get(m.ids.message), r.message.height > 0) {
        draw_message(m, n, r.message, frame, hits, theme);
    }
    bar(m.ids.change, r.change, frame, hits);
}

/// `GET /api/poll · 44 · shop.localhost`, shorter forms after it.
fn kind_titles(v: &InterceptView) -> Vec<String> {
    let Some(g) = v.group() else {
        return Vec::new();
    };
    let what = columns::clean(&g.kind.to_string());
    let n = g.ids.len();
    vec![
        format!("{what} · {n} · {}", columns::clean(g.kind.host())),
        format!("{what} · {n}"),
        format!("{} · {n}", columns::fit(&what, 30)),
    ]
}

/// The messages of the shown kind.
fn draw_members(
    m: &Model,
    rect: Rect,
    keys: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let v = m.v;
    let Some(g) = v.group() else { return };
    hits.note(m.index, SLOT_MEMBERS, LayoutNote::Area(rect));
    hits.place(rect, m.ids.members, Part::Body);
    let top = v.members_top();
    let rows = g
        .ids
        .iter()
        .enumerate()
        .skip(top)
        .take(usize::from(rect.height));
    let rows = rows
        .filter_map(|(i, id)| {
            let row = Row::of_message(v, v.summary(*id)?, false);
            let node = m.ids.members.child(&NodeKey::Intercept(*id));
            Some((i as u64, node, row, v.current() == Some(*id)))
        })
        .collect();
    draw_rows(
        rows,
        (g.ids.len(), top),
        (m.index, MEMBERS),
        keys,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// A message pane: its rule (the node's label, the caveat's `!`, the
/// `Request  Response` switch where one of them fits), the editor (the
/// node's payload), the bottom bar and the framing caveat on the rule.
fn draw_message(
    m: &Model,
    node: &Node,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let held = node.id == m.ids.message;
    let focused = node.state.contains(NodeState::FOCUSED);
    let caveat = held && m.status.as_ref().is_some_and(|(_, c)| *c);
    let switch = node.id.child(&pair::key());
    let one = m.tree.get(switch).is_some();
    let name = |label: &str| match one {
        true => pair::title(label),
        false => label.to_owned(),
    };
    let warning = m.caveats.first().filter(|_| held);
    // While the pretty view is on its switch is the way back: it keeps its
    // cells, and the title gives up its mark for it (the lit item says it).
    let lit = held
        && m.v
            .current_loaded()
            .is_some_and(|l| l.shown().pretty_shown());
    let keep = if lit { SWITCH_CELLS } else { 0 };
    let fact = warning.map_or(0, |w| {
        crate::ui::width(w.split(" · ").next().unwrap_or(w)).saturating_add(4)
    });
    let fits = |title: &str| {
        let cells = crate::ui::width(title).saturating_add(5);
        cells.saturating_add(keep).saturating_add(fact) <= rect.width
    };
    let mut title = name(&node.label.text);
    if lit && !fits(&title) {
        let short = name(&node.label.text.replacen(PRETTY_MARK, "", 1));
        if fits(&short) {
            title = short;
        }
    }
    let body = rule::draw(node, &[title], &[], caveat, rect, frame, hits, theme);
    if one {
        let actions = Actions(&m.resolve);
        pair::draw(&m.tree, switch, &actions, focused, rect, frame, hits, theme);
    }
    if message::editor(node, &m.paint).is_none() {
        empty_state(&["Loading the message…".to_owned()], body, frame, theme);
        return;
    }
    // The bottom bar takes the last row (two while a replace row shows).
    let bar = node.id.child(&message::find::bar_key());
    let body = match (m.paint.get(bar), m.bar_look) {
        (Some(PaintItem::Find(find)), Some((meta, editable, past_view))) => {
            let look = message::find::Look {
                meta,
                editable,
                side: (node.role == Role::ResponseView).into(),
                focused: message::bar_focused(&m.tree, node),
                past_view,
            };
            message::find::draw(find, node.id, &look, body, frame, hits, theme)
        }
        _ => body,
    };
    if body.height > 0 {
        hits.place(body, node.id, Part::Body);
        if let Some(view) = message::draw(node, body, &m.paint, frame.buffer_mut(), theme) {
            if let (true, Some(pos)) = (focused, view.terminal_caret()) {
                frame.set_cursor_position(pos);
            }
            let slot = if held { SLOT_EDITOR } else { SLOT_ANSWERS };
            hits.note(m.index, slot, LayoutNote::Editor(view));
        }
    }
    // QA-2749: the framing caveat is a safety cue: it stays on the Held
    // rule whatever has focus (the status line says it only while the
    // editor is focused).
    if let Some(w) = warning {
        // The update-on-forward note is news, not a warning.
        let style = if w.starts_with("! ") {
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.info)
        };
        let room = border::rule_room(rect, frame.buffer_mut());
        let room = match room.checked_sub(keep) {
            Some(rest) if rest.saturating_add(4) >= fact => rest,
            _ => room,
        };
        let line = Line::styled(fit_warning(w, room).to_owned(), style);
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    // The view switch takes what the title and the caveat leave of the
    // rule; `pretty` steps aside first.
    if held {
        let actions = Actions(&m.resolve);
        message::draw_switch(&m.tree, node, &actions, rect, frame, hits, theme);
    }
    if let Some((status, _)) = &m.status {
        let caveats: &[String] = if held { &m.caveats } else { &[] };
        let buf = frame.buffer_mut();
        border::editor_status_fit(status, caveats, focused, rect, buf, hits, theme);
    }
}

/// Nothing held: the switch, the kinds seen with their ticks, the other
/// switches.
fn draw_chooser(m: &Model, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let actions = Actions(&m.resolve);
    let mut rest = area;
    let top = take(&mut rest, 1);
    if let Some(bar) = m.tree.get(m.ids.start) {
        toolbar::draw(&m.tree, bar, &m.hints, actions, top, frame, hits, theme);
    }
    let gap = u16::from(rest.height > 8);
    take(&mut rest, gap);
    let foot = Rect {
        y: rest.bottom().saturating_sub(1),
        height: rest.height.min(1),
        ..rest
    };
    let seen = &m.v.passing().seen;
    let Some(list) = m.tree.get(m.ids.seen) else {
        rest.height = rest.height.saturating_sub(1);
        empty_state(&m.empty, rest, frame, theme);
        draw_also(m, foot, frame, hits, theme);
        return;
    };
    let head = take(&mut rest, 1);
    // The table is no wider than reading across it bears.
    let width = rest.width.min(110);
    let path_w = (width / 2).saturating_sub(12).clamp(16, 60);
    let host_w = width.saturating_sub(6 + 8 + path_w + 2 + 8);
    let bold = theme.muted().add_modifier(Modifier::BOLD);
    let cell = |s: &str, w: u16, right: bool| columns::pad(s, w, right);
    let head_line = format!(
        " Stop  {}{}",
        cell("What the browser asked for", 7 + path_w + 2 + host_w, false),
        cell("seen", 7, true)
    );
    frame.render_widget(Paragraph::new(Line::styled(head_line, bold)), head);
    let len = u16::try_from(seen.len()).unwrap_or(u16::MAX);
    let room = rest.height.saturating_sub(2);
    let rows = take(&mut rest, len.min(room).max(1));
    hits.note(m.index, SLOT_SEEN, LayoutNote::Area(rows));
    hits.place_node(rows, list.id, Part::Body, None);
    hits.wheel_node(
        list.id,
        icmd(InterceptCmd::SeenScroll(false)),
        icmd(InterceptCmd::SeenScroll(true)),
    );
    let (sel, first) = m.v.seen_at();
    let shown = seen.iter().enumerate().skip(first);
    for ((i, (n, k)), y) in shown.zip(rows.y..rows.bottom()) {
        let r = Rect {
            y,
            height: 1,
            ..rows
        };
        let on = i == sel;
        let base = match (on && cx.show_focus, k.stops) {
            (true, _) => theme.selected(),
            (false, true) => Style::default().fg(theme.text),
            (false, false) => theme.muted(),
        };
        let method = if k.kind.ws { "WS" } else { &k.kind.method };
        let line = Line::from(vec![
            Span::styled(if on { "▸" } else { " " }, base),
            Span::styled(if k.stops { "[x]   " } else { "[ ]   " }, base),
            Span::styled(
                cell(&columns::clean(method), 7, false),
                base.add_modifier(Modifier::BOLD),
            ),
            Span::styled(cell(&columns::clean(&k.kind.path), path_w, false), base),
            Span::styled("  ", base),
            Span::styled(cell(&columns::clean(k.kind.host()), host_w, false), base),
            Span::styled(cell(&k.count.to_string(), 7, true), base),
        ]);
        frame.render_widget(Paragraph::new(line), r);
        if let Some(node) = m.tree.get(list.id.child(&kind_key(*n))) {
            let gesture = crate::dispatch::gesture(node, actions, false);
            hits.place_node(r, node.id, Part::Body, gesture);
        }
    }
    let gap = u16::from(rest.height > 1);
    take(&mut rest, gap);
    let also = take(&mut rest, 1);
    draw_also(m, also, frame, hits, theme);
}

/// `[x] anything new   [ ] every response   [ ] socket messages`.
fn draw_also(m: &Model, rect: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    if let Some(bar) = m.tree.get(m.ids.also) {
        let actions = Actions(&m.resolve);
        toolbar::draw(&m.tree, bar, &m.hints, actions, rect, frame, hits, theme);
    }
}

/// `Request · edited · rule no-gzip applied`.
fn message_title(v: &InterceptView) -> String {
    let Some(s) = v.current_summary() else {
        return "Message".to_owned();
    };
    let mut t = match s.kind {
        InterceptKind::Request => "Request".to_owned(),
        InterceptKind::Response => match s.status {
            Some(code) => format!("Response · {code}"),
            None => "Response".to_owned(),
        },
        InterceptKind::WsToServer => "Socket message to the server".to_owned(),
        InterceptKind::WsToClient => "Socket message to the browser".to_owned(),
    };
    match v.current_loaded() {
        Some(l) if l.before.is_some() => t.push_str(" · before the edit"),
        Some(l) if l.too_large => t.push_str(" · too large to edit"),
        Some(_) if v.kept(s.id).is_some() => t.push_str(" · edit kept"),
        Some(l) if l.is_edited() => t.push_str(" · edited"),
        _ => {}
    }
    if v.current_loaded().is_some_and(|l| l.shown().pretty_shown()) {
        t.push_str(PRETTY_MARK);
    }
    // MR: the held request is already the rules' rewrite.
    match s.rewritten_by.as_slice() {
        [] => {}
        [one] => t.push_str(&format!(
            " · rule {} applied",
            crate::ui::escape::escaped_text(one)
        )),
        many => t.push_str(&format!(
            " · rules {} applied",
            crate::ui::escape::escaped_text(&many.join(", "))
        )),
    }
    t
}

/// What the row menu says of `s` and the lists do not: who sent it, when.
pub(super) fn origin_text(s: &InterceptSummary) -> String {
    format!("from {} at {}", s.client_addr, columns::clock(s.queued_at))
}

/// The message in one line for the tree: what, where it really goes (when
/// that is not the URL the client wrote), from whom, since when.
fn info_text(s: &InterceptSummary) -> String {
    let (arrow, what) = arrow_what(s);
    let what = match s.kind {
        InterceptKind::Response => format!("{what} for {}", columns::clean(&s.method)),
        _ => what,
    };
    let note = target_note(s)
        .map(|t| format!(" · to {t}"))
        .unwrap_or_default();
    format!(
        "{arrow} {what} {}{note} · {}",
        columns::clean(&s.url),
        origin_text(s)
    )
}

/// The title's mark while the pretty view is drawn.
const PRETTY_MARK: &str = " · pretty view";

/// Cells `raw  pretty` takes on a rule, one rule cell at each side.
const SWITCH_CELLS: u16 = 15;

/// As much of the warning `w` as `room` cells take, part by part: what the
/// connection does goes first, then the key that fixes it.
fn fit_warning(w: &str, room: u16) -> &str {
    let mut text = w;
    while crate::ui::width(text) > room {
        let Some((head, _)) = text.rsplit_once(" · ") else {
            break;
        };
        text = head;
    }
    text
}

/// The framing warning as a caveat (`! …`), naming `fix` (its live key)
/// when Fix Content-Length would cure it (C5). With the update on forward
/// on (`auto`) and the edit's length one it fixes, the caveat says what
/// forward will send instead (`Content-Length 5 → 12 on forward`, no `!`:
/// the framing will be right).
fn warning_text(loaded: &Loaded, fix: Option<&str>, auto: bool) -> Option<String> {
    if let (true, Some(u)) = (auto, loaded.length_update) {
        if loaded.warning.is_some() {
            return Some(format!("{} on forward", u.note()));
        }
    }
    loaded.warning.as_ref().map(|w| match fix {
        Some(k) if loaded.fixable => {
            let what = w.strip_suffix(WILL_CLOSE).unwrap_or(w);
            format!("! {what} · {k} fixes{WILL_CLOSE}")
        }
        _ => format!("! {w}"),
    })
}
