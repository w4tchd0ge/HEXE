//! Dashboard: task progress and the event log.

use super::{Hint, PaneSet, PaneSpec, Split, ToolId, ToolView};
use crate::action::Action;
use crate::keymap::Context;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Tasks",
        context: Context::List,
        empty: &["No tasks yet", "Scans, attacks and tool runs report here"],
        hints: &[Hint::new(Action::Help, "help")],
    },
    PaneSpec {
        title: "Event log",
        context: Context::List,
        empty: &[
            "Welcome to hexe",
            "{proxy.status}",
            "CA certificate: {proxy.cert_url}",
            "CA file: {ca.cert_path}",
            "{app.palette} lists every action · {app.help} shows keys",
            "Hold Shift to use your terminal's own selection",
        ],
        hints: &[Hint::new(Action::Help, "help")],
    },
];

/// The Dashboard tool.
#[derive(Debug)]
pub struct Dashboard {
    panes: PaneSet,
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[45, 55])),
        }
    }
}

/// What the app knows about the Dashboard tab: its title, keymap context,
/// `[layout.dashboard]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Tabs,
            0,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        // QA-2767: the navigation menu's row, first of the app's own pages
        // (ties keep tab order, so it leads Settings and Extensions).
        PaletteEntry::new(
            GoList::Pages,
            4,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        // QA-2767: named like the other places of the App group.
        PaletteEntry::new(
            GoList::AppLens,
            0,
            "dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
        PaletteEntry::new(
            GoList::Place,
            4,
            "Dashboard",
            Action::SelectTab(ToolId::Dashboard.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Dashboard"),
        keymap_context: None,
        layout_key: Cow::Borrowed("dashboard"),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Dashboard {
    fn id(&self) -> ToolId {
        ToolId::Dashboard
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }
}
