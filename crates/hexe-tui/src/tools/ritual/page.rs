//! The attack's **outline** (P10, `docs/ux/ritual.md` §4): what the attack
//! is made of while it is set up, the kinds of answer it got once it runs.
//! It stands on the left bar (bar slots, `docs/arch/semantic-tree.md`
//! §8.2), or as a block over the panes where the bar is not drawn:
//!
//! ```text
//!  ← Places                      ← Places
//!  ‹ 1 of 3 ›  POST /api/login   ‹ 1 of 3 ›  POST /api/login
//!
//!  Points                         ‖ Pause  ■ Cancel  ‹ Setup
//! ▸ 1 user            3 items    ██████░░░░  66 of 120
//!   2 pass     words.txt         7 of 8 at once
//!   + Add point                 ▸ All, in the order sent    66
//!
//!  Run                            Odd                         4
//!   Attack       Combinations       500 · 301 B               2
//!   Checks    grep Set-Cookie       200 · ~255 B              2
//!   Options         8 at once
//!                                 Like the baseline
//!  ▶ Start       120 requests       401 · 187 B              62
//! ```
//!
//! [`lines`] is the outline as data, one builder for both places; the nodes
//! ([`outline`]) and the drawing ([`draw`]) both read it, so the bar and
//! the block cannot drift apart. Moving onto a row shows it (a form, or the
//! rows of one shape); `Enter` moves the keys there. Nothing here sends by
//! being selected: Start is a row that must be pressed.

use hexe_core::ritual::shapes::{Outcome, Shape, ShapeKind};
use hexe_core::ritual::{AttackEnd, PayloadCount};
use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, ContextName, Count, NodeId, NodeKey, NodeSpec, NodeState,
    Role, SlotPos, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line as TextLine, Span};
use ratatui::widgets::Widget as _;

use super::actions::{RitualCmd, RitualView, Section};
use super::results::Pick;
use super::setup::{plural, thousands, SetKind, SetSetup};
use super::{render, AttackState, Ritual, Tab, FORM, TABLE};
use crate::action::Action;
use crate::hit::{HitMap, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::shell::bars::{def, EntryDef};
use crate::theme::Theme;
use crate::tools::proxy::columns::{clean, fit};
use crate::tools::{RenderCx, ToolCx, ToolId, ToolView as _};
use crate::tree::{Node, Tree};
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::{Actions, Part};
use crate::ui::width;

/// `← Places`.
pub(crate) const BACK: &str = "ritual-back";
/// `‹ 1 of 3 ›  POST /api/login`.
pub(crate) const ATTACK: &str = "ritual-attack";
/// The outline.
pub(crate) const OUTLINE: &str = "ritual-outline";

/// The page's entries on the left bar.
pub(crate) const ENTRIES: [EntryDef; 3] = [
    def(BACK, BarEdge::Left, SlotPos::Start, 10),
    def(ATTACK, BarEdge::Left, SlotPos::Start, 20),
    def(OUTLINE, BarEdge::Left, SlotPos::Mid, 10),
];

/// Cells the page asks of the left bar (the shell clamps it).
pub(crate) const WIDTH: u16 = 34;
/// Layout note: the page is on the left bar.
pub(super) const NOTE_RAIL: usize = 20;
/// Layout note: the outline's rows, wherever it is drawn.
pub(super) const NOTE_ROWS: usize = 21;
/// Longest name read from the template for a row (chars).
const NAME_CHARS: usize = 48;
/// Most points the outline lists.
const MAX_POINTS: usize = 1_000;
/// Cells of the progress bar.
const BAR: u16 = 10;

/// The outline's state.
#[derive(Debug, Default)]
pub(super) struct Page {
    /// `← Places` was pressed: the left bar shows the places until
    /// `ritual.outline`.
    pub places: bool,
    /// The keys are on the outline.
    pub keys: bool,
    /// The row the keys are on when it is not the selected one (a button).
    pub at: Option<Item>,
    /// The page was on the left bar in the last frame.
    pub on_rail: bool,
    /// Rows the outline had in the last frame.
    pub rows: usize,
    /// First line shown.
    pub scroll: usize,
}

/// A row (or a button) the keys can stand on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Item {
    Section(Section),
    Pick(Pick),
    Button(RitualCmd),
}

impl Item {
    fn cmd(self) -> RitualCmd {
        match self {
            Self::Section(s) => RitualCmd::Section(s),
            Self::Pick(p) => RitualCmd::Pick(p),
            Self::Button(c) => c,
        }
    }
}

/// One item as shown.
#[derive(Debug, Clone)]
pub(super) struct Cell {
    pub item: Item,
    /// Its node key.
    key: String,
    label: String,
    /// The label is the target's text.
    target: bool,
    value: String,
    /// The value names a problem.
    warn: bool,
    /// Rows behind it, for the block's bar.
    rows: usize,
}

/// One line of the outline.
#[derive(Debug, Clone)]
pub(super) enum Line {
    Blank,
    /// A section's name, and its count.
    Head(&'static str, String),
    /// What the run is doing, or why it is not.
    Text(String, bool),
    /// `██████░░░░  66 of 120`.
    Progress(u64, u64, String),
    /// Items: one across the line, several as buttons.
    Cells(Vec<Cell>),
}

fn cell(item: Item, key: impl Into<String>, label: impl Into<String>, value: String) -> Cell {
    Cell {
        item,
        key: key.into(),
        label: label.into(),
        target: false,
        value,
        warn: false,
        rows: 0,
    }
}

fn button(cmd: RitualCmd, key: &str, label: &str, value: String) -> Cell {
    cell(Item::Button(cmd), key, label, value)
}

/// How many payloads a set holds, for a point's row.
fn set_value(s: &SetSetup) -> (String, bool) {
    if s.problem().is_some() {
        return ("no payloads".to_owned(), true);
    }
    let text = match s.kind {
        SetKind::SimpleList => plural(s.items.len() as u64, "item"),
        SetKind::Wordlist => {
            let name = s.path.trim().rsplit('/').next().unwrap_or_default();
            clean(&name.chars().take(NAME_CHARS).collect::<String>())
        }
        _ => match s.count() {
            PayloadCount::Exact(n) => plural(n, "payload"),
            PayloadCount::AtMost(n) => format!("≤ {}", plural(n, "payload")),
            PayloadCount::Unknown => s.kind.label().to_owned(),
        },
    };
    (text, false)
}

/// `grep Set-Cookie`, `3 checks`, `none`.
fn checks_value(t: &Tab) -> String {
    let n = t.setup.grep_match.len() + t.setup.grep_extract.len();
    match (n, t.setup.grep_match.first()) {
        (0, _) => "none".to_owned(),
        (1, Some(m)) => format!(
            "grep {}",
            clean(&m.pattern.chars().take(NAME_CHARS).collect::<String>())
        ),
        _ => plural(n as u64, "check"),
    }
}

/// `8 at once`, with the delay when there is one.
fn options_value(t: &Tab) -> String {
    let o = &t.setup.options;
    let slow = if o.throttle.is_on() { " · delay" } else { "" };
    format!("{} at once{slow}", o.concurrency)
}

/// A shape as the list and the table's title name it: `200 · ~255 B`.
pub(super) fn shape_name(shape: &Shape, slow_over: Option<u64>) -> String {
    match shape.kind {
        ShapeKind::Answer { outcome, length } => {
            let what = match outcome {
                Outcome::Status(s) => s.to_string(),
                Outcome::TimedOut => "timed out".to_owned(),
                Outcome::Failed => "failed".to_owned(),
            };
            match length {
                Some((a, b)) if a == b => format!("{what} · {} B", thousands(a)),
                Some((a, b)) => format!("{what} · ~{} B", thousands(a.midpoint(b))),
                None => what,
            }
        }
        ShapeKind::Slow => match slow_over {
            Some(ms) if ms >= 1_000 => format!("slow · over {}.{} s", ms / 1_000, ms % 1_000 / 100),
            Some(ms) => format!("slow · over {ms} ms"),
            None => "slow".to_owned(),
        },
        ShapeKind::Other(n) => format!("others · {}", plural(n as u64, "kind")),
    }
}

/// What the results table lists, for its title.
pub(super) fn pick_name(t: &Tab) -> String {
    use super::actions::ResultColumn;
    use super::results::SortDir;
    let res = &t.results;
    let all = || {
        if res.sort() == (ResultColumn::Index, SortDir::Asc) {
            "All, in the order sent".to_owned()
        } else {
            "All".to_owned()
        }
    };
    match res.pick() {
        Pick::All => all(),
        // The shape as it has grown since it was picked.
        Pick::Shape(p) => shape_name(res.picked_shape().unwrap_or(&p), res.slow_over()),
        Pick::Grep(g) => grep_name(t, g),
        Pick::Reflected => "payload came back".to_owned(),
        Pick::Hits => "Oracle interactions".to_owned(),
    }
}

fn grep_name(t: &Tab, g: usize) -> String {
    let checks = t.checks();
    let pattern = checks.get(g).copied().unwrap_or_default();
    format!(
        "grep {}",
        clean(&pattern.chars().take(NAME_CHARS).collect::<String>())
    )
}

/// The outline of tab `t` as lines. `block`: over the panes, where rows are
/// dear (no blank lines, the run's three rows on one line).
pub(super) fn lines(t: &Tab, block: bool) -> Vec<Line> {
    if t.view == RitualView::Results {
        run_lines(t, block)
    } else {
        setup_lines(t, block)
    }
}

fn setup_lines(t: &Tab, block: bool) -> Vec<Line> {
    // The block's rule names it already.
    let mut out = Vec::new();
    if !block {
        out.push(Line::Head("Points", String::new()));
    }
    let shared = t.setup.sets_needed(t.points.len()) <= 1;
    for (i, p) in t.points.iter().enumerate().take(MAX_POINTS) {
        let name = clean(&p.name.chars().take(NAME_CHARS).collect::<String>());
        let set = t.setup.sets.get(if shared { 0 } else { i });
        let (mut value, mut warn) = set.map(set_value).unwrap_or_default();
        if crate::tools::insertion::inside::is_stale(p) {
            (value, warn) = ("stale · re-add".to_owned(), true);
        }
        let mut c = cell(
            Item::Section(Section::Point(i)),
            format!("point-{}", i + 1),
            format!("{} {name}", i + 1),
            value,
        );
        c.target = true;
        c.warn = warn;
        out.push(Line::Cells(vec![c]));
    }
    if t.points.is_empty() {
        // The payloads can be written before there is a point.
        out.push(Line::Cells(vec![cell(
            Item::Section(Section::Point(0)),
            "payloads",
            "Payloads",
            t.setup
                .sets
                .first()
                .map(|s| set_value(s).0)
                .unwrap_or_default(),
        )]));
    }
    out.push(Line::Cells(vec![
        button(RitualCmd::AddPoint, "add", "+ Add point", String::new()),
        button(RitualCmd::AutoPoints, "auto", "Auto points", String::new()),
    ]));
    let run = [
        (
            Section::Attack,
            "attack",
            "Attack",
            t.setup.attack_type.label().to_owned(),
        ),
        (Section::Checks, "checks", "Checks", checks_value(t)),
        (Section::Options, "options", "Options", options_value(t)),
    ]
    .map(|(s, key, label, value)| cell(Item::Section(s), key, label, value));
    if block {
        // Side by side only the values are drawn: this one must say of what.
        let run = run.map(|mut c| {
            if c.value == "none" {
                c.value = "no checks".to_owned();
            }
            c
        });
        out.push(Line::Cells(run.to_vec()));
    } else {
        out.push(Line::Blank);
        out.push(Line::Head("Run", String::new()));
        out.extend(run.into_iter().map(|c| Line::Cells(vec![c])));
        out.push(Line::Blank);
    }
    if t.attack.is_live() {
        out.extend(live_lines(t, false, block));
    } else {
        let value = t.setup.estimate(t.points.len()).label();
        out.push(Line::Cells(vec![button(
            RitualCmd::Start,
            "start",
            "▶ Start",
            value,
        )]));
        if let AttackState::Rejected(why) = &t.attack {
            out.push(Line::Text(format!("Not started · {}", clean(why)), true));
        }
    }
    if t.attack.is_live() || t.results.total() > 0 {
        out.push(Line::Cells(vec![button(
            RitualCmd::Show(RitualView::Results),
            "results",
            "Results ›",
            thousands(t.results.requests() as u64),
        )]));
    }
    out
}

/// Pause, Cancel and where the run is (`setup`: with the way back; `block`:
/// on as few lines as it takes).
fn live_lines(t: &Tab, setup: bool, block: bool) -> Vec<Line> {
    let mut row = Vec::new();
    let mut out = Vec::new();
    match &t.attack {
        AttackState::Running {
            total,
            progress,
            paused,
            login_refused,
            may_have_arrived,
            ..
        } => {
            let (key, label) = if *paused {
                ("resume", "▶ Resume")
            } else {
                ("pause", "‖ Pause")
            };
            row.push(button(RitualCmd::PauseResume, key, label, String::new()));
            row.push(button(
                RitualCmd::Cancel,
                "cancel",
                "■ Cancel",
                String::new(),
            ));
            let state = if *paused { " · paused" } else { "" };
            let mut text = format!(
                "{} of {}{state}",
                thousands(progress.done),
                thousands(*total)
            );
            let at_once =
                (t.limit > 0).then(|| format!("{} of {} at once", progress.in_flight, t.limit));
            if let Some(n) = at_once.as_ref().filter(|_| block) {
                text.push_str(&format!(" · {n}"));
            }
            out.push(Line::Progress(progress.done, *total, text));
            if let Some(n) = at_once.filter(|_| !block) {
                out.push(Line::Text(n, false));
            }
            // The attack paused itself: why, and what goes on from here.
            if *paused && *login_refused {
                if block {
                    let why = "Proxy login refused · correct it, then Resume";
                    out.push(Line::Text(why.to_owned(), true));
                } else {
                    out.push(Line::Text("Proxy login refused".to_owned(), true));
                    out.push(Line::Text("Correct it, then Resume".to_owned(), false));
                }
                // Without a tunnel the refusal came after the request.
                if *may_have_arrived && block {
                    let twice = "Last request may have arrived · Resume sends it again";
                    out.push(Line::Text(twice.to_owned(), true));
                } else if *may_have_arrived {
                    out.push(Line::Text("Last request may have arrived".to_owned(), true));
                    out.push(Line::Text("Resume sends it again".to_owned(), true));
                }
            }
        }
        AttackState::Starting(_) => out.push(Line::Text("Starting…".to_owned(), false)),
        AttackState::Confirming(_) => {
            out.push(Line::Text("Confirm the target to start".to_owned(), false));
        }
        _ => {}
    }
    if setup {
        row.push(setup_button());
    }
    if !row.is_empty() {
        out.insert(0, Line::Cells(row));
    }
    out
}

fn setup_button() -> Cell {
    button(
        RitualCmd::Show(RitualView::Positions),
        "setup",
        "‹ Setup",
        String::new(),
    )
}

fn run_lines(t: &Tab, block: bool) -> Vec<Line> {
    let res = &t.results;
    let mut out = if t.attack.is_live() {
        live_lines(t, true, block)
    } else {
        let label = if res.total() > 0 {
            "▶ Start again"
        } else {
            "▶ Start"
        };
        let mut v = vec![Line::Cells(vec![
            button(RitualCmd::Start, "start", label, String::new()),
            setup_button(),
        ])];
        v.push(match &t.attack {
            AttackState::Ended { end, progress } => {
                let took = t
                    .took
                    .map(|d| format!(" · {}.{} s", d.as_secs(), d.subsec_millis() / 100))
                    .unwrap_or_default();
                let n = format!(
                    "{} of {}",
                    thousands(progress.done),
                    thousands(progress.total)
                );
                match end {
                    AttackEnd::Finished => Line::Text(format!("✓ {n}{took}"), false),
                    AttackEnd::Cancelled => Line::Text(format!("{n} · cancelled"), false),
                    AttackEnd::Failed(why) => Line::Text(format!("✗ {n} · {}", clean(why)), true),
                }
            }
            AttackState::Rejected(why) => Line::Text(format!("Not started · {}", clean(why)), true),
            // F-KC-15: a declined start keeps the old rows, and says so.
            _ if res.requests() > 0 => Line::Text(
                format!(
                    "not started · {} kept",
                    plural(res.requests() as u64, "result")
                ),
                false,
            ),
            _ => Line::Text("Nothing sent yet".to_owned(), false),
        });
        v
    };
    if let Some(note) = render::run_notes(t) {
        out.push(Line::Text(note, false));
    }
    let gap = |out: &mut Vec<Line>| {
        if !block {
            out.push(Line::Blank);
        }
    };
    let row = |pick: Pick, key: String, label: String, n: usize| {
        let mut c = cell(Item::Pick(pick), key, label, thousands(n as u64));
        c.rows = n;
        Line::Cells(vec![c])
    };
    gap(&mut out);
    out.push(row(
        Pick::All,
        "all".to_owned(),
        "All, in the order sent".to_owned(),
        res.requests(),
    ));
    // The rest: named after the baseline only when that is what it is.
    let base = res.baseline_row().map(|b| (b.status, b.length));
    let like = |s: &Shape| match (s.kind, base) {
        (
            ShapeKind::Answer {
                outcome: Outcome::Status(st),
                length: Some((a, b)),
            },
            Some((Some(status), Some(len))),
        ) => {
            let near = hexe_core::ritual::metrics::length_margin(len as u64);
            let len = len as u64;
            st == status && a <= len.saturating_add(near) && len <= b.saturating_add(near)
        }
        _ => false,
    };
    let shapes = res.shapes();
    for odd in [true, false] {
        let part: Vec<(usize, &Shape)> = shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.odd == odd)
            .collect();
        let Some((_, first)) = part.first() else {
            continue;
        };
        let herd = like(first);
        gap(&mut out);
        if !block {
            out.push(if odd {
                let n: usize = part.iter().map(|(_, s)| s.rows).sum();
                Line::Head("Odd", thousands(n as u64))
            } else if herd {
                Line::Head("Like the baseline", String::new())
            } else {
                Line::Head("Most answers", String::new())
            });
        }
        for (k, (i, s)) in part.iter().enumerate() {
            let mut name = shape_name(s, res.slow_over());
            if block && !odd && k == 0 && herd {
                name.push_str(" · like the baseline");
            }
            out.push(row(Pick::Shape(**s), format!("shape-{i}"), name, s.rows));
        }
    }
    let mut marked = Vec::new();
    for g in 0..t.checks().len() {
        let n = res.grep_count(g);
        if n > 0 || res.pick() == Pick::Grep(g) {
            marked.push(row(
                Pick::Grep(g),
                format!("grep-{}", g + 1),
                grep_name(t, g),
                n,
            ));
        }
    }
    if res.signal_count() > 0 {
        marked.push(row(
            Pick::Reflected,
            "reflected".to_owned(),
            "payload came back".to_owned(),
            res.signal_count(),
        ));
    }
    if res.hit_count() > 0 {
        marked.push(row(
            Pick::Hits,
            "hits".to_owned(),
            "Oracle interactions".to_owned(),
            res.hit_count(),
        ));
    }
    if !marked.is_empty() {
        gap(&mut out);
        if !block {
            out.push(Line::Head("Marked", String::new()));
        }
        out.extend(marked);
    }
    out
}

/// Whether `item` is what the panes show.
fn is_shown(t: &Tab, item: Item) -> bool {
    match item {
        Item::Section(s) => t.view != RitualView::Results && t.section == s,
        Item::Pick(Pick::Shape(s)) => t.results.picked_shape() == Some(&s),
        Item::Pick(p) => t.results.pick() == p,
        Item::Button(_) => false,
    }
}

/// Whether the keys' row is `item`.
fn is_at(page: &Page, t: &Tab, item: Item) -> bool {
    match page.at {
        Some(at) => at == item,
        None => is_shown(t, item),
    }
}

fn items(lines: &[Line]) -> Vec<(usize, Item)> {
    lines
        .iter()
        .enumerate()
        .flat_map(|(y, l)| match l {
            Line::Cells(cells) => cells.iter().map(|c| (y, c.item)).collect(),
            _ => Vec::new(),
        })
        .collect()
}

// ---- keys ---------------------------------------------------------------------

impl Ritual {
    /// The outline is a block over the panes (it is not on the left bar).
    pub(super) fn block(&self) -> bool {
        !self.page.on_rail
    }

    /// Puts the keys on the outline.
    pub(super) fn outline_focus(&mut self) {
        self.target_edit = None;
        self.page.at = None;
        self.page.keys = !self.tabs.is_empty();
        self.outline_reveal();
    }

    /// Keeps the keys' row among the rows drawn.
    fn outline_reveal(&mut self) {
        let Some(t) = self.tab() else { return };
        let all = lines(t, self.block());
        let n = all.len();
        let at = items(&all)
            .into_iter()
            .find(|(_, i)| is_at(&self.page, t, *i))
            .map(|(y, _)| y);
        let rows = self.page.rows.max(1);
        if let Some(y) = at {
            // The heading over the first row comes along.
            let top = if y <= 2 { 0 } else { y };
            self.page.scroll = self.page.scroll.min(top).max((y + 1).saturating_sub(rows));
        }
        self.page.scroll = self.page.scroll.min(n.saturating_sub(rows));
    }

    /// Shows section `s` in the form; the keys stay where they are.
    pub(super) fn show_section(&mut self, s: Section) {
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        if t.section != s {
            for f in &mut t.forms {
                f.edit = None;
            }
            if let Some(f) = t.forms.first_mut() {
                f.selected = 0;
                f.offset = 0;
            }
        }
        t.section = s;
        t.view = match s {
            Section::Attack => RitualView::Positions,
            Section::Point(_) => RitualView::Payloads,
            Section::Checks | Section::Options => RitualView::Options,
        };
        if let Section::Point(i) = s {
            if let Some(p) = t.points.get(i) {
                t.template.set_cursor(p.span.start);
            }
        }
        t.sync_overlays();
    }

    /// Lists `pick`'s rows and shows the first of them.
    pub(super) fn show_pick(&mut self, pick: Pick, cx: &mut ToolCx) {
        let page = self.page_rows.max(1);
        let Some(t) = self.tab_mut() else { return };
        t.view = RitualView::Results;
        let before = t.results.selected_row().map(|r| r.index);
        t.results.set_pick(pick);
        t.results.lead_pick(page);
        let after = t.results.selected_row().map(|r| r.index);
        if after != before {
            t.load_tries = 0;
            self.load_selected(cx);
        }
    }

    /// A press on `item`: the first shows it, the next moves the keys to
    /// what it shows.
    pub(super) fn outline_press(&mut self, item: Item, cx: &mut ToolCx) {
        let again = self.page.keys && self.tab().is_some_and(|t| is_at(&self.page, t, item));
        self.page.at = None;
        if again {
            self.outline_enter(item, cx);
            return;
        }
        self.page.keys = true;
        match item {
            Item::Section(s) => self.show_section(s),
            Item::Pick(p) => self.show_pick(p, cx),
            Item::Button(_) => {}
        }
    }

    /// `Enter` on `item`: into the form, into the rows.
    fn outline_enter(&mut self, item: Item, cx: &mut ToolCx) {
        let pane = match item {
            Item::Section(s) => {
                self.show_section(s);
                FORM
            }
            Item::Pick(p) => {
                self.show_pick(p, cx);
                TABLE
            }
            Item::Button(_) => return,
        };
        self.page.keys = false;
        self.panes_mut().set_focus(pane);
    }

    /// Moves the keys `delta` rows over the outline's items.
    fn outline_step(&mut self, delta: i64, cx: &mut ToolCx) {
        let Some(t) = self.tab() else { return };
        let all = items(&lines(t, self.block()));
        if all.is_empty() {
            return;
        }
        let cur = all.iter().position(|(_, i)| is_at(&self.page, t, *i));
        let max = i64::try_from(all.len() - 1).unwrap_or(0);
        let next = match cur {
            Some(c) => i64::try_from(c).unwrap_or(0).saturating_add(delta),
            None => 0,
        };
        let next = usize::try_from(next.clamp(0, max)).unwrap_or(0);
        let Some((_, item)) = all.get(next).copied() else {
            return;
        };
        match item {
            Item::Button(_) => self.page.at = Some(item),
            Item::Section(s) => {
                self.page.at = None;
                self.show_section(s);
            }
            Item::Pick(p) => {
                self.page.at = None;
                self.show_pick(p, cx);
            }
        }
        self.outline_reveal();
    }

    /// The outline's keys; `None`: not one of them.
    pub(super) fn outline_keys(
        &mut self,
        action: &Action,
        cx: &mut ToolCx,
    ) -> Option<crate::tools::Handled> {
        use crate::tools::Handled;
        let page = i64::try_from(self.page.rows.max(1)).unwrap_or(10);
        let t = self.tab()?;
        let at = items(&lines(t, self.block()))
            .into_iter()
            .map(|(_, i)| i)
            .find(|i| is_at(&self.page, t, *i));
        let key = match action {
            Action::Key(c) if c.mods == Mods::NONE => Some(c.key),
            Action::Key(_) => return None,
            _ => None,
        };
        match (action, key) {
            (Action::ScrollUp, _) | (_, Some(Key::Up)) => self.outline_step(-1, cx),
            (Action::ScrollDown, _) | (_, Some(Key::Down)) => self.outline_step(1, cx),
            (Action::PageUp, _) => self.outline_step(-page, cx),
            (Action::PageDown, _) => self.outline_step(page, cx),
            (Action::ScrollTop, _) => self.outline_step(i64::MIN / 2, cx),
            (Action::ScrollBottom, _) => self.outline_step(i64::MAX / 2, cx),
            (Action::Confirm, _) | (_, Some(Key::Enter | Key::Char(' '))) => match at {
                Some(Item::Button(cmd)) => return Some(self.handle_cmd(cmd, cx)),
                Some(item) => self.outline_enter(item, cx),
                None => {}
            },
            // The row's own value steps in place, as in its form.
            (_, Some(k @ (Key::Left | Key::Right))) => {
                let d = if k == Key::Left { -1 } else { 1 };
                match at {
                    Some(Item::Section(Section::Point(i))) => self.cycle_encoding(i, d),
                    Some(Item::Section(Section::Attack)) => self.cycle_attack_type(d),
                    _ => return None,
                }
            }
            (_, Some(Key::Delete | Key::Backspace)) => match at {
                Some(Item::Section(Section::Point(i))) => self.remove_point(i),
                _ => return None,
            },
            // Lines pasted on a point are its payloads.
            (Action::Paste(_), _) if matches!(at, Some(Item::Section(Section::Point(_)))) => {
                return Some(self.handle_form(action, cx));
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    /// `Tab` over the outline and the panes: outline → panes → outline.
    /// True when the step was to or from the outline.
    pub(super) fn outline_tab(&mut self, forward: bool) -> bool {
        let n = self.panes().specs().len();
        let focus = self.panes().focus();
        if self.page.keys {
            self.page.keys = false;
            let pane = if forward { 0 } else { n.saturating_sub(1) };
            self.panes_mut().set_focus(pane);
            return true;
        }
        let edge = if forward { focus + 1 >= n } else { focus == 0 };
        if edge {
            self.outline_focus();
        }
        edge
    }
}

// ---- the tree -------------------------------------------------------------------

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn owned(s: impl Into<String>) -> NodeKey {
    NodeKey::Slot(s.into().into())
}

type Resolve = Vec<(NodeId, ActionName, Action)>;

/// The left bar's entry `id` as a node.
pub(super) fn entry(r: &Ritual, id: &str, at: NodeId, resolve: &mut Resolve) -> Option<NodeSpec> {
    let act = super::tree::act;
    match id {
        BACK => Some(
            NodeSpec::new(slot(BACK), Role::Button, TreeText::hexe("Places")).action(act(
                resolve,
                at,
                Action::Ritual(RitualCmd::Places),
                ActionKind::Primary,
            )),
        ),
        ATTACK => {
            let t = r.tab()?;
            let mut group =
                NodeSpec::new(slot(ATTACK), Role::Group, TreeText::hexe("Attack")).value(
                    TreeText::hexe(format!("{} of {}", r.active + 1, r.tabs.len())),
                );
            // The step buttons (and so their agent-visible actions) exist
            // only when there is another attack to step to: a lone attack
            // has no `Previous`/`Next`, so `ui_act` has nothing to refuse
            // (tree_tests::no_attack_control_is_agent_runnable).
            if r.tabs.len() >= 2 {
                for (key, label, cmd) in [
                    ("previous", "Previous attack", RitualCmd::TabPrev),
                    ("next", "Next attack", RitualCmd::TabNext),
                ] {
                    let b =
                        NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(act(
                            resolve,
                            at.child(&slot(key)),
                            Action::Ritual(cmd),
                            ActionKind::Primary,
                        ));
                    group = group.child(b);
                }
            }
            let title = if t.name.is_some() {
                TreeText::hexe(t.title())
            } else {
                TreeText::target(t.title())
            };
            Some(
                group.child(
                    NodeSpec::new(slot("name"), Role::Button, TreeText::hexe("This attack"))
                        .value(title)
                        .action(act(
                            resolve,
                            at.child(&slot("name")),
                            Action::Ritual(RitualCmd::TabMenu),
                            ActionKind::Primary,
                        )),
                ),
            )
        }
        OUTLINE => outline(r, at, false, resolve, true),
        _ => None,
    }
}

/// The outline as a node (id `at`): `Region` › `List` › an item a row.
pub(super) fn outline(
    r: &Ritual,
    at: NodeId,
    block: bool,
    resolve: &mut Resolve,
    show_focus: bool,
) -> Option<NodeSpec> {
    let t = r.tab()?;
    let run = t.view == RitualView::Results;
    let list_id = at.child(&slot("list"));
    let keys = r.page.keys && show_focus && !r.editing();
    let lines = lines(t, block);
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Attack outline"))
        .context(ContextName::new(Context::List.name()))
        .count(Count {
            total: items(&lines).len() as u64,
            first_shown: 0,
        });
    for down in [true, false] {
        list = list.action(super::tree::act(
            resolve,
            list_id,
            Action::Ritual(RitualCmd::OutlineScroll(down)),
            ActionKind::Navigation,
        ));
    }
    let mut focused = false;
    for (y, line) in lines.iter().enumerate() {
        match line {
            Line::Blank => {}
            Line::Head(label, value) => {
                let mut n = NodeSpec::new(
                    owned(format!("head-{y}")),
                    Role::Heading,
                    TreeText::hexe(*label),
                );
                if !value.is_empty() {
                    n = n.value(TreeText::hexe(value.clone()));
                }
                list = list.child(n);
            }
            Line::Text(text, _) | Line::Progress(_, _, text) => {
                list = list.child(
                    NodeSpec::new(
                        owned(format!("note-{y}")),
                        Role::Status,
                        TreeText::hexe("Run"),
                    )
                    .value(TreeText::hexe(text.clone())),
                );
            }
            Line::Cells(cells) => {
                for c in cells {
                    let key = owned(c.key.clone());
                    let id = list_id.child(&key);
                    let label = if c.target {
                        TreeText::target(c.label.clone())
                    } else {
                        TreeText::hexe(c.label.clone())
                    };
                    let role = match c.item {
                        Item::Button(_) => Role::Button,
                        _ => Role::ListItem,
                    };
                    let mut state = NodeState::EMPTY;
                    if is_shown(t, c.item) {
                        state |= NodeState::SELECTED;
                    }
                    if keys && !focused && is_at(&r.page, t, c.item) {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        focused = true;
                    }
                    let mut n =
                        NodeSpec::new(key, role, label)
                            .state(state)
                            .action(super::tree::act(
                                resolve,
                                id,
                                Action::Ritual(c.item.cmd()),
                                ActionKind::Primary,
                            ));
                    if !c.value.is_empty() {
                        n = n.value(TreeText::hexe(c.value.clone()));
                    }
                    list = list.child(n);
                }
            }
        }
    }
    let mut ls = NodeState::FOCUSABLE;
    if keys && !focused {
        ls |= NodeState::FOCUSED;
    }
    let mut region = NodeSpec::new(
        slot(OUTLINE),
        Role::Region,
        TreeText::hexe(if run { "Shapes" } else { "Attack" }),
    );
    if run {
        region = region.context(ContextName::new(Context::Results.name()));
    }
    Some(region.child(list.state(ls)))
}

// ---- drawing --------------------------------------------------------------------

/// `left` and `right` in `width` cells: the right part keeps its cells, up
/// to half of the row, the left one is cut.
fn two_ends(
    left: Vec<Span<'static>>,
    right: Span<'static>,
    cells: u16,
    fill: Style,
) -> TextLine<'static> {
    let lead: u16 = left.iter().map(|s| width(&s.content)).sum();
    let rw = width(&right.content);
    let max = cells.saturating_sub(lead + 1).max(cells / 2);
    let right = if rw > max {
        Span::styled(fit(&right.content, max), right.style)
    } else {
        right
    };
    let rw = width(&right.content);
    let room = cells.saturating_sub(if rw == 0 { 0 } else { rw + 1 });
    let mut used = 0;
    let mut spans = Vec::with_capacity(left.len() + 2);
    for s in left {
        let text = fit(&s.content, room.saturating_sub(used));
        used += width(&text);
        spans.push(Span::styled(text, s.style));
    }
    let pad = cells.saturating_sub(used + rw);
    spans.push(Span::styled(" ".repeat(usize::from(pad)), fill));
    spans.push(right);
    TextLine::from(spans)
}

fn place(hits: &mut HitMap, n: &Node, actions: Actions<'_>, rect: Rect) {
    let gesture = crate::dispatch::gesture(n, actions, false);
    hits.place_node(rect, n.id, Part::Body, gesture);
}

/// How the left bar's entry `id` draws, from its `node`.
pub(super) fn item<'a>(
    r: &'a Ritual,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let tab = ToolId::Ritual.tab();
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            hits.note(tab, NOTE_RAIL, LayoutNote::Area(rect));
            TextLine::from(vec![
                Span::styled(" ← ", cx.theme.accented()),
                Span::styled("Places", Style::default().fg(cx.theme.text)),
            ])
            .render(rect, buf);
            let back = Rect {
                width: rect.width.min(10),
                ..rect
            };
            place(hits, node, view.actions(), back);
        }),
        ATTACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            draw_attack(node, view.tree(), view.actions(), rect, buf, hits, cx.theme);
        }),
        OUTLINE => Form::draw(Size::Fill { min: 6 }, 0, move |rect, buf, hits| {
            if let Some(t) = r.tab() {
                let look = Look {
                    block: false,
                    show_focus: cx.show_focus,
                };
                draw(
                    r,
                    t,
                    node,
                    view.tree(),
                    view.actions(),
                    look,
                    rect,
                    buf,
                    hits,
                    cx.theme,
                );
            }
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// `‹ 1 of 3 ›  POST /api/login`.
fn draw_attack(
    node: &Node,
    tree: &Tree,
    actions: Actions<'_>,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let kid = |k: &'static str| tree.get(node.id.child(&slot(k)));
    let mut x = rect.x.saturating_add(1);
    let mut put = |text: &str, style: Style, n: Option<&Node>, hits: &mut HitMap| {
        let text = fit(text, rect.right().saturating_sub(x));
        let w = width(&text);
        let r = Rect::new(x, rect.y, w, 1);
        buf.set_stringn(r.x, r.y, &text, usize::from(w), style);
        if let Some(n) = n {
            place(hits, n, actions, r);
        }
        x = x.saturating_add(w);
    };
    let step = |k| kid(k).filter(|n| !n.state.contains(NodeState::HIDDEN));
    if let (Some(prev), Some(next)) = (step("previous"), step("next")) {
        let count = node.value.as_ref().map_or("", |v| v.text.as_str());
        put("‹ ", theme.accented(), Some(prev), hits);
        put(count, theme.muted(), None, hits);
        put(" ›", theme.accented(), Some(next), hits);
        put("  ", Style::default(), None, hits);
    }
    if let Some(n) = kid("name") {
        let title = n.value.as_ref().map_or("", |v| v.text.as_str());
        let style = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
        put(title, style, Some(n), hits);
    }
}

/// How the outline is drawn.
#[derive(Debug, Clone, Copy)]
pub(super) struct Look {
    pub block: bool,
    pub show_focus: bool,
}

/// Lines of the block's outline that do not fit in `rows` below the last
/// one drawn.
pub(super) fn more_below(r: &Ritual, t: &Tab, rows: u16) -> usize {
    let n = lines(t, true).len();
    let rows = usize::from(rows);
    let first = r.page.scroll.min(n.saturating_sub(rows));
    n.saturating_sub(first + rows)
}

/// Draws the outline's lines from the scroll offset into `area`, each item
/// placed as its node of `entry`.
#[allow(clippy::too_many_arguments)] // tree, rect, buffer, hit map, theme
pub(super) fn draw(
    r: &Ritual,
    t: &Tab,
    entry: &Node,
    tree: &Tree,
    actions: Actions<'_>,
    look: Look,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    hits.note(ToolId::Ritual.tab(), NOTE_ROWS, LayoutNote::Area(area));
    let list_id = entry.id.child(&slot("list"));
    if let Some(list) = tree.get(list_id) {
        hits.place_node(area, list.id, Part::Body, None);
        if let [down, up] = actions.all_of_kind(list, ActionKind::Navigation).as_slice() {
            hits.wheel_node(list.id, (*up).clone(), (*down).clone());
        }
    }
    let keys = look.show_focus && r.page.keys;
    let all = lines(t, look.block);
    let page = usize::from(area.height);
    let first = r.page.scroll.min(all.len().saturating_sub(page));
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    let most = all
        .iter()
        .flat_map(|l| match l {
            Line::Cells(c) => c.iter().map(|c| c.rows).collect(),
            _ => Vec::new(),
        })
        .max()
        .unwrap_or(0);
    for (k, line) in all.iter().skip(first).take(page).enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        let row = Rect {
            y: area.y + k,
            height: 1,
            ..area
        };
        let text = Style::default().fg(theme.text);
        match line {
            Line::Blank => {}
            Line::Head(label, value) => two_ends(
                vec![Span::styled(
                    format!(" {label}"),
                    text.add_modifier(Modifier::BOLD),
                )],
                Span::styled(pad_right(value), theme.muted()),
                row.width,
                Style::default(),
            )
            .render(row, buf),
            Line::Text(s, bad) => {
                let style = if *bad {
                    Style::default().fg(theme.danger)
                } else {
                    theme.muted()
                };
                TextLine::styled(fit(&format!(" {s}"), row.width), style).render(row, buf);
            }
            Line::Progress(done, total, s) => {
                let full = if *total == 0 {
                    0
                } else {
                    u16::try_from(u128::from(*done) * u128::from(BAR) / u128::from(*total))
                        .unwrap_or(BAR)
                        .min(BAR)
                };
                let (on, off) = if plain { ("#", ".") } else { ("█", "░") };
                TextLine::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        on.repeat(usize::from(full)),
                        Style::default().fg(theme.accent),
                    ),
                    Span::styled(
                        off.repeat(usize::from(BAR - full)),
                        Style::default().fg(theme.border),
                    ),
                    Span::styled(
                        fit(&format!("  {s}"), row.width.saturating_sub(BAR + 1)),
                        text,
                    ),
                ])
                .render(row, buf);
            }
            Line::Cells(cells) => {
                let at = |c: &Cell| is_at(&r.page, t, c.item);
                let node = |c: &Cell| tree.get(list_id.child(&owned(c.key.clone())));
                if let [c] = cells.as_slice() {
                    let line = row_line(
                        c,
                        t,
                        keys && at(c),
                        keys,
                        look.block.then_some(most),
                        row.width,
                        plain,
                        theme,
                    );
                    line.render(row, buf);
                    if let Some(n) = node(c) {
                        place(hits, n, actions, row);
                    }
                    continue;
                }
                let mut x = row.x.saturating_add(1);
                for c in cells {
                    let on = keys && at(c);
                    let mut label = c.label.clone();
                    if !c.value.is_empty() {
                        label = c.value.clone();
                    }
                    let shown = !on && is_shown(t, c.item);
                    let mark = if on || shown { "▸" } else { " " };
                    let s = format!("{mark}{label} ");
                    let w = width(&s).min(row.right().saturating_sub(x));
                    let style = cell_style(c, on, theme);
                    buf.set_stringn(x, row.y, &s, usize::from(w), style);
                    if let Some(n) = node(c) {
                        place(hits, n, actions, Rect::new(x, row.y, w, 1));
                    }
                    x = x.saturating_add(w + 1);
                }
            }
        }
    }
}

fn pad_right(s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        format!("{s} ")
    }
}

/// The look of a button or a row's text.
fn cell_style(c: &Cell, on: bool, theme: &Theme) -> Style {
    if on {
        return theme.selected();
    }
    match c.item {
        Item::Button(RitualCmd::Cancel) => Style::default().fg(theme.danger),
        Item::Button(RitualCmd::Start | RitualCmd::PauseResume) => {
            theme.accented().add_modifier(Modifier::BOLD)
        }
        Item::Button(_) => theme.accented(),
        _ => Style::default().fg(theme.text),
    }
}

/// One item across its line: `▸ 1 user        3 items`; in the block a
/// shape's bar follows its count.
#[allow(clippy::too_many_arguments)] // a drawing helper's inputs
fn row_line(
    c: &Cell,
    t: &Tab,
    on: bool,
    keys: bool,
    bar: Option<usize>,
    cells: u16,
    plain: bool,
    theme: &Theme,
) -> TextLine<'static> {
    let shown = is_shown(t, c.item);
    let base = cell_style(c, on, theme);
    let base = if shown && !on {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    let tint = |color| theme.tint(base, color, on);
    let mark = if on || (shown && !keys) || (shown && keys) {
        Span::styled(
            "▸",
            if keys && on {
                base
            } else {
                tint(theme.text_muted)
            },
        )
    } else {
        Span::styled(" ", base)
    };
    let value = if c.warn {
        tint(theme.warn)
    } else if on {
        base
    } else {
        theme.muted()
    };
    let bar = bar.filter(|most| *most > 0 && c.rows > 0).map(|most| {
        let w = cells / 3;
        let n = usize::from(w) * c.rows / most;
        let n = n.clamp(1, usize::from(w).max(1));
        let g = if plain { "#" } else { "█" };
        format!(
            "{}{} ",
            g.repeat(n),
            " ".repeat(usize::from(w).saturating_sub(n))
        )
    });
    let bar_w = bar.as_deref().map_or(0, width);
    let mut line = two_ends(
        vec![mark, Span::styled(format!(" {}", c.label), base)],
        Span::styled(pad_right(&c.value), value),
        cells.saturating_sub(bar_w),
        base,
    );
    if let Some(b) = bar {
        line.spans.push(Span::styled(b, value));
    }
    line
}
