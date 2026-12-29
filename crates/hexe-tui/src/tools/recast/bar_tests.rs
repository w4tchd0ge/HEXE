//! Q2 in Recast (lens shell), as redesigned 2026-12-21 (`recast.md` §A):
//! the action row (`▶ Cast`, the attempts ` 1 201   2 400   3 201 `
//! between `‹ ›`, and the muted `Cast Settings`, `+ New`), by key and by
//! mouse. Acceptance 5: a click on Cast sends exactly as the cast key does.

use super::*;
use crate::testkit::RealEngine;
use crate::ui::roles::toolbar::CellTone;

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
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

/// [`one_tab`] cast three times, answered `201`, `400`, `201`.
fn three_attempts() -> Recast {
    let mut r = one_tab();
    for status in ["201 Created", "400 Bad Request", "201 Created"] {
        begin(&mut r);
        complete(
            &mut r,
            &format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\n\r\nok"),
            3,
        );
    }
    r
}

#[tokio::test]
async fn the_bar_holds_the_verbs_under_the_context_line() {
    let app = lens_at(tab_with_response(), 80, 24);
    let screen = app.screen();
    let bar = screen.lines().nth(app.below_bar(2)).unwrap_or_default();
    // Cast leads the row, filled; under 100 cells there is no tab list
    // beside the panes, so the row's last control is the way to it.
    assert!(bar.trim_start().starts_with("▶ Cast"), "{screen}");
    assert!(bar.contains(" 1 200 "), "the attempt beside Cast: {bar}");
    assert!(bar.trim_end().ends_with("Tab list"), "{bar}");
    // The `+` left the tab switcher: New is in the bar only.
    let line = screen.lines().nth(app.below_bar(1)).unwrap_or_default();
    assert!(!line.contains(" + "), "{line}");
    // Content rows at 80×24: 24 − stats bar − context line − bar − rule − status = 19.
    let rule = screen
        .lines()
        .position(|l| l.contains("▸ Request "))
        .unwrap_or_default();
    assert_eq!(rule, 3, "{screen}");
    let status = screen.lines().count().saturating_sub(1);
    assert_eq!(status - rule - 1, 19, "{screen}");
    insta::assert_snapshot!("recast_lens_bar_80x24", screen);
}

#[tokio::test]
async fn bar_snapshots_at_each_width() {
    for (w, h) in [(120, 40), (160, 45), (200, 60), (60, 16)] {
        let app = lens_at(three_attempts(), w, h);
        insta::assert_snapshot!(format!("recast_lens_bar_{w}x{h}"), app.screen());
    }
}

#[tokio::test]
async fn bar_low_colour() {
    let mut app = lens_at(three_attempts(), 100, 30);
    insta::assert_snapshot!(
        "recast_lens_bar_100x30_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    insta::assert_snapshot!(
        "recast_lens_bar_100x30_none",
        app.styled_at(crate::theme::Depth::None)
    );
}

/// With no item there is no bar: the shared empty state takes the body,
/// and its hint is the create action the bar's `[ + New ]` runs.
#[test]
fn with_no_tab_the_empty_state_stands_in_for_the_bar() {
    let mut app = lens_at(Recast::default(), 80, 24);
    let screen = app.screen();
    assert!(!screen.contains("▶ Cast"), "{screen}");
    assert!(screen.contains("Recast is empty"), "{screen}");
    let (x, y) =
        app.find(|t| matches!(t, crate::hit::HitTarget::Button(a) if **a == Action::RecastNewTab));
    app.click(x, y);
    assert_eq!(recast(&app).set.len(), 1, "New opened a tab");
    assert!(app.screen().contains("▶ Cast"), "{}", app.screen());
}

#[test]
fn every_bar_button_is_its_action() {
    let app = lens_at(one_tab(), 120, 40);
    for (label, action) in [
        (
            "Cast Settings",
            Action::CastSettings(crate::action::CastSettingsCmd::Toggle),
        ),
        ("+ New", Action::RecastNewTab),
        ("→ Ritual", Action::SendToRitual),
        (
            "redirects off",
            Action::CastSettings(crate::action::CastSettingsCmd::FollowRedirects),
        ),
    ] {
        let (x, y) = app.find_text(label);
        let hit = app.hits().hit(x + 1, y);
        assert_eq!(hit, Some(&HitTarget::Button(Box::new(action))), "{label}");
        assert!(app.hits().hover_at(x + 1, y).is_some(), "{label} lights");
    }
    // QA-1843: Cast is the cast spot, one target across the flip to
    // Cancel: its press runs the key's action, the second press of a
    // double click is swallowed. The whole filled block is the target.
    let (x, y) = app.find_text("▶ Cast");
    assert_eq!(
        app.hits().hit(x + 7, y),
        Some(&super::bar::spot_hit(&Action::CastRequest)),
        "the block's padding is the button too"
    );
    let spot = super::bar::spot_hit(&Action::CastRequest);
    assert_eq!(app.hits().hit(x + 1, y), Some(&spot));
    assert!(app.hits().hover_at(x + 1, y).is_some(), "Cast lights");
    let swallow = Box::new(Action::RecastGroup(crate::action::GroupCmd::Press(
        crate::action::DialogPress::Swallow,
    )));
    assert!(
        matches!(&spot, HitTarget::Label { double, middle, .. } if *double == swallow && *middle == swallow)
    );
}

/// QA-1843: `[ Cast ]` turns into `[ Cancel ]` in the same spot on press;
/// a double click casts once and never cancels. A later, separate click on
/// `[ Cancel ]` cancels as usual.
#[tokio::test]
async fn a_double_click_on_cast_casts_once_and_never_cancels() {
    let rig = RealEngine::start().await;
    let listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(e) => panic!("{e}"),
    };
    // Accepts and never answers: the cast stays in flight.
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            held.push(tcp);
        }
    });
    let mut r = Recast::default();
    send_to(&mut r, "/slow", port);
    let mut app = lens_at(r, 160, 45);
    app.attach(&rig);
    let (x, y) = app.find_text("▶ Cast");
    app.dbl(x + 2, y);
    let sending = |app: &App| {
        recast(app)
            .set
            .active()
            .is_some_and(hexe_core::recast::RecastTab::is_sending)
    };
    assert!(sending(&app), "cast");
    let cancelling = |app: &App| {
        let r = recast(app);
        r.set
            .active_id()
            .and_then(|id| r.tabs.get(&id))
            .is_some_and(|u| u.cancelling)
    };
    assert!(!cancelling(&app), "the second press did not cancel");
    let (cx_, cy) = app.find_text("↻ Cancel");
    // The same block; its word stays in the middle.
    assert_eq!((cx_ + 1, cy), (x, y), "the same spot");
    app.click(cx_ + 2, cy);
    assert!(cancelling(&app), "a separate click cancels");
    rig.engine.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn cast_settings_toggles_by_click_and_key_and_reads_on() {
    let mut app = lens_at(one_tab(), 120, 40);
    assert!(!recast(&app).settings_open());
    let (x, y) = app.find_text("Cast Settings");
    app.click(x + 2, y);
    assert!(recast(&app).settings_open());
    app.keys("shift+f7");
    assert!(!recast(&app).settings_open());
    app.keys("f19");
    assert!(recast(&app).settings_open());
}

#[tokio::test]
async fn the_attempts_strip_names_every_cast_with_its_status() {
    let r = three_attempts();
    let strip = super::model::attempts(&r);
    let states: Vec<_> = strip
        .iter()
        .map(|a| (a.lead.as_str(), a.tone, a.selected))
        .collect();
    assert_eq!(
        states,
        vec![
            ("1", CellTone::Http(201), false),
            ("2", CellTone::Http(400), false),
            ("3", CellTone::Http(201), true),
        ]
    );
    let app = lens_at(r, 120, 40);
    // Beside Cast, between older and newer; the context line has neither
    // the strip nor the old `3/3`.
    let bar = app
        .screen()
        .lines()
        .nth(app.below_bar(2))
        .unwrap_or_default()
        .to_owned();
    assert!(bar.contains("‹   1 201   2 400   3 201   ›"), "{bar}");
    let line = app
        .screen()
        .lines()
        .nth(app.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    assert!(
        !line.contains("attempts") && !line.contains("3/3"),
        "{line}"
    );
}

#[tokio::test]
async fn clicking_an_attempt_steps_back_to_it_and_keys_step_too() {
    let mut app = lens_at(three_attempts(), 120, 40);
    let (x, y) = app.find_text("1 201");
    assert_eq!(y, app.below_bar(2), "the attempts are on the action row");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(0));
    // The shown attempt is the filled cell.
    let strip = super::model::attempts(recast(&app));
    assert!(strip.first().is_some_and(|a| a.selected));
    // `‹` and `›` step.
    let (x, y) = app.find_text("›");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(1));
    let (x, y) = app.find_text("‹");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(0));
    app.keys("alt+right");
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(1));
    app.act(Action::RecastHistorySelect(Some(2)));
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(2));
}

#[tokio::test]
async fn an_edit_adds_a_draft_attempt_last() {
    let mut app = lens_at(three_attempts(), 120, 40);
    let (x, y) = app.pane(REQUEST);
    app.click(x + 10, y + 2);
    app.type_text("x");
    let bar = app
        .screen()
        .lines()
        .nth(app.below_bar(2))
        .unwrap_or_default()
        .to_owned();
    let cells: Vec<&str> = bar.split_whitespace().collect();
    assert!(
        cells.windows(4).any(|w| w == ["3", "201", "draft", "›"]),
        "{bar}"
    );
}

#[tokio::test]
async fn the_strip_gives_way_older_first_and_the_target_stays() {
    let mut r = one_tab();
    for _ in 0..9 {
        begin(&mut r);
        complete(&mut r, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 1);
    }
    for w in 60..=200u16 {
        let app = lens_at(
            {
                let mut c = one_tab();
                for _ in 0..9 {
                    begin(&mut c);
                    complete(&mut c, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 1);
                }
                c
            },
            w,
            24,
        );
        let screen = app.screen();
        let line = screen.lines().nth(app.below_bar(1)).unwrap_or_default();
        assert!(line.contains("shop.test"), "target dropped at {w}: {line}");
        let bar = screen.lines().nth(app.below_bar(2)).unwrap_or_default();
        assert!(
            bar.contains(" 9 200 "),
            "the shown attempt dropped at {w}: {bar}"
        );
        assert!(bar.contains("▶ Cast"), "Cast dropped at {w}: {bar}");
        // No half controls: a cell is whole or gone.
        assert!(!bar.contains("  200 "), "{bar}");
        if w == 200 {
            // The newest eight; the oldest gave way first.
            assert!(bar.contains(" 2 200 ") && !bar.contains(" 1 200 "), "{bar}");
        }
    }
    drop(r);
}

/// Acceptance 5: `[ Cast ]` and the cast key send the same request through
/// the same engine call and record the same history row: at 120×40, at
/// 80×24 (one column) and at 160×45 (the rail beside Recast).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clicking_cast_sends_exactly_as_the_cast_key() {
    for (w, h) in [(120, 40), (80, 24), (160, 45)] {
        cast_by_key_then_click(w, h).await;
    }
}

async fn cast_by_key_then_click(w: u16, h: u16) {
    let mut rig = RealEngine::start().await;
    let (addr, conns) = crate::testkit::counting_origin().await;
    let mut r = Recast::default();
    send_to(&mut r, "/same", addr.port());
    let mut app = lens_at(r, w, h);
    app.attach(&rig);
    app.keys("ctrl+space");
    app.wait_for_screen(&mut rig, "1 200").await;
    let (x, y) = app.find_text("▶ Cast");
    assert_eq!(
        app.hits().hit(x + 2, y),
        Some(&super::bar::spot_hit(&Action::CastRequest)),
        "{w}x{h}: the click lands on Cast"
    );
    app.click(x + 2, y);
    app.wait_for_screen(&mut rig, "2 200").await;
    assert_eq!(
        conns.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "{w}x{h}"
    );
    let Some(store) = rig.engine.handle().history().cloned() else {
        panic!("no history store");
    };
    let rows = match store
        .query(HistoryQuery {
            sources: vec![ToolSource::Recast],
            limit: 10,
            ..HistoryQuery::default()
        })
        .await
    {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(rows.len(), 2, "{rows:?}");
    let mut sent = Vec::new();
    for row in &rows {
        match store.get(row.id).await {
            Ok(Some(rec)) => sent.push(rec.request.as_bytes().to_vec()),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        sent[0], sent[1],
        "the click and the key sent the same bytes"
    );
    assert_eq!(sent[0], request("/same").as_bytes());
    rig.engine.shutdown(Duration::from_secs(3)).await;
}

/// Q7: the tutorial lights the request's body line, the response body and
/// (once the request differs from its captured bytes) the change marks;
/// each is a region the frame names over the cells drawn.
#[tokio::test]
async fn the_frame_names_the_body_lines_and_the_change_marks() {
    use crate::tutorial::anchor::Region;
    let mut app = lens_at(tab_with_response(), 80, 24);
    app.settle();
    let named = |app: &App, want: &Region| {
        app.hits()
            .named()
            .iter()
            .find(|(_, r)| r == want)
            .map(|(rect, _)| *rect)
    };
    let body = named(&app, &Region::RequestBody);
    let screen = app.screen();
    let Some(body) = body else {
        panic!("no request body line named\n{screen}");
    };
    let row = screen.lines().nth(usize::from(body.y)).unwrap_or_default();
    assert!(row.contains("{\"user\""), "{row}\n{screen}");
    assert!(
        named(&app, &Region::ResponseBody).is_some(),
        "no response body named\n{screen}"
    );
    assert!(
        named(&app, &Region::ChangeMarks).is_none(),
        "nothing changed yet"
    );
    // An edit marks its line; the frame names it.
    app.keys("x");
    app.settle();
    let screen = app.screen();
    let Some(marks) = named(&app, &Region::ChangeMarks) else {
        panic!("no change marks named\n{screen}");
    };
    let row = screen.lines().nth(usize::from(marks.y)).unwrap_or_default();
    assert!(row.contains('▎'), "{row}\n{screen}");
}
