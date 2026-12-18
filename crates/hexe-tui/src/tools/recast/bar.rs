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
//! ST2: [`buttons`] are what Recast's tree builder (`tree.rs`) turns into
//! the `Toolbar` node's children, each button's give-way rank and shorter
//! forms into its layout hint; the `Toolbar` role renderer
//! (`ui::roles::toolbar`) lays them out and draws them. ST3: each button
//! is a node region whose press is its gesture (`crate::dispatch::gesture`;
//! a cast spot swallows double and middle presses).

use super::group::{Chip, ChipTone};
use super::Recast;
use crate::action::{Action, CastSettingsCmd, GroupCmd};
#[cfg(test)]
use crate::hit::HitTarget;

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
    /// `[ Cancel ]`, which flip under the pointer (`dispatch::gesture`).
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

    /// What the `Toolbar` role's layout places for it.
    #[cfg(test)]
    fn item(&self) -> crate::ui::roles::toolbar::Item {
        crate::ui::roles::toolbar::Item {
            label: self.label.clone(),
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
        }
    }
}

/// Give-way ranks (`recast.md` §A.3): the lowest goes first.
mod rank {
    /// The chip's mode text.
    pub(super) const CHIP_MODE: u8 = 10;
    /// The chip's `· 3 of 3`.
    pub(super) const CHIP_POSITION: u8 = 20;
    /// The method button (K1): the first whole button to go.
    pub(super) const METHOD: u8 = 25;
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
    // K1: the request's method, a click opens the picker.
    if let Some(label) = r.method_button() {
        out.push(Button::new(
            &label,
            Action::RecastMethodMenu,
            Look::Plain,
            Some(rank::METHOD),
            false,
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
