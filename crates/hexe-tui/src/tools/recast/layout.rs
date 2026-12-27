//! The Recast layout choice (playtest E3, `docs/ux/recast.md` §2.1): how
//! the request and response panes share the Recast area.
//!
//! `[ui] recast_layout` picks one of four layouts:
//!
//! | layout | under 80 cells | from 80 cells |
//! |---|---|---|
//! | `auto` (default) | request above response; under 24 rows one at a time | request │ response |
//! | `side` | request │ response | request │ response |
//! | `stacked` | request above response | request above response |
//! | `single` | one at a time | one at a time |
//!
//! One at a time (PT042-A P14) the rule switches between them
//! ([`crate::ui::roles::message::pair`]); a cast shows the response.
//!
//! Request │ response stays the default (a recorded user decision); `auto`
//! is the behaviour before E3. The one request/response divider (the `│`
//! side by side, the response's rule stacked) is boundary 0 of Recast's
//! `PaneSet`, moved by a drag, by Resize panes or by the grow/shrink keys;
//! its share is the first number of `[layout.recast] ratio` in every
//! layout. A turn ([`crate::action::Action::SplitToggle`], Resize panes'
//! turn) picks the other fixed layout ([`RecastLayout::turned`]), so the
//! choice lives in one key and `[layout.recast] orientation` is no longer
//! read or written.

use ratatui::layout::Rect;

use crate::action::Action;
use crate::shell::quick_menu::ShellCmd;
use crate::tools::STACK_BELOW;
use crate::ui::roles::message::pair;

/// `[ui] recast_layout`: how the request and response panes share Recast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RecastLayout {
    /// By width: side by side from [`STACK_BELOW`] cells, stacked under.
    #[default]
    Auto,
    /// Request │ response at every width.
    Side,
    /// Request above response at every width.
    Stacked,
    /// One of them at a time, at every size.
    Single,
}

/// The accepted `[ui] recast_layout` spellings, for messages.
pub const LAYOUT_VALUES: &str = r#""auto", "side", "stacked" or "single""#;

impl RecastLayout {
    /// Every layout, in the order [`Self::next`] walks them.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Side, Self::Stacked, Self::Single];

    /// Parses a `[ui] recast_layout` value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "side" => Some(Self::Side),
            "stacked" => Some(Self::Stacked),
            "single" => Some(Self::Single),
            _ => None,
        }
    }

    /// The config value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Side => "side",
            Self::Stacked => "stacked",
            Self::Single => "single",
        }
    }

    /// The words a toast and the tree use.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto (by size)",
            Self::Side => "side by side",
            Self::Stacked => "stacked",
            Self::Single => "one at a time",
        }
    }

    /// The layout after this one (auto → side → stacked → single →
    /// auto).
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Side,
            Self::Side => Self::Stacked,
            Self::Stacked => Self::Single,
            Self::Single => Self::Auto,
        }
    }

    /// True when the panes stack in a Recast area `width` cells wide.
    pub fn stacks_at(self, width: u16) -> bool {
        match self {
            Self::Auto => width < STACK_BELOW,
            Self::Side => false,
            Self::Stacked | Self::Single => true,
        }
    }

    /// True when only one of the two is shown in `area`.
    pub fn one_in(self, area: Rect) -> bool {
        match self {
            Self::Auto => pair::one_fits(area.width >= STACK_BELOW, area.height),
            Self::Side | Self::Stacked => false,
            Self::Single => true,
        }
    }

    /// What a turn picks while the panes are drawn `stacked` (or not):
    /// the fixed layout of the other arrangement.
    pub fn turned(stacked: bool) -> Self {
        if stacked {
            Self::Side
        } else {
            Self::Stacked
        }
    }

    /// The shell command that sets it (`recast.layout_*`).
    pub fn command(self) -> ShellCmd {
        ShellCmd::RecastLayout(Some(self))
    }

    /// The action that sets it (`recast.layout_*`).
    pub fn action(self) -> Action {
        Action::Shell(self.command())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_parse_and_walk() {
        for l in RecastLayout::ALL {
            assert_eq!(RecastLayout::parse(l.as_str()), Some(l));
        }
        assert_eq!(RecastLayout::parse("bottom"), None);
        assert_eq!(RecastLayout::parse("Side"), None);
        assert_eq!(RecastLayout::parse(""), None);
        assert_eq!(RecastLayout::Auto.next(), RecastLayout::Side);
        assert_eq!(RecastLayout::Side.next(), RecastLayout::Stacked);
        assert_eq!(RecastLayout::Stacked.next(), RecastLayout::Single);
        assert_eq!(RecastLayout::Single.next(), RecastLayout::Auto);
        assert_eq!(RecastLayout::default(), RecastLayout::Auto);
    }

    #[test]
    fn auto_is_todays_width_rule() {
        assert!(RecastLayout::Auto.stacks_at(STACK_BELOW - 1));
        assert!(!RecastLayout::Auto.stacks_at(STACK_BELOW));
        for w in [0, 40, 79, 80, 200] {
            assert!(!RecastLayout::Side.stacks_at(w), "{w}");
            assert!(RecastLayout::Stacked.stacks_at(w), "{w}");
        }
    }

    #[test]
    fn auto_shows_one_only_where_both_would_not_fit() {
        let one = |l: RecastLayout, w, h| l.one_in(Rect::new(0, 0, w, h));
        let (narrow, wide) = (STACK_BELOW - 1, STACK_BELOW);
        assert!(one(RecastLayout::Auto, narrow, pair::BOTH_MIN_ROWS - 1));
        assert!(!one(RecastLayout::Auto, narrow, pair::BOTH_MIN_ROWS));
        assert!(!one(RecastLayout::Auto, wide, 5), "side by side");
        for l in [RecastLayout::Side, RecastLayout::Stacked] {
            assert!(!one(l, narrow, 5), "{l:?} is the user's choice");
        }
        assert!(one(RecastLayout::Single, 200, 60));
    }

    #[test]
    fn a_turn_picks_the_other_arrangement() {
        assert_eq!(RecastLayout::turned(true), RecastLayout::Side);
        assert_eq!(RecastLayout::turned(false), RecastLayout::Stacked);
    }
}
