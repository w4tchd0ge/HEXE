//! The quick menus and the two list modes, app side (Q1, `docs/ux/shell.md`
//! L19–L23): opening and closing the navigation and mode menus, building
//! their rows from state, running a row (the same [`Action`] its key or the
//! palette runs), and the Mark rows / Resize panes modes.
//!
//! Nothing here touches the terminal or the disk: a resize is saved through
//! the existing `[layout.<tool>]` writer on the engine's write queue.

use super::{AppState, Overlay};
use crate::action::{Action, ScrollDir};
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::shell::quick_menu::{self as qm, QuickKind, QuickMenu, Row, ShellCmd, ShellMode, Trail};
use crate::toast::ToastLevel;
use crate::tools::{MarkCmd, ToolCx, ToolId};

/// Cells one resize step moves a split (shell.md L23); `Shift` moves
/// [`RESIZE_FAR`].
const RESIZE_NEAR: i32 = 2;
/// Cells a `Shift` + arrow resize step moves a split.
const RESIZE_FAR: i32 = 8;
/// The navigation menu's count while it is not known yet (no project, the
/// first count in flight).
const UNKNOWN_COUNT: &str = "–";
/// The Act group's title with nothing to act on (shell.md L11).
const NOTHING_SELECTED: &str = "Act · nothing selected";
/// An Act verb a request row's menu does not offer.
const NOT_HERE: &str = "not here";
/// An Act verb the selection's menu does not offer, the selection being no
/// graph node (a tab, a text selection): the verbs act on a request.
const NEEDS_REQUEST: &str = "needs a request";

/// The kind of graph node `entity` is, for `not for a host` (U6 review).
fn node_kind(entity: &hexe_core::graph::view::EntityRef) -> &'static str {
    use hexe_core::graph::NodeId;
    let Some(node) = entity.to_node() else {
        // A plugin's entity has no old node.
        return "entity";
    };
    match node {
        NodeId::Request(_) => "request",
        NodeId::Host(_) => "host",
        NodeId::Service { .. } => "service",
        NodeId::Endpoint { .. } => "path",
        NodeId::ParamName(_) | NodeId::ParamValue { .. } => "param",
        NodeId::Cookie(_) => "cookie",
        NodeId::Jwt(_) => "token",
        NodeId::Cred(_) => "credential",
        NodeId::Finding(_) => "finding",
        NodeId::InsertionPoint { .. } => "scan point",
        NodeId::Session(_) => "session",
    }
}
/// An Act verb that takes one row, in Mark rows (L22).
const ONE_ROW: &str = "acts on one row";

/// `Delete 3 requests…` → `delete 3 requests…` (the Space menu's rows are
/// lower case).
fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

impl AppState {
    // ---- the menus ---------------------------------------------------------

    /// The rows of the `kind` menu, from state now (counts live), with each
    /// row's key from the menu's keymap context.
    pub fn quick_rows(&self, kind: QuickKind) -> qm::Menu {
        let mut menu = match kind {
            QuickKind::Go => self.go_rows(),
            QuickKind::Mode => self.mode_rows(),
            QuickKind::Space => self.space_rows(),
        };
        qm::assign_keys(&mut menu, &self.keymap, kind.context());
        menu
    }

    /// The action ids each quick menu draws now, by the menu's keymap
    /// context (QA-2104: the palette names a menu letter only for a row the
    /// menu shows in this shell).
    pub(crate) fn quick_menu_ids(&self) -> Vec<(Context, std::collections::HashSet<&'static str>)> {
        [QuickKind::Go, QuickKind::Mode, QuickKind::Space]
            .into_iter()
            .map(|k| {
                let menu = match k {
                    QuickKind::Go => self.go_rows(),
                    QuickKind::Mode => self.mode_rows(),
                    QuickKind::Space => self.space_rows(),
                };
                (
                    k.context(),
                    menu.rows.iter().map(|r| r.action.id()).collect(),
                )
            })
            .collect()
    }

    /// [`crate::keymap::Keymap::elsewhere`] without a quick menu's letter for
    /// a row that menu does not draw now (`drawn`: [`Self::quick_menu_ids`]),
    /// so the palette never shows `g in Go to menu` for a row the lens
    /// shell's navigation menu has not got (QA-2104).
    pub(crate) fn elsewhere_shown(
        &self,
        action: &Action,
        chain: &[Context],
        drawn: &[(Context, std::collections::HashSet<&'static str>)],
    ) -> Vec<(Context, Vec<crate::keymap::KeyChord>)> {
        self.keymap
            .elsewhere(action, chain)
            .into_iter()
            .filter(|(ctx, _)| {
                drawn
                    .iter()
                    .find(|(c, _)| c == ctx)
                    .is_none_or(|(_, ids)| ids.contains(action.id()))
            })
            .collect()
    }

    /// The Extensions row's `flags N` chip (P0.3: unseen hook flags wait
    /// in its activity log), or no trail.
    fn flags_trail(&self) -> Trail {
        crate::app::hooks_app::flags_chip(self.hook_flags_unseen)
            .map_or(Trail::None, |c| Trail::Count(c, false))
    }

    /// A counted row's trail: the count (`0` in `text_disabled`), or `–`
    /// (also `text_disabled`) while the count is not known yet, so a row
    /// that counts never reads blank.
    fn count(n: Option<u64>) -> Trail {
        match n {
            Some(n) => Trail::Count(n.to_string(), n == 0),
            None => Trail::Count(UNKNOWN_COUNT.to_owned(), true),
        }
    }

    fn go_rows(&self) -> qm::Menu {
        use crate::shell::lens::Lens;
        let mut menu = qm::Menu {
            headings: vec!["Lenses".into(), "Tools and pages".into()],
            ..qm::Menu::default()
        };
        for (l, (action, name)) in Lens::ALL.into_iter().zip(qm::go_lens_rows()) {
            // The lens's home tab says what it counts.
            let def = l.def();
            let n = self.tab_count(def.tool.tab(), def.home.count);
            menu.rows
                .push(Row::new(action, name, 0).trail(Self::count(n)));
        }
        // Q7: the `Learn` block closes the left column (both shells).
        let first = menu.rows.len();
        let paused = self.tutorial.runner.as_ref().is_some_and(|r| r.paused());
        for (action, name) in qm::go_learn_rows(self.in_example(), paused) {
            menu.rows.push(Row::new(action, name, 0));
        }
        menu.left_heading = Some(("Learn".into(), first));
        for (action, name) in qm::go_page_rows() {
            if action == Action::Settings(crate::action::SettingsCmd::Show) {
                // Playtest B4: HEXE's browser, before the app's own pages;
                // then the session's messages and what waits.
                let (action, name) = qm::go_browser_row();
                menu.rows.push(Row::new(action, name, 1));
                for (action, name) in qm::go_session_rows(!self.waiting.counts.is_empty()) {
                    menu.rows.push(Row::new(action, name, 1));
                }
            }
            let extensions = action == Action::Shell(ShellCmd::Extensions);
            let mut row = Row::new(action, name, 1);
            if extensions {
                row = row.trail(self.flags_trail());
            }
            menu.rows.push(row);
            if extensions {
                // TV3: a plugin tab is a place, listed after Extensions
                // with its plugin's id. No letter: a plugin's title cannot
                // be promised a free one (`plugin-views.md` section 7).
                // Four at most; the palette lists every one.
                // TV5: under a muted `Plugins` heading. On a screen too
                // short for it (60x16) the whole block gives way, heading
                // and all: the palette lists every plugin tab.
                let room = self
                    .screen
                    .is_none_or(|s| s.height >= crate::tools::plugin_tab::MENU_MIN_ROWS);
                let places = if room {
                    self.plugin_places()
                } else {
                    Vec::new()
                };
                if !places.is_empty() {
                    menu.group_headings
                        .push((1, menu.rows.len(), "Plugins".to_owned()));
                }
                let more = places
                    .len()
                    .saturating_sub(crate::tools::plugin_tab::MENU_PLACES);
                for place in places
                    .into_iter()
                    .take(crate::tools::plugin_tab::MENU_PLACES)
                {
                    let name = format!(
                        "{} {}",
                        crate::tools::plugin_tab::marker(&self.theme),
                        place.title
                    );
                    menu.rows
                        .push(
                            Row::new(Action::SelectTab(place.id), name, 1).trail(Trail::Count(
                                crate::ui::ellipsize(
                                    &place.plugin,
                                    crate::tools::plugin_tab::PLUGIN_CELLS,
                                ),
                                true,
                            )),
                        );
                }
                if more > 0 {
                    menu.rows
                        .push(Row::new(Action::CommandPalette, format!("+{more} more"), 1));
                }
            }
        }
        // The Bench: one row per tool with its item count, the rail's
        // model. A row opens its tool and creates nothing.
        let first = menu.rows.len();
        for (i, (tool, n)) in self.bench().into_iter().take(qm::BENCH_SLOTS).enumerate() {
            let row = Row::new(Action::Shell(ShellCmd::Bench(i)), tool.title(), 1)
                .trail(Self::count(u64::try_from(n).ok()));
            menu.rows.push(row);
        }
        menu.inner_heading = Some(("Bench".into(), first));
        menu
    }

    fn mode_rows(&self) -> qm::Menu {
        let chain = self.tool_chain();
        let labels = self.labeler();
        let mut menu = qm::Menu {
            foot: Some("Esc leaves any mode".into()),
            ..qm::Menu::default()
        };
        let tool = self.active_tool();
        for (action, name, words) in qm::mode_rows() {
            let direct = labels
                .compact_preferring(&action, &chain, None)
                .map_or(Trail::None, Trail::Chord);
            let mut row = Row::new(action.clone(), name, 0)
                .described(words)
                .trail(direct);
            match &action {
                Action::Insertion(_) => {
                    row.on = self.insertion.is_some();
                    let can = row.on
                        || tool.is_some_and(|t| {
                            crate::tools::sources_of(t).insertion_target().is_some()
                        });
                    row = row.disabled_if((!can).then(|| "select a request first".into()));
                }
                Action::Shell(ShellCmd::MarkRows) => {
                    row.on = self.mode == Some(ShellMode::MarkRows);
                    let can =
                        row.on || tool.is_some_and(|t| crate::tools::marks_of(t).marks_supported());
                    row = row.disabled_if((!can).then(|| "this list has no marks".into()));
                }
                Action::Shell(ShellCmd::ResizePanes) => {
                    row.on = matches!(self.mode, Some(ShellMode::Resize { .. }));
                    let can = row.on || !self.gutters.is_empty();
                    row = row.disabled_if((!can).then(|| self.no_split_reason().into()));
                }
                Action::ToggleIntercept => {
                    let on = self.proxy.intercept;
                    row.warn = on;
                    row = row.described(format!("{words} · now {}", if on { "on" } else { "off" }));
                }
                _ => {}
            }
            menu.rows.push(row);
        }
        menu
    }

    /// The Space menu's rows (U6, L11/L24): four groups, one per column —
    /// Go (the lenses and the Apprentice with live counts), Act on the
    /// selection (looked up in the selection's own context menu, so a verb
    /// is offered and disabled exactly as that menu does), Find, App.
    fn space_rows(&self) -> qm::Menu {
        use crate::shell::lens::Lens;
        let mut menu = qm::Menu::default();
        // Go: the navigation menu's lens rows (the letters follow it); under
        // classic its tab rows (QA-2105: no lens name leaks into classic).
        // Each with its count, and whether it counts at all: a classic tab
        // that counts nothing has no trail and is not dimmed (it is not a
        // count in flight).
        let go: Vec<(Action, &'static str, Option<u64>, bool)> = {
            Lens::ALL
                .into_iter()
                .zip(qm::go_lens_rows())
                .map(|(l, (action, name))| (action, name, self.lens_count(l), true))
                .collect()
        };
        for (action, name, n, counts) in go {
            // U6 review: a lens not counted yet shows no `–`; the row is
            // dimmed (it still runs).
            let mut row = Row::new(action, name, 0);
            match n {
                Some(n) => row = row.trail(Self::count(Some(n))),
                None => row.dim = counts,
            }
            menu.rows.push(row);
        }
        // UX-01-02: the shown lens's views (the view menu), so no view is
        // reachable by the palette only.
        let views = self
            .active_builtin()
            .is_some_and(crate::shell::lens::tool_has_views);
        menu.rows.push(
            Row::new(Action::ViewMenu, "views…", 0)
                .disabled_if((!views).then(|| "one view here".to_owned())),
        );
        // Act on <selection>: each verb looked up in the selection's menu.
        let (title, source) = self.act_source();
        let tool = self.active_tool();
        let marked = tool.map_or(0, |t| crate::tools::marks_of(t).marked_count());
        // What a verb the selection's menu does not offer says (U6 review:
        // the menu's own terms, `not for a host`, `needs a request`).
        let not_here = match tool.and_then(crate::tools::graph_node_of) {
            Some(e) if matches!(e.node(), Some(hexe_core::graph::NodeId::Request(_))) => {
                NOT_HERE.to_owned()
            }
            None => NEEDS_REQUEST.to_owned(),
            Some(e) => format!("not for a {}", node_kind(&e)),
        };
        // CQ-17: a selection verb (`cast a check…`, `pipe to shell…`) works
        // on a message's text. On a request row it says so, where `not
        // here` named no way out. With a message focused the only verb its
        // menu leaves out is Quick Cast on a response.
        let on_request_row = not_here == NOT_HERE;
        let in_message = self.tool_chain().contains(&Context::Editor);
        // `Some(reason)` for a verb the menu has (`None`: enabled).
        let find = |a: &Action| source.as_ref().and_then(|m| m.item(a)).map(|i| i.disabled);
        let why = |a: &Action, found: Option<Option<&'static str>>| -> Option<String> {
            match found {
                Some(reason) => reason.map(str::to_owned),
                None if marked > 0 => Some(ONE_ROW.to_owned()),
                None if source.is_none() => Some(crate::menu::NO_SELECTION.to_owned()),
                None if in_message && *a == Action::QuickCast => {
                    Some(crate::verbs::REQUEST_ONLY.to_owned())
                }
                None if on_request_row
                    && !in_message
                    && crate::verbs::Verb::for_action(a).is_some() =>
                {
                    Some(qm::OPEN_MESSAGE.to_owned())
                }
                None => Some(not_here.clone()),
            }
        };
        // QA-1882: a marked set's own actions lead the group, as the mode's
        // apply key lists them (highlight, copy URLs, delete with its one
        // confirm…). A submenu row opens that menu at its entry.
        if marked > 0 && self.mode == Some(ShellMode::MarkRows) {
            for entry in source.as_ref().map_or(&[][..], |m| m.entries()) {
                let (action, label, disabled) = match entry {
                    crate::menu::Entry::Item(i) => (i.action.clone(), i.label.clone(), i.disabled),
                    crate::menu::Entry::Submenu(s) => (
                        Action::Shell(ShellCmd::MarkAct),
                        format!("{}…", s.label),
                        s.disabled,
                    ),
                    _ => continue,
                };
                let name = lower_first(&label);
                menu.rows
                    .push(Row::new(action, name, 1).disabled_if(disabled.map(str::to_owned)));
            }
        }
        // U8: a tool may name its own verbs (the Map's host, service and
        // path rows); they are looked up the same way.
        let act_rows = tool
            .and_then(|t| t.lens_data().and_then(|l| l.space_act_rows()))
            .unwrap_or_else(qm::space_act_rows);
        for (action, name) in act_rows {
            let reason = match &action {
                Action::Insertion(_) if marked > 0 => Some(ONE_ROW.to_owned()),
                Action::Insertion(_) => {
                    let can = self.insertion.is_some()
                        || tool.is_some_and(|t| {
                            crate::tools::sources_of(t).insertion_target().is_some()
                        });
                    (!can).then(|| "select a request first".to_owned())
                }
                Action::Shell(ShellCmd::CopyAs) => {
                    let rows: Vec<Option<&'static str>> =
                        qm::COPY_AS.iter().filter_map(&find).collect();
                    if rows.iter().any(Option::is_none) {
                        None
                    } else {
                        why(&action, rows.first().copied())
                    }
                }
                a => why(a, find(a)),
            };
            menu.rows
                .push(Row::new(action, name, 1).disabled_if(reason));
        }
        // Find.
        let traffic = tool.is_some_and(|t| t.lens_data().is_some_and(|l| l.goes_to_id()));
        for (action, name) in qm::space_find_rows() {
            let reason = match &action {
                Action::Shell(ShellCmd::GoToId | ShellCmd::SearchBodies) if !traffic => {
                    Some("in Traffic".to_owned())
                }
                Action::History(_) if !traffic => Some("in Traffic".to_owned()),
                Action::PivotOpen if tool.and_then(crate::tools::graph_node_of).is_none() => {
                    Some(crate::menu::NO_SELECTION.to_owned())
                }
                _ => None,
            };
            menu.rows
                .push(Row::new(action, name, 2).disabled_if(reason));
        }
        // App. UX-01-05: the mode menu leads it (its status hint gives way
        // at 80 columns; this row does not).
        menu.rows
            .push(Row::new(Action::Shell(ShellCmd::ModeMenu), "modes…", 3));
        for (action, name) in qm::space_app_rows() {
            let mut row = Row::new(action.clone(), name, 3);
            if action == Action::Shell(ShellCmd::BenchShow) {
                row = row.trail(Self::count(u64::try_from(self.bench_total()).ok()));
            }
            if action == Action::Shell(ShellCmd::Extensions) {
                row = row.trail(self.flags_trail());
            }
            menu.rows.push(row);
        }
        // UX-01-05: the tool's own rows the palette alone reached before
        // (Scry, nmap, recipe share…), under the shown lens's name.
        if let Some(t) = tool {
            let rows = t
                .lens_data()
                .map(|l| l.space_tool_rows())
                .unwrap_or_default();
            if !rows.is_empty() {
                let name = self
                    .active_builtin()
                    .and_then(|id| Lens::ALL.into_iter().find(|l| l.def().tool == id))
                    .map_or_else(|| t.title().to_owned(), |l| l.title().to_owned());
                menu.group_headings.push((3, menu.rows.len(), name));
                for (action, name) in rows.into_iter().take(SPACE_TOOL_ROWS) {
                    menu.rows.push(Row::new(action, name, 3));
                }
            }
        }
        // TV5: on a plugin tab, the view's own actions close the App
        // column under the plugin's name (`plugin-views.md` section 7).
        // No letters: a plugin's labels cannot be promised free ones; the
        // rows are reached by arrows, Tab and the mouse. A disabled one
        // keeps its place and its reason. A handful at most: the last row
        // opens the actions menu, which lists them all.
        if let Some(tab) = self.active_plugin_tab() {
            let actions = tab.actions();
            if !actions.is_empty() {
                menu.group_headings.push((
                    3,
                    menu.rows.len(),
                    format!(
                        "{} {}",
                        crate::tools::plugin_tab::marker(&self.theme),
                        crate::ui::ellipsize(
                            &crate::tools::plugin_tab::clean_title(tab.plugin(), 64),
                            crate::tools::plugin_tab::PLUGIN_CELLS
                        )
                    ),
                ));
                let shown = crate::tools::plugin_tab::MENU_PLACES;
                let more = actions.len().saturating_sub(shown);
                for a in actions.into_iter().take(shown) {
                    let Some(action) = tab.run_action(&a.id) else {
                        continue;
                    };
                    menu.rows.push(
                        Row::new(action, crate::ui::ellipsize(&a.label, 24), 3)
                            .disabled_if(a.blocked),
                    );
                }
                if more > 0 {
                    menu.rows.push(Row::new(
                        Action::PluginViewActions,
                        format!("+{more} more"),
                        3,
                    ));
                }
            }
        }
        // PC3: the plugins' commands close the App column (`plugin-views.md`
        // §12.3), after a plugin tab's own group.
        self.command_group(&mut menu);
        menu.headings = vec!["Go".into(), title, "Find".into(), "App".into()];
        menu
    }

    /// The Space menu's `◇ Plugins` group (PC3, `plugin-views.md` §12.3):
    /// the commands of enabled, idle plugins, six rows at most (five and
    /// `more in the palette` with seven or more). It gives way from the
    /// bottom when the menu would be taller than the screen less two rows,
    /// and goes whole below a blank, its heading and one row. Nothing at
    /// all without a runnable command.
    fn command_group(&self, menu: &mut qm::Menu) {
        use crate::tools::plugin_tab::{clean_title, marker};
        let ready: Vec<_> = self
            .plugin_commands()
            .into_iter()
            .filter(|(_, s)| *s == crate::app::plugin_commands::CmdState::Ready)
            .map(|(r, _)| r)
            .collect();
        if ready.is_empty() {
            return;
        }
        // Lines the App column has now (a group's heading takes two).
        let app_lines = menu.column(3).count()
            + 2 * menu
                .group_headings
                .iter()
                .filter(|(c, _, _)| *c == 3)
                .count();
        let room = match self.overlay_screen() {
            // Edge and column titles take two of the menu's rows.
            Some(s) => usize::from(s.height.saturating_sub(2))
                .saturating_sub(2)
                .saturating_sub(app_lines),
            None => usize::MAX,
        };
        // A blank and the heading, then at least one row.
        if room < 3 {
            return;
        }
        let rows = (room - 2).min(crate::app::plugin_commands::SPACE_ROWS);
        let (shown, cue) = if ready.len() > rows {
            (rows - 1, true)
        } else {
            (ready.len(), false)
        };
        let column = self.screen.map_or(25, |s| {
            s.width.min(crate::ui::quick_menu::SPACE_MAX_WIDTH) / 4
        });
        let mark = marker(&self.theme);
        menu.group_headings
            .push((3, menu.rows.len(), format!("{mark} Plugins")));
        let titles: Vec<String> = ready
            .iter()
            .take(shown)
            .map(|r| hexe_core::plugin::clean_text(&r.title, 64))
            .collect();
        for (r, title) in ready.iter().zip(&titles) {
            // Two shown rows with one title are told apart by the plugin.
            let twin = titles.iter().filter(|t| *t == title).count() > 1;
            let text = if twin {
                format!(
                    "{}: {title}",
                    crate::ui::ellipsize(&clean_title(&r.plugin, 64), 8)
                )
            } else {
                title.clone()
            };
            let name = format!(
                "{mark} {}",
                crate::ui::ellipsize(&text, column.saturating_sub(4))
            );
            menu.rows.push(Row::new(
                Action::PluginCommand {
                    plugin: r.plugin.clone(),
                    command: r.id.clone(),
                },
                name,
                3,
            ));
        }
        if cue {
            // The row's own cue takes two cells: the long form needs 22.
            let text = if column < 22 {
                "more · palette"
            } else {
                "more in the palette"
            };
            // An empty plugin: the palette on every command.
            menu.rows.push(Row::new(
                Action::PluginCommand {
                    plugin: String::new(),
                    command: String::new(),
                },
                text.to_owned(),
                3,
            ));
        }
    }

    /// The Act group's title and the menu its verbs are looked up in: the
    /// marked set's menu in Mark rows (`Act on 3 marked`), else the focused
    /// pane's context menu (`Act on #11`, a host, a finding); `Act · nothing
    /// selected` (and no menu) when there is nothing to act on.
    pub(crate) fn act_source(&self) -> (String, Option<crate::menu::Menu>) {
        let Some(tool) = self.active_tool() else {
            return (NOTHING_SELECTED.to_owned(), None);
        };
        let marked = crate::tools::marks_of(tool).marked_count();
        if marked > 0 {
            return (
                format!("Act on {marked} marked"),
                crate::tools::marks_of(tool).marked_menu(),
            );
        }
        let menu = self.selection_menu();
        let title = match crate::tools::graph_node_of(tool) {
            Some(entity) => match entity.node() {
                Some(hexe_core::graph::NodeId::Request(id)) => format!("Act on {id}"),
                _ => format!("Act on {}", super::pivot_entity_title(&entity)),
            },
            None if menu
                .as_ref()
                .is_some_and(|m| m.entries().iter().any(crate::menu::Entry::enabled)) =>
            {
                "Act on selection".to_owned()
            }
            None => NOTHING_SELECTED.to_owned(),
        };
        (title, menu)
    }

    /// Opens (or, pressed again, closes) the `kind` quick menu. Not while
    /// the palette, help, a dialog, the walkthrough or the project picker
    /// is open; a context menu gives way to it; over the Apprentice window
    /// it stacks (the window waits beneath, nothing is denied).
    pub(super) fn open_quick(&mut self, kind: QuickKind) {
        // The Space menu is refused in the modal insertion and resize modes
        // (a modal of their own, L21); Mark rows allows it (L22).
        if kind == QuickKind::Space && self.overlay.is_none() {
            let modal = if self.insertion.is_some() {
                Some("Insertion points")
            } else if matches!(self.mode, Some(ShellMode::Resize { .. })) {
                Some("Resize panes")
            } else {
                None
            };
            if let Some(mode) = modal {
                let esc = self.key_hint(&Action::Cancel);
                self.toast(
                    format!("{mode} is on · {esc} leaves it first"),
                    ToastLevel::Info,
                );
                return;
            }
        }
        match &self.overlay {
            Some(Overlay::Quick(q)) if q.kind == kind => {
                self.overlay = None;
                return;
            }
            Some(Overlay::Quick(_)) | Some(Overlay::Menu(_)) | None => {}
            Some(Overlay::Apprentice(_)) => {
                if let Some(Overlay::Apprentice(win)) = self.overlay.take() {
                    self.apprentice.beneath = Some(win);
                }
            }
            Some(_) => return,
        }
        self.pivot = None;
        if kind == QuickKind::Space {
            self.count_findings();
        }
        let menu = self.quick_rows(kind);
        // U6 review: with something selected the cursor starts on the
        // first verb that acts on it (starting on `Traffic` read as "you
        // are here").
        let selected = match kind {
            QuickKind::Space if self.act_source().0 != NOTHING_SELECTED => menu
                .column(1)
                .find(|(_, r)| r.enabled())
                .map(|(i, _)| i)
                .or_else(|| menu.first()),
            _ => menu.first(),
        };
        self.overlay = Some(Overlay::Quick(QuickMenu { kind, selected }));
        self.dirty = true;
    }

    /// The Space menu's Findings row reads the real count (U6 review): when
    /// the Findings tool has none yet (its first page never asked or not
    /// back), it asks the store now; the row fills in when the answer lands.
    fn count_findings(&mut self) {
        let i = ToolId::Findings.index();
        if self.engine.is_none()
            || self
                .tools
                .get(i)
                .is_none_or(|t| t.lens_data().and_then(|l| l.menu_count()).is_some())
        {
            return;
        }
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
            t.on_attach(&mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
    }

    /// Handles an action while a quick menu holds focus.
    pub(super) fn quick_action(&mut self, action: Action) {
        let Some(Overlay::Quick(q)) = &self.overlay else {
            return;
        };
        let kind = q.kind;
        let menu = self.quick_rows(kind);
        let at = menu.clamp(q.selected);
        // Tests: a row whose action is handled below before the row lookup
        // (another menu, the palette, help, quit, halt) still ran.
        #[cfg(test)]
        if menu
            .rows
            .iter()
            .any(|r| r.action == action && r.disabled.is_none())
            && matches!(
                action,
                Action::Shell(ShellCmd::GoMenu | ShellCmd::ModeMenu | ShellCmd::SpaceMenu)
                    | Action::CommandPalette
                    | Action::Help
                    | Action::Quit
                    | Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt)
            )
        {
            self.menu_runs.push(action.clone());
        }
        let next = match &action {
            Action::Shell(ShellCmd::GoMenu) => return self.open_quick(QuickKind::Go),
            Action::Shell(ShellCmd::ModeMenu) => return self.open_quick(QuickKind::Mode),
            Action::Shell(ShellCmd::SpaceMenu) => return self.open_quick(QuickKind::Space),
            Action::Cancel | Action::ContextMenuAt(_) => {
                self.overlay = None;
                return;
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, None | Some(HitTarget::Backdrop)) =>
            {
                self.overlay = None;
                return;
            }
            Action::ScrollUp => menu.step_in_column(at, false),
            Action::ScrollDown => menu.step_in_column(at, true),
            Action::Scroll { dir, .. } => menu.step_in_column(at, matches!(dir, ScrollDir::Down)),
            Action::FocusNext => menu.step(at, true),
            Action::FocusPrev => menu.step(at, false),
            // A3: the scroll bar moves the selection so the view starts
            // where it asks.
            Action::ScrollTo { offset, view, .. } => {
                crate::ui::quick_menu::select_for_view(kind, &menu, at, *offset, *view)
            }
            Action::ScrollTop | Action::PageUp => menu.edge(false),
            Action::ScrollBottom | Action::PageDown => menu.edge(true),
            Action::Shell(ShellCmd::ColumnNext) => menu.column_step(at, true),
            Action::Shell(ShellCmd::ColumnPrev) => menu.column_step(at, false),
            Action::Confirm => {
                if let Some(i) = at {
                    self.run_quick_row(&menu, i);
                }
                return;
            }
            // Deliberate global chords still work and replace the menu.
            Action::CommandPalette | Action::Help | Action::Quit => {
                self.overlay = None;
                self.apply_global(action);
                return;
            }
            // The panic key is never held up by a menu.
            Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt) => {
                self.apprentice_halt();
                return;
            }
            other => {
                // A row's own action (its click), else a key bound in the
                // menu's context.
                let chords = self.keymap.declared(kind.context(), other);
                let row = menu
                    .rows
                    .iter()
                    .position(|r| r.action == *other)
                    .or_else(|| menu.row_for(chords));
                if let Some(i) = row {
                    self.run_quick_row(&menu, i);
                }
                // Anything else is ignored: no fall-through to the pane.
                return;
            }
        };
        if let Some(Overlay::Quick(q)) = &mut self.overlay {
            q.selected = next;
        }
    }

    /// Runs row `i` of `menu`: a disabled row says why and stays open; else
    /// the menu closes and the row's action runs as if from the palette (a
    /// row that leaves the Apprentice window hides it; the Apprentice row
    /// brings it back).
    fn run_quick_row(&mut self, menu: &qm::Menu, i: usize) {
        let Some(row) = menu.rows.get(i) else {
            return;
        };
        if let Some(why) = &row.disabled {
            // A plugin's row says why in the words its button uses,
            // which name the plugin (QA-2551): label and reason are the
            // plugin's and must not read as hexe's.
            let own = match &row.action {
                Action::PluginView { action, .. } => self
                    .active_plugin_tab()
                    .and_then(|t| t.why_not(action, crate::tools::plugin_tab::marker(&self.theme))),
                _ => None,
            };
            let text = own.unwrap_or_else(|| format!("{} · {why}", row.name));
            self.toast(text, ToastLevel::Info);
            return;
        }
        let action = row.action.clone();
        #[cfg(test)]
        self.menu_runs.push(action.clone());
        self.overlay = None;
        // The window's toggle brings the window back (the lens row, AP3,
        // goes the general way: from the window it zooms).
        if action == Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle) {
            if self.apprentice.beneath.is_some() {
                self.apprentice_restore();
            } else {
                self.apprentice_open();
            }
            return;
        }
        self.apprentice_restore();
        self.from_palette = true;
        self.apply(action);
        self.from_palette = false;
    }

    // ---- shell commands ----------------------------------------------------

    /// Runs a [`ShellCmd`] outside a quick menu (a key, the palette).
    pub(super) fn shell_action(&mut self, cmd: ShellCmd) {
        match cmd {
            ShellCmd::GoMenu => self.open_quick(QuickKind::Go),
            ShellCmd::ModeMenu => self.open_quick(QuickKind::Mode),
            ShellCmd::SpaceMenu => self.open_quick(QuickKind::Space),
            ShellCmd::GoToId => self.open_go_to_id(),
            ShellCmd::SearchBodies => self.search_bodies(),
            ShellCmd::CopyAs => self.open_copy_as(),
            ShellCmd::BenchShow => self.show_bench(),
            ShellCmd::Back => {
                self.pop_lens_top();
            }
            ShellCmd::Projects => self.open_projects_menu(),
            ShellCmd::RecastNew => {
                self.select_tool(ToolId::Recast.tab());
                self.apply(Action::RecastNewTab);
            }
            ShellCmd::RitualNew => {
                self.select_tool(ToolId::Ritual.tab());
                self.apply(Action::Ritual(crate::action::RitualCmd::TabNew));
            }
            ShellCmd::Extensions => self.select_tool(ToolId::Extensions.tab()),
            ShellCmd::Bench(n) => self.open_bench(n),
            ShellCmd::RailToggle => self.rail_toggle(),
            ShellCmd::RailFocus => self.rail_focus(),
            ShellCmd::RailWider | ShellCmd::RailNarrower | ShellCmd::RailWidthReset => {
                self.resize_rail(cmd);
            }
            ShellCmd::MarkRows => self.toggle_mark_rows(),
            ShellCmd::ResizePanes => self.toggle_resize(),
            ShellCmd::MarkToggle
            | ShellCmd::MarkAll
            | ShellCmd::MarkClear
            | ShellCmd::MarkAct
            | ShellCmd::ResizeMove { .. }
            | ShellCmd::ResizeNext
            | ShellCmd::ResizePrev
            | ShellCmd::ResizeTurn
            | ShellCmd::ResizeReset => {
                let mode = self.key_hint(&Action::Shell(ShellCmd::ModeMenu));
                self.toast(
                    format!("That key works inside a mode · {mode} modes"),
                    ToastLevel::Info,
                );
            }
            // Only meaningful inside an open quick menu.
            ShellCmd::ColumnNext | ShellCmd::ColumnPrev => {}
            ShellCmd::FindingsMenu => self.open_findings_menu(),
            // Only meaningful inside the findings menu.
            ShellCmd::FindingsFilter => {}
            ShellCmd::TrafficLayout(l) => self.traffic_layout(l),
            ShellCmd::RecastLayout(l) => self.recast_layout(l),
        }
    }

    /// UX-01-03: returns the active tool's shown view to its top (closes an
    /// opened exchange, focus back on the list); false when it already was.
    pub(crate) fn pop_lens_top(&mut self) -> bool {
        let i = self.active;
        let popped = self
            .tools
            .view_mut(i)
            .and_then(|t| t.lens_data_mut())
            .is_some_and(|l| l.pop_top());
        if popped {
            self.dirty = true;
        }
        popped
    }

    /// UX-01-03: closes an opened exchange in both Traffic tools (a tutorial
    /// restart starts from the list).
    pub(crate) fn pop_traffic_tops(&mut self) {
        for tool in [ToolId::Proxy, ToolId::Logger] {
            if let Some(l) = self
                .tools
                .view_mut(tool.tab())
                .and_then(|t| t.lens_data_mut())
            {
                while l.drilled_in() && l.pop_top() {}
            }
        }
        self.dirty = true;
    }

    /// Opens Bench row `n` (`bench.open.N`): its tool, as it is. Navigation
    /// only: nothing is created, whatever the tool holds.
    fn open_bench(&mut self, n: usize) {
        match crate::shell::bench::BENCH.get(n) {
            Some(tool) => self.select_tool(tool.tab()),
            None => self.toast(format!("No bench item {}", n + 1), ToastLevel::Info),
        }
    }

    // ---- Space menu rows (U6) -----------------------------------------------

    /// `go to id…`: the prompt above the status line, when the focused view
    /// is a Traffic list.
    fn open_go_to_id(&mut self) {
        let here = |s: &Self| {
            s.active_tool()
                .is_some_and(|t| t.lens_data().is_some_and(|l| l.goes_to_id()))
        };
        if !here(self) {
            // CQ-8: it only said `works in Traffic`. It goes there now (the
            // Proxy history, as `proxy.show_history` does) and asks.
            self.overlay = None;
            self.apply(Action::Intercept(
                crate::tools::proxy::actions::InterceptCmd::ShowHistory,
            ));
            if !here(self) {
                self.toast("Go to id · works in Traffic", ToastLevel::Info);
                return;
            }
        }
        self.overlay = Some(Overlay::GoToId(qm::GoToPrompt::default()));
    }

    /// Handles an action while the `go to id…` prompt is open: typing,
    /// `Enter` (go), `Esc` or a click outside (close). Nothing reaches the
    /// pane underneath.
    pub(super) fn go_to_id_action(&mut self, action: Action) {
        let Some(Overlay::GoToId(p)) = &mut self.overlay else {
            return;
        };
        match &action {
            // A text field reads `Enter` itself (the text-entry stop).
            Action::Key(chord)
                if chord.key == crate::keymap::chord::Key::Enter
                    && chord.mods == crate::keymap::Mods::NONE =>
            {
                self.submit_go_to_id();
            }
            // E7, rule 12: the save prompt's field is a `Field(Path)`, so
            // Tab completes it (the dispatcher's role key).
            a if crate::dispatch::completes(&p.kind.role(), a) => {
                if p.kind == qm::PromptKind::SaveFile {
                    self.save_complete();
                }
            }
            // P0.4: while the prompt's command runs, typing is off.
            Action::Key(_) | Action::Paste(_) if p.busy => {}
            Action::Key(chord) => {
                if p.input.key(chord).is_some() {
                    p.error = None;
                    self.save_edited();
                }
            }
            Action::Paste(text) => {
                p.input.insert_str(text.lines().next().unwrap_or_default());
                p.error = None;
                self.save_edited();
            }
            Action::Cancel | Action::ContextMenuAt(_) => self.close_prompt(),
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, None | Some(HitTarget::Backdrop)) =>
            {
                self.close_prompt();
            }
            Action::Confirm => self.submit_go_to_id(),
            Action::CommandPalette | Action::Help | Action::Quit => {
                self.close_prompt();
                self.apply_global(action);
            }
            Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt) => self.apprentice_halt(),
            _ => {}
        }
    }

    /// Closes the one-line prompt; a pipe-to-shell command still running
    /// from it is cancelled (P0.4).
    fn close_prompt(&mut self) {
        if matches!(&self.overlay, Some(Overlay::GoToId(p)) if p.kind == qm::PromptKind::Pipe) {
            self.pipe_abandon();
        }
        self.var_value = None;
        self.save_abandon();
        self.overlay = None;
    }

    /// `Enter` in the `go to id…` prompt: a bad id stays with its reason;
    /// a row selected (or asked for) closes it; one the filter hides stays
    /// with that said.
    fn submit_go_to_id(&mut self) {
        let Some(Overlay::GoToId(p)) = &self.overlay else {
            return;
        };
        match p.kind {
            qm::PromptKind::Pipe => return self.submit_pipe(),
            qm::PromptKind::VarName => return self.submit_var_name(),
            qm::PromptKind::SaveFile => return self.submit_save(),
            qm::PromptKind::GoToId => {}
        }
        let id = match qm::parse_go_to_id(p.input.text()) {
            Ok(id) => id,
            Err(why) => {
                if let Some(Overlay::GoToId(p)) = &mut self.overlay {
                    p.error = Some(why.to_owned());
                }
                return;
            }
        };
        let id = hexe_core::history::HistoryId(id);
        let active = self.active;
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        let found = self
            .tools
            .view_mut(active)
            .and_then(|t| t.lens_data_mut())
            .map_or(crate::tools::GoTo::Unsupported, |l| l.go_to_id(id, &mut cx));
        self.run_requests(cx.take_requests(), active.slot());
        let error = match found {
            crate::tools::GoTo::Found | crate::tools::GoTo::Pending => None,
            // In the Proxy history the way to widen the filter is named
            // (CQ-8); the Logger has its own filters.
            crate::tools::GoTo::NotInFilter if active == ToolId::Proxy.tab() => {
                Some(crate::tools::proxy::table::not_in_filter_hint(id))
            }
            crate::tools::GoTo::NotInFilter => Some(crate::tools::proxy::table::not_in_filter(id)),
            crate::tools::GoTo::Unsupported => Some("works in Traffic".to_owned()),
        };
        match (error, &mut self.overlay) {
            (Some(e), Some(Overlay::GoToId(p))) => p.error = Some(e),
            (None, _) => self.overlay = None,
            _ => {}
        }
    }

    /// `search bodies`: the Traffic filter with body search on.
    fn search_bodies(&mut self) {
        let active = self.active;
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        let done = self
            .tools
            .view_mut(active)
            .and_then(|t| t.lens_data_mut())
            .is_some_and(|l| l.search_bodies(&mut cx));
        self.run_requests(cx.take_requests(), active.slot());
        if !done {
            self.toast("Search bodies · works in Traffic", ToastLevel::Info);
        }
    }

    /// `copy as…`: the copy rows of the selection's menu as a small menu
    /// (each row disabled with that menu's reason).
    fn open_copy_as(&mut self) {
        let (_, source) = self.act_source();
        let entries: Vec<crate::menu::Entry> = qm::COPY_AS
            .iter()
            .filter_map(|a| source.as_ref().and_then(|m| m.item(a)).cloned())
            .map(crate::menu::Entry::Item)
            .collect();
        if entries.is_empty() {
            self.toast("Copy as · nothing to copy here", ToastLevel::Info);
            return;
        }
        let mut menu = crate::menu::Menu::new(entries);
        menu.title = Some("Copy as".to_owned());
        // No target: a record arriving must not rebuild it into the whole
        // context menu (`refresh_menu`).
        menu.chain = self.tool_chain();
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// `bench`: the rail's bench when the rail is drawn, else the
    /// navigation menu, which lists the bench too.
    fn show_bench(&mut self) {
        if self.rail_shown() {
            self.rail_focus();
        } else {
            self.open_quick(QuickKind::Go);
        }
    }

    /// UX-03-08 #8: Open, New, Save as and Recent projects in one menu;
    /// Save as is disabled with its reason where it cannot run.
    fn open_projects_menu(&mut self) {
        use crate::menu::{Entry, Item};
        let why = self
            .disabled_actions()
            .into_iter()
            .find(|(id, _)| *id == Action::ProjectSaveAs.id())
            .map(|(_, why)| why);
        let entries: Vec<Entry> = vec![
            Item::new(Action::ProjectOpen).label("Open project…").into(),
            Item::new(Action::ProjectNew).label("New project…").into(),
            Item::new(Action::ProjectSaveAs)
                .label("Save project as…")
                .enabled_if(why.is_none(), why.unwrap_or_default())
                .into(),
            Item::new(Action::ProjectRecent)
                .label("Recent projects…")
                .into(),
        ];
        self.open_rows_menu(entries);
    }

    // ---- modes ---------------------------------------------------------------

    /// Leaves Mark rows or Resize panes, whichever is on (marks go; a
    /// changed split is saved once).
    pub fn leave_mode(&mut self) {
        match self.mode.take() {
            Some(ShellMode::MarkRows) => {
                if let Some(m) = self.tools.view_mut(self.active).and_then(|t| t.marks_mut()) {
                    let _ = m.mark(MarkCmd::Clear);
                }
            }
            Some(ShellMode::Resize { changed, .. }) => {
                if changed {
                    self.save_tool_layout(self.active);
                }
            }
            None => return,
        }
        self.dirty = true;
    }

    fn toggle_mark_rows(&mut self) {
        if self.mode == Some(ShellMode::MarkRows) {
            self.leave_mode();
            return;
        }
        if !self
            .active_tool()
            .is_some_and(|t| crate::tools::marks_of(t).marks_supported())
        {
            self.toast("This list has no marks", ToastLevel::Info);
            return;
        }
        self.leave_mode();
        self.leave_insertion();
        self.mode = Some(ShellMode::MarkRows);
        self.dirty = true;
    }

    fn toggle_resize(&mut self) {
        if matches!(self.mode, Some(ShellMode::Resize { .. })) {
            self.leave_mode();
            return;
        }
        let boundaries = self.boundaries();
        if boundaries.is_empty() {
            let why = self.no_split_reason();
            self.toast(format!("Resize panes · {why}"), ToastLevel::Info);
            return;
        }
        self.leave_mode();
        self.leave_insertion();
        // The gutter beside the focused pane, trailing side first. Where a
        // pane is not in the layout (a page on the left bar) or panes nest,
        // the numbers shift: a gutter the layout tree knows to be elsewhere
        // gives way to the one it names. One the tool draws itself (Cast
        // Settings) is not in the tree and counts as before.
        let tool = self.active_tool();
        let focus = tool.map_or(0, |t| t.panes().focus());
        let layout = tool.map(|t| t.panes().layout());
        let boundary = [focus, focus.saturating_sub(1)]
            .into_iter()
            .find(|b| {
                boundaries.contains(b)
                    && layout.and_then(|l| l.boundary_touches(*b, focus)) != Some(false)
            })
            .or_else(|| {
                let (b, _) = layout?.pane_boundary(focus)?;
                boundaries.contains(&b).then_some(b)
            })
            .or(boundaries.first().copied())
            .unwrap_or(0);
        self.mode = Some(ShellMode::Resize {
            boundary,
            changed: false,
            at_limit: false,
        });
        self.dirty = true;
    }

    /// Why Resize panes has nothing to move here (the active tool's words).
    pub(crate) fn no_split_reason(&self) -> &'static str {
        self.active_tool()
            .map_or("one pane here", |t| t.resizable().no_split_reason())
    }

    /// The split boundaries the active tool drew last frame, in order.
    pub(crate) fn boundaries(&self) -> Vec<usize> {
        let mut b: Vec<usize> = self.gutters.iter().map(|(b, _)| *b).collect();
        b.sort_unstable();
        b.dedup();
        b
    }

    /// Mark rows is on and the list's own text field (its filter, `/`) has
    /// the keys: the mode and its marks wait until the field closes
    /// (QA-1883).
    pub(crate) fn marks_paused(&self) -> bool {
        self.mode == Some(ShellMode::MarkRows) && self.tool_chain().contains(&Context::TextInput)
    }

    /// Gives the active mode first refusal on an action; true if consumed.
    pub(super) fn mode_handle(&mut self, action: &Action) -> bool {
        if self.marks_paused() {
            return false;
        }
        match self.mode {
            Some(ShellMode::MarkRows) => self.mark_handle(action),
            Some(ShellMode::Resize { boundary, .. }) => self.resize_handle(action, boundary),
            None => false,
        }
    }

    fn mark_handle(&mut self, action: &Action) -> bool {
        let active = self.active;
        match action {
            Action::Cancel | Action::Shell(ShellCmd::MarkRows) => self.leave_mode(),
            Action::Shell(ShellCmd::MarkToggle) => {
                if let Some(m) = self.tools.view_mut(active).and_then(|t| t.marks_mut()) {
                    let _ = m.mark(MarkCmd::Toggle);
                }
                // The cursor moves down one, so a run is `space space space`
                // (a tool whose toggle moves on itself is left alone).
                if !self
                    .active_tool()
                    .is_some_and(|t| crate::tools::marks_of(t).mark_advances())
                {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.view_mut(active) {
                        let _ = t.handle(&Action::ScrollDown, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), 0);
                }
            }
            Action::Shell(ShellCmd::MarkAll) => {
                let said = self
                    .tools
                    .view_mut(active)
                    .and_then(|t| t.marks_mut())
                    .and_then(|m| m.mark(MarkCmd::All));
                if let Some(text) = said {
                    self.toast(text, ToastLevel::Info);
                }
            }
            Action::Shell(ShellCmd::MarkClear) => {
                if let Some(m) = self.tools.view_mut(active).and_then(|t| t.marks_mut()) {
                    let _ = m.mark(MarkCmd::Clear);
                }
            }
            Action::Shell(ShellCmd::MarkAct) => self.open_marked_menu(),
            // A click marks the row it lands on (and moves the cursor there).
            // QA-1720: `route_mouse` only focuses the pane; the tool's own
            // click handling selects the row, so it runs before the toggle
            // (else the mark landed on the row selected before the click).
            Action::Click(at) if matches!(at.target, Some(HitTarget::Row { tool, .. }) if tool == active) =>
            {
                if self.route_mouse(action) == crate::tools::Handled::No {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(t) = self.tools.view_mut(active) {
                        let _ = t.handle(action, &mut cx);
                    }
                    self.run_requests(cx.take_requests(), 0);
                }
                // Only a row of the markable list takes the mark.
                if let Some(m) = self
                    .tools
                    .view_mut(active)
                    .and_then(|t| t.marks_mut())
                    .filter(|m| m.marks_supported())
                {
                    let _ = m.mark(MarkCmd::Toggle);
                }
            }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// `Act on N marked`: the list's own menu for the marked set.
    fn open_marked_menu(&mut self) {
        let menu = self
            .active_tool()
            .and_then(|t| crate::tools::marks_of(t).marked_menu());
        match menu {
            Some(mut menu) => {
                menu.chain = self.chain();
                menu.select_first();
                self.overlay = Some(Overlay::Menu(menu));
            }
            None => {
                let mark = self.key_hint(&Action::Shell(ShellCmd::MarkToggle));
                self.toast(
                    format!("Nothing marked · {mark} marks a row"),
                    ToastLevel::Info,
                );
            }
        }
    }

    /// After the tool ran an action in Mark rows: the mode ends once an
    /// action has used the marks (they are gone), or the focus left the list.
    pub(super) fn after_mode_action(&mut self, marked_before: usize) {
        // QA-1883: filtering (`/`) is not leaving the list; the marks are by
        // row id and survive the filter.
        if self.mode != Some(ShellMode::MarkRows) || self.marks_paused() {
            return;
        }
        let tool = self.active_tool();
        let supported = tool.is_some_and(|t| crate::tools::marks_of(t).marks_supported());
        let now = tool.map_or(0, |t| crate::tools::marks_of(t).marked_count());
        if !supported || (marked_before > 0 && now == 0) {
            self.leave_mode();
        }
    }

    fn resize_handle(&mut self, action: &Action, boundary: usize) -> bool {
        let active = self.active;
        let area = self.resize_area;
        let mut changed = false;
        let mut at_limit = false;
        let mut boundary = boundary;
        match action {
            Action::Cancel | Action::Shell(ShellCmd::ResizePanes) => {
                self.leave_mode();
                return true;
            }
            Action::Shell(ShellCmd::ResizeMove { dx, dy, far }) => {
                let (Some(area), Some(t)) = (area, self.tools.view_mut(active)) else {
                    return true;
                };
                let rows = t.resizable().split_boundary_horizontal(boundary, area);
                let steps = i32::from(if rows { *dy } else { *dx });
                if steps != 0 {
                    let cells = if *far { RESIZE_FAR } else { RESIZE_NEAR };
                    let before = t.resizable().split_ratio();
                    t.resizable_mut()
                        .resize_split(boundary, steps * cells, area);
                    // Nothing moved: the split is at a pane's minimum.
                    at_limit = t.resizable().split_ratio() == before;
                    changed = true;
                }
            }
            Action::Shell(ShellCmd::ResizeNext | ShellCmd::ResizePrev) => {
                let all = self.boundaries();
                let n = all.len();
                if n > 0 {
                    let at = all.iter().position(|b| *b == boundary).unwrap_or(0);
                    let next = if matches!(action, Action::Shell(ShellCmd::ResizeNext)) {
                        (at + 1) % n
                    } else {
                        (at + n - 1) % n
                    };
                    boundary = all.get(next).copied().unwrap_or(boundary);
                }
            }
            // A column's edge has nothing to turn (TRAFFICVIEW-8).
            Action::Shell(ShellCmd::ResizeTurn) | Action::SplitToggle
                if boundary >= crate::tools::COLUMN_BOUNDARY => {}
            Action::Shell(ShellCmd::ResizeTurn) | Action::SplitToggle => {
                // E3: Recast's turn picks a layout (and saves it).
                let turn = self
                    .tools
                    .view(active)
                    .and_then(|t| t.resizable().turn_command(area));
                if let Some(cmd) = turn {
                    self.shell_action(cmd);
                } else if let Some(t) = self.tools.view_mut(active) {
                    t.resizable_mut().toggle_split_at(boundary);
                    changed = true;
                }
            }
            Action::Shell(ShellCmd::ResizeReset) => {
                if let Some(t) = self.tools.view_mut(active) {
                    t.resizable_mut().reset_split(boundary);
                    changed = true;
                }
            }
            // Inside the mode a click on a gutter makes it the active one
            // (the press still starts a drag).
            Action::Click(at) => {
                if let Some((tool, b)) = at.target.as_ref().and_then(HitTarget::gutter) {
                    if tool == active && b < crate::shell::panel_edge::BUTTON {
                        boundary = b;
                    }
                }
                self.keep_boundary(boundary, false, false);
                return false;
            }
            _ => return false,
        }
        self.keep_boundary(boundary, changed, at_limit)
    }

    /// Stores the active boundary (whether a split moved, whether the last
    /// move hit the clamp) and consumes.
    fn keep_boundary(&mut self, boundary: usize, changed: bool, at_limit: bool) -> bool {
        if let Some(ShellMode::Resize {
            boundary: b,
            changed: c,
            at_limit: l,
        }) = &mut self.mode
        {
            *b = boundary;
            *c |= changed;
            *l = at_limit;
        }
        self.dirty = true;
        true
    }

    /// The chain a mode puts innermost, when one is on: Mark rows over the
    /// list (text entry swapped out), Resize panes alone.
    pub(super) fn mode_chain(&self) -> Option<Vec<Context>> {
        match self.mode? {
            // QA-1883: the list's filter field takes its keys while open.
            ShellMode::MarkRows if self.marks_paused() => Some(self.tool_chain()),
            ShellMode::MarkRows => {
                let mut chain = self.tool_chain();
                chain.retain(|c| !c.is_text_entry());
                chain.insert(0, Context::MarkRows);
                Some(chain)
            }
            ShellMode::Resize { .. } => Some(vec![Context::Resize]),
        }
    }
}

/// Most built-in tool rows the Space menu's App column takes (UX-03-02:
/// the peek and the view switch, then Scry's two rows).
const SPACE_TOOL_ROWS: usize = 6;
