//! The lens table (`docs/ux/shell.md` L1, L13): **the one place** that names
//! the lens shell's lenses and their views, and says which of today's tools
//! (and which view of it) each one opens in Phase U.
//!
//! Every lens string — the context line's chip, the status line, the lens
//! menu, palette titles such as `Go to Traffic`, help — reads from here, so a
//! rename is one edit in [`LENSES`] / [`VIEWS`] plus the docs. Nothing is
//! merged yet: a lens or view is a route to an existing [`ToolId`] and one of
//! its existing actions, so the classic shell and every chord keep working.
//!
//! Which tool a lens or a view opens, with which action and under which
//! switcher label, is not written here: each tool's tab descriptor says it
//! (`tools::descriptor::LensPlacement`), and the tables below are built
//! from the descriptors at compile time. A lens without a home tab, or a
//! view no tab shows, fails the build.

use crate::action::Action;
// The tests below name it through `super::*`.
#[cfg(test)]
use crate::apprentice::ApprenticeCmd;
use crate::tools::descriptor::{self, GoList, LensPlacement};
use crate::tools::ToolId;

/// A lens of the lens shell (working titles, shell.md L1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lens {
    /// Proxy › HTTP history, Logger, Proxy › WebSockets history.
    Traffic,
    /// Proxy › Intercept (the pending queue).
    Held,
    /// Target: the surface tree and card, the scope rules, the
    /// credentials (U8).
    Map,
    /// Findings.
    Findings,
    /// Oracle and Canary.
    Signals,
    /// Tools (external tool jobs) and Scanner (scan tasks and issues).
    Jobs,
    /// The Apprentice (AP3): its handoffs, thread, activity and cage. Drawn
    /// in the rail's bottom block ([`Placement::Bottom`]).
    Apprentice,
}

/// Where the rail draws a lens (shell.md L10; apprentice.md §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// With the lens rows at the top.
    Top,
    /// In the bottom block, above Proxy (the Apprentice); the Space menu's
    /// Go group does not list it.
    Bottom,
}

/// A view of a lens: a route to one of today's tool views (shell.md L13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LensView {
    /// Traffic › `all`: the Logger (every tool's rows).
    All,
    /// Traffic › `proxy`: Proxy › HTTP history.
    Proxy,
    /// Traffic › `sockets`: Proxy › WebSockets history.
    Sockets,
    /// Map › `surface` (U8): the surface tree and card, which stand in for
    /// Site map, Services and Graph.
    Surface,
    /// Map › `scope`.
    Scope,
    /// Map › `creds`.
    Creds,
    /// Signals › `oracle`.
    Oracle,
    /// Signals › `canary`.
    Canary,
    /// Jobs › `tools`: the external tool jobs.
    Tools,
    /// Jobs › `scans`: the Scanner's tasks and issues (menu-layout §5.1).
    Scans,
    /// Apprentice › `inbox`.
    Inbox,
    /// Apprentice › `thread`.
    Thread,
    /// Apprentice › `activity`.
    Activity,
    /// Apprentice › `cage`.
    Cage,
    /// Apprentice › `memory` (AP6).
    Memory,
}

/// One row of the lens table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LensDef {
    /// The lens.
    pub lens: Lens,
    /// Stable lowercase id (`traffic`); the action id is `lens.<id>`.
    pub id: &'static str,
    /// The action id (`lens.traffic`).
    pub action_id: &'static str,
    /// The display title (`Traffic`): chip, status line, menus.
    pub title: &'static str,
    /// The palette title (`Go to Traffic`).
    pub go_title: &'static str,
    /// The tool Phase U opens for it: the tab whose descriptor is the
    /// lens's home.
    pub tool: ToolId,
    /// Its views, in switcher order (empty: no switcher).
    pub views: &'static [LensView],
    /// Where the rail draws it.
    pub placement: Placement,
    /// The home tab's placement: the action that opens the lens and what
    /// the lens counts.
    pub home: &'static LensPlacement,
}

impl LensDef {
    /// The row of `lens`, its tool and opening action read from the tab
    /// descriptor that is the lens's home.
    const fn new(
        lens: Lens,
        id: &'static str,
        action_id: &'static str,
        title: &'static str,
        go_title: &'static str,
        views: &'static [LensView],
        placement: Placement,
    ) -> Self {
        let Some((tool, home)) = descriptor::lens_home(lens) else {
            panic!("a lens has no home tab: no descriptor places it")
        };
        Self {
            lens,
            id,
            action_id,
            title,
            go_title,
            tool,
            views,
            placement,
            home,
        }
    }
}

/// One row of the view table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewDef {
    /// The view.
    pub view: LensView,
    /// The switcher label (`proxy`).
    pub label: &'static str,
    /// The tool that shows it.
    pub tool: ToolId,
    /// That tool's placement: the action that shows the view.
    pub place: &'static LensPlacement,
}

impl ViewDef {
    /// The row of `view`, read from the tab descriptor that shows it.
    const fn new(view: LensView) -> Self {
        let Some((tool, place)) = descriptor::lens_view(view) else {
            panic!("a view has no tab: no descriptor places it")
        };
        Self {
            view,
            label: descriptor::text(&place.label),
            tool,
            place,
        }
    }
}

/// The lenses, in rail / Space-menu order (shell.md L10, L11).
pub const LENSES: [LensDef; 7] = [
    LensDef::new(
        Lens::Traffic,
        "traffic",
        "lens.traffic",
        "Traffic",
        "Go to Traffic",
        &[LensView::All, LensView::Proxy, LensView::Sockets],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Held,
        "held",
        "lens.held",
        "Held",
        "Go to Held",
        &[],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Map,
        "map",
        "lens.map",
        "Map",
        "Go to Map",
        &[LensView::Surface, LensView::Scope, LensView::Creds],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Findings,
        "findings",
        "lens.findings",
        "Findings",
        "Go to Findings",
        &[],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Signals,
        "signals",
        "lens.signals",
        "Signals",
        "Go to Signals",
        &[LensView::Oracle, LensView::Canary],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Jobs,
        "jobs",
        "lens.jobs",
        "Jobs",
        "Go to Jobs",
        &[LensView::Tools, LensView::Scans],
        Placement::Top,
    ),
    LensDef::new(
        Lens::Apprentice,
        "apprentice",
        "lens.apprentice",
        "Apprentice",
        "Go to Apprentice",
        &[
            LensView::Inbox,
            LensView::Thread,
            LensView::Activity,
            LensView::Cage,
            LensView::Memory,
        ],
        Placement::Bottom,
    ),
];

/// The views, with their switcher labels (shell.md L7, L13).
pub const VIEWS: [ViewDef; 15] = [
    ViewDef::new(LensView::All),
    ViewDef::new(LensView::Proxy),
    ViewDef::new(LensView::Sockets),
    ViewDef::new(LensView::Surface),
    ViewDef::new(LensView::Scope),
    ViewDef::new(LensView::Creds),
    ViewDef::new(LensView::Oracle),
    ViewDef::new(LensView::Canary),
    ViewDef::new(LensView::Tools),
    ViewDef::new(LensView::Scans),
    ViewDef::new(LensView::Inbox),
    ViewDef::new(LensView::Thread),
    ViewDef::new(LensView::Activity),
    ViewDef::new(LensView::Cage),
    ViewDef::new(LensView::Memory),
];

/// True when `tool` shows a view of a lens with more than one view, so that
/// lens's view menu has somewhere to go (UX-01-02's status hint).
pub fn tool_has_views(tool: ToolId) -> bool {
    Lens::ALL
        .into_iter()
        .any(|l| l.views().len() > 1 && l.views().iter().any(|v| v.def().tool == tool))
}

impl Lens {
    /// Every lens, in table order.
    pub const ALL: [Lens; 7] = [
        Lens::Traffic,
        Lens::Held,
        Lens::Map,
        Lens::Findings,
        Lens::Signals,
        Lens::Jobs,
        Lens::Apprentice,
    ];

    /// The lenses the rail lists at the top (every [`Placement::Top`] one).
    pub fn top() -> impl Iterator<Item = Lens> {
        Self::ALL
            .into_iter()
            .filter(|l| l.def().placement == Placement::Top)
    }

    /// Its row of [`LENSES`].
    pub fn def(self) -> &'static LensDef {
        // Every lens has a row (a test checks the table is complete); the
        // fallback is the first row, never reached.
        LENSES.iter().find(|d| d.lens == self).unwrap_or(&LENSES[0])
    }

    /// The display title (`Traffic`).
    pub fn title(self) -> &'static str {
        self.def().title
    }

    /// The views, in switcher order.
    pub fn views(self) -> &'static [LensView] {
        self.def().views
    }

    /// The palette action `Go to <lens>`: [`Action::GoLens`], or the
    /// existing action when one already says exactly that (Findings is
    /// `findings.show`, "Go to Findings"), so no title names two actions.
    pub fn go_action(self) -> Action {
        match self {
            Lens::Findings | Lens::Apprentice => self.opens(),
            other => Action::GoLens(other),
        }
    }

    /// What `Go to <lens>` runs: the existing action that opens the lens's
    /// tool on its first Phase U view (shell.md L13: `proxy.show_history` is
    /// Traffic › `proxy`, `proxy.show_intercept` is Held).
    pub fn opens(self) -> Action {
        self.def().home.action.clone()
    }
}

impl LensView {
    /// Its row of [`VIEWS`].
    pub fn def(self) -> &'static ViewDef {
        VIEWS.iter().find(|d| d.view == self).unwrap_or(&VIEWS[0])
    }

    /// The switcher label (`proxy`).
    pub fn label(self) -> &'static str {
        self.def().label
    }

    /// The existing action that shows it (from any tool): a click on the
    /// view in the context line runs exactly this, so it is also the
    /// palette row (`Go to Proxy HTTP history`, `Go to Logger (tool 9)`, …).
    pub fn action(self) -> Action {
        self.def().place.action.clone()
    }
}

/// The palette metadata of `Go to <lens>` (`lens.traffic`, `Go to Traffic`).
pub fn go_meta(lens: Lens) -> (&'static str, &'static str) {
    let d = lens.def();
    (d.action_id, d.go_title)
}

/// The places the lens menu lists after the lenses: the tools that have no
/// lens in Phase U (bench tools and Space ▸ Act / App, shell.md L13), with
/// the action that opens each and its menu label.
pub fn places() -> Vec<(ToolId, Action, String)> {
    descriptor::go_rows(GoList::Place)
        .into_iter()
        .map(|(t, e)| (t, e.action.clone(), format!("Go to {}", e.label)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_complete_and_unique() {
        for lens in Lens::ALL {
            assert_eq!(lens.def().lens, lens);
            assert_eq!(lens.def().action_id, format!("lens.{}", lens.def().id));
            assert_eq!(lens.def().go_title, format!("Go to {}", lens.title()));
        }
        let ids: std::collections::HashSet<_> = LENSES.iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), LENSES.len());
        for v in VIEWS {
            assert_eq!(v.view.def().label, v.label);
            // Every view belongs to exactly one lens.
            let owners = Lens::ALL
                .iter()
                .filter(|l| l.views().contains(&v.view))
                .count();
            assert_eq!(owners, 1, "{:?}", v.view);
        }
    }

    #[test]
    fn traffic_views_cross_tools_as_l13_says() {
        let tools: Vec<ToolId> = Lens::Traffic.views().iter().map(|v| v.def().tool).collect();
        assert_eq!(tools, [ToolId::Logger, ToolId::Proxy, ToolId::Proxy]);
        let labels: Vec<&str> = Lens::Traffic.views().iter().map(|v| v.label()).collect();
        assert_eq!(labels, ["all", "proxy", "sockets"]);
    }

    #[test]
    fn every_view_and_lens_opens_through_a_palette_action() {
        for v in VIEWS {
            assert!(v.view.action().is_bindable(), "{:?}", v.view);
        }
        for l in Lens::ALL {
            assert!(l.opens().is_bindable(), "{l:?}");
            assert!(l.go_action().is_bindable(), "{l:?}");
            assert_eq!(l.go_action().title(), l.def().go_title, "{l:?}");
        }
    }

    #[test]
    fn the_apprentice_is_the_seventh_lens_in_the_bottom_block() {
        let d = Lens::Apprentice.def();
        assert_eq!(d.tool, ToolId::Apprentice);
        assert_eq!(d.placement, Placement::Bottom);
        assert_eq!(d.go_title, "Go to Apprentice");
        assert_eq!(
            Lens::Apprentice.go_action(),
            Action::Apprentice(ApprenticeCmd::Show)
        );
        let labels: Vec<&str> = d.views.iter().map(|v| v.label()).collect();
        assert_eq!(labels, ["inbox", "thread", "activity", "cage", "memory"]);
        assert!(!Lens::top().any(|l| l == Lens::Apprentice));
        assert_eq!(Lens::top().count(), 6);
        // Appended last: every `tab.select.N` keeps its tool.
        assert_eq!(ToolId::ALL.last(), Some(&ToolId::Apprentice));
    }

    /// QA-2101 (shell.md L25 item 3, menu-layout §5.1): Jobs switches
    /// between `tools` (the tool jobs) and `scans` (the Scanner), so scans
    /// are no longer a place of their own.
    #[test]
    fn jobs_has_tools_and_scans_views() {
        let labels: Vec<&str> = Lens::Jobs.views().iter().map(|v| v.label()).collect();
        assert_eq!(labels, ["tools", "scans"]);
        let tools: Vec<ToolId> = Lens::Jobs.views().iter().map(|v| v.def().tool).collect();
        assert_eq!(tools, [ToolId::Tools, ToolId::Scanner]);
        assert_eq!(
            LensView::Scans.action(),
            Action::Scanner(crate::action::ScannerCmd::Show)
        );
        assert!(!places().iter().any(|(t, ..)| *t == ToolId::Scanner));
    }

    #[test]
    fn places_cover_every_tool_without_a_lens() {
        let lensed: Vec<ToolId> = LENSES
            .iter()
            .map(|d| d.tool)
            .chain(VIEWS.iter().map(|v| v.tool))
            .collect();
        for t in ToolId::ALL {
            let placed = places().iter().any(|(p, ..)| *p == t);
            assert!(lensed.contains(&t) || placed, "{t:?} is unreachable");
        }
    }
}
