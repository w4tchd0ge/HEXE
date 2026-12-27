//! Drawing the recipe view (`transmuter-recipe.md` §1–§4, §8, §10): the
//! four panes laid out by the PL tree of the width's form, the step rows
//! with their status, nesting, fields and detail lines, the catalog (pane
//! or overlay), Input, Output with its rule states, and the view's
//! dialogs. Pure: reads state, writes the frame and hit regions, notes
//! geometry for [`RecipeView::on_layout`].

use hexe_core::ops::{ArgKind, ArgSpec, OpGroup};
use hexe_core::tree::NodeId;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget, Wrap};
use ratatui::Frame;
use serde_json::Value;

use super::cmd::{Click, DialogPart, FieldPart, RecipeCmd, StepPart};
use super::dialog::{Dialog, DialogKind};
use super::model::{self, Detail, Glyph};
use super::suggest::{Suggest, SuggestFocus, SuggestState};
use super::tree::star_key;
use super::{
    size, CatLine, Form, OutView, RecipeView, CATALOG, INPUT, OUTPUT, RECIPE, SLOT_AREA,
    SLOT_CATALOG_AREA, SLOT_INPUT, SLOT_OUTPUT, SLOT_RECIPE_AREA,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::glyphs::Glyph as Icon;
use crate::theme::Theme;
use crate::tools::layout::{LayoutTree, Node, SplitNode};
use crate::tools::tab::TabId;
use crate::tools::transmuter::actions::TransmuterCmd;
use crate::tools::{fill_marked, pane_block_marked, Orientation, RenderCx};
use crate::ui::roles::reorder;
use crate::ui::{ellipsize, width};

const fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn click(c: Click) -> Box<Action> {
    Box::new(rc(RecipeCmd::Click(c)))
}

/// The hit map with the frame's tree (ST5): a control, row or overlay is
/// placed as its node with the press it always had.
pub(super) struct Hits<'a> {
    map: &'a mut HitMap,
    nodes: &'a super::tree::Nodes,
}

impl Hits<'_> {
    /// The control a click `c` lands on, pressed.
    fn click(&mut self, r: Rect, c: Click) {
        self.at(r, c, HitTarget::Button(click(c)));
    }

    /// The control a click `c` lands on, fired on release inside it.
    fn release(&mut self, r: Rect, c: Click) {
        self.at(r, c, HitTarget::ReleaseButton(click(c)));
    }

    fn at(&mut self, r: Rect, c: Click, press: HitTarget) {
        match super::tree::Ids::click(c) {
            Some(id) => self.nodes.place_as(self.map, r, id, press),
            None => self.map.push(r, press),
        }
    }

    /// An overlay's frame: its node in the layout map, the raw `Overlay`
    /// region the app finds the open overlay by (the wheel's rule).
    fn overlay(&mut self, r: Rect, id: hexe_core::tree::NodeId) {
        self.map.place(r, id, crate::ui::roles::Part::Body);
        self.map.push(r, HitTarget::Overlay);
    }

    /// Node `id` at `r` with `press`.
    fn node(&mut self, r: Rect, id: hexe_core::tree::NodeId, press: HitTarget) {
        self.nodes.place_as(self.map, r, id, press);
    }
}

impl std::ops::Deref for Hits<'_> {
    type Target = HitMap;
    fn deref(&self) -> &HitMap {
        self.map
    }
}

impl std::ops::DerefMut for Hits<'_> {
    fn deref_mut(&mut self) -> &mut HitMap {
        self.map
    }
}

fn clamp_pct(total: u16, min: u16, pct: u32, max: u16) -> u16 {
    let want = u16::try_from(u32::from(total) * pct / 100).unwrap_or(u16::MAX);
    want.clamp(min, max).min(total)
}

/// Beside the Operations page: Recipe `clamp(34, 46 %, 70)`.
fn shelf_fit(area: Rect, axis: Orientation) -> Vec<Constraint> {
    if axis == Orientation::Rows {
        return vec![Constraint::Fill(1); 2];
    }
    vec![
        Constraint::Length(clamp_pct(area.width, 34, 46, 70)),
        Constraint::Fill(1),
    ]
}

/// 80–99: Recipe 40 columns.
fn two_fit(area: Rect, axis: Orientation) -> Vec<Constraint> {
    if axis == Orientation::Rows {
        return vec![Constraint::Fill(1); 2];
    }
    vec![
        Constraint::Length(40.min(area.width / 2)),
        Constraint::Fill(1),
    ]
}

/// The PL layout tree of a form (§1); `top` is the pane the deck shows
/// (Recipe or Input) under 80 columns.
pub(super) fn tree(form: Form, top: usize) -> LayoutTree {
    let io = |pct: &'static [u16]| {
        Node::split(SplitNode::rows(vec![Node::pane(INPUT), Node::pane(OUTPUT)]).pct(pct))
    };
    let root = match form {
        Form::Shelf => SplitNode::cols(vec![Node::pane(RECIPE), io(&[38, 62])]).fit(shelf_fit),
        Form::Two => SplitNode::cols(vec![Node::pane(RECIPE), io(&[35, 65])]).fit(two_fit),
        Form::Decks => SplitNode::rows(vec![Node::pane(top), Node::pane(OUTPUT)]).pct(&[45, 55]),
    };
    LayoutTree::new(Node::split(root)).with_ids(&["operations", "recipe", "input", "output"])
}

/// From this pane width every step shows its arguments' summary, not only
/// the selected one.
const ALL_SUMMARIES: u16 = 56;

// ---- recipe lines ---------------------------------------------------------

/// What one line of the Recipe pane is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LineKind {
    /// The recipe's description.
    Description,
    /// A step row.
    Step,
    /// Field `n` of the expanded step.
    Field(usize),
    /// The expanded step's help (or note) line.
    Help,
    /// A detail line (error, fill in, warning, refusal).
    Detail,
    /// The start of what the step made.
    Value,
    /// Where the dragged thing lands.
    Drop,
    /// `+ add step…` under the last step, while no list of operations is
    /// on screen.
    AddRow,
}

/// One line of the Recipe pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RLine {
    /// The step it is the row of.
    pub step: Option<usize>,
    /// The step it belongs to (fields, details).
    pub owner: Option<usize>,
    /// What it is.
    pub kind: LineKind,
}

/// Every line of the Recipe pane, top to bottom (the pane scrolls over
/// them).
pub(super) fn recipe_lines(v: &RecipeView) -> Vec<RLine> {
    let mut out = Vec::new();
    if v.recipe()
        .description
        .as_deref()
        .is_some_and(|d| !d.is_empty())
    {
        out.push(RLine {
            step: None,
            owner: None,
            kind: LineKind::Description,
        });
    }
    let states = v.states();
    let run = v.own_run();
    let rows = v.rows();
    let form = v.form_view();
    let gap = v.drop_line();
    let bare = |kind| RLine {
        step: None,
        owner: None,
        kind,
    };
    for (i, op) in v.recipe().operations.iter().enumerate() {
        if gap == Some(i) {
            out.push(bare(LineKind::Drop));
        }
        out.push(RLine {
            step: Some(i),
            owner: Some(i),
            kind: LineKind::Step,
        });
        if form.is_some_and(|f| f.step == i) {
            for k in 0..model::fields(v.ops(), op).len() {
                out.push(RLine {
                    step: None,
                    owner: Some(i),
                    kind: LineKind::Field(k),
                });
            }
            out.push(RLine {
                step: None,
                owner: Some(i),
                kind: LineKind::Help,
            });
        }
        let refused = v.selected() == Some(i) && v.problems().refused.iter().any(|(s, _)| *s == i);
        let closes_nothing =
            op.enabled && op.op == "merge" && rows.get(i).is_some_and(|r| r.closes_nothing);
        if states.get(i).is_some_and(|s| s.detail.is_some()) || refused || closes_nothing {
            out.push(RLine {
                step: None,
                owner: Some(i),
                kind: LineKind::Detail,
            });
        }
        if step_value(v, run, i, &states).is_some() || step_waits(v, run, i, &states).is_some() {
            out.push(RLine {
                step: None,
                owner: Some(i),
                kind: LineKind::Value,
            });
        }
    }
    let n = v.recipe().operations.len();
    if n > 0 && gap.is_some_and(|g| g >= n) {
        out.push(bare(LineKind::Drop));
    }
    if n > 0 && !v.page_on() {
        out.push(bare(LineKind::AddRow));
    }
    out
}

/// What step `i` made in `run` ([`RecipeView::own_run`]): only for a step
/// that ran, so a step that is off, a comment or one after a failure has
/// none, nor has any while there is no input to make something of.
pub(super) fn step_value<'a>(
    v: &RecipeView,
    run: Option<&'a hexe_core::recipe::RunOutput>,
    i: usize,
    states: &[model::State],
) -> Option<&'a hexe_core::recipe::StepValue> {
    let ran = states
        .get(i)
        .is_some_and(|s| matches!(s.glyph, Glyph::Ran | Glyph::Failed));
    run?.steps
        .get(i)?
        .value
        .as_ref()
        .filter(|s| ran && (s.len > 0 || !v.input_bytes().is_empty()))
}

/// What stands in for step `i`'s value while the recipe has changed and no
/// bake has answered for it (`run` is `None`): never what the step in its
/// place made before. Steps that make no bytes have none.
pub(super) fn step_waits(
    v: &RecipeView,
    run: Option<&hexe_core::recipe::RunOutput>,
    i: usize,
    states: &[model::State],
) -> Option<&'static str> {
    let runs = states.get(i).is_some_and(|s| s.glyph == Glyph::NotRun);
    let makes = v
        .recipe()
        .operations
        .get(i)
        .is_some_and(|o| !matches!(o.op.as_str(), "register" | "jump" | "jump-if" | "return"));
    v.waiting().filter(|_| run.is_none() && runs && makes)
}

// ---- drawing --------------------------------------------------------------

/// Draws the recipe view into `area` (the body under the strip row).
pub(in crate::tools::transmuter) fn render(
    v: &RecipeView,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    hits.note(index, SLOT_AREA, LayoutNote::Area(area));
    if area.width < 20 || area.height < 4 {
        return;
    }
    let geo = cx.theme.shell.geometry();
    if cx.side_page {
        super::shelf::note_page(hits, area);
    }
    let form = Form::of(area.width, cx.side_page);
    // The state's tree is this form's (its resizes kept) unless the width
    // just changed form: then the new form's default until the layout
    // feedback swaps it in.
    let fitted = if form == v.shape() {
        v.panes().fit(area, geo)
    } else {
        tree(
            form,
            if v.panes().focus() == INPUT {
                INPUT
            } else {
                RECIPE
            },
        )
        .fit(area, geo)
    };
    let modal = v.modal_open();
    // ST5: the frame's tree; every pane, row and control below is placed
    // as its node.
    let drawn = |p: usize| {
        fitted
            .rects
            .get(p)
            .is_some_and(|r| r.width >= 4 && r.height >= 2)
    };
    let shown = [drawn(CATALOG), drawn(RECIPE), drawn(INPUT), drawn(OUTPUT)];
    let nodes = super::tree::nodes(v, cx.show_focus, Some(shown));
    let hits = &mut Hits {
        map: hits,
        nodes: &nodes,
    };
    for (pane, rect) in fitted.rects.iter().enumerate() {
        if rect.width > 0 && rect.height > 0 {
            hits.nodes.place_as(
                hits.map,
                *rect,
                super::tree::Ids::pane(pane),
                HitTarget::Pane { tool: index, pane },
            );
        }
    }
    crate::tools::note_gutters(hits, index, area, &fitted.gutter_rects());
    let focus = v.panes().focus();
    for (pane, rect) in fitted.rects.iter().enumerate() {
        if rect.width < 4 || rect.height < 2 {
            continue;
        }
        let focused = cx.show_focus && !modal && pane == focus;
        match pane {
            RECIPE => draw_recipe(v, index, *rect, frame, hits, cx, focused, form),
            INPUT => draw_input(v, index, *rect, frame, hits, cx, focused, form),
            OUTPUT => draw_output(v, index, *rect, frame, hits, cx, focused),
            _ => {}
        }
    }
    fitted.draw_separators(frame.buffer_mut(), cx.theme);
    if v.picker_open() && !cx.side_page {
        draw_picker(v, index, area, &fitted.rects, frame, hits, cx);
    }
    if let Some(d) = v.dialog() {
        draw_dialog(d, area, frame, hits, cx);
    }
    if let Some(sg) = v.suggest() {
        draw_suggest(sg, v.recipe().operations.len(), area, frame, hits, cx);
    }
    draw_held(v, frame.buffer_mut(), cx.theme);
}

/// The pane chrome; returns the inner area.
fn chrome(title: &str, focused: bool, rect: Rect, frame: &mut Frame, theme: &Theme) -> Rect {
    let block = pane_block_marked(title, focused, false, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    inner
}

/// Right-aligned rule buttons: `(text, action, active)` drawn over the
/// pane's top border, right to left.
fn rule_buttons(
    rect: Rect,
    buttons: &[(String, Box<Action>, bool, &'static str)],
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    theme: &Theme,
) {
    let inset = crate::tools::RULE_END_INSET;
    let mut x = rect.right().saturating_sub(inset);
    for (text, action, active, key) in buttons.iter().rev() {
        // Padded a cell each side, so they read apart on the rule.
        let text = format!(" {text} ");
        let w = width(&text);
        if x < rect.x + w + 8 {
            break;
        }
        x -= w;
        let r = Rect::new(x, rect.y, w, 1);
        let style = if *active {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.node(
            r,
            super::tree::Ids::output_button(key),
            HitTarget::Button(action.clone()),
        );
    }
}

/// `{action.id}` placeholders with no key under `chain` become the palette
/// route (`{app.palette} › Add step…`), so an empty state never reads
/// `(unbound)` (keys rule: the palette route shows when unbound).
pub(super) fn routed(text: &str, chain: &[Context], cx: &RenderCx) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = after.find('}') else {
            out.push_str(after);
            return out;
        };
        let name = after.get(1..close).unwrap_or_default();
        let token = after.get(..=close).unwrap_or_default();
        let unbound = crate::tools::names_unbound(token, chain, &cx.labels, &cx.values);
        match Action::from_id(name) {
            Some(a) if unbound => {
                out.push_str("{app.palette} › ");
                out.push_str(a.title());
            }
            _ => out.push_str(token),
        }
        rest = after.get(close + 1..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

fn centre_lines(
    lines: &[&str],
    chain: &[Context],
    area: Rect,
    buf: &mut Buffer,
    cx: &RenderCx,
    head: Style,
) {
    let theme = cx.theme;
    let text: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let l = routed(l, chain, cx);
            let filled = fill_marked(&l, chain, &cx.labels, &cx.values);
            let style = if n == 0 {
                Style::default()
                    .fg(theme.text)
                    .add_modifier(Modifier::BOLD)
                    .patch(head)
            } else {
                theme.muted()
            };
            filled.line(style, theme)
        })
        .collect();
    let rows = u16::try_from(text.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y + top,
        height: area.height - top,
        x: area.x.saturating_add(1),
        width: area.width.saturating_sub(2),
    };
    Paragraph::new(text)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true })
        .render(body, buf);
}

// ---- Recipe ---------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_recipe(
    v: &RecipeView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    cx: &RenderCx,
    focused: bool,
    form: Form,
) {
    let theme = cx.theme;
    let n = v.recipe().operations.len();
    let mut title = format!("Recipe · {}", super::steps_word(n));
    // Decks: the other member of the slot is named in the rule.
    if form == Form::Decks {
        title.push_str(" │ Input");
    }
    let inner = chrome(&title, focused, rect, frame, theme);
    if form == Form::Decks {
        // `Input` in the rule shows Input in the slot.
        if let Some(r) = find_in_row(frame.buffer_mut(), rect, "│ Input", 2) {
            hits.click(r, Click::Show(INPUT as u8));
        }
    }
    hits.note(index, SLOT_RECIPE_AREA, LayoutNote::Area(inner));
    if inner.height == 0 || inner.width < 10 {
        return;
    }
    if n == 0 {
        let chain = v.pane_chain(RECIPE);
        centre_lines(
            match (cx.side_page, v.input_bytes().is_empty()) {
                (true, true) => super::RECIPE_EMPTY_PAGE,
                (true, false) => super::RECIPE_EMPTY_PAGE_INPUT,
                (false, true) => super::RECIPE_EMPTY,
                (false, false) => super::RECIPE_EMPTY_INPUT,
            },
            &chain,
            inner,
            frame.buffer_mut(),
            cx,
            Style::default(),
        );
        // With no list of operations on screen, the empty recipe is the way
        // to one.
        if !cx.side_page {
            hits.push(inner, HitTarget::Button(Box::new(rc(RecipeCmd::AddOp))));
        }
        // The first operation dragged in says where it lands too.
        if let Some(held) = v.in_hand().filter(|h| h.gap.is_some()) {
            let r = Rect { height: 1, ..inner };
            let text = super::WORDS.line(&v.held_title(), held, n);
            reorder::draw_line(&text, r, frame.buffer_mut(), theme);
        }
        return;
    }
    let lines = recipe_lines(v);
    let rows = v.rows();
    let states = v.states();
    let run = v.own_run();
    let form_view = v.form_view();
    let pos_w = width(&n.to_string());
    let screen_rows = inner.y..inner.bottom();
    for (y, line) in screen_rows.zip(lines.iter().skip(v.recipe_top())) {
        let r = Rect::new(inner.x, y, inner.width, 1);
        match line.kind {
            LineKind::Description => {
                let d = v.recipe().description.as_deref().unwrap_or("");
                let t = ellipsize(&format!(" {}", one_line(d)), inner.width);
                frame.render_widget(Paragraph::new(Span::styled(t, theme.muted())), r);
                hits.click(r, Click::Description);
            }
            LineKind::Step => {
                let i = line.step.unwrap_or(0);
                draw_step(
                    v, index, i, r, pos_w, &rows, &states, focused, frame, hits, theme,
                );
            }
            LineKind::Field(k) => {
                if let (Some(i), Some(f)) = (line.owner, form_view) {
                    let indent = title_col(pos_w, rows.get(i).map_or(0, |r| r.depth));
                    draw_field(v, i, k, f, r, indent, frame, hits, theme);
                }
            }
            LineKind::Help => {
                if let (Some(i), Some(f)) = (line.owner, form_view) {
                    let indent = title_col(pos_w, rows.get(i).map_or(0, |r| r.depth));
                    let x = r.x + indent;
                    let w = r.width.saturating_sub(indent);
                    let (text, style) = match f.note {
                        Some(n) => (n.to_owned(), Style::default().fg(theme.warn)),
                        None => {
                            // What the focused path field's last Tab found,
                            // until the next edit (rule 12, as in Jobs).
                            let found = if f.focused {
                                f.input
                                    .and_then(|input| f.complete.and_then(|c| c.note(input.text())))
                            } else {
                                None
                            };
                            match found {
                                Some(n) => (n.line(w), theme.muted()),
                                None => (field_help(v, i, f.field), theme.muted()),
                            }
                        }
                    };
                    frame.render_widget(
                        Paragraph::new(Span::styled(ellipsize(&text, w), style)),
                        Rect::new(x, y, w, 1),
                    );
                }
            }
            LineKind::Value => {
                let Some(i) = line.owner else { continue };
                let indent = title_col(pos_w, rows.get(i).map_or(0, |r| r.depth));
                let vr = Rect {
                    x: r.x + indent.min(r.width),
                    width: r.width.saturating_sub(indent + 1),
                    ..r
                };
                if let Some(wait) = step_waits(v, run, i, &states) {
                    let text = ellipsize(&format!("→ {wait}"), vr.width);
                    Line::styled(text, theme.muted()).render(vr, frame.buffer_mut());
                } else if let Some(value) = step_value(v, run, i, &states) {
                    let stale = states.get(i).is_some_and(|s| s.stale);
                    let branch = v.value_branch(&rows, i, value);
                    draw_value(branch, stale, value, vr, frame.buffer_mut(), theme);
                    // The whole row, so the cells before the value are the
                    // step's too.
                    hits.release(
                        r,
                        Click::Step {
                            step: u16::try_from(i).unwrap_or(u16::MAX),
                            part: StepPart::Value,
                        },
                    );
                }
            }
            LineKind::Drop => {
                if let Some(held) = v.in_hand() {
                    let text = super::WORDS.line(&v.held_title(), held, n);
                    reorder::draw_line(&text, r, frame.buffer_mut(), theme);
                }
            }
            LineKind::AddRow => {
                let ar = Rect::new(r.x + 1, r.y, 14.min(r.width.saturating_sub(1)), 1);
                Line::from(vec![
                    Span::styled("+ ", Style::default().fg(theme.accent)),
                    Span::styled("add step…", theme.muted()),
                ])
                .render(ar, frame.buffer_mut());
                hits.node(
                    ar,
                    super::tree::Ids::add_step(),
                    HitTarget::Button(Box::new(rc(RecipeCmd::AddOp))),
                );
            }
            LineKind::Detail => {
                if let Some(i) = line.owner {
                    let indent = title_col(pos_w, rows.get(i).map_or(0, |r| r.depth));
                    let (text, style) = detail_text(v, i, &rows, &states, theme);
                    let x = r.x + indent;
                    let w = r.width.saturating_sub(indent);
                    let dr = Rect::new(x, y, w, 1);
                    frame.render_widget(
                        Paragraph::new(Span::styled(ellipsize(&text, w), style)),
                        dr,
                    );
                    hits.release(
                        dr,
                        Click::Step {
                            step: u16::try_from(i).unwrap_or(u16::MAX),
                            part: StepPart::Problem,
                        },
                    );
                }
            }
        }
    }
}

/// `→ {"user":"demo"…`: the start of what a step made, in one row. A
/// step inside a block says which branch's it is (`2 of 3 ·`, `branch`
/// 0-based), one made from the input before that it is `old` (without
/// colours the dimming does not show). A click shows the whole value in
/// Output (the step's preview).
fn draw_value(
    branch: Option<(u32, u32)>,
    stale: bool,
    value: &hexe_core::recipe::StepValue,
    r: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    let mut spans = vec![Span::styled("→ ", theme.muted())];
    if stale {
        spans.push(Span::styled("old · ", theme.muted()));
    }
    if let Some((b, total)) = branch {
        let text = format!("{} of {total} · ", b.saturating_add(1));
        spans.push(Span::styled(text, theme.muted()));
    }
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    if value.len == 0 {
        spans.push(Span::styled("(empty)", theme.muted()));
    } else {
        let style = if stale {
            Style::default().fg(theme.text_disabled)
        } else {
            Style::default().fg(theme.text)
        };
        spans.extend(crate::ui::escape::value_line(
            &value.head,
            value.len,
            style,
            theme,
            r.width.saturating_sub(used),
        ));
    }
    Line::from(spans).render(r, buf);
}

/// Where `needle` was drawn on the first row of `rect` (the rule), less its
/// first `skip` characters: the cells a click on the named deck member
/// takes.
fn find_in_row(
    buf: &ratatui::buffer::Buffer,
    rect: Rect,
    needle: &str,
    skip: usize,
) -> Option<Rect> {
    let cells: Vec<(u16, String)> = (rect.x..rect.right())
        .map(|x| {
            let sym = buf.cell((x, rect.y)).map_or("", |c| c.symbol());
            (x, sym.to_owned())
        })
        .collect();
    let want: Vec<String> = needle.chars().map(|c| c.to_string()).collect();
    let at = cells
        .windows(want.len())
        .position(|w| w.iter().zip(&want).all(|((_, a), b)| a == b))?;
    let (x, _) = cells.get(at + skip)?;
    let w = u16::try_from(want.len().saturating_sub(skip)).ok()?;
    Some(Rect::new(*x, rect.y, w, 1))
}

/// Cells before a step's title: marker, grip, position, switch, status,
/// nesting.
fn title_col(pos_w: u16, depth: usize) -> u16 {
    // `▸≡ 12 [x] ✓ ` then `│ ` per level.
    2 + 1 + pos_w + 1 + 4 + 2 + u16::try_from(depth * 2).unwrap_or(u16::MAX)
}

fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_step(
    v: &RecipeView,
    index: TabId,
    i: usize,
    r: Rect,
    pos_w: u16,
    rows: &[model::Row],
    states: &[model::State],
    focused: bool,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    theme: &Theme,
) {
    let Some(row) = rows.get(i) else { return };
    let Some(op) = v.recipe().operations.get(i) else {
        return;
    };
    let st = states.get(i);
    let selected = v.selected() == Some(i);
    let step = u16::try_from(i).unwrap_or(u16::MAX);
    hits.node(
        r,
        super::tree::Ids::step(i),
        HitTarget::Row {
            tool: index,
            pane: RECIPE,
            row: i as u64,
        },
    );
    // A step in the air is dimmed where it was, and struck out while
    // letting go would take it out.
    let lifted = v.lifted(i);
    let leaving = lifted == Some(false);
    let base = if selected && lifted.is_none() {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let buf = frame.buffer_mut();
    buf.set_style(r, base);
    let mut x = r.x;
    let put = |buf: &mut ratatui::buffer::Buffer, x: &mut u16, s: &str, style: Style| {
        let w = width(s).min(r.right().saturating_sub(*x));
        if w == 0 {
            return Rect::default();
        }
        buf.set_stringn(*x, r.y, s, usize::from(w), base.patch(style));
        let at = Rect::new(*x, r.y, w, 1);
        *x += w;
        at
    };
    let marker = if selected {
        Style::default()
            .fg(if focused {
                theme.accent
            } else {
                theme.text_muted
            })
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    put(buf, &mut x, if selected { "▸" } else { " " }, marker);
    let grip = put(buf, &mut x, "≡", Style::default().fg(theme.border));
    put(buf, &mut x, " ", Style::default());
    let previewed = v.preview().is_some_and(|p| p.step == i);
    let pos_style = if previewed {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.muted()
    };
    let pos = format!("{:>w$}", i + 1, w = usize::from(pos_w));
    put(buf, &mut x, &pos, pos_style);
    put(buf, &mut x, " ", Style::default());
    let switch = put(
        buf,
        &mut x,
        if op.enabled { "[x]" } else { "[ ]" },
        Style::default().fg(theme.key),
    );
    put(buf, &mut x, " ", Style::default());
    let glyph = st.map_or(Glyph::Note, |s| s.glyph);
    let stale = st.is_some_and(|s| s.stale);
    let gstyle = if stale {
        Style::default().fg(theme.text_disabled)
    } else {
        match glyph {
            Glyph::Ran => Style::default().fg(theme.ok),
            Glyph::Failed => Style::default().fg(theme.danger),
            Glyph::NeedsInput => Style::default().fg(theme.warn),
            Glyph::Off => Style::default().fg(theme.text_disabled),
            _ => theme.muted(),
        }
    };
    put(buf, &mut x, glyph.cell(), gstyle);
    put(buf, &mut x, " ", Style::default());
    for _ in 0..row.depth {
        put(buf, &mut x, "│ ", Style::default().fg(theme.border));
    }
    for _ in 0..row.closes {
        put(buf, &mut x, "└", Style::default().fg(theme.border));
    }
    if row.closes > 0 {
        put(buf, &mut x, " ", Style::default());
    }
    // Right side: meta, then the delete cell, then a space.
    let meta = st.map(|s| s.meta.clone()).unwrap_or_default();
    let meta = if op.op == "merge" && row.closes > 1 {
        format!("closes {}", row.closes)
    } else {
        meta
    };
    let refused = v.problems().refused.iter().any(|(s, _)| *s == i);
    let meta = match lifted {
        Some(true) => "moving".to_owned(),
        Some(false) => "✕ let go to take it out".to_owned(),
        None => meta,
    };
    let right_text = format!("{}{}", if refused { "⊘ " } else { "" }, meta);
    let right_w = width(&right_text) + 3;
    let title_room = r.right().saturating_sub(x).saturating_sub(right_w);
    let title_x = x;
    let mut title = String::new();
    if let Some(p) = &row.plugin {
        title.push_str(&format!("{} {p} ", crate::tools::plugin_tab::marker(theme)));
    }
    title.push_str(&row.title);
    let tstyle = if leaving {
        Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::CROSSED_OUT)
    } else if lifted.is_some() || !op.enabled || stale {
        Style::default().fg(theme.text_disabled)
    } else if row.comment {
        theme.muted()
    } else if glyph == Glyph::Failed {
        Style::default().fg(theme.danger)
    } else {
        Style::default().fg(theme.text)
    };
    // Every row's arguments where the pane has room for them.
    let summary_shown = (r.width >= ALL_SUMMARIES || selected) && !row.summary.is_empty();
    let tt = ellipsize(&title, title_room.max(6).min(title_room));
    let tw = width(&tt);
    buf.set_stringn(x, r.y, &tt, usize::from(tw), base.patch(tstyle));
    x += tw;
    if summary_shown {
        let room = title_room.saturating_sub(tw + 3);
        if room > 3 {
            let mut s = row.summary.clone();
            // Secrets are masked in summaries already (core).
            s = one_line(&s);
            let st = ellipsize(&s, room);
            buf.set_stringn(
                x + 2,
                r.y,
                &st,
                usize::from(width(&st)),
                base.patch(theme.muted()),
            );
        }
    }
    let title_hit = Rect::new(title_x, r.y, tw.max(1), 1);
    let rx = r.right().saturating_sub(right_w);
    if width(&right_text) > 0 {
        buf.set_stringn(
            rx,
            r.y,
            &right_text,
            usize::from(width(&right_text)),
            base.patch(if leaving {
                Style::default().fg(theme.danger)
            } else {
                theme.muted()
            }),
        );
    }
    let meta_hit = Rect::new(rx, r.y, width(&right_text).max(1), 1);
    let del = Rect::new(r.right().saturating_sub(2), r.y, 1, 1);
    let deletable = selected && lifted.is_none();
    if deletable {
        buf.set_stringn(del.x, del.y, "✕", 1, base.patch(theme.muted()));
    }
    // Hit order: the row, then its controls (the last pushed wins). They
    // fire on release, so a drag can start on any of them.
    let b = |part| Click::Step { step, part };
    hits.click(grip, b(StepPart::Grip));
    hits.release(switch, b(StepPart::Switch));
    hits.release(title_hit, b(StepPart::Title));
    hits.release(meta_hit, b(StepPart::Problem));
    if deletable {
        hits.release(
            del,
            Click::Step {
                step,
                part: StepPart::Delete,
            },
        );
    }
}

fn detail_text(
    v: &RecipeView,
    i: usize,
    rows: &[model::Row],
    states: &[model::State],
    theme: &Theme,
) -> (String, Style) {
    if let Some(d) = states.get(i).and_then(|s| s.detail.as_ref()) {
        let style = match d {
            Detail::Error(_) => Style::default().fg(theme.danger),
            Detail::FillIn(_) | Detail::Warn(_) => Style::default().fg(theme.warn),
        };
        return (d.text(), style);
    }
    if rows.get(i).is_some_and(|r| r.closes_nothing) {
        return (
            "! closes nothing".to_owned(),
            Style::default().fg(theme.warn),
        );
    }
    if let Some((_, why)) = v.problems().refused.iter().find(|(s, _)| *s == i) {
        return (format!("⊘ {why}"), theme.muted());
    }
    (String::new(), Style::default())
}

fn field_help(v: &RecipeView, step: usize, field: usize) -> String {
    let Some(op) = v.recipe().operations.get(step) else {
        return String::new();
    };
    let Some((spec, value)) = model::fields(v.ops(), op).into_iter().nth(field) else {
        return String::new();
    };
    if let Some(hint) = value
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get(hexe_core::ops::SECRET_PLACEHOLDER))
        .and_then(Value::as_str)
    {
        return hint.to_owned();
    }
    if let Some((_, s)) = model::source_of(value.as_ref()) {
        if let Some(r) = live_register(s) {
            return format!("{r} · checked when run");
        }
    }
    spec.help.to_owned()
}

/// The first unescaped `$R<n>` in `s`.
fn live_register(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 2 < b.len() {
        if b[i] == b'$' && b[i + 1] == b'R' && b[i + 2].is_ascii_digit() {
            let slashes = b[..i].iter().rev().take_while(|c| **c == b'\\').count();
            if slashes % 2 == 0 {
                let end = b[i + 2..]
                    .iter()
                    .take(2)
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                return s.get(i..i + 2 + end).map(str::to_owned);
            }
        }
        i += 1;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn draw_field(
    v: &RecipeView,
    step: usize,
    k: usize,
    f: super::FormView<'_>,
    r: Rect,
    indent: u16,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    theme: &Theme,
) {
    let Some(op) = v.recipe().operations.get(step) else {
        return;
    };
    let fields = model::fields(v.ops(), op);
    let Some((spec, value)) = fields.get(k).cloned() else {
        return;
    };
    // At most a third of the row, so the value and its buttons stay on
    // screen at 80 columns (QA-TX8-T3).
    let label_w = fields
        .iter()
        .map(|(s, _)| width(s.label).min(15))
        .max()
        .unwrap_or(0)
        .min(r.width.saturating_sub(indent) / 3);
    let s16 = u16::try_from(step).unwrap_or(u16::MAX);
    let k8 = u8::try_from(k).unwrap_or(u8::MAX);
    let part = |p| Click::Field {
        step: s16,
        field: k8,
        part: p,
    };
    let focused = f.focused && f.field == k;
    let mut x = r.x + indent;
    let buf = frame.buffer_mut();
    let label = ellipsize(spec.label, label_w);
    buf.set_stringn(
        x,
        r.y,
        format!("{label:<w$}", w = usize::from(label_w)),
        usize::from(label_w),
        if focused {
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        },
    );
    x += label_w + 2;
    let end = r.right().saturating_sub(1);
    let band = Style::default().bg(theme.surface).fg(theme.text);
    let placeholder = value
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key(hexe_core::ops::SECRET_PLACEHOLDER));
    let missing = value.is_none() && spec.required;
    let put = |buf: &mut ratatui::buffer::Buffer, x: &mut u16, s: &str, style: Style| {
        let w = width(s).min(end.saturating_sub(*x));
        if w == 0 {
            return Rect::default();
        }
        buf.set_stringn(*x, r.y, s, usize::from(w), style);
        let at = Rect::new(*x, r.y, w, 1);
        *x += w;
        at
    };
    match spec.kind {
        ArgKind::Bool { default } => {
            let on = value.as_ref().and_then(Value::as_bool).unwrap_or(default);
            let at = put(
                buf,
                &mut x,
                if on { "[x]" } else { "[ ]" },
                Style::default().fg(theme.key),
            );
            hits.click(at, part(FieldPart::Value));
        }
        ArgKind::Choice { .. } => {
            let text = model::value_text(&spec, value.as_ref());
            let a = put(buf, &mut x, "‹ ", theme.muted());
            hits.click(a, part(FieldPart::Prev));
            let b = put(buf, &mut x, &text, band);
            hits.click(b, part(FieldPart::Value));
            let c = put(buf, &mut x, " ›", theme.muted());
            hits.click(c, part(FieldPart::Next));
            // Where it is among them (UX TX-T8 U9): `3 of 6`.
            if let ArgKind::Choice { choices, default } = spec.kind {
                let now = value.as_ref().and_then(Value::as_str).unwrap_or(default);
                if let Some(i) = choices.iter().position(|c| c.value == now) {
                    // Whole or not at all: a cut count would misread.
                    let place = format!(" {} of {}", i + 1, choices.len());
                    if width(&place) <= end.saturating_sub(x) {
                        put(buf, &mut x, &place, theme.muted());
                    }
                }
            }
        }
        _ => {
            // Bytes and Toggle: the format / option chip first, unless the
            // value would be left too few cells (the format stays
            // `arg_format`).
            let reserve = if spec.secret && value.is_some() && !placeholder {
                7
            } else {
                0
            } + if spec.random_len.is_some() { 7 } else { 0 };
            if let ArgKind::Bytes {
                formats,
                default_format,
                ..
            } = spec.kind
            {
                // A withheld secret is in no format yet (QA-TX8-T10).
                let fmt = if placeholder {
                    default_format.name()
                } else {
                    model::source_of(value.as_ref())
                        .and_then(|(k, _)| k)
                        .unwrap_or(default_format.name())
                };
                let chip = if formats.len() > 1 {
                    format!("{fmt} ▾ ")
                } else {
                    format!("{fmt} ")
                };
                // The chip stays while the value keeps 4 cells (a secret's
                // format is never changed blind, QA-TX8-T3).
                let chip_fits =
                    end.saturating_sub(x).saturating_sub(reserve) >= width(&chip).saturating_add(4);
                if chip_fits {
                    let at = put(buf, &mut x, &chip, theme.muted());
                    if formats.len() > 1 {
                        hits.click(at, part(FieldPart::Format));
                    }
                }
            }
            if let ArgKind::Toggle { default_option, .. } = spec.kind {
                let opt = model::source_of(value.as_ref())
                    .and_then(|(k, _)| k)
                    .unwrap_or(default_option);
                let at = put(buf, &mut x, &format!("{opt} ▾ "), theme.muted());
                hits.click(at, part(FieldPart::Format));
            }
            let room = end.saturating_sub(x).saturating_sub(reserve);
            let room = room.clamp(3, 40);
            let (text, style, caret) = if focused && f.input.is_some() {
                let input = f.input.unwrap_or_else(|| unreachable_input());
                if placeholder && input.text().is_empty() {
                    // Withheld: say so until a value is typed (QA-TX8-T10).
                    (
                        "withheld · fill in".to_owned(),
                        Style::default()
                            .fg(theme.warn)
                            .add_modifier(Modifier::ITALIC),
                        Some(0),
                    )
                } else if f.masked {
                    let n = input.text().chars().count();
                    let dots = "•".repeat(n);
                    let c = u16::try_from(n).unwrap_or(0).min(room.saturating_sub(1));
                    (dots, band, Some(c))
                } else {
                    let view = input.view(room);
                    (view.shown, band, Some(view.caret))
                }
            } else if placeholder {
                (
                    "withheld · fill in".to_owned(),
                    Style::default()
                        .fg(theme.warn)
                        .add_modifier(Modifier::ITALIC),
                    None,
                )
            } else if missing {
                (
                    "fill in".to_owned(),
                    Style::default()
                        .fg(theme.warn)
                        .add_modifier(Modifier::ITALIC),
                    None,
                )
            } else if spec.secret && !f.revealed {
                ("••••••••".to_owned(), band, None)
            } else {
                (model::value_text(&spec, value.as_ref()), band, None)
            };
            let shown = ellipsize(&text, room);
            let padded = format!(
                "{shown:<w$}",
                w = usize::from(room.min(end.saturating_sub(x)))
            );
            let at = put(buf, &mut x, &padded, style);
            hits.click(at, part(FieldPart::Value));
            if let Some(c) = caret {
                frame.set_cursor_position((at.x + c.min(at.width.saturating_sub(1)), r.y));
            }
            let buf = frame.buffer_mut();
            if let ArgKind::Int { min, max, .. } = spec.kind {
                let range = format!(
                    "  {}–{}",
                    model::thousands(u64::try_from(min).unwrap_or(0)),
                    model::thousands(u64::try_from(max).unwrap_or(u64::MAX))
                );
                put(buf, &mut x, &range, theme.muted());
            }
            // Nothing to reveal before the secret has a value (UX TX-T8 U14).
            if spec.secret && value.is_some() && !placeholder {
                put(buf, &mut x, " ", Style::default());
                let at = put(
                    buf,
                    &mut x,
                    if f.revealed { "hide" } else { "reveal" },
                    Style::default().fg(theme.accent),
                );
                hits.click(at, part(FieldPart::Reveal));
            }
            if spec.random_len.is_some() {
                put(buf, &mut x, " ", Style::default());
                let at = put(buf, &mut x, "random", Style::default().fg(theme.accent));
                hits.click(at, part(FieldPart::Random));
            }
        }
    }
}

/// Never called: the branch above checked `f.input.is_some()`. Kept so the
/// renderer has no panicking unwrap.
fn unreachable_input() -> &'static crate::tools::recast::input::LineInput {
    static EMPTY: std::sync::LazyLock<crate::tools::recast::input::LineInput> =
        std::sync::LazyLock::new(crate::tools::recast::input::LineInput::default);
    &EMPTY
}

// ---- Operations -----------------------------------------------------------

/// `Operations · 146`, or `Operations · 3 of 146` for a search.
pub(super) fn catalog_title(v: &RecipeView, name: &str) -> String {
    let total = v.ops().len();
    if v.catalog_query().text().trim().is_empty() {
        return format!("{name} · {total}");
    }
    let shown = v
        .catalog_lines()
        .iter()
        .filter(|l| matches!(l, CatLine::Op { .. }))
        .count();
    format!("{name} · {shown} of {total}")
}

/// Where the catalog stands: what differs between the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Skin {
    /// The left bar's page: narrow, and operations are dragged from it.
    Page,
    /// The picker over the view.
    Picker,
}

/// The catalog's surroundings for one frame.
pub(super) struct Catalog<'a> {
    /// The Transmuter's tab.
    pub tool: TabId,
    /// The catalog's node.
    pub base: NodeId,
    /// Whether the frame's tree holds a node (a row scrolled in since the
    /// tree was built is pressed without one).
    pub has: &'a dyn Fn(NodeId) -> bool,
    /// Where it stands.
    pub skin: Skin,
    /// It has the keys.
    pub focused: bool,
}

/// The catalog inside `inner`: the search line, the list, the footer. The
/// caret's cell while the catalog has the keys.
pub(super) fn draw_catalog_body(
    v: &RecipeView,
    c: &Catalog<'_>,
    inner: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<Position> {
    let theme = cx.theme;
    if inner.height < 2 || inner.width < 8 {
        return None;
    }
    // Search line.
    let q = v.catalog_query();
    let view = q.view(inner.width.saturating_sub(3));
    let hint = view.shown.is_empty() && !c.focused;
    Line::from(vec![
        Span::styled(" › ", Style::default().fg(theme.accent)),
        if hint {
            Span::styled("search", theme.muted())
        } else {
            Span::styled(view.shown.clone(), Style::default().fg(theme.text))
        },
    ])
    .render(Rect { height: 1, ..inner }, buf);
    let caret = c
        .focused
        .then(|| Position::new(inner.x + 3 + view.caret, inner.y));
    // The page has a row of air between the search and the list.
    let gap = u16::from(c.skin == Skin::Page && inner.height >= 12);
    // The footer gives way so the list keeps four rows: the key row goes
    // first, then the arguments row (UX TX-T8 U2). The page's is the title
    // and the help on two rows, from a list of ten.
    let room = inner.height.saturating_sub(1 + gap);
    let footer_h: u16 = match c.skin {
        _ if v.catalog_help() => 7.min(room.saturating_sub(4)),
        Skin::Page if room >= 14 => 4,
        Skin::Page => 0,
        Skin::Picker if room >= 8 => 4,
        Skin::Picker if room >= 7 => 3,
        Skin::Picker => 2.min(room.saturating_sub(4)),
    };
    let list = Rect {
        y: inner.y + 1 + gap,
        height: inner.height.saturating_sub(1 + gap + footer_h),
        ..inner
    };
    hits.note(c.tool, SLOT_CATALOG_AREA, LayoutNote::Area(list));
    let lines = v.catalog_lines();
    let has_query = !q.text().trim().is_empty();
    if !lines.iter().any(|l| matches!(l, CatLine::Op { .. })) {
        let head = format!("No operation matches \"{}\"", q.text().trim());
        let words = [
            head.as_str(),
            "Backspace edits the search",
            "Names, ids and keywords are searched",
        ];
        centre_lines(&words, &[], list, buf, cx, Style::default());
    }
    // The state keeps the highlight on screen (a key move, a search); a
    // wheel scroll is drawn as it is.
    let h = usize::from(list.height.max(1));
    let top = v.catalog_top().min(lines.len().saturating_sub(1));
    let mut op_index = lines
        .iter()
        .take(top)
        .filter(|l| matches!(l, CatLine::Op { .. }))
        .count();
    let favourites = v.favourite_rows();
    for (n, l) in lines.iter().skip(top).take(h).enumerate() {
        let y = list.y + u16::try_from(n).unwrap_or(0);
        let r = Rect::new(list.x, y, list.width, 1);
        match l {
            CatLine::Heading(g, count) => heading(g.title(), *count, r, buf, theme),
            CatLine::Favourites(count) => heading("Favourites", *count, r, buf, theme),
            CatLine::Op {
                entry,
                matched,
                alias,
            } => {
                let row = OpRow {
                    entry,
                    matched,
                    alias: alias.as_deref(),
                    index: op_index,
                    in_favourites: op_index < favourites,
                    has_query,
                };
                draw_op_row(v, c, &row, r, buf, hits, theme);
                op_index += 1;
            }
        }
    }
    if footer_h > 0 {
        let foot = Rect::new(inner.x, list.bottom(), inner.width, footer_h);
        draw_catalog_foot(v, c.skin, foot, buf, cx);
    }
    caret
}

/// A muted section heading with its count at the right.
fn heading(name: &str, count: usize, r: Rect, buf: &mut Buffer, theme: &Theme) {
    let c = count.to_string();
    let pad = usize::from(r.width.saturating_sub(width(name) + width(&c) + 2));
    Span::styled(
        format!(" {name}{}{c} ", " ".repeat(pad)),
        theme.muted().add_modifier(Modifier::BOLD),
    )
    .render(r, buf);
}

/// One operation of the catalog.
struct OpRow<'a> {
    entry: &'a hexe_core::ops::CatalogEntry,
    matched: &'a [usize],
    alias: Option<&'a str>,
    /// Its index among the operations listed.
    index: usize,
    in_favourites: bool,
    has_query: bool,
}

/// Draws one operation: its title, what matched, its tags, and the star
/// (lit on a favourite, offered on the highlighted row).
fn draw_op_row(
    v: &RecipeView,
    c: &Catalog<'_>,
    row: &OpRow<'_>,
    r: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let entry = row.entry;
    let selected = row.index == v.catalog_sel();
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    buf.set_style(r, base);
    let favourite = v.is_favourite(&entry.id);
    let star = if favourite {
        theme.glyphs.glyph(Icon::Favourite)
    } else if selected {
        theme.glyphs.glyph(Icon::FavouriteOff)
    } else {
        ""
    };
    // The star's cells stay free on every row, so a title is cut in one
    // place whatever is lit.
    let star_w = 3u16.min(r.width);
    let room = r.width - star_w;
    let mut spans = vec![Span::styled(
        if selected { "▸ " } else { "  " },
        base.patch(
            Style::default()
                .fg(if c.focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .add_modifier(Modifier::BOLD),
        ),
    )];
    for (ci, ch) in ellipsize(&entry.title, room.saturating_sub(2))
        .chars()
        .enumerate()
    {
        let st = if row.matched.contains(&ci) {
            base.patch(
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            base
        };
        spans.push(Span::styled(ch.to_string(), st));
    }
    if let Some(a) = row.alias {
        spans.push(Span::styled(format!(" = {a}"), base.patch(theme.muted())));
    }
    if entry.plugin {
        let pid = hexe_core::ops::plugin_of(&entry.id).unwrap_or("");
        let mark = crate::tools::plugin_tab::marker(theme);
        spans.push(Span::styled(
            format!(" {mark} {pid}"),
            base.patch(theme.muted()),
        ));
    }
    let tags = v.tags(entry).join(" ");
    let group = if (row.has_query || entry.plugin) && c.skin == Skin::Picker {
        entry.group.title().to_owned()
    } else {
        String::new()
    };
    let right = [tags, group]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("  ");
    let left_w: u16 = spans.iter().map(|s| width(&s.content)).sum();
    let rw = width(&right);
    if rw > 0 && left_w + rw + 1 < room {
        let pad = room - left_w - rw;
        spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
        spans.push(Span::styled(right, base.patch(theme.muted())));
    }
    Line::from(spans).render(Rect { width: room, ..r }, buf);
    // A click on the row the last click highlighted adds it when the
    // button goes up: a press that turns into a drag must not add it too.
    let op = super::cmd::add_for(entry);
    let press = match op {
        Some(op) if selected && v.clicked_row() == Some(row.index) => {
            HitTarget::ReleaseButton(click(Click::Pick(op)))
        }
        _ => HitTarget::Row {
            tool: c.tool,
            pane: CATALOG,
            row: row.index as u64,
        },
    };
    let id = super::tree::row_id(c.base, &entry.id, row.in_favourites);
    put_node(hits, c, r, id, press);
    if let (false, Some(op)) = (star.is_empty(), op) {
        let sr = Rect::new(r.x + room, r.y, star_w, 1);
        let style = if favourite {
            Style::default().fg(theme.text)
        } else {
            theme.muted()
        };
        buf.set_stringn(sr.x + 1, sr.y, star, 1, base.patch(style));
        let press = HitTarget::Button(click(Click::Fav(op)));
        put_node(hits, c, sr, id.child(&star_key()), press);
    }
}

/// `r` as node `id` with `press`, or the press alone without the node.
fn put_node(hits: &mut HitMap, c: &Catalog<'_>, r: Rect, id: NodeId, press: HitTarget) {
    if (c.has)(id) {
        hits.place_node(r, id, crate::ui::roles::Part::Body, Some(press));
    } else {
        hits.push(r, press);
    }
}

/// The highlighted operation in words, under a rule.
fn draw_catalog_foot(v: &RecipeView, skin: Skin, fr: Rect, buf: &mut Buffer, cx: &RenderCx) {
    let theme = cx.theme;
    let rule = "─".repeat(usize::from(fr.width.saturating_sub(2)));
    Span::styled(format!(" {rule}"), Style::default().fg(theme.border))
        .render(Rect { height: 1, ..fr }, buf);
    let Some(e) = v.catalog_selected() else {
        return;
    };
    let body = Rect {
        y: fr.y + 1,
        height: fr.height - 1,
        ..fr
    };
    let cut = body.width.saturating_sub(1);
    let inside = |rows: u16| Rect {
        x: body.x + 1,
        y: body.y + rows.min(body.height),
        width: body.width.saturating_sub(2),
        height: body.height.saturating_sub(rows),
    };
    let words = match skin {
        Skin::Page => e.title.clone(),
        Skin::Picker => format!("{} · {}", e.title, e.help),
    };
    let head = Line::from(Span::styled(
        format!(" {}", ellipsize(&words, cut)),
        Style::default().fg(theme.text),
    ));
    let para = |text: &str, buf: &mut Buffer| {
        Paragraph::new(Span::styled(text.to_owned(), theme.muted()))
            .wrap(Wrap { trim: true })
            .render(inside(1), buf);
    };
    if v.catalog_help() {
        let def = v.ops().lookup(&e.id);
        let desc = def.as_ref().map_or("", |d| d.meta().description);
        head.render(Rect { height: 1, ..body }, buf);
        para(desc, buf);
        return;
    }
    if skin == Skin::Page {
        head.render(Rect { height: 1, ..body }, buf);
        para(&e.help, buf);
        return;
    }
    let args = Line::from(Span::styled(
        format!(" {}", ellipsize(&args_line(v, &e.id), cut)),
        theme.muted(),
    ));
    let chain = v.pane_chain(CATALOG);
    let keys = routed(
        "{nav.confirm} add · {transmuter.recipe.op_help} details · {nav.cancel} close",
        &chain,
        cx,
    );
    let keys = keys
        .split(" · ")
        .filter(|p| !p.contains("{app.palette}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let key = fill_marked(&keys, &chain, &cx.labels, &cx.values);
    let mut l = key.line(theme.muted(), theme);
    l.spans.insert(0, Span::raw(" "));
    let rows: Vec<Line> = [head, args, l]
        .into_iter()
        .take(usize::from(body.height))
        .collect();
    Paragraph::new(rows).render(body, buf);
}

/// The dragged thing at the pointer, where no drop line says it.
pub(super) fn draw_held(v: &RecipeView, buf: &mut Buffer, theme: &Theme) {
    if let Some(held) = v.in_hand() {
        reorder::draw_chip(&v.held_title(), held, super::WORDS, buf, theme);
    }
}

/// `key ? · hash ‹ sha256 ›`: an operation's arguments with defaults.
fn args_line(v: &RecipeView, id: &str) -> String {
    let Some(def) = v.ops().lookup(id) else {
        return String::new();
    };
    def.meta()
        .args
        .iter()
        .map(|a| arg_default(a))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn arg_default(a: &ArgSpec<'_>) -> String {
    // The form's words, never the recipe file's keys (UX TX-T8 U4).
    let key = a.label.to_lowercase();
    let key = key.as_str();
    if a.required {
        return format!("{key} ?");
    }
    if a.secret {
        return format!("{key} secret");
    }
    match a.kind {
        ArgKind::Choice { choices, default } => {
            let label = choices
                .iter()
                .find(|c| c.value == default)
                .map_or(default, |c| c.label);
            format!("{key} ‹ {label} ›")
        }
        ArgKind::Bool { default } => format!("{key} {}", if default { "on" } else { "off" }),
        ArgKind::Int { default, .. } => format!("{key} {default}"),
        ArgKind::Text { default, .. }
        | ArgKind::Bytes { default, .. }
        | ArgKind::Toggle { default, .. } => {
            if default.is_empty() {
                key.to_owned()
            } else {
                format!("{key} {}", one_line(default))
            }
        }
        // The PC2 kinds: named, no default shown (the form cannot edit
        // them yet).
        ArgKind::Float { .. }
        | ArgKind::Path { .. }
        | ArgKind::List { .. }
        | ArgKind::Map { .. } => key.to_owned(),
    }
}

/// The picker overlay (A < 100): over the Recipe column at full body
/// height, or full width under 80.
fn draw_picker(
    v: &RecipeView,
    index: TabId,
    area: Rect,
    rects: &[Rect],
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.push(area, HitTarget::Backdrop);
    let column = rects.get(RECIPE).copied().unwrap_or(area);
    let r = if Form::of(area.width, false) == Form::Decks || column.width < 30 {
        area
    } else {
        Rect {
            x: column.x,
            width: column.width.max(40).min(area.width),
            y: area.y,
            height: area.height,
        }
    };
    let title = format!(" {} ", catalog_title(v, "Add operation"));
    frame.render_widget(Clear, r);
    let block = ratatui::widgets::Block::bordered()
        .border_type(ratatui::widgets::BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            title,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(r);
    frame.render_widget(block, r);
    hits.overlay(r, super::tree::Ids::catalog());
    let nodes = hits.nodes;
    let caret = draw_catalog_body(
        v,
        &Catalog {
            tool: index,
            base: super::tree::Ids::catalog(),
            has: &|id| nodes.get(id).is_some(),
            skin: Skin::Picker,
            focused: true,
        },
        inner,
        frame.buffer_mut(),
        hits,
        cx,
    );
    if let Some(at) = caret {
        frame.set_cursor_position(at);
    }
}

// ---- Input ----------------------------------------------------------------

/// Draws `pane`'s find bar (the message role's, PT042-A P6) on the last
/// rows of `rect`; the rows above it, for the editor.
fn find_bar(
    v: &RecipeView,
    pane: usize,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    theme: &Theme,
) -> Rect {
    use crate::ui::roles::message::find;
    let Some((f, meta)) = v.bar(pane) else {
        return rect;
    };
    let out = pane == OUTPUT;
    let (id, editor) = if out {
        (super::tree::Ids::output(), v.output_editor())
    } else {
        (super::tree::Ids::input(), v.input_editor())
    };
    let look = find::Look {
        meta,
        editable: !out,
        side: out.into(),
        focused,
        past_view: f.past_view(editor),
    };
    find::draw(f, id, &look, rect, frame, hits.map, theme)
}

#[allow(clippy::too_many_arguments)]
fn draw_input(
    v: &RecipeView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    cx: &RenderCx,
    focused: bool,
    form: Form,
) {
    let theme = cx.theme;
    let n = v.input_bytes().len();
    let mut title = if n == 0 {
        "Input".to_owned()
    } else {
        format!("Input · {}", size(n))
    };
    // Decks: Input's rule carries the result while it shows.
    if form == Form::Decks {
        title.push_str(&match v.run() {
            _ if v.baking() => " → ↻ baking".to_owned(),
            // The failed step's number would be of the old recipe.
            Some(_) if v.stale() => " → stale".to_owned(),
            Some(r) => match &r.status {
                hexe_core::recipe::RunStatus::Failed { position, .. } => {
                    format!(" → ✗ step {position}")
                }
                _ => format!(" → {}", size(v.output_bytes().len())),
            },
            None => String::new(),
        });
        title.push_str(" │ Recipe");
    }
    let inner = chrome(&title, focused, rect, frame, theme);
    if form == Form::Decks {
        if let Some(r) = find_in_row(frame.buffer_mut(), rect, "│ Recipe", 2) {
            hits.click(r, Click::Show(RECIPE as u8));
        }
    }
    if inner.height == 0 || inner.width < 2 {
        return;
    }
    let ed = Rect {
        x: inner.x.saturating_add(1),
        width: inner.width - 1,
        ..inner
    };
    let ed = find_bar(v, INPUT, ed, focused, frame, hits, theme);
    let focused = focused && !v.bar_typing(INPUT);
    let view = v
        .input_editor()
        .render(ed, frame.buffer_mut(), theme, focused);
    if focused {
        if let Some(c) = view.cursor {
            frame.set_cursor_position(c);
        }
    }
    hits.note(index, SLOT_INPUT, LayoutNote::Editor(view));
    if n == 0 {
        centre_lines(
            super::INPUT_EMPTY,
            &v.pane_chain(INPUT),
            inner,
            frame.buffer_mut(),
            cx,
            Style::default(),
        );
    }
}

// ---- Output ---------------------------------------------------------------

/// The Output rule's state text (§8).
pub(super) fn output_title(v: &RecipeView) -> String {
    let n = v.recipe().operations.len();
    let bytes = size(v.output_bytes().len());
    if let Some(d) = v.running_for() {
        return format!("Output · ↻ baking {:.1} s", d.as_secs_f32());
    }
    if v.baking() {
        return "Output · ↻ baking".to_owned();
    }
    if v.cancelled() {
        return "Output · cancelled · last bake shown".to_owned();
    }
    if v.stale() {
        return "Output · stale".to_owned();
    }
    if n == 0 {
        return format!("Output · no steps · {}", size(v.input_bytes().len()));
    }
    if v.recipe().all_off() {
        return format!("Output · all steps off · {}", size(v.input_bytes().len()));
    }
    let Some(run) = v.run() else {
        return "Output".to_owned();
    };
    if let hexe_core::recipe::RunStatus::Failed { position, .. }
    | hexe_core::recipe::RunStatus::TimedOut { position } = &run.status
    {
        return format!("Output · stopped at step {position} · {bytes} in");
    }
    // The label names the step the shown bytes belong to (QA-TX8-T4).
    if let Some(p) = v.shown_preview() {
        let mut t = format!("Output · after step {} of {n} · {bytes}", p.step + 1);
        if std::str::from_utf8(v.output_bytes()).is_err() {
            t.push_str(" · binary");
        }
        return t;
    }
    let mut t = format!("Output · {bytes}");
    if std::str::from_utf8(v.output_bytes()).is_err() {
        t.push_str(" · binary");
    }
    t
}

/// `title` and its shorter forms, longest first: what follows a named step
/// goes part by part. A title without a step has one form.
fn title_forms(title: &str) -> Vec<String> {
    let mut forms = vec![title.to_owned()];
    let mut t = title;
    while let Some((head, _)) = t.rsplit_once(" · ").filter(|(h, _)| h.contains(" step ")) {
        forms.push(head.to_owned());
        t = head;
    }
    if let Some((head, _)) = t.split_once(" of ").filter(|(h, _)| h.contains(" step ")) {
        forms.push(head.to_owned());
    }
    forms
}

#[allow(clippy::too_many_arguments)]
fn draw_output(
    v: &RecipeView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let mut title = output_title(v);
    // Rule buttons, right to left order of the list: the state buttons,
    // then the view chips.
    let mut buttons: Vec<(String, Box<Action>, bool, &'static str)> = Vec::new();
    if v.running_for().is_some() || v.baking() {
        buttons.push((
            "cancel".to_owned(),
            Box::new(rc(RecipeCmd::Cancel)),
            false,
            "cancel",
        ));
    } else if v.stale() {
        buttons.push((
            "bake".to_owned(),
            Box::new(rc(RecipeCmd::Bake)),
            false,
            "bake",
        ));
    }
    if let Some(p) = v.preview() {
        let total = v.branch_total(p.step);
        if total > 0 {
            buttons.push((
                "‹".to_owned(),
                Box::new(rc(RecipeCmd::BranchPrev)),
                false,
                "prev",
            ));
            // Nested blocks name the path too: `branch 2.3 · 5 of 9`.
            let label = match (p.branch, p.branch.and_then(|b| v.branch_path(p.step, b))) {
                // Counted before a change: no total is told.
                (Some(b), _) if !v.branches_counted() => format!("branch {}", b + 1),
                (None, _) if !v.branches_counted() => "all".to_owned(),
                (Some(b), Some(path)) if path.len() > 1 => {
                    let path: Vec<String> = path.iter().map(|n| (n + 1).to_string()).collect();
                    format!("branch {} · {} of {total}", path.join("."), b + 1)
                }
                (Some(b), _) => format!("branch {} of {total}", b + 1),
                (None, _) => format!("all {total}"),
            };
            buttons.push((label, Box::new(rc(RecipeCmd::BranchNext)), false, "branch"));
            buttons.push((
                "›".to_owned(),
                Box::new(rc(RecipeCmd::BranchNext)),
                false,
                "next",
            ));
        }
        buttons.push(("final".to_owned(), click(Click::Final), false, "final"));
    }
    let hex = v.out_view() == OutView::Hex;
    let (t, h) = ("text", "hex");
    let state_buttons = buttons.len();
    let copy = !v.output_bytes().is_empty();
    if copy {
        buttons.push((
            "copy".to_owned(),
            Box::new(rc(RecipeCmd::CopyOutput)),
            false,
            "copy",
        ));
    }
    buttons.push((t.to_owned(), click(Click::OutputHex(false)), !hex, "text"));
    buttons.push((h.to_owned(), click(Click::OutputHex(true)), hex, "hex"));
    // Give-way: `copy` goes first, then the input size of a stopped run,
    // then the view chips (the menu and the actions keep them), then what
    // follows a named step (part by part, never half a number); the state
    // buttons stay.
    let buttons_w = |b: &[(String, Box<Action>, bool, &'static str)]| -> u16 {
        b.iter().map(|(t, _, _, _)| width(t) + 2).sum()
    };
    let chrome_w = 6 + crate::tools::RULE_END_INSET;
    let fits = |t: &str, b: &[(String, Box<Action>, bool, &'static str)]| {
        width(t) + buttons_w(b) + chrome_w <= rect.width
    };
    if copy && !fits(&title, &buttons) {
        buttons.remove(state_buttons);
    }
    let forms = title_forms(&title);
    // The Input rule names a stopped run's size too; a preview's count is
    // told here only, so there the chips go first.
    let before_chips = if title.ends_with(" in") {
        forms.len()
    } else {
        1
    };
    if !forms.iter().take(before_chips).any(|t| fits(t, &buttons)) {
        buttons.truncate(state_buttons);
    }
    if let Some(t) = forms.iter().find(|t| fits(t, &buttons)).or(forms.last()) {
        title.clone_from(t);
    }
    let room = rect.width.saturating_sub(buttons_w(&buttons) + chrome_w);
    let title = ellipsize(&title, room.max(8));
    let inner = chrome(&title, focused, rect, frame, theme);
    rule_buttons(rect, &buttons, frame, hits, theme);
    if inner.height == 0 || inner.width < 2 {
        return;
    }
    let mut body = Rect {
        x: inner.x.saturating_add(1),
        width: inner.width - 1,
        ..inner
    };
    // Banner, not part of the bytes.
    if let Some(b) = v.run().and_then(|r| model::banner(&r.status)) {
        if matches!(v.problems().errors.len(), 0) {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    ellipsize(&b, body.width),
                    Style::default()
                        .fg(theme.danger)
                        .add_modifier(Modifier::BOLD),
                )),
                Rect { height: 1, ..body },
            );
            body.y += 1;
            body.height = body.height.saturating_sub(1);
        }
    }
    // A build error: the first one as the banner.
    if let Some((i, msg)) = v.problems().errors.first() {
        let title = v
            .recipe()
            .operations
            .get(*i)
            .map(|o| {
                v.ops()
                    .lookup(&o.op)
                    .map_or(o.op.clone(), |d| d.meta().title.to_owned())
            })
            .unwrap_or_default();
        let b = format!("✗ Step {} · {title}: {msg}", i + 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                ellipsize(&b, body.width),
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            )),
            Rect { height: 1, ..body },
        );
        return;
    }
    if body.height == 0 {
        return;
    }
    let body = find_bar(v, OUTPUT, body, focused, frame, hits, theme);
    let focused = focused && !v.bar_typing(OUTPUT);
    let view = v
        .output_editor()
        .render(body, frame.buffer_mut(), theme, focused);
    if focused {
        if let Some(c) = view.cursor {
            frame.set_cursor_position(c);
        }
    }
    hits.note(index, SLOT_OUTPUT, LayoutNote::Editor(view));
    // Empty states (§8).
    let fill = v.problems().to_fill();
    let pending = v.preview().filter(|p| v.shown_preview() != Some(*p));
    let empty: Option<Vec<String>> = if let Some(p) = pending {
        // Never another step's bytes under this step's label (QA-TX8-T4).
        Some(vec![format!(
            "Baking the output after step {}…",
            p.step + 1
        )])
    } else if fill > 0 {
        let mut lines = vec![format!(
            "Fill in {} to bake",
            if fill == 1 {
                "1 argument".to_owned()
            } else {
                format!("{fill} arguments")
            }
        )];
        if let Some((i, key, _)) = v.problems().fill.first() {
            let title = v
                .recipe()
                .operations
                .get(*i)
                .map(|o| o.title().to_owned())
                .unwrap_or_default();
            let title = v
                .ops()
                .lookup(&title)
                .map_or(title, |d| d.meta().title.to_owned());
            lines.push(format!("Step {} · {title}: {key}", i + 1));
        }
        lines.push("{transmuter.recipe.next_error} goes there".to_owned());
        Some(lines)
    } else if v.output_bytes().is_empty() && v.baking() {
        Some(vec![format!("Baking {}…", size(v.input_bytes().len()))])
    } else if v.output_bytes().is_empty() && v.input_bytes().is_empty() {
        Some(
            super::OUTPUT_EMPTY
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
        )
    } else if v.output_bytes().is_empty() && v.run().is_some_and(|r| r.status.is_complete()) {
        Some(vec![
            "Empty result".to_owned(),
            "The recipe produced no bytes".to_owned(),
        ])
    } else {
        None
    };
    if let Some(lines) = empty {
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        frame.render_widget(Clear, body);
        centre_lines(
            &refs,
            &v.pane_chain(OUTPUT),
            body,
            frame.buffer_mut(),
            cx,
            Style::default(),
        );
    }
}

// ---- dialogs --------------------------------------------------------------

fn draw_dialog(d: &Dialog, area: Rect, frame: &mut Frame, hits: &mut Hits<'_>, cx: &RenderCx) {
    let theme = cx.theme;
    hits.push(area, HitTarget::Backdrop);
    let w = 62.min(area.width.saturating_sub(2)).max(20);
    let rows_h: u16 = match d.kind {
        DialogKind::Open => 10,
        _ => 0,
    };
    let intro = d.intro();
    // Borders, the intro and a blank, two rows per field, the rows, the
    // checkbox, the help line, a blank and the buttons.
    let h = (2
        + if intro.is_some() { 2 } else { 0 }
        + 2 * u16::try_from(d.fields().len()).unwrap_or(0)
        + rows_h
        + u16::from(d.has_check())
        + 3)
    .min(area.height);
    let r = Rect::new(
        area.x + area.width.saturating_sub(w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, r);
    let block = ratatui::widgets::Block::bordered()
        .border_type(ratatui::widgets::BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            format!(" {} ", d.title()),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(r);
    frame.render_widget(block, r);
    hits.overlay(r, super::tree::Ids::dialog());
    let mut y = inner.y;
    let line = |frame: &mut Frame, y: u16, spans: Vec<Span<'static>>| {
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), 1),
        );
    };
    if let Some(t) = intro {
        line(
            frame,
            y,
            vec![Span::styled(
                ellipsize(t, inner.width.saturating_sub(2)),
                Style::default().fg(theme.text),
            )],
        );
        y += 2;
    }
    for (n, (label, input)) in d.fields().iter().enumerate() {
        if y >= inner.bottom() {
            break;
        }
        let focused = d.focused_field() == Some(n);
        let lw = width(label) + 2;
        let room = inner.width.saturating_sub(lw + 3);
        let view = input.view(room);
        let band = Style::default().bg(theme.surface).fg(theme.text);
        line(
            frame,
            y,
            vec![
                Span::styled(
                    format!("{label}  "),
                    if focused {
                        Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
                    } else {
                        theme.muted()
                    },
                ),
                Span::styled(format!("{:<w$}", view.shown, w = usize::from(room)), band),
            ],
        );
        let fr = Rect::new(inner.x + 1 + lw, y, room, 1);
        hits.click(
            fr,
            Click::Dialog(DialogPart::Field(u8::try_from(n).unwrap_or(u8::MAX))),
        );
        if focused {
            frame.set_cursor_position((fr.x + view.caret.min(room.saturating_sub(1)), y));
        }
        y += 2;
    }
    if d.kind == DialogKind::Open {
        let rows = d.open_rows();
        if !d.library_read() {
            line(
                frame,
                y,
                vec![Span::styled("Reading the library…", theme.muted())],
            );
        } else if rows.is_empty() {
            let chain = [Context::TextInput, Context::TransmuterRecipe];
            // A filter that matches nothing is not an empty library, and an
            // unbound key reads as its palette route (QA-TX8-T6).
            let filter = d.field(0).trim();
            let (head, more) = if filter.is_empty() {
                (
                    "No saved recipes yet".to_owned(),
                    routed("Save one with {transmuter.recipe.save}", &chain, cx),
                )
            } else {
                (
                    format!("No recipe matches \"{filter}\""),
                    "Backspace edits the filter".to_owned(),
                )
            };
            let head = fill_marked(&head, &chain, &cx.labels, &cx.values);
            line(
                frame,
                y,
                head.line(
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                    theme,
                )
                .spans,
            );
            let l2 = fill_marked(&more, &chain, &cx.labels, &cx.values);
            line(frame, y + 1, l2.line(theme.muted(), theme).spans);
        }
        for (n, e) in rows.iter().take(usize::from(rows_h)).enumerate() {
            let ry = y + u16::try_from(n).unwrap_or(0);
            if ry >= inner.bottom().saturating_sub(3) {
                break;
            }
            let selected = d.open_sel() == Some(n);
            let base = if selected {
                theme.selected()
            } else {
                Style::default().fg(theme.text)
            };
            let text = match &e.recipe {
                Ok(s) => {
                    let mut t = format!("{} · {}", s.name, super::steps_word(s.operations));
                    if s.secrets {
                        t.push_str(" · key in file");
                    }
                    if s.to_fill > 0 {
                        t.push_str(&format!(" · {} to fill in", s.to_fill));
                    }
                    t
                }
                Err(why) => format!("! {} · {why}", e.file_name),
            };
            let style = if e.recipe.is_err() {
                base.patch(Style::default().fg(theme.text_disabled))
            } else {
                base
            };
            let rr = Rect::new(inner.x + 1, ry, inner.width.saturating_sub(2), 1);
            frame.buffer_mut().set_style(rr, base);
            frame.render_widget(
                Paragraph::new(Span::styled(
                    ellipsize(
                        &format!("{}{text}", if selected { "▸ " } else { "  " }),
                        rr.width,
                    ),
                    style,
                )),
                rr,
            );
            hits.click(
                rr,
                Click::Dialog(DialogPart::Row(u16::try_from(n).unwrap_or(u16::MAX))),
            );
        }
        y += rows_h;
    }
    if d.has_check() && y < inner.bottom() {
        let label = format!(
            "{} Include secrets ({}: {})",
            if d.check { "[x]" } else { "[ ]" },
            d.secrets.len(),
            d.secrets.join(", ")
        );
        let cr = Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                ellipsize(&label, cr.width),
                if d.on_check() {
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                },
            )),
            cr,
        );
        hits.click(cr, Click::Dialog(DialogPart::Check));
        y += 1;
    }
    // Help line.
    let (help, warn) = d.help();
    if y < inner.bottom() {
        let style = if d.note.is_some() {
            Style::default().fg(theme.danger)
        } else if warn {
            Style::default().fg(theme.warn)
        } else {
            theme.muted()
        };
        // Two rows (the blank one above the buttons): a refusal is read
        // whole, not cut.
        let rows = inner
            .bottom()
            .saturating_sub(1)
            .saturating_sub(y)
            .clamp(1, 2);
        frame.render_widget(
            Paragraph::new(Span::styled(help, style)).wrap(Wrap { trim: true }),
            Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), rows),
        );
    }
    // Buttons on the last row.
    let by = inner.bottom().saturating_sub(1);
    let confirm = format!("[ {} ]", d.confirm_label());
    let cancel = "[ Cancel ]".to_owned();
    let total = width(&confirm) + 3 + width(&cancel);
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    let default_cancel = d.cancel_default();
    for (text, part, is_default) in [
        (confirm, DialogPart::Confirm, !default_cancel),
        (cancel, DialogPart::Cancel, default_cancel),
    ] {
        let w = width(&text);
        let br = Rect::new(x, by, w, 1);
        let mut style = if is_default {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(theme.text)
        };
        if d.focused_button() == Some(part) {
            style = style.add_modifier(Modifier::REVERSED);
        }
        frame.render_widget(Paragraph::new(Span::styled(text, style)), br);
        hits.release(br, Click::Dialog(part));
        x += w + 3;
    }
}

// ---- Suggest recipe (TX-T17) ---------------------------------------------------

use hexe_core::ops::magic::score_text;

/// The muted tags of a candidate row (UX TX-T17 U4): what makes it rank.
fn suggest_tags(c: &hexe_core::ops::magic::MagicCandidate) -> String {
    let mut t = Vec::new();
    if c.crib {
        t.push("crib ✓".to_owned());
    }
    if let Some(f) = c.file_type {
        t.push(format!("file {}", f.to_uppercase()));
    }
    if let Some(l) = &c.language {
        t.push(l.clone());
    }
    if c.utf8 {
        t.push("UTF-8".to_owned());
    }
    t.join(" · ")
}

/// The Suggest recipe overlay: crib and Intensive, the ranked candidates,
/// the highlighted one's preview and properties, Insert and Close.
fn draw_suggest(
    sg: &Suggest,
    steps: usize,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Hits<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.push(area, HitTarget::Backdrop);
    let w = 76.min(area.width.saturating_sub(2)).max(24).min(area.width);
    let h = 22
        .min(area.height.saturating_sub(1))
        .max(12)
        .min(area.height);
    let r = Rect::new(
        area.x + area.width.saturating_sub(w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, r);
    let mut place = if steps == 0 {
        "for the input".to_owned()
    } else if sg.at == 0 {
        "before step 1".to_owned()
    } else {
        format!("after step {}", sg.at)
    };
    if let Some(b) = &sg.block {
        place.push_str(&format!(" in {b}"));
    }
    let block = ratatui::widgets::Block::bordered()
        .border_type(ratatui::widgets::BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            ellipsize(&format!(" Suggest recipe · {place} "), w.saturating_sub(4)),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(r);
    frame.render_widget(block, r);
    hits.overlay(r, super::tree::Ids::suggest());
    if inner.height < 8 || inner.width < 12 {
        return;
    }
    let x = inner.x + 1;
    let iw = inner.width.saturating_sub(2);
    let mut y = inner.y;
    // Row 0: the crib and Intensive.
    let check = format!("{} Intensive", if sg.intensive { "[x]" } else { "[ ]" });
    let cw = width(&check);
    let label = "Crib  ";
    let room = iw.saturating_sub(width(label) + cw + 3).max(4);
    let view = sg.crib.view(room);
    let crib_on = sg.focus == SuggestFocus::Crib;
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                label,
                if crib_on {
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
                } else {
                    theme.muted()
                },
            ),
            // Empty and unfocused: what a crib is (UX TX-T17 U1).
            if sg.crib.text().is_empty() && !crib_on {
                // In ‹ › and italic, so it never reads as a typed crib
                // without colour (QA-TX17-T4).
                Span::styled(
                    format!(
                        "{:<w$}",
                        ellipsize("‹text the result holds · any case, not a regex›", room),
                        w = usize::from(room)
                    ),
                    theme
                        .muted()
                        .bg(theme.surface)
                        .add_modifier(Modifier::ITALIC),
                )
            } else {
                Span::styled(
                    format!("{:<w$}", view.shown, w = usize::from(room)),
                    Style::default().bg(theme.surface).fg(theme.text),
                )
            },
        ])),
        Rect::new(x, y, iw, 1),
    );
    let fr = Rect::new(x + width(label), y, room, 1);
    hits.click(fr, Click::Suggest(DialogPart::Field(0)));
    if crib_on {
        frame.set_cursor_position((fr.x + view.caret.min(room.saturating_sub(1)), y));
    }
    let chk = Rect::new(x + iw.saturating_sub(cw), y, cw, 1);
    let mut cs = Style::default().fg(theme.text);
    if sg.focus == SuggestFocus::Intensive {
        cs = cs.add_modifier(Modifier::BOLD | Modifier::REVERSED);
    }
    frame.render_widget(Paragraph::new(Span::styled(check, cs)), chk);
    hits.click(chk, Click::Suggest(DialogPart::Check));
    // A muted header over the scores (UX TX-T17 U4).
    if !sg.rows().is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled("score", theme.muted())),
            Rect::new(x + iw.saturating_sub(5), y + 1, 5, 1),
        );
    }
    y += 2;
    // The list, above the detail block: a separator, three detail rows,
    // the help line, a blank and the buttons.
    let bottom = inner.bottom();
    let sep_y = bottom.saturating_sub(7).max(y + 1);
    let list_h = sep_y.saturating_sub(y).max(1);
    let rows = sg.rows();
    match &sg.state {
        SuggestState::Searching => {
            frame.render_widget(
                Paragraph::new(Span::styled("Searching…  Esc closes", theme.muted())),
                Rect::new(x, y, iw, 1),
            );
        }
        SuggestState::Failed(why) => {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!("! {why}"),
                    Style::default().fg(theme.danger),
                ))
                .wrap(Wrap { trim: true }),
                Rect::new(x, y, iw, list_h.min(3)),
            );
        }
        SuggestState::Done(rep) if rep.input_len == 0 => {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(
                        "Nothing to examine",
                        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        "The bytes at this place are empty",
                        theme.muted(),
                    )),
                ]),
                Rect::new(x, y, iw, list_h.min(2)),
            );
        }
        SuggestState::Done(_) if rows.is_empty() => {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(
                        "Nothing of interest found",
                        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        if !sg.crib.text().is_empty() {
                            "No result holds the crib · edit or clear it"
                        } else if sg.intensive {
                            "Try a crib you expect in the result"
                        } else if sg.crib.text().is_empty() {
                            "Try intensive mode, or a crib you expect in the result"
                        } else {
                            "No result holds the crib · edit or clear it"
                        },
                        theme.muted(),
                    )),
                ]),
                Rect::new(x, y, iw, list_h.min(2)),
            );
        }
        SuggestState::Done(_) => {
            let shown = usize::from(list_h);
            let top = sg.sel.saturating_sub(shown.saturating_sub(1));
            for (n, c) in rows.iter().enumerate().skip(top).take(shown) {
                let ry = y + u16::try_from(n - top).unwrap_or(0);
                let selected = n == sg.sel;
                let base = if selected {
                    theme.selected()
                } else {
                    Style::default().fg(theme.text)
                };
                let rr = Rect::new(x, ry, iw, 1);
                frame.buffer_mut().set_style(rr, base);
                let score = score_text(c.score);
                let sw = width(&score);
                let text = format!(
                    "{}{}",
                    if selected { "▸ " } else { "  " },
                    hexe_core::ops::magic::steps_text(&c.steps)
                );
                // Tags before the score, cut first when the row is short.
                let room = iw.saturating_sub(sw + 1);
                let text = ellipsize(&text, room);
                let tags = suggest_tags(c);
                // At least two cells and a `·` between the steps and the
                // tags (QA-TX17-T4).
                let left = room.saturating_sub(width(&text) + 3);
                let tags = if left >= 8 && !tags.is_empty() {
                    ellipsize(&format!("· {tags}"), left)
                } else {
                    String::new()
                };
                frame.render_widget(Paragraph::new(Span::styled(text, base)), rr);
                if !tags.is_empty() {
                    let tw = width(&tags);
                    frame.render_widget(
                        Paragraph::new(Span::styled(tags, base.patch(theme.muted()))),
                        Rect::new(x + room.saturating_sub(tw + 1), ry, tw, 1),
                    );
                }
                frame.render_widget(
                    Paragraph::new(Span::styled(score, base.patch(theme.muted()))),
                    Rect::new(x + iw.saturating_sub(sw), ry, sw, 1),
                );
                hits.click(
                    rr,
                    Click::Suggest(DialogPart::Row(u16::try_from(n).unwrap_or(u16::MAX))),
                );
            }
        }
    }
    // The detail block.
    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(usize::from(iw)),
            Style::default().fg(theme.border),
        )),
        Rect::new(x, sep_y, iw, 1),
    );
    if let Some(c) = sg.selected() {
        let preview = hexe_core::ops::magic::preview_text(&c.preview, usize::from(iw));
        let props = hexe_core::ops::magic::properties_text(c);
        let size = format!(
            "{} · result {}",
            super::steps_word(c.steps.len()),
            crate::tools::transmuter::size_label(c.len)
        );
        for (k, (t, st)) in [
            (preview, Style::default().fg(theme.text)),
            (props, theme.muted()),
            (size, theme.muted()),
        ]
        .into_iter()
        .enumerate()
        {
            let ry = sep_y + 1 + u16::try_from(k).unwrap_or(0);
            if ry < bottom.saturating_sub(2) {
                frame.render_widget(
                    Paragraph::new(Span::styled(ellipsize(&t, iw), st)),
                    Rect::new(x, ry, iw, 1),
                );
            }
        }
    }
    // The help line: what Intensive does while it has the keyboard (U5);
    // else how much was examined, and whether the search stopped early or
    // skipped a call, in the report's words (U2).
    if sg.focus == SuggestFocus::Intensive {
        frame.render_widget(
            Paragraph::new(Span::styled(
                ellipsize(
                    "Intensive also tries 1-byte XOR keys and bit rotations · slower",
                    iw,
                ),
                theme.muted(),
            )),
            Rect::new(x, bottom.saturating_sub(3), iw, 1),
        );
    } else if let SuggestState::Done(rep) = &sg.state {
        let mut notes = Vec::new();
        if rep.examined < rep.input_len {
            notes.push(format!(
                "first {} examined",
                hexe_core::ops::magic::size_text(rep.examined)
            ));
        }
        if let Some(why) = rep.stopped {
            notes.push(format!("stopped early: {}", why.text()));
        }
        if rep.over_cap > 0 {
            notes.push(format!(
                "{} {} over 4 MiB not kept",
                rep.over_cap,
                if rep.over_cap == 1 {
                    "result"
                } else {
                    "results"
                }
            ));
        }
        if rep.skipped > 0 {
            notes.push(format!(
                "{} {} skipped · over the budget",
                rep.skipped,
                if rep.skipped == 1 { "call" } else { "calls" }
            ));
        }
        if !notes.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    ellipsize(&notes.join(" · "), iw),
                    theme.muted(),
                )),
                Rect::new(x, bottom.saturating_sub(3), iw, 1),
            );
        }
    }
    // Buttons on the last row.
    let by = bottom.saturating_sub(1);
    let insert = "[ Insert ]".to_owned();
    let close = "[ Close ]".to_owned();
    let total = width(&insert) + 3 + width(&close);
    let mut bx = inner.x + inner.width.saturating_sub(total) / 2;
    let can_insert = sg.selected().is_some();
    for (text, part, focus) in [
        (insert, DialogPart::Confirm, SuggestFocus::Insert),
        (close, DialogPart::Cancel, SuggestFocus::Close),
    ] {
        let bw = width(&text);
        let br = Rect::new(bx, by, bw, 1);
        let mut style = match part {
            DialogPart::Confirm if can_insert => Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            DialogPart::Confirm => Style::default().fg(theme.text_disabled),
            _ => Style::default().fg(theme.text),
        };
        if sg.focus == focus {
            style = style.add_modifier(Modifier::REVERSED);
        }
        frame.render_widget(Paragraph::new(Span::styled(text, style)), br);
        hits.release(br, Click::Suggest(part));
        bx += bw + 3;
    }
}

/// The group heading's name for the catalog.
#[allow(dead_code)]
fn group_name(g: OpGroup) -> &'static str {
    g.title()
}
