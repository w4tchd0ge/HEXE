#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::net::Scheme;
use crate::vars::{SharedVars, VarFile, VarStore};

fn api() -> Target {
    Target::new(Scheme::Https, "api.example.com", 443)
}

fn file(text: &str) -> HookFile {
    HookFile::from_toml(text).expect("parses")
}

fn set(text: &str) -> HookSet {
    HookSet {
        global: file(text),
        project: HookFile::default(),
        ..HookSet::default()
    }
}

fn req(text: &str) -> HttpMessage {
    HttpMessage::request(text.as_bytes().to_vec())
}

fn cx<'a>(tool: &'a ToolSource, target: &'a Target) -> HookCx<'a> {
    HookCx {
        tool,
        target,
        vars: None,
        scope: None,
        streamed: false,
    }
}

fn has(m: &HttpMessage, needle: &str) -> bool {
    m.as_bytes()
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

const GET: &str = "GET /a HTTP/1.1\r\nHost: api.example.com\r\nX-Forwarded-For: 1.2.3.4\r\n\r\n";

fn problems(text: &str) -> Vec<HookProblem> {
    match HookFile::from_toml(text) {
        Err(HookError::Invalid(p)) => p,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_good_file_parses_in_order() {
    let f = file(
        r#"
# my hooks
[[hook]]
id = "pentest-header"
on = "pre-send"
host = "api.example.com"
tools = ["recast", "scanner"]
set_header = { name = "X-Pentest", value = "elisa" }

[[hook]]
id = "no-xff"
on = "pre-send"
enabled = false
remove_header = "X-Forwarded-For"

[[hook]]
id = "rewrite"
on = "pre-send"
replace = { pattern = "(?i)foo", with = "bar" }

[[hook]]
id = "stack-trace"
on = "post-receive"
match = "(?i)traceback|stack trace"
finding = { title = "Stack trace in response", severity = "low" }
"#,
    );
    let ids: Vec<&str> = f.hooks.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["pentest-header", "no-xff", "rewrite", "stack-trace"]);
    assert!(f.hooks[0].enabled);
    assert!(!f.hooks[1].enabled);
    assert_eq!(f.hooks[0].phase(), HookPhase::PreSend);
    assert_eq!(f.hooks[3].phase(), HookPhase::PostReceive);
    assert_eq!(f.hooks[0].summary(), "set X-Pentest");
    assert_eq!(f.hooks[1].summary(), "remove X-Forwarded-For");
    assert_eq!(f.hooks[3].summary(), "/(?i)traceback|stack trace/");
    match &f.hooks[3].action {
        HookAction::Flag {
            side,
            severity,
            title,
            ..
        } => {
            assert_eq!(*side, Side::Response);
            assert_eq!(*severity, Severity::Low);
            assert_eq!(title, "Stack trace in response");
        }
        other => panic!("{other:?}"),
    }
    // An empty file is no hooks.
    assert!(file("").hooks.is_empty());
}

#[test]
fn every_refusal_names_the_hook_and_its_line() {
    let cases: &[(&str, &str)] = &[
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\n",
            "exactly one of",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nremove_header = \"A\"\nreplace = { pattern = \"x\", with = \"y\" }\n",
            "exactly one of",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nremove_header = \"A\"\nmatch = \"x\"\n",
            "`match` is for post-receive",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"x\"\nset_header = { name = \"A\", value = \"b\" }\n",
            "`set_header` is for pre-send",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\n",
            "needs `match`",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"(unclosed\"\n",
            "not a valid regex",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"a*\"\n",
            "matches the empty string",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"A\", value = \"b\\r\\nX-Evil: 1\" }\n",
            "line break",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"A\\nB\", value = \"b\" }\n",
            "not a header name",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nremove_header = \"A B\"\n",
            "not a header name",
        ),
        (
            "[[hook]]\nid = \"1bad\"\non = \"pre-send\"\nremove_header = \"A\"\n",
            "`id` must be",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nhost = \"https://x\"\nremove_header = \"A\"\n",
            "`host` must be",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\ntools = [\"repeater\"]\nremove_header = \"A\"\n",
            "`tools` names `repeater`",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\ntools = []\nremove_header = \"A\"\n",
            "`tools` is empty",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"Authorization\", value = \"Bearer {{token}}\" }\n",
            "needs a `host` filter",
        ),
        (
            "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"x\"\nfinding = { title = \"\" }\n",
            "`finding.title`",
        ),
    ];
    for (text, want) in cases {
        let p = problems(text);
        assert_eq!(p.len(), 1, "{text}");
        assert_eq!(p[0].line, 1, "{text}");
        let shown = HookError::Invalid(p).to_string();
        assert!(shown.contains(want), "{text}\n→ {shown}");
        assert!(shown.starts_with("line 1, hook `"), "{shown}");
    }
}

#[test]
fn zero_width_patterns_are_refused() {
    // QA-3025: the empty-input check alone passed `\b` -- it matches no
    // boundary in `b""` but an empty span at every word boundary of a real
    // request, so `replace` inserted `with` at each one.
    for (pattern, why) in [
        (r"\b", "empty span"),
        (r"a*\b", "empty span"),
        (r"(?:\b|)", "empty"),
        (r"\B", "empty"),
        (r"(?m)^", "empty"),
        (r"$", "empty"),
        (r"a*", "empty"),
        (r"a?", "empty"),
        // Look-around is not supported by the regex engine at all.
        (r"(?=a)", "not a valid regex"),
    ] {
        let text = format!(
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\n\
             replace = {{ pattern = '{pattern}', with = \"x\" }}\n"
        );
        let p = problems(&text);
        assert_eq!(p.len(), 1, "{pattern}");
        assert!(p[0].why.contains(why), "{pattern} -> {}", p[0].why);
    }
    // A post-receive `match` goes through the same `compile`.
    let p = problems("[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = '\\b'\n");
    assert!(p[0].why.contains("empty span"), "{}", p[0].why);
}

#[test]
fn patterns_with_boundaries_next_to_content_still_compile() {
    // Zero-width assertions are legitimate when the match consumes bytes.
    for pattern in [
        r"foo",
        r"\bfoo\b",
        r"(?m)^foo",
        r"a+\b",
        r"(?i)traceback|stack trace",
    ] {
        let text = format!(
            "[[hook]]\nid = \"a\"\non = \"pre-send\"\n\
             replace = {{ pattern = '{pattern}', with = \"x\" }}\n"
        );
        match HookFile::from_toml(&text) {
            Ok(f) => assert_eq!(f.hooks.len(), 1, "{pattern}"),
            Err(e) => panic!("{pattern} refused: {e}"),
        }
    }
    // A literal replace escapes the pattern first, so `\b` is plain text.
    let text = "[[hook]]\nid = \"a\"\non = \"pre-send\"\n\
                replace = { pattern = '\\b', with = \"x\", literal = true }\n";
    assert_eq!(file(text).hooks.len(), 1);
}

#[test]
fn one_bad_hook_refuses_the_file_and_every_bad_one_is_listed() {
    let text = "[[hook]]\nid = \"good\"\non = \"pre-send\"\nremove_header = \"A\"\n\n\
                [[hook]]\nid = \"bad\"\non = \"pre-send\"\n\n\
                [[hook]]\nid = \"good\"\non = \"pre-send\"\nremove_header = \"B\"\n\n\
                [[hook]]\nid = \"worse\"\non = \"post-receive\"\nmatch = \"(\"\n";
    let p = problems(text);
    let lines: Vec<usize> = p.iter().map(|p| p.line).collect();
    assert_eq!(lines, [6, 10, 15]);
    assert!(p[1].why.contains("used twice"));
    let shown = HookError::Invalid(p).to_string();
    assert!(shown.contains("hook `bad`"), "{shown}");
    assert!(shown.contains("hook `worse`"), "{shown}");
}

#[test]
fn syntax_unknown_keys_and_caps_are_refused() {
    assert!(matches!(
        HookFile::from_toml("[[hook]]\nid = \"a\"\non = \"pre-send\"\nremove_header = \"A\"\nbogus = 1\n"),
        Err(HookError::Parse(e)) if e.contains("bogus")
    ));
    assert!(matches!(
        HookFile::from_toml("[[hook]]\nid = \"a\"\non = \"sometimes\"\n"),
        Err(HookError::Parse(_))
    ));
    assert!(matches!(
        HookFile::from_toml("[other]\nx = 1\n"),
        Err(HookError::Parse(_))
    ));
    assert!(matches!(
        HookFile::from_toml("[[hook]\n"),
        Err(HookError::Parse(_))
    ));
    assert_eq!(
        HookFile::from_toml(&"#".repeat(MAX_FILE + 1)).err(),
        Some(HookError::TooLarge)
    );
    let many: String = (0..=MAX_HOOKS)
        .map(|i| format!("[[hook]]\nid = \"h{i}\"\non = \"pre-send\"\nremove_header = \"A\"\n"))
        .collect();
    assert_eq!(HookFile::from_toml(&many).err(), Some(HookError::TooMany));
    let long = format!(
        "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"{}\"\n",
        "a".repeat(MAX_PATTERN + 1)
    );
    assert!(problems(&long)[0].why.contains("longer than"));
    // A pattern that compiles past the size limit is refused, not built.
    let huge = "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"(\\\\w{100}){100}\"\n";
    assert!(problems(huge)[0].why.contains("not a valid regex"));
}

#[test]
fn pre_send_actions_are_byte_exact() {
    let tool = ToolSource::Recast;
    let t = api();
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nset_header = { name = \"X-Pentest\", value = \"elisa\" }\n",
    );
    let out = s.pre_send(&req(GET), &cx(&tool, &t));
    assert_eq!(
        out.request.as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: api.example.com\r\nX-Forwarded-For: 1.2.3.4\r\nX-Pentest: elisa\r\n\r\n"
    );
    assert_eq!(out.applied, ["h"]);
    // An existing header is set in place, keeping its name's casing.
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nset_header = { name = \"x-forwarded-for\", value = \"127.0.0.1\" }\n",
    );
    let out = s.pre_send(&req(GET), &cx(&tool, &t));
    assert_eq!(
        out.request.as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: api.example.com\r\nX-Forwarded-For: 127.0.0.1\r\n\r\n"
    );
    let s = set("[[hook]]\nid = \"h\"\non = \"pre-send\"\nremove_header = \"x-forwarded-for\"\n");
    let out = s.pre_send(&req(GET), &cx(&tool, &t));
    assert_eq!(
        out.request.as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: api.example.com\r\n\r\n"
    );
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nreplace = { pattern = \"/(a)\", with = \"/$1$1\" }\n",
    );
    let out = s.pre_send(&req(GET), &cx(&tool, &t));
    assert!(out.request.as_bytes().starts_with(b"GET /aa HTTP/1.1\r\n"));
}

#[test]
fn nothing_applied_returns_the_same_buffer() {
    let tool = ToolSource::Recast;
    let t = api();
    let s = set(
        "[[hook]]\nid = \"r\"\non = \"pre-send\"\nremove_header = \"X-Absent\"\n\
         [[hook]]\nid = \"q\"\non = \"pre-send\"\nreplace = { pattern = \"nomatch\", with = \"x\" }\n",
    );
    let original = req(GET);
    let out = s.pre_send(&original, &cx(&tool, &t));
    assert!(out.applied.is_empty());
    assert_eq!(
        out.request.as_bytes().as_ptr(),
        original.as_bytes().as_ptr()
    );
}

#[test]
fn a_replace_can_fix_the_length_when_asked() {
    let tool = ToolSource::Recast;
    let t = api();
    let body = "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nx=foo";
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nreplace = { pattern = \"foo\", with = \"longer\", fix_length = true }\n",
    );
    let out = s.pre_send(&req(body), &cx(&tool, &t));
    assert_eq!(
        out.request.as_bytes(),
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 8\r\n\r\nx=longer"
    );
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nreplace = { pattern = \"foo\", with = \"longer\" }\n",
    );
    let out = s.pre_send(&req(body), &cx(&tool, &t));
    assert!(out
        .request
        .as_bytes()
        .windows(17)
        .any(|w| w == b"Content-Length: 5"));
}

/// QA-2453: a `replace` whose replacement is long and matches every byte
/// would multiply the request (8 KiB per byte of a 1 MiB body is 8 GiB,
/// built on the UI thread by a single cast); past the growth cap it is
/// skipped and reported, never built. Captures still expand as before.
#[test]
fn a_replace_that_would_blow_up_the_request_is_skipped() {
    let tool = ToolSource::Recast;
    let t = api();
    let with = "y".repeat(MAX_VALUE);
    let s = set(&format!(
        "[[hook]]\nid = \"bomb\"\non = \"pre-send\"\nreplace = {{ pattern = \"x\", with = \"{with}\" }}\n"
    ));
    let body = format!(
        "POST / HTTP/1.1\r\nHost: a\r\n\r\n{}",
        "x".repeat(1024 * 1024)
    );
    let original = req(&body);
    let out = s.pre_send(&original, &cx(&tool, &t));
    assert!(out.applied.is_empty(), "{:?}", out.applied);
    assert_eq!(out.request.as_bytes(), original.as_bytes());
    assert_eq!(out.skipped.len(), 1);
    assert!(
        out.skipped[0].reason.contains("grow the request"),
        "{:?}",
        out.skipped[0]
    );
    // Under the cap it applies, with `$1` / `${name}` / `$$` expanded.
    let s = set(
        "[[hook]]\nid = \"h\"\non = \"pre-send\"\nreplace = { pattern = \"/(?P<v>v1)/(a)\", with = \"/${v}-$2-$$/\" }\n",
    );
    let out = s.pre_send(
        &req("GET /v1/a HTTP/1.1\r\nHost: a\r\n\r\n"),
        &cx(&tool, &t),
    );
    assert_eq!(
        out.request.as_bytes(),
        b"GET /v1-a-$/ HTTP/1.1\r\nHost: a\r\n\r\n"
    );
}

#[test]
fn hooks_run_in_order_global_then_project() {
    let tool = ToolSource::Recast;
    let t = api();
    let s = HookSet {
        global: file(
            "[[hook]]\nid = \"one\"\non = \"pre-send\"\nset_header = { name = \"X-Order\", value = \"1\" }\n\
             [[hook]]\nid = \"two\"\non = \"pre-send\"\nreplace = { pattern = \"X-Order: 1\", with = \"X-Order: 12\" }\n",
        ),
        project: file(
            "[[hook]]\nid = \"three\"\non = \"pre-send\"\nreplace = { pattern = \"X-Order: 12\", with = \"X-Order: 123\" }\n",
        ),
..HookSet::default()
};
    let out = s.pre_send(&req(GET), &cx(&tool, &t));
    assert_eq!(out.applied, ["one", "two", "three"]);
    assert!(out
        .request
        .as_bytes()
        .windows(14)
        .any(|w| w == b"X-Order: 123\r\n"));
    let order: Vec<(HookOrigin, &str)> = s.iter().map(|(o, h)| (o, h.id.as_str())).collect();
    assert_eq!(
        order,
        [
            (HookOrigin::Global, "one"),
            (HookOrigin::Global, "two"),
            (HookOrigin::Project, "three")
        ]
    );
}

#[test]
fn host_and_tool_filters_and_the_toggle() {
    let t = api();
    let other = Target::new(Scheme::Https, "www.example.org", 443);
    let sub = Target::new(Scheme::Https, "a.b.example.com", 443);
    let apex = Target::new(Scheme::Https, "example.com", 443);
    let mut s = set(
        "[[hook]]\nid = \"exact\"\non = \"pre-send\"\nhost = \"API.example.com\"\n\
         set_header = { name = \"X-Exact\", value = \"1\" }\n\
         [[hook]]\nid = \"wild\"\non = \"pre-send\"\nhost = \"*.example.com\"\n\
         set_header = { name = \"X-Wild\", value = \"1\" }\n\
         [[hook]]\nid = \"scan\"\non = \"pre-send\"\ntools = [\"scanner\"]\n\
         set_header = { name = \"X-Scan\", value = \"1\" }\n",
    );
    let recast = ToolSource::Recast;
    let scanner = ToolSource::Scanner;
    let applied = |s: &HookSet, tool: &ToolSource, target: &Target| {
        s.pre_send(&req(GET), &cx(tool, target)).applied
    };
    assert_eq!(applied(&s, &recast, &t), ["exact", "wild"]);
    assert_eq!(applied(&s, &scanner, &t), ["exact", "wild", "scan"]);
    assert!(applied(&s, &recast, &other).is_empty());
    assert_eq!(applied(&s, &recast, &sub), ["wild"]);
    assert!(
        applied(&s, &recast, &apex).is_empty(),
        "*. is subdomains only"
    );
    // A disabled hook does not run.
    assert!(s.set_enabled(HookOrigin::Global, "wild", false));
    assert_eq!(applied(&s, &recast, &t), ["exact"]);
    assert!(!s.set_enabled(HookOrigin::Project, "wild", true));
    assert!(!s.has_enabled(HookPhase::PostReceive));
}

fn vars_with_token() -> SharedVars {
    let mut global = VarFile::default();
    global.set(None, "token", "secret-1").expect("set");
    global.set(None, "evil", "x\r\nX-Injected: 1").expect("set");
    SharedVars::new(VarStore {
        global,
        project: VarFile::default(),
    })
}

#[test]
fn variables_fill_in_only_for_a_hook_with_a_host_filter() {
    let vars = vars_with_token();
    let tool = ToolSource::Recast;
    let t = api();
    let s = set(
        "[[hook]]\nid = \"auth\"\non = \"pre-send\"\nhost = \"api.example.com\"\n\
         set_header = { name = \"Authorization\", value = \"Bearer {{token}} {{7*7}} {{target.host}}\" }\n",
    );
    let c = HookCx {
        tool: &tool,
        target: &t,
        vars: Some(&vars),
        scope: None,
        streamed: false,
    };
    let out = s.pre_send(&req(GET), &c);
    assert!(
        has(
            &out.request,
            "\r\nAuthorization: Bearer secret-1 {{7*7}} api.example.com\r\n"
        ),
        "{:?}",
        String::from_utf8_lossy(out.request.as_bytes())
    );
    // Without a host filter a user variable is refused at load...
    assert!(problems(
        "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"A\", value = \"{{token}}\" }\n"
    )[0]
    .why
    .contains("needs a `host` filter"));
    // ...while `target.*` and a non-name stay as they are (sent verbatim).
    let s = set(
        "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"A\", value = \"{{target.host}} {{7*7}}\" }\n",
    );
    let out = s.pre_send(&req(GET), &c);
    assert!(has(&out.request, "\r\nA: {{target.host}} {{7*7}}\r\n"));
}

#[test]
fn a_variable_with_a_line_break_skips_the_hook() {
    let vars = vars_with_token();
    let tool = ToolSource::Recast;
    let t = api();
    let s = set(
        "[[hook]]\nid = \"evil\"\non = \"pre-send\"\nhost = \"api.example.com\"\n\
         set_header = { name = \"X-A\", value = \"{{evil}}\" }\n\
         [[hook]]\nid = \"fine\"\non = \"pre-send\"\nset_header = { name = \"X-B\", value = \"1\" }\n",
    );
    let c = HookCx {
        tool: &tool,
        target: &t,
        vars: Some(&vars),
        scope: None,
        streamed: false,
    };
    let out = s.pre_send(&req(GET), &c);
    assert_eq!(out.applied, ["fine"]);
    assert_eq!(out.skipped.len(), 1);
    assert_eq!(out.skipped[0].hook, "evil");
    assert!(!has(&out.request, "X-Injected"));
    // The shared set reports the skip to its sink.
    let shared = SharedHooks::new(s);
    let got = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = got.clone();
    shared.set_sink(Arc::new(move |r| sink.lock().unwrap().push(r)));
    let out = shared.pre_send(&req(GET), &c);
    assert_eq!(out.applied, ["fine"]);
    assert!(matches!(
        got.lock().unwrap().as_slice(),
        [HookReport::Skipped(HookSkip { hook, .. })] if hook == "evil"
    ));
}

#[test]
fn post_receive_flags_the_first_match_with_its_span() {
    let s = set(
        "[[hook]]\nid = \"trace\"\non = \"post-receive\"\nmatch = \"(?i)stack trace\"\n\
         finding = { title = \"Stack trace\", severity = \"low\" }\n\
         [[hook]]\nid = \"req\"\non = \"post-receive\"\nin = \"request\"\nmatch = \"X-Forwarded\"\n\
         [[hook]]\nid = \"off\"\non = \"post-receive\"\nenabled = false\nmatch = \"HTTP\"\n\
         [[hook]]\nid = \"other\"\non = \"post-receive\"\nhost = \"elsewhere.test\"\nmatch = \"HTTP\"\n",
    );
    let resp = b"HTTP/1.1 500 Oops\r\n\r\nA Stack Trace here, stack trace there";
    let flags = s.post_receive(&ToolSource::Proxy, &api(), GET.as_bytes(), Some(resp));
    assert_eq!(flags.len(), 2);
    assert_eq!(flags[0].hook, "trace");
    assert_eq!(flags[0].side, Side::Response);
    assert_eq!(flags[0].severity, Severity::Low);
    assert_eq!(&resp[flags[0].span.clone()], b"Stack Trace");
    assert_eq!(flags[1].hook, "req");
    assert_eq!(flags[1].side, Side::Request);
    assert_eq!(flags[1].title, "Hook req matched");
    assert_eq!(&GET.as_bytes()[flags[1].span.clone()], b"X-Forwarded");
    // No response: a response hook has nothing to look at.
    let flags = s.post_receive(&ToolSource::Proxy, &api(), GET.as_bytes(), None);
    assert_eq!(flags.len(), 1);
    // Past the scan limit nothing is flagged.
    let mut big = vec![b'a'; SCAN_LIMIT];
    big.extend_from_slice(b"stack trace");
    let flags = s.post_receive(
        &ToolSource::Proxy,
        &api(),
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&big),
    );
    assert!(flags.is_empty());
}

#[test]
fn the_observer_reports_flags_with_the_row() {
    let shared = SharedHooks::new(set(
        "[[hook]]\nid = \"trace\"\non = \"post-receive\"\nmatch = \"boom\"\n",
    ));
    let got = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = got.clone();
    shared.set_sink(Arc::new(move |r| sink.lock().unwrap().push(r)));
    let obs = HookObserver::new(shared.clone());
    use crate::history::InsertObserver;
    obs.observe_insert(
        HistoryId(7),
        &ToolSource::Recast,
        &api(),
        b"GET /",
        Some(b"x boom"),
    );
    obs.observe_insert(
        HistoryId(8),
        &ToolSource::Recast,
        &api(),
        b"GET /",
        Some(b"fine"),
    );
    match got.lock().unwrap().as_slice() {
        [HookReport::Flagged { row, flag }] => {
            assert_eq!(*row, HistoryId(7));
            assert_eq!(flag.span, 2..6);
        }
        other => panic!("{other:?}"),
    }
    // Disabled: nothing.
    shared.update(|s| {
        s.set_enabled(HookOrigin::Global, "trace", false);
    });
    obs.observe_insert(
        HistoryId(9),
        &ToolSource::Recast,
        &api(),
        b"GET /",
        Some(b"boom"),
    );
    assert_eq!(got.lock().unwrap().len(), 1);
}

#[test]
fn toggling_keeps_the_file_as_written() {
    let text = "# my hooks, keep this\n\
                [[hook]]\n\
                id = \"a\"          # the first\n\
                on = \"pre-send\"\n\
                enabled = true    # on for now\n\
                remove_header = \"A\"\n\
                \n\
                # second\n\
                [[hook]]\n\
                id = \"b\"\n\
                on = \"post-receive\"\n\
                match = \"x\"\n";
    let off = set_enabled_in_toml(text, "a", false).expect("edits");
    // Only the value's bytes change; its spacing and comment stay.
    assert_eq!(off, text.replace("enabled = true", "enabled = false"));
    // A hook without `enabled` gains it at the end of its table.
    let b_off = set_enabled_in_toml(text, "b", false).expect("edits");
    assert_eq!(b_off, format!("{text}enabled = false\n"));
    let f = file(&b_off);
    assert!(f.hooks[0].enabled && !f.hooks[1].enabled);
    // And back on, only the value changes.
    let on = set_enabled_in_toml(&off, "a", true).expect("edits");
    assert_eq!(on, text);
    // Inline-array form too.
    let inline = "hook = [ { id = \"x\", on = \"pre-send\", remove_header = \"A\" } ]\n";
    let got = set_enabled_in_toml(inline, "x", false).expect("edits");
    assert!(!file(&got).hooks[0].enabled, "{got}");
    // Refusals: no such hook; a file that does not load is not edited.
    assert_eq!(
        set_enabled_in_toml(text, "zzz", true),
        Err(HookError::NoSuchHook("zzz".into()))
    );
    assert!(matches!(
        set_enabled_in_toml("[[hook]]\nid = \"a\"\non = \"pre-send\"\n", "a", true),
        Err(HookError::Invalid(_))
    ));
}

#[test]
fn hostile_input_never_panics() {
    let samples = [
        "\u{0}",
        "[[hook]]\nid = \"\u{202e}\"\non = \"pre-send\"\nremove_header = \"A\"\n",
        "[[hook]]\nid = 1\n",
        "hook = 3\n",
        "hook = [1, 2]\n",
        "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"\\\\\"\n",
        "[[hook]]\nid = \"a\"\non = \"post-receive\"\nmatch = \"(?x)\"\n",
        "[[hook]]\nid = \"a\"\non = \"pre-send\"\nset_header = { name = \"A\", value = \"\u{0}\" }\n",
    ];
    for s in samples {
        let _ = HookFile::from_toml(s);
        let _ = set_enabled_in_toml(s, "a", true);
    }
}
