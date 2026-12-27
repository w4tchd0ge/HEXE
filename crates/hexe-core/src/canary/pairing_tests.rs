#![allow(clippy::unwrap_used)]

use std::net::{IpAddr, Ipv4Addr};

use super::*;
use crate::canary::sightings::Sink;
use crate::canary::CanaryId;
use crate::findings::{OriginKind, Status};
use crate::oast::{InteractionId, InteractionKind, OastSeq};

const PID: &str = "c9tq0aaaaaaaaaaaaaaaaaaaaaaaaaxb4";

fn pid() -> PayloadId {
    PayloadId::parse(PID).unwrap()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn callback(seq: i64, received: SystemTime) -> InteractionSummary {
    InteractionSummary {
        no_server_time: false,
        seq: OastSeq(seq),
        id: InteractionId::new(format!("i{seq}")),
        kind: InteractionKind::Http,
        payload_id: pid(),
        custom_data: None,
        client_ip: IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)),
        client_port: 40_000,
        server_at: received,
        received_at: received,
        server: None,
        detail: "GET /x\u{7}y HTTP/1.1".to_owned(),
    }
}

fn canary(label: &str) -> Canary {
    let mut c = Canary::new(CanaryId::parse("cnry_7fQ2xZabcd").unwrap(), label);
    c.oast = Some(pid());
    c
}

fn sighting() -> Sighting {
    Sighting {
        n: 3,
        canary: CanaryId::parse("cnry_7fQ2xZabcd").unwrap(),
        sink: Sink::InnerHtml,
        url: "https://shop.example:8443/profile?id=2".to_owned(),
        frame_url: "about:srcdoc".to_owned(),
        snippet: "<b>cnry_7fQ2xZabcd```</b>".to_owned(),
        stack: "at render (https://shop.example/app.js:12:5)".to_owned(),
        when_ms: 1_766_142_192_000,
        seen_ms: 1_766_142_192_100,
        last_ms: 1_766_142_192_100,
        count: 2,
        page: Some(12),
    }
}

#[test]
fn the_self_trigger_window_has_edges() {
    let cb = at(10_000);
    assert!(self_triggered(cb, &[at(10_000 - 300)]), "5 minutes before");
    assert!(
        !self_triggered(cb, &[at(10_000 - 301)]),
        "just before the window"
    );
    assert!(self_triggered(cb, &[at(10_005)]), "the slack after");
    assert!(!self_triggered(cb, &[at(10_006)]), "past the slack");
    assert!(!self_triggered(cb, &[]), "no own load");
    assert!(
        self_triggered(at(10), &[at(0)]),
        "near the epoch: no underflow"
    );
}

#[test]
fn states_follow_the_callbacks() {
    assert_eq!(PairReport::not_paired().state(), PairState::NotPaired);
    assert_eq!(report(pid(), vec![], 0, &[]).state(), PairState::NoCallback);
    let own = report(pid(), vec![callback(1, at(1000))], 1, &[at(990)]);
    assert_eq!(own.state(), PairState::SelfTriggered { callbacks: 1 });
    let mixed = report(
        pid(),
        vec![callback(2, at(5000)), callback(1, at(1000))],
        7,
        &[at(990)],
    );
    assert_eq!(
        mixed.state(),
        PairState::Ready {
            callbacks: 7,
            elsewhere: 1
        }
    );
    assert!(mixed.line().contains("1 callback from elsewhere"));
    assert!(mixed.line().contains("{findings.create_from}"));
    assert!(own.line().contains("self-triggered"));
    assert_eq!(
        PairReport::not_paired().line(),
        "not paired · {canary.pair}"
    );
}

#[test]
fn a_draft_is_refused_until_a_callback_comes_from_elsewhere() {
    let c = canary("admin bio");
    let s = sighting();
    assert_eq!(
        finding(&c, &s, &PairReport::not_paired()).unwrap_err(),
        Refusal::NotPaired
    );
    assert_eq!(
        finding(&c, &s, &report(pid(), vec![], 0, &[])).unwrap_err(),
        Refusal::NoCallback
    );
    let own = report(pid(), vec![callback(1, at(1000))], 1, &[at(1000)]);
    assert_eq!(finding(&c, &s, &own).unwrap_err(), Refusal::SelfTriggered);
}

#[test]
fn one_draft_with_a_note_and_an_attachment() {
    let c = canary("admin\u{1b}[31m bio");
    let rep = report(
        pid(),
        vec![callback(2, at(5000)), callback(1, at(1000))],
        2,
        &[at(999)],
    );
    let (draft, evidence) = finding(&c, &sighting(), &rep).unwrap();
    assert_eq!(draft.status, Status::Draft);
    assert!(draft.title.starts_with("Canary admin"));
    assert!(draft.title.ends_with("reached innerHTML and called back"));
    assert!(draft.validate().is_ok(), "{:?}", draft.validate());
    assert_eq!(draft.assets.len(), 1);
    let a = &draft.assets[0];
    assert_eq!(
        (a.host.as_str(), a.port, a.scheme.as_deref()),
        ("shop.example", Some(8443), Some("https"))
    );
    let origin = draft.origin.as_ref().unwrap();
    assert_eq!(origin.kind, OriginKind::Oracle);
    assert!(origin.reference.contains(PID));
    assert_eq!(evidence.len(), 2);
    match &evidence[0].kind {
        NewEvidenceKind::Note { text } => {
            assert!(text.contains("`innerHTML`"));
            assert!(
                text.contains("````text"),
                "the fence outruns the snippet's backticks"
            );
            assert!(text.contains("1 of 2; 1 self-triggered"));
            assert!(text.contains("203.0.113.7:40000"));
            assert!(!text.contains('\u{7}'), "server text is one line");
        }
        other => panic!("{other:?}"),
    }
    match &evidence[1].kind {
        NewEvidenceKind::Attachment { name, bytes } => {
            assert_eq!(name, ATTACHMENT);
            let v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(v["payload"], PID);
            assert_eq!(v["sighting"]["where"], "innerHTML");
            assert_eq!(v["callbacks"][1]["self_triggered"], true);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn short_ids_and_dates() {
    assert_eq!(short_id(PID), "c9tq…xb4");
    assert_eq!(short_id("abc"), "abc");
    assert_eq!(rfc3339(at(0)), "1970-01-01 00:00:00 UTC");
    assert_eq!(rfc3339(at(1_766_142_192)), "2025-12-19 11:03:12 UTC");
    assert_eq!(host_pattern(&pid()), format!("{PID}%"));
}
