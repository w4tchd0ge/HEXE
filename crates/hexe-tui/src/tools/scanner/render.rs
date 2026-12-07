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
use crate::shell::Shell;
use crate::theme::{Sev, Theme};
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
pub(super) fn pane_rects(tool: &Scanner, area: Rect, shell: Shell) -> Vec<Rect> {
    tool.panes().rects_in(area, shell)
}

/// Draws the whole tool.
pub(super) fn render(
    tool: &Scanner,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let shell = cx.theme.shell;
    let rects = pane_rects(tool, area, shell);
    // Pane hits first, then the resize gutter on top of the shared border, so
    // the gutter is grabbable but still below the pane controls drawn next.
    for (pane, rect) in rects.iter().enumerate() {
        hits.push(*rect, HitTarget::Pane { tool: index, pane });
    }
    let fitted = tool.panes().fit(area, shell);
    crate::tools::note_gutters(hits, index, area, &fitted.gutter_rects(), shell);
    let focus = tool.panes().focus();
    for (pane, rect) in rects.iter().enumerate() {
        let focused = cx.show_focus && pane == focus;
        if pane_empty(tool, pane) {
            // A selected task that produced no issue (out of scope, inconclusive,
            // cancelled) shows its reason in the detail pane, not the bare
            // placeholder, so the user can tell why nothing matched (QA-1150).
            if pane == DETAIL {
                // SC2 §4: a passive issue's Seen card replaces the Ran card.
                if focus != TASKS {
                    if let Some(row) = tool
                        .selected_issue()
                        .filter(|r| super::rows::is_passive(&r.view))
                    {
                        draw_seen(tool, row, *rect, frame, cx, focused);
                        continue;
                    }
                }
                // Q5: a task that kept what it ran shows its Ran card.
                if let Some(task) = tool.selected_task().filter(|t| t.record.is_some()) {
                    draw_ran(tool, task, *rect, frame, cx, focused);
                    continue;
                }
                if let Some((kind, reason)) = tool.selected_task().and_then(task_reason) {
                    draw_reason(kind, &reason, *rect, frame, cx, focused);
                    continue;
                }
            }
            let chain = tool.pane_chain(pane);
            // A reloaded task with issues has no rows in memory: say where
            // they are rather than "No issues yet" (issue rows are not kept
            // across a restart, only the counts).
            if pane == ISSUES {
                if let Some(n) = tool.selected_task().map(|t| tool.unlisted_issues(t)) {
                    if n > 0 && tool.sweep().is_none() {
                        draw_unlisted(n, &chain, *rect, frame, hits, cx, focused);
                        continue;
                    }
                }
                // SC2 §5: the Issues pane keeps its title (the source word)
                // and says what comes next.
                draw_issues(tool, index, *rect, frame, hits, cx, focused);
                continue;
            }
            crate::tools::render_placeholder_pane(tool.panes(), pane, &chain, *rect, frame, cx);
            continue;
        }
        match pane {
            TASKS => draw_tasks(tool, index, *rect, frame, hits, cx, focused),
            ISSUES => draw_issues(tool, index, *rect, frame, hits, cx, focused),
            DETAIL => draw_detail(tool, index, *rect, frame, hits, cx, focused),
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
fn draw_unlisted(
    n: u32,
    chain: &[crate::keymap::Context],
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    use ratatui::layout::Alignment;
    use ratatui::style::Modifier;
    let theme = cx.theme;
    let block = pane_block("Issues", focused, theme);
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
        hits.push(
            Rect::new(body.x, body.y + 1, body.width, 1),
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
}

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
            };
        }
        let check = (rem * 44 / 100).max(16);
        Self {
            check: check.saturating_sub(1),
            point: rem - check,
            issues,
            state,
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
        TaskState::Interrupted { .. } => Style::default().fg(theme.warn),
        TaskState::Finished { .. } | TaskState::Cancelled { .. } => theme.muted(),
    };
    (state_symbol(state, plain), style)
}

/// The glyph of [`state_glyph`] alone (the rail's bench, which has no
/// theme to hand).
pub(super) fn state_symbol(state: &TaskState, plain: bool) -> &'static str {
    let (uni, ascii) = match state {
        TaskState::Running => ("↻", "r"),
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

fn sev_upper(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "CRIT",
        Severity::High => "HIGH",
        Severity::Medium => "MED",
        Severity::Low => "LOW",
        Severity::Info | Severity::None => "INFO",
    }
}

fn draw_tasks(
    tool: &Scanner,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    use ratatui::style::Modifier;
    let theme = cx.theme;
    let running = tool
        .tasks()
        .iter()
        .filter(|t| matches!(t.state, TaskState::Running))
        .count();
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
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 {
        return;
    }
    let w = usize::from(inner.width);
    let cols = TaskCols::fit(w);
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    // Column header (muted).
    let mut head = format!("{:LEAD$}{}", "  #", col("Check", cols.check + 1));
    if cols.point > 0 {
        head.push_str(&col("Point", cols.point));
    }
    head.push_str(&col("Requests", REQ_W));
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
    let body_h = inner.height - 1;
    // Keep the selected row in view.
    let rows = usize::from(body_h);
    let first = tool.sel_task().saturating_sub(rows.saturating_sub(1));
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
        spans.push(Span::styled(
            col(&task.requests_text(), REQ_W),
            req_style.patch(base),
        ));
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
            let word = task.state.word();
            let style = match &task.state {
                TaskState::Running => theme.base().add_modifier(Modifier::BOLD),
                TaskState::Rejected(_) => Style::default().fg(theme.warn),
                _ => theme.muted(),
            };
            spans.push(Span::styled(col(word, STATE_W), style.patch(base)));
        }
        let row = Rect::new(inner.x, y, inner.width, 1);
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
        hits.push(
            row,
            HitTarget::Row {
                tool: index,
                pane: TASKS,
                row: i as u64,
            },
        );
    }
}

/// The **Ran** card (menu-layout §5.1): what the selected task ran, then
/// how it went, in the detail pane while no issue is shown.
fn draw_ran(
    tool: &Scanner,
    task: &ScanTask,
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let Some(rec) = &task.record else {
        return;
    };
    let title = format!("Ran · #{}", rec.number);
    let block = pane_block(&title, focused, theme);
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
    let result = match (inconclusive, task_reason(task)) {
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
    let mut lines = vec![Line::from(vec![
        label("Result"),
        Span::styled(result, result_style),
    ])];
    if let Some((reason, sent)) = inconclusive {
        let chain = tool.pane_chain(TASKS);
        let words = inconclusive_words(reason, sent, rec.budget);
        let filled = crate::tools::fill_marked(&words, &chain, &cx.labels, &cx.values);
        let mut l = filled.line(theme.base(), theme);
        l.spans.insert(0, Span::raw(" ".repeat(15)));
        lines.push(l);
    }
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
fn draw_issues(
    tool: &Scanner,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let total = tool.all_rows().len();
    let rows = tool.rows();
    let lines = tool.lines_of(&rows);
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
    let word = format!("source: {}", tool.source().word());
    // UX should-fix 1: under the lens the filter is the context line's
    // chip; the classic title carries it (and keeps it at every width).
    let lens = theme.shell.is_lens();
    if !lens {
        title.push_str(&format!(" · {word}"));
    }
    // §4: passive checks off shows in the title (`!`, not colour alone).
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
            let room = rect
                .width
                .saturating_sub(crate::ui::width(&title))
                .saturating_sub(12);
            if crate::ui::width(&name) <= room {
                title = format!("{title} · {name}");
            }
        }
    }
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // §3: a click on the source word cycles the filter.
    if let Some(x) = find_in_row(frame.buffer_mut(), rect, &word) {
        hits.push(
            Rect::new(x, rect.y, crate::ui::width(&word), 1),
            HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::SourceNext))),
        );
    }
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
            hits.push(
                Rect::new(x, body.y, sw_w.min(body.right() - x), 1),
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
    let width = body.width.saturating_sub(MARK_W);
    let cols = IssueCols::fit(usize::from(width), lens);
    frame.render_widget(
        Paragraph::new(issues_header(theme, &cols)).style(theme.base()),
        Rect::new(body.x, body.y, body.width, 1),
    );
    let body_y = body.y + 1;
    let body_h = body.height - 1;
    let sel = tool.sel_issue();
    let first = (sel + 1).saturating_sub(usize::from(body_h.max(1)));
    for (i, line) in lines.iter().enumerate().skip(first) {
        let y = body_y + u16::try_from(i - first).unwrap_or(u16::MAX);
        if y >= body_y + body_h {
            break;
        }
        let selected = i == sel;
        let band = selected && (focused || !theme.reverse_states());
        let base = if band { theme.selected() } else { theme.base() };
        let row = Rect::new(body.x, y, body.width, 1);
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
        hits.push(
            row,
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
            hits.push(
                Rect::new(row.x + MARK_W, y, 1, 1),
                HitTarget::Button(Box::new(Action::Scanner(cmd))),
            );
        }
    }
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
        hits.push(
            row,
            HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::OpenTraffic))),
        );
    }
}

/// The first column of `rect`'s top row where `needle` is drawn.
fn find_in_row(buf: &ratatui::buffer::Buffer, rect: Rect, needle: &str) -> Option<u16> {
    let mut row = String::new();
    let mut xs = Vec::new();
    for x in rect.left()..rect.right() {
        let sym = buf.cell((x, rect.y)).map_or(" ", |c| c.symbol());
        for _ in sym.chars() {
            xs.push(x);
        }
        row.push_str(sym);
    }
    let at = row.find(needle)?;
    let chars = row.get(..at)?.chars().count();
    xs.get(chars).copied()
}

/// The Issues pane with no line to show (§5): each state says what comes
/// next; the keys are the live ones.
fn draw_issues_empty(
    tool: &Scanner,
    total: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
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
    let browse = match cx.values.get("proxy.listener").filter(|l| !l.is_empty()) {
        Some(l) => format!("Passive checks run on in-scope traffic as you browse ({l})."),
        None => "Passive checks run on in-scope traffic as you browse.".to_owned(),
    };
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
        hits.push(
            Rect::new(at.x, at.y + 1, at.width, 1),
            HitTarget::Button(Box::new(action)),
        );
    }
}

/// The **Seen** card (§4): where a passive issue was seen, in the detail
/// pane while its exchange is not shown; it replaces the Ran card.
fn draw_seen(
    tool: &Scanner,
    row: &IssueRow,
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let v = &row.view;
    let txn = super::evidence_txn(v);
    let title = match txn {
        Some(t) => format!("Seen · #{t}"),
        None => "Seen".to_owned(),
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let side = match v.primary.as_ref().map(|p| p.side) {
        Some(Side::Request) => "request",
        _ => "response",
    };
    let label = |k: &str| Span::styled(format!("{k:<15}"), theme.muted());
    let value = |s: String| Span::styled(s, theme.base());
    let at = tool
        .passive_target(row.id)
        .map_or_else(|| "–".to_owned(), ToString::to_string);
    let seen = match txn {
        Some(t) => format!("Seen in #{t} · {at} · {side}"),
        None => format!("Seen · {at} · {side}"),
    };
    let conf = ((v.confidence * 100.0).round() as i64).clamp(0, 100);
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
        Line::styled(
            "Passive checks read in-scope traffic only. Open it to see the bytes.",
            theme.muted(),
        ),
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
}

/// The kind of an engine's inconclusive `reason`, when it is one §7 words.
pub(super) fn inconclusive_kind(reason: &str) -> Option<Inconclusive> {
    let r = reason.to_ascii_lowercase();
    if r.contains("noisy") || r.contains("noise") {
        Some(Inconclusive::Noisy)
    } else if r.contains("budget") {
        Some(Inconclusive::Budget)
    } else {
        None
    }
}

/// The Ran card's plain-words verdict line of an inconclusive run (§7).
fn inconclusive_words(reason: &str, sent: usize, budget: usize) -> String {
    match inconclusive_kind(reason) {
        Some(Inconclusive::Noisy) => "Inconclusive · the baseline changed too much between \
             samples to compare. Nothing was ruled out. Try again, or lower Calibrate \
             samples… ({scanner.rerun_edit})"
            .to_owned(),
        Some(Inconclusive::Budget) => format!(
            "Inconclusive · stopped at {sent} of {budget} requests with payloads left. \
             Nothing was ruled out. Raise Max requests… ({{scanner.rerun_edit}})"
        ),
        None => format!("Inconclusive · {reason}. Nothing was ruled out."),
    }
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
    fn fit(w: usize, lens: bool) -> Self {
        // The lens list column is narrower than a classic pane at the same
        // screen width: at 200 columns it spells the source too (UX nit).
        let full = if lens { 80 } else { 90 };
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
        let target = if row.passive {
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
        };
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
    let text = format!(
        "    {} · {from} · {:.2} · {what}",
        txn_text(v),
        v.confidence.clamp(0.0, 1.0)
    );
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

fn draw_detail(
    tool: &Scanner,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let side = match tool.view() {
        Side::Request => "request",
        Side::Response => "response",
    };
    let title = format!("Issue detail · {side}");
    let block = pane_block(&title, focused, theme);
    let mut inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The selected issue's payload and the check's "verify" line, on the last
    // row of the pane (only when there is something to say and room for it).
    let past = tool.evidence().mark_past_view().map(|at| {
        format!(
            " match at byte {at} is past the {} KiB view",
            crate::tools::evidence::EvidenceView::VIEW_CAP_KIB
        )
    });
    let note = past.or_else(|| {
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
    let ev = tool.evidence();
    let view = ev.render(inner, frame.buffer_mut(), theme, focused);
    hits.note(index, DETAIL, crate::hit::LayoutNote::Editor(view));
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
    rect: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let block = pane_block("Issue detail", focused, theme);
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
