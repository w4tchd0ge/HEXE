//! F5 in the whole app (user decision 2026-12-21): `Ctrl+F` starts the
//! search of whatever has the focus and no longer forwards; Forward is
//! `Ctrl+Space` in Proxy, the chord that casts in Recast. Driven through
//! the real keymap, dispatcher and tools on the capture scenarios.

use super::{runtime, scenarios, App};
use crate::action::{Action, FindCmd};
use crate::keymap::Context;

/// The app in capture scenario `view` / `state` at 120×40.
fn app(view: &str, state: &str) -> App {
    app_at(view, state, 120, 40)
}

/// The app in capture scenario `view` / `state` at `w`×`h`.
fn app_at(view: &str, state: &str, w: u16, h: u16) -> App {
    let Some(s) = scenarios()
        .into_iter()
        .find(|s| s.view == view && s.state == state)
    else {
        panic!("no scenario {view}/{state}");
    };
    let mut app = App::sized(w, h);
    app.lens();
    (s.setup)(&mut app);
    app.resize(w, h).settle();
    app
}

fn forwards(app: &App) -> bool {
    app.actions().contains(&Action::Forward)
}

/// The row of the screen that holds `text`.
fn row_with(app: &App, text: &str) -> String {
    app.screen()
        .lines()
        .find(|l| l.contains(text))
        .map(str::to_owned)
        .unwrap_or_default()
}

#[test]
fn ctrl_f_opens_the_bar_of_the_focused_message_in_traffic() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("traffic", "exchange-open");
    // Closed, the bar says the size and offers the field.
    assert!(app.screen().contains("/ find"), "{}", app.screen());
    app.keys("ctrl+f").settle();
    assert_eq!(
        app.actions().last(),
        Some(&Action::Find(FindCmd::Open)),
        "Ctrl+F is Find"
    );
    assert!(!forwards(&app), "Ctrl+F no longer forwards");
    assert_eq!(app.chain().first(), Some(&Context::TextInput));
    assert!(app.screen().contains("Plain"), "{}", app.screen());
    // Typing searches the message; the count shows on the bar's row.
    app.type_text("HTTP").settle();
    let row = row_with(&app, "Plain");
    assert!(row.contains("HTTP") && row.contains("1/"), "{row}");
    // Read-only: no replace row, and Tab says why.
    assert!(!app.screen().contains(" All "), "{}", app.screen());
    app.keys("tab").settle();
    assert_eq!(app.toast(), "Read-only message · find only");
    // Esc closes and gives the keys back to the message.
    app.keys("esc").settle();
    assert!(!app.screen().contains("Plain"));
    assert_eq!(app.chain().first(), Some(&Context::Editor));
}

#[test]
fn ctrl_f_on_a_list_opens_its_filter() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("traffic", "populated");
    assert_eq!(app.chain().first(), Some(&Context::List));
    app.keys("ctrl+f").settle();
    assert_eq!(
        app.chain(),
        [
            Context::TextInput,
            Context::List,
            Context::History,
            Context::Proxy
        ],
        "the list's filter field has the keys"
    );
    assert!(!forwards(&app));
}

#[test]
fn ctrl_f_with_nothing_to_search_says_so() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("held", "empty");
    app.keys("ctrl+f").settle();
    assert_eq!(app.toast(), "Nothing to search here");
    assert!(!forwards(&app));
}

#[test]
fn a_held_message_gets_find_and_replace_and_ctrl_space_forwards() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("held", "parked-response");
    app.keys("ctrl+f").settle();
    assert!(!forwards(&app), "Ctrl+F no longer forwards a held message");
    let screen = app.screen();
    assert!(
        screen.contains("Plain") && screen.contains(" All "),
        "{screen}"
    );
    app.keys("esc").settle();
    // Forward is the cast chord in Proxy.
    app.keys("ctrl+space").settle();
    assert!(forwards(&app), "{:?}", app.actions());
}

#[test]
fn recast_gets_the_bar_on_its_editor_and_keeps_ctrl_space_for_cast() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("recast", "response");
    assert!(app.screen().contains("/ find"), "{}", app.screen());
    app.keys("ctrl+f").settle();
    assert_eq!(
        app.chain().first(),
        Some(&Context::TextInput),
        "the find field of the focused pane has the keys"
    );
    assert!(app.screen().contains("Plain"), "{}", app.screen());
    app.keys("esc").settle();
    app.keys("ctrl+space").settle();
    assert!(app.actions().contains(&Action::CastRequest));
    assert!(!forwards(&app));
}

/// A press on the closed bar opens it in the pane pressed, and the keys
/// go there (mouse parity).
#[test]
fn a_click_on_the_closed_bar_opens_it_there() {
    let rt = runtime();
    let _guard = rt.enter();
    let mut app = app("traffic", "exchange-open");
    let (x, y) = app.find_text("/ find");
    app.click(x + 2, y).settle();
    assert_eq!(app.chain().first(), Some(&Context::TextInput));
    assert!(app.screen().contains("Plain"), "{}", app.screen());
    // The chip opens the mode menu; a row sets the mode.
    let (x, y) = app.find_text("Plain");
    app.click(x, y).settle();
    assert!(
        app.screen().contains("Escape sequences"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Regular expression");
    app.click(x, y).settle();
    assert!(app.screen().contains("Regex  ▾"), "{}", app.screen());
}

/// The held message with find and replace open: a regex with a group and
/// its replacement, the first of two matches current.
fn held_replace(w: u16, h: u16) -> App {
    let mut app = app_at("held", "parked-response", w, h);
    app.keys("ctrl+f").settle();
    app.act(Action::FindPick(crate::action::FindPick::Mode(
        hexe_core::find::Mode::Regex,
    )));
    app.paste(r"(\w+)/1\.1").settle();
    app.keys("tab").settle();
    app.paste("${1}/1.0").settle();
    app
}

/// The bar as drawn (rule 4): closed and open in Traffic (read-only, one
/// row), find and replace on a held message (two rows), at 80×24 and
/// 200×60, with colours as tokens and once without colour.
#[test]
fn the_bar_snapshots() {
    let rt = runtime();
    let _guard = rt.enter();
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = app_at("traffic", "exchange-open", w, h);
        insta::assert_snapshot!(format!("find__traffic-closed__{w}x{h}"), app.screen());
        app.keys("ctrl+f").type_text("HTTP").settle();
        insta::assert_snapshot!(format!("find__traffic-open__{w}x{h}"), app.screen());
        let mut app = held_replace(w, h);
        insta::assert_snapshot!(format!("find__held-replace__{w}x{h}"), app.styled());
    }
    let mut app = held_replace(80, 24);
    insta::assert_snapshot!(
        "find__held-replace__80x24__no-colour",
        app.styled_at(crate::theme::Depth::None)
    );
}

/// The bar in the tree (rule 10): the held message's node with its
/// `SearchBox` open, the controls as its children, the size beside it.
#[test]
fn the_bar_tree_snapshot() {
    let rt = runtime();
    let _guard = rt.enter();
    let app = held_replace(120, 40);
    let Some(view) = app.state.window_view() else {
        panic!("no window tree");
    };
    assert!(
        view.tree().problems().is_empty(),
        "{:?}",
        view.tree().problems()
    );
    let text = crate::tree::snapshot(view.tree());
    // The whole lens: the bar is read in its place under the message.
    let lens: String = text
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("Lens"))
        .take_while(|l| !l.trim_start().starts_with("Navigation"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(lens.contains("SearchBox"), "{text}");
    insta::assert_snapshot!("find__nodes__held-replace", lens);
}

/// Vim mode is the role's (rule 12): the held message and Ritual's template
/// have it from the same switch as Recast's request, and a change made with
/// it reaches the host.
#[test]
fn vim_mode_is_the_same_in_all_three_hosts() {
    use crate::editor::vim;
    let rt = runtime();
    let _guard = rt.enter();
    for (view, state) in [
        ("recast", "request"),
        ("held", "kinds"),
        ("ritual", "positions"),
    ] {
        vim::seed(false);
        let mut app = app(view, state);
        for _ in 0..12 {
            if app.chain().first() == Some(&Context::Editor) {
                break;
            }
            app.keys("tab").settle();
        }
        app.keys("f7").settle();
        assert_eq!(
            app.chain()[..2],
            [Context::EditorVim, Context::Editor],
            "{view}: {}",
            app.screen()
        );
        assert!(app.screen().contains("VIM · NORMAL"), "{}", app.screen());
        app.keys("g g shift+o")
            .type_text("ZZVIM a b")
            .keys("esc")
            .settle();
        assert!(app.screen().contains("ZZVIM a b"), "{}", app.screen());
        app.keys("b d w").settle();
        assert!(app.screen().contains("ZZVIM b"), "{}", app.screen());
        app.keys("2 u").settle();
        assert!(!app.screen().contains("ZZVIM"), "{}", app.screen());
        // The chords of the host stay out.
        app.keys("ctrl+space ctrl+d alt+k").settle();
        assert!(!forwards(&app) && !app.actions().contains(&Action::Drop));
        assert!(!app.actions().contains(&Action::CastRequest));
        app.keys("f7").settle();
        assert_eq!(app.chain().first(), Some(&Context::Editor), "{view}");
    }
    vim::seed(false);
}
