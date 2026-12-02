//! Handoff model, log bounds, persistence and the refusal/recipe builders.

use serde_json::json;

use super::*;
use crate::apprentice::test_support::MockTools;
use crate::apprentice::tools::call_tool;

fn recipe_draft(name: &str) -> HandoffDraft {
    let share = crate::recipe::share::encode_recipe(&{
        let mut r = Recipe::new(name);
        r.operations
            .push(crate::recipe::RecipeOp::new("url-encode"));
        r
    });
    let card = recipe_card(&share).expect("card");
    HandoffDraft::new(Payload::Recipe(card), "cook_recipe", true, "1 step in")
}

fn refusal_draft(tool: &str) -> HandoffDraft {
    HandoffDraft::refusal(tool_refusal(tool, "refused", None))
}

fn send_draft(confirm_id: u64) -> HandoffDraft {
    HandoffDraft::new(
        Payload::Send(SendPayload {
            method: "POST".into(),
            url: "http://127.0.0.1/cart".into(),
            mutating: true,
            cage: CageNote::InScope,
            confirm_id,
            result: None,
        }),
        "send_request",
        true,
        "held for your confirm",
    )
}

#[test]
fn state_sets_follow_the_spec() {
    use HandoffKind as K;
    use HandoffState as S;
    assert!(S::New.allowed_for(K::Recipe));
    assert!(!S::Pending.allowed_for(K::Recipe));
    assert!(S::Quarantined.allowed_for(K::Note));
    assert!(S::Denied(DenyReason::Halted).allowed_for(K::Send));
    assert!(!S::Ran.allowed_for(K::Send));
    assert!(S::Ran.allowed_for(K::Check));
    assert!(S::Refused.allowed_for(K::Refusal));
    assert!(S::Dismissed.allowed_for(K::Refusal));
    // Needs-me = the unread dot.
    for s in [S::New, S::Quarantined, S::Pending] {
        assert!(s.needs_me());
    }
    for s in [S::Imported, S::Refused, S::Expired, S::Sent, S::Accepted] {
        assert!(!s.needs_me());
    }
}

#[test]
fn recipe_card_runs_the_sample_through_the_real_engine() {
    let mut r = Recipe::new("url2");
    r.operations
        .push(crate::recipe::RecipeOp::new("url-encode"));
    r.operations
        .push(crate::recipe::RecipeOp::new("url-encode"));
    let share = crate::recipe::share::encode_recipe(&r);
    let card = recipe_card(&share).unwrap();
    assert_eq!(card.name, "url2");
    assert_eq!(card.steps.len(), 2);
    assert_eq!(card.steps[0].op, "url-encode");
    assert_eq!(card.sample, SAMPLE);
    assert_eq!(card.share, share);
    let expected = r
        .build(
            crate::ops::OpRegistry::builtin(),
            crate::recipe::Profile::Sample,
        )
        .unwrap()
        .run(SAMPLE.as_bytes(), &crate::recipe::RunLimits::default())
        .output;
    assert_eq!(
        card.result,
        SampleResult::Ok {
            text: String::from_utf8(expected).unwrap(),
            truncated: false
        }
    );
    assert_eq!(
        card.result,
        SampleResult::Ok {
            text: "%253Cscript%253E".into(),
            truncated: false
        }
    );
}

#[test]
fn a_failing_step_is_recorded_not_refused() {
    let mut r = Recipe::new("bad-b64");
    r.operations
        .push(crate::recipe::RecipeOp::new("base64-decode"));
    let card = recipe_card(&crate::recipe::share::encode_recipe(&r)).unwrap();
    match card.result {
        SampleResult::Failed { step, op, .. } => {
            assert_eq!(step, 1);
            assert_eq!(op, "base64-decode");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn an_oversized_or_garbage_share_is_a_refusal() {
    let huge = format!("{}{}", crate::recipe::share::PREFIX, "A".repeat(MAX_SHARE));
    let r = recipe_card(&huge).unwrap_err();
    assert!(r.what.contains("too large"), "{r:?}");
    let r = recipe_card("hexe:transmutation:v1:!!!").unwrap_err();
    assert!(r.what.contains("could not read back"), "{r:?}");
}

#[tokio::test]
async fn cook_recipe_records_one_recipe_handoff() {
    let t = MockTools::default();
    let out = call_tool(
        &t,
        Tier::ReadOnly,
        "cook_recipe",
        json!({ "name": "url2", "steps": [{ "op": "url-encode" }, { "op": "url-encode" }] }),
    )
    .await
    .unwrap();
    assert!(!out.is_error);
    let list = t.handoffs.snapshot();
    assert_eq!(list.len(), 1);
    let h = &list[0];
    assert_eq!(h.kind(), HandoffKind::Recipe);
    assert_eq!(h.state, HandoffState::New);
    assert!(h.asked.is_none(), "an MCP client's prompt is not visible");
    assert_eq!(h.did.len(), 1);
    assert_eq!(h.did[0].tool, "cook_recipe");
    let Payload::Recipe(card) = &h.payload else {
        panic!("recipe payload")
    };
    assert_eq!(card.share, out.structured["share"].as_str().unwrap());
    assert_eq!(card.steps.len(), 2);
    assert_eq!(t.handoffs.needs_me(), 1);
}

/// QC4: `propose_cast` records one Cast card HEXE builds from the
/// validated Cast (its TOML round-trips); the reply says nothing ran; a
/// `file` payload is a refusal card and no Cast; the card's states are
/// `new` → `opened` → `dismissed` and it survives a reload.
#[tokio::test]
async fn propose_cast_records_one_cast_card_and_refuses_a_file() {
    let t = MockTools::default();
    let out = call_tool(
        &t,
        Tier::ReadOnly,
        "propose_cast",
        json!({
            "name": "Quote breakers",
            "rationale": "the point is a quoted JSON string value",
            "payloads": { "kind": "list", "items": ["'", "\"", "\\"] },
            "encoding": "context",
        }),
    )
    .await
    .unwrap();
    assert!(!out.is_error, "{out:?}");
    assert!(out.text.contains("the operator reviews it"), "{}", out.text);
    assert_eq!(out.structured["requests"], 3);
    let list = t.handoffs.snapshot();
    assert_eq!(list.len(), 1);
    let h = &list[0];
    assert_eq!(h.kind(), HandoffKind::Cast);
    assert_eq!(h.state, HandoffState::New);
    assert!(h.needs_me());
    assert_eq!(h.did[0].tool, "propose_cast");
    assert_eq!(h.did[0].detail, "list · 3 items · 3 requests");
    let Payload::Cast(c) = &h.payload else {
        panic!("cast payload")
    };
    assert_eq!(c.name, "Quote breakers");
    assert_eq!(c.id, "quote-breakers");
    assert_eq!(c.first.as_deref(), Some("'"));
    assert_eq!(c.last.as_deref(), Some("\\\\"));
    let cast = crate::cast::Cast::from_toml(c.toml.as_bytes()).expect("round trip");
    assert_eq!(cast.name(), "Quote breakers");
    assert_eq!(
        cast.description(),
        Some("the point is a quoted JSON string value")
    );

    // States: opened, opened again (no change), dismissed.
    let id = h.id;
    assert!(t.handoffs.mark_cast_opened(id));
    assert!(!t.handoffs.mark_cast_opened(id));
    assert_eq!(t.handoffs.get(id).unwrap().state, HandoffState::Opened);
    assert!(!t.handoffs.get(id).unwrap().needs_me());
    // Persisted and read back unchanged.
    let back = HandoffLog::from_jsonl_bytes(t.handoffs.to_jsonl().as_bytes()).0;
    assert_eq!(
        back.snapshot()[0].payload,
        t.handoffs.get(id).unwrap().payload
    );
    assert!(t.handoffs.dismiss(id));
    assert_eq!(t.handoffs.get(id).unwrap().state, HandoffState::Dismissed);

    // A file payload: a refusal, no second Cast.
    let out = call_tool(
        &t,
        Tier::ReadOnly,
        "propose_cast",
        json!({ "name": "w", "payloads": { "kind": "file", "path": "/etc/passwd" } }),
    )
    .await
    .unwrap();
    assert!(out.is_error);
    assert!(
        out.text.contains("never names a local path"),
        "{}",
        out.text
    );
    let list = t.handoffs.snapshot();
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].kind(), HandoffKind::Refusal);
    // Only recipes are marked imported; a Recipe is never "opened".
    let r = t.handoffs.record(recipe_draft("r"));
    assert!(!t.handoffs.mark_cast_opened(r));
}

#[tokio::test]
async fn unknown_operation_is_a_refusal_and_the_reply_is_unchanged() {
    let t = MockTools::default();
    let out = call_tool(
        &t,
        Tier::ReadOnly,
        "cook_recipe",
        json!({ "steps": [{ "op": "url-encode" }, { "op": "no-such-encode" }] }),
    )
    .await
    .unwrap();
    // The pre-AP1 text, byte for byte.
    assert!(out.is_error);
    assert_eq!(
        out.text,
        "invalid arguments: step 2 has unknown operation `no-such-encode`"
    );
    assert_eq!(
        out.structured,
        json!({ "error": "invalid arguments: step 2 has unknown operation `no-such-encode`" })
    );
    let list = t.handoffs.snapshot();
    assert_eq!(list.len(), 1);
    let Payload::Refusal(r) = &list[0].payload else {
        panic!("refusal")
    };
    assert_eq!(list[0].state, HandoffState::Refused);
    assert!(!list[0].needs_me());
    assert_eq!(r.what, "No operation named no-such-encode");
    let instead = r.instead.as_deref().unwrap();
    assert!(instead.starts_with("HEXE has base64-encode"), "{instead}");
    // The operations sharing the unknown name's last word lead, whichever
    // they are today.
    let shown = instead.trim_start_matches("HEXE has ");
    let ids: Vec<&str> = shown.split(", ").filter(|s| !s.starts_with('+')).collect();
    assert!(
        ids.len() >= 5 && ids.iter().all(|id| id.ends_with("-encode")),
        "{instead}"
    );
    assert!(instead.contains("more"), "{instead}");
}

#[tokio::test]
async fn every_failed_call_is_a_refusal() {
    let t = MockTools::default();
    // Bad arguments.
    let out = call_tool(&t, Tier::ReadOnly, "get_entity", json!({ "wrong": 1 }))
        .await
        .unwrap();
    assert!(out.is_error);
    // Unknown tool and a Tier-2 tool at Tier 1: the JSON-RPC Unknown, as today.
    assert!(call_tool(&t, Tier::ReadOnly, "base32", json!({}))
        .await
        .is_err());
    assert!(call_tool(&t, Tier::ReadOnly, "send_request", json!({}))
        .await
        .is_err());
    // Tier 2 with the default (refusing) facade.
    let out = call_tool(
        &t,
        Tier::Send,
        "send_request",
        json!({ "url": "http://x/" }),
    )
    .await
    .unwrap();
    assert!(out.is_error);
    let list = t.handoffs.snapshot();
    let refusals: Vec<&RefusalPayload> = list
        .iter()
        .filter_map(|h| match &h.payload {
            Payload::Refusal(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(refusals.len(), 4, "{refusals:#?}");
    assert_eq!(refusals[0].what, "Bad arguments to get_entity");
    assert_eq!(refusals[1].what, "No tool named base32");
    assert!(refusals[1]
        .instead
        .as_deref()
        .unwrap()
        .starts_with("Tier 1 offers query_history"));
    assert_eq!(
        refusals[2].what,
        "send_request is a Tier 2 tool · the Apprentice runs at Tier 1"
    );
    assert_eq!(refusals[3].what, "send_request is unavailable");
}

#[tokio::test]
async fn add_note_records_a_reference_not_the_body() {
    let t = MockTools::default();
    call_tool(
        &t,
        Tier::ReadOnly,
        "add_note",
        json!({ "node": "host:a", "body": "SECRET-BODY-TEXT" }),
    )
    .await
    .unwrap();
    let list = t.handoffs.snapshot();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].payload, Payload::Note { note_id: 0 });
    assert_eq!(list[0].state, HandoffState::Quarantined);
    assert!(!t.handoffs.to_jsonl().contains("SECRET-BODY-TEXT"));
}

#[tokio::test]
async fn read_tools_hand_nothing_over() {
    let t = MockTools::default();
    call_tool(&t, Tier::ReadOnly, "query_history", json!({}))
        .await
        .unwrap();
    call_tool(
        &t,
        Tier::ReadOnly,
        "list_insertion_points",
        json!({ "request_id": 1 }),
    )
    .await
    .unwrap();
    assert!(t.handoffs.snapshot().is_empty());
}

#[test]
fn identical_refusals_fold() {
    let log = HandoffLog::new();
    let a = log.record(refusal_draft("x"));
    let b = log.record(refusal_draft("x"));
    let c = log.record(refusal_draft("x"));
    assert_eq!(a, b);
    assert_eq!(b, c);
    let list = log.snapshot();
    assert_eq!(list.len(), 1);
    let Payload::Refusal(r) = &list[0].payload else {
        panic!()
    };
    assert_eq!(r.repeat, 3);
    assert_eq!(list[0].did.len(), 3);
    // A different one does not fold.
    log.record(refusal_draft("y"));
    assert_eq!(log.snapshot().len(), 2);
}

#[test]
fn bounds_drop_the_oldest_finished_first() {
    let log = HandoffLog::new();
    // 300 finished (refusals), then 300 that need the operator.
    for i in 0..300 {
        log.record(refusal_draft(&format!("t{i}")));
    }
    for i in 0..300 {
        log.record(recipe_draft(&format!("r{i}")));
    }
    let list = log.snapshot();
    assert_eq!(list.len(), MAX_KEPT);
    // The 100 oldest refusals went; every recipe stayed.
    assert_eq!(
        list.iter()
            .filter(|h| h.kind() == HandoffKind::Recipe)
            .count(),
        300
    );
    assert!(list
        .iter()
        .all(|h| !matches!(&h.payload, Payload::Refusal(r) if r.tool == "t0")));
    assert_eq!(log.cap_dropped(), 0);
}

fn note_draft(note_id: u64) -> HandoffDraft {
    HandoffDraft::new(Payload::Note { note_id }, "add_note", true, "")
}

#[test]
fn the_hard_cap_never_drops_a_handoff_that_needs_me() {
    // QA-1606: the cap used to drop `new` recipes and quarantined Note
    // handoffs (the note stayed, its card was gone).
    let log = HandoffLog::new();
    for i in 0..5 {
        log.record(send_draft(i + 1));
    }
    for i in 0..3 {
        log.record(note_draft(i));
    }
    for i in 0..HARD_CAP {
        log.record(recipe_draft(&format!("r{i}")));
    }
    let list = log.snapshot();
    assert_eq!(list.len(), HARD_CAP + 8, "nothing that needs me went");
    assert_eq!(log.cap_dropped(), 0);
    assert_eq!(log.needs_me(), HARD_CAP + 8);

    // Full of `new` recipes: the next Recipe and Refusal are refused,
    // visibly (counted), never a silent drop of an older card.
    assert_eq!(log.try_record(recipe_draft("one too many")), None);
    assert_eq!(log.try_record(refusal_draft("t")), None);
    assert_eq!(log.cap_refused(), 2);
    assert_eq!(log.snapshot().len(), HARD_CAP + 8);
    let kinds: Vec<(CapEventKind, String)> = log
        .cap_events()
        .iter()
        .map(|e| (e.kind, e.what.clone()))
        .collect();
    let n = HARD_CAP as u64 + 8;
    assert_eq!(
        kinds,
        [
            (CapEventKind::Refused, format!("#{n} Recipe")),
            (CapEventKind::Refused, format!("#{} Refused", n + 1)),
        ]
    );
    // A pending request or a Note (whose counterpart already exists) is
    // still kept: the confirm queue and the notes layer bound those.
    assert!(log.try_record(send_draft(99)).is_some());
    assert!(log.try_record(note_draft(3)).is_some());
    assert!(log.for_note(0).is_some() && log.for_note(3).is_some());

    // Once something is finished, it goes first and the new one is kept.
    let first_recipe = log
        .snapshot()
        .iter()
        .find(|h| h.kind() == HandoffKind::Recipe)
        .map(|h| h.id)
        .unwrap();
    assert!(log.dismiss(first_recipe));
    let kept = log.try_record(recipe_draft("fits now"));
    assert!(kept.is_some());
    assert!(log.get(first_recipe).is_none(), "the finished one went");
    assert_eq!(log.cap_refused(), 2, "and nothing more was refused");
    // The soft bound let the finished one go: ordinary retention, neither
    // counted nor listed as a cap drop.
    assert_eq!(log.cap_events().len(), 2);
    assert_eq!(log.for_note(0).unwrap().state, HandoffState::Quarantined);
}

#[test]
fn note_handoffs_past_the_notes_cap_name_gone_notes_and_go() {
    // Bounded memory: the notes layer keeps only the newest MAX_NOTES notes,
    // so a Note handoff of an older id cannot have a live note.
    let log = HandoffLog::new();
    for i in 0..(MAX_NOTES as u64 + 3) {
        log.record(note_draft(i));
    }
    assert_eq!(log.snapshot().len(), MAX_NOTES);
    assert!(log.for_note(2).is_none());
    assert!(log.for_note(3).is_some());
    // Counted and listed as dropped, one event per trim.
    assert_eq!(log.cap_dropped(), 3);
    let events = log.cap_events();
    assert_eq!(events.len(), 3);
    assert!(events
        .iter()
        .all(|e| e.kind == CapEventKind::Dropped && e.what == "the oldest Note handoff"));
}

#[test]
fn a_quarantined_note_handoff_survives_a_load_past_the_cap() {
    let log = HandoffLog::new();
    log.record(note_draft(7));
    for i in 0..(HARD_CAP + 20) {
        log.record(refusal_draft(&format!("t{i}")));
    }
    // The runtime bound already kept the note and MAX_KEPT finished.
    let mut text = log.to_jsonl();
    // A hand-made file: many more finished lines than the cap.
    let line = refusal_line();
    for i in 0..(HARD_CAP as u64 + 50) {
        text.push_str(&line.replacen("\"id\":0", &format!("\"id\":{}", 10_000 + i), 1));
    }
    let (back, report) = HandoffLog::from_jsonl_bytes(text.as_bytes());
    assert!(
        back.for_note(7).is_some(),
        "the quarantined note's card stays"
    );
    assert_eq!(report.loaded, HARD_CAP + 1);
    assert!(report.dropped > 0);
}

fn refusal_line() -> String {
    let log = HandoffLog::new();
    log.record(refusal_draft("file"));
    log.to_jsonl()
}

#[test]
fn an_in_flight_request_cannot_be_deleted_or_evicted() {
    let log = HandoffLog::new();
    let s = log.record(send_draft(1));
    let mark = log.in_flight(s);
    assert!(log.approve(s));
    // Approved and its send under way: deleting it would lose the result.
    assert_eq!(log.delete(s), Err(DeleteError::InFlight));
    assert!(log.delete_finished().is_empty());
    assert!(log.get(s).is_some(), "Delete finished skips it too");
    // Finished handoffs pile up past every bound: it is never evicted.
    for i in 0..(HARD_CAP + 5) {
        log.record(refusal_draft(&format!("t{i}")));
    }
    assert_eq!(log.get(s).unwrap().state, HandoffState::Approved);
    assert!(log.finish_send(
        s,
        SendResult {
            status: Some(200),
            history_id: None
        }
    ));
    drop(mark);
    assert_eq!(log.delete(s), Ok(None), "deletable once resolved");

    // An `approved` record with no live task (loaded after a crash) is
    // deletable: nothing will ever resolve it.
    let t = log.record(send_draft(2));
    let mark = log.in_flight(t);
    assert!(log.approve(t));
    drop(mark);
    assert_eq!(log.delete(t), Ok(None));
}

#[tokio::test(flavor = "current_thread")]
async fn the_sample_runs_off_the_runtime_thread() {
    // QA-1605: the bounded sample run used to block the MCP connection's
    // runtime worker.
    let caller = std::thread::current().id();
    let ran_on = Arc::new(Mutex::new(None));
    let seen = ran_on.clone();
    let out = sample_off_thread(move || {
        *seen.lock().unwrap() = Some(std::thread::current().id());
        SampleResult::Ok {
            text: "x".into(),
            truncated: false,
        }
    })
    .await;
    assert!(matches!(out, SampleResult::Ok { .. }));
    let ran_on = ran_on.lock().unwrap().unwrap();
    assert_ne!(ran_on, caller, "the sample ran on the blocking pool");

    // A panicking sample degrades to a card without a sample.
    let out = sample_off_thread(|| panic!("sample blew up")).await;
    assert!(matches!(out, SampleResult::NotRun { .. }), "{out:?}");

    // The async card equals the blocking one.
    let share = crate::recipe::share::encode_recipe(&{
        let mut r = Recipe::new("u");
        r.operations
            .push(crate::recipe::RecipeOp::new("url-encode"));
        r
    });
    assert_eq!(
        recipe_card_off_thread(&share).await.unwrap(),
        recipe_card(&share).unwrap()
    );
    assert!(recipe_card_off_thread("hexe:transmutation:v1:!!!")
        .await
        .is_err());
}

#[test]
fn snapshot_is_cached_until_a_change() {
    let log = HandoffLog::new();
    log.record(recipe_draft("a"));
    let s1 = log.snapshot();
    let s2 = log.snapshot();
    assert!(Arc::ptr_eq(&s1, &s2));
    log.record(recipe_draft("b"));
    assert!(!Arc::ptr_eq(&s1, &log.snapshot()));
}

#[test]
fn transitions_and_delete_rules() {
    let log = HandoffLog::new();
    let r = log.record(recipe_draft("a"));
    let s = log.record(send_draft(7));
    let n = log.record(HandoffDraft::new(
        Payload::Note { note_id: 3 },
        "add_note",
        true,
        "",
    ));
    // A pending send cannot be deleted.
    assert_eq!(log.delete(s), Err(DeleteError::Pending));
    assert!(log.approve(s));
    assert!(!log.approve(s), "approve is one-shot");
    assert!(log.finish_send(
        s,
        SendResult {
            status: Some(201),
            history_id: Some(9)
        }
    ));
    assert_eq!(log.get(s).unwrap().state, HandoffState::Sent);
    assert!(log.mark_imported(r, "a.toml"));
    assert!(!log.mark_imported(r, "a.toml"), "only a new recipe imports");
    assert!(log.sync_note(3, NoteStatus::Accepted));
    assert_eq!(log.get(n).unwrap().state, HandoffState::Accepted);
    assert_eq!(log.delete(n), Ok(Some(3)), "a note delete names the note");
    assert_eq!(log.delete(999), Err(DeleteError::NotFound));
    let pending = log.record(send_draft(8));
    assert!(log.deny(pending, DenyReason::Halted));
    assert_eq!(
        log.get(pending).unwrap().state,
        HandoffState::Denied(DenyReason::Halted)
    );
    let fresh = log.record(recipe_draft("b"));
    let notes = log.delete_finished();
    assert!(notes.is_empty());
    let left: Vec<u64> = log.snapshot().iter().map(|h| h.id).collect();
    assert_eq!(left, vec![fresh], "only what needs the operator stays");
}

#[test]
fn jsonl_round_trips_and_pending_loads_as_expired() {
    let log = HandoffLog::new();
    log.record(recipe_draft("a"));
    let s = log.record(send_draft(41));
    log.record(refusal_draft("x"));
    log.deny(log.record(send_draft(42)), DenyReason::User);
    let text = log.to_jsonl();
    let (back, report) = HandoffLog::from_jsonl_bytes(text.as_bytes());
    assert_eq!(report.loaded, 4);
    assert_eq!(report.skipped, 0);
    assert_eq!(report.expired, 1);
    let h = back.get(s).unwrap();
    assert_eq!(h.state, HandoffState::Expired, "never restored as pending");
    assert!(!back.approve(s), "an expired send can never be approved");
    assert_eq!(back.max_confirm_id(), 42);
    // Everything else survives byte for byte.
    let orig = log.snapshot();
    for o in orig.iter().filter(|o| o.id != s) {
        assert_eq!(**o, *back.get(o.id).unwrap());
    }
    // Ids continue past the largest loaded.
    assert_eq!(back.record(recipe_draft("z")), 4);
}

#[test]
fn hostile_jsonl_never_panics() {
    let log = HandoffLog::new();
    log.record(recipe_draft("a"));
    let good = log.to_jsonl();
    let mut text = Vec::new();
    text.extend_from_slice(b"{ not json\n\0\xff\xfe garbage\n");
    // An oversized line.
    text.extend_from_slice(&vec![b'x'; MAX_LINE + 10]);
    text.push(b'\n');
    // A wrong kind/state pair.
    text.extend_from_slice(
        good.replace("\"state\":\"new\"", "\"state\":\"pending\"")
            .as_bytes(),
    );
    text.extend_from_slice(good.as_bytes());
    // A duplicate id.
    text.extend_from_slice(good.as_bytes());
    // A truncated last line.
    text.extend_from_slice(&good.as_bytes()[..good.len() / 2]);
    let (back, report) = HandoffLog::from_jsonl_bytes(&text);
    assert_eq!(report.loaded, 1);
    assert_eq!(report.skipped, 6, "{report:?}");
    assert_eq!(back.snapshot().len(), 1);
    // Each skipped line is kept for the cage view, by number and reason.
    let events: Vec<(CapEventKind, String)> = back
        .cap_events()
        .iter()
        .map(|e| (e.kind, e.what.clone()))
        .collect();
    let skipped = |what: &str| (CapEventKind::Skipped, what.to_owned());
    assert_eq!(
        events,
        [
            skipped("line 1 · unreadable"),
            skipped("line 2 · unreadable"),
            skipped("line 3 · oversized"),
            skipped("line 4 · invalid"),
            skipped("line 6 · duplicate id"),
            skipped("line 7 · unreadable"),
        ]
    );
}

#[test]
fn skipped_lines_keep_only_the_newest_events() {
    let mut text = Vec::new();
    for _ in 0..(MAX_CAP_EVENTS + 20) {
        text.extend_from_slice(b"garbage\n");
    }
    let (log, report) = HandoffLog::from_jsonl_bytes(&text);
    assert_eq!(report.skipped, MAX_CAP_EVENTS + 20);
    let events = log.cap_events();
    assert_eq!(events.len(), MAX_CAP_EVENTS);
    assert_eq!(events[0].what, "line 21 · unreadable");
    assert_eq!(
        events[MAX_CAP_EVENTS - 1].what,
        format!("line {} · unreadable", MAX_CAP_EVENTS + 20)
    );
}

#[test]
fn hostile_jsonl_fields_are_recapped() {
    let log = HandoffLog::new();
    log.record(HandoffDraft::refusal(RefusalPayload {
        tool: "t".into(),
        what: "w".into(),
        why: None,
        instead: None,
        repeat: 1,
    }));
    let line = log.to_jsonl().replace(
        "\"what\":\"w\"",
        &format!("\"what\":\"{}\"", "w".repeat(MAX_LINE / 2)),
    );
    let (back, report) = HandoffLog::from_jsonl_bytes(line.as_bytes());
    assert_eq!(report.loaded, 1);
    let Payload::Refusal(r) = &back.snapshot()[0].payload else {
        panic!()
    };
    assert!(r.what.len() <= MAX_TEXT);
}

proptest::proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)) {
        let (log, report) = HandoffLog::from_jsonl_bytes(&bytes);
        proptest::prop_assert!(log.snapshot().len() <= HARD_CAP + MAX_NOTES);
        proptest::prop_assert_eq!(report.loaded, log.snapshot().len());
    }
}

#[test]
fn import_writes_a_loadable_file_and_picks_the_next_free_name() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("recipes");
    let mut r = Recipe::new("URL 2 x");
    r.operations
        .push(crate::recipe::RecipeOp::new("url-encode"));
    let card = recipe_card(&crate::recipe::share::encode_recipe(&r)).unwrap();

    let plan = plan_import(&lib, &card.name).unwrap();
    assert_eq!(plan.file_name, "url-2-x.toml");
    assert!(!plan.taken);
    let path = import_recipe(&lib, &card, &plan.file_name).unwrap();
    let (loaded, _) = crate::recipe::load(&path).unwrap();
    assert_eq!(loaded, r);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // A second import collides: the plan offers -2, a replace is refused.
    let again = plan_import(&lib, &card.name).unwrap();
    assert!(again.taken);
    assert_eq!(again.file_name, "url-2-x-2.toml");
    assert!(import_recipe(&lib, &card, "url-2-x.toml").is_err());
    import_recipe(&lib, &card, &again.file_name).unwrap();
    // A name the plan could not produce is refused: the model never picks a path.
    for bad in [
        "../evil.toml",
        "other.toml",
        "url-2-x-.toml",
        "url-2-x-2x.toml",
    ] {
        assert!(
            matches!(
                import_recipe(&lib, &card, bad),
                Err(ImportError::BadFileName)
            ),
            "{bad}"
        );
    }
}

/// A recipe handoff whose steps carry an argument of 256 control bytes each
/// (every one escapes to `\u0001`, six bytes), so its line is large.
fn bulky_recipe(steps: usize) -> HandoffDraft {
    let step = StepView {
        op: "find-replace".into(),
        args: vec![StepArg {
            key: "find".into(),
            value: "\u{1}".repeat(MAX_ARG_VALUE),
        }],
        enabled: true,
    };
    HandoffDraft::new(
        Payload::Recipe(RecipePayload {
            name: "bulky".into(),
            steps: vec![step; steps],
            share: "hexe:transmutation:v1:x".into(),
            sample: SAMPLE.into(),
            result: SampleResult::Ok {
                text: String::new(),
                truncated: false,
            },
            imported_as: None,
        }),
        "cook_recipe",
        true,
        "",
    )
}

#[test]
fn huge_saved_ids_are_refused_and_never_overflow() {
    // QA-1600: `u64::MAX` ids used to overflow `max + 1` (a debug panic at
    // engine start) and the confirm queue's `+= 1`; saturating instead would
    // have produced duplicate ids.
    let log = HandoffLog::new();
    log.record(send_draft(7));
    let line = log.to_jsonl();
    let huge_id = line.replace("\"id\":0", &format!("\"id\":{}", u64::MAX));
    let huge_confirm = line
        .replace("\"id\":0", "\"id\":1")
        .replace("\"confirm_id\":7", &format!("\"confirm_id\":{}", u64::MAX));
    let negative = line.replace("\"id\":0", "\"id\":-1");
    let text = format!("{huge_id}{huge_confirm}{negative}{line}");
    let (back, report) = HandoffLog::from_jsonl_bytes(text.as_bytes());
    assert_eq!(report.skipped, 3, "{report:?}");
    assert_eq!(report.loaded, 1);
    assert_eq!(back.max_confirm_id(), 7);
    assert_eq!(back.record(recipe_draft("next")), 1, "ids continue");

    // The largest accepted id still leaves room for the next one.
    let edge = line.replace("\"id\":0", &format!("\"id\":{MAX_ID}"));
    let (back, report) = HandoffLog::from_jsonl_bytes(edge.as_bytes());
    assert_eq!(report.loaded, 1);
    assert_eq!(back.record(recipe_draft("next")), MAX_ID + 1);
}

#[test]
fn a_file_of_many_lines_loads_in_linear_time() {
    // QA-1601: the duplicate check scanned every kept item per line.
    let log = HandoffLog::new();
    log.record(refusal_draft("t"));
    let line = log.to_jsonl();
    let mut text = String::new();
    for i in 0..40_000u64 {
        text.push_str(&line.replacen("\"id\":0", &format!("\"id\":{i}"), 1));
    }
    let started = std::time::Instant::now();
    let (back, report) = HandoffLog::from_jsonl_bytes(text.as_bytes());
    assert_eq!(report.loaded, HARD_CAP);
    assert_eq!(report.dropped, 40_000 - HARD_CAP);
    assert_eq!(back.snapshot().len(), HARD_CAP);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_handoff_too_large_to_reload_is_a_refusal() {
    // QA-1602: a line over MAX_LINE was written but skipped on the next load.
    let log = HandoffLog::new();
    let id = log.record(bulky_recipe(tools::MAX_RECIPE_STEPS));
    let h = log.get(id).unwrap();
    assert_eq!(h.kind(), HandoffKind::Refusal);
    assert_eq!(h.state, HandoffState::Refused);
    let (back, report) = HandoffLog::from_jsonl_bytes(log.to_jsonl().as_bytes());
    assert_eq!((report.loaded, report.skipped), (1, 0));
    assert_eq!(*back.get(id).unwrap(), *h);
}

#[test]
fn the_written_file_never_exceeds_the_load_cap() {
    // QA-1602: 1000 kept handoffs of up to 64 KiB each wrote a file the next
    // load refused whole (set aside: every handoff gone).
    let log = HandoffLog::new();
    let n = 160;
    let mut last = 0;
    for _ in 0..n {
        last = log.record(bulky_recipe(38));
    }
    assert_eq!(
        log.get(last).unwrap().kind(),
        HandoffKind::Recipe,
        "each line fits"
    );
    let text = log.to_jsonl();
    assert!(text.len() as u64 <= MAX_FILE, "{}", text.len());
    let (back, report) = HandoffLog::from_jsonl_bytes(text.as_bytes());
    assert_eq!(report.skipped, 0);
    assert!(report.loaded < n && report.loaded > 0, "{report:?}");
    assert!(back.get(last).is_some(), "the newest are the ones kept");
    assert_eq!(log.snapshot().len(), n, "only the file is trimmed");
}
