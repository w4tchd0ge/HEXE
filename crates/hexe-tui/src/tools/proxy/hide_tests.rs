//! Playtest B8: the Proxy history's hide list. A fresh view hides images
//! (SVG included), media, CSS, fonts and source maps and keeps scripts,
//! HTML and JSON; `[proxy] history_hide` changes the list; the `assets`
//! chip (`hide:assets` in the classic shell) turns it off and on for the
//! session by key and by mouse; the count stays honest; the Logger and the
//! explicit `static` toggle are as they were.

use std::sync::Arc;

use hexe_core::history::{HideClass, HideSet};

use super::*;

fn config(text: &str) -> Arc<crate::config::Config> {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => Arc::new(c),
        Err(e) => panic!("{e}"),
    }
}

/// One row per class, plus the ones that must stay.
fn asset_rows() -> Vec<HistorySummary> {
    let data: [(&str, Option<MimeKind>, Option<&str>); 12] = [
        ("/", Some(MimeKind::Html), Some("text/html")),
        ("/api/v1/me", Some(MimeKind::Json), Some("application/json")),
        (
            "/static/app.js",
            Some(MimeKind::Script),
            Some("text/javascript"),
        ),
        ("/img/hero.png", Some(MimeKind::Image), Some("image/png")),
        // SVG is XML by kind; its media type makes it an image.
        ("/img/logo.svg", Some(MimeKind::Xml), Some("image/svg+xml")),
        ("/static/site.css", Some(MimeKind::Css), Some("text/css")),
        ("/fonts/a.woff2", Some(MimeKind::Font), Some("font/woff2")),
        ("/media/intro.mp4", Some(MimeKind::Media), Some("video/mp4")),
        ("/media/ding.ogg", Some(MimeKind::Media), Some("audio/ogg")),
        // A source map is JSON by kind; its path makes it a map.
        (
            "/static/app.js.map?v=7",
            Some(MimeKind::Json),
            Some("application/json"),
        ),
        // `.map` in the query only: not a map.
        (
            "/search?file=a.map",
            Some(MimeKind::Html),
            Some("text/html"),
        ),
        // No response: never hidden.
        ("/img/slow.png", None, None),
    ];
    data.iter()
        .enumerate()
        .map(|(i, (url, mime, media))| {
            let mut r = row(i as i64 + 1);
            r.url = (*url).into();
            r.status = mime.map(|_| 200);
            r.mime = *mime;
            r.media_type = media.map(str::to_owned);
            r.title = None;
            r
        })
        .collect()
}

/// A Proxy history as it opens under `text` (config.toml), over `all`.
fn fresh(text: &str, all: &[HistorySummary], fake: &Fake) -> Proxy {
    let mut p = Proxy::default();
    p.config_applied(&config(text), &mut ToolCx::default());
    load(p, all, fake)
}

fn shown(p: &Proxy) -> Vec<i64> {
    let mut ids: Vec<i64> = p.table.cached_rows().map(|r| r.id.0).collect();
    ids.sort_unstable();
    ids
}

const KEPT: [i64; 5] = [1, 2, 3, 11, 12];

/// The default: exactly the list is hidden, scripts / HTML / JSON and the
/// unanswered request stay, and the count says how many of how many.
#[test]
fn a_fresh_view_hides_the_default_list_and_keeps_scripts() {
    // ST0.b: classic-only, delete with the classic shell (the classic bar's half; the lens line is the_lens_line_shows_the_chip_and_the_count)
    let all = asset_rows();
    let fake = Fake::default();
    let p = fresh("", &all, &fake);
    let f = &p.table.filter;
    assert_eq!(f.hide, HideSet::DEFAULT);
    assert!(f.hides() && f.is_active() && !f.narrowed_by_hand());
    assert!(!f.hide_static, "the static toggle is not what hides them");
    assert_eq!(shown(&p), KEPT);
    assert_eq!((p.table.matched(), p.table.total()), (Some(5), Some(12)));

    // Classic: the chip is on and the title names the classes.
    let mut state = crate::testkit::classic_state(state_with(p));
    let (screen, _) = draw(&mut state, 100, 30);
    assert!(
        screen.contains("HTTP history · 5 of 12 · hiding images, media, CSS, fonts, source maps"),
        "{screen}"
    );
    assert!(screen.contains("5xx  hide:assets hide:static"), "{screen}");
    assert!(!screen.contains("clear"), "the chip is its own off switch");
    assert!(screen.contains("app.js") && !screen.contains("app.js.map"));
    assert!(!screen.contains("site.css") && !screen.contains("logo.svg"));
    // No snapshot of the classic bar (it is going away; the lens line has
    // one below).
}

/// The lens shell: the `assets` chip on the context line, the honest count.
#[test]
fn the_lens_line_shows_the_chip_and_the_count() {
    let all = asset_rows();
    let fake = Fake::default();
    let p = fresh("", &all, &fake);
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    let screen = app.screen();
    let line = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(line.contains("● assets"), "{line}");
    assert!(line.contains("5 of 12"), "{line}");
    assert!(
        !line.contains("clear"),
        "the chip is its own off switch: {line}"
    );
    insta::assert_snapshot!("lens_hide_list_80x24", screen);
}

/// `[proxy] history_hide`: another list, and the empty one.
#[test]
fn the_config_list_replaces_the_default() {
    // ST0.b: classic-only, delete with the classic shell (the classic history title)
    let all = asset_rows();
    let fake = Fake::default();
    let p = fresh("[proxy]\nhistory_hide = [\"script\"]\n", &all, &fake);
    assert_eq!(p.table.filter.hide, HideSet::of([HideClass::Script]));
    assert_eq!(shown(&p), [1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12]);

    // Empty: nothing hidden, no chip, not a filter.
    let fake = Fake::default();
    let p = fresh("[proxy]\nhistory_hide = []\n", &all, &fake);
    assert!(p.table.filter.hide.is_empty() && !p.table.filter.is_active());
    assert_eq!(shown(&p).len(), 12);
    let mut state = state_with(p);
    let (lens, _) = draw(&mut state, 100, 30);
    assert!(!lens.contains("assets"), "no chip: {lens}");
    let mut state = crate::testkit::classic_state(state);
    let (screen, _) = draw(&mut state, 100, 30);
    assert!(!screen.contains("assets"), "{screen}");
    assert!(screen.contains("HTTP history · 12 "), "{screen}");

    // An unknown class is an error that names the choices.
    let err = crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some("[proxy]\nhistory_hide = [\"images\"]\n".to_owned()),
            keymap: None,
            theme: None,
        },
    )
    .map(|_| ())
    .unwrap_err()
    .to_string();
    assert!(err.contains("unknown class \"images\""), "{err}");
    assert!(err.contains("sourcemap"), "{err}");
}

/// A reload: a changed list is applied at once (and asks again); the same
/// list leaves the session's toggle alone.
#[test]
fn a_changed_list_applies_and_the_same_list_keeps_the_toggle() {
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::HideList)),
    );
    serve(&mut p, &fake, &all);
    assert!(!p.table.filter.hides());
    // The same list (any other key changed): still off.
    p.config_applied(&config("[mouse]\nhover = false\n"), &mut ToolCx::default());
    assert!(!p.table.filter.hides());
    assert!(fake.take().is_empty(), "nothing asked again");
    // Another list: applied.
    let mut f = p.table.filter.clone();
    assert!(f.set_hide_list(HideSet::of([HideClass::Css])));
    assert!(f.hides());
    // Emptied while applied: the rows change; emptied while off: they do not.
    assert!(f.set_hide_list(HideSet::NONE));
    let mut off = p.table.filter.clone();
    assert!(!off.set_hide_list(HideSet::NONE));
}

/// By key (the action, as the palette or a bound key runs it): off shows
/// every row, on hides them again; `clear` turns it off with the rest and
/// the chip stays to turn it back on.
#[test]
fn the_action_turns_the_list_off_and_on_for_the_session() {
    // ST0.b: classic-only, delete with the classic shell (the classic chip and title)
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    let toggle = Action::History(HistoryAction::Filter(FilterToggle::HideList));
    assert_eq!(toggle.id(), "history.filter.hide_list");

    let mut cx = ToolCx::default();
    p.handle_with(&toggle, Some(&fake), &mut cx);
    serve(&mut p, &fake, &all);
    assert_eq!(shown(&p).len(), 12, "everything is back");
    assert!(!p.table.filter.is_active());
    assert_eq!(p.table.matched(), Some(12));

    p.handle_with(&toggle, Some(&fake), &mut cx);
    serve(&mut p, &fake, &all);
    assert_eq!(shown(&p), KEPT);

    // It composes with the text filter …
    p.table.set_text("/static", Instant::now());
    p.table.flush_text(Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(shown(&p), [3]);
    // … and `clear` shows every row; the list is kept for the chip.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Clear)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(shown(&p).len(), 12);
    assert_eq!(p.table.filter.hide, HideSet::DEFAULT);
    let mut state = state_with(p);
    let (lens, _) = draw(&mut state, 100, 30);
    let line = lens.lines().nth(1).unwrap_or_default();
    assert!(
        line.contains("assets") && !line.contains("● assets"),
        "{lens}"
    );
    let mut state = crate::testkit::classic_state(state);
    let (screen, _) = draw(&mut state, 100, 30);
    assert!(screen.contains("hide:assets"), "{screen}");
    assert!(!screen.contains("hiding"), "{screen}");
}

/// The toast says which classes came or went (the chip is one word).
#[test]
fn the_toggle_says_what_it_shows_or_hides() {
    let all = asset_rows();
    let fake = Fake::default();
    let p = fresh("", &all, &fake);
    let mut app = App::with_state(state_with(p), 100, 30);
    app.classic();
    let toggle = Action::History(HistoryAction::Filter(FilterToggle::HideList));
    app.act(toggle.clone()).settle();
    assert_eq!(
        app.toast(),
        "Showing images, media, CSS, fonts, source maps"
    );
    app.act(toggle).settle();
    assert_eq!(app.toast(), "Hiding images, media, CSS, fonts, source maps");
}

/// By mouse, in both shells: a click on the chip runs the same action.
#[test]
fn a_click_on_the_chip_toggles_the_list() {
    let all = asset_rows();
    let toggle = Action::History(HistoryAction::Filter(FilterToggle::HideList));
    for (lens, label) in [(false, "hide:assets"), (true, " assets")] {
        let fake = Fake::default();
        let p = fresh("", &all, &fake);
        let mut app = App::with_state(state_with(p), 100, 30);
        if lens {
            app.lens();
        } else {
            app.classic();
        }
        let (x, y) = app.find_text(label);
        assert_eq!(
            app.hits().hit(x + 2, y),
            Some(&HitTarget::Button(Box::new(toggle.clone()))),
            "{label}"
        );
        app.click(x + 2, y).settle();
        assert!(app.toast().starts_with("Showing images"), "{}", app.toast());
        let (x, y) = app.find_text(label);
        app.click(x + 2, y).settle();
        assert!(app.toast().starts_with("Hiding images"), "{}", app.toast());
    }
}

/// Nothing recorded yet: the onboarding empty state, not "hidden by the
/// filter", though the hide list is on.
#[test]
fn an_empty_history_still_shows_the_empty_state() {
    let fake = Fake::default();
    let p = fresh("", &[], &fake);
    assert!(p.table.filter.is_active());
    let mut state = state_with(p);
    state.proxy.history = Some(0);
    let (screen, _) = draw(&mut state, 100, 30);
    assert!(!screen.contains("No matching items"), "{screen}");
    assert!(!screen.contains("hidden by the filter"), "{screen}");
}

/// Every row hidden: the empty lines name the list and the way out.
#[test]
fn only_assets_says_what_is_hidden() {
    let all: Vec<HistorySummary> = asset_rows()
        .into_iter()
        .filter(|r| HideSet::DEFAULT.hides(r))
        .collect();
    assert_eq!(all.len(), 7);
    let fake = Fake::default();
    let p = fresh("", &all, &fake);
    let mut state = state_with(p);
    let (screen, _) = draw(&mut state, 100, 30);
    assert!(screen.contains("7 items hidden by the filter"), "{screen}");
    assert!(
        screen.contains("assets hidden: images, media, CSS, fonts, source maps"),
        "{screen}"
    );
}

/// A bare filter (the Logger's) and the `static` toggle are as they were;
/// the Logger itself is checked in its own tests.
#[test]
fn a_bare_filter_and_the_static_toggle_are_unchanged() {
    let f = super::super::filter::HistoryFilter::default();
    assert!(f.hide.is_empty() && !f.hides() && !f.is_active());
    // In a view without a list the toggle does nothing.
    let mut f = f;
    f.toggle(FilterToggle::HideList);
    assert!(!f.hides() && !f.is_active());
    // `static` still hides scripts too, list or no list.
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::HideStatic)),
    );
    serve(&mut p, &fake, &all);
    // (The fake engine does not apply `exclude_mime`; the query says it.)
    let q = {
        let mut q = HistoryQuery::default();
        p.table.filter.apply(&mut q);
        q
    };
    assert_eq!(
        q.exclude_mime,
        vec![
            MimeKind::Image,
            MimeKind::Font,
            MimeKind::Css,
            MimeKind::Script,
            MimeKind::Media
        ]
    );
    assert_eq!(q.hide, HideSet::DEFAULT);
}

/// A row of `kind` at `id`; `None` is a request still waiting (CQ-5).
fn live_row(id: i64, url: &str, kind: Option<MimeKind>) -> HistorySummary {
    let mut r = row(id);
    r.url = url.into();
    r.mime = kind;
    r.media_type = None;
    r.title = None;
    if kind.is_none() {
        r.status = None;
        r.outcome = HistoryOutcome::Pending;
    }
    r
}

/// QA-2902: the hide list alone keeps the exact, in-memory path for live
/// rows (no shell involved: the table's own bookkeeping). A new row is
/// tested against the list from its summary; no count and no page is asked
/// per row, and the counts stay exact. Only a row whose response the list
/// hides (it was listed while it waited) needs the store, and a burst of
/// those shares one debounced count.
#[test]
fn live_rows_under_the_default_list_ask_for_no_recount() {
    let mut all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    assert_eq!((p.table.matched(), p.table.total()), (Some(5), Some(12)));
    let t0 = Instant::now();
    // 30 rows: shown ones, hidden ones, and requests still waiting.
    for id in 13..=42 {
        let r = match id % 3 {
            0 => live_row(id, "/page", Some(MimeKind::Html)),
            1 => live_row(id, "/static/a.css", Some(MimeKind::Css)),
            _ => live_row(id, "/later", None),
        };
        all.push(r.clone());
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(r),
                total: all.len() as u64,
            },
            Some(&fake),
            t0,
        );
    }
    let calls = fake.take();
    assert_eq!(Fake::counts(&calls), 0, "no recount per row: {calls:?}");
    assert!(Fake::queries(&calls).is_empty(), "no page per row");
    // 10 pages and 10 waiting rows joined the 5; the 10 stylesheets did not.
    assert_eq!((p.table.matched(), p.table.total()), (Some(25), Some(42)));
    assert!(shown(&p).contains(&42) && !shown(&p).contains(&13));

    let update = |p: &mut Proxy, all: &mut Vec<HistorySummary>, r: HistorySummary| {
        if let Some(slot) = all.iter_mut().find(|x| x.id == r.id) {
            *slot = r.clone();
        }
        p.on_notice(
            &EngineNotice::HistoryUpdated {
                summary: Box::new(r),
            },
            Some(&fake),
            t0,
        );
    };
    // A waiting row answered with something the list keeps: in place.
    for id in [14, 17, 20] {
        let r = live_row(id, "/later", Some(MimeKind::Json));
        update(&mut p, &mut all, r);
    }
    let calls = fake.take();
    assert_eq!(Fake::counts(&calls), 0, "{calls:?}");
    assert_eq!(p.table.matched(), Some(25));

    // Five answered with an image: one count for the burst, exact after.
    for id in [23, 26, 29, 32, 35] {
        let r = live_row(id, "/later", Some(MimeKind::Image));
        update(&mut p, &mut all, r);
    }
    assert_eq!(Fake::counts(&fake.take()), 0, "nothing before the timer");
    let api: Option<&dyn HistoryApi> = Some(&fake);
    p.table.on_tick(t0 + super::table::LIVE_REFRESH, api);
    let calls = serve(&mut p, &fake, &all);
    assert_eq!(Fake::counts(&calls), 1, "one count for the burst");
    assert_eq!((p.table.matched(), p.table.total()), (Some(20), Some(42)));
    assert!(!shown(&p).contains(&23) && shown(&p).contains(&20));
}
/// QA-2900: `go to id…` of a row the hide list hides says which filter
/// hides it and how to show it, also when the whole filtered set is in
/// memory; a row a filter of the user's hides keeps the general note, and
/// an id that does not exist says so. (No shell involved: the note is the
/// tool's toast in either.)
#[test]
fn go_to_a_row_the_list_hides_names_the_list_and_the_way_out() {
    use crate::tools::GoTo;
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    assert!(p.table.holds_whole_set());
    // #6 is the stylesheet.
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(6), Some(&fake)),
        GoTo::Pending
    );
    serve(&mut p, &fake, &all);
    let note = p.seek.take_note(&mut p.table).unwrap_or_default();
    assert_eq!(note, "#6 is hidden by assets · palette: hide page assets");
    // QA-2909: whole in the room a toast has at 120 columns (58 cells
    // were left there), also for a five-digit id.
    assert!(table::hidden_by_list(HistoryId(12_345)).chars().count() <= 58);
    assert!(!note.contains("not in the current filter"));
    assert_eq!(p.seek.take_note(&mut p.table), None, "said once");
    // The palette finds the toggle by the words the note gives.
    let title = Action::History(HistoryAction::Filter(FilterToggle::HideList)).title();
    assert!(title.contains("hide page assets"), "{title}");

    // A row that is shown: selected, nothing to say.
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(2), Some(&fake)),
        GoTo::Found
    );
    // No such row.
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(99), Some(&fake)),
        GoTo::Pending
    );
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.seek.take_note(&mut p.table).as_deref(),
        Some("No request #99")
    );

    // Narrowed by hand, a row the list keeps: the general note.
    p.table.set_text("/static", Instant::now());
    p.table.flush_text(Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(2), Some(&fake)),
        GoTo::Pending
    );
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.seek.take_note(&mut p.table).as_deref(),
        Some("#2 is not in the current filter")
    );

    // With the list off the row is found.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Clear)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(6), Some(&fake)),
        GoTo::Found
    );
}

/// `history.filter.reset` puts the view back as it opens: the user's own
/// filters cleared, the hide list on again (the tutorial's chapters restore
/// with it, so a chapter never starts with the list switched off by an
/// earlier `clear`).
#[test]
fn reset_clears_the_users_filters_and_applies_the_list_again() {
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    let reset = Action::History(HistoryAction::Filter(FilterToggle::Reset));
    assert_eq!(reset.id(), "history.filter.reset");
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Clear)),
    );
    serve(&mut p, &fake, &all);
    assert!(!p.table.filter.hides());
    p.table.set_text("/static", Instant::now());
    p.table.flush_text(Some(&fake));
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, reset.clone());
    serve(&mut p, &fake, &all);
    let f = &p.table.filter;
    assert!(f.hides() && !f.narrowed_by_hand() && f.text.is_empty());
    assert_eq!(shown(&p), KEPT);
    // Again: nothing changes (a restore may run twice).
    act(&mut p, &fake, reset);
    serve(&mut p, &fake, &all);
    assert_eq!(shown(&p), KEPT);
    // The tutorial's `filter shows all` holds under the list alone.
    use crate::tools::TutorialFacts as _;
    let list = p.tutorial_facts().list.unwrap_or_default();
    assert!(list.list_only && list.shown == Some(5) && list.total == Some(12));
    assert!(p.assets_hidden_on_screen());
}

/// The app-level regression for the playtest's finding (the captures
/// showed `20 flows` and no `assets` chip): a start with **no config
/// file**, the real engine and the Proxy the app builds itself, in the lens
/// shell. Traffic › `proxy` shows the chip on, hides the stylesheet, counts
/// `2 of 3`, marks the newest-first order (`#▼`), and from 120 columns
/// says in words what the chip hides; a click on the chip shows the row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_with_no_config_hides_page_assets_in_traffic() {
    use crate::shell::lens::LensView;
    use crate::testkit::engine::{fixed_origin, roundtrip, RealEngine};
    use std::time::Duration;
    let mut rig = RealEngine::start().await;
    let proxy = rig.proxy_addr().await;
    let page = fixed_origin(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html></html>",
    )
    .await;
    let css = fixed_origin(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 3\r\nConnection: close\r\n\r\na{}",
    )
    .await;
    // No files at all: the built-in defaults, as a first start reads them.
    let config = match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources::default(),
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(config.settings.proxy.history_hide, HideSet::DEFAULT);
    let mut app = App::with_state(AppState::from_config(&config), 120, 40);
    app.lens();
    app.attach(&rig);
    app.act(LensView::Proxy.action());
    // Live rows, through the proxy: a page, a stylesheet, a page.
    for (origin, path) in [(page, "/"), (css, "/static/site.css"), (page, "/app")] {
        let req = format!(
            "GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        let answer = roundtrip(proxy, req.as_bytes()).await;
        assert!(answer.starts_with(b"HTTP/1.1 200"), "{path}");
        app.pump(&mut rig, Duration::from_millis(300)).await;
    }
    app.pump(&mut rig, Duration::from_millis(600)).await;
    app.settle();
    let screen = app.screen();
    let line = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(line.contains("● assets"), "{line}\n{screen}");
    assert!(line.contains("2 of 3"), "{line}\n{screen}");
    assert!(screen.contains("/app"), "{screen}");
    assert!(!screen.contains("site.css"), "{screen}");
    assert!(screen.contains("#▼"), "newest first is marked: {screen}");
    assert!(
        screen.contains("assets hides 1: images, media, CSS, fonts, source maps"),
        "{screen}"
    );

    // By mouse: the chip shows the row again, and the note goes.
    let (x, y) = app.find_text("● assets");
    app.click(x + 3, y);
    app.pump(&mut rig, Duration::from_millis(600)).await;
    app.settle();
    let screen = app.screen();
    let line = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(
        line.contains(" assets") && !line.contains("● assets"),
        "{line}"
    );
    assert!(line.contains(" 3 │") && !line.contains(" of "), "{line}");
    assert!(screen.contains("site.css"), "{screen}");
    assert!(!screen.contains("assets hides"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2901: the note in words. It has the list's last row from 120
/// columns, counts what the list alone hides, and is not there below 120
/// columns, with the list off, or in a short list.
#[test]
fn the_lens_list_says_what_assets_hides_from_120_columns() {
    use ratatui::layout::Rect;
    let all = asset_rows();
    let fake = Fake::default();
    let mut p = fresh("", &all, &fake);
    let list = Rect::new(0, 2, 62, 36);
    let note = |p: &Proxy, cols: u16, list: Rect| {
        super::super::render::hide_note(p, false, cols, list).map(|(text, row, rest)| {
            assert_eq!((row.y, row.height), (list.y + list.height - 1, 1));
            assert_eq!(rest.height, list.height - 1);
            text
        })
    };
    assert_eq!(
        note(&p, 120, list).as_deref().map(str::trim),
        Some("assets hides 7: images, media, CSS, fonts, source maps")
    );
    assert_eq!(note(&p, 119, list), None, "below 120 columns");
    assert_eq!(note(&p, 200, Rect::new(0, 2, 62, 9)), None, "a short list");
    assert_eq!(
        super::super::render::hide_note(&p, true, 200, list),
        None,
        "the empty lines name the classes themselves"
    );
    // A narrow list cuts the text, never the list.
    let cut = note(&p, 120, Rect::new(0, 2, 30, 36)).unwrap_or_default();
    assert!(
        crate::ui::width(&cut) <= 29 && cut.ends_with('…'),
        "{cut:?}"
    );
    // Narrowed by hand the count is not the list's: left out.
    p.table.set_text("/static", Instant::now());
    p.table.flush_text(Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(
        note(&p, 120, list).as_deref().map(str::trim),
        Some("assets hides images, media, CSS, fonts, source maps")
    );
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Clear)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(note(&p, 120, list), None, "the list is off");

    // On screen, lens shell, 120x40: the note is the list's last row.
    let p = fresh("", &all, &fake);
    let mut app = App::with_state(state_with(p), 120, 40);
    app.lens();
    let screen = app.screen();
    assert!(
        screen.contains("assets hides 7: images, media, CSS, fonts, source maps"),
        "{screen}"
    );
    insta::assert_snapshot!("lens_hide_note_120x40", screen);
}
