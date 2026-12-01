//! Decks (`shell.md` §1, G1 review): one pane slot of a [`PaneSet`] that
//! shows one of several panes, with every member's title in the slot's
//! top border as a click target (` Request · 69 B │ Response · 200 `; the
//! shown one in the pane title style, the others `text_muted`).
//!
//! Focus order does not change: Tab still visits every pane, and the slot
//! shows the focused member, else the member focused last
//! ([`PaneSet::shown_in`]). A tool uses a deck instead of stacking when a
//! stacked pane would get fewer than [`MIN_CONTENT_ROWS`] content rows
//! ([`too_short`]). Hidden members get an empty rectangle at the slot's
//! corner ([`member_rects`]), so nothing hit-tests or draws there.
//!
//! Target uses it first (`target.md` §2); Proxy (B7) and Oracle (K6)
//! adopt it in their own items.

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};

use super::{PaneBlock, PaneSet, FOCUS_MARKER};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::proxy::columns;

/// Fewest content rows a stacked pane may get before panes become a deck.
pub const MIN_CONTENT_ROWS: u16 = 4;

/// Between member titles in the top border.
const SEPARATOR: &str = " │ ";

/// True if stacking `n` bordered panes in `height` rows would leave one of
/// them with fewer than [`MIN_CONTENT_ROWS`] content rows.
pub fn too_short(height: u16, n: u16) -> bool {
    n > 0 && height / n < MIN_CONTENT_ROWS + 2
}

/// One slot of a layout: where it is and the panes it holds, in focus
/// order (one member: a plain pane).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The slot's rectangle.
    pub rect: Rect,
    /// Its panes, by index in the [`PaneSet`].
    pub members: Vec<usize>,
}

impl Slot {
    /// A slot holding one pane.
    pub fn single(rect: Rect, pane: usize) -> Self {
        Self {
            rect,
            members: vec![pane],
        }
    }

    /// A deck of `members`.
    pub fn deck(rect: Rect, members: &[usize]) -> Self {
        Self {
            rect,
            members: members.to_vec(),
        }
    }

    /// True if the slot holds more than one pane.
    pub fn is_deck(&self) -> bool {
        self.members.len() > 1
    }
}

/// Per-pane rectangles for `slots` (`n` panes): the shown member of each
/// slot gets the slot, hidden members an empty rectangle at its corner.
/// Panes in no slot get an empty rectangle at the origin.
pub fn member_rects(panes: &PaneSet, slots: &[Slot], n: usize) -> Vec<Rect> {
    let mut rects = vec![Rect::default(); n];
    for slot in slots {
        let shown = panes.shown_in(&slot.members);
        for &m in &slot.members {
            if let Some(r) = rects.get_mut(m) {
                *r = if m == shown {
                    slot.rect
                } else {
                    Rect::new(slot.rect.x, slot.rect.y, 0, 0)
                };
            }
        }
    }
    rects
}

/// A member's title in two lengths: `full` (`Request · 69 B`) and `short`
/// (`Request`), used when the full ones do not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title {
    /// The pane.
    pub pane: usize,
    /// Its full title.
    pub full: String,
    /// Its bare name.
    pub short: String,
}

/// The texts to draw: every title full; else the shown one full and the
/// others short; else all short (the border cuts what is left).
fn pick(titles: &[Title], shown: usize, room: usize) -> Vec<String> {
    let width = |v: &[String]| -> usize {
        v.iter().map(|s| columns::cells(s)).sum::<usize>()
            + columns::cells(SEPARATOR) * v.len().saturating_sub(1)
    };
    let full: Vec<String> = titles.iter().map(|t| t.full.clone()).collect();
    if width(&full) <= room {
        return full;
    }
    let mixed: Vec<String> = titles
        .iter()
        .map(|t| {
            if t.pane == shown {
                t.full.clone()
            } else {
                t.short.clone()
            }
        })
        .collect();
    if width(&mixed) <= room {
        return mixed;
    }
    titles.iter().map(|t| t.short.clone()).collect()
}

/// The slot's block: the pane border (thick while `focused`) with every
/// member title in the top border. Each title is recorded as a button
/// running `action(pane)`, which shows and focuses that pane.
pub fn block(
    titles: &[Title],
    shown: usize,
    focused: bool,
    rect: Rect,
    hits: &mut HitMap,
    theme: &Theme,
    action: impl Fn(usize) -> Action,
) -> PaneBlock<'static> {
    // The focus marker goes on the shown title, never before another.
    let marker = if focused { FOCUS_MARKER } else { "" };
    let lead = " ".to_owned();
    // Corner, lead, marker, titles, a trailing space, corner.
    let room = usize::from(rect.width)
        .saturating_sub(3)
        .saturating_sub(columns::cells(&lead) + columns::cells(marker));
    let texts: Vec<String> = pick(titles, shown, room)
        .into_iter()
        .zip(titles)
        .map(|(text, t)| {
            if t.pane == shown {
                format!("{marker}{text}")
            } else {
                text
            }
        })
        .collect();
    let sep = Style::default().fg(theme.text_muted);
    let mut spans = vec![Span::styled(lead.clone(), theme.accented())];
    let end = rect.x.saturating_add(rect.width.saturating_sub(1));
    let mut x = rect
        .x
        .saturating_add(1)
        .saturating_add(u16::try_from(columns::cells(&lead)).unwrap_or(0));
    for (i, (t, text)) in titles.iter().zip(&texts).enumerate() {
        if i > 0 {
            spans.push(Span::styled(SEPARATOR, sep));
            x = x.saturating_add(u16::try_from(columns::cells(SEPARATOR)).unwrap_or(0));
        }
        let style = match (t.pane == shown, focused) {
            (true, true) => theme.accented(),
            (true, false) => Style::default().fg(theme.text),
            (false, _) => theme.muted(),
        };
        spans.push(Span::styled(text.clone(), style));
        let w = u16::try_from(columns::cells(text)).unwrap_or(u16::MAX);
        let visible = w.min(end.saturating_sub(x));
        if visible > 0 && rect.height > 0 {
            hits.push(
                Rect::new(x, rect.y, visible, 1),
                HitTarget::Button(Box::new(action(t.pane))),
            );
        }
        x = x.saturating_add(w);
    }
    spans.push(Span::styled(" ", theme.muted()));
    let (border_type, border_style) = if focused {
        (BorderType::Thick, Style::default().fg(theme.border_focus))
    } else {
        (BorderType::Plain, Style::default().fg(theme.border))
    };
    // Lens shell (U1, shell.md L5): the titles sit in the header rule, one
    // rule cell in, exactly where the classic border puts them; drawn at
    // render time so a title that does not fit ends in `…`.
    if theme.shell.is_lens() {
        let glyph = if focused {
            crate::shell::RULE_FOCUS
        } else {
            crate::shell::RULE
        };
        spans.insert(0, Span::styled(glyph, border_style));
        let lead = crate::ui::width(glyph)
            .saturating_add(crate::ui::width(&lead))
            .saturating_add(crate::ui::width(marker));
        let block = Block::default()
            .borders(Borders::TOP)
            .border_type(border_type)
            .border_style(border_style)
            .style(theme.base());
        return PaneBlock::rule(block, Line::from(spans), lead);
    }
    Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .title(Line::from(spans))
        .style(theme.base())
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Context;
    use crate::tools::tab::TabId;
    use crate::tools::{PaneSpec, Split};

    const SPECS: &[PaneSpec] = &[
        PaneSpec {
            title: "A",
            context: Context::List,
            empty: &[],
            hints: &[],
        },
        PaneSpec {
            title: "B",
            context: Context::List,
            empty: &[],
            hints: &[],
        },
        PaneSpec {
            title: "C",
            context: Context::List,
            empty: &[],
            hints: &[],
        },
    ];

    #[test]
    fn a_deck_shows_the_focused_member_else_the_last_one() {
        let mut p = PaneSet::new(SPECS, Split::Rows(&[50, 50]));
        let deck = [1, 2];
        assert_eq!(p.shown_in(&deck), 1, "never focused: the first");
        p.set_focus(2);
        assert_eq!(p.shown_in(&deck), 2);
        p.set_focus(0);
        assert_eq!(p.shown_in(&deck), 2, "the last focused member");
        p.focus_next();
        assert_eq!(p.shown_in(&deck), 1, "Tab visits every member");
        let slots = [
            Slot::single(Rect::new(0, 0, 10, 5), 0),
            Slot::deck(Rect::new(0, 5, 10, 5), &deck),
        ];
        let r = member_rects(&p, &slots, 3);
        assert_eq!(r[1], Rect::new(0, 5, 10, 5));
        assert_eq!(r[2].area(), 0, "hidden");
    }

    #[test]
    fn stacking_needs_four_content_rows_each() {
        assert!(!too_short(12, 2), "6 rows: 4 inside the border");
        assert!(too_short(11, 2));
        assert!(too_short(7, 2));
        assert!(!too_short(0, 0));
    }

    #[test]
    fn titles_shrink_to_fit_and_are_buttons() {
        let titles = [
            Title {
                pane: 1,
                full: "Request · 69 B".into(),
                short: "Request".into(),
            },
            Title {
                pane: 2,
                full: "Response · 200 · 89 B".into(),
                short: "Response".into(),
            },
        ];
        assert_eq!(
            pick(&titles, 1, 80),
            ["Request · 69 B", "Response · 200 · 89 B"]
        );
        assert_eq!(pick(&titles, 1, 30), ["Request · 69 B", "Response"]);
        assert_eq!(pick(&titles, 1, 10), ["Request", "Response"]);
        let mut hits = HitMap::default();
        let theme = Theme::default();
        let _ = block(
            &titles,
            1,
            false,
            Rect::new(0, 0, 40, 6),
            &mut hits,
            &theme,
            |i| Action::SelectTab(TabId(i as u32)),
        );
        // ` Request · 69 B │ Response…`: the corner, a space, then titles.
        assert_eq!(
            hits.hit(2, 0),
            Some(&HitTarget::Button(Box::new(Action::SelectTab(TabId(1)))))
        );
        let resp = 2 + 14 + 3;
        assert_eq!(
            hits.hit(resp, 0),
            Some(&HitTarget::Button(Box::new(Action::SelectTab(TabId(2)))))
        );
        assert_eq!(hits.hit(resp - 2, 0), None, "the separator is inert");
    }
}
