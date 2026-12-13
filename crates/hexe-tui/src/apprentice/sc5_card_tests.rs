//! SC5 §6 (QA-2645): a held `run_check` card shows the check's parameters
//! on the card itself, before its buttons, as the Ran card shows them; a
//! check without parameters shows no row, and an old persisted handoff
//! (no `params` key) still loads.

use hexe_core::apprentice::handoff::{CageNote, CheckPayload, Handoff, HandoffState, Payload};
use hexe_core::apprentice::NoteSource;

use super::cards::{card, Row};
use super::Extras;
use crate::engine::apprentice::ApprenticeSnapshot;

fn held(params: Option<&str>) -> Handoff {
    Handoff {
        id: 1,
        source: NoteSource::Apprentice,
        state: HandoffState::Pending,
        created_unix_ms: 0,
        updated_unix_ms: 0,
        asked: None,
        did: Vec::new(),
        payload: Payload::Check(CheckPayload {
            check_id: "stored-reflection".into(),
            point: "q".into(),
            request_id: 7,
            cage: CageNote::InScope,
            confirm_id: Some(1),
            result: None,
            params: params.map(str::to_owned),
        }),
    }
}

fn rows_text(h: &Handoff) -> Vec<String> {
    card(h, &ApprenticeSnapshot::default(), &Extras::default())
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Line(segs) => Some(segs.iter().map(|s| s.text.as_str()).collect()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_held_check_card_shows_its_params_before_the_buttons() {
    let rows = rows_text(&held(Some("read_url = /account/profile · token = •••")));
    assert!(
        rows.iter()
            .any(|r| r == "params  read_url = /account/profile · token = •••"),
        "{rows:?}"
    );
    let c = card(
        &held(Some("read_url = /x")),
        &ApprenticeSnapshot::default(),
        &Extras::default(),
    );
    assert!(!c.buttons.is_empty(), "the buttons follow the rows");
}

#[test]
fn a_check_without_params_has_no_params_row() {
    let rows = rows_text(&held(None));
    assert!(!rows.iter().any(|r| r.starts_with("params")), "{rows:?}");
}

#[test]
fn an_old_handoff_without_params_still_loads() {
    let v = serde_json::json!({
        "check_id": "reflected-input", "point": "q", "request_id": 7,
        "cage": "in_scope",
    });
    let k: Result<CheckPayload, _> = serde_json::from_value(v);
    assert!(k.is_ok_and(|k| k.params.is_none()));
}
