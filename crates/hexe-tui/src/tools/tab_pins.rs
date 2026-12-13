//! Pins of every per-tab table as it stood before the tab descriptors
//! (TV2, `docs/arch/tabs-and-views.md` section 6.3): tab metadata, the lens
//! and view tables, the places, the navigation and Space menu rows with
//! their counts, the rail's count sources and the Settings section of each
//! tool. Written against the old constants, row for row, and kept: the
//! derived tables must give exactly these values. (One line changed with
//! the refactor: `ToolId::category()`, which nothing else called, is now
//! read as `ToolId::desc().category`.)

use crate::action::{
    Action, CanaryCmd, Category, FindingsCmd, InterceptCmd, JobsCmd, OastCmd, ScannerCmd,
    SettingsCmd, TargetCmd,
};
use crate::apprentice::{ApprenticeCmd, LensTab};
use crate::config::schema::SectionId;
use crate::keymap::Context;
use crate::shell::lens::{places, Lens, LensView, Placement, LENSES, VIEWS};
use crate::shell::quick_menu::ShellCmd;
use crate::shell::quick_menu::{go_page_rows, go_tool_rows, space_app_rows, QuickKind};
use crate::testkit::App;
use crate::tools::{all_tools, ToolId};

/// A tab's pinned metadata: tool, title, layout key, category, context.
type TabRow = (
    ToolId,
    &'static str,
    &'static str,
    Option<Category>,
    Option<Context>,
);

/// A lens's pinned row: lens, id, title, tool, views, placement, action.
type LensRow = (
    Lens,
    &'static str,
    &'static str,
    ToolId,
    &'static [LensView],
    Placement,
    Action,
);

fn tab(t: ToolId) -> Action {
    Action::SelectTab(t.tab())
}

#[test]
fn tab_metadata_is_pinned() {
    use ToolId as T;
    let want: [TabRow; 16] = [
        (T::Dashboard, "Dashboard", "dashboard", None, None),
        (
            T::Proxy,
            "Proxy",
            "proxy",
            Some(Category::Proxy),
            Some(Context::Proxy),
        ),
        (
            T::Recast,
            "Recast",
            "recast",
            Some(Category::Recast),
            Some(Context::Recast),
        ),
        (
            T::Ritual,
            "Ritual",
            "ritual",
            Some(Category::Ritual),
            Some(Context::Ritual),
        ),
        (
            T::Target,
            "Target",
            "target",
            Some(Category::Target),
            Some(Context::Target),
        ),
        (
            T::Scanner,
            "Scanner",
            "scanner",
            None,
            Some(Context::Scanner),
        ),
        (
            T::Transmuter,
            "Transmuter",
            "transmuter",
            Some(Category::Transmuter),
            Some(Context::Transmuter),
        ),
        (
            T::Scry,
            "Scry",
            "scry",
            Some(Category::Scry),
            Some(Context::Scry),
        ),
        (
            T::Logger,
            "Logger",
            "logger",
            Some(Category::Logger),
            Some(Context::Logger),
        ),
        (
            T::Findings,
            "Findings",
            "findings",
            Some(Category::Findings),
            Some(Context::Findings),
        ),
        (
            T::Tools,
            "Tools",
            "tools",
            Some(Category::Tools),
            Some(Context::Jobs),
        ),
        (
            T::Oast,
            "Oracle",
            "oast",
            Some(Category::Oracle),
            Some(Context::Oracle),
        ),
        (
            T::Canary,
            "Canary",
            "canary",
            Some(Category::Canary),
            Some(Context::Canary),
        ),
        (
            T::Extensions,
            "Extensions",
            "extensions",
            None,
            Some(Context::Extensions),
        ),
        (
            T::Settings,
            "Settings",
            "settings",
            Some(Category::Settings),
            Some(Context::Settings),
        ),
        (
            T::Apprentice,
            "Apprentice",
            "apprentice",
            Some(Category::Apprentice),
            Some(Context::ApprenticeInbox),
        ),
    ];
    let tabs = all_tools();
    assert_eq!(ToolId::ALL.len(), want.len());
    for (i, (tool, title, config_id, category, context)) in want.into_iter().enumerate() {
        assert_eq!(ToolId::ALL.get(i), Some(&tool), "tab order");
        assert_eq!(tool.index(), i, "{tool:?}");
        assert_eq!(tool.title(), title, "{tool:?}");
        assert_eq!(tool.config_id(), config_id, "{tool:?}");
        assert_eq!(tool.desc().category, category, "{tool:?}");
        let view = tabs.builtin(tool);
        assert_eq!(view.map(|v| v.id()), Some(tool));
        assert_eq!(view.map(|v| v.title()), Some(title), "{tool:?}");
        assert_eq!(view.and_then(|v| v.tool_context()), context, "{tool:?}");
    }
}

#[test]
fn the_lens_table_is_pinned() {
    use LensView as V;
    use Placement::{Bottom, Top};
    use ToolId as T;
    let want: [LensRow; 7] = [
        (
            Lens::Traffic,
            "traffic",
            "Traffic",
            T::Proxy,
            &[V::All, V::Proxy, V::Sockets],
            Top,
            Action::Intercept(InterceptCmd::ShowHistory),
        ),
        (
            Lens::Held,
            "held",
            "Held",
            T::Proxy,
            &[],
            Top,
            Action::Intercept(InterceptCmd::ShowIntercept),
        ),
        (
            Lens::Map,
            "map",
            "Map",
            T::Target,
            &[V::Surface, V::Scope, V::Creds],
            Top,
            tab(T::Target),
        ),
        (
            Lens::Findings,
            "findings",
            "Findings",
            T::Findings,
            &[],
            Top,
            Action::Findings(FindingsCmd::Show),
        ),
        (
            Lens::Signals,
            "signals",
            "Signals",
            T::Oast,
            &[V::Oracle, V::Canary],
            Top,
            Action::Oast(OastCmd::Show),
        ),
        (
            Lens::Jobs,
            "jobs",
            "Jobs",
            T::Tools,
            &[V::Tools, V::Scans],
            Top,
            Action::Jobs(JobsCmd::Show),
        ),
        (
            Lens::Apprentice,
            "apprentice",
            "Apprentice",
            T::Apprentice,
            &[V::Inbox, V::Thread, V::Activity, V::Cage, V::Memory],
            Bottom,
            Action::Apprentice(ApprenticeCmd::Show),
        ),
    ];
    assert_eq!(LENSES.len(), want.len());
    for (def, (lens, id, title, tool, views, placement, opens)) in LENSES.iter().zip(want) {
        assert_eq!(def.lens, lens);
        assert_eq!(def.id, id);
        assert_eq!(def.action_id, format!("lens.{id}"));
        assert_eq!(def.title, title);
        assert_eq!(def.go_title, format!("Go to {title}"));
        assert_eq!(def.tool, tool, "{lens:?}");
        assert_eq!(def.views, views, "{lens:?}");
        assert_eq!(def.placement, placement, "{lens:?}");
        assert_eq!(lens.opens(), opens, "{lens:?}");
    }
    assert_eq!(Lens::ALL.map(|l| l.def().lens), Lens::ALL);
}

#[test]
fn the_view_table_is_pinned() {
    use LensView as V;
    use ToolId as T;
    let apprentice = |t: LensTab| Action::Apprentice(ApprenticeCmd::View(t));
    let want: [(V, &str, T, Action); 15] = [
        (V::All, "all", T::Logger, tab(T::Logger)),
        (
            V::Proxy,
            "proxy",
            T::Proxy,
            Action::Intercept(InterceptCmd::ShowHistory),
        ),
        (
            V::Sockets,
            "sockets",
            T::Proxy,
            Action::Intercept(InterceptCmd::ShowWebSockets),
        ),
        (
            V::Surface,
            "surface",
            T::Target,
            Action::Target(TargetCmd::ShowSiteMap),
        ),
        (
            V::Scope,
            "scope",
            T::Target,
            Action::Target(TargetCmd::ShowScope),
        ),
        (
            V::Creds,
            "creds",
            T::Target,
            Action::Target(TargetCmd::ShowCredentials),
        ),
        (V::Oracle, "oracle", T::Oast, Action::Oast(OastCmd::Show)),
        (
            V::Canary,
            "canary",
            T::Canary,
            Action::Canary(CanaryCmd::Show),
        ),
        (V::Tools, "tools", T::Tools, Action::Jobs(JobsCmd::Show)),
        (
            V::Scans,
            "scans",
            T::Scanner,
            Action::Scanner(ScannerCmd::Show),
        ),
        (V::Inbox, "inbox", T::Apprentice, apprentice(LensTab::Inbox)),
        (
            V::Thread,
            "thread",
            T::Apprentice,
            apprentice(LensTab::Thread),
        ),
        (
            V::Activity,
            "activity",
            T::Apprentice,
            apprentice(LensTab::Activity),
        ),
        (V::Cage, "cage", T::Apprentice, apprentice(LensTab::Cage)),
        (
            V::Memory,
            "memory",
            T::Apprentice,
            apprentice(LensTab::Memory),
        ),
    ];
    assert_eq!(VIEWS.len(), want.len());
    for (def, (view, label, tool, action)) in VIEWS.iter().zip(want) {
        assert_eq!(def.view, view);
        assert_eq!(def.label, label, "{view:?}");
        assert_eq!(def.tool, tool, "{view:?}");
        assert_eq!(view.label(), label, "{view:?}");
        assert_eq!(view.def().tool, tool, "{view:?}");
        assert_eq!(view.action(), action, "{view:?}");
    }
}

#[test]
fn the_places_are_pinned() {
    use ToolId as T;
    let want = vec![
        (T::Recast, Action::SwitchToRecast, "Go to Recast".to_owned()),
        (T::Ritual, tab(T::Ritual), "Go to Ritual".to_owned()),
        (
            T::Transmuter,
            tab(T::Transmuter),
            "Go to Transmuter".to_owned(),
        ),
        (T::Scry, tab(T::Scry), "Go to Scry".to_owned()),
        (
            T::Dashboard,
            tab(T::Dashboard),
            "Go to Dashboard".to_owned(),
        ),
        (
            T::Extensions,
            tab(T::Extensions),
            "Go to Extensions".to_owned(),
        ),
        (
            T::Settings,
            Action::Settings(SettingsCmd::Show),
            "Go to Settings".to_owned(),
        ),
    ];
    assert_eq!(places(), want);
}

#[test]
fn the_menu_rows_are_pinned() {
    use ToolId as T;
    assert_eq!(
        go_tool_rows(),
        vec![
            (tab(T::Dashboard), "Dashboard"),
            (tab(T::Proxy), "Proxy"),
            (tab(T::Logger), "Logger"),
            (tab(T::Target), "Target"),
            (Action::Scanner(ScannerCmd::Show), "Scanner"),
            (Action::Findings(FindingsCmd::Show), "Findings"),
            (Action::Oast(OastCmd::Show), "Oracle"),
            (Action::Canary(CanaryCmd::Show), "Canary"),
            (Action::Jobs(JobsCmd::Show), "Tools"),
        ]
    );
    assert_eq!(
        go_page_rows(),
        vec![
            (Action::SwitchToRecast, "Recast"),
            (tab(T::Ritual), "Ritual"),
            (tab(T::Transmuter), "Transmuter"),
            (tab(T::Scry), "Scry"),
            (Action::Settings(SettingsCmd::Show), "Settings"),
            (Action::Shell(ShellCmd::Extensions), "Extensions"),
        ]
    );
    let common = [
        (Action::Shell(ShellCmd::Extensions), "extensions"),
        (Action::Settings(SettingsCmd::Show), "settings"),
        (Action::VarsShow, "variables…"),
        (Action::HooksShow, "hooks…"),
        (Action::Help, "keys"),
        (Action::Quit, "quit"),
    ];
    assert_eq!(space_app_rows(false), common.to_vec());
    let mut lens = vec![
        (Action::Shell(ShellCmd::BenchShow), "bench"),
        (tab(T::Dashboard), "event log"),
    ];
    lens.extend(common);
    // UX-03-08 #8: the lens shell's `projects…`, before `keys`.
    let at = lens.len() - 2;
    lens.insert(at, (Action::Shell(ShellCmd::Projects), "projects…"));
    assert_eq!(space_app_rows(true), lens);
}

/// An app whose every count source holds a different number.
fn counted(lens: bool) -> App {
    let mut app = App::sized(160, 40);
    if lens {
        app.lens();
    } else {
        // ST0.b: classic-only, delete with the classic shell (the classic half).
        app.classic();
    }
    app.state.proxy.history = Some(71);
    app.state.proxy.pending = 3;
    app.state.oast_unseen = 5;
    app.state.apprentice_snapshot.needs_me = 2;
    app
}

#[test]
fn the_rail_count_sources_are_pinned() {
    let mut app = counted(true);
    let own = |app: &App, t: ToolId| {
        app.state
            .tools
            .builtin(t)
            .and_then(|v| v.lens_data().and_then(|l| l.menu_count()))
    };
    for active in ToolId::ALL {
        app.state.active = active.tab();
        let s = &app.state;
        let traffic = if active == ToolId::Logger {
            own(&app, ToolId::Logger)
        } else {
            Some(71)
        };
        assert_eq!(s.lens_count(Lens::Traffic), traffic, "{active:?}");
        assert_eq!(s.lens_count(Lens::Held), Some(3));
        assert_eq!(s.lens_count(Lens::Map), own(&app, ToolId::Target));
        assert_eq!(s.lens_count(Lens::Findings), own(&app, ToolId::Findings));
        assert_eq!(s.lens_count(Lens::Signals), Some(5));
        assert_eq!(s.lens_count(Lens::Jobs), own(&app, ToolId::Tools));
        assert_eq!(s.lens_count(Lens::Apprentice), Some(2));
    }
}

/// The navigation or Space menu's counted rows (the Go group and the
/// pages): `action id | name | trail | dim`.
fn quick(lens: bool, kind: QuickKind, active: ToolId) -> Vec<String> {
    let mut app = counted(lens);
    app.state.active = active.tab();
    app.state
        .quick_rows(kind)
        .rows
        .iter()
        .filter(|r| r.column == 0 || kind == QuickKind::Go)
        // UX-01-02: the Go group's `views…` row counts nothing.
        .filter(|r| r.action != crate::action::Action::ViewMenu)
        .map(|r| {
            format!(
                "{} | {} | {:?} | dim={}",
                r.action.id(),
                r.name,
                r.trail,
                r.dim
            )
        })
        .collect()
}

#[test]
fn the_quick_menu_counts_are_pinned() {
    const N0: &str = r#"Count("0", true) | dim=false"#;
    const UNKNOWN: &str = r#"Count("–", true) | dim=false"#;
    const PLAIN: &str = "None | dim=false";
    const DIMMED: &str = "None | dim=true";
    let n = |n: u32| format!(r#"Count("{n}", false) | dim=false"#);
    let row = |id: &str, name: &str, trail: &str| format!("{id} | {name} | {trail}");
    let tabs = |findings: &str| {
        vec![
            row("tab.select.1", "Dashboard", PLAIN),
            row("tab.select.2", "Proxy", &n(71)),
            row("tab.select.9", "Logger", PLAIN),
            row("tab.select.5", "Target", N0),
            row("scanner.show", "Scanner", N0),
            row("findings.show", "Findings", findings),
            row("oast.show", "Oracle", &n(5)),
            row("canary.show", "Canary", N0),
            row("jobs.show", "Tools", N0),
        ]
    };
    let lenses = |traffic: &str, findings: &str| {
        vec![
            row("lens.traffic", "Traffic", traffic),
            row("lens.held", "Held", &n(3)),
            row("lens.map", "Map", N0),
            row("findings.show", "Findings", findings),
            row("lens.signals", "Signals", &n(5)),
            row("lens.jobs", "Jobs", N0),
            row("apprentice.show", "Apprentice", &n(2)),
        ]
    };
    let rest = vec![
        row("tutorial.start", "Start the tutorial", PLAIN),
        row("tutorial.practice", "Practice tasks", PLAIN),
        row("example.open", "Open example project", PLAIN),
        row("recast.switch_to", "Recast", PLAIN),
        row("tab.select.4", "Ritual", PLAIN),
        row("tab.select.7", "Transmuter", PLAIN),
        row("tab.select.8", "Scry", PLAIN),
        row("browser.launch", "HEXE's browser", PLAIN),
        row("settings.show", "Settings", PLAIN),
        row("extensions.show", "Extensions", PLAIN),
    ];
    for active in [ToolId::Proxy, ToolId::Logger, ToolId::Scanner] {
        // The navigation menu: the same counts whichever tab shows.
        let mut classic = tabs(UNKNOWN);
        classic.extend(rest.clone());
        assert_eq!(quick(false, QuickKind::Go, active), classic, "{active:?}");
        let mut lens = lenses(&n(71), UNKNOWN);
        lens.extend(rest.clone());
        // Under the lens: the Bench, one row per tool with its count.
        lens.extend([
            row("bench.open.1", "Recast", N0),
            row("bench.open.2", "Ritual", N0),
            row("bench.open.3", "Scanner", N0),
        ]);
        assert_eq!(quick(true, QuickKind::Go, active), lens, "{active:?}");
        // The Space menu's Go group: a count not known yet dims the row,
        // and Traffic counts the Logger's rows while the Logger shows.
        assert_eq!(
            quick(false, QuickKind::Space, active),
            tabs(DIMMED),
            "{active:?}"
        );
        let traffic = if active == ToolId::Logger {
            DIMMED.to_owned()
        } else {
            n(71)
        };
        assert_eq!(
            quick(true, QuickKind::Space, active),
            lenses(&traffic, DIMMED),
            "{active:?}"
        );
    }
}

#[test]
fn the_settings_section_of_each_tool_is_pinned() {
    use ToolId as T;
    let want = |t: T| match t {
        T::Proxy => Some(SectionId::Proxy),
        T::Recast | T::Ritual => Some(SectionId::Editors),
        T::Oast => Some(SectionId::Oracle),
        T::Tools => Some(SectionId::Jobs),
        T::Findings => Some(SectionId::Findings),
        T::Target => Some(SectionId::Wordlists),
        T::Apprentice => Some(SectionId::Apprentice),
        _ => None,
    };
    for tool in ToolId::ALL {
        let mut app = App::sized(120, 40);
        app.act(tab(tool));
        app.act(Action::Settings(SettingsCmd::ShowForTool));
        app.settle();
        let mut plain = App::sized(120, 40);
        plain.act(tab(tool));
        match want(tool) {
            Some(s) => plain.act(Action::Settings(SettingsCmd::OpenSection(s))),
            None => plain.act(tab(T::Settings)),
        };
        plain.settle();
        assert_eq!(app.active(), T::Settings);
        assert_eq!(app.screen(), plain.screen(), "{tool:?}");
    }
    // The sections differ on screen, so the comparison above has teeth.
    let screens: Vec<String> = [
        SectionId::Proxy,
        SectionId::Editors,
        SectionId::Oracle,
        SectionId::Jobs,
        SectionId::Findings,
        SectionId::Wordlists,
        SectionId::Apprentice,
    ]
    .into_iter()
    .map(|s| {
        let mut app = App::sized(120, 40);
        app.act(Action::Settings(SettingsCmd::OpenSection(s)));
        app.settle();
        app.screen()
    })
    .collect();
    let mut plain = App::sized(120, 40);
    plain.act(tab(T::Settings));
    plain.settle();
    let plain = plain.screen();
    let distinct: std::collections::HashSet<&String> = screens.iter().chain([&plain]).collect();
    assert_eq!(distinct.len(), screens.len() + 1);
}

/// TV2 review: the `{tab.select.N}` placeholder each "Sent to …" toast
/// names (Scry, Ritual, Transmuter) is the old literal slot.
#[test]
fn the_toast_slot_placeholders_are_pinned() {
    assert_eq!(ToolId::Scry.select_placeholder(), "{tab.select.8}");
    assert_eq!(ToolId::Ritual.select_placeholder(), "{tab.select.4}");
    assert_eq!(ToolId::Transmuter.select_placeholder(), "{tab.select.7}");
}

/// TV2 review: what the app reads from the registered entry (not from
/// `ToolId`) per slot: tab-bar title, `[layout.<key>]` key, keymap context,
/// palette home category; the old values written out.
#[test]
fn the_registered_entries_are_pinned() {
    use Category as C;
    use Context as X;
    let want: [(&str, &str, Option<Context>, Option<Category>); 16] = [
        ("Dashboard", "dashboard", None, None),
        ("Proxy", "proxy", Some(X::Proxy), Some(C::Proxy)),
        ("Recast", "recast", Some(X::Recast), Some(C::Recast)),
        ("Ritual", "ritual", Some(X::Ritual), Some(C::Ritual)),
        ("Target", "target", Some(X::Target), Some(C::Target)),
        ("Scanner", "scanner", Some(X::Scanner), None),
        (
            "Transmuter",
            "transmuter",
            Some(X::Transmuter),
            Some(C::Transmuter),
        ),
        ("Scry", "scry", Some(X::Scry), Some(C::Scry)),
        ("Logger", "logger", Some(X::Logger), Some(C::Logger)),
        ("Findings", "findings", Some(X::Findings), Some(C::Findings)),
        ("Tools", "tools", Some(X::Jobs), Some(C::Tools)),
        ("Oracle", "oast", Some(X::Oracle), Some(C::Oracle)),
        ("Canary", "canary", Some(X::Canary), Some(C::Canary)),
        ("Extensions", "extensions", Some(X::Extensions), None),
        ("Settings", "settings", Some(X::Settings), Some(C::Settings)),
        (
            "Apprentice",
            "apprentice",
            Some(X::ApprenticeInbox),
            Some(C::Apprentice),
        ),
    ];
    let tabs = all_tools();
    for (slot, (title, key, context, category)) in want.into_iter().enumerate() {
        let desc = tabs.desc(slot);
        assert_eq!(desc.map(|d| d.title.as_ref()), Some(title), "{slot}");
        assert_eq!(desc.map(|d| d.layout_key.as_ref()), Some(key), "{slot}");
        assert_eq!(desc.and_then(|d| d.keymap_context), context, "{slot}");
        assert_eq!(desc.and_then(|d| d.category), category, "{slot}");
    }
    assert!(tabs.desc(want.len()).is_none());
}

/// TV2 review: the command palette opened over each tab ranks that tab's
/// category first; Dashboard, Scanner and Extensions have none.
#[test]
fn the_palette_home_of_each_tab_is_pinned() {
    use Category as C;
    use ToolId as T;
    let want = |t: T| match t {
        T::Proxy => Some(C::Proxy),
        T::Recast => Some(C::Recast),
        T::Ritual => Some(C::Ritual),
        T::Oast => Some(C::Oracle),
        T::Canary => Some(C::Canary),
        T::Target => Some(C::Target),
        T::Transmuter => Some(C::Transmuter),
        T::Scry => Some(C::Scry),
        T::Logger => Some(C::Logger),
        T::Findings => Some(C::Findings),
        T::Tools => Some(C::Tools),
        T::Settings => Some(C::Settings),
        T::Apprentice => Some(C::Apprentice),
        _ => None,
    };
    for tool in ToolId::ALL {
        let mut app = App::sized(120, 40);
        app.state.active = tool.tab();
        app.act(Action::CommandPalette);
        match &app.state.overlay {
            Some(crate::app::Overlay::Palette(p)) => assert_eq!(p.home, want(tool), "{tool:?}"),
            _ => panic!("{tool:?}: no palette open"),
        }
    }
}
