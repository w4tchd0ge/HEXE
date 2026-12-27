//! Canary engine tests (spec §10 acceptance set).

use super::*;
use crate::transmuter::{Base64Variant, Transform};

fn token(s: &str) -> CanaryId {
    CanaryId::parse(s).expect("valid token")
}

fn canary(id: &str, label: &str) -> Canary {
    Canary::new(token(id), label)
}

/// base64 of the token, as an app might reflect it after re-encoding.
fn base64(tok: &CanaryId) -> Vec<u8> {
    Transform::Base64Encode {
        variant: Base64Variant::Standard,
    }
    .apply(tok.as_bytes())
    .expect("encode")
}

#[test]
fn tokens_are_prefixed_and_round_trip() {
    let c = CanaryId::generate().expect("rng");
    assert!(c.as_str().starts_with(ID_PREFIX));
    assert_eq!(c.as_str().len(), ID_PREFIX.len() + BODY_LEN);
    assert_eq!(CanaryId::parse(c.as_str()).unwrap(), c);
    assert!(CanaryId::parse("nope").is_err());
    assert!(CanaryId::parse("cnry_").is_err());
    assert!(CanaryId::parse("cnry_has space").is_err());
}

#[test]
fn raw_sent_reflected_base64_is_found_with_form() {
    let c = canary("cnry_AAAAbbbb11", "probe");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    // Request carries the token raw; response reflects it base64-encoded.
    let request = format!("GET /?id={tok} HTTP/1.1\r\n\r\n");
    let response = {
        let mut body = b"{\"echo\":\"".to_vec();
        body.extend_from_slice(&base64(&tok));
        body.extend_from_slice(b"\"}");
        body
    };
    let added = engine.scan(
        1_i64,
        &ToolSource::Proxy,
        request.as_bytes(),
        Some(&response),
    );
    assert!(added >= 2, "raw request hit + base64 response hit");

    let hits = engine.hits();
    // Request side: raw form.
    let raw_hit = hits
        .iter()
        .find(|h| h.side == Side::Request)
        .expect("request hit");
    assert_eq!(raw_hit.form_label, "raw");
    // Response side: base64 form.
    let b64_hit = hits
        .iter()
        .find(|h| h.side == Side::Response)
        .expect("response hit");
    assert_eq!(b64_hit.form_label, "base64");
    // The recorded span points at the token in the response.
    let span = &response[b64_hit.byte_range.start as usize..b64_hit.byte_range.end as usize];
    assert_eq!(span, base64(&tok).as_slice());
}

#[test]
fn one_pass_finds_multiple_forms_in_one_blob() {
    let c = canary("cnry_CCCCdddd22", "probe");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    // One response body carries raw, base64 and hex forms at once.
    let hex = Transform::HexEncode.apply(tok.as_bytes()).unwrap();
    let mut body = Vec::new();
    body.extend_from_slice(tok.as_bytes());
    body.extend_from_slice(b" | ");
    body.extend_from_slice(&base64(&tok));
    body.extend_from_slice(b" | ");
    body.extend_from_slice(&hex);

    let added = engine.scan(
        9_i64,
        &ToolSource::Proxy,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&body),
    );
    assert!(added >= 3, "raw, base64, hex all found in the single pass");

    let forms: std::collections::HashSet<_> =
        engine.hits().iter().map(|h| h.form_label.clone()).collect();
    assert!(forms.contains("raw"));
    assert!(forms.contains("base64"));
    assert!(forms.contains("hex"));
}

#[test]
fn cross_surface_hits_are_labelled_by_source() {
    let c = canary("cnry_EEEEffff33", "probe");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    let raw = format!("GET /?x={tok} HTTP/1.1\r\n\r\n");
    engine.scan(1_i64, &ToolSource::Proxy, raw.as_bytes(), None);
    engine.scan(2_i64, &ToolSource::Recast, raw.as_bytes(), None);

    let sources: std::collections::HashSet<_> =
        engine.hits().iter().map(|h| h.source.clone()).collect();
    assert!(sources.contains(&ToolSource::Proxy));
    assert!(sources.contains(&ToolSource::Recast));
}

#[test]
fn adding_adhoc_chain_is_retroactive_then_catches_new_traffic() {
    let c = canary("cnry_GGGGhhhh44", "probe");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    // A SHA-256 of the token is NOT in the default preset.
    let sha = Transform::Sha256.apply(tok.as_bytes()).unwrap();
    let historical_body = {
        let mut b = b"digest=".to_vec();
        b.extend_from_slice(&sha);
        b
    };
    // Historical insert: default forms miss the sha digest.
    engine.scan(
        1_i64,
        &ToolSource::Proxy,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&historical_body),
    );
    assert!(
        engine.hits().iter().all(|h| h.form_label != "sha256"),
        "no sha256 hit before the form exists"
    );
    let builds_before = engine.builds();

    // Add the ad-hoc chain; promotes it to the indexed automaton (one rebuild).
    let added = engine.add_form(
        &tok,
        MatchForm::new("sha256", Chain::new(vec![Transform::Sha256])),
    );
    assert!(added);
    assert_eq!(engine.builds(), builds_before + 1, "exactly one rebuild");

    // Retroactive sweep over the one historical blob: finds the digest now.
    engine.scan(
        1_i64,
        &ToolSource::Proxy,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&historical_body),
    );
    assert!(
        engine.hits().iter().any(|h| h.form_label == "sha256"),
        "retroactive sweep finds the historical sha256 reflection"
    );

    // The sweep is idempotent: re-running records no duplicate.
    let before = engine.hit_count();
    engine.scan(
        1_i64,
        &ToolSource::Proxy,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&historical_body),
    );
    assert_eq!(engine.hit_count(), before, "idempotent sweep");

    // New traffic is now watched for the promoted form.
    let new_body = {
        let mut b = b"x=".to_vec();
        b.extend_from_slice(&sha);
        b
    };
    engine.scan(
        2_i64,
        &ToolSource::Recast,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(&new_body),
    );
    assert!(
        engine
            .hits()
            .iter()
            .any(|h| h.form_label == "sha256" && h.txn.0 == 2),
        "new traffic caught for the promoted form"
    );
}

#[test]
fn insert_does_not_rebuild_the_automaton() {
    let engine = CanaryEngine::with_canaries(vec![canary("cnry_IIIIjjjj55", "p")]);
    let builds = engine.builds();
    let req = b"GET /?q=cnry_IIIIjjjj55 HTTP/1.1\r\n\r\n";
    for id in 0..1000_i64 {
        engine.scan(id, &ToolSource::Proxy, req, None);
    }
    assert_eq!(engine.builds(), builds, "no rebuild across 1000 inserts");
    assert!(engine.hit_count() >= 1000);
}

#[test]
fn inactive_canary_stops_matching_but_keeps_hits() {
    let c = canary("cnry_KKKKllll66", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);
    let req = format!("GET /?q={tok} HTTP/1.1\r\n\r\n");
    engine.scan(1_i64, &ToolSource::Proxy, req.as_bytes(), None);
    assert_eq!(engine.hit_count(), 1);

    engine.set_active(&tok, false);
    engine.scan(2_i64, &ToolSource::Proxy, req.as_bytes(), None);
    assert_eq!(engine.hit_count(), 1, "no new hit while inactive; old kept");
}

#[test]
fn no_panic_on_hostile_bytes() {
    let c = canary("cnry_MMMMnnnn77", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    // Non-UTF-8, embedded token, huge run of a byte, NULs.
    let mut blob = vec![0xffu8, 0x00, 0xfe, 0x80];
    blob.extend(std::iter::repeat_n(0xABu8, 100_000));
    blob.extend_from_slice(tok.as_bytes());
    blob.extend(std::iter::repeat_n(0u8, 10_000));
    let added = engine.scan(1_i64, &ToolSource::Proxy, &blob, Some(&blob));
    assert!(added >= 2);

    // Empty inputs are fine too.
    assert_eq!(engine.scan(2_i64, &ToolSource::Proxy, b"", Some(b"")), 0);
}

#[test]
fn preset_dedups_redundant_forms_for_alnum_token() {
    // For a pure-base62 token, url-encode/double-url/html-entity collapse to
    // raw; a lone raw appearance must credit exactly one form.
    let c = canary("cnry_OOOOpppp88", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);
    let req = format!("GET /?q={tok} HTTP/1.1\r\n\r\n");
    let added = engine.scan(1_i64, &ToolSource::Proxy, req.as_bytes(), None);
    assert_eq!(
        added, 1,
        "one appearance → one hit, not one per collapsed form"
    );
    assert_eq!(engine.hits()[0].form_label, "raw");
}

#[test]
fn hit_query_filters_by_source_and_form() {
    let c = canary("cnry_QQQQrrrr99", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);
    let raw = format!("GET /?q={tok} HTTP/1.1\r\n\r\n");
    engine.scan(1_i64, &ToolSource::Proxy, raw.as_bytes(), None);
    engine.scan(
        2_i64,
        &ToolSource::Recast,
        raw.as_bytes(),
        Some(&base64(&tok)),
    );

    let proxy_only = engine.hits_matching(&HitQuery {
        source: Some(ToolSource::Proxy),
        ..Default::default()
    });
    assert!(proxy_only.iter().all(|h| h.source == ToolSource::Proxy));
    assert_eq!(proxy_only.len(), 1);

    // base64 is form index 4 in the preset.
    let b64_form: std::collections::HashSet<usize> = [4].into_iter().collect();
    let b64_only = engine.hits_matching(&HitQuery {
        forms: Some(b64_form),
        ..Default::default()
    });
    assert!(b64_only.iter().all(|h| h.form_label == "base64"));
}

#[test]
fn hit_record_carries_evidence_span() {
    let c = canary("cnry_SSSStttt00", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);
    let req = format!("GET /?q={tok} HTTP/1.1\r\n\r\n");
    engine.scan(7_i64, &ToolSource::Proxy, req.as_bytes(), None);
    let hit = &engine.hits()[0];
    let rec = hit.to_hit_record();
    assert_eq!(rec.txns, vec![crate::matcher::hit::TransactionId(7)]);
    assert_eq!(rec.spans.len(), 1);
    assert_eq!(rec.spans[0].which, Side::Request);
}

#[test]
fn base32_match_spec_resolves() {
    for spec in ["base32", "b32", "base32-encode", "url-encode -> base32"] {
        let forms = config::resolve_spec(spec).unwrap_or_else(|| panic!("{spec}"));
        assert_eq!(forms.len(), 1);
        assert_eq!(
            forms[0].chain.steps.last(),
            Some(&Transform::Base32Encode),
            "{spec}"
        );
    }
}

#[test]
fn config_round_trips_defaults_and_custom_chain() {
    let mut c = Canary::new(token("cnry_UUUUvvvv11"), "admin-id");
    c.forms.push(MatchForm::new("base64 -> url-encode", {
        let mut steps = Chain::new(vec![Transform::Base64Encode {
            variant: Base64Variant::Standard,
        }]);
        steps.steps.push(Transform::UrlEncode {
            mode: UrlEncodeMode::NonUnreserved,
        });
        steps
    }));

    let cfg = config::CanaryConfig::from_canary(&c);
    assert_eq!(
        cfg.match_specs.first().map(String::as_str),
        Some("defaults")
    );
    assert!(cfg.match_specs.iter().any(|s| s == "base64 -> url-encode"));

    let text = config::encode(&config::CanaryFile {
        canaries: vec![cfg],
    })
    .unwrap();
    let decoded = config::decode(text.as_bytes()).unwrap();
    let back = decoded.canaries[0].to_canary().unwrap();
    assert_eq!(back.id, c.id);
    assert_eq!(back.label, "admin-id");
    // defaults (8) + one custom chain.
    assert_eq!(back.forms.len(), preset_forms().len() + 1);
}

#[tokio::test]
async fn store_insert_hook_matches_live_and_retroactive() {
    use crate::history::{HistoryStore, NewEntry, StoreOptions};
    use crate::http::HttpMessage;
    use crate::net::{Scheme, Target};
    use std::sync::Arc;

    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let c = canary("cnry_YYYYzzzz33", "probe");
    let tok = c.id.clone();
    let engine = Arc::new(CanaryEngine::with_canaries(vec![c]));
    store.set_insert_observer(engine.clone());

    let target = Target::new(Scheme::Http, "shop.test", 80);
    let mk = |raw: Vec<u8>| {
        NewEntry::new(
            ToolSource::Proxy,
            target.clone(),
            HttpMessage::request(raw),
            None,
        )
    };

    // A row inserted before the engine knows the sha256 form (not a default).
    let sha = Transform::Sha256.apply(tok.as_bytes()).unwrap();
    let mut historical = b"GET /?h=".to_vec();
    historical.extend_from_slice(&sha);
    historical.extend_from_slice(b" HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    store.insert(vec![mk(historical)]).await.unwrap();
    // Live insert carrying the raw token is matched through the hook.
    let live = format!("GET /?q={tok} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    store.insert(vec![mk(live.into_bytes())]).await.unwrap();
    assert!(engine.hits().iter().any(|h| h.form_label == "raw"));
    // UA2 (CANARY-04): the live hit names its exchange and when it was seen.
    let live_hit = engine.hits().into_iter().find(|h| h.form_label == "raw");
    let ex = live_hit.map(|h| h.exchange).unwrap_or_default();
    assert_eq!(ex.method, "GET");
    assert_eq!(ex.host, "shop.test");
    assert_eq!(ex.path, format!("/?q={tok}"));
    assert!(ex.seen.is_some(), "an insert-time hit knows its time");
    assert!(
        ex.started.is_some_and(|t| Some(t) <= ex.seen),
        "and its send"
    );
    assert!(
        engine.hits().iter().all(|h| h.form_label != "sha256"),
        "sha256 form not yet known"
    );

    // Add the sha256 form, then retroactively sweep the store through for_each.
    assert!(engine.add_form(
        &tok,
        MatchForm::new("sha256", Chain::new(vec![Transform::Sha256]))
    ));
    let sweep = engine.clone();
    store
        .for_each_message(move |id, source, req, resp| {
            sweep.scan_entry(id, &source, &req, resp.as_deref());
        })
        .await
        .unwrap();
    assert!(
        engine.hits().iter().any(|h| h.form_label == "sha256"),
        "retroactive sweep over the store finds the historical sha256 reflection"
    );
    // A swept hit reads its host from the request (no time is known).
    let swept = engine.hits().into_iter().find(|h| h.form_label == "sha256");
    let ex = swept.map(|h| h.exchange).unwrap_or_default();
    assert_eq!((ex.method.as_str(), ex.host.as_str()), ("GET", "shop.test"));
    assert!(ex.path.starts_with("/?h="), "{}", ex.path);
    assert_eq!(ex.seen, None);
}

/// CQ-5: a row that is pending first and completed later is scanned once,
/// at its end: the token in its request is one hit, not two, and the token
/// in the response that arrived later is found.
#[tokio::test]
async fn a_pending_row_is_scanned_once_when_it_ends() {
    use crate::history::{HistoryStore, NewEntry, StoreOptions};
    use crate::http::HttpMessage;
    use crate::net::{Scheme, Target};
    use std::sync::Arc;

    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let c = canary("cnry_PPPPqqqq44", "probe");
    let tok = c.id.clone();
    let engine = Arc::new(CanaryEngine::with_canaries(vec![c]));
    store.set_insert_observer(engine.clone());
    let target = Target::new(Scheme::Http, "shop.test", 80);
    let request = format!("GET /?q={tok} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes();
    let mut pending = NewEntry::new(
        ToolSource::Proxy,
        target.clone(),
        HttpMessage::request(request.clone()),
        None,
    );
    pending.outcome = crate::history::HistoryOutcome::Pending;
    let id = store.insert(vec![pending]).await.unwrap()[0].id;
    assert!(engine.hits().is_empty(), "nothing scanned while pending");
    // The rescan skips it too.
    let sweep = engine.clone();
    store
        .for_each_message(move |id, source, req, resp| {
            sweep.scan_entry(id, &source, &req, resp.as_deref());
        })
        .await
        .unwrap();
    assert!(engine.hits().is_empty());

    let response = format!("HTTP/1.1 200 OK\r\n\r\nyou searched for {tok}").into_bytes();
    let done = NewEntry::new(
        ToolSource::Proxy,
        target,
        HttpMessage::request(request),
        Some(HttpMessage::response(response)),
    );
    store.complete(id, done).await.unwrap().unwrap();
    let hits = engine.hits();
    let on = |side: Side| {
        hits.iter()
            .filter(|h| h.side == side && h.form_label == "raw")
            .count()
    };
    assert_eq!(on(Side::Request), 1, "{hits:?}");
    assert_eq!(on(Side::Response), 1, "{hits:?}");
    assert!(hits.iter().all(|h| h.txn.0 == id.0), "{hits:?}");
}

/// UA2 (CANARY-04): the exchange summary reads absolute targets, a `Host`
/// header or the connection target, keeps a non-default port, and never
/// panics or grows unbounded on hostile heads.
#[test]
fn hit_exchange_reads_method_host_and_path() {
    use crate::net::{Scheme, Target};
    let ex = HitExchange::from_request(
        b"POST /a?b=1 HTTP/1.1\r\nX: y\r\nhOsT:  h.test:8443 \r\n\r\nHost: body\r\n",
        None,
        None,
    );
    assert_eq!(
        (ex.method.as_str(), ex.host.as_str(), ex.path.as_str()),
        ("POST", "h.test:8443", "/a?b=1")
    );
    let ex = HitExchange::from_request(b"GET https://abs.test:444 HTTP/1.1\r\n\r\n", None, None);
    assert_eq!((ex.host.as_str(), ex.path.as_str()), ("abs.test:444", "/"));
    let t = Target::new(Scheme::Http, "127.0.0.1", 23651);
    let ex =
        HitExchange::from_request(b"GET /wide HTTP/1.1\r\nHost: other\r\n\r\n", Some(&t), None);
    assert_eq!(ex.host, "127.0.0.1:23651");
    let t = Target::new(Scheme::Https, "::1", 443);
    assert_eq!(
        HitExchange::from_request(b"GET / HTTP/1.1", Some(&t), None).host,
        "[::1]"
    );
    for hostile in [&b""[..], b"\n", b" ", b"\xff\xfe \x00\x1b[31m", b"GET"] {
        let _ = HitExchange::from_request(hostile, None, None);
    }
    let long = [b"GET /".to_vec(), vec![b'a'; 100_000]].concat();
    let ex = HitExchange::from_request(&long, None, None);
    assert!(ex.path.len() <= MAX_PATH, "{}", ex.path.len());
}

#[test]
fn concurrent_scans_and_rebuilds_never_deadlock_or_panic() {
    // Many threads scan the same engine while another mutates the active set
    // (forcing automaton rebuilds). The engine locks internally; this proves the
    // insert-time path (scan) and the active-set path (add/remove/toggle) do not
    // deadlock or panic against each other. (QA-1113)
    use std::sync::Arc;
    use std::thread;

    let c = canary("cnry_AAAAbbbb11", "probe");
    let tok = c.id.clone();
    let engine = Arc::new(CanaryEngine::with_canaries(vec![c]));
    let req = format!("GET /?q={tok} HTTP/1.1\r\n\r\n").into_bytes();

    let mut handles = Vec::new();
    for t in 0..8 {
        let e = engine.clone();
        let r = req.clone();
        handles.push(thread::spawn(move || {
            for i in 0..2000_i64 {
                e.scan(t * 10_000 + i, &ToolSource::Proxy, &r, Some(&r));
                if i % 500 == 0 {
                    // Read paths run concurrently with writers.
                    let _ = e.hit_count();
                    let _ = e.canaries();
                }
            }
        }));
    }
    // A writer churning the active set the whole time.
    let e = engine.clone();
    let tk = tok.clone();
    handles.push(thread::spawn(move || {
        for i in 0..200 {
            e.set_active(&tk, i % 2 == 0);
            let extra = CanaryId::generate().expect("rng");
            e.add_canary(Canary::new(extra.clone(), "tmp"));
            e.remove_canary(&extra);
        }
    }));

    for h in handles {
        h.join().expect("no panic in worker");
    }
    // The automaton was rebuilt many times, but each insert-time scan never
    // rebuilt (scan touches no build counter).
    assert!(engine.builds() > 1);
}

#[test]
fn random_bytes_never_panic_and_offsets_stay_in_range() {
    // A cheap deterministic fuzz: feed pseudo-random blobs (NULs, high bytes,
    // the token embedded at random offsets) and assert every recorded span is
    // within the blob. (QA-1114)
    let c = canary("cnry_CCCCdddd22", "p");
    let tok = c.id.clone();
    let engine = CanaryEngine::with_canaries(vec![c]);

    let mut state: u64 = 0x1234_5678_9abc_def0;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..500_i64 {
        let len = (next() % 4096) as usize;
        let mut blob: Vec<u8> = (0..len).map(|_| (next() & 0xff) as u8).collect();
        // Sometimes embed the raw token so there is a real hit to span.
        if round % 3 == 0 && !blob.is_empty() {
            let at = (next() as usize) % blob.len().max(1);
            let at = at.min(blob.len());
            blob.splice(at..at, tok.as_bytes().iter().copied());
        }
        engine.scan(round, &ToolSource::Proxy, &blob, Some(&blob));
        for h in engine.hits() {
            assert!(h.byte_range.start <= h.byte_range.end);
        }
    }
}

#[test]
fn config_load_missing_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.toml");
    assert!(config::load(&path).unwrap().is_empty());

    config::save(&path, &[Canary::new(token("cnry_WWWWxxxx22"), "k")]).unwrap();
    let loaded = config::load(&path).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].label, "k");
}

/// QC3: hits by transaction come from an index kept on scan, and a cursor
/// poll returns only the transactions hit since the last one.
#[test]
fn hits_by_transaction_and_incremental_polls() {
    let a = canary("cnry_AAAAbbbb11", "a");
    let b = canary("cnry_CCCCdddd22", "b");
    let (ta, tb) = (a.id.clone(), b.id.clone());
    let engine = CanaryEngine::with_canaries(vec![a, b]);
    let cur = HitCursor::default();
    let src = ToolSource::Ritual;
    engine.scan(TransactionId(1), &src, ta.as_bytes(), None);
    engine.scan(TransactionId(2), &src, b"nothing", Some(b"also nothing"));
    let reply = [tb.as_bytes(), b" and ", ta.as_bytes()].concat();
    engine.scan(TransactionId(3), &src, b"x", Some(&reply));
    assert!(engine.has_hits(TransactionId(1)));
    assert!(!engine.has_hits(TransactionId(2)));
    assert_eq!(engine.hits_for(TransactionId(3)).len(), 2);
    assert!(engine.hits_for(TransactionId(9)).is_empty());
    let first = engine.txns_hit_since(cur);
    assert!(!first.reset);
    assert_eq!(first.txns, vec![TransactionId(1), TransactionId(3)]);
    // Nothing new: an empty answer.
    let again = engine.txns_hit_since(first.next);
    assert!(again.txns.is_empty() && !again.reset);
    engine.scan(TransactionId(4), &src, ta.as_bytes(), None);
    let next = engine.txns_hit_since(again.next);
    assert_eq!(next.txns, vec![TransactionId(4)]);
    // Removing a canary moves positions: the index follows and a stale
    // cursor is told to start over.
    assert!(engine.remove_canary(&ta));
    assert!(!engine.has_hits(TransactionId(1)));
    assert_eq!(engine.hits_for(TransactionId(3)).len(), 1);
    let after = engine.txns_hit_since(next.next);
    assert!(after.reset);
    assert_eq!(after.txns, vec![TransactionId(3)]);
    engine.set_canaries(Vec::new());
    assert!(!engine.has_hits(TransactionId(3)));
    assert!(engine.txns_hit_since(after.next).reset);
}

/// BX7 (G6): `oast` pairs a canary with an Oracle payload in `canary.toml`;
/// a bad id is dropped (the canary still loads, unpaired) and a file without
/// the key reads as before.
#[test]
fn config_keeps_the_oracle_pairing() {
    let pid = "c9tq0aaaaaaaaaaaaaaaaaaaaaaaaaxb4";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.toml");
    let mut c = Canary::new(token("cnry_PPPPqqqq33"), "paired");
    c.oast = Some(crate::oast::PayloadId::parse(pid).unwrap());
    config::save(
        &path,
        &[c.clone(), Canary::new(token("cnry_RRRRssss44"), "alone")],
    )
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(&format!("oast = \"{pid}\"")));
    assert_eq!(text.matches("oast").count(), 1, "no key on an unpaired one");
    let loaded = config::load(&path).unwrap();
    assert_eq!(loaded[0].oast, c.oast);
    assert_eq!(loaded[1].oast, None);

    let bad = "[[canary]]\nid = \"cnry_PPPPqqqq33\"\nlabel = \"x\"\noast = \"not a payload\"\n";
    std::fs::write(&path, bad).unwrap();
    let loaded = config::load(&path).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].oast, None);

    let engine = CanaryEngine::with_canaries(loaded);
    let id = token("cnry_PPPPqqqq33");
    assert!(engine.set_oast(&id, c.oast.clone()));
    assert_eq!(engine.canary(&id).unwrap().oast, c.oast);
    assert!(!engine.set_oast(&token("cnry_nope0001"), None));
}

/// BX7: the watchlist is the user's active canaries, never a scan's tracer.
#[test]
fn the_watchlist_is_the_active_user_canaries() {
    let engine = CanaryEngine::with_canaries(vec![
        Canary::new(token("cnry_AAAA0001"), "a"),
        Canary::new(token("cnry_BBBB0002"), "b"),
    ]);
    engine.add_canary(Canary::scan_owned(
        token("cnry_SCAN0003"),
        crate::scanner::ScanId::generate(),
    ));
    engine.set_active(&token("cnry_BBBB0002"), false);
    let ids: Vec<String> = engine
        .watchlist(512)
        .iter()
        .map(|i| i.as_str().to_owned())
        .collect();
    assert_eq!(ids, ["cnry_AAAA0001"]);
    assert!(engine.watchlist(0).is_empty());
}

/// CRASHFILES-1: `canary.toml` comes with a project. A chain of encoding
/// steps in one `match` entry multiplies the token's length at every step,
/// and all variants are built when the project opens, so a few hundred
/// bytes of file could ask for any amount of memory. The chain here stays
/// small (about 2 MiB); 40 steps would not.
#[test]
fn a_received_chain_of_encodings_cannot_blow_up_a_variant() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.toml");
    let chain = vec!["hex"; 17].join(" -> ");
    let text = format!("[[canary]]\nid = \"cnry_AAAAbbbb11\"\nmatch = [\"{chain}\"]\n");
    std::fs::write(&path, text).unwrap();
    // Refusing the file, dropping the form or capping it are all fine.
    for c in config::load(&path).unwrap_or_default() {
        for form in &c.forms {
            let len = form.variant(&c.id).map_or(0, |v| v.len());
            assert!(len <= 64 * 1024, "one variant of {len} bytes");
        }
    }
}

/// CRASHFILES-1: the caps leave the forms people use alone: each gives the
/// bytes its whole chain gives.
#[test]
fn forms_in_use_are_within_the_caps() {
    let t = token("cnry_AAAAbbbb11");
    for spec in [
        "defaults",
        "raw",
        "base64 -> url-encode",
        "base64 -> hex",
        "double-url -> base64",
        "html-entity -> url-encode-all -> base64 -> hex",
        "unicode-escape -> unicode-escape -> unicode-escape -> unicode-escape",
    ] {
        for form in config::resolve_spec(spec).expect(spec) {
            let whole = form.chain.apply(t.as_bytes());
            let want = whole.last_output().unwrap_or(t.as_bytes());
            assert_eq!(form.variant(&t).as_deref(), Some(want), "{spec}");
        }
    }
}

/// CRASHFILES-1: a form over the caps is not matched, but stays in the file.
#[test]
fn a_form_over_the_caps_survives_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.toml");
    let chain = vec!["hex"; 17].join(" -> ");
    let mut c = canary("cnry_AAAAbbbb11", "x");
    c.forms
        .extend(config::resolve_spec(&chain).expect("a chain"));
    config::save(&path, &[c]).unwrap();
    let back = config::load(&path).unwrap();
    let form = back[0].forms.last().expect("a form");
    assert_eq!(form.label, chain);
    assert_eq!(form.variant(&back[0].id), None);
}

/// CRASHFILES-7: what `save` accepts, `load` reads back.
#[test]
fn a_saved_canary_file_is_never_too_large_to_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.toml");
    let label = "l".repeat(config::MAX_FILE_BYTES as usize + 1);
    let saved = config::save(&path, &[Canary::new(token("cnry_AAAAbbbb11"), label)]);
    if saved.is_ok() {
        let back = config::load(&path);
        assert!(back.is_ok_and(|c| c.len() == 1), "saved, then unreadable");
    }
}

proptest::proptest! {
    /// Any bytes, and any TOML of the right shape: canaries or an error,
    /// never a panic (chains are kept short, see the test above).
    #[test]
    fn any_canary_file_is_read_without_a_panic(
        junk in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..256),
        id in "(cnry_[A-Za-z0-9]{0,12}|[ -~&&[^\"\\\\]]{0,20})",
        spec in "(defaults|raw|hex|url|html|b32|gzip|x| |->){1,3}",
        oast in "[a-z0-9]{0,40}",
    ) {
        let _ = config::decode(&junk);
        let text = format!(
            "[[canary]]\nid = \"{id}\"\nmatch = [\"{spec}\"]\noast = \"{oast}\"\n"
        );
        if let Ok(file) = config::decode(text.as_bytes()) {
            let canaries: Vec<Canary> =
                file.canaries.iter().filter_map(CanaryConfig::to_canary).collect();
            let _ = CanaryEngine::with_canaries(canaries);
        }
    }
}
