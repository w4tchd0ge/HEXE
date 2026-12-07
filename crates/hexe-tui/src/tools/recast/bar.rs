//! Recast's **action bar** (Q2/Q3, `docs/ux/recast.md` §A, lens shell
//! only): one row under the context line holding the verbs (mock 3):
//!
//! ```text
//! [ Cast ]  [ Cast group ]  group login flow · 3 of 3 · sequence, one connection ▾   [ Group… ]  [ Cast Settings ]  [ + New ]
//! ```
//!
//! `[ Cast ]` is the default button; `[ Cast group ]` and the group chip
//! show only while the shown item is in a group; `[ Group… ]`, `[ Cast
//! Settings ]` and `[ + New ]` are right-aligned. Every button is the same
//! [`Action`] as its key, records one hit region (hover lights it, as every
//! button) and gives way **from the right** as a whole when the row is
//! short; the chip first sheds its mode, then its position, then its name;
//! `[ Cast ]` never drops (§A.3).
//!
//! The layout is a pure function of the width and the buttons ([`layout`]);
//! each button carries a give-way rank and, the chip, shorter forms.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::group::{Chip, ChipTone};
use super::Recast;
use crate::action::{Action, CastSettingsCmd, GroupCmd};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::RenderCx;
use crate::ui::width;

/// Cells between two buttons (mock 3).
const GAP: u16 = 2;

/// How a button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// The default button (`button(false, true)`).
    Default,
    /// A plain button.
    Plain,
    /// A toggle that is on: bold and underlined.
    On,
    /// Nothing to act on (`text_disabled`); a click still explains why.
    Disabled,
    /// The group chip: label `text_muted`, values `text`, `▾` muted; its
    /// state in the tone's colour.
    Chip(ChipTone),
    /// A muted note, not a button (SCOPE-MAN's `scope not enforced`); a
    /// click still runs its action.
    Note,
}

/// One button of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Button {
    /// `[ Cast ]`.
    pub label: String,
    /// What a click runs (the same action as the key).
    pub action: Action,
    /// How it is drawn.
    pub look: Look,
    /// Give-way rank: the lowest goes first; `None` never drops.
    pub drop: Option<u8>,
    /// Shorter forms, each with its give-way rank (the chip's).
    pub shorter: Vec<(u8, String)>,
    /// Right-aligned.
    pub right: bool,
    /// A cast spot (QA-1843): `[ Cast ]`/`[ Cancel ]` or `[ Cast group ]`/
    /// `[ Cancel ]`, which flip under the pointer ([`spot_hit`]).
    pub spot: bool,
}

impl Button {
    fn new(label: &str, action: Action, look: Look, drop: Option<u8>, right: bool) -> Self {
        Self {
            label: format!("[ {label} ]"),
            action,
            look,
            drop,
            shorter: Vec::new(),
            right,
            spot: false,
        }
    }

    fn at_spot(mut self) -> Self {
        self.spot = true;
        self
    }

    /// The group chip (§B.3): full label, then without the mode, without
    /// the position, with the name cut.
    fn chip(chip: &Chip) -> Self {
        let [full, no_mode, no_pos, no_name] = chip.labels();
        Self {
            label: full,
            action: Action::RecastGroup(GroupCmd::ModeMenu),
            look: Look::Chip(chip.tone),
            drop: Some(rank::CHIP),
            shorter: vec![
                (rank::CHIP_MODE, no_mode),
                (rank::CHIP_POSITION, no_pos),
                (rank::CHIP_NAME, no_name),
            ],
            right: false,
            spot: false,
        }
    }
}

/// Give-way ranks (`recast.md` §A.3): the lowest goes first.
mod rank {
    /// The chip's mode text.
    pub(super) const CHIP_MODE: u8 = 10;
    /// The chip's `· 3 of 3`.
    pub(super) const CHIP_POSITION: u8 = 20;
    /// `[ + New ]`.
    pub(super) const NEW: u8 = 30;
    /// `[ Cast Settings ]`.
    pub(super) const SETTINGS: u8 = 40;
    /// `[ Follow redirect ]` (Q4).
    pub(super) const FOLLOW: u8 = 45;
    /// `[ Group… ]`.
    pub(super) const GROUP: u8 = 50;
    /// The chip's name (`group …`).
    pub(super) const CHIP_NAME: u8 = 60;
    /// The chip.
    pub(super) const CHIP: u8 = 70;
    /// `[ Cast group ]`.
    pub(super) const CAST_GROUP: u8 = 80;
    /// SCOPE-MAN's `scope not enforced` (kept longest after the casts).
    pub(super) const NOT_ENFORCED: u8 = 75;
}

/// The bar's buttons for `r`'s state, left to right; `enforced` is
/// `[scope] manual_enforcement` (off adds the muted `scope not enforced`
/// after the casts, a click opens Settings › Scope).
pub(crate) fn buttons(r: &Recast, enforced: bool) -> Vec<Button> {
    let mut out = Vec::new();
    let shown = r.active_ui().map(|(t, _)| t);
    match shown {
        Some(tab) if tab.is_sending() => out.push(
            Button::new(
                "Cancel",
                Action::RecastCancelSend,
                Look::Default,
                None,
                false,
            )
            .at_spot(),
        ),
        Some(_) => {
            out.push(Button::new("Cast", Action::CastRequest, Look::Default, None, false).at_spot())
        }
        None => out.push(Button::new(
            "Cast",
            Action::CastRequest,
            Look::Disabled,
            None,
            false,
        )),
    }
    // Q3: `[ Cast group ]` and the chip, only for a group member.
    if let Some(tab) = shown {
        if let Some(g) = r.set.group_of(tab.id()) {
            let casting = g
                .members()
                .iter()
                .any(|m| r.set.tab(m.tab).is_some_and(|t| t.is_sending()));
            let label = if casting {
                "Cancel".to_owned()
            } else if g.mode() == hexe_core::recast::GroupMode::AtOnce {
                format!("Cast group · at once · {}", g.members().len())
            } else {
                "Cast group".to_owned()
            };
            let action = if casting {
                Action::RecastCancelSend
            } else {
                Action::RecastGroup(GroupCmd::Cast)
            };
            out.push(
                Button::new(&label, action, Look::Plain, Some(rank::CAST_GROUP), false).at_spot(),
            );
            if let Some(chip) = super::group::chip(&r.set, tab) {
                out.push(Button::chip(&chip));
            }
        }
        if super::settings::follow_offered(tab) {
            out.push(Button::new(
                "Follow redirect",
                Action::RecastFollowRedirect,
                Look::Plain,
                Some(rank::FOLLOW),
                false,
            ));
        }
    }
    if !enforced {
        out.push(Button {
            label: crate::scope_gate::NOT_ENFORCED.to_owned(),
            action: Action::Settings(crate::tools::settings::actions::SettingsCmd::GoSection(
                crate::config::schema::SectionId::Scope,
            )),
            look: Look::Note,
            drop: Some(rank::NOT_ENFORCED),
            shorter: Vec::new(),
            right: false,
            spot: false,
        });
    }
    out.push(Button::new(
        "Group…",
        Action::RecastGroup(GroupCmd::Dialog),
        if shown.is_some() {
            Look::Plain
        } else {
            Look::Disabled
        },
        Some(rank::GROUP),
        true,
    ));
    let look = if r.settings_open() {
        Look::On
    } else {
        Look::Plain
    };
    out.push(Button::new(
        "Cast Settings",
        Action::CastSettings(CastSettingsCmd::Toggle),
        look,
        Some(rank::SETTINGS),
        true,
    ));
    out.push(Button::new(
        "+ New",
        Action::RecastNewTab,
        Look::Plain,
        Some(rank::NEW),
        true,
    ));
    out
}

/// One kept button: where it starts (cells from the bar's left edge), its
/// index in the buttons and the label drawn (a chip's may be shorter).
pub(crate) type Placed = (u16, usize, String);

/// Where each kept button starts in a bar `width_cells` wide: by rank, a
/// button sheds a shorter form or drops until the row fits (left ones from
/// one cell in, right ones ending one cell from the right edge, at least
/// [`GAP`] between the two groups). Pure; never cuts a button.
pub(crate) fn layout(width_cells: u16, buttons: &[Button]) -> Vec<Placed> {
    // Per button: its current label (None = dropped) and the next shorter
    // form it can take.
    let mut labels: Vec<Option<String>> = buttons.iter().map(|b| Some(b.label.clone())).collect();
    let mut step: Vec<usize> = vec![0; buttons.len()];
    let need = |labels: &[Option<String>]| -> u32 {
        let (mut left, mut right) = (0u32, 0u32);
        let (mut nl, mut nr) = (0u32, 0u32);
        for (b, l) in buttons.iter().zip(labels) {
            let Some(l) = l else { continue };
            let w = u32::from(width(l));
            if b.right {
                right += w;
                nr += 1;
            } else {
                left += w;
                nl += 1;
            }
        }
        let gaps = u32::from(GAP) * (nl.saturating_sub(1) + nr.saturating_sub(1));
        let between = if nl > 0 && nr > 0 { u32::from(GAP) } else { 0 };
        // One cell in from each edge.
        left + right + gaps + between + 2
    };
    while need(&labels) > u32::from(width_cells) {
        // The cheapest next step: a shorter form, else a drop.
        let victim = buttons
            .iter()
            .enumerate()
            .filter(|(i, _)| labels.get(*i).is_some_and(Option::is_some))
            .filter_map(|(i, b)| {
                let k = step.get(i).copied().unwrap_or(0);
                match b.shorter.get(k) {
                    Some((r, _)) if b.drop.is_none_or(|d| *r < d) => Some((*r, i, true)),
                    _ => b.drop.map(|d| (d, i, false)),
                }
            })
            .min();
        let Some((_, i, shorten)) = victim else {
            break;
        };
        if shorten {
            let k = step.get(i).copied().unwrap_or(0);
            if let (Some(slot), Some((_, l))) = (labels.get_mut(i), buttons[i].shorter.get(k)) {
                *slot = Some(l.clone());
            }
            if let Some(s) = step.get_mut(i) {
                *s += 1;
            }
        } else if let Some(slot) = labels.get_mut(i) {
            *slot = None;
        }
    }
    let mut out = Vec::with_capacity(buttons.len());
    let mut x = 1u16;
    for (i, b) in buttons.iter().enumerate() {
        let Some(Some(l)) = labels.get(i).filter(|_| !b.right) else {
            continue;
        };
        out.push((x, i, l.clone()));
        x = x.saturating_add(width(l)).saturating_add(GAP);
    }
    let mut rx = width_cells.saturating_sub(1);
    let mut right: Vec<Placed> = Vec::new();
    for (i, b) in buttons.iter().enumerate().rev() {
        let Some(Some(l)) = labels.get(i).filter(|_| b.right) else {
            continue;
        };
        rx = rx.saturating_sub(width(l));
        right.push((rx, i, l.clone()));
        rx = rx.saturating_sub(GAP);
    }
    right.reverse();
    out.extend(right);
    out
}

/// The chip's spans: `group` and punctuation muted, values `text`, the
/// state in its tone, `▾` muted (brief §7).
fn chip_spans(label: &str, tone: ChipTone, theme: &Theme) -> Line<'static> {
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let state = match tone {
        ChipTone::Normal => text,
        ChipTone::Casting => Style::default().fg(theme.accent),
        ChipTone::Danger => Style::default().fg(theme.danger),
        ChipTone::Warn => Style::default().fg(theme.warn),
    };
    let body = label.strip_suffix(" ▾").unwrap_or(label);
    let mut spans = Vec::new();
    for (k, part) in body.split(" · ").enumerate() {
        if k > 0 {
            spans.push(Span::styled(" · ", muted));
        }
        match k {
            0 => match part.strip_prefix("group ") {
                Some(name) => {
                    spans.push(Span::styled("group ", muted));
                    spans.push(Span::styled(name.to_owned(), text));
                }
                None => spans.push(Span::styled(part.to_owned(), text)),
            },
            1 => spans.push(Span::styled(part.to_owned(), text)),
            _ => spans.push(Span::styled(part.to_owned(), state)),
        }
    }
    spans.push(Span::styled(" ▾", muted));
    Line::from(spans)
}

/// Draws the bar into the one-row `area` and records its hit regions.
pub(crate) fn render(r: &Recast, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let theme = cx.theme;
    let row = Rect { height: 1, ..area };
    frame.render_widget(Block::default().style(theme.base()), row);
    let buttons = buttons(r, cx.scope_enforced);
    for (x, i, label) in layout(row.width, &buttons) {
        let Some(b) = buttons.get(i) else { continue };
        let w = width(&label).min(row.width.saturating_sub(x));
        if w == 0 {
            continue;
        }
        let rect = Rect::new(row.x.saturating_add(x), row.y, w, 1);
        let line = match b.look {
            Look::Chip(tone) => chip_spans(&label, tone, theme),
            look => {
                let style = match look {
                    Look::Default => theme.button(false, true),
                    Look::On => theme
                        .button(false, false)
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    Look::Disabled => Style::default().fg(theme.text_disabled),
                    Look::Note => theme.muted(),
                    _ => theme.button(false, false),
                };
                Line::from(Span::styled(label.clone(), style))
            }
        };
        frame.render_widget(Paragraph::new(line), rect);
        let target = if b.spot {
            spot_hit(&b.action)
        } else {
            HitTarget::Button(Box::new(b.action.clone()))
        };
        hits.push(rect, target);
    }
}

/// The hit region of a cast spot. `[ Cast ]` turns into `[ Cancel ]` in the
/// same spot on press (and `[ Cast group ]` too), so a double click would
/// cast and cancel at once (QA-1843). The spot is a label whose double and
/// middle presses are swallowed: the pointer counts a press on the flipped
/// label as the second of the same double click (`hit::same_spot`), so the
/// first press runs the key's action and the second does nothing; a later,
/// separate press acts as usual. The keys are unchanged.
pub(crate) fn spot_hit(action: &Action) -> HitTarget {
    let swallow = Box::new(Action::RecastGroup(GroupCmd::Press(
        crate::action::DialogPress::Swallow,
    )));
    HitTarget::Label {
        press: Box::new(action.clone()),
        double: swallow.clone(),
        middle: swallow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> Vec<Button> {
        vec![
            Button::new("Cast", Action::CastRequest, Look::Default, None, false),
            Button::new(
                "Cast Settings",
                Action::CastSettings(CastSettingsCmd::Toggle),
                Look::Plain,
                Some(rank::SETTINGS),
                true,
            ),
            Button::new(
                "+ New",
                Action::RecastNewTab,
                Look::Plain,
                Some(rank::NEW),
                true,
            ),
        ]
    }

    /// Mock 3's bar: every control, in its order.
    fn grouped() -> Vec<Button> {
        let chip = Chip {
            name: "login flow".into(),
            position: "3 of 3".into(),
            state: "sequence, one connection".into(),
            tone: ChipTone::Normal,
        };
        vec![
            Button::new("Cast", Action::CastRequest, Look::Default, None, false),
            Button::new(
                "Cast group",
                Action::RecastGroup(GroupCmd::Cast),
                Look::Plain,
                Some(rank::CAST_GROUP),
                false,
            ),
            Button::chip(&chip),
            Button::new(
                "Group…",
                Action::RecastGroup(GroupCmd::Dialog),
                Look::Plain,
                Some(rank::GROUP),
                true,
            ),
            Button::new(
                "Cast Settings",
                Action::CastSettings(CastSettingsCmd::Toggle),
                Look::Plain,
                Some(rank::SETTINGS),
                true,
            ),
            Button::new(
                "+ New",
                Action::RecastNewTab,
                Look::Plain,
                Some(rank::NEW),
                true,
            ),
        ]
    }

    fn check(b: &[Button], w: u16) -> Vec<Placed> {
        let placed = layout(w, b);
        assert!(
            placed.iter().any(|(_, i, _)| *i == 0),
            "[ Cast ] dropped at {w}"
        );
        let mut spans: Vec<(u16, u16)> =
            placed.iter().map(|(x, _, l)| (*x, x + width(l))).collect();
        spans.sort_unstable();
        for pair in spans.windows(2) {
            assert!(pair[0].1 < pair[1].0, "overlap at {w}: {spans:?}");
        }
        if w >= 10 {
            assert!(spans.iter().all(|&(_, e)| e <= w), "past the edge at {w}");
        }
        placed
    }

    #[test]
    fn buttons_give_way_from_the_right_and_cast_never_drops() {
        let b = bar();
        for w in 0..=220u16 {
            let placed = check(&b, w);
            // `+ New` goes before `Cast Settings`.
            let has = |i: usize| placed.iter().any(|(_, j, _)| *j == i);
            if has(2) {
                assert!(has(1), "New kept without Cast Settings at {w}");
            }
        }
        assert_eq!(layout(60, &b).len(), 3, "all fit at 60");
        assert_eq!(layout(30, &b).len(), 2);
        assert_eq!(layout(12, &b).len(), 1);
    }

    #[test]
    fn right_buttons_end_one_cell_from_the_edge() {
        let b = bar();
        let placed = layout(80, &b);
        let (x, _, l) = placed.last().cloned().unwrap_or_default();
        assert_eq!(x + width(&l), 79);
        assert_eq!(placed.first().map(|p| p.0), Some(1));
    }

    /// §A.3 with a group, 60..200 cells: the chip sheds its mode, then its
    /// position, then `+ New`, `Cast Settings`, `Group…`, the chip's name,
    /// the chip, and `[ Cast group ]` last; whole buttons only.
    #[test]
    fn the_grouped_bar_gives_way_in_the_spec_order() {
        let b = grouped();
        let mut last = usize::MAX;
        for w in (0..=200u16).rev() {
            let placed = check(&b, w);
            let has = |i: usize| placed.iter().any(|(_, j, _)| *j == i);
            let chip = placed.iter().find(|(_, i, _)| *i == 2).map(|p| p.2.clone());
            // Monotone: a narrower bar never shows more.
            let shown: usize = placed.iter().map(|(_, _, l)| usize::from(width(l))).sum();
            assert!(shown <= last, "grew at {w}");
            last = shown;
            if has(5) {
                assert!(has(4) && has(3), "New kept over Settings/Group… at {w}");
            }
            if has(4) {
                assert!(has(3), "Cast Settings kept without Group… at {w}");
            }
            if has(3) || has(4) || has(5) {
                // The chip keeps its name while any right button is there.
                assert!(
                    chip.as_deref().is_some_and(|c| c.contains("login flow")),
                    "chip lost its name before the right buttons at {w}: {chip:?}"
                );
            }
            if has(2) {
                assert!(has(1), "chip kept without Cast group at {w}");
            }
            if chip.as_deref().is_some_and(|c| c.contains("sequence")) {
                assert!(has(5), "+ New dropped before the chip's mode at {w}");
            }
        }
        // Mock 3 at 142 cells of Recast area (160 − the rail): everything.
        let full = layout(142, &b);
        assert_eq!(full.len(), 6);
        assert!(full
            .iter()
            .any(|(_, _, l)| l == "group login flow · 3 of 3 · sequence, one connection ▾"));
        // 80 cells: the chip has shed its mode and position, then `+ New`.
        let at80: Vec<String> = layout(80, &b).into_iter().map(|p| p.2).collect();
        assert_eq!(
            at80,
            vec![
                "[ Cast ]",
                "[ Cast group ]",
                "group login flow ▾",
                "[ Group… ]",
                "[ Cast Settings ]"
            ]
        );
        // 60 cells: the right group is gone first.
        assert!(layout(60, &b).iter().all(|(_, i, _)| *i < 5));
    }
}
