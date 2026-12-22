//! Settings › Wordlists as a map (L3, `docs/ux/settings.md` §4.6,
//! QA-189): each entry a row with its path status, Enter edits the path,
//! Del removes the entry, `+ add wordlist` asks for a name and then a path,
//! every write through the J5 writer.

use super::*;

fn wordlist_rows(app: &App) -> Vec<String> {
    app.screen()
        .lines()
        .filter(|l| l.contains("common") || l.contains("big"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn wordlists_are_listed_with_editable_sections_and_a_path_status() {
    let tmp = tempfile::tempdir().unwrap();
    let list = tmp.path().join("common.txt");
    std::fs::write(&list, "admin\n").unwrap();
    let text = format!(
        "[wordlists]\ncommon = \"{}\"\nbig = \"{}\"\n",
        list.display(),
        tmp.path().join("nope.txt").display()
    );
    let dir = dir_with(Some(&text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Wordlists);
    fake.run(&mut app);
    let screen = app.screen();
    assert!(
        !screen.contains("Wordlists · [wordlists] · read-only"),
        "{screen}"
    );
    assert!(screen.contains("+ add wordlist"), "{screen}");
    // Above the read-only separator now (§3.1 order).
    let at = |s: &str| screen.find(s).unwrap_or(usize::MAX);
    assert!(at("Wordlists") < at("read-only ──"), "{screen}");
    let rows = wordlist_rows(&app);
    assert!(
        rows.iter().any(|r| r.contains("common") && r.contains('✓')),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|r| r.contains("big") && r.contains("! not found")),
        "{rows:?}"
    );
}

#[test]
fn add_wordlist_asks_a_name_then_a_path_and_writes_one_key() {
    let dir = dir_with(Some("[wordlists]\ncommon = \"/lists/common.txt\"\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    // A name that exists, then one with a bad character, are refused.
    app.type_text("common");
    app.keys("enter");
    assert!(
        app.screen().contains("common already exists"),
        "{}",
        app.screen()
    );
    for _ in 0..6 {
        app.keys("backspace");
    }
    app.type_text("Big.list");
    app.keys("enter");
    assert!(
        app.screen().contains("a name is 1-64 of"),
        "{}",
        app.screen()
    );
    for _ in 0..8 {
        app.keys("backspace");
    }
    app.type_text("big");
    app.keys("enter");
    assert!(app.screen().contains("big = ["), "{}", app.screen());
    // An empty path is refused; a path is written.
    app.keys("enter");
    assert!(
        app.screen().contains("Type the wordlist's path"),
        "{}",
        app.screen()
    );
    app.type_text("~/lists/big.txt");
    app.keys("enter");
    let saves = fake.saves();
    assert_eq!(saves.len(), 1, "{saves:?}");
    assert_eq!(saves[0].edit.path, ["wordlists"]);
    assert_eq!(saves[0].edit.key, "big");
    assert_eq!(saves[0].expect, None, "a new key must still be absent");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(text.contains("common = \"/lists/common.txt\""), "{text}");
    assert!(text.contains("big = \"~/lists/big.txt\""), "{text}");
    assert!(app.screen().contains("big"), "{}", app.screen());
}

#[test]
fn enter_edits_a_path_and_del_removes_the_entry() {
    let dir = dir_with(Some(
        "[wordlists]\ncommon = \"/lists/common.txt\" # mine\nbig = \"/lists/big.txt\"\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Wordlists);
    // Rows are by name: big, then common.
    select(&mut app, "big");
    app.act(Action::Settings(SettingsCmd::Reset));
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(!text.contains("big ="), "{text}");
    assert!(text.contains("common ="), "{text}");
    select(&mut app, "common");
    // The footer names who uses it.
    assert!(
        app.screen()
            .contains("used by ffuf: common paths (http.ffuf"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    app.type_text("/lists/other.txt");
    app.keys("enter");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains("common = \"/lists/other.txt\" # mine"),
        "{text}"
    );
    // Undo puts the old path back.
    app.act(Action::Settings(SettingsCmd::Undo));
    fake.run(&mut app);
    assert!(file(dir.path()).contains("common = \"/lists/common.txt\""));
}

/// QA-208: undoing a wordlist removal puts the entry back where it was,
/// with its trailing comment — not appended to the table's end.
#[test]
fn undo_of_a_removal_restores_its_place_and_comment() {
    let dir = dir_with(Some(
        "[wordlists]\n# the main list\ncommon = \"/lists/common.txt\" # inline\n\
         missing = \"/lists/missing.txt\"\nadir = \"/lists/a.txt\"\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Wordlists);
    fake.run(&mut app);
    select(&mut app, "common");
    app.act(Action::Settings(SettingsCmd::Reset));
    fake.run(&mut app);
    let after_del = file(dir.path());
    assert!(!after_del.contains("common ="), "removed: {after_del}");
    assert!(after_del.contains("# the main list"), "{after_del}");
    // Undo restores the line verbatim, in place.
    app.act(Action::Settings(SettingsCmd::Undo));
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains("common = \"/lists/common.txt\" # inline"),
        "comment kept: {text}"
    );
    let at = |s: &str| text.find(s).expect(s);
    assert!(
        at("# the main list") < at("common =") && at("common =") < at("missing ="),
        "back in its place: {text}"
    );
}

#[test]
fn snapshots_wordlists() {
    for (w, h) in [(80, 24), (200, 60)] {
        let dir = dir_with(Some(
            "[wordlists]\ncommon = \"/nonexistent/seclists/Discovery/Web-Content/common.txt\"\nraft-small-directories = \"/nonexistent/raft-small-directories.txt\"\n",
        ));
        let (mut app, fake) = app_on(dir.path(), w, h);
        open(&mut app, SectionId::Wordlists);
        fake.run(&mut app);
        select(&mut app, "common");
        assert_screen!(app, "settings_wordlists");
        select(&mut app, "+ add wordlist");
        app.keys("enter");
        // The name step: its footer guidance sits on two rows (L3/L5).
        assert_screen!(app, "settings_wordlists_add_name");
        app.type_text("big");
        app.keys("enter");
        assert_screen!(app, "settings_wordlists_adding");
    }
}
/// K4: in a wordlist's path Tab completes (the Target import prompt's
/// completion, asked through the engine): the longest common prefix, the
/// candidates listed under the row when there are several, `~` kept.
#[test]
fn k4_tab_completes_the_wordlist_path() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["common.txt", "common-big.txt", "other.txt"] {
        std::fs::write(tmp.path().join(name), "admin\n").unwrap();
    }
    std::fs::create_dir(tmp.path().join("lists")).unwrap();
    let base = tmp.path().display().to_string();
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    app.lens();
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    app.type_text("big");
    app.keys("enter");
    // The footer names the keys: Tab completes (and moves on when there
    // is nothing to complete), Shift+Tab leaves the field.
    let screen = app.screen();
    assert!(
        screen.contains("Tab completes, else moves on · Shift+Tab out"),
        "{screen}"
    );
    // Several names: the common prefix is typed, the names are listed.
    app.type_text(&format!("{base}/co"));
    app.keys("tab");
    fake.run(&mut app);
    let holds = |app: &App, text: &str| {
        let s = app.screen();
        s.contains(&format!("[{text}"))
            && ![".", "-", "/", "t"]
                .iter()
                .any(|more| s.contains(&format!("[{text}{more}")))
    };
    assert!(holds(&app, &format!("{base}/common")), "{}", app.screen());
    let screen = app.screen();
    assert!(screen.contains("common-big.txt  common.txt"), "{screen}");
    // Typing narrows it: one name is completed whole, the list goes.
    app.type_text(".");
    assert!(!app.screen().contains("common-big.txt"), "typing hides it");
    app.keys("tab");
    fake.run(&mut app);
    assert!(
        holds(&app, &format!("{base}/common.txt")),
        "{}",
        app.screen()
    );
    assert!(!app.screen().contains("common-big.txt"), "{}", app.screen());
    // A folder gets its slash, so the next Tab looks inside it.
    app.keys("ctrl+u");
    app.type_text(&format!("{base}/li"));
    app.keys("tab");
    fake.run(&mut app);
    assert!(holds(&app, &format!("{base}/lists/")), "{}", app.screen());
    // Nothing matches: said so, and the text is kept.
    app.keys("ctrl+u");
    app.type_text(&format!("{base}/zz"));
    app.keys("tab");
    fake.run(&mut app);
    assert!(holds(&app, &format!("{base}/zz")), "{}", app.screen());
    assert!(
        app.screen().contains("No file or folder starts with that"),
        "{}",
        app.screen()
    );
    // `~` alone completes to the home folder's slash without a listing.
    app.keys("ctrl+u");
    app.type_text("~");
    app.keys("tab");
    fake.run(&mut app);
    assert!(app.screen().contains("[~/"), "{}", app.screen());
    // Enter saves what was completed.
    app.keys("ctrl+u");
    app.type_text(&format!("{base}/oth"));
    app.keys("tab");
    fake.run(&mut app);
    app.keys("enter");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains(&format!("big = \"{base}/other.txt\"")),
        "{text}"
    );
}

/// K4 UX review: the footer says what Tab does when nothing matches too
/// (it moves on), and that hint and the way out fit at 80x24 (Enter is
/// on the status line there); a second Tab after "nothing matches" does
/// move on.
#[test]
fn k4_the_tab_hint_is_true_and_fits_at_80x24() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().display().to_string();
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    app.lens();
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    app.type_text("big");
    app.keys("enter");
    let screen = app.screen();
    assert!(
        screen.contains("Tab completes, else moves on · Shift+Tab out"),
        "{screen}"
    );
    let status = screen.lines().last().unwrap_or_default();
    assert!(status.contains("Enter save"), "{status}");
    assert!(screen.contains("▸ Wordlists · [wordlists]"), "{screen}");
    // Nothing matches: the first Tab says so, the second moves the focus
    // on (to the next pane), as the hint says.
    app.type_text(&format!("{base}/zz"));
    app.keys("tab");
    fake.run(&mut app);
    assert!(
        app.screen().contains("No file or folder starts with that"),
        "{}",
        app.screen()
    );
    app.keys("tab");
    fake.run(&mut app);
    let screen = app.screen();
    assert!(
        screen.contains("▸ Sections") && !screen.contains("▸ Wordlists · [wordlists]"),
        "the focus moved on:\n{screen}"
    );
    // QA-2916: and the field went with it (its hint line too).
    assert!(
        !screen.contains(super::super::render::PATH_TAB_HINT),
        "{screen}"
    );
}

/// QA-2916: Tab (with nothing to complete) and Shift+Tab leave the path
/// field for good: the field closes as on a click elsewhere (an edited
/// path is saved if valid, a new wordlist is dropped and said so), the
/// focus moves once, and typing no longer lands in it. The pane focus
/// moved while the field stayed open and live.
#[test]
fn qa2916_tab_and_shift_tab_out_of_the_path_field_close_it() {
    for key in ["tab", "shift+tab"] {
        // A new wordlist: after "nothing matches", Tab leaves.
        let dir = dir_with(Some("[wordlists]\ncommon = \"/lists/common.txt\"\n"));
        let (mut app, fake) = app_on(dir.path(), 160, 45);
        app.lens();
        open(&mut app, SectionId::Wordlists);
        select(&mut app, "+ add wordlist");
        app.keys("enter");
        app.type_text("x");
        app.keys("enter");
        app.type_text("/nonexistent-hexe-dir/zzz");
        if key == "tab" {
            app.keys("tab");
            fake.run(&mut app);
            assert!(
                app.screen().contains("No file or folder starts with that"),
                "{}",
                app.screen()
            );
        }
        app.keys(key);
        fake.run(&mut app);
        let screen = app.screen();
        assert!(
            !screen.contains("x = ["),
            "{key}: the field closed\n{screen}"
        );
        assert!(
            !screen.contains(super::super::render::PATH_TAB_HINT),
            "{key}: its hint went\n{screen}"
        );
        assert!(
            !screen.contains("No file or folder starts with that"),
            "{key}\n{screen}"
        );
        assert!(
            screen.contains("New wordlist dropped · not saved"),
            "{key}\n{screen}"
        );
        assert!(
            screen.contains("▸ Sections") && !screen.contains("▸ Wordlists · [wordlists]"),
            "{key}: one pane has the focus\n{screen}"
        );
        // No input is left to take the typing, and nothing was written.
        assert!(
            !app.screen().contains("Enter save"),
            "{key}: no input\n{}",
            app.screen()
        );
        let text = file(dir.path());
        assert!(!text.contains("x ="), "{key}: {text}");
        // Going on does not bring the field back.
        app.keys(key);
        let screen = app.screen();
        assert!(!screen.contains("x = ["), "{screen}");
        assert!(!screen.contains("Enter save"), "{screen}");

        // An entry being edited: leaving saves the valid path, once.
        let dir = dir_with(Some("[wordlists]\ncommon = \"/lists/common.txt\"\n"));
        let (mut app, fake) = app_on(dir.path(), 160, 45);
        app.lens();
        open(&mut app, SectionId::Wordlists);
        select(&mut app, "common");
        app.keys("enter");
        app.keys("ctrl+u");
        app.type_text("/nonexistent-hexe-dir/other.txt");
        if key == "tab" {
            app.keys("tab");
            fake.run(&mut app);
        }
        app.keys(key);
        let saves = fake.saves();
        assert_eq!(saves.len(), 1, "{key}: one write: {saves:?}");
        fake.run(&mut app);
        let text = file(dir.path());
        assert!(
            text.contains("common = \"/nonexistent-hexe-dir/other.txt\""),
            "{key}: {text}"
        );
        let screen = app.screen();
        assert!(
            !screen.contains(super::super::render::PATH_TAB_HINT),
            "{key}\n{screen}"
        );
        assert!(screen.contains("▸ Sections"), "{key}\n{screen}");
        assert!(
            !app.screen().contains("Enter save"),
            "{key}: no input\n{}",
            app.screen()
        );
    }
}

/// K4: a listed name is a click target; the press does not leave the field
/// and the release completes the path with that name.
#[test]
fn k4_a_click_on_a_listed_name_completes_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["common.txt", "common-big.txt"] {
        std::fs::write(tmp.path().join(name), "admin\n").unwrap();
    }
    let base = tmp.path().display().to_string();
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    app.lens();
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    app.type_text("big");
    app.keys("enter");
    app.type_text(&format!("{base}/c"));
    app.keys("tab");
    fake.run(&mut app);
    let (x, y) = app.find_text("common-big.txt");
    app.click(x + 2, y);
    fake.run(&mut app);
    // The field scrolls to the caret, so a long temp path shows only its
    // tail; the whole value is checked in the saved file below.
    let screen = app.screen();
    let field = screen
        .lines()
        .find(|l| l.contains("common-big.txt") && l.contains('['))
        .unwrap_or_else(|| panic!("no field: {screen}"));
    let tail = base.rsplit('/').next().unwrap_or_default();
    assert!(
        field.contains(&format!("{tail}/common-big.txt")),
        "{screen}"
    );
    assert!(!screen.contains("common.txt"), "the list went: {screen}");
    assert!(fake.saves().is_empty(), "the click wrote nothing");
    app.keys("enter");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains(&format!("big = \"{base}/common-big.txt\"")),
        "{text}"
    );
}

/// K4: Tab with nothing to complete (an empty field, or after "nothing
/// matches") and Shift+Tab are not taken by the field, so focus can leave
/// it as before; Tab never blocks: the completion is an engine request.
#[test]
fn k4_tab_leaves_when_there_is_nothing_to_complete() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    app.lens();
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    app.type_text("big");
    app.keys("enter");
    let completions = |fake: &Fake| {
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Complete(..)))
            .count()
    };
    // With text: exactly one request, answered later (nothing is read
    // on the UI thread).
    app.type_text("/nonexistent-hexe-dir/x");
    app.keys("tab");
    assert_eq!(completions(&fake), 1);
    fake.run(&mut app);
    assert!(
        app.screen().contains("No file or folder starts with that"),
        "{}",
        app.screen()
    );
    // The same text again: Tab is the field's no longer.
    app.keys("tab");
    assert_eq!(completions(&fake), 0, "no second request for the same text");
    // Shift+Tab never asks; neither does Tab in an empty field.
    for key in ["shift+tab", "tab"] {
        let (mut app, fake) = app_on(dir.path(), 120, 30);
        app.lens();
        open(&mut app, SectionId::Wordlists);
        select(&mut app, "+ add wordlist");
        app.keys("enter");
        app.type_text("big");
        app.keys("enter");
        if key == "shift+tab" {
            app.type_text("/tmp/x");
        }
        app.keys(key);
        assert_eq!(completions(&fake), 0, "{key}");
    }
}

/// Rule 12: the open wordlist path is a `Field(Path)` in the tree, with
/// the role's completion, and the dispatcher's Tab there is that action.
#[test]
fn the_wordlist_path_is_a_path_field_that_completes() {
    let dir = dir_with(None);
    let (mut app, _fake) = app_on(dir.path(), 120, 30);
    app.lens();
    open(&mut app, SectionId::Wordlists);
    select(&mut app, "+ add wordlist");
    app.keys("enter");
    app.type_text("big");
    app.keys("enter");
    let view = app.state.ui_view().expect("a view");
    let focused = view.focus().last().map(|n| n.role.clone());
    assert_eq!(focused, Some(crate::ui::roles::field::PATH));
    assert_eq!(
        view.key(crate::action::Action::FocusNext),
        crate::action::Action::FieldComplete
    );
}
