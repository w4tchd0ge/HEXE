//! Match and replace on the proxy (MR phase 1): the rule keys, the proxy
//! opt-in, `in_scope`, the parts of a request, the body skips, the editor's
//! writes and the shipped `no-gzip` rule; proptests over hostile requests.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::net::{Ipv4Addr, SocketAddr};

use proptest::prelude::*;

use super::rules::*;
use super::*;
use crate::net::{Protocol, Scheme};
use crate::proxy::{ExchangeContext, ExchangeId, RequestRewriter};
use crate::scope::{Scope, SharedScope};

fn api() -> Target {
    Target::new(Scheme::Https, "api.example.com", 443)
}

fn other() -> Target {
    Target::new(Scheme::Https, "elsewhere.test", 443)
}

fn set(text: &str) -> HookSet {
    HookSet {
        global: HookFile::from_toml(text).expect("parses"),
        project: HookFile::default(),
        ..HookSet::default()
    }
}

fn req(text: &str) -> HttpMessage {
    HttpMessage::request(text.as_bytes().to_vec())
}

fn text(m: &HttpMessage) -> String {
    String::from_utf8_lossy(m.as_bytes()).into_owned()
}

fn run(s: &HookSet, target: &Target, scope: Option<&Scope>, r: &HttpMessage) -> PreSend {
    s.pre_send(
        r,
        &HookCx {
            tool: &ToolSource::Proxy,
            target,
            vars: None,
            scope,
            streamed: false,
        },
    )
}

const POST: &str =
    "POST /api/me HTTP/1.1\r\nHost: api.example.com\r\nAccept-Encoding: gzip, br\r\n\
Content-Type: application/json\r\nContent-Length: 15\r\n\r\n{\"role\":\"user\"}";

fn ctx(target: Target) -> ExchangeContext {
    ExchangeContext {
        id: ExchangeId(1),
        client_addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 50_000)),
        target,
        client_protocol: Protocol::Http1,
        client_tls: false,
        rewritten_by: Vec::new(),
    }
}

#[test]
fn the_new_keys_load_and_a_body_rule_fixes_the_length_by_default() {
    let s = set(r#"
[[hook]]
id = "swap-role"
name = "Make me admin"
on = "pre-send"
tools = ["proxy"]
in_scope = true
replace = { in = "body", pattern = '"role":"user"', with = '"role":"admin"', literal = true }

[[hook]]
id = "old-style"
on = "pre-send"
replace = { pattern = "x", with = "y" }
"#);
    let h = &s.global.hooks[0];
    assert_eq!(h.title(), "Make me admin");
    assert!(h.in_scope && h.is_proxy_rule());
    let HookAction::Replace {
        fix_length,
        region,
        literal,
        ..
    } = &h.action
    else {
        panic!("replace");
    };
    assert!(*fix_length, "decision 4: a body rule fixes Content-Length");
    assert_eq!(*region, ReplaceIn::Body);
    assert!(*literal);
    assert_eq!(h.summary(), "replace \"\"role\":\"user\"\"");
    let HookAction::Replace { fix_length, .. } = &s.global.hooks[1].action else {
        panic!("replace");
    };
    assert!(!*fix_length, "the whole-request default stays off");
    assert!(!s.global.hooks[1].is_proxy_rule());
}

#[test]
fn bad_new_keys_are_refused_with_the_loaders_words() {
    for (toml, why) in [
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\nin_scope = true\nmatch = \"x\"\n",
            "`in_scope` is for pre-send hooks",
        ),
        (
            "[[hook]]\nid = \"a\"\nname = \"\"\non = \"pre-send\"\nremove_header = \"A\"\n",
            "`name` must be 1 to 80 characters",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nreplace = { in = \"body\", pattern = \"(\", with = \"\" }\n",
            "not a valid regex",
        ),
    ] {
        let err = HookFile::from_toml(toml).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
    }
    // `in` takes the four parts only.
    assert!(HookFile::from_toml(
        "[[hook]]\nid = \"a\"\non = \"pre-send\"\nreplace = { in = \"cookie\", pattern = \"x\", with = \"\" }\n"
    )
    .is_err());
}

#[test]
fn only_a_hook_naming_proxy_rewrites_proxied_traffic() {
    let s = set(r#"
[[hook]]
id = "everywhere"
on = "pre-send"
set_header = { name = "X-All", value = "1" }

[[hook]]
id = "recast-only"
on = "pre-send"
tools = ["recast"]
set_header = { name = "X-Recast", value = "1" }

[[hook]]
id = "proxy"
on = "pre-send"
tools = ["proxy", "recast"]
set_header = { name = "X-Proxy", value = "1" }
"#);
    let out = run(&s, &api(), None, &req(POST));
    assert_eq!(out.applied, ["proxy"], "decision 5: no silent change");
    // Recast still runs the hook without `tools` (unchanged).
    let recast = s.pre_send(
        &req(POST),
        &HookCx {
            tool: &ToolSource::Recast,
            target: &api(),
            vars: None,
            scope: None,
            streamed: false,
        },
    );
    assert_eq!(recast.applied, ["everywhere", "recast-only", "proxy"]);
}

#[test]
fn an_in_scope_rule_leaves_out_of_scope_requests_alone() {
    let s = set(
        "[[hook]]\nid = \"s\"\non = \"pre-send\"\ntools = [\"proxy\"]\nin_scope = true\n\
         remove_header = \"Accept-Encoding\"\n",
    );
    let scope = Scope::new().widened_for(&api()).unwrap();
    assert_eq!(run(&s, &api(), Some(&scope), &req(POST)).applied, ["s"]);
    assert!(run(&s, &other(), Some(&scope), &req(POST))
        .applied
        .is_empty());
    // Without a scope to read, an in-scope rule applies to nothing.
    assert!(run(&s, &api(), None, &req(POST)).applied.is_empty());
}

#[test]
fn a_replace_reaches_only_its_part_of_the_request() {
    let r = req("GET /a?a=a HTTP/1.1\r\nHost: a.test\r\nX-A: a\r\n\r\na=a");
    let first = req("GET /a?a=a HTTP/1.1\r\nHost: a.test\r\nX-A: a\r\n\r\na=a");
    assert_eq!(
        &r.as_bytes()[region_range(&first, ReplaceIn::FirstLine)],
        b"GET /a?a=a HTTP/1.1"
    );
    assert_eq!(
        &r.as_bytes()[region_range(&r, ReplaceIn::Headers)],
        b"Host: a.test\r\nX-A: a\r\n"
    );
    assert_eq!(&r.as_bytes()[region_range(&r, ReplaceIn::Body)], b"a=a");
    let re = regex::bytes::Regex::new("a=a").unwrap();
    let only = |region| {
        text(
            &replace_in(&r, region, &re, b"b=b", false, false)
                .unwrap()
                .unwrap(),
        )
    };
    assert_eq!(
        only(ReplaceIn::FirstLine),
        "GET /a?b=b HTTP/1.1\r\nHost: a.test\r\nX-A: a\r\n\r\na=a"
    );
    assert_eq!(
        only(ReplaceIn::Body),
        "GET /a?a=a HTTP/1.1\r\nHost: a.test\r\nX-A: a\r\n\r\nb=b"
    );
    assert_eq!(
        only(ReplaceIn::Request),
        "GET /a?b=b HTTP/1.1\r\nHost: a.test\r\nX-A: a\r\n\r\nb=b"
    );
    // Nothing to change is `None`, never a copy.
    assert!(replace_in(&r, ReplaceIn::Headers, &re, b"b", false, false)
        .unwrap()
        .is_none());
}

#[test]
fn a_body_rewrite_fixes_content_length_and_literal_copies_dollars() {
    let s = set(
        "[[hook]]\nid = \"swap\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         replace = { in = \"body\", pattern = '\"user\"', with = '\"admin$1\"', literal = true }\n",
    );
    let out = run(&s, &api(), None, &req(POST));
    assert_eq!(out.applied, ["swap"]);
    let t = text(&out.request);
    assert!(t.ends_with("{\"role\":\"admin$1\"}"), "{t}");
    assert!(t.contains("Content-Length: 18\r\n"), "{t}");
    assert!(out.request.content_length_mismatch().is_none());
    // A regex rule expands `$1`; a `.` in a literal pattern is a dot.
    let s = set(
        "[[hook]]\nid = \"re\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         replace = { in = \"first-line\", pattern = '/api/(\\w+)', with = '/v2/$1' }\n\
         [[hook]]\nid = \"lit\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         replace = { in = \"headers\", pattern = 'i.example', with = 'X', literal = true }\n",
    );
    let out = run(&s, &api(), None, &req(POST));
    assert_eq!(out.applied, ["re", "lit"]);
    let t = text(&out.request);
    assert!(
        t.starts_with("POST /v2/me HTTP/1.1\r\nHost: apX.com\r\n"),
        "{t}"
    );
}

#[test]
fn a_body_rule_skips_chunked_encoded_and_streamed_bodies() {
    let re = regex::bytes::Regex::new("x").unwrap();
    let chunked = req("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n");
    assert_eq!(
        replace_in(&chunked, ReplaceIn::Body, &re, b"y", false, false),
        Err(RuleSkip::Chunked)
    );
    let gz = req("POST / HTTP/1.1\r\nContent-Encoding: GZIP\r\nContent-Length: 1\r\n\r\nx");
    assert_eq!(
        replace_in(&gz, ReplaceIn::Body, &re, b"y", false, false),
        Err(RuleSkip::Encoded("gzip".into()))
    );
    let plain = req("POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nx");
    assert_eq!(
        replace_in(&plain, ReplaceIn::Body, &re, b"y", false, true),
        Err(RuleSkip::Streamed)
    );
    assert_eq!(
        replace_in(&plain, ReplaceIn::Request, &re, b"y", false, true),
        Err(RuleSkip::Streamed)
    );
    // A header rule still runs on a streamed request.
    let host = regex::bytes::Regex::new("Content").unwrap();
    assert!(
        replace_in(&plain, ReplaceIn::Headers, &host, b"C", false, true)
            .unwrap()
            .is_some()
    );
    // Skips are reported with the reason, the request left as it was.
    let s = set(
        "[[hook]]\nid = \"b\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         replace = { in = \"body\", pattern = \"x\", with = \"y\" }\n",
    );
    let out = run(&s, &api(), None, &chunked);
    assert!(out.applied.is_empty());
    assert_eq!(out.skipped[0].reason, "chunked");
    assert_eq!(out.request.as_bytes(), chunked.as_bytes());
}

#[test]
fn the_rewriter_reports_rules_counts_and_pauses() {
    let hooks = SharedHooks::new(set(
        "[[hook]]\nid = \"no-gzip\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         remove_header = \"Accept-Encoding\"\n\
         [[hook]]\nid = \"b\"\non = \"pre-send\"\ntools = [\"proxy\"]\n\
         replace = { in = \"body\", pattern = \"user\", with = \"admin\" }\n",
    ));
    let rules = ProxyRules::new(hooks.clone(), Some(SharedScope::default()));
    let r = req(POST);
    let rw = rules.rewrite(&ctx(api()), &r, false).expect("rewritten");
    assert_eq!(rw.rules, ["no-gzip", "b"]);
    assert!(!text(&rw.request).contains("Accept-Encoding"));
    assert!(text(&rw.request).contains("Content-Length: 16\r\n"));
    assert_eq!(rules.stats().rewritten, 1);
    // Streamed: the body rule is skipped and counted, the header rule runs.
    let rw = rules.rewrite(&ctx(api()), &r, true).expect("header rule");
    assert_eq!(rw.rules, ["no-gzip"]);
    assert_eq!(
        rules.stats().skipped.get("b"),
        Some(&(1, "streamed".to_owned()))
    );
    rules.set_paused(true);
    assert!(rules.rewrite(&ctx(api()), &r, false).is_none());
    rules.set_paused(false);
    // A disabled rule is never run.
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Global, "no-gzip", false);
        s.set_enabled(HookOrigin::Global, "b", false);
    });
    assert!(rules.rewrite(&ctx(api()), &r, false).is_none());
}

#[test]
fn a_rule_spec_round_trips_and_a_bad_one_says_why() {
    let spec = RuleSpec {
        id: "swap".into(),
        name: Some("Swap role".into()),
        enabled: true,
        in_scope: true,
        host: Some("*.example.com".into()),
        also: vec!["recast".into()],
        action: RuleAction::Replace {
            region: ReplaceIn::Body,
            pattern: "\"role\":\"user\"".into(),
            with: "\"role\":\"admin\"".into(),
            literal: true,
            fix_length: true,
        },
    };
    let hook = spec.check().expect("loads");
    assert_eq!(RuleSpec::from_hook(&hook), Some(spec.clone()));
    let bad = RuleSpec {
        action: RuleAction::Replace {
            region: ReplaceIn::Body,
            pattern: "(unclosed".into(),
            with: String::new(),
            literal: false,
            fix_length: true,
        },
        ..spec.clone()
    };
    let why = bad.check().unwrap_err();
    assert!(
        why.starts_with("`replace.pattern` is not a valid regex"),
        "{why}"
    );
    let bad = RuleSpec {
        action: RuleAction::SetHeader {
            name: "X Bad".into(),
            value: "1".into(),
        },
        ..spec
    };
    assert_eq!(
        bad.check().unwrap_err(),
        "`set_header.name` is not a header name"
    );
}

#[test]
fn the_editor_writes_keep_the_file_as_written() {
    let file = "# my rules\n\n[[hook]]\nid = \"a\" # first\non = \"pre-send\"\nremove_header = \"X-A\"\n\n\
                # the second\n[[hook]]\nid = \"b\"\non = \"pre-send\"\nremove_header = \"X-B\"\n";
    let spec = builtin_rules().remove(0);
    let added = upsert_hook_in_toml(file, &spec, None).unwrap();
    assert!(added.starts_with(file), "{added}");
    assert!(added.contains("id = \"no-gzip\""));
    assert!(added.contains("tools = [\"proxy\"]"));
    // Twice is refused by the loader's check: the id is used twice.
    assert!(upsert_hook_in_toml(&added, &spec, None)
        .unwrap_err()
        .to_string()
        .contains("used twice"));
    // Edited in place: its comment and position stay.
    let on = RuleSpec {
        enabled: true,
        ..spec.clone()
    };
    let edited = upsert_hook_in_toml(&added, &on, Some("no-gzip")).unwrap();
    let f = HookFile::from_toml(&edited).unwrap();
    assert_eq!(
        f.hooks.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        ["a", "b", "no-gzip"]
    );
    assert!(f.hooks[2].enabled);
    // Moved: `b` and `no-gzip` swap, comments travel with their tables.
    let moved = move_hook_in_toml(&edited, "no-gzip", "b").unwrap();
    let f = HookFile::from_toml(&moved).unwrap();
    assert_eq!(
        f.hooks.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        ["a", "no-gzip", "b"]
    );
    assert!(
        moved.contains("# the second\n[[hook]]\nid = \"b\""),
        "{moved}"
    );
    assert!(moved.starts_with("# my rules\n"));
    // Removed.
    let gone = remove_hook_in_toml(&moved, "no-gzip").unwrap();
    let f = HookFile::from_toml(&gone).unwrap();
    assert_eq!(f.hooks.len(), 2);
    assert!(matches!(
        remove_hook_in_toml(&gone, "no-gzip"),
        Err(HookError::NoSuchHook(_))
    ));
    // A file that does not load is never edited.
    assert!(upsert_hook_in_toml("[[hook]]\nid = 1\n", &spec, None).is_err());
    // An empty file gets its first rule.
    let first = upsert_hook_in_toml("", &spec, None).unwrap();
    assert_eq!(HookFile::from_toml(&first).unwrap().hooks.len(), 1);
}

#[test]
fn the_shipped_no_gzip_rule_is_off_and_removes_accept_encoding() {
    let spec = builtin_rules().remove(0);
    assert_eq!(spec.id, NO_GZIP);
    assert!(!spec.enabled);
    let on = RuleSpec {
        enabled: true,
        ..spec
    }
    .check()
    .unwrap();
    let s = HookSet {
        global: HookFile { hooks: vec![on] },
        project: HookFile::default(),
        ..HookSet::default()
    };
    let out = run(&s, &api(), None, &req(POST));
    assert_eq!(out.applied, [NO_GZIP]);
    assert!(out.request.header("accept-encoding").is_none());
}

fn arb_request() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..600),
        (
            "[A-Z]{1,7}",
            "[ -~]{0,40}",
            proptest::collection::vec(("[A-Za-z-]{1,12}", "[ -~]{0,30}"), 0..6),
            proptest::collection::vec(any::<u8>(), 0..200),
            any::<bool>(),
        )
            .prop_map(|(m, p, hs, body, crlf)| {
                let nl = if crlf { "\r\n" } else { "\n" };
                let mut out = format!("{m} /{p} HTTP/1.1{nl}");
                for (k, v) in hs {
                    out.push_str(&format!("{k}: {v}{nl}"));
                }
                out.push_str(&format!("Content-Length: {}{nl}{nl}", body.len()));
                let mut out = out.into_bytes();
                out.extend(body);
                out
            }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Hostile bytes are only haystacks: every part of any request is in
    /// bounds, a replace never panics, never grows past the cap and leaves
    /// every byte outside its part as it was.
    #[test]
    fn replacing_in_any_request_never_panics(
        raw in arb_request(),
        pattern in prop::sample::select(vec!["a", "[\\x00-\\xff]", "(?i)content-length", "\\r\\n", "x+"]),
        with in "[ -~]{0,8}",
        literal in any::<bool>(),
        streamed in any::<bool>(),
    ) {
        let msg = HttpMessage::request(raw.clone());
        let re = regex::bytes::RegexBuilder::new(pattern).build().unwrap();
        for region in ReplaceIn::ALL {
            let r = region_range(&msg, region);
            prop_assert!(r.start <= r.end && r.end <= raw.len());
            if let Ok(Some(out)) = replace_in(&msg, region, &re, with.as_bytes(), literal, streamed) {
                let out = out.as_bytes();
                prop_assert!(out.len() <= raw.len() + MAX_REPLACE_GROWTH);
                prop_assert_eq!(&out[..r.start], &raw[..r.start]);
                let tail = raw.len() - r.end;
                prop_assert_eq!(&out[out.len() - tail..], &raw[r.end..]);
            }
        }
    }

    /// The whole rule chain over any request, with every kind of rule on:
    /// no panic, and a body rewrite that fixed its length leaves no
    /// mismatch behind on a plainly framed request.
    #[test]
    fn the_rule_chain_over_any_request_never_panics(raw in arb_request()) {
        let s = set(
            "[[hook]]\nid = \"g\"\non = \"pre-send\"\ntools = [\"proxy\"]\nremove_header = \"Accept-Encoding\"\n\
             [[hook]]\nid = \"h\"\non = \"pre-send\"\ntools = [\"proxy\"]\nset_header = { name = \"X-T\", value = \"1\" }\n\
             [[hook]]\nid = \"b\"\non = \"pre-send\"\ntools = [\"proxy\"]\nreplace = { in = \"body\", pattern = \"[a-z]\", with = \"XY\" }\n\
             [[hook]]\nid = \"f\"\non = \"pre-send\"\ntools = [\"proxy\"]\nreplace = { in = \"first-line\", pattern = \"/\", with = \"//\" }\n",
        );
        let msg = HttpMessage::request(raw);
        let out = run(&s, &api(), None, &msg);
        if out.applied.iter().any(|a| a == "b") && out.request.header("content-length").is_some() {
            prop_assert!(out.request.content_length_mismatch().is_none()
                || out.request.headers_named("content-length").count() > 1
                || out.request.names_transfer_encoding());
        }
    }
}
