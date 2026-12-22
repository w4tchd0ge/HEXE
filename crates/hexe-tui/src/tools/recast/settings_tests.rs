//! Q4 in Recast: the Cast Settings pane by key and by mouse. Acceptance 7
//! (`%3Cscript%3E` shows `<script>`; Edit decoded to `<b>` gives `%3Cb%3E`
//! and no other byte changes), Edit decoded round trips and the lossy
//! refusal, Transmute… apply and undo, Copy decoded, the options view
//! (HTTP version, follow redirects) and their persistence, following a
//! redirect by hand (one hop per click, scope-checked) and the layouts.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::http::Span;
use hexe_core::recast::{ProtocolPreference, RecastSet, RedirectPolicy};

use super::*;
use crate::action::CastSettingsCmd;
use crate::tools::cast_settings::View;

const SEARCH: &str =
    "GET /search?q=%3Cscript%3E&sort=price HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0\r\nAccept: */*\r\nCookie: sid=c0ffee1234\r\n\r\n";

fn tab_of(raw: &str) -> Recast {
    let mut r = Recast::default();
    let mut c = cx();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(raw.as_bytes().to_vec()),
        target: Target::new(Scheme::Http, "127.0.0.1", 9000),
    };
    r.receive(&req, &mut c);
    r
}

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn rc(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn rc_mut(app: &mut App) -> &mut Recast {
    match app
        .state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn request_bytes(r: &Recast) -> Vec<u8> {
    active_ui(r).request.message().as_bytes().to_vec()
}

fn find(hay: &[u8], needle: &[u8]) -> Span {
    let at = hay
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("{:?} not in the request", String::from_utf8_lossy(needle)));
    Span::new(at, at + needle.len())
}

/// Selects `needle` in the request editor (as a drag would) and redraws.
fn select(app: &mut App, needle: &[u8]) -> Span {
    let r = rc_mut(app);
    let span = find(&request_bytes(r), needle);
    if let Some(id) = r.set.active_id() {
        if let Some(ui) = r.tabs.get_mut(&id) {
            ui.request.set_selection(span);
        }
    }
    r.panes.set_focus(REQUEST);
    let mut c = cx();
    r.sync_settings(&mut c);
    app.state.dirty = true;
    app.settle();
    span
}

/// The bytes around `span` are those of `before` and only `span` became
/// `with`.
fn only_span_changed(before: &[u8], after: &[u8], span: Span, with: &[u8]) {
    let mut want = before[..span.start].to_vec();
    want.extend_from_slice(with);
    want.extend_from_slice(&before[span.end..]);
    assert_eq!(
        String::from_utf8_lossy(after),
        String::from_utf8_lossy(&want),
        "byte diff"
    );
    assert_eq!(after, want.as_slice());
}

fn click_text(app: &mut App, text: &str) {
    let (x, y) = app.find_text(text);
    app.click(x + 1, y);
}

/// Acceptance 7, by mouse: the pane shows `<script>`; Edit decoded to
/// `<b>` and Apply gives `%3Cb%3E` and no other byte changed; `Ctrl+Z`
/// undoes it as one edit.
#[test]
fn acceptance_7_edit_decoded_by_mouse() {
    // 80×24: one column, no rail; 160×45: the rail beside Recast.
    for (w, h) in [(80, 24), (160, 45)] {
        let mut app = lens_at(tab_of(SEARCH), w, h);
        click_text(&mut app, "Cast Settings");
        let before = request_bytes(rc(&app));
        let span = select(&mut app, b"%3Cscript%3E");
        let screen = app.screen();
        assert!(screen.contains("url-decode"), "{w}x{h}\n{screen}");
        assert!(screen.contains("<script>"), "{w}x{h}\n{screen}");
        if w == 160 {
            assert!(
                screen.contains("<script>   8 B · nothing left to decode"),
                "{screen}"
            );
            assert!(
                screen.contains("12 B · line 1, col 15 · param.value q"),
                "{screen}"
            );
            insta::assert_snapshot!("cast_settings_selection_160x45", screen);
        }
        click_text(&mut app, "[ Edit decoded ]");
        assert!(
            rc(&app).settings.dialog.is_some(),
            "{w}x{h}: the click opens Edit decoded\n{}",
            app.screen()
        );
        app.keys("ctrl+u");
        app.type_text("<b>");
        assert!(
            app.screen().contains("%3Cb%3E"),
            "{w}x{h} the preview:\n{}",
            app.screen()
        );
        click_text(&mut app, "[ Apply ]");
        let after = request_bytes(rc(&app));
        only_span_changed(&before, &after, span, b"%3Cb%3E");
        assert!(rc(&app).settings.dialog.is_none());
        // The tab took the edit (rule 2: the set is what would be sent).
        assert_eq!(active(rc(&app)).request().as_bytes(), after.as_slice());
        app.keys("ctrl+z");
        assert_eq!(request_bytes(rc(&app)), before, "{w}x{h}: one undo step");
    }
}

/// The same by keyboard only: the toggle key, Tab into the pane, `e`,
/// typing, Enter; at 80×24 (one column), 120×40 and 160×45 (the rail
/// beside Recast, so Tab may pass it first).
#[test]
fn edit_decoded_by_keyboard() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let mut app = lens_at(tab_of(SEARCH), w, h);
        app.keys("shift+f7");
        let before = request_bytes(rc(&app));
        let span = select(&mut app, b"%3Cscript%3E");
        for _ in 0..6 {
            if rc(&app).settings.focused {
                break;
            }
            app.keys("tab");
        }
        assert!(
            rc(&app).settings.focused,
            "{w}x{h}: Tab reaches the pane\n{}",
            app.screen()
        );
        assert_eq!(app.chain().first(), Some(&Context::CastSettings), "{w}x{h}");
        app.keys("e");
        assert_eq!(app.chain().first(), Some(&Context::TextInput), "{w}x{h}");
        app.keys("ctrl+u");
        app.type_text("<b>");
        app.keys("enter");
        only_span_changed(&before, &request_bytes(rc(&app)), span, b"%3Cb%3E");
        // Esc leaves the pane; focus is back on the request.
        app.keys("escape");
        assert!(!rc(&app).settings.focused, "{w}x{h}");
    }
}

/// With the tab list beside Recast (160×45), Tab runs request → response
/// → Cast Settings → tab list → request, and Shift+Tab the other way (the
/// left bar took focus from the response before, so Cast Settings was
/// skipped).
#[test]
fn tab_reaches_cast_settings_before_the_rail() {
    let mut app = lens_at(tab_of(SEARCH), 160, 45);
    app.keys("shift+f7");
    let at = |app: &App| -> &'static str {
        if app.state.rail_focused() {
            "rail"
        } else if rc(app).list.has_keys() {
            "list"
        } else if rc(app).settings.focused {
            "settings"
        } else if rc(app).panes.focus() == REQUEST {
            "request"
        } else {
            "response"
        }
    };
    let mut seen = vec![at(&app)];
    for _ in 0..4 {
        app.keys("tab");
        seen.push(at(&app));
    }
    assert_eq!(seen, ["request", "response", "settings", "list", "request"]);
    let mut back = Vec::new();
    for _ in 0..4 {
        app.keys("shift+tab");
        back.push(at(&app));
    }
    assert_eq!(back, ["list", "settings", "response", "request"]);
}

/// Edit decoded round trips through every invertible layer, nested ones
/// too: the unchanged value gives the bytes back, an edit changes only the
/// selection.
#[test]
fn edit_decoded_round_trips_url_base64_hex_html_and_nested() {
    let nested = {
        let b = hexe_core::transmuter::Transform::Base64Encode {
            variant: hexe_core::transmuter::Base64Variant::Standard,
        }
        .apply(b"<script>alert(1)</script>")
        .unwrap_or_default();
        String::from_utf8(
            hexe_core::transmuter::Transform::UrlEncode {
                mode: hexe_core::transmuter::UrlEncodeMode::AllChars,
            }
            .apply(&b)
            .unwrap_or_default(),
        )
        .unwrap_or_default()
    };
    let cases: Vec<(String, &str, &str)> = vec![
        ("%3Cscript%3E".to_owned(), "<b>", "%3Cb%3E"),
        (
            "eyJyb2xlIjoidXNlciJ9".to_owned(),
            r#"{"role":"admin"}"#,
            "eyJyb2xlIjoiYWRtaW4ifQ==",
        ),
        ("3c7363726970743e".to_owned(), "<b>", "3c623e"),
        ("&lt;script&gt;".to_owned(), "<b>", "&lt;b&gt;"),
        (nested.clone(), "<b>", ""),
    ];
    for (value, edit, want) in cases {
        let raw = format!("POST /f HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\nv={value}");
        let mut app = lens_at(tab_of(&raw), 120, 40);
        app.keys("shift+f7");
        let before = request_bytes(rc(&app));
        let span = select(&mut app, value.as_bytes());
        app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
        assert!(
            rc(&app).settings.dialog.is_some(),
            "{value}: {}",
            app.toast()
        );
        app.keys("ctrl+u");
        app.type_text(edit);
        app.keys("enter");
        let after = request_bytes(rc(&app));
        if want.is_empty() {
            // Nested: url-decode then base64-decode the new bytes gives the
            // edit back, and the bytes before the selection are untouched.
            let new = &after[span.start..];
            let url = hexe_core::transmuter::Transform::UrlDecode {
                strict: false,
                form: false,
            }
            .apply(new)
            .unwrap_or_default();
            let inner = hexe_core::transmuter::Transform::Base64Decode
                .apply(&url)
                .unwrap_or_default();
            assert_eq!(inner, edit.as_bytes(), "{value}");
            assert_eq!(&after[..span.start], &before[..span.start]);
        } else {
            only_span_changed(&before, &after, span, want.as_bytes());
        }
    }
}

/// A layer that cannot be inverted exactly is refused at Apply; the
/// dialog stays and the request keeps every byte.
#[test]
fn a_lossy_layer_is_refused_and_nothing_changes() {
    let raw = "POST /f HTTP/1.1\r\nHost: a\r\n\r\nv=3C7363726970743E";
    let mut app = lens_at(tab_of(raw), 120, 40);
    app.keys("shift+f7");
    let before = request_bytes(rc(&app));
    select(&mut app, b"3C7363726970743E");
    assert!(app.screen().contains("one-way"), "{}", app.screen());
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    app.keys("ctrl+u");
    app.type_text("<b>");
    app.keys("enter");
    let screen = app.screen();
    assert!(
        screen.contains("can't encode back through hex-decode"),
        "{screen}"
    );
    assert!(rc(&app).settings.dialog.is_some(), "the dialog stays");
    assert_eq!(request_bytes(rc(&app)), before);
    app.keys("escape");
    assert!(rc(&app).settings.dialog.is_none());
}

#[test]
fn edit_decoded_says_why_when_it_cannot() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    assert!(
        app.toast().contains("Select bytes first"),
        "{}",
        app.toast()
    );
    select(&mut app, b"price");
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    assert!(app.toast().contains("Nothing to decode"), "{}", app.toast());
    assert!(rc(&app).settings.dialog.is_none());
}

/// Transmute…: type to filter, Enter adds the operation, Enter on an empty
/// filter applies; one undo step restores the bytes.
#[test]
fn transmute_applies_through_the_editor_and_undoes() {
    let raw = "POST /f HTTP/1.1\r\nHost: a\r\n\r\nv=abc&w=1";
    let mut app = lens_at(tab_of(raw), 120, 40);
    app.keys("shift+f7");
    let before = request_bytes(rc(&app));
    let span = select(&mut app, b"abc");
    click_text(&mut app, "[ Transmute… ]");
    assert!(
        app.screen().contains("Transmute selection"),
        "{}",
        app.screen()
    );
    app.type_text("base64-encode");
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("YWJj"), "{screen}");
    assert!(screen.contains("3 B → 4 B"), "{screen}");
    assert!(
        screen.contains("type to filter · ↑↓ pick · Enter adds · Backspace removes last"),
        "{screen}"
    );
    insta::assert_snapshot!("cast_settings_transmute_120x40", screen);
    // QA-2777: Transmute… is a tree `Dialog` (strip, field, options).
    insta::assert_snapshot!(
        "tree__recast__transmute",
        super::tree::dialog_snapshot(rc(&app))
    );
    // Enter on the empty filter applies nothing: only `[ Apply ]` does.
    app.keys("enter");
    assert_eq!(request_bytes(rc(&app)), before);
    assert!(rc(&app).settings.dialog.is_some());
    click_text(&mut app, "[ Apply ]");
    only_span_changed(&before, &request_bytes(rc(&app)), span, b"YWJj");
    app.keys("ctrl+z");
    assert_eq!(request_bytes(rc(&app)), before);
}

/// QA-1848: the Edit decoded and Transmute… dialogs remember the tab and
/// attempt they were opened on; Apply on another tab is refused even when
/// that tab holds the very same bytes.
#[test]
fn a_dialog_applies_only_to_the_tab_it_was_opened_on() {
    let mut r = tab_of(SEARCH);
    let mut c = cx();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(SEARCH.as_bytes().to_vec()),
        target: Target::new(Scheme::Http, "127.0.0.1", 9000),
    };
    r.receive(&req, &mut c);
    let first = r.set.tabs()[0].id();
    r.set.activate(first);
    let mut app = lens_at(r, 120, 40);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    assert!(rc(&app).settings.dialog.is_some());
    app.keys("ctrl+u");
    app.type_text("<b>");
    // Another tab, the same bytes and the same selection range.
    let second = rc(&app).set.tabs()[1].id();
    rc_mut(&mut app).set.activate(second);
    let before: Vec<Vec<u8>> = rc(&app)
        .set
        .tabs()
        .iter()
        .map(|t| t.request().as_bytes().to_vec())
        .collect();
    app.act(Action::CastSettings(CastSettingsCmd::Apply));
    let after: Vec<Vec<u8>> = rc(&app)
        .set
        .tabs()
        .iter()
        .map(|t| t.request().as_bytes().to_vec())
        .collect();
    assert_eq!(before, after, "no tab changed");
    match &rc(&app).settings.dialog {
        Some(crate::tools::cast_settings::Dialog::Edit(e)) => assert_eq!(
            e.error.as_deref(),
            Some("another tab or attempt is shown · close and select again")
        ),
        other => panic!("the dialog stays with the refusal: {other:?}"),
    }
    insta::assert_snapshot!("cast_settings_edit_decoded_refused_120x40", app.screen());
}

/// The Edit decoded field, open (the snapshot the review asked for).
#[test]
fn edit_decoded_field_snapshot() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    insta::assert_snapshot!("cast_settings_edit_decoded_120x40", app.screen());
    insta::assert_snapshot!(
        "tree__recast__edit-decoded",
        super::tree::dialog_snapshot(rc(&app))
    );
}

/// Options: HTTP/2 chosen for a plain `http` target says it is sent as
/// HTTP/1.1 (warn tone).
#[test]
fn plain_http_with_http2_says_so() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    // The left bar hidden: Recast has the 120 cells to itself.
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::RailToggle,
    ));
    app.keys("shift+f7");
    app.act(Action::CastSettings(CastSettingsCmd::SetHttp2(true)));
    app.act(Action::CastSettings(CastSettingsCmd::ViewOptions));
    let screen = app.screen();
    assert!(
        screen.contains("HTTP/2 needs https (ALPN h2) · this")
            && screen.contains("target is sent HTTP/1.1"),
        "{screen}"
    );
    insta::assert_snapshot!("cast_settings_h2_plain_http_120x40", screen);
}

#[test]
fn transmute_chain_by_mouse_and_backspace_drops_a_step() {
    let raw = "POST /f HTTP/1.1\r\nHost: a\r\n\r\nv=<x>";
    let mut app = lens_at(tab_of(raw), 120, 40);
    app.keys("shift+f7");
    let span = select(&mut app, b"<x>");
    let before = request_bytes(rc(&app));
    app.act(Action::CastSettings(CastSettingsCmd::Transmute));
    app.type_text("url-encode-all");
    click_text(&mut app, "URL encode (all characters)");
    app.keys("ctrl+u");
    app.type_text("hex-encode");
    app.keys("enter");
    let chain = |app: &App| match &rc(app).settings.dialog {
        Some(crate::tools::cast_settings::Dialog::Transmute(p)) => p.chain.len(),
        _ => 0,
    };
    assert_eq!(chain(&app), 2);
    app.keys("ctrl+u backspace");
    assert_eq!(
        chain(&app),
        1,
        "Backspace on an empty filter drops the last step"
    );
    click_text(&mut app, "[ Apply ]");
    only_span_changed(&before, &request_bytes(rc(&app)), span, b"%3C%78%3E");
}

#[test]
fn copy_decoded_copies_the_marked_layer() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    let mut c = cx();
    rc_mut(&mut app).handle(&Action::CastSettings(CastSettingsCmd::CopyDecoded), &mut c);
    let copied: Vec<String> = c
        .take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Copy { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(copied, vec!["<script>".to_owned()]);
}

/// The views switch by click on the rule and by `1`–`4` / `← →`; a click
/// on an overview row selects its span in the editor and keeps the view.
#[test]
fn views_and_rows_by_mouse_and_keys() {
    let mut app = lens_at(tab_of(SEARCH), 160, 45);
    click_text(&mut app, "Cast Settings");
    assert!(app.screen().contains("Query 2"), "{}", app.screen());
    click_text(&mut app, "sort = price");
    let sel = active_ui(rc(&app)).request.selected_bytes().to_vec();
    assert_eq!(sel, b"price");
    assert!(app.screen().contains("Query 2"), "the view stays");
    click_text(&mut app, " options ");
    assert!(app.screen().contains("HTTP version"), "{}", app.screen());
    app.keys("1");
    assert!(app.screen().contains("as sent"), "{}", app.screen());
    app.keys("right right right");
    assert!(
        app.screen().contains("Follow redirects"),
        "{}",
        app.screen()
    );
    // Down then Enter flips the option under the cursor.
    app.keys("down enter");
    assert_eq!(
        active(rc(&app)).options().follow_redirects,
        RedirectPolicy::Always
    );
    app.keys("up enter");
    assert_eq!(
        active(rc(&app)).options().protocol,
        ProtocolPreference::Http2
    );
    assert!(
        app.toast().contains("HTTP/2 needs https"),
        "{}",
        app.toast()
    );
    // The Points row runs insertion mode on the request.
    app.keys("2");
    let _ = View::Request;
}

/// The options view's chips by mouse; options persist with the tab and an
/// old Recast file without them still loads with the defaults.
#[test]
fn options_by_mouse_persist_and_old_files_load() {
    let mut app = lens_at(tab_of(SEARCH), 160, 45);
    click_text(&mut app, "Cast Settings");
    click_text(&mut app, " options ");
    insta::assert_snapshot!("cast_settings_options_160x45", app.screen());
    click_text(&mut app, "HTTP/2");
    assert_eq!(
        active(rc(&app)).options().protocol,
        ProtocolPreference::Http2
    );
    let (x, y) = app.find_text(" on  ");
    app.click(x + 1, y);
    assert_eq!(
        active(rc(&app)).options().follow_redirects,
        RedirectPolicy::Always
    );
    let json = match serde_json::to_string(rc(&app).set()) {
        Ok(j) => j,
        Err(e) => panic!("{e}"),
    };
    let back: RecastSet = match serde_json::from_str(&json) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let t = back
        .active()
        .map(|t| t.options().clone())
        .unwrap_or_default();
    assert_eq!(t.protocol, ProtocolPreference::Http2);
    assert_eq!(t.follow_redirects, RedirectPolicy::Always);
    // A tab saved before Q4 (no `options` at all) loads with the defaults:
    // redirects not followed, the request line's HTTP version.
    let mut value: serde_json::Value = match serde_json::from_str(&json) {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    };
    let mut stripped = 0;
    if let Some(tabs) = value
        .get_mut("tabs")
        .and_then(serde_json::Value::as_array_mut)
    {
        for t in tabs {
            if let Some(o) = t.as_object_mut() {
                stripped += usize::from(o.remove("options").is_some());
            }
        }
    }
    assert_eq!(stripped, 1, "{json}");
    let old: RecastSet = match serde_json::from_value(value) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let o = old
        .tabs()
        .first()
        .map(|t| t.options().clone())
        .unwrap_or_default();
    assert_eq!(o.follow_redirects, RedirectPolicy::Never);
    assert_eq!(o.protocol, ProtocolPreference::AsWritten);
}

#[test]
fn every_pane_control_is_an_action() {
    let mut app = lens_at(tab_of(SEARCH), 220, 60);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    for label in ["[ Edit decoded ]", "[ Transmute… ]", "[ Copy decoded ]"] {
        let (x, y) = app.find_text(label);
        assert!(
            matches!(app.hits().hit(x + 1, y), Some(HitTarget::Button(_))),
            "{label}"
        );
        assert!(app.hits().hover_at(x + 1, y).is_some(), "{label} lights");
    }
    for view in ["selection", "request", "response", "options"] {
        let (x, y) = app.find_text(&format!(" {view} "));
        assert!(
            matches!(app.hits().hit(x + 1, y), Some(HitTarget::Button(a)) if matches!(**a, Action::CastSettings(_))),
            "{view}"
        );
    }
}

// ---- layouts ----------------------------------------------------------------

#[test]
fn cast_settings_layouts() {
    for (w, h) in [(80, 24), (120, 40), (160, 45), (200, 60)] {
        let mut app = lens_at(tab_of(SEARCH), w, h);
        app.keys("shift+f7");
        select(&mut app, b"%3Cscript%3E");
        let screen = app.screen();
        assert!(
            screen.contains("Cast Settings") || screen.contains("Settings"),
            "{w}x{h}\n{screen}"
        );
        // All three buttons are on screen (the pane grows to fit them).
        for b in ["[ Edit decoded ]", "[ Transmute… ]", "[ Copy decoded ]"] {
            assert!(screen.contains(b), "{w}x{h}: {b}\n{screen}");
        }
        insta::assert_snapshot!(format!("cast_settings_{w}x{h}"), screen);
    }
    // 60×16: the pane is a deck with the response; its rule says so and
    // names the key that shows the response again.
    let mut app = lens_at(tab_of(SEARCH), 60, 16);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    app.keys("tab tab");
    let screen = app.screen();
    assert!(
        screen.contains("Cast Settings · response · Tab")
            || screen.contains("Settings · response · Tab"),
        "{screen}"
    );
    insta::assert_snapshot!("cast_settings_60x16_focused", screen);
}

/// §C.1: the response | Cast Settings split is a real gutter on the pane's
/// rule (drag, Resize panes, `[layout.recast]`), never under eight content
/// rows for the pane.
#[test]
fn the_settings_split_drags_persists_and_keeps_eight_rows() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    // The left bar hidden: Recast has the 120 cells to itself.
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::RailToggle,
    ));
    app.keys("shift+f7");
    let screen = app.screen();
    let rule = screen
        .lines()
        .position(|l| l.contains("─ Cast Settings "))
        .and_then(|y| u16::try_from(y).ok());
    let Some(y) = rule else {
        panic!("{screen}");
    };
    // A rule cell beside the view switch is the gutter.
    let x = 88;
    assert!(
        matches!(
            app.hits().hit(x, y),
            Some(HitTarget::PaneGutter { boundary: 1, .. })
        ),
        "{:?}",
        app.hits().hit(x, y)
    );
    app.drag((x, y), (x, y - 5));
    let pct = rc(&app).settings_split.value();
    assert!(pct.is_some_and(|p| p < 55), "the pane grew: {pct:?}");
    let moved = app.screen();
    let now = moved.lines().position(|l| l.contains("─ Cast Settings "));
    assert_eq!(now, Some(usize::from(y - 5)), "{moved}");
    // Persisted as a third number; read back.
    let (_, ratio) = rc(&app).resizable().split_persist();
    let Some(ratio) = ratio else {
        panic!("nothing to persist");
    };
    assert_eq!(ratio.len(), 3, "{ratio:?}");
    let mut fresh = tab_of(SEARCH);
    fresh.resizable_mut().apply_split(None, Some(&ratio));
    assert_eq!(fresh.settings_split.value(), pct);
    // Dragged far down, the pane keeps its rule and eight content rows.
    app.drag((x, y - 5), (x, 38));
    let screen = app.screen();
    let top = screen
        .lines()
        .position(|l| l.contains("─ Cast Settings "))
        .unwrap_or(0);
    let status = screen.lines().count() - 1;
    assert!(status - top > 8, "{screen}");
    // The layout rows themselves.
    assert_eq!(super::render::settings_rows(20, None, 10), 10);
    assert_eq!(super::render::settings_rows(20, Some(90), 0), 9);
    assert_eq!(super::render::settings_rows(20, Some(10), 0), 16);
}

#[test]
fn cast_settings_low_colour() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    app.keys("shift+f7");
    select(&mut app, b"%3Cscript%3E");
    app.keys("tab tab");
    insta::assert_snapshot!(
        "cast_settings_120x40_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    insta::assert_snapshot!(
        "cast_settings_120x40_none",
        app.styled_at(crate::theme::Depth::None)
    );
}

#[test]
fn from_182_cells_of_its_own_the_pane_is_a_third_column() {
    // 220 cells: the tab list (36 and its `│`) leaves Recast 183.
    let mut app = lens_at(tab_of(SEARCH), 220, 60);
    app.keys("shift+f7");
    let eds: Vec<(usize, u16, u16)> = app
        .hits()
        .notes_for(ToolId::Recast.index())
        .filter_map(|(slot, n)| match n {
            LayoutNote::Editor(v) => Some((slot, v.text.width, v.text.height)),
            LayoutNote::Area(_) => None,
        })
        .collect();
    assert!(eds.iter().all(|e| e.2 > 50), "full height: {eds:?}");
    let rule = app
        .screen()
        .lines()
        .nth(app.below_bar(3))
        .unwrap_or_default()
        .to_owned();
    assert!(rule.contains("─ Cast Settings "), "{rule}");
    assert_eq!(
        rule.matches('│').count(),
        3,
        "the tab list's, then three columns: {rule}"
    );
    // No column is squeezed by the list: each is at least 59 cells.
    let cols: Vec<usize> = rule.split('│').skip(1).map(|c| c.chars().count()).collect();
    assert!(cols.iter().all(|&w| w >= 59), "{cols:?}");
    // Under the threshold (218 with the tab list leaves 181) the pane
    // goes under the response; with the left bar hidden 182 cells already
    // qualify.
    let mut app = lens_at(tab_of(SEARCH), 218, 60);
    app.keys("shift+f7");
    assert!(!third_column(&app, true), "{}", app.screen());
    for (w, column) in [(182, true), (181, false)] {
        let mut app = lens_at(tab_of(SEARCH), w, 60);
        app.act(Action::Shell(
            crate::shell::quick_menu::ShellCmd::RailToggle,
        ))
        .settle();
        app.keys("shift+f7");
        assert_eq!(third_column(&app, false), column, "{w}\n{}", app.screen());
    }
}

/// PL: as a third column the panes are fixed thirds, so the request │
/// response separator is no gutter (a drag there saved a ratio not shown)
/// and the resize keys write nothing; under 182 cells the gutter is back.
#[test]
fn the_third_column_form_records_no_request_response_gutter() {
    let mut app = lens_at(tab_of(SEARCH), 220, 60);
    app.keys("shift+f7");
    assert!(third_column(&app, true), "{}", app.screen());
    let gutters: Vec<usize> = app
        .hits()
        .regions()
        .iter()
        .filter_map(|(_, t)| match t {
            HitTarget::PaneGutter { boundary, .. } => Some(*boundary),
            _ => None,
        })
        .collect();
    assert!(gutters.is_empty(), "{gutters:?}");
    let before = rc(&app).resizable().split_persist();
    app.act(Action::PaneGrow).settle();
    app.act(Action::SplitToggle).settle();
    assert_eq!(
        rc(&app).resizable().split_persist(),
        before,
        "nothing to save"
    );
    // Narrower, Cast Settings goes under the response: the gutter is back.
    let mut app = lens_at(tab_of(SEARCH), 160, 45);
    app.keys("shift+f7");
    assert!(
        app.hits()
            .regions()
            .iter()
            .any(|(_, t)| matches!(t, HitTarget::PaneGutter { boundary: 0, .. })),
        "{}",
        app.screen()
    );
}

/// Whether the Cast Settings rule is a third column: two `│` inside the
/// Recast area, after the rail's own when the rail is drawn.
fn third_column(app: &App, rail: bool) -> bool {
    let rule = app
        .screen()
        .lines()
        .nth(app.below_bar(3))
        .unwrap_or_default()
        .to_owned();
    rule.contains("─ Cast Settings ") && rule.matches('│').count() == 2 + usize::from(rail)
}

// ---- follow redirect --------------------------------------------------------

/// A local origin: `/start` → `302 Location: <to>`, anything else `200`.
async fn redirect_origin(to: &'static str) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let addr = match listener.local_addr() {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    };
    let conns = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&conns);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(buf.get(..n).unwrap_or_default()),
                    }
                }
                let resp = if got.starts_with(b"GET /start ") {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
                };
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    (addr, conns)
}

fn start_tab(r: &mut Recast, port: u16) {
    send_to(r, "/start", port);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_a_3xx_offers_follow_redirect_one_hop_per_click() {
    let (addr, conns) = redirect_origin("/next").await;
    let (mut r, mut rx) = wired();
    start_tab(&mut r, addr.port());
    r.handle(&Action::CastRequest, &mut cx());
    settle(&mut r, &mut rx).await;
    assert_eq!(active(&r).history().len(), 1);
    assert!(
        super::settings::follow_offered(active(&r)),
        "off: the click is offered"
    );
    let buttons = super::bar::buttons(&r, true, None, None, true);
    assert!(buttons
        .iter()
        .any(|b| b.action == Action::RecastFollowRedirect));
    r.handle(&Action::RecastFollowRedirect, &mut cx());
    settle(&mut r, &mut rx).await;
    let tab = active(&r);
    assert_eq!(tab.history().len(), 2, "a new attempt");
    let hop = &tab.history()[1];
    assert!(
        hop.request.as_bytes().starts_with(b"GET /next "),
        "{:?}",
        hop.request
    );
    assert_eq!(
        hop.response.as_ref().and_then(HttpMessage::status_code),
        Some(200)
    );
    assert!(hop.redirects.is_empty(), "one hop only");
    assert_eq!(tab.view(), HistoryView::Entry(1));
    // F-KC-12 (ux-loop iter 2): the item names the request shown now.
    assert_eq!(super::shown_title(tab), "GET /next");
    assert_eq!(conns.load(Ordering::SeqCst), 2);
    // The 200 is not a redirect: nothing more to follow, nothing sent.
    let mut c = cx();
    r.handle(&Action::RecastFollowRedirect, &mut c);
    assert!(toasts(&c.take_requests())
        .iter()
        .any(|t| t.contains("Nothing to follow")));
    assert_eq!(conns.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_out_of_scope_hop_is_refused_with_nothing_sent() {
    let (addr, conns) = redirect_origin("http://elsewhere.invalid/x").await;
    let (mut r, mut rx) = wired();
    let rule = match hexe_core::scope::ScopeRule::host("127.0.0.1") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    start_tab(&mut r, addr.port());
    r.handle(&Action::CastRequest, &mut cx());
    settle(&mut r, &mut rx).await;
    assert_eq!(conns.load(Ordering::SeqCst), 1);
    let mut c = cx();
    r.handle(&Action::RecastFollowRedirect, &mut c);
    let said = toasts(&c.take_requests());
    assert!(said.iter().any(|t| t.contains("out of scope")), "{said:?}");
    assert!(!active(&r).is_sending(), "nothing in flight");
    assert_eq!(active(&r).history().len(), 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(conns.load(Ordering::SeqCst), 1, "zero requests sent");
}

/// QA-1849: a hop to an internal address (here the cloud metadata one)
/// asks first, naming it, `[ Cancel ]` the default; nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hop_to_an_internal_address_asks_first_naming_it() {
    let (addr, conns) = redirect_origin("http://169.254.169.254/latest/meta-data/").await;
    let (mut r, mut rx) = wired();
    start_tab(&mut r, addr.port());
    r.handle(&Action::CastRequest, &mut cx());
    settle(&mut r, &mut rx).await;
    let mut c = cx();
    r.handle(&Action::RecastFollowRedirect, &mut c);
    let asked = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(d) = asked else {
        panic!("no confirm");
    };
    assert_eq!(d.title, "Follow redirect?");
    assert_eq!(
        d.message[0],
        "http://169.254.169.254 is link-local or cloud metadata"
    );
    assert_eq!(d.selected, crate::dialog::Button::Cancel, "Cancel default");
    assert!(!active(&r).is_sending());
    // Cancel: nothing.
    r.on_dialog(d.id, false, &mut cx());
    assert!(!active(&r).is_sending());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(conns.load(Ordering::SeqCst), 1, "only the first cast");
    // Through the app: the 3xx offers [ Follow redirect ] (the bar and the
    // response view's Redirect row) and the confirm. The origin's port is
    // random: masked so the snapshots are stable.
    // The port and the loopback timing vary: masked so the snapshots are
    // stable (`… · 0 ms` → `… · N ms`, digits only before ` ms`).
    let port = addr.port().to_string();
    let mask = |s: String| {
        let s = s.replace(&port, "PORT_");
        let mut out = String::with_capacity(s.len());
        let mut digits = String::new();
        let mut rest = s.as_str();
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            if !digits.is_empty() {
                let ms = c == ' ' && rest.starts_with("ms");
                out.push_str(if ms { "N" } else { &digits });
                digits.clear();
            }
            out.push(c);
        }
        out.push_str(&digits);
        out
    };
    let mut app = lens_at(r, 120, 40);
    app.keys("shift+f7");
    app.act(Action::CastSettings(CastSettingsCmd::ViewResponse));
    let screen = app.screen();
    assert!(screen.contains("[ Follow redirect ]"), "{screen}");
    insta::assert_snapshot!("cast_settings_follow_redirect_120x40", mask(screen));
    app.act(Action::RecastFollowRedirect);
    insta::assert_snapshot!("recast_follow_redirect_confirm_120x40", mask(app.screen()));
    insta::assert_snapshot!(
        "recast_follow_redirect_confirm_120x40_none",
        mask(app.styled_at(crate::theme::Depth::None))
    );
}

/// QA-1849: with follow redirects on, a hop to another host is held, not
/// followed; the attempt says why and `[ Follow redirect ]` asks first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_a_hop_to_another_host_is_held() {
    let (addr, conns) = redirect_origin("http://elsewhere.invalid/x").await;
    let (mut r, mut rx) = wired();
    start_tab(&mut r, addr.port());
    r.handle(
        &Action::CastSettings(CastSettingsCmd::SetFollow(true)),
        &mut cx(),
    );
    r.handle(&Action::CastRequest, &mut cx());
    settle(&mut r, &mut rx).await;
    let tab = active(&r);
    assert!(tab.history()[0].redirects.is_empty(), "held");
    assert_eq!(
        tab.history()[0].redirect_held.as_deref(),
        Some("http://elsewhere.invalid is another host")
    );
    assert!(super::settings::follow_offered(tab), "Follow asks first");
    assert_eq!(conns.load(Ordering::SeqCst), 1);
    let mut c = cx();
    r.handle(&Action::RecastFollowRedirect, &mut c);
    assert!(c
        .take_requests()
        .iter()
        .any(|q| matches!(q, AppRequest::Confirm(d) if d.title == "Follow redirect?")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_redirects_are_followed_directly() {
    let (addr, conns) = redirect_origin("/next").await;
    let (mut r, mut rx) = wired();
    start_tab(&mut r, addr.port());
    r.handle(
        &Action::CastSettings(CastSettingsCmd::SetFollow(true)),
        &mut cx(),
    );
    r.handle(&Action::CastRequest, &mut cx());
    settle(&mut r, &mut rx).await;
    let tab = active(&r);
    assert_eq!(tab.history().len(), 1, "one attempt");
    assert_eq!(tab.history()[0].redirects.len(), 1, "followed directly");
    assert!(!super::settings::follow_offered(tab));
    assert_eq!(conns.load(Ordering::SeqCst), 2);
}

/// F-KC-09 (ux-loop iter 2): a refused `e` (nothing to decode) changes
/// nothing: the pane keeps focus, and the next letter is a Cast Settings
/// key, never text typed over the request's selection.
#[test]
fn a_refused_edit_decoded_keeps_focus_and_bytes() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let mut app = lens_at(tab_of(SEARCH), w, h);
        app.keys("shift+f7");
        let before = request_bytes(rc(&app));
        select(&mut app, b"GET");
        for _ in 0..6 {
            if rc(&app).settings.focused {
                break;
            }
            app.keys("tab");
        }
        assert!(rc(&app).settings.focused, "{w}x{h}");
        let open = rc(&app).settings.open;
        app.keys("e");
        assert!(rc(&app).settings.dialog.is_none(), "{w}x{h}: refused");
        assert!(
            rc(&app).settings.focused,
            "{w}x{h}: focus stays\n{}",
            app.screen()
        );
        assert_eq!(rc(&app).settings.open, open, "{w}x{h}");
        app.keys("t");
        app.keys("escape");
        app.keys("escape");
        assert_eq!(request_bytes(rc(&app)), before, "{w}x{h}: bytes unchanged");
    }
}

/// F-KC-09 by palette with the pane closed: the refusal does not open
/// the pane or move focus.
#[test]
fn a_refused_edit_decoded_from_the_palette_opens_nothing() {
    let mut app = lens_at(tab_of(SEARCH), 120, 40);
    let before = request_bytes(rc(&app));
    select(&mut app, b"GET");
    assert!(!rc(&app).settings.open);
    app.act(Action::CastSettings(CastSettingsCmd::EditDecoded));
    assert!(!rc(&app).settings.open, "a refusal opens nothing");
    assert!(rc(&app).settings.dialog.is_none());
    assert_eq!(request_bytes(rc(&app)), before);
}
