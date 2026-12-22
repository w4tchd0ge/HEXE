//! UA2: a scan issue answers Send to Recast / Ritual itself, its detail is a
//! scrollable viewer on the evidence, `t` lands on the evidence row, the
//! issue rows tell their probes apart and a finding keeps the check's text.

use crate::tools::Sources as _;
use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryRecord};
use hexe_core::http::HttpMessage;

use super::q5_tests::q5_book;
use super::tests::issue_view;
use super::*;
use crate::engine::notice::ScanEvidenceLoc;
use crate::engine::ScanUpdate;
use crate::tools::{AppRequest, ToolCx, ToolView};

/// The probe of issue `n`: task #1's request with `payload` at `q`.
fn probe(payload: &str) -> HttpMessage {
    HttpMessage::request(
        format!("GET /search?q={payload} HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n").into_bytes(),
    )
}

fn response(payload: &str) -> HttpMessage {
    HttpMessage::response(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\nyou searched {payload}</p>"
        )
        .into_bytes(),
    )
}

fn record(txn: i64, payload: &str) -> HistoryRecord {
    let mut summary = crate::tools::logger::tests::row(txn);
    summary.scheme = hexe_core::net::Scheme::Http;
    summary.host = "127.0.0.1".into();
    summary.port = 9000;
    HistoryRecord {
        summary,
        request: probe(payload),
        response: Some(response(payload)),
        request_original: None,
    }
}

/// Where `payload` sits in [`response`].
fn evidence(txn: i64, payload: &str) -> ScanEvidenceLoc {
    let body = response(payload);
    let at = body
        .as_bytes()
        .windows(payload.len())
        .position(|w| w == payload.as_bytes())
        .expect("payload");
    ScanEvidenceLoc {
        txn,
        side: Side::Response,
        range: at as u32..(at + payload.len()) as u32,
    }
}

/// A live task (task #1 of the Q5 book, scan id 7) with two issues.
fn tool() -> Scanner {
    let mut tool = Scanner::default();
    let task = q5_book().tasks()[0].clone();
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(task)));
    for (txn, payload) in [(21, "hexeRfx7Ctx<>"), (22, "hexeRfx7Ctx'")] {
        let mut v = issue_view("Reflected input: unencoded syntax characters");
        v.txns = vec![txn];
        v.primary = Some(evidence(txn, payload));
        v.payload = payload.to_owned();
        v.finding.description = "The value comes back unencoded.".into();
        v.finding.remediation = "Encode it for its context.".into();
        v.finding.tags = ["xss".to_owned()].into_iter().collect();
        tool.apply_scan(7, &ScanUpdate::Issue(Box::new(v)));
    }
    tool.panes.set_focus(ISSUES);
    let mut cx = ToolCx::new(None);
    tool.load_detail(&mut cx);
    tool.put_record(record(21, "hexeRfx7Ctx<>"));
    tool
}

#[test]
fn send_to_recast_on_an_issue_opens_its_probe() {
    let mut tool = tool();
    let mut cx = ToolCx::new(None);
    assert_eq!(tool.handle(&Action::SendToRecast, &mut cx), Handled::Yes);
    match cx.take_requests().as_slice() {
        [AppRequest::SendToRecast { request, target }] => {
            assert!(request
                .as_bytes()
                .starts_with(b"GET /search?q=hexeRfx7Ctx<>"));
            assert_eq!(target.port, 9000);
        }
        other => panic!("{other:?}"),
    }
    // Ritual gets the payload as its position.
    tool.handle(&Action::SendToRitual, &mut cx);
    match cx.take_requests().as_slice() {
        [AppRequest::SendToRitual {
            request, positions, ..
        }] => {
            let p = positions.first().expect("position").clone();
            assert_eq!(&request.as_bytes()[p], b"hexeRfx7Ctx<>");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn send_to_recast_on_a_task_opens_its_base_request() {
    let mut tool = tool();
    tool.panes.set_focus(TASKS);
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::SendToRecast, &mut cx);
    match cx.take_requests().as_slice() {
        [AppRequest::SendToRecast { request, .. }] => {
            assert!(request.as_bytes().starts_with(b"GET /search?q=<script>"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_issue_menu_offers_live_send_rows() {
    let tool = tool();
    let menu = tool
        .context_menu(&crate::menu::MenuTarget::Keyboard)
        .expect("menu");
    for a in [Action::SendToRecast, Action::SendToRitual] {
        assert!(menu.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
    }
}

#[test]
fn the_detail_opens_on_the_evidence_and_scrolls() {
    let mut tool = tool();
    // The response side, the match highlighted, the caret on it.
    assert_eq!(tool.view(), Side::Response);
    let ed = tool.evidence().editor();
    let mark = ed.overlays().first().expect("overlay").span;
    assert_eq!(
        &ed.message().as_bytes()[mark.start..mark.end],
        b"hexeRfx7Ctx<>"
    );
    assert_eq!(ed.cursor(), mark.start);
    // Focused, arrows move the caret.
    tool.panes.set_focus(DETAIL);
    let mut cx = ToolCx::new(None);
    let before = tool.evidence().editor().cursor();
    tool.handle(&Action::ScrollUp, &mut cx);
    assert!(tool.evidence().editor().cursor() < before);
    assert!(tool.focused_editor().is_some());
    // Alt+Left shows the probe request, its payload highlighted.
    tool.handle(&Action::Scanner(ScannerCmd::ViewPrev), &mut cx);
    assert_eq!(tool.view(), Side::Request);
    let ed = tool.evidence().editor();
    assert!(ed
        .message()
        .as_bytes()
        .starts_with(b"GET /search?q=hexeRfx7Ctx"));
    let mark = ed.overlays().first().expect("payload mark").span;
    assert_eq!(
        &ed.message().as_bytes()[mark.start..mark.end],
        b"hexeRfx7Ctx<>"
    );
    // The footer names the other side.
    assert_eq!(tool.hints()[0].verb, "response");
    tool.handle(&Action::Scanner(ScannerCmd::ViewNext), &mut cx);
    assert_eq!(tool.hints()[0].verb, "request");
}

#[test]
fn t_on_an_issue_lands_on_its_evidence_row() {
    let mut tool = tool();
    tool.sel_issue = 1;
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Scanner(ScannerCmd::OpenTraffic), &mut cx);
    let scan = tool.tasks()[0].record.as_ref().expect("record").id.clone();
    match cx.take_requests().as_slice() {
        [AppRequest::ShowInTraffic { id, filter, mark }] => {
            assert_eq!(*id, HistoryId(22));
            assert_eq!(filter.as_deref(), Some(format!("scan:{scan}").as_str()));
            assert!(mark.is_none());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_finding_from_an_issue_keeps_the_checks_text() {
    let tool = tool();
    let src = tool.finding_source().expect("source");
    let d = src.draft("me");
    assert_eq!(d.title, "Reflected input: unencoded syntax characters");
    assert_eq!(d.description, "The value comes back unencoded.");
    assert_eq!(d.remediation, "Encode it for its context.");
    assert!(d.tags.contains("xss"));
    assert_eq!(d.author, "me");
    assert!(!d.assets.is_empty(), "the asset is kept");
    assert!(src.highlight.is_some(), "the match is the first highlight");
}

#[test]
fn issue_rows_differ_by_payload_at_80x24() {
    let tool = tool();
    let text = super::tests::draw_tool(&tool, 80, 24);
    assert!(text.contains("#21 hexeRfx7Ctx<>"), "{text}");
    assert!(text.contains("#22 hexeRfx7Ctx'"), "{text}");
    // The match is on screen in the detail pane.
    let detail: Vec<&str> = text.lines().skip(14).collect();
    assert!(detail.iter().any(|l| l.contains("hexeRfx7Ctx")), "{text}");
}

#[test]
fn tab_into_issues_asks_for_the_evidence() {
    let mut tool = tool();
    tool.evidence.clear();
    tool.panes.set_focus(TASKS);
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::FocusNext, &mut cx);
    assert_eq!(tool.panes.focus(), ISSUES);
    // Without an engine nothing loads, but the viewer asked for the
    // issue's evidence (its mark is set).
    assert!(tool.evidence().mark(Side::Response).is_some());
}

/// QA review: a send asked while the viewer still loads an issue that is no
/// longer selected (the rows moved under the selection, e.g. Clear finished)
/// must not go out with that other issue's probe.
#[test]
fn send_with_a_stale_load_in_flight_never_sends_the_other_issues_probe() {
    let mut tool = tool();
    // Issue 1 (txn 21) is loading; the selection is now on issue 2 (txn 22)
    // without a load of its own.
    tool.evidence.pretend_loading(HistoryId(21), 5);
    tool.sel_issue = 1;
    let mut cx = ToolCx::new(None);
    assert_eq!(tool.handle(&Action::SendToRecast, &mut cx), Handled::Yes);
    assert_eq!(tool.evidence.wants(), Some(HistoryId(22)));
    let late = EngineNotice::HistoryRecord {
        request: 5,
        result: Ok(Some(Box::new(record(21, "hexeRfx7Ctx<>")))),
    };
    tool.on_engine(&late, &mut cx);
    let sent_other = cx.take_requests().iter().any(|r| {
        matches!(r, AppRequest::SendToRecast { request, .. }
            if request.as_bytes().starts_with(b"GET /search?q=hexeRfx7Ctx<>"))
    });
    assert!(!sent_other, "the deselected issue's probe was sent");
}

/// QA review: Clear finished re-points the viewer at what is selected now.
#[test]
fn clear_finished_repoints_the_viewer() {
    let mut tool = tool();
    tool.evidence.pretend_loading(HistoryId(999), 6);
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Scanner(ScannerCmd::ClearFinished), &mut cx);
    let want = tool.issue_exchange().map(|(id, ..)| id);
    assert_eq!(tool.evidence.wants(), want);
}

/// FINDINGS-04: the built-in check the tutorial and the audit run carries
/// the text a finding from it starts with.
#[test]
fn the_reflection_context_check_carries_finding_text() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().expect("builtins");
    let info = reg.get("reflection-context").expect("check").info().clone();
    assert!(info.description.as_deref().is_some_and(|d| !d.is_empty()));
    assert!(info.remediation.as_deref().is_some_and(|d| !d.is_empty()));
    assert!(info.verify.is_some());
}

/// Every verb the issue exchange's node offers is one Scanner takes.
#[test]
fn the_issue_exchanges_verbs_are_handled() {
    let mut tool = tool();
    tool.panes.set_focus(DETAIL);
    crate::ui::roles::message::tests::verbs_are_handled(&mut tool);
}

/// The loaded issue's exchange is the message role's node: the view
/// switch (all an agent may run there), the exchange verbs, each
/// resolving; a switch item changes the view, never the bytes; the one id
/// for "this exchange in Traffic" shows the probe's row.
#[test]
fn the_issue_exchange_is_the_message_role() {
    let mut tool = tool();
    tool.panes.set_focus(DETAIL);
    let lens = tool.tree();
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(lens.spec.clone());
    let tree = crate::tree::TreeBuilder::new().build(root);
    assert_eq!(tree.problems(), [], "build problems");
    insta::assert_snapshot!(
        "tree__scanner__issue-exchange",
        crate::tree::snapshot(&tree)
    );
    let mut switches = 0;
    for n in tree.nodes() {
        for a in &n.actions {
            let found = lens
                .resolve
                .iter()
                .find(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str());
            let Some((_, _, action)) = found else {
                panic!("{} on {:?} does not resolve", a.name, n.key);
            };
            let view = matches!(action, Action::MessageView { .. });
            switches += usize::from(view);
            assert_eq!(
                a.agent != hexe_core::tree::AgentExposure::Never,
                view || crate::ui::roles::message::find::agent_readable(a.name.as_str()),
                "{}",
                a.name
            );
        }
    }
    assert!(switches >= 2, "the viewer carries a view switch");
    let mut cx = ToolCx::new(None);
    let before = tool.evidence.editor().message().as_bytes().to_vec();
    let hex = Action::MessageView {
        response: tool.evidence.pane().response(),
        view: crate::action::ViewCmd::Hex,
    };
    assert_eq!(tool.handle(&hex, &mut cx), Handled::Yes);
    assert_eq!(
        tool.evidence.pane().view(),
        crate::tools::peek::MsgView::Hex
    );
    assert_eq!(tool.evidence.editor().message().as_bytes(), &before[..]);
    cx.take_requests();
    assert_eq!(tool.handle(&Action::ShowInTraffic, &mut cx), Handled::Yes);
    assert!(cx.take_requests().iter().any(|r| matches!(
        r,
        AppRequest::ShowInTraffic { id, .. } if *id == hexe_core::history::HistoryId(21)
    )));
}
