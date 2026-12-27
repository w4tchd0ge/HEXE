//! Unit tests of the Traffic tree's pure parts (the tool-level tests are
//! in `proxy/tree_tests.rs` and the Logger's tests).

use super::*;

/// Column keys are unique (they are the cells' and headings' identity).
#[test]
fn column_keys_are_unique() {
    let mut all: Vec<Col> = vec![Col::Bar];
    for set in [&lens_list::PROXY_SET, &lens_list::LOGGER_SET] {
        all.extend(set.core.iter().copied());
        all.extend(set.optional.iter().copied());
        all.extend(set.extras.iter().map(|c| Col::Hist(*c)));
    }
    let mut keys: Vec<&str> = all.iter().map(|c| col_key(*c)).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut distinct = all.clone();
    distinct.sort_by_key(|c| format!("{c:?}"));
    distinct.dedup();
    assert_eq!(keys.len(), distinct.len());
}

/// A message summary is its first line and size, cleaned (a control or a
/// bidi override never reaches the tree raw), capped and untrusted.
#[test]
fn a_summary_is_the_first_line_cleaned_and_untrusted() {
    let mut raw = b"GET /a\x1b[31m\xe2\x80\xae HTTP/1.1\r\nHost: x\r\n\r\n".to_vec();
    let msg = hexe_core::http::HttpMessage::request(raw.clone());
    let s = summary(&msg);
    assert!(s.is_untrusted());
    assert!(
        !s.text.contains('\u{1b}') && !s.text.contains('\u{202e}'),
        "{}",
        s.text
    );
    assert!(s.text.starts_with("GET /a"), "{}", s.text);
    assert!(
        s.text.ends_with(&columns::bytes(raw.len() as u64)),
        "{}",
        s.text
    );
    raw = vec![b'A'; 100_000];
    let s = summary(&hexe_core::http::HttpMessage::request(raw));
    assert!(crate::ui::width(&s.text) <= SUMMARY_CELLS + 16);
}

/// The Render view runs a renderer: never an agent's; the other switches
/// only change how the view shows its bytes.
#[test]
fn switch_exposure_keeps_render_from_agents() {
    assert_eq!(
        switch_exposure(&Action::Render(crate::render_view::RenderCmd::ShowRender)),
        AgentExposure::Never
    );
    assert_eq!(
        switch_exposure(&Action::View(ViewCmd::Hex)),
        AgentExposure::Read
    );
}

/// NODASHBOARD-1: the empty list's button is clickable exactly where it is
/// drawn, on even and odd widths.
#[test]
fn the_start_button_is_clickable_where_it_is_drawn() {
    use crate::tools::proxy::{render::empty_state, START_BUTTON};
    let theme = Theme::default();
    for w in [30, 60, 80, 81, 100, 120, 173] {
        for left in [0, 3] {
            let backend = ratatui::backend::TestBackend::new(w + left, 12);
            let mut term = ratatui::Terminal::new(backend).unwrap();
            let mut hits = HitMap::new();
            term.draw(|f| {
                let rect = Rect::new(left, 0, w, 12);
                empty_state(&["No traffic yet", START_BUTTON], rect, f, &theme);
                draw_start(rect, f, &mut hits, &theme);
            })
            .unwrap();
            let want = HitTarget::Button(Box::new(start_action()));
            let at = hits.regions().iter().find(|(_, t)| *t == want);
            let Some((at, _)) = at else {
                panic!("width {w}: no button")
            };
            let buf = term.backend().buffer();
            let drawn: String = (at.x..at.right())
                .map(|x| buf[(x, at.y)].symbol())
                .collect();
            assert_eq!(drawn, START_BUTTON, "width {w}");
        }
    }
}
