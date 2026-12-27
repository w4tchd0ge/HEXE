//! Insertion-reveal mode tests (M6): discovery/overlays/legend, the point
//! hit-region mapping, and the checks∩context dropdown join.

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{Context, HeaderClass};
use hexe_core::scanner::CheckRegistry;

use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use super::*;
use crate::editor::{Editor, EditorOptions, ViewMode};
use crate::hit::{HitMap, HitTarget};
use crate::menu::{Entry, Menu};
use crate::theme::Theme;

/// A request with a query-param value, a custom header and a Host header.
fn request() -> HttpMessage {
    HttpMessage::request(
        b"GET /app/file?name=readme HTTP/1.1\r\n\
          Host: shop.example\r\n\
          X-Forwarded-For: 127.0.0.1\r\n\r\n"
            .to_vec(),
    )
}

#[test]
fn discover_finds_points_and_overlays_mark_the_hot_one() {
    let msg = request();
    let view = InsertionView::discover(TabId(5), 0, &msg).expect("points found");
    assert!(!view.points().is_empty());
    let overlays = view.overlays();
    assert_eq!(overlays.len(), view.points().len());
    // The first overlay is the hot candidate; the rest are plain candidates.
    assert!(matches!(
        overlays[0].kind,
        crate::editor::OverlayKind::Candidate { hot: true, .. }
    ));
    assert!(overlays[1..].iter().all(|o| matches!(
        o.kind,
        crate::editor::OverlayKind::Candidate { hot: false, .. }
    )));
}

#[test]
fn stepping_and_marking_updates_the_hot_and_marked_state() {
    let msg = request();
    let mut view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
    let n = view.points().len();
    view.step(1);
    assert_eq!(view.hot(), 1.min(n - 1));
    view.toggle_mark();
    assert!(view.is_marked(view.hot()));
    view.clear_marks();
    assert!(!view.is_marked(view.hot()));
    // The hot index clamps, never wraps past the ends.
    view.step(100);
    assert_eq!(view.hot(), n - 1);
    view.step(-100);
    assert_eq!(view.hot(), 0);
}

#[test]
fn line_nav_moves_to_the_nearest_point_on_the_next_and_previous_line() {
    let msg = request();
    let mut view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
    // The request line (name=readme) is line 0; the two headers are on later
    // lines. From the first point, line_next lands on a point on a later line.
    view.set_hot(0);
    let start_line = view.lines[view.hot()];
    view.step_line(true);
    assert!(
        view.lines[view.hot()] > start_line,
        "line_next moved to a later line"
    );
    // Going back returns to an earlier line.
    let mid_line = view.lines[view.hot()];
    view.step_line(false);
    assert!(
        view.lines[view.hot()] < mid_line,
        "line_prev moved to an earlier line"
    );
    // No point past the last line: line_next at the end is a no-op.
    let last = view.points().len() - 1;
    view.set_hot(last);
    let was = view.hot();
    view.step_line(true);
    // Either stays, or lands on the same final line's first point — never panics
    // and never leaves the valid range.
    assert!(view.hot() <= last, "hot stays in range (was {was})");
}

#[test]
fn legend_names_the_hot_point_taxonomy_and_value() {
    let msg = request();
    let mut view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
    // Make the query-param value point hot, whatever its discovery order.
    let idx = view
        .points()
        .iter()
        .position(|p| p.context == Context::ParamValue)
        .expect("a param.value point");
    view.set_hot(idx);
    let theme = Theme::dark();
    let text: String = view
        .legend_line(&theme)
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(text.contains("param.value"), "{text}");
    assert!(text.contains("readme"), "{text}");
}

#[test]
fn record_hits_maps_cells_back_to_point_indices() {
    let msg = request();
    let view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
    // Render the host editor so its view geometry is current.
    let mut editor = Editor::new(msg).with_options(EditorOptions {
        read_only: true,
        mode: ViewMode::Http,
        ..EditorOptions::default()
    });
    editor.set_overlays(view.overlays());
    let mut term = Terminal::new(TestBackend::new(80, 12)).expect("term");
    let theme = Theme::dark();
    term.draw(|f| {
        editor.render(Rect::new(0, 0, 80, 12), f.buffer_mut(), &theme, true);
    })
    .expect("draw");
    let mut hits = HitMap::new();
    view.record_hits(&editor, &mut hits);
    // Every recorded region is a Point on tool 5 / pane 0 with a valid index.
    assert!(!hits.is_empty(), "no point regions recorded");
    for i in 0..view.points().len() {
        // Each point has at least one cell-run on screen (the request is short).
        let rect = point_rect(&hits, i);
        assert!(rect.is_some(), "point {i} has no hit region");
    }
    // A cell inside point 0's region hits point 0.
    let r0 = point_rect(&hits, 0).expect("point 0 rect");
    match hits.hit(r0.x, r0.y) {
        Some(HitTarget::Point { tool, pane, index }) => {
            assert_eq!((*tool, *pane, *index), (TabId(5), 0, 0));
        }
        other => panic!("{other:?}"),
    }
}

/// The first recorded rect of point `index`, if any.
fn point_rect(hits: &HitMap, index: usize) -> Option<Rect> {
    // Scan the frame for a cell owned by `index` (regions are not exposed, so
    // probe the hit map over the drawn area).
    for y in 0..12 {
        for x in 0..80 {
            if let Some(HitTarget::Point { index: i, .. }) = hits.hit(x, y) {
                if *i == index {
                    return Some(Rect::new(x, y, 1, 1));
                }
            }
        }
    }
    None
}

/// The insertion dropdown for `point` through the shared fuzz-menu builder,
/// with no saved Casts (their section has its own test).
fn dropdown(
    point: &hexe_core::insertion::InsertionPoint,
    checks: &[hexe_core::scanner::Check],
) -> Menu {
    crate::tools::quick_cast::menu(
        crate::tools::quick_cast::At::Point {
            point,
            target: None,
        },
        checks,
        false,
        &hexe_core::cast::CastRegistry::new(),
        "",
        None,
        false,
    )
}

#[test]
fn dropdown_joins_checks_against_the_point_context() {
    let reg = CheckRegistry::builtin().expect("built-ins");

    // A custom header value offers the reflected/time-blind checks (both list
    // `header.value:custom`) but NOT the Host-only check.
    let point = point_with(Context::HeaderValue(HeaderClass::Custom), "X-Forwarded-For");
    let checks: Vec<_> = reg
        .checks_for(&point.context)
        .into_iter()
        .cloned()
        .collect();
    let menu = dropdown(&point, &checks);
    let labels = row_labels(&menu);
    assert!(
        labels.iter().any(|l| l.contains("Reflected input")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.contains("Time-based")),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|l| l.contains("Host header injection")),
        "{labels:?}"
    );

    // The Host header offers host-injection and, since SC3 (plan §6),
    // external-interaction, severity first.
    let host = point_with(Context::HeaderHost, "Host");
    let host_checks: Vec<_> = reg.checks_for(&host.context).into_iter().cloned().collect();
    let host_menu = dropdown(&host, &host_checks);
    let host_labels = row_labels(&host_menu);
    assert_eq!(host_labels.len(), 2, "{host_labels:?}");
    assert!(host_labels[0].contains("Host header injection"));
    assert!(host_labels[1].contains("Server fetches a URL from input"));

    // A context with no matching check still shows a header, never an empty
    // popup.
    let standard = point_with(Context::BodyXmlText, "node");
    let none: Vec<_> = reg
        .checks_for(&standard.context)
        .into_iter()
        .cloned()
        .collect();
    let empty_menu = dropdown(&standard, &none);
    let empty_labels = row_labels(&empty_menu);
    assert_eq!(empty_labels.len(), 1);
    // The label is short so neither it nor the reason truncates (QA-1155); the
    // context is named in the menu title and the reason is the right column.
    assert_eq!(empty_labels[0], "No checks match", "{empty_labels:?}");
    assert!(
        empty_menu
            .title
            .as_deref()
            .is_some_and(|t| t.ends_with("· no checks match")),
        "{:?}",
        empty_menu.title
    );
}

/// An insertion point with `context` and `name` over a throwaway template.
fn point_with(context: Context, name: &str) -> hexe_core::insertion::InsertionPoint {
    use hexe_core::http::Span;
    use hexe_core::insertion::Encoding;
    let msg = HttpMessage::request(b"GET /x HTTP/1.1\r\n\r\n".to_vec());
    hexe_core::insertion::InsertionPoint::new(&msg, Span::new(5, 6), context, name, Encoding::None)
        .expect("point")
}

/// A dropdown's check rows: those under its `Checks for … ▸` row (QC2
/// review U4), or its `No checks match` row.
fn row_labels(menu: &Menu) -> Vec<String> {
    menu.levels()[0]
        .entries
        .iter()
        .flat_map(|e| match e {
            Entry::Submenu(s) if s.label.starts_with("Checks for ") => s
                .entries
                .iter()
                .filter_map(|e| match e {
                    Entry::Item(i) => Some(i.label.clone()),
                    _ => None,
                })
                .collect(),
            Entry::Item(i) if i.action == crate::action::Action::Insertion(InsertionCmd::Open) => {
                vec![i.label.clone()]
            }
            _ => Vec::new(),
        })
        .collect()
}

/// Finding F2: the reveal offers the `Host` value as a `header:Host` point, so
/// the Host-only check has a UI path to the dropdown.
#[test]
fn reveal_offers_the_host_header_point_and_its_check() {
    let msg = request();
    let view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
    let host = view
        .points()
        .iter()
        .find(|p| p.context == Context::HeaderHost)
        .expect("a header:Host point");
    assert_eq!(host.base_value, b"shop.example");
    let reg = CheckRegistry::builtin().expect("built-ins");
    let ids: Vec<&str> = reg
        .checks_for(&host.context)
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(ids, ["host-injection", "external-interaction"]);
}

/// CRASHSCREEN-3: the legend quotes the request's own names and values: a
/// bidi override or zero-width character in them must not reach a cell
/// (ratatui appends them to the cell before), only its replacement.
#[test]
fn the_legend_never_draws_bidi_or_zero_width_characters() {
    let theme = Theme::dark();
    for query in [
        "name=ok\u{202e}gpj.exe",
        "name=ok\u{200b}x",
        "na\u{202e}me=ok",
    ] {
        let msg = HttpMessage::request(
            format!("GET /a?{query} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes(),
        );
        let mut view = InsertionView::discover(TabId(5), 0, &msg).expect("points");
        let idx = view
            .points()
            .iter()
            .position(|p| p.context == Context::ParamValue)
            .expect("a param.value point");
        view.set_hot(idx);
        let mut term = Terminal::new(TestBackend::new(80, 1)).expect("term");
        term.draw(|f| {
            f.render_widget(
                ratatui::widgets::Paragraph::new(view.legend_line_fit(&theme, 80)),
                f.area(),
            );
        })
        .expect("draw");
        let row: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(row.contains("param.value"), "{row:?}");
        for bad in ['\u{202e}', '\u{200b}'] {
            assert!(!row.contains(bad), "{query:?} drew {bad:?}: {row:?}");
        }
    }
}
