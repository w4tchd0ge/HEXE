//! U8 fix round: the Map's rows built off the UI thread (QA-2201), the
//! UI thread's cost on large maps, and QA-2208..2214.

use super::super::super::tests::Fake;
use super::*;
use crate::engine::EngineNotice;
use crate::keymap::chord::{Key, KeyChord};
use crate::keymap::Mods;
use crate::testkit::cpu::Work;
use crate::tools::ToolCx;

/// UI-thread CPU an action or a frame may take (generous: a debug build on
/// a shared box; before the fix a filter key over 50k rows was 36 ms in
/// release, several hundred in debug).
const BUDGET: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(120)
} else {
    Duration::from_millis(16)
};

fn queue() -> Fake {
    let api = Fake::default();
    api.queue_surface.set(true);
    api
}

/// Runs the queued builds on another thread (as the engine does) and
/// delivers their answers, oldest first.
fn answer(t: &mut Target, api: &Fake) {
    let jobs: Vec<_> = api.surface_jobs.borrow_mut().drain(..).collect();
    for (id, job) in jobs {
        let built = std::thread::spawn(move || job.run(&BuildCancel::new()))
            .join()
            .unwrap()
            .unwrap();
        let mut cx = ToolCx::default();
        t.on_notice(
            &EngineNotice::SurfaceRows {
                request: id,
                result: Ok(Arc::new(built)),
            },
            Some(api),
            &mut cx,
        );
    }
    api.retired.borrow_mut().clear();
}

fn key(c: char) -> Action {
    Action::Key(KeyChord {
        key: Key::Char(c),
        mods: Mods::NONE,
    })
}

fn act(t: &mut Target, api: &Fake, a: &Action) {
    let mut cx = ToolCx::default();
    t.dispatch(a, Some(api), &mut cx);
}

fn sel_label(t: &Target) -> String {
    t.surface
        .selected_row()
        .map(|r| r.label.clone())
        .unwrap_or_default()
}

fn card(t: &Target) -> super::super::super::surface_render::CardView {
    super::super::super::surface_render::card_of(t).unwrap()
}

/// The filter's key shows in the field at once; the rows keep the old
/// picture until the build answers, the selection kept by its key.
#[test]
fn a_filter_key_builds_off_the_ui_thread_and_the_old_rows_stay() {
    let api = queue();
    let mut t = mock_on_cart();
    let before = t.surface.rows().len();
    act(&mut t, &api, &Action::Search);
    for c in "cart".chars() {
        act(&mut t, &api, &key(c));
    }
    assert_eq!(t.tree.filter.text, "cart", "the field at once");
    assert_eq!(t.surface.rows().len(), before, "the old picture stays");
    assert!(t.surface.building());
    // Four keys, four builds; only the newest lands.
    assert_eq!(api.surface_jobs.borrow().len(), 4);
    answer(&mut t, &api);
    assert!(!t.surface.building());
    assert!(t.surface.rows().len() < before, "{:?}", labels(&t));
    assert_eq!(sel_label(&t), "cart");
}

/// A superseded build's answer is dropped; `updating…` only after
/// `SLOW_AFTER`, gone once the picture lands.
#[test]
fn a_newer_build_supersedes_and_updating_shows_only_when_slow() {
    let api = queue();
    let mut t = mock_on_cart();
    t.surface_rebuild(Some(&api), None);
    let now = Instant::now();
    t.surface_rebuild(Some(&api), None);
    let mut jobs: Vec<_> = api.surface_jobs.borrow_mut().drain(..).collect();
    let (new_id, new_job) = jobs.pop().unwrap();
    let (old_id, old_job) = jobs.pop().unwrap();
    let old = Arc::new(old_job.run(&BuildCancel::new()).unwrap());
    assert!(t.surface.on_built(old_id, old).is_none(), "superseded");
    assert!(t.surface.deadline().is_some(), "a tick is due to mark it");
    t.surface.tick(now, Some(&api));
    assert!(!t.surface.updating(), "not before 150 ms");
    t.surface
        .tick(now + SLOW_AFTER + Duration::from_millis(50), Some(&api));
    assert!(t.surface.updating());
    let new = Arc::new(new_job.run(&BuildCancel::new()).unwrap());
    assert!(t.surface.on_built(new_id, new).is_some());
    assert!(!t.surface.updating());
}

/// A cancelled build stops and answers nothing.
#[test]
fn a_cancelled_build_answers_nothing() {
    let mut t = mock_on_cart();
    let api = queue();
    t.surface_rebuild(Some(&api), None);
    let (_, job) = api.surface_jobs.borrow_mut().pop().unwrap();
    let c = BuildCancel::new();
    c.cancel();
    assert!(job.run(&c).is_none());
}

/// QA-2210: the selected row vanishing moves the selection to the nearest
/// row above that is still there; a click resolves the row the frame drew
/// by its key, never by an index into a newer picture.
#[test]
fn a_vanished_selection_falls_to_the_nearest_row_above_and_clicks_go_by_key() {
    let mut t = mock_target();
    select(&mut t, "debug");
    t.tree.set_text("cart");
    t.surface_refresh();
    assert_eq!(sel_label(&t), "cart", "{:?}", labels(&t));
    t.tree.set_text("");
    t.surface_refresh();
    // The frame drew `/api/v1` at row `i` ...
    t.surface.set_view_rows(40);
    t.surface.note_drawn();
    let i = t
        .surface
        .rows()
        .iter()
        .position(|r| r.label == "/api/v1")
        .unwrap();
    // ... then a picture with fewer rows above it landed.
    t.tree.set_text("v1");
    t.surface_refresh();
    let j = t.surface.drawn_row(i).unwrap();
    assert_ne!(i, j, "{:?}", labels(&t));
    assert_eq!(t.surface.rows()[j].label, "/api/v1");
}

/// QA-2211: the classic Site map does not rebuild its rows while the Map
/// pins it; they are rebuilt once when the pin goes.
#[test]
fn the_hidden_site_map_does_not_rebuild_while_the_map_shows() {
    let mut t = mock_target();
    let shown = t.tree.rows().len();
    t.tree.set_text("cart");
    assert_eq!(t.tree.rows().len(), shown, "stale, not rebuilt");
    t.unpin();
    assert_ne!(t.tree.rows().len(), shown, "rebuilt on unpin");
}

/// QA-2208: two traffic names (and so two origins) on one port are one
/// service with one row per path, counted over both, the card naming both
/// origins; QA-2209: Show in Traffic covers every name it counts.
#[test]
fn two_names_on_one_port_give_one_row_per_path() {
    let mut t = mock_target();
    let view = ScopeView::new(Arc::new(scope()), true);
    let mut map = (*t.tree.map_arc()).clone();
    for i in 0..3 {
        map.insert(
            &summary(
                500 + i,
                "192.0.2.10",
                "GET",
                "/account",
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    t.tree.set_map(map);
    t.surface_refresh();
    let n = labels(&t).iter().filter(|l| l.trim() == "/account").count();
    assert_eq!(n, 1, "{:?}", labels(&t));
    assert_eq!(row(&t, "/account").req, Some(5));
    select(&mut t, "/account");
    let c = card(&t);
    let origins = c.facts.iter().find(|f| f.0 == "Origins").unwrap();
    assert!(origins.1.contains("192.0.2.10"), "{origins:?}");
    let mut cx = ToolCx::default();
    t.command(TargetCmd::MapShowInTraffic, None, &mut cx);
    let text = cx
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            crate::tools::AppRequest::ShowLoggerFilter(t) => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        text,
        "host:192.0.2.10,shop.acme.test port:443 path:/account"
    );
}

/// QA-2212: a validated name two scanned hosts share is said on both rows
/// and in the card.
#[test]
fn a_shared_validated_name_is_said_on_the_rows() {
    let mut t = Target::default();
    t.services.set_data(
        vec![
            host(1, "192.0.2.10", "app.acme.test", HostnameSource::Cert),
            host(2, "192.0.2.11", "app.acme.test", HostnameSource::Cert),
        ],
        Vec::new(),
    );
    t.lens = true;
    t.surface_refresh();
    let warns: Vec<_> = t.surface.rows().iter().map(|r| r.warn).collect();
    assert_eq!(warns, [Some("shared name"), Some("shared name")]);
    t.surface.select(0);
    assert!(card(&t).facts.iter().any(|f| f.0 == "Shared name" && f.2));
}

/// QA-2213: a collapsed row's badge is the worst below it, and the card
/// says so.
#[test]
fn a_rolled_up_badge_reads_worst_below() {
    let mut t = mock_target();
    select(&mut t, "/api/v1");
    t.command_for_test(TargetCmd::Collapse);
    let r = row(&t, "/api/v1");
    assert!(r.sev_below && r.sev == Some(Severity::High), "{r:?}");
    let c = card(&t);
    let f = c.facts.iter().find(|f| f.0 == "Findings").unwrap();
    assert_eq!(f.1, "HIGH worst below this node");
    t.command_for_test(TargetCmd::Expand);
    select(&mut t, "cart");
    let c = card(&t);
    let f = c.facts.iter().find(|f| f.0 == "Findings").unwrap();
    assert_eq!(f.1, "HIGH on this node");
}

/// QA-2214: a character that reads as `/` in a segment is escaped, so one
/// segment never looks like two.
#[test]
fn slash_look_alikes_in_a_segment_are_escaped() {
    let mut t = Target::default();
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    map.insert(
        &summary(1, "x.test", "GET", "/a\u{2215}b", 200, MimeKind::Html),
        &view,
    );
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    assert!(
        labels(&t).iter().any(|l| l.trim() == "/a\\u{2215}b"),
        "{:?}",
        labels(&t)
    );
}

fn many_hosts(n: i64) -> Target {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for i in 0..n {
        map.insert(
            &summary(
                i + 1,
                &format!("h{i}.test"),
                "GET",
                "/",
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    t
}

fn expanded_paths() -> Target {
    let mut t = qa_perf::paths_target(100_000, 50_000);
    t.surface_refresh();
    t.command_for_test(TargetCmd::ExpandAll);
    assert!(
        t.surface.rows().len() > 40_000,
        "{}",
        t.surface.rows().len()
    );
    t
}

/// The UI thread's cost of a filter key, a move and an expand stays
/// O(visible rows) with 100k hosts and with 50k expanded rows (the builds
/// run elsewhere), and landing a picture is a swap and a key lookup.
#[test]
fn actions_stay_under_the_frame_budget_on_large_maps() {
    for (name, mut t) in [
        ("100k hosts", many_hosts(100_000)),
        ("50k rows", expanded_paths()),
    ] {
        let api = queue();
        let mut worst = Duration::ZERO;
        let mut measure = |t: &mut Target, a: &Action| {
            let w = Work::start();
            act(t, &api, a);
            worst = worst.max(w.cpu());
        };
        measure(&mut t, &Action::Search);
        for c in "h12".chars() {
            measure(&mut t, &key(c));
        }
        measure(&mut t, &Action::Cancel);
        for _ in 0..20 {
            measure(&mut t, &Action::ScrollDown);
        }
        measure(&mut t, &Action::PageDown);
        measure(&mut t, &Action::Target(TargetCmd::Expand));
        measure(&mut t, &Action::Target(TargetCmd::Collapse));
        assert!(worst < BUDGET, "{name}: worst action {worst:?}");
        let jobs: Vec<_> = api.surface_jobs.borrow_mut().drain(..).collect();
        let (id, job) = jobs.into_iter().last().unwrap();
        let built = Arc::new(job.run(&BuildCancel::new()).unwrap());
        let w = Work::start();
        let mut cx = ToolCx::default();
        t.on_notice(
            &EngineNotice::SurfaceRows {
                request: id,
                result: Ok(built),
            },
            Some(&api),
            &mut cx,
        );
        let landed = w.cpu();
        assert!(landed < BUDGET, "{name}: landing {landed:?}");
        eprintln!("{name}: worst action {worst:?}, landing {landed:?}");
    }
}

/// A frame (a move, the render and its layout feedback) stays under the
/// budget on the same maps.
#[test]
fn frames_stay_under_the_frame_budget_on_large_maps() {
    for (name, t) in [
        ("100k hosts", many_hosts(100_000)),
        ("50k rows", expanded_paths()),
    ] {
        let mut a = lens_app(t, 200, 60);
        let mut worst = Duration::ZERO;
        for _ in 0..5 {
            let w = Work::start();
            a.keys("down");
            a.settle();
            worst = worst.max(w.cpu());
        }
        assert!(worst < BUDGET, "{name}: worst frame {worst:?}");
        eprintln!("{name}: worst frame {worst:?}");
    }
}

/// Live inserts at 500 rows/s (50 per 100 ms tick) while a build holds a
/// share of the 100k-node map: the rows wait in the replay buffer, the map
/// is never copied on the UI thread, and the tick sends one build.
#[test]
fn live_inserts_do_not_grow_the_ui_threads_cost() {
    let api = queue();
    let mut t = qa_perf::paths_target(100_000, 50_000);
    t.surface_refresh();
    let now = Instant::now();
    let mut cx = ToolCx::at(None, now);
    // A build in flight shares the map.
    t.surface_rebuild(Some(&api), None);
    let w = Work::start();
    for i in 0..50 {
        let s = summary(
            900_000 + i,
            "big.test",
            "GET",
            &format!("/a1/b1/live{i}"),
            200,
            MimeKind::Html,
        );
        t.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(s),
                total: 100_050,
            },
            Some(&api),
            &mut cx,
        );
    }
    let inserts = w.cpu();
    assert!(inserts < BUDGET, "50 inserts {inserts:?}");
    // The build lands; the next tick puts the rows into the map (no longer
    // shared) and asks for one build.
    answer(&mut t, &api);
    let later = now + ROWS_DEBOUNCE * 12;
    let w = Work::start();
    let mut cx = ToolCx::at(None, later);
    t.tree.tick(later);
    t.surface.touch(now);
    t.surface_tick(later, Some(&api), Some(&mut cx));
    let tick = w.cpu();
    assert!(tick < BUDGET, "tick {tick:?}");
    assert_eq!(api.surface_jobs.borrow().len(), 1, "one build");
    answer(&mut t, &api);
    assert!(t
        .tree
        .map()
        .locate(
            &Origin::new(Scheme::Https, "big.test", 443),
            "/a1/b1/live49"
        )
        .is_some());
    eprintln!("50 live inserts {inserts:?}, tick {tick:?}");
}

/// QA-2255: rows that waited past `REPLAY_PATIENCE` for a map someone keeps
/// holding are not put in by cloning the whole map on the UI thread: the
/// copy is asked of the engine (a rescope) and the rows land in it.
#[test]
fn a_map_held_too_long_is_copied_off_the_ui_thread() {
    use super::super::super::tests::Call;
    use super::super::super::tree::REPLAY_PATIENCE;
    let api = queue();
    let mut t = qa_perf::paths_target(100_000, 50_000);
    t.surface_refresh();
    // Someone keeps a share of the map (a build, a notice).
    let held = t.tree.map_arc();
    let now = Instant::now();
    let mut cx = ToolCx::at(None, now);
    let s = summary(
        900_000,
        "big.test",
        "GET",
        "/a1/b1/late",
        200,
        MimeKind::Html,
    );
    t.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(s.clone()),
            total: 100_001,
        },
        Some(&api),
        &mut cx,
    );
    assert_eq!(t.tree.replay_waiting(), 1, "the row waits");
    api.clear();
    // Every debounce past patience: each tick stays under the frame budget
    // (no clone of 100k nodes here), and the engine is asked to copy it.
    let mut worst = Duration::ZERO;
    for k in 1..=u32::from(REPLAY_PATIENCE) + 2 {
        let at = now + ROWS_DEBOUNCE * k;
        let w = Work::start();
        t.tree.tick_with(at, Some(&api));
        worst = worst.max(w.cpu());
    }
    assert!(worst < BUDGET, "a tick took {worst:?}");
    assert!(
        api.calls().iter().any(|c| matches!(c, Call::ReplayInto(1))),
        "{:?}",
        api.calls()
    );
    assert_eq!(t.tree.replay_waiting(), 0, "the rows went with the copy");
    assert!(Arc::ptr_eq(&held, &t.tree.map_arc()), "never copied here");
    // The engine's copy (with the row put in by the engine) lands.
    let id = api.next.get();
    let mut copy = hexe_core::sitemap::SiteMap::clone(&held);
    copy.insert(&s, t.tree.view());
    let copy = Arc::new(copy);
    drop(held);
    assert!(t.tree.on_map(id, &Ok(copy), Some(&api), now));
    t.tree.tick_with(now + ROWS_DEBOUNCE * 20, Some(&api));
    assert!(t
        .tree
        .map()
        .locate(&Origin::new(Scheme::Https, "big.test", 443), "/a1/b1/late")
        .is_some());
}

// ---- snapshots of the states and the check sizes (UX review 6) ---------------

/// The tree's states (`map.md` §3.10): empty, loading, error, scan data
/// unavailable, a filter that matches nothing, a full map.
#[test]
fn snapshots_of_the_tree_states() {
    let fake = Fake::default();
    // Nothing known.
    let a = lens_app(Target::default(), 80, 24);
    assert_screen!(a, "map_state_empty");
    // The first build running.
    let mut t = Target::default();
    t.tree.request_rebuild(Some(&fake));
    let a = lens_app(t, 80, 24);
    assert_screen!(a, "map_state_loading");
    // The build failed.
    let mut t = Target::default();
    t.tree.request_rebuild(Some(&fake));
    let id = fake.calls().len() as u64;
    t.tree
        .on_map(id, &Err("disk I/O error".to_owned()), None, Instant::now());
    let a = lens_app(t, 80, 24);
    assert_screen!(a, "map_state_error");
    // The assets read failed: the traffic part shows, the line says so.
    let mut t = mock_on_cart();
    t.surface.request_extras(Some(&fake));
    let id = fake.calls().len() as u64;
    let _ = t
        .surface
        .on_extras(id, &Err("database is locked".to_owned()));
    let a = lens_app(t, 120, 40);
    assert_screen!(a, "map_state_unavailable");
    // A filter that matches nothing.
    let mut t = mock_on_cart();
    t.tree.set_text("zzz");
    t.surface_refresh();
    let a = lens_app(t, 80, 24);
    assert_screen!(a, "map_state_filter_empty");
    // A full map.
    let view = ScopeView::default();
    let mut map = SiteMap::with_cap(12);
    for i in 0..40 {
        map.insert(
            &summary(
                i + 1,
                "big.test",
                "GET",
                &format!("/p{i}"),
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    assert!(map.is_truncated());
    let mut t = Target::default();
    t.tree.set_map(map);
    let a = lens_app(t, 80, 24);
    assert_screen!(a, "map_state_full");
}

/// The tree exactly at 100 cells (tree │ card starts), the peek at 60×16,
/// and 200×60 in colour, 16 colours and none.
#[test]
fn snapshots_at_the_check_sizes() {
    let a = lens_app(mock_on_cart(), 100, 30);
    assert_screen!(a, "map_tree_at_100");
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let mut a = lens_app(t, 60, 16);
    a.keys("v");
    a.settle();
    assert_screen!(a, "map_peek");
    let mut a = lens_app(mock_on_cart(), 200, 60);
    insta::assert_snapshot!("map_surface_200x60_styled", a.styled());
    insta::assert_snapshot!("map_surface_200x60_c16", a.styled_at(Depth::C16));
    insta::assert_snapshot!("map_surface_200x60_none", a.styled_at(Depth::None));
}
