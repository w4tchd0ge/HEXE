//! Text in a pane's bottom border, shared by bordered editor hosts (Proxy
//! history now; Recast and the intercept pane can adopt it).
//!
//! `editor.md` §6 host rule: a bordered host sets `show_status = false` and
//! draws the editor's [`EditorStatus`] in the bottom border instead, with
//! the position on the left, the caveat after it and the detection on the
//! right, in the editor's own narrowing order. One cell of border stays at
//! each corner, and every text run sits between single spaces so it never
//! touches the border line.
//!
//! The lens shell (U1) has no bottom border. There the focused editor's
//! status is recorded for the status line ([`HitMap::set_editor_status`],
//! shell.md L9; an unfocused pane's caveat is the `!` of
//! [`crate::tools::pane_block_marked`]), and other bottom-border text goes
//! into the free run of the pane's header rule ([`draw_line`]).

use hexe_core::http::{DeclaredLength, LengthMismatch};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::editor::EditorStatus;
use crate::hit::{EditorSegment, HitMap};
use crate::theme::Theme;

/// Draws `status` in `rect`'s bottom border. `caveat` (the host's own, e.g.
/// a truncated view) replaces the editor's caveat: there is one slot. A
/// caveat starting with `! ` is a warning and drawn bold. Lens shell: see
/// [`editor_status_fit`].
pub fn editor_status(
    status: &EditorStatus,
    caveat: Option<String>,
    focused: bool,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    editor_status_fit(status, caveat.as_slice(), focused, rect, buf, hits, theme);
}

/// Like [`editor_status`] with a caveat that has shorter forms
/// (`caveats`, longest first): the first that fits whole wins, after the
/// status has dropped what it drops before cutting a caveat (CRLF, the
/// long position, charset and kind). Only the last form is ever cut.
///
/// Lens shell (shell.md L9): nothing is drawn in the pane; a `focused`
/// editor's status goes to the status line through `hits`.
pub fn editor_status_fit(
    status: &EditorStatus,
    caveats: &[String],
    focused: bool,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if theme.shell.is_lens() {
        if focused {
            hits.set_editor_status(EditorSegment {
                status: status.clone(),
                caveats: caveats.to_vec(),
                advice: false,
                hold: None,
            });
        }
        return;
    }
    if rect.height < 2 || rect.width < 10 {
        return;
    }
    let line = fit_status(status, caveats, rect.width - 6, theme);
    draw_bottom(&line, rect, buf);
}

/// `status` with the first of `caveats` that fits whole in `width` cells
/// (the last form is cut if none does), a `! ` warning bold: the line the
/// bottom border (classic) and the status line (lens) draw.
pub fn fit_status(
    status: &EditorStatus,
    caveats: &[String],
    width: u16,
    theme: &Theme,
) -> Line<'static> {
    let mut status = status.clone();
    let mut line = status.line(width, theme);
    for (i, c) in caveats.iter().enumerate() {
        status.hint = Some(c.clone());
        line = status.line(width, theme);
        let whole = line.spans.iter().any(|s| s.content == c.as_str());
        if whole || i + 1 == caveats.len() {
            break;
        }
    }
    for span in &mut line.spans {
        if span.content.starts_with("! ") {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
    }
    line
}

/// True if an editor host has a caveat to show: its own (`caveats`) or the
/// editor's (`status.hint`). Under the lens shell an unfocused pane marks
/// it with `!` on its rule ([`crate::tools::pane_block_marked`]).
pub fn has_caveat(status: &EditorStatus, caveats: &[String]) -> bool {
    !caveats.is_empty() || status.hint.is_some()
}

/// The request menu's row for the per-tab fix on cast, as the length caveat
/// names it when the switch has no key (the row's label in Recast's menu).
/// One name in both places (B7 UX review): the cue says `menu: Auto
/// length` and the menu has a row `Auto length` (with `on` or `off`).
/// The longer `Fix Content-Length on cast` did not fit the status line at
/// 120 columns beside the pinned hints (QA-2908), and `Fix length` sat
/// next to the one-off edit `Fix Content-Length` under a near-identical
/// name (QA-2918; that row is now `Fix Content-Length now`).
pub const KEEP_LENGTH_ROW: &str = "Auto length";

/// How many leading forms of [`length_caveats`] (fix on cast) name the
/// switch: the ones the status line keeps before [`length_hold`].
pub const LENGTH_HOLD_LEAD: usize = 2;

/// The short length cues that still name the switch, with the fix on
/// cast, longest first: the forms the lens status line holds before its
/// tool hints give way (QA-2908; [`crate::hit::EditorSegment::hold`]).
/// With a key: `Length 3→17 · M-L keeps it`. Without one the menu's row
/// is named ([`KEEP_LENGTH_ROW`], always by that one name), then without
/// the leading word (the row's name says what the numbers are), so the
/// cue still says where to turn the fix off at 120 columns: `Length 3→17
/// · menu: Auto length`, `3→17 · menu: Auto length`. A pane border never
/// draws them: there the numbers, the selection and the detection come
/// first.
pub fn length_hold(m: &LengthMismatch, key: Option<&str>) -> Vec<String> {
    let forms = length_caveats(m, true, key);
    let Some(tiny) = forms.last() else {
        return Vec::new();
    };
    match key {
        Some(k) => vec![format!("{tiny} · {k} keeps it")],
        None => {
            let numbers = tiny.strip_prefix("Length ").unwrap_or(tiny);
            vec![
                format!("{tiny} · menu: {KEEP_LENGTH_ROW}"),
                format!("{numbers} · menu: {KEEP_LENGTH_ROW}"),
            ]
        }
    }
}

/// The border caveat for a `Content-Length` that does not match the body
/// (C5), longest form first, for [`editor_status_fit`]. With the host's
/// fix on cast (`auto`), what the cast will write and how to keep the
/// length as written (playtest B7: the fix is the default, so a hand-set
/// or repeated length is rewritten unless the tab's switch is turned off):
/// `key` is then the live binding of that switch
/// ([`crate::action::Action::RecastAutoContentLength`]), and when it has
/// none the request menu's row is named. Otherwise a `! ` warning naming
/// the fix key (`key`, when bound), which is the last part to go as the
/// forms narrow (C5 UX review #3).
pub fn length_caveats(m: &LengthMismatch, auto: bool, key: Option<&str>) -> Vec<String> {
    let body = m.body;
    if auto {
        let (long, short, tiny) = match m.declared {
            DeclaredLength::Value(n) => (
                format!("Content-Length {n} → {body} on cast"),
                format!("Length {n} → {body} on cast"),
                format!("Length {n}→{body}"),
            ),
            DeclaredLength::Missing => (
                format!("Content-Length: {body} added on cast"),
                format!("Length {body} added on cast"),
                format!("Length +{body}"),
            ),
            // Repeated: the first is rewritten, the others removed.
            DeclaredLength::Repeated => (
                format!("Content-Length → one, {body} on cast"),
                format!("Length → one, {body} on cast"),
                format!("Length →{body}"),
            ),
            DeclaredLength::Invalid => (
                format!("Content-Length → {body} on cast"),
                format!("Length → {body} on cast"),
                format!("Length →{body}"),
            ),
        };
        // How to keep it, widest first; the bare forms are what is left
        // when the line is short.
        let keep = match key {
            Some(k) => vec![
                format!("{long} · {k} keeps it as written"),
                format!("{short} · {k} keeps it"),
            ],
            None => vec![
                format!("{long} · menu: {KEEP_LENGTH_ROW} keeps it as written"),
                format!("{short} · menu: {KEEP_LENGTH_ROW}"),
            ],
        };
        return keep.into_iter().chain([long, short, tiny]).collect();
    }
    // (long, short, shortest without "fixes")
    let (long, short, tiny) = match m.declared {
        DeclaredLength::Value(n) => (
            format!("Content-Length {n} ≠ body {body}"),
            format!("Length {n} ≠ {body}"),
            format!("Length {n}≠{body}"),
        ),
        DeclaredLength::Missing => (
            format!("No Content-Length · body {body} B"),
            "No length".to_owned(),
            "No length".to_owned(),
        ),
        DeclaredLength::Invalid => (
            format!("Content-Length invalid · body {body} B"),
            "Bad length".to_owned(),
            "Bad length".to_owned(),
        ),
        DeclaredLength::Repeated => (
            format!("Content-Length repeated · body {body} B"),
            "2× length".to_owned(),
            "2× length".to_owned(),
        ),
    };
    match key {
        Some(k) => vec![
            format!("! {long} · {k} fixes"),
            format!("! {short} · {k} fixes"),
            format!("! {tiny} · {k}"),
        ],
        None => vec![
            format!("! {long}"),
            format!("! {short}"),
            format!("! {tiny}"),
        ],
    }
}

/// Draws `line` in `rect`'s bottom border, keeping one border cell after
/// each corner (plus a space): its blank spans let the border show
/// through, and each run of text gets a space on either side.
///
/// Lens shell (U1; no bottom border): the line goes into the longest free
/// run of the pane's header rule, right-aligned, one rule cell kept at each
/// end ([`draw_in_rule`]), so it never covers the title or a rule control
/// drawn before it.
pub fn draw_line(line: &Line, rect: Rect, buf: &mut Buffer, theme: &Theme) {
    if theme.shell.is_lens() {
        draw_in_rule(line, rect, buf);
    } else {
        draw_bottom(line, rect, buf);
    }
}

/// True for a header-rule cell (`─` or the focused `━`).
fn is_rule(buf: &Buffer, x: u16, y: u16) -> bool {
    buf.cell((x, y)).is_some_and(|c| {
        let s = c.symbol();
        s == crate::shell::RULE || s == crate::shell::RULE_FOCUS
    })
}

/// The longest run of rule cells on `rect`'s header row, as `[start, end)`.
fn rule_run(rect: Rect, buf: &Buffer) -> Option<(u16, u16)> {
    let y = rect.y;
    let mut best: Option<(u16, u16)> = None;
    let mut x = rect.x;
    while x < rect.right() {
        if !is_rule(buf, x, y) {
            x += 1;
            continue;
        }
        let start = x;
        while x < rect.right() && is_rule(buf, x, y) {
            x += 1;
        }
        if best.is_none_or(|(s, e)| x - start > e - s) {
            best = Some((start, x));
        }
    }
    best
}

/// Where a `w`-cell rule control (a `new ↓` badge) goes on `rect`'s header
/// rule under the lens shell: right-aligned in the longest free run of rule
/// cells, one rule cell kept after it, so it sits left of controls already
/// drawn at the rule's right end (Logger's `pause  clear`). Draw it after
/// those controls. `None` when the run is too short (title kept, plus one
/// rule cell each side).
pub fn rule_slot(rect: Rect, buf: &Buffer, w: u16) -> Option<Rect> {
    let (start, end) = rule_run(rect, buf)?;
    let x = end.checked_sub(1)?.checked_sub(w)?;
    (w > 0 && x > start).then(|| Rect::new(x, rect.y, w, 1))
}

/// Cells [`draw_in_rule`] can give a line on `rect`'s header rule (lens
/// shell) without cutting it: the longest free rule run minus a rule cell
/// and a space at each end; 0 when there is none.
pub fn rule_room(rect: Rect, buf: &Buffer) -> u16 {
    rule_run(rect, buf).map_or(0, |(start, end)| {
        end.saturating_sub(2)
            .saturating_sub(start.saturating_add(2))
    })
}

/// Draws `line`'s text runs (its blank spans become one rule cell between
/// spaces) right-aligned into the longest rule run of `rect`'s header row,
/// keeping a rule cell and a space at each end of the run; cut at the right
/// with `…` when it does not fit (QA-1529), dropped when fewer than 3 cells
/// are free.
pub fn draw_in_rule(line: &Line, rect: Rect, buf: &mut Buffer) {
    let Some((start, end)) = rule_run(rect, buf) else {
        return;
    };
    // [start + 1, end - 1) keeps a rule cell at each end; the text gets a
    // space on each side inside that.
    let (first, last) = (start.saturating_add(2), end.saturating_sub(2));
    if last <= first || last - first < 3 {
        return;
    }
    let mut runs: Vec<Vec<Span>> = vec![Vec::new()];
    for span in &line.spans {
        if span.content.chars().all(|c| c == ' ') {
            if runs.last().is_some_and(|r| !r.is_empty()) {
                runs.push(Vec::new());
            }
        } else if let Some(run) = runs.last_mut() {
            run.push(span.clone());
        }
    }
    runs.retain(|r| !r.is_empty());
    if runs.is_empty() {
        return;
    }
    let cells = |r: &Vec<Span>| -> u16 {
        r.iter()
            .map(|s| u16::try_from(s.width()).unwrap_or(u16::MAX))
            .fold(0u16, u16::saturating_add)
    };
    // Runs are joined by ` ─ ` (the rule cell is left as it is).
    let gaps = u16::try_from(runs.len().saturating_sub(1)).unwrap_or(u16::MAX);
    let total = runs
        .iter()
        .map(cells)
        .fold(0u16, u16::saturating_add)
        .saturating_add(gaps.saturating_mul(3));
    let room = last - first;
    let mut x = if total <= room { last - total } else { first };
    let y = rect.y;
    pad(buf, x.saturating_sub(1), y, last.saturating_add(1));
    'runs: for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            if x.saturating_add(3) >= last {
                break;
            }
            pad(buf, x, y, last);
            pad(buf, x.saturating_add(2), y, last);
            x = x.saturating_add(3);
        }
        for span in run {
            if x >= last {
                break 'runs;
            }
            let w = u16::try_from(span.width()).unwrap_or(u16::MAX);
            if w > last - x {
                // QA-1529: a cut line ends in `…`, never mid-word silently.
                let cut = crate::ui::ellipsize(&span.content, last - x);
                buf.set_span(x, y, &Span::styled(cut, span.style), last - x);
                x = last;
                break 'runs;
            }
            buf.set_span(x, y, span, last - x);
            x = x.saturating_add(w);
        }
    }
    pad(buf, x.min(last), y, last.saturating_add(1));
}

/// [`draw_line`] for the classic shell's bottom border.
fn draw_bottom(line: &Line, rect: Rect, buf: &mut Buffer) {
    if rect.height < 2 || rect.width < 8 {
        return;
    }
    let y = rect.y + rect.height - 1;
    let start = rect.x + 3;
    let end = rect.x + rect.width - 3;
    let mut x = start;
    let mut in_run = false;
    for span in &line.spans {
        if x >= end {
            break;
        }
        let w = u16::try_from(span.width()).unwrap_or(u16::MAX);
        let blank = span.content.chars().all(|c| c == ' ');
        if blank {
            if in_run {
                pad(buf, x, y, end);
                in_run = false;
            }
        } else {
            if !in_run {
                pad(buf, x.saturating_sub(1), y, end + 1);
                in_run = true;
            }
            let room = end - x;
            buf.set_span(x, y, &Span::styled(span.content.clone(), span.style), room);
        }
        x = x.saturating_add(w);
    }
    if in_run {
        pad(buf, x.min(end), y, end + 1);
    }
}

/// A blank cell at `x` (the space around a run), if inside `limit`.
fn pad(buf: &mut Buffer, x: u16, y: u16, limit: u16) {
    if x < limit {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(" ");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::widgets::{Block, Borders, Widget};

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_owned())
            .collect()
    }

    /// Lens: a badge goes left of a control already at the rule's right end,
    /// one rule cell kept after it; with no room it is not drawn.
    #[test]
    fn rule_slot_sits_left_of_right_end_controls() {
        let theme = Theme::default().with_shell(crate::shell::Shell::Lens);
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Log", false, &theme).render(area, &mut buf);
        assert_eq!(row(&buf, 0), format!("─ Log {}", "─".repeat(24)));
        // A control at the right end, one rule cell after it.
        buf.set_string(22, 0, " pause ", ratatui::style::Style::default());
        let slot = rule_slot(area, &buf, 5);
        assert_eq!(slot, Some(Rect::new(16, 0, 5, 1)));
        if let Some(r) = slot {
            buf.set_string(r.x, r.y, "[new]", ratatui::style::Style::default());
        }
        assert_eq!(row(&buf, 0), "─ Log ──────────[new]─ pause ─");
        assert_eq!(rule_slot(area, &buf, 20), None, "no room: the title stays");
    }

    /// QA-1529: rule text that does not fit ends in `…` (it was cut mid-word
    /// with nothing to say so: `Saved to …/scope.to`).
    #[test]
    fn a_cut_rule_line_ends_in_an_ellipsis() {
        let theme = Theme::default().with_shell(crate::shell::Shell::Lens);
        let area = Rect::new(0, 0, 34, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Scope", true, &theme).render(area, &mut buf);
        let line = Line::from(Span::raw("Saved to /home/user/projects/acme/scope.toml"));
        draw_line(&line, area, &mut buf, &theme);
        let r = row(&buf, 0);
        assert!(r.contains("Saved to /home/user…"), "{r}");
        assert!(r.ends_with("… ━"), "one space and one rule cell kept: {r}");
    }

    fn lens() -> Theme {
        Theme::default().with_shell(crate::shell::Shell::Lens)
    }

    /// QA-1529 / QA-1625: a pane title too long for its rule ends in `…`,
    /// with a space and the closing rule cell kept; the text keeps 6 cells.
    #[test]
    fn a_long_rule_title_ends_in_an_ellipsis() {
        let area = Rect::new(0, 0, 24, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Request · draft (from 1/1) · 275 B", false, &lens())
            .render(area, &mut buf);
        assert_eq!(row(&buf, 0), "─ Request · draft (fr… ─");
        // Focused: the marker is never cut.
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Request · draft (from 1/1) · 275 B", true, &lens())
            .render(area, &mut buf);
        let r = row(&buf, 0);
        assert!(r.starts_with("━ ▸") && r.ends_with("… ━"), "{r}");
        // Narrow: not below 6 cells of text.
        let area = Rect::new(0, 0, 10, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Response body", false, &lens()).render(area, &mut buf);
        assert_eq!(row(&buf, 0), "─ Respo… ─");
        // A title that fits is drawn as before.
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        crate::tools::pane_block("Log", false, &lens()).render(Rect::new(0, 0, 30, 3), &mut buf);
        assert_eq!(row(&buf, 0), format!("─ Log {}", "─".repeat(24)));
    }

    /// Wide characters are measured in cells: the cut never splits one and
    /// the `…` lands inside the rule.
    #[test]
    fn a_wide_char_rule_title_is_cut_by_cells() {
        let title = "界".repeat(20);
        for w in 10..=40u16 {
            let area = Rect::new(0, 0, w, 3);
            let mut buf = Buffer::empty(area);
            crate::tools::pane_block(&title, false, &lens()).render(area, &mut buf);
            let cells: Vec<String> = (0..w).map(|x| buf[(x, 0)].symbol().to_owned()).collect();
            let Some(p) = cells.iter().position(|c| c == "…") else {
                panic!("{w}: no ellipsis: {}", row(&buf, 0));
            };
            assert_eq!(cells.get(p + 1).map(String::as_str), Some(" "), "{w}");
            assert!(cells[p + 2..].iter().all(|c| c == "─"), "{w}: {cells:?}");
            assert!(p + 2 < usize::from(w), "{w}: no closing rule cell");
        }
    }

    /// A right-aligned top title (Recast's response status) is never
    /// covered: the title is cut before it.
    #[test]
    fn a_rule_title_is_cut_before_a_right_aligned_title() {
        let area = Rect::new(0, 0, 20, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("A long title here", false, &lens())
            .title(Line::from("200 OK─").right_aligned())
            .render(area, &mut buf);
        assert_eq!(row(&buf, 0), "─ A long ti… 200 OK─");
    }

    /// Deck rules (several titles in one rule) are cut the same way.
    #[test]
    fn a_deck_rule_is_cut_with_an_ellipsis() {
        let titles = [
            crate::tools::deck::Title {
                pane: 1,
                full: "Request · 69 B".into(),
                short: "Request".into(),
            },
            crate::tools::deck::Title {
                pane: 2,
                full: "Response · 200 · 89 B".into(),
                short: "Response".into(),
            },
        ];
        let area = Rect::new(0, 0, 20, 4);
        let mut buf = Buffer::empty(area);
        let mut hits = HitMap::default();
        crate::tools::deck::block(&titles, 1, false, area, &mut hits, &lens(), |i| {
            crate::action::Action::SelectTab(crate::tools::tab::TabId(i as u32))
        })
        .render(area, &mut buf);
        let r = row(&buf, 0);
        assert!(r.ends_with("… ─"), "{r}");
        assert!(r.starts_with("─ Request"), "{r}");
    }

    /// Classic keeps its border title as it was (no lens cut).
    #[test]
    fn classic_titles_are_not_cut() {
        // ST0.b: classic-only, delete with the classic shell
        let area = Rect::new(0, 0, 12, 3);
        let mut buf = Buffer::empty(area);
        crate::tools::pane_block("Response body", false, &crate::testkit::classic_theme())
            .render(area, &mut buf);
        assert!(!row(&buf, 0).contains('…'), "{}", row(&buf, 0));
    }

    #[test]
    fn runs_sit_between_spaces_and_the_corners_stay() {
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);
        Block::default()
            .borders(Borders::ALL)
            .render(area, &mut buf);
        let line = Line::from(vec![
            Span::raw("1:1 · 0/9 B"),
            Span::raw("   "),
            Span::raw("read-only"),
        ]);
        draw_bottom(&line, area, &mut buf);
        assert_eq!(row(&buf, 2), "└─ 1:1 · 0/9 B ─ read-only ──┘");
        // Too long: clipped, the corner cells stay.
        let long = Line::from("x".repeat(80));
        draw_bottom(&long, area, &mut buf);
        assert_eq!(row(&buf, 2), format!("└─ {} ─┘", "x".repeat(24)));
    }
}
