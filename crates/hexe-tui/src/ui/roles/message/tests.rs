//! Behaviour of the message role, tested once for every view that uses it.

use hexe_core::history::HistoryId;
use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::Target;
use hexe_core::tree::{AgentExposure, NodeKey, Role};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use super::*;
use crate::action::{MouseAt, SignalsCmd};
use crate::editor::ViewMode;
use crate::keymap::Mods;
use crate::tools::{AppRequest, ToolCx};
use crate::tree::TreeBuilder;

const REQ: &[u8] = b"POST /login HTTP/1.1\r\nHost: shop.test\r\nCookie: a=b\r\n\r\nuser=alice";
const RESP: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello";

fn pane(msg: HttpMessage) -> Pane {
    let mut p = Pane::viewer();
    p.set_message(&msg);
    p
}

fn exchange() -> Exchange {
    Exchange {
        history: Some(HistoryId(7)),
        target: Some(Target::new(
            hexe_core::net::Scheme::Http,
            "shop.test".to_owned(),
            80,
        )),
        request: Some(HttpMessage::request(REQ.to_vec())),
        response: Some(HttpMessage::response(RESP.to_vec())),
        positions: vec![58..63, 900..901],
        mark: None,
    }
}

fn labels(p: &Pane) -> Vec<(&'static str, bool)> {
    p.switch()
        .into_iter()
        .map(|(l, _, _, on)| (l, on))
        .collect()
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

/// Draws `p` focused at 40×8 and hands it the layout, as a host does.
fn lay_out(p: &mut Pane) {
    let mut resolve = Vec::new();
    let key = NodeKey::slot("m");
    let root = hexe_core::tree::NodeId::root(&NodeKey::slot("root"));
    let spec = spec(
        p,
        key.clone(),
        "Message",
        root.child(&key),
        true,
        &Exchange::default(),
        &mut resolve,
    );
    let tree = TreeBuilder::new().build(spec);
    let Some(node) = tree.root() else {
        panic!("no root");
    };
    let mut term = Terminal::new(TestBackend::new(40, 8)).unwrap_or_else(|_| unreachable!());
    let theme = crate::theme::Theme::default();
    let mut hits = HitMap::default();
    let mut view = None;
    let _ = term.draw(|f| {
        view = draw_pane(&tree, node, p, Rect::new(0, 0, 40, 8), f, &mut hits, &theme);
    });
    if let Some(v) = view {
        p.set_layout(v);
    }
}

fn at(column: u16, row: u16) -> MouseAt {
    MouseAt {
        column,
        row,
        target: None,
        mods: Mods::default(),
    }
}

#[test]
fn the_switch_is_by_side_and_kind() {
    let req = pane(HttpMessage::request(REQ.to_vec()));
    assert_eq!(
        labels(&req),
        [
            ("brief", false),
            ("raw", true),
            ("pretty", false),
            ("hex", false)
        ]
    );
    let resp = pane(HttpMessage::response(RESP.to_vec()));
    assert_eq!(
        labels(&resp),
        [
            ("raw", true),
            ("decoded", false),
            ("pretty", false),
            ("hex", false)
        ]
    );
    let mut frame = Pane::new(Kind::Bytes, crate::editor::EditorOptions::default());
    frame.set_message(&HttpMessage::request(b"\x81\x05hello".to_vec()));
    assert_eq!(labels(&frame), [("raw", true), ("hex", false)]);
}

#[test]
fn hex_and_back_change_the_view_and_never_the_bytes() {
    let mut p = pane(HttpMessage::request(
        b"GET /\xff\xfe HTTP/1.1\r\n\r\n".to_vec(),
    ));
    let mut cx = ToolCx::new(None);
    assert!(p.handle(&Action::View(ViewCmd::Hex), &mut cx));
    assert_eq!(p.editor().options().mode, ViewMode::Hex);
    assert_eq!(labels(&p)[3], ("hex", true));
    assert!(p.handle(&Action::View(ViewCmd::Raw), &mut cx));
    assert_eq!(p.editor().options().mode, ViewMode::Http);
    // Rule 2: non-UTF-8 bytes are still exactly what was stored.
    assert_eq!(
        p.editor().message().as_bytes(),
        b"GET /\xff\xfe HTTP/1.1\r\n\r\n"
    );
    assert_eq!(
        p.wire().map(HttpMessage::as_bytes),
        Some(&b"GET /\xff\xfe HTTP/1.1\r\n\r\n"[..])
    );
}

#[test]
fn brief_is_the_requests_view_and_decoded_the_responses() {
    let mut cx = ToolCx::new(None);
    let mut resp = pane(HttpMessage::response(RESP.to_vec()));
    assert!(resp.handle(&Action::View(ViewCmd::Brief), &mut cx));
    assert!(!resp.brief());
    assert_eq!(toasts(&mut cx), [crate::tools::peek::RESPONSE_BRIEF_TOAST]);
    let mut req = pane(HttpMessage::request(REQ.to_vec()));
    assert!(req.handle(&Action::View(ViewCmd::Brief), &mut cx));
    assert!(req.brief());
    assert!(req.handle(&Action::View(ViewCmd::Decoded), &mut cx));
    assert!(!req.decoded());
    assert_eq!(toasts(&mut cx).len(), 1);
}

#[test]
fn the_decoded_view_is_a_view_of_the_stored_response() {
    let mut cx = ToolCx::new(None);
    let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
    let mut p = pane(HttpMessage::response(chunked.to_vec()));
    assert!(p.handle(&Action::ResponseDecoded(true), &mut cx));
    assert!(p.decoded());
    assert_eq!(labels(&p)[1], ("decoded", true));
    // Without an engine the bounded decode runs in place.
    assert!(p.editor().message().body_is_decoded());
    assert_eq!(p.editor().message().body(), b"hello");
    assert_eq!(p.wire().map(HttpMessage::as_bytes), Some(&chunked[..]));
    assert!(p.caveat().is_some_and(|c| c.contains("wire")));
    // Hex shows the wire's bytes; raw puts them back.
    assert!(p.handle(&Action::View(ViewCmd::Hex), &mut cx));
    assert!(!p.decoded());
    assert_eq!(p.editor().message().as_bytes(), chunked);
    assert!(p.handle(&Action::View(ViewCmd::Raw), &mut cx));
    assert_eq!(p.editor().message().as_bytes(), chunked);
    assert_eq!(labels(&p)[0], ("raw", true));
}

#[test]
fn a_switch_item_reaches_only_the_pane_it_names() {
    let mut cx = ToolCx::new(None);
    let mut req = pane(HttpMessage::request(REQ.to_vec()));
    let mut resp = pane(HttpMessage::response(RESP.to_vec()));
    let hex = Action::MessageView {
        response: true,
        view: ViewCmd::Hex,
    };
    assert!(!req.handle(&hex, &mut cx));
    assert!(resp.handle(&hex, &mut cx));
    assert_eq!(req.view(), crate::tools::peek::MsgView::Raw);
    assert_eq!(resp.view(), crate::tools::peek::MsgView::Hex);
}

#[test]
fn a_long_message_is_cut_for_the_viewer_and_whole_for_the_verbs() {
    let mut bytes = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    bytes.resize(VIEW_CAP + 4096, b'a');
    let mut p = pane(HttpMessage::response(bytes.clone()));
    assert_eq!(p.editor().message().len(), VIEW_CAP);
    assert_eq!(p.cut(), Some(bytes.len()));
    assert_eq!(p.wire().map(HttpMessage::len), Some(bytes.len()));
    assert!(p
        .caveat()
        .is_some_and(|c| c.starts_with("Showing first 256 KiB of ")));
    // A mark past the cut is named, not drawn.
    p.set_marks(vec![Span::new(VIEW_CAP + 10, VIEW_CAP + 20)]);
    assert_eq!(p.mark_past_view(), Some(VIEW_CAP + 10));
    assert!(p.editor().overlays().is_empty());
    // One inside is drawn and the caret is on it.
    p.set_marks(vec![Span::new(9, 12)]);
    assert_eq!(p.mark_past_view(), None);
    assert_eq!(p.editor().overlays().len(), 1);
    assert_eq!(p.editor().cursor(), 9);
}

#[test]
fn send_to_opens_a_preloaded_tab_and_sends_nothing() {
    let ex = exchange();
    let mut cx = ToolCx::new(None);
    assert!(ex.run(&Action::SendToRecast, &mut cx));
    assert!(ex.run(&Action::SendToRitual, &mut cx));
    assert!(ex.run(&Action::ShowInTraffic, &mut cx));
    let got = cx.take_requests();
    assert_eq!(got.len(), 3, "one request each, nothing else: {got:?}");
    assert!(matches!(&got[0],
        AppRequest::SendToRecast { request, .. } if request.as_bytes() == REQ));
    // A position outside the request is dropped (it would corrupt it).
    assert!(matches!(&got[1],
        AppRequest::SendToRitual { request, positions, .. }
            if request.as_bytes() == REQ && positions.first() == Some(&(58..63)) && positions.len() == 1));
    assert!(matches!(&got[2],
        AppRequest::ShowInTraffic { id, filter: None, .. } if *id == HistoryId(7)));
    // Without the parts there is nothing to run.
    let none = Exchange::default();
    for a in [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::ShowInTraffic,
    ] {
        assert!(!none.run(&a, &mut cx), "{a:?}");
    }
    assert!(cx.take_requests().is_empty());
}

#[test]
fn a_drag_selects_and_a_triple_click_takes_the_line() {
    let mut p = pane(HttpMessage::request(REQ.to_vec()));
    lay_out(&mut p);
    let mut cx = ToolCx::new(None);
    assert!(p.handle(
        &Action::Drag {
            from: at(0, 0),
            to: at(4, 0),
        },
        &mut cx
    ));
    assert!(p.handle(
        &Action::DragEnd {
            from: at(0, 0),
            to: at(4, 0),
        },
        &mut cx
    ));
    assert_eq!(p.editor().selected_bytes(), b"POST");
    assert!(p.handle(&Action::TripleClick(at(2, 1)), &mut cx));
    assert!(p.editor().selected_bytes().starts_with(b"Host: shop.test"));
    // Select all, then the caret keys: a read-only pane still moves.
    assert!(p.handle(&Action::SelectAll, &mut cx));
    assert_eq!(p.editor().selected_bytes(), REQ);
    assert!(p.handle(&Action::ScrollDown, &mut cx));
}

#[test]
fn the_brief_view_scrolls_and_copies_what_it_shows() {
    let mut p = pane(HttpMessage::request(REQ.to_vec()));
    let mut cx = ToolCx::new(None);
    p.handle(&Action::View(ViewCmd::Brief), &mut cx);
    assert!(p.handle(&Action::ScrollDown, &mut cx));
    assert_eq!(p.brief_at().1, 1);
    assert!(p.handle(&Action::PageUp, &mut cx));
    assert_eq!(p.brief_at().1, 0);
    assert!(p.handle(&Action::Copy, &mut cx));
    assert!(cx.take_requests().iter().any(|r| matches!(r,
        AppRequest::Copy { text, what: "brief view" } if text.starts_with("POST /login"))));
    // No caret in the brief view: a drag is not the pane's.
    assert!(!p.handle(&Action::SelectAll, &mut cx));
}

#[test]
fn the_node_names_its_role_verbs_and_switch() {
    let ex = exchange();
    let key = NodeKey::slot("request");
    let id = hexe_core::tree::NodeId::root(&NodeKey::slot("root")).child(&key);
    let mut resolve = Vec::new();
    let p = pane(HttpMessage::request(REQ.to_vec()));
    let s = spec(&p, key, "Request", id, true, &ex, &mut resolve);
    assert_eq!(s.role, Role::RequestView { editable: false });
    assert!(s.state.contains(NodeState::FOCUSED | NodeState::READ_ONLY));
    assert_eq!(s.context.as_ref().map(ContextName::as_str), Some("editor"));
    assert!(s
        .value
        .as_ref()
        .is_some_and(|v| v.origin == hexe_core::tree::Origin::Target));
    let names: Vec<&str> = s.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "recast.send_to",
            "ritual.send_to",
            "transmuter.send_to",
            "scry.send_to",
            "exchange.show_in_traffic",
            "save.request",
            "leader.open"
        ]
    );
    // It stands for the exchange's request, so the dispatcher gives it
    // HEXE's pivot.
    assert_eq!(
        s.entity,
        Some(hexe_core::graph::view::EntityRef::Node(
            hexe_core::graph::NodeId::Request(HistoryId(7))
        ))
    );
    // Rule 10: no verb is offered to agents; the view switch is read-only.
    assert!(s.actions.iter().all(|a| a.agent == AgentExposure::Never));
    let tabs = &s.children[0];
    assert_eq!(tabs.role, Role::TabList);
    let tab_names: Vec<&str> = tabs
        .children
        .iter()
        .flat_map(|t| t.actions.iter().map(|a| a.name.as_str()))
        .collect();
    assert_eq!(
        tab_names,
        ["view.brief", "view.raw", "view.pretty", "view.hex"]
    );
    assert!(tabs
        .children
        .iter()
        .all(|t| t.actions.iter().all(|a| a.agent == AgentExposure::Read)));
    // Every action the node lists resolves (its own, the switch's and
    // the closed bottom bar's).
    let bar = s
        .children
        .iter()
        .find(|c| c.role == Role::SearchBox)
        .map_or(0, |b| b.actions.len());
    assert!(bar > 0, "no bottom bar");
    assert_eq!(resolve.len(), names.len() + tab_names.len() + bar);
    // The response's node saves the response.
    let r = pane(HttpMessage::response(RESP.to_vec()));
    let s = spec(
        &r,
        NodeKey::slot("response"),
        "Response",
        id,
        false,
        &ex,
        &mut Vec::new(),
    );
    assert!(s.actions.iter().any(|a| a.name.as_str() == "save.response"));
    assert!(!s.actions.iter().any(|a| a.name.as_str() == "save.request"));
    // Bytes that are no HTTP message: a document with no send-to, no save,
    // no entity and no brief, whatever the exchange holds.
    let mut frame = Pane::new(Kind::Bytes, crate::editor::EditorOptions::default());
    frame.set_message(&HttpMessage::request(b"ping".to_vec()));
    let s = spec(
        &frame,
        NodeKey::slot("m"),
        "Message",
        id,
        false,
        &Exchange {
            history: None,
            ..exchange()
        },
        &mut Vec::new(),
    );
    assert_eq!(s.role, Role::Document);
    assert_eq!(s.entity, None);
    let names: Vec<&str> = s.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["leader.open"]);
}

/// Rule 10: nothing that sends or leaves the view passes the agent
/// allowlist; a view switch does.
#[test]
fn agents_may_switch_the_view_and_run_no_verb() {
    use crate::a11y::allow::agent_may_run;
    for a in [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::SendToTransmuter,
        Action::SendToScry,
        Action::ShowInTraffic,
        Action::CopyAsCurl,
        Action::Render(crate::render_view::RenderCmd::ShowRender),
    ] {
        assert!(!agent_may_run(&a), "{a:?}");
    }
    for p in [
        pane(HttpMessage::request(REQ.to_vec())),
        pane(HttpMessage::response(RESP.to_vec())),
    ] {
        for (_, _, a, _) in p.switch() {
            assert!(agent_may_run(&a), "{a:?}");
        }
    }
}

#[test]
fn the_menu_lists_the_shared_rows_after_the_tools_own() {
    let p = pane(HttpMessage::request(REQ.to_vec()));
    let own = vec![Item::new(Action::Confirm).label("Own row").into()];
    let m = menu(&p, &exchange(), own);
    let labels: Vec<String> = m.entries().iter().map(|e| e.label().to_owned()).collect();
    assert_eq!(labels.first().map(String::as_str), Some("Own row"));
    for want in [
        "Send to Recast",
        "Send to Ritual",
        "Copy",
        "Show in Traffic",
        "View: hex",
    ] {
        assert!(labels.iter().any(|l| l == want), "{want} in {labels:?}");
    }
    // No request to send: the rows stay, disabled with the reason.
    let m = menu(&p, &Exchange::default(), Vec::new());
    let send = m.entries().iter().find(|e| e.label() == "Send to Recast");
    assert!(send.is_some_and(|e| !e.enabled()));
}

/// The action ids on a snapshot line's node (`{id "title" kind, …}`).
fn line_actions(line: &str) -> Vec<String> {
    let Some(inner) = line
        .split_once('{')
        .and_then(|(_, rest)| rest.rsplit_once('}'))
        .map(|(inner, _)| inner)
    else {
        return Vec::new();
    };
    // Outside the quoted titles: `id `, then ` kind, id ` and so on.
    inner
        .split('"')
        .step_by(2)
        .filter_map(|part| part.split_whitespace().rfind(|w| w.contains('.')))
        .map(str::to_owned)
        .collect()
}

/// Every tree snapshot under `dir`, with its file name.
fn tree_snapshots(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            tree_snapshots(&path, out);
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.contains("tree__") && name.ends_with(".snap") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.push((name, text));
            }
        }
    }
}

/// One vocabulary: every `RequestView` / `ResponseView` node in every
/// tree snapshot offers the role's action ids and view tabs, apart from
/// the views named here with the reason they differ.
#[test]
fn message_nodes_share_one_vocabulary() {
    // Views whose message nodes are not built by `message::spec` yet.
    const NOT_PORTED: &[(&str, &str)] = &[
        (
            "tree__shell__",
            "Traffic and Recast under the shell: step 8",
        ),
        (
            "tree__recast__",
            "Recast keeps its node builder (editable, Cast): step 8",
        ),
        ("tree__traffic__", "Traffic keeps its node builder: step 8"),
        (
            "tree__ritual__results.snap",
            "no result loaded: the bare node",
        ),
    ];
    const VERBS: &[&str] = &[
        "recast.send_to",
        "ritual.send_to",
        "transmuter.send_to",
        "scry.send_to",
        "exchange.show_in_traffic",
        "save.request",
        "save.response",
        "graph.pivot_open",
        "leader.open",
    ];
    const ALWAYS: &[&str] = &["transmuter.send_to", "scry.send_to", "leader.open"];
    const VIEWS: &[&str] = &[
        "view.brief",
        "view.raw",
        "view.decoded",
        "view.pretty",
        "view.hex",
    ];
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    tree_snapshots(&src, &mut files);
    let mut ported = std::collections::BTreeSet::new();
    for (name, text) in &files {
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let node = line.trim_start();
            if !(node.starts_with("RequestView \"") || node.starts_with("ResponseView \"")) {
                continue;
            }
            if NOT_PORTED.iter().any(|(part, _)| name.contains(part)) {
                continue;
            }
            let ids = line_actions(node);
            for id in &ids {
                assert!(
                    VERBS.contains(&id.as_str()),
                    "{name}: `{id}` is not the role's"
                );
            }
            for id in ALWAYS {
                assert!(ids.iter().any(|x| x == id), "{name}: no `{id}` on {node}");
            }
            // Send to Recast and Ritual come together or not at all.
            assert_eq!(
                ids.iter().any(|x| x == "recast.send_to"),
                ids.iter().any(|x| x == "ritual.send_to"),
                "{name}: {node}"
            );
            // Its view switch: the next line, then the tabs under it.
            let indent = line.len() - node.len();
            let list = lines.get(i + 1).copied().unwrap_or_default();
            assert!(
                list.trim_start().starts_with("TabList \"View\""),
                "{name}: no view switch under {node}"
            );
            let tabs: Vec<String> = lines
                .iter()
                .skip(i + 2)
                .take_while(|l| l.len() - l.trim_start().len() > indent + 2)
                .flat_map(|l| line_actions(l))
                .collect();
            assert!(tabs.len() >= 2, "{name}: {tabs:?}");
            for t in &tabs {
                assert!(VIEWS.contains(&t.as_str()), "{name}: view `{t}`");
            }
            assert!(tabs.iter().any(|t| t == "view.raw") && tabs.iter().any(|t| t == "view.hex"));
            ported.insert(name.clone());
        }
    }
    // The ported views each have a tree snapshot that reaches this check.
    for want in [
        "tree__signals.snap",
        "tree__signals__canary",
        "tree__findings__detail-evidence",
        "tree__scanner__issue-exchange",
        "tree__map__exchange",
        "tree__ritual__results-viewers",
    ] {
        assert!(
            ported.iter().any(|n| n.contains(want)),
            "{want} has no message node: {ported:?}"
        );
    }
}

/// The role's verbs among the actions `resolve` holds (a tool's resolve
/// table), each once.
fn role_verbs(resolve: &[(hexe_core::tree::NodeId, ActionName, Action)]) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    for (_, _, a) in resolve {
        // Signals names the pane a press is in.
        let a = match a {
            Action::Signals(SignalsCmd::InPane { action, .. }) => action,
            a => a,
        };
        let verb = matches!(
            a,
            Action::SendToRecast
                | Action::SendToRitual
                | Action::SendToTransmuter
                | Action::SendToScry
                | Action::ShowInTraffic
                | Action::Save(_)
                | Action::MessageView { .. }
        );
        if verb && !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

/// Every verb the message nodes of `tool` offer (its tree's resolve
/// table) is one the tool takes, with its message viewer focused:
/// a send-to or Show in Traffic becomes its app request, a view switch
/// item is consumed, Save to file finds the stored message of its side,
/// and the selection verbs (the app's, through the focused editor) find
/// that editor. Each ported tool's tests call it; `every_ported_tool_runs
/// _the_verb_check` fails when one does not.
pub(crate) fn verbs_are_handled(tool: &mut dyn crate::tools::ToolView) {
    use crate::tools::Handled;
    let verbs = role_verbs(&tool.tree().resolve);
    assert!(
        verbs
            .iter()
            .any(|a| matches!(a, Action::MessageView { .. })),
        "no message node in the tree: {verbs:?}"
    );
    for a in &verbs {
        let mut cx = ToolCx::default();
        match a {
            Action::SendToTransmuter | Action::SendToScry => {
                let ed = tool.focused_editor();
                assert!(
                    ed.is_some_and(|e| !e.editor.message().is_empty()),
                    "{}: no focused editor to take it from",
                    a.id()
                );
            }
            Action::Save(c) => {
                let src = crate::tools::sources_of(tool).save_source();
                let has = src.is_some_and(|s| {
                    if c.response {
                        s.response.is_some()
                    } else {
                        s.request.is_some()
                    }
                });
                assert!(has, "{}: nothing to save", a.id());
            }
            Action::MessageView { .. } => {
                assert_eq!(tool.handle(a, &mut cx), Handled::Yes, "{}", a.id());
            }
            _ => {
                assert_eq!(tool.handle(a, &mut cx), Handled::Yes, "{}", a.id());
                let asked = cx.take_requests().iter().any(|r| {
                    matches!(
                        (a, r),
                        (
                            Action::SendToRecast,
                            AppRequest::SendToRecast { .. } | AppRequest::SendToRecastAs { .. }
                        ) | (Action::SendToRitual, AppRequest::SendToRitual { .. })
                            | (Action::ShowInTraffic, AppRequest::ShowInTraffic { .. })
                    )
                });
                assert!(asked, "{}: handled, and nothing asked of the app", a.id());
            }
        }
    }
}

/// Every tool whose message nodes the role builds runs
/// [`verbs_are_handled`] in its own tests (where its fixtures are).
#[test]
fn every_ported_tool_runs_the_verb_check() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools");
    for file in [
        "signals/tests.rs",
        "findings/tree_tests.rs",
        "scanner/ua2_tests.rs",
        "target/surface/tests/card.rs",
        "proxy/websockets_tests.rs",
        "ritual/tree_tests.rs",
    ] {
        let text = std::fs::read_to_string(src.join(file)).unwrap_or_default();
        assert!(
            text.contains("message::tests::verbs_are_handled("),
            "{file} does not run the role's verb check"
        );
    }
}

// ---- The bottom bar: size, time, find and replace (F5) ----

use crate::action::{FindCmd, FindPick};
use hexe_core::find::Mode;

/// A pane whose message can be edited (Recast's request, a held message).
fn editable(msg: HttpMessage) -> Pane {
    let mut p = Pane::new(
        Kind::Http,
        crate::editor::EditorOptions {
            read_only: false,
            wrap: true,
            show_status: false,
            mode: ViewMode::Http,
            ..crate::editor::EditorOptions::default()
        },
    );
    p.set_message(&msg);
    p
}

fn find(p: &mut Pane, cx: &mut ToolCx, cmd: FindCmd) {
    assert!(p.handle(&Action::Find(cmd), cx), "{cmd:?}");
}

/// Opens the bar and puts `text` in the field with the keys.
fn query(p: &mut Pane, cx: &mut ToolCx, text: &str) {
    find(p, cx, FindCmd::Open);
    assert!(p.handle(&Action::Paste(text.to_owned()), cx));
}

fn key(p: &mut Pane, cx: &mut ToolCx, k: crate::keymap::chord::Key) -> bool {
    p.handle(
        &Action::Key(crate::keymap::KeyChord::new(Mods::NONE, k)),
        cx,
    )
}

const BODY: &[u8] =
    b"POST /api HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 29\r\n\r\nuser=alice&id=7&user=bob&x=1";

#[test]
fn find_counts_walks_and_wraps_and_never_changes_a_byte() {
    let mut cx = ToolCx::new(None);
    let mut p = pane(HttpMessage::request(BODY.to_vec()));
    assert!(!p.find().open());
    query(&mut p, &mut cx, "user=");
    assert!(p.typing(), "the find field has the keys");
    assert_eq!(p.find().count(), ("1/2".to_owned(), false));
    let (hits, at) = p.editor().hits();
    assert_eq!(hits.len(), 2);
    assert_eq!(at, Some(0));
    let first = hits[0];
    assert_eq!(&BODY[first.start..first.end], b"user=");
    assert_eq!(
        p.editor().cursor(),
        first.start,
        "the caret is on the match"
    );
    // Enter walks on and wraps; Shift+Enter walks back.
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Enter));
    assert_eq!(p.find().count().0, "2/2");
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Enter));
    assert_eq!(p.find().count().0, "1/2");
    find(&mut p, &mut cx, FindCmd::Prev);
    assert_eq!(p.find().count().0, "2/2");
    // Match case is a switch.
    find(&mut p, &mut cx, FindCmd::Close);
    query(&mut p, &mut cx, "USER=");
    assert!(p.find().count().0.ends_with("/2"), "case is ignored");
    find(&mut p, &mut cx, FindCmd::Case);
    assert_eq!(p.find().count(), ("0/0".to_owned(), true));
    // Esc closes, clears the marks and gives the keys back.
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Esc));
    assert!(!p.find().open() && !p.typing());
    assert!(p.editor().hits().0.is_empty());
    assert_eq!(p.editor().message().as_bytes(), BODY);
}

#[test]
fn a_read_only_message_finds_and_refuses_to_replace() {
    let mut cx = ToolCx::new(None);
    let mut p = pane(HttpMessage::request(BODY.to_vec()));
    assert!(!p.editable());
    assert_eq!(p.find().rows(p.editable()), 1);
    query(&mut p, &mut cx, "user");
    let _ = toasts(&mut cx);
    for cmd in [FindCmd::Replace, FindCmd::ReplaceAll, FindCmd::ReplaceField] {
        find(&mut p, &mut cx, cmd);
        assert_eq!(toasts(&mut cx), [find::READ_ONLY_TOAST], "{cmd:?}");
    }
    // Tab does not reach a replace field that is not there.
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Tab));
    assert_eq!(p.find().focus(), Some(find::Slot::Query));
    // Recipe mode is not offered to it.
    assert!(p.handle(&Action::FindPick(FindPick::Mode(Mode::Recipe)), &mut cx));
    assert_eq!(p.find().mode(), Mode::Plain);
    assert_eq!(p.editor().message().as_bytes(), BODY);
}

#[test]
fn replace_one_then_all_is_byte_exact_and_all_is_one_undo_step() {
    let mut cx = ToolCx::new(None);
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    assert!(p.editable());
    assert_eq!(p.find().rows(true), 1, "closed: one row");
    query(&mut p, &mut cx, "user=");
    assert_eq!(p.find().rows(true), 2, "open and editable: a replace row");
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Tab));
    assert_eq!(p.find().focus(), Some(find::Slot::Replace));
    assert!(p.handle(&Action::Paste("u=".to_owned()), &mut cx));
    // Enter in the replace field replaces the current match only.
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Enter));
    let text = String::from_utf8_lossy(p.editor().message().as_bytes()).into_owned();
    assert!(text.ends_with("u=alice&id=7&user=bob&x=1"), "{text}");
    assert_eq!(p.find().count().0, "1/1", "searched again after the edit");
    // Content-Length is left as written (the cast fixes it, not find).
    assert!(text.contains("Content-Length: 29\r\n"), "{text}");
    // Undo brings the match back; Replace all then changes both at once.
    assert!(p.handle(&Action::Undo, &mut cx));
    assert_eq!(p.editor().message().as_bytes(), BODY);
    find(&mut p, &mut cx, FindCmd::ReplaceAll);
    let text = String::from_utf8_lossy(p.editor().message().as_bytes()).into_owned();
    assert!(text.ends_with("u=alice&id=7&u=bob&x=1"), "{text}");
    assert_eq!(p.find().note(), Some(("Replaced 2", false)));
    assert!(p.handle(&Action::Undo, &mut cx));
    assert_eq!(
        p.editor().message().as_bytes(),
        BODY,
        "one undo step takes back every replacement"
    );
}

#[test]
fn regex_groups_and_escapes_replace_as_written() {
    let mut cx = ToolCx::new(None);
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    find(&mut p, &mut cx, FindCmd::Open);
    assert!(p.handle(&Action::FindPick(FindPick::Mode(Mode::Regex)), &mut cx));
    assert!(p.handle(&Action::Paste(r"user=(\w+)".to_owned()), &mut cx));
    assert_eq!(p.find().count().0, "1/2");
    find(&mut p, &mut cx, FindCmd::ReplaceField);
    assert!(p.handle(&Action::Paste("name=${1}!".to_owned()), &mut cx));
    find(&mut p, &mut cx, FindCmd::ReplaceAll);
    let text = String::from_utf8_lossy(p.editor().message().as_bytes()).into_owned();
    assert!(text.ends_with("name=alice!&id=7&name=bob!&x=1"), "{text}");
    // A pattern that does not compile is said, never thrown.
    find(&mut p, &mut cx, FindCmd::Open);
    assert!(p.handle(&Action::SelectAll, &mut cx));
    assert!(p.handle(&Action::Paste("(".to_owned()), &mut cx));
    let (why, problem) = p.find().count();
    assert!(problem && !why.is_empty(), "{why}");
    assert!(p.editor().hits().0.is_empty());
    // Escape mode: `\r\n` is the two bytes, in both fields.
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    find(&mut p, &mut cx, FindCmd::Open);
    assert!(p.handle(&Action::FindPick(FindPick::Mode(Mode::Escape)), &mut cx));
    assert!(p.handle(&Action::Paste(r"\r\nHost: shop.test".to_owned()), &mut cx));
    assert_eq!(p.find().count().0, "1/1");
    find(&mut p, &mut cx, FindCmd::ReplaceField);
    assert!(p.handle(&Action::Paste(r"\r\nHost: \x00evil".to_owned()), &mut cx));
    find(&mut p, &mut cx, FindCmd::Replace);
    let bytes = p.editor().message().as_bytes();
    assert!(
        bytes.windows(13).any(|w| w == b"\r\nHost: \x00evil"),
        "{bytes:?}"
    );
}

#[test]
fn selection_only_keeps_find_and_replace_inside_the_selection() {
    let mut cx = ToolCx::new(None);
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    // Without a selection the switch says what it needs.
    find(&mut p, &mut cx, FindCmd::Selection);
    assert_eq!(toasts(&mut cx), ["Select the part to search first"]);
    let tail = BODY.len() - 12; // `user=bob&x=1`
    p.editor_mut().set_selection(Span::new(tail, BODY.len()));
    find(&mut p, &mut cx, FindCmd::Selection);
    find(&mut p, &mut cx, FindCmd::Open);
    assert!(p.handle(&Action::Paste("user=".to_owned()), &mut cx));
    assert_eq!(p.find().count().0, "1/1", "the first `user=` is outside");
    find(&mut p, &mut cx, FindCmd::ReplaceField);
    assert!(p.handle(&Action::Paste("U=".to_owned()), &mut cx));
    find(&mut p, &mut cx, FindCmd::ReplaceAll);
    let text = String::from_utf8_lossy(p.editor().message().as_bytes()).into_owned();
    assert!(text.ends_with("user=alice&id=7&U=bob&x=1"), "{text}");
}

#[test]
fn the_selection_seeds_the_query_and_typing_keys_edit_the_field() {
    let mut cx = ToolCx::new(None);
    let mut p = pane(HttpMessage::request(BODY.to_vec()));
    let at = BODY.len() - 12;
    p.editor_mut().set_selection(Span::new(at, at + 4));
    find(&mut p, &mut cx, FindCmd::Open);
    assert_eq!(p.find().query(), "user");
    assert_eq!(
        p.find().count().0,
        "2/2",
        "the match at the caret is current"
    );
    // The seed is selected: typing replaces it.
    for c in "bob".chars() {
        assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Char(c)));
    }
    assert_eq!(p.find().query(), "bob");
    assert_eq!(p.find().count().0, "1/1");
    assert!(key(&mut p, &mut cx, crate::keymap::chord::Key::Backspace));
    assert_eq!(p.find().query(), "bo");
    // A click in the message takes the keys back; the bar stays open.
    lay_out(&mut p);
    p.handle(&Action::Click(at_cell(2, 1)), &mut cx);
    assert!(p.find().open() && !p.typing());
}

fn at_cell(column: u16, row: u16) -> MouseAt {
    at(column, row)
}

#[test]
fn the_whole_message_is_searched_past_the_viewers_cut() {
    let mut cx = ToolCx::new(None);
    let mut bytes = b"HTTP/1.1 200 OK\r\n\r\nneedle ".to_vec();
    bytes.resize(VIEW_CAP + 4096, b'a');
    bytes.extend_from_slice(b"needle");
    let mut p = pane(HttpMessage::response(bytes.clone()));
    assert_eq!(p.editor().message().len(), VIEW_CAP);
    query(&mut p, &mut cx, "needle");
    assert_eq!(p.find().count().0, "1/2", "the second lies past the cut");
    assert!(!p.find().past_view(p.editor()));
    let caret = p.editor().cursor();
    find(&mut p, &mut cx, FindCmd::Next);
    assert_eq!(p.find().count().0, "2/2");
    assert!(p.find().past_view(p.editor()), "counted, not drawn");
    assert_eq!(p.editor().cursor(), caret, "the caret stays in the view");
    // The size is the stored message's, exact.
    assert_eq!(p.meta().size, bytes.len());
}

#[test]
fn hostile_bytes_and_patterns_never_panic() {
    let mut cx = ToolCx::new(None);
    let mut raw = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    raw.extend_from_slice(&[0xff, 0xfe, 0x00, 0x1b, b'[', 0x80, 0xe2, 0x80, 0xae, 0xff]);
    let mut p = editable(HttpMessage::response(raw.clone()));
    find(&mut p, &mut cx, FindCmd::Open);
    assert!(p.handle(&Action::FindPick(FindPick::Mode(Mode::Escape)), &mut cx));
    assert!(p.handle(&Action::Paste(r"\xff".to_owned()), &mut cx));
    assert_eq!(p.find().count().0, "1/2");
    for (mode, pattern) in [
        (Mode::Regex, r"(a+)+$"),
        (Mode::Regex, r"\xff{1,1000000}"),
        (Mode::Regex, r"[\x80-\xff]+"),
        (Mode::Escape, r"\x"),
        (Mode::Escape, "\\"),
        (Mode::Plain, "\u{202e}"),
    ] {
        assert!(p.handle(&Action::FindPick(FindPick::Mode(mode)), &mut cx));
        assert!(p.handle(&Action::SelectAll, &mut cx));
        assert!(p.handle(&Action::Paste(pattern.to_owned()), &mut cx));
        let _ = p.find().count();
        find(&mut p, &mut cx, FindCmd::ReplaceAll);
        find(&mut p, &mut cx, FindCmd::Next);
    }
    // A pattern over the cap is refused, not compiled.
    assert!(p.handle(&Action::FindPick(FindPick::Mode(Mode::Regex)), &mut cx));
    assert!(p.handle(&Action::SelectAll, &mut cx));
    assert!(p.handle(
        &Action::Paste("a".repeat(hexe_core::find::MAX_PATTERN + 1)),
        &mut cx
    ));
    let _ = p.find().count();
    lay_out(&mut p);
}

#[test]
fn another_message_keeps_the_bar_and_finds_the_query_in_it() {
    let mut cx = ToolCx::new(None);
    let mut p = pane(HttpMessage::request(BODY.to_vec()));
    query(&mut p, &mut cx, "user=");
    assert_eq!(p.find().count().0, "1/2");
    p.set_message(&HttpMessage::request(REQ.to_vec()));
    assert!(p.find().open());
    assert_eq!(p.find().count().0, "1/1");
    let (hits, _) = p.editor().hits();
    assert_eq!(&REQ[hits[0].start..hits[0].end], b"user=");
    // A host's jump to a search hit opens the bar on its text.
    let mut p = pane(HttpMessage::response(RESP.to_vec()));
    p.find_text("hello");
    assert!(p.find().open() && !p.typing());
    assert_eq!(p.find().count().0, "1/1");
}

/// The node: a `SearchBox` with the role's actions, the query as target
/// text, replace only where the message can be edited, and the size as
/// the pane's one statement of it.
#[test]
fn the_bar_is_a_search_box_node_with_its_controls() {
    let mut cx = ToolCx::new(None);
    let key = NodeKey::slot("request");
    let id = hexe_core::tree::NodeId::root(&NodeKey::slot("root")).child(&key);
    let names = |n: &NodeSpec| -> Vec<String> {
        n.actions
            .iter()
            .map(|a| a.name.as_str().to_owned())
            .collect()
    };
    for can_edit in [false, true] {
        let msg = HttpMessage::request(BODY.to_vec());
        let mut p = if can_edit { editable(msg) } else { pane(msg) };
        let mut resolve = Vec::new();
        let s = spec(
            &p,
            key.clone(),
            "Request",
            id,
            true,
            &exchange(),
            &mut resolve,
        );
        let bar = s
            .children
            .iter()
            .find(|c| c.role == Role::SearchBox)
            .unwrap_or_else(|| panic!("no search box"));
        assert!(bar.state.contains(NodeState::COLLAPSED));
        assert!(bar.children.is_empty(), "closed: no controls");
        let offered = names(bar);
        for want in [
            "find.open",
            "find.next",
            "find.prev",
            "find.mode",
            "find.case",
        ] {
            assert!(offered.iter().any(|n| n == want), "{want}: {offered:?}");
        }
        assert_eq!(
            offered.iter().any(|n| n == "find.replace_all"),
            can_edit,
            "{offered:?}"
        );
        let size = s
            .children
            .iter()
            .find(|c| c.key == find::size_key())
            .unwrap_or_else(|| panic!("no size"));
        assert_eq!(size.role, Role::Status);
        let want = format!("{} B", BODY.len());
        assert_eq!(
            size.value.as_ref().map(|v| v.text.as_str()),
            Some(want.as_str())
        );
        // Open with a query: the field has the focus, the message does not.
        query(&mut p, &mut cx, "user=");
        let mut resolve = Vec::new();
        let s = spec(
            &p,
            key.clone(),
            "Request",
            id,
            true,
            &exchange(),
            &mut resolve,
        );
        assert!(!s.state.contains(NodeState::FOCUSED));
        let bar = s
            .children
            .iter()
            .find(|c| c.role == Role::SearchBox)
            .unwrap_or_else(|| panic!("no search box"));
        assert!(bar.state.contains(NodeState::EXPANDED | NodeState::FOCUSED));
        assert_eq!(
            bar.context.as_ref().map(ContextName::as_str),
            Some("text_input")
        );
        let value = bar.value.as_ref().unwrap_or_else(|| panic!("no value"));
        assert_eq!(value.text.as_str(), "user=");
        assert_eq!(value.origin, hexe_core::tree::Origin::Target);
        let labels: Vec<&str> = bar.children.iter().map(|c| c.label.text.as_str()).collect();
        assert!(
            labels.contains(&"Mode") && labels.contains(&"Match case"),
            "{labels:?}"
        );
        assert_eq!(labels.contains(&"Replace all"), can_edit, "{labels:?}");
        // Every action the bar's nodes offer resolves, and a press names
        // the pane's side.
        let bar_id = id.child(&find::bar_key());
        let open = resolve
            .iter()
            .find(|(n, a, _)| *n == bar_id && a.as_str() == "find.open")
            .map(|(_, _, act)| act.clone());
        assert_eq!(
            open,
            Some(Action::PaneFind {
                response: false,
                cmd: FindCmd::Open
            })
        );
    }
}

/// Rule 10: an agent may look for text; nothing that edits the message
/// is on its surface.
#[test]
fn agents_may_find_and_never_replace() {
    use crate::a11y::allow::agent_may_run;
    let key = NodeKey::slot("request");
    let id = hexe_core::tree::NodeId::root(&NodeKey::slot("root")).child(&key);
    let mut cx = ToolCx::new(None);
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    query(&mut p, &mut cx, "user=");
    let mut resolve = Vec::new();
    let s = spec(&p, key, "Request", id, true, &exchange(), &mut resolve);
    let mut stack: Vec<&NodeSpec> = s
        .children
        .iter()
        .filter(|c| c.role == Role::SearchBox)
        .collect();
    let mut seen = 0;
    while let Some(n) = stack.pop() {
        stack.extend(n.children.iter());
        for a in &n.actions {
            seen += 1;
            let edits = matches!(
                a.name.as_str(),
                "find.replace" | "find.replace_all" | "find.replace_field" | "find.recipe"
            );
            if edits {
                assert_eq!(a.agent, AgentExposure::Never, "{}", a.name.as_str());
            }
        }
    }
    assert!(seen > 8, "{seen}");
    for cmd in [FindCmd::Replace, FindCmd::ReplaceAll, FindCmd::Recipe] {
        for a in [
            Action::Find(cmd),
            Action::PaneFind {
                response: false,
                cmd,
            },
        ] {
            assert!(!agent_may_run(&a), "{a:?}");
        }
    }
    assert!(!agent_may_run(&Action::FindPick(FindPick::Recipe(
        "x".to_owned()
    ))));
    // Looking is allowed: open, walk, close.
    for cmd in [FindCmd::Open, FindCmd::Next, FindCmd::Prev, FindCmd::Close] {
        assert!(agent_may_run(&Action::Find(cmd)), "{cmd:?}");
        assert!(agent_may_run(&Action::PaneFind {
            response: true,
            cmd
        }));
    }
}

/// The bar drawn: closed it is one row with the size and the field's
/// place; open on an editable message it is two; every control is a hit
/// target that presses its command.
#[test]
fn the_bar_draws_its_rows_and_its_controls_are_pressable() {
    let mut cx = ToolCx::new(None);
    let key = NodeKey::slot("m");
    let root = hexe_core::tree::NodeId::root(&NodeKey::slot("root"));
    let theme = crate::theme::Theme::default();
    let draw = |p: &Pane, w: u16, h: u16| -> (Vec<String>, HitMap) {
        let mut resolve = Vec::new();
        let s = spec(
            p,
            key.clone(),
            "Message",
            root.child(&key),
            true,
            &Exchange::default(),
            &mut resolve,
        );
        let tree = TreeBuilder::new().build(s);
        let Some(node) = tree.root() else {
            panic!("no root");
        };
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap_or_else(|_| unreachable!());
        let mut hits = HitMap::default();
        let _ = term.draw(|f| {
            let _ = draw_pane(&tree, node, p, Rect::new(0, 0, w, h), f, &mut hits, &theme);
        });
        let buf = term.backend().buffer().clone();
        let rows = (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_owned())
                    .collect::<String>()
            })
            .collect();
        (rows, hits)
    };
    // A response says its size and time; a request its size.
    let mut r = pane(HttpMessage::response(RESP.to_vec()));
    r.set_time(Some(std::time::Duration::from_millis(87)));
    let (rows, _) = draw(&r, 80, 8);
    assert!(
        rows[7].contains(&format!("{} B · 87 ms", RESP.len())),
        "{}",
        rows[7]
    );
    let mut p = editable(HttpMessage::request(BODY.to_vec()));
    p.set_time(Some(std::time::Duration::from_millis(87)));
    let (rows, hits) = draw(&p, 80, 8);
    let last = &rows[7];
    assert!(last.contains(&format!("{} B", BODY.len())), "{last}");
    assert!(!last.contains("ms"), "a request has no time: {last}");
    assert!(last.contains("find"), "{last}");
    // A press on the closed bar opens it.
    let x = u16::try_from(last.find("find").unwrap_or(0)).unwrap_or(0);
    let pressed = hits.hit(x, 7).cloned();
    assert_eq!(
        pressed,
        Some(crate::hit::HitTarget::Button(Box::new(Action::PaneFind {
            response: false,
            cmd: FindCmd::Open
        }))),
        "{last}"
    );
    query(&mut p, &mut cx, "user=");
    let (rows, hits) = draw(&p, 80, 8);
    assert!(
        rows[6].contains("Plain") && rows[6].contains("user=") && rows[6].contains("1/2"),
        "{}",
        rows[6]
    );
    assert!(
        rows[7].contains("Replace") && rows[7].contains("All"),
        "{}",
        rows[7]
    );
    let press = |row: &str, y: u16, word: &str| {
        let col = row
            .find(word)
            .unwrap_or_else(|| panic!("no {word} in {row}"));
        // Byte offset to cell: the rows before the word are ASCII or
        // single-cell glyphs; count chars.
        let x = u16::try_from(row[..col].chars().count()).unwrap_or(0);
        hits.hit(x, y).cloned()
    };
    for (row, y, word, cmd) in [
        (&rows[6], 6, "Plain", FindCmd::Mode),
        (&rows[6], 6, "Aa", FindCmd::Case),
        (&rows[6], 6, "sel", FindCmd::Selection),
        (&rows[7], 7, "Replace", FindCmd::Replace),
        (&rows[7], 7, "All", FindCmd::ReplaceAll),
    ] {
        assert_eq!(
            press(row, y, word),
            Some(crate::hit::HitTarget::Button(Box::new(Action::PaneFind {
                response: false,
                cmd
            }))),
            "{word}"
        );
    }
    // A read-only message has no replace row; a pane too low has no bar.
    let mut p = pane(HttpMessage::request(BODY.to_vec()));
    query(&mut p, &mut cx, "user=");
    let (rows, _) = draw(&p, 80, 8);
    assert!(
        rows[7].contains("Plain") && !rows[6].contains("Plain"),
        "{rows:?}"
    );
    let (rows, _) = draw(&p, 80, 1);
    assert!(!rows[0].contains("Plain"), "{rows:?}");
    // Narrow: nothing overflows the pane.
    let _ = draw(&p, 12, 4);
    let _ = draw(&p, 3, 2);
}
