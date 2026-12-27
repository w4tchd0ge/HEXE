//! The lens shell's Traffic list (U3; `docs/ux/shell.md` L8, brief §5):
//! the Proxy history and Logger tables under `[ui] shell = "lens"`.
//!
//! ```text
//!     # Method Path                                  Status  Size  Type  Took
//!     1 GET    /                                        200   481  html  2 ms
//! ▸  11 POST   /api/v1/cart                             201   193  json  0 ms
//! ```
//!
//! **Columns.** Marker (2: `▸` and the highlight `●` or comment `*`), `#`,
//! Method (6), Path (flexible), Status (3), Size (5), then the optional
//! Type (4), Took (5) and UTC (8, when the request was sent, so a burst
//! reads as one), shed from the right; the size bar (4) comes in
//! front of them when it is switched on ([`LensColumns::bar`]). Path takes
//! every leftover cell and never drops below [`PATH_MIN`] while an optional
//! column remains ([`layout`]; this inverts the classic leftover rule of
//! [`super::columns`]). Host (and, in the Logger, Tool) is a core column
//! too, drawn only while it is not constant. Title, TLS, Tool and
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
//! Everything here is pure: layout and cells are functions of state. The
//! list is drawn from the semantic tree (ST5): [`crate::tools::traffic_view`]
//! builds its `Table` from these columns and the `Table` role draws it.

use std::collections::{BTreeMap, BTreeSet};

use hexe_core::history::{HistoryFacets, HistoryOutcome, HistorySummary, MimeKind, StatusMark};
use hexe_core::net::Scheme;
use ratatui::style::Color;

use super::actions::{HistoryAction, HistoryColumn};
#[cfg(test)]
use super::columns::cells;
use super::columns::{self, clean, fit};
use super::table::HistoryTable;
use crate::action::Action;
use crate::menu::{Entry, Item};
use crate::shell::context_line::Crumb;
use crate::theme::{Depth, Theme};

/// Cells of the row marker (`▸` and the highlight or comment mark).
pub const MARKER: u16 = 2;
/// Path never gets fewer cells while an optional column is drawn.
pub const PATH_MIN: u16 = 32;
/// Beside the Traffic page a list narrower than this has no Host column:
/// the page picks the host and the exchange's line names it, and Type and
/// Took say more about a row.
pub const HOST_FROM: u16 = 80;
/// A list narrower than this has no UTC column: Path needs the cells (at
/// 80 columns it keeps 38 and more).
pub const TIME_FROM: u16 = 90;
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
        Col::Hist(HistoryColumn::Mime),
        Col::Hist(HistoryColumn::Duration),
        Col::Hist(HistoryColumn::Time),
    ],
    extras: &[
        HistoryColumn::Title,
        HistoryColumn::Tls,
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
        Col::Hist(HistoryColumn::Mime),
        Col::Hist(HistoryColumn::Duration),
        Col::Hist(HistoryColumn::Time),
    ],
    extras: &[
        HistoryColumn::Title,
        HistoryColumn::Tls,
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
    /// The size bar beside Size (off by default: with sizes alike it is a
    /// grey wall that repeats the column next to it).
    pub bar: bool,
    /// Widths the user set, by column (kept in `[layout.<tool>] columns`).
    pub widths: BTreeMap<HistoryColumn, u16>,
    /// The widths of the last frame (Path may have taken cells back).
    drawn: BTreeMap<HistoryColumn, u16>,
    /// The widths drawn when a drag began ([`Self::restore`]), for the
    /// one [`Self::resize`] that follows.
    from: Option<BTreeMap<HistoryColumn, u16>>,
}

/// The widest a column can be set to.
pub const WIDTH_MAX: u16 = 200;
/// The narrowest a column can be set to.
pub const WIDTH_MIN: u16 = 3;

/// The columns whose width is the user's to set: all but `#` (as wide as
/// its numbers) and Path (it takes what the others leave).
pub fn sizable(c: HistoryColumn) -> bool {
    !matches!(c, HistoryColumn::Id | HistoryColumn::Url)
}

/// The split boundary that stands for the right edge of column `c`
/// ([`crate::tools::COLUMN_BOUNDARY`]).
pub fn boundary_of(c: HistoryColumn) -> Option<usize> {
    let at = HistoryColumn::ALL.iter().position(|x| *x == c)?;
    sizable(c).then_some(crate::tools::COLUMN_BOUNDARY + at)
}

/// The column whose right edge `boundary` is.
pub fn column_at(boundary: usize) -> Option<HistoryColumn> {
    let at = boundary.checked_sub(crate::tools::COLUMN_BOUNDARY)?;
    HistoryColumn::ALL.get(at).copied().filter(|c| sizable(*c))
}

impl LensColumns {
    /// Makes column `c` `delta` cells wider (narrower below 0).
    pub fn resize(&mut self, c: HistoryColumn, delta: i32) {
        if !sizable(c) {
            return;
        }
        let set = self.width(Col::Hist(c), 0);
        // Narrower starts from what is on screen: a column Path squeezed
        // gives way at the first cell.
        let shown = self.from.take();
        let shown = shown.as_ref().unwrap_or(&self.drawn).get(&c).copied();
        let now = i32::from(match shown {
            Some(w) if delta < 0 => w.min(set),
            _ => set,
        });
        let next = now
            .saturating_add(delta)
            .clamp(i32::from(WIDTH_MIN), i32::from(WIDTH_MAX));
        if let Ok(w) = u16::try_from(next) {
            self.set_width(c, w);
        }
    }

    /// Sets column `c` to `w` cells; its default width is no setting.
    fn set_width(&mut self, c: HistoryColumn, w: u16) {
        if w == width_of(Col::Hist(c), 0) {
            self.widths.remove(&c);
        } else {
            self.widths.insert(c, w.clamp(WIDTH_MIN, WIDTH_MAX));
        }
    }

    /// The width of `c`: the user's, else its default.
    fn width(&self, c: Col, id_w: u16) -> u16 {
        match c {
            Col::Hist(h) => self.widths.get(&h).copied(),
            Col::Bar => None,
        }
        .unwrap_or_else(|| width_of(c, id_w))
    }

    /// Layout feedback: column `c` was drawn `w` cells wide.
    pub fn note_drawn(&mut self, c: HistoryColumn, w: u16) {
        self.drawn.insert(c, w);
    }

    /// Every sized or squeezed column as `(column, cells set, cells drawn)`
    /// numbers after a split snapshot ([`Self::restore`]); 0 cells set is
    /// the default width.
    pub fn snapshot(&self) -> Vec<u16> {
        HistoryColumn::ALL
            .iter()
            .enumerate()
            .filter_map(|(at, c)| {
                let set = self.widths.get(c).copied();
                let drawn = self.drawn.get(c).copied();
                if set.is_none() && drawn.is_none_or(|w| w == width_of(Col::Hist(*c), 0)) {
                    return None;
                }
                let drawn = drawn.or(set)?;
                Some([u16::try_from(at).ok()?, set.unwrap_or(0), drawn])
            })
            .flatten()
            .collect()
    }

    /// Puts back a [`Self::snapshot`].
    pub fn restore(&mut self, numbers: &[u16]) {
        self.widths.clear();
        let mut from = BTreeMap::new();
        for [at, w, drawn] in numbers.as_chunks::<3>().0 {
            let col = HistoryColumn::ALL.get(usize::from(*at)).copied();
            if let Some(c) = col.filter(|c| sizable(*c)) {
                if *w > 0 {
                    self.widths.insert(c, (*w).clamp(WIDTH_MIN, WIDTH_MAX));
                }
                from.insert(c, *drawn);
            }
        }
        self.from = Some(from);
    }

    /// The widths as the config file keeps them (`host 40, title 30`);
    /// `None` while every column has its default width.
    pub fn to_text(&self) -> Option<String> {
        let parts: Vec<String> = self
            .widths
            .iter()
            .map(|(c, w)| format!("{} {w}", crate::tools::traffic_view::col_key(Col::Hist(*c))))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Takes the widths of a [`Self::to_text`]; a part that names no
    /// sizable column or no number is left out.
    pub fn apply_text(&mut self, text: &str) {
        self.widths.clear();
        for part in text.split(',') {
            let mut words = part.split_whitespace();
            let (Some(name), Some(w), None) = (words.next(), words.next(), words.next()) else {
                continue;
            };
            let col = HistoryColumn::ALL.into_iter().find(|c| {
                sizable(*c) && crate::tools::traffic_view::col_key(Col::Hist(*c)) == name
            });
            if let (Some(c), Ok(w)) = (col, w.parse::<u16>()) {
                self.set_width(c, w.clamp(WIDTH_MIN, WIDTH_MAX));
            }
        }
    }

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
        .chain([Item::new(Action::History(HistoryAction::SizeBar))
            .label("Size bar")
            .checked(lc.bar)
            .into()])
        .chain([
            Entry::Separator,
            Item::new(Action::Shell(
                crate::shell::quick_menu::ShellCmd::ResizePanes,
            ))
            .label("Set column widths")
            .into(),
        ])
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
    if lc.bar && !length_hidden {
        v.push(Col::Bar);
    }
    v.extend(set.optional.iter().copied().filter(|c| match c {
        Col::Hist(h) => !hidden.contains(h),
        Col::Bar => false,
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
/// takes the rest. A width the user set (`lc`) gives way to Path only once
/// Path would be under its floor. Returns `(column, width)` in display
/// order.
pub fn layout(
    lc: &LensColumns,
    width: u16,
    id_w: u16,
    core: &[Col],
    optional: &[Col],
) -> Vec<(Col, u16)> {
    let width_of = |c: Col| lc.width(c, id_w);
    let gaps = |n: usize| u16::try_from(n.saturating_sub(1)).unwrap_or(u16::MAX);
    let base = core
        .iter()
        .map(|c| width_of(*c))
        .fold(MARKER, u16::saturating_add)
        .saturating_add(gaps(core.len()));
    // Cells the set widths take that the list does not have.
    let mut short = base.saturating_sub(width);
    let mut path = width.saturating_sub(base);
    let mut kept: Vec<Col> = Vec::new();
    for c in optional {
        let cost = width_of(*c).saturating_add(1);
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
        .map(|c| (*c, width_of(*c)))
        .collect();
    let has_path = core.contains(&Col::Hist(HistoryColumn::Url));
    // Widths set for a wider list give way first, down to the defaults.
    if has_path {
        for (c, w) in out.iter_mut().rev() {
            let need = short.saturating_add(PATH_FLOOR.saturating_sub(path));
            let take = w.saturating_sub(self::width_of(*c, id_w)).min(need);
            *w -= take;
            let owed = take.min(short);
            short -= owed;
            path += take - owed;
        }
    }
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

/// The columns the list would draw, folded ones left out, in display
/// order (core, optional, extras): what its table holds before the width
/// sheds any (ST5: shed columns stay in the tree, hidden).
pub fn unfolded(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
    facets: Option<&HistoryFacets>,
) -> Vec<Col> {
    let folds = folds(set, lc, hidden, facets);
    let folded = |c: &Col| match c {
        Col::Hist(h) => folds.iter().any(|f| f.col == *h),
        Col::Bar => folds.iter().any(|f| f.col == HistoryColumn::Length),
    };
    candidates(set, lc, hidden)
        .into_iter()
        .filter(|c| !folded(c))
        .collect()
}

/// The plan for a list `width` cells wide showing `rows` rows of `t`
/// (`page`: the Traffic page stands on the left bar, see [`HOST_FROM`]).
#[allow(clippy::too_many_arguments)] // one plan, all of it list state
pub fn plan(
    set: &LensSet,
    lc: &LensColumns,
    hidden: &BTreeSet<HistoryColumn>,
    t: &HistoryTable,
    width: u16,
    rows: u16,
    page: bool,
    theme: &Theme,
) -> Plan {
    let folds = folds(set, lc, hidden, t.facets());
    let folded = |c: &Col| match c {
        Col::Hist(h) => folds.iter().any(|f| f.col == *h),
        Col::Bar => folds.iter().any(|f| f.col == HistoryColumn::Length),
    };
    let cand = candidates(set, lc, hidden);
    let no_host = page
        && width < HOST_FROM
        && !lc.unfolded.contains(&HistoryColumn::Host)
        && !lc.widths.contains_key(&HistoryColumn::Host);
    let core: Vec<Col> = cand
        .iter()
        .filter(|c| set.core.contains(c) && !folded(c))
        .filter(|c| !(no_host && **c == Col::Hist(HistoryColumn::Host)))
        .copied()
        .collect();
    let optional: Vec<Col> = cand
        .iter()
        .filter(|c| !set.core.contains(c) && !folded(c))
        .filter(|c| **c != Col::Hist(HistoryColumn::Time) || width >= TIME_FROM)
        .copied()
        .collect();
    let minimap = minimap_allowed(theme) && t.matched().is_some_and(|m| m > u64::from(rows));
    let reserve = TRAILING + if minimap { MINIMAP_COST } else { 0 };
    let id_w = t.last_id().map_or(3, |id| digits(id.0));
    let cols = layout(lc, width.saturating_sub(reserve), id_w, &core, &optional);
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
            HistoryColumn::Duration => "Took",
            other => other.header(),
        },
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
pub(crate) fn status_text(r: &HistorySummary) -> String {
    match (r.status, r.outcome) {
        (Some(s), _) => s.to_string(),
        (None, HistoryOutcome::Failed) => "ERR".into(),
        // CQ-5: on its way, no answer yet (three cells; not a colour).
        (None, HistoryOutcome::Pending) => "···".into(),
        (None, HistoryOutcome::RequestDropped | HistoryOutcome::ResponseDropped) => "DRP".into(),
        (None, _) => "—".into(),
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
#[cfg(test)]
pub fn minimap_row(matched: u64, rows: u16, k: u16) -> u64 {
    let slices = u64::from(rows).saturating_mul(2).max(1);
    let k = u64::from(k);
    let from = (2 * k).saturating_mul(matched) / slices;
    let to = (2 * k + 2).saturating_mul(matched) / slices;
    (from + to.saturating_sub(from) / 2).min(matched.saturating_sub(1))
}

#[cfg(test)]
#[path = "lens_list_tests.rs"]
mod tests;
