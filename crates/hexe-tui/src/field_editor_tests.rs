//! The enlarged text field: a double click and the action open it, what is
//! edited comes back with its caret, selection and undo, a cancel changes
//! nothing, a secret stays masked. That every view hands its field over is
//! the vocabulary test's (`testkit::capture::vocabulary`).

use super::*;
use crate::action::{FindCmd, FindPick};
use crate::testkit::{assert_screen, App};
use crate::tools::ToolId;
use hexe_core::find::Mode;

fn recast(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.act(Action::SwitchToRecast)
        .act(Action::RecastNewTab)
        .settle();
    app.type_text("GET /a?id=1 HTTP/1.1\nHost: a.test\n\n");
    app
}

fn open(app: &App) -> &FieldEditor {
    match &app.state.overlay {
        Some(Overlay::Field(ed)) => ed,
        other => panic!("no enlarged field: {other:?}\n{}", app.screen()),
    }
}

fn is_open(app: &App) -> bool {
    matches!(app.state.overlay, Some(Overlay::Field(_)))
}

fn text(app: &mut App) -> (String, usize, Option<(usize, usize)>) {
    let f = app.state.text_field().unwrap_or_else(|| panic!("a field"));
    (
        f.input.text().to_owned(),
        f.input.cursor(),
        f.input.selection(),
    )
}

/// A double click on Recast's find field: the box, with the mode's help;
/// Enter puts the text back and the search runs at once.
#[test]
fn a_double_click_enlarges_the_find_field_and_enter_puts_it_back() {
    let mut app = recast(120, 40);
    app.keys("ctrl+f").type_text("id");
    app.act(Action::FindPick(FindPick::Mode(Mode::Regex)));
    let (x, y) = app.find_text("/ id");
    app.dbl(x + 2, y);
    assert_eq!(open(&app).input.text(), "id");
    assert_eq!(open(&app).label, "Find");
    assert!(app.screen().contains(r"\d digit"), "{}", app.screen());
    app.keys("end").type_text(r"=\d");
    assert_screen!(app, "field_editor_find");
    app.keys("enter");
    assert!(!is_open(&app));
    assert_eq!(text(&mut app).0, r"id=\d");
    assert!(app.screen().contains("1/1"), "{}", app.screen());
    // The history came along: undo in the small field.
    app.keys("ctrl+z");
    assert_ne!(text(&mut app).0, r"id=\d");
    app.keys("ctrl+y");
    assert_eq!(text(&mut app).0, r"id=\d");
}

/// The action opens it from the keyboard; the caret and the selection go
/// both ways; a cancel leaves the field as it was.
#[test]
fn caret_and_selection_go_both_ways_and_cancel_changes_nothing() {
    let mut app = recast(80, 24);
    app.keys("ctrl+f").type_text("one two three");
    app.keys("left left shift+left shift+left");
    let before = text(&mut app);
    assert_eq!(before.2, Some((9, 11)));
    app.act(Action::FieldExpand);
    assert_eq!(open(&app).input.selection(), Some((9, 11)));
    app.type_text("X");
    app.keys("esc");
    assert!(!is_open(&app));
    assert_eq!(text(&mut app), before);
    app.act(Action::FieldExpand);
    app.keys("home shift+right shift+right shift+right enter");
    assert_eq!(text(&mut app).2, Some((0, 3)));
    // The buttons do the same by mouse.
    app.act(Action::FieldExpand).type_text("1");
    let (x, y) = app.find_text("[ Cancel ]");
    app.click(x + 2, y);
    assert_eq!(text(&mut app).0, "one two three");
    app.act(Action::FieldExpand).type_text("1");
    let (x, y) = app.find_text("[ Accept ]");
    app.click(x + 2, y);
    assert_eq!(text(&mut app).0, "1 two three");
}

/// In the box the mouse works on the text: a click puts the caret, a
/// double click takes the word, a triple click everything, a drag selects.
#[test]
fn the_mouse_selects_in_the_box() {
    let mut app = recast(100, 30);
    app.act(Action::Find(FindCmd::Open)).type_text("one two");
    app.act(Action::FieldExpand);
    let (x, y) = app.find_text("one two");
    app.click(x + 4, y);
    assert_eq!(open(&app).input.cursor(), 4);
    app.tick(2_000).dbl(x + 5, y);
    assert_eq!(open(&app).input.selection(), Some((4, 7)));
    app.tick(2_000).triple(x + 1, y);
    assert_eq!(open(&app).input.selection(), Some((0, 7)));
    app.tick(2_000).drag((x, y), (x + 3, y));
    assert_eq!(open(&app).input.selection(), Some((0, 3)));
}

/// A long text wraps, Up and Down go by row, and the caret's row shows.
#[test]
fn long_text_wraps_and_scrolls_with_the_caret() {
    let mut app = recast(80, 24);
    app.keys("ctrl+f");
    app.paste(&"abcdefghi ".repeat(150));
    app.act(Action::FieldExpand);
    let area = crate::shell::top_panel::overlay_area(Rect::new(0, 0, 80, 24));
    let l = open(&app).layout(area);
    assert!(l.top > 0, "{l:?}");
    assert!(l.rect.bottom() <= 24 && l.buttons.height == 1, "{l:?}");
    let at = open(&app).input.cursor();
    app.keys("up");
    let up = open(&app).input.cursor();
    assert_eq!(at - up, usize::from(l.text.width));
    app.keys("down shift+up");
    assert_eq!(open(&app).input.selection(), Some((up, at)));
    assert_screen!(app, "field_editor_long");
}

/// The host reacts as to typing: Traffic's filter filters.
#[test]
fn the_view_reacts_to_the_accepted_text() {
    let mut app = App::sized(120, 40);
    app.install(Box::new(
        crate::tools::proxy::tests::twenty_rows_one_selected(),
    ));
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.keys("/").type_text("a");
    app.act(Action::FieldExpand);
    assert!(open(&app).help.contains("status:404"));
    app.type_text("bc");
    app.keys("enter");
    assert_eq!(text(&mut app).0, "abc");
    assert!(app.screen().contains("abc"), "{}", app.screen());
}

/// The first click of a double click lands on a filter that has the keys
/// already: nothing is missing there, so no toast.
#[test]
fn a_double_click_on_an_open_filter_says_nothing() {
    let mut app = App::sized(120, 40);
    app.install(Box::new(
        crate::tools::proxy::tests::twenty_rows_one_selected(),
    ));
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.keys("/").type_text("zq");
    let (x, y) = app.find_text("zq");
    app.dbl(x, y);
    assert_eq!(open(&app).input.text(), "zq");
    assert_eq!(app.toast(), "");
}

/// Outside a field the action says where it works; the prompt over the
/// status line has one too, and comes back.
#[test]
fn other_places() {
    let mut app = recast(100, 30);
    app.act(Action::FieldExpand);
    assert_eq!(app.toast(), "Works in a text field");
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::GoToId));
    if matches!(app.state.overlay, Some(Overlay::GoToId(_))) {
        app.act(Action::FieldExpand);
        assert!(is_open(&app));
        app.type_text("7");
        app.keys("enter");
        match &app.state.overlay {
            Some(Overlay::GoToId(p)) => assert_eq!(p.input.text(), "7"),
            other => panic!("{other:?}"),
        }
    }
}

/// A secret is masked in the box, its help says so, and what is typed is
/// in no action and on no screen.
#[test]
fn a_secret_stays_masked() {
    let mut app = App::sized(100, 30);
    let mut input = LineInput::secret();
    input.insert("hunter2");
    app.state.overlay = Some(Overlay::Field(Box::new(FieldEditor {
        input,
        label: "API key".to_owned(),
        help: field::help::SECRET,
        pasted_lines: 0,
        beneath: None,
    })));
    app.type_text("x").settle();
    assert_eq!(open(&app).input.text(), "hunter2x");
    let screen = app.screen();
    assert!(!screen.contains("hunter"), "{screen}");
    assert!(screen.contains("••••••••"), "{screen}");
    app.keys("ctrl+a ctrl+c");
    assert_ne!(app.toast(), "Copied selection");
}

/// QA-2442: a paste of two commands into the Pipe prompt is neither cut nor
/// joined: the larger editor shows both with the break marked, and nothing
/// goes back into the prompt until the user replaced the mark.
#[test]
fn a_paste_of_several_lines_is_shown_and_never_joined() {
    use crate::shell::quick_menu::{GoToPrompt, PromptKind};
    let mut app = App::sized(120, 40);
    let prompt = |app: &App| match &app.state.overlay {
        Some(Overlay::GoToId(p)) => p.input.text().to_owned(),
        other => panic!("{other:?}"),
    };
    for text in [
        "echo A\necho B\tb",
        "echo A\r\necho B\tb",
        "echo A\recho B\tb",
    ] {
        app.state.overlay = Some(Overlay::GoToId(GoToPrompt {
            kind: PromptKind::Pipe,
            ..GoToPrompt::default()
        }));
        app.paste(text);
        assert_eq!(open(&app).input.text(), "echo A⏎echo B⇥b");
        assert!(
            app.screen().contains("The paste had 2 lines"),
            "{}",
            app.screen()
        );
        // Neither Enter nor the button takes it as it is.
        app.keys("enter");
        assert!(is_open(&app));
        let (x, y) = app.find_text("[ Accept ]");
        app.click(x + 2, y);
        assert!(is_open(&app));
        app.keys("esc");
        assert_eq!(prompt(&app), "", "a cancel pastes nothing");
    }
    app.paste("echo A\necho B");
    assert_screen!(app, "field_editor_lines");
    // The user's own choice of what stands between the two.
    app.keys("home right right right right right right delete");
    app.type_text("; ");
    app.keys("enter");
    assert_eq!(prompt(&app), "echo A; echo B");
    // One line, with the break a copied line ends in, is just pasted.
    app.keys("ctrl+u");
    app.paste("wc -c\n");
    assert_eq!(prompt(&app), "wc -c");
}

/// The same in a view's field, and in the larger editor itself.
#[test]
fn every_one_line_field_shows_a_paste_of_several_lines() {
    let mut app = recast(100, 30);
    app.keys("ctrl+l ctrl+a");
    app.paste("a.test\nb.test");
    assert_eq!(open(&app).input.text(), "a.test⏎b.test");
    app.keys("ctrl+a");
    app.paste("c.test\n");
    assert!(!open(&app).unresolved());
    app.paste("x\ny");
    assert!(open(&app).unresolved());
}

#[test]
fn a_secret_refuses_a_paste_of_several_lines() {
    let mut app = App::sized(100, 30);
    let input = LineInput::secret();
    app.state.overlay = Some(Overlay::Field(Box::new(FieldEditor {
        input,
        label: "API key".to_owned(),
        help: field::help::SECRET,
        pasted_lines: 0,
        beneath: None,
    })));
    app.paste("one\ntwo");
    assert_eq!(open(&app).input.text(), "");
    assert!(app.toast().starts_with("Not pasted"), "{}", app.toast());
}
