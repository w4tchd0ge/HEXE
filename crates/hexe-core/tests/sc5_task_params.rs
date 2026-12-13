//! SC5 tests first (coordinator decision 4, 2026-12-07): a scan task keeps
//! the scan-time parameter values (`[check.params]`) it ran with, so a
//! rerun — in this session or after the task book is reloaded — runs with
//! the same values. Engine side only; the rerun form comes with UX.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{CheckParams, CheckRegistry, ScanSpec, TaskBook};

fn spec_with(params: CheckParams) -> ScanSpec {
    let msg = HttpMessage::request(b"GET /a?q=1 HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = discover_with(&msg, DiscoverOptions::default())
        .points
        .into_iter()
        .find(|p| p.name == "q")
        .expect("point q");
    let check = CheckRegistry::builtin()
        .unwrap()
        .get("reflected-input")
        .cloned()
        .unwrap();
    let mut spec = ScanSpec::new(Target::new(Scheme::Http, "127.0.0.1", 9), msg, point, check);
    spec.params = params;
    spec
}

fn given() -> CheckParams {
    CheckParams::new()
        .with("read_url", "/app/1/wall")
        .with("marker", "XYZ")
}

/// A rerun made from a task's spec keeps its values.
#[test]
fn a_rerun_keeps_the_params_it_ran_with() {
    let mut book = TaskBook::new();
    let first = book.create(spec_with(given()), None, 1_000);
    let rerun = book.create((*first.spec).clone(), Some(&first.id), 2_000);
    assert_eq!(rerun.spec.params, given());
}

/// The values survive the task book's file: a task reloaded after a
/// restart reruns with them.
#[test]
fn params_survive_the_task_book_round_trip() {
    let mut book = TaskBook::new();
    let first = book.create(spec_with(given()), None, 1_000);
    let plain = book.create(spec_with(CheckParams::new()), None, 2_000);
    let (back, _) = TaskBook::from_jsonl_bytes(book.to_jsonl().as_bytes());
    let loaded = back.get(&first.id).expect("task reloaded");
    assert_eq!(
        loaded.spec.params,
        given(),
        "unimplemented: the task book does not keep the params a task ran with"
    );
    assert!(back
        .get(&plain.id)
        .expect("reloaded")
        .spec
        .params
        .is_empty());
}
