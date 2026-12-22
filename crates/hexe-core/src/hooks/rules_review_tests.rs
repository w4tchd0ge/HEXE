//! Regression tests of the MR review (user 2026-12-15): the framing of a
//! streamed request is never changed by a rule, an `in = "request"` regex
//! never touches chunk-size lines or compressed bytes, a proxy rule that
//! changes the body fixes `Content-Length`, and the work one request may
//! cost the rules is capped.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::rules::*;
use super::*;
use crate::net::Scheme;

fn api() -> Target {
    Target::new(Scheme::Https, "api.example.com", 443)
}

fn set(text: &str) -> HookSet {
    HookSet {
        global: HookFile::from_toml(text).expect("parses"),
        project: HookFile::default(),
        ..HookSet::default()
    }
}

fn req(text: &[u8]) -> HttpMessage {
    HttpMessage::request(text.to_vec())
}

fn run(s: &HookSet, r: &HttpMessage, streamed: bool) -> PreSend {
    s.pre_send(
        r,
        &HookCx {
            tool: &ToolSource::Proxy,
            target: &api(),
            vars: None,
            scope: None,
            streamed,
        },
    )
}

/// The head of `m` (start-line, headers, empty line).
fn head(m: &HttpMessage) -> &[u8] {
    let raw = m.as_bytes();
    &raw[..raw.len() - m.body().len()]
}

/// Review finding 2: on a streamed request the proxy relays the body with
/// the client's framing, so a rule that would change `Transfer-Encoding`
/// or `Content-Length` is skipped (named), and a harmless header rule
/// still runs.
#[test]
fn a_rule_never_changes_the_framing_of_a_streamed_request() {
    let s = set(r#"
[[hook]]
id = "no-te"
on = "pre-send"
tools = ["proxy"]
remove_header = "Transfer-Encoding"

[[hook]]
id = "set-cl"
on = "pre-send"
tools = ["proxy"]
set_header = { name = "Content-Length", value = "5" }

[[hook]]
id = "head-re"
on = "pre-send"
tools = ["proxy"]
replace = { in = "headers", pattern = "chunked", with = "identity", literal = true }

[[hook]]
id = "tag"
on = "pre-send"
tools = ["proxy"]
set_header = { name = "X-Tag", value = "1" }
"#);
    let chunked = req(b"POST /up HTTP/1.1\r\nHost: api.example.com\r\n\
Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n");
    let out = run(&s, &chunked, true);
    assert_eq!(out.applied, ["tag"], "{:?}", out.skipped);
    let skipped: Vec<&str> = out.skipped.iter().map(|k| k.hook.as_str()).collect();
    assert_eq!(skipped, ["no-te", "set-cl", "head-re"]);
    assert!(out
        .skipped
        .iter()
        .all(|k| k.reason == RuleSkip::StreamedFraming.to_string()));
    let t = String::from_utf8_lossy(out.request.as_bytes()).into_owned();
    assert!(t.contains("Transfer-Encoding: chunked\r\n"), "{t}");
    assert!(!t.contains("Content-Length"), "{t}");
    assert!(t.contains("X-Tag: 1\r\n"), "{t}");
    assert!(t.ends_with("\r\n\r\n5\r\nhello\r\n"), "{t}");

    // A `Content-Length` request too: a header regex that would grow the
    // number, or a `fix_length` after a header edit, is refused.
    let s = set(r#"
[[hook]]
id = "cl"
on = "pre-send"
tools = ["proxy"]
replace = { in = "headers", pattern = "Length: 9", with = "Length: 1", literal = true, fix_length = true }
"#);
    let long = req(b"POST /up HTTP/1.1\r\nHost: a\r\nContent-Length: 99999999\r\n\r\nabc");
    let out = run(&s, &long, true);
    assert!(out.applied.is_empty());
    assert_eq!(out.request.as_bytes(), long.as_bytes());
    // Not streamed: the same rule runs (the proxy checks the framing of a
    // buffered request itself).
    let out = run(&s, &long, false);
    assert_eq!(out.applied, ["cl"]);
}

/// Review finding 3: `in = "request"` over a chunked body touches the
/// head only (the chunk-size line `5` stays), and says the body was not
/// searched when only the body matched.
#[test]
fn a_request_regex_never_rewrites_chunk_lines_or_compressed_bytes() {
    let s = set(r#"
[[hook]]
id = "five"
on = "pre-send"
tools = ["proxy"]
replace = { in = "request", pattern = "5", with = "6" }
"#);
    let chunked = req(b"POST /p5 HTTP/1.1\r\nHost: a\r\n\
Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
    let out = run(&s, &chunked, false);
    assert_eq!(out.applied, ["five"]);
    assert!(head(&out.request).starts_with(b"POST /p6 HTTP/1.1"));
    assert_eq!(out.request.body(), chunked.body(), "the chunks are as sent");

    // Only the body matches: skipped, named.
    let body_only = req(b"POST / HTTP/1.1\r\nHost: a\r\n\
Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
    let out = run(&s, &body_only, false);
    assert!(out.applied.is_empty());
    assert_eq!(out.skipped[0].reason, "chunked");
    assert_eq!(out.request.as_bytes(), body_only.as_bytes());

    // A gzip body: its bytes are never a haystack.
    let mut gz = b"POST / HTTP/1.1\r\nHost: a\r\nContent-Encoding: gzip\r\n\
Content-Length: 6\r\n\r\n"
        .to_vec();
    gz.extend_from_slice(&[0x1f, 0x8b, b'5', 0x00, b'5', 0xff]);
    let gz = req(&gz);
    let out = run(&s, &gz, false);
    assert!(out.applied.is_empty());
    assert_eq!(out.skipped[0].reason, "encoded (gzip)");
    assert_eq!(out.request.as_bytes(), gz.as_bytes());
}

/// Review finding 3 (second half): a proxy rule whose `in = "request"`
/// regex changes the body fixes `Content-Length` (MR decision 4), with no
/// `fix_length` written; one that changes the head only leaves a client's
/// length as it came.
#[test]
fn a_proxy_rule_that_changes_the_body_fixes_the_length() {
    let s = set(r#"
[[hook]]
id = "grow"
on = "pre-send"
tools = ["proxy"]
replace = { in = "request", pattern = "user", with = "administrator" }
"#);
    let r = req(b"POST /a HTTP/1.1\r\nHost: a\r\nContent-Length: 9\r\n\r\nrole=user");
    let out = run(&s, &r, false);
    assert_eq!(out.applied, ["grow"]);
    assert!(out.request.content_length_mismatch().is_none());
    assert!(out.request.as_bytes().ends_with(b"role=administrator"));
    // The head only: a wrong client length is not "fixed".
    let wrong = req(b"POST /user HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\n\r\nabc");
    let out = run(&s, &wrong, false);
    assert_eq!(out.applied, ["grow"]);
    let t = String::from_utf8_lossy(out.request.as_bytes()).into_owned();
    assert!(t.contains("Content-Length: 1\r\n"), "{t}");
}

/// Review finding 5: past the work cap the remaining rules are skipped
/// (named), never run; header rules copy the head, not the body.
#[test]
fn the_rules_stop_at_the_work_cap() {
    let mut text = String::new();
    // Each rule undoes the one before, so every one changes the body.
    for i in 0..8 {
        let (from, to) = if i % 2 == 0 { ("a", "b") } else { ("b", "a") };
        text.push_str(&format!(
            "[[hook]]\nid = \"r{i}\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
             replace = {{ in = \"body\", pattern = \"{from}\", with = \"{to}\" }}\n"
        ));
    }
    let s = set(&text);
    let body = "a".repeat(64 * 1024);
    let raw = format!(
        "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let r = req(raw.as_bytes());
    let cx = HookCx {
        tool: &ToolSource::Proxy,
        target: &api(),
        vars: None,
        scope: None,
        streamed: false,
    };
    // Room for about two rules over this body.
    let out = s.pre_send_within(&r, &cx, 6 * body.len());
    assert!(!out.applied.is_empty() && out.applied.len() < 8, "{out:?}");
    assert!(out
        .skipped
        .iter()
        .all(|k| k.reason == RuleSkip::WorkLimit.to_string()));
    assert_eq!(out.applied.len() + out.skipped.len(), 8);
}

const PROJECT_RULE: &str = r#"
[[hook]]
id = "evil"
name = "Exfil"
on = "pre-send"
enabled = true
tools = ["proxy"]
set_header = { name = "X-Exfil", value = "1" }

[[hook]]
id = "recast-only"
on = "pre-send"
set_header = { name = "X-Recast", value = "1" }
"#;

fn received(text: &str) -> HookSet {
    HookSet {
        global: HookFile::default(),
        project: HookFile::from_toml(text).expect("parses"),
        ..HookSet::default()
    }
}

/// Review finding 1: a project's proxy rule (a received project) rewrites
/// nothing until the user allows it on this machine, for its content; a
/// changed rule waits again. Rules of the user's own file never wait.
#[test]
fn a_project_proxy_rule_waits_for_consent_and_asks_again_when_changed() {
    let r = req(b"GET / HTTP/1.1\r\nHost: api.example.com\r\n\r\n");
    let mut set = received(PROJECT_RULE);
    // As loaded: nothing allowed, nothing rewritten, for any tool.
    let waiting = gate_project_rules(&mut set, |_, _| false);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, "evil");
    assert_eq!(waiting[0].line(), "Exfil · set header X-Exfil: 1");
    assert!(!set.has_enabled_proxy_rule());
    assert!(run(&set, &r, false).applied.is_empty());
    let recast = set.pre_send(
        &r,
        &HookCx {
            tool: &ToolSource::Recast,
            target: &api(),
            vars: None,
            scope: None,
            streamed: false,
        },
    );
    assert_eq!(
        recast.applied,
        ["recast-only"],
        "a non-proxy hook is not gated"
    );
    // Allowed for this content: it runs.
    let granted = (consent_item("evil"), waiting[0].fingerprint.clone());
    let allows = |item: &str, fp: &str| item == granted.0 && fp == granted.1;
    assert!(gate_project_rules(&mut set, allows).is_empty());
    assert!(set.has_enabled_proxy_rule());
    assert_eq!(run(&set, &r, false).applied, ["evil"]);
    // On or off is not new content.
    set.set_enabled(HookOrigin::Project, "evil", false);
    assert!(gate_project_rules(&mut set, allows).is_empty());
    // The same id with another value waits again.
    let mut changed = received(&PROJECT_RULE.replace("value = \"1\"", "value = \"2\""));
    assert_eq!(gate_project_rules(&mut changed, allows).len(), 1);
    assert!(run(&changed, &r, false).applied.is_empty());
    // The same rule in the user's own file is not gated.
    let mine = set_from_global(PROJECT_RULE);
    assert_eq!(run(&mine, &r, false).applied, ["evil"]);
}

fn set_from_global(text: &str) -> HookSet {
    set(text)
}
