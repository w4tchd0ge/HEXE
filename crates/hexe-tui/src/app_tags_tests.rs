//! Tagging in the app over a real engine (TAGS): two seconds by keyboard
//! or by mouse, found again, renamed and deleted, and what a Recast tab
//! opened from a tagged request does.

use std::time::Duration;

use hexe_core::history::{HistoryId, NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::shell::lens::Lens;
use crate::tags::TagCmd;
use crate::testkit::engine::RealEngine;
use crate::testkit::{assert_screen, App};
use crate::tools::{AppRequest, ToolId};

fn entry(i: usize) -> NewEntry {
    let req = format!("GET /reports/{i}.pdf HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "shop.test", 80),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    )
}

/// Traffic over a real engine with three rows.
async fn traffic(w: u16, h: u16) -> (App, RealEngine, Vec<HistoryId>) {
    let mut rig = RealEngine::start().await;
    let engine = rig.engine.handle();
    let history = engine.history().unwrap();
    let rows = history.insert((1..=3).map(entry).collect()).await.unwrap();
    let ids = rows.iter().map(|r| r.id).collect();
    let mut a = App::sized(w, h);
    a.lens();
    a.attach(&rig);
    a.act(Action::GoLens(Lens::Traffic));
    a.wait_for_screen(&mut rig, "/reports/3.pdf").await;
    until(&mut a, &mut rig, "no row selected", |a| {
        let tool = a.state.active_tool().map(crate::tools::sources_of);
        tool.is_some_and(|t| t.tag_target().is_some())
    })
    .await;
    (a, rig, ids)
}

async fn until(a: &mut App, rig: &mut RealEngine, what: &str, ok: impl Fn(&App) -> bool) {
    for _ in 0..crate::testkit::engine::polls(50) {
        if ok(a) {
            return;
        }
        a.pump(rig, Duration::from_millis(40)).await;
        // The counts of the left panel wait for the app's clock.
        a.tick(200);
    }
    panic!("{what}\n{}", a.screen());
}

fn ready(a: &App) -> bool {
    matches!(&a.state.overlay, Some(Overlay::EntityEdit(d)) if d.loaded && d.waiting.is_none())
}

async fn tag(a: &mut App, rig: &mut RealEngine, name: &str) {
    a.act(Action::Tag(TagCmd::Edit));
    until(a, rig, "no tags dialog", ready).await;
    a.type_text(name);
    a.keys("enter");
    until(a, rig, "it stays open", |a| a.state.overlay.is_none()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_is_named_left_and_found_again() {
    let (mut a, mut rig, _) = traffic(160, 45).await;
    tag(&mut a, &mut rig, "PDF generator").await;
    assert!(a.screen().contains("Tagged #pdf generator"));
    until(&mut a, &mut rig, "not on the left bar", |a| {
        a.screen().contains("edit tags…")
    })
    .await;
    let s = a.screen();
    assert!(s.contains("/reports/3.pdf"), "the path stays whole\n{s}");
    // The left bar's row narrows the list; its term is quoted.
    let (x, y) = a.find(|t| {
        let name = "pdf generator".into();
        matches!(t, HitTarget::Button(b) if **b == Action::Tag(TagCmd::Pick(name)))
    });
    a.click(x, y);
    until(&mut a, &mut rig, "not filtered", |a| {
        !a.screen().contains("/reports/1.pdf")
    })
    .await;
    let s = a.screen();
    assert!(s.contains("tag:\"pdf generator\""), "{s}");
    // The practice task's check reads this.
    until(&mut a, &mut rig, "not found by its tag", |a| {
        let proxy = a.state.active_tool().map(crate::tools::tutorial_facts_of);
        proxy.is_some_and(|f| f.found_by_tag)
    })
    .await;
    let s = a.screen();
    assert!(s.contains("/reports/3.pdf"), "{s}");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tag_is_renamed_and_deleted_everywhere() {
    let (mut a, mut rig, ids) = traffic(100, 30).await;
    let engine = rig.engine.handle();
    engine
        .add_tags(ids.clone(), vec!["pfd".into()])
        .await
        .unwrap();
    a.pump(&mut rig, Duration::from_millis(40)).await;
    a.act(Action::Tag(TagCmd::List));
    until(&mut a, &mut rig, "no list", |a| {
        matches!(a.state.overlay, Some(Overlay::Menu(_)))
    })
    .await;
    assert!(a.screen().contains("pfd"), "{}", a.screen());
    a.keys("esc");
    a.act(Action::Tag(TagCmd::Rename(Some("pfd".into()))));
    for _ in 0..3 {
        a.keys("backspace");
    }
    a.type_text("pdf");
    a.keys("enter");
    until(&mut a, &mut rig, "not renamed", |a| {
        a.screen().contains("Renamed to #pdf · 3 requests")
    })
    .await;
    a.act(Action::Tag(TagCmd::Delete(Some("pdf".into()))));
    assert!(a.screen().contains("Take this tag off everything?"));
    assert_screen!(a, "tag_delete");
    // Cancel has the keyboard: Enter keeps the tag.
    a.keys("enter");
    assert!(a.state.overlay.is_none());
    a.act(Action::Tag(TagCmd::Delete(Some("pdf".into()))));
    a.keys("tab enter");
    until(&mut a, &mut rig, "not deleted", |a| {
        a.screen().contains("Deleted #pdf · 3 requests")
    })
    .await;
    assert_eq!(engine.known_tags(9).await.unwrap(), Vec::<String>::new());
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_marked_rows_take_a_tag_at_once() {
    let (mut a, mut rig, ids) = traffic(80, 24).await;
    let tool = a.state.active;
    let marks = a.state.tools.view_mut(tool).and_then(|t| t.marks_mut());
    let _ = marks.and_then(|m| m.mark(crate::tools::MarkCmd::All));
    tag(&mut a, &mut rig, "bulk").await;
    assert!(
        a.screen().contains("Tagged 3 requests #bulk"),
        "{}",
        a.screen()
    );
    let engine = rig.engine.handle();
    let rows = engine.history().unwrap().tags_of(ids).await.unwrap();
    assert!(rows.iter().all(|(_, t)| *t == ["bulk"]), "{rows:?}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A request sent on from a tagged row opens a tab that hands its tags to
/// each cast; renaming the tag renames it there too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recast_tab_keeps_the_tags_of_its_origin() {
    let (mut a, mut rig, _) = traffic(160, 45).await;
    tag(&mut a, &mut rig, "lead").await;
    until(&mut a, &mut rig, "the row has no tag", |a| {
        a.screen().contains("#lead")
    })
    .await;
    a.act(Action::SendToRecast);
    a.act(Action::SwitchToRecast);
    // Not cast yet: the attempt is no row, so the tag says what to do.
    a.act(Action::Tag(TagCmd::Edit));
    assert!(a.screen().contains("Cast it first"), "{}", a.screen());
    let of = |a: &App| {
        let recast = a.state.tools.get(ToolId::Recast.index());
        recast.map(|t| format!("{t:?}")).unwrap_or_default()
    };
    assert!(of(&a).contains("tags: [\"lead\"]"));
    a.state.tell_recast(&AppRequest::Retagged {
        from: "lead".into(),
        to: Some("idor".into()),
    });
    assert!(of(&a).contains("tags: [\"idor\"]"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Map's "Add a tag" and "Remove a tag" work on a request too: the
/// palette offers both kinds of row, and there is one kind of tag.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_maps_tag_actions_tag_a_request() {
    use crate::entity_edit::GraphEditCmd;
    let (mut a, mut rig, ids) = traffic(100, 30).await;
    a.act(Action::GraphEdit(GraphEditCmd::TagAdd));
    until(&mut a, &mut rig, "no dialog", ready).await;
    a.type_text("one kind");
    a.keys("enter");
    until(&mut a, &mut rig, "open", |a| a.state.overlay.is_none()).await;
    a.act(Action::GraphEdit(GraphEditCmd::TagRemove));
    until(&mut a, &mut rig, "no dialog", ready).await;
    a.keys("enter");
    until(
        &mut a,
        &mut rig,
        "not removed",
        |a| matches!(&a.state.overlay, Some(Overlay::EntityEdit(d)) if d.tags.is_empty()),
    )
    .await;
    let engine = rig.engine.handle();
    let rows = engine.history().unwrap().tags_of(ids).await.unwrap();
    assert!(rows.iter().all(|(_, t)| t.is_empty()), "{rows:?}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `#` opens the field from a list; in an editor it is text, and Alt+T in
/// Recast changes the template (user decision 2026-12-30).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hash_tags_in_a_list_and_is_text_in_an_editor() {
    let (mut a, mut rig, _) = traffic(160, 45).await;
    let open = |a: &App| matches!(a.state.overlay, Some(Overlay::EntityEdit(_)));
    a.keys("#");
    assert!(open(&a), "{}", a.screen());
    until(&mut a, &mut rig, "no dialog", ready).await;
    a.keys("esc");
    a.act(Action::SendToRecast);
    a.act(Action::SwitchToRecast);
    a.pump(&mut rig, Duration::from_millis(40)).await;
    a.keys("ctrl+end");
    let hashes = |a: &App| a.screen().matches('#').count();
    let before = hashes(&a);
    a.keys("#");
    assert!(!open(&a), "typed\n{}", a.screen());
    assert_eq!(hashes(&a), before + 1, "{}", a.screen());
    let bound = a
        .state
        .keymap
        .lookup(&a.state.chain(), &"alt+t".parse().unwrap());
    assert_eq!(bound, Some(&Action::RecastTemplateChange));
    // The palette's row works without leaving the editor.
    a.act(Action::Tag(TagCmd::Edit));
    assert!(
        open(&a) || a.screen().contains("Cast it first"),
        "{}",
        a.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Opens the note window on the selected row with `c`.
async fn open_note(a: &mut App, rig: &mut RealEngine) {
    a.keys("c");
    until(a, rig, "no note window", ready).await;
}

async fn note_of(rig: &RealEngine, id: HistoryId) -> Option<String> {
    let engine = rig.engine.handle();
    let history = engine.history().unwrap();
    history.get(id).await.unwrap().unwrap().summary.comment
}

fn selected(a: &App) -> HistoryId {
    let tool = a.state.active_tool().map(crate::tools::sources_of).unwrap();
    tool.tag_target().unwrap().ids[0]
}

/// The note window over Traffic and the Logger: written with the keyboard,
/// saved by its button or a click outside, shown by its first line on the
/// row, and asked about before anything is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_is_written_in_a_window() {
    for logger in [false, true] {
        let (mut a, mut rig, _) = traffic(160, 45).await;
        if logger {
            a.act(Action::SelectTab(ToolId::Logger.tab()));
            a.wait_for_screen(&mut rig, "/reports/1.pdf").await;
            a.act(Action::ScrollTop);
            until(&mut a, &mut rig, "no row in the Logger", |a| {
                let tool = a.state.active_tool().map(crate::tools::sources_of);
                tool.is_some_and(|t| t.tag_target().is_some())
            })
            .await;
        }
        let id = selected(&a);
        let closed = |a: &App| a.state.overlay.is_none();
        // Two lines, Tab to Save.
        open_note(&mut a, &mut rig).await;
        assert!(a.screen().contains("Note · "), "{}", a.screen());
        a.type_text("ask Sam");
        a.keys("enter");
        a.type_text("before the retest");
        a.keys("tab enter");
        until(&mut a, &mut rig, "not saved", closed).await;
        let saved = note_of(&rig, id).await;
        assert_eq!(saved.as_deref(), Some("ask Sam\nbefore the retest"));
        until(&mut a, &mut rig, "not on the row", |a| {
            a.screen().contains("ask Sam +1 line")
        })
        .await;
        assert_eq!(selected(&a), id, "the row stays selected");
        // A click on the status line is not a click outside; one on the
        // list saves.
        open_note(&mut a, &mut rig).await;
        a.keys("ctrl+a");
        a.type_text("mine");
        a.click(2, 44);
        assert!(!closed(&a));
        a.click(2, 30);
        until(&mut a, &mut rig, "a click outside keeps it open", closed).await;
        assert_eq!(note_of(&rig, id).await.as_deref(), Some("mine"));
        // Esc asks, by mouse the answer closes it with nothing saved.
        open_note(&mut a, &mut rig).await;
        a.type_text(" too");
        a.keys("esc");
        assert!(
            a.screen().contains("Discard your changes?"),
            "{}",
            a.screen()
        );
        a.click(2, 30);
        assert!(!closed(&a), "the question waits for its answer");
        let (x, y) = a.find_text("[ Discard ]");
        a.click(x + 2, y);
        assert!(closed(&a));
        assert_eq!(note_of(&rig, id).await.as_deref(), Some("mine"));
        // Clearing asks as well.
        open_note(&mut a, &mut rig).await;
        a.keys("ctrl+a backspace");
        a.click(2, 30);
        assert!(a.screen().contains("Remove the note?"), "{}", a.screen());
        a.keys("tab enter");
        until(&mut a, &mut rig, "not removed", closed).await;
        assert_eq!(note_of(&rig, id).await, None);
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// A row deleted meanwhile: the window stays with what was typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_that_is_not_saved_keeps_its_text() {
    let (mut a, mut rig, _) = traffic(100, 30).await;
    let id = selected(&a);
    open_note(&mut a, &mut rig).await;
    a.type_text("keep me");
    let engine = rig.engine.handle();
    let history = engine.history().unwrap();
    history.delete(vec![id]).await.unwrap();
    a.keys("tab enter");
    until(&mut a, &mut rig, "no reason", |a| {
        a.screen().contains("Could not save the note")
    })
    .await;
    let open =
        matches!(&a.state.overlay, Some(Overlay::EntityEdit(d)) if d.note.text() == "keep me");
    assert!(open, "{}", a.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn the_note_window_over_traffic() {
    let id = crate::testkit::capture::fake::shop_rows()[11].id;
    for (w, h) in [(80, 24), (160, 45)] {
        let mut a = App::sized(w, h);
        a.lens();
        a.act(Action::GoLens(Lens::Traffic));
        let mut target = crate::tags::TagTarget::rows(vec![id]);
        target.title = "#12 GET /reports/3.pdf".into();
        let d = crate::entity_edit::EditDialog::for_row_note(target, "ask Sam\nbefore the retest");
        a.state.overlay = Some(Overlay::EntityEdit(Box::new(d)));
        a.state.dirty = true;
        a.settle();
        assert_screen!(a, "note_window");
        a.type_text("x");
        a.keys("esc");
        assert_screen!(a, "note_window_discard");
    }
}
