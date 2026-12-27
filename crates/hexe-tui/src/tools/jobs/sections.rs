//! The chosen host's jobs and scans as sections (`docs/ux/jobs.md` §12.3):
//! what each one says ([`facts`], shared by the drawing, the tree and the
//! scrolling), and how it is drawn.
//!
//! ```text
//! ▌ ✓ nmap  :8080                         14:01 · 1m 34s
//! ▌    Show in Map →    Run again…   asks first · for shop.localhost
//! ▌   + 5432/tcp  postgresql · PostgreSQL DB 15.6     new
//! ▌     22/tcp    ssh · OpenSSH 9.7p1               known
//! ▌   24 lines of output ›
//! ```
//!
//! Labels, targets, results, error lines and issue names are untrusted:
//! they are drawn through the escape model. Only the sections on screen
//! are laid out.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::findings::Severity;
use hexe_core::jobs::{JobProgress, JobState, JobSummary, Stream};
use hexe_core::scanner::TaskState;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::JobsCmd;
use super::hosts::{HostKey, Item};
use super::render::{self, escaped};
use super::tree::Ids;
use super::{Jobs, SLOT_ROWS, TABLE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::columns;
use crate::tools::scanner::ScannerCmd;
use crate::tools::tab::TabId;
use crate::ui::escape::escaped_text;
use crate::ui::width;

/// Results a section shows while it is not selected.
const FEW: usize = 3;
/// Rows a failure's reason takes: the whole of it in the selected section
/// (its text is capped where it is stored), one elsewhere.
const REASON_ROWS: usize = 6;
/// Output lines a running job's section shows where the output has no pane
/// of its own.
const TAIL: usize = 2;
/// Cells before a section's text: the selection bar and the glyph.
const INDENT: u16 = 4;
/// Cells of the progress bar.
const BAR: u16 = 20;

/// How a line of a section reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// Plain text.
    Plain,
    /// A quiet fact.
    Muted,
    /// Something went wrong.
    Bad,
    /// It ended, but needs a look.
    Warn,
    /// A line of the tool's output.
    Tail(Stream),
}

/// A button of the selected section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Press {
    /// Its key in the tree.
    pub key: &'static str,
    /// Its label.
    pub label: &'static str,
    /// What it does.
    pub action: Action,
}

/// One thing a section says.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Fact {
    /// The buttons, and the note after them.
    Buttons(Vec<Press>, String),
    /// How far the tool says it is.
    Progress(JobProgress),
    /// A line of text (untrusted unless HEXE wrote it), over at most this
    /// many rows.
    Text(String, Look, usize),
    /// Result `at` of the job.
    Result {
        /// Its place among the job's results.
        at: usize,
        /// New in the project, known, or cannot tell.
        fresh: Option<bool>,
        /// Its text.
        text: String,
    },
    /// An issue of the scan.
    Issue(Severity, String),
    /// A link: its key, its text, what it opens.
    Link(&'static str, String, Action),
}

/// The title of a section.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Title {
    /// The state's glyph.
    pub glyph: &'static str,
    /// The state, in a word.
    pub word: &'static str,
    /// What runs or ran.
    pub name: String,
    /// What of the host it is about (`:8080`, `q in GET /search`).
    pub part: String,
    /// When it started, and how long it ran.
    pub when: String,
}

/// `14:01` today, `18 Dec` before (UTC, as every time in HEXE).
pub(super) fn when_text(t: SystemTime, now: SystemTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400;
    if days(t) == days(now) {
        return columns::clock(t).chars().take(5).collect();
    }
    let (_, m, d) = crate::logging::civil_from_days(days(t));
    let month = usize::try_from(m)
        .ok()
        .and_then(|m| MONTHS.get(m.checked_sub(1)?))
        .unwrap_or(&"");
    format!("{d} {month}")
}

fn count(n: u64, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// The part of a job's target its host does not say: the port and path
/// (`:8080/FUZZ`), or the whole target where the group names no host.
fn target_part(row: &JobSummary, host: Option<&HostKey>) -> String {
    let Some(HostKey::Named(h)) = host else {
        return row.target.clone();
    };
    let t = row.target.trim();
    let t = t.split_once("://").map_or(t, |(_, r)| r);
    let lower = t.to_lowercase();
    // Lower-casing can move bytes in odd names: then the target is said.
    if lower.len() != t.len() {
        return row.target.clone();
    }
    let rest = [h.as_str(), &format!("[{h}]")]
        .iter()
        .find_map(|p| lower.starts_with(p).then(|| t.get(p.len()..)).flatten());
    match rest {
        Some("" | "/") => String::new(),
        Some(r) => r.to_owned(),
        None => row.target.clone(),
    }
}

/// `q in GET /search`: where a scan put its payloads.
fn scan_part(task: &hexe_core::scanner::ScanTask) -> String {
    let p = &task.spec.point;
    let name = if p.name.is_empty() {
        p.context.taxonomy()
    } else {
        p.name.clone()
    };
    let line = task.spec.base.as_ref().and_then(|b| {
        let method = String::from_utf8_lossy(b.method()?).into_owned();
        let path = String::from_utf8_lossy(b.path()?).into_owned();
        let path = path.split('?').next().unwrap_or("").to_owned();
        Some(format!("{method} {path}"))
    });
    match line {
        Some(l) => format!("{name} in {l}"),
        None => name,
    }
}

impl Jobs {
    /// The title of `item`; `None` when it is gone.
    pub(super) fn title_of(&self, item: Item) -> Option<Title> {
        let timed = |start: Option<SystemTime>, took: Option<Duration>| match (start, took) {
            (Some(s), Some(d)) => format!(
                "{} · {}",
                when_text(s, self.clock),
                render::duration_text(d)
            ),
            (Some(s), None) => when_text(s, self.clock),
            (None, _) => "waiting".to_owned(),
        };
        match item {
            Item::Job(id) => {
                let r = self.rows.iter().find(|r| r.id == id)?;
                Some(Title {
                    glyph: render::status_glyph(r),
                    word: super::status_word(r),
                    name: r.label.clone(),
                    part: target_part(r, self.by.host.as_ref()),
                    when: timed(r.started, r.duration(self.clock)),
                })
            }
            Item::Scan(n) => {
                let l = self.scan_line(n)?;
                let t = &l.task;
                let start = UNIX_EPOCH + Duration::from_millis(t.created_ms);
                let end = t
                    .ended_ms
                    .map_or(self.clock, |ms| UNIX_EPOCH + Duration::from_millis(ms));
                let took = end.duration_since(start).unwrap_or_default();
                let port = match self.by.host {
                    Some(HostKey::Named(_)) => String::new(),
                    _ => format!("{} · ", t.spec.target.authority()),
                };
                Some(Title {
                    glyph: match t.state {
                        TaskState::Running if l.paused.is_some() => "!",
                        TaskState::Running => "●",
                        TaskState::Matched | TaskState::Clean => "✓",
                        TaskState::Cancelled => "■",
                        TaskState::Rejected { .. } => "✗",
                        TaskState::Inconclusive { .. }
                        | TaskState::NotApplicable { .. }
                        | TaskState::Interrupted => "!",
                    },
                    word: match l.paused {
                        Some(_) => "paused",
                        None => t.state.label(),
                    },
                    name: t.spec.check_name.clone(),
                    part: format!("{port}{}", scan_part(t)),
                    when: timed(Some(start), Some(took)),
                })
            }
        }
    }

    /// What `item`'s section says under its title.
    pub(super) fn facts(&self, item: Item) -> Vec<Fact> {
        let picked = self.picked() == Some(item);
        match item {
            Item::Job(id) => self
                .rows
                .iter()
                .find(|r| r.id == id)
                .map(|r| self.job_facts(r, picked))
                .unwrap_or_default(),
            Item::Scan(n) => self.scan_facts(n, picked),
        }
    }

    fn job_facts(&self, r: &JobSummary, picked: bool) -> Vec<Fact> {
        let mut out = Vec::new();
        let done = r.state.is_finished();
        if picked {
            out.push(self.job_buttons(r));
        }
        let lines = r.lines.max(if self.shown.job == Some(r.id) {
            self.shown.total
        } else {
            0
        });
        let quiet = |s: String| Fact::Text(s, Look::Muted, 2);
        let reason_rows = if picked { REASON_ROWS } else { 1 };
        match r.state {
            JobState::Queued => out.push(quiet("waiting for a free slot".to_owned())),
            JobState::Running => match self.live.get(&r.id).and_then(|l| l.progress.as_ref()) {
                Some(p) => out.push(Fact::Progress(*p)),
                None => out.push(quiet(format!("{} so far", count(lines, "line")))),
            },
            JobState::Done => {
                let refused = r.import.as_ref().filter(|i| i.is_refused());
                if let Some(i) = refused {
                    let (text, _) = crate::tools::target::services::text::job_import_head(i);
                    out.push(Fact::Text(text, Look::Warn, reason_rows));
                } else if let Some(e) = &r.error {
                    out.push(Fact::Text(e.clone(), Look::Warn, reason_rows));
                }
                self.result_facts(r, picked, &mut out);
            }
            JobState::Failed => out.push(Fact::Text(
                match (&r.error, r.signal) {
                    (None, _) if r.timed_out => "it ran into its time limit".to_owned(),
                    (Some(e), Some(s)) if !r.timed_out => format!("{e} · ended by signal {s}"),
                    (Some(e), _) => e.clone(),
                    (None, Some(s)) => format!("ended by signal {s}"),
                    (None, None) => format!("ended with exit {}", render::exit_text(r)),
                },
                Look::Bad,
                reason_rows,
            )),
            // By the user, or by closing HEXE: the job does not say which.
            JobState::Cancelled => out.push(quiet("stopped before it was done".to_owned())),
            JobState::Interrupted => out.push(quiet("HEXE closed while it ran".to_owned())),
        }
        if done && r.truncated {
            let cut = "output was cut at its cap".to_owned();
            out.push(Fact::Text(cut, Look::Warn, 1));
        }
        if picked && done && !r.rerunnable {
            let known = self.form_tools.iter().any(|t| t.id == r.tool);
            out.push(Fact::Text(
                if hexe_core::rtree::browse::is_browse_action(&r.action_id) {
                    "It was a step of the Map's file browser. Do it again there.".to_owned()
                } else {
                    format!(
                        "It held a login or another secret, and HEXE keeps none with a job. {}",
                        if known {
                            "Run again… opens the form to type it once more."
                        } else {
                            "Start it again from the Map."
                        }
                    )
                },
                Look::Muted,
                3,
            ));
        }
        if picked && self.solo {
            if !done && self.shown.job == Some(r.id) {
                let n = self.shown.lines.len();
                for l in self.shown.lines.iter().skip(n.saturating_sub(TAIL)) {
                    out.push(Fact::Text(l.text.clone(), Look::Tail(l.stream), 1));
                }
            }
            out.push(Fact::Link(
                "output",
                format!("{} of output ›", count(lines, "line")),
                Action::Jobs(JobsCmd::Output),
            ));
        }
        out
    }

    fn result_facts(&self, r: &JobSummary, picked: bool, out: &mut Vec<Fact>) {
        let Some(p) = self.by.previews.get(&r.id).filter(|p| p.total > 0) else {
            // Not read (yet), or nothing to read.
            let said = !out.iter().all(|f| matches!(f, Fact::Buttons(..)));
            match r.results {
                0 if said => {}
                0 => out.push(Fact::Text("nothing found".to_owned(), Look::Muted, 1)),
                n => out.push(Fact::Link(
                    "results",
                    format!("{} ›", count(n as u64, "result")),
                    Action::Jobs(JobsCmd::GoResult(r.id, 0)),
                )),
            }
            return;
        };
        let room = if picked { p.lines.len() } else { FEW };
        for (at, fresh, text) in p.lines.iter().take(room) {
            out.push(Fact::Result {
                at: *at,
                fresh: *fresh,
                text: text.clone(),
            });
        }
        let shown = p.lines.len().min(room);
        if p.total > shown {
            out.push(Fact::Link(
                "results",
                format!("{} more ›", p.total - shown),
                Action::Jobs(JobsCmd::GoResult(r.id, 0)),
            ));
        }
        if let Some(l) = &p.left_out {
            out.push(Fact::Text(l.clone(), Look::Warn, 1));
        }
    }

    fn job_buttons(&self, r: &JobSummary) -> Fact {
        let mut b = Vec::new();
        let mut note = String::new();
        let cmd = |key, label, c| Press {
            key,
            label,
            action: Action::Jobs(c),
        };
        if r.state.is_finished() {
            if self.map_target().is_some() {
                b.push(cmd("map", "Show in Map →", JobsCmd::ShowInServices));
            }
            // A tool the form does not have cannot be typed again there.
            if r.rerunnable || self.form_tools.iter().any(|t| t.id == r.tool) {
                b.push(cmd("again", "Run again…", JobsCmd::Rerun));
                note = "asks first".to_owned();
                if let Some(HostKey::Named(h)) = &self.by.host {
                    note.push_str(" · for ");
                    note.push_str(h);
                }
            }
        } else {
            b.push(cmd("stop", "■ Stop", JobsCmd::Cancel));
        }
        b.push(cmd("copy", "Copy command", JobsCmd::CopyCommand));
        Fact::Buttons(b, note)
    }

    fn scan_facts(&self, n: u32, picked: bool) -> Vec<Fact> {
        let Some(l) = self.scan_line(n) else {
            return Vec::new();
        };
        let t = &l.task;
        let mut out = Vec::new();
        if picked {
            let scan = |key, label, c| Press {
                key,
                label,
                action: Action::Scanner(c),
            };
            let job = |key, label, c| Press {
                key,
                label,
                action: Action::Jobs(c),
            };
            let mut b = Vec::new();
            let mut note = "";
            if t.state == TaskState::Running {
                b.push(job("stop", "■ Stop", JobsCmd::Cancel));
            }
            if t.requests_sent > 0 {
                b.push(scan(
                    "traffic",
                    "Show in Traffic →",
                    ScannerCmd::OpenTraffic,
                ));
            }
            if t.state != TaskState::Running {
                b.push(scan("change", "Change and run…", ScannerCmd::RerunEdit));
                b.push(job("again", "Run again…", JobsCmd::Rerun));
                note = "asks first";
            }
            b.push(scan("scans", "Open in Scans", ScannerCmd::Show));
            out.push(Fact::Buttons(b, note.to_owned()));
        }
        let quiet = |s: &str| Fact::Text(s.to_owned(), Look::Muted, 2);
        let rows = if picked { REASON_ROWS } else { 1 };
        if let Some(why) = &l.paused {
            out.push(Fact::Text(format!("paused: {why}"), Look::Warn, rows));
        }
        match &t.state {
            TaskState::Running => out.push(quiet(&format!(
                "{} of at most {}",
                t.requests_sent,
                count(t.budget as u64, "request")
            ))),
            TaskState::Clean if t.issues == 0 => out.push(quiet("nothing found")),
            TaskState::Matched | TaskState::Clean => {}
            TaskState::Inconclusive { reason } | TaskState::NotApplicable { reason } => out.push(
                Fact::Text(format!("{}: {reason}", t.state.label()), Look::Warn, rows),
            ),
            TaskState::Cancelled => out.push(quiet("stopped by you")),
            TaskState::Rejected { reason } => {
                out.push(Fact::Text(reason.clone(), Look::Bad, rows));
            }
            TaskState::Interrupted => out.push(quiet("HEXE closed while it ran")),
        }
        let room = if picked {
            super::hosts::PREVIEW_LINES
        } else {
            FEW
        };
        for i in l.issues.iter().take(room) {
            out.push(Fact::Issue(i.severity, i.name.clone()));
        }
        let shown = l.issues.len().min(room);
        let left = (t.issues as usize).saturating_sub(shown);
        if left > 0 {
            // A scan of an earlier session keeps its count, not its issues.
            let text = match (shown, t.worst) {
                (0, Some(w)) => format!(
                    "{}, the worst {}",
                    count(left as u64, "issue"),
                    w.label().to_lowercase()
                ),
                (0, None) => count(left as u64, "issue"),
                _ => format!("{left} more"),
            };
            out.push(Fact::Text(text, Look::Plain, 1));
        }
        if picked && self.solo && t.requests_sent > 0 {
            out.push(Fact::Link(
                "output",
                format!("{} ›", count(t.requests_sent as u64, "request")),
                Action::Jobs(JobsCmd::Output),
            ));
        }
        out
    }

    /// Rows `item`'s section takes at `cols`, with the blank one after it.
    pub(super) fn section_rows(&self, item: Item, cols: u16) -> usize {
        let text = cols.saturating_sub(INDENT).max(1);
        2 + self
            .facts(item)
            .iter()
            .map(|f| match f {
                Fact::Text(t, _, 1) if !t.is_empty() => 1,
                Fact::Text(t, _, max) => render::word_rows(&escaped_text(t), usize::from(text))
                    .len()
                    .clamp(1, (*max).max(1)),
                _ => 1,
            })
            .sum::<usize>()
    }
}

/// `48% service versions`, `412/4614`: how far a tool says it is.
pub(super) fn progress_words(p: &JobProgress) -> String {
    match p.phase {
        Some(phase) => format!("{}% {}", p.percent(), phase.label()),
        None => format!("{}/{}", p.done, p.total),
    }
}

fn progress_line(p: &JobProgress, theme: &Theme, room: u16) -> Line<'static> {
    let mut spans = Vec::new();
    let mut left = room;
    if room >= BAR + 24 {
        let full = u16::try_from(u32::from(BAR) * u32::from(p.percent()) / 100).unwrap_or(0);
        let (on, off) = if theme.glyphs.minimap() {
            ("█", "░")
        } else {
            ("#", "-")
        };
        spans.push(Span::styled(
            on.repeat(usize::from(full)),
            Style::default().fg(theme.info),
        ));
        spans.push(Span::styled(
            off.repeat(usize::from(BAR.saturating_sub(full))),
            theme.muted(),
        ));
        spans.push(Span::raw(" "));
        left = room.saturating_sub(BAR + 1);
    }
    let mut words = progress_words(p);
    if let Some(eta) = p.eta() {
        words.push_str(&format!(" · about {} left", render::duration_text(eta)));
    }
    spans.push(Span::styled(columns::fit(&words, left), theme.base()));
    Line::from(spans)
}

fn cells(spans: &[Span<'_>]) -> u16 {
    spans.iter().map(|s| width(&s.content)).sum()
}

/// `left` cut so that `right` stays whole at the end of `cols` cells.
fn ends(mut left: Vec<Span<'static>>, right: Span<'static>, cols: u16) -> Line<'static> {
    let used = cells(&left) + width(&right.content);
    left.push(Span::raw(
        " ".repeat(usize::from(cols.saturating_sub(used))),
    ));
    left.push(right);
    Line::from(left)
}

/// Draws the chosen host's sections in `area` from the first one shown.
#[allow(clippy::too_many_arguments)] // tree, area, frame, hit map
pub(super) fn draw(
    j: &Jobs,
    index: TabId,
    area: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    if area.height < 2 || area.width < 20 {
        return;
    }
    hits.note(index, SLOT_ROWS, LayoutNote::Area(area));
    let items = &j.by.items;
    // The last cell is the scroll bar's.
    let cols = area.width - 1;
    let top = j.top().min(items.len().saturating_sub(1));
    let mut y = area.y;
    let mut whole = 0u64;
    for (i, item) in items.iter().enumerate().skip(top) {
        if y >= area.bottom() {
            break;
        }
        let rows = u16::try_from(j.section_rows(*item, cols)).unwrap_or(u16::MAX);
        let room = Rect {
            x: area.x,
            y,
            width: cols,
            height: rows.saturating_sub(1).min(area.bottom() - y),
        };
        if rows.saturating_sub(1) <= room.height {
            whole += 1;
        }
        let press = HitTarget::Row {
            tool: index,
            pane: TABLE,
            row: u64::try_from(i).unwrap_or(u64::MAX),
        };
        if let Some(id) = j.item_id(*item) {
            nodes.place_as(hits, room, id, press);
        }
        section(j, *item, room, focused, frame, hits, nodes, theme);
        y = y.saturating_add(rows);
    }
    let total = items.len() as u64;
    if total > whole.max(1) {
        crate::ui::kit::scrollbar::pane_with_view(
            area,
            (index, TABLE),
            total,
            whole.max(1),
            top as u64,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}

#[allow(clippy::too_many_arguments)] // tree, area, frame, hit map
fn section(
    j: &Jobs,
    item: Item,
    area: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let (Some(title), Some(id)) = (j.title_of(item), j.item_id(item)) else {
        return;
    };
    let picked = j.picked() == Some(item);
    if picked {
        // The selection: a bar down the section, bright with the focus.
        let (glyph, style) = if focused {
            (
                if theme.glyphs.minimap() { "▌" } else { ">" },
                theme.accented(),
            )
        } else {
            ("│", theme.muted())
        };
        for y in area.y..area.bottom() {
            if let Some(c) = frame.buffer_mut().cell_mut((area.x, y)) {
                c.set_symbol(glyph).set_style(style);
            }
        }
    }
    let state = match title.glyph {
        "●" => Style::default().fg(theme.info),
        "✓" => Style::default().fg(theme.ok),
        "✗" => Style::default().fg(theme.danger),
        "!" => Style::default().fg(theme.warn),
        _ => theme.muted(),
    };
    let head = Rect {
        x: area.x + 2,
        width: area.width - 2,
        height: 1,
        ..area
    };
    let when = Span::styled(title.when.clone(), theme.muted());
    let room = head.width.saturating_sub(width(&when.content) + 3);
    let mut left = vec![Span::styled(format!("{} ", title.glyph), state)];
    let name = theme.base().add_modifier(Modifier::BOLD);
    left.extend(escaped(&title.name, name, theme, room));
    let used = cells(&left);
    if !title.part.is_empty() && room > used + 6 {
        left.push(Span::raw("  "));
        left.extend(escaped(
            &title.part,
            theme.muted(),
            theme,
            room.saturating_sub(used + 2),
        ));
    }
    frame.render_widget(Paragraph::new(ends(left, when, head.width)), head);

    let body = Rect {
        x: area.x + INDENT,
        width: area.width.saturating_sub(INDENT),
        ..area
    };
    let mut y = area.y + 1;
    for f in j.facts(item) {
        if y >= area.bottom() {
            return;
        }
        let row = Rect {
            y,
            height: 1,
            ..body
        };
        match f {
            Fact::Buttons(buttons, note) => {
                let mut x = row.x;
                for b in buttons {
                    let w = width(b.label) + 2;
                    if x + w > row.right() {
                        break;
                    }
                    let r = Rect::new(x, y, w, 1);
                    frame.render_widget(
                        Paragraph::new(Span::styled(
                            format!(" {} ", b.label),
                            theme.button(false, false),
                        )),
                        r,
                    );
                    nodes.place(hits, r, id.child(&hexe_core::tree::NodeKey::slot(b.key)));
                    x += w + 1;
                }
                // The note is whole or not there.
                let note = escaped_text(&note);
                if x + 1 + width(&note) <= row.right() {
                    frame.render_widget(
                        Paragraph::new(Span::styled(note, theme.muted())),
                        Rect::new(x + 1, y, row.right() - x - 1, 1),
                    );
                }
                y += 1;
            }
            Fact::Progress(p) => {
                frame.render_widget(Paragraph::new(progress_line(&p, theme, row.width)), row);
                y += 1;
            }
            Fact::Text(text, look, max) => {
                let style = match look {
                    Look::Plain => theme.base(),
                    Look::Muted => theme.muted(),
                    Look::Bad => Style::default().fg(theme.danger),
                    Look::Warn | Look::Tail(Stream::Stderr) => Style::default().fg(theme.warn),
                    Look::Tail(_) => theme.muted(),
                };
                if max <= 1 {
                    let mut spans = Vec::new();
                    if matches!(look, Look::Tail(_)) {
                        spans.push(Span::styled("│ ", theme.muted()));
                    }
                    let room = row.width.saturating_sub(cells(&spans));
                    spans.extend(escaped(&text, style, theme, room));
                    frame.render_widget(Paragraph::new(Line::from(spans)), row);
                    y += 1;
                    continue;
                }
                let lines = render::cut_rows(
                    render::word_rows(&escaped_text(&text), usize::from(row.width)),
                    max,
                    row.width,
                );
                for l in lines {
                    if y >= area.bottom() {
                        return;
                    }
                    frame.render_widget(Paragraph::new(Span::styled(l, style)), Rect { y, ..row });
                    y += 1;
                }
            }
            Fact::Result { at, fresh, text } => {
                let (mark, word, style) = match fresh {
                    Some(true) => ("+ ", "new", Style::default().fg(theme.ok)),
                    Some(false) => ("  ", "known", theme.muted()),
                    None => ("  ", "", theme.muted()),
                };
                let mut left = vec![Span::styled(mark, style)];
                let room = row.width.saturating_sub(width(word) + 3);
                left.extend(escaped(&text, theme.base(), theme, room));
                frame.render_widget(
                    Paragraph::new(ends(left, Span::styled(word, style), row.width)),
                    row,
                );
                nodes.place(hits, row, Ids::section_result(id, at));
                y += 1;
            }
            Fact::Issue(severity, name) => {
                let flag = if theme.glyphs.minimap() { "⚑" } else { "!" };
                let mut spans = vec![Span::styled(
                    format!("{flag} {:<9} ", severity.label().to_lowercase()),
                    crate::tools::findings::severity_style(severity, theme),
                )];
                let room = row.width.saturating_sub(cells(&spans));
                spans.extend(escaped(&name, theme.base(), theme, room));
                frame.render_widget(Paragraph::new(Line::from(spans)), row);
                y += 1;
            }
            Fact::Link(key, text, _) => {
                let text = columns::fit(&text, row.width);
                let r = Rect {
                    width: width(&text),
                    ..row
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(text, Style::default().fg(theme.key))),
                    r,
                );
                nodes.place(hits, r, id.child(&hexe_core::tree::NodeKey::slot(key)));
                y += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_of_today_is_a_clock_and_an_older_one_a_date() {
        let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(when_text(t, t + Duration::from_secs(60)), "22:13");
        assert_eq!(when_text(t, t + Duration::from_secs(86_400)), "14 Nov");
    }

    #[test]
    fn progress_says_the_phase_or_the_count() {
        let p = |phase| JobProgress {
            done: 4800,
            total: 10_000,
            phase,
            left: None,
            rate: None,
            elapsed: None,
            errors: None,
        };
        assert_eq!(
            progress_words(&p(Some(hexe_core::jobs::JobPhase::Services))),
            "48% service versions"
        );
        assert_eq!(progress_words(&p(None)), "4800/10000");
    }
}
