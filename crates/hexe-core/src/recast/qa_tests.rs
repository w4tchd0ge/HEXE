//! QA review tests for the Recast core (D1–D3, E2/E4): the tab/set state
//! machine under random operation sequences, shell safety of `to_curl`
//! against real shells, curl-paste policy for hostile input, raw paste and
//! untrusted project files.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::process::Command;
use std::time::{Duration, SystemTime};

use proptest::prelude::*;

use super::engine::{RecastEvent, SendSummary};
use super::shell;
use super::*;
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

fn target() -> Target {
    Target::new(Scheme::Https, "a.example", 443)
}

fn req(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: a.example\r\n\r\n"))
}

fn item_for(request: HttpMessage, status: u16) -> HistoryItem {
    let mut i = HistoryItem::new(SystemTime::UNIX_EPOCH, target(), request);
    i.response = Some(HttpMessage::response(format!(
        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n"
    )));
    i
}

fn completed(tab: TabId, send: SendId, item: HistoryItem) -> RecastEvent {
    RecastEvent::Completed {
        tab,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: 0,
            elapsed: Duration::ZERO,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    }
}

// ---- tab state machine -------------------------------------------------------

#[test]
fn resending_an_entry_keeps_the_unsent_drafts_response() {
    let mut tab = RecastTab::from_message(req("/0"), target());
    tab.begin_send(SendId(1)).unwrap();
    assert!(tab.finish_send(SendId(1), Some(item_for(req("/0"), 200))));
    // Fork a draft from entry 0, which carries entry 0's response.
    tab.history_prev();
    tab.set_request(req("/draft"));
    assert_eq!(tab.response().unwrap().status_code(), Some(200));
    // Re-send entry 0 from history.
    tab.show(Some(0));
    tab.begin_send(SendId(2)).unwrap();
    assert!(tab.finish_send(SendId(2), Some(item_for(req("/0"), 500))));
    assert_eq!(tab.view(), HistoryView::Entry(1));
    assert!(tab.has_draft());
    assert_eq!(tab.history_next(), HistoryNav::Moved(HistoryView::Draft));
    assert_eq!(tab.request(), &req("/draft"));
    assert_eq!(
        tab.response().unwrap().status_code(),
        Some(200),
        "the draft's response is not replaced by the re-sent entry's"
    );
}

#[test]
fn same_event_applied_twice_is_idempotent() {
    let mut set = RecastSet::new();
    let id = set.open_message(req("/"), target());
    set.tab_mut(id).unwrap().begin_send(SendId(7)).unwrap();
    let ev = completed(id, SendId(7), item_for(req("/"), 200));
    assert!(set.apply(&ev));
    assert!(!set.apply(&ev), "second apply is stale");
    assert_eq!(set.tab(id).unwrap().history().len(), 1);
    let cancelled = RecastEvent::Cancelled {
        tab: id,
        send: SendId(7),
    };
    assert!(!set.apply(&cancelled));
    // Events for a closed tab are ignored.
    set.tab_mut(id).unwrap().begin_send(SendId(8)).unwrap();
    set.close(id);
    assert!(!set.apply(&completed(id, SendId(8), item_for(req("/"), 200))));
}

#[test]
fn completion_after_cancel_request_still_records() {
    // Cancel was requested but the response won the race: the Completed
    // event is the only one that arrives and it is recorded.
    let mut tab = RecastTab::from_message(req("/"), target());
    tab.begin_send(SendId(1)).unwrap();
    assert!(tab.cancel_send());
    assert!(tab.is_sending(), "still in flight until the event lands");
    assert!(tab.finish_send(SendId(1), Some(item_for(req("/"), 200))));
    assert!(!tab.is_sending());
    assert_eq!(tab.history().len(), 1);
}

#[derive(Debug, Clone)]
enum Op {
    Edit(u8),
    Prev,
    Next,
    Show(Option<usize>),
    Begin,
    Complete,
    Fail,
    Cancel,
    Stale(u64),
    Replay,
    Rename(String),
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        any::<u8>().prop_map(Op::Edit),
        Just(Op::Prev),
        Just(Op::Next),
        prop::option::of(0usize..8).prop_map(Op::Show),
        Just(Op::Begin),
        Just(Op::Complete),
        Just(Op::Fail),
        Just(Op::Cancel),
        any::<u64>().prop_map(Op::Stale),
        Just(Op::Replay),
        "[ a-z\t]{0,6}".prop_map(Op::Rename),
    ]
}

fn view_in_range(tab: &RecastTab) -> bool {
    match tab.view() {
        HistoryView::Draft => true,
        HistoryView::Entry(i) => i < tab.history().len(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Random operation sequences on one tab: the view stays in range, at
    /// most one send is in flight, send ids are never reused, only the
    /// in-flight id is accepted, history only grows by one per accepted
    /// completion, and replaying an event changes nothing.
    #[test]
    fn tab_state_machine(ops in prop::collection::vec(arb_op(), 0..60)) {
        let mut set = RecastSet::new();
        let id = set.open_message(req("/start"), target());
        let mut next_send = 1u64;
        let mut used = HashSet::new();
        let mut last_event: Option<RecastEvent> = None;
        for op in ops {
            let before = set.tab(id).unwrap().clone();
            let tab = set.tab_mut(id).unwrap();
            match op {
                Op::Edit(b) => {
                    let shown_entry = matches!(tab.view(), HistoryView::Entry(_));
                    let out = tab.set_request(req(&format!("/e{b}")));
                    prop_assert_eq!(matches!(out, EditOutcome::Forked { .. }), shown_entry);
                    prop_assert_eq!(tab.view(), HistoryView::Draft);
                    prop_assert!(tab.has_draft());
                    prop_assert_eq!(tab.history(), before.history(), "edits never touch history");
                }
                Op::Prev => { tab.history_prev(); }
                Op::Next => { tab.history_next(); }
                Op::Show(i) => {
                    let ok = tab.show(i);
                    prop_assert_eq!(ok, i.is_none_or(|i| i < before.history().len()));
                }
                Op::Begin => {
                    let send = SendId(next_send);
                    next_send += 1;
                    prop_assert!(used.insert(send), "send id reused");
                    match tab.begin_send(send) {
                        Ok(spec) => {
                            prop_assert!(!before.is_sending());
                            prop_assert_eq!(&spec.request, before.request(), "sends what is shown");
                            prop_assert_eq!(tab.sending(), Some(send));
                        }
                        Err(RecastError::AlreadySending(_)) => {
                            prop_assert!(before.is_sending());
                            prop_assert_eq!(tab.sending(), before.sending());
                        }
                        Err(e) => prop_assert!(false, "unexpected {e}"),
                    }
                }
                Op::Complete | Op::Fail | Op::Cancel => {
                    let Some(send) = tab.sending() else { continue };
                    let ev = match op {
                        Op::Cancel => RecastEvent::Cancelled { tab: id, send },
                        _ => completed(id, send, item_for(req("/sent"), 200)),
                    };
                    prop_assert!(set.apply(&ev));
                    let tab = set.tab(id).unwrap();
                    prop_assert!(!tab.is_sending());
                    let grew = usize::from(!matches!(op, Op::Cancel));
                    prop_assert_eq!(tab.history().len(), before.history().len() + grew);
                    last_event = Some(ev);
                }
                Op::Stale(n) => {
                    if tab.sending() == Some(SendId(n)) { continue; }
                    prop_assert!(!tab.finish_send(SendId(n), Some(item_for(req("/x"), 1))));
                    prop_assert!(!tab.finish_send(SendId(n), None));
                    prop_assert_eq!(tab.history().len(), before.history().len());
                    prop_assert_eq!(tab.sending(), before.sending());
                }
                Op::Replay => {
                    if let Some(ev) = &last_event {
                        // A replayed event never matches: ids are not reused.
                        prop_assert!(!set.apply(ev));
                        prop_assert_eq!(set.tab(id).unwrap().history().len(), before.history().len());
                    }
                }
                Op::Rename(t) => {
                    tab.rename(Some(t.clone()));
                    prop_assert_eq!(tab.has_custom_title(), !t.trim().is_empty());
                }
            }
            let tab = set.tab(id).unwrap();
            prop_assert!(view_in_range(tab), "{:?} with {} entries", tab.view(), tab.history().len());
            prop_assert!(tab.has_draft() || !tab.history().is_empty());
            // Round-tripping through a project file keeps the invariants.
            let back: RecastSet = serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap();
            prop_assert!(view_in_range(back.tab(id).unwrap()));
            prop_assert!(!back.tab(id).unwrap().is_sending());
        }
    }

    /// Random set operations: ids stay unique and non-zero, the active index
    /// stays in range, and closed ids are never handed out again.
    #[test]
    fn set_state_machine(ops in prop::collection::vec((0u8..7, 0usize..6, -3isize..3), 0..60)) {
        let mut set = RecastSet::new();
        let mut ever = HashSet::new();
        for (op, n, d) in ops {
            let pick = set.tabs().get(n % set.len().max(1)).map(RecastTab::id);
            match (op, pick) {
                (0, _) => { prop_assert!(ever.insert(set.open_blank())); }
                (1, _) => { prop_assert!(ever.insert(set.open_message(req("/"), target()))); }
                (2, Some(id)) => { set.close(id); }
                (3, Some(id)) => { prop_assert!(ever.insert(set.duplicate(id).unwrap())); }
                (4, Some(id)) => { set.move_by(id, d); }
                (5, _) => { set.next_tab(); }
                (6, _) => { set.prev_tab(); }
                _ => {}
            }
            let ids: HashSet<_> = set.tabs().iter().map(RecastTab::id).collect();
            prop_assert_eq!(ids.len(), set.len());
            prop_assert!(!ids.contains(&TabId(0)));
            prop_assert_eq!(set.active_index().is_some(), !set.is_empty());
            prop_assert!(set.active_index().is_none_or(|a| a < set.len()));
            let back: RecastSet = serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap();
            prop_assert_eq!(back.active_id(), set.active_id());
        }
    }
}

// ---- persistence of untrusted project files ----------------------------------

fn b64(s: impl AsRef<[u8]>) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(s)
}

#[test]
fn ids_near_u64_max_do_not_collide() {
    let msg = b64("GET / HTTP/1.1\r\n\r\n");
    let max = u64::MAX;
    let json = format!(
        r#"{{"tabs":[
            {{"id":{max},"request":"{msg}"}},
            {{"id":0,"request":"{msg}"}},
            {{"id":{max},"request":"{msg}"}}
        ],"active":{max},"next_id":{max}}}"#
    );
    let mut set: RecastSet = serde_json::from_str(&json).unwrap();
    let mut ids: Vec<_> = set.tabs().iter().map(RecastTab::id).collect();
    for _ in 0..3 {
        ids.push(set.open_blank());
    }
    let unique: HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    assert_eq!(set.active_index(), Some(5), "the last opened tab");
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    assert_eq!(set.active_index(), Some(0), "active survives renumbering");
    // `next_id` a little below the maximum: new tabs must not collide either.
    let near = u64::MAX - 3;
    let json = format!(r#"{{"tabs":[{{"id":7,"request":"{msg}"}}],"next_id":{near}}}"#);
    let mut set: RecastSet = serde_json::from_str(&json).unwrap();
    let mut ids: Vec<_> = set.tabs().iter().map(RecastTab::id).collect();
    for _ in 0..8 {
        ids.push(set.open_blank());
    }
    let unique: HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
}

#[test]
fn hostile_project_files_are_rejected_or_sanitised() {
    let msg = b64("GET / HTTP/1.1\r\n\r\n");
    // Huge (1 MiB decoded) messages decode without blowing up.
    let big = b64(vec![b'A'; 1 << 20]);
    let json = format!(r#"{{"tabs":[{{"id":1,"request":"{big}","response":"{big}"}}]}}"#);
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    assert_eq!(set.tabs()[0].draft().len(), 1 << 20);
    // Deep nesting hits serde_json's recursion limit, not the stack.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(serde_json::from_str::<RecastSet>(&deep).is_err());
    let deep = format!(
        r#"{{"tabs":[{{"id":1,"request":"{msg}","title":{}}}]}}"#,
        "[".repeat(10_000)
    );
    assert!(serde_json::from_str::<RecastSet>(&deep).is_err());
    // Wrong types, negative/huge ids, unknown enum variants.
    for bad in [
        r#"{"tabs":[{"id":-1,"request":""}]}"#.to_owned(),
        r#"{"tabs":[{"id":1e300,"request":""}]}"#.to_owned(),
        r#"{"tabs":[{"id":"1","request":""}]}"#.to_owned(),
        r#"{"tabs":[{"id":1}]}"#.to_owned(),
        format!(r#"{{"tabs":[{{"id":1,"request":"{msg}","view":"sideways"}}]}}"#),
        format!(r#"{{"tabs":[{{"id":1,"request":"{msg}","options":{{"protocol":"h3"}}}}]}}"#),
        format!(r#"{{"tabs":[{{"id":1,"request":"{msg}","history":[{{"at":1}}]}}]}}"#),
        r#"{"tabs":{}}"#.to_owned(),
        "null".to_owned(),
    ] {
        assert!(serde_json::from_str::<RecastSet>(&bad).is_err(), "{bad}");
    }
    // A view past the history and a contradictory has_draft are repaired.
    let json = format!(
        r#"{{"tabs":[{{"id":1,"request":"{msg}","view":{{"entry":18446744073709551615}},"has_draft":false}}]}}"#
    );
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    let tab = &set.tabs()[0];
    assert_eq!(tab.view(), HistoryView::Draft);
    assert!(tab.has_draft());
    // Durations, max_redirects at the extremes deserialize.
    let json = format!(
        r#"{{"tabs":[{{"id":1,"request":"{msg}","options":{{"max_redirects":4294967295,"timeout":{{"secs":18446744073709551615,"nanos":999999999}}}}}}]}}"#
    );
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    assert_eq!(set.tabs()[0].options().max_redirects, u32::MAX);
}

// ---- to_curl shell safety ------------------------------------------------------

/// Runs `script` in `shell` with `curl` shadowed by a function that prints
/// its arguments NUL-terminated. Returns `None` if the shell is missing.
fn run_shell(shell: &str, script: &str) -> Option<(bool, Vec<u8>)> {
    let full = format!("curl() {{ printf '%s\\0' \"$@\"; }}\n{script}\n");
    let out = Command::new(shell).arg("-c").arg(full).output().ok()?;
    Some((out.status.success(), out.stdout))
}

fn nul_split(b: &[u8]) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = b.split(|&c| c == 0).map(<[u8]>::to_vec).collect();
    v.pop(); // after the last terminator
    v
}

#[test]
fn ansi_c_quote_has_no_bare_single_quote() {
    // Old encoding `\'` let a dash/POSIX sh paste break out of the quote:
    // `$'x\x01\'; echo INJECTED; #'` runs `echo INJECTED` under dash.
    let q = shell::quote(b"x\x01'; echo INJECTED; #");
    assert!(q.starts_with("$'") && q.ends_with('\''));
    assert!(!q[2..q.len() - 1].contains('\''), "{q}");
    if let Some((ok, out)) = run_shell("dash", &format!("curl {q}")) {
        assert!(ok);
        assert!(!String::from_utf8_lossy(&out).contains("INJECTED\n"));
        assert_eq!(nul_split(&out).len(), 1);
    }
    if let Some((ok, out)) = run_shell("bash", &format!("curl {q}")) {
        assert!(ok);
        assert_eq!(nul_split(&out), vec![b"x\x01'; echo INJECTED; #".to_vec()]);
    }
}

#[test]
fn to_curl_hostile_header_values_are_inert_in_real_shells() {
    let values: [&[u8]; 8] = [
        b"'; touch /tmp/hexe-pwned; '",
        b"$(touch /tmp/hexe-pwned)",
        b"`touch /tmp/hexe-pwned`",
        b"a\nb; touch /tmp/hexe-pwned",
        b"a\r\nInjected: 1",
        b"\x01'; touch /tmp/hexe-pwned; #",
        b"\\'\\\"$HOME!!",
        b"\xff\xfe'\x1b[31m",
    ];
    for v in values {
        let mut raw = b"POST /p HTTP/1.1\r\nHost: a.example\r\nX-V: ".to_vec();
        raw.extend_from_slice(v);
        raw.extend_from_slice(b"\r\n\r\n");
        raw.extend_from_slice(v);
        let req = HttpMessage::request(raw);
        let cmd = to_curl(&req, &target());
        let words = shell::split(cmd.as_bytes()).unwrap();
        if let Some((ok, out)) = run_shell("bash", &cmd) {
            assert!(ok, "{cmd}");
            // bash and our splitter agree word for word (minus `curl`).
            assert_eq!(nul_split(&out), words[1..].to_vec(), "{cmd}");
        }
        if let Some((ok, out)) = run_shell("dash", &cmd) {
            assert!(ok, "{cmd}");
            assert_eq!(nul_split(&out).len(), words.len() - 1, "{cmd}");
        }
    }
    assert!(!std::path::Path::new("/tmp/hexe-pwned").exists());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// `quote` output is a single word that bash expands to exactly the
    /// input (NUL cannot pass through argv), and that dash, which lacks
    /// `$'…'`, still reads as one word.
    #[test]
    fn quote_is_airtight_in_real_shells(
        words in prop::collection::vec(
            prop_oneof![
                prop::collection::vec(1u8..=255, 0..24),
                "[ -~]{0,16}".prop_map(String::into_bytes),
                prop::collection::vec(prop::sample::select(b"'\"\\$`!;&|<>(){}*?#~ \n\r\t\x01".to_vec()), 0..12),
            ],
            1..6,
        )
    ) {
        let script = format!(
            "curl {}",
            words.iter().map(|w| shell::quote(w)).collect::<Vec<_>>().join(" ")
        );
        if let Some((ok, out)) = run_shell("bash", &script) {
            prop_assert!(ok, "{}", script);
            prop_assert_eq!(nul_split(&out), words.clone(), "{}", script);
        }
        if let Some((ok, out)) = run_shell("sh", &script) {
            prop_assert!(ok, "{}", script);
            prop_assert_eq!(nul_split(&out).len(), words.len(), "{}", script);
        }
    }
}

// ---- curl paste policy -------------------------------------------------------

#[test]
fn curl_header_with_crlf_is_kept_raw() {
    // Policy: a pentest tool keeps the bytes the user asked for. A CRLF in a
    // `-H` value is written into the head verbatim (it becomes an extra
    // header line), exactly as the command spelled it.
    let p = parse_pasted(r"curl -H $'a: b\r\nc: d' https://a.example/").unwrap();
    assert_eq!(
        p.request.as_bytes(),
        b"GET / HTTP/1.1\r\nHost: a.example\r\na: b\r\nc: d\r\n\r\n"
    );
    let p = parse_pasted(r"curl -H $'x: \x00\x7f' https://a.example/").unwrap();
    assert_eq!(p.request.header_value("x"), Some(&b"\x00\x7f"[..]));
}

#[test]
fn curl_paste_never_touches_files_or_expands() {
    let dir = std::env::temp_dir();
    let probe = dir.join("hexe-qa-probe.txt");
    let probe_s = probe.display().to_string();
    for cmd in [
        format!("curl -d @{probe_s} https://a.example/"),
        format!("curl --data-binary @{probe_s} https://a.example/"),
        format!("curl --data-urlencode n@{probe_s} https://a.example/"),
        format!("curl -F f=@{probe_s} https://a.example/"),
        format!("curl -F f=<{probe_s} https://a.example/"),
        format!("curl -H @{probe_s} https://a.example/"),
        format!("curl -b {probe_s} https://a.example/"),
        format!("curl -K {probe_s} https://a.example/"),
        format!("curl --config {probe_s} https://a.example/"),
        format!("curl -T {probe_s} https://a.example/"),
        format!("curl --upload-file {probe_s} https://a.example/"),
        format!("curl -o {probe_s} https://a.example/"),
        format!("curl -c {probe_s} https://a.example/"),
        format!("curl -D {probe_s} https://a.example/"),
    ] {
        let p = parse_pasted(&cmd).unwrap();
        assert_eq!(p.target, Some(target()), "{cmd}");
    }
    assert!(!probe.exists(), "nothing was written");
    // Substitutions are literal text, never run.
    let p = parse_pasted("curl -H \"X: $(id) `id` ${HOME}\" 'https://a.example/$(id)'").unwrap();
    assert_eq!(
        p.request.header_value("x"),
        Some(&b"$(id) `id` ${HOME}"[..])
    );
    assert!(p.request.as_bytes().starts_with(b"GET /$(id) HTTP/1.1"));
    let p = parse_pasted("curl https://a.example/ -d $(cat /etc/passwd)").unwrap();
    assert_eq!(p.request.body(), b"$(cat");
}

#[test]
fn curl_quoting_corner_cases() {
    let p = parse_pasted(r"curl -H 'X: it'\''s' https://a.example/").unwrap();
    assert_eq!(p.request.header_value("x"), Some(&b"it's"[..]));
    let p = parse_pasted(r"curl --data-raw $'\x00\x01' https://a.example/").unwrap();
    assert_eq!(p.request.body(), b"\x00\x01");
    // `\x` with more than two hex digits stops after two, as in bash.
    let p = parse_pasted(r"curl --data-raw $'\x414' https://a.example/").unwrap();
    assert_eq!(p.request.body(), b"A4");
    assert!(matches!(
        parse_pasted("curl 'https://a.example/"),
        Err(PasteError::Shell(_))
    ));
    assert!(matches!(
        parse_pasted("curl \"https://a.example/"),
        Err(PasteError::Shell(_))
    ));
    assert!(matches!(
        parse_pasted("curl $'https://a.example/\\'"),
        Err(PasteError::Shell(_))
    ));
    // cmd dialect: a trailing lone caret, caret-escaped caret, `%` kept.
    let p = parse_pasted("curl ^\"https://a.example/^^x%20^\" -H ^\"A: b^\" ^").unwrap();
    assert!(p.request.as_bytes().starts_with(b"GET /^x%20 HTTP/1.1"));
    assert_eq!(p.request.header_value("a"), Some(&b"b"[..]));
}

#[test]
fn curl_url_without_scheme_but_with_url_in_query() {
    let p = parse_pasted("curl 'a.example/go?next=https://b.example/x'").unwrap();
    assert_eq!(p.target, Some(Target::new(Scheme::Http, "a.example", 80)));
    assert!(p
        .request
        .as_bytes()
        .starts_with(b"GET /go?next=https://b.example/x HTTP/1.1"));
    // A real scheme is still recognised, and a non-HTTP one rejected.
    assert!(matches!(
        parse_pasted("curl 'ftp://a.example/'"),
        Err(PasteError::BadUrl(_))
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Arbitrary words, quoted for the shell, never panic the parser and
    /// round-trip through the splitter.
    #[test]
    fn curl_parser_never_panics_on_quoted_garbage(
        words in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..20), 0..8)
    ) {
        let mut cmd = b"curl".to_vec();
        for w in &words {
            cmd.push(b' ');
            cmd.extend_from_slice(shell::quote(w).as_bytes());
        }
        prop_assert_eq!(&shell::split_posix(&cmd).unwrap()[1..], &words[..]);
        let _ = parse_pasted(&cmd);
    }

    /// Option-heavy garbage around a URL never panics.
    #[test]
    fn curl_parser_never_panics_on_option_soup(
        opts in prop::collection::vec(
            prop_oneof![
                Just("-H".to_owned()), Just("-d".to_owned()), Just("-F".to_owned()),
                Just("-X".to_owned()), Just("-u".to_owned()), Just("-b".to_owned()),
                Just("--data-urlencode".to_owned()), Just("--json".to_owned()),
                Just("-G".to_owned()), Just("-I".to_owned()), Just("--url".to_owned()),
                Just("--".to_owned()), Just("-XHd".to_owned()), Just("--max-redirs".to_owned()),
                "[a-z=@<;:\"\\\\/ -]{0,10}".prop_map(|s| shell::quote(s.as_bytes())),
            ],
            0..12,
        )
    ) {
        let cmd = format!("curl {} https://a.example/", opts.join(" "));
        let _ = parse_pasted(&cmd);
        let cmd = format!("curl https://a.example/ {}", opts.join(" "));
        let _ = parse_pasted(&cmd);
    }

    /// Raw paste: LF→CRLF happens only in the head; the body is untouched.
    #[test]
    fn raw_paste_normalises_head_only(
        headers in prop::collection::vec(("[A-Za-z-]{1,8}", "[ -~]{0,12}"), 0..5),
        body in prop::collection::vec(any::<u8>(), 0..64),
        crlf in any::<bool>(),
    ) {
        let eol = if crlf { "\r\n" } else { "\n" };
        let mut raw = format!("POST /x HTTP/1.1{eol}Host: a.example:8443{eol}").into_bytes();
        for (n, v) in &headers {
            raw.extend_from_slice(format!("{n}: {}{eol}", v.trim()).as_bytes());
        }
        raw.extend_from_slice(eol.as_bytes());
        raw.extend_from_slice(&body);
        let p = parse_pasted(&raw).unwrap();
        prop_assert_eq!(p.format, PasteFormat::RawHttp);
        let out = p.request.as_bytes();
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = &out[..split + 4];
        prop_assert!(!head.windows(2).any(|w| w[1] == b'\n' && w[0] != b'\r'), "bare LF in head");
        prop_assert_eq!(&out[split + 4..], &body[..]);
        prop_assert_eq!(p.target, Some(Target::new(Scheme::Https, "a.example", 8443)));
    }
}

#[test]
fn raw_paste_scheme_guess_defaults_to_https_with_warning() {
    let p = parse_pasted("GET / HTTP/1.1\nHost: a.example\n\n").unwrap();
    assert_eq!(p.target, Some(target()));
    assert!(p.warnings.iter().any(|w| w.contains("https")));
    let p = parse_pasted("GET / HTTP/1.1\nHost: a.example:8080\n\n").unwrap();
    assert_eq!(p.target, Some(Target::new(Scheme::Http, "a.example", 8080)));
    // A body containing LF-only lines and a blank line stays byte-exact.
    let p = parse_pasted("POST / HTTP/1.1\nHost: a.example\n\nline1\n\nline2\n").unwrap();
    assert!(p.request.as_bytes().ends_with(b"\r\n\r\nline1\n\nline2\n"));
}
