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
