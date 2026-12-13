//! Tab descriptors: everything the app knows *about* a tab, in one value
//! per tab (`docs/arch/tabs-and-views.md` section 6.3).
//!
//! A built-in tool module holds its own `DESCRIPTOR` next to its
//! [`ToolView`](super::ToolView) impl; the `builtin_tabs!` line in
//! `tools/mod.rs` is the only other place that names it. The tab bar, the
//! lens and view tables, the places, the bench, the navigation and Space
//! menu rows, the rail's counts, the Settings section and the
//! `[layout.<key>]` table are all read from descriptors, so adding a tab
//! adds no row anywhere else.
//!
//! Strings are `Cow<'static, str>`: a built-in's are borrowed constants, a
//! plugin tab's (TV3) are owned.

use std::borrow::Cow;

use super::{Hint, ToolId};
use crate::action::{Action, Category};
use crate::config::schema::SectionId;
use crate::keymap::Context;
use crate::shell::lens::{Lens, LensView};

/// What the app knows about one tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabDescriptor {
    /// The tab title (tab bar, menus).
    pub title: Cow<'static, str>,
    /// The tab-level keybinding context (`[proxy]`, `[recast]`, …), if any.
    pub keymap_context: Option<Context>,
    /// Stable lowercase key of the tab's `[layout.<key>]` config table
    /// (split pane persistence). Independent of the title, so a rename
    /// never moves a saved layout.
    pub layout_key: Cow<'static, str>,
    /// The action category the tab owns, if it has one (its palette rows
    /// come first while the tab is active).
    pub category: Option<Category>,
    /// The Settings section `Open settings for this tool` goes to.
    pub settings_section: Option<SectionId>,
    /// Where the tab shows in the lens shell: the lenses it is the home of
    /// and the views it shows.
    pub lens: Cow<'static, [LensPlacement]>,
    /// `Some` when the tab's work in progress is on the Bench (shell.md
    /// L10): it gets a rail row with its item count, a navigation-menu row
    /// and, while it holds nothing, the shared empty state described here
    /// ([`crate::shell::bench::render_empty`]).
    pub bench: Option<BenchEntry>,
    /// The tab's `Go to …` rows in the navigation menu, the Space menu and
    /// the lens menu.
    pub palette: Cow<'static, [PaletteEntry]>,
}

/// What a Bench tab shows while it holds no item: the shared empty state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchEntry {
    /// The first line (`Recast is empty`).
    pub empty_title: Cow<'static, str>,
    /// What goes there; `{action.id}` marks are filled with live keys.
    pub empty_what: Cow<'static, str>,
    /// Up to three actions that create the first item when run from the
    /// empty tab. Each shows its live key and is a click target for the
    /// same action; one with no binding in the tab's key chain is left out.
    pub hints: Cow<'static, [Hint]>,
}

impl BenchEntry {
    /// An entry reading `empty_title`, then `empty_what`, then `hints`.
    pub const fn new(
        empty_title: &'static str,
        empty_what: &'static str,
        hints: &'static [Hint],
    ) -> Self {
        Self {
            empty_title: Cow::Borrowed(empty_title),
            empty_what: Cow::Borrowed(empty_what),
            hints: Cow::Borrowed(hints),
        }
    }
}

/// One place a tab takes in the lens shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LensPlacement {
    /// The lens.
    pub lens: Lens,
    /// The view of the lens the tab shows; `None` makes the tab the lens's
    /// home, the one `Go to <lens>` opens.
    pub view: Option<LensView>,
    /// The view's switcher label (`proxy`); empty for a home.
    pub label: Cow<'static, str>,
    /// The action that shows it, from any tab.
    pub action: Action,
    /// What the lens counts. On a view: its own count while the tab shows
    /// ([`Count::None`]: the home's count stands).
    pub count: Count,
}

impl LensPlacement {
    /// The tab is `lens`'s home: `action` opens the lens, `count` is the
    /// number on its rail and menu rows.
    pub const fn home(lens: Lens, action: Action, count: Count) -> Self {
        Self {
            lens,
            view: None,
            label: Cow::Borrowed(""),
            action,
            count,
        }
    }

    /// The tab shows `view` of `lens`, called `label` in the switcher and
    /// shown by `action`.
    pub const fn view(lens: Lens, view: LensView, label: &'static str, action: Action) -> Self {
        Self {
            lens,
            view: Some(view),
            label: Cow::Borrowed(label),
            action,
            count: Count::None,
        }
    }

    /// [`LensPlacement::view`] that counts for the lens by itself while its
    /// tab shows.
    pub const fn counted_view(
        lens: Lens,
        view: LensView,
        label: &'static str,
        action: Action,
        count: Count,
    ) -> Self {
        Self {
            lens,
            view: Some(view),
            label: Cow::Borrowed(label),
            action,
            count,
        }
    }
}

/// Where a tab's number comes from (rail rows, navigation and Space menus).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// The row counts nothing.
    None,
    /// The tab's own [`LensData::menu_count`](super::LensData::menu_count).
    Tool,
    /// The rows of the proxy history.
    ProxyHistory,
    /// The intercept queue's pending messages.
    ProxyPending,
    /// The out-of-band interactions not seen yet.
    OastUnseen,
    /// The Apprentice's handoffs waiting for the user.
    ApprenticeNeeds,
}

/// The list a [`PaletteEntry`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoList {
    /// The navigation menu's left column and the Space menu's Go group
    /// under the classic shell (shell.md L20 "Classic shell").
    Tabs,
    /// The navigation menu's right column (both shells): tools and pages.
    Pages,
    /// The Space menu's App group (both shells).
    App,
    /// The Space menu's App group, lens shell only (before [`GoList::App`]).
    AppLens,
    /// The lens menu's places: the tabs with no lens (shell.md L13). The
    /// row reads `Go to <label>`.
    Place,
}

/// One `Go to …` row of a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    /// The list the row is in.
    pub list: GoList,
    /// The row's place in its list: lowest first, ties in tab order.
    pub rank: u8,
    /// The row's name.
    pub label: Cow<'static, str>,
    /// What the row runs.
    pub action: Action,
    /// The number the row shows.
    pub count: Count,
}

impl PaletteEntry {
    /// A row of `list` at `rank`, called `label`, running `action`, with no
    /// count.
    pub const fn new(list: GoList, rank: u8, label: &'static str, action: Action) -> Self {
        Self {
            list,
            rank,
            label: Cow::Borrowed(label),
            action,
            count: Count::None,
        }
    }

    /// [`PaletteEntry::new`] showing `count`.
    pub const fn counted(
        list: GoList,
        rank: u8,
        label: &'static str,
        action: Action,
        count: Count,
    ) -> Self {
        Self {
            list,
            rank,
            label: Cow::Borrowed(label),
            action,
            count,
        }
    }
}

/// A descriptor string as a `&'static str` (usable in `const` tables).
// `&Cow` on purpose: `Cow`'s `Deref` is not `const`, this is.
#[allow(clippy::ptr_arg)]
pub const fn text(s: &'static Cow<'static, str>) -> &'static str {
    match s {
        Cow::Borrowed(s) => s,
        Cow::Owned(s) => s.as_str(),
    }
}

/// A descriptor list as a `&'static` slice (usable in `const` tables).
// `&Cow` on purpose: `Cow`'s `Deref` is not `const`, this is.
#[allow(clippy::ptr_arg)]
pub const fn list<T: Clone>(l: &'static Cow<'static, [T]>) -> &'static [T] {
    match l {
        Cow::Borrowed(l) => l,
        Cow::Owned(l) => l.as_slice(),
    }
}

/// The built-in tab that is `lens`'s home, with its placement.
pub const fn lens_home(lens: Lens) -> Option<(ToolId, &'static LensPlacement)> {
    let mut t = 0;
    while t < ToolId::ALL.len() {
        let tool = ToolId::ALL[t];
        let places = list(&tool.desc().lens);
        let mut i = 0;
        while i < places.len() {
            let p = &places[i];
            if p.view.is_none() && p.lens as u8 == lens as u8 {
                return Some((tool, p));
            }
            i += 1;
        }
        t += 1;
    }
    None
}

/// The built-in tab that shows `view`, with its placement.
pub const fn lens_view(view: LensView) -> Option<(ToolId, &'static LensPlacement)> {
    let mut t = 0;
    while t < ToolId::ALL.len() {
        let tool = ToolId::ALL[t];
        let places = list(&tool.desc().lens);
        let mut i = 0;
        while i < places.len() {
            let p = &places[i];
            if let Some(v) = p.view {
                if v as u8 == view as u8 {
                    return Some((tool, p));
                }
            }
            i += 1;
        }
        t += 1;
    }
    None
}

/// The built-in tabs whose work in progress is on the bench, in tab order
/// (shell.md L10). `N` must be their number: a wrong `N` fails the build.
pub const fn bench_tools<const N: usize>() -> [ToolId; N] {
    let mut out = [ToolId::ALL[0]; N];
    let (mut t, mut n) = (0, 0);
    while t < ToolId::ALL.len() {
        let tool = ToolId::ALL[t];
        if tool.desc().bench.is_some() {
            assert!(n < N, "more bench tabs than the table holds");
            out[n] = tool;
            n += 1;
        }
        t += 1;
    }
    assert!(n == N, "fewer bench tabs than the table holds");
    out
}

/// The built-in tabs' rows of `list`, in the list's order: by rank, ties
/// in tab order.
pub fn go_rows(list: GoList) -> Vec<(ToolId, &'static PaletteEntry)> {
    let mut rows: Vec<(ToolId, &'static PaletteEntry)> = ToolId::ALL
        .into_iter()
        .flat_map(|t| {
            self::list(&t.desc().palette)
                .iter()
                .filter(move |e| e.list == list)
                .map(move |e| (t, e))
        })
        .collect();
    // Stable: equal ranks keep the tab order.
    rows.sort_by_key(|(_, e)| e.rank);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::all_tools;
    use crate::tools::tab::{TabId, TabKey};

    #[test]
    fn every_builtin_registers_with_its_own_descriptor() {
        let tabs = all_tools();
        for tool in ToolId::ALL {
            let entry = TabId::from_slot(tool.index()).and_then(|id| tabs.get(id));
            assert_eq!(entry.map(|e| &e.desc), Some(tool.desc()), "{tool:?}");
            assert_eq!(tabs.desc(tool.index()), Some(tool.desc()));
            // The descriptor and the view agree on the keymap context.
            let view = tabs.builtin(tool);
            assert_eq!(
                view.and_then(|v| v.tool_context()),
                tool.desc().keymap_context,
                "{tool:?}"
            );
            // `[layout.<key>]` is a bare lowercase TOML key and the tab's
            // string form.
            let key = tool.config_id();
            assert!(!key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase()));
            assert_eq!(TabKey::Builtin(tool).to_string(), key);
            assert!(!tool.title().is_empty());
        }
        assert!(tabs.desc(ToolId::ALL.len()).is_none());
    }

    #[test]
    fn layout_keys_and_titles_are_unique() {
        let keys: std::collections::HashSet<&str> =
            ToolId::ALL.iter().map(|t| t.config_id()).collect();
        assert_eq!(keys.len(), ToolId::ALL.len());
        let titles: std::collections::HashSet<&str> =
            ToolId::ALL.iter().map(|t| t.title()).collect();
        assert_eq!(titles.len(), ToolId::ALL.len());
    }

    #[test]
    fn every_lens_has_one_home_and_every_view_one_tab() {
        let placements = || {
            ToolId::ALL
                .into_iter()
                .flat_map(|t| list(&t.desc().lens).iter().map(move |p| (t, p)))
        };
        for lens in Lens::ALL {
            let homes: Vec<ToolId> = placements()
                .filter(|(_, p)| p.view.is_none() && p.lens == lens)
                .map(|(t, _)| t)
                .collect();
            assert_eq!(homes.len(), 1, "{lens:?}");
            assert_eq!(lens_home(lens).map(|(t, _)| t), homes.first().copied());
            for view in lens.views() {
                let shown: Vec<(ToolId, Lens)> = placements()
                    .filter(|(_, p)| p.view == Some(*view))
                    .map(|(t, p)| (t, p.lens))
                    .collect();
                let tool = lens_view(*view).map(|(t, _)| t);
                assert_eq!(
                    shown,
                    tool.map(|t| (t, lens)).into_iter().collect::<Vec<_>>()
                );
            }
        }
        // No placement names a view its lens does not list, and a view has
        // a label where a home has none.
        for (tool, p) in placements() {
            match p.view {
                Some(v) => {
                    assert!(p.lens.views().contains(&v), "{tool:?} {v:?}");
                    assert!(!p.label.is_empty(), "{tool:?} {v:?}");
                }
                None => assert!(p.label.is_empty(), "{tool:?}"),
            }
        }
    }

    #[test]
    fn a_tab_is_a_place_exactly_when_it_has_no_lens() {
        let places: Vec<ToolId> = go_rows(GoList::Place).into_iter().map(|(t, _)| t).collect();
        for tool in ToolId::ALL {
            let lensed = !tool.desc().lens.is_empty();
            assert_eq!(places.contains(&tool), !lensed, "{tool:?}");
        }
    }

    #[test]
    fn rows_sort_by_rank_then_tab_order_and_menu_rows_are_bindable() {
        for l in [
            GoList::Tabs,
            GoList::Pages,
            GoList::App,
            GoList::AppLens,
            GoList::Place,
        ] {
            let rows = go_rows(l);
            assert!(!rows.is_empty(), "{l:?}");
            for pair in rows.windows(2) {
                let [(a, x), (b, y)] = pair else {
                    continue;
                };
                assert!(
                    (x.rank, a.index()) <= (y.rank, b.index()),
                    "{l:?}: {a:?} before {b:?}"
                );
            }
            for (tool, e) in rows {
                // A menu row has a letter, so its action must be bindable; a
                // place is picked from a list (`tab.select.N` stops at 9).
                assert!(l == GoList::Place || e.action.is_bindable(), "{tool:?}");
                assert!(!e.label.is_empty(), "{tool:?} {l:?}");
            }
        }
    }

    #[test]
    fn an_owned_descriptor_reads_like_a_borrowed_one() {
        // What a plugin tab (TV3) supplies: runtime strings.
        let desc: &'static TabDescriptor = Box::leak(Box::new(TabDescriptor {
            title: Cow::Owned("JWT claims".to_owned()),
            layout_key: Cow::Owned("plugin-jwt-claims".to_owned()),
            lens: Cow::Owned(vec![LensPlacement::counted_view(
                Lens::Traffic,
                LensView::All,
                "claims",
                Action::Help,
                Count::Tool,
            )]),
            palette: Cow::Owned(vec![PaletteEntry::counted(
                GoList::Place,
                9,
                "JWT claims",
                Action::Help,
                Count::Tool,
            )]),
            ..ToolId::Extensions.desc().clone()
        }));
        assert_eq!(text(&desc.title), "JWT claims");
        assert_eq!(text(&desc.layout_key), "plugin-jwt-claims");
        assert_eq!(list(&desc.lens).len(), 1);
        assert_eq!(list(&desc.lens).first().map(|p| p.count), Some(Count::Tool));
        assert_eq!(
            list(&desc.palette).first().map(|e| e.count),
            Some(Count::Tool)
        );
    }
}

/// Descriptors through the real app: the tab bar, the layout key and the
/// Settings section come from the registry's entry, not from the view.
#[cfg(test)]
mod app_tests {
    use super::*;
    use crate::action::SettingsCmd;
    use crate::hit::HitTarget;
    use crate::testkit::App;
    use crate::tools::tab::{TabId, TabKey};
    use crate::tools::{PaneSet, PaneSpec, Split, ToolView};

    const PANES: &[PaneSpec] = &[PaneSpec {
        title: "Probe",
        context: Context::List,
        empty: &["probe"],
        hints: &[],
    }];

    /// A stand-in for a plugin's tab; its view claims to be Extensions.
    #[derive(Debug)]
    struct Probe(PaneSet);

    impl ToolView for Probe {
        fn id(&self) -> ToolId {
            ToolId::Extensions
        }
        fn panes(&self) -> &PaneSet {
            &self.0
        }
        fn panes_mut(&mut self) -> &mut PaneSet {
            &mut self.0
        }
    }

    /// Registers a plugin tab with its own descriptor; gives its slot.
    fn add(app: &mut App, view: &str, title: &str) -> TabId {
        let key = match TabKey::plugin("demo", view) {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let desc = TabDescriptor {
            title: Cow::Owned(title.to_owned()),
            keymap_context: None,
            layout_key: Cow::Owned(format!("plugin-demo-{view}")),
            category: None,
            settings_section: Some(SectionId::Jobs),
            lens: Cow::Borrowed(&[]),
            bench: None,
            palette: Cow::Borrowed(&[]),
        };
        let probe = Box::new(Probe(PaneSet::new(PANES, Split::Rows(&[100]))));
        match app.state.tools.register_with(key, desc, probe) {
            Ok(id) => id,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn the_tab_bar_and_settings_read_the_registered_descriptor() {
        // ST0.b: classic-only, delete with the classic shell
        let mut app = App::sized(400, 30);
        app.classic();
        let slot = add(&mut app, "claims", "JWT claims");
        app.act(Action::SelectTab(slot));
        assert_eq!(app.state.active, slot);
        // The title is the descriptor's, not the view's (`Extensions`).
        let at = app.find(|t| *t == HitTarget::Tab(slot));
        let row: String = app
            .screen()
            .lines()
            .nth(usize::from(at.1))
            .unwrap_or("")
            .into();
        assert!(row.contains(" JWT claims "), "{row}");
        let desc = app.state.tools.desc(slot);
        assert_eq!(
            desc.map(|d| d.layout_key.as_ref()),
            Some("plugin-demo-claims")
        );
        // `Open settings for this tool` goes to the descriptor's section.
        app.act(Action::Settings(SettingsCmd::ShowForTool));
        app.settle();
        let mut want = App::sized(400, 30);
        want.classic();
        add(&mut want, "claims", "JWT claims");
        want.act(Action::Settings(SettingsCmd::OpenSection(SectionId::Jobs)));
        want.settle();
        assert_eq!(app.active(), ToolId::Settings);
        assert_eq!(app.screen(), want.screen());
    }

    /// TV1 review: with the active slot empty the strip was handed the slot
    /// number as a position, which scrolled an overflowing bar to its end.
    #[test]
    fn an_empty_active_slot_leaves_the_tab_bar_at_its_start() {
        // ST0.b: classic-only, delete with the classic shell
        let mut app = App::sized(80, 30);
        app.classic();
        let gone = add(&mut app, "gone", "Gone");
        let live = add(&mut app, "live", "Live");
        assert!(app.state.tools.unregister(gone).is_some());
        app.state.active = gone;
        app.state.dirty = true;
        app.settle();
        let tabs: Vec<TabId> = app
            .hits()
            .regions()
            .iter()
            .filter_map(|(_, t)| match t {
                HitTarget::Tab(i) => Some(*i),
                _ => None,
            })
            .collect();
        assert!(tabs.contains(&TabId(0)), "{tabs:?}");
        assert!(!tabs.contains(&live), "{tabs:?}");
        assert!(!tabs.contains(&gone), "{tabs:?}");
    }

    /// TV2 review: a lens's count comes from built-in tabs only. A plugin
    /// tab whose descriptor claims a counted view of a lens (here Logger's
    /// own descriptor, Traffic › `all`) leaves the lens's home count alone.
    #[test]
    fn a_plugin_tab_never_supplies_a_lens_count() {
        use crate::shell::lens::Lens;
        let mut app = App::sized(120, 30);
        app.state.proxy.history = Some(42);
        let key = match TabKey::plugin("demo", "counts") {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let probe = Box::new(Probe(PaneSet::new(PANES, Split::Rows(&[100]))));
        let desc = ToolId::Logger.desc().clone();
        assert!(desc.lens.iter().any(|p| p.count != Count::None));
        let id = match app.state.tools.register_with(key, desc, probe) {
            Ok(id) => id,
            Err(e) => panic!("{e}"),
        };
        app.state.active = id;
        assert_eq!(app.state.lens_count(Lens::Traffic), Some(42));
    }
}
