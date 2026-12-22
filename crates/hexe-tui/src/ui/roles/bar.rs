//! The `Bar` role (F13, `docs/arch/semantic-tree.md` §8.2): a shell bar
//! with three slots, packed here once for every bar and every entry
//! (rule 12). A row bar (the top bar) packs its start slot from the left,
//! its end slot flush right and its mid slot centred (sliding into the
//! free gap when centring would crowd a side); a column bar (the left bar)
//! packs start from the top, end from the bottom and mid centred between,
//! a `Fill` form taking the rows that are left.
//!
//! **Yielding.** While the slots do not fit, the next yield step with the
//! lowest rank is taken: an entry steps to its next form (shorter text,
//! fewer rows) or past its last is gone; a column's blank gap rows are one
//! step of rank 0. Ties go mid, then end, then start, and within a slot
//! the last entry first. With no step left the mid slot collapses whole,
//! and whatever still does not fit is clipped at the bar's end.
//!
//! [`pack`] is the geometry alone (pure, tested here); [`render`] draws the
//! chosen forms, the row bar's separators, records each entry's rect in
//! the layout map as its node and the presses its forms carry.

use hexe_core::tree::{BarEdge, NodeId};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::action::Action;
use crate::hit::{HitMap, HitTarget};

/// Cells a row bar puts between two entries of a slot (` │ `) and at
/// least between two slots.
pub const ROW_GAP: u16 = 3;

/// How much room a form takes along the bar's axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Cells of a row bar.
    Cells(u16),
    /// Rows of a column bar.
    Rows(u16),
    /// Rows of a column bar: at least `min`, and the rows left over (a
    /// view's rail page list, F9; no built-in entry fills).
    #[allow(dead_code)] // the Recast lane's tab list builds on it
    Fill {
        /// The fewest rows it is drawn in.
        min: u16,
    },
}

impl Size {
    /// The room it needs to fit.
    fn need(self) -> u16 {
        match self {
            Self::Cells(n) | Self::Rows(n) => n,
            Self::Fill { min } => min,
        }
    }
}

/// A custom drawing: the rect the bar gave the entry, the buffer, the hit
/// map for its presses.
pub type DrawFn<'a> = dyn Fn(Rect, &mut Buffer, &mut HitMap) + 'a;

/// What a form draws in its rect.
pub enum ItemPaint<'a> {
    /// One line of spans, and what a press on it runs.
    Line {
        /// The spans (drawn from the rect's left cell).
        spans: Vec<Span<'static>>,
        /// The press, if any.
        press: Option<Action>,
    },
    /// A custom drawing (several rows, its own presses).
    Draw(Box<DrawFn<'a>>),
    /// Nothing: the entry is gone at this form.
    Gone,
}

impl std::fmt::Debug for ItemPaint<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Line { spans, press } => f
                .debug_struct("Line")
                .field("spans", spans)
                .field("press", press)
                .finish(),
            Self::Draw(_) => f.write_str("Draw"),
            Self::Gone => f.write_str("Gone"),
        }
    }
}

/// One way an entry can be drawn.
#[derive(Debug)]
pub struct Form<'a> {
    /// Its size along the bar.
    pub size: Size,
    /// The yield rank of the step *to* this form (the first form's is not
    /// read); lower yields first.
    pub rank: u16,
    /// What it draws.
    pub paint: ItemPaint<'a>,
}

impl<'a> Form<'a> {
    /// A one-line form of `spans` on a row bar (its width is theirs).
    pub fn line(spans: Vec<Span<'static>>, press: Option<Action>, rank: u16) -> Self {
        let w: usize = spans.iter().map(Span::width).sum();
        Self {
            size: Size::Cells(u16::try_from(w).unwrap_or(u16::MAX)),
            rank,
            paint: ItemPaint::Line { spans, press },
        }
    }

    /// A custom drawing of `size`.
    pub fn draw(size: Size, rank: u16, f: impl Fn(Rect, &mut Buffer, &mut HitMap) + 'a) -> Self {
        Self {
            size,
            rank,
            paint: ItemPaint::Draw(Box::new(f)),
        }
    }

    /// The entry gone (the last form of one that may yield whole).
    pub fn gone(rank: u16) -> Self {
        Self {
            size: Size::Cells(0),
            rank,
            paint: ItemPaint::Gone,
        }
    }

    fn is_gone(&self) -> bool {
        matches!(self.paint, ItemPaint::Gone) || self.size.need() == 0
    }
}

/// One entry of a bar: its node and its forms, widest or tallest first.
#[derive(Debug)]
pub struct BarItem<'a> {
    /// The entry's node.
    pub id: NodeId,
    /// Its forms; an entry with none is never drawn.
    pub forms: Vec<Form<'a>>,
}

/// Where one entry went: the form drawn and its rect (`None`: gone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// The index of the form drawn.
    pub form: usize,
    /// Its rect; `None` when the entry yielded whole.
    pub rect: Option<Rect>,
}

/// A packed bar: per slot (start, mid, end), per entry, where it went.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Packed {
    /// Per slot, per entry.
    pub slots: [Vec<Placed>; 3],
    /// A column bar's blank gap rows were kept.
    pub gaps: bool,
}

/// The tie order of the slots when ranks are equal: mid, end, start.
fn tie(slot: usize) -> usize {
    match slot {
        1 => 0,
        2 => 1,
        _ => 2,
    }
}

/// The packing state: the form each entry is at, the mid slot collapsed,
/// the gaps kept.
struct State {
    at: [Vec<usize>; 3],
    mid_gone: bool,
    gaps: bool,
}

/// The size of entry `i` of slot `s` at its current form (0: gone).
fn size_at(slots: &[&[BarItem<'_>]; 3], st: &State, s: usize, i: usize) -> Option<Size> {
    if s == 1 && st.mid_gone {
        return None;
    }
    let f = *st.at.get(s)?.get(i)?;
    let form = slots.get(s)?.get(i)?.forms.get(f)?;
    (!form.is_gone()).then_some(form.size)
}

/// The room slot `s` needs (its entries and the gaps between them) and
/// how many entries it draws.
fn slot_need(slots: &[&[BarItem<'_>]; 3], st: &State, s: usize, gap: u16) -> (u16, u16) {
    let n = slots.get(s).map_or(0, |v| v.len());
    let mut total = 0u16;
    let mut count = 0u16;
    for i in 0..n {
        if let Some(size) = size_at(slots, st, s, i) {
            total = total.saturating_add(size.need());
            count += 1;
        }
    }
    let joins = count.saturating_sub(1).saturating_mul(gap);
    (total.saturating_add(joins), count)
}

/// The gap between two entries (and two slots) of a bar.
fn gap(edge: BarEdge, st: &State) -> u16 {
    match edge {
        BarEdge::Top => ROW_GAP,
        BarEdge::Left => u16::from(st.gaps),
    }
}

/// The room the whole bar needs, and per slot what it needs.
fn need(edge: BarEdge, slots: &[&[BarItem<'_>]; 3], st: &State) -> (u16, [(u16, u16); 3]) {
    let g = gap(edge, st);
    let per = [0, 1, 2].map(|s| slot_need(slots, st, s, g));
    let filled = per.iter().filter(|(_, c)| *c > 0).count() as u16;
    let mut total: u16 = per.iter().map(|(w, _)| *w).fold(0, u16::saturating_add);
    total = total.saturating_add(filled.saturating_sub(1).saturating_mul(g));
    if edge == BarEdge::Top {
        // One cell of margin at the left end.
        total = total.saturating_add(1);
    }
    (total, per)
}

/// The next yield step: `(slot, entry)`, or `None` for the column gaps.
fn next_step(
    slots: &[&[BarItem<'_>]; 3],
    st: &State,
    edge: BarEdge,
) -> Option<Option<(usize, usize)>> {
    // (rank, tie, reverse index) — lowest first.
    type Key = (u16, usize, usize);
    let mut best: Option<(Key, Option<(usize, usize)>)> = None;
    if edge == BarEdge::Left && st.gaps {
        best = Some(((0, 0, 0), None));
    }
    for (s, items) in slots.iter().enumerate() {
        if s == 1 && st.mid_gone {
            continue;
        }
        for (i, item) in items.iter().enumerate() {
            let f = st.at.get(s).and_then(|v| v.get(i)).copied().unwrap_or(0);
            if item.forms.get(f).is_none_or(Form::is_gone) {
                continue;
            }
            let Some(next) = item.forms.get(f + 1) else {
                continue;
            };
            // The gaps (tie 0, index 0) win a tie at rank 0.
            let key = (next.rank, tie(s) + 1, usize::MAX - i);
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, Some((s, i))));
            }
        }
    }
    best.map(|(_, step)| step)
}

/// Packs `slots` (start, mid, end) into `area` along `edge`'s axis (see
/// the module docs). Pure.
pub fn pack(edge: BarEdge, area: Rect, slots: [&[BarItem<'_>]; 3]) -> Packed {
    let len = match edge {
        BarEdge::Top => area.width,
        BarEdge::Left => area.height,
    };
    let mut st = State {
        at: [0, 1, 2].map(|s| vec![0; slots.get(s).map_or(0, |v| v.len())]),
        mid_gone: false,
        gaps: true,
    };
    while need(edge, &slots, &st).0 > len {
        match next_step(&slots, &st, edge) {
            Some(None) => st.gaps = false,
            Some(Some((s, i))) => {
                if let Some(f) = st.at.get_mut(s).and_then(|v| v.get_mut(i)) {
                    *f += 1;
                }
            }
            None if !st.mid_gone && need(edge, &slots, &st).1[1].1 > 0 => st.mid_gone = true,
            None => break,
        }
    }
    let (total, per) = need(edge, &slots, &st);
    let g = gap(edge, &st);
    let spare = len.saturating_sub(total);
    // Lay each slot out from its first cell along the axis.
    let lay = |s: usize, from: u16, extra: u16| -> Vec<Placed> {
        let n = slots.get(s).map_or(0, |v| v.len());
        let mut out = Vec::with_capacity(n);
        let mut at = from;
        let mut first = true;
        let mut extra = extra;
        for i in 0..n {
            let f = st.at.get(s).and_then(|v| v.get(i)).copied().unwrap_or(0);
            let Some(size) = size_at(&slots, &st, s, i) else {
                out.push(Placed {
                    form: f,
                    rect: None,
                });
                continue;
            };
            if !first {
                at = at.saturating_add(g);
            }
            first = false;
            let mut n = size.need();
            if matches!(size, Size::Fill { .. }) {
                n = n.saturating_add(extra);
                extra = 0;
            }
            let rect = match edge {
                BarEdge::Top => Rect::new(at, area.y, n, area.height.min(1)),
                BarEdge::Left => Rect::new(area.x, at, area.width, n),
            }
            .intersection(area);
            out.push(Placed {
                form: f,
                rect: Some(rect),
            });
            at = at.saturating_add(n);
        }
        out
    };
    let (origin, end) = match edge {
        BarEdge::Top => (area.x, area.right()),
        BarEdge::Left => (area.y, area.bottom()),
    };
    let fill_in = |s: usize| {
        let n = slots.get(s).map_or(0, |v| v.len());
        (0..n).any(|i| matches!(size_at(&slots, &st, s, i), Some(Size::Fill { .. })))
    };
    // Rows left over go to the first `Fill` (mid, then start, then end).
    let fill_slot = [1, 0, 2].into_iter().find(|s| fill_in(*s));
    let extra = |s: usize| if fill_slot == Some(s) { spare } else { 0 };
    let start_from = match edge {
        BarEdge::Top => origin.saturating_add(1),
        BarEdge::Left => origin,
    };
    let start_len = per[0].0.saturating_add(extra(0));
    let start = lay(0, start_from, extra(0));
    let start_end = start_from.saturating_add(start_len);
    // The end slot: flush with the far end (a row bar keeps one cell of
    // margin when there is room for it).
    let margin = match edge {
        BarEdge::Top => u16::from(spare > 0),
        BarEdge::Left => 0,
    };
    let end_len = per[2].0.saturating_add(extra(2));
    let end_from = end.saturating_sub(margin).saturating_sub(end_len);
    let endp = lay(2, end_from, extra(2));
    // The mid slot: centred on the bar, or in the free gap.
    let mid_len = per[1].0.saturating_add(extra(1));
    let lo = if per[0].1 > 0 {
        start_end.saturating_add(g)
    } else {
        start_from
    };
    let hi_end = if per[2].1 > 0 {
        end_from.saturating_sub(g)
    } else {
        end.saturating_sub(margin)
    };
    let hi = hi_end.saturating_sub(mid_len);
    let centre = origin.saturating_add(len.saturating_sub(mid_len) / 2);
    let mid_from = if (lo..=hi).contains(&centre) {
        centre
    } else if hi > lo {
        lo + (hi - lo) / 2
    } else {
        lo
    };
    let mid = lay(1, mid_from, extra(1));
    Packed {
        slots: [start, mid, endp],
        gaps: st.gaps,
    }
}

/// How a bar draws its joins.
#[derive(Debug, Clone)]
pub struct Look {
    /// The separator a row bar draws between two entries of a slot (` │ `).
    pub sep: String,
    /// Its style.
    pub sep_style: Style,
    /// The rows (top, height) an entry answers on in a row bar drawn as a
    /// panel: its press and its node reach over the air above and below
    /// the entries' row. `None`: the drawn row only.
    pub reach: Option<(u16, u16)>,
}

/// Packs and draws `slots` into `area`: each entry's chosen form, a row
/// bar's separators, its rect in the layout map as its node, and the
/// press of a `Line` form. Pure; returns the packing (for notes).
pub fn render(
    edge: BarEdge,
    area: Rect,
    slots: [&[BarItem<'_>]; 3],
    look: &Look,
    buf: &mut Buffer,
    hits: &mut HitMap,
) -> Packed {
    let packed = pack(edge, area, slots);
    for (s, items) in slots.iter().enumerate() {
        let Some(placed) = packed.slots.get(s) else {
            continue;
        };
        let mut prev_end: Option<u16> = None;
        for (item, p) in items.iter().zip(placed) {
            let (Some(rect), Some(form)) = (p.rect, item.forms.get(p.form)) else {
                continue;
            };
            if edge == BarEdge::Top {
                if let Some(x) = prev_end {
                    buf.set_line(
                        x,
                        rect.y,
                        &Line::from(Span::styled(look.sep.clone(), look.sep_style)),
                        ROW_GAP.min(area.right().saturating_sub(x)),
                    );
                }
                prev_end = Some(rect.right());
            }
            if rect.is_empty() {
                continue;
            }
            let live = match look.reach {
                Some((y, height)) => Rect { y, height, ..rect },
                None => rect,
            };
            hits.place(live, item.id, super::Part::Body);
            match &form.paint {
                ItemPaint::Line { spans, press } => {
                    buf.set_line(rect.x, rect.y, &Line::from(spans.clone()), rect.width);
                    if let Some(a) = press {
                        hits.push(live, HitTarget::Button(Box::new(a.clone())));
                    }
                }
                ItemPaint::Draw(f) => f(rect, buf, hits),
                ItemPaint::Gone => {}
            }
        }
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(n: u16, ranks: &[u16]) -> BarItem<'static> {
        let mut forms = vec![Form {
            size: Size::Cells(n),
            rank: 0,
            paint: ItemPaint::Gone,
        }];
        // A placeholder paint: `pack` reads sizes only; mark it present.
        forms[0].paint = ItemPaint::Line {
            spans: Vec::new(),
            press: None,
        };
        for (k, r) in ranks.iter().enumerate() {
            let w = n.saturating_sub(u16::try_from(k + 1).unwrap_or(0) * 2);
            forms.push(if w == 0 || k + 1 == ranks.len() {
                Form::gone(*r)
            } else {
                Form {
                    size: Size::Cells(w),
                    rank: *r,
                    paint: ItemPaint::Line {
                        spans: Vec::new(),
                        press: None,
                    },
                }
            });
        }
        BarItem {
            id: NodeId(u64::from(n)),
            forms,
        }
    }

    fn rows(n: u16, fill: bool, gone_rank: Option<u16>) -> BarItem<'static> {
        let size = if fill {
            Size::Fill { min: n }
        } else {
            Size::Rows(n)
        };
        let mut forms = vec![Form::draw(size, 0, |_, _, _| {})];
        if let Some(r) = gone_rank {
            forms.push(Form::gone(r));
        }
        BarItem {
            id: NodeId(u64::from(n) + 1000),
            forms,
        }
    }

    fn xs(p: &Packed, s: usize) -> Vec<Option<(u16, u16)>> {
        p.slots[s]
            .iter()
            .map(|p| p.rect.map(|r| (r.x, r.width)))
            .collect()
    }

    fn ys(p: &Packed, s: usize) -> Vec<Option<(u16, u16)>> {
        p.slots[s]
            .iter()
            .map(|p| p.rect.map(|r| (r.y, r.height)))
            .collect()
    }

    const ROW: Rect = Rect {
        x: 0,
        y: 0,
        width: 60,
        height: 1,
    };

    #[test]
    fn a_row_packs_left_centre_and_right() {
        let start = [cells(5, &[]), cells(4, &[])];
        let mid = [cells(6, &[])];
        let end = [cells(3, &[])];
        let p = pack(BarEdge::Top, ROW, [&start, &mid, &end]);
        assert_eq!(xs(&p, 0), [Some((1, 5)), Some((9, 4))], "left, joined by 3");
        assert_eq!(xs(&p, 1), [Some((27, 6))], "centred: (60 - 6) / 2");
        assert_eq!(xs(&p, 2), [Some((56, 3))], "flush right, one cell margin");
    }

    #[test]
    fn adding_or_removing_an_entry_snaps() {
        let end = [cells(3, &[])];
        let one = [cells(5, &[])];
        let two = [cells(5, &[]), cells(7, &[])];
        let a = pack(BarEdge::Top, ROW, [&one, &[], &end]);
        let b = pack(BarEdge::Top, ROW, [&two, &[], &end]);
        assert_eq!(xs(&a, 2), xs(&b, 2), "the right slot does not move");
        assert_eq!(xs(&b, 0)[1], Some((9, 7)), "the new entry packs after");
        // An end entry added grows leftwards.
        let end2 = [cells(4, &[]), cells(3, &[])];
        let c = pack(BarEdge::Top, ROW, [&one, &[], &end2]);
        assert_eq!(xs(&c, 2), [Some((49, 4)), Some((56, 3))]);
    }

    #[test]
    fn mid_slides_into_the_gap_when_centring_crowds_a_side() {
        let start = [cells(30, &[])];
        let mid = [cells(10, &[])];
        let p = pack(BarEdge::Top, ROW, [&start, &mid, &[]]);
        let (x, _) = xs(&p, 1)[0].expect("mid drawn");
        assert!(x >= 1 + 30 + ROW_GAP, "never within a separator: {x}");
        assert!(x + 10 <= 59);
    }

    #[test]
    fn narrow_rows_yield_by_rank_then_mid_end_start() {
        // Equal ranks: mid yields before end before start.
        let start = [cells(10, &[5])];
        let mid = [cells(10, &[5])];
        let end = [cells(10, &[5])];
        let narrow = Rect { width: 30, ..ROW };
        let p = pack(BarEdge::Top, narrow, [&start, &mid, &end]);
        assert_eq!(xs(&p, 1), [None], "mid went first");
        assert!(xs(&p, 0)[0].is_some() && xs(&p, 2)[0].is_some());
        let tighter = Rect { width: 15, ..ROW };
        let p = pack(BarEdge::Top, tighter, [&start, &mid, &end]);
        assert_eq!(xs(&p, 2), [None], "then end");
        assert!(xs(&p, 0)[0].is_some(), "start stays longest");
        // A lower rank yields first whatever its slot.
        let start = [cells(10, &[1])];
        let p = pack(BarEdge::Top, narrow, [&start, &mid, &end]);
        assert_eq!(xs(&p, 0), [None]);
        assert!(xs(&p, 1)[0].is_some());
    }

    #[test]
    fn a_mid_slot_with_no_steps_left_collapses_whole_and_nothing_panics() {
        let start = [cells(10, &[])];
        let mid = [cells(10, &[])];
        let end = [cells(10, &[])];
        let p = pack(
            BarEdge::Top,
            Rect { width: 30, ..ROW },
            [&start, &mid, &end],
        );
        assert_eq!(xs(&p, 1), [None]);
        for w in 0..70u16 {
            let p = pack(BarEdge::Top, Rect { width: w, ..ROW }, [&start, &mid, &end]);
            for s in 0..3 {
                for r in p.slots[s]
                    .iter()
                    .filter_map(|p| p.rect)
                    .filter(|r| !r.is_empty())
                {
                    assert!(r.right() <= w, "w={w}: clipped inside the bar");
                }
            }
        }
    }

    #[test]
    fn a_column_packs_top_and_bottom_and_a_fill_takes_the_rest() {
        let area = Rect::new(0, 0, 17, 30);
        let top = [rows(1, false, None), rows(6, false, None)];
        let bottom = [rows(2, false, None)];
        let p = pack(BarEdge::Left, area, [&top, &[], &bottom]);
        assert_eq!(
            ys(&p, 0),
            [Some((0, 1)), Some((2, 6))],
            "one blank row between"
        );
        assert_eq!(ys(&p, 2), [Some((28, 2))], "on the bottom edge (F11)");
        let list = [rows(3, true, None)];
        let p = pack(BarEdge::Left, area, [&top[..1], &list, &bottom]);
        assert_eq!(ys(&p, 1), [Some((2, 25))], "the fill spans the gap");
    }

    #[test]
    fn a_short_column_drops_gaps_first_then_by_rank() {
        let top = [rows(1, false, None), rows(6, false, None)];
        let bottom = [rows(2, false, Some(4))];
        let p = pack(BarEdge::Left, Rect::new(0, 0, 17, 10), [&top, &[], &bottom]);
        assert!(!p.gaps, "gaps went");
        assert_eq!(ys(&p, 0), [Some((0, 1)), Some((1, 6))]);
        assert_eq!(ys(&p, 2), [Some((8, 2))]);
        let p = pack(BarEdge::Left, Rect::new(0, 0, 17, 8), [&top, &[], &bottom]);
        assert_eq!(ys(&p, 2), [None], "then the block");
        for h in 0..12 {
            let _ = pack(BarEdge::Left, Rect::new(0, 0, 17, h), [&top, &[], &bottom]);
        }
    }
}
