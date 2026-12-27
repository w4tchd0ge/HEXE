//! Drawing the Scanner tool (menu-layout §5). Pure: reads the tool, writes the
//! frame, records hit regions (task rows, issue rows, panes).

use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use hexe_core::findings::{Severity, Side};

use super::{IssueRow, MarkKey, ScanTask, Scanner, ScannerCmd, TaskState, DETAIL, ISSUES, TASKS};
use crate::action::Action;
use crate::engine::ScanVerdictView;
use crate::hit::{HitMap, HitTarget};
use crate::theme::{Sev, Theme};
use crate::tools::lens_tree::{Nodes, Placer};
use hexe_core::tree::{NodeId, NodeSpec, Role, TreeText};

use super::tree::{Ids, Windows};
use crate::tools::layout::{LayoutTree, LegacyForm, Node, SplitNode};
use crate::tools::tab::TabId;
use crate::tools::{pane_block, Orientation, RenderCx, ToolView};

/// The style of a severity word (mirrors the Findings list).
fn severity_style(s: Severity, theme: &Theme) -> Style {
    use ratatui::style::Modifier;
    match s {
        Severity::Critical => theme
            .severity
            .get(Sev::High)
            .add_modifier(Modifier::UNDERLINED),
        Severity::High => theme.severity.get(Sev::High),
        Severity::Medium => theme.severity.get(Sev::Medium),
        Severity::Low => theme.severity.get(Sev::Low),
        Severity::Info | Severity::None => theme.severity.get(Sev::Info),
    }
}

/// The Scan tasks share of the top row until the user resizes it: 40 % of
/// the height when stacked, 42 % of the width, half from [`WIDE_TASKS`]
/// columns so its Issues column shows (menu-layout §5.1).
fn tasks_fit(top: Rect, axis: Orientation) -> Vec<Constraint> {
    let p = if axis == Orientation::Rows {
        40
    } else if top.width >= WIDE_TASKS {
        50
    } else {
        42
    };
    vec![Constraint::Percentage(p), Constraint::Percentage(100 - p)]
}

/// The Scanner's layout tree (PL1): Scan tasks │ Issues over the detail
/// viewer, 60/40; the tasks share follows the width until resized.
pub(super) fn layout() -> LayoutTree {
    LayoutTree::new(Node::split(
        SplitNode::rows(vec![
            Node::split(
                SplitNode::cols(vec![Node::pane(TASKS), Node::pane(ISSUES)]).fit(tasks_fit),
            ),
            Node::pane(DETAIL),
        ])
        .pct(&[60, 40]),
    ))
    .with_ids(&["tasks", "issues", "detail"])
    .with_legacy(LegacyForm::Firsts)
}

/// Pane rectangles in order `[TASKS, ISSUES, DETAIL]` (the layout tree's).
pub(super) fn pane_rects(tool: &Scanner, area: Rect, geo: crate::shell::Geometry) -> Vec<Rect> {
    tool.panes().rects_in(area, geo)
}

/// The pane's drawn title: its region's value, else its label.
fn title_of(nodes: &Nodes, pane: usize) -> String {
    nodes.get(Ids::pane(pane)).map_or_else(String::new, |n| {
        n.value
            .as_ref()
            .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
    })
}

/// What the detail pane shows (QA-1150, SC2 §4, Q5).
pub(super) enum DetailCard<'a> {
    /// The selected issue's exchange (or the pair diff).
    Evidence,
    /// A passive issue's Seen card.
    Seen(&'a IssueRow),
    /// The selected task's Ran card.
    Ran(&'a ScanTask),
    /// Why the selected task produced no issue: kind, reason.
    Reason(&'static str, String),
    /// The empty state.
    Placeholder,
}

/// What the detail pane shows now.
pub(super) fn detail_card(tool: &Scanner) -> DetailCard<'_> {
    if !pane_empty(tool, DETAIL) {
        return DetailCard::Evidence;
    }
    // SC2 §4: a passive issue's Seen card replaces the Ran card.
    if tool.panes().focus() != TASKS {
        if let Some(row) = tool
            .selected_issue()
            .filter(|r| super::rows::is_passive(&r.view))
        {
            return DetailCard::Seen(row);
        }
    }
    // Q5: a task that kept what it ran shows its Ran card.
    if let Some(task) = tool.selected_task().filter(|t| t.record.is_some()) {
        return DetailCard::Ran(task);
    }
    // A selected task that produced no issue (out of scope, inconclusive,
    // cancelled) shows its reason, not the bare placeholder (QA-1150).
    if let Some((kind, reason)) = tool.selected_task().and_then(task_reason) {
        return DetailCard::Reason(kind, reason);
    }
    DetailCard::Placeholder
}

/// The rows the tasks pane at `rect` shows: `(first, how many)`.
pub(super) fn tasks_window(tool: &Scanner, rect: Rect, cx: &RenderCx) -> (usize, usize) {
    if tool.tasks().is_empty() {
        return (0, 0);
    }
    let inner = pane_block("", false, cx.theme).inner(rect);
    if inner.height == 0 {
        return (0, 0);
    }
    let rows = usize::from(tasks_body_h(tool, inner, cx));
    (
        crate::ui::kit::scrollbar::follow_top(tool.sel_task(), rows),
        rows,
    )
}

/// A task is listening (SC3 §6).
fn any_listening(tool: &Scanner, cx: &RenderCx) -> bool {
    tool.tasks()
        .iter()
        .any(|t| matches!(task_oob_state(t, cx.now), Some(OobState::Listening(_))))
}

/// The tasks' body height in `inner` (after the header and, while a task
/// listens, the listening hint).
fn tasks_body_h(tool: &Scanner, inner: Rect, cx: &RenderCx) -> u16 {
    let mut body_h = inner.height.saturating_sub(1);
    if any_listening(tool, cx) && body_h > 2 {
        body_h -= 1;
    }
    body_h
}

/// The case where the Issues pane says a reloaded task's rows are in
/// Traffic: their count.
pub(super) fn unlisted_case(tool: &Scanner) -> Option<u32> {
    if !pane_empty(tool, ISSUES) || tool.sweep().is_some() {
        return None;
    }
    tool.selected_task()
        .map(|t| tool.unlisted_issues(t))
        .filter(|n| *n > 0)
}

/// The Issues lines the pane at `rect` shows: `(first, how many)`.
pub(super) fn issues_window(tool: &Scanner, rect: Rect, cx: &RenderCx) -> (usize, usize) {
    if unlisted_case(tool).is_some() || tool.line_count() == 0 {
        return (0, 0);
    }
    let inner = pane_block("", false, cx.theme).inner(rect);
    let sweep = u16::from(tool.sweep().is_some());
    if inner.height <= sweep {
        return (0, 0);
    }
    let body_h = inner.height - sweep - 1;
    (
        crate::ui::kit::scrollbar::follow_top(tool.sel_issue(), usize::from(body_h.max(1))),
        usize::from(body_h),
    )
}

/// Draws the whole tool: the frame's tree ([`super::tree::build`]) with
/// the windows this frame shows, then every pane, each click region
/// placed as its node.
pub(super) fn render(
    tool: &Scanner,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let geo = cx.theme.shell.geometry();
    let rects = pane_rects(tool, area, geo);
    let windows = Windows {
        tasks: rects
            .get(TASKS)
            .map_or((0, 0), |r| tasks_window(tool, *r, cx)),
        issues: rects
            .get(ISSUES)
            .map_or((0, 0), |r| issues_window(tool, *r, cx)),
        issues_width: rects.get(ISSUES).map(|r| r.width),
    };
    let built = super::tree::build(tool, &windows, cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    let hits = &mut Placer {
        map: hits,
        nodes: &nodes,
    };
    // Pane hits first, then the resize gutter on top of the shared border, so
    // the gutter is grabbable but still below the pane controls drawn next.
    for (pane, rect) in rects.iter().enumerate() {
        hits.node(
            *rect,
            Ids::pane(pane),
            HitTarget::Pane { tool: index, pane },
        );
    }
    let fitted = tool.panes().fit(area, geo);
    crate::tools::note_gutters(hits, index, area, &fitted.gutter_rects());
    let focus = tool.panes().focus();
    for (pane, rect) in rects.iter().enumerate() {
        let focused = cx.show_focus && pane == focus;
        let title = title_of(&nodes, pane);
        match pane {
            TASKS if tool.tasks().is_empty() => {
                let chain = tool.pane_chain(pane);
                crate::tools::render_placeholder_titled(
                    tool.panes(),
                    pane,
                    &title,
                    &chain,
                    *rect,
                    frame,
                    cx,
                );
            }
            TASKS => draw_tasks(
                tool,
                index,
                &title,
                windows.tasks,
                *rect,
                frame,
                hits,
                cx,
                focused,
            ),
            ISSUES => match unlisted_case(tool) {
                // A reloaded task with issues has no rows in memory: say
                // where they are rather than "No issues yet" (issue rows are
                // not kept across a restart, only the counts).
                Some(n) => {
                    let chain = tool.pane_chain(pane);
                    draw_unlisted(n, &title, &chain, *rect, frame, hits, cx, focused);
                }
                // SC2 §5: an empty Issues pane keeps its title (the source
                // word) and says what comes next.
                None => draw_issues(
                    tool,
                    index,
                    &title,
                    windows.issues,
                    *rect,
                    frame,
                    hits,
                    cx,
                    focused,
                ),
            },
            DETAIL => match detail_card(tool) {
                DetailCard::Evidence => {
                    draw_detail(tool, index, &title, *rect, frame, hits, cx, focused)
                }
                DetailCard::Seen(row) => draw_seen(tool, row, &title, *rect, frame, cx, focused),
                DetailCard::Ran(task) => draw_ran(tool, task, &title, *rect, frame, cx, focused),
                DetailCard::Reason(kind, reason) => {
                    draw_reason(kind, &reason, &title, *rect, frame, cx, focused);
                }
                DetailCard::Placeholder => {
                    let chain = tool.pane_chain(pane);
                    crate::tools::render_placeholder_titled(
                        tool.panes(),
                        pane,
                        &title,
                        &chain,
                        *rect,
                        frame,
                        cx,
                    );
                }
            },
            _ => {}
        }
    }
    // Lens: the `│` at every side-by-side boundary.
    fitted.draw_separators(frame.buffer_mut(), cx.theme);
    // Q5: the Rerun with changes… form over everything (the list dims).
    if let Some(form) = &tool.form {
        super::form_render::render_form(form, area, frame, hits, cx);
    }
}

/// `1 issue · its rows are in Traffic`, how to open them (the live key of
/// `scanner.open_traffic`, a click target too) and why, for a task whose
/// issue rows are not in memory (a task reloaded from the project).
#[allow(clippy::too_many_arguments)]
fn draw_unlisted(
    n: u32,
    title: &str,
    chain: &[crate::keymap::Context],
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
    focused: bool,
) {
    use ratatui::layout::Alignment;
    use ratatui::style::Modifier;
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let head = unlisted_text(n);
    let open = crate::tools::fill_marked(
        "Open them: {scanner.open_traffic}",
        chain,
        &cx.labels,
        &cx.values,
    );
    let lines = vec![
        Line::styled(
            head,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        open.line(theme.muted(), theme),
        Line::styled("Issue rows are not kept after a restart", theme.muted()),
    ];
    let top = inner.height.saturating_sub(3) / 2;
    let body = Rect {
        y: inner.y.saturating_add(top),
        height: inner.height.saturating_sub(top),
        ..inner
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
    if body.height > 1 {
        hits.node(
            Rect::new(body.x, body.y + 1, body.width, 1),
            Ids::open_traffic(),
            HitTarget::Button(Box::new(crate::action::Action::Scanner(
                super::ScannerCmd::OpenTraffic,
            ))),
        );
    }
}

/// `1 issue · its rows are in Traffic` (`3 issues · …`).
pub(super) fn unlisted_text(n: u32) -> String {
    let noun = if n == 1 { "issue" } else { "issues" };
    format!("{n} {noun} · its rows are in Traffic")
}

fn pane_empty(tool: &Scanner, pane: usize) -> bool {
    match pane {
        TASKS => tool.tasks().is_empty(),
        ISSUES => tool.line_count() == 0,
        DETAIL => tool.evidence().loaded().is_none(),
        _ => true,
    }
}

/// A one-line reason for a task that produced no issue (out of scope, a
/// transport error, inconclusive, or cancelled), shown in the detail pane so
/// the user can tell why nothing matched (QA-1150). `None` for running or
/// matched scans.
pub(super) fn task_reason(task: &ScanTask) -> Option<(&'static str, String)> {
    match &task.state {
        TaskState::Rejected(reason) => Some(("Scan refused", reason.clone())),
        TaskState::Paused(reason) => Some(("Scan paused", reason.clone())),
        TaskState::Finished {
            verdict: ScanVerdictView::Inconclusive(reason),
            ..
        } => Some(("Inconclusive", reason.clone())),
        TaskState::Finished {
            verdict: ScanVerdictView::NotApplicable(reason),
            ..
        } => Some(("Not applicable", reason.clone())),
        TaskState::Cancelled { requests } => Some((
            "Cancelled",
            format!("stopped after {requests} request(s); partial, no verdict"),
        )),
        TaskState::Interrupted { requests } => Some((
            "Interrupted",
            format!("HEXE closed after {requests} request(s); partial, no verdict"),
        )),
        _ => None,
    }
}

/// The task list's columns at an inner width of `w` cells (menu-layout §5.1):
/// widths of Check and Point (flex; Point `0` when shed) and whether Issues
/// and State are shown (State sheds first, then Issues, then Point). The
/// one-cell state glyph ahead of Check is never shed.
struct TaskCols {
    check: usize,
    point: usize,
    issues: bool,
    state: bool,
    /// Extra State cells for the ` · listening 2m` suffix (SC3 §2.1),
    /// taken from Point; `0` when the suffix sheds.
    suffix: usize,
    /// The Requests column (shed only to keep `listening` on screen).
    requests: bool,
}

/// ` · listening 10m`: the widest listening suffix.
const LISTEN_SUFFIX_W: usize = 16;

/// Top-row width from which the tasks list takes half of it (§5.1).
pub(super) const WIDE_TASKS: u16 = 120;

/// marker(2) + `#`(3) + a gap + the state glyph(1) + a gap.
const LEAD: usize = 8;
/// Requests column (9) + gap.
const REQ_W: usize = 10;
/// Issues column (7) + gap.
const ISS_W: usize = 8;
/// State column (12: `inconclusive`).
const STATE_W: usize = 12;

impl TaskCols {
    /// The columns for `w` cells; `listening` reserves the listening
    /// suffix after the State word when Point can spare it.
    fn fit_listening(w: usize, listening: bool) -> Self {
        let mut cols = Self::fit(w);
        if !listening {
            return cols;
        }
        if cols.state && cols.point >= 12 + LISTEN_SUFFIX_W {
            cols.point -= LISTEN_SUFFIX_W;
            cols.suffix = LISTEN_SUFFIX_W;
            return cols;
        }
        // UX review 2: Point, then Requests, give way before the State word
        // and its `listening` suffix (Check keeps at least 12 cells).
        let keep = LEAD + ISS_W + STATE_W + LISTEN_SUFFIX_W;
        let with_req = keep + REQ_W;
        if w >= with_req + 13 {
            return Self {
                check: w - with_req - 1,
                point: 0,
                issues: true,
                state: true,
                suffix: LISTEN_SUFFIX_W,
                requests: true,
            };
        }
        if w >= keep + 13 {
            return Self {
                check: w - keep - 1,
                point: 0,
                issues: true,
                state: true,
                suffix: LISTEN_SUFFIX_W,
                requests: false,
            };
        }
        cols
    }

    fn fit(w: usize) -> Self {
        let mut issues = true;
        let mut state = true;
        let fixed = |issues: bool, state: bool| {
            LEAD + REQ_W + if issues { ISS_W } else { 0 } + if state { STATE_W } else { 0 }
        };
        // Check ≥ 16 and Point ≥ 12 (+ its gap) before Issues / State.
        let need = 16 + 13;
        if w < fixed(issues, state) + need {
            state = false;
        }
        if w < fixed(issues, state) + need {
            issues = false;
        }
        let rem = w.saturating_sub(fixed(issues, state));
        if rem < need {
            return Self {
                check: rem.saturating_sub(1).max(1),
                point: 0,
                issues,
                state,
                suffix: 0,
                requests: true,
            };
        }
        let check = (rem * 44 / 100).max(16);
        Self {
            check: check.saturating_sub(1),
            point: rem - check,
            issues,
            state,
            suffix: 0,
            requests: true,
        }
    }
}

/// The state glyph every task row carries ahead of its Check, at every
/// width (menu-layout §5.1): the job/rail vocabulary — `↻` running, `✓`
/// done, `?` inconclusive, `–` not applicable, `■` cancelled, `✗` rejected,
/// `!` interrupted. The `plain` glyph set uses letters (`r d ? - c x i`).
/// Colour is the second signal only: the glyph alone tells the states apart.
pub(super) fn state_glyph(state: &TaskState, plain: bool, theme: &Theme) -> (&'static str, Style) {
    let style = match state {
        // A running task is state, not focus: `info`, never the accent
        // (Batch B accent discipline).
        TaskState::Running => Style::default().fg(theme.info),
        TaskState::Finished {
            verdict: ScanVerdictView::Matched | ScanVerdictView::NotMatched,
            ..
        } => Style::default().fg(theme.ok),
        TaskState::Rejected(_) => Style::default().fg(theme.danger),
        TaskState::Interrupted { .. } | TaskState::Paused(_) => Style::default().fg(theme.warn),
        TaskState::Finished { .. } | TaskState::Cancelled { .. } => theme.muted(),
    };
    (state_symbol(state, plain), style)
}

/// The glyph of [`state_glyph`] alone (the rail's bench, which has no
/// theme to hand).
pub(super) fn state_symbol(state: &TaskState, plain: bool) -> &'static str {
    let (uni, ascii) = match state {
        TaskState::Running => ("↻", "r"),
        TaskState::Paused(_) => ("⏸", "p"),
        TaskState::Finished { verdict, .. } => match verdict {
            ScanVerdictView::Matched | ScanVerdictView::NotMatched => ("✓", "d"),
            ScanVerdictView::Inconclusive(_) => ("?", "?"),
            ScanVerdictView::NotApplicable(_) => ("–", "-"),
        },
        TaskState::Cancelled { .. } => ("■", "c"),
        TaskState::Rejected(_) => ("✗", "x"),
        TaskState::Interrupted { .. } => ("!", "i"),
    };
    if plain {
        ascii
    } else {
        uni
    }
}

/// What a task row says after its name when the Apprentice ran it.
pub(super) const AGENT_MARK: &str = "Apprentice";

/// The compact parent reference a rerun's row carries after its name:
/// `↻1` (`re1` in plain glyphs).
pub(super) fn parent_ref(number: u32, plain: bool) -> String {
    if plain {
        format!("re{number}")
    } else {
        format!("↻{number}")
    }
}

/// A severity as the badge spells it (`HIGH`, `MED`, …).
pub(crate) fn sev_upper(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "CRIT",
        Severity::High => "HIGH",
        Severity::Medium => "MED",
        Severity::Low => "LOW",
        Severity::Info | Severity::None => "INFO",
    }
}

/// The tasks pane's drawn title (`Scan tasks · 1 running · 2 marked`).
pub(super) fn tasks_title(tool: &Scanner) -> String {
    let running = tool.tasks().iter().filter(|t| t.running()).count();
    let mut title = if running > 0 {
        format!("Scan tasks · {running} running")
    } else {
        "Scan tasks".to_owned()
    };
    let marked = tool
        .tasks()
        .iter()
        .filter(|t| tool.mark_slot(MarkKey::Task(t.id)).is_some())
        .count();
    if marked > 0 {
        title.push_str(&format!(" · {marked} marked"));
    }
    // SC3 §2.4: the late tasks, by the word (the row's chip may be `!`).
    let late = tool
        .tasks()
        .iter()
        .filter(|t| t.record.as_ref().is_some_and(|r| r.late > 0))
        .count();
    if late > 0 {
        title.push_str(&format!(" · {late} late"));
    }
    title
}

#[allow(clippy::too_many_arguments)]
fn draw_tasks(
    tool: &Scanner,
    index: TabId,
    title: &str,
    (first, _): (usize, usize),
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
    focused: bool,
) {
    use ratatui::style::Modifier;
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 {
        return;
    }
    let listening = any_listening(tool, cx);
    // A3: the rows end one cell before the bar while the list scrolls
    // (the header row and the listening hint take a row each).
    let room = inner
        .height
        .saturating_sub(1)
        .saturating_sub(u16::from(listening && inner.height > 3));
    let bar = crate::ui::kit::scrollbar::needed(tool.tasks().len() as u64, u64::from(room));
    let w = usize::from(inner.width.saturating_sub(u16::from(bar)));
    let cols = TaskCols::fit_listening(w, listening);
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    // Column header (muted).
    let mut head = format!("{:LEAD$}{}", "  #", col("Check", cols.check + 1));
    if cols.point > 0 {
        head.push_str(&col("Point", cols.point));
    }
    if cols.requests {
        head.push_str(&col("Requests", REQ_W));
    }
    if cols.issues {
        head.push_str(&col("Issues", ISS_W));
    }
    if cols.state {
        head.push_str("State");
    }
    frame.render_widget(
        Paragraph::new(col(&head, w)).style(theme.muted()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let body_y = inner.y + 1;
    let body_h = tasks_body_h(tool, inner, cx);
    // SC3 §6: while a task listens, the last row says for how long (muted).
    if body_h < inner.height - 1 {
        let hint = format!(
            " Out-of-band checks listen for {} after a scan.",
            super::late_words(
                hexe_core::scanner::MAX_LISTEN
                    .as_secs()
                    .saturating_mul(1000)
            )
        );
        frame.render_widget(
            Paragraph::new(col(&hint, w)).style(theme.muted()),
            Rect::new(inner.x, body_y + body_h, inner.width, 1),
        );
    }
    // Keep the selected row in view (the frame's window, `tasks_window`).
    let row_w = u16::try_from(w).unwrap_or(inner.width);
    for (i, task) in tool.tasks().iter().enumerate().skip(first) {
        let y = body_y + u16::try_from(i - first).unwrap_or(u16::MAX);
        if y >= body_y + body_h {
            break;
        }
        let selected = i == tool.sel_task();
        // U0 / plan §19: in 16 colours and `none` an unfocused list keeps
        // only `▸` (one focus cue on screen: the focused list's bar).
        let band = selected && (focused || !theme.reverse_states());
        let base = if band { theme.selected() } else { theme.base() };
        let marker = if selected { "▸ " } else { "  " };
        if selected {
            hits.name(
                Rect::new(inner.x, y, inner.width, 1),
                crate::tutorial::anchor::Region::SelectedTask,
            );
        }
        let num = task
            .number()
            .map_or_else(|| "   ".to_owned(), |n| format!("{n:>3}"));
        // The state glyph, at every width (the State word sheds first).
        let (glyph, glyph_style) = state_glyph(&task.state, plain, theme);
        // SC3 §2.4: once the State column is shed, a late task's glyph is
        // `!` (the word `late` is in the title).
        let (glyph, glyph_style) = match task_oob_state(task, cx.now) {
            Some(OobState::Late) if !cols.state => ("!", Style::default().fg(theme.warn)),
            _ => (glyph, glyph_style),
        };
        let mut spans = vec![
            Span::styled(marker.to_owned(), base),
            Span::styled(format!("{num} "), theme.muted().patch(base)),
            Span::styled(glyph, glyph_style.patch(base)),
            Span::styled(" ", base),
        ];
        // Check name, then ` ↻1` for a rerun of #1: the compact reference
        // stays whole; the name is what gets cut.
        // An Apprentice task says so after its name (QA-2402).
        let by_agent = task
            .record
            .as_ref()
            .is_some_and(|r| r.by == hexe_core::scanner::TaskBy::Apprentice);
        let parent = task
            .record
            .as_ref()
            .and_then(|r| r.parent.as_ref())
            .map(|p| format!(" {}", parent_ref(p.number, plain)));
        let suffix = match (parent, by_agent) {
            (Some(p), true) => Some(format!("{p} · {AGENT_MARK}")),
            (None, true) => Some(format!(" · {AGENT_MARK}")),
            (p, false) => p,
        };
        let check_w = cols.check;
        let suffix_w = suffix
            .as_deref()
            .map_or(0, |s| usize::from(crate::ui::width(s)))
            .min(check_w.saturating_sub(1));
        let name_w = check_w - suffix_w;
        let name = crate::ui::ellipsize(&task.name, u16::try_from(name_w).unwrap_or(u16::MAX));
        let used = usize::from(crate::ui::width(&name));
        spans.push(Span::styled(name, theme.base().patch(base)));
        if let Some(s) = suffix {
            spans.push(Span::styled(
                col(&s, check_w.saturating_sub(used)),
                theme.muted().patch(base),
            ));
        } else {
            spans.push(Span::styled(" ".repeat(check_w.saturating_sub(used)), base));
        }
        spans.push(Span::styled(" ", base));
        if cols.point > 0 {
            // Its own gap, so a cut Point never runs into Requests.
            spans.push(Span::styled(
                col(&task.point_text(), cols.point.saturating_sub(1)),
                theme.base().patch(base),
            ));
            spans.push(Span::styled(" ", base));
        }
        let req_style = if task.running() {
            theme.muted()
        } else {
            theme.base()
        };
        if cols.requests {
            spans.push(Span::styled(
                col(&task.requests_text(), REQ_W),
                req_style.patch(base),
            ));
        }
        if cols.issues {
            let (n, worst) = tool.issue_summary(task);
            let (text, style) = match (n, worst) {
                (0, _) => ("0".to_owned(), Style::default().fg(theme.text_disabled)),
                (n, Some(s)) => (format!("{n} {}", sev_upper(s)), severity_style(s, theme)),
                (n, None) => (n.to_string(), theme.base()),
            };
            spans.push(Span::styled(col(&text, ISS_W), style.patch(base)));
        }
        if cols.state {
            // SC3 §2.1: a late hit reopened it (`! late`, the word carries it,
            // `warn` is second); an out-of-band task still listening keeps its
            // verdict and adds ` · listening 2m` when the width allows.
            let (word, style) = match task_oob_state(task, cx.now) {
                Some(OobState::Late) => ("! late".to_owned(), Style::default().fg(theme.warn)),
                Some(OobState::Listening(min)) if cols.suffix > 0 => (
                    format!("{} · {}", task.state.word(), listening_word(min)),
                    theme.muted(),
                ),
                Some(OobState::Listening(_)) | None => (
                    task.state.word().to_owned(),
                    match &task.state {
                        TaskState::Running => theme.base().add_modifier(Modifier::BOLD),
                        TaskState::Rejected(_) | TaskState::Paused(_) => {
                            Style::default().fg(theme.warn)
                        }
                        _ => theme.muted(),
                    },
                ),
            };
            spans.push(Span::styled(
                col(&word, STATE_W + cols.suffix),
                style.patch(base),
            ));
        }
        let row = Rect::new(inner.x, y, row_w, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), row);
        // Scry (SCRY2): the marker's second cell holds the `A` / `B` mark.
        draw_mark(
            tool.mark_slot(MarkKey::Task(task.id)),
            Rect {
                x: row.x.saturating_add(1),
                width: row.width.saturating_sub(1),
                ..row
            },
            frame,
            theme,
        );
        hits.node(
            row,
            Ids::task(super::tree::task_key(task)),
            HitTarget::Row {
                tool: index,
                pane: TASKS,
                row: i as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column; it moves the
    // selection, as the view follows it (`scroll_pane`).
    crate::ui::kit::scrollbar::pane_left(
        Rect::new(inner.x, body_y, inner.width, body_h),
        (index, TASKS),
        tool.tasks().len() as u64,
        first as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The **Ran** card (menu-layout §5.1): what the selected task ran, then
/// how it went, in the detail pane while no issue is shown.
fn draw_ran(
    tool: &Scanner,
    task: &ScanTask,
    title: &str,
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let Some(rec) = &task.record else {
        return;
    };
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let spec = &rec.spec;
    let label = |k: &str| Span::styled(format!("{k:<15}"), theme.muted());
    let value = |v: String| Span::styled(v, theme.base());
    let request = match (&spec.base, spec.base_row) {
        (Some(b), Some(row)) => format!("#{row} {}", request_line(b)),
        (Some(b), None) => format!("edited copy · {}", request_line(b)),
        // QA-1745: over 1 MiB (or no longer fitting its point) the copy is
        // not kept; a rerun reads the history row.
        (None, Some(row)) => format!("not kept (over 1 MiB) · a rerun reads row #{row}"),
        (None, None) => "not kept (over 1 MiB) · no history row".to_owned(),
    };
    let own = spec.check.as_ref().map(|c| *c.run_config());
    let o = spec.overrides;
    let cal = o.calibrate.or(own.map(|c| c.calibrate)).unwrap_or(true);
    let samples = o
        .control_samples
        .or(own.map(|c| c.control_samples))
        .unwrap_or(2);
    let shared = o
        .shared_cookies
        .or(own.map(|c| c.shared_cookies))
        .unwrap_or(true);
    let inconclusive = match &task.state {
        TaskState::Finished {
            verdict: ScanVerdictView::Inconclusive(reason),
            requests,
        } => Some((reason.as_str(), *requests)),
        _ => None,
    };
    let late = matches!(task_oob_state(task, cx.now), Some(OobState::Late));
    let result = match (inconclusive, task_reason(task)) {
        // SC8.c: the marker it planted surfaced in a later response.
        _ if late && !rec.plants.is_empty() => format!(
            "Matched · late · the planted marker surfaced in another response{}",
            tool.traced_gap_of(&rec.id)
                .map(|ms| format!(" {} after the plant", super::late_words(ms)))
                .unwrap_or_default()
        ),
        // SC3 §2.3: a late hit reopened it: `Matched · late` and the gap.
        _ if late => format!(
            "Matched · late · the Oracle was called{}",
            late_gap(tool, task)
        ),
        // §7: `? inconclusive`, never drawn like done; the plain words follow.
        (Some(_), _) => format!("? inconclusive · {} requests", task.requests_text()),
        (None, Some((kind, reason))) => format!("{kind} · {reason}"),
        (None, None) => format!("{} · {} requests", task.state.word(), task.requests_text()),
    };
    let result_style = if inconclusive.is_some() {
        Style::default().fg(theme.warn)
    } else {
        theme.base()
    };
    let mut lines = if late {
        // Long: hang its wrap under the text, not under the label.
        hanging(
            label("Result"),
            &result,
            result_style,
            usize::from(inner.width),
        )
    } else {
        vec![Line::from(vec![
            label("Result"),
            Span::styled(result, result_style),
        ])]
    };
    if let Some((reason, sent)) = inconclusive {
        let chain = tool.pane_chain(TASKS);
        let listening = matches!(task_oob_state(task, cx.now), Some(OobState::Listening(_)));
        let words = inconclusive_words(reason, sent, rec.budget, listening);
        let filled = crate::tools::fill_marked(&words, &chain, &cx.labels, &cx.values);
        let mut l = filled.line(theme.base(), theme);
        l.spans.insert(0, Span::raw(" ".repeat(15)));
        lines.push(l);
    }
    lines.extend(oob_lines(tool, task, cx, usize::from(inner.width)));
    lines.extend([
        Line::from(vec![label("Request"), value(request)]),
        Line::from(vec![
            label("Point"),
            value(super::form::RerunForm::point_label(&spec.point)),
        ]),
        Line::from(vec![
            label("Check"),
            value(format!("{} · {}", spec.check_name, sev_word(task.severity))),
        ]),
    ]);
    // SC5 §3: the parameters it ran with (a secret as `•••`), only for a
    // check that declares any.
    if let Some(p) = spec
        .check
        .as_ref()
        .and_then(|c| crate::scan_params::params_line(c.params(), &spec.params))
    {
        lines.push(Line::from(vec![label("Params"), value(p)]));
    }
    lines.extend([
        Line::from(vec![
            label("Recipe"),
            value(super::form::recipe_label(&spec.recipe, spec.check.as_ref())),
        ]),
        Line::from(vec![label("Max requests"), value(rec.budget.to_string())]),
        Line::from(vec![
            label("Calibrate"),
            value(super::form::calibrate_text(cal, samples)),
        ]),
        Line::from(vec![
            label("Shared cookies"),
            value(super::form::on_off(shared).to_owned()),
        ]),
        Line::from(vec![
            label("Target"),
            value(hexe_core::scanner::task::target_text(&spec.target)),
        ]),
    ]);
    if rec.by == hexe_core::scanner::TaskBy::Apprentice {
        lines.push(Line::from(vec![
            label("Started by"),
            value("the Apprentice (run_check)".to_owned()),
        ]));
    }
    if let Some(p) = &rec.parent {
        let cleared = if tool.task_index(&p.id).is_some() {
            ""
        } else {
            " (cleared)"
        };
        lines.push(Line::from(vec![
            label("Rerun of"),
            value(format!("#{}{cleared}", p.number)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
    unhang(frame, inner);
}

/// `GET /search?q=…`: the request line, escaped and cut.
fn request_line(msg: &hexe_core::http::HttpMessage) -> String {
    let bytes = msg.as_bytes();
    let end = bytes
        .iter()
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or(bytes.len())
        .min(200);
    let line = super::form::clean(bytes.get(..end).unwrap_or_default());
    let line = line.strip_suffix(" HTTP/1.1").unwrap_or(&line).to_owned();
    crate::ui::ellipsize(&line, 60)
}

/// The Issues pane (SC2, `scanner-issues.md` §2): one row per issue key,
/// the expanded row's occurrences under it, the source word in the title
/// (a click cycles it), the sweep's progress line on top, and the empty
/// states of §5.
/// The Issues pane's drawn title (`Issues (3 of 5) · 1 marked · <check>`);
/// the selected check is named only when it fits a pane `width` wide
/// (`None`: whenever there is one). `Issues` while a reloaded task's rows
/// are in Traffic.
pub(super) fn issues_title(tool: &Scanner, width: Option<u16>) -> TreeText {
    if unlisted_case(tool).is_some() {
        return TreeText::hexe("Issues");
    }
    let total = tool.all_rows().len();
    let rows = tool.rows();
    let mut title = if rows.len() < total {
        format!("Issues ({} of {total})", rows.len())
    } else {
        format!("Issues ({total})")
    };
    let marked = rows
        .iter()
        .filter(|r| {
            r.members.iter().any(|i| {
                tool.issues
                    .get(*i)
                    .is_some_and(|o| tool.mark_slot(MarkKey::Issue(o.id)).is_some())
            })
        })
        .count();
    if marked > 0 {
        title.push_str(&format!(" · {marked} marked"));
    }
    // §4: passive checks off shows in the title (`!`, not colour alone).
    // (Under the lens the source filter is the context line's chip.)
    if tool.passive_off() {
        title.push_str(" · ! passive off");
    }
    // UA2 (SCAN-05): the selected issue's check names the pane when it fits
    // whole (UX should-fix 2: items drop whole, never cut). Past 99 the
    // `×` column says `99+`; the title gives the exact count.
    if let Some((row, _, occ)) = tool.selected_line() {
        if let Some(o) = tool.issues.get(occ) {
            let n = row.count();
            let name = if n > 99 {
                format!("{} ×{n}", o.view.name)
            } else {
                o.view.name.clone()
            };
            let fits = width.is_none_or(|w| {
                crate::ui::width(&name)
                    <= w.saturating_sub(crate::ui::width(&title))
                        .saturating_sub(12)
            });
            if fits {
                return issue_name(&row, &format!("{title} · {name}"));
            }
        }
    }
    TreeText::hexe(title)
}

/// `text` that names issue `row`, as the tree carries it: a passive check's
/// title may hold what a page or a link wrote (a parameter's name, a host),
/// so it is the target's; an active one is the check's own name.
pub(super) fn issue_name(row: &super::rows::Row, text: &str) -> TreeText {
    if row.passive {
        TreeText::target(text)
    } else {
        TreeText::hexe(text)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_issues(
    tool: &Scanner,
    index: TabId,
    title: &str,
    (first, _): (usize, usize),
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let total = tool.all_rows().len();
    let rows = tool.rows();
    let lines = tool.lines_of(&rows);
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 {
        return;
    }
    let mut body = inner;
    // §6: the sweep's line, on top while it runs.
    if let Some(sw) = tool.sweep() {
        let stop = "[ Stop ]";
        let text = format!(
            " Checking existing traffic with {} · {} %",
            sw.check,
            sw.percent()
        );
        let sw_w = crate::ui::width(stop);
        let room = usize::from(body.width.saturating_sub(sw_w + 3));
        let line = Line::from(vec![
            Span::styled(col(&text, room), theme.muted()),
            Span::raw("   "),
            Span::styled(stop, theme.base().fg(theme.accent)),
        ]);
        let row = Rect::new(body.x, body.y, body.width, 1);
        frame.render_widget(Paragraph::new(line), row);
        let x = body
            .x
            .saturating_add(u16::try_from(room).unwrap_or(u16::MAX))
            .saturating_add(3);
        if x < body.right() {
            hits.node(
                Rect::new(x, body.y, sw_w.min(body.right() - x), 1),
                Ids::sweep_stop(),
                HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::PassiveSweepCancel))),
            );
        }
        body.y += 1;
        body.height -= 1;
        if body.height == 0 {
            return;
        }
    }
    if lines.is_empty() {
        draw_issues_empty(tool, total, body, frame, hits, cx);
        return;
    }
    // A3: the rows end one cell before the bar while the list scrolls.
    let bar = crate::ui::kit::scrollbar::needed(lines.len() as u64, u64::from(body.height - 1));
    let row_w = body.width.saturating_sub(u16::from(bar));
    let width = row_w.saturating_sub(MARK_W);
    let cols = IssueCols::fit(usize::from(width));
    frame.render_widget(
        Paragraph::new(issues_header(theme, &cols)).style(theme.base()),
        Rect::new(body.x, body.y, body.width, 1),
    );
    let body_y = body.y + 1;
    let body_h = body.height - 1;
    let sel = tool.sel_issue();
    for (i, line) in lines.iter().enumerate().skip(first) {
        let y = body_y + u16::try_from(i - first).unwrap_or(u16::MAX);
        if y >= body_y + body_h {
            break;
        }
        let selected = i == sel;
        let band = selected && (focused || !theme.reverse_states());
        let base = if band { theme.selected() } else { theme.base() };
        let row = Rect::new(body.x, y, row_w, 1);
        let (r, occ) = match *line {
            super::rows::Line::Row(r) => (r, None),
            super::rows::Line::Occurrence(r, m) => (r, Some(m)),
        };
        let Some(data) = rows.get(r) else {
            continue;
        };
        let mut l = match occ {
            None => issue_line(tool, data, &cols, base, cx),
            Some(m) => occurrence_line(tool, data, m, base, cx, usize::from(width)),
        };
        l.spans.insert(0, Span::styled(" ", base));
        frame.render_widget(Paragraph::new(l).style(base), row);
        let mark_id = match occ {
            None => tool.issues.get(data.best()).map(|o| o.id),
            Some(m) => data
                .members
                .get(m)
                .and_then(|i| tool.issues.get(*i))
                .map(|o| o.id),
        };
        if let Some(id) = mark_id {
            draw_mark(tool.mark_slot(MarkKey::Issue(id)), row, frame, theme);
        }
        if selected {
            hits.name(row, crate::tutorial::anchor::Region::SelectedRow);
        }
        let key = super::tree::line_key(tool, &rows, *line);
        hits.node(
            row,
            Ids::line(&key),
            HitTarget::Row {
                tool: index,
                pane: ISSUES,
                row: i as u64,
            },
        );
        // §2.1: a click on the selected row's `▸` / `▾` expands or
        // collapses it.
        if selected && occ.is_none() && row.width > MARK_W {
            let cmd = if tool.is_expanded(&data.key) {
                ScannerCmd::IssueCollapse
            } else {
                ScannerCmd::IssueExpand
            };
            hits.node(
                Rect::new(row.x + MARK_W, y, 1, 1),
                Ids::toggle(&key),
                HitTarget::Button(Box::new(Action::Scanner(cmd))),
            );
        }
    }
    // A3: the list's scroll bar, over its last column; it moves the
    // selection, as the view follows it (`scroll_pane`).
    crate::ui::kit::scrollbar::pane(
        Rect::new(body.x, body_y, body.width, body_h),
        (index, ISSUES),
        lines.len() as u64,
        first as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
    // The selected task's rows that are not in memory (reloaded): one muted
    // line after the rows, naming where they are.
    let unlisted = tool.selected_task().map_or(0, |t| tool.unlisted_issues(t));
    let shown = u16::try_from(lines.len().saturating_sub(first)).unwrap_or(u16::MAX);
    if unlisted > 0 && shown < body_h {
        let chain = tool.pane_chain(ISSUES);
        let key =
            crate::tools::fill_marked("{scanner.open_traffic}", &chain, &cx.labels, &cx.values);
        let text = format!(
            " #{} · {} · {} opens them",
            tool.selected_task().and_then(ScanTask::number).unwrap_or(0),
            unlisted_text(unlisted),
            key.text
        );
        let row = Rect::new(body.x, body_y + shown, body.width, 1);
        frame.render_widget(
            Paragraph::new(col(&text, usize::from(body.width))).style(theme.muted()),
            row,
        );
        hits.node(
            row,
            Ids::open_traffic(),
            HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::OpenTraffic))),
        );
    }
}

/// The Issues pane with no line to show (§5): each state says what comes
/// next; the keys are the live ones.
fn draw_issues_empty(
    tool: &Scanner,
    total: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    use ratatui::style::Modifier;
    let theme = cx.theme;
    let chain = tool.pane_chain(ISSUES);
    let fill = |t: &str| crate::tools::fill_marked(t, &chain, &cx.labels, &cx.values);
    let head = |t: &str| {
        Line::styled(
            t.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )
    };
    let body = |t: &str| fill(t).line(theme.muted(), theme);
    // The proxy's address, when it has one to name.
    let listener = match cx.values.get("proxy.listener").filter(|l| !l.is_empty()) {
        Some(l) => format!(" ({l})"),
        None => String::new(),
    };
    let browse = format!(
        "Passive checks run on in-scope traffic as you browse{listener}, and on its Referers to \
         other hosts."
    );
    let mut button = None;
    let lines = if total > 0 {
        // The filter hides every row (a click shows them all).
        button = Some(Action::Scanner(ScannerCmd::SourceAll));
        vec![
            head(&format!("No {} issues.", tool.source().word())),
            body(&format!("{{scanner.source_all}} shows all {total}.")),
        ]
    } else if tool.tutorial_quiet && tool.issues.iter().any(|o| super::rows::is_passive(&o.view)) {
        // UX should-fix 4: rows held while a chapter runs are not "nothing
        // seen"; they show when it ends.
        vec![
            head("Passive issues wait for the tutorial."),
            body("They show here when this chapter ends."),
        ]
    } else if tool.passive_off() {
        vec![
            head("Passive checks are off (Settings › Passive checks)."),
            body("Active checks: {insertion.toggle} on a request, then pick a check."),
        ]
    } else if tool.scope_unset() {
        vec![
            head("Nothing seen yet."),
            body("Passive checks read in-scope traffic only, and the scope is empty."),
            body("Add a target in Map › scope."),
        ]
    } else {
        vec![
            head("No issues yet."),
            body(&browse),
            body("Active checks: {insertion.toggle} on a request, then pick a check."),
        ]
    };
    let pad = u16::from(rect.height > 4);
    let at = Rect {
        x: rect.x.saturating_add(1),
        y: rect.y.saturating_add(pad),
        width: rect.width.saturating_sub(2),
        height: rect.height.saturating_sub(pad),
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), at);
    if let (Some(action), true) = (button, at.height > 1) {
        hits.node(
            Rect::new(at.x, at.y + 1, at.width, 1),
            Ids::show_all(),
            HitTarget::Button(Box::new(action)),
        );
    }
}

/// The **Seen** card (§4): where a passive issue was seen, in the detail
/// pane while its exchange is not shown; it replaces the Ran card.
fn draw_seen(
    tool: &Scanner,
    row: &IssueRow,
    title: &str,
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let v = &row.view;
    let txn = super::evidence_txn(v);
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let side = match v.primary.as_ref().map(|p| p.side) {
        Some(Side::Request) => "request",
        _ => "response",
    };
    let label = |k: &str| Span::styled(format!("{k:<15}"), theme.muted());
    let value = |s: String| Span::styled(s, theme.base());
    // A third party's request (SR8.a) is filed under the page it left.
    let page = if v.third_party() { "page " } else { "" };
    let at = tool
        .passive_target(row.id)
        .map_or_else(|| "–".to_owned(), |t| format!("{page}{t}"));
    let seen = match txn {
        Some(t) => format!("Seen in #{t} · {at} · {side}"),
        None => format!("Seen · {at} · {side}"),
    };
    let conf = ((v.confidence * 100.0).round() as i64).clamp(0, 100);
    let note = if v.third_party() {
        "An in-scope page caused this request to a host out of scope. Open it to see the bytes."
    } else {
        "It was in scope when it was read. Open it to see the bytes."
    };
    let lines = vec![
        Line::from(vec![label("Result"), value(seen)]),
        Line::from(vec![
            label("Check"),
            value(format!(
                "{} · {} · {conf} %",
                v.check_id,
                sev_word(v.severity)
            )),
        ]),
        Line::from(vec![
            label("Source"),
            value("passive · no request was sent".to_owned()),
        ]),
        Line::raw(""),
        Line::styled(note, theme.muted()),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
}

/// What an inconclusive run's reason says (§7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Inconclusive {
    /// The baseline changed too much between samples.
    Noisy,
    /// The request budget ran out with payloads left.
    Budget,
    /// The Oracle saw nothing for the run's probes (SC3 §4).
    NoReply,
    /// No Oracle backend: nothing was sent (SC3 §3).
    NoOracle,
}

/// The kind of an engine's inconclusive `reason`, when it is one §7 words.
pub(super) fn inconclusive_kind(reason: &str) -> Option<Inconclusive> {
    let r = reason.to_ascii_lowercase();
    if r.contains("noisy") || r.contains("noise") {
        Some(Inconclusive::Noisy)
    } else if r.contains("budget") {
        Some(Inconclusive::Budget)
    } else if r.contains("no out-of-band interaction") {
        Some(Inconclusive::NoReply)
    } else if r.contains("oracle is not running") || r.contains("oracle not ready") {
        Some(Inconclusive::NoOracle)
    } else {
        None
    }
}

/// Where an out-of-band task stands after its run (SC3 §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OobState {
    /// A late hit reopened it.
    Late,
    /// Still listening for late hits: whole minutes left (at least 1).
    Listening(u64),
}

/// The out-of-band state of `task` at `now`, when it has one.
pub(super) fn task_oob_state(task: &ScanTask, now: std::time::SystemTime) -> Option<OobState> {
    let rec = task.record.as_ref()?;
    if rec.late > 0 {
        return Some(OobState::Late);
    }
    let until = rec.listen_until_ms?;
    let now_ms = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let left = until.checked_sub(now_ms).filter(|l| *l > 0)?;
    Some(OobState::Listening(left.div_ceil(60_000).max(1)))
}

/// `listening 2m`, `listening 10m` (the window is at most 10 min).
fn listening_word(min: u64) -> String {
    format!("listening {min}m")
}

/// The Ran card's out-of-band lines (SC3 §2.3, §4): the late verdict, the
/// listening state or the closed window, the interactions and the caveat.
fn oob_lines(tool: &Scanner, task: &ScanTask, cx: &RenderCx, width: usize) -> Vec<Line<'static>> {
    let theme = cx.theme;
    let mut out = Vec::new();
    // The card wraps with `trim`, so every line leads with its label.
    let label = |k: &str| Span::styled(format!("{k:<15}"), theme.muted());
    let pad = || label("Listen");
    let views = task_oast_views(tool, task);
    match task_oob_state(task, cx.now) {
        // The Result line says it (`Matched · late · …`).
        Some(OobState::Late) => {}
        Some(OobState::Listening(min)) => out.push(Line::from(vec![
            pad(),
            Span::styled(
                format!("… listening {min}m more · a late call reopens the scan"),
                theme.muted(),
            ),
        ])),
        None => {
            let silent = matches!(
                &task.state,
                TaskState::Finished {
                    verdict: ScanVerdictView::Inconclusive(r),
                    ..
                } if inconclusive_kind(r) == Some(Inconclusive::NoReply)
            );
            if silent {
                out.push(Line::from(vec![
                    pad(),
                    Span::styled("Listen window closed · nothing arrived", theme.muted()),
                ]));
            }
        }
    }
    for v in &views {
        for r in &v.rows {
            let when = r.late_by_ms.map(super::late_short).unwrap_or_default();
            let text = format!(
                "{:<5} {} from {}  {when}",
                r.channel,
                crate::ui::ellipsize(&r.label, 12),
                r.client
            );
            out.push(Line::from(vec![
                label("Evidence"),
                Span::styled(text.trim_end().to_owned(), theme.base()),
            ]));
        }
    }
    if views.iter().any(|v| v.late_by_ms.is_some()) {
        out.extend(hanging(
            label("Note"),
            "Another request or a person may have fetched it. Late hits are leads.",
            theme.muted(),
            width,
        ));
    }
    out
}

/// The Oracle evidence of task `task`'s issues.
fn task_oast_views<'a>(tool: &'a Scanner, task: &ScanTask) -> Vec<&'a crate::engine::ScanOastView> {
    tool.issues
        .iter()
        .filter(|r| r.task == task.id && task.id != 0)
        .filter_map(|r| tool.oast_of(r.id))
        .collect()
}

/// ` 4 min 12 s after the scan ended` (empty when the gap is unknown).
fn late_gap(tool: &Scanner, task: &ScanTask) -> String {
    task_oast_views(tool, task)
        .iter()
        .find_map(|v| v.late_by_ms)
        .map(|ms| format!(" {} after the scan ended", super::late_words(ms)))
        .unwrap_or_default()
}

/// A layout-only marker the card's `trim` wrap keeps (U+2800 is not
/// whitespace), so a continuation line hangs under its text. It never
/// reaches the screen: [`unhang`] turns it into a space once the card is
/// drawn (QA-2629: copied card text holds plain spaces only).
const HANG: char = '\u{2800}';

/// Replaces every [`HANG`] marker drawn in `area` with a plain space.
fn unhang(frame: &mut Frame, area: Rect) {
    let mut marker = [0u8; 4];
    let marker: &str = HANG.encode_utf8(&mut marker);
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                if cell.symbol() == marker {
                    cell.set_symbol(" ");
                }
            }
        }
    }
}

/// `text` after `head` (a 15-cell label), wrapped to `width` by hand with
/// its continuation lines indented under the text (UX review 6).
fn hanging(head: Span<'static>, text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    let room = width.saturating_sub(15).max(20);
    let mut rows: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        let next = if cur.is_empty() {
            word.chars().count()
        } else {
            cur.chars().count() + 1 + word.chars().count()
        };
        if next > room && !cur.is_empty() {
            rows.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    rows.push(cur);
    let mut head = Some(head);
    rows.into_iter()
        .map(|row| {
            let lead = head.take().unwrap_or_else(|| {
                let mut pad = String::from(HANG);
                pad.push_str(&" ".repeat(14));
                Span::raw(pad)
            });
            Line::from(vec![lead, Span::styled(row, style)])
        })
        .collect()
}

/// The Ran card's plain-words verdict line of an inconclusive run (§7);
/// `listening`: a no-reply run is still listening for late hits (the
/// window is named only then; a closed one says so on its own line).
fn inconclusive_words(reason: &str, sent: usize, budget: usize, listening: bool) -> String {
    match inconclusive_kind(reason) {
        Some(Inconclusive::Noisy) => "Inconclusive · the baseline changed too much between \
             samples to compare. Nothing was ruled out. Try again, or lower Calibrate \
             samples… ({scanner.rerun_edit})"
            .to_owned(),
        Some(Inconclusive::Budget) => format!(
            "Inconclusive · stopped at {sent} of {budget} requests with payloads left. \
             Nothing was ruled out. Raise Max requests… ({{scanner.rerun_edit}})"
        ),
        Some(Inconclusive::NoReply) => {
            let wait = reason_wait_secs(reason);
            let within = wait.map(|w| format!(" in {w} s")).unwrap_or_default();
            let listen = wait
                .filter(|_| listening)
                .map(|w| format!(" (HEXE keeps listening for {})", listen_words(w)))
                .unwrap_or_default();
            format!(
                "Inconclusive · the Oracle saw nothing for {sent} probes{within}. This does \
                 not mean the target is safe: it may fetch later{listen}, or not call out \
                 at all."
            )
        }
        Some(Inconclusive::NoOracle) => "Inconclusive · needs an Oracle backend: nothing \
             was sent. Set [oracle] in Settings › Oracle."
            .to_owned(),
        None => format!("Inconclusive · {reason}. Nothing was ruled out."),
    }
}

/// `dns, http`: each channel of `rows` once, in a fixed order whatever
/// order the interactions came in.
pub(super) fn oracle_channels(rows: &[crate::engine::notice::ScanOastRow]) -> String {
    let mut kinds: Vec<&str> = rows.iter().map(|r| r.channel).collect();
    kinds.sort_unstable_by_key(|c| (channel_rank(c), *c));
    kinds.dedup();
    kinds.join(", ")
}

/// The order evidence channels are named in (`dns, http, smtp`).
fn channel_rank(channel: &str) -> u8 {
    match channel {
        "dns" => 0,
        "http" => 1,
        "smtp" => 2,
        _ => 3,
    }
}

/// The wait an engine no-reply reason names (`… within 10 s …`).
fn reason_wait_secs(reason: &str) -> Option<u64> {
    let rest = reason.split("within ").nth(1)?;
    let n = rest.split(" s").next()?;
    n.trim().parse().ok()
}

/// How long HEXE listens after a wait of `wait` s, in words (the check's
/// wait × 60, at most 10 min; `hexe_core::scanner::late`).
fn listen_words(wait: u64) -> String {
    let secs = wait
        .saturating_mul(60)
        .min(hexe_core::scanner::MAX_LISTEN.as_secs());
    super::late_words(secs.saturating_mul(1000))
}

/// `4,210`: a count with thousands separators (the sweep's chip).
pub(super) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Cells of the Scry mark column, before each task / issue row.
const MARK_W: u16 = 1;

/// A marked row's badge (`A` / `B`, bold on the accent: a glyph, not
/// colour alone) in the row's mark column (blank when unmarked).
fn draw_mark(slot: Option<crate::scry::marks::Slot>, row: Rect, frame: &mut Frame, theme: &Theme) {
    use ratatui::style::Modifier;
    let Some(slot) = slot else {
        return;
    };
    if row.width == 0 {
        return;
    }
    let style = Style::default()
        .bg(theme.accent)
        .fg(theme.accent_fg)
        .add_modifier(Modifier::BOLD);
    frame
        .buffer_mut()
        .set_string(row.x, row.y, slot.label(), style);
}

/// The Issues columns at a row width (§2, §9): the fixed lead (`▸`, sev,
/// conf, the source chip, `×N`), then check, target and point; the point
/// sheds first, then the target. The chip is one letter below 60 cells
/// (the 80×24 stacked pane), the short word below 90, spelled out from
/// there.
struct IssueCols {
    chip: usize,
    check: usize,
    target: usize,
    point: usize,
}

impl IssueCols {
    fn fit(w: usize) -> Self {
        // The list column at 200 columns spells the source too (UX nit).
        let full = 80;
        let chip = if w < 60 {
            1
        } else if w < full {
            3
        } else {
            7
        };
        // `▸ ` + sev(4) + ` ` + conf(4) + ` ` + chip + ` ` + count(3) + ` `.
        let lead = 2 + 5 + 5 + chip + 1 + 4;
        let rest = w.saturating_sub(lead);
        let point = if rest >= 60 { 16 } else { 0 };
        let target = if rest >= 44 { 22 } else { 0 };
        let used = point + usize::from(point > 0) + target + usize::from(target > 0);
        Self {
            chip,
            check: rest.saturating_sub(used).max(1),
            target,
            point,
        }
    }

    /// The chip's word for a source.
    fn chip_word(&self, passive: bool) -> &'static str {
        match (self.chip, passive) {
            (1, false) => "A",
            (1, true) => "P",
            (3, false) => "act",
            (3, true) => "pas",
            (_, false) => "active",
            (_, true) => "passive",
        }
    }
}

/// The Issues column header (muted), aligned to [`issue_line`].
fn issues_header<'a>(theme: &Theme, cols: &IssueCols) -> Line<'a> {
    let muted = theme.muted();
    let mut text = format!(
        "   {} {:>4} {} {:>3} {}",
        col("sev", 4),
        "conf",
        col(&"src"[..cols.chip.min(3)], cols.chip),
        "×",
        col("check", cols.check)
    );
    if cols.target > 0 {
        text.push_str(&format!(" {}", col("target", cols.target)));
    }
    if cols.point > 0 {
        text.push_str(&format!(" {}", col("point", cols.point)));
    }
    Line::from(Span::styled(text, muted))
}

/// `·` for one occurrence, `99+` past 99.
fn count_text(n: usize) -> String {
    match n {
        0 | 1 => "·".to_owned(),
        2..=99 => n.to_string(),
        _ => "99+".to_owned(),
    }
}

/// `#21` for an issue's evidence transaction.
fn txn_text(v: &crate::engine::ScanIssueView) -> String {
    v.primary
        .as_ref()
        .map(|p| p.txn)
        .or_else(|| v.txns.first().copied())
        .map_or_else(String::new, |t| format!("#{t}"))
}

/// One issue row: `▸ sev conf src ×N check target point` (a variant leads
/// its check column with what differs, `#21 <payload>`).
fn issue_line(
    tool: &Scanner,
    row: &super::rows::Row,
    cols: &IssueCols,
    base: Style,
    cx: &RenderCx,
) -> Line<'static> {
    let theme = cx.theme;
    let Some(best) = tool.issues.get(row.best()) else {
        return Line::default();
    };
    let v = &best.view;
    let glyph = if tool.is_expanded(&row.key) {
        "▾"
    } else {
        "▸"
    };
    let conf = ((row.confidence * 100.0).round() as i64).clamp(0, 100);
    let chip_style = if row.passive {
        theme.muted().patch(base)
    } else {
        base
    };
    let check = if row.variant {
        let payload = if v.payload.is_empty() {
            "–"
        } else {
            v.payload.as_str()
        };
        format!("{} {payload}  {}", txn_text(v), v.name)
    } else {
        v.name.clone()
    };
    // SC3 §2.2: a row with a late occurrence says so by the word and `!`.
    let check = if row
        .members
        .iter()
        .filter_map(|i| tool.issues.get(*i))
        .any(|o| tool.late_ms_of(o.id).is_some())
    {
        format!("! late · {check}")
    } else {
        check
    };
    let mut spans = vec![
        Span::styled(format!("{glyph} "), theme.muted().patch(base)),
        Span::styled(
            col(sev_word(row.severity), 4),
            severity_style(row.severity, theme).patch(base),
        ),
        Span::styled(format!(" {conf:>4}"), base),
        Span::styled(
            format!(" {}", col(cols.chip_word(row.passive), cols.chip)),
            chip_style,
        ),
        Span::styled(
            format!(" {:>3}", count_text(row.count())),
            theme.muted().patch(base),
        ),
        Span::styled(format!(" {}", col(&check, cols.check)), base),
    ];
    if cols.target > 0 {
        let target = issue_target(tool, row);
        spans.push(Span::styled(
            format!(" {}", col(&target, cols.target)),
            theme.muted().patch(base),
        ));
    }
    if cols.point > 0 {
        let point = if row.passive {
            "–".to_owned()
        } else {
            tool.task_of(best)
                .map_or_else(|| v.context.clone(), ScanTask::point_text)
        };
        spans.push(Span::styled(
            format!(" {}", col(&point, cols.point)),
            theme.muted().patch(base),
        ));
    }
    Line::from(spans)
}

/// Where an Issues row ran or was seen: `host path` (the target's text).
pub(super) fn issue_target(tool: &Scanner, row: &super::rows::Row) -> String {
    let Some(best) = tool.issues.get(row.best()) else {
        return String::new();
    };
    let v = &best.view;
    if row.passive {
        // The host, and the path when the book key has one (QA-2615).
        let path = crate::engine::passive::passive_context_path(&v.context);
        tool.passive_target(best.id).map_or_else(String::new, |t| {
            format!("{} {path}", t.authority()).trim_end().to_owned()
        })
    } else {
        tool.task_of(best)
            .and_then(|t| t.record.as_ref())
            .map_or_else(String::new, |r| {
                let path = r.spec.base.as_ref().map(request_path).unwrap_or_default();
                format!("{} {path}", r.spec.target.authority())
            })
    }
}

/// An occurrence's words: `#txn · task #N (or passive) · conf · payload`.
pub(super) fn occurrence_text(tool: &Scanner, occ: &IssueRow) -> String {
    let v = &occ.view;
    let from = if super::rows::is_passive(v) {
        "passive".to_owned()
    } else {
        match tool.task_of(occ).and_then(ScanTask::number) {
            Some(n) => format!("task #{n}"),
            None => format!("scan {}", occ.task),
        }
    };
    let what = if v.payload.is_empty() {
        "–"
    } else {
        v.payload.as_str()
    };
    format!(
        "{} · {from} · {:.2} · {what}",
        txn_text(v),
        v.confidence.clamp(0.0, 1.0)
    )
}

/// One occurrence under an expanded row (§2.1): `#txn · task #N (or
/// passive) · conf · payload`.
fn occurrence_line(
    tool: &Scanner,
    row: &super::rows::Row,
    m: usize,
    base: Style,
    cx: &RenderCx,
    width: usize,
) -> Line<'static> {
    let theme = cx.theme;
    let Some(occ) = row.members.get(m).and_then(|i| tool.issues.get(*i)) else {
        return Line::default();
    };
    let text = format!("    {}", occurrence_text(tool, occ));
    Line::from(Span::styled(
        col(&text, width),
        theme.tint(base, theme.accent, false),
    ))
}

/// The path of a request line, its query dropped (`/search`).
fn request_path(msg: &hexe_core::http::HttpMessage) -> String {
    let line = request_line(msg);
    let path = line.split_whitespace().nth(1).unwrap_or_default();
    path.split('?').next().unwrap_or_default().to_owned()
}

fn sev_word(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "crit",
        Severity::High => "high",
        Severity::Medium => "med",
        Severity::Low => "low",
        Severity::Info | Severity::None => "info",
    }
}

/// The detail pane's drawn title for `card`: `Ran · #3`, `Seen · #41`,
/// `Issue detail · <stop> · request`; a strip names the stop shown (SC5:
/// `b response · hexeFALSE · #44`, `step 2 of 2 · original · …`) and diff
/// mode says so.
pub(super) fn detail_title(tool: &Scanner, card: &DetailCard<'_>) -> String {
    match card {
        DetailCard::Ran(task) => {
            return task
                .number()
                .map_or_else(|| "Issue detail".to_owned(), |n| format!("Ran · #{n}"));
        }
        DetailCard::Seen(row) => {
            return match super::evidence_txn(&row.view) {
                Some(t) => format!("Seen · #{t}"),
                None => "Seen".to_owned(),
            };
        }
        DetailCard::Reason(..) | DetailCard::Placeholder => return "Issue detail".to_owned(),
        DetailCard::Evidence => {}
    }
    let side = match tool.view() {
        Side::Request => "request",
        Side::Response => "response",
    };
    match tool.strip().and_then(|s| s.shown().map(|st| (s, st))) {
        Some((s, _)) if s.diff.is_some() => "Issue detail · b against a".to_owned(),
        Some((s, st)) => match &s.kind {
            super::strip::StripKind::Pair { a, b } => {
                let payload = match st.label.as_str() {
                    "a" => format!(" · {a}"),
                    "b" => format!(" · {b}"),
                    _ => String::new(),
                };
                format!("Issue detail · {} {side}{payload} · #{}", st.label, st.txn)
            }
            super::strip::StripKind::Steps => match s.step_title(st) {
                Some(t) => format!("Issue detail · {t} · {side} · #{}", st.txn),
                None => format!("Issue detail · {side} · #{}", st.txn),
            },
        },
        None => format!("Issue detail · {side}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_detail(
    tool: &Scanner,
    index: TabId,
    title: &str,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let mut inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The selected issue's payload and the check's "verify" line, on the last
    // row of the pane (only when there is something to say and room for it).
    let past = tool.evidence().mark_past_view().map(|at| {
        format!(
            " match at byte {at} is past the {} KiB view",
            crate::ui::roles::message::VIEW_CAP / 1024
        )
    });
    // SC3 §2.3: an out-of-band issue names its interactions and the way to
    // open them in Oracle.
    let oracle = tool
        .issues()
        .get(tool.sel_issue())
        .and_then(|row| tool.oast_of(row.id))
        .and_then(|o| {
            let first = o.rows.first()?;
            let late = o
                .late_by_ms
                .map(|ms| format!(" · late {}", super::late_short(ms)))
                .unwrap_or_default();
            Some(format!(
                " oracle · {} from {}{late}",
                oracle_channels(&o.rows),
                first.client
            ))
        });
    // SC8.c: a stored-input surfacing names both of its transactions.
    let traced = tool.issues().get(tool.sel_issue()).and_then(|row| {
        let t = tool.traced_of(row.id)?;
        let (plant, seen) = match row.view.txns.as_slice() {
            [plant, .., seen] => (*plant, *seen),
            _ => return None,
        };
        Some(format!(
            " stored input · planted in #{plant} · surfaced in #{seen} · late {}",
            super::late_short(t.late_by_ms)
        ))
    });
    let note = past.or(oracle).or(traced).or_else(|| {
        tool.issues().get(tool.sel_issue()).and_then(|row| {
            let v = &row.view;
            match (&v.verify, v.payload.is_empty()) {
                (Some(verify), _) => Some(format!(" verify · {verify}")),
                (None, false) => Some(format!(" payload · {}", v.payload)),
                (None, true) => None,
            }
        })
    });
    if let (Some(note), true) = (note, inner.height >= 4) {
        let row = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
        frame.render_widget(
            Paragraph::new(col(&note, usize::from(inner.width))).style(theme.muted()),
            row,
        );
        inner.height -= 1;
    }
    if let Some(s) = tool.strip() {
        if inner.height >= 4 {
            draw_strip(
                s,
                Rect::new(inner.x, inner.y, inner.width, 1),
                frame,
                hits,
                theme,
            );
            inner.y += 1;
            inner.height -= 1;
            if s.kind == super::strip::StripKind::Steps && inner.height >= 4 {
                draw_thread(
                    s,
                    Rect::new(inner.x, inner.y, inner.width, 1),
                    frame,
                    hits,
                    theme,
                );
                inner.y += 1;
                inner.height -= 1;
            }
        }
        if let Some(d) = &s.diff {
            draw_diff(d, inner, frame, theme);
            return;
        }
    }
    let ev = tool.evidence();
    let nodes = hits.nodes;
    match nodes.get(Ids::viewer()).filter(|_| ev.record().is_some()) {
        // The exchange: the message role draws the view switch in the
        // pane's rule and the bytes with the caret.
        Some(node) => {
            use crate::ui::roles::message;
            message::draw_switch(
                nodes.tree(),
                node,
                &nodes.actions(),
                rect,
                frame,
                hits.map,
                theme,
            );
            if let Some(view) =
                message::draw_pane(nodes.tree(), node, ev.pane(), inner, frame, hits.map, theme)
            {
                hits.note(index, DETAIL, crate::hit::LayoutNote::Editor(view));
            }
        }
        // Still loading: the empty viewer.
        None => {
            let view = ev
                .editor()
                .render(inner, frame.buffer_mut(), theme, focused);
            hits.note(index, DETAIL, crate::hit::LayoutNote::Editor(view));
        }
    }
    // The evidence highlight, for the tutorial (Q7): the overlay's cells.
    let spans: Vec<hexe_core::http::Span> = ev.editor().overlays().iter().map(|o| o.span).collect();
    if let Some((_, r)) = ev.editor().point_cells(&spans).first() {
        hits.name(*r, crate::tutorial::anchor::Region::Evidence);
    }
}

/// Draws the reason for a no-issue task into the detail pane (QA-1150): the
/// kind (`Scan refused`, `Inconclusive`, `Cancelled`) and the engine's reason,
/// wrapped. Scope refusals read as plainly as the engine phrased them.
fn draw_reason(
    kind: &str,
    reason: &str,
    title: &str,
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let lines = vec![
        Line::from(Span::styled(
            kind.to_owned(),
            severity_style(Severity::Medium, theme),
        )),
        Line::raw(""),
        Line::from(Span::styled(reason.to_owned(), theme.base())),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
}

/// Fits `s` to exactly `width` display columns: padded with spaces when short,
/// cut with a trailing `…` when long so a truncation always shows. Width is
/// measured in terminal cells (via [`crate::ui::width`]), not `char`s, so a
/// wide character does not push the later columns out of alignment.
fn col(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let max = u16::try_from(width).unwrap_or(u16::MAX);
    let cells = crate::ui::width(s);
    if cells <= max {
        let mut out = s.to_owned();
        out.extend(std::iter::repeat_n(' ', usize::from(max - cells)));
        out
    } else {
        let cut = crate::ui::ellipsize(s, max);
        let pad = usize::from(max.saturating_sub(crate::ui::width(&cut)));
        let mut out = cut;
        out.extend(std::iter::repeat_n(' ', pad));
        out
    }
}

/// One strip piece: its text, its style and the node + press it places.
type StripPart = (String, Style, Option<(NodeId, Action)>);

/// The SC5 pair or step strip: one row of click targets over the viewer
/// (`docs/ux/scanner-params.md` §4–§5). The shown stop is bold, the
/// others muted; at 80 columns sizes go first, then the status words,
/// never the payloads.
fn draw_strip(
    s: &super::strip::Strip,
    r: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    use super::strip::StripKind;
    let wide = r.width >= 100;
    let mut parts: Vec<StripPart> = Vec::new();
    for (i, st) in s.stops.iter().enumerate() {
        let shown = i == s.at;
        let style = if shown {
            theme.base().add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            theme.muted()
        };
        let click = Some((
            Ids::stop(i),
            Action::Scanner(ScannerCmd::StripStop(u8::try_from(i).unwrap_or(u8::MAX))),
        ));
        let lead = if shown { "▸ " } else { "  " };
        let text = match &s.kind {
            StripKind::Pair { a, b } => {
                let payload = match st.label.as_str() {
                    "a" => format!(" {a}"),
                    "b" => format!(" {b}"),
                    _ => String::new(),
                };
                let size = s
                    .response_word(st.txn)
                    .filter(|_| wide)
                    .map(|w| format!("  {w}"))
                    .unwrap_or_default();
                format!("{lead}{}{payload}{size}", st.label)
            }
            StripKind::Steps => format!("{lead}{} · #{}", s.step_word(st), st.txn),
        };
        parts.push((text, style, click));
        // The pair's verdict words after `a` and `b`.
        if let StripKind::Pair { .. } = s.kind {
            let word = match st.label.as_str() {
                "a" => s.a_like_baseline().map(|same| {
                    if same {
                        (if wide { " · same as baseline" } else { " ≈" }, theme.ok)
                    } else {
                        (if wide { " · differs" } else { " ≠" }, theme.warn)
                    }
                }),
                "b" => s.b_differs().map(|d| {
                    if d {
                        (if wide { " · differs" } else { " ≠" }, theme.warn)
                    } else {
                        (if wide { " · same as a" } else { " ≈" }, theme.ok)
                    }
                }),
                _ => None,
            };
            if let Some((w, c)) = word {
                parts.push((w.to_owned(), Style::default().fg(c), None));
            }
        }
        parts.push(("   ".to_owned(), Style::default(), None));
    }
    if s.is_pair() {
        let label = if s.diff.is_some() {
            "▸ response"
        } else {
            "▸ diff"
        };
        parts.push((
            label.to_owned(),
            Style::default().fg(theme.accent),
            Some((Ids::diff(), Action::Scanner(ScannerCmd::EvidenceDiff))),
        ));
    }
    let mut x = r.x;
    for (text, style, click) in parts {
        let w = crate::ui::width(&text);
        if x >= r.right() {
            break;
        }
        let w = w.min(r.right() - x);
        let cell = Rect::new(x, r.y, w, 1);
        frame.render_widget(
            Paragraph::new(crate::ui::ellipsize(&text, w)).style(style),
            cell,
        );
        if let Some((id, a)) = click {
            hits.node(cell, id, HitTarget::Button(Box::new(a)));
        }
        x += w;
    }
}

/// The step strip's marker thread (§5): `marker … planted by #41 (step 1,
/// <context>) ▸ found in #42 response`; the right half goes first.
fn draw_thread(
    s: &super::strip::Strip,
    r: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    let Some(plant) = s.planting() else {
        return;
    };
    let found = s.stops.iter().rev().find(|st| st.txn != plant.txn);
    let left = format!(
        " marker {}  planted by #{} ({}, {})",
        s.marker,
        plant.txn,
        s.step_word(plant),
        s.context
    );
    let right = found.map(|f| format!("  ▸ found in #{} response", f.txn));
    let lw = crate::ui::width(&left).min(r.width);
    let cell = Rect::new(r.x, r.y, lw, 1);
    frame.render_widget(
        Paragraph::new(crate::ui::ellipsize(&left, lw)).style(theme.muted()),
        cell,
    );
    if let Some(i) = s.stops.iter().position(|st| st.txn == plant.txn) {
        hits.node(
            cell,
            Ids::stop(i),
            HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::StripStop(
                u8::try_from(i).unwrap_or(u8::MAX),
            )))),
        );
    }
    if let (Some(right), Some(f)) = (right, found) {
        let rw = crate::ui::width(&right);
        if lw + rw <= r.width {
            let cell = Rect::new(r.x + lw, r.y, rw, 1);
            frame.render_widget(Paragraph::new(right).style(theme.muted()), cell);
            if let Some(i) = s.stops.iter().position(|st| st.txn == f.txn) {
                hits.node(
                    cell,
                    Ids::stop(i),
                    HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::StripStop(
                        u8::try_from(i).unwrap_or(u8::MAX),
                    )))),
                );
            }
        }
    }
}

/// The pair diff (§4): `+`/`-` lines on the Comparer's `diff.add` /
/// `diff.remove` backgrounds, dynamic lines muted with `~`, a footer with
/// the counts. A view: the bytes are never edited.
fn draw_diff(d: &super::strip::PairDiff, r: Rect, frame: &mut Frame, theme: &Theme) {
    use super::strip::PairDiff;
    let PairDiff::Lines {
        lines,
        differ,
        ignored,
    } = d
    else {
        frame.render_widget(
            Paragraph::new(" too large to diff · showing the response").style(theme.muted()),
            Rect::new(r.x, r.y, r.width, 1.min(r.height)),
        );
        return;
    };
    if r.height == 0 {
        return;
    }
    let body = r.height.saturating_sub(1);
    let mut out: Vec<Line> = Vec::new();
    if *differ == 0 {
        out.push(Line::from(Span::styled(
            " no lines differ after ignoring dynamic content",
            theme.muted(),
        )));
    }
    for l in lines
        .iter()
        .take(usize::from(body).saturating_sub(out.len()))
    {
        let text = crate::ui::escape::escaped_text(&l.text);
        let style = match l.mark {
            '+' => Style::default().bg(theme.diff_add).fg(theme.text),
            '-' => Style::default().bg(theme.diff_remove).fg(theme.text),
            '~' => theme.muted(),
            _ => theme.base(),
        };
        out.push(Line::from(Span::styled(
            format!("{} {text}", l.mark),
            style,
        )));
    }
    frame.render_widget(Paragraph::new(out), Rect::new(r.x, r.y, r.width, body));
    let lines_word = if *differ == 1 {
        "1 line differs".to_owned()
    } else {
        format!("{differ} lines differ")
    };
    let footer = format!(" {lines_word} · {ignored} ignored as dynamic");
    frame.render_widget(
        Paragraph::new(footer).style(theme.muted()),
        Rect::new(r.x, r.y + body, r.width, 1),
    );
}
