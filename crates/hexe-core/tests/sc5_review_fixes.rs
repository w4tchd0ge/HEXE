//! SC5 code-review fixes: URL-looking parameter values, and a task book
//! that cannot tell secrets apart keeps no parameter at all.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{
    absolute_url, looks_like_url, CheckParams, CheckRegistry, ScanSpec, TaskBook,
};

#[test]
fn scheme_relative_and_whitespace_led_urls_are_urls() {
    assert!(looks_like_url(b"//evil.test/p"));
    assert!(looks_like_url(b"  http://evil.test/"));
    assert!(looks_like_url(b"\tHTTPS://evil.test/"));
    assert!(!looks_like_url(b"/app/1/wall"));
    assert_eq!(
        absolute_url(b"//evil.test/p", "https"),
        "https://evil.test/p"
    );
    assert_eq!(
        absolute_url(b"  http://a.test/ ", "https"),
        "http://a.test/"
    );
}

#[test]
fn a_task_without_its_check_keeps_no_params() {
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
    spec.params = CheckParams::new().with("token", "s3cret");
    spec.check = None;
    let mut book = TaskBook::new();
    let task = book.create(spec, None, 1_000);
    let jsonl = book.to_jsonl();
    assert!(!jsonl.contains("s3cret"), "{jsonl}");
    let (back, _) = TaskBook::from_jsonl_bytes(jsonl.as_bytes());
    assert!(back.get(&task.id).expect("reloaded").spec.params.is_empty());
}
