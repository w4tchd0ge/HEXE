//! Vim mode through the whole app, in Recast's request (`docs/ux/
//! editor-vim.md`): the switch from both modes, who owns a key, `Esc`, the
//! find bar, undo, the node and the status row.

use super::*;
use crate::editor::vim::{self, VimSub};
use crate::keymap::Context;
use crate::testkit::App;
use crate::tree::TreeBuilder;

/// Vim mode off when a test starts and when it ends.
struct Off;

impl Off {
    fn new() -> Self {
        vim::seed(false);
        Self
    }
}

impl Drop for Off {
    fn drop(&mut self) {
        vim::seed(false);
    }
}

fn app(w: u16, h: u16) -> App {
    let mut r = Recast::default();
    send_to(&mut r, "/shop?id=1", 80);
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
    crate::shell::goto_tests::recast(app)
}

fn request(app: &App) -> &Editor {
    let r = recast(app);
    let id = r.set.active().unwrap().id();
    &r.tabs[&id].request
}

fn text(app: &App) -> String {
    String::from_utf8_lossy(request(app).message().as_bytes()).into_owned()
}

fn sub(app: &App) -> Option<VimSub> {
    request(app).vim_sub()
}

#[test]
fn the_switch_works_from_both_modes_and_every_sub_mode() {
    let _off = Off::new();
    let mut app = app(120, 40);
    assert_eq!(app.chain().first(), Some(&Context::Editor));
    for typed in ["", "i", "v", "2 d"] {
        app.keys("f7");
        assert!(vim::on(), "{typed}");
        assert_eq!(
            app.chain()[..3],
            [Context::EditorVim, Context::Editor, Context::Recast]
        );
        app.keys(typed);
        app.keys("f7");
        assert!(!vim::on(), "{typed}");
        assert_eq!(app.chain().first(), Some(&Context::Editor));
    }
}

/// HEXE's chords are HEXE's in HEXE mode and vim's in vim mode; what was
/// typed and undone in one is there in the other.
#[test]
fn the_active_mode_owns_the_keys() {
    let _off = Off::new();
    let mut app = app(120, 40);
    let first = text(&app);
    app.keys("f7");
    let tabs = recast(&app).set.tabs().len();
    app.keys("d d u ctrl+r");
    assert_ne!(text(&app), first, "Ctrl+R is redo");
    app.keys("u");
    assert_eq!(text(&app), first);
    for k in [
        "ctrl+space",
        "ctrl+f",
        "ctrl+i",
        "ctrl+n",
        "ctrl+w",
        "ctrl+k",
        "ctrl+z",
        "f5",
    ] {
        app.keys(k);
    }
    assert_eq!(recast(&app).set.tabs().len(), tabs);
    assert_eq!(text(&app), first);
    assert!(!recast(&app).find[REQUEST].open());
    assert_eq!(app.active(), ToolId::Recast);
    app.keys("f7 ctrl+f");
    assert!(recast(&app).find[REQUEST].open(), "HEXE mode: find");
    app.keys("esc ctrl+home ctrl+k");
    assert_ne!(text(&app), first, "HEXE mode: Delete line");
}

#[test]
fn esc_goes_to_normal_and_then_is_cancel() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("f7 i");
    assert_eq!(sub(&app), Some(VimSub::Insert));
    app.keys("esc");
    assert_eq!(sub(&app), Some(VimSub::Normal));
    app.keys("3 d esc");
    assert_eq!(request(&app).mode_chip().unwrap().text, "VIM · NORMAL");
    assert_eq!(app.state.vim_escape(Action::VimNormal), Action::Cancel);
    app.keys("i");
    assert_eq!(app.state.vim_escape(Action::VimNormal), Action::VimNormal);
}

/// The doors: palette, the context menu, help, and Tab between the panes.
#[test]
fn the_doors_open_in_vim_mode() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("f7");
    for (k, want) in [
        ("ctrl+shift+p", Action::CommandPalette),
        ("alt+m", Action::ContextMenu),
        ("f1", Action::Help),
    ] {
        app.keys(k);
        assert!(app.state.overlay.is_some(), "{want:?}: {}", app.screen());
        app.keys("esc");
        assert!(app.state.overlay.is_none(), "{want:?}");
        assert_eq!(sub(&app), Some(VimSub::Normal));
    }
    app.keys("tab");
    assert!(!app.chain().contains(&Context::EditorVim), "the response");
}

#[test]
fn slash_opens_the_find_bar_and_n_walks_it() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("f7 /");
    let bar = |app: &App| {
        let f = &recast(app).find[REQUEST];
        (f.open(), f.typing())
    };
    assert_eq!(bar(&app), (true, true));
    // The field is a text field: its keys are not vim's.
    assert!(!app.chain().contains(&Context::EditorVim));
    app.type_text("os");
    app.keys("enter");
    // On the match and back in Normal, the bar still there.
    assert_eq!(bar(&app), (true, false));
    assert_eq!(sub(&app), Some(VimSub::Normal));
    let all = text(&app);
    let first = all.find("os").unwrap();
    assert_eq!(request(&app).cursor(), first);
    // `n` and `N` count from the caret, and wrap.
    app.keys("/").type_text("t").keys("enter");
    let ts: Vec<usize> = all.match_indices(['t', 'T']).map(|(i, _)| i).collect();
    assert!(ts.len() > 2, "{ts:?}");
    app.keys("g g n");
    assert_eq!(request(&app).cursor(), ts[0]);
    app.keys("n n shift+n");
    assert_eq!(request(&app).cursor(), ts[1]);
    app.keys("g g shift+n");
    assert_eq!(Some(&request(&app).cursor()), ts.last());
    // Closed, `n` looks for the same again and takes no key away.
    app.keys("/ esc");
    assert_eq!(bar(&app), (false, false));
    app.keys("g g n n");
    assert_eq!(bar(&app), (true, false));
    assert_eq!(request(&app).cursor(), ts[1]);
    assert_eq!(text(&app), all);
}

/// Undo runs through Recast, which knows the tab was edited.
#[test]
fn a_change_reaches_the_tab() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("f7 w l c w");
    app.type_text("cart");
    app.keys("esc");
    let r = recast(&app);
    let sent = r.set.active().unwrap().request().as_bytes().to_vec();
    assert_eq!(sent, request(&app).message().as_bytes());
    assert!(text(&app).starts_with("GET /cart?id=1"), "{}", text(&app));
    app.keys("u");
    assert!(text(&app).starts_with("GET /shop?id=1"), "{}", text(&app));
}

/// Selecting with the mouse is Visual, whatever made the selection.
#[test]
fn a_mouse_selection_is_visual() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("f7");
    let (x, y) = app.find_text_in("shop", REQUEST);
    app.dbl(x, y);
    assert_eq!(sub(&app), Some(VimSub::Visual { line: false }));
    app.keys("d");
    assert!(text(&app).starts_with("GET /?id=1"), "{}", text(&app));
    assert_eq!(sub(&app), Some(VimSub::Normal));
}

/// The node says the mode, in every one of them.
#[test]
fn the_node_carries_the_mode() {
    let _off = Off::new();
    let mut app = app(120, 40);
    let mut out = String::new();
    app.keys("f7 f7");
    for (name, typed) in [
        ("HEXE", ""),
        ("NORMAL", "f7"),
        ("INSERT", "i"),
        ("VISUAL", "esc v"),
    ] {
        app.keys(typed);
        let lens = recast(&app).tree();
        let t = TreeBuilder::new().build(lens.spec.clone());
        assert_eq!(t.problems(), []);
        let all = crate::tree::snapshot(&t);
        let at = all
            .lines()
            .position(|l| l.contains("mode: "))
            .unwrap_or_else(|| panic!("{all}"));
        out.push_str(&format!("{name}\n{}\n", all.lines().nth(at).unwrap()));
    }
    insta::assert_snapshot!("tree__recast__vim_modes", out);
}

#[test]
fn the_screen_in_each_mode() {
    let _off = Off::new();
    for (w, h) in [(120, 40), (80, 24)] {
        let mut app = app(w, h);
        let mut out = String::new();
        for typed in ["f7", "2 d", "esc i", "esc v e", "f7"] {
            app.keys(typed);
            let screen = app.screen();
            let line = screen.lines().last().unwrap_or_default();
            // `HEXE` gives way to the hints; vim's mode never does.
            assert_eq!(line.contains("VIM · "), vim::on(), "{typed}:\n{screen}");
            out.push_str(&format!("{typed:>8} {line}\n"));
        }
        insta::assert_snapshot!(format!("recast__vim_mode_{w}x{h}"), out);
    }
}

/// The mode stays on the line when a resting find bar takes room there
/// (seen in the real app at 80 columns).
#[test]
fn the_mode_is_on_the_line_beside_a_hit_count() {
    let _off = Off::new();
    let mut app = app(80, 24);
    app.keys("f7 /").type_text("s").keys("enter n");
    let screen = app.screen();
    let line = screen.lines().last().unwrap_or_default();
    assert!(
        line.contains("hit ") && line.contains("VIM · NORMAL"),
        "{line}"
    );
}

/// The menu offers the line edits and the switch, with its check.
#[test]
fn the_menu_has_the_switch() {
    let _off = Off::new();
    let mut app = app(120, 40);
    app.keys("alt+m");
    let screen = app.screen();
    assert!(screen.contains("Edit line"), "{screen}");
    assert!(screen.contains("Vim mode"), "{screen}");
    let (x, y) = app.find_text("Vim mode");
    app.click(x, y);
    assert!(vim::on());
    assert_eq!(sub(&app), Some(VimSub::Normal));
}

/// `y` and a delete store in turn; `p` puts what was stored last. A delete
/// leaves the clipboard alone, and a copy anywhere in HEXE is newer.
#[test]
fn p_puts_what_was_stored_last() {
    let _off = Off::new();
    let mut app = app(120, 40);
    let first = text(&app);
    let (line, rest) = first.split_once("\r\n").unwrap();
    let (line, rest) = (line.to_owned(), rest.to_owned());
    let (second, tail) = rest.split_once("\r\n").unwrap();
    app.keys("f7 g g y y j d d");
    assert_eq!(
        app.state.clipboard.internal(),
        Some(format!("{line}\r\n").as_str()),
        "the delete is not on the clipboard"
    );
    app.keys("g g p");
    assert_eq!(text(&app), first, "the delete is the newer one");
    app.keys("g g y y p");
    assert_eq!(
        text(&app),
        format!("{line}\r\n{line}\r\n{second}\r\n{tail}")
    );
    app.keys("d d");
    assert_eq!(text(&app), first);
    app.state.copy_text("X-New: 1\r\n".into(), "Copied", "it");
    app.keys("g g p");
    assert_eq!(text(&app), format!("{line}\r\nX-New: 1\r\n{rest}"));
}
