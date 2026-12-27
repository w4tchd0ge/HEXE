//! Unit tests for the matcher engine: each of the six matchers fires/doesn't on
//! a crafted context, calibration suppresses dynamic-junk false positives, the
//! expression blends weights and honours any/all, `HitRecord` round-trips, and a
//! plugin-registered matcher works and deregisters on drop.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::findings::Side;
use crate::http::HttpMessage;
use crate::insertion::Context;
use crate::net::Timings;
use crate::oast::{
    DnsDetails, DnsQueryType, Interaction, InteractionId, InteractionKind, PayloadId,
};
use crate::plugin::PluginRegistry;

use super::builtins::*;
use super::ctx::{MatchCtx, OastSignal, Observation, OobChannel, PayloadView};
use super::expr::{MatcherExpr, Mode, WeightedMatcher};
use super::hit::{HitRecord, MatcherId, TransactionId};
use super::verdict::Verdict;
use super::{Matcher, MatcherKind, MatcherMeta};

// ---- builders ----------------------------------------------------------

/// Builds a raw response with a status, content-type and body.
fn raw_response(status: u16, content_type: &str, body: &str) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

fn response(status: u16, body: &str) -> HttpMessage {
    HttpMessage::response(raw_response(status, "text/html", body))
}

fn timing(ttfb_ms: u64) -> Timings {
    Timings {
        connect: None,
        tls: None,
        ttfb: Some(Duration::from_millis(ttfb_ms)),
        total: Duration::from_millis(ttfb_ms + 1),
    }
}

fn obs(msg: &HttpMessage, ttfb_ms: u64, txn: i64) -> Observation<'_> {
    Observation::new(msg, timing(ttfb_ms), TransactionId(txn))
}

// ---- reflect -----------------------------------------------------------

#[test]
fn reflect_fires_when_payload_echoed() {
    let base = response(200, "hello");
    let test = response(200, "hello <PWN123> world");
    let m = ReflectMatcher::new(ReflectWhere::Any, false, false);
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2))
        .with_payload(PayloadView::verbatim(b"<PWN123>".to_vec()));
    let v = m.evaluate(&ctx);
    assert!(v.matched);
    assert!(v.confidence > 0.8);
    assert_eq!(v.evidence.spans.len(), 1);
    assert_eq!(v.evidence.spans[0].txn, TransactionId(2));
    assert_eq!(v.evidence.spans[0].which, Side::Response);
    // The highlighted bytes are the payload.
    let r = &v.evidence.spans[0].byte_range;
    assert_eq!(
        &test.as_bytes()[r.start as usize..r.end as usize],
        b"<PWN123>"
    );
}

#[test]
fn reflect_does_not_fire_without_echo() {
    let base = response(200, "hello");
    let test = response(200, "nothing here");
    let m = ReflectMatcher::default_instance();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2))
        .with_payload(PayloadView::verbatim(b"<PWN123>".to_vec()));
    assert!(!m.evaluate(&ctx).matched);
}

#[test]
fn reflect_decoded_form_matches_pre_encoding() {
    // Sent url-encoded, reflected decoded: only `decoded` should catch it.
    let base = response(200, "x");
    let test = response(200, "echo: <script> tag");
    let payload = PayloadView::transformed(b"<script>".to_vec(), b"%3Cscript%3E".to_vec());

    let plain = ReflectMatcher::new(ReflectWhere::Body, false, false);
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2)).with_payload(payload.clone());
    assert!(
        !plain.evaluate(&ctx).matched,
        "transformed form is not present"
    );

    let decoded = ReflectMatcher::new(ReflectWhere::Body, true, false);
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2)).with_payload(payload);
    assert!(decoded.evaluate(&ctx).matched, "decoded form is present");
}

#[test]
fn reflect_in_headers() {
    let base = response(200, "x");
    let raw = b"HTTP/1.1 200 X\r\nX-Echo: PWNHDR\r\nContent-Length: 0\r\n\r\n".to_vec();
    let test = HttpMessage::response(raw);
    let body_only = ReflectMatcher::new(ReflectWhere::Body, false, false);
    let headers = ReflectMatcher::new(ReflectWhere::Headers, false, false);
    let c = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2))
        .with_payload(PayloadView::verbatim(b"PWNHDR".to_vec()));
    assert!(!body_only.evaluate(&c).matched);
    assert!(headers.evaluate(&c).matched);
}

// ---- signature ---------------------------------------------------------

#[test]
fn signature_weights_set_confidence() {
    let base = response(200, "x");
    let test = response(200, "You have an error in your SQL syntax near line 3");
    let strong = SignatureMatcher::from_patterns(&[("SQL syntax", 1.0)], false, true).unwrap();
    let weak = SignatureMatcher::from_patterns(&[("SQL syntax", 0.4)], false, true).unwrap();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2));
    let vs = strong.evaluate(&ctx);
    let vw = weak.evaluate(&ctx);
    assert!(vs.matched && vw.matched);
    assert!((vs.confidence - 1.0).abs() < 1e-9);
    assert!((vw.confidence - 0.4).abs() < 1e-9);
    assert!(vs.confidence > vw.confidence);
}

#[test]
fn signature_takes_max_weight_and_misses_cleanly() {
    let base = response(200, "x");
    let test = response(200, "ORA-01234 oracle error and SQL syntax too");
    let m =
        SignatureMatcher::from_patterns(&[("ORA-[0-9]{5}", 0.6), ("SQL syntax", 0.9)], false, true)
            .unwrap();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2));
    let v = m.evaluate(&ctx);
    assert!(v.matched);
    assert!((v.confidence - 0.9).abs() < 1e-9);

    let clean = response(200, "all good");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&clean, 1, 2));
    assert!(!m.evaluate(&ctx).matched);
}

#[test]
fn signature_bad_pattern_is_an_error() {
    assert!(SignatureMatcher::from_patterns(&[("(unclosed", 1.0)], false, true).is_err());
}

// ---- diff + calibration ------------------------------------------------

#[test]
fn diff_fires_beyond_control_noise() {
    let base = response(200, "account balance: 100 dollars exactly here");
    // One control, very similar (stable page).
    let c1 = response(200, "account balance: 100 dollars exactly here");
    let test = response(500, "Internal Server Error: stack trace dump everywhere");
    let m = DiffMatcher::default_instance();
    let ctx =
        MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 3)).with_controls(vec![obs(&c1, 1, 2)]);
    let v = m.evaluate(&ctx);
    assert!(v.matched);
    assert!(v.confidence > 0.0);
    assert!(v.evidence.spans.iter().any(|s| s.txn == TransactionId(3)));
}

#[test]
fn calibration_suppresses_dynamic_junk() {
    // A page whose body carries a per-request token: controls differ from the
    // baseline by that much, so a test differing only by a fresh token must not
    // read as a divergence.
    let base = response(200, "token=AAAAAAAA page body content stable part remains");
    let c1 = response(200, "token=BBBBBBBB page body content stable part remains");
    let c2 = response(200, "token=CCCCCCCC page body content stable part remains");
    let test = response(200, "token=DDDDDDDD page body content stable part remains");
    let m = DiffMatcher::default_instance();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 4))
        .with_controls(vec![obs(&c1, 1, 2), obs(&c2, 1, 3)]);
    let v = m.evaluate(&ctx);
    assert!(
        !v.matched,
        "dynamic token within control noise must not fire diff (conf {})",
        v.confidence
    );

    // But a test that truly diverges (very different body) still fires.
    let real = response(200, "completely different unexpected injected content XXXX");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&real, 1, 4))
        .with_controls(vec![obs(&c1, 1, 2), obs(&c2, 1, 3)]);
    assert!(m.evaluate(&ctx).matched);
}

/// SC1: a marker the baseline already shows is not a reflection; with no
/// separate baseline (the test stands in) it still is.
#[test]
fn reflect_ignores_a_marker_already_in_the_baseline() {
    let m = ReflectMatcher::new(ReflectWhere::Any, false, false);
    let base = response(200, "sample marker: hexeMARK");
    let test = response(200, "sample marker: hexeMARK");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2))
        .with_payload(PayloadView::verbatim(b"hexeMARK".to_vec()));
    assert!(!m.evaluate(&ctx).matched);
    let ctx = MatchCtx::single(obs(&test, 1, 2), obs(&test, 1, 2))
        .with_payload(PayloadView::verbatim(b"hexeMARK".to_vec()));
    assert!(m.evaluate(&ctx).matched);
}

/// QA-2601: a marker a calibration control shows (sent without the payload)
/// appears whatever the input, so it is not an echo either.
#[test]
fn reflect_ignores_a_marker_a_control_shows() {
    let m = ReflectMatcher::new(ReflectWhere::Any, false, false);
    let base = response(200, "trending: shoes");
    let ctl = response(200, "trending: hexeMARK");
    let test = response(200, "trending: hexeMARK");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 3))
        .with_controls(vec![obs(&ctl, 1, 2)])
        .with_payload(PayloadView::verbatim(b"hexeMARK".to_vec()));
    assert!(!m.evaluate(&ctx).matched);
    // Without that control it is an echo.
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 3))
        .with_payload(PayloadView::verbatim(b"hexeMARK".to_vec()));
    assert!(m.evaluate(&ctx).matched);
}

// ---- time --------------------------------------------------------------

#[test]
fn time_fires_on_delay_over_threshold() {
    let base = response(200, "ok");
    let fast = response(200, "ok");
    let slow = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 1);

    let ctx = MatchCtx {
        baseline: obs(&base, 10, 1),
        controls: vec![],
        test: vec![obs(&slow, 250, 2)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    let v = m.evaluate(&ctx);
    assert!(v.matched, "250ms vs 10ms baseline exceeds 100ms threshold");
    assert!(v.confidence > 0.0);

    let ctx = MatchCtx {
        baseline: obs(&base, 10, 1),
        controls: vec![],
        test: vec![obs(&fast, 20, 2)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    assert!(!m.evaluate(&ctx).matched, "10ms delta is under threshold");
}

#[test]
fn time_samples_scale_confidence() {
    let base = response(200, "ok");
    let s1 = response(200, "ok");
    let s2 = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 2);
    // One sample of a 2-sample matcher → confidence scaled down.
    let one = MatchCtx {
        baseline: obs(&base, 10, 1),
        controls: vec![],
        test: vec![obs(&s1, 300, 2)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    let two = MatchCtx {
        baseline: obs(&base, 10, 1),
        controls: vec![],
        test: vec![obs(&s1, 300, 2), obs(&s2, 300, 3)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    assert!(m.evaluate(&one).confidence < m.evaluate(&two).confidence);
}

/// SC1: jitter as large as the threshold is not a delay — the fastest test
/// sample must beat the slowest baseline sample by the threshold.
#[test]
fn time_ignores_delay_within_baseline_noise() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(150), 1);
    let ctx = |test_ms: u64| MatchCtx {
        baseline: obs(&r, 10, 1),
        controls: vec![obs(&r, 250, 2), obs(&r, 120, 3)],
        test: vec![obs(&r, test_ms, 4)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    // 290 ms is 280 ms over the fastest baseline but only 40 ms over the
    // slowest: noise, not a delay.
    assert!(!m.evaluate(&ctx(290)).matched);
    // 420 ms clears the noise: it matches, but the noisy baseline (spread
    // 240 ms ≥ half the threshold) keeps it tentative.
    let v = m.evaluate(&ctx(420));
    assert!(v.matched);
    assert!(v.confidence <= 0.5, "{}", v.confidence);
}

/// A `time` context over one response: `base_ms` is the baseline, `ctl_ms`
/// the controls, `test_ms` the test samples (SC1 review R1).
fn time_ctx<'a>(r: &'a HttpMessage, base_ms: u64, ctl_ms: &[u64], test_ms: &[u64]) -> MatchCtx<'a> {
    let mut txn = 1;
    let mut next = || {
        txn += 1;
        txn
    };
    MatchCtx {
        baseline: obs(r, base_ms, 1),
        controls: ctl_ms.iter().map(|ms| obs(r, *ms, next())).collect(),
        test: test_ms.iter().map(|ms| obs(r, *ms, next())).collect(),
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    }
}

/// The `time` verdict's note (its `set_summary`), or "".
fn time_note(v: &crate::matcher::Verdict) -> String {
    v.evidence
        .set_summary
        .as_ref()
        .and_then(|s| s.note.clone())
        .unwrap_or_default()
}

/// SC1 review R1: a delay of exactly `threshold_ms` against a quiet
/// baseline (1 ms of jitter) fires — the test is compared against the
/// *fastest* baseline sample, so a millisecond of jitter cannot hide it.
#[test]
fn time_fires_on_a_delay_of_exactly_the_threshold() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 2);
    let v = m.evaluate(&time_ctx(&r, 10, &[11], &[110, 110]));
    assert!(
        v.matched,
        "110 ms = fastest 10 ms + 100 ms threshold must fire: {}",
        time_note(&v)
    );
    // Over a perfectly flat baseline as well.
    let v = m.evaluate(&time_ctx(&r, 10, &[10], &[110, 110]));
    assert!(v.matched, "{}", time_note(&v));
}

/// SC1 review R1: one stalled baseline sample (1.6× the threshold) makes the
/// baseline too wide for the threshold to judge: the matcher does not fire
/// and says so ("baseline too noisy"), which ends the run inconclusive —
/// never a silent "not matched".
#[test]
fn time_one_stalled_baseline_sample_is_too_noisy_to_judge() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 2);
    let v = m.evaluate(&time_ctx(&r, 170, &[10], &[12, 11]));
    assert!(!v.matched);
    assert!(
        time_note(&v).contains("baseline too noisy"),
        "a stalled baseline sample must be reported as too noisy: {:?}",
        time_note(&v)
    );
    // The stall in a control rather than the baseline itself.
    let v = m.evaluate(&time_ctx(&r, 10, &[170], &[12, 11]));
    assert!(!v.matched);
    assert!(
        time_note(&v).contains("baseline too noisy"),
        "{:?}",
        time_note(&v)
    );
}

/// SC1 review R1: a baseline whose spread is wider than the threshold
/// (alternating 5 / 130 ms against 100 ms) cannot be judged either.
#[test]
fn time_a_baseline_wider_than_the_threshold_is_too_noisy() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 2);
    let v = m.evaluate(&time_ctx(&r, 5, &[130, 5, 130], &[6, 129]));
    assert!(!v.matched);
    assert!(
        time_note(&v).contains("baseline too noisy"),
        "{:?}",
        time_note(&v)
    );
}

/// SC1 review R1, the other side: a quiet or a slow-but-steady baseline
/// with no delay is an ordinary non-match, not "too noisy".
#[test]
fn time_a_steady_baseline_without_a_delay_is_not_noisy() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(100), 2);
    for (base, ctl, test) in [
        (10, vec![12], vec![11, 13]),
        // Slow for everyone, ±10 %: 180–220 ms.
        (180, vec![220, 200], vec![190, 210]),
    ] {
        let v = m.evaluate(&time_ctx(&r, base, &ctl, &test));
        assert!(!v.matched, "{}", time_note(&v));
        assert!(
            !time_note(&v).contains("too noisy"),
            "a steady baseline is judgeable: {:?}",
            time_note(&v)
        );
    }
}

/// SC1 / Q2: `time_scaled` scales the threshold; other matchers decline.
#[test]
fn time_scaled_scales_only_time_members() {
    let r = response(200, "ok");
    let m = TimeMatcher::new(Duration::from_millis(5000), 1);
    let ctx = MatchCtx {
        baseline: obs(&r, 10, 1),
        controls: vec![],
        test: vec![obs(&r, 700, 2)],
        payload: PayloadView::verbatim(Vec::new()),
        insertion: Context::Custom,
        callback_token: None,
        oast: vec![],
    };
    assert!(!m.evaluate(&ctx).matched);
    let scaled = m.time_scaled(0.04).unwrap();
    assert!(scaled.evaluate(&ctx).matched, "200 ms threshold");
    // Hostile factors never panic.
    assert!(m.time_scaled(f64::MAX).is_some());
    assert!(m.time_scaled(-1.0).is_some());
    assert!(m.time_scaled(f64::NAN).is_some());

    let reflect: Arc<dyn Matcher> = Arc::new(ReflectMatcher::new(ReflectWhere::Body, false, false));
    assert!(reflect.time_scaled(0.5).is_none());
    let expr = MatcherExpr::new(Mode::Any, vec![WeightedMatcher::new(reflect.clone(), 1.0)]);
    assert!(expr.time_scaled(0.5).is_none());
    let expr = MatcherExpr::new(
        Mode::Any,
        vec![
            WeightedMatcher::new(reflect, 1.0),
            WeightedMatcher::new(Arc::new(m), 0.5),
        ],
    );
    let scaled = expr.time_scaled(0.04).unwrap();
    assert_eq!(scaled.of.len(), 2);
    assert!((scaled.of[1].weight - 0.5).abs() < 1e-9);
}

// ---- callback ----------------------------------------------------------

fn synthetic_interaction(token: &str) -> Interaction {
    Interaction {
        no_server_time: false,
        id: InteractionId::new("int-1"),
        kind: InteractionKind::Dns,
        at: SystemTime::UNIX_EPOCH,
        client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        client_port: 5353,
        dns: Some(DnsDetails {
            qtype: DnsQueryType::A,
            raw_query: format!("{token}.oast.test").into_bytes(),
        }),
        http: None,
        smtp: None,
        payload_id: PayloadId::parse(&"a".repeat(33)).unwrap(),
        custom_data: None,
        server: None,
        provider: None,
    }
}

#[test]
fn callback_fires_on_correlated_oob() {
    let base = response(200, "ok");
    let test = response(200, "ok");
    let token = "abcdef0123";
    let signal = OastSignal::from_interaction(&synthetic_interaction(token), token)
        .unwrap()
        .with_txn(TransactionId(2));
    assert_eq!(signal.channel, OobChannel::Dns);

    let m = CallbackMatcher::default_instance();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2)).with_oast(token, vec![signal]);
    let v = m.evaluate(&ctx);
    assert!(v.matched);
    assert!(v.confidence > 0.9);
    assert!(v.evidence.txns.contains(&TransactionId(2)));
}

#[test]
fn callback_ignores_wrong_channel_and_token() {
    let base = response(200, "ok");
    let test = response(200, "ok");
    let token = "abcdef0123";
    let signal = OastSignal::from_interaction(&synthetic_interaction(token), token).unwrap();

    // Matcher only accepts HTTP, signal is DNS → miss.
    let http_only = CallbackMatcher::new(vec![OobChannel::Http]);
    let ctx =
        MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2)).with_oast(token, vec![signal.clone()]);
    assert!(!http_only.evaluate(&ctx).matched);

    // Right channel but a token that does not appear → miss.
    let dns = CallbackMatcher::new(vec![OobChannel::Dns]);
    let mut wrong = signal;
    wrong.token = "zzzzzzz".into();
    wrong.observed = b"zzzzzzz.oast.test".to_vec();
    let ctx =
        MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2)).with_oast("abcdef0123", vec![wrong]);
    assert!(!dns.evaluate(&ctx).matched);
}

// ---- anomaly -----------------------------------------------------------

#[test]
fn anomaly_fires_on_new_status_outside_distribution() {
    let base = response(200, "ok body here");
    let c1 = response(200, "ok body here");
    let test = response(403, "Forbidden");
    let m = AnomalyMatcher::new();
    let ctx =
        MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 3)).with_controls(vec![obs(&c1, 1, 2)]);
    let v = m.evaluate(&ctx);
    assert!(v.matched);
    assert!(v.confidence > 0.0);
}

#[test]
fn anomaly_quiet_within_distribution() {
    let base = response(200, "stable body of a fixed size here padding");
    let c1 = response(200, "stable body of a fixed size here padding");
    let test = response(200, "stable body of a fixed size here padding");
    let m = AnomalyMatcher::new();
    let ctx =
        MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 3)).with_controls(vec![obs(&c1, 1, 2)]);
    assert!(!m.evaluate(&ctx).matched);
}

#[test]
fn anomaly_handles_non_utf8_without_panic() {
    let base = HttpMessage::response(b"HTTP/1.1 200 X\r\n\r\n\xff\xfe\x00".to_vec());
    let test = HttpMessage::response(b"HTTP/1.1 200 X\r\n\r\n\x80\x81\x82\x83".to_vec());
    let m = AnomalyMatcher::new();
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2));
    // Just must not panic.
    let _ = m.evaluate(&ctx);
}

// ---- expression --------------------------------------------------------

/// A matcher that always returns a fixed verdict (for expression tests).
struct Fixed {
    meta: MatcherMeta,
    matched: bool,
    confidence: f64,
}

impl Fixed {
    fn new(id: &str, matched: bool, confidence: f64) -> Self {
        Self {
            meta: MatcherMeta::new(id, "fixed", MatcherKind::Signature),
            matched,
            confidence,
        }
    }
}

impl Matcher for Fixed {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }
    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let mut ev = HitRecord::empty(self.meta.id.clone(), self.confidence);
        if let Some(t) = ctx.test.first() {
            ev.touch_txn(t.txn);
        }
        Verdict::new(self.meta.id.clone(), self.matched, self.confidence, ev)
    }
}

fn expr_ctx<'a>(base: &'a HttpMessage, test: &'a HttpMessage) -> MatchCtx<'a> {
    MatchCtx::single(obs(base, 1, 1), obs(test, 1, 2))
}

#[test]
fn expression_any_vs_all() {
    let base = response(200, "x");
    let test = response(200, "x");
    let hit = Arc::new(Fixed::new("a.hit", true, 0.8)) as Arc<dyn Matcher>;
    let miss = Arc::new(Fixed::new("a.miss", false, 0.0)) as Arc<dyn Matcher>;

    let any = MatcherExpr::new(
        Mode::Any,
        vec![
            WeightedMatcher::new(hit.clone(), 1.0),
            WeightedMatcher::new(miss.clone(), 1.0),
        ],
    );
    assert!(any.evaluate(&expr_ctx(&base, &test)).matched);

    let all = MatcherExpr::new(
        Mode::All,
        vec![
            WeightedMatcher::new(hit, 1.0),
            WeightedMatcher::new(miss, 1.0),
        ],
    );
    assert!(!all.evaluate(&expr_ctx(&base, &test)).matched);
}

#[test]
fn expression_blends_and_ranks_by_weight() {
    let base = response(200, "x");
    let test = response(200, "x");
    let strong = Arc::new(Fixed::new("s", true, 1.0)) as Arc<dyn Matcher>;
    let weak = Arc::new(Fixed::new("w", true, 0.5)) as Arc<dyn Matcher>;

    let expr = MatcherExpr::new(
        Mode::All,
        vec![
            WeightedMatcher::new(weak, 0.2),
            WeightedMatcher::new(strong, 1.0),
        ],
    );
    let out = expr.evaluate(&expr_ctx(&base, &test));
    assert!(out.matched);
    // Weighted mean: (0.2*0.5 + 1.0*1.0) / 1.2 = 0.9166…
    assert!((out.confidence - (0.2 * 0.5 + 1.0) / 1.2).abs() < 1e-9);
    // Ranked: strong first (higher weight × confidence).
    assert_eq!(out.top().unwrap().matcher, MatcherId::new("s"));
    // Combined evidence references the test txn.
    assert!(out.evidence.txns.contains(&TransactionId(2)));
}

#[test]
fn expression_any_blends_over_matched_only() {
    let base = response(200, "x");
    let test = response(200, "x");
    let hit = Arc::new(Fixed::new("h", true, 0.8)) as Arc<dyn Matcher>;
    let miss = Arc::new(Fixed::new("m", false, 0.0)) as Arc<dyn Matcher>;
    let expr = MatcherExpr::new(
        Mode::Any,
        vec![
            WeightedMatcher::new(hit, 1.0),
            WeightedMatcher::new(miss, 1.0),
        ],
    );
    let out = expr.evaluate(&expr_ctx(&base, &test));
    // Blends over the matched member only → 0.8, not dragged to 0.4.
    assert!((out.confidence - 0.8).abs() < 1e-9);
}

// ---- HitRecord ---------------------------------------------------------

#[test]
fn hit_record_round_trips() {
    use super::hit::{EvidenceSpan, SetSummary};
    let mut rec = HitRecord::empty(MatcherId::new("builtin.reflect"), 0.9);
    rec.add_span(EvidenceSpan::response(TransactionId(7), 10..20));
    rec.add_span(EvidenceSpan::request(TransactionId(7), 0..5));
    rec.touch_txn(TransactionId(9));
    rec.set_summary = Some(SetSummary {
        total: 3,
        matched: 2,
        note: Some("n".into()),
    });
    let json = serde_json::to_string(&rec).unwrap();
    let back: HitRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(rec, back);
    // txns deduped and ordered: 7 (from spans) then 9.
    assert_eq!(back.txns, vec![TransactionId(7), TransactionId(9)]);
    assert_eq!(back.spans.len(), 2);
    assert_eq!(back.spans[0].which, Side::Response);
    assert_eq!(back.spans[1].which, Side::Request);
}

#[test]
fn transaction_id_from_history_id() {
    use crate::history::HistoryId;
    let t: TransactionId = HistoryId(42).into();
    assert_eq!(t, TransactionId(42));
    let h: HistoryId = t.into();
    assert_eq!(h, HistoryId(42));
}

// ---- plugin boundary ---------------------------------------------------

#[test]
fn registered_matcher_evaluates_and_deregisters() {
    let registry = PluginRegistry::new();
    let base = response(200, "x");
    let test = response(200, "x");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2));

    let matcher = Arc::new(Fixed::new("vendor.custom", true, 0.7)) as Arc<dyn Matcher>;
    let reg = registry.register_matcher("vendor.plugin", matcher).unwrap();
    assert_eq!(registry.matcher_ids(), vec!["vendor.custom".to_string()]);
    let v = registry.evaluate_matcher("vendor.custom", &ctx).unwrap();
    assert!(v.matched);
    assert!((v.confidence - 0.7).abs() < 1e-9);

    // Dropping the handle deregisters it (rule 8).
    reg.deregister();
    assert!(registry.matcher_ids().is_empty());
    assert!(registry.evaluate_matcher("vendor.custom", &ctx).is_none());
}

#[test]
fn builtins_register_the_same_way() {
    let registry = PluginRegistry::new();
    let handles = super::register_builtins(&registry).unwrap();
    let ids = registry.matcher_ids();
    for want in [
        "builtin.reflect",
        "builtin.signature",
        "builtin.diff",
        "builtin.time",
        "builtin.callback",
        "builtin.anomaly",
    ] {
        assert!(ids.iter().any(|i| i == want), "missing {want}");
    }
    drop(handles);
    assert!(registry.matcher_ids().is_empty());
}

#[test]
fn contained_panicking_matcher_is_disabled() {
    struct Boom(MatcherMeta);
    impl Matcher for Boom {
        fn meta(&self) -> &MatcherMeta {
            &self.0
        }
        fn evaluate(&self, _ctx: &MatchCtx<'_>) -> Verdict {
            panic!("hostile matcher");
        }
    }
    let registry = PluginRegistry::new();
    let base = response(200, "x");
    let test = response(200, "x");
    let ctx = MatchCtx::single(obs(&base, 1, 1), obs(&test, 1, 2));
    let m = Arc::new(Boom(MatcherMeta::new(
        "vendor.boom",
        "boom",
        MatcherKind::Anomaly,
    ))) as Arc<dyn Matcher>;
    let _reg = registry.register_matcher("vendor.boom", m).unwrap();
    // A panic is contained; the call returns None, not an unwind.
    assert!(registry.evaluate_matcher("vendor.boom", &ctx).is_none());
    assert!(registry.is_disabled("vendor.boom"));
}

#[test]
fn kind_tags_match_spec() {
    assert_eq!(MatcherKind::Reflect.as_str(), "reflect");
    assert_eq!(MatcherKind::Signature.as_str(), "signature");
    assert_eq!(MatcherKind::Diff.as_str(), "diff");
    assert_eq!(MatcherKind::Time.as_str(), "time");
    assert_eq!(MatcherKind::Callback.as_str(), "callback");
    assert_eq!(MatcherKind::Anomaly.as_str(), "anomaly");
}
