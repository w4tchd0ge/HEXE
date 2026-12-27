//! Scan tasks (Q5): the task list keeps what each scan ran, Rerun, Rerun with
//! changes… (the form of mock 4), Open its requests in Traffic, by keyboard
//! and by mouse; snapshots at 80×24 and 120×40, in `none` and 16 colours.

use std::sync::Arc;

use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{CheckRegistry, ScanSpec, TaskBook, TaskState as CoreState};

use super::form::{Field, FormOutcome, RerunForm, ScopeState};
use super::*;
use crate::action::{Action, ScannerCmd};
use crate::engine::{EngineNotice, ScanFormOptions, ScanUpdate};
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::testkit::driver::App;
use crate::tools::LensData as _;
use crate::tools::Modal as _;
use crate::tools::{ToolCx, ToolId, ToolView};

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

pub(super) fn registry() -> CheckRegistry {
    CheckRegistry::builtin().expect("builtins")
}

pub(super) fn get_request() -> HttpMessage {
    HttpMessage::request(
        b"GET /search?q=<script> HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n".to_vec(),
    )
}

fn json_request() -> HttpMessage {
    HttpMessage::request(
        b"POST /cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nContent-Type: application/json\r\nContent-Length: 10\r\n\r\n{\"qty\":42}"
            .to_vec(),
    )
}

pub(super) fn point(msg: &HttpMessage, name: &str, ctx: &str) -> InsertionPoint {
    discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    )
    .points
    .into_iter()
    .find(|p| p.name == name && p.context.taxonomy().starts_with(ctx))
    .unwrap_or_else(|| panic!("no point {name} {ctx}"))
}

pub(super) fn spec(msg: HttpMessage, name: &str, ctx: &str, check: &str) -> ScanSpec {
    let p = point(&msg, name, ctx);
    let check = registry().get(check).cloned().expect("check");
    let mut s = ScanSpec::new(Target::new(Scheme::Http, "127.0.0.1", 9000), msg, p, check);
    s.base_row = Some(14);
    s
}

/// Mock 4's three tasks plus a rerun of the first.
pub(crate) fn q5_book() -> TaskBook {
    let mut book = TaskBook::new();
    let a = book.create(
        spec(get_request(), "q", "param.value", "reflected-input"),
        None,
        0,
    );
    book.update(&a.id, |t| {
        t.state = CoreState::Matched;
        t.requests_sent = 14;
        t.issues = 1;
        t.worst = Some(Severity::Medium);
    });
    let b = book.create(
        spec(json_request(), "qty", "body.json.value", "time-blind"),
        None,
        0,
    );
    book.update(&b.id, |t| {
        t.state = CoreState::Clean;
        t.requests_sent = 22;
    });
    let c = book.create(
        spec(get_request(), "Host", "header:Host", "host-injection"),
        None,
        0,
    );
    book.update(&c.id, |t| t.requests_sent = 9);
    let mut s = spec(get_request(), "q", "param.value", "reflected-input");
    s.overrides.max_requests = Some(5);
    let d = book.create(s, Some(&a.id), 0);
    book.update(&d.id, |t| {
        t.state = CoreState::Rejected {
            reason: "target 127.0.0.1:9000 is not in scope".into(),
        };
    });
    book
}

/// A Scanner holding [`q5_book`]'s tasks (as loaded from the project).
pub(crate) fn q5_tool() -> Scanner {
    let mut tool = Scanner::default();
    tool.apply_loaded(q5_book().tasks());
    tool.sel_task = 0;
    tool
}

fn options_for(spec: &ScanSpec) -> ScanFormOptions {
    let points = spec
        .base
        .as_ref()
        .map(|b| {
            discover_with(
                b,
                DiscoverOptions {
                    headers: true,
                    host: true,
                    structural: false,
                },
            )
            .points
        })
        .unwrap_or_default();
    ScanFormOptions {
        points,
        recipes: vec![(
            "double-url".to_owned(),
            hexe_core::recipe::single("url-encode", serde_json::json!({})),
        )],
    }
}

/// The form for task #1 with its choices in, the env as an in-scope engine
/// would fill it.
fn form_of(tool: &Scanner) -> RerunForm {
    let rec = tool.tasks()[0].record.clone().expect("record");
    let mut f = RerunForm::new(rec.id.clone(), (14, 40, 1), rec.spec.clone());
    f.options = Some(options_for(&rec.spec));
    f.env.offered = registry()
        .checks_for_point(&f.point)
        .into_iter()
        .cloned()
        .collect();
    f.env.current = registry().get("reflected-input").cloned();
    f.env.scope = ScopeState::In;
    f
}

pub(super) fn open_form(tool: &mut Scanner) {
    let f = form_of(tool);
    tool.form = Some(f);
}

#[test]
fn loaded_tasks_keep_what_they_ran_and_name_their_parent() {
    let tool = q5_tool();
    assert_eq!(tool.tasks().len(), 4);
    let first = &tool.tasks()[0];
    assert_eq!(first.number(), Some(1));
    assert_eq!(first.point_text(), "param.value q");
    assert_eq!(first.requests_text(), "14/40");
    assert_eq!(tool.issue_summary(first), (1, Some(Severity::Medium)));
    let rerun = &tool.tasks()[3];
    let parent = rerun.record.as_ref().and_then(|r| r.parent.clone());
    assert_eq!(parent.map(|p| p.number), Some(1));
    assert_eq!(rerun.requests_text(), "0/5");
    // Loading again adds nothing twice.
    let mut tool = tool;
    let again: Vec<_> = tool
        .tasks()
        .iter()
        .filter_map(|t| t.record.as_deref().cloned())
        .collect();
    tool.apply_loaded(&again);
    assert_eq!(tool.tasks().len(), 4);
}

#[test]
fn a_task_snapshot_replaces_the_live_row_and_drives_its_state() {
    let mut tool = Scanner::default();
    let mut book = TaskBook::new();
    let t = book.create(
        spec(get_request(), "q", "param.value", "reflected-input"),
        None,
        0,
    );
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(t.clone())));
    assert!(tool.tasks()[0].running());
    // The legacy Ended does not overwrite a recorded task's state…
    tool.apply_scan(
        7,
        &ScanUpdate::Ended {
            verdict: crate::engine::ScanVerdictView::NotMatched,
            requests_sent: 3,
        },
    );
    assert!(tool.tasks()[0].running());
    // …its final snapshot does.
    let done = book
        .update(&t.id, |t| {
            t.state = CoreState::Cancelled;
            t.requests_sent = 3;
        })
        .expect("task");
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(done)));
    assert_eq!(tool.tasks().len(), 1);
    assert!(matches!(
        tool.tasks()[0].state,
        TaskState::Cancelled { requests: 3 }
    ));
}

#[test]
fn the_form_walks_its_fields_in_tab_order() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    assert_eq!(f.focus, Field::Check);
    // SC5 (QA-2647): `Parameters` sits after Recipe but only for a check
    // that declares params; this one declares none, so Tab skips it.
    let order = f.tab_order();
    assert!(!order.contains(&Field::Params), "{order:?}");
    let all_but_params: Vec<Field> = form::ORDER
        .iter()
        .copied()
        .filter(|x| *x != Field::Params)
        .collect();
    assert_eq!(order, all_but_params);
    let mut seen = vec![f.focus];
    for _ in 1..order.len() {
        f.handle(&Action::FocusNext);
        seen.push(f.focus);
    }
    assert_eq!(seen, order);
    f.handle(&Action::FocusNext);
    assert_eq!(f.focus, Field::Check, "wraps");
    f.handle(&Action::FocusPrev);
    assert_eq!(f.focus, Field::Cancel);
    // Enter on a field moves on; Esc closes. (RT1 put Delay after Max requests.)
    f.focus = Field::MaxRequests;
    f.handle(&Action::Confirm);
    assert_eq!(f.focus, Field::Delay);
    assert!(matches!(f.handle(&key(Key::Esc)), FormOutcome::Close));
}

#[test]
fn an_unchanged_form_runs_the_same_spec_and_marks_nothing() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    assert!(!f.any_changed());
    f.focus = Field::Run;
    let FormOutcome::Run(spec) = f.handle(&Action::Confirm) else {
        panic!("runs");
    };
    assert!(spec.overrides.is_empty());
    assert_eq!(spec.point, f.orig.point);
    assert!(matches!(
        f.handle(&Action::Scanner(ScannerCmd::FormButton(1))),
        FormOutcome::RunAsWas
    ));
}

#[test]
fn max_requests_can_be_raised_and_is_validated() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    f.focus = Field::MaxRequests;
    f.handle(&key(Key::Delete));
    for c in "60".chars() {
        f.handle(&key(Key::Char(c)));
    }
    assert_eq!(f.max, "60");
    assert_eq!(f.was_text(Field::MaxRequests).as_deref(), Some("40"));
    f.handle(&key(Key::Up));
    assert_eq!(f.max, "61");
    f.handle(&Action::Key(KeyChord::new(
        Mods {
            shift: true,
            ..Mods::NONE
        },
        Key::Down,
    )));
    assert_eq!(f.max, "51");
    let spec = f.build().expect("builds");
    assert_eq!(spec.overrides.max_requests, Some(51));
    // 0 and 1001 are refused, inline, and Run stays off.
    f.max = "0".into();
    assert!(f.blocker().is_some_and(|b| b.contains("1 to 1000")));
    f.focus = Field::Run;
    assert!(matches!(
        f.handle(&Action::Confirm),
        FormOutcome::Blocked(_)
    ));
    f.max = "1001".into();
    assert!(f.build().is_err());
}

#[test]
fn toggles_and_samples_become_overrides() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    f.focus = Field::Calibrate;
    f.handle(&key(Key::Char('5')));
    assert_eq!(f.samples, 5);
    f.handle(&key(Key::Left));
    assert!(!f.calibrate);
    f.focus = Field::SharedCookies;
    f.handle(&key(Key::Char(' ')));
    assert!(!f.shared);
    let spec = f.build().expect("builds");
    assert_eq!(spec.overrides.calibrate, Some(false));
    assert_eq!(spec.overrides.control_samples, Some(5));
    assert_eq!(spec.overrides.shared_cookies, Some(false));
    assert_eq!(
        f.was_text(Field::Calibrate).as_deref(),
        Some("on  2 control samples")
    );
    assert_eq!(f.was_text(Field::SharedCookies).as_deref(), Some("on"));
}

#[test]
fn pickers_change_point_check_and_recipe() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    // Point: Enter opens the dropdown; picking Host re-joins the checks.
    f.focus = Field::Point;
    f.handle(&Action::Confirm);
    let p = f.picker.as_ref().expect("open");
    let host = p
        .rows
        .iter()
        .position(|r| r.label.starts_with("header:Host"))
        .expect("host row");
    f.handle(&Action::Scanner(ScannerCmd::FormPick(
        u16::try_from(host).unwrap_or(0),
    )));
    assert!(f.picker.is_none());
    assert_eq!(f.point.context.taxonomy(), "header:Host");
    // The kept check does not fit Host: Run is off with the reason.
    assert!(f
        .blocker()
        .is_some_and(|b| b.starts_with("not for header:Host")));
    // The check dropdown offers the checks that join the new point.
    f.env.offered = registry()
        .checks_for_point(&f.point)
        .into_iter()
        .cloned()
        .collect();
    f.handle(&Action::Scanner(ScannerCmd::FormOpen(Field::Check.index())));
    let rows: Vec<String> = f
        .picker
        .as_ref()
        .map(|p| p.rows.iter().map(|r| r.label.clone()).collect())
        .unwrap_or_default();
    let at = rows
        .iter()
        .position(|l| l.starts_with("Host header"))
        .expect("host check offered");
    f.pick(at);
    assert!(f.blocker().is_none(), "{:?}", f.blocker());
    assert_eq!(f.was_text(Field::Check).as_deref(), Some("Reflected input"));
    // Recipe: none → a saved recipe.
    f.focus = Field::Recipe;
    f.handle(&key(Key::Right));
    assert_eq!(f.recipe_text(), "double-url");
    assert_eq!(f.was_text(Field::Recipe).as_deref(), Some("none"));
    let spec = f.build().expect("builds");
    assert_eq!(spec.check_id, "host-injection");
    assert_eq!(spec.point.context.taxonomy(), "header:Host");
    let check = spec.effective_check().expect("runs");
    assert_ne!(
        check.transform(b"a b").unwrap(),
        b"a b".to_vec(),
        "the recipe runs"
    );
}

#[test]
fn a_changed_check_offers_as_run_or_current() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    let edited = f
        .orig
        .check
        .as_ref()
        .map(|c| {
            c.source_text()
                .replace("max_requests = 40", "max_requests = 41")
        })
        .expect("source");
    f.env.current = Some(
        hexe_core::scanner::Check::from_toml(
            edited.as_bytes(),
            &hexe_core::scanner::NoFileResolver,
        )
        .expect("loads"),
    );
    assert!(f.changed_since());
    assert_eq!(f.check_text(), "Reflected input · changed since this run");
    f.open_picker(Field::Check);
    let rows: Vec<String> = f
        .picker
        .as_ref()
        .map(|p| p.rows.iter().map(|r| r.label.clone()).collect())
        .unwrap_or_default();
    assert_eq!(rows[0], "Reflected input · as run");
    assert_eq!(rows[1], "Reflected input · current");
    // As run (default) keeps the stored check; current takes the new one.
    let as_run = f.build().expect("builds");
    assert_eq!(as_run.check_digest, f.orig.check_digest);
    f.pick(1);
    let current = f.build().expect("builds");
    assert_ne!(current.check_digest, f.orig.check_digest);
    assert_eq!(current.budget(), 40, "the task's own budget stays");
}

#[test]
fn an_edited_target_is_parsed_and_its_scope_shown() {
    let tool = q5_tool();
    let mut f = form_of(&tool);
    f.focus = Field::Target;
    f.handle(&Action::Key(KeyChord::new(
        Mods {
            ctrl: true,
            ..Mods::NONE
        },
        Key::Char('u'),
    )));
    for c in "http://127.0.0.1:9001".chars() {
        f.handle(&key(Key::Char(c)));
    }
    assert_eq!(
        f.was_text(Field::Target).as_deref(),
        Some("http://127.0.0.1:9000")
    );
    // SCOPE-MAN: out of scope no longer blocks the form; Run asks.
    f.env.scope = ScopeState::Out;
    assert!(f.blocker().is_none(), "{:?}", f.blocker());
    f.env.scope = ScopeState::In;
    assert_eq!(f.build().expect("builds").target.port, 9001);
}

#[test]
fn the_task_menu_lists_every_action_with_reasons() {
    let tool = q5_tool();
    let menu = tool
        .context_menu(&crate::menu::MenuTarget::Keyboard)
        .expect("menu");
    let ids: Vec<&str> = menu.actions().iter().map(Action::id).collect();
    assert_eq!(
        ids,
        [
            "scanner.open",
            "scanner.rerun",
            "scanner.rerun_edit",
            "scanner.cancel",
            "scanner.clear_finished",
            "scanner.open_traffic",
            "recast.send_to",
            "ritual.send_to",
            // Scry (SCRY2): mark the task, compare.
            "scanner.mark",
            "scry.compare",
        ]
    );
    let cancel = menu
        .item(&Action::Scanner(ScannerCmd::Cancel))
        .expect("row");
    assert_eq!(cancel.disabled, Some("not running"));
}

#[test]
fn open_traffic_filters_the_logger_to_the_task() {
    let mut tool = q5_tool();
    let id = tool.tasks()[0]
        .record
        .as_ref()
        .map(|r| r.id.clone())
        .expect("id");
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Scanner(ScannerCmd::OpenTraffic), &mut cx);
    match cx.take_requests().as_slice() {
        [AppRequest::ShowLoggerFilter(text)] => assert_eq!(text, &format!("scan:{id}")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn go_parent_selects_the_task_it_reran() {
    let mut tool = q5_tool();
    tool.sel_task = 3;
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Scanner(ScannerCmd::GoParent), &mut cx);
    assert_eq!(tool.sel_task, 0);
}

#[test]
fn the_form_is_modal_and_its_chain_is_text_entry() {
    let mut tool = q5_tool();
    open_form(&mut tool);
    assert!(tool.modal_open());
    assert_eq!(tool.focused_title(), "Rerun scan");
    assert_eq!(
        tool.pane_chain(TASKS),
        vec![crate::keymap::Context::TextInput]
    );
    // Clear finished does not reach the list while the form is open.
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Scanner(ScannerCmd::ClearFinished), &mut cx);
    assert_eq!(tool.tasks().len(), 4);
    tool.handle(&key(Key::Esc), &mut cx);
    assert!(tool.form.is_none());
}

#[test]
fn the_context_line_reads_jobs_scans_under_lens() {
    let tool = q5_tool();
    let theme = crate::theme::Theme::dark().with_shell(crate::shell::Shell::Lens);
    let km = crate::keymap::Keymap::defaults().expect("keymap");
    let cx = super::tests::render_cx(&theme, &km);
    let line = tool.context_line(&cx);
    assert_eq!(line.chip, "Jobs");
    // QA-2101 (shell.md L25 item 3): `tools  scans` switcher, `4 tasks`.
    assert_eq!(line.lens, Some(crate::shell::lens::Lens::Jobs));
    let views: Vec<(&str, bool)> = line
        .switcher
        .as_ref()
        .map(|s| {
            s.items
                .iter()
                .map(|i| (i.label.as_str(), i.active))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(views, [("tools", false), ("scans", true)]);
    assert_eq!(line.crumbs[0].text, "4 tasks");
    assert_eq!(line.count.map(|c| c.shown), Some(1), "#3 is running");
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

#[test]
fn snapshot_task_list_80x24_and_120x40() {
    let tool = q5_tool();
    insta::assert_snapshot!("q5_tasks_80x24", super::tests::draw_tool(&tool, 80, 24));
    insta::assert_snapshot!("q5_tasks_120x40", super::tests::draw_tool(&tool, 120, 40));
}

pub(super) fn lens_app_with(tool: Scanner, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.install(Box::new(tool));
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    app.lens();
    app
}

fn with_form(edit: impl FnOnce(&mut RerunForm)) -> Scanner {
    let mut tool = q5_tool();
    let mut f = form_of(&tool);
    edit(&mut f);
    tool.form = Some(f);
    tool
}

#[test]
fn snapshot_rerun_form_lens_80x24_mock_4() {
    let mut app = lens_app_with(with_form(|_| {}), 80, 24);
    app.settle();
    insta::assert_snapshot!("q5_form_lens_80x24", app.screen());
}

#[test]
fn snapshot_rerun_form_changed_fields() {
    let edit = |f: &mut RerunForm| {
        f.max = "5".into();
        f.focus = Field::MaxRequests;
    };
    let mut app = lens_app_with(with_form(edit), 80, 24);
    app.settle();
    insta::assert_snapshot!("q5_form_changed_80x24", app.screen());
    insta::assert_snapshot!(
        "q5_form_changed_none",
        app.styled_at(crate::theme::Depth::None)
    );
    insta::assert_snapshot!(
        "q5_form_changed_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    let wide = with_form(|f| {
        f.max = "60".into();
        f.calibrate = false;
    });
    let mut wide = lens_app_with(wide, 120, 40);
    wide.settle();
    insta::assert_snapshot!("q5_form_lens_120x40", wide.screen());
}

#[test]
fn snapshot_rerun_form_80x24_with_a_dropdown() {
    let mut app = lens_app_with(with_form(|f| f.focus = Field::Point), 80, 24);
    app.act(Action::Confirm);
    app.settle();
    insta::assert_snapshot!("q5_form_picker_80x24", app.screen());
}

// ---------------------------------------------------------------------------
// Keyboard and mouse through the app
// ---------------------------------------------------------------------------

fn form_open(app: &App) -> bool {
    app.state.tools[ToolId::Scanner.index()]
        .modal()
        .is_some_and(|m| m.modal_open())
}

#[test]
fn keys_open_the_form_and_its_buttons_close_it() {
    let mut app = lens_app_with(q5_tool(), 80, 24);
    app.keys("shift+r");
    assert!(form_open(&app), "shift+r opens the form");
    assert!(app.screen().contains("Rerun scan"));
    assert!(
        app.screen().contains("loading…"),
        "no engine: choices pending"
    );
    app.keys("esc");
    assert!(!form_open(&app), "esc closes it");
    // Mouse: open again, click [ Cancel ].
    app.keys("shift+r");
    let (x, y) = app.find_text("[ Cancel ]");
    app.click(x, y);
    assert!(!form_open(&app), "a click on Cancel closes it");
    // `r` without an engine says so (no silent failure).
    app.keys("r");
    assert!(app.toast().contains("engine"), "{}", app.toast());
}

#[test]
fn clicks_focus_fields_open_dropdowns_and_pick() {
    let mut app = lens_app_with(with_form(|_| {}), 80, 24);
    let (x, y) = app.find_text("Shared cookies");
    app.click(x, y);
    assert!(
        app.screen().contains("▸ Shared cookies"),
        "{:?}\n{}",
        app.actions(),
        app.screen()
    );
    let (x, y) = app.find(|t| {
        matches!(t, crate::hit::HitTarget::Button(a)
            if **a == Action::Scanner(ScannerCmd::FormOpen(Field::Recipe.index())))
    });
    app.click(x, y);
    let (x, y) = app.find_text("double-url");
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("▎ was none"), "{screen}");
    // Tab walks to the buttons; Enter on [ Cancel ] closes the form.
    app.keys("tab tab tab tab tab tab tab");
    assert!(form_open(&app));
    app.keys("enter");
    assert!(!form_open(&app), "{}", app.screen());
}

/// UX-03-08 #4: a click on a dropdown field's label opens its picker (the
/// field is part of the form, not a label to select first).
#[test]
fn a_click_on_a_dropdown_row_opens_its_picker() {
    let mut app = lens_app_with(with_form(|_| {}), 80, 24);
    let (x, y) = app.find_text("Recipe");
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("double-url"), "{screen}");
}

#[test]
fn the_right_click_menu_offers_the_task_actions() {
    let mut app = lens_app_with(q5_tool(), 120, 40);
    let (x, y) = app.find_text("▸   1 ✓ Reflected");
    app.right_click(x, y).settle();
    let actions = match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.actions(),
        other => panic!(
            "no menu: {other:?} {:?} {}\n{}",
            app.actions(),
            app.toast(),
            app.screen()
        ),
    };
    for cmd in [
        ScannerCmd::Open,
        ScannerCmd::Rerun,
        ScannerCmd::RerunEdit,
        ScannerCmd::ClearFinished,
        ScannerCmd::OpenTraffic,
    ] {
        assert!(
            actions.contains(&Action::Scanner(cmd)),
            "{cmd:?} {actions:?}"
        );
    }
    // A menu row runs through the same Action path as the key: Rerun with
    // changes… opens the form.
    let screen = app.screen();
    let (x, y) = app.find_text("Rerun scan with changes");
    app.click(x, y);
    assert!(form_open(&app), "{screen}\n{}", app.screen());
}

#[test]
fn every_new_action_is_in_the_palette_with_its_key() {
    let km = crate::keymap::Keymap::defaults().expect("keymap");
    for (cmd, chord) in [
        (ScannerCmd::Rerun, "r"),
        (ScannerCmd::RerunEdit, "shift+r"),
        (ScannerCmd::OpenTraffic, "t"),
    ] {
        let action = Action::Scanner(cmd);
        assert!(Action::all().contains(&action), "{cmd:?} in the palette");
        let bound = km.bindings_for(
            &action,
            &[
                crate::keymap::Context::List,
                crate::keymap::Context::Scanner,
            ],
        );
        assert!(
            bound.iter().any(|c| c.to_string() == chord),
            "{cmd:?}: {bound:?}"
        );
    }
    assert!(Action::all().contains(&Action::Scanner(ScannerCmd::GoParent)));
    let _ = Arc::new(());
}

#[test]
fn a_rejected_rerun_toast_is_kept_for_notices() {
    // The engine's refusal of a rerun reaches the list as a task snapshot.
    let mut tool = q5_tool();
    let mut book = q5_book();
    let rec = tool.tasks()[0].record.clone().expect("record");
    let t = book.create((*rec.spec).clone(), Some(&rec.id), 0);
    let t = book
        .update(&t.id, |t| {
            t.state = CoreState::Rejected {
                reason: "target out of scope".into(),
            }
        })
        .expect("task");
    let mut cx = ToolCx::new(None);
    tool.on_engine(
        &EngineNotice::Scan {
            scan: 9,
            update: ScanUpdate::Task(Box::new(t)),
        },
        &mut cx,
    );
    assert_eq!(tool.tasks().len(), 5);
    assert!(matches!(tool.tasks()[4].state, TaskState::Rejected(_)));
}

/// QA-1744: a stored task whose check could not be kept (it no longer
/// compiled, or its body did not match its digest) reruns with the
/// registry's check of that id — and Rerun says so instead of reading like
/// "as it was".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_without_its_kept_check_says_it_runs_the_current_one() {
    let rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let toast_of = |spec: ScanSpec| {
        let mut book = TaskBook::new();
        let t = book.create(spec, None, 0);
        book.update(&t.id, |t| t.state = CoreState::Clean);
        let mut tool = Scanner::default();
        tool.apply_loaded(book.tasks());
        tool.sel_task = 0;
        let mut cx = ToolCx::new(Some(rig.engine.handle()));
        tool.rerun(&mut cx);
        // JB: it asks first.
        let id = question(&cx.take_requests()).id;
        crate::tools::Modal::on_dialog(&mut tool, id, true, &mut cx);
        cx.take_requests()
            .into_iter()
            .find_map(|r| match r {
                crate::tools::AppRequest::Toast(t, _) => Some(t),
                _ => None,
            })
            .expect("a toast")
    };
    let kept = spec(get_request(), "q", "param.value", "reflected-input");
    let mut lost = kept.clone();
    lost.check = None;
    lost.check_digest = [7; 32];
    let said = toast_of(lost);
    assert!(said.contains("current check"), "{said}");
    let said = toast_of(kept);
    assert!(!said.contains("current check"), "{said}");
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// Waits until the rerun form has its choices from the engine (Run is
/// blocked until then).
async fn form_loaded(app: &mut App, rig: &mut crate::testkit::engine::RealEngine) {
    for _ in 0..crate::testkit::engine::polls(25) {
        if !app.screen().contains("loading…") {
            return;
        }
        app.pump(rig, std::time::Duration::from_millis(25)).await;
    }
    panic!("the form never loaded:\n{}", app.screen());
}

/// Waits until the second scan task has run.
async fn rerun_finished(app: &mut App, rig: &mut crate::testkit::engine::RealEngine) {
    for _ in 0..crate::testkit::engine::polls(25) {
        let tasks = rig.engine.handle().scan_tasks();
        if tasks.get(1).is_some_and(|t| t.state.finished()) {
            return;
        }
        app.pump(rig, std::time::Duration::from_millis(25)).await;
    }
    panic!("the rerun never finished:\n{}", app.screen());
}

/// End to end with a real engine and a loopback origin, by keyboard and by
/// mouse: a finished scan, `r` reruns it as it was (a new task `… ↻1`),
/// `shift+r` opens the form, `5` as Max requests and a click on `[ Run ]`
/// make a third task with that budget, `t` opens its rows in Traffic.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rerun_and_rerun_with_changes_by_key_and_mouse() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    let msg = get_request();
    let p = point(&msg, "q", "param.value");
    let check = rig
        .engine
        .handle()
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .expect("check");
    rig.engine
        .handle()
        .scan_quick(crate::engine::ScanRequest::new(
            Target::new(Scheme::Http, "127.0.0.1", port),
            msg,
            p,
            check,
        ));
    app.wait_for_screen(&mut rig, "done").await;
    // Rerun as it was (JB: it asks first).
    app.keys("r");
    assert!(app.screen().contains("again?"), "{}", app.screen());
    assert_eq!(rig.engine.handle().scan_tasks().len(), 1);
    app.keys("enter");
    app.wait_for_screen(&mut rig, "↻1").await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    // Rerun with changes: the first task again.
    app.keys("home shift+r");
    assert!(form_open(&app), "{}", app.screen());
    form_loaded(&mut app, &mut rig).await;
    app.keys("tab tab tab delete 5");
    assert!(app.screen().contains("▎ was 40"), "{}", app.screen());
    let (x, y) = app.find_text("[ Run ]");
    app.click(x, y);
    assert!(!form_open(&app));
    app.wait_for_screen(&mut rig, "/5 ").await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    let tasks = rig.engine.handle().scan_tasks();
    assert_eq!(tasks.len(), 3);
    assert!(tasks[1..]
        .iter()
        .all(|t| t.parent.as_ref().map(|p| p.number) == Some(1)));
    assert_eq!(tasks[2].budget, 5);
    assert!(tasks[2].requests_sent <= 5);
    // Open its requests in Traffic: the Logger, filtered to that run.
    app.keys("t");
    assert_eq!(app.active(), ToolId::Logger);
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// Q5 review fixes
// ---------------------------------------------------------------------------

/// UX must-fix 1: a reloaded task whose title counts an issue does not say
/// `No issues yet`; it says where the rows are and how to open them (the
/// live key of `scanner.open_traffic`), by click too.
#[test]
fn a_reloaded_task_with_issues_says_its_rows_are_in_traffic() {
    let tool = q5_tool();
    let screen = super::tests::draw_tool(&tool, 80, 24);
    assert!(
        screen.contains("1 issue · its rows are in Traffic"),
        "{screen}"
    );
    assert!(screen.contains("Open them: t"), "{screen}");
    assert!(!screen.contains("No issues yet"), "{screen}");
    // A task without issues keeps the plain placeholder.
    let mut other = q5_tool();
    other.sel_task = 1;
    assert!(super::tests::draw_tool(&other, 80, 24).contains("No issues yet"));
    // Enter on the task says the same instead of "No issue for this scan".
    let mut tool = tool;
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Confirm, &mut cx);
    let toast = cx
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t),
            _ => None,
        })
        .expect("toast");
    assert!(
        toast.starts_with("1 issue · its rows are in Traffic"),
        "{toast}"
    );
    // With another task's live issues listed, one line after them.
    tool.issues.push(IssueRow {
        id: 99,
        task: 42,
        view: super::tests::issue_view("Path traversal (Unix)"),
    });
    let screen = super::tests::draw_tool(&tool, 120, 40);
    assert!(
        screen.contains("#1 · 1 issue · its rows are in Traffic · t opens them"),
        "{screen}"
    );
    // A click on the line opens the rows in Traffic.
    let mut app = lens_app_with(q5_tool(), 80, 24);
    let (x, y) = app.find_text("Open them");
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Logger, "{}", app.screen());
}

/// UX must-fix 2: at 80 columns (State word shed) every row still says
/// where its task is; an interrupted task never looks like a running one.
#[test]
fn every_row_carries_its_state_glyph_at_80_columns() {
    let mut book = TaskBook::new();
    let states = [
        CoreState::Running,
        CoreState::Clean,
        CoreState::Interrupted,
        CoreState::Cancelled,
        CoreState::Rejected { reason: "x".into() },
        CoreState::Inconclusive { reason: "y".into() },
    ];
    for s in states {
        let t = book.create(
            spec(get_request(), "q", "param.value", "reflected-input"),
            None,
            0,
        );
        book.update(&t.id, |t| t.state = s);
    }
    let mut tool = Scanner::default();
    tool.apply_loaded(book.tasks());
    let screen = super::tests::draw_tool(&tool, 80, 24);
    let rows: Vec<&str> = screen.lines().skip(2).take(6).collect();
    for (row, glyph) in rows.iter().zip(["↻", "✓", "!", "■", "✗", "?"]) {
        assert!(
            row.contains(&format!(" {glyph} Reflected")),
            "{glyph}: {row}"
        );
    }
    // Plain glyphs: letters.
    let plain = |s: &CoreState| {
        let task = Scanner::row_of(0, &{
            let mut b = TaskBook::new();
            let t = b.create(
                spec(get_request(), "q", "param.value", "reflected-input"),
                None,
                0,
            );
            b.update(&t.id, |t| t.state = s.clone()).expect("task")
        });
        render::state_symbol(&task.state, true)
    };
    assert_eq!(plain(&CoreState::Running), "r");
    assert_eq!(plain(&CoreState::Interrupted), "i");
    assert_eq!(plain(&CoreState::Cancelled), "c");
    assert_eq!(plain(&CoreState::Matched), "d");
}

/// Review 4 and 5: a rerun names its parent compactly after the whole name
/// (the name is cut, never the reference), and a cut Point keeps its gap
/// before Requests.
#[test]
fn the_parent_reference_stays_whole_and_point_keeps_its_gap() {
    let tool = q5_tool();
    let screen = super::tests::draw_tool(&tool, 120, 40);
    let row = |n: &str| {
        screen
            .lines()
            .find(|l| l.contains(n))
            .unwrap_or_else(|| panic!("{n}\n{screen}"))
            .to_owned()
    };
    let rerun = row("   4 ");
    assert!(rerun.contains(" ↻1 "), "{rerun}");
    assert!(!rerun.contains("from #"), "{rerun}");
    let json = row("   2 ");
    assert!(json.contains("… 22/30"), "{json}");
    // Wide enough, the whole name shows before the reference.
    let wide = super::tests::draw_tool(&tool, 240, 40);
    assert!(wide.contains("Reflected input ↻1"), "{wide}");
    // At 120 columns the list takes half the row and Issues shows.
    assert!(row("   1 ").contains("1 MED"), "{}", row("   1 "));
}

/// Review 3: the open form names itself in the status line like a window,
/// with the intercept state and its keys from the live keymap.
#[test]
fn the_form_status_line_reads_like_mock_4() {
    let mut app = lens_app_with(with_form(|_| {}), 80, 24);
    app.settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(status.starts_with(" Rerun scan │"), "{status}");
    assert!(status.contains("Intercept"), "{status}");
    assert!(status.contains("next field"), "{status}");
    assert!(status.contains(" run"), "{status}");
    assert!(status.contains("Esc cancel"), "{status}");
    assert!(!status.contains("Scanner ›"), "{status}");
}

/// The Bench has one Scanner row with the task count, however many tasks
/// there are; a rerun's parent reference and state glyph are in the tool's
/// own task list. The row opens the tool and changes nothing in it.
#[test]
fn the_bench_has_one_scanner_row_and_the_tool_lists_the_rerun() {
    use crate::tools::Marks;
    let tool = q5_tool();
    assert_eq!(tool.bench_count(), 4);
    let mut app = lens_app_with(q5_tool(), 160, 40);
    app.settle();
    let screen = app.screen();
    let rail: Vec<String> = screen
        .lines()
        .map(|l| l.chars().take(17).collect::<String>())
        .filter(|l| l.contains("Scanner"))
        .collect();
    assert_eq!(rail.len(), 1, "one Scanner row\n{screen}");
    assert!(rail[0].trim_end().ends_with(" 4"), "{rail:?}");
    assert!(
        screen.contains("↻1"),
        "the task list names the rerun\n{screen}"
    );
    // The rail lists no task.
    assert!(
        !screen
            .lines()
            .any(|l| l.chars().take(17).collect::<String>().contains("#4")),
        "{screen}"
    );
    // Leaving and coming back by the rail's row keeps the tasks as they were.
    let (x, y) = app.find_text("Traffic");
    app.click(x, y);
    // Traffic's page stands on the rail; the bench is on the places page.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let (x, y) = app.find_text("Scanner");
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Scanner);
    assert_eq!(
        crate::tools::marks_of(app.state.tools[ToolId::Scanner.index()].as_ref()).bench_count(),
        4,
        "{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// Real-app test follow-ups
// ---------------------------------------------------------------------------

/// The form row that holds `Target`.
fn target_row(screen: &str) -> String {
    screen
        .lines()
        .find(|l| l.contains('┃') && l.contains("Target   "))
        .unwrap_or_default()
        .to_owned()
}

/// QA-1880: an edited Target stays visible next to its live scope state and
/// the changed mark, at 80×24, in the form and in the snapshot.
#[test]
fn an_edited_target_stays_visible_with_its_scope_and_mark() {
    for (text, scope, state) in [
        ("http://127.0.0.1:9001", ScopeState::In, "in scope"),
        ("http://localhost:9000", ScopeState::Out, "out of scope"),
    ] {
        let tool = with_form(|f| {
            f.target = crate::tools::recast::input::LineInput::new(text);
            f.env.scope = scope;
            f.focus = Field::Target;
        });
        let mut app = lens_app_with(tool, 80, 24);
        app.settle();
        let screen = app.screen();
        let row = target_row(&screen);
        assert!(row.contains(text), "{screen}");
        assert!(row.contains(state), "{row}");
        assert!(row.contains('▎'), "the changed mark: {row}");
        if state == "out of scope" {
            insta::assert_snapshot!("q5_form_target_edited_80x24", screen);
        }
    }
    // A long edit scrolls inside its own cells; the state stays on the row.
    let long = "http://a-very-long-host-name.example.internal:8443";
    let tool = with_form(|f| {
        f.target = crate::tools::recast::input::LineInput::new(long);
        f.env.scope = ScopeState::Out;
        f.focus = Field::Target;
    });
    let mut app = lens_app_with(tool, 80, 24);
    app.settle();
    let row = target_row(&app.screen());
    assert!(row.contains("out of scope"), "{row}");
    assert!(row.contains(":8443"), "the caret end is shown: {row}");
}

/// A loopback origin answering `200 ok`, counting its connections.
async fn counting_origin() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let n = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            n.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

/// QA-1880 end to end, by key and by mouse: a Target edited to another
/// in-scope origin is shown as typed and is what the rerun hits; one edited
/// out of scope is shown with `out of scope` and refused with zero requests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edited_target_runs_as_shown_and_out_of_scope_sends_nothing() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    let (port, first) = counting_origin().await;
    let (port2, second) = counting_origin().await;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    let msg = get_request();
    let p = point(&msg, "q", "param.value");
    let check = rig
        .engine
        .handle()
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .expect("check");
    rig.engine
        .handle()
        .scan_quick(crate::engine::ScanRequest::new(
            Target::new(Scheme::Http, "127.0.0.1", port),
            msg,
            p,
            check,
        ));
    app.wait_for_screen(&mut rig, "done").await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    let before = first.load(Ordering::SeqCst);

    // Out of scope, by mouse: click the Target row, retype, click Run.
    app.keys("shift+r");
    form_loaded(&mut app, &mut rig).await;
    let (x, y) = app.find(|t| {
        matches!(t, crate::hit::HitTarget::Button(a)
            if **a == Action::Scanner(ScannerCmd::FormField(Field::Target.index())))
    });
    app.click(x, y);
    app.keys("ctrl+u");
    let out = format!("http://localhost:{port}");
    app.type_text(&out);
    let row = target_row(&app.screen());
    assert!(row.contains(&out), "{}", app.screen());
    assert!(row.contains("out of scope"), "{row}");
    let (x, y) = app.find_text("[ Run ]");
    app.click(x, y);
    // SCOPE-MAN: Run asks; Esc sends nothing and the form is back.
    assert!(
        app.screen()
            .contains(&format!("localhost:{port} is out of scope")),
        "{}",
        app.screen()
    );
    app.keys("esc");
    assert!(form_open(&app), "cancelled: the form is back");
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(rig.engine.handle().scan_tasks().len(), 1, "nothing queued");
    assert_eq!(first.load(Ordering::SeqCst), before, "zero requests");
    assert_eq!(second.load(Ordering::SeqCst), 0);

    // In scope, by key: the shown target is the one that is hit. (The
    // click on Run moved the focus there; back to Target by Shift+Tab.)
    app.keys("shift+tab");
    assert!(
        target_row(&app.screen()).contains("▸ Target"),
        "{}",
        app.screen()
    );
    app.keys("ctrl+u");
    let shown = format!("http://127.0.0.1:{port2}");
    app.type_text(&shown);
    let row = target_row(&app.screen());
    assert!(row.contains(&shown) && row.contains("in scope"), "{row}");
    app.keys("tab enter");
    assert!(!form_open(&app), "{}", app.screen());
    app.wait_for_screen(&mut rig, "↻1").await;
    rerun_finished(&mut app, &mut rig).await;
    let tasks = rig.engine.handle().scan_tasks();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[1].spec.target.port, port2);
    assert!(
        second.load(Ordering::SeqCst) > 0,
        "the shown target was hit"
    );
    assert_eq!(first.load(Ordering::SeqCst), before, "not the old one");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SCOPE-MAN: Rerun to a target that left the scope asks `<host> is out of
/// scope` while manual enforcement is on: Esc sends nothing, `Send once`
/// (its letter) runs it held to that target; with enforcement off the next
/// Rerun runs without asking. The project scope never changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_out_of_scope_rerun_asks_then_runs_once_or_unenforced() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    let (port, hits) = counting_origin().await;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    let msg = get_request();
    let p = point(&msg, "q", "param.value");
    let check = rig
        .engine
        .handle()
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .expect("check");
    rig.engine
        .handle()
        .scan_quick(crate::engine::ScanRequest::new(
            Target::new(Scheme::Http, "127.0.0.1", port),
            msg,
            p,
            check,
        ));
    app.wait_for_screen(&mut rig, "done").await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    // The scope moves elsewhere.
    let elsewhere = hexe_core::scope::Scope::new()
        .include(hexe_core::scope::ScopeRule::host("in-scope.test").expect("rule"));
    rig.engine.handle().scope().set(elsewhere.clone());
    let before = hits.load(Ordering::SeqCst);

    app.keys("r");
    assert!(
        app.screen()
            .contains(&format!("127.0.0.1:{port} is out of scope")),
        "{}",
        app.screen()
    );
    app.keys("esc");
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(rig.engine.handle().scan_tasks().len(), 1, "nothing queued");
    assert_eq!(hits.load(Ordering::SeqCst), before, "zero requests");

    app.keys("r y");
    app.wait_for_screen(&mut rig, "↻1").await;
    rerun_finished(&mut app, &mut rig).await;
    assert_eq!(rig.engine.handle().scan_tasks().len(), 2);
    assert!(hits.load(Ordering::SeqCst) > before, "sent once");
    assert_eq!(
        *rig.engine.handle().scope().get(),
        elsewhere,
        "scope unchanged"
    );

    // Enforcement off: the rerun's own question names the missing scope.
    app.state.sync_manual_enforcement(false);
    app.keys("home r");
    assert!(
        !app.screen().contains("is out of scope")
            && app.screen().contains("Not in scope: 127.0.0.1"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    while rig.engine.handle().scan_tasks().len() < 3 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the rerun never ran"
        );
        app.pump(&mut rig, Duration::from_millis(100)).await;
    }
    assert_eq!(
        *rig.engine.handle().scope().get(),
        elsewhere,
        "scope unchanged"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The question among `reqs`.
fn question(reqs: &[crate::tools::AppRequest]) -> Dialog {
    reqs.iter()
        .find_map(|r| match r {
            crate::tools::AppRequest::Confirm(d) => Some((**d).clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no question: {reqs:?}"))
}

/// JB (`docs/ux/jobs.md` §12.4): a rerun asks first, with the engine there
/// to send it; it starts nothing before the answer, nor after a no.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_asks_before_it_sends() {
    let rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut tool = q5_tool();
    let mut cx = ToolCx::new(Some(rig.engine.handle()));
    let _ = tool.handle(&Action::Scanner(ScannerCmd::Rerun), &mut cx);
    let d = question(&cx.take_requests());
    assert!(d.title.starts_with("Run ") && d.title.ends_with(" again?"));
    assert!(
        d.message[0].starts_with("Sends at most "),
        "{:?}",
        d.message
    );
    assert!(!d.message.iter().any(|l| l.contains("Not in scope")));
    assert!(rig.engine.handle().scan_tasks().is_empty(), "not started");
    crate::tools::Modal::on_dialog(&mut tool, d.id, false, &mut cx);
    assert!(rig.engine.handle().scan_tasks().is_empty(), "nor after no");
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}
