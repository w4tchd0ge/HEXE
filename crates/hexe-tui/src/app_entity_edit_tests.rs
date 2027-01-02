//! The tag and note dialogs in the app (EG5b): their screens at 80×24 and
//! 160×45, keys and clicks routed through `Action`, the answer folded in by
//! its request id, and the way in from a selection that takes no tags.

use hexe_core::graph::view::{EditState, EntityRef, ViewKind};
use hexe_core::graph::NodeId;

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::engine::EngineNotice;
use crate::entity_edit::{EditClick, EditDialog, EditKind, Focus};
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};

fn host() -> EntityRef {
    EntityRef::from_node(NodeId::Host("shop.acme.test".into()))
}

fn state(tags: &[&str], note: &str) -> EditState {
    EditState {
        title: "shop.acme.test".into(),
        kind: Some(ViewKind::Host),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        note: note.into(),
    }
}

/// An app showing the `cmd` dialog loaded with `tags` and `note`.
fn shown(cmd: GraphEditCmd, w: u16, h: u16, tags: &[&str], note: &str) -> App {
    let mut a = App::sized(w, h);
    a.lens();
    let mut d = EditDialog::new(cmd, host());
    d.waiting = Some((7, Waiting::Load));
    d.landed(&state(tags, note));
    a.state.overlay = Some(Overlay::EntityEdit(Box::new(d)));
    a.state.dirty = true;
    a.settle();
    a
}

fn dialog(a: &App) -> &EditDialog {
    match &a.state.overlay {
        Some(Overlay::EntityEdit(d)) => d,
        other => panic!("no dialog: {other:?}"),
    }
}

fn click_on(a: &mut App, click: EditClick) {
    let (x, y) = a.find(|t| match t {
        HitTarget::Button(b) | HitTarget::ReleaseButton(b) => **b == Action::EntityEditClick(click),
        _ => false,
    });
    a.click(x, y);
}

#[test]
fn the_tags_dialog_at_80x24_and_160x45() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut a = shown(
            GraphEditCmd::TagAdd,
            w,
            h,
            &["login-flow", "prod", "reviewed"],
            "",
        );
        a.type_text("stag");
        let s = a.screen();
        for want in [
            "Tags · shop.acme.test",
            "Add: stag",
            "free text · a comma between two · 3 of 256 tags",
            "[ Done ]",
            "[ Remove ]",
            "login-flow",
        ] {
            assert!(s.contains(want), "{want}:\n{s}");
        }
        assert_screen!(a, "entity_edit_tags");
        // A bad tag says why on the hint line, live.
        a.type_text("\u{202e}x");
        assert!(
            a.screen()
                .contains("A tag holds no comma, control or invisible character"),
            "{}",
            a.screen()
        );
        assert_screen!(a, "entity_edit_tags_refused");
    }
}

#[test]
fn the_note_dialog_at_80x24_and_160x45() {
    for (w, h) in [(80, 24), (160, 45)] {
        let a = shown(
            GraphEditCmd::NoteEdit,
            w,
            h,
            &[],
            "Staging copy of prod. Login rate limit is 5/min;\nask Sam before running ffuf.",
        );
        let s = a.screen();
        for want in [
            "Note · shop.acme.test",
            "Staging copy of prod.",
            "ask Sam before running ffuf.",
            "[ Save ]",
            "[ Cancel ]",
        ] {
            assert!(s.contains(want), "{want}:\n{s}");
        }
        assert_screen!(a, "entity_edit_note");
    }
    // The clear question.
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "old");
    a.keys("ctrl+u");
    click_on(&mut a, EditClick::Save);
    assert!(a.screen().contains("Remove the note?"), "{}", a.screen());
    assert_screen!(a, "entity_edit_note_clear");
}

#[test]
fn hostile_tags_and_notes_draw_as_escapes() {
    let a = shown(
        GraphEditCmd::TagRemove,
        80,
        24,
        &["bad\u{1b}[2Jtag", "ok"],
        "",
    );
    let s = a.screen();
    assert!(!s.contains('\u{1b}'), "{s}");
    assert!(s.contains("bad\\x1b[2Jtag"), "{s}");
    let a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "a\u{202e}b");
    assert!(a.screen().contains("a\\u{202e}b"), "{}", a.screen());
}

#[test]
fn keys_and_clicks_drive_the_dialog_and_esc_closes() {
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &["keep", "prod"], "");
    // A click on a tag row selects it; Tab reaches Done; Enter closes.
    click_on(&mut a, EditClick::Tag(1));
    assert_eq!((dialog(&a).focus, dialog(&a).sel), (Focus::List, 1));
    a.keys("tab");
    assert_eq!(dialog(&a).focus, Focus::Primary);
    a.keys("enter");
    assert!(a.state.overlay.is_none());
    // Esc closes with nothing sent.
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &[], "");
    a.type_text("keep");
    a.keys("esc");
    assert!(a.state.overlay.is_none());
    // The Done button by mouse.
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &[], "");
    click_on(&mut a, EditClick::Done);
    assert!(a.state.overlay.is_none());
    // Cancel on the note by mouse.
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "x");
    click_on(&mut a, EditClick::Cancel);
    assert!(a.state.overlay.is_none());
    // A click outside the note saves it: here no engine takes it, and the
    // window stays with the text and the reason.
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "x");
    a.type_text("y");
    a.click(0, 0);
    assert_eq!(dialog(&a).note.text(), "xy");
    assert!(dialog(&a).error.is_some(), "{}", a.screen());
}

/// Review regression: through the real keymap `Enter` arrives as
/// `nav.confirm` (`[global]`), not as a raw key. In the note's text it is
/// still a new line (spec P5b), never Save; on `[ Save ]` it saves.
#[test]
fn enter_in_the_note_text_is_a_new_line_through_the_real_keymap() {
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "");
    a.type_text("Ask Sam");
    a.keys("enter");
    a.type_text("first.");
    let d = dialog(&a);
    assert_eq!(d.note.text(), "Ask Sam\nfirst.");
    assert!(d.waiting.is_none(), "Enter in the text sent nothing");
    assert_eq!(d.focus, Focus::Field);
    // Tab to `[ Save ]`, then Enter saves (no engine here: it says why).
    a.keys("tab");
    assert_eq!(dialog(&a).focus, Focus::Primary);
    a.keys("enter");
    assert_eq!(dialog(&a).error.as_deref(), Some("hexe is still starting"));
    // The tags field still adds on Enter.
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &[], "");
    a.type_text("prod");
    a.keys("enter");
    assert_eq!(dialog(&a).error.as_deref(), Some("hexe is still starting"));
}

#[test]
fn a_send_without_an_engine_keeps_the_dialog_and_says_why() {
    let mut a = shown(GraphEditCmd::TagRemove, 80, 24, &["keep"], "");
    click_on(&mut a, EditClick::Remove);
    let d = dialog(&a);
    assert_eq!(d.kind, EditKind::Tags);
    assert_eq!(d.error.as_deref(), Some("hexe is still starting"));
    assert_eq!(d.tags, ["keep"]);
}

#[test]
fn answers_land_by_request_id_and_a_saved_note_closes() {
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "");
    if let Some(Overlay::EntityEdit(d)) = &mut a.state.overlay {
        d.waiting = Some((42, Waiting::Save));
    }
    // Another request's answer is not this dialog's.
    a.notice(EngineNotice::Entity {
        request: 41,
        result: Err("nope".into()),
    });
    assert!(dialog(&a).waiting.is_some());
    a.notice(EngineNotice::Entity {
        request: 42,
        result: Err("disk full".into()),
    });
    assert_eq!(dialog(&a).error.as_deref(), Some("disk full"));
    assert!(
        a.toast().contains("Could not save the note · disk full"),
        "{}",
        a.toast()
    );
    if let Some(Overlay::EntityEdit(d)) = &mut a.state.overlay {
        d.waiting = Some((43, Waiting::Save));
    }
    a.notice(EngineNotice::Entity {
        request: 43,
        result: Ok(crate::engine::graph::EntityReply::Edited {
            entity: host(),
            state: Box::new(state(&[], "saved")),
        }),
    });
    assert!(a.state.overlay.is_none());
    // A failed load closes with its reason.
    let mut a = App::sized(80, 24);
    let mut d = EditDialog::new(GraphEditCmd::TagAdd, host());
    d.waiting = Some((5, Waiting::Load));
    a.state.overlay = Some(Overlay::EntityEdit(Box::new(d)));
    a.notice(EngineNotice::Entity {
        request: 5,
        result: Err("Can't tag this · a request is not an entity".into()),
    });
    assert!(a.state.overlay.is_none());
    assert!(a.toast().contains("Can't tag this"), "{}", a.toast());
}

#[test]
fn the_actions_are_in_the_palette_with_no_default_chord() {
    let a = App::sized(80, 24);
    for cmd in GraphEditCmd::ALL {
        let action = Action::GraphEdit(cmd);
        assert!(action.is_bindable());
        assert_eq!(Action::from_id(action.id()), Some(action.clone()));
        for ctx in crate::keymap::Context::ALL {
            assert!(
                a.state.keymap.bindings_for(&action, &[ctx]).is_empty(),
                "{} has a default chord in {ctx:?}",
                action.id()
            );
        }
    }
    assert_eq!(GraphEditCmd::TagAdd.meta().0, "graph.tag_add");
    assert_eq!(GraphEditCmd::TagRemove.meta().0, "graph.tag_remove");
    assert_eq!(GraphEditCmd::NoteEdit.meta().0, "graph.note_edit");
    assert!(!Action::EntityEditClick(EditClick::Done).is_bindable());
}

#[test]
fn nothing_to_tag_says_so() {
    let mut a = App::sized(80, 24);
    a.act(Action::GraphEdit(GraphEditCmd::TagAdd));
    assert!(a.state.overlay.is_none());
    assert!(a.toast().contains("Nothing to tag here"), "{}", a.toast());
    a.request(crate::tools::AppRequest::EditEntity {
        cmd: GraphEditCmd::TagAdd,
        entity: EntityRef::from_node(NodeId::Request(hexe_core::history::HistoryId(3))),
    });
    assert!(a.state.overlay.is_none());
    assert!(a.toast().contains("Can't tag this"), "{}", a.toast());
    // Review item 5: the toast names params too.
    assert!(CANT_TAG.ends_with("not a host, service, endpoint or param"));
}

/// QA (EG5b review): the Add field's caret sits after the text as drawn
/// (escaped): a bidi override or a zero-width character is a wide `\u{…}`
/// escape on screen, so placing by the raw width would put the caret
/// inside the escape.
#[test]
fn the_tag_caret_follows_the_escaped_text() {
    for hostile in ["a\u{202e}b", "a\u{200b}b", "\u{2066}x\u{2069}"] {
        let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &[], "");
        a.type_text(hostile);
        assert_eq!(dialog(&a).add.text(), hostile);
        let s = a.screen();
        let drawn = crate::ui::escape::escaped_text(hostile);
        let (row, line) = s
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains("Add: "))
            .unwrap_or_else(|| panic!("no Add row:\n{s}"));
        assert!(line.contains(&format!("Add: {drawn}")), "{line}");
        let start = line.find("Add: ").map_or(0, |i| line[..i].chars().count()) + 5;
        let want = start + crate::tools::proxy::columns::cells(&drawn);
        assert_eq!(
            a.cursor(),
            Some((
                u16::try_from(want).unwrap_or(0),
                u16::try_from(row).unwrap_or(0)
            )),
            "{hostile:?}:\n{s}"
        );
    }
}

/// A long note opens at its end, the caret on the last row, with how many
/// rows are above.
#[test]
fn a_long_note_opens_at_its_end_with_a_marker_above() {
    let text: String = (1..=14).map(|i| format!("line {i}\n")).collect();
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], text.trim_end());
    let s = a.screen();
    assert!(s.contains("line 14"), "{s}");
    assert!(!s.contains("line 1 "), "{s}");
    assert!(s.contains("6 lines above"), "{s}");
    let last = s.lines().position(|l| l.contains("line 14")).unwrap_or(0);
    assert_eq!(a.cursor().map(|c| c.1), u16::try_from(last).ok(), "{s}");
}

/// Review item 7: adding or removing a tag keeps the dialog's top row
/// (its title) where it was, so `[ Remove ]` stays under the pointer.
#[test]
fn the_tags_dialog_keeps_its_top_row_as_tags_change() {
    let title_row = |a: &App| {
        a.screen()
            .lines()
            .position(|l| l.contains("Tags · shop.acme.test"))
    };
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &["one"], "");
    let before = title_row(&a);
    assert!(before.is_some(), "{}", a.screen());
    if let Some(Overlay::EntityEdit(d)) = &mut a.state.overlay {
        d.landed(&state(&["one", "three", "two"], ""));
    }
    a.state.dirty = true;
    a.settle();
    assert_eq!(title_row(&a), before, "{}", a.screen());
}

/// Review item 10: the status line says how Enter adds a tag and how to
/// reach Save in the note, from the live keymap.
#[test]
fn the_status_line_names_the_dialogs_keys() {
    let a = shown(GraphEditCmd::TagAdd, 120, 30, &[], "");
    let s = a.screen();
    let status = s.lines().last().unwrap_or_default().to_owned();
    for want in ["Enter add", "Tab next", "Esc close"] {
        assert!(status.contains(want), "{want}: {status}");
    }
    let a = shown(GraphEditCmd::NoteEdit, 120, 30, &[], "");
    let s = a.screen();
    let status = s.lines().last().unwrap_or_default().to_owned();
    for want in ["Tab to Save", "Esc cancel"] {
        assert!(status.contains(want), "{want}: {status}");
    }
}
/// QA-EG5b-6: the status line names what the focused control does: the
/// list removes, the clear question has its own buttons.
#[test]
fn the_status_line_follows_the_focused_control() {
    let status = |a: &App| a.screen().lines().last().unwrap_or_default().to_owned();
    let mut a = shown(GraphEditCmd::TagRemove, 120, 30, &["one"], "");
    assert_eq!(dialog(&a).focus, Focus::List);
    let s = status(&a);
    assert!(
        s.contains("Enter remove") && !s.contains("Enter add"),
        "{s}"
    );
    let mut a2 = shown(GraphEditCmd::NoteEdit, 120, 30, &[], "old");
    a2.keys("ctrl+u");
    click_on(&mut a2, EditClick::Save);
    let s = status(&a2);
    assert!(s.contains("Enter choose") && !s.contains("to Save"), "{s}");
    a.keys("tab");
    assert_eq!(dialog(&a).focus, Focus::Primary);
    assert!(status(&a).contains("Enter done"), "{}", status(&a));
}

/// QA-EG5b-5: keys typed while a tag add is in flight are kept and run
/// once its answer lands (`alpha⏎bravo⏎` typed fast sends both).
#[test]
fn keys_typed_while_an_add_is_saved_run_when_it_lands() {
    let mut a = shown(GraphEditCmd::TagAdd, 80, 24, &[], "");
    a.type_text("alpha");
    if let Some(Overlay::EntityEdit(d)) = &mut a.state.overlay {
        d.waiting = Some((9, Waiting::Add("alpha".into())));
    }
    a.type_text("bravo");
    a.keys("enter");
    assert_eq!(dialog(&a).queued.len(), 6, "kept, not dropped");
    a.notice(EngineNotice::Entity {
        request: 9,
        result: Ok(crate::engine::graph::EntityReply::Edited {
            entity: host(),
            state: Box::new(state(&["alpha"], "")),
        }),
    });
    let d = dialog(&a);
    assert_eq!(d.tags, ["alpha"]);
    assert!(d.queued.is_empty());
    // `bravo` was typed into the cleared field and its Enter sent it (no
    // engine in this app, so the send says why it did not go out).
    assert_eq!(d.add.text(), "bravo");
    assert_eq!(d.error.as_deref(), Some("hexe is still starting"));
}

/// QA-EG5b-6: a click inside the note's text moves the caret there
/// (mouse parity with the arrow keys).
#[test]
fn a_click_in_the_note_places_the_caret() {
    let mut a = shown(GraphEditCmd::NoteEdit, 80, 24, &[], "first line\nline two");
    let screen = a.screen();
    let (row, col) = screen
        .lines()
        .enumerate()
        .find_map(|(y, l)| {
            l.find("line two")
                .map(|b| (y, l.get(..b).map_or(0, |p| p.chars().count())))
        })
        .unwrap_or_else(|| panic!("no second line:\n{screen}"));
    let (x, y) = (u16::try_from(col + 5).unwrap(), u16::try_from(row).unwrap());
    a.click(x, y);
    a.type_text("X");
    assert_eq!(
        dialog(&a).note.text(),
        "first line\nline Xtwo",
        "{}",
        a.screen()
    );
}

/// CQ-12, through the real engine: the dialog on a host the world holds,
/// fed by the input harness with no answer awaited between keys.
mod engine {
    use std::time::Duration;

    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};

    use super::*;
    use crate::entity_edit::Waiting;
    use crate::testkit::engine::RealEngine;

    fn shop() -> EntityRef {
        EntityRef::from_node(NodeId::Host("shop.example".into()))
    }

    /// An app over a real engine whose world holds `shop.example`, the tags
    /// dialog open on it and loaded.
    async fn opened() -> (RealEngine, App) {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let req = "GET /a HTTP/1.1\r\nHost: shop.example\r\n\r\n";
        handle
            .history()
            .unwrap()
            .insert(vec![NewEntry::new(
                ToolSource::Proxy,
                Target::new(Scheme::Https, "shop.example", 443),
                HttpMessage::request(req.as_bytes().to_vec()),
                Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
            )])
            .await
            .unwrap();
        // The world takes the row in its own time.
        let mut held = false;
        for _ in 0..crate::testkit::engine::polls(20) {
            let want = handle.graph().entity_edit_load(shop());
            let n = rig
                .wait_for(
                    "edit reply",
                    |n| matches!(n, EngineNotice::Entity { request, .. } if *request == want),
                )
                .await;
            if matches!(n, EngineNotice::Entity { result: Ok(_), .. }) {
                held = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(held, "the world never held shop.example");
        let mut app = App::sized(80, 24);
        app.attach(&rig);
        app.state
            .open_entity_edit(GraphEditCmd::TagAdd, Some(shop()));
        idle(&mut app, &mut rig).await;
        assert!(dialog(&app).loaded);
        (rig, app)
    }

    /// Applies the engine's answers until the dialog waits for nothing and
    /// has nothing left to run.
    async fn idle(app: &mut App, rig: &mut RealEngine) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
        loop {
            let d = dialog(app);
            if d.waiting.is_none() && d.queued.is_empty() && d.pasted.is_none() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the dialog never came to rest: waiting {:?}, {} queued\n{}",
                d.waiting,
                d.queued.len(),
                app.screen()
            );
            app.pump(rig, Duration::from_millis(5)).await;
        }
    }

    /// CQ-12: 257 tags typed fast kept 82, lost the rest without a word and
    /// made up tags like `t18t19t202`. A burst of 300 `tN`+Enter, typed
    /// before a single answer is in, ends with exactly `t1`…`t256`; the
    /// 257th Enter names the limit, and what was typed after it is counted
    /// on the hint line.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_burst_of_300_tags_ends_with_exactly_the_first_256() {
        let (mut rig, mut app) = opened().await;
        for i in 1..=300 {
            app.type_text(&format!("t{i}"));
            app.keys("enter");
        }
        // Only the first Enter went out; every other key waits its turn.
        assert_eq!(
            dialog(&app).waiting.as_ref().map(|(_, w)| w.clone()),
            Some(Waiting::Add("t1".into()))
        );
        assert_eq!(dialog(&app).dropped, 0, "nothing was dropped");
        idle(&mut app, &mut rig).await;

        let d = dialog(&app);
        let mut want: Vec<String> = (1..=256).map(|i| format!("t{i}")).collect();
        want.sort();
        assert_eq!(d.tags, want, "exactly t1..t256, no made-up names");
        assert_eq!(d.dropped, 0);
        // The 257th is refused with the limit and stays in the field; what
        // was typed behind it is counted, not typed onto it (QA-CQ3-T5):
        // 43 tags of four characters and their Enters.
        assert_eq!(d.add.text(), "t257");
        assert_eq!(
            d.tag_hint(),
            (
                "256 tags is the limit · 215 typed keys lost · check the tag list".to_owned(),
                true
            )
        );
        assert!(
            app.screen().contains("256 tags is the limit"),
            "{}",
            app.screen()
        );
        // The engine holds the same set.
        let handle = rig.engine.handle();
        let want_req = handle.graph().entity_edit_load(shop());
        let n = rig
            .wait_for(
                "edit reply",
                |n| matches!(n, EngineNotice::Entity { request, .. } if *request == want_req),
            )
            .await;
        let EngineNotice::Entity {
            result: Ok(crate::engine::graph::EntityReply::Edited { state, .. }),
            ..
        } = n
        else {
            panic!("no state: {n:?}");
        };
        assert_eq!(state.tags, want);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// The engine's tags of `shop.example` now.
    async fn stored(rig: &mut RealEngine) -> Vec<String> {
        let handle = rig.engine.handle();
        let want = handle.graph().entity_edit_load(shop());
        let n = rig
            .wait_for(
                "edit reply",
                |n| matches!(n, EngineNotice::Entity { request, .. } if *request == want),
            )
            .await;
        match n {
            EngineNotice::Entity {
                result: Ok(crate::engine::graph::EntityReply::Edited { state, .. }),
                ..
            } => state.tags,
            other => panic!("no state: {other:?}"),
        }
    }

    /// QA-CQ3-T3: `y1`⏎ … `y30`⏎ `Esc` in one burst kept only `y1`: `Esc`
    /// closed the dialog over the 29 tags still waiting, without a word.
    /// The dialog now closes in its turn: all 30 are set, then it is gone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn esc_right_after_a_burst_keeps_every_tag() {
        let (mut rig, mut app) = opened().await;
        for i in 1..=30 {
            app.type_text(&format!("y{i}"));
            app.keys("enter");
        }
        app.keys("esc");
        // Still open, and it says why.
        assert!(dialog(&app).closing);
        assert!(
            app.screen().contains("Saving what you typed"),
            "{}",
            app.screen()
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while app.state.overlay.is_some() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the dialog never closed:\n{}",
                app.screen()
            );
            app.pump(&mut rig, Duration::from_millis(5)).await;
        }
        let mut want: Vec<String> = (1..=30).map(|i| format!("y{i}")).collect();
        want.sort();
        assert_eq!(stored(&mut rig).await, want);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-CQ3-T3: a second `Esc` closes at once, and says what it left.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_second_esc_closes_now_and_says_what_was_not_saved() {
        let (rig, mut app) = opened().await;
        for i in 1..=5 {
            app.type_text(&format!("z{i}"));
            app.keys("enter");
        }
        app.keys("esc");
        app.keys("esc");
        assert!(app.state.overlay.is_none());
        assert!(
            app.toast().contains("typed keys not saved"),
            "{}",
            app.toast()
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// CQ-12: five lines pasted (bracketed) into `Add:` became the one tag
    /// `p1p2p3p4p5`. They are five tags; the Enter typed after adds nothing
    /// more; a line with a control character is refused, never glued.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_pasted_list_is_one_tag_per_line() {
        let (mut rig, mut app) = opened().await;
        app.paste("p1\np2\np3\np4\np5");
        app.keys("enter");
        idle(&mut app, &mut rig).await;
        let d = dialog(&app);
        assert_eq!(d.tags, ["p1", "p2", "p3", "p4", "p5"]);
        assert_eq!(d.add.text(), "");
        assert_eq!(d.error, None);

        app.paste("p6\nle\tft\np1\n\u{1b}[31mred\np7\n");
        idle(&mut app, &mut rig).await;
        let d = dialog(&app);
        assert_eq!(d.tags, ["le ft", "p1", "p2", "p3", "p4", "p5", "p6", "p7"]);
        assert!(d.tags.iter().all(|t| !t.chars().any(char::is_control)));
        let screen = app.screen();
        assert!(screen.contains("Not added: 2 of 5 tags"), "{screen}");
        rig.shutdown(Duration::from_secs(3)).await;
    }
}
