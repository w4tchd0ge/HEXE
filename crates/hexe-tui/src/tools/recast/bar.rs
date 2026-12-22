//! Recast's **action row** (`docs/ux/recast.md` §A; the 2026-12-21
//! redesign after feedback F1–F9: "the most important buttons are not the
//! ones which are the easiest to click"): one row over the panes, weighted
//! by use.
//!
//! ```text
//!   ▶ Cast ^Space      ‹  1 200   2 401  ›  POST ▾  redirects off  → Ritual        Group…  Cast Settings  + New
//! ```
//!
//! - **Cast** is the widest control and the only filled one, at the left
//!   edge; while a cast is in flight the same spot reads `↻ Cancel`.
//! - **The attempts** sit right beside it as cells (` 1 200 `, the shown
//!   one filled) between `‹` and `›` (older, newer): cause and effect are
//!   neighbours, and the old `3/3` position is said by the cells.
//! - `[ Follow redirect ]` appears beside Cast when a 3xx offers it;
//!   `[ Cast group ]` and the group chip only while the shown item is in a
//!   group.
//! - The method, `redirects on|off` and `→ Ritual` follow as plain text;
//!   the rare `Group…`, `Cast Settings` and `+ New` are muted at the right
//!   and give way first.
//!
//! Every control is the same [`Action`] as its key (rule 11: each is a
//! node action; nothing here has a chord of its own) and gives way as a
//! whole when the row is short; the attempts strip sheds its oldest cells
//! first and keeps the shown one; Cast never drops (§A.3).
//!
//! [`buttons`] are what Recast's tree builder (`tree.rs`) turns into the
//! `Toolbar` node's children, each button's give-way rank, weight and
//! shorter forms into its layout hint; the `Toolbar` role renderer
//! (`ui::roles::toolbar`) lays them out and draws them. Each is a node
//! region whose press is its gesture (`crate::dispatch::gesture`; a cast
//! spot swallows double and middle presses).

use super::group::{Chip, ChipTone};
use super::Recast;
use crate::action::{Action, CastSettingsCmd, GroupCmd};
#[cfg(test)]
use crate::hit::HitTarget;
use crate::ui::roles::toolbar::Weight;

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
    /// A cast spot (QA-1843): Cast / Cancel or `[ Cast group ]` /
    /// `[ Cancel ]`, which flip under the pointer (`dispatch::gesture`).
    pub spot: bool,
    /// How much room and ink it gets.
    pub weight: Weight,
    /// The text drawn when it is not `[ label ]` (the wide Cast block).
    pub text: Option<String>,
    /// The attempts strip goes here (between `‹` and `›`), not a button.
    pub attempts: bool,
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
            weight: Weight::Button,
            text: None,
            attempts: false,
        }
    }

    /// A frameless control: plain text ([`Weight::Flat`]) or muted
    /// ([`Weight::Quiet`]).
    fn bare(label: &str, action: Action, look: Look, drop: u8, weight: Weight) -> Self {
        Self {
            label: label.to_owned(),
            weight,
            right: weight == Weight::Quiet,
            ..Self::new(label, action, look, Some(drop), false)
        }
    }

    /// The wide cast block: `  ▶ Cast ^Space      `.
    fn wide(mut self, glyph: &str, word: &str, key: Option<&str>) -> Self {
        let body = match key {
            Some(k) => format!("{glyph} {word} {k}"),
            None => format!("{glyph} {word}"),
        };
        // Padded to the block's width, the label two cells in.
        let cells = usize::from(CAST_CELLS);
        let used = usize::from(crate::ui::width(&body)) + 2;
        self.text = Some(format!(
            "  {body}{}",
            " ".repeat(cells.saturating_sub(used).max(2))
        ));
        // Short of room the block loses its padding, then its key; it
        // never drops.
        self.shorter = vec![
            (rank::CAST_PAD, format!("  {body}  ")),
            (rank::CAST_KEY, format!("  {glyph} {word}  ")),
        ];
        self.weight = Weight::Wide;
        self
    }

    /// What the `Toolbar` role's layout places for it.
    #[cfg(test)]
    fn item(&self) -> crate::ui::roles::toolbar::Item {
        crate::ui::roles::toolbar::Item {
            label: self.text.clone().unwrap_or_else(|| self.label.clone()),
            drop: self.drop,
            shorter: self.shorter.clone(),
            right: self.right,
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
            weight: Weight::Button,
            text: None,
            attempts: false,
        }
    }
}

/// Cells of the cast block (the widest control of the row).
pub(crate) const CAST_CELLS: u16 = 20;

/// Give-way ranks (`recast.md` §A.3): the lowest goes first. The rare
/// trio at the right goes before anything of the loop.
pub(crate) mod rank {
    /// The chip's mode text.
    pub const CHIP_MODE: u8 = 10;
    /// The chip's `· 3 of 3`.
    pub const CHIP_POSITION: u8 = 20;
    /// The cast block's padding (its first shorter form).
    pub const CAST_PAD: u8 = 26;
    /// `Tab list` (while the page is not drawn: the way to the list).
    pub const TAB_LIST: u8 = 57;
    /// The cast block's key label (its last shorter form).
    pub const CAST_KEY: u8 = 64;
    /// `+ New`.
    pub const NEW: u8 = 40;
    /// `Cast Settings`.
    pub const SETTINGS: u8 = 50;
    /// `Group…`.
    pub const GROUP: u8 = 30;
    /// `→ Ritual`.
    pub const RITUAL: u8 = 52;
    /// `redirects on|off`.
    pub const REDIRECTS: u8 = 54;
    /// The method button (K1).
    pub const METHOD: u8 = 56;
    /// The attempts strip's older cells, one step each (the strip's
    /// shorter forms); the strip itself goes at [`ATTEMPTS`].
    pub const ATTEMPT_CELLS: u8 = 58;
    /// The chip's name (`group …`).
    pub const CHIP_NAME: u8 = 60;
    /// `‹` and `›`.
    pub const STEP: u8 = 62;
    /// `[ Follow redirect ]` (Q4).
    pub const FOLLOW: u8 = 66;
    /// The chip.
    pub const CHIP: u8 = 70;
    /// SCOPE-MAN's `scope not enforced` (kept longest after the casts).
    pub const NOT_ENFORCED: u8 = 75;
    /// The attempts strip (down to the shown attempt by then).
    pub const ATTEMPTS: u8 = 78;
    /// `[ Cast group ]`.
    pub const CAST_GROUP: u8 = 80;
}

/// The row's controls for `r`'s state, left to right; `enforced` is
/// `[scope] manual_enforcement` (off adds the muted `scope not enforced`,
/// a click opens Settings › Scope); `cast_key` and `cancel_key` are the
/// live labels the cast block names; `page` is whether the tab list's page
/// is drawn (else the row offers the way to it).
pub(crate) fn buttons(
    r: &Recast,
    enforced: bool,
    cast_key: Option<&str>,
    cancel_key: Option<&str>,
    page: bool,
) -> Vec<Button> {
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
            .at_spot()
            .wide("↻", "Cancel", cancel_key),
        ),
        Some(_) => out.push(
            Button::new("Cast", Action::CastRequest, Look::Default, None, false)
                .at_spot()
                .wide("▶", "Cast", cast_key),
        ),
        None => out.push(
            Button::new("Cast", Action::CastRequest, Look::Disabled, None, false)
                .wide("▶", "Cast", cast_key),
        ),
    }
    if let Some(tab) = shown {
        // Follow sits right beside Cast when a 3xx offers it.
        if super::settings::follow_offered(tab) {
            out.push(Button::new(
                "Follow redirect",
                Action::RecastFollowRedirect,
                Look::Plain,
                Some(rank::FOLLOW),
                false,
            ));
        }
        // Q3: `[ Cast group ]` and the chip, only for a group member.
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
        // The attempts, between older and newer.
        if !tab.history().is_empty() || tab.is_sending() {
            out.push(Button::bare(
                "‹",
                Action::RecastHistoryPrev,
                Look::Plain,
                rank::STEP,
                Weight::Flat,
            ));
            out.push(Button {
                attempts: true,
                ..Button::bare(
                    "attempts",
                    Action::RecastHistoryPrev,
                    Look::Plain,
                    rank::ATTEMPTS,
                    Weight::Flat,
                )
            });
            out.push(Button::bare(
                "›",
                Action::RecastHistoryNext,
                Look::Plain,
                rank::STEP,
                Weight::Flat,
            ));
        }
    }
    // K1: the request's method, a click opens the picker.
    if let Some(label) = r.method_button() {
        out.push(Button::bare(
            &label,
            Action::RecastMethodMenu,
            Look::Plain,
            rank::METHOD,
            Weight::Flat,
        ));
    }
    if let Some(tab) = shown {
        let on = crate::tools::cast_settings::follows(tab.options());
        out.push(Button::bare(
            if on { "redirects on" } else { "redirects off" },
            Action::CastSettings(CastSettingsCmd::FollowRedirects),
            Look::Plain,
            rank::REDIRECTS,
            Weight::Flat,
        ));
        out.push(Button::bare(
            "→ Ritual",
            Action::SendToRitual,
            Look::Plain,
            rank::RITUAL,
            Weight::Flat,
        ));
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
            weight: Weight::Button,
            text: None,
            attempts: false,
        });
    }
    out.push(Button::bare(
        "Group…",
        Action::RecastGroup(GroupCmd::Dialog),
        if shown.is_some() {
            Look::Plain
        } else {
            Look::Disabled
        },
        rank::GROUP,
        Weight::Quiet,
    ));
    let look = if r.settings_open() {
        Look::On
    } else {
        Look::Plain
    };
    out.push(Button::bare(
        "Cast Settings",
        Action::CastSettings(CastSettingsCmd::Toggle),
        look,
        rank::SETTINGS,
        Weight::Quiet,
    ));
    out.push(Button::bare(
        "+ New",
        Action::RecastNewTab,
        Look::Plain,
        rank::NEW,
        Weight::Quiet,
    ));
    if !page {
        out.push(Button::bare(
            "Tab list",
            Action::RecastList(crate::action::ListCmd::Focus),
            Look::Plain,
            rank::TAB_LIST,
            Weight::Quiet,
        ));
    }
    out
}

/// One kept button: where it starts (cells from the bar's left edge), its
/// index in the buttons and the label drawn (a chip's may be shorter).
#[cfg(test)]
pub(crate) type Placed = crate::ui::roles::toolbar::Placed;

/// Where each kept button starts in a bar `width_cells` wide (the
/// `Toolbar` role's layout, `ui::roles::toolbar::layout`).
#[cfg(test)]
pub(crate) fn layout(width_cells: u16, buttons: &[Button]) -> Vec<Placed> {
    let items: Vec<_> = buttons.iter().map(Button::item).collect();
    crate::ui::roles::toolbar::layout(width_cells, &items)
}

/// The hit region of a cast spot. `[ Cast ]` turns into `[ Cancel ]` in the
/// same spot on press (and `[ Cast group ]` too), so a double click would
/// cast and cancel at once (QA-1843). The spot is a label whose double and
/// middle presses are swallowed: the pointer counts a press on the flipped
/// label as the second of the same double click (`hit::same_spot`), so the
/// first press runs the key's action and the second does nothing; a later,
/// separate press acts as usual. The keys are unchanged. Tests compare
/// with it: the dispatcher builds the same target (`dispatch::gesture`).
#[cfg(test)]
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
    use crate::ui::width;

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
    /// position, then `Group…`, `+ New`, `Cast Settings`, the chip's name,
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
            if has(3) {
                assert!(has(5) && has(4), "Group… kept over New/Settings at {w}");
            }
            if has(5) {
                assert!(has(4), "New kept without Cast Settings at {w}");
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
        // 80 cells: the chip has shed its mode and position, then `Group…`.
        let at80: Vec<String> = layout(80, &b).into_iter().map(|p| p.2).collect();
        assert_eq!(
            at80,
            vec![
                "[ Cast ]",
                "[ Cast group ]",
                "group login flow ▾",
                "[ Cast Settings ]",
                "[ + New ]"
            ]
        );
        // 60 cells: the right group is gone first.
        assert!(layout(60, &b).iter().all(|(_, i, _)| *i < 5));
    }
}
