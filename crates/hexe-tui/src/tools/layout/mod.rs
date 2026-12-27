//! The shared layout tree (PL1, `docs/ux/panels.md` sections 2, 3 and 18).
//!
//! A view's panes are arranged by a small tree: a [`SplitNode`] has an axis,
//! two or more children and a share per child (or a content-fit default
//! until the user resizes it); a [`Slot`] is a leaf holding one pane, or
//! several (a deck: one shown, the others named in its rule). Everything a
//! resize needs is derived from the tree — pane rectangles, the gutters a
//! drag grabs, the lens `│` separators, the boundaries Resize panes cycles,
//! the persisted form — so a view that uses it resizes and turns with no
//! per-tool hook code. Pure: no I/O, no allocation beyond the visible tree.
//!
//! Boundaries are numbered in pre-order: a split's own boundaries first
//! (`base .. base + children - 1`), then each child's subtree. Every split
//! takes its numbers whether or not it records a gutter, so a boundary keeps
//! its number when a later item opens a fixed split up.
//!
//! [`PaneSet`](super::PaneSet) is the thin adapter tools hold: it owns the
//! tree beside focus and scroll, and the flat [`super::Split`] constructor
//! builds a one-level tree, so every flat tool is tree-backed unchanged.
//! The move half (swap, re-dock, user decks) edits the same tree (PL3).

pub mod grammar;

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};

use super::{Orientation, MIN_PANE_COLS, MIN_PANE_ROWS, STACK_BELOW};
use crate::theme::Theme;

/// The id of a tool's only (or default) view in `[layout.<tool>.<view>]`.
pub const MAIN_VIEW: &str = "main";

/// Index of a pane in its [`super::PaneSet`]'s specs.
pub type PaneIx = usize;

/// A content-fit default: the constraints for a split's children given the
/// split's area and its effective axis (the Canary token list's 30 columns,
/// the Scanner tasks share that follows the width). Used until the user
/// resizes the split; the resize starts from the sizes on screen.
pub type FitFn = fn(Rect, Orientation) -> Vec<Constraint>;

/// How a split sizes its children until the user resizes it.
#[derive(Debug, Clone, Copy)]
pub enum Sizing {
    /// Percentage shares, one per child (normalised to 100 when used).
    Pct(&'static [u16]),
    /// A content-fit default ([`FitFn`]).
    Fit(FitFn),
}

impl PartialEq for Sizing {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Sizing::Pct(a), Sizing::Pct(b)) => a == b,
            (Sizing::Fit(a), Sizing::Fit(b)) => std::ptr::fn_addr_eq(*a, *b),
            _ => false,
        }
    }
}

impl Eq for Sizing {}

/// A split: children side by side (`Cols`) or stacked (`Rows`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitNode {
    /// The default axis.
    axis: Orientation,
    /// The user's turn ([`LayoutTree::turn`]); `None` keeps `axis`.
    turned: Option<Orientation>,
    /// The default sizing.
    sizing: Sizing,
    /// The user's shares (one per child, summing to 100); `None` uses
    /// `sizing`.
    shares: Option<Vec<u16>>,
    /// Smallest a child may be made along the axis by a resize; `None` is
    /// [`MIN_PANE_COLS`] / [`MIN_PANE_ROWS`] by the effective axis.
    min_cells: Option<u16>,
    /// A child and the columns it keeps side by side ([`Self::keep_cols`]).
    keep_cols: Option<(usize, u16)>,
    /// Records gutters and takes resizes.
    resizable: bool,
    /// Takes a turn.
    turnable: bool,
    /// A `Cols` axis stacks below [`STACK_BELOW`] columns (the default);
    /// `false` keeps it side by side at every width (playtest E3, Recast's
    /// `side` layout).
    narrow_stack: bool,
    /// The children, in reading order.
    children: Vec<Node>,
}

impl SplitNode {
    /// Side-by-side children (stacked below [`STACK_BELOW`] columns),
    /// evenly shared until [`Self::pct`] or [`Self::fit`] says otherwise.
    pub fn cols(children: Vec<Node>) -> Self {
        Self::new(Orientation::Cols, children)
    }

    /// Stacked children.
    pub fn rows(children: Vec<Node>) -> Self {
        Self::new(Orientation::Rows, children)
    }

    fn new(axis: Orientation, children: Vec<Node>) -> Self {
        Self {
            axis,
            turned: None,
            sizing: Sizing::Pct(&[]),
            shares: None,
            min_cells: None,
            keep_cols: None,
            resizable: true,
            turnable: true,
            narrow_stack: true,
            children,
        }
    }

    /// Default percentage shares.
    pub fn pct(mut self, pcts: &'static [u16]) -> Self {
        self.sizing = Sizing::Pct(pcts);
        self
    }

    /// A content-fit default ([`FitFn`]).
    pub fn fit(mut self, f: FitFn) -> Self {
        self.sizing = Sizing::Fit(f);
        self
    }

    /// Neither resized nor turned: no gutter is recorded (a fixed strip).
    #[allow(dead_code)] // no view has one since Canary's strip went; tested
    pub fn fixed(mut self) -> Self {
        self.resizable = false;
        self.turnable = false;
        self
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// Resized but never turned.
    pub fn no_turn(mut self) -> Self {
        self.turnable = false;
        self
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// A larger minimum along the axis than the hard floor.
    pub fn min(mut self, cells: u16) -> Self {
        self.min_cells = Some(cells);
        self
    }

    /// Side by side, `child` is at least `cells` columns wide, the separator
    /// before it included (`panels.md`, "Minimum sizes"): a form shows its
    /// longest control whole. A smaller share stays stored and counts again
    /// where it is enough. In an area narrower than twice that, or stacked,
    /// the shares alone count.
    pub fn keep_cols(mut self, child: usize, cells: u16) -> Self {
        self.keep_cols = Some((child, cells));
        self
    }

    /// The axis in effect before the width is considered: the turn, else
    /// the default.
    pub fn configured_axis(&self) -> Orientation {
        self.turned.unwrap_or(self.axis)
    }

    /// The axis drawn at `area`: a `Cols` split narrower than
    /// [`STACK_BELOW`] stacks (`panels.md` section 2, rule 1).
    pub fn axis_at(&self, area: Rect) -> Orientation {
        match self.configured_axis() {
            Orientation::Cols if self.narrow_stack && area.width < STACK_BELOW => Orientation::Rows,
            a => a,
        }
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// The children.
    pub fn children(&self) -> &[Node] {
        &self.children
    }

    /// The user's turn, if any.
    pub fn turned(&self) -> Option<Orientation> {
        self.turned
    }

    /// The user's shares, if any.
    pub fn shares(&self) -> Option<&[u16]> {
        self.shares.as_deref()
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// Whether the split records gutters and takes resizes.
    pub fn resizable(&self) -> bool {
        self.resizable
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// Whether the split takes a turn.
    pub fn turnable(&self) -> bool {
        self.turnable
    }

    /// The default shares when they are percentages of the right arity.
    fn default_pcts(&self) -> Option<Vec<u16>> {
        match self.sizing {
            Sizing::Pct(p) if p.len() == self.children.len() && !p.is_empty() => {
                Some(normalize_ratio(p))
            }
            Sizing::Pct(_) => Some(normalize_ratio(&vec![0; self.children.len()])),
            Sizing::Fit(_) => None,
        }
    }

    /// The user's shares, else the default percentages; `None` for a
    /// content-fit default.
    fn pcts(&self) -> Option<Vec<u16>> {
        self.shares
            .clone()
            .filter(|s| s.len() == self.children.len())
            .or_else(|| self.default_pcts())
    }

    /// The child that keeps its columns at `area`, and how many
    /// ([`Self::keep_cols`]).
    fn kept(&self, area: Rect, axis: Orientation) -> Option<(usize, u16)> {
        self.keep_cols
            .filter(|(_, cells)| axis == Orientation::Cols && area.width / 2 >= *cells)
    }

    /// [`Self::kept`] where `pcts` give that child less.
    fn held(&self, pcts: &[u16], area: Rect, axis: Orientation) -> Option<(usize, u16)> {
        self.kept(area, axis).filter(|(child, cells)| {
            pcts.get(*child)
                .is_some_and(|p| u32::from(*p) * u32::from(area.width) < u32::from(*cells) * 100)
        })
    }

    /// The constraints for the children at `area` along `axis`.
    fn constraints(&self, area: Rect, axis: Orientation) -> Vec<Constraint> {
        if let Some(pcts) = self.pcts() {
            let held = self.held(&pcts, area, axis);
            return pcts
                .into_iter()
                .enumerate()
                .map(|(i, p)| match held {
                    Some((child, cells)) if child == i => Constraint::Length(cells),
                    Some(_) => Constraint::Fill(p),
                    None => Constraint::Percentage(p),
                })
                .collect();
        }
        match self.sizing {
            Sizing::Fit(f) => {
                let mut c = f(area, axis);
                c.resize(self.children.len(), Constraint::Fill(1));
                c
            }
            Sizing::Pct(_) => Vec::new(),
        }
    }

    /// The shares in effect at a fitted `split`: the user's, the default
    /// percentages, a content-fit default's percentages, or (for a
    /// content-fit default in cells, or beside a child held at its columns)
    /// the sizes on screen.
    fn current_shares(&self, fitted: Option<&SplitFit>) -> Vec<u16> {
        let n = self.children.len();
        let held = |p: &[u16]| fitted.is_some_and(|f| self.held(p, f.area, f.axis).is_some());
        if let Some(p) = self.pcts().filter(|p| !held(p)) {
            return p;
        }
        let Some(f) = fitted else {
            return normalize_ratio(&vec![0; n]);
        };
        // A content-fit default made of percentages is read as such (no
        // rounding through cells); anything else from the cells on screen.
        let pcts: Option<Vec<u16>> = self
            .constraints(f.area, f.axis)
            .iter()
            .map(|c| match c {
                Constraint::Percentage(p) => Some(*p),
                _ => None,
            })
            .collect();
        if let Some(p) = pcts {
            return normalize_ratio(&p);
        }
        let extents: Vec<u16> = f
            .children
            .iter()
            .map(|r| match f.axis {
                Orientation::Cols => r.width,
                Orientation::Rows => r.height,
            })
            .collect();
        normalize_ratio(&extents)
    }
}

/// A leaf: one pane, or several sharing the slot (a deck; one is shown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    panes: Vec<PaneIx>,
    shown: usize,
}

#[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
impl Slot {
    /// The members, in tab order.
    pub fn panes(&self) -> &[PaneIx] {
        &self.panes
    }

    /// The member shown (the first when out of range).
    pub fn shown(&self) -> Option<PaneIx> {
        self.panes
            .get(self.shown)
            .or_else(|| self.panes.first())
            .copied()
    }
}

/// A node of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// A split.
    Split(SplitNode),
    /// A leaf.
    Slot(Slot),
}

impl Node {
    /// A slot holding pane `i`.
    pub fn pane(i: PaneIx) -> Self {
        Node::Slot(Slot {
            panes: vec![i],
            shown: 0,
        })
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// A deck of `panes` showing the first (PL3 sets the membership).
    pub fn deck(panes: Vec<PaneIx>) -> Self {
        Node::Slot(Slot { panes, shown: 0 })
    }

    /// Wraps a split.
    pub fn split(s: SplitNode) -> Self {
        Node::Split(s)
    }

    /// Every pane under this node, in reading order.
    fn leaves(&self, out: &mut Vec<PaneIx>) {
        match self {
            Node::Slot(s) => out.extend_from_slice(&s.panes),
            Node::Split(s) => s.children.iter().for_each(|c| c.leaves(out)),
        }
    }

    /// Whether `pane` is under this node.
    fn holds(&self, pane: PaneIx) -> bool {
        match self {
            Node::Slot(s) => s.panes.contains(&pane),
            Node::Split(s) => s.children.iter().any(|c| c.holds(pane)),
        }
    }
}

/// One split as laid out at an area ([`Fitted::splits`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitFit {
    /// Its first boundary number.
    pub base: usize,
    /// The split's own area.
    pub area: Rect,
    /// The axis drawn.
    pub axis: Orientation,
    /// The children's areas as laid out (classic, touching).
    pub children: Vec<Rect>,
    /// The children's areas as drawn: under the lens side-by-side children
    /// after the first give a cell to the `│` separator.
    pub carved: Vec<Rect>,
    /// Whether it records gutters.
    pub resizable: bool,
}

/// One grabbable boundary ([`HitTarget::PaneGutter`](crate::hit::HitTarget)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gutter {
    /// Its number (pre-order).
    pub boundary: usize,
    /// The cells to grab.
    pub rect: Rect,
    /// A horizontal divider: a drag is read along the rows.
    pub horizontal: bool,
}

/// The tree laid out at an area ([`LayoutTree::fit`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fitted {
    /// Each pane's rectangle by [`PaneIx`]; a hidden deck member or a pane
    /// the tree does not hold is a zero-size rect.
    pub rects: Vec<Rect>,
    /// The boundaries a drag can grab, by number.
    pub gutters: Vec<Gutter>,
    /// Every split, pre-order.
    pub splits: Vec<SplitFit>,
}

impl Fitted {
    /// The `(boundary, rect)` pairs the hit map takes
    /// ([`super::note_gutters`]).
    pub fn gutter_rects(&self) -> Vec<(usize, Rect)> {
        self.gutters.iter().map(|g| (g.boundary, g.rect)).collect()
    }

    /// The split owning `boundary`, with the boundary's index inside it.
    pub fn split_of(&self, boundary: usize) -> Option<(&SplitFit, usize)> {
        self.splits.iter().find_map(|s| {
            let n = s.children.len().saturating_sub(1);
            (boundary >= s.base && boundary < s.base + n).then(|| (s, boundary - s.base))
        })
    }

    /// Draws the lens `│` separator at every side-by-side boundary
    /// (nothing under the classic shell, [`crate::shell::draw_separator`]).
    pub fn draw_separators(&self, buf: &mut Buffer, theme: &Theme) {
        for s in self.splits.iter().filter(|s| s.axis == Orientation::Cols) {
            for pair in s.carved.windows(2) {
                if let [l, r] = pair {
                    crate::shell::draw_separator(buf, *l, *r, theme);
                }
            }
        }
    }
}

/// How the tree's state is written to the old `[layout.<tool>]`
/// `orientation`/`ratio` pair (read by [`LayoutTree::legacy_apply`] for
/// configs written before per-view layouts, PL2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LegacyForm {
    /// The flat [`super::PaneSet`] form: the root's turn and every share.
    #[default]
    Flat,
    /// One number per resizable split in pre-order: its first child's
    /// share (0 = untouched), the root's turn as `orientation` (Scanner
    /// `[top %, tasks %]`, Canary `[top %]`).
    Firsts,
}

/// A view's layout: the live tree and the default it resets to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutTree {
    root: Node,
    default: Node,
    ids: Vec<String>,
    legacy: LegacyForm,
}

impl LayoutTree {
    /// A tree whose default is `root`; pane ids derived later
    /// ([`Self::with_ids`]) or numbered `pane0`, `pane1`, ….
    pub fn new(root: Node) -> Self {
        let mut leaves = Vec::new();
        root.leaves(&mut leaves);
        let n = leaves.iter().max().map_or(0, |m| m + 1);
        Self {
            default: root.clone(),
            root,
            ids: (0..n).map(|i| format!("pane{i}")).collect(),
            legacy: LegacyForm::Flat,
        }
    }

    /// A one-level tree over `n` panes (the flat [`super::Split`] form).
    pub fn flat(axis: Orientation, pcts: &'static [u16], n: usize) -> Self {
        let children = (0..n).map(Node::pane).collect();
        let split = match axis {
            Orientation::Cols => SplitNode::cols(children),
            Orientation::Rows => SplitNode::rows(children),
        };
        Self::new(Node::Split(split.pct(pcts)))
    }

    /// The stable pane ids the persisted tree names (`panels.md` 11.1),
    /// by [`PaneIx`]. Extra panes keep their numbered ids.
    pub fn with_ids<S: AsRef<str>>(mut self, ids: &[S]) -> Self {
        for (slot, id) in self.ids.iter_mut().zip(ids) {
            *slot = id.as_ref().to_owned();
        }
        self
    }

    /// The legacy `[layout.<tool>]` form ([`LegacyForm`]).
    pub fn with_legacy(mut self, legacy: LegacyForm) -> Self {
        self.legacy = legacy;
        self
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// The live root.
    pub fn root(&self) -> &Node {
        &self.root
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// The pane ids by [`PaneIx`].
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// Number of panes the ids cover.
    pub fn pane_count(&self) -> usize {
        self.ids.len()
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// True when nothing differs from the default (nothing to persist).
    pub fn is_default(&self) -> bool {
        self.root == self.default
    }

    /// Lays the tree out in `area` for `shell`'s chrome.
    pub fn fit(&self, area: Rect, geo: crate::shell::Geometry) -> Fitted {
        let mut out = Fitted {
            rects: vec![Rect::default(); self.pane_count()],
            ..Fitted::default()
        };
        let mut next = 0;
        fit_node(&self.root, area, geo, &mut next, &mut out, 0);
        out
    }

    /// Whether `boundary` is a horizontal divider at `area` (a drag is read
    /// along the rows). An unknown boundary reads as horizontal.
    pub fn boundary_horizontal(&self, boundary: usize, area: Rect) -> bool {
        self.fit(area, crate::shell::Geometry::Flush)
            .split_of(boundary)
            .is_none_or(|(s, _)| s.axis == Orientation::Rows)
    }

    /// Runs `f` on the split owning `boundary` (with the boundary's index in
    /// it); `None` when no split owns it.
    fn with_split<R>(
        &mut self,
        boundary: usize,
        f: impl FnOnce(&mut SplitNode, usize) -> R,
    ) -> Option<R> {
        let mut next = 0;
        find_split(&mut self.root, boundary, &mut next).map(|(s, i)| f(s, i))
    }

    /// Moves `boundary` by `delta_cells` (positive grows the earlier child)
    /// within the layout `area`, clamped so neither neighbour drops below
    /// the split's minimum. The pair's combined share is kept, so the whole
    /// still sums to 100. False when nothing could move (no such or a fixed
    /// split, an empty area).
    pub fn resize(&mut self, boundary: usize, delta_cells: i32, area: Rect) -> bool {
        let fitted = self.fit(area, crate::shell::Geometry::Flush);
        let Some((fit, local)) = fitted.split_of(boundary) else {
            return false;
        };
        let fit = fit.clone();
        self.with_split(boundary, |s, _| {
            if !s.resizable {
                return false;
            }
            let rows = fit.axis == Orientation::Rows;
            let span = i64::from(if rows {
                fit.area.height
            } else {
                fit.area.width
            });
            if span <= 0 {
                return false;
            }
            let min =
                i64::from(
                    s.min_cells
                        .unwrap_or(if rows { MIN_PANE_ROWS } else { MIN_PANE_COLS }),
                );
            let kept = s.kept(fit.area, fit.axis);
            let mut pcts = s.current_shares(Some(&fit));
            let (Some(a), Some(b)) = (pcts.get(local).copied(), pcts.get(local + 1).copied())
            else {
                return false;
            };
            // Smallest allowed share as a percentage of the axis, capped at
            // the pair's total so a tiny area still yields a valid split.
            // Kept columns round up: that share is wide enough by itself.
            let min_pct = |child: usize| {
                let cells = kept.filter(|(c, _)| *c == child);
                let cols = cells.map_or(0, |(_, n)| (i64::from(n) * 100 + span - 1) / span);
                (min * 100).div_euclid(span).max(cols).min(100)
            };
            let delta_pct = cells_as_pct(delta_cells, span);
            let (a, b) = (i64::from(a), i64::from(b));
            let total = a + b;
            let lo = min_pct(local).min(total / 2);
            let hi = (total - min_pct(local + 1)).max(lo);
            let new_a = (a + delta_pct).clamp(lo, hi);
            // Beside a held child the clamp can lie behind the start (the
            // sizes on screen, rounded): then nothing moves that way.
            if kept.is_some() && (new_a - a).signum() != delta_pct.signum() {
                return true;
            }
            if let Some(x) = pcts.get_mut(local) {
                *x = u16::try_from(new_a).unwrap_or(0);
            }
            if let Some(y) = pcts.get_mut(local + 1) {
                *y = u16::try_from(total - new_a).unwrap_or(0);
            }
            let pcts = normalize_ratio(&pcts);
            // Back on the default shares: no override (nothing stale saved).
            s.shares = (s.default_pcts().as_ref() != Some(&pcts)).then_some(pcts);
            true
        })
        .unwrap_or(false)
    }

    /// The nearest resizable split above `pane` and the boundary (with the
    /// sign a grow takes) beside it: the trailing one, or the leading one
    /// for a last child (`panels.md` 3.2).
    pub fn pane_boundary(&self, pane: PaneIx) -> Option<(usize, i32)> {
        let mut next = 0;
        let mut best = None;
        pane_boundary(&self.root, pane, &mut next, &mut best);
        best
    }

    /// Whether `boundary` runs along the pane `pane` or a split holding it;
    /// `None` for one that is not this tree's (a tool may draw its own, as
    /// Recast does for Cast Settings).
    pub fn boundary_touches(&self, boundary: usize, pane: PaneIx) -> Option<bool> {
        touches(&self.root, boundary, pane, &mut 0)
    }

    /// Grows (positive) or shrinks the pane `pane` by `delta_cells` along its
    /// nearest resizable split. False when it has none.
    pub fn resize_pane(&mut self, pane: PaneIx, delta_cells: i32, area: Rect) -> bool {
        match self.pane_boundary(pane) {
            Some((b, sign)) => self.resize(b, sign * delta_cells, area),
            None => false,
        }
    }

    /// Turns the split owning `boundary` (columns to rows and back). False
    /// for a split that does not turn.
    pub fn turn(&mut self, boundary: usize) -> bool {
        self.with_split(boundary, |s, _| {
            if !s.turnable {
                return false;
            }
            s.turned = Some(match s.configured_axis() {
                Orientation::Cols => Orientation::Rows,
                Orientation::Rows => Orientation::Cols,
            });
            true
        })
        .unwrap_or(false)
    }

    /// Turns the nearest turnable split above `pane`. False when none.
    pub fn turn_pane(&mut self, pane: PaneIx) -> bool {
        let mut next = 0;
        let mut best = None;
        turnable_above(&self.root, pane, &mut next, &mut best);
        best.is_some_and(|b| self.turn(b))
    }

    /// Turns the root split (the flat [`super::PaneSet`] toggle).
    pub fn turn_root(&mut self) -> bool {
        matches!(self.root, Node::Split(_)) && self.turn(0)
    }

    /// Puts `boundary` back to its default share: the pair keeps its
    /// combined size, split in the default proportion; a content-fit split
    /// follows its content again. False when there is no such split.
    pub fn reset(&mut self, boundary: usize) -> bool {
        self.with_split(boundary, |s, local| {
            let Some(base) = s.default_pcts() else {
                s.shares = None;
                return true;
            };
            let mut now = s.current_shares(None);
            let (Some(a), Some(b), Some(da), Some(db)) = (
                now.get(local).copied(),
                now.get(local + 1).copied(),
                base.get(local).copied(),
                base.get(local + 1).copied(),
            ) else {
                return false;
            };
            let pair = u32::from(a) + u32::from(b);
            let def = u32::from(da) + u32::from(db);
            if def == 0 {
                return false;
            }
            let first = u16::try_from(pair * u32::from(da) / def).unwrap_or(a);
            let second = u16::try_from(pair).unwrap_or(0).saturating_sub(first);
            if let Some(x) = now.get_mut(local) {
                *x = first;
            }
            if let Some(y) = now.get_mut(local + 1) {
                *y = second;
            }
            s.shares = Some(normalize_ratio(&now));
            // A split back at its default shares carries no override, so
            // nothing stale is saved for it (PL2).
            if s.shares.as_deref() == Some(base.as_slice()) {
                s.shares = None;
            }
            true
        })
        .unwrap_or(false)
    }

    #[allow(dead_code)] // the move half (PL3) and per-view saves (PL2)
    /// Back to the default tree.
    pub fn reset_all(&mut self) {
        self.root = self.default.clone();
    }

    // ---- the root split (the flat PaneSet API) ----------------------------

    fn root_split(&self) -> Option<&SplitNode> {
        match &self.root {
            Node::Split(s) => Some(s),
            Node::Slot(_) => None,
        }
    }

    fn root_split_mut(&mut self) -> Option<&mut SplitNode> {
        match &mut self.root {
            Node::Split(s) => Some(s),
            Node::Slot(_) => None,
        }
    }

    /// The root's shares in effect (the user's or the default).
    pub fn root_shares(&self) -> Vec<u16> {
        self.root_split()
            .map(|s| s.current_shares(None))
            .unwrap_or_default()
    }

    /// The root's user shares, if set.
    pub fn root_override(&self) -> Option<&[u16]> {
        self.root_split().and_then(SplitNode::shares)
    }

    /// The root's turn, if set.
    pub fn root_turned(&self) -> Option<Orientation> {
        self.root_split().and_then(SplitNode::turned)
    }

    /// The root's axis at `area` (after the narrow stack).
    pub fn root_axis_at(&self, area: Rect) -> Orientation {
        self.root_split()
            .map_or(Orientation::Rows, |s| s.axis_at(area))
    }

    /// Sets the root's shares; false (and no change) for the wrong arity.
    pub fn set_root_shares(&mut self, pcts: &[u16]) -> bool {
        match self.root_split_mut() {
            Some(s) if pcts.len() == s.children.len() && !pcts.is_empty() => {
                s.shares = Some(normalize_ratio(pcts));
                true
            }
            _ => false,
        }
    }

    /// Sets the root's axis.
    pub fn set_root_axis(&mut self, axis: Orientation) {
        if let Some(s) = self.root_split_mut() {
            s.turned = Some(axis);
        }
    }

    /// Whether the root's `Cols` axis stacks below [`STACK_BELOW`] columns
    /// (`true`, the default) or stays side by side at every width.
    pub fn set_root_narrow_stack(&mut self, on: bool) {
        if let Some(s) = self.root_split_mut() {
            s.narrow_stack = on;
        }
    }

    // ---- snapshots (a drag resizes from its press, no drift) --------------

    /// The tree's state as an opaque vector: per split in pre-order its turn
    /// (0 none, 1 cols, 2 rows), the number of shares, the shares.
    pub fn snapshot(&self) -> Vec<u16> {
        let mut out = Vec::new();
        snapshot_node(&self.root, &mut out);
        out
    }

    /// Restores a [`Self::snapshot`]; a snapshot of another shape is
    /// ignored where it does not fit (never a panic).
    pub fn restore(&mut self, snap: &[u16]) {
        let mut it = snap.iter().copied();
        restore_node(&mut self.root, &mut it);
    }

    // ---- the legacy `[layout.<tool>]` pair --------------------------------

    /// The `(orientation, ratio)` the old `[layout.<tool>]` holds; each
    /// `None` while untouched.
    pub fn legacy_persist(&self) -> (Option<Orientation>, Option<Vec<u16>>) {
        match self.legacy {
            LegacyForm::Flat => (
                self.root_turned(),
                self.root_override().map(<[u16]>::to_vec),
            ),
            LegacyForm::Firsts => {
                let mut firsts = Vec::new();
                firsts_of(&self.root, &mut firsts);
                let last = firsts.iter().rposition(|v| *v > 0);
                let ratio = last.map(|l| firsts.get(..=l).unwrap_or_default().to_vec());
                (self.root_turned(), ratio)
            }
        }
    }

    /// Applies an old `[layout.<tool>]` pair: an orientation and/or a
    /// ratio. A ratio of the wrong arity is ignored, never a panic.
    pub fn legacy_apply(&mut self, orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        if let Some(o) = orientation {
            if self.root_split().is_some_and(|s| s.turnable) {
                self.set_root_axis(o);
            }
        }
        let Some(r) = ratio else {
            return;
        };
        match self.legacy {
            LegacyForm::Flat => {
                let _ = self.set_root_shares(r);
            }
            LegacyForm::Firsts => {
                let mut it = r.iter().copied();
                apply_firsts(&mut self.root, &mut it);
            }
        }
    }
}

/// A move of `delta_cells` along an axis of `span` cells (more than 0), in
/// percent: cut toward zero, so a step back undoes a step, and never less
/// than one, so a step moves on a very wide screen too.
pub(super) fn cells_as_pct(delta_cells: i32, span: i64) -> i64 {
    let delta = i64::from(delta_cells);
    match delta * 100 / span {
        0 => delta.signum(),
        pct => pct,
    }
}

/// `pcts` scaled so it sums to exactly 100 (the arithmetic remainder goes to
/// the largest share). An all-zero input is spread evenly. Never panics on a
/// degenerate input.
pub fn normalize_ratio(pcts: &[u16]) -> Vec<u16> {
    let n = pcts.len();
    if n == 0 {
        return Vec::new();
    }
    let sum: u32 = pcts.iter().map(|p| u32::from(*p)).sum();
    let n32 = u32::try_from(n).unwrap_or(u32::MAX);
    if sum == 0 {
        // Even split; the remainder lands on the first pane.
        let each = 100 / n32;
        let mut out = vec![u16::try_from(each).unwrap_or(0); n];
        if let Some(first) = out.first_mut() {
            *first = u16::try_from(100u32.saturating_sub(each * (n32 - 1))).unwrap_or(*first);
        }
        return out;
    }
    let mut out: Vec<u16> = pcts
        .iter()
        .map(|p| u16::try_from(u32::from(*p) * 100 / sum).unwrap_or(0))
        .collect();
    let have: u32 = out.iter().map(|p| u32::from(*p)).sum();
    // Hand the rounding remainder to the largest pane.
    if have < 100 {
        if let Some(idx) = out
            .iter()
            .enumerate()
            .max_by_key(|(_, p)| **p)
            .map(|(i, _)| i)
        {
            if let Some(x) = out.get_mut(idx) {
                *x = x.saturating_add(u16::try_from(100 - have).unwrap_or(0));
            }
        }
    }
    out
}

/// A stable pane id from a pane title (`Event log` → `event_log`): ASCII
/// lowercase, every other run of characters one `_`, at most 32 bytes.
pub fn pane_id(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let mut out = out.trim_end_matches('_').to_owned();
    out.truncate(32);
    if out.is_empty() {
        out.push_str("pane");
    }
    out
}

/// Deepest a tree is walked (`panels.md` 11.1: 6 levels); deeper nodes get
/// no area (a hostile tree is refused before it is built, this is a guard).
const MAX_DEPTH: usize = 8;

fn fit_node(
    node: &Node,
    area: Rect,
    geo: crate::shell::Geometry,
    next: &mut usize,
    out: &mut Fitted,
    depth: usize,
) {
    match node {
        Node::Slot(slot) => {
            let shown = slot.shown();
            for p in &slot.panes {
                let r = if Some(*p) == shown {
                    area
                } else {
                    Rect::new(area.x, area.y, 0, 0)
                };
                if let Some(x) = out.rects.get_mut(*p) {
                    *x = r;
                }
            }
        }
        Node::Split(s) => {
            let base = *next;
            *next += s.children.len().saturating_sub(1);
            if depth > MAX_DEPTH {
                return;
            }
            let axis = s.axis_at(area);
            let constraints = s.constraints(area, axis);
            let parts = match axis {
                Orientation::Cols => Layout::horizontal(constraints),
                Orientation::Rows => Layout::vertical(constraints),
            }
            .split(area)
            .to_vec();
            let mut carved = parts.clone();
            if axis == Orientation::Cols {
                geo.carve_cols(&mut carved);
            }
            if s.resizable {
                for (b, pair) in carved.windows(2).enumerate() {
                    let [first, second] = pair else { continue };
                    let rect = match axis {
                        Orientation::Rows => {
                            if first.height == 0 || second.height == 0 {
                                continue;
                            }
                            let y = geo.hgutter_y(*first, *second);
                            Rect::new(first.x, y, first.width.min(second.width), 1)
                        }
                        Orientation::Cols => {
                            if first.width == 0 || second.width == 0 {
                                continue;
                            }
                            geo.vgutter(*first, *second)
                        }
                    };
                    out.gutters.push(Gutter {
                        boundary: base + b,
                        rect,
                        horizontal: axis == Orientation::Rows,
                    });
                }
            }
            out.splits.push(SplitFit {
                base,
                area,
                axis,
                children: parts,
                carved: carved.clone(),
                resizable: s.resizable,
            });
            for (child, rect) in s.children.iter().zip(carved) {
                fit_node(child, rect, geo, next, out, depth + 1);
            }
        }
    }
}

/// The split owning `boundary` and the boundary's index in it.
fn find_split<'a>(
    node: &'a mut Node,
    boundary: usize,
    next: &mut usize,
) -> Option<(&'a mut SplitNode, usize)> {
    let Node::Split(s) = node else {
        return None;
    };
    let base = *next;
    let n = s.children.len().saturating_sub(1);
    *next += n;
    if boundary >= base && boundary < base + n {
        return Some((s, boundary - base));
    }
    for c in s.children.iter_mut() {
        if let Some(found) = find_split(c, boundary, next) {
            return Some(found);
        }
    }
    None
}

/// Records in `best` the boundary beside `pane` of the deepest resizable
/// split holding it (and the grow sign).
fn pane_boundary(node: &Node, pane: PaneIx, next: &mut usize, best: &mut Option<(usize, i32)>) {
    let Node::Split(s) = node else {
        return;
    };
    let base = *next;
    let n = s.children.len();
    *next += n.saturating_sub(1);
    for (i, c) in s.children.iter().enumerate() {
        if c.holds(pane) {
            if s.resizable && n >= 2 {
                *best = Some(if i + 1 < n {
                    (base + i, 1)
                } else {
                    (base + i - 1, -1)
                });
            }
            // Children's numbers come after every sibling's earlier subtree:
            // walk the siblings before `c` to keep `next` right.
            pane_boundary(c, pane, next, best);
            return;
        }
        skip_numbers(c, next);
    }
}

/// Whether a child on either side of `boundary` holds `pane`; `None` when no
/// split under `node` owns the boundary (numbering as in [`find_split`]).
fn touches(node: &Node, boundary: usize, pane: PaneIx, next: &mut usize) -> Option<bool> {
    let Node::Split(s) = node else {
        return None;
    };
    let base = *next;
    let n = s.children.len().saturating_sub(1);
    *next += n;
    if boundary >= base && boundary < base + n {
        let mut sides = s.children.iter().skip(boundary - base).take(2);
        return Some(sides.any(|c| c.holds(pane)));
    }
    s.children
        .iter()
        .find_map(|c| touches(c, boundary, pane, next))
}

/// Records in `best` a boundary of the deepest turnable split holding `pane`.
fn turnable_above(node: &Node, pane: PaneIx, next: &mut usize, best: &mut Option<usize>) {
    let Node::Split(s) = node else {
        return;
    };
    let base = *next;
    let n = s.children.len();
    *next += n.saturating_sub(1);
    for c in &s.children {
        if c.holds(pane) {
            if s.turnable && n >= 2 {
                *best = Some(base);
            }
            turnable_above(c, pane, next, best);
            return;
        }
        skip_numbers(c, next);
    }
}

/// Advances `next` past every boundary under `node`.
fn skip_numbers(node: &Node, next: &mut usize) {
    if let Node::Split(s) = node {
        *next += s.children.len().saturating_sub(1);
        for c in &s.children {
            skip_numbers(c, next);
        }
    }
}

fn snapshot_node(node: &Node, out: &mut Vec<u16>) {
    if let Node::Split(s) = node {
        out.push(match s.turned {
            None => 0,
            Some(Orientation::Cols) => 1,
            Some(Orientation::Rows) => 2,
        });
        match &s.shares {
            Some(sh) => {
                out.push(u16::try_from(sh.len()).unwrap_or(0));
                out.extend_from_slice(sh);
            }
            None => out.push(0),
        }
        for c in &s.children {
            snapshot_node(c, out);
        }
    }
}

fn restore_node(node: &mut Node, it: &mut impl Iterator<Item = u16>) {
    if let Node::Split(s) = node {
        let Some(turn) = it.next() else {
            return;
        };
        s.turned = match turn {
            1 => Some(Orientation::Cols),
            2 => Some(Orientation::Rows),
            _ => None,
        };
        let k = usize::from(it.next().unwrap_or(0));
        let shares: Vec<u16> = it.by_ref().take(k).collect();
        s.shares = (k > 0 && shares.len() == s.children.len()).then(|| normalize_ratio(&shares));
        for c in s.children.iter_mut() {
            restore_node(c, it);
        }
    }
}

fn firsts_of(node: &Node, out: &mut Vec<u16>) {
    if let Node::Split(s) = node {
        if s.resizable {
            out.push(
                s.shares
                    .as_ref()
                    .and_then(|v| v.first().copied())
                    .unwrap_or(0),
            );
        }
        for c in &s.children {
            firsts_of(c, out);
        }
    }
}

fn apply_firsts(node: &mut Node, it: &mut impl Iterator<Item = u16>) {
    if let Node::Split(s) = node {
        if s.resizable {
            let Some(v) = it.next() else {
                return;
            };
            if v > 0 && s.children.len() == 2 {
                let v = v.clamp(1, 99);
                s.shares = Some(vec![v, 100 - v]);
            }
        }
        for c in s.children.iter_mut() {
            apply_firsts(c, it);
        }
    }
}

#[cfg(test)]
mod tests;
