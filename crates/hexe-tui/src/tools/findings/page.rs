//! A finding as a page (`docs/ux/findings.md` §5, layout "B, Page"): what
//! it is, what was decided, the user's note, and every place it was seen
//! at with the lines that prove it.
//!
//! ```text
//!  Input comes back unescaped in q                  Copy as Markdown
//!  F-11 · Medium ▾ · 14:02
//!
//!  ✓ Confirmed    Not real    Retest    Fixed              Details…
//!
//!  The value of q is written into the page as it was sent.
//!
//! ─ Note ─────────────────────────────────────────────────────────────
//!  Lands in the h1, no quotes needed.
//!
//! ─ Places · 3 ───────────────────────────────────────────────────────
//! ▸ GET shop.localhost/search?q=…   200  → Recast  Traffic  Map  whole…
//!      1 GET /search?q=… HTTP/1.1  │   21   <h1>Results for <hexe7Ctx>
//! ```
//!
//! The places are a list of their own ([`PageState::place`]); the note is
//! an editor ([`super::note`]). The rare fields stand behind `Details…`
//! ([`super::Content::Details`]). The cut-outs are made by the engine
//! ([`PlaceCut`]), so a page reads no message, only the few kilobytes it
//! shows. All of a target's text is drawn through [`Glyphs`]: a control or
//! a bidi character is an escape, never an effect.

use std::collections::HashMap;
use std::ops::Range;

use hexe_core::findings::{CutSide, EvidenceId, FindingId, PlaceCut, Side, SideCut, Status};
use hexe_core::http::display::{DisplayOptions, Glyph, Glyphs};
use hexe_core::tree::{ActionKind, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::Frame;

use super::actions::{status_word, FindingsCmd, PlaceVerb};
use super::note::{Note, Trouble};
use super::render::{date, severity_style};
use super::tree::{ctx, node, slot, untrusted, Ids, B, NEVER, READ};
use super::{Content, Findings, FindingsCalls, Shown, LIST, PAGE, SLOT_NOTE, SLOT_PLACES, VIEWER};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::evidence::SendTo;
use crate::tools::lens_tree::Nodes;
use crate::tools::oracle::text::fit_middle;
use crate::tools::proxy::columns;
use crate::tools::proxy::render::empty_state;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, AppRequest, Filled, RenderCx, ToolCx};

/// The page's text is at most this wide: longer lines are hard to read.
const MEASURE: u16 = 122;
/// Page rows from which it breathes (blank rows, both sides of a place).
const TALL: u16 = 34;
/// Page rows from which the description and the blank rows fit.
const MID: u16 = 24;
/// Cells from which a place shows its request beside its response.
const BESIDE: u16 = 100;
/// Most places a tree lists.
const TREE_PLACES: usize = 256;
/// Cells of a cut-out's line number.
const NUMBER: u16 = 6;

/// The cut-outs of the open finding.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum Places {
    /// Asked for.
    #[default]
    Reading,
    /// They could not be read.
    Failed,
    /// Here they are.
    Here(Vec<PlaceCut>),
}

impl Places {
    /// The places at hand.
    pub fn list(&self) -> &[PlaceCut] {
        match self {
            Self::Here(v) => v,
            _ => &[],
        }
    }
}

/// The page's state.
#[derive(Debug, Default)]
pub(super) struct PageState {
    /// The keys write the note (else they walk the places).
    pub note_keys: bool,
    /// The selected place.
    pub place: usize,
    /// Rows of the places in the last frame.
    pub rows: u16,
    /// The note's rect in the last frame.
    pub note_area: Option<Rect>,
    /// The open finding's note.
    pub note: Option<Note>,
    /// Notes that could not be saved when their finding was left.
    pub kept: HashMap<FindingId, super::note::Kept>,
    /// A Markdown copy waits for the update in flight.
    pub copy_due: bool,
}

// ---- behaviour --------------------------------------------------------------

impl Findings {
    /// The open finding's places at hand.
    pub(super) fn places(&self) -> &[PlaceCut] {
        self.open.as_ref().map_or(&[], |o| o.places.list())
    }

    /// The selected place's position in the finding's evidence.
    pub(super) fn place_evidence(&self) -> Option<usize> {
        let id: EvidenceId = self.places().get(self.page.place)?.evidence;
        self.open
            .as_ref()?
            .evidence
            .as_ref()?
            .iter()
            .position(|e| e.id == id)
    }

    /// Moves the selected place by `delta`.
    pub(super) fn step_place(&mut self, delta: isize) {
        let last = self.places().len().saturating_sub(1);
        self.page.place = self.page.place.saturating_add_signed(delta).min(last);
    }

    /// The keys go to the note.
    pub(super) fn focus_note(&mut self, cx: &mut ToolCx) {
        if self.open.is_none() {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        }
        self.focus(PAGE);
        self.page.note_keys = true;
    }

    /// `action` on the page.
    pub(super) fn page_action(
        &mut self,
        action: &Action,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.page.note_keys {
            if self.note_action(action, cx) {
                return true;
            }
            if *action == Action::Cancel {
                self.save_note(api);
                self.page.note_keys = false;
                return true;
            }
            return false;
        }
        // About as many places as fit: a page step keeps one in view.
        let step = isize::try_from((self.page.rows / 6).max(1)).unwrap_or(1);
        match action {
            Action::ScrollUp => self.step_place(-1),
            Action::ScrollDown => self.step_place(1),
            Action::PageUp => self.step_place(-step),
            Action::PageDown => self.step_place(step),
            Action::ScrollTop => self.page.place = 0,
            Action::ScrollBottom => self.step_place(isize::MAX),
            Action::Confirm if self.open.is_some() => {
                if self.places().is_empty() {
                    self.toggle_details(api, cx);
                } else {
                    self.whole_message(api, cx);
                }
            }
            Action::Search => self.open_filter(),
            Action::Cancel => {
                self.focus(LIST);
            }
            _ => return false,
        }
        true
    }

    /// A press on place `at`, or on one of its words.
    pub(super) fn press_place(
        &mut self,
        at: u16,
        verb: PlaceVerb,
        api: Option<&dyn FindingsCalls>,
        cx: &mut ToolCx,
    ) {
        self.leave_pane(api, cx);
        self.focus(PAGE);
        self.page.note_keys = false;
        if usize::from(at) >= self.places().len() {
            return;
        }
        self.page.place = usize::from(at);
        match verb {
            PlaceVerb::Select => {}
            PlaceVerb::Recast => self.send_evidence(SendTo::Recast, api, cx),
            PlaceVerb::Traffic => self.show_in_traffic(cx),
            PlaceVerb::Map => self.show_on_map(cx),
            PlaceVerb::Whole => self.whole_message(api, cx),
        }
    }

    /// `findings.show_on_map`: the place's host, selected on the Map.
    pub(super) fn show_on_map(&mut self, cx: &mut ToolCx) {
        match self.exchange_evidence() {
            Ok((_, x)) => cx.request(AppRequest::MapHost(x.target.host.clone())),
            Err(why) => cx.toast(why, ToastLevel::Info),
        }
    }

    /// `findings.whole_message`: the selected place's message with the
    /// proof, at its mark, in place of the page; again: back to the page.
    pub(super) fn whole_message(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        if self.content == Content::Whole {
            self.focus(PAGE);
            return;
        }
        let at = match self.exchange_evidence() {
            Ok((i, _)) => i,
            Err(why) => {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        };
        let side = self
            .open
            .as_ref()
            .and_then(|o| {
                let id = o.evidence.as_ref()?.get(at)?.id;
                o.places.list().iter().find(|p| p.evidence == id)
            })
            .map_or(Side::Request, PlaceCut::proof);
        self.leave_pane(api, cx);
        self.save_text(api, cx);
        self.viewer.to_mark = true;
        self.show(Shown::Evidence(at, side), api);
        if self.viewer.pane.is_some() {
            // It was shown already: its caret stays where the user left it.
            self.viewer.to_mark = false;
        }
        self.content = Content::Whole;
        self.panes.set_focus(VIEWER);
    }

    /// `findings.details`: the rare fields in place of the page, or back.
    pub(super) fn toggle_details(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        self.leave_pane(api, cx);
        self.focus(if self.content == Content::Details {
            PAGE
        } else {
            super::DETAIL
        });
    }
}

// ---- text -------------------------------------------------------------------

fn cells(s: &str) -> u16 {
    u16::try_from(columns::cells(s)).unwrap_or(u16::MAX)
}

/// `text` as one line of at most `room` cells, cut with `…`; controls and
/// invisible characters are escapes (`\x1b`, `\u{202e}`).
pub(super) fn fit_line(text: &str, room: u16) -> String {
    let room = usize::from(room);
    let mut out = String::new();
    // A title is capped by the store; an import's may be anything.
    let bytes = text.as_bytes();
    let whole = hexe_core::http::Span::new(0, bytes.len());
    for g in Glyphs::new(bytes, whole, 0, DisplayOptions::default()) {
        if g.end_col() > room {
            // Room for the `…`.
            while columns::cells(&out) >= room && out.pop().is_some() {}
            if room > 0 {
                out.push('…');
            }
            break;
        }
        out.push_str(&g.text().to_string());
    }
    out
}

/// `text` as paragraphs broken at spaces into rows of `width` cells, at
/// most `max` of them; the last one ends in `…` when there is more.
fn prose(text: &str, width: u16, max: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    // Far more than any page shows; the whole text is in Details.
    let limit = usize::from(width).saturating_mul(max.saturating_add(1)) * 4;
    let mut cut = text.len() > limit;
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    'text: for line in text.get(..end).unwrap_or_default().lines() {
        let mut row = String::new();
        for word in line.split_whitespace() {
            let word = fit_line(word, width);
            let gap = u16::from(!row.is_empty());
            if cells(&row).saturating_add(gap).saturating_add(cells(&word)) > width {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= max {
                    cut = true;
                    break 'text;
                }
            } else if gap > 0 {
                row.push(' ');
            }
            row.push_str(&word);
        }
        if rows.len() >= max {
            cut = true;
            break;
        }
        rows.push(row);
    }
    rows.truncate(max);
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    if cut {
        if let Some(last) = rows.last_mut() {
            *last = format!("{} …", fit_line(last, width.saturating_sub(2)));
        }
    }
    rows
}

/// `host/path` in `room` cells: the host gives way first, in its middle,
/// then it is left out; the path is what tells two places apart.
fn address(p: &PlaceCut, room: u16) -> String {
    let host = columns::clean(&p.target.authority());
    let path = if p.path.starts_with('/') || p.path.is_empty() {
        p.path.clone()
    } else {
        format!(" {}", p.path)
    };
    // The path is cut first so that a huge one costs nothing.
    let path = fit_line(&path, 1024);
    let left = room.saturating_sub(cells(&path));
    if cells(&host) <= left {
        format!("{host}{path}")
    } else if left >= 8 {
        format!("{}{path}", fit_middle(&host, usize::from(left)))
    } else if path.is_empty() {
        fit_middle(&host, usize::from(room))
    } else {
        fit_line(&path, room)
    }
}

/// `14:02` for today, else the day.
fn when(t: std::time::SystemTime, now: std::time::SystemTime) -> String {
    if date(t) == date(now) {
        columns::clock(t).chars().take(5).collect()
    } else {
        date(t)
    }
}

// ---- cut-outs ---------------------------------------------------------------

/// The lines of a cut-out, without their line breaks.
fn cut_lines(c: &SideCut) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < c.bytes.len() {
        let rest = c.bytes.get(at..).unwrap_or_default();
        let (len, next) = match rest.iter().position(|b| *b == b'\n') {
            Some(n) => (n, at + n + 1),
            None => (rest.len(), c.bytes.len()),
        };
        let mut end = at + len;
        if end > at && c.bytes.get(end - 1) == Some(&b'\r') {
            end -= 1;
        }
        out.push(at..end);
        at = next;
    }
    out
}

/// The `n` lines of `lines` with the mark in their middle.
fn around_mark(c: &SideCut, lines: &[Range<usize>], n: usize) -> Range<usize> {
    let mark = c.marks.first().map_or(0, |m| {
        lines
            .iter()
            .rposition(|l| l.start <= m.start)
            .unwrap_or_default()
    });
    let start = mark
        .saturating_sub(n / 2)
        .min(lines.len().saturating_sub(n));
    start..start.saturating_add(n).min(lines.len())
}

/// Rows `side` needs, at most `max`.
fn side_rows(side: &CutSide, max: u16) -> u16 {
    match side {
        CutSide::Cut(c) => u16::try_from(cut_lines(c).len())
            .unwrap_or(u16::MAX)
            .clamp(1, max.max(1)),
        _ => 1,
    }
}

/// Draws one line of a cut-out, moved left when its mark would be out of
/// sight.
fn draw_cut_line(
    buf: &mut Buffer,
    area: Rect,
    c: &SideCut,
    line: Range<usize>,
    base: Style,
    theme: &Theme,
) {
    let w = usize::from(area.width);
    if w == 0 {
        return;
    }
    let span = hexe_core::http::Span::new(line.start, line.end);
    // A cut-out is capped (8 KiB), and so is this walk.
    let glyphs: Vec<Glyph> = Glyphs::new(&c.bytes, span, 0, DisplayOptions::default()).collect();
    let total = glyphs.last().map_or(0, Glyph::end_col);
    let marked = |g: &Glyph| {
        c.marks
            .iter()
            .any(|m| m.start < g.span.end && g.span.start < m.end)
    };
    let skip = glyphs
        .iter()
        .find(|g| marked(g))
        .map(|g| g.col)
        .filter(|col| total > w && *col > w * 2 / 3)
        .map_or(0, |col| col - w / 3);
    let mut x = area.x;
    let right = area.right();
    if skip > 0 {
        buf.set_string(x, area.y, "…", theme.muted().patch(base));
        x += 1;
    }
    for g in glyphs.iter().filter(|g| g.col >= skip) {
        let gw = u16::try_from(g.width).unwrap_or(u16::MAX);
        if x.saturating_add(gw) > right {
            buf.set_string(right - 1, area.y, "…", base.fg(theme.text_muted));
            break;
        }
        let mut st = if g.kind.is_escape() {
            base.fg(theme.escape)
        } else {
            base
        };
        if marked(g) {
            st = theme.search_hit(st).add_modifier(Modifier::BOLD);
        }
        buf.set_string(x, area.y, g.text().to_string(), st);
        x += gw;
    }
}

/// Draws `side` in `area` on the raised ground.
fn draw_side(buf: &mut Buffer, area: Rect, side: &CutSide, what: Side, theme: &Theme) {
    let base = Style::default().fg(theme.text).bg(theme.surface);
    buf.set_style(area, base);
    let muted = Style::default().fg(theme.text_muted).bg(theme.surface);
    let c = match side {
        CutSide::Cut(c) => c,
        other => {
            let text = match (other, what) {
                (CutSide::Lost, _) => "The recorded bytes cannot be read any more",
                (_, Side::Request) => "No request was recorded",
                (_, Side::Response) => "No response was recorded",
            };
            buf.set_stringn(
                area.x.saturating_add(NUMBER),
                area.y,
                text,
                usize::from(area.width.saturating_sub(NUMBER)),
                muted,
            );
            return;
        }
    };
    let lines = cut_lines(c);
    let shown = around_mark(c, &lines, usize::from(area.height));
    for (k, i) in shown.enumerate() {
        let Some(line) = lines.get(i) else { break };
        let y = area.y.saturating_add(u16::try_from(k).unwrap_or(u16::MAX));
        let n = c.first_line.saturating_add(i);
        buf.set_stringn(
            area.x,
            y,
            format!("{n:>5} "),
            usize::from(area.width),
            muted,
        );
        let text = Rect {
            x: area.x.saturating_add(NUMBER),
            y,
            width: area.width.saturating_sub(NUMBER + 1),
            height: 1,
        };
        draw_cut_line(buf, text, c, line.clone(), base, theme);
    }
}

/// How the places are laid out for a size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Blocks {
    /// Request beside response; else the side with the proof alone.
    beside: bool,
    /// Rows of a cut-out at most.
    rows: u16,
    /// Blank rows between two places.
    gap: u16,
}

impl Blocks {
    fn of(area: Rect, page_rows: u16, places: usize) -> Self {
        let beside = area.width >= BESIDE && page_rows >= TALL;
        let rows = if places == 1 {
            // One place gets the room the others would have.
            area.height.saturating_sub(1).clamp(1, 25)
        } else if beside {
            5
        } else {
            3
        };
        Self {
            beside,
            rows,
            gap: u16::from(beside),
        }
    }

    /// The side shown alone: the one with the proof; without any mark a
    /// missing response is what there is to say.
    fn side(p: &PlaceCut) -> Side {
        let marked = |s: &CutSide| matches!(s, CutSide::Cut(c) if !c.marks.is_empty());
        if !marked(&p.request) && p.response == CutSide::NotRecorded {
            Side::Response
        } else {
            p.proof()
        }
    }

    /// Rows of `p`: its head and its cut-outs.
    fn height(self, p: &PlaceCut) -> u16 {
        let rows = if self.beside {
            side_rows(&p.request, self.rows).max(side_rows(&p.response, self.rows))
        } else {
            match Self::side(p) {
                Side::Request => side_rows(&p.request, self.rows),
                Side::Response => side_rows(&p.response, self.rows),
            }
        };
        rows.saturating_add(1)
    }

    /// The first place drawn so that `selected` fits in `height` rows.
    fn first(self, places: &[PlaceCut], selected: usize, height: u16) -> usize {
        let Some(p) = places.get(selected) else {
            return 0;
        };
        let mut used = self.height(p);
        let mut first = selected;
        while let Some(above) = first.checked_sub(1).and_then(|i| places.get(i)) {
            used = used
                .saturating_add(self.height(above))
                .saturating_add(self.gap);
            if used > height {
                break;
            }
            first -= 1;
        }
        first
    }
}

// ---- the tree ---------------------------------------------------------------

/// The page's node ids.
fn at(key: &'static str) -> NodeId {
    Ids::page().child(&slot(key))
}

fn place_id(i: usize) -> NodeId {
    at("places")
        .child(&slot("rows"))
        .child(&NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)))
}

/// The four decisions, in their fixed places.
const DECISIONS: [(&str, Status); 4] = [
    ("confirmed", Status::Confirmed),
    ("not-real", Status::FalsePositive),
    ("retest", Status::Retest),
    ("fixed", Status::Fixed),
];

/// The verbs of a place, in their order at its head.
const VERBS: [(&str, &str, PlaceVerb); 4] = [
    ("recast", "→ Recast", PlaceVerb::Recast),
    ("traffic", "Traffic", PlaceVerb::Traffic),
    ("map", "Map", PlaceVerb::Map),
    ("whole", "whole message", PlaceVerb::Whole),
];

/// The page as a tree. The note's text stays out of it: it is private.
pub(super) fn spec(f: &Findings, focused: bool, b: &mut B) -> NodeSpec {
    let mut page = node(slot("page"), Role::Region, "Finding");
    let Some(o) = &f.open else {
        let mut empty = node(slot("empty"), Role::Paragraph, "Empty")
            .value(TreeText::hexe(if f.selected_id.is_some() {
                "Loading finding…"
            } else {
                "No finding selected"
            }))
            .state(NodeState::FOCUSABLE);
        if focused {
            empty = empty
                .context(ctx(Context::List))
                .state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        return page.child(
            node(slot("places"), Role::Region, "Places")
                .context(ctx(Context::FindingDetail))
                .child(empty),
        );
    };
    let d = &o.draft;
    page = page
        .child(node(slot("title"), Role::Heading, "Title").value(untrusted(&d.title)))
        .child(
            node(slot("copy"), Role::Button, "Copy as Markdown").action(b.cmd(
                at("copy"),
                FindingsCmd::CopyMarkdown,
                ActionKind::Primary,
                NEVER,
            )),
        )
        .child(
            node(slot("facts"), Role::Paragraph, "Facts")
                // The author may come from an import.
                .value(untrusted(&format!("{} · {}", o.finding.label(), d.author))),
        )
        .child(
            node(slot("severity"), Role::Button, "Severity")
                .value(TreeText::hexe(d.severity.label()))
                .action(b.cmd(
                    at("severity"),
                    FindingsCmd::SetSeverityMenu,
                    ActionKind::Primary,
                    NEVER,
                )),
        );
    let mut decisions = node(slot("decision"), Role::Toolbar, "Decision");
    for (key, s) in DECISIONS {
        let on = d.status == s;
        // A second press never undoes a decision: it opens the menu.
        let cmd = if on {
            FindingsCmd::SetStatusMenu
        } else {
            FindingsCmd::SetStatus(s)
        };
        let id = at("decision").child(&slot(key));
        let mut n = node(slot(key), Role::Button, status_word(s)).action(b.cmd(
            id,
            cmd,
            ActionKind::Primary,
            NEVER,
        ));
        if on {
            n = n.state(NodeState::SELECTED);
        }
        decisions = decisions.child(n);
    }
    page = page.child(decisions);
    page = page.child(
        node(slot("details"), Role::Button, "Details…").action(b.cmd(
            at("details"),
            FindingsCmd::Details,
            ActionKind::Primary,
            READ,
        )),
    );
    if let Some(h) = f.hints.get(&o.finding.id).and_then(|h| h.first()) {
        page = page.child(
            node(slot("duplicates"), Role::Button, "Possible duplicate")
                .value(TreeText::hexe(format!("F-{}", h.seq)))
                .action(b.cmd(
                    at("duplicates"),
                    FindingsCmd::ListDuplicates,
                    ActionKind::Primary,
                    READ,
                )),
        );
    }
    if !d.description.trim().is_empty() {
        let first = d.description.lines().find(|l| !l.trim().is_empty());
        page = page.child(
            node(slot("description"), Role::Paragraph, "Description")
                .value(untrusted(first.unwrap_or_default()))
                .count(Count {
                    total: d.description.lines().count() as u64,
                    first_shown: 0,
                }),
        );
    }
    page = page.child(note_spec(f, focused, b));
    for (key, label, cmd) in trouble_buttons(f) {
        page = page.child(node(slot(key), Role::Button, label).action(b.cmd(
            at(key),
            cmd,
            ActionKind::Primary,
            NEVER,
        )));
    }
    page.child(places_spec(f, focused, b))
}

/// The note: how long it is and whether it is saved.
fn note_spec(f: &Findings, focused: bool, b: &mut B) -> NodeSpec {
    let lines = f.page.note.as_ref().map_or(0, |n| {
        let bytes = n.editor.message().as_bytes();
        if bytes.is_empty() {
            0
        } else {
            1 + bytes.iter().filter(|b| **b == b'\n').count() as u64
        }
    });
    let mut n = node(slot("note"), Role::MultilineTextInput, "Note")
        .context(ctx(Context::Editor))
        .count(Count {
            total: lines,
            first_shown: 0,
        })
        .action(b.cmd(at("note"), FindingsCmd::Note, ActionKind::Primary, NEVER));
    n.description = Some(TreeText::hexe(note_state(f).unwrap_or("saved")));
    n.state(if focused && f.page.note_keys {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    })
}

/// What is wrong with the note, in words.
fn note_state(f: &Findings) -> Option<&'static str> {
    match f.page.note.as_ref()?.trouble.as_ref()? {
        Trouble::Failed(_) => Some("not saved"),
        Trouble::Changed(_) => Some("not saved · changed elsewhere"),
    }
}

/// The ways out of a note that is not saved.
fn trouble_buttons(f: &Findings) -> Vec<(&'static str, &'static str, FindingsCmd)> {
    match f.page.note.as_ref().and_then(|n| n.trouble.as_ref()) {
        None => Vec::new(),
        Some(Trouble::Failed(_)) => vec![("note-keep", "Try again", FindingsCmd::NoteKeep)],
        Some(Trouble::Changed(_)) => vec![
            ("note-keep", "Keep mine", FindingsCmd::NoteKeep),
            ("note-take", "Take theirs", FindingsCmd::NoteTake),
        ],
    }
}

/// The places: a list of its own.
fn places_spec(f: &Findings, focused: bool, b: &mut B) -> NodeSpec {
    let places = f.places();
    let keys = focused && !f.page.note_keys;
    let mut rows = node(slot("rows"), Role::List, "Places")
        .context(ctx(Context::List))
        .count(Count {
            total: places.len() as u64,
            first_shown: 0,
        })
        .state(if keys {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        });
    for (i, p) in places.iter().enumerate().take(TREE_PLACES) {
        let id = place_id(i);
        let n = u16::try_from(i).unwrap_or(u16::MAX);
        let status = p
            .status
            .map_or_else(|| "no response".to_owned(), |s| s.to_string());
        let mut item = NodeSpec::new(
            NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
            Role::ListItem,
            TreeText::hexe("Place"),
        )
        .value(untrusted(&format!("{} {}", p.method, address(p, 100))))
        .description(TreeText::hexe(status))
        .state(NodeState::FOCUSABLE)
        .action(b.cmd(
            id,
            FindingsCmd::Place {
                at: n,
                verb: PlaceVerb::Select,
            },
            ActionKind::Primary,
            READ,
        ));
        if i == f.page.place {
            item = item.state(NodeState::FOCUSABLE | NodeState::SELECTED);
        }
        for (key, label, verb) in VERBS {
            let agent = if verb == PlaceVerb::Whole {
                READ
            } else {
                NEVER
            };
            item = item.child(node(slot(key), Role::Button, label).action(b.cmd(
                id.child(&slot(key)),
                FindingsCmd::Place { at: n, verb },
                ActionKind::Primary,
                agent,
            )));
        }
        rows = rows.child(item);
    }
    node(slot("places"), Role::Region, "Places")
        .context(ctx(Context::FindingDetail))
        .child(rows)
}

// ---- drawing ----------------------------------------------------------------

/// Draws the page in `area`.
#[allow(clippy::too_many_arguments)] // the lens renderers' shared inputs
pub(super) fn draw(
    f: &Findings,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.width < 10 || area.height == 0 {
        return;
    }
    if f.open.is_none() {
        draw_no_finding(f, area, frame, cx);
        return;
    }
    let sheet = Rect {
        width: area.width.saturating_sub(1).min(MEASURE + 1),
        ..area
    };
    let body = Rect {
        x: sheet.x.saturating_add(1),
        width: sheet.width.saturating_sub(1),
        ..sheet
    };
    let (tall, mid) = (area.height >= TALL, area.height >= MID);
    let blank = u16::from(mid);
    let mut y = area.y;
    let bottom = area.bottom();
    let row = |y: u16| Rect {
        y,
        height: u16::from(y < bottom),
        ..body
    };
    draw_title(f, row(y), frame.buffer_mut(), hits, nodes, theme);
    y += 1;
    if y < bottom {
        draw_facts(f, row(y), frame.buffer_mut(), hits, nodes, cx);
    }
    y += 1 + blank;
    if y < bottom {
        draw_decisions(f, row(y), frame.buffer_mut(), hits, nodes, theme);
    }
    y += 1 + blank;
    // The description: a look at it; all of it stands in Details.
    let Some(o) = &f.open else { return };
    if mid {
        let max = if tall { 6 } else { 2 };
        let rows = prose(&o.draft.description, body.width, max);
        for text in &rows {
            if y >= bottom {
                break;
            }
            let st = Style::default().fg(theme.text);
            frame.buffer_mut().set_string(body.x, y, text, st);
            y += 1;
        }
        y += u16::from(!rows.is_empty());
    }
    // The note.
    if y >= bottom {
        return;
    }
    let rule = Rect {
        y,
        height: 1,
        ..sheet
    };
    draw_note_rule(f, rule, frame.buffer_mut(), hits, nodes, cx);
    y += 1;
    let least = if tall {
        3
    } else if mid {
        2
    } else {
        1
    };
    let lines = f.page.note.as_ref().map_or(0, |n| {
        let bytes = n.editor.message().as_bytes();
        // A guess good enough for a height: long lines wrap.
        let wraps = bytes.len() / usize::from(body.width.max(1));
        bytes.iter().filter(|b| **b == b'\n').count() + wraps + 1
    });
    let most = if f.page.note_keys {
        area.height / 2
    } else {
        area.height / 5
    };
    let want = u16::try_from(lines)
        .unwrap_or(u16::MAX)
        .min(most)
        .max(least);
    let note = Rect {
        y,
        height: want.min(bottom.saturating_sub(y)),
        ..body
    };
    draw_note(f, index, note, frame, hits, nodes, cx);
    y = note.bottom().saturating_add(1);
    if y >= bottom {
        return;
    }
    // The places.
    let rule = Rect {
        y,
        height: 1,
        ..sheet
    };
    let blocks_area = Rect {
        y: y + 1,
        height: bottom.saturating_sub(y + 1),
        ..sheet
    };
    let blocks = Blocks::of(blocks_area, area.height, f.places().len());
    let first = blocks.first(f.places(), f.page.place, blocks_area.height);
    draw_places_rule(f, first, rule, frame.buffer_mut(), theme);
    hits.note(index, SLOT_PLACES, LayoutNote::Area(blocks_area));
    draw_places(
        f,
        blocks,
        first,
        blocks_area,
        frame.buffer_mut(),
        hits,
        nodes,
        cx,
    );
}

fn draw_no_finding(f: &Findings, area: Rect, frame: &mut Frame, cx: &RenderCx) {
    let chain = [Context::List, Context::FindingList, Context::Findings];
    let lines: Vec<Filled> = if f.selected_id.is_some() {
        vec!["Loading finding…".into()]
    } else if f.rejected() > 0 && super::side::none_listed(f) {
        vec![super::side::empty_text(f).unwrap_or_default().into()]
    } else if super::side::none_listed(f) && !f.filter.is_active() {
        vec![
            "No findings yet".into(),
            "Right-click a request › Create finding".into(),
            fill_marked(
                "or press {findings.new} for a blank one",
                &chain,
                &cx.labels,
                &cx.values,
            ),
        ]
    } else {
        vec!["No finding selected".into()]
    };
    empty_state(&lines, area, frame, cx.theme);
}

/// A word on the raised ground, as a button.
fn button(theme: &Theme) -> Style {
    Style::default().fg(theme.text).bg(theme.surface_raised)
}

fn draw_title(
    f: &Findings,
    row: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let Some(o) = &f.open else { return };
    let copy = " Copy as Markdown ";
    let w = cells(copy);
    let mut room = row.width;
    if row.width > w + 12 {
        let r = Rect {
            x: row.right() - w,
            width: w,
            ..row
        };
        buf.set_string(r.x, r.y, copy, button(theme).add_modifier(Modifier::BOLD));
        nodes.place(hits, r, at("copy"));
        room = row.width - w - 2;
    }
    buf.set_string(
        row.x,
        row.y,
        fit_line(&o.draft.title, room),
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    );
}

fn draw_facts(
    f: &Findings,
    row: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let Some(o) = &f.open else { return };
    let muted = theme.muted();
    let label = format!("{} · ", o.finding.label());
    buf.set_stringn(row.x, row.y, &label, usize::from(row.width), muted);
    let x = row.x.saturating_add(cells(&label));
    // With a CVSS vector the severity follows it: no menu to offer.
    let arrow = if o.draft.cvss.is_some() { "" } else { " ▾" };
    let sev = format!("{}{arrow}", o.draft.severity.label());
    let r = Rect {
        x,
        width: cells(&sev),
        ..row
    }
    .intersection(row);
    buf.set_stringn(
        x,
        row.y,
        &sev,
        usize::from(r.width),
        severity_style(o.draft.severity, theme).add_modifier(Modifier::BOLD),
    );
    nodes.place(hits, r, at("severity"));
    let mut rest = String::new();
    if let Some(c) = &o.draft.cvss {
        rest.push_str(&format!(" · CVSS {:.1}", c.score()));
    }
    if !o.draft.author.trim().is_empty() {
        rest.push_str(" · ");
        rest.push_str(&fit_line(&o.draft.author, 40));
    }
    rest.push_str(&format!(" · {}", when(o.finding.created_at, cx.now)));
    let at_x = r.right();
    let mut end = row.right();
    if let Some(h) = f.hints.get(&o.finding.id).and_then(|h| h.first()) {
        let text = format!("Looks like F-{}", h.seq);
        let w = cells(&text);
        if row.width > w.saturating_add(40) {
            let r = Rect {
                x: row.right() - w,
                width: w,
                ..row
            };
            buf.set_string(r.x, r.y, &text, Style::default().fg(theme.warn));
            nodes.place(hits, r, at("duplicates"));
            end = r.x.saturating_sub(2);
        }
    }
    let room = end.saturating_sub(at_x);
    buf.set_string(at_x, row.y, columns::fit(&rest, room), muted);
}

fn draw_decisions(
    f: &Findings,
    row: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let Some(o) = &f.open else { return };
    let mut x = row.x;
    for (key, s) in DECISIONS {
        let on = o.draft.status == s;
        // Every button keeps its place: the sign has its own cells.
        let word = if s == Status::Confirmed && !on {
            "Confirm  "
        } else {
            status_word(s)
        };
        let text = format!(" {} {word} ", if on { "✓" } else { " " });
        let w = cells(&text);
        if x.saturating_add(w) > row.right() {
            break;
        }
        let st = match (on, s) {
            (true, Status::FalsePositive) => button(theme)
                .fg(theme.text_muted)
                .add_modifier(Modifier::BOLD),
            (true, Status::Retest) => button(theme).fg(theme.warn).add_modifier(Modifier::BOLD),
            (true, _) => button(theme).fg(theme.ok).add_modifier(Modifier::BOLD),
            // The two decisions a new finding waits for.
            (false, Status::Confirmed | Status::FalsePositive) => {
                button(theme).add_modifier(Modifier::BOLD)
            }
            (false, _) => button(theme).fg(theme.text_muted),
        };
        buf.set_string(x, row.y, &text, st);
        let id = at("decision").child(&slot(key));
        nodes.place(hits, Rect { x, width: w, ..row }, id);
        x = x.saturating_add(w).saturating_add(1);
    }
    let details = "Details…";
    let w = cells(details);
    let r = Rect {
        x: row.right().saturating_sub(w + 1),
        width: w,
        ..row
    };
    if r.x > x {
        buf.set_string(r.x, r.y, details, Style::default().fg(theme.text));
        nodes.place(hits, r, at("details"));
    }
}

/// `─ Title · more ───────`: a rule over `row`.
fn draw_rule(buf: &mut Buffer, row: Rect, title: &str, more: &[(String, Style)], theme: &Theme) {
    let line = Style::default().fg(theme.border);
    let glyph = crate::shell::RULE;
    buf.set_string(row.x, row.y, glyph.repeat(usize::from(row.width)), line);
    let mut x = row.x.saturating_add(1);
    let mut put = |x: &mut u16, s: &str, st: Style| {
        let room = row.right().saturating_sub(*x);
        buf.set_stringn(*x, row.y, s, usize::from(room), st);
        *x = x.saturating_add(cells(s).min(room));
    };
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    put(&mut x, &format!(" {title}"), bold);
    for (text, st) in more {
        put(&mut x, " · ", theme.muted());
        put(&mut x, text, *st);
    }
    put(&mut x, " ", line);
}

fn draw_note_rule(
    f: &Findings,
    row: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let mut more = Vec::new();
    let warn = Style::default().fg(theme.warn);
    match f.page.note.as_ref().and_then(|n| n.trouble.as_ref()) {
        Some(Trouble::Failed(why)) => {
            more.push(("not saved".to_owned(), warn));
            let room = row.width.saturating_sub(40);
            if room >= 12 {
                more.push((columns::fit(why, room), theme.muted()));
            }
        }
        Some(Trouble::Changed(_)) => {
            more.push(("not saved".to_owned(), warn));
            if row.width >= 72 {
                more.push(("changed elsewhere".to_owned(), theme.muted()));
            }
        }
        None => {}
    }
    draw_rule(buf, row, "Note", &more, theme);
    // The ways out, from the right.
    let mut right = row.right().saturating_sub(2);
    for (key, label, _) in trouble_buttons(f).into_iter().rev() {
        let w = cells(label).saturating_add(2);
        let Some(x) = right.checked_sub(w).filter(|x| *x > row.x + 18) else {
            break;
        };
        let r = Rect { x, width: w, ..row };
        let st = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
        buf.set_string(x, row.y, format!(" {label} "), st);
        nodes.place(hits, r, at(key));
        right = x.saturating_sub(1);
    }
}

fn draw_note(
    f: &Findings,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let Some(n) = &f.page.note else { return };
    if area.is_empty() {
        return;
    }
    let keys = f.page.note_keys && f.panes.focus() == PAGE && cx.show_focus;
    // The pane's press, so the editor gets the click, the drag and the
    // double click as they are (`Findings::click`).
    nodes.place_as(
        hits,
        area,
        at("note"),
        HitTarget::Pane {
            tool: index,
            pane: PAGE,
        },
    );
    hits.note(index, SLOT_NOTE, LayoutNote::Area(area));
    let view = n.editor.render(area, frame.buffer_mut(), theme, keys);
    if keys {
        if let Some(pos) = view.cursor {
            frame.set_cursor_position(pos);
        }
    }
    hits.note(index, PAGE, LayoutNote::Editor(view));
    if n.editor.message().is_empty() && !keys {
        frame.buffer_mut().set_stringn(
            area.x,
            area.y,
            "Write what you saw. It is part of the Markdown.",
            usize::from(area.width),
            theme.muted(),
        );
    }
}

fn draw_places_rule(f: &Findings, first: usize, row: Rect, buf: &mut Buffer, theme: &Theme) {
    let Some(o) = &f.open else { return };
    let muted = theme.muted();
    let n = o.places.list().len();
    let mut more = Vec::new();
    if n > 0 {
        more.push((n.to_string(), muted));
    }
    if first > 0 {
        more.push((format!("{first} above"), muted));
    }
    // Notes, files and jobs are evidence too, but no place.
    let all = o.evidence.as_ref().map_or(0, Vec::len);
    if matches!(o.places, Places::Here(_)) && all > n {
        let k = all - n;
        let s = if k == 1 { "" } else { "s" };
        more.push((format!("{k} other item{s} in Details"), muted));
    }
    draw_rule(buf, row, "Places", &more, theme);
}

#[allow(clippy::too_many_arguments)] // geometry, buffer, hit map, tree
fn draw_places(
    f: &Findings,
    blocks: Blocks,
    first: usize,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let Some(o) = &f.open else { return };
    let say = |buf: &mut Buffer, text: &str| {
        if area.height > 0 {
            buf.set_stringn(
                area.x.saturating_add(1),
                area.y,
                text,
                usize::from(area.width.saturating_sub(1)),
                theme.muted(),
            );
        }
    };
    match &o.places {
        Places::Reading => return say(buf, "Reading the places…"),
        Places::Failed => return say(buf, "The places could not be read · Details… lists them"),
        Places::Here(v) if v.is_empty() => {
            return say(buf, "No request yet · right-click one › Add as evidence")
        }
        Places::Here(_) => {}
    }
    let mut y = area.y;
    for (i, p) in o.places.list().iter().enumerate().skip(first) {
        if y >= area.bottom() {
            break;
        }
        let head = Rect {
            y,
            height: 1,
            ..area
        };
        draw_place_head(f, i, p, head, blocks, buf, hits, nodes, cx);
        let rows = blocks
            .height(p)
            .saturating_sub(1)
            .min(area.bottom().saturating_sub(y + 1));
        let cut = Rect {
            x: area.x.saturating_add(2),
            y: y + 1,
            width: area.width.saturating_sub(2),
            height: rows,
        };
        if rows > 0 && blocks.beside {
            let left = Rect {
                width: cut.width.saturating_mul(2) / 5,
                ..cut
            };
            let right = Rect {
                x: left.right().saturating_add(1),
                width: cut.width.saturating_sub(left.width + 1),
                ..cut
            };
            draw_side(buf, left, &p.request, Side::Request, theme);
            draw_side(buf, right, &p.response, Side::Response, theme);
        } else if rows > 0 {
            let side = Blocks::side(p);
            let shown = match side {
                Side::Request => &p.request,
                Side::Response => &p.response,
            };
            draw_side(buf, cut, shown, side, theme);
        }
        y = cut.bottom().saturating_add(blocks.gap);
    }
}

#[allow(clippy::too_many_arguments)] // geometry, buffer, hit map, tree
fn draw_place_head(
    f: &Findings,
    i: usize,
    p: &PlaceCut,
    row: Rect,
    blocks: Blocks,
    buf: &mut Buffer,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let id = place_id(i);
    let selected = f.page.place == i;
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    nodes.place(hits, row, id);
    if selected {
        buf.set_style(row, base);
        let keys = cx.show_focus && f.panes.focus() == PAGE && !f.page.note_keys;
        let mark = if keys { theme.accent } else { theme.text_muted };
        buf.set_string(row.x, row.y, "▸", theme.tint(base, mark, true));
    }
    // The words, from the right; the last one only where it has room.
    let mut right = row.right().saturating_sub(1);
    let verbs = if blocks.beside {
        &VERBS[..]
    } else {
        &VERBS[..3]
    };
    for (key, label, _) in verbs.iter().rev() {
        let w = cells(label);
        let Some(x) = right.checked_sub(w).filter(|x| *x > row.x + 20) else {
            break;
        };
        buf.set_string(x, row.y, *label, base);
        nodes.place(hits, Rect { x, width: w, ..row }, id.child(&slot(key)));
        right = x.saturating_sub(3);
    }
    let status = p.status.map_or_else(|| "  –".to_owned(), |s| s.to_string());
    let x = right.saturating_sub(3).max(row.x);
    let st = theme.http_status(p.status);
    let st = if selected { base.patch(st) } else { st };
    buf.set_stringn(x, row.y, &status, 3, st);
    let end = x.saturating_sub(2);
    let start = row.x.saturating_add(2);
    let method = fit_line(&p.method, 7);
    let st = theme.http_method(p.method.as_bytes());
    let st = if selected { base.patch(st) } else { st };
    buf.set_stringn(
        start,
        row.y,
        &method,
        usize::from(end.saturating_sub(start)),
        st.add_modifier(Modifier::BOLD),
    );
    let to = start
        .saturating_add(cells(&method).max(3))
        .saturating_add(2);
    buf.set_string(to, row.y, address(p, end.saturating_sub(to)), base);
}

#[cfg(test)]
mod tests {
    // The `cut` helper takes a list of byte ranges to cut; a one-element
    // list is a deliberate single-mark test input, not the index-range
    // footgun this lint guards against.
    #![allow(clippy::single_range_in_vec_init)]
    use super::*;
    use proptest::prelude::*;

    fn cut(bytes: &[u8], marks: Vec<Range<usize>>) -> SideCut {
        SideCut {
            bytes: bytes::Bytes::copy_from_slice(bytes),
            offset: 0,
            first_line: 1,
            marks,
            total: bytes.len(),
        }
    }

    fn drawn(c: &SideCut, w: u16) -> String {
        let area = Rect::new(0, 0, w, 1);
        let mut buf = Buffer::empty(area);
        let line = cut_lines(c).first().cloned().unwrap_or(0..0);
        draw_cut_line(&mut buf, area, c, line, Style::default(), &Theme::dark());
        (0..w)
            .filter_map(|x| buf.cell((x, 0)).map(|c| c.symbol().to_owned()))
            .collect()
    }

    #[test]
    fn hostile_text_is_escaped_and_cut() {
        assert_eq!(fit_line("a\x1b[2Jb", 40), "a\\x1b[2Jb");
        assert_eq!(fit_line("x\u{202e}y", 40), "x\\u{202e}y");
        assert_eq!(fit_line("abcdef", 4), "abc…");
        assert_eq!(fit_line("abcd", 4), "abcd");
        assert_eq!(fit_line("abc", 0), "");
    }

    #[test]
    fn a_mark_far_right_is_moved_into_view() {
        let mut bytes = vec![b'a'; 500];
        bytes.extend_from_slice(b"HERE");
        bytes.extend_from_slice(&[b'b'; 500]);
        let row = drawn(&cut(&bytes, vec![500..504]), 30);
        assert!(row.starts_with('…') && row.contains("HERE"), "{row}");
        assert!(row.ends_with('…'), "{row}");
        assert_eq!(drawn(&cut(b"short", vec![0..5]), 8), "short   ");
    }

    #[test]
    fn the_mark_is_in_the_middle_of_its_lines() {
        let c = cut(b"1\n2\n3\n4\n5\n6\n7\n", vec![8..9]);
        let lines = cut_lines(&c);
        assert_eq!(lines.len(), 7);
        assert_eq!(around_mark(&c, &lines, 3), 3..6);
        assert_eq!(around_mark(&c, &lines, 20), 0..7);
    }

    #[test]
    fn prose_breaks_at_spaces_and_says_when_there_is_more() {
        assert_eq!(prose("one two three", 7, 5), ["one two", "three"]);
        let rows = prose("one two three four five", 9, 2);
        assert_eq!(rows.len(), 2);
        assert!(rows.last().is_some_and(|r| r.ends_with('…')), "{rows:?}");
        assert!(prose("", 10, 3).is_empty());
    }

    proptest! {
        #[test]
        fn no_text_breaks_the_page(text in ".{0,300}", w in 1u16..60, max in 1usize..5) {
            prop_assert!(cells(&fit_line(&text, w)) <= w);
            let rows = prose(&text, w, max);
            prop_assert!(rows.len() <= max);
        }

        #[test]
        fn no_bytes_break_a_cut_line(
            bytes in prop::collection::vec(any::<u8>(), 0..300),
            mark in 0usize..300,
            w in 1u16..50,
        ) {
            let end = bytes.len();
            let c = cut(&bytes, vec![mark.min(end)..end]);
            let _ = drawn(&c, w);
            let lines = cut_lines(&c);
            let shown = around_mark(&c, &lines, 3);
            prop_assert!(shown.end <= lines.len());
        }
    }
}
