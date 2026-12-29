//! The rail, app side (U5, `docs/ux/shell.md` L10): whether it shows,
//! its model from state, its focus (Tab order rail → list → exchange),
//! its arrow keys (move the active row and open it at once), its Bench
//! rows (one per tool), and `shell.rail_toggle` / `shell.rail_focus`.
//!
//! Counts come from what the app and the tools already keep (the same
//! values the navigation menu shows); nothing is counted in `render`.

use super::AppState;
use crate::action::Action;
use crate::keymap::Context;
use crate::shell::bench::BENCH;
use crate::shell::lens::Lens;
use crate::shell::quick_menu::ShellCmd;
use crate::shell::rail::Rail;
use crate::toast::ToastLevel;
use crate::tools::descriptor::BenchEntry;
use crate::tools::descriptor::Count;
use crate::tools::tab::TabId;
use crate::tools::ToolId;

impl AppState {
    /// True when the rail is drawn in a frame `width` cells wide (from 100
    /// cells in every view, not hidden).
    pub fn rail_shown_at(&self, width: u16) -> bool {
        crate::shell::levels::rail_shown(width, self.rail.hidden)
    }

    /// The shown view's own rail page (F9, §8.2), if it offers one.
    ///
    /// While the rail itself has the keys (walking the places,
    /// `shell.rail_focus`) the places stay: a page must not swap them away
    /// under the selection; it comes when the keys leave the rail.
    pub fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        if self.rail.focused {
            return None;
        }
        self.active_tool().and_then(|t| t.side_page())
    }

    /// The rail's columns with its `│` at a terminal `width`, the same in
    /// every view ([`crate::shell::levels::rail_width`]).
    pub fn rail_cols(&self, width: u16) -> u16 {
        crate::shell::levels::rail_width(width, self.rail.width).saturating_add(1)
    }

    /// True when the rail is on screen (the last frame's size).
    pub fn rail_shown(&self) -> bool {
        self.rail_shown_at(self.screen.map_or(0, |r| r.width))
    }

    /// True while the rail holds focus (and is shown).
    pub fn rail_focused(&self) -> bool {
        self.rail.focused && self.rail_shown()
    }

    /// The count a lens shows on the rail and in the navigation menu:
    /// Traffic the rows of the view in use, Held the pending queue, Map
    /// hosts, Findings findings, Signals unseen hits, Jobs running jobs.
    pub(crate) fn lens_count(&self, lens: Lens) -> Option<u64> {
        let def = lens.def();
        // A view that counts for itself does so while its tab shows
        // (Traffic › `all` is the Logger's rows); else the home tab's count.
        // Only a built-in tab counts for a lens: what the registry says the
        // tab is, never what its view or descriptor claims.
        let builtin = self
            .tools
            .get(self.active)
            .filter(|e| e.key().as_builtin().is_some());
        let shown = builtin.and_then(|e| {
            e.desc
                .lens
                .iter()
                .find(|p| p.lens == lens && p.view.is_some() && p.count != Count::None)
        });
        match shown {
            Some(p) => self.tab_count(self.active, p.count),
            None => self.tab_count(def.tool.tab(), def.home.count),
        }
    }

    /// The number `count` names for tab `tab` (`None`: not known, or the
    /// row counts nothing).
    pub(crate) fn tab_count(&self, tab: TabId, count: Count) -> Option<u64> {
        match count {
            Count::None => None,
            Count::Tool => self
                .tools
                .view(tab)
                .and_then(|t| t.lens_data().and_then(|l| l.menu_count())),
            Count::ProxyHistory => self.proxy.history,
            Count::ProxyPending => u64::try_from(self.proxy.pending).ok(),
            // The Oracle hits counted here, and the canary matches the
            // view counts itself.
            Count::OastUnseen => {
                let own = self.tab_count(tab, Count::Tool).unwrap_or(0);
                Some(self.oast_unseen.saturating_add(own))
            }
            // What needs the user: the handoffs and what waits in the run
            // panel (AT9).
            Count::ApprenticeNeeds => u64::try_from(
                self.apprentice_snapshot.needs_me + self.tier3_snapshot.approvals.len(),
            )
            .ok(),
        }
    }

    /// The rail's Apprentice block (AP3): what needs the user, the tier,
    /// whether prompts leave the box.
    fn rail_apprentice(&self) -> crate::shell::rail::RailApprentice {
        use crate::shell::rail::{RailApprentice, RailRun, RailTier};
        let t3 = &self.tier3_snapshot;
        let run = (t3.running || t3.starting).then_some(RailRun {
            waiting: t3.approvals.len(),
            paused: t3.paused,
        });
        let run_remote = run.is_some()
            && t3
                .upload_disclosure
                .as_ref()
                .or(t3.planned_disclosure.as_ref())
                .is_some_and(|d| d.leaves_box());
        let snap = &self.apprentice_snapshot;
        let tier = if snap.running && snap.tier.allows_send() {
            RailTier::T2
        } else if snap.running {
            RailTier::T1
        } else if self.apprentice.halted.is_some() {
            RailTier::Halted
        } else {
            RailTier::Off
        };
        RailApprentice {
            needs: snap.needs_me,
            tier,
            // Never `local` while the configured endpoint is remote (AT9).
            remote: (snap.running && snap.driver.remote) || run_remote,
            run,
        }
    }

    /// The Bench: one entry per tool of [`BENCH`] (the tabs whose
    /// descriptor has a Bench entry), in its order, with the tool's item
    /// count. One model for the rail and the navigation
    /// menu's `1`–`9`.
    pub(crate) fn bench(&self) -> Vec<(ToolId, usize)> {
        BENCH
            .iter()
            .map(|tool| {
                let count = self
                    .tools
                    .get(tool.index())
                    .map_or(0, |t| crate::tools::marks_of(t.as_ref()).bench_count());
                (*tool, count)
            })
            .collect()
    }

    /// Items across the Bench tools (the Space menu's `bench` count, the
    /// tutorial's Bench tour).
    pub(crate) fn bench_total(&self) -> usize {
        self.bench().iter().map(|(_, n)| n).sum()
    }

    /// The Bench tool that is empty and on screen: the shell then draws
    /// its empty state in place of the tool. Empty is nothing of its own
    /// to show ([`crate::tools::Marks::bench_has_content`]): Scanner with
    /// passive issues and no task keeps its own panes. A tool-drawn modal (Recast's
    /// paste prompt) keeps the tool's own render under it.
    pub(crate) fn bench_empty(&self) -> Option<&'static BenchEntry> {
        let tool = self.active_tool()?;
        crate::shell::bench::descriptor(tool.id()).filter(|_| {
            !crate::tools::marks_of(tool).bench_has_content()
                && !tool.modal().is_some_and(|m| m.modal_open())
        })
    }

    /// The rail's model, from state.
    pub fn rail_model(&self) -> Rail {
        let active_bench = self
            .active_tool()
            .and_then(|t| crate::shell::bench::position(t.id()));
        Rail {
            title: self.view_title().0,
            // Q7: the example project names its shop's port.
            project: self.example_rail_name().unwrap_or_else(|| {
                crate::ui::project_name(&self.project.name, crate::shell::rail::PROJECT_MAX)
            }),
            lenses: Lens::top().map(|l| (l, self.lens_count(l))).collect(),
            active_lens: active_bench.is_none().then(|| self.lens_shown()).flatten(),
            bench: self.bench(),
            active_bench,
            focused: self.rail_focused(),
            apprentice: Some(self.rail_apprentice()),
        }
    }

    /// The view's title: its whole name (a lens, a tool, a plugin's tab), and
    /// the plugin that wrote it, if one did.
    pub(crate) fn view_title(&self) -> (String, Option<String>) {
        if let Some(tab) = self.active_plugin_tab() {
            let mark = crate::tools::plugin_tab::marker(&self.theme);
            let title = crate::tools::proxy::columns::clean(tab.title_text());
            return (format!("{mark} {title}"), Some(tab.plugin().to_owned()));
        }
        let name = self.active_tool().map_or("HEXE", |tool| {
            crate::tools::context_line_of(tool, &self.render_cx(false)).chip
        });
        (name.to_owned(), None)
    }

    /// `shell.rail_toggle`: hides or shows the rail for this session.
    pub(super) fn rail_toggle(&mut self) {
        self.rail.hidden = !self.rail.hidden;
        self.rail.focused = false;
        self.save_rail_layout();
        let text = if self.rail.hidden {
            "Left panel collapsed".to_owned()
        } else if self.rail_shown() {
            "Left panel shown".to_owned()
        } else {
            self.no_rail_reason()
        };
        self.toast(text, ToastLevel::Info);
    }

    /// `shell.rail_focus`: moves focus to the rail, when it is shown.
    pub(super) fn rail_focus(&mut self) {
        // A view's page stands on the rail: the keys go into the page.
        if self.rail_shown() && self.side_page().is_some() {
            let took = self
                .tools
                .view_mut(self.active)
                .is_some_and(|t| t.side_focus());
            if took {
                self.dirty = true;
                return;
            }
        }
        if self.rail_shown() {
            self.rail.focused = true;
        } else {
            self.toast(self.no_rail_reason(), ToastLevel::Info);
        }
    }

    /// Gives the rail first refusal on an action (after overlays, modes
    /// and shell commands): its keys while it has focus, `Tab` / `Shift+Tab`
    /// at the tool's edge, the wheel over it. True if consumed.
    pub(super) fn rail_handle(&mut self, action: &Action) -> bool {
        if !self.rail_shown() {
            self.rail.focused = false;
            return false;
        }
        // The pane resize keys move the panel's edge while it has the keys.
        let step = match action {
            Action::PaneGrow => Some(ShellCmd::RailWider),
            Action::PaneShrink => Some(ShellCmd::RailNarrower),
            _ => None,
        };
        if let Some(cmd) = step.filter(|_| self.panel_has_keys()) {
            self.resize_rail(cmd);
            return true;
        }
        // The wheel over the rail stays with the rail (every row is on
        // screen, so nothing scrolls); it never reaches the list beside it.
        // A page longer than the bar scrolls its own pane.
        if let Action::Scroll { at, .. } = action {
            let page = self.side_page().is_some()
                && self.active_tool().is_some_and(|t| t.side_wheel())
                && at.target.as_ref().is_some_and(|t| t.pane().is_some());
            if page {
                return false;
            }
            return self
                .rail
                .area
                .is_some_and(|r| r.contains((at.column, at.row).into()));
        }
        if let Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) = action {
            // A press outside the rail takes focus where it lands.
            if !self
                .rail
                .area
                .is_some_and(|r| r.contains((at.column, at.row).into()))
            {
                self.rail.focused = false;
            }
            return false;
        }
        if self.rail.focused {
            match action {
                Action::ScrollUp | Action::ScrollDown => {
                    let delta = if *action == Action::ScrollUp { -1 } else { 1 };
                    let model = self.rail_model();
                    if let Some(open) = model.step(delta).and_then(|s| model.action(s)) {
                        self.apply_rail(open);
                    }
                    return true;
                }
                Action::ScrollTop | Action::ScrollBottom => {
                    let model = self.rail_model();
                    let stops = model.stops();
                    let stop = if *action == Action::ScrollTop {
                        stops.first()
                    } else {
                        stops.last()
                    };
                    if let Some(open) = stop.and_then(|s| model.action(*s)) {
                        self.apply_rail(open);
                    }
                    return true;
                }
                Action::Confirm | Action::Cancel => {
                    self.rail.focused = false;
                    return true;
                }
                Action::FocusNext | Action::FocusPrev => {
                    self.rail.focused = false;
                    let first = *action == Action::FocusNext;
                    if let Some(t) = self.tools.view_mut(self.active) {
                        t.focus_edge(first);
                    }
                    return true;
                }
                // Anything else goes on to the tool or the app, and focus
                // with it.
                Action::PointerMoved(_) => return false,
                _ => {
                    self.rail.focused = false;
                    return false;
                }
            }
        }
        let forward = match action {
            Action::FocusNext => true,
            Action::FocusPrev => false,
            _ => return false,
        };
        // QA-2358: a text field (a form's field, a filter) keeps `Tab`: a
        // form moves to its next field, never hands focus to the rail
        // while the user types on (the Add credential form typed a
        // password into the visible Label field).
        if self.tool_chain().first() == Some(&Context::TextInput) {
            return false;
        }
        // A view's page stands on the rail: `Tab` at the view's edge is
        // the view's (its page is part of its own Tab order), the places
        // are not there to take the keys.
        if self.side_page().is_some() {
            return false;
        }
        if self.active_tool().is_some_and(|t| t.focus_at_edge(forward)) {
            self.rail.focused = true;
            return true;
        }
        false
    }

    /// Opens a rail row's action, keeping the rail's focus (arrows open at
    /// once, L10).
    fn apply_rail(&mut self, action: Action) {
        self.apply(action);
        self.rail.focused = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::rail::Stop;

    #[test]
    fn a_lens_go_action_opens_the_rails_row() {
        let rail = Rail {
            title: String::new(),
            project: String::new(),
            lenses: vec![(Lens::Traffic, None)],
            active_lens: Some(Lens::Traffic),
            bench: Vec::new(),
            active_bench: None,
            focused: true,
            apprentice: None,
        };
        assert_eq!(rail.active(), Some(Stop::Lens(Lens::Traffic)));
        assert_eq!(
            rail.action(Stop::Lens(Lens::Held)),
            Some(Lens::Held.go_action())
        );
    }
}
