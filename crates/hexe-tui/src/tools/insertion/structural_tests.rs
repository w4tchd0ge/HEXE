//! SC4 Structural strip (`docs/ux/insertion-structural.md`): the strip under
//! the request text (classic and lens, 80×24 and wider, 16 colours and
//! `none`), Tab walking into it, `insertion.structural` jumping there and
//! back, a chip's click opening its dropdown, the append points' Ritual
//! rows disabled, and the compact `Structural ▸ N` form.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::structural::{self, Chip, Family};
use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::{assert_screen, App};
use crate::theme::{Depth, Theme};
use crate::tools::AppRequest;

const RAW: &[u8] = b"POST /api/users?q=1 HTTP/1.1\r\nHost: a.test\r\n\
Content-Type: application/json\r\nContent-Length: 27\r\n\r\n{\"name\":\"al\",\"u\":{\"ok\":1}}";

/// A Recast tab holding [`RAW`] with its request pane focused, in
/// insertion mode.
fn revealed(app: &mut App) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)));
    app.tick(10_000);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.tick(10_000);
}

fn view(app: &App) -> &InsertionView {
    app.state.insertion.as_ref().expect("insertion mode on")
}

#[test]
fn the_strip_shows_the_families_in_request_order() {
    // ST0.b: classic-only, delete with the classic shell
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.classic();
        revealed(&mut app);
        let screen = app.screen();
        assert!(screen.contains("method"), "{screen}");
        assert!(screen.contains("+header"), "{screen}");
        if w >= 120 {
            assert!(screen.contains("+member ×2"), "{screen}");
        }
        assert_screen!(app, "insertion_structural_strip_classic");
    }
}

#[test]
fn the_strip_in_the_lens_shell_and_its_compact_form() {
    let mut app = App::sized(160, 45);
    app.lens();
    revealed(&mut app);
    assert!(
        app.screen().contains("method  path  /suffix"),
        "{}",
        app.screen()
    );
    assert_screen!(app, "insertion_structural_strip_lens");
    // One-column lens (< 100): the compact form, its click the menu.
    let mut app = App::sized(80, 24);
    app.lens();
    revealed(&mut app);
    let screen = app.screen();
    assert!(screen.contains("Structural ▸ 8"), "{screen}");
    assert_screen!(app, "insertion_structural_strip_lens");
    let (x, y) = app.find_text("Structural ▸");
    app.click(x + 1, y);
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no families menu: {}", app.screen());
    };
    assert_eq!(m.title.as_deref(), Some("Structural"));
}

#[test]
fn sixteen_colours_and_no_colour_keep_one_cue() {
    // The two-column lens draws the chips (below 100 cells: `Structural ▸ N`).
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    app.act(Action::Insertion(InsertionCmd::Structural));
    let c16 = app.styled_at(Depth::C16);
    insta::assert_snapshot!("insertion_structural_strip_120x40_c16", c16);
    let none = app.styled_at(Depth::None);
    assert!(none.contains("[>method<]"), "{none}");
    assert!(none.contains("[ path ]"), "{none}");
    insta::assert_snapshot!("insertion_structural_strip_120x40_none", none);
}

#[test]
fn tab_walks_into_the_strip_and_the_jump_goes_there_and_back() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    let n = view(&app).points().len();
    for _ in 0..n {
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    assert_eq!(
        view(&app).hot_structural(),
        Some(0),
        "Tab reaches the strip"
    );
    assert!(app.screen().contains("method POST"), "{}", app.screen());
    // Back to the first value point and jump.
    app.act(Action::Insertion(InsertionCmd::Next));
    while view(&app).hot() != 1 {
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    app.act(Action::Insertion(InsertionCmd::Structural));
    assert_eq!(view(&app).hot_structural(), Some(0));
    app.act(Action::Insertion(InsertionCmd::Structural));
    assert_eq!(
        view(&app).hot(),
        1,
        "the jump returns to the last value point"
    );
}

#[test]
fn a_chip_click_opens_its_dropdown_and_append_points_disable_ritual_rows() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    let (x, y) = app.find_text("+header");
    app.click(x, y);
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no dropdown: {}", app.screen());
    };
    assert!(
        m.title
            .as_deref()
            .is_some_and(|t| t.starts_with("header.append")),
        "{:?}",
        m.title
    );
    let screen = app.screen();
    assert!(
        screen.contains("ritual has no append point yet"),
        "{screen}"
    );
    // The method point is not an append point: its rows are live.
    app.act(Action::Cancel);
    let (x, y) = app.find_text("method");
    let (_, strip_y) = app.find_text("+header");
    assert_eq!(y, strip_y, "the method chip is on the strip");
    app.click(x, y);
    assert!(!app.screen().contains("ritual has no append point yet"));
}

#[test]
fn leaving_gives_the_row_back_to_the_editor() {
    // The two-column lens draws the chips (below 100 cells: the compact form).
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    assert!(app.screen().contains("+header"));
    app.act(Action::Insertion(InsertionCmd::Leave));
    assert!(!app.screen().contains("+header"), "{}", app.screen());
}

fn chip(family: Family, count: usize, hot: bool) -> Chip {
    Chip {
        family,
        start: 0,
        count,
        hot,
        marked: false,
    }
}

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn give_way_drops_the_label_then_chips_from_the_right() {
    let theme = Theme::dark();
    let chips = [
        chip(Family::Method, 1, true),
        chip(Family::Path, 1, false),
        chip(Family::Header, 1, false),
        chip(Family::Names, 4, false),
    ];
    let wide = structural::layout(&chips, 200, false, &theme);
    assert_eq!(
        text(&wide.line),
        " Structural  method  path  +header  names ×4"
    );
    // 9c8d6eef (UX should-fix 2): a chip that gives way leaves a muted
    // `▸ N` cue (N = families dropped) that opens the families menu, so
    // the narrow line now ends in `▸ 1` for the dropped `names ×4` chip
    // instead of silently losing it.
    let no_label = structural::layout(&chips, 30, false, &theme);
    assert_eq!(text(&no_label.line), "  method  path  +header  ▸ 1");
    // `label` is now the cue's click region (opens the families menu).
    assert!(no_label.label.is_some());
    let tiny = structural::layout(&chips, 9, false, &theme);
    assert_eq!(text(&tiny.line), "  method");
    let compact = structural::layout(&chips, 200, true, &theme);
    assert_eq!(text(&compact.line), " Structural ▸ 4");
    assert!(compact.compact && compact.chips.is_empty());
    let many = structural::layout(&[chip(Family::Raw, 150, false)], 200, false, &theme);
    assert!(text(&many.line).ends_with("raw ×99+"));
}

#[test]
fn a_marked_chip_says_so_after_its_word() {
    let theme = Theme::builtin(crate::theme::Variant::Dark, Depth::None);
    let mut c = chip(Family::Header, 1, false);
    c.marked = true;
    let l = structural::layout(&[c], 200, false, &theme);
    assert!(
        text(&l.line).contains("[ +header ] [+]"),
        "{}",
        text(&l.line)
    );
}

#[test]
fn the_legend_names_label_subject_and_clause() {
    let msg = HttpMessage::request(RAW.to_vec());
    let mut v = InsertionView::discover(TabId(2), 0, &msg).expect("points");
    let theme = Theme::dark();
    let legend = |v: &InsertionView, w: u16| text(&v.legend_line_fit(&theme, w));
    let n = v.points().len();
    let at = |v: &InsertionView, label: &str| {
        (0..v.structural().len())
            .find(|j| v.structural()[*j].context.taxonomy() == label)
            .map(|j| n + j)
            .expect(label)
    };
    v.set_hot(at(&v, "path.suffix"));
    assert!(legend(&v, 200).starts_with(" path.suffix /api/users · appends after the path"));
    v.set_hot(at(&v, "body.json.append"));
    assert!(legend(&v, 200).starts_with(" body.json.append $ · adds one member"));
    v.set_hot(at(&v, "header.append"));
    assert!(legend(&v, 200).starts_with(" header.append · adds one header line"));
    // Narrow: the clause drops, the label never.
    assert_eq!(legend(&v, 16), " header.append");
}
