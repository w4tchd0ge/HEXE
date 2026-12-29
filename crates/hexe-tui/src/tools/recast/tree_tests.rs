//! ST2: Recast's semantic tree (`tree.rs`, `docs/ux/recast.md` "Tree
//! schema"): tree snapshots per scenario (`tree__recast__<scenario>`, beside
//! the cell snapshots), the resolve table, agent exposure, untrusted text,
//! and the layout map the role renderers fill.

use super::*;
use crate::action::{CastSettingsCmd, GroupCmd};
use crate::editor::{Editor, Overlay, OverlayKind};
use crate::tools::cast_settings::View as SettingsView;
use crate::tree::{snapshot, Tree, TreeBuilder};
use crate::ui::roles::Part;
use hexe_core::http::Span;
use hexe_core::tree::{AgentExposure, NodeState, Origin, Role};

fn tcx() -> tree::TreeCx<'static> {
    tree::TreeCx {
        show_focus: true,
        one: false,
        scope_enforced: true,
        points_key: None,
        page: false,
        rail: false,
    }
}

fn built(r: &Recast) -> (tree::RecastTree, Tree) {
    let b = tree::build(r, &tcx());
    let t = TreeBuilder::new().build(b.spec.clone());
    (b, t)
}

/// Pins `r`'s tree as `tree__recast__<scenario>` and checks the
/// invariants every scenario keeps.
fn assert_tree(scenario: &str, r: &Recast) {
    let (b, t) = built(r);
    invariants(&b, &t);
    dispatches_as_before(r);
    insta::assert_snapshot!(format!("tree__recast__{scenario}"), snapshot(&t));
}

/// ST3: the dispatcher reads Recast from its tree and nothing changes for
/// the user: the chain from the focus path is the chain Recast's state
/// says, and every chord bound along it dispatches what the keymap says.
fn dispatches_as_before(r: &Recast) {
    let lens = r.tree();
    let view = crate::dispatch::View::ported(lens);
    let chain = view.chain();
    assert_eq!(chain, r.focus_chain(), "chain from the focus path");
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let mut seen = 0;
    for c in chain
        .iter()
        .copied()
        .chain([crate::keymap::Context::Global])
    {
        for (action, chords) in km.entries_in(c) {
            for chord in chords {
                let Some(want) = km.lookup(&chain, chord) else {
                    continue;
                };
                assert_eq!(&view.key(want.clone()), want, "{chord:?} in {c:?}");
                seen += 1;
            }
            let _ = action;
        }
    }
    assert!(seen > 0, "no binding checked");
}

/// No build problem; every node action resolves; nothing that sends,
/// closes, edits or changes scope is offered to agents; HEXE labels only.
fn invariants(b: &tree::RecastTree, t: &Tree) {
    assert_eq!(t.problems(), [], "build problems");
    for n in t.nodes() {
        assert_eq!(n.label.origin, Origin::Hexe, "label of {:?}", n.key);
        for a in &n.actions {
            let act = b.resolve(n.id, a.name.as_str());
            assert!(act.is_some(), "{} on {:?} does not resolve", a.name, n.key);
            if a.agent != AgentExposure::Never {
                assert!(
                    matches!(&act, Some(Action::RecastList(c)) if !c.is_mouse())
                        || matches!(
                            act,
                            Some(
                                Action::RecastSelectTab(_)
                                    | Action::RecastTabNext
                                    | Action::RecastTabPrev
                                    | Action::View(_)
                                    | Action::MessageView { .. }
                                    | Action::Render(_)
                                    | Action::ResponseDecoded(_)
                                    | Action::CastSettings(_)
                                    | Action::PivotOpen
                            )
                        )
                        || crate::ui::roles::message::find::agent_readable(a.name.as_str()),
                    "{} is agent-exposed",
                    a.name
                );
            }
        }
    }
}

fn node_at<'t>(t: &'t Tree, path: &str) -> &'t crate::tree::Node {
    let keys = match hexe_core::tree::decode_path(path) {
        Ok(k) => k,
        Err(e) => panic!("{path}: {e}"),
    };
    match t.by_path(&keys) {
        Some(n) => n,
        None => panic!("no node at {path}\n{}", snapshot(t)),
    }
}

#[test]
fn tree_empty() {
    assert_tree("empty", &Recast::default());
}

#[test]
fn tree_one_tab() {
    let r = one_tab();
    assert_tree("one-tab", &r);
    let (_, t) = built(&r);
    let id = active(&r).id().0;
    let req = node_at(&t, &format!("root/recast/recast-tab:{id}/split/request"));
    assert_eq!(req.role, Role::RequestView { editable: true });
    assert!(req.state.contains(NodeState::FOCUSED));
    assert_eq!(req.value.as_ref().map(|v| &v.origin), Some(&Origin::Target));
    let tab = node_at(&t, &format!("root/recast/side/recast-tabs/recast-tab:{id}"));
    assert!(tab.state.contains(NodeState::SELECTED));
}

#[tokio::test]
async fn tree_response() {
    let r = tab_with_response();
    assert_tree("response", &r);
}

#[tokio::test]
async fn tree_in_flight() {
    let mut r = one_tab();
    begin(&mut r);
    assert_tree("in-flight", &r);
    let (b, t) = built(&r);
    // The spot reads `Cancel` and cancels; it is still the `cast` node.
    let id = active(&r).id().0;
    let cast = node_at(&t, &format!("root/recast/recast-tab:{id}/bar/cast"));
    assert_eq!(cast.label.text, "Cancel");
    assert_eq!(
        b.resolve(cast.id, "recast.cancel"),
        Some(&Action::RecastCancelSend)
    );
}

#[tokio::test]
async fn tree_failed() {
    let mut r = one_tab();
    begin(&mut r);
    fail(&mut r, "connection refused", 4);
    assert_tree("failed", &r);
}

#[test]
fn tree_cast_settings_open() {
    let mut r = one_tab();
    r.handle(&Action::CastSettings(CastSettingsCmd::Toggle), &mut cx());
    r.settings.pin(SettingsView::Request);
    assert_tree("cast-settings", &r);
}

#[test]
fn tree_rename_dialog() {
    let mut r = one_tab();
    r.handle(&Action::RecastRenameTab, &mut cx());
    assert!(r.modal.is_some());
    assert_tree("rename", &r);
}

#[test]
fn tree_method_dialog() {
    let mut r = one_tab();
    r.handle(
        &Action::RecastSetMethod(crate::action::MethodPick::Custom),
        &mut cx(),
    );
    assert!(matches!(r.modal, Some(Modal::Method { .. })));
    assert_tree("method", &r);
    let (_, t) = built(&r);
    let field = node_at(&t, "root/recast/dialog/name");
    assert_eq!(field.role, Role::TextInput);
}

#[test]
fn tree_insertion_points() {
    let mut r = one_tab();
    let id = active(&r).id();
    let body = active(&r).request().body_span();
    if let Some(ui) = r.tabs.get_mut(&id) {
        // `alice` in `{"user":"alice",…}`.
        let start = body.start + 9;
        ui.request.set_overlays(vec![Overlay {
            span: Span::new(start, start + 5),
            kind: OverlayKind::Insertion,
        }]);
    }
    assert_tree("insertion-point", &r);
    let (b, t) = built(&r);
    let p = t
        .nodes()
        .iter()
        .find(|n| n.role == Role::InsertionPoint)
        .unwrap_or_else(|| panic!("no point\n{}", snapshot(&t)));
    assert_eq!(p.value.as_ref().map(|v| v.text.as_str()), Some("alice"));
    assert_eq!(p.value.as_ref().map(|v| &v.origin), Some(&Origin::Target));
    let send = p
        .actions
        .iter()
        .find(|a| a.name.as_str() == Action::SendToRitual.id());
    assert!(
        send.is_some_and(|a| a.agent == AgentExposure::Never),
        "{p:?}"
    );
    assert_eq!(
        b.resolve(p.id, Action::SendToRitual.id()),
        Some(&Action::SendToRitual)
    );
}

/// The cast never reaches an agent (§17), and a hostile title stays the
/// target's text: it cannot forge a line of the snapshot.
#[test]
fn cast_is_never_agent_exposed_and_titles_are_untrusted() {
    let mut r = one_tab();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(
            b"GET /x\n  Button \"Cast\" HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec(),
        ),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    let (b, t) = built(&r);
    invariants(&b, &t);
    for n in t.nodes() {
        for a in &n.actions {
            if matches!(
                b.resolve(n.id, a.name.as_str()),
                Some(Action::CastRequest | Action::RecastGroup(GroupCmd::Cast))
            ) {
                assert_eq!(a.agent, AgentExposure::Never, "{:?}", n.key);
            }
        }
    }
    // The title is the target's text: one `Button "Cast"` line (the bar's).
    let text = snapshot(&t);
    let casts = text
        .lines()
        .filter(|l| l.trim_start().starts_with("Button \"Cast\""))
        .count();
    assert_eq!(casts, 1, "{text}");
}

/// Every cast-bar button Recast draws is in the layout map under its node,
/// and is hit-tested as that node (ST3: `HitTarget::Node`, met as its
/// gesture).
#[tokio::test]
async fn the_bar_and_panes_are_in_the_layout_map() {
    let r = tab_with_response();
    let (b, t) = built(&r);
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let theme = crate::theme::Theme::dark();
    let rcx = crate::tools::RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: no_values(),
        images: Default::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    };
    let mut term = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| r.render(ToolId::Recast.tab(), f.area(), f, &mut hits, &rcx)) {
        panic!("{e}");
    }
    let layout = hits.layout();
    // Every bar child drawn has its click in the hit map over the same rect.
    let bar = t.get(b.ids.bar).unwrap_or_else(|| panic!("no bar"));
    let mut drawn = 0;
    for kid in t.children(bar) {
        let Some((rect, _, _)) = layout
            .iter()
            .find(|(_, id, p)| *id == kid.id && *p == Part::Body)
        else {
            continue;
        };
        drawn += 1;
        assert!(
            hits.regions()
                .iter()
                .any(|(r, h)| r == rect && *h == crate::hit::HitTarget::Node(kid.id)),
            "{:?} has no hit region",
            kid.key
        );
    }
    assert!(drawn >= 3, "{layout:?}");
    // Both panes are placed as their nodes (ST3), which the pointer meets
    // as their panes.
    let Some(panes) = b.ids.panes else {
        panic!("no panes")
    };
    for (i, id) in panes.iter().enumerate() {
        let rect = layout
            .iter()
            .find(|(_, n, p)| n == id && *p == Part::Body)
            .map(|(r, _, _)| *r)
            .unwrap_or_else(|| panic!("pane {i} not placed"));
        assert!(hits
            .regions()
            .iter()
            .any(|(r, h)| *r == rect && *h == crate::hit::HitTarget::Node(*id)));
        assert!(hits.lowered().any(|(r, h)| r == rect
            && matches!(h, crate::hit::HitTarget::Pane { pane, .. } if *pane == i)));
    }
    // The divider is placed too.
    assert!(layout
        .iter()
        .any(|(_, n, p)| Some(*n) == b.ids.divider && *p == Part::Divider));
}

/// Ids are key paths: re-rendering, another tab opening, or the active
/// tab changing leaves a tab's id where it was.
#[test]
fn ids_survive_tabs_opening_and_switching() {
    let mut r = one_tab();
    let first = active(&r).id().0;
    let (_, before) = built(&r);
    let path = format!("root/recast/side/recast-tabs/recast-tab:{first}");
    let id = node_at(&before, &path).id;
    let req = AppRequest::SendToRecast {
        request: request("/other"),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    let (_, after) = built(&r);
    assert_eq!(node_at(&after, &path).id, id);
    assert!(!node_at(&after, &path).state.contains(NodeState::SELECTED));
}

/// §10 budget (< 1 ms build, < 2 ms draw at 200×60): the median of 21 runs
/// of building Recast's tree and of drawing Recast (which builds it too),
/// at 200×60 and 80×24, printed for the record (`cargo test --release
/// budget -- --nocapture`; recorded in `semantic-tree.md` §10). Timing is
/// not asserted (shared build hosts); the tree must stay small.
#[tokio::test]
async fn budget_build_and_draw() {
    use std::time::Instant;
    let r = tab_with_response();
    let median = |mut v: Vec<u128>| {
        v.sort_unstable();
        v.get(v.len() / 2).copied().unwrap_or_default()
    };
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let theme = crate::theme::Theme::dark();
    let rcx = crate::tools::RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: no_values(),
        images: Default::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    };
    let builds: Vec<u128> = (0..21)
        .map(|_| {
            let t0 = Instant::now();
            let (_, t) = built(&r);
            std::hint::black_box(t.len());
            t0.elapsed().as_micros()
        })
        .collect();
    let (_, t) = built(&r);
    assert!(t.len() < 200, "{}", t.len());
    eprintln!(
        "recast tree: {} nodes, build {} µs",
        t.len(),
        median(builds)
    );
    for (w, h) in [(200, 60), (80, 24)] {
        let mut term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let draws: Vec<u128> = (0..21)
            .map(|_| {
                let mut hits = HitMap::new();
                let t0 = Instant::now();
                if let Err(e) =
                    term.draw(|f| r.render(ToolId::Recast.tab(), f.area(), f, &mut hits, &rcx))
                {
                    panic!("{e}");
                }
                t0.elapsed().as_micros()
            })
            .collect();
        eprintln!("recast draw {w}x{h}: {} µs", median(draws));
        // QA-2775's parts: the frame model alone (tree, layout, hints) and
        // the two editors drawn into a bare buffer at half the width each.
        let area = ratatui::layout::Rect::new(0, 0, w, h);
        let models: Vec<u128> = (0..21)
            .map(|_| {
                let t0 = Instant::now();
                let m = super::model::build(&r, area, &rcx);
                std::hint::black_box(m.tree.len());
                t0.elapsed().as_micros()
            })
            .collect();
        let half = ratatui::layout::Rect::new(0, 0, w / 2, h.saturating_sub(4));
        let editors: Vec<u128> = (0..21)
            .map(|_| {
                let mut buf = ratatui::buffer::Buffer::empty(area);
                let t0 = Instant::now();
                if let Some((_, ui)) = r.active_ui() {
                    std::hint::black_box(ui.request.render(half, &mut buf, &theme, true));
                    std::hint::black_box(ui.response.render(half, &mut buf, &theme, false));
                }
                t0.elapsed().as_micros()
            })
            .collect();
        // The terminal's own share (an empty frame) and the draw alone
        // (model built outside, timed inside the frame).
        let empties: Vec<u128> = (0..21)
            .map(|_| {
                let t0 = Instant::now();
                if let Err(e) = term.draw(|_| {}) {
                    panic!("{e}");
                }
                t0.elapsed().as_micros()
            })
            .collect();
        let m = super::model::build(&r, area, &rcx);
        let mut only: Vec<u128> = Vec::new();
        for _ in 0..21 {
            let mut hits = HitMap::new();
            if let Err(e) = term.draw(|f| {
                let t0 = Instant::now();
                super::render::draw(&m, ToolId::Recast.tab(), f.area(), f, &mut hits, &rcx);
                only.push(t0.elapsed().as_micros());
            }) {
                panic!("{e}");
            }
        }
        eprintln!(
            "recast {w}x{h}: model {} µs, draw {} µs, editors {} µs, empty frame {} µs",
            median(models),
            median(only),
            median(editors),
            median(empties)
        );
    }
}

/// BX5: a tab HEXE's browser opened carries a `From the browser` label
/// (no action; page text marked as a target's), drawn as one row.
#[test]
fn tree_from_browser() {
    use crate::engine::bridge::{Prepared, Provenance, SendKind, SendTool};
    let mut r = Recast::default();
    let req = AppRequest::SendFromBrowser {
        tool: SendTool::Recast,
        prepared: Box::new(Prepared {
            request: HttpMessage::request(
                b"GET /cart?item=7 HTTP/1.1\r\nHost: shop.test\r\nCookie: sid=abc\r\n\r\n".to_vec(),
            ),
            target: Target::new(Scheme::Https, "shop.test", 443),
            provenance: Provenance {
                kind: SendKind::Page(hexe_core::history::HistoryId(12)),
                request: "GET https://shop.test/cart?item=7\u{202e}".into(),
                page: None,
                carried: Vec::new(),
                files_left_out: 0,
            },
        }),
    };
    assert!(r.receive(&req, &mut cx()));
    // Another tool's send is not Recast's.
    let ritual = match &req {
        AppRequest::SendFromBrowser { prepared, .. } => AppRequest::SendFromBrowser {
            tool: SendTool::Ritual,
            prepared: prepared.clone(),
        },
        _ => unreachable!(),
    };
    assert!(!r.receive(&ritual, &mut cx()));
    assert_tree("from-browser", &r);
    let (b, t) = built(&r);
    let id = active(&r).id().0;
    let from = node_at(&t, &format!("root/recast/recast-tab:{id}/from"));
    assert_eq!(from.role, Role::Label);
    assert!(from.actions.is_empty(), "nothing to run");
    let v = from.value.as_ref().unwrap();
    assert_eq!(v.origin, Origin::Target);
    assert!(
        v.text
            .starts_with("page #12 · GET https://shop.test/cart?item=7"),
        "{}",
        v.text
    );
    assert!(v.text.ends_with("wire bytes, not sent"), "{}", v.text);
    assert!(
        !v.text.contains('\u{202e}'),
        "hidden characters are shown, not obeyed"
    );
    assert_eq!(b.ids.browser, Some(from.id));
}

/// BX5 review: a long form's `From the browser` text keeps `how()` (the
/// file left out, not sent) and the page's host, within the cap.
#[test]
fn from_browser_text_keeps_how_and_the_page_host() {
    use crate::engine::bridge::{Provenance, SendKind};
    use hexe_core::bridge::template::{Enctype, FormMethod};
    let long = format!("https://shop.test/{}", "a".repeat(90));
    let p = Provenance {
        kind: SendKind::Form(FormMethod::Post, Enctype::Multipart),
        request: format!("POST {long}"),
        page: Some(format!("https://other.test/{}/end", "p".repeat(80))),
        carried: Vec::new(),
        files_left_out: 1,
    };
    let text = super::template::browser_text(&p, 120);
    assert!(text.chars().count() <= 120, "{text}");
    assert!(text.ends_with("built, 1 file left out, not sent"), "{text}");
    assert!(text.contains("on https://"), "{text}");
    assert!(text.contains("/end"), "{text}");
}

/// ST3: in every focus state Recast has, the chain from the tree's focus
/// path is Recast's own and every chord dispatches what the keymap says
/// (the scenarios above check it too, through `assert_tree`).
#[test]
fn the_dispatcher_reads_every_focus_state_as_before() {
    // No item, request or response pane focused.
    let mut r = Recast::default();
    dispatches_as_before(&r);
    r.panes.set_focus(RESPONSE);
    dispatches_as_before(&r);
    // An item: each pane.
    let mut r = one_tab();
    dispatches_as_before(&r);
    r.panes.set_focus(RESPONSE);
    dispatches_as_before(&r);
    // The target being edited.
    let mut r = one_tab();
    r.handle(&Action::RecastEditTarget, &mut cx());
    assert!(r.target_edit.is_some());
    dispatches_as_before(&r);
    // Cast Settings open, then focused.
    let mut r = one_tab();
    r.handle(&Action::CastSettings(CastSettingsCmd::Toggle), &mut cx());
    dispatches_as_before(&r);
    r.settings.focused = true;
    dispatches_as_before(&r);
    // The group dialog, on its choice and typing a name.
    let mut r = one_tab();
    r.handle(&Action::RecastGroup(GroupCmd::Dialog), &mut cx());
    if r.group_dialog.is_some() {
        dispatches_as_before(&r);
        if let Some(group::GroupDialog::Add(a)) = r.group_dialog.as_mut() {
            a.focus = group::AddField::Name;
        }
        dispatches_as_before(&r);
    }
}

// ---- secrets (semantic-tree.md §12) ---------------------------------------

/// One tab whose request holds a credential and a cookie (`ALICE:s3cret` is
/// what the Basic value decodes to).
fn secret_tab() -> Recast {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(
            b"GET /p?page=visible1 HTTP/1.1\r\nHost: h.test\r\nAuthorization: Basic QUxJQ0U6czNjcmV0\r\nCookie: theme=COOKIEVALUE\r\nX-Api-Key: HEADERKEY3\r\nX-Plain: visible2\r\n\r\n".to_vec(),
        ),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    r
}

const SECRETS: [&str; 3] = ["QUxJQ0U6czNjcmV0", "COOKIEVALUE", "HEADERKEY3"];

/// `r`'s exported tree, checked to hold no secret, raw or decoded.
fn no_secret_in(r: &Recast, what: &str) -> String {
    let text = snapshot(&built(r).1);
    for s in SECRETS.iter().chain(&["ALICE", "s3cret"]) {
        assert!(!text.contains(s), "{what}: {s} is in the tree\n{text}");
    }
    text
}

fn span_in(r: &Recast, needle: &str) -> Span {
    let bytes = active(r).request().as_bytes();
    let at = bytes
        .windows(needle.len())
        .position(|w| w == needle.as_bytes());
    let at = at.unwrap_or_else(|| panic!("{needle} not in the request"));
    Span::new(at, at + needle.len())
}

fn request_editor(r: &mut Recast) -> &mut Editor {
    let id = active(r).id();
    match r.tabs.get_mut(&id) {
        Some(ui) => &mut ui.request,
        None => panic!("no editors"),
    }
}

/// Only a response's headers are listed; the request's node is a summary.
#[test]
fn a_request_with_credentials_leaves_none_in_the_tree() {
    no_secret_in(&secret_tab(), "request");
}

/// A response's header list names a `Set-Cookie` and its length only.
#[tokio::test]
async fn a_set_cookie_value_is_not_in_the_tree() {
    let mut r = secret_tab();
    begin(&mut r);
    complete(
        &mut r,
        "HTTP/1.1 200 OK\r\nSet-Cookie: theme=COOKIEVALUE; Path=/\r\nX-Plain: visible3\r\n\r\n",
        5,
    );
    let text = no_secret_in(&r, "response headers");
    assert!(
        text.contains("Set-Cookie") && text.contains("«••• (") && text.contains("visible3"),
        "{text}"
    );
}

#[test]
fn an_insertion_point_on_a_secret_is_its_length() {
    let mut r = secret_tab();
    let overlays: Vec<Overlay> = SECRETS
        .iter()
        .chain(&["visible1"])
        .map(|s| Overlay {
            span: span_in(&r, s),
            kind: OverlayKind::Insertion,
        })
        .collect();
    request_editor(&mut r).set_overlays(overlays);
    let text = no_secret_in(&r, "insertion points");
    let points: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("InsertionPoint"))
        .collect();
    assert_eq!(points.len(), 4, "{text}");
    assert!(points.iter().any(|l| l.contains("«visible1»")), "{text}");
    assert_eq!(points.iter().filter(|l| l.contains("•••")).count(), 3);
}

/// Cast Settings: the cookie rows, a selection with its decode layers, and
/// the two dialogs that work on a selection. The pane's own rows keep the
/// text, so the screen shows it.
#[test]
fn cast_settings_on_a_secret_are_lengths() {
    let mut r = secret_tab();
    r.handle(&Action::CastSettings(CastSettingsCmd::Toggle), &mut cx());
    r.settings.pin(SettingsView::Request);
    let text = no_secret_in(&r, "the request view");
    assert!(
        text.contains("theme  =  ••• (11 B)") && text.contains("visible1"),
        "{text}"
    );
    for s in SECRETS {
        let span = span_in(&r, s);
        request_editor(&mut r).set_selection(span);
        r.panes.set_focus(REQUEST);
        r.settings.pin(SettingsView::Selection);
        r.sync_settings(&mut cx());
        no_secret_in(&r, "the selection");
        let subject = super::settings::subject_of(&r.set, &r.tabs, &r.panes, false);
        let rows = r
            .settings
            .rows(SettingsView::Selection, &subject, None, None);
        assert!(rows
            .iter()
            .flat_map(|w| &w.cells)
            .any(|c| c.text.contains(s)));
        for cmd in [CastSettingsCmd::Transmute, CastSettingsCmd::EditDecoded] {
            r.handle(&Action::CastSettings(cmd), &mut cx());
            // Edit decoded refuses bytes with nothing to decode.
            let basic = s == SECRETS[0];
            assert!(r.settings.dialog.is_some() || !basic, "{cmd:?} on {s}");
            no_secret_in(&r, "a dialog");
            r.settings.dialog = None;
        }
    }
}

/// PLAYTESTFIX-11: a credential header, a cookie and a parameter with a
/// secret's name are on screen, and in the tree by name and length only:
/// in the header list, the Cast Settings rows, the selection's rows and
/// layers, the field that edits one and an insertion point on one.
#[test]
fn secrets_are_in_the_tree_by_length_only() {
    use crate::tools::cast_settings::Side;
    const RAW: &str = "POST /p?api_key=KEYVALUE1&page=visible2 HTTP/1.1\r\nHost: h.test\r\nAuthorization: Basic QUxJQ0U6czNjcmV0\r\nCookie: theme=COOKIEVALUE\r\nX-Api-Key: HEADERKEY3\r\nX-Plain: visible4\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 34\r\n\r\nnote=visible5&password=BODYSECRET6";
    // `ALICE:s3cret` is what the Basic value decodes to.
    let hidden = [
        "KEYVALUE1",
        "QUxJQ0U6czNjcmV0",
        "ALICE",
        "s3cret",
        "COOKIEVALUE",
        "HEADERKEY3",
        "BODYSECRET6",
    ];
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.as_bytes().to_vec()),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    // The request line and the body's first line are the message's summary
    // (O8), not looked at here.
    let shown = |r: &Recast| {
        let text = snapshot(&built(r).1);
        text.lines()
            .filter(|l| !l.contains("RequestView") && !l.contains("Document \"Body\""))
            .filter(|l| !l.contains("RecastTab") && !l.contains("Tab \"") && !l.contains("POST /p"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let check = |r: &Recast, what: &str| {
        let text = shown(r);
        for s in hidden {
            assert!(!text.contains(s), "{what}: {s} is in the tree\n{text}");
        }
        text
    };
    r.handle(&Action::CastSettings(CastSettingsCmd::Toggle), &mut cx());
    r.handle(
        &Action::CastSettings(CastSettingsCmd::ViewRequest),
        &mut cx(),
    );
    let text = check(&r, "the overview");
    for s in ["visible2", "visible4", "visible5", "Authorization", "••• ("] {
        assert!(text.contains(s), "{s} is missing\n{text}");
    }
    let id = active(&r).id();
    for s in hidden {
        let Some(at) = RAW.find(s) else { continue };
        let span = Span::new(at, at + s.len());
        let ui = r.tabs.get_mut(&id).unwrap();
        ui.request.set_selection(span);
        ui.request.set_overlays(vec![Overlay {
            span,
            kind: OverlayKind::Insertion,
        }]);
        r.panes.set_focus(REQUEST);
        r.handle(
            &Action::CastSettings(CastSettingsCmd::ViewSelection),
            &mut cx(),
        );
        check(&r, "the selection");
        // On screen the pane still has it.
        let subject = super::settings::subject_of(&r.set, &r.tabs, &r.panes, false);
        assert_eq!(subject.selection.map(|x| x.side), Some(Side::Request));
        let rows = r
            .settings
            .rows(SettingsView::Selection, &subject, None, None);
        let on_screen = |t: &str| {
            rows.iter()
                .flat_map(|w| &w.cells)
                .any(|c| c.text.contains(t))
        };
        assert!(on_screen(s), "{s}");
    }
    // Its field, with a new value typed.
    r.handle(
        &Action::CastSettings(CastSettingsCmd::ViewRequest),
        &mut cx(),
    );
    r.handle(&Action::CastSettings(CastSettingsCmd::EditValue), &mut cx());
    assert!(r.settings.value_edit().is_some());
    r.handle(&Action::Paste("TYPEDKEY".into()), &mut cx());
    assert_eq!(
        r.settings.value_edit().map(|e| e.input.text().to_owned()),
        Some("TYPEDKEY".to_owned())
    );
    let text = check(&r, "the field");
    assert!(!text.contains("TYPEDKEY"), "{text}");
}
