//! Shell chrome and the Traffic lens: the list empty and populated, the
//! peek, the opened exchange, the filter, the status line's states, the
//! rail, too small, and hostile traffic.

use hexe_core::history::{HistorySummary, MimeKind};

use super::fake::{self, History};
use super::{sc, sc_at, skip, Scenario, Skipped};
use crate::action::{Action, ViewCmd};
use crate::app::AppState;
use crate::shell::lens::{Lens, LensView};
use crate::testkit::{notices, App};
use crate::tools::proxy::actions::{FilterToggle, HistoryAction};
use crate::tools::proxy::Proxy;

/// Replaces the app with one over `s` at the same size, lens shell.
pub fn use_state(app: &mut App, s: AppState) {
    let (w, h) = app.size();
    *app = App::with_state(s, w, h);
    app.lens();
}

/// Shows the Traffic list over `h`, the Proxy built by `build` (called
/// twice: once to lay the list out, once more laid out, so the facets
/// the drawn lens list asks for are answered, as the engine would).
pub fn show(app: &mut App, h: &History, build: impl Fn(&History) -> Proxy) {
    app.state.proxy.history = Some(h.len());
    app.install(Box::new(build(h)));
    app.act(LensView::Proxy.action());
    app.settle();
    h.set_layout(app.hits().clone());
    app.install(Box::new(build(h)));
    app.settle();
}

/// The Proxy over `h` with row `sel` selected.
pub fn selected(h: &History, sel: usize) -> Proxy {
    let mut p = h.proxy();
    h.select(&mut p, sel);
    p
}

/// Traffic over the shop session, `POST /api/v1/cart` selected.
pub fn traffic(app: &mut App) {
    let h = History::new(fake::shop_rows());
    show(app, &h, |h| selected(h, 10));
    app.notice(notices::running("127.0.0.1:8080"));
}

/// Traffic with the hide list turned off (playtest B8): every row, the
/// `assets` chip idle.
fn assets_off(app: &mut App) {
    let h = History::new(fake::shop_rows());
    show(app, &h, |h| {
        let mut p = h.proxy();
        h.act(
            &mut p,
            Action::History(HistoryAction::Filter(FilterToggle::HideList)),
        );
        h.select(&mut p, 10);
        p
    });
    app.notice(notices::running("127.0.0.1:8080"));
}

fn empty(app: &mut App) {
    app.notice(notices::running("127.0.0.1:8080"));
    app.act(LensView::Proxy.action());
}

fn peek(app: &mut App) {
    traffic(app);
    app.act(Action::View(ViewCmd::Peek));
}

fn exchange(app: &mut App) {
    traffic(app);
    app.act(Action::Confirm);
}

/// The opened exchange with the focused message's bottom bar open on a
/// query (F5; read-only: find only).
fn find_open(app: &mut App) {
    exchange(app);
    app.act(Action::Find(crate::action::FindCmd::Open));
    app.paste("HTTP");
}

/// The held message with find and replace open: a regex with a group and
/// its replacement (F5; editable: two rows).
fn held_find(app: &mut App) {
    held(app);
    app.act(Action::Find(crate::action::FindCmd::Open));
    app.act(Action::FindPick(crate::action::FindPick::Mode(
        hexe_core::find::Mode::Regex,
    )));
    app.paste(r"(\w+)/1\.1");
    app.act(Action::Find(crate::action::FindCmd::ReplaceField));
    app.paste("${1}/1.0");
}

fn brief(app: &mut App) {
    traffic(app);
    app.act(Action::View(ViewCmd::Peek));
    app.act(Action::View(ViewCmd::Brief));
}

fn filter_open(app: &mut App) {
    let h = History::new(fake::shop_rows());
    show(app, &h, |h| {
        let mut p = selected(h, 0);
        h.act(&mut p, Action::Search);
        h.type_text(&mut p, "api/v1");
        p
    });
}

fn filter_applied(app: &mut App) {
    let h = History::new(fake::shop_rows());
    show(app, &h, |h| {
        let mut p = selected(h, 0);
        h.act(&mut p, Action::Search);
        h.type_text(&mut p, "api/v1");
        h.enter(&mut p);
        p
    });
}

fn filter_nomatch(app: &mut App) {
    let h = History::new(fake::shop_rows());
    show(app, &h, |h| {
        let mut p = selected(h, 0);
        h.act(&mut p, Action::Search);
        h.type_text(&mut p, "nothing-matches");
        h.enter(&mut p);
        p
    });
}

fn stopped(app: &mut App) {
    traffic(app);
    app.notice(notices::stopped(
        "127.0.0.1:8080",
        "address already in use (os error 98)",
    ));
}

fn intercept_on(app: &mut App) {
    traffic(app);
    app.notice(notices::intercept(true, 2));
}

fn too_small(app: &mut App) {
    traffic(app);
}

fn all_logger(app: &mut App) {
    use_state(app, crate::tools::logger::tests::one_selected_state());
    app.act(LensView::All.action());
}

fn sockets(app: &mut App) {
    use_state(app, crate::tools::proxy::websockets_tests::shown_state());
    app.act(LensView::Sockets.action());
}

fn sockets_empty(app: &mut App) {
    app.act(LensView::Sockets.action());
}

fn held(app: &mut App) {
    use_state(
        app,
        crate::tools::proxy::intercept_tests::held_response_state(
            "{\"id\":42,\"name\":\"Alice\",\"role\":\"user\"}",
        ),
    );
    app.act(Lens::Held.go_action());
}

/// One of the view's own states (kinds, an edit, a response with its
/// request, a kept edit, the chooser, hostile rows).
fn held_state(app: &mut App, name: &str) {
    use_state(
        app,
        crate::tools::proxy::intercept_tests::held_capture_state(name),
    );
    app.act(Lens::Held.go_action());
}

fn held_empty(app: &mut App) {
    app.notice(notices::intercept(true, 0));
    app.act(Lens::Held.go_action());
}

// ---- hostile ------------------------------------------------------------------

fn long_url_rows() -> Vec<HistorySummary> {
    let mut rows = fake::shop_rows();
    let long = format!(
        "/search?q={}&sort=name&redirect=https%3A%2F%2Fevil.example%2F{}",
        "A".repeat(600),
        "%E2%80%AE".repeat(40)
    );
    rows[5].url = long.clone();
    rows[5].request_len = long.len() as u64 + 200;
    rows
}

fn long_url(app: &mut App) {
    let h = History::new(long_url_rows());
    show(app, &h, |h| selected(h, 5));
}

fn non_utf8(app: &mut App) {
    let mut rows = fake::shop_rows();
    rows[6].mime = Some(MimeKind::Binary);
    let mut req = b"POST /upload?name=\xff\xfe\x00 HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nX-Bidi: \xe2\x80\xaeevil\xe2\x80\xac\r\nContent-Length: 12\r\n\r\n".to_vec();
    req.extend_from_slice(b"\x00\x01\x02\xff\xfe\xfd\x1b[31m\x07\x9b");
    let mut resp =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 16\r\n\r\n"
            .to_vec();
    resp.extend((0u8..16).map(|b| b.wrapping_mul(37).wrapping_add(128)));
    let h = History::new(rows).body(7, req, Some(resp));
    show(app, &h, |h| selected(h, 6));
    app.act(Action::Confirm);
}

fn many_rows(app: &mut App) {
    let base = fake::shop_rows();
    let rows: Vec<HistorySummary> = (0..50_000i64)
        .map(|i| {
            let mut r = base[(i as usize) % base.len()].clone();
            r.id = hexe_core::history::HistoryId(i + 1);
            r.comment = None;
            r.highlight = None;
            r
        })
        .collect();
    let h = History::new(rows);
    show(app, &h, |h| {
        let mut p = h.proxy();
        // The newest end, which is the top (newest first, playtest B3).
        h.act(&mut p, Action::ScrollTop);
        p
    });
}

fn failed_row(app: &mut App) {
    let mut rows = fake::shop_rows();
    let mut r = fake::row(21, "GET", "/api/v1/slow", None, 0, MimeKind::Empty);
    r.error = Some("upstream connect failed: Connection refused (os error 111)".into());
    rows.push(r);
    let h = History::new(rows);
    show(app, &h, |h| selected(h, 20));
}

/// A project opened again with all three kinds of waiting things.
fn waiting(app: &mut App) {
    traffic(app);
    app.state.waiting.counts = crate::shell::waiting::sample();
}

fn messages_open(app: &mut App) {
    traffic(app);
    for text in [
        "Cannot save the project: disk full",
        "Extension notes stopped: it took too long",
        "Oracle unreachable · retrying",
    ] {
        app.state.toast(text, crate::toast::ToastLevel::Error);
    }
    app.act(Action::Messages(crate::messages::MessagesCmd::Show));
}

const SMALL: &[(u16, u16)] = &[(50, 14), (60, 16)];

pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc("traffic", "empty", "traffic-proxy", empty),
        sc(
            "traffic",
            "populated",
            "traffic-proxy, shell-rail, shell-status-bar",
            traffic,
        ),
        sc("traffic", "assets-off", "traffic-proxy", assets_off),
        sc("traffic", "peek-open", "traffic-peek", peek),
        sc("traffic", "peek-brief", "view-brief", brief),
        sc("traffic", "exchange-open", "traffic-exchange", exchange),
        sc("traffic", "find-open", "message-bottom-bar", find_open),
        sc("traffic", "filter-typing", "traffic-filter", filter_open),
        sc(
            "traffic",
            "filter-applied",
            "traffic-filter",
            filter_applied,
        ),
        sc(
            "traffic",
            "filter-nomatch",
            "traffic-filter",
            filter_nomatch,
        ),
        sc("traffic", "proxy-stopped", "shell-status-bar", stopped),
        sc("traffic", "intercept-on", "shell-status-bar", intercept_on),
        sc_at("traffic", "too-small", "shell-too-small", too_small, SMALL),
        sc("traffic", "all-logger", "traffic-all", all_logger),
        sc("traffic", "sockets", "traffic-sockets", sockets),
        sc("traffic", "sockets-empty", "traffic-sockets", sockets_empty),
        sc("held", "parked-response", "held", held),
        sc("held", "find-replace", "message-bottom-bar", held_find),
        sc("held", "empty", "held", held_empty),
        sc("held", "kinds", "held", |a| held_state(a, "kinds")),
        sc("held", "edited", "held", |a| held_state(a, "edited")),
        sc("held", "answers", "held", |a| held_state(a, "answers")),
        sc("held", "gave-up", "held", |a| held_state(a, "gave-up")),
        sc("held", "let-pass", "held", |a| held_state(a, "let-pass")),
        sc("held", "chooser", "held", |a| held_state(a, "chooser")),
        sc("held", "hostile", "held", |a| held_state(a, "hostile")),
        sc("traffic", "long-url", "hostile: long URL", long_url),
        sc("traffic", "non-utf8", "hostile: non-UTF-8 body", non_utf8),
        sc("traffic", "many-rows", "hostile: 50k rows", many_rows),
        sc("traffic", "failed-row", "hostile: failed send", failed_row),
        sc("traffic", "waiting", "no-dashboard", waiting),
        sc("traffic", "messages", "no-dashboard", messages_open),
    ]
}

pub fn skipped() -> Vec<Skipped> {
    vec![
        skip(
            "shell",
            "hover",
            "shell-hover",
            "the hover highlight shows in the .ansi of any capture with a pointer; no dedicated state",
        ),
        skip(
            "external-editor",
            "running",
            "external-editor",
            "hexe draws nothing while $EDITOR runs",
        ),
    ]
}
