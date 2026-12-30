use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::capture::bench::recast_request;
use crate::testkit::capture::shell::traffic;
use crate::testkit::App;
use crate::theme::Depth;
use crate::tools::ToolId;

fn in_traffic(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    traffic(&mut app);
    app
}

fn start(app: &mut App) -> Vec<Labelled> {
    app.act(Action::Jump(JumpCmd::Start));
    let shown = app.state.jump.as_ref().map(|j| j.shown().to_vec());
    shown.unwrap_or_default()
}

/// The label of the first target `want` picks.
fn label(shown: &[Labelled], want: impl Fn(&Target) -> bool) -> String {
    shown
        .iter()
        .find(|l| want(&l.target))
        .map(|l| l.label.clone())
        .expect("a target like that")
}

fn holds(t: &Target, action: &Action) -> bool {
    matches!(&t.landing, Landing::Hold(a) if **a == *action)
}

fn focus(app: &App) -> usize {
    app.state.active_tool().map_or(99, |t| t.panes().focus())
}

#[test]
fn labels_are_short_prefix_free_and_start_on_the_home_row() {
    assert_eq!(labels(3), ["a", "s", "d"]);
    assert_eq!(labels(26).iter().map(String::len).max(), Some(1));
    assert_eq!(labels(27).iter().filter(|l| l.len() == 1).count(), 25);
    for n in 0..=676 {
        let all = labels(n);
        assert_eq!(all.len(), n);
        let set: std::collections::HashSet<&str> = all.iter().map(String::as_str).collect();
        assert_eq!(set.len(), n, "{n}: twice the same");
        for l in all.iter().filter(|l| l.len() == 2) {
            assert!(!set.contains(&l[..1]), "{n}: {l} is hidden by {}", &l[..1]);
        }
    }
    // More places than labels: the rest go without.
    assert_eq!(labels(5000).len(), 676);
}

#[test]
fn a_label_focuses_its_pane_and_the_same_screen_has_the_same_labels() {
    let mut app = in_traffic(160, 45);
    let first = start(&mut app);
    app.keys("esc");
    let again = start(&mut app);
    assert_eq!(first, again);
    let was = focus(&app);
    let other = label(
        &again,
        |t| matches!(t.landing, Landing::Pane(_, p) if p != was),
    );
    app.type_text(&other);
    assert!(app.state.jump.is_none());
    assert_ne!(focus(&app), was);
}

#[test]
fn a_two_letter_label_selects_its_row() {
    let mut app = in_traffic(120, 40);
    let shown = start(&mut app);
    let two = shown
        .iter()
        .find(|l| l.label.len() == 2 && l.target.landing == Landing::Click)
        .expect("a row with two letters");
    let y = two.target.at.y;
    let (a, b) = two.label.split_at(1);
    app.type_text(a);
    assert!(app.state.jump.is_some(), "one letter is not enough");
    app.type_text(b);
    assert!(app.state.jump.is_none());
    // The selected row is the one the label stood on.
    let row: String = (0..app.size().0)
        .filter_map(|x| app.buffer().cell((x, y)).map(|c| c.symbol().to_owned()))
        .collect();
    assert!(row.contains('▸'), "{row}");
}

#[test]
fn esc_a_wrong_letter_a_click_elsewhere_and_a_right_click_change_nothing() {
    let mut app = in_traffic(120, 40);
    let before = app.buffer().clone();
    let ends: [fn(&mut App); 6] = [
        |app| {
            app.keys("esc");
        },
        |app| {
            app.type_text("7");
        },
        // The first letter of a pair, then one no label has.
        |app| {
            app.type_text("z7");
        },
        |app| {
            app.keys("ctrl+q");
        },
        |app| {
            app.click(119, 39);
        },
        |app| {
            app.right_click(60, 20);
        },
    ];
    for (i, end) in ends.iter().enumerate() {
        assert!(!start(&mut app).is_empty(), "{i}");
        let from = app.state.applied.len();
        end(&mut app);
        assert!(app.state.jump.is_none(), "{i}");
        assert!(app.state.overlay.is_none(), "{i}");
        let ran = &app.state.applied[from..];
        assert!(
            ran.iter()
                .all(|a| matches!(a, Action::Jump(_) | Action::PointerMoved(_))),
            "{i}: {ran:?}"
        );
        app.state.pointer = None;
        app.state.dirty = true;
        app.settle();
        assert_eq!(app.buffer(), &before, "{i}");
    }
}

#[test]
fn a_click_on_a_label_goes_there() {
    let mut app = in_traffic(160, 45);
    let was = focus(&app);
    let shown = start(&mut app);
    let t = shown
        .iter()
        .find(|l| matches!(l.target.landing, Landing::Pane(_, p) if p != was))
        .expect("another pane");
    app.click(t.target.at.x, t.target.at.y);
    assert_ne!(focus(&app), was);
    // On a button's label too: letting the mouse button go, and moving on,
    // keep it held.
    let shown = start(&mut app);
    let b = shown
        .iter()
        .find(|l| holds(&l.target, &Action::ToggleIntercept))
        .expect("the switch");
    app.click(b.target.at.x, b.target.at.y).hover(80, 30);
    assert!(matches!(app.state.jump, Some(Jump::Held(_))));
    assert!(!app.state.applied.contains(&Action::ToggleIntercept));
}

#[test]
fn a_button_waits_for_enter() {
    let mut app = in_traffic(120, 40);
    let on = app.state.proxy.intercept;
    let shown = start(&mut app);
    let it = label(&shown, |t| holds(t, &Action::ToggleIntercept));
    app.type_text(&it);
    assert!(matches!(app.state.jump, Some(Jump::Held(_))));
    assert_eq!(app.state.proxy.intercept, on);
    assert!(app.screen().contains("press"), "{}", app.screen());
    // Esc lets go, and Enter then is Enter again.
    app.keys("esc");
    assert!(app.state.jump.is_none());
    assert!(!app.state.applied.contains(&Action::ToggleIntercept));
    // Any other key lets go and does what it does.
    start(&mut app);
    app.type_text(&it).keys("?");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    app.keys("esc");
    start(&mut app);
    app.type_text(&it).keys("enter");
    assert!(app.state.applied.contains(&Action::ToggleIntercept));
    assert!(app.state.jump.is_none());
}

#[test]
fn casting_takes_enter_after_the_label() {
    let mut app = App::sized(120, 40);
    app.lens();
    recast_request(&mut app);
    let shown = start(&mut app);
    let cast = label(&shown, |t| holds(t, &Action::CastRequest));
    app.type_text(&cast);
    assert!(!app.state.applied.contains(&Action::CastRequest));
    assert!(matches!(app.state.jump, Some(Jump::Held(_))));
}

#[test]
fn a_resize_takes_the_labels_away_and_swallows_the_keys_on_their_way() {
    let mut app = in_traffic(120, 40);
    start(&mut app);
    app.resize(100, 30);
    assert!(matches!(app.state.jump, Some(Jump::Lost(_))));
    let from = app.state.applied.len();
    app.type_text("s").keys("enter");
    assert_eq!(app.state.applied.len(), from, "swallowed");
    app.tick(700).keys("?");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
}

/// A question that comes up by itself under the labels is not answered by
/// the letter meant for one of them.
#[test]
fn a_dialog_that_opens_meanwhile_gets_no_letter() {
    let mut app = in_traffic(120, 40);
    start(&mut app);
    app.state.overlay = Some(Overlay::Dialog(crate::dialog::Dialog::quit(
        &[],
        "",
        String::new(),
    )));
    app.state.dirty = true;
    // Not drawn yet: the key is judged against a fresh frame.
    app.type_text("y").keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    assert!(!app.state.should_quit);
}

#[test]
fn over_a_dialog_only_its_own_buttons_have_labels() {
    let mut app = in_traffic(120, 40);
    app.keys("ctrl+q");
    let shown = start(&mut app);
    assert_eq!(shown.len(), 2, "{shown:#?}");
    let quit = label(&shown, |t| holds(t, &Action::Confirm));
    app.type_text(&quit);
    assert!(!app.state.should_quit);
    // The status line calls the button what it says.
    let last = app.screen().lines().last().map(str::to_owned);
    assert!(
        last.is_some_and(|l| l.starts_with(" Quit ")),
        "{}",
        app.screen()
    );
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    app.keys("enter");
    assert!(app.state.should_quit);
}

#[test]
fn the_palette_and_the_space_menu_start_it() {
    let mut app = in_traffic(120, 40);
    app.keys("ctrl+p")
        .type_text("jump to a label")
        .keys("enter");
    assert!(app.state.jump.as_ref().is_some_and(Jump::picking));
    assert!(app.state.overlay.is_none());
    app.keys("esc").keys("space");
    let (x, y) = app.find_text("jump to…");
    app.click(x, y);
    assert!(app.state.jump.as_ref().is_some_and(Jump::picking));
    assert!(app.state.overlay.is_none(), "the menu is gone");
}

/// The default key (user decision 2026-12-30) and its neighbour.
#[test]
fn alt_j_starts_it_from_a_list_and_an_editor_and_alt_shift_j_is_jobs() {
    let picking = |app: &App| app.state.jump.as_ref().is_some_and(Jump::picking);
    let mut list = in_traffic(120, 40);
    list.keys("alt+j");
    assert!(picking(&list));
    let mut editor = App::sized(120, 40);
    editor.lens();
    recast_request(&mut editor);
    assert!(editor
        .state
        .active_tool()
        .is_some_and(|t| t.focused_editor().is_some()));
    editor.keys("alt+j");
    assert!(picking(&editor));
    for mut app in [list, editor] {
        app.keys("esc").keys("alt+shift+j");
        assert!(app.state.jump.is_none());
        assert_eq!(app.active(), ToolId::Tools);
    }
    // Vim mode keeps its keys.
    let mut vim = App::sized(120, 40);
    vim.lens();
    recast_request(&mut vim);
    vim.act(Action::EditorModeToggle);
    vim.keys("esc").keys("alt+j");
    assert!(vim.state.jump.is_none());
}

/// Over the Space menu the key labels the menu's rows.
#[test]
fn over_the_space_menu_the_key_labels_its_rows() {
    let mut app = in_traffic(120, 40);
    app.keys("space").keys("alt+j");
    assert!(matches!(app.state.overlay, Some(Overlay::Quick(_))));
    assert!(app
        .state
        .jump
        .as_ref()
        .is_some_and(|j| j.shown().len() > 20));
}

/// The labels take every letter, in an editor and in its vim mode too.
#[test]
fn letters_are_labels_in_an_editor_and_in_vim_mode() {
    for vim in [false, true] {
        let mut app = App::sized(120, 40);
        app.lens();
        recast_request(&mut app);
        if vim {
            app.act(Action::EditorModeToggle);
            app.keys("esc");
        }
        let text = |app: &App| {
            app.state
                .active_tool()
                .and_then(|t| t.focused_editor())
                .map(|f| f.editor.message().raw().to_vec())
        };
        let before = text(&app);
        assert!(before.is_some());
        app.keys("ctrl+p")
            .type_text("jump to a label")
            .keys("enter");
        let shown = app.state.jump.as_ref().map(|j| j.shown().to_vec());
        let to = label(&shown.unwrap_or_default(), |t| {
            matches!(t.landing, Landing::Pane(..))
        });
        app.type_text(&to);
        assert_eq!(text(&app), before, "vim {vim}: nothing was typed");
    }
}

/// A held key repeats: the chord that put the labels up does not take
/// them away again.
#[test]
fn a_repeat_and_a_release_are_no_letters() {
    let mut app = in_traffic(120, 40);
    start(&mut app);
    for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
        let k = KeyEvent::new_with_kind(KeyCode::Char('a'), KeyModifiers::NONE, kind);
        app.raw_event(Event::Key(k));
        assert!(app.state.jump.as_ref().is_some_and(Jump::picking));
    }
}

#[test]
fn a_key_of_the_users_own_starts_it_everywhere() {
    let mut app = in_traffic(120, 40);
    let user = crate::keymap::KeymapFile::parse("[global]\n\"nav.jump\" = \"f12\"\n").unwrap();
    let layered = crate::config::keymap::layer(&app.state.keymap, &user).unwrap();
    app.state.keymap = layered.keymap;
    app.keys("f12");
    assert!(app.state.jump.as_ref().is_some_and(Jump::picking));
    app.keys("esc").keys("ctrl+p").keys("f12");
    assert!(app.state.jump.as_ref().is_some_and(Jump::picking));
    assert!(matches!(app.state.overlay, Some(Overlay::Palette(_))));
}

fn thing(n: usize, row: bool) -> Target {
    let hit = HitTarget::Row {
        tool: ToolId::Proxy.tab(),
        pane: 0,
        row: n as u64,
    };
    Target {
        key: Key::Row(hit.clone(), format!("item {n}")),
        rect: Rect::new(0, n as u16, 9, 1),
        at: Position::new(0, n as u16),
        click: Position::new(4, n as u16),
        hit,
        landing: Landing::Click,
        name: TreeText::hexe("Row"),
        node: None,
        row,
    }
}

/// A row that moved takes its label along, a new one has none, and a gone
/// one takes its label with it; when most fixed places go, all do.
#[test]
fn labels_follow_what_they_were_given_to() {
    let first = follow(&Jump::Asked, (0..4).map(|n| thing(n, true)).collect(), 0);
    let first = first.expect("labels");
    let given: Vec<String> = first.shown().iter().map(|l| l.label.clone()).collect();
    let mut moved: Vec<Target> = [9, 0, 1, 3].map(|n| thing(n, true)).into();
    for (y, t) in moved.iter_mut().enumerate() {
        t.at.y = y as u16;
    }
    let next = follow(&first, moved, 0).expect("still up");
    let now: Vec<(&str, u16)> = next
        .shown()
        .iter()
        .map(|l| (l.label.as_str(), l.target.at.y))
        .collect();
    assert_eq!(now, [(&*given[0], 1), (&*given[1], 2), (&*given[3], 3)]);

    let fixed = follow(&Jump::Asked, (0..4).map(|n| thing(n, false)).collect(), 0);
    let fixed = fixed.expect("labels");
    assert!(follow(&fixed, vec![thing(0, false), thing(1, false)], 0).is_some());
    assert!(follow(&fixed, vec![thing(0, false)], 0).is_none());
    // A window over the screen is another screen, whatever it left visible.
    assert!(follow(&fixed, (0..4).map(|n| thing(n, false)).collect(), 1).is_none());
}

/// Without colour and in 16 colours the labels are the only reversed cells.
#[test]
fn labels_read_without_colour() {
    for depth in [Depth::None, Depth::C16] {
        let mut app = in_traffic(80, 24);
        app.state.theme = Theme::builtin(crate::theme::Variant::Dark, depth);
        let shown = start(&mut app);
        let buf = app.buffer();
        for y in 0..23 {
            for x in 0..80 {
                let reversed = buf
                    .cell((x, y))
                    .is_some_and(|c| c.modifier.contains(ratatui::style::Modifier::REVERSED));
                let on = shown.iter().any(|l| {
                    l.target.at.y == y
                        && (l.target.at.x..l.target.at.x + l.label.len() as u16).contains(&x)
                });
                assert_eq!(reversed, on, "{depth:?} ({x},{y})");
            }
        }
    }
}

#[test]
fn the_tree_says_what_is_up() {
    let mut app = in_traffic(120, 40);
    let node = |app: &App| {
        let view = app.state.window_view()?;
        let n = view
            .tree()
            .preorder()
            .find(|n| n.key == NodeKey::slot("jump"))?;
        let value = n.value.as_ref().map(|v| v.text.clone())?;
        Some((value, view.tree().children(n).len()))
    };
    assert_eq!(node(&app), None);
    let shown = start(&mut app);
    assert_eq!(node(&app), Some(("Type a label".into(), shown.len())));
    let it = label(&shown, |t| holds(t, &Action::ToggleIntercept));
    app.type_text(&it);
    assert_eq!(node(&app), Some(("Holds a button".into(), 1)));
}

#[test]
fn labels_on_traffic() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut app = in_traffic(w, h);
        start(&mut app);
        insta::assert_snapshot!(format!("traffic_{w}x{h}"), app.screen());
    }
    let mut app = in_traffic(80, 24);
    let shown = start(&mut app);
    let it = label(&shown, |t| holds(t, &Action::ToggleIntercept));
    app.type_text(&it);
    insta::assert_snapshot!("held_80x24", app.styled());
}

/// Started while the panel or a menu is on its way, by its key or by the
/// Space menu's row: that stands still at once, so each label is on its
/// thing. The frame is the one without eye candy.
#[test]
fn labels_stop_what_is_moving() {
    use crate::shell::quick_menu::ShellCmd;
    let pair = || {
        [false, true].map(|on| {
            let mut app = App::sized(150, 42);
            app.state.eyecandy.configure(on, false);
            traffic(&mut app);
            app.tick(2000);
            app
        })
    };
    let same = |apps: &[App; 2], what: &str| {
        let [off, on] = apps;
        assert!(on.state.eyecandy.moving().is_empty(), "{what}");
        assert!(on.state.jump.as_ref().is_some_and(Jump::picking), "{what}");
        assert_eq!(on.screen(), off.screen(), "{what}");
    };
    for cmd in [
        ShellCmd::RailToggle,
        ShellCmd::GoMenu,
        ShellCmd::ModeMenu,
        ShellCmd::SpaceMenu,
    ] {
        let mut apps = pair();
        for app in &mut apps {
            app.act(Action::Shell(cmd));
            app.state.toast = None;
            app.tick(50);
        }
        assert_eq!(apps[1].state.eyecandy.moving().len(), 1, "{cmd:?}");
        for app in &mut apps {
            start(app);
        }
        same(&apps, &format!("{cmd:?}"));
        // The labels gone, it does not start over.
        for app in &mut apps {
            app.keys("esc");
        }
        assert!(apps[1].state.eyecandy.moving().is_empty(), "{cmd:?}");
    }
    let mut apps = pair();
    for app in &mut apps {
        app.act(Action::Shell(ShellCmd::SpaceMenu));
        app.tick(2000);
        let (x, y) = app.find_text("jump to…");
        app.click(x, y);
        app.settle();
    }
    same(&apps, "the row");
}
