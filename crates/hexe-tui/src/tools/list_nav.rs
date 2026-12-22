//! Home/End/page navigation shared by every list (roles-tables,
//! docs/design/roles/tables.md §2.2): the `[list]` keys
//! (`nav.up/down/top/bottom/page_up/page_down`) move the focused list's
//! selection the same way in every view, so Home/End work everywhere
//! (sweep R2.3). A view implements [`ListNav`] over its own selection
//! state and calls [`handle_list_nav`] from its `handle` instead of
//! hand-written arms; what selecting a row does (load the detail, follow
//! new rows, reset a dependent view) stays the view's own.

use crate::action::Action;

use super::{Handled, ToolCx};

/// A Home/End press: which end of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavEdge {
    /// Home: the first row.
    Top,
    /// End: the last row.
    Bottom,
}

/// A focused list's selection, for [`handle_list_nav`].
pub trait ListNav {
    /// Rows in the focused list (0 when the focus is not a list).
    fn nav_len(&self) -> usize;
    /// The selected row, if any.
    fn nav_selected(&self) -> Option<usize>;
    /// Selects row `i` (already clamped to the list, which is not empty).
    /// The view's own side effects — loading the detail, following new
    /// rows, resetting a dependent view — happen here, as they did in its
    /// own arms.
    fn nav_select(&mut self, i: usize, cx: &mut ToolCx);
    /// A Home/End press, with the view's own edge semantics (a badge
    /// cleared, a follow re-enabled). The default selects the edge row
    /// through [`ListNav::nav_select`].
    fn nav_edge(&mut self, edge: NavEdge, cx: &mut ToolCx) {
        let Some(last) = self.nav_len().checked_sub(1) else {
            return;
        };
        let i = match edge {
            NavEdge::Top => 0,
            NavEdge::Bottom => last,
        };
        self.nav_select(i, cx);
    }
}

/// Runs the `[list]` navigation actions on `list`: up/down one row, page
/// up/down `page` rows, top and bottom, clamping the selection to the
/// list. With nothing selected a move enters the list from its near end:
/// down and page down select the first row, up and page up the last.
/// Anything else is [`Handled::No`]; a nav action is always
/// [`Handled::Yes`] (on an empty list it selects nothing), as the
/// per-view arms did.
pub fn handle_list_nav(
    list: &mut impl ListNav,
    action: &Action,
    page: i32,
    cx: &mut ToolCx,
) -> Handled {
    let page = page.max(1);
    let delta = match action {
        Action::ScrollUp => -1,
        Action::ScrollDown => 1,
        Action::PageUp => -page,
        Action::PageDown => page,
        Action::ScrollTop => {
            list.nav_edge(NavEdge::Top, cx);
            return Handled::Yes;
        }
        Action::ScrollBottom => {
            list.nav_edge(NavEdge::Bottom, cx);
            return Handled::Yes;
        }
        _ => return Handled::No,
    };
    let Some(last) = list.nav_len().checked_sub(1) else {
        return Handled::Yes;
    };
    let next = match list.nav_selected() {
        Some(at) => {
            let at = i64::try_from(at).unwrap_or(i64::MAX);
            let last = i64::try_from(last).unwrap_or(i64::MAX);
            usize::try_from(at.saturating_add(i64::from(delta)).clamp(0, last)).unwrap_or(0)
        }
        None if delta < 0 => last,
        None => 0,
    };
    list.nav_select(next, cx);
    Handled::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list of `len` rows with the selection at `at`, recording selects.
    struct Fake {
        len: usize,
        at: Option<usize>,
        selected: Vec<usize>,
    }

    impl ListNav for Fake {
        fn nav_len(&self) -> usize {
            self.len
        }
        fn nav_selected(&self) -> Option<usize> {
            self.at
        }
        fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
            self.at = Some(i);
            self.selected.push(i);
        }
    }

    fn cx() -> ToolCx {
        ToolCx::default()
    }

    #[test]
    fn moves_and_clamps_like_the_old_arms() {
        let mut l = Fake {
            len: 10,
            at: Some(5),
            selected: Vec::new(),
        };
        let mut cx = cx();
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollUp, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(4));
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollDown, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(5));
        assert_eq!(
            handle_list_nav(&mut l, &Action::PageDown, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(9), "page clamps at the last row");
        assert_eq!(
            handle_list_nav(&mut l, &Action::PageDown, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(9), "at the edge it stays");
        assert_eq!(
            handle_list_nav(&mut l, &Action::PageUp, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(5));
        assert_eq!(l.selected, [4, 5, 9, 9, 5], "every nav action selects");
    }

    #[test]
    fn top_and_bottom_jump_to_the_edges() {
        let mut l = Fake {
            len: 10,
            at: Some(5),
            selected: Vec::new(),
        };
        let mut cx = cx();
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollBottom, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(9));
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollTop, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, Some(0));
    }

    /// A view's own edge semantics (its `nav_edge`) run for Home/End
    /// instead of the default edge row; the other actions still select.
    #[test]
    fn an_edges_override_runs_for_home_and_end() {
        struct Edgey {
            at: usize,
            edges: Vec<NavEdge>,
        }
        impl ListNav for Edgey {
            fn nav_len(&self) -> usize {
                10
            }
            fn nav_selected(&self) -> Option<usize> {
                Some(self.at)
            }
            fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
                self.at = i;
            }
            fn nav_edge(&mut self, edge: NavEdge, _cx: &mut ToolCx) {
                self.edges.push(edge);
            }
        }
        let mut l = Edgey {
            at: 5,
            edges: Vec::new(),
        };
        let mut cx = cx();
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollTop, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollBottom, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.edges, [NavEdge::Top, NavEdge::Bottom]);
        assert_eq!(l.at, 5, "the override selects nothing itself");
        assert_eq!(
            handle_list_nav(&mut l, &Action::ScrollDown, 4, &mut cx),
            Handled::Yes
        );
        assert_eq!(l.at, 6, "the other actions still select");
    }

    #[test]
    fn an_empty_list_selects_nothing_and_other_actions_fall_through() {
        let mut l = Fake {
            len: 0,
            at: None,
            selected: Vec::new(),
        };
        let mut cx = cx();
        for a in [
            Action::ScrollDown,
            Action::ScrollUp,
            Action::PageDown,
            Action::ScrollTop,
            Action::ScrollBottom,
        ] {
            assert_eq!(handle_list_nav(&mut l, &a, 4, &mut cx), Handled::Yes);
        }
        assert!(l.selected.is_empty(), "nothing to select: {:?}", l.selected);
        assert_eq!(
            handle_list_nav(&mut l, &Action::Confirm, 4, &mut cx),
            Handled::No
        );
    }

    /// With nothing selected a move enters the list from its near end:
    /// down (and page down) the first row, up (and page up) the last.
    #[test]
    fn a_move_with_nothing_selected_enters_from_the_near_end() {
        let mut cx = cx();
        for (action, want) in [
            (Action::ScrollDown, 0),
            (Action::PageDown, 0),
            (Action::ScrollUp, 9),
            (Action::PageUp, 9),
        ] {
            let mut l = Fake {
                len: 10,
                at: None,
                selected: Vec::new(),
            };
            assert_eq!(handle_list_nav(&mut l, &action, 4, &mut cx), Handled::Yes);
            assert_eq!(l.at, Some(want), "{action:?}");
        }
    }

    #[test]
    fn a_zero_page_moves_one_row() {
        let mut l = Fake {
            len: 10,
            at: Some(5),
            selected: Vec::new(),
        };
        let mut cx = cx();
        handle_list_nav(&mut l, &Action::PageUp, 0, &mut cx);
        assert_eq!(l.at, Some(4));
    }
}
