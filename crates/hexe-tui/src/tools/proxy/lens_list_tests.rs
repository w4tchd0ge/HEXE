//! Unit tests of the lens Traffic list (U3): the width allocator, the size
//! bar, the minimap slices, folding, plain glyphs and hostile cells.

use std::time::{Duration, UNIX_EPOCH};

use hexe_core::history::facets::FacetBuilder;
use hexe_core::history::{EntryTimings, HistoryId, ToolSource};

use super::*;
use crate::shell::glyphs::Glyphs;
use crate::theme::Variant;

fn summary(
    id: i64,
    method: &str,
    url: &str,
    status: Option<u16>,
    len: Option<u64>,
) -> HistorySummary {
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: None,
        started: UNIX_EPOCH,
        completed: None,
        timings: EntryTimings {
            total: Some(Duration::from_millis(2)),
            ..EntryTimings::default()
        },
        client_addr: None,
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port: 9000,
        method: method.into(),
        url: url.into(),
        http_version: None,
        status,
        request_len: 0,
        response_len: len,
        mime: Some(MimeKind::Json),
        media_type: None,
        title: None,
        has_params: false,
        tls: false,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
    }
}

fn facets_of(rows: &[HistorySummary]) -> HistoryFacets {
    let mut b = FacetBuilder::new();
    for r in rows {
        b.push_summary(r);
    }
    b.finish(true, rows.last().map(|r| r.id))
}

fn path_width(l: &[(Col, u16)]) -> u16 {
    l.iter()
        .find(|(c, _)| *c == Col::Hist(HistoryColumn::Url))
        .map_or(0, |(_, w)| *w)
}

fn used(l: &[(Col, u16)]) -> u16 {
    MARKER + l.iter().map(|(_, w)| *w).sum::<u16>() + l.len().saturating_sub(1) as u16
}

const CORE: [Col; 5] = [
    Col::Hist(HistoryColumn::Id),
    Col::Hist(HistoryColumn::Method),
    Col::Hist(HistoryColumn::Url),
    Col::Hist(HistoryColumn::Status),
    Col::Hist(HistoryColumn::Length),
];
const OPTIONAL: [Col; 3] = [
    Col::Bar,
    Col::Hist(HistoryColumn::Mime),
    Col::Hist(HistoryColumn::Duration),
];

// ---- width allocator ---------------------------------------------------------

/// Every width 60..=200: Path keeps 32 cells while an optional column is
/// drawn, optional columns go from the right (a prefix stays), and the row
/// never overflows; with Host drawn too.
#[test]
fn path_keeps_32_cells_while_optional_columns_remain() {
    let with_host: Vec<Col> = vec![
        Col::Hist(HistoryColumn::Id),
        Col::Hist(HistoryColumn::Method),
        Col::Hist(HistoryColumn::Host),
        Col::Hist(HistoryColumn::Url),
        Col::Hist(HistoryColumn::Status),
        Col::Hist(HistoryColumn::Length),
    ];
    for core in [CORE.to_vec(), with_host] {
        let mut kept_before = 0;
        for width in 60..=200u16 {
            let l = layout(width, 3, &core, &OPTIONAL);
            let kept: Vec<Col> = l
                .iter()
                .map(|(c, _)| *c)
                .filter(|c| OPTIONAL.contains(c))
                .collect();
            assert_eq!(
                kept.as_slice(),
                &OPTIONAL[..kept.len()],
                "{width}: shed from the right"
            );
            if !kept.is_empty() {
                assert!(path_width(&l) >= PATH_MIN, "{width}: {l:?}");
            }
            assert!(used(&l) <= width, "{width}: {} > {width}", used(&l));
            // Path takes every leftover cell.
            assert_eq!(used(&l), width, "{width}: fills");
            assert!(kept.len() >= kept_before, "{width}: wider never sheds");
            kept_before = kept.len();
        }
    }
}

/// The mocks' widths: 80×24 closed (79 = 80 − trailing cell) gives Path
/// 40 with every optional column; with the minimap (77) 38; the 62-cell
/// three-column list (61) keeps only the bar at 33; 57 cells (56) none.
#[test]
fn mock_widths() {
    let l = layout(79, 3, &CORE, &OPTIONAL);
    assert_eq!(path_width(&l), 40);
    assert_eq!(l.len(), 8);
    let l = layout(77, 3, &CORE, &OPTIONAL);
    assert_eq!(path_width(&l), 38);
    assert_eq!(l.len(), 8);
    let l = layout(61, 3, &CORE, &OPTIONAL);
    assert_eq!(path_width(&l), 33);
    assert_eq!(l.last().map(|c| c.0), Some(Col::Bar));
    let l = layout(56, 3, &CORE, &OPTIONAL);
    assert_eq!(path_width(&l), 33);
    assert_eq!(l.len(), 5);
}

/// Very narrow: Host gives cells to Path; nothing panics at width 0.
#[test]
fn narrow_widths_never_panic() {
    let core = [
        Col::Hist(HistoryColumn::Id),
        Col::Hist(HistoryColumn::Method),
        Col::Hist(HistoryColumn::Host),
        Col::Hist(HistoryColumn::Url),
        Col::Hist(HistoryColumn::Status),
        Col::Hist(HistoryColumn::Length),
    ];
    for w in 0..60u16 {
        let l = layout(w, 9, &core, &OPTIONAL);
        assert_eq!(l.len(), core.len(), "{w}");
    }
    let l = layout(44, 3, &core, &OPTIONAL);
    let host = l
        .iter()
        .find(|c| c.0 == Col::Hist(HistoryColumn::Host))
        .map(|c| c.1);
    assert!(host.is_some_and(|h| h < 16), "{l:?}");
    assert!(path_width(&l) >= 8, "{l:?}");
}

// ---- size bar -------------------------------------------------------------------

#[test]
fn bar_steps_are_linear_with_one_step_at_least() {
    assert_eq!(bar_steps(None, 100), 0, "no response, no bar");
    assert_eq!(bar_steps(Some(0), 100), 1);
    assert_eq!(bar_steps(Some(1), 1_000_000_000), 1);
    assert_eq!(bar_steps(Some(100), 100), 32);
    assert_eq!(bar_steps(Some(7), 7), 32, "equal sizes are full bars");
    assert_eq!(bar_steps(Some(0), 0), 1, "max 0");
    assert_eq!(bar_steps(Some(u64::MAX), u64::MAX), 32);
    assert_eq!(bar_steps(Some(500), 100), 32, "newer and bigger: full");
    // The mocks' rows against 3784 bytes.
    assert_eq!(bar_steps(Some(481), 3784), 4);
    assert_eq!(bar_steps(Some(2299), 3784), 19);
    assert_eq!(bar_steps(Some(193), 3784), 2);
    assert_eq!(bar_steps(Some(2844), 3784), 24);
    assert_eq!(Glyphs::Unicode.bar(19, BAR_CELLS), "██▍ ");
}

// ---- minimap --------------------------------------------------------------------

#[test]
fn minimap_slices_mark_errors_and_the_viewport() {
    let theme = Theme::dark();
    let rows: Vec<HistorySummary> = (1..=20)
        .map(|i| {
            let s = match i {
                3 => 404,
                15 => 500,
                _ => 200,
            };
            summary(i, "GET", "/", Some(s), Some(10))
        })
        .collect();
    let f = facets_of(&rows);
    // 20 rows in 10 cells: one row per slice. Viewport rows 0..10.
    let cells = minimap_cells(20, 0, 10, Some(&f), &theme);
    assert_eq!(cells.len(), 10);
    assert_eq!(
        cells[1].0, theme.warn,
        "row 3 (index 2) is the upper slice of cell 1"
    );
    assert_eq!(cells[0], (theme.text_muted, theme.text_muted), "in view");
    assert_eq!(
        cells[7].0, theme.danger,
        "row 15 (index 14) is cell 7's upper slice"
    );
    assert_eq!(cells[9], (theme.border, theme.border), "out of view");
    // Scrolled to the end: the start is out of view.
    let cells = minimap_cells(20, 10, 10, Some(&f), &theme);
    assert_eq!(cells[0].1, theme.border);
    assert_eq!(cells[9], (theme.text_muted, theme.text_muted));
    // Pending facets: only the viewport shows.
    let cells = minimap_cells(20, 0, 10, None, &theme);
    assert!(cells.iter().all(|c| *c != (theme.warn, theme.warn)));
    // More rows than slices: a slice holds several rows and keeps the worst.
    let many: Vec<HistorySummary> = (1..=1000)
        .map(|i| {
            summary(
                i,
                "GET",
                "/",
                Some(if i == 501 { 503 } else { 200 }),
                Some(1),
            )
        })
        .collect();
    let f = facets_of(&many);
    let cells = minimap_cells(1000, 0, 10, Some(&f), &theme);
    let danger = cells
        .iter()
        .filter(|c| c.0 == theme.danger || c.1 == theme.danger)
        .count();
    assert_eq!(danger, 1, "{cells:?}");
    // Nothing to show.
    assert!(minimap_cells(0, 0, 10, Some(&f), &theme).is_empty());
    assert!(minimap_cells(20, 0, 0, Some(&f), &theme).is_empty());
}

/// shell.md L8 low-colour rules: 16 colours put `text` in the viewport;
/// `none` and plain glyphs draw no minimap.
#[test]
fn minimap_low_colour_rules() {
    let c16 = Theme::builtin(Variant::Dark, Depth::C16);
    let cells = minimap_cells(20, 0, 10, None, &c16);
    assert_eq!(cells[0], (c16.text, c16.text));
    assert_eq!(cells[9], (c16.border, c16.border));
    assert!(minimap_allowed(&Theme::dark()));
    assert!(!minimap_allowed(&Theme::builtin(
        Variant::Dark,
        Depth::None
    )));
    assert!(!minimap_allowed(&Theme::dark().with_glyphs(Glyphs::Plain)));
}

// ---- folding --------------------------------------------------------------------

#[test]
fn a_constant_column_folds_into_a_crumb() {
    let lc = LensColumns::default();
    let none = BTreeSet::new();
    let rows = vec![
        summary(1, "GET", "/", Some(200), Some(10)),
        summary(2, "POST", "/x", Some(404), Some(20)),
    ];
    let f = facets_of(&rows);
    let folds = folds(&PROXY_SET, &lc, &none, Some(&f));
    let cols: Vec<HistoryColumn> = folds.iter().map(|f| f.col).collect();
    // Host and Type are constant; Method, Status and Size are not.
    assert_eq!(cols, [HistoryColumn::Host, HistoryColumn::Mime]);
    assert_eq!(folds[0].crumb.as_deref(), Some("127.0.0.1:9000"));
    assert_eq!(crumbs(&folds).len(), 2);
    assert_eq!(
        crumbs(&folds)[0].action,
        Some(Action::History(HistoryAction::CrumbMenu))
    );
    // Two hosts: drawn.
    let mut other = summary(3, "GET", "/", Some(200), Some(10));
    other.host = "example.com".into();
    let f = facets_of(&[rows[0].clone(), other]);
    let folds = super::folds(&PROXY_SET, &lc, &none, Some(&f));
    assert!(
        !folds.iter().any(|f| f.col == HistoryColumn::Host),
        "{folds:?}"
    );
    // Pending: nothing folds.
    assert!(super::folds(&PROXY_SET, &lc, &none, None).is_empty());
}

#[test]
fn unfolded_and_hidden_columns_are_not_crumbs() {
    let rows = vec![
        summary(1, "GET", "/", Some(200), Some(10)),
        summary(2, "GET", "/x", Some(200), Some(10)),
    ];
    let f = facets_of(&rows);
    let none = BTreeSet::new();
    let mut lc = LensColumns::default();
    let all: Vec<HistoryColumn> = folds(&PROXY_SET, &lc, &none, Some(&f))
        .iter()
        .map(|f| f.col)
        .collect();
    assert_eq!(
        all,
        [
            HistoryColumn::Method,
            HistoryColumn::Host,
            HistoryColumn::Status,
            HistoryColumn::Length,
            HistoryColumn::Mime,
        ]
    );
    lc.toggle_fold(HistoryColumn::Method);
    let hidden: BTreeSet<HistoryColumn> = [HistoryColumn::Mime].into();
    let cols: Vec<HistoryColumn> = folds(&PROXY_SET, &lc, &hidden, Some(&f))
        .iter()
        .map(|f| f.col)
        .collect();
    assert!(!cols.contains(&HistoryColumn::Method), "unfolded");
    assert!(!cols.contains(&HistoryColumn::Mime), "hidden: no crumb");
    // The crumb menu: a Show row per fold, Copy where there is a value.
    let menu = crumb_menu(&folds(&PROXY_SET, &lc, &none, Some(&f)));
    assert!(menu
        .iter()
        .any(|e| matches!(e, Entry::Item(i) if i.label == "Show column Host")));
    assert!(menu
        .iter()
        .any(|e| matches!(e, Entry::Item(i) if i.label == "Copy 127.0.0.1:9000")));
}

/// QA-1661 (U3 review): an extra the user turns on (TLS, the Proxy's Tool)
/// is drawn even when constant. Before, TLS on over plain-HTTP traffic
/// folded at once and, with no value to name, left no crumb either: the
/// toggle read as on and nothing appeared.
#[test]
fn an_extra_turned_on_is_drawn_even_when_constant() {
    let rows = vec![
        summary(1, "GET", "/", Some(200), Some(10)),
        summary(2, "POST", "/x", Some(404), Some(20)),
    ];
    let f = facets_of(&rows);
    let none = BTreeSet::new();
    let mut lc = LensColumns::default();
    let mut hidden = BTreeSet::new();
    lc.toggle(&PROXY_SET, &mut hidden, HistoryColumn::Tls);
    lc.toggle(&PROXY_SET, &mut hidden, HistoryColumn::Tool);
    let folded: Vec<HistoryColumn> = folds(&PROXY_SET, &lc, &none, Some(&f))
        .iter()
        .map(|f| f.col)
        .collect();
    assert!(!folded.contains(&HistoryColumn::Tls), "{folded:?}");
    assert!(!folded.contains(&HistoryColumn::Tool), "{folded:?}");
    // The Logger's Tool is a core column: it still folds.
    let mut lc = LensColumns::default();
    lc.toggle(&LOGGER_SET, &mut hidden, HistoryColumn::Tls);
    let folded: Vec<HistoryColumn> = folds(&LOGGER_SET, &lc, &none, Some(&f))
        .iter()
        .map(|f| f.col)
        .collect();
    assert!(folded.contains(&HistoryColumn::Tool), "{folded:?}");
    assert!(!folded.contains(&HistoryColumn::Tls), "{folded:?}");
}

#[test]
fn the_column_toggle_under_lens() {
    let mut lc = LensColumns::default();
    let mut hidden = BTreeSet::new();
    assert!(
        !lc.is_on(&PROXY_SET, &hidden, HistoryColumn::Title),
        "extras start off"
    );
    assert!(lc.is_on(&PROXY_SET, &hidden, HistoryColumn::Mime));
    lc.toggle(&PROXY_SET, &mut hidden, HistoryColumn::Title);
    lc.toggle(&PROXY_SET, &mut hidden, HistoryColumn::Mime);
    assert!(lc.is_on(&PROXY_SET, &hidden, HistoryColumn::Title));
    assert!(hidden.contains(&HistoryColumn::Mime), "shared with classic");
    let entries = toggle_entries(&PROXY_SET, &lc, &hidden);
    assert_eq!(entries.len(), 2 + PROXY_SET.extras.len());
}

// ---- rows: glyphs and hostile text ------------------------------------------

fn text_of(line: &Line) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn cols_at(width: u16) -> Vec<(Col, u16)> {
    layout(width, 3, &CORE, &OPTIONAL)
}

#[test]
fn rows_draw_the_mock_cells() {
    let theme = Theme::dark();
    let r = summary(11, "POST", "/api/v1/cart?x=1", Some(201), Some(193));
    let line = row_line(&r, true, true, &cols_at(79), Some(3784), &theme);
    let text = text_of(&line);
    assert_eq!(
        text,
        "▸  11 POST   /api/v1/cart?x=1                         201   193 ▎    json  2 ms"
    );
    // The query is muted, the path is not.
    let q = line.spans.iter().find(|s| s.content.as_ref() == "?x=1");
    assert!(q.is_some(), "{:?}", line.spans);
    // Plain glyphs: `#` per started cell.
    let plain = theme.with_glyphs(Glyphs::Plain);
    let line = row_line(&r, false, true, &cols_at(79), Some(3784), &plain);
    assert!(
        text_of(&line).contains("193 #    json"),
        "{}",
        text_of(&line)
    );
    // No facets yet: a blank bar.
    let line = row_line(&r, false, true, &cols_at(79), None, &theme);
    assert!(
        text_of(&line).contains("193      json"),
        "{}",
        text_of(&line)
    );
}

/// Hostile content: a very long path, invalid UTF-8 (already lossy in the
/// summary), wide characters and controls never overflow the cells.
#[test]
fn hostile_paths_are_cut_to_cells() {
    let theme = Theme::dark();
    let cols = cols_at(79);
    let long = format!("/{}", "a".repeat(100_000));
    let lossy = String::from_utf8_lossy(b"/\xff\xfe\x00\x1b[31mevil").into_owned();
    for url in [
        long.as_str(),
        lossy.as_str(),
        "/日本語日本語日本語日本語日本語日本語日本語日本語日本語",
        "/\u{202e}gpj.exe",
    ] {
        let r = summary(1, "GET\x1b", url, Some(200), Some(1));
        let line = row_line(&r, false, true, &cols, Some(1), &theme);
        assert_eq!(cells(&text_of(&line)), 79, "{url:.40}");
        assert!(!text_of(&line).contains('\x1b'));
    }
    let r = summary(1, "GET", &long, Some(200), Some(1));
    assert!(text_of(&row_line(&r, false, true, &cols, Some(1), &theme)).contains('…'));
}

/// QA-1663 (U3 review): the 5-cell Size column never cuts a number.
#[test]
fn sizes_fit_five_cells_up_to_u64_max() {
    assert_eq!(size_text(2299), "2299");
    assert_eq!(size_text(99_999), "99999");
    assert_eq!(size_text(5_000_000), "4882K");
    assert_eq!(size_text(1_200_000_000), "1.1G");
    assert_eq!(size_text(1_000_000_000), "954M");
    let mut n = 1u64;
    while n < u64::MAX / 3 {
        for v in [n, n * 2, n * 3 - 1] {
            let s = size_text(v);
            assert!(cells(&s) <= 5, "{v}: {s}");
            assert!(!s.contains('…'), "{v}: {s}");
        }
        n = n.saturating_mul(3);
    }
    assert!(cells(&size_text(u64::MAX)) <= 5, "{}", size_text(u64::MAX));
    let r = summary(1, "GET", "/", Some(200), Some(1_200_000_000));
    let line = row_line(&r, false, true, &cols_at(79), None, &Theme::dark());
    assert!(text_of(&line).contains(" 1.1G "), "{}", text_of(&line));
}

#[test]
fn short_formats() {
    assert_eq!(time_text(Duration::from_millis(2)), "2 ms");
    assert_eq!(time_text(Duration::from_millis(120)), "120ms");
    assert_eq!(time_text(Duration::from_millis(1234)), "1.2 s");
    assert_eq!(time_text(Duration::from_secs(75)), "75 s");
    assert_eq!(type_label(MimeKind::Script), "js");
    assert!(MimeKind::ALL.iter().all(|m| type_label(*m).len() <= 4));
    assert_eq!(
        origin_text(Scheme::Https, "2001:db8::1", 443),
        "[2001:db8::1]"
    );
}

/// The header line `render_header` draws for `sort` in a table whose
/// default order is `#` ascending.
fn header_text(sort: (HistoryColumn, hexe_core::history::SortDir)) -> String {
    header_text_in(sort, (HistoryColumn::Id, hexe_core::history::SortDir::Asc))
}

/// The header line `render_header` draws for `sort` in a table whose
/// default order is `default`.
fn header_text_in(
    sort: (HistoryColumn, hexe_core::history::SortDir),
    default: (HistoryColumn, hexe_core::history::SortDir),
) -> String {
    let cols = cols_at(79);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 1))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut hits = HitMap::new();
    let theme = Theme::dark();
    let _ = term.draw(|f| {
        render_header(
            &cols,
            sort,
            default,
            Rect::new(0, 0, 80, 1),
            f,
            &mut hits,
            &theme,
        )
    });
    let buf = term.backend().buffer();
    (0..80u16).map(|x| buf[(x, 0)].symbol()).collect()
}

/// L8 "As built": the default order (`#` ascending) draws no arrow; any
/// other sort puts `▲`/`▼` on its column's header.
#[test]
fn the_sort_arrow_marks_every_non_default_sort() {
    use hexe_core::history::SortDir::{Asc, Desc};
    let plain = header_text((HistoryColumn::Id, Asc));
    assert!(!plain.contains('▲') && !plain.contains('▼'), "{plain}");
    assert!(header_text((HistoryColumn::Id, Desc)).contains("#▼"));
    assert!(header_text((HistoryColumn::Status, Asc)).contains("Status▲"));
    assert!(header_text((HistoryColumn::Status, Desc)).contains("Status▼"));
    assert!(header_text((HistoryColumn::Url, Asc)).contains("Path▲"));
    let s = header_text((HistoryColumn::Length, Desc));
    assert!(s.contains("Size▼") && !s.contains('▲'), "{s}");
}

/// Playtest B3 and its review: in a newest-first table (the Proxy history)
/// `#` descending is the default and says so (`#▼`: an order that is not
/// the usual one is on screen); `#` ascending is `#▲`.
#[test]
fn a_newest_first_table_marks_the_ascending_order() {
    use hexe_core::history::SortDir::{Asc, Desc};
    let home = HistoryTable::default().newest_first().default_sort();
    assert_eq!(home, (HistoryColumn::Id, Desc));
    let plain = header_text_in((HistoryColumn::Id, Desc), home);
    assert!(plain.contains("#▼") && !plain.contains('▲'), "{plain}");
    assert!(header_text_in((HistoryColumn::Id, Asc), home).contains("#▲"));
    assert!(header_text_in((HistoryColumn::Status, Desc), home).contains("Status▼"));
    assert_eq!(
        HistoryTable::default().default_sort(),
        (HistoryColumn::Id, Asc),
        "the Logger and Target's contents keep # ascending"
    );
}

/// QA-1667: a minimap cell names the middle row of its two slices, inside
/// the list for every size (never past the last row).
#[test]
fn a_minimap_cell_scrolls_to_its_slices() {
    // 20 rows over 10 cells: cell k shows rows 2k and 2k+1.
    assert_eq!(minimap_row(20, 10, 0), 1);
    assert_eq!(minimap_row(20, 10, 9), 19);
    // 100k rows over 10 cells: the middle of each tenth.
    assert_eq!(minimap_row(100_000, 10, 0), 5_000);
    assert_eq!(minimap_row(100_000, 10, 9), 95_000);
    for (m, rows) in [(1u64, 1u16), (3, 10), (u64::MAX, 40), (0, 5)] {
        for k in 0..rows {
            assert!(minimap_row(m, rows, k) < m.max(1), "{m} {rows} {k}");
        }
    }
}
