//! Settings › Keymap, the keymap editor (J2, `docs/ux/settings.md` §11.1):
//! the capture reads keys raw (Ctrl+Q binds instead of quitting), the
//! review warns about conflicts, the kitty protocol and text fields, the
//! write goes through the J5 writer (comments kept, dry run, undo) and the
//! reload makes the new key live in dispatch and help. Driven by keys and
//! by clicks through the hit map; snapshots at 80×24 and 200×60.

use super::*;
use crate::config::edit::ConfigFile;

const KEYMAP: &str = "# my keys\n[recast]\n\"recast.cast\" = [\"f9\"] # nine\n";

fn keymap_dir(text: Option<&str>) -> tempfile::TempDir {
    let dir = dir_with(None);
    if let Some(t) = text {
        std::fs::write(dir.path().join("keymap.toml"), t).unwrap();
    }
    dir
}

fn keymap_file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("keymap.toml")).unwrap_or_default()
}

fn chord(s: &str) -> KeyChord {
    s.parse().unwrap()
}

/// Opens Settings › Keymap on context `ctx`.
fn keymap_on(app: &mut App, ctx: Context) {
    open(app, SectionId::Keymap);
    let i = Context::ALL.iter().position(|c| *c == ctx).unwrap();
    app.act(Action::Settings(SettingsCmd::KeyContext(i)));
    app.settle();
}

/// Searches for `q` and lands on the first match.
fn search(app: &mut App, q: &str) {
    app.keys("/");
    app.type_text(q);
    app.keys("enter");
}

/// The cell of the first occurrence of `text` on screen.
fn cell_of(app: &App, text: &str) -> (u16, u16) {
    for (y, line) in app.screen().lines().enumerate() {
        if let Some(at) = line.find(text) {
            let x = line[..at].chars().count();
            return (u16::try_from(x).unwrap(), u16::try_from(y).unwrap());
        }
    }
    panic!("{text:?} not on screen:\n{}", app.screen());
}

/// Clicks the middle of the first `text` on screen.
fn click_text(app: &mut App, text: &str) {
    let (x, y) = cell_of(app, text);
    let w = u16::try_from(text.chars().count()).unwrap();
    app.click(x + w / 2, y);
}

#[test]
fn capture_binds_ctrl_q_without_quitting_and_the_reload_makes_it_live() {
    let dir = keymap_dir(Some(KEYMAP));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.help");
    assert!(app.screen().contains("▸ Show keyboard"), "{}", app.screen());
    // `?` and F1, then `+ add`.
    app.keys("right right enter");
    assert!(app.state.capturing_keys());
    assert!(
        app.screen().contains("Press the new key"),
        "{}",
        app.screen()
    );
    // Ctrl+Q is read, not run.
    app.keys("ctrl+q");
    assert!(!app.state.should_quit);
    assert!(!app.state.capturing_keys());
    let screen = app.screen();
    assert!(
        screen.contains("Got Ctrl+Q · the terminal sent 'q' + Ctrl"),
        "{screen}"
    );
    assert!(
        screen.contains("✗ Ctrl+Q is Quit hexe here: only one can have it"),
        "{screen}"
    );
    // Not that one: try another key.
    click_text(&mut app, "[ Other key ]");
    assert!(app.state.capturing_keys());
    app.keys("f12");
    assert!(app.screen().contains("Got F12"), "{}", app.screen());
    app.keys("enter");
    fake.run(&mut app);
    let text = keymap_file(dir.path());
    assert!(text.starts_with(KEYMAP), "comments kept:\n{text}");
    assert!(
        text.contains("[global]\n\"app.help\" = [\"?\", \"f1\", \"f12\"]\n"),
        "{text}"
    );
    // Live in dispatch, help and the palette without a restart.
    assert_eq!(
        app.state.keymap.lookup(&[], &chord("f12")),
        Some(&Action::Help)
    );
    assert!(app.screen().contains("Bound F12"), "{}", app.screen());
    assert!(app
        .state
        .labeler()
        .chords(&Action::Help, &[])
        .contains(&chord("f12")));
    app.keys("f12");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Help(_))),
        "F12 opens help"
    );
}

#[test]
fn esc_and_a_click_cancel_the_capture() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.quit");
    app.keys("enter");
    assert!(app.state.capturing_keys());
    app.keys("esc");
    assert!(!app.state.capturing_keys());
    assert!(!app.screen().contains("Press the new key"));
    app.keys("enter");
    click_text(&mut app, "[ Cancel ]");
    assert!(!app.state.capturing_keys());
    // A click on a section leaves too.
    app.keys("enter");
    click_text(&mut app, "Proxy");
    assert!(!app.state.capturing_keys());
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert!(!dir.path().join("keymap.toml").exists());
}

#[test]
fn a_conflict_offers_to_unbind_the_other_action_and_undo_restores_both() {
    let dir = keymap_dir(Some(KEYMAP));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.help");
    app.keys("enter ctrl+q");
    // QA-260: unbinding Quit's last key is refused, shown on the review.
    assert_screen!(app, "keymap_conflict");
    click_text(&mut app, "[ Bind, unbind it ]");
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert!(app
        .screen()
        .contains("Not bound · needs any key · Quit hexe"));
    // The default is not to unbind: Enter on the review picks Other key.
    app.keys("esc enter ctrl+q enter");
    assert!(app.state.capturing_keys());
    app.keys("ctrl+t");
    click_text(&mut app, "[ Bind, unbind it ]");
    let saves = fake.saves();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].file, ConfigFile::Keymap);
    assert_eq!(saves[0].also.len(), 1, "{:?}", saves[0]);
    assert_eq!(saves[0].also_expect.len(), 1, "{:?}", saves[0]);
    fake.run(&mut app);
    let text = keymap_file(dir.path());
    // `?` (the selected key) was replaced.
    assert!(
        text.contains("\"app.help\" = [\"ctrl+t\", \"f1\"]"),
        "{text}"
    );
    assert!(text.contains("\"proxy.intercept_toggle\" = []"), "{text}");
    assert_eq!(
        app.state.keymap.lookup(&[], &chord("ctrl+t")),
        Some(&Action::Help)
    );
    assert!(app
        .state
        .keymap
        .bindings_for(&Action::ToggleIntercept, &[])
        .is_empty());
    // One undo restores both entries.
    app.keys("ctrl+z");
    fake.run(&mut app);
    // QA-265 (settings.md open question 5, resolved): the undo leaves the
    // file byte-identical — the `[global]` header that was created for the
    // unbind, now emptied, is dropped with its blank line.
    assert_eq!(keymap_file(dir.path()), KEYMAP);
    assert_eq!(
        app.state.keymap.lookup(&[], &chord("ctrl+t")),
        Some(&Action::ToggleIntercept)
    );
}

#[test]
fn remove_and_reset_a_key_by_keyboard() {
    let dir = keymap_dir(Some(KEYMAP));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    // F9 is the user's key; Del removes it.
    app.keys("delete");
    fake.run(&mut app);
    let text = keymap_file(dir.path());
    assert!(text.contains("\"recast.cast\" = [] # nine"), "{text}");
    assert!(app
        .state
        .keymap
        .bindings_for(&Action::CastRequest, &[Context::Recast])
        .is_empty());
    // Del on `+ add` resets to the defaults: the entry goes.
    app.keys("delete");
    fake.run(&mut app);
    let text = keymap_file(dir.path());
    assert!(!text.contains("recast.cast"), "{text}");
    assert!(text.starts_with("# my keys\n[recast]\n"), "{text}");
    assert_eq!(
        app.state
            .keymap
            .lookup(&[Context::Recast], &chord("ctrl+space")),
        Some(&Action::CastRequest)
    );
    app.keys("right right delete");
    assert!(
        app.toast().contains("already has its default"),
        "{}",
        app.toast()
    );
}

#[test]
fn a_context_inherits_global_and_overrides_only_there() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "intercept_toggle");
    assert!(app.screen().contains("From Global"), "{}", app.screen());
    app.keys("enter f9 enter");
    fake.run(&mut app);
    // The row moved from From Global to Bound here and stays selected.
    let screen = app.screen();
    let bound = screen.find("Bound here").unwrap_or(usize::MAX);
    let row = screen.find("▸ Toggle intercept").unwrap_or(0);
    assert!(bound < row, "{screen}");
    let text = keymap_file(dir.path());
    assert!(
        text.starts_with(crate::config::edit::NEW_KEYMAP_HEADER),
        "{text}"
    );
    assert!(
        text.contains("[recast]\n\"proxy.intercept_toggle\" = \"f9\"\n"),
        "{text}"
    );
    let chain = [Context::Editor, Context::Recast];
    let km = &app.state.keymap;
    assert_eq!(
        km.lookup(&chain, &chord("f9")),
        Some(&Action::ToggleIntercept)
    );
    // Global's key still works there; the Recast override of F9 does not leak
    // to Proxy, which keeps the default global F9 (insertion.toggle, M6).
    assert_eq!(
        km.lookup(&chain, &chord("ctrl+t")),
        Some(&Action::ToggleIntercept)
    );
    assert_eq!(
        km.lookup(&[Context::Proxy], &chord("f9")).map(Action::id),
        Some("insertion.toggle")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.path().join("keymap.toml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn the_review_warns_about_kitty_only_and_indistinguishable_keys() {
    let dir = keymap_dir(None);
    let (mut app, _fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    app.keys("enter ctrl+i");
    let screen = app.screen();
    assert!(
        screen.contains("! Needs the kitty keyboard protocol, which is off here"),
        "{screen}"
    );
    assert_screen!(app, "keymap_kitty");
    app.keys("esc enter tab");
    let screen = app.screen();
    assert!(
        screen.contains("Got Tab · the terminal sent Tab"),
        "{screen}"
    );
    assert!(screen.contains("Ctrl+I"), "{screen}");
    // A bare letter in Recast types in its editors.
    app.keys("esc enter x");
    assert!(
        app.screen().contains("! In Editor it types text instead"),
        "{}",
        app.screen()
    );
    // A bare modifier (kitty reports one with all keys as escape codes) is
    // not the capture: Ctrl held before the K of a chord keeps it waiting.
    app.keys("esc enter");
    let waiting = app.screen();
    app.raw_event(crossterm::event::Event::Key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftControl),
            crossterm::event::KeyModifiers::CONTROL,
        ),
    ));
    assert_eq!(app.screen(), waiting);
    // A key hexe cannot bind (a media key, as kitty reports one).
    app.raw_event(crossterm::event::Event::Key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Media(crossterm::event::MediaKeyCode::Play),
            crossterm::event::KeyModifiers::NONE,
        ),
    ));
    assert!(
        app.screen().contains("hexe cannot bind this key"),
        "{}",
        app.screen()
    );
    let screen = app.screen();
    assert!(screen.contains("[ Other key ]  [ Cancel ]"), "{screen}");
    assert!(!screen.contains("[ Bind"), "{screen}");
}

#[test]
fn the_mouse_steps_contexts_selects_chips_and_captures() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    let (x, y) = cell_of(&app, "‹ Global ›");
    app.click(x + 9, y);
    assert!(app.screen().contains("‹ Proxy ›"), "{}", app.screen());
    let (x, y) = cell_of(&app, "‹ Proxy ›");
    app.click(x, y);
    assert!(app.screen().contains("‹ Global ›"), "{}", app.screen());
    search(&mut app, "app.help");
    // A click selects F1; a double click on it captures its replacement.
    let (x, y) = cell_of(&app, "F1");
    app.click(x, y);
    assert!(app.screen().contains("[F1]"), "{}", app.screen());
    app.dbl(x, y);
    assert!(app.state.capturing_keys());
    app.keys("f11");
    click_text(&mut app, "[ Bind ]");
    fake.run(&mut app);
    assert!(
        keymap_file(dir.path()).contains("\"app.help\" = [\"?\", \"f11\"]"),
        "{}",
        keymap_file(dir.path())
    );
    // `+ add` is one click.
    click_text(&mut app, "+ add");
    assert!(app.state.capturing_keys());
    app.keys("esc");
    // The footer's Reset button.
    click_text(&mut app, "[ Reset to default ]");
    fake.run(&mut app);
    assert!(!keymap_file(dir.path()).contains("app.help"));
}

#[test]
fn renamed_entries_are_rewritten_under_their_new_names() {
    let text = "[repeater]\n\"repeater.send\" = \"f9\"\n";
    let dir = keymap_dir(Some(text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    assert!(app.screen().contains("• [F9]"), "{}", app.screen());
    app.keys("enter f8 enter");
    fake.run(&mut app);
    let out = keymap_file(dir.path());
    assert!(out.contains("[recast]\n\"recast.cast\" = \"f8\""), "{out}");
    assert!(!out.contains("repeater.send"), "{out}");
    assert_eq!(
        app.state.keymap.lookup(&[Context::Recast], &chord("f8")),
        Some(&Action::CastRequest)
    );
}

/// QA-330: binding a key to an action read from a legacy `[repeater]` entry
/// leaves the selection on that action after the migrate + reload, not on the
/// next row (an immediate second Enter would otherwise edit the wrong action).
#[test]
fn a_bind_that_migrates_a_legacy_entry_keeps_the_row_selected() {
    let text = "[repeater]\n\"repeater.send\" = \"f9\"\n";
    let dir = keymap_dir(Some(text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    // Select Cast request by clicking its row (not search, whose selection
    // sits on the search field), as the QA-330 repro navigates to it. The
    // legacy `[repeater]` entry adds two deprecation-warning rows above it.
    click_text(&mut app, "Cast request");
    assert!(app.screen().contains("▸ Cast request"), "{}", app.screen());
    app.keys("enter f8 enter");
    fake.run(&mut app);
    assert!(
        app.screen().contains("▸ Cast request"),
        "selection stays on Cast request\n{}",
        app.screen()
    );
}

/// QA-331: Ctrl+Z undoes a bind that migrated a legacy `[repeater]` entry —
/// the undo restores the binding under the canonical name, so the dry run does
/// not reject it for re-introducing the deprecation warning.
#[test]
fn undo_of_a_bind_that_migrated_a_legacy_entry_restores_the_binding() {
    let text = "[repeater]\n\"repeater.send\" = \"f9\"\n";
    let dir = keymap_dir(Some(text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    app.keys("enter f12 enter");
    fake.run(&mut app);
    assert_eq!(
        app.state.keymap.lookup(&[Context::Recast], &chord("f12")),
        Some(&Action::CastRequest),
        "f12 bound before undo"
    );
    // Ctrl+Z: the undo is accepted (no "unknown key" refusal) and f12 is gone (f8 is the mode menu since Q1).
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(
        !app.screen().contains("Not undone"),
        "undo accepted\n{}",
        app.screen()
    );
    assert_eq!(
        app.state.keymap.lookup(&[Context::Recast], &chord("f12")),
        None,
        "f12 unbound after undo"
    );
    assert_eq!(
        app.state.keymap.lookup(&[Context::Recast], &chord("f9")),
        Some(&Action::CastRequest),
        "f9 restored after undo"
    );
    let out = keymap_file(dir.path());
    // The binding is back under the canonical name, warning-free.
    assert!(out.contains("recast.cast"), "{out}");
    assert!(
        !out.contains("repeater.send"),
        "no legacy spelling back:\n{out}"
    );
}

/// QA-260: the keyboard cannot be locked out. Removing the last key of
/// Quit, or the last key every terminal sends of the command palette
/// (`ctrl+p`; `ctrl+shift+p` needs the kitty protocol), is refused with a
/// toast; removing one of two plain keys is fine.
#[test]
fn the_last_key_of_quit_or_the_palette_cannot_be_removed_regression() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.quit");
    app.keys("delete");
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert!(!dir.path().join("keymap.toml").exists());
    assert!(
        app.screen()
            .contains("Not saved · needs any key · Quit hexe"),
        "{}",
        app.screen()
    );
    // The palette: `ctrl+p` (every terminal) is refused while only
    // `ctrl+shift+p` (kitty) would be left; `ctrl+shift+p` may go.
    app.keys("esc");
    search(&mut app, "app.palette");
    app.keys("right delete");
    fake.run(&mut app);
    assert!(!dir.path().join("keymap.toml").exists());
    assert!(
        app.screen().contains("needs a non-kitty key"),
        "{}",
        app.screen()
    );
    app.keys("left delete");
    fake.run(&mut app);
    let text = keymap_file(dir.path());
    assert!(text.contains("\"app.palette\" = \"ctrl+p\""), "{text}");
    assert_eq!(
        app.state.keymap.lookup(&[], &chord("ctrl+p")),
        Some(&Action::CommandPalette)
    );
}

/// QA-264: the raw key read ends on a bracketed paste (nothing bound from
/// its text), on focus loss and on a resize, as on Esc and a click.
#[test]
fn a_paste_focus_loss_or_resize_ends_the_capture_regression() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.help");
    app.keys("enter");
    assert!(app.state.capturing_keys());
    app.paste("x\r\nctrl+q\r");
    assert!(!app.state.capturing_keys());
    assert!(!app.screen().contains("Got "), "{}", app.screen());
    app.keys("enter");
    assert!(app.state.capturing_keys());
    app.focus(false);
    assert!(!app.state.capturing_keys());
    app.focus(true);
    app.keys("enter");
    assert!(app.state.capturing_keys());
    app.resize(100, 30);
    assert!(!app.state.capturing_keys());
    assert!(!app.screen().contains("Press the new key"));
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert!(!dir.path().join("keymap.toml").exists());
}

/// QA-261: undo restores an entry the user wrote over several lines.
#[test]
fn undo_restores_a_multi_line_entry_regression() {
    let text = "# mine\n[recast]\n\"recast.cast\" = [\n  \"f9\", # nine\n  \"f8\",\n]\n";
    let dir = keymap_dir(Some(text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    app.keys("right right enter f12 enter");
    fake.run(&mut app);
    assert!(
        keymap_file(dir.path()).contains("[\"f9\", \"f8\", \"f12\"]"),
        "{}",
        keymap_file(dir.path())
    );
    app.keys("ctrl+z");
    fake.run(&mut app);
    let back = keymap_file(dir.path());
    assert_eq!(
        back,
        "# mine\n[recast]\n\"recast.cast\" = [\"f9\", \"f8\"]\n"
    );
    let ctx = [Context::Recast];
    assert_eq!(app.state.keymap.lookup(&ctx, &chord("f12")), None);
    assert_eq!(
        app.state.keymap.lookup(&ctx, &chord("f8")),
        Some(&Action::CastRequest)
    );
}

/// QA-262: the binding a write unbinds is checked like the main entry: an
/// outside edit of it since the review opened refuses the write.
#[test]
fn an_outside_edit_of_the_unbound_entry_refuses_the_write_regression() {
    let dir = keymap_dir(Some(KEYMAP));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Global);
    search(&mut app, "app.help");
    app.keys("enter ctrl+t");
    let theirs = format!("{KEYMAP}[global]\n\"proxy.intercept_toggle\" = [\"ctrl+t\", \"f7\"]\n");
    std::fs::write(dir.path().join("keymap.toml"), &theirs).unwrap();
    click_text(&mut app, "[ Bind, unbind it ]");
    fake.run(&mut app);
    assert_eq!(keymap_file(dir.path()), theirs);
    // UX-02-03: at 80 a long toast is cut beside the fixed anchors; the
    // whole text is the toast's.
    assert!(
        app.toast().contains("keymap.toml changed meanwhile"),
        "{}",
        app.toast()
    );
}

/// QA-263: a second change before the first is saved and reloaded was
/// computed from the old keymap and put the removed key back (Del on `F8`,
/// then Del on `F9`, left `F9, F7`); it waits for the reload now.
#[test]
fn a_change_before_the_last_is_reloaded_waits_regression() {
    let text = "[recast]\n\"recast.cast\" = [\"f9\", \"f8\", \"f7\"]\n";
    let dir = keymap_dir(Some(text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    app.keys("right delete delete");
    assert_eq!(fake.saves().len(), 1);
    assert!(
        app.screen().contains("Saving the last change"),
        "{}",
        app.screen()
    );
    fake.run(&mut app);
    assert!(
        keymap_file(dir.path()).contains("\"recast.cast\" = [\"f9\", \"f7\"]"),
        "{}",
        keymap_file(dir.path())
    );
    // Once reloaded the next Del works on the new keys.
    app.keys("delete");
    fake.run(&mut app);
    assert!(
        keymap_file(dir.path()).contains("\"recast.cast\" = \"f7\""),
        "{}",
        keymap_file(dir.path())
    );
}

#[test]
fn layout_80x24_and_200x60() {
    let dir = keymap_dir(Some(KEYMAP));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    app.keys("j j j j");
    assert_screen!(app, "keymap_recast");
    let mut app2 = app_on(dir.path(), 200, 60).0;
    keymap_on(&mut app2, Context::Recast);
    app2.keys("j j j j");
    assert_screen!(app2, "keymap_recast");
    app2.keys("enter ctrl+t");
    assert_screen!(app2, "keymap_review");
    assert_eq!(
        app.chain(),
        [Context::List, Context::SettingsFields, Context::Settings]
    );
    app.keys("/");
    assert_eq!(
        app.chain(),
        [
            Context::TextInput,
            Context::SettingsFields,
            Context::Settings
        ]
    );
}

/// QA-266: without bracketed paste, a pasted `x⏎` arrives as the key `x`
/// and then Enter. A typed key's review defaults to Cancel, so the Enter
/// binds nothing; binding it takes a deliberate `←` / click on Bind.
#[test]
fn a_pasted_letter_and_newline_bind_nothing_regression() {
    let dir = keymap_dir(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.cast");
    app.keys("enter x enter");
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert!(!dir.path().join("keymap.toml").exists());
    assert!(!app.screen().contains("Got x"), "{}", app.screen());
    // Deliberately: a click on Bind.
    app.keys("enter x");
    click_text(&mut app, "[ Bind ]");
    fake.run(&mut app);
    assert!(
        keymap_file(dir.path()).contains("\"recast.cast\" = [\"x\", \"f5\"]"),
        "{}",
        keymap_file(dir.path())
    );
}

/// UX should-fixes 2 and 5: cut keys are counted (`+2`), and an Alt-only
/// binding says why it is fragile, after its full title.
#[test]
fn cut_keys_are_counted_and_alt_only_rows_carry_a_note() {
    let dir = keymap_dir(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    keymap_on(&mut app, Context::Recast);
    search(&mut app, "recast.history_prev");
    assert!(app.screen().contains("] +2 + add "), "{}", app.screen());
    app.keys("esc");
    // After the No-ALT remap (2026-11-10) the lone Alt-only default is
    // recast.template_change (alt+t, out of the remap's scope); its row still
    // carries the unreliable-Alt note.
    search(&mut app, "recast.template_change");
    let screen = app.screen();
    assert!(
        screen.contains("Change request template · Alt-only: unreliable on"),
        "{screen}"
    );
    assert_screen!(app, "keymap_alt_only");
    app.keys("esc");
    search(&mut app, "alt-only");
    let screen = app.screen();
    assert!(screen.contains("Change request template"), "{screen}");
    // render.toggle now has a Ctrl+Shift primary, so it is no longer Alt-only.
    assert!(!screen.contains("Toggle Raw | Render"), "{screen}");
    assert!(!screen.contains("Go to Recast "), "{screen}");
}
