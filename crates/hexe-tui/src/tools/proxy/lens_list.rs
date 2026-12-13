//! The lens shell's Traffic list (U3; `docs/ux/shell.md` L8, brief §5):
//! the Proxy history and Logger tables under `[ui] shell = "lens"`.
//!
//! ```text
//!     # Method Path                                  Status  Size      Type  Time
//!     1 GET    /                                        200   481 ▌    html  2 ms
//! ▸  11 POST   /api/v1/cart                             201   193 ▎    json  0 ms
//! ```
//!
//! **Columns.** Marker (2: `▸` and the highlight `●` or comment `*`), `#`,
//! Method (6), Path (flexible), Status (3), Size (5), then the optional
//! size bar (4), Type (4) and Time (5), shed from the right. Path takes
//! every leftover cell and never drops below [`PATH_MIN`] while an optional
//! column remains ([`layout`]; this inverts the classic leftover rule of
//! [`super::columns`]). Host (and, in the Logger, Tool) is a core column
//! too, drawn only while it is not constant. Title, TLS, UTC, Tool and
//! Comment are on the column toggle ([`LensColumns::extras`], off by
//! default).
//!
//! **Folding.** A column with one value across the whole *filtered set* is
//! not drawn; its value is a crumb on the context line ([`folds`],
//! [`crumbs`]). The facts come from the table's cached, off-thread facets
//! ([`super::table::HistoryTable::facets`]), never from the visible rows:
//! the picture is stable while scrolling. Before the first answer nothing
//! folds.
//!
//! **Size bar** ([`bar_steps`]): 32 steps against the largest response of
//! the filtered set (also from the facets). **Minimap** ([`minimap_cells`]):
//! the last cell of a clipped list, `▀` over two slices; the slice classes
//! come from the facets' bounded per-bucket marks.
//!
//! Everything here is pure: layout and cells are functions of state.

use std::collections::BTreeSet;

use hexe_core::history::{HistoryFacets, HistoryOutcome, HistorySummary, MimeKind, StatusMark};
use hexe_core::net::Scheme;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::{HistoryAction, HistoryColumn};
use super::columns::{self, cells, clean, fit, pad};
use super::table::{sort_column, HistoryTable};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::menu::{Entry, Item};
use crate::shell::context_line::Crumb;
use crate::shell::glyphs;
use crate::theme::{Depth, Theme};
use crate::tools::tab::TabId;

/// Cells of the row marker (`▸` and the highlight or comment mark).
pub const MARKER: u16 = 2;
/// Path never gets fewer cells while an optional column is drawn.
pub const PATH_MIN: u16 = 32;
/// Below this Path takes cells back from Host.
const PATH_FLOOR: u16 = 8;
/// Host never shrinks below this.
const HOST_FLOOR: u16 = 6;
/// One free cell at the right edge of the list.
pub const TRAILING: u16 = 1;
/// What the minimap costs: a gap and its cell.
pub const MINIMAP_COST: u16 = 2;
/// Cells of the size bar.
pub const BAR_CELLS: u16 = 4;
/// Steps of the size bar (8 per cell).
pub const BAR_STEPS: u32 = 32;

/// A lens list column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Col {
    /// A history column.
    Hist(HistoryColumn),
    /// The size bar (after Size).
    Bar,
}

/// Which columns a lens list draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LensSet {
    /// Always considered, in display order; [`FOLDABLE`] ones fold.
    pub core: &'static [Col],
    /// Optional, shed from the right (priority = display order).
    pub optional: &'static [Col],
    /// On the column toggle, off by default; drawn after the optional ones.
    pub extras: &'static [HistoryColumn],
}

/// Proxy history (Traffic › proxy).
pub const PROXY_SET: LensSet = LensSet {
    core: &[
        Col::Hist(HistoryColumn::Id),
        Col::Hist(HistoryColumn::Method),
        Col::Hist(HistoryColumn::Host),
        Col::Hist(HistoryColumn::Url),
        Col::Hist(HistoryColumn::Status),
        Col::Hist(HistoryColumn::Length),
    ],
    optional: &[
        Col::Bar,
        Col::Hist(HistoryColumn::Mime),
        Col::Hist(HistoryColumn::Duration),
    ],
    extras: &[
        HistoryColumn::Title,
        HistoryColumn::Tls,
        HistoryColumn::Time,
        HistoryColumn::Tool,
        HistoryColumn::Comment,
    ],
};

/// The Logger (Traffic › all): Tool is a core column (it folds while one
/// tool is filtered).
pub const LOGGER_SET: LensSet = LensSet {
    core: &[
        Col::Hist(HistoryColumn::Id),
        Col::Hist(HistoryColumn::Tool),
        Col::Hist(HistoryColumn::Method),
        Col::Hist(HistoryColumn::Host),
        Col::Hist(HistoryColumn::Url),
        Col::Hist(HistoryColumn::Status),
        Col::Hist(HistoryColumn::Length),
    ],
    optional: &[
        Col::Bar,
        Col::Hist(HistoryColumn::Mime),
        Col::Hist(HistoryColumn::Duration),
    ],
    extras: &[
        HistoryColumn::Title,
        HistoryColumn::Tls,
        HistoryColumn::Time,
        HistoryColumn::Comment,
    ],
};

/// Columns that fold into a crumb when constant.
pub const FOLDABLE: [HistoryColumn; 7] = [
    HistoryColumn::Host,
    HistoryColumn::Method,
    HistoryColumn::Status,
    HistoryColumn::Length,
    HistoryColumn::Mime,
    HistoryColumn::Tls,
    HistoryColumn::Tool,
];

/// A tool's lens list state (session only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LensColumns {
    /// Extra columns the user turned on.
    pub extras: BTreeSet<HistoryColumn>,
    /// Foldable columns the user asked to see even when constant.
    pub unfolded: BTreeSet<HistoryColumn>,
    /// The lens list was drawn in the last frame (layout feedback).
    pub drawn: bool,
}

impl LensColumns {
    /// Applies a column toggle under the lens shell: an extra is turned on
    /// or off; an optional column is hidden or shown in `hidden` (shared
    /// with the classic shell).
    pub fn toggle(
        &mut self,
        set: &LensSet,
        hidden: &mut BTreeSet<HistoryColumn>,
        c: HistoryColumn,
    ) {
        if set.extras.contains(&c) {
            if !self.extras.remove(&c) {
                self.extras.insert(c);
            }
        } else if !hidden.remove(&c) {
            hidden.insert(c);
        }
    }

    /// Whether the toggle of `c` reads as on.
    pub fn is_on(&self, set: &LensSet, hidden: &BTreeSet<HistoryColumn>, c: HistoryColumn) -> bool {
        if set.extras.contains(&c) {
            self.extras.contains(&c)
        } else {
            !hidden.contains(&c)
        }
    }

    /// Folds `c` again, or keeps it drawn while constant.
    pub fn toggle_fold(&mut self, c: HistoryColumn) {
        if !self.unfolded.remove(&c) {
            self.unfolded.insert(c);
        }
    }
}

/// The column toggles of a lens list's header menu.
pub fn toggle_entries(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
) -> Vec<Entry> {
    let optional = set.optional.iter().filter_map(|c| match c {
        Col::Hist(h) => Some(*h),
        Col::Bar => None,
    });
    optional
        .chain(set.extras.iter().copied())
        .map(|col| {
            let action = Action::History(HistoryAction::ToggleColumn(col));
            Item::new(action)
                .label(header(Col::Hist(col)))
                .checked(lc.is_on(set, hidden, col))
                .into()
        })
        .collect()
}

/// A folded column and its crumb text (`None`: nothing to say, e.g. every
/// row is without a response).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// The column.
    pub col: HistoryColumn,
    /// The crumb, if any.
    pub crumb: Option<String>,
}

/// The columns a lens list would draw before folding and shedding.
fn candidates(set: &LensSet, lc: &LensColumns, hidden: &BTreeSet<HistoryColumn>) -> Vec<Col> {
    let mut v: Vec<Col> = set.core.to_vec();
    let length_hidden = hidden.contains(&HistoryColumn::Length);
    v.extend(set.optional.iter().copied().filter(|c| match c {
        Col::Hist(h) => !hidden.contains(h),
        Col::Bar => !length_hidden,
    }));
    v.extend(
        set.extras
            .iter()
            .filter(|c| lc.extras.contains(c))
            .map(|c| Col::Hist(*c)),
    );
    v
}

/// The folded columns, in display order: the [`FOLDABLE`] columns the
/// list would draw whose value is the same across the whole filtered set
/// (from `facets`; none before the first answer), minus the ones the user
/// unfolded and the extras the user turned on (a column just asked for on
/// the toggle is drawn, never folded away out of sight; QA-1661).
pub fn folds(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
    facets: Option<&HistoryFacets>,
) -> Vec<Fold> {
    let Some(f) = facets else {
        return Vec::new();
    };
    candidates(set, lc, hidden)
        .into_iter()
        .filter_map(|c| match c {
            Col::Hist(h)
                if FOLDABLE.contains(&h)
                    && !lc.unfolded.contains(&h)
                    && !lc.extras.contains(&h) =>
            {
                fold_of(h, f).map(|crumb| Fold { col: h, crumb })
            }
            _ => None,
        })
        .collect()
}

/// `Some(crumb)` when column `c` is constant in `f`.
fn fold_of(c: HistoryColumn, f: &HistoryFacets) -> Option<Option<String>> {
    Some(match c {
        HistoryColumn::Host => {
            let (scheme, host, port) = f.origin.one()?;
            Some(origin_text(*scheme, host, *port))
        }
        HistoryColumn::Method => Some(clean(f.method.one()?)),
        HistoryColumn::Status => Some(f.status.one()?.to_string()),
        HistoryColumn::Length => f.response_len.one()?.map(columns::size),
        HistoryColumn::Mime => f.mime.one()?.map(|m| type_label(m).to_owned()),
        HistoryColumn::Tls => f.tls.one()?.then(|| "TLS".to_owned()),
        HistoryColumn::Tool => Some(clean(&f.source.one()?.to_string())),
        _ => return None,
    })
}

/// `host:port` as the Host column writes it (default port omitted, IPv6
/// bracketed, hidden characters drawn as `·`).
pub fn origin_text(scheme: Scheme, host: &str, port: u16) -> String {
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if port == scheme.default_port() {
        clean(&host)
    } else {
        clean(&format!("{host}:{port}"))
    }
}

/// The context line's crumbs for `folds`; a click opens the crumb menu.
pub fn crumbs(folds: &[Fold]) -> Vec<Crumb> {
    folds
        .iter()
        .filter_map(|f| {
            f.crumb.as_ref().map(|text| Crumb {
                text: text.clone(),
                action: Some(Action::History(HistoryAction::CrumbMenu)),
            })
        })
        .collect()
}

/// The crumb menu (shell.md L7: `Show column <name>`, `Copy value`): for
/// every folded column, a row that draws it again and, with a value, one
/// that copies it.
pub fn crumb_menu(folds: &[Fold]) -> Vec<Entry> {
    let mut v: Vec<Entry> = Vec::new();
    for f in folds {
        if !v.is_empty() {
            v.push(Entry::Separator);
        }
        v.push(
            Item::new(Action::History(HistoryAction::Unfold(f.col)))
                .label(format!("Show column {}", header(Col::Hist(f.col))))
                .into(),
        );
        if let Some(text) = &f.crumb {
            v.push(
                Item::new(Action::History(HistoryAction::CopyFolded(f.col)))
                    .label(format!("Copy {}", fit(text, 40)))
                    .into(),
            );
        }
    }
    v
}

/// The width of column `c` (Path: its base before the leftover).
fn width_of(c: Col, id_w: u16) -> u16 {
    match c {
        Col::Bar => BAR_CELLS,
        Col::Hist(h) => match h {
            HistoryColumn::Id => id_w.max(3),
            HistoryColumn::Method => 6,
            HistoryColumn::Host => 16,
            HistoryColumn::Url => 0,
            HistoryColumn::Status => 3,
            HistoryColumn::Length => 5,
            HistoryColumn::Mime => 4,
            HistoryColumn::Duration => 5,
            HistoryColumn::Tool => 7,
            HistoryColumn::Title => 16,
            HistoryColumn::Tls => 3,
            HistoryColumn::Time => 8,
            HistoryColumn::Comment => 14,
        },
    }
}

/// Column widths for `width` cells (the list's own width, the trailing
/// cell and any minimap already taken off): `core` always, then each
/// `optional` column in order while Path keeps [`PATH_MIN`] cells. Path
/// takes the rest. Returns `(column, width)` in display order.
pub fn layout(width: u16, id_w: u16, core: &[Col], optional: &[Col]) -> Vec<(Col, u16)> {
    let gaps = |n: usize| u16::try_from(n.saturating_sub(1)).unwrap_or(u16::MAX);
    let base = core
        .iter()
        .map(|c| width_of(*c, id_w))
        .fold(MARKER, u16::saturating_add)
        .saturating_add(gaps(core.len()));
    let mut path = width.saturating_sub(base);
    let mut kept: Vec<Col> = Vec::new();
    for c in optional {
        let cost = width_of(*c, id_w).saturating_add(1);
        if path >= cost.saturating_add(PATH_MIN) {
            path -= cost;
            kept.push(*c);
        } else {
            break;
        }
    }
    let mut out: Vec<(Col, u16)> = core
        .iter()
        .chain(kept.iter())
        .map(|c| (*c, width_of(*c, id_w)))
        .collect();
    let has_path = core.contains(&Col::Hist(HistoryColumn::Url));
    // Narrow: Host gives cells to Path down to its floor.
    if has_path && path < PATH_FLOOR {
        if let Some((_, w)) = out
            .iter_mut()
            .find(|(c, _)| *c == Col::Hist(HistoryColumn::Host))
        {
            let take = w.saturating_sub(HOST_FLOOR).min(PATH_FLOOR - path);
            *w -= take;
            path += take;
        }
    }
    if let Some((_, w)) = out
        .iter_mut()
        .find(|(c, _)| *c == Col::Hist(HistoryColumn::Url))
    {
        *w = path;
    }
    out
}

/// Everything the list draws, derived from state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The drawn columns and widths.
    pub cols: Vec<(Col, u16)>,
    /// The folded columns (crumbs).
    pub folds: Vec<Fold>,
    /// The minimap is drawn (the list is clipped, colour and glyphs allow).
    pub minimap: bool,
}

/// The plan for a list `width` cells wide showing `rows` rows of `t`.
pub fn plan(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
    t: &HistoryTable,
    width: u16,
    rows: u16,
    theme: &Theme,
) -> Plan {
    let folds = folds(set, lc, hidden, t.facets());
    let folded = |c: &Col| match c {
        Col::Hist(h) => folds.iter().any(|f| f.col == *h),
        Col::Bar => folds.iter().any(|f| f.col == HistoryColumn::Length),
    };
    let cand = candidates(set, lc, hidden);
    let core: Vec<Col> = cand
        .iter()
        .filter(|c| set.core.contains(c) && !folded(c))
        .copied()
        .collect();
    let optional: Vec<Col> = cand
        .iter()
        .filter(|c| !set.core.contains(c) && !folded(c))
        .copied()
        .collect();
    let minimap = minimap_allowed(theme) && t.matched().is_some_and(|m| m > u64::from(rows));
    let reserve = TRAILING + if minimap { MINIMAP_COST } else { 0 };
    let id_w = t.last_id().map_or(3, |id| digits(id.0));
    let cols = layout(width.saturating_sub(reserve), id_w, &core, &optional);
    Plan {
        cols,
        folds,
        minimap,
    }
}

/// Decimal digits of `n` (at least 1).
fn digits(n: i64) -> u16 {
    u16::try_from(n.max(1).to_string().len()).unwrap_or(3)
}

/// The minimap has no plain-glyph form and colour is its only encoding.
fn minimap_allowed(theme: &Theme) -> bool {
    theme.glyphs.minimap() && theme.depth() != Depth::None
}

/// The header text of a lens column.
pub fn header(c: Col) -> &'static str {
    match c {
        Col::Bar => "",
        Col::Hist(h) => match h {
            HistoryColumn::Url => "Path",
            HistoryColumn::Length => "Size",
            HistoryColumn::Mime => "Type",
            HistoryColumn::Duration => "Time",
            other => other.header(),
        },
    }
}

/// Right-aligned columns (numbers).
fn right(c: Col) -> bool {
    matches!(
        c,
        Col::Hist(
            HistoryColumn::Id
                | HistoryColumn::Status
                | HistoryColumn::Length
                | HistoryColumn::Duration
        )
    )
}

/// Draws the header row and records a sort target per sortable column. A
/// right-aligned label longer than its column reaches left into free cells
/// (`Status` over a 3-cell column, as in the mocks) The sorted column's
/// label is `text` with `▲`/`▼`, except in an ascending default order
/// (`default`: `#` ascending, the mocks). A newest-first table's default,
/// `#` descending, shows its `▼` (playtest B3 review: the order a list
/// opens in must be visible when it is not the usual one).
pub fn render_header(
    cols: &[(Col, u16)],
    sort: (HistoryColumn, hexe_core::history::SortDir),
    default: (HistoryColumn, hexe_core::history::SortDir),
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let width = usize::from(rect.width);
    let mut cell: Vec<char> = vec![' '; width];
    let mut sorted_cells: Vec<bool> = vec![false; width];
    let mut x = usize::from(MARKER);
    let mut targets: Vec<(usize, usize, HistoryColumn)> = Vec::new();
    for (i, (c, w)) in cols.iter().enumerate() {
        if i > 0 {
            x += 1;
        }
        let w = usize::from(*w);
        let is_sorted = matches!(c, Col::Hist(h) if *h == sort.0);
        // An ascending default order carries no arrow (the mocks); a
        // descending one (newest first) says so.
        let default = sort == default && sort.1 == hexe_core::history::SortDir::Asc;
        let arrow = match (is_sorted && !default, sort.1) {
            (false, _) => "",
            (true, hexe_core::history::SortDir::Asc) => "▲",
            (true, hexe_core::history::SortDir::Desc) => "▼",
        };
        let label: Vec<char> = format!("{}{arrow}", header(*c)).chars().collect();
        let n = label.len();
        let start = if right(*c) {
            // Reach left over free cells only.
            let mut s = (x + w).saturating_sub(n);
            while s < x && cell.get(s).is_some_and(|ch| *ch != ' ') {
                s += 1;
            }
            s
        } else {
            x
        };
        let room = if right(*c) { x + w - start } else { w };
        for (k, ch) in label.iter().take(room.min(n)).enumerate() {
            if let Some(slot) = cell.get_mut(start + k) {
                *slot = *ch;
                if let Some(s) = sorted_cells.get_mut(start + k) {
                    *s = is_sorted && !default;
                }
            }
        }
        // UX-03-04: the click target is the drawn label plus one cell of
        // padding each side, never the column's free cells (a click left
        // of `Status` sorted by URL).
        if let Col::Hist(h) = c {
            if sort_column(*h).is_some() {
                let drawn = room.min(n);
                let prev = targets.last().map_or(0, |t| t.1);
                let from = start.saturating_sub(1).max(prev);
                let to = (start + drawn + 1).min(x + w + 1);
                if drawn > 0 && to > from {
                    targets.push((from, to, *h));
                }
            }
        }
        x += w;
    }
    let muted = Style::default()
        .fg(theme.text_muted)
        .add_modifier(Modifier::BOLD);
    let sorted = muted.fg(theme.text);
    let mut spans: Vec<Span> = Vec::new();
    let mut run = String::new();
    let mut run_sorted = false;
    for (ch, s) in cell.iter().zip(sorted_cells.iter()) {
        if *s != run_sorted && !run.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut run),
                if run_sorted { sorted } else { muted },
            ));
        }
        run_sorted = *s;
        run.push(*ch);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, if run_sorted { sorted } else { muted }));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    for (from, to, h) in targets {
        let (Ok(from), Ok(to)) = (u16::try_from(from), u16::try_from(to)) else {
            continue;
        };
        let to = to.min(rect.width);
        if to <= from {
            continue;
        }
        hits.push(
            Rect::new(rect.x + from, rect.y, to - from, 1),
            HitTarget::Button(Box::new(Action::History(HistoryAction::SortBy(h)))),
        );
    }
}

/// Bar steps for a response of `len` bytes against the largest, `max`:
/// linear, rounded, at least one step; no bar without a response.
/// A row bigger than `max` (recorded since the facets were read) is a
/// full bar.
pub fn bar_steps(len: Option<u64>, max: u64) -> u32 {
    let Some(len) = len else { return 0 };
    if max == 0 {
        return 1;
    }
    let len = u128::from(len.min(max));
    let max = u128::from(max);
    let steps = (len * u128::from(BAR_STEPS) * 2 + max) / (max * 2);
    u32::try_from(steps)
        .unwrap_or(BAR_STEPS)
        .clamp(1, BAR_STEPS)
}

/// The Type column's label (4 cells; `-` for an empty body).
pub fn type_label(m: MimeKind) -> &'static str {
    match m {
        MimeKind::Empty => "-",
        MimeKind::Html => "html",
        MimeKind::Json => "json",
        MimeKind::Xml => "xml",
        MimeKind::Script => "js",
        MimeKind::Css => "css",
        MimeKind::Form => "form",
        MimeKind::Multipart => "part",
        MimeKind::Text => "text",
        MimeKind::Image => "img",
        MimeKind::Font => "font",
        MimeKind::Media => "av",
        MimeKind::Binary => "bin",
    }
}

/// The Time column (5 cells): `2 ms`, `120ms`, `1.2 s`, `75 s`.
pub fn time_text(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms < 100 {
        format!("{ms} ms")
    } else if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 10_000 {
        format!("{:.1} s", d.as_secs_f64())
    } else if d.as_secs() < 1000 {
        format!("{} s", d.as_secs())
    } else {
        format!("{}s", d.as_secs())
    }
}

/// The Size column (5 cells): [`columns::bytes`] up to 100 MiB, then whole
/// or one-decimal `M`/`G`/`T`/`P`/`E` (QA-1663: `bytes` gives `1144.4M` for
/// a 1.2 GB body, which 5 cells cut to `1144…`).
pub fn size_text(n: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if n < 100 * MIB {
        return columns::bytes(n);
    }
    let mut v = n as f64 / MIB as f64;
    let mut units = ["M", "G", "T", "P", "E"].into_iter().peekable();
    while let Some(u) = units.next() {
        if v < 9.95 {
            return format!("{v:.1}{u}");
        }
        if v < 999.5 || units.peek().is_none() {
            return format!("{v:.0}{u}");
        }
        v /= 1024.0;
    }
    columns::bytes(n)
}

/// The Status column (3 cells).
pub(super) fn status_text(r: &HistorySummary) -> String {
    match (r.status, r.outcome) {
        (Some(s), _) => s.to_string(),
        (None, HistoryOutcome::Failed) => "ERR".into(),
        // CQ-5: on its way, no answer yet (three cells; not a colour).
        (None, HistoryOutcome::Pending) => "···".into(),
        (None, HistoryOutcome::RequestDropped | HistoryOutcome::ResponseDropped) => "DRP".into(),
        (None, _) => "—".into(),
    }
}

/// One row: the L6 focus cue (see [`super::render::row_line_cue`]) over
/// the lens cells. `max_len` (the filtered set's largest response, from
/// the facets) scales the bar; without it the bar is blank.
pub fn row_line<'a>(
    r: &HistorySummary,
    selected: bool,
    focused: bool,
    cols: &[(Col, u16)],
    max_len: Option<u64>,
    theme: &Theme,
) -> Line<'a> {
    let marked = selected;
    let selected = selected && (focused || !theme.reverse_states());
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c: Color| theme.tint(base, c, selected);
    let muted = tint(if selected {
        theme.selection_fg
    } else {
        theme.text_muted
    });
    let mut spans: Vec<Span> = Vec::with_capacity(cols.len() * 2 + 3);
    let marker = if focused {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    spans.push(Span::styled(if marked { "▸" } else { " " }, marker));
    match (r.highlight, r.comment.is_some()) {
        (Some(h), _) => spans.push(Span::styled("●", tint(theme.highlight(h)))),
        (None, true) => spans.push(Span::styled("*", tint(theme.text_muted))),
        (None, false) => spans.push(Span::styled(" ", base)),
    }
    for (i, (c, w)) in cols.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" ", base));
        }
        match c {
            Col::Bar => {
                let steps = max_len.map_or(0, |max| bar_steps(r.response_len, max));
                let st = tint(if selected {
                    theme.text_muted
                } else {
                    theme.text_disabled
                });
                spans.push(Span::styled(theme.glyphs.bar(steps, *w), st));
            }
            Col::Hist(HistoryColumn::Url) => {
                path_spans(&r.url, *w, base, tint(theme.text_muted), &mut spans)
            }
            Col::Hist(h) => {
                let text = match h {
                    HistoryColumn::Host => columns::host_fitted(r, *w),
                    HistoryColumn::Status => status_text(r),
                    HistoryColumn::Length => r.response_len.map(size_text).unwrap_or_default(),
                    HistoryColumn::Mime => r.mime.map(type_label).unwrap_or_default().to_owned(),
                    HistoryColumn::Duration => r.timings.total.map(time_text).unwrap_or_default(),
                    other => columns::cell(*other, r),
                };
                let style = match h {
                    HistoryColumn::Status => {
                        match super::render::status_style(r.status, theme).fg {
                            Some(fg) => tint(fg).add_modifier(Modifier::BOLD),
                            None => base.add_modifier(Modifier::BOLD),
                        }
                    }
                    HistoryColumn::Method => base.add_modifier(Modifier::BOLD),
                    HistoryColumn::Id => tint(if selected {
                        theme.selection_fg
                    } else {
                        theme.text_muted
                    }),
                    HistoryColumn::Mime | HistoryColumn::Duration | HistoryColumn::Time => muted,
                    _ => base,
                };
                spans.push(Span::styled(pad(&text, *w, right(*c)), style));
            }
        }
    }
    Line::from(spans)
}

/// The Path cell: the path in `path`, the query (from the first `?`) in
/// `query`, cut with `…` to `w` cells and padded.
fn path_spans<'a>(url: &str, w: u16, path: Style, query: Style, out: &mut Vec<Span<'a>>) {
    let shown = fit(&clean(url), w);
    let gap = usize::from(w).saturating_sub(cells(&shown));
    match shown.find('?') {
        Some(q) => {
            let (p, rest) = shown.split_at(q);
            out.push(Span::styled(p.to_owned(), path));
            out.push(Span::styled(rest.to_owned(), query));
        }
        None => out.push(Span::styled(shown, path)),
    }
    if gap > 0 {
        out.push(Span::styled(" ".repeat(gap), path));
    }
}

/// The minimap's colour for one slice.
fn slice_colour(mark: StatusMark, in_view: bool, theme: &Theme) -> Color {
    match mark {
        StatusMark::ServerError => theme.danger,
        StatusMark::ClientError => theme.warn,
        // shell.md L8 low-colour rule: in 16 colours the muted tokens are
        // all bright black, so the viewport uses the default text colour.
        StatusMark::Fine if in_view && theme.depth() == Depth::C16 => theme.text,
        StatusMark::Fine if in_view => theme.text_muted,
        StatusMark::Fine => theme.border,
    }
}

/// The minimap's cells for a list of `matched` rows showing `offset..
/// offset+rows` in `rows` cells: `(fg, bg)` per cell, the upper and lower
/// slice. Bounded: `2 * rows` slices, each a lookup in the facets' marks.
pub fn minimap_cells(
    matched: u64,
    offset: u64,
    rows: u16,
    facets: Option<&HistoryFacets>,
    theme: &Theme,
) -> Vec<(Color, Color)> {
    let slices = u64::from(rows) * 2;
    if slices == 0 || matched == 0 {
        return Vec::new();
    }
    let view = offset..offset.saturating_add(u64::from(rows));
    let slice = |j: u64| -> Color {
        let from = j.saturating_mul(matched) / slices;
        let to = ((j + 1).saturating_mul(matched) / slices).max(from + 1);
        let mark = facets.map_or(StatusMark::Fine, |f| f.worst_in(from, to));
        let in_view = from < view.end && to > view.start;
        slice_colour(mark, in_view, theme)
    };
    (0..u64::from(rows))
        .map(|k| (slice(2 * k), slice(2 * k + 1)))
        .collect()
}

/// The row a click on minimap cell `k` (of `rows` cells over `matched`
/// rows) scrolls to: the middle of the cell's two slices.
pub fn minimap_row(matched: u64, rows: u16, k: u16) -> u64 {
    let slices = u64::from(rows).saturating_mul(2).max(1);
    let k = u64::from(k);
    let from = (2 * k).saturating_mul(matched) / slices;
    let to = (2 * k + 2).saturating_mul(matched) / slices;
    (from + to.saturating_sub(from) / 2).min(matched.saturating_sub(1))
}

/// Draws the minimap in the last column of `body`. Each cell is a control
/// (QA-1667): a click scrolls the slice it shows into view and leaves the
/// selection alone, rather than selecting the row beside it.
pub fn render_minimap(
    t: &HistoryTable,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some(m) = t.matched() else { return };
    if body.width == 0 {
        return;
    }
    let x = body.x + body.width - 1;
    let buf = frame.buffer_mut();
    for (k, (fg, bg)) in minimap_cells(m, t.offset(), body.height, t.facets(), theme)
        .into_iter()
        .enumerate()
    {
        let Ok(k) = u16::try_from(k) else { break };
        if let Some(cell) = buf.cell_mut((x, body.y + k)) {
            cell.set_symbol(glyphs::MINIMAP);
            cell.set_style(Style::default().fg(fg).bg(bg));
        }
        let row = minimap_row(m, body.height, k);
        hits.push(
            Rect::new(x, body.y + k, 1, 1),
            HitTarget::Button(Box::new(Action::History(HistoryAction::ScrollTo(row)))),
        );
    }
}

/// Draws a lens list in `rect` (no rule): header, rows (or `empty` lines
/// in the body), the minimap. Records the row targets and returns the
/// body area (for the caller's layout notes).
#[allow(clippy::too_many_arguments)] // one draw call per list, all inputs
pub fn render(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
    t: &HistoryTable,
    (tool, pane): (TabId, usize),
    focused: bool,
    empty: Option<Vec<String>>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<Rect> {
    if rect.height < 2 || rect.width < 10 {
        return None;
    }
    let header_rect = Rect { height: 1, ..rect };
    let body = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    let p = plan(set, lc, hidden, t, rect.width, body.height, theme);
    render_header(
        &p.cols,
        t.sort(),
        t.default_sort(),
        header_rect,
        frame,
        hits,
        theme,
    );
    // Q6: the tutorial's `region:list` anchor (an empty list too).
    hits.name(body, crate::tutorial::anchor::Region::List);
    if let Some(lines) = empty {
        super::render::empty_state(&lines, body, frame, theme);
        return Some(body);
    }
    let max_len = t.facets().map(|f| f.max_response_len);
    for k in 0..body.height {
        let i = t.offset() + u64::from(k);
        if t.matched().is_some_and(|m| i >= m) {
            break;
        }
        let row_rect = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(row_rect, HitTarget::Row { tool, pane, row: i });
        // Q6: the tutorial's `row:<path>` and `row:selected` anchors. By
        // id, never the URL (QA-1861: a clone per row per frame, tutorial
        // or not); the tutorial looks the path up while it needs it.
        if let Some(r) = t.row(i) {
            if let Ok(id) = u64::try_from(r.id.0) {
                hits.name(row_rect, crate::tutorial::anchor::Region::Row(id));
            }
            if t.selected() == Some(i) {
                hits.name(row_rect, crate::tutorial::anchor::Region::SelectedRow);
            }
        }
        let line = match t.row(i) {
            Some(r) => row_line(r, t.selected() == Some(i), focused, &p.cols, max_len, theme),
            None => Line::styled("  …", theme.muted()),
        };
        frame.render_widget(Paragraph::new(line), row_rect);
    }
    if p.minimap {
        render_minimap(t, body, frame, hits, theme);
    }
    Some(body)
}

#[cfg(test)]
#[path = "lens_list_tests.rs"]
mod tests;
