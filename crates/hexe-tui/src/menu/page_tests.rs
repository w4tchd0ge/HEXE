//! QA-MENU-1: the page of a list longer than the screen. The pointer never
//! moves it, so a click runs the row that was pressed; a key or a wheel
//! notch moves it only when the highlight leaves it, and only as far as the
//! new row needs. QA-MENU-3: no other row runs by a double click or by input
//! that comes while the button is down.
//!
//! Through the real input path (press, frame, release) at 80×24, where a
//! list shows 21 rows; in a submenu as in the root list.

use super::*;
use crate::app::Overlay;
use crate::testkit::App;
use crate::tools::AppRequest;

/// Rows a list shows at 80×24.
const PAGE: usize = 21;

/// What row `row` runs: it carries its own number, and outside insertion
/// mode it does nothing.
fn action(row: usize) -> Action {
    Action::InsertionScan { check: row }
}

fn item(row: usize) -> Item {
    Item::new(action(row)).label(format!("Row {row:02}"))
}

fn header(row: usize) -> Entry {
    Entry::Header(format!("Group {row:02}"))
}

/// A header and 30 rows (a plugin's action menu, a point's checks).
fn plain() -> Vec<Entry> {
    std::iter::once(header(0))
        .chain((1..=30).map(|row| item(row).into()))
        .collect()
}

/// 40 rows with headers, separators and disabled rows among them.
fn mixed() -> Vec<Entry> {
    (0..40)
        .map(|row| match row {
            0 | 12 | 25 => header(row),
            7 | 30 => Entry::Separator,
            8 | 19 | 26 => item(row).enabled_if(false, NO_SELECTION).into(),
            _ => item(row).into(),
        })
        .collect()
}

/// An app with `entries` open and the first row lit: the root list
/// (`level` 0), or a submenu of it (1).
fn open(level: usize, entries: Vec<Entry>) -> App {
    let root = match level {
        0 => entries,
        _ => vec![Submenu::new("Many", entries).into(), item(99).into()],
    };
    let mut menu = Menu::new(root);
    menu.select_first();
    let mut app = App::sized(80, 24);
    app.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(menu))));
    app.state.dirty = true;
    app.settle();
    if level > 0 {
        app.keys("right");
    }
    app
}

fn menu(app: &mut App) -> &mut Menu {
    match &mut app.state.overlay {
        Some(Overlay::Menu(m)) => m,
        _ => panic!("no menu is open"),
    }
}

/// The lit row of the list of `level`.
fn lit(app: &mut App, level: usize) -> usize {
    menu(app).levels()[level].selected.expect("a lit row")
}

/// The page of the list of `level` as the frame shows it: its first row and
/// how many rows it has.
fn page(app: &App, level: usize) -> (usize, usize) {
    let regions = app.hits().regions();
    let backdrop = regions
        .iter()
        .rposition(|(_, t)| *t == HitTarget::Backdrop)
        .expect("a menu's backdrop");
    let own = &regions[backdrop..];
    let (frame, _) = own
        .iter()
        .filter(|(_, t)| *t == HitTarget::Overlay)
        .nth(level)
        .expect("the list's frame");
    // Headers and separators are no hit targets: count back from a row.
    let (y, row) = own
        .iter()
        .find_map(|(r, t)| match t {
            HitTarget::MenuRow { level: l, row } if *l == level => Some((r.y, *row)),
            _ => None,
        })
        .expect("a row of the list");
    (
        row - usize::from(y - frame.y - 1),
        usize::from(frame.height - 2),
    )
}

/// A cell of row `row` of the list of `level`.
fn cell(app: &App, level: usize, row: usize) -> (u16, u16) {
    let want = HitTarget::MenuRow { level, row };
    let hit = app.hits().regions().iter().rev().find(|(_, t)| *t == want);
    match hit {
        Some((r, _)) => (r.x + 2, r.y),
        None => panic!("row {row} is not drawn\n{}", app.screen()),
    }
}

/// The defect: with the list scrolled by a key or the wheel, a hover or a
/// press moved the page, and the release ran the row that had come under
/// the pointer.
#[test]
fn a_click_runs_the_row_that_was_pressed() {
    for level in [0, 1] {
        for way in [
            "at once",
            "after a hover",
            "after the wheel",
            "after arrow keys",
        ] {
            for nth in [0, PAGE / 2, PAGE - 1] {
                let mut app = open(level, plain());
                app.keys("end");
                match way {
                    "after the wheel" => {
                        let (x, y) = cell(&app, level, 30);
                        app.wheel(x, y, -25).wheel(x, y, 22);
                    }
                    "after arrow keys" => {
                        app.keys("up up up");
                    }
                    _ => {}
                }
                let shown = page(&app, level);
                assert!(shown.0 > 0, "{way}: the list is scrolled");
                let row = shown.0 + nth;
                let (x, y) = cell(&app, level, row);
                if way == "after a hover" {
                    app.hover(x, y);
                }
                app.press(x, y);
                assert_eq!(
                    page(&app, level),
                    shown,
                    "level {level}, {way}: the press on row {row} moved the page"
                );
                app.release(x, y);
                assert_eq!(
                    app.state.menu_runs.last(),
                    Some(&action(row)),
                    "level {level}, {way}: the click on row {row}"
                );
            }
        }
    }
}

/// On every page, whichever key led to it, a hover on any of its rows
/// leaves it as it is.
#[test]
fn a_hover_never_moves_the_page() {
    let entries = mixed();
    for level in [0, 1] {
        let mut app = open(level, entries.clone());
        for (edge, key) in [("home", "down"), ("end", "up")] {
            app.keys(edge);
            let mut pages = 1;
            loop {
                let shown = page(&app, level);
                let mut rows: Vec<usize> = (shown.0..shown.0 + shown.1)
                    .filter(|r| matches!(entries[*r], Entry::Item(_)))
                    .collect();
                if key == "up" {
                    rows.reverse();
                }
                for row in rows {
                    let (x, y) = cell(&app, level, row);
                    app.hover(x, y);
                    assert_eq!(
                        page(&app, level),
                        shown,
                        "level {level}, {key}: the hover on row {row} moved the page"
                    );
                }
                // The highlight is on the page's edge now: the key leaves
                // it, or wraps to the other end of the list.
                app.keys(key);
                let next = page(&app, level).0;
                let onward = match key {
                    "down" => next > shown.0,
                    _ => next < shown.0,
                };
                if !onward {
                    break;
                }
                pages += 1;
            }
            assert!(pages > 10, "level {level}, {key}: {pages} pages");
        }
    }
}

/// An arrow key that leaves the page moves it so that the new row is its
/// last (down) or its first (up), and up also shows the header, separator
/// or disabled rows right above that row, which no key can reach. Any other
/// arrow key leaves the page alone.
#[test]
fn an_arrow_key_moves_the_page_only_when_the_highlight_leaves_it() {
    for level in [0, 1] {
        for entries in [plain(), mixed()] {
            let last = entries.len() - 1;
            let mut app = open(level, entries.clone());
            while lit(&mut app, level) != last {
                let top = page(&app, level).0;
                app.keys("down");
                let row = lit(&mut app, level);
                assert_eq!(
                    page(&app, level).0,
                    top.max((row + 1).saturating_sub(PAGE)),
                    "level {level}: down to row {row}"
                );
            }
            while lit(&mut app, level) != 1 {
                let top = page(&app, level).0;
                app.keys("up");
                let row = lit(&mut app, level);
                let head = (0..row)
                    .rev()
                    .take_while(|r| !entries[*r].selectable())
                    .last()
                    .unwrap_or(row);
                assert_eq!(
                    page(&app, level).0,
                    top.min(head),
                    "level {level}: up to row {row}"
                );
            }
            // The first enabled row is not the first row: its header came
            // back with it.
            assert!(app.screen().contains("Group 00"), "{}", app.screen());
            app.keys("end down");
            assert_eq!(lit(&mut app, level), 1, "round the end");
            assert!(app.screen().contains("Group 00"), "{}", app.screen());
        }
    }
}

/// A cue pages the list; the key after it goes on from that page, and
/// `Home` goes to the very first row.
#[test]
fn a_key_after_a_cue_goes_on_from_its_page() {
    let mut app = open(0, plain());
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::Button(a) if matches!(**a, Action::MenuPage { .. })));
    app.click(x, y);
    assert_eq!(page(&app, 0), (10, PAGE));
    assert_eq!(lit(&mut app, 0), 30);
    app.keys("up");
    assert_eq!(page(&app, 0), (10, PAGE));
    app.keys("home");
    assert_eq!(page(&app, 0), (0, PAGE));
}

/// Rows that change under the open menu ([`Menu::refresh`]) leave the page
/// where it is; when the lit row is gone the list starts over at its top.
#[test]
fn a_refresh_keeps_the_page() {
    let mut app = open(0, plain());
    app.keys("end up up up");
    for (gone, top) in [(15, 10), (27, 0)] {
        assert_eq!(page(&app, 0), (10, PAGE), "before row {gone} is off");
        let mut rows = plain();
        rows[gone] = item(gone).enabled_if(false, NO_SELECTION).into();
        assert!(menu(&mut app).refresh(Menu::new(rows)));
        app.state.dirty = true;
        app.settle();
        assert_eq!(page(&app, 0), (top, PAGE), "row {gone} is off");
    }
    assert_eq!(lit(&mut app, 0), 1);
}

/// A row the app lights ([`Menu::select_action`]) moves the page only when
/// it is not on it.
#[test]
fn a_row_the_app_lights_moves_the_page_only_from_off_it() {
    let mut app = open(0, plain());
    app.keys("end");
    for (row, top) in [(12, 10), (5, 0)] {
        assert!(menu(&mut app).select_action(&action(row)));
        app.state.dirty = true;
        app.settle();
        assert_eq!((lit(&mut app, 0), page(&app, 0).0), (row, top));
    }
}

/// QA-MENU-3: a key, a wheel notch or a resize between press and release can
/// put another row on the cell. The release ran that one, a check or a Cast
/// nobody chose; now it runs nothing, and the next click works.
#[test]
fn a_release_after_a_key_the_wheel_or_a_resize_runs_nothing() {
    for level in [0, 1] {
        for between in ["a notch", "down", "end", "a resize"] {
            let mut app = open(level, plain());
            // The first notch or key on the page's last row moves the page.
            app.keys("home up home");
            let last = page(&app, level).0 + PAGE - 1;
            let (x, y) = cell(&app, level, last);
            app.press(x, y);
            match between {
                "a notch" => {
                    app.wheel(x, y, 1);
                }
                "a resize" => {
                    app.resize(80, 20);
                }
                key => {
                    app.keys(key);
                }
            }
            app.release(x, y);
            let ran = &app.state.menu_runs;
            assert!(ran.is_empty(), "level {level}, {between}: {ran:?}");
            let row = page(&app, level).0 + 3;
            let (x, y) = cell(&app, level, row);
            app.click(x, y);
            assert_eq!(app.state.menu_runs, [action(row)], "{between}");
        }
    }
}

/// QA-MENU-3: a list too wide for either side of its parent opens over the
/// row that was clicked. The second half of a double click runs none of its
/// rows; a click after a pause does.
#[test]
fn a_double_click_runs_no_row_of_the_list_it_opened() {
    let wide = |label: &str| format!("{label} {}", "x".repeat(50));
    let long: Vec<Entry> = (0..30)
        .map(|row| item(row).label(wide(&format!("Row {row:02}"))).into())
        .collect();
    let many = Submenu::new(wide("Many"), long);
    let mut app = open(0, vec![item(99).label(wide("One")).into(), many.into()]);
    // The list leaves the parent's first cells free: a click further right.
    let (x, y) = cell(&app, 0, 1);
    let x = x + 30;
    app.dbl(x, y);
    assert_eq!(menu(&mut app).levels().len(), 2, "{}", app.screen());
    let under = app.hits().hit(x, y).cloned();
    let Some(HitTarget::MenuRow { level: 1, row }) = under else {
        let screen = app.screen();
        panic!("the list is not over the click: {under:?}\n{screen}");
    };
    assert!(app.state.menu_runs.is_empty(), "{:?}", app.state.menu_runs);
    app.click(x, y);
    assert_eq!(app.state.menu_runs, [action(row)]);
}

/// QA-MENU-3: the lit row is on the screen whatever moved the page, so
/// `Enter` runs what the user sees: a terminal that gets smaller after a cue
/// paged the list, and a submenu opened by its letter from another page.
#[test]
fn the_lit_row_is_always_in_view() {
    let cue = |app: &App| {
        app.find(|t| matches!(t, HitTarget::Button(a) if matches!(**a, Action::MenuPage { .. })))
    };
    let mut app = open(0, plain());
    let (x, y) = cue(&app);
    app.click(x, y);
    assert_eq!(lit(&mut app, 0), 30);
    app.resize(80, 20);
    cell(&app, 0, 30);
    app.keys("enter");
    assert_eq!(app.state.menu_runs, [action(30)]);

    let mut entries = plain();
    entries.push(Submenu::new("Zoo", plain()).into());
    let mut app = open(0, entries);
    // To the end and back to the top by the cues, then by the letter.
    for _ in 0..2 {
        let (x, y) = cue(&app);
        app.click(x, y);
    }
    assert_eq!(page(&app, 0).0, 0);
    app.keys("z");
    assert_eq!(menu(&mut app).levels().len(), 2);
    app.keys("left");
    assert_eq!(lit(&mut app, 0), 31);
    cell(&app, 0, 31);
}
