//! MAP-SRC (`docs/ux/map.md` §32): the shares under `smb` and the file
//! browser of one share. Everything shown comes from the store (here: the
//! replies a fake engine gives); the three things that start a tool go
//! through the gate and a dialog first. By keyboard and by mouse, at the
//! round-3 sizes.

use std::collections::HashMap;
use std::path::Path;

use hexe_core::assets::ServiceId;
use hexe_core::jobs::{JobId, JobState, JobSummary};
use hexe_core::rtree::browse::{self, Account, Env, Grants, Needs, Request, What};
use hexe_core::rtree::interest::Interest;
use hexe_core::rtree::store::Filter;
use hexe_core::rtree::{
    Access, Change, EntryKind, Hit, ListingInfo, Node, NodeId as RNodeId, Outcome, Root, RootId,
    RootKind,
};
use hexe_core::tools::{AlwaysAllow, Decision};

use super::super::super::actions::{ShareChip, ShareCmd};
use super::super::super::shares::{self, Call as RCall, Intent};
use super::super::super::tests::Fake;
use super::super::super::{TargetApi, SURF_TREE};
use super::*;
use crate::engine::rtree::{BrowseAs, RtreeReply, Want};
use crate::engine::EngineNotice;
use ratatui::layout::Rect;

use crate::tools::{AppRequest, ToolCx};

const FINANCE: RootId = RootId(2);
const SMB: ServiceId = ServiceId(5);
/// 21 Dec 2026 14:40:00 UTC, in microseconds.
const LISTED_US: i64 = 1_797_864_000_000_000;
/// 14 Dec 2026 02:00:00 UTC.
const DEC14: i64 = 1_797_213_600;

fn listed(at_us: i64) -> ListingInfo {
    ListingInfo {
        tool: "nxc".to_owned(),
        identity: Some("corp\\svc_backup".to_owned()),
        at_us,
        outcome: Outcome::Complete,
        job: None,
    }
}

fn node(id: i64, name: &str, kind: EntryKind) -> Node {
    Node {
        id: RNodeId(id),
        root: FINANCE,
        parent: Some(RNodeId(1)),
        name: name.to_owned(),
        kind,
        size: None,
        mtime: Some(DEC14),
        first_seen: Some(listed(LISTED_US - 3 * 86_400_000_000)),
        last_seen: Some(listed(LISTED_US)),
        listed: None,
        children: 0,
        listed_mtime: None,
        denied: None,
        change: None,
        was_size: None,
        was_mtime: None,
        interest: None,
        download: None,
    }
}

fn dir(id: i64, name: &str, children: Option<u64>) -> Node {
    let mut n = node(id, name, EntryKind::Dir);
    if let Some(c) = children {
        n.listed = Some(listed(LISTED_US));
        n.children = c;
    }
    n
}

fn file(id: i64, name: &str, size: u64) -> Node {
    let mut n = node(id, name, EntryKind::File);
    n.size = Some(size);
    n
}

fn root(id: i64, name: &str, access: Option<(bool, bool)>, is_listed: bool) -> Root {
    Root {
        id: RootId(id),
        service: SMB,
        kind: RootKind::SmbShare,
        name: name.to_owned(),
        share_type: Some(if name == "IPC$" { "IPC" } else { "DISK" }.to_owned()),
        remark: (name == "Finance$").then(|| "Finance department".to_owned()),
        top: RNodeId(id * 1000),
        access: access
            .map(|(read, write)| Access {
                identity: "corp\\svc_backup".to_owned(),
                read,
                write,
                at_us: LISTED_US,
            })
            .into_iter()
            .collect(),
        first_seen_us: LISTED_US,
        last_seen_us: LISTED_US,
        changed: if name == "Finance$" { 4 } else { 0 },
        interesting: if name == "Finance$" { 3 } else { 0 },
        unopened: if name == "Finance$" { 2 } else { 0 },
        listed: is_listed,
    }
}

fn roots() -> Vec<Root> {
    vec![
        root(1, "ADMIN$", Some((false, false)), false),
        root(2, "Finance$", Some((true, false)), true),
        root(3, "IPC$", None, false),
        root(4, "IT", Some((true, true)), true),
        root(5, "Scans", Some((true, false)), false),
    ]
}

/// The pretend store and gate behind the fake engine.
struct World {
    dirs: HashMap<Vec<String>, (Node, Vec<Node>)>,
    grants: Grants,
    jobs: i64,
    creds: Vec<hexe_core::creds::CredentialRef>,
    /// Out of scope: every run asks.
    out_of_scope: bool,
    /// The sources behind the gate (MAP-SRC2).
    sources: std::rc::Rc<hexe_core::rtree::source::SourceRegistry>,
    /// The roots the store answers with.
    roots: Vec<Root>,
}

#[derive(Debug)]
struct Ask;
impl hexe_core::tools::TargetPolicy for Ask {
    fn check(&self, _host: &str) -> Decision {
        Decision::NeedsConfirmation
    }
}

fn p(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

fn world() -> World {
    let mut dirs = HashMap::new();
    let mut top = dir(2000, "", Some(7));
    top.parent = None;
    let mut reports = dir(14, "Reports", None);
    reports.denied = Some("STATUS_ACCESS_DENIED".to_owned());
    let mut xlsx = file(15, "budget_2027_draft.xlsx", 482_113);
    xlsx.interest = None;
    dirs.insert(
        p(&[]),
        (
            top,
            vec![
                dir(10, "Archive", Some(0)),
                dir(11, "Backups", Some(7)),
                dir(12, "Invoices", Some(2)),
                dir(13, "Payroll", None),
                reports.clone(),
                xlsx,
                file(16, "desktop.ini", 282),
            ],
        ),
    );
    let mut y2026 = dir(21, "2026", Some(4));
    y2026.change = Some(Change::Changed);
    y2026.was_mtime = Some(DEC14 - 86_400 * 7);
    let mut bak_new = file(23, "ERP_2026-12-21.bak", 4_831_838_208);
    bak_new.change = Some(Change::New);
    bak_new.interest = Some(Interest::Backup);
    bak_new.mtime = Some(DEC14 + 7 * 86_400);
    let mut bak = file(22, "ERP_2026-12-14.bak", 4_724_464_025);
    bak.interest = Some(Interest::Backup);
    let mut vault = file(24, "finance-vault.kdbx", 39_102);
    vault.interest = Some(Interest::Creds);
    vault.mtime = Some(1_791_033_660);
    let mut gone = file(25, "old-notes.txt", 911);
    gone.change = Some(Change::Gone);
    let mut notes = file(26, "restore-notes.txt", 1_945);
    notes.change = Some(Change::Changed);
    notes.was_size = Some(1_201);
    dirs.insert(
        p(&["Backups"]),
        (
            dir(11, "Backups", Some(7)),
            vec![
                dir(20, "2025", None),
                y2026,
                bak,
                bak_new,
                vault,
                gone,
                notes,
            ],
        ),
    );
    let mut pdf = file(31, "RE-2026-12433.pdf", 202_759);
    pdf.download = Some(hexe_core::rtree::Download {
        sha256: "befc5465589424e60cee1a3e6d2cc80dedced65090f16659de4840608bbcf3aa".to_owned(),
        len: 202_759,
        file: "192.0.2.20/Finance$/Invoices/RE-2026-12433.pdf".to_owned(),
        identity: Some("corp\\svc_backup".to_owned()),
        at_us: LISTED_US + 6_900_000_000,
    });
    dirs.insert(
        p(&["Invoices"]),
        (
            dir(12, "Invoices", Some(2)),
            vec![file(30, "RE-2026-11871.pdf", 217_088), pdf],
        ),
    );
    dirs.insert(p(&["Archive"]), (dir(10, "Archive", Some(0)), Vec::new()));
    dirs.insert(p(&["Reports"]), (reports, Vec::new()));
    dirs.insert(p(&["Payroll"]), (dir(13, "Payroll", None), Vec::new()));
    World {
        dirs,
        grants: Grants::default(),
        jobs: 100,
        creds: Vec::new(),
        out_of_scope: false,
        sources: std::rc::Rc::default(),
        roots: roots(),
    }
}

impl World {
    fn hits(&self, keep: impl Fn(&Node) -> bool) -> Vec<Hit> {
        let mut out: Vec<Hit> = self
            .dirs
            .iter()
            .flat_map(|(path, (_, rows))| {
                rows.iter().filter(|n| keep(n)).map(|n| Hit {
                    node: n.clone(),
                    root_name: "Finance$".to_owned(),
                    service: SMB,
                    dir: path.clone(),
                })
            })
            .collect();
        out.sort_by(|a, b| (&a.dir, &a.node.name).cmp(&(&b.dir, &b.node.name)));
        out
    }

    fn reply(&mut self, call: RCall) -> Result<RtreeReply, String> {
        Ok(match call {
            RCall::Roots(service) => RtreeReply::Roots {
                service: Some(service),
                roots: self.roots.clone(),
            },
            RCall::Open(root, path) => {
                let found = (root == FINANCE)
                    .then(|| self.dirs.get(&path).cloned())
                    .flatten();
                RtreeReply::Opened {
                    root,
                    path,
                    node: found.as_ref().map(|(n, _)| Box::new(n.clone())),
                    rows: found.map(|(_, r)| r).unwrap_or_default(),
                }
            }
            RCall::Flat(filter) => {
                let hits = match &filter {
                    Filter::Changed(_) => self.hits(|n| n.change.is_some()),
                    Filter::Interesting(_) => self.hits(|n| n.interest.is_some()),
                    Filter::NotOpened(_) => self.hits(|n| {
                        n.kind == EntryKind::Dir && n.listed.is_none() && n.denied.is_none()
                    }),
                    Filter::Find(q) if q.trim().is_empty() => Vec::new(),
                    Filter::Find(q) => {
                        let q = q.to_lowercase();
                        self.hits(|n| n.name.to_lowercase().contains(&q))
                    }
                };
                RtreeReply::Flat { filter, hits }
            }
            RCall::Prepare(ask) => {
                let cred;
                let account = match ask.account {
                    BrowseAs::Null => Account::Null,
                    BrowseAs::Guest => Account::Guest,
                    BrowseAs::Anonymous => Account::Anonymous,
                    BrowseAs::Credential(id) => {
                        cred = self.creds.iter().find(|c| c.id == id).cloned();
                        match &cred {
                            Some(c) => Account::Credential(c),
                            None => return Err("no such credential".to_owned()),
                        }
                    }
                };
                let what = match ask.want {
                    Want::List(dir) => What::List { dir },
                    Want::Get { path, size } => What::Get {
                        path,
                        size,
                        evidence_root: "/tmp/hexe-test/evidence".into(),
                        max_bytes: 1 << 30,
                    },
                };
                let req = Request {
                    host: &ask.host,
                    service: &ask.service,
                    kind: ask.kind,
                    share: &ask.share,
                    account,
                    what,
                };
                let policy: &dyn hexe_core::tools::TargetPolicy = if self.out_of_scope {
                    &Ask
                } else {
                    &AlwaysAllow
                };
                let env = Env {
                    policy,
                    program: Path::new("/usr/bin/nxc"),
                    grants: &self.grants,
                    sources: &self.sources,
                };
                RtreeReply::Prepared(Box::new(
                    browse::prepare(&req, &env).map_err(|e| e.to_string())?,
                ))
            }
            RCall::Submit(prepared, confirmed) => {
                if prepared.needs() != Needs::Nothing && !confirmed {
                    return Err("not confirmed".to_owned());
                }
                if confirmed && prepared.is_listing() && prepared.needs() == Needs::Confirm {
                    self.grants.grant(prepared.place(), prepared.login());
                }
                self.jobs += 1;
                RtreeReply::Submitted {
                    job: JobId(self.jobs),
                    listing: prepared.is_listing(),
                }
            }
        })
    }
}

/// Answers every call the Map made, and the calls those answers cause.
fn pump(t: &mut Target, api: &Fake, w: &mut World) -> Vec<AppRequest> {
    pump_with(t, api, w, &mut ToolCx::default())
}

/// [`pump`] with the given context.
fn pump_with(t: &mut Target, api: &Fake, w: &mut World, cx: &mut ToolCx) -> Vec<AppRequest> {
    for _ in 0..32 {
        let calls: Vec<_> = api.rtree.borrow_mut().drain(..).collect();
        if calls.is_empty() {
            break;
        }
        for (request, call) in calls {
            let result = w.reply(call);
            t.on_notice(
                &EngineNotice::Rtree { request, result },
                Some(api as &dyn TargetApi),
                cx,
            );
        }
    }
    cx.take_requests()
}

fn press(t: &mut Target, api: &Fake, w: &mut World, a: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    let _ = t.handle_with(&a, Some(api as &dyn TargetApi), &mut cx);
    let mut out = cx.take_requests();
    out.extend(pump(t, api, w));
    out
}

fn share(c: ShareCmd) -> Action {
    Action::Target(TargetCmd::Share(c))
}

fn dialog(reqs: &[AppRequest]) -> Option<crate::dialog::Dialog> {
    reqs.iter().find_map(|r| match r {
        AppRequest::Confirm(d) => Some((**d).clone()),
        _ => None,
    })
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn answer(
    t: &mut Target,
    api: &Fake,
    w: &mut World,
    d: &crate::dialog::Dialog,
    yes: bool,
) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    t.on_dialog_with(d.id, yes, Some(api as &dyn TargetApi), &mut cx);
    let mut out = cx.take_requests();
    out.extend(pump(t, api, w));
    out
}

fn finish(t: &mut Target, api: &Fake, w: &mut World, job: i64, state: JobState) -> Vec<AppRequest> {
    let j = JobSummary {
        id: JobId(job),
        action_id: "nxc-dir".into(),
        action_version: 0,
        label: "nxc: list a folder".into(),
        tool: "nxc".into(),
        target: "192.0.2.20".into(),
        hosts: Vec::new(),
        state,
        queued: std::time::SystemTime::UNIX_EPOCH,
        started: None,
        ended: None,
        exit_code: Some(if state == JobState::Done { 0 } else { 1 }),
        signal: None,
        timed_out: false,
        display_command: "nxc".into(),
        scope_decision: Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: Some(HostId(2)),
        service_id: Some(SMB),
        rerunnable: false,
        import: None,
        urls: None,
    };
    let mut cx = ToolCx::default();
    t.on_notice(
        &EngineNotice::JobChanged(Box::new(j)),
        Some(api as &dyn TargetApi),
        &mut cx,
    );
    let mut out = cx.take_requests();
    out.extend(pump(t, api, w));
    out
}

/// The mock with the shares a tool listed on `fs01`'s smb service.
fn shares_target() -> Target {
    let mut t = mock_target();
    let mut x = extras();
    x.shares = roots();
    t.surface.set_extras(Arc::new(x));
    t.surface_refresh();
    t
}

/// The browser on `Finance$`, its top folder from the store.
fn browsing() -> (Target, Fake, World) {
    let mut t = shares_target();
    let api = Fake::default();
    let mut w = world();
    select(&mut t, "Finance$");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    assert!(
        dialog(&reqs).is_none(),
        "a listed share opens from the store"
    );
    let b = t.browser.as_mut().expect("the browser");
    b.year = 2026;
    b.account_label = "CORP\\svc_backup".to_owned();
    (t, api, w)
}

fn br(t: &Target) -> &shares::Browser {
    t.browser.as_deref().expect("the browser")
}

fn names(t: &Target) -> Vec<String> {
    let b = br(t);
    (0..b.len())
        .filter_map(|i| b.shown(i))
        .map(|s| s.name)
        .collect()
}

fn on(t: &mut Target, api: &Fake, w: &mut World, name: &str) {
    let i = (0..br(t).len())
        .position(|i| {
            br(t)
                .shown(i)
                .is_some_and(|s| s.name.trim_end_matches('\\') == name)
        })
        .unwrap_or_else(|| panic!("no entry {name}: {:?}", names(t)));
    press(t, api, w, share(ShareCmd::Select(i as u64)));
}

fn sent(api: &Fake) -> usize {
    api.rtree
        .borrow()
        .iter()
        .filter(|(_, c)| matches!(c, RCall::Prepare(_) | RCall::Submit(..)))
        .count()
}

// ---- the shares under their service --------------------------------------------

#[test]
fn a_service_lists_its_shares_and_says_what_the_account_may_do() {
    let t = shares_target();
    let smb = row(&t, "445 smb");
    assert!(smb.expanded, "shares show without a press");
    assert!(
        smb.detail.contains("5 shares · 3 readable"),
        "{}",
        smb.detail
    );
    let fin = row(&t, "Finance$");
    assert!(matches!(
        fin.kind,
        RowKind::Share {
            listed: Some(true),
            ..
        }
    ));
    assert_eq!((fin.detail.as_str(), fin.warn), ("read", None));
    // `write` is the warn tail; a share nobody may read is muted.
    assert_eq!(row(&t, "IT").warn, Some("write"));
    assert!(row(&t, "ADMIN$").muted);
    assert_eq!(row(&t, "ADMIN$").detail, "no access");
    assert!(row(&t, "IPC$").detail.contains("not a disk share"));
    assert!(matches!(
        row(&t, "Scans").kind,
        RowKind::Share {
            listed: Some(false),
            ..
        }
    ));
}

#[test]
fn the_text_filter_finds_a_share_by_name() {
    let mut t = shares_target();
    t.tree.set_text("finance");
    t.surface_refresh();
    let labels = labels(&t);
    assert!(labels.iter().any(|l| l.trim() == "Finance$"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.trim() == "ADMIN$"), "{labels:?}");
}

#[test]
fn a_share_row_offers_browse_and_its_facts() {
    for (w, h) in [(173, 53), (120, 40), (100, 30)] {
        let mut t = shares_target();
        select(&mut t, "Finance$");
        let mut a = lens_app(t, w + 1, h);
        // Beside the collapsed panel.
        a.no_panel();
        let s = a.screen();
        assert!(s.contains("Browse"), "{s}");
        assert!(s.contains("Finance department"), "{s}");
        assert!(
            s.contains("opening it sends nothing") || w < 120 && s.contains("sends nothing"),
            "{s}"
        );
        assert_screen!(a, "shares_01_services");
    }
}

// ---- opening, walking -----------------------------------------------------------

#[test]
fn enter_on_a_listed_share_reads_the_store_and_sends_nothing() {
    let (t, api, _) = browsing();
    assert_eq!(sent(&api), 0);
    assert_eq!(
        names(&t),
        [
            "Archive\\",
            "Backups\\",
            "Invoices\\",
            "Payroll\\",
            "Reports\\",
            "budget_2027_draft.xlsx",
            "desktop.ini"
        ]
    );
    let b = br(&t);
    assert_eq!(b.shown(0).map(|s| s.size).as_deref(), Some("0 items"));
    assert_eq!(b.shown(3).map(|s| s.size).as_deref(), Some("—"));
    assert_eq!(b.shown(4).map(|s| s.size).as_deref(), Some("denied"));
    assert!(b.footer().1.contains("from the store, no request"));
}

#[test]
fn a_listed_folder_opens_from_the_store_and_esc_walks_back_up() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Backups");
    let reqs = press(&mut t, &api, &mut w, Action::Target(TargetCmd::Expand));
    assert!(dialog(&reqs).is_none());
    assert_eq!(br(&t).path, ["Backups"]);
    assert_eq!(names(&t).len(), 7);
    // The parent column lists the folders beside it.
    assert_eq!(br(&t).beside.len(), 7);
    // Up: the folder left is the selected one.
    press(&mut t, &api, &mut w, Action::Target(TargetCmd::Collapse));
    assert!(br(&t).path.is_empty());
    assert_eq!(br(&t).selected().map(|n| n.name.as_str()), Some("Backups"));
    assert_eq!(sent(&api), 0, "walking listed folders sends nothing");
    // At the share's top, up is back to the services, and the leave to
    // list without asking ends.
    press(&mut t, &api, &mut w, Action::Cancel);
    assert!(t.browser.is_none());
    assert_eq!(api.left.borrow().as_slice(), [None]);
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("Finance$")
    );
}

#[test]
fn a_folder_nobody_listed_asks_once_per_share_then_lists() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Payroll");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("the first listing of a share is confirmed");
    assert!(d.title.contains("List Payroll on"), "{}", d.title);
    let code = d.code.as_ref().map(|c| c.text.clone()).unwrap_or_default();
    assert!(
        code.contains("--dir") && code.contains("Finance$"),
        "{code}"
    );
    assert!(!code.contains("spider"), "{code}");
    assert!(d.message.iter().any(|m| m.contains("Asked once")));
    assert!(t.browser.as_ref().is_some_and(|b| b.jobs.is_empty()));
    // No: nothing is queued.
    let none = answer(&mut t, &api, &mut w, &d, false);
    assert!(br(&t).jobs.is_empty() && none.is_empty());
    // Yes: one job, and the row says so.
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("asked again");
    answer(&mut t, &api, &mut w, &d, true);
    assert_eq!(br(&t).jobs.len(), 1);
    assert!(br(&t)
        .shown(br(&t).sel)
        .is_some_and(|s| s.size.ends_with("listing")));
    // It lands: the press said "open", so the browser is in it.
    w.dirs.insert(
        p(&["Payroll"]),
        (
            dir(13, "Payroll", Some(1)),
            vec![file(40, "2026-11.csv", 88_211)],
        ),
    );
    finish(&mut t, &api, &mut w, 101, JobState::Done);
    assert_eq!(br(&t).path, ["Payroll"]);
    assert_eq!(names(&t), ["2026-11.csv"]);
    // The next unlisted folder of the share runs without a question.
    press(&mut t, &api, &mut w, Action::Target(TargetCmd::Collapse));
    assert!(br(&t).path.is_empty());
    on(&mut t, &api, &mut w, "Backups");
    press(&mut t, &api, &mut w, Action::Confirm);
    on(&mut t, &api, &mut w, "2025");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    assert!(dialog(&reqs).is_none(), "confirmed once for this share");
    assert_eq!(br(&t).jobs.len(), 1);
}

/// UPSTREAM-4: a listing that needs no question says in its toast that the
/// tool does not use HEXE's upstream proxy.
#[tokio::test(flavor = "multi_thread")]
async fn a_listing_without_a_question_says_it_goes_direct() {
    let rig = crate::testkit::engine::RealEngine::start().await;
    let e = rig.engine.handle().clone();
    for proxy in ["", "http://127.0.0.1:9"] {
        e.upstream_configure(hexe_core::net::UpstreamConfig::read(proxy, "", &[], false));
        let (mut t, api, mut w) = browsing();
        // The first listing of the share is confirmed; the next one is not.
        on(&mut t, &api, &mut w, "Payroll");
        let reqs = press(&mut t, &api, &mut w, Action::Confirm);
        let d = dialog(&reqs).expect("asked once");
        answer(&mut t, &api, &mut w, &d, true);
        finish(&mut t, &api, &mut w, 101, JobState::Failed);
        on(&mut t, &api, &mut w, "Payroll");
        let mut cx = ToolCx::at(Some(e.clone()), std::time::Instant::now());
        let _ = t.handle_with(&Action::Confirm, Some(&api as &dyn TargetApi), &mut cx);
        let mut reqs = cx.take_requests();
        reqs.extend(pump_with(&mut t, &api, &mut w, &mut cx));
        assert!(dialog(&reqs).is_none());
        let said = toasts(&reqs).iter().any(|t| t.contains("not proxied"));
        assert_eq!(said, !proxy.is_empty(), "{:?}", toasts(&reqs));
    }
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

#[test]
fn a_failed_listing_says_so_and_stays_where_it_was() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Payroll");
    let d = dialog(&press(&mut t, &api, &mut w, Action::Confirm)).expect("asked");
    answer(&mut t, &api, &mut w, &d, true);
    let reqs = finish(&mut t, &api, &mut w, 101, JobState::Failed);
    assert!(
        toasts(&reqs).iter().any(|x| x.contains("failed")),
        "{reqs:?}"
    );
    assert!(br(&t).path.is_empty() && br(&t).jobs.is_empty());
}

#[test]
fn out_of_scope_asks_every_time() {
    let (mut t, api, mut w) = browsing();
    w.out_of_scope = true;
    on(&mut t, &api, &mut w, "Payroll");
    for _ in 0..2 {
        let d = dialog(&press(&mut t, &api, &mut w, share(ShareCmd::Relist))).expect("asked");
        assert!(
            d.message.iter().any(|m| m.contains("NOT in scope")),
            "{d:?}"
        );
        answer(&mut t, &api, &mut w, &d, true);
        let job = w.jobs;
        finish(&mut t, &api, &mut w, job, JobState::Done);
    }
}

#[test]
fn relist_lists_the_shown_folder_after_its_question() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Backups");
    press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&press(&mut t, &api, &mut w, share(ShareCmd::Relist))).expect("asked");
    assert!(d.title.contains("List Backups"), "{}", d.title);
    answer(&mut t, &api, &mut w, &d, true);
    assert!(br(&t).listing(FINANCE, &p(&["Backups"])));
    assert!(br(&t).footer().1.contains("listing as CORP\\svc_backup"));
    finish(&mut t, &api, &mut w, 101, JobState::Done);
    assert!(!br(&t).busy());
    assert_eq!(br(&t).path, ["Backups"], "a re-list stays in its folder");
}

// ---- download -------------------------------------------------------------------

#[test]
fn a_download_asks_for_every_file_and_names_the_evidence_path() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Backups");
    press(&mut t, &api, &mut w, Action::Confirm);
    on(&mut t, &api, &mut w, "finance-vault.kdbx");
    for round in 0..2 {
        let reqs = press(&mut t, &api, &mut w, share(ShareCmd::Download));
        let d = dialog(&reqs).unwrap_or_else(|| panic!("round {round}: asked for every file"));
        assert_eq!(d.title, "Download finance-vault.kdbx?");
        assert!(
            d.message
                .iter()
                .any(|m| m.contains("evidence/192.0.2.20/Finance$/Backups/finance-vault.kdbx")),
            "{:?}",
            d.message
        );
        assert!(d.message.iter().any(|m| m.contains("Asked for every file")));
        answer(&mut t, &api, &mut w, &d, true);
        assert!(br(&t).fetching(FINANCE, &p(&["Backups", "finance-vault.kdbx"])));
        assert!(br(&t)
            .shown(br(&t).sel)
            .is_some_and(|s| s.size.ends_with("fetching")));
        let job = w.jobs;
        let reqs = finish(&mut t, &api, &mut w, job, JobState::Done);
        assert!(
            toasts(&reqs)
                .iter()
                .any(|x| x.contains("stored as evidence")),
            "{reqs:?}"
        );
    }
}

#[test]
fn a_folder_or_a_gone_file_is_not_downloaded() {
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Backups");
    let reqs = press(&mut t, &api, &mut w, share(ShareCmd::Download));
    assert!(dialog(&reqs).is_none() && !toasts(&reqs).is_empty());
    press(&mut t, &api, &mut w, Action::Confirm);
    on(&mut t, &api, &mut w, "old-notes.txt");
    let reqs = press(&mut t, &api, &mut w, share(ShareCmd::Download));
    assert!(dialog(&reqs).is_none(), "gone at the last listing");
    assert_eq!(sent(&api), 0);
}

#[test]
fn the_account_button_asks_again_as_the_next_account() {
    let mut t = shares_target();
    let api = Fake::default();
    let mut w = world();
    let cred = hexe_core::creds::CredentialRef {
        id: hexe_core::creds::CredentialId::from_bytes([7; 16]),
        label: "backup".to_owned(),
        kind: hexe_core::creds::CredKind::Password,
        username: "svc_backup".to_owned(),
        domain: "CORP".to_owned(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    };
    w.creds.push(cred.clone());
    api.accounts.borrow_mut().push(cred);
    select(&mut t, "Scans");
    // A share nobody listed: opening it asks for its first listing.
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("the first listing");
    assert_eq!(d.title, "Browse Scans on fs01.corp.acme.test?");
    // The account that read the share is the stored credential.
    assert!(d.message[0].contains("CORP\\svc_backup"), "{:?}", d.message);
    let code = d.code.as_ref().map(|c| c.text.clone()).unwrap_or_default();
    assert!(
        code.contains("«cred:backup»") && !code.contains("hunter"),
        "{code}"
    );
    // `Account…`: the next one, checked again by the gate.
    let mut cx = ToolCx::default();
    t.on_dialog_extra_with(d.id, 0, Some(&api as &dyn TargetApi), &mut cx);
    let mut reqs = cx.take_requests();
    reqs.extend(pump(&mut t, &api, &mut w));
    let d2 = dialog(&reqs).expect("asked again");
    assert!(d2.message[0].starts_with("As guest"), "{:?}", d2.message);
    assert!(br(&t).jobs.is_empty(), "nothing ran in between");
}

/// Regression (real-app run): nxc reports `IPC$` as readable; a pipe is
/// still nothing to browse.
#[test]
fn a_share_that_is_not_a_disk_is_not_browsed_even_when_readable() {
    let mut t = mock_target();
    let mut x = extras();
    x.shares = vec![root(3, "IPC$", Some((true, false)), false)];
    t.surface.set_extras(Arc::new(x));
    t.surface_refresh();
    let ipc = row(&t, "IPC$");
    assert!(
        ipc.muted && ipc.detail.contains("not a disk share"),
        "{}",
        ipc.detail
    );
    assert!(matches!(ipc.kind, RowKind::Share { listed: None, .. }));
    let (api, mut w) = (Fake::default(), world());
    select(&mut t, "IPC$");
    press(&mut t, &api, &mut w, Action::Confirm);
    assert!(t.browser.is_none());
    assert_eq!(sent(&api), 0);
}

/// Regression (real-app run): a refused folder's footer said "not listed
/// yet".
#[test]
fn a_refused_folder_says_so_in_the_footer() {
    let t = state(16);
    assert!(matches!(br(&t).body(), shares::Body::Denied(_)));
    assert!(
        !br(&t).footer().1.contains("not listed yet"),
        "{}",
        br(&t).footer().1
    );
}

// ---- chips and find -------------------------------------------------------------

#[test]
fn the_chips_answer_from_the_store_over_the_whole_share() {
    let (mut t, api, mut w) = browsing();
    press(
        &mut t,
        &api,
        &mut w,
        share(ShareCmd::Show(ShareChip::Changed)),
    );
    assert_eq!(
        names(&t),
        [
            "Backups\\2026\\",
            "Backups\\ERP_2026-12-21.bak",
            "Backups\\old-notes.txt",
            "Backups\\restore-notes.txt"
        ]
    );
    let gone = br(&t).shown(2).expect("the gone file");
    assert!(gone.gone && gone.mark == Some(Change::Gone));
    press(
        &mut t,
        &api,
        &mut w,
        share(ShareCmd::Show(ShareChip::NotOpened)),
    );
    assert_eq!(names(&t), ["Payroll\\", "Backups\\2025\\"]);
    // Enter on a hit: its folder, the entry selected.
    press(&mut t, &api, &mut w, Action::ScrollDown);
    press(&mut t, &api, &mut w, Action::Confirm);
    assert_eq!(br(&t).chip, ShareChip::All);
    assert_eq!(br(&t).path, ["Backups"]);
    assert_eq!(br(&t).selected().map(|n| n.name.as_str()), Some("2025"));
    press(
        &mut t,
        &api,
        &mut w,
        share(ShareCmd::Show(ShareChip::Interesting)),
    );
    assert_eq!(names(&t).len(), 3);
    assert_eq!(sent(&api), 0, "the chips send nothing");
    // Esc leaves a chip for the folder it was opened in.
    press(&mut t, &api, &mut w, Action::Cancel);
    assert_eq!(br(&t).chip, ShareChip::All);
    assert!(t.browser.is_some());
}

#[test]
fn find_searches_the_store_as_you_type() {
    let (mut t, api, mut w) = browsing();
    press(
        &mut t,
        &api,
        &mut w,
        Action::Find(crate::action::FindCmd::Open),
    );
    assert!(t.share_typing());
    assert_eq!(
        t.surface_chain(SURF_TREE).first(),
        Some(&crate::keymap::Context::TextInput)
    );
    press(&mut t, &api, &mut w, Action::Paste("vault".to_owned()));
    assert_eq!(names(&t), ["Finance$\\Backups\\finance-vault.kdbx"]);
    assert!(br(&t).footer().1.contains("every listed share"));
    // Enter keeps the hits and gives the keys back to the list.
    press(&mut t, &api, &mut w, Action::Confirm);
    assert!(!t.share_typing() && br(&t).chip == ShareChip::Find);
    press(&mut t, &api, &mut w, Action::Confirm);
    assert_eq!(br(&t).path, ["Backups"]);
    assert_eq!(
        br(&t).selected().map(|n| n.name.as_str()),
        Some("finance-vault.kdbx")
    );
    assert_eq!(sent(&api), 0, "a find sends nothing");
}

/// A find hit on share `root`, called `name`, of service `service`.
fn hit_on(t: &mut Target, root: i64, name: &str, service: ServiceId, kind: EntryKind) {
    let mut n = node(900, "vault.kdbx", kind);
    n.root = RootId(root);
    n.size = Some(12);
    if kind == EntryKind::Dir {
        n.listed = Some(listed(LISTED_US));
    }
    let b = t.browser.as_mut().expect("the browser");
    b.chip = ShareChip::Find;
    b.hits = vec![Hit {
        node: n,
        root_name: name.to_owned(),
        service,
        dir: p(&["Backups"]),
    }];
    b.sel = 0;
}

/// What every action on the selected hit asks the engine for and tells
/// the user, nothing answered.
fn every_action(t: &mut Target, api: &Fake) -> (Vec<RCall>, Vec<AppRequest>) {
    api.rtree.borrow_mut().clear();
    let mut cx = ToolCx::default();
    for a in [
        share(ShareCmd::Select(0)),
        share(ShareCmd::Download),
        share(ShareCmd::Relist),
        share(ShareCmd::CopyPath),
        Action::Confirm,
    ] {
        let _ = t.handle_with(&a, Some(api as &dyn TargetApi), &mut cx);
    }
    let calls = api.rtree.borrow_mut().drain(..).map(|(_, c)| c).collect();
    (calls, cx.take_requests())
}

/// RT2: a find runs over every share, so a hit may be on another one than
/// the open. Every action works on the hit's own share.
#[test]
fn every_action_on_a_hit_of_another_share_works_on_that_share() {
    for kind in [EntryKind::File, EntryKind::Dir] {
        let (mut t, api, _w) = browsing();
        hit_on(&mut t, 4, "IT", SMB, kind);
        let (_, details) = br(&t).details();
        assert!(details.iter().any(|d| d.value.contains("\\IT\\Backups")));
        let (calls, reqs) = every_action(&mut t, &api);
        let mut asked = 0;
        for c in &calls {
            match c {
                RCall::Prepare(ask) => {
                    asked += 1;
                    assert_eq!(ask.share, "IT");
                }
                RCall::Open(root, _) => assert_eq!(*root, RootId(4)),
                RCall::Submit(..) => panic!("sent without a question"),
                _ => {}
            }
        }
        assert_eq!(asked, usize::from(kind == EntryKind::File));
        let copied = reqs.iter().find_map(|r| match r {
            AppRequest::Copy { text, .. } => Some(text.clone()),
            _ => None,
        });
        assert_eq!(
            copied.as_deref(),
            Some("\\\\192.0.2.20\\IT\\Backups\\vault.kdbx")
        );
        // Enter goes to its folder, on its share.
        assert_eq!(
            (br(&t).root, br(&t).path.clone()),
            (RootId(4), p(&["Backups"]))
        );
    }
}

/// RT2: what the confirm names is what is fetched, also when the
/// selection moved while the engine checked the run.
#[test]
fn the_question_about_a_hit_names_what_is_fetched() {
    let (mut t, api, mut w) = browsing();
    hit_on(&mut t, 4, "IT", SMB, EntryKind::File);
    let mut cx = ToolCx::default();
    let _ = t.handle_with(
        &share(ShareCmd::Download),
        Some(&api as &dyn TargetApi),
        &mut cx,
    );
    let b = t.browser.as_mut().expect("the browser");
    b.chip = ShareChip::All;
    b.sel = 1;
    let d = dialog(&pump(&mut t, &api, &mut w)).expect("asked");
    assert_eq!(d.title, "Download vault.kdbx?");
    let said = d.message.join("\n");
    assert!(
        said.contains("evidence/192.0.2.20/IT/Backups/vault.kdbx"),
        "{said}"
    );
    assert!(said.contains("(12 B)"), "{said}");
    let code = d.code.as_ref().map(|c| c.text.clone()).unwrap_or_default();
    assert!(code.contains("--share=IT"), "{code}");
}

/// RT2, RT14: a hit on another host is not reachable from here. No action
/// sends or copies anything; each says where it is, its name escaped.
#[test]
fn no_action_on_a_hit_of_another_host_touches_the_open_one() {
    for kind in [EntryKind::File, EntryKind::Dir] {
        let (mut t, api, _w) = browsing();
        hit_on(&mut t, 99, "IT\u{202e}cod", ServiceId(77), kind);
        let (_, details) = br(&t).details();
        assert!(!details.iter().any(|d| d.value.contains("192.0.2.20")));
        let (calls, reqs) = every_action(&mut t, &api);
        for c in &calls {
            assert!(
                matches!(c, RCall::Open(root, _) if *root == RootId(99)),
                "{c:?}"
            );
        }
        assert!(!reqs.iter().any(|r| matches!(r, AppRequest::Copy { .. })));
        let said = toasts(&reqs);
        assert!(said.iter().any(|x| x.contains("open it on the Map")));
        assert!(said.iter().all(|x| !x.contains('\u{202e}')), "{said:?}");
        assert_eq!(br(&t).root, FINANCE);
    }
}

/// Regression (real-app run): in the field Enter and Esc arrive as keys,
/// not as `nav.confirm` / `nav.cancel`.
#[test]
fn the_find_field_reads_enter_and_esc_as_keys() {
    use crate::keymap::chord::{Key, KeyChord};
    use crate::keymap::Mods;
    let key = |key| {
        Action::Key(KeyChord {
            mods: Mods::NONE,
            key,
        })
    };
    let (mut t, api, mut w) = browsing();
    press(
        &mut t,
        &api,
        &mut w,
        Action::Find(crate::action::FindCmd::Open),
    );
    press(&mut t, &api, &mut w, Action::Paste("vault".to_owned()));
    press(&mut t, &api, &mut w, key(Key::Enter));
    assert!(!t.share_typing() && br(&t).chip == ShareChip::Find);
    press(
        &mut t,
        &api,
        &mut w,
        Action::Find(crate::action::FindCmd::Open),
    );
    assert!(t.share_typing());
    press(&mut t, &api, &mut w, key(Key::Esc));
    assert!(!t.share_typing());
}

// ---- leaving --------------------------------------------------------------------

#[test]
fn another_host_or_leaving_the_map_closes_the_browser_and_drops_the_grant() {
    let (mut t, api, mut w) = browsing();
    select(&mut t, "shop.acme.test");
    pump(&mut t, &api, &mut w);
    let mut cx = ToolCx::default();
    let _ = t.handle_with(&Action::ScrollDown, Some(&api as &dyn TargetApi), &mut cx);
    assert!(t.browser.is_none(), "another host is shown");
    assert_eq!(api.left.borrow().as_slice(), [None]);
    // The Map hidden.
    let (mut t, _, _) = browsing();
    let mut cx = ToolCx::default();
    <Target as crate::tools::Lifecycle>::on_hide(&mut t, &mut cx);
    assert!(t.browser.is_none());
}

#[test]
fn the_maps_row_verbs_do_not_act_on_a_hidden_row() {
    let (mut t, api, mut w) = browsing();
    let reqs = press(&mut t, &api, &mut w, Action::Target(TargetCmd::Include));
    assert!(
        toasts(&reqs)
            .iter()
            .any(|x| x.contains("back to the services")),
        "{reqs:?}"
    );
    assert!(t.browser.is_some());
}

// ---- the 18 states --------------------------------------------------------------

/// A state of the round-3 walk, by its number.
fn state(n: u8) -> Target {
    let (mut t, api, mut w) = browsing();
    let api = &api;
    let w = &mut w;
    let enter = |t: &mut Target, w: &mut World, name: &str| {
        on(t, api, w, name);
        press(t, api, w, Action::Confirm)
    };
    match n {
        2 => {}
        3 | 4 => {
            let d = dialog(&enter(&mut t, w, "Payroll")).expect("asked");
            if n == 4 {
                answer(&mut t, api, w, &d, true);
            }
        }
        5 | 6 | 7 | 10 | 11 | 12 | 13 | 14 | 15 => {
            enter(&mut t, w, "Backups");
            match n {
                5 => on(&mut t, api, w, "2026"),
                6 | 7 => {
                    on(&mut t, api, w, "finance-vault.kdbx");
                    let d =
                        dialog(&press(&mut t, api, w, share(ShareCmd::Download))).expect("asked");
                    if n == 7 {
                        answer(&mut t, api, w, &d, true);
                    }
                }
                10 => {
                    let d = dialog(&press(&mut t, api, w, share(ShareCmd::Relist))).expect("asked");
                    answer(&mut t, api, w, &d, true);
                }
                11 => on(&mut t, api, w, "ERP_2026-12-21.bak"),
                12 => {
                    press(&mut t, api, w, share(ShareCmd::Show(ShareChip::Changed)));
                    press(&mut t, api, w, Action::ScrollDown);
                    press(&mut t, api, w, Action::ScrollDown);
                }
                13 => {
                    press(&mut t, api, w, share(ShareCmd::Show(ShareChip::NotOpened)));
                }
                14 | 15 => {
                    press(&mut t, api, w, share(ShareCmd::Show(ShareChip::NotOpened)));
                    press(&mut t, api, w, Action::ScrollDown);
                    press(&mut t, api, w, Action::Confirm);
                    if n == 15 {
                        // The share was confirmed: it lists at once.
                        let place = browse::Place {
                            host: HostId(2),
                            address: std::net::Ipv4Addr::new(192, 0, 2, 20).into(),
                            port: 445,
                            kind: RootKind::SmbShare,
                            root: "Finance$".to_owned(),
                        };
                        w.grants.grant(&place, browse::Login::Guest);
                        press(&mut t, api, w, Action::Confirm);
                    }
                }
                _ => {}
            }
        }
        8 | 9 => {
            enter(&mut t, w, "Invoices");
            if n == 8 {
                on(&mut t, api, w, "RE-2026-12433.pdf");
            } else {
                press(&mut t, api, w, share(ShareCmd::Crumb(0)));
            }
        }
        16 => {
            on(&mut t, api, w, "Reports");
            // A denied folder was listed (and refused): it opens.
            let mut d = w.dirs[&p(&["Reports"])].clone();
            d.0.listed = Some(ListingInfo {
                outcome: Outcome::Denied,
                ..listed(LISTED_US)
            });
            w.dirs.insert(p(&["Reports"]), d.clone());
            if let Some(b) = t.browser.as_mut() {
                if let Some(r) = b.rows.iter_mut().find(|r| r.name == "Reports") {
                    r.listed = d.0.listed.clone();
                }
            }
            press(&mut t, api, w, Action::Confirm);
        }
        17 => {
            enter(&mut t, w, "Archive");
        }
        18 => {
            press(&mut t, api, w, Action::ScrollBottom);
        }
        _ => panic!("no state {n}"),
    }
    t
}

const STATES: [(u8, &str); 17] = [
    (2, "02_share"),
    (3, "03_ask"),
    (4, "04_listing"),
    (5, "05_deep"),
    (6, "06_download_ask"),
    (7, "07_downloading"),
    (8, "08_downloaded"),
    (9, "09_crumb_back"),
    (10, "10_relist_running"),
    (11, "11_relist_diff"),
    (12, "12_changed"),
    (13, "13_not_opened"),
    (14, "14_not_opened_in_place"),
    (15, "15_opening"),
    (16, "16_denied"),
    (17, "17_empty"),
    (18, "18_file"),
];

#[test]
fn the_states_of_the_walk_at_both_sizes() {
    for (n, name) in STATES {
        for (w, h) in [(120, 40), (100, 30)] {
            let a = lens_app(state(n), w, h);
            assert_screen!(a, format!("shares_{name}"));
        }
    }
    // The wide layout: the parent column shows.
    for n in [5u8, 8, 11] {
        let a = lens_app(state(n), 173, 53);
        assert_screen!(a, format!("shares_wide_{n:02}"));
    }
}

#[test]
fn the_states_say_what_the_pictures_promise() {
    let s = |n: u8, w: u16, h: u16| lens_app(state(n), w, h).screen();
    let two = s(2, 120, 40);
    assert!(
        two.contains("← services") && two.contains("› Finance$"),
        "{two}"
    );
    for chip in ["all", "changed 4", "interesting 3", "not opened 2"] {
        assert!(two.contains(chip), "{chip}: {two}");
    }
    assert!(two.contains("as CORP\\svc_backup · read"), "{two}");
    // The parent column only from the wide layout.
    assert!(
        !s(5, 120, 40).contains("Invoices\\  "),
        "no parent column at 120"
    );
    let wide = s(5, 173, 53);
    assert!(wide.contains("Archive\\") && wide.contains("│"), "{wide}");
    // The marks are in the gutter, the gone file is listed.
    let diff = s(11, 120, 40);
    assert!(
        diff.contains("+◆") || diff.contains("+ ◆") || diff.contains("+"),
        "{diff}"
    );
    assert!(
        diff.contains("old-notes.txt") && diff.contains("−"),
        "{diff}"
    );
    // At 100 the date column goes; the footer has the selected one's.
    let narrow = s(11, 100, 30);
    assert!(!narrow.contains("Modified"), "{narrow}");
    assert!(narrow.contains("modified 21 Dec 02:00"), "{narrow}");
    // A downloaded file: its hash and where the evidence is, whole.
    let got = s(8, 100, 30).replace([' ', '\n', '│'], "");
    assert!(got.contains("↓downloaded21Dec"), "{got}");
    // Denied, empty, and the question.
    let denied = s(16, 120, 40);
    assert!(
        denied.contains("Access denied") && denied.contains("STATUS_ACCESS_DENIED"),
        "{denied}"
    );
    assert!(s(17, 120, 40).contains("Empty folder"));
    let ask = s(4, 120, 40);
    assert!(ask.contains("listing"), "{ask}");
}

/// A file that came longer than listed says both sizes; an export's listed
/// size is rounded, so there a difference means nothing.
#[test]
fn a_download_of_another_size_says_both() {
    let mut t = state(8);
    let line = |t: &Target| {
        let (_, details) = br(t).details();
        let d = details.into_iter().find(|d| d.label == "Contents");
        let d = d.expect("the contents line");
        (d.value, d.cue)
    };
    let (same, cue) = line(&t);
    assert!(!same.contains("listed"), "{same}");
    assert_eq!(cue, shares::Cue::Good);
    let set = |t: &mut Target, listed: u64, len: u64| {
        let b = t.browser.as_mut().expect("the browser");
        let sel = b.sel;
        b.rows[sel].size = Some(listed);
        b.rows[sel].download.as_mut().expect("downloaded").len = len;
    };
    set(&mut t, 12, 900 << 20);
    let (more, cue) = line(&t);
    assert!(more.ends_with("listed 12 B, received 900 MiB"), "{more}");
    assert_eq!(cue, shares::Cue::Warn);
    set(&mut t, 2048, 2049);
    let (near, _) = line(&t);
    assert!(
        near.ends_with("listed 2048 bytes, received 2049 bytes"),
        "{near}"
    );
    for r in &mut t.browser.as_mut().expect("the browser").roots {
        r.kind = RootKind::NfsExport;
    }
    let (nfs, cue) = line(&t);
    assert!(!nfs.contains("listed"), "{nfs}");
    assert_eq!(cue, shares::Cue::Good);
}

#[test]
fn the_details_never_cut_a_value() {
    // The evidence path and the hash wrap; every character is on screen.
    let a = lens_app(state(8), 100, 30);
    let flat: String = a.screen().split_whitespace().collect();
    let flat = flat.replace('│', "");
    for part in ["befc5465", "8bbcf3aa", "RE-2026-12433.pdf"] {
        assert!(flat.contains(part), "{part}: {}", a.screen());
    }
}

#[test]
fn the_tree_names_the_browser() {
    let a = lens_app(state(11), 120, 40);
    let view = a.state.window_view().expect("a view");
    let tree = crate::tree::snapshot(view.tree());
    for part in [
        "Path",
        "Entries shown",
        "Share actions",
        "Listing",
        "Details",
        "shares.relist",
        "shares.download",
    ] {
        assert!(tree.contains(part), "{part}: {tree}");
    }
    insta::assert_snapshot!("tree__shares_11_relist_diff_120x40", tree);
    let a = lens_app(
        {
            let mut t = shares_target();
            select(&mut t, "Finance$");
            t
        },
        120,
        40,
    );
    let view = a.state.window_view().expect("a view");
    insta::assert_snapshot!(
        "tree__shares_01_services_120x40",
        crate::tree::snapshot(view.tree())
    );
}

#[test]
fn nothing_of_the_browser_is_offered_to_agents() {
    let a = lens_app(state(11), 120, 40);
    let view = a.state.window_view().expect("a view");
    for n in view.tree().nodes() {
        for act in &n.actions {
            if act.name.as_str().starts_with("shares.") || act.name.as_str().contains("shares_") {
                assert_eq!(
                    act.agent,
                    hexe_core::tree::AgentExposure::Never,
                    "{} on {:?}",
                    act.name.as_str(),
                    n.label.text
                );
            }
        }
    }
}

// ---- the mouse ------------------------------------------------------------------

fn find_cell(a: &App, text: &str) -> (u16, u16) {
    let s = a.screen();
    for (y, line) in s.lines().enumerate() {
        if let Some(i) = line.find(text) {
            let x = line[..i].chars().count();
            return (x as u16 + 1, y as u16);
        }
    }
    panic!("{text} is not on screen:\n{s}");
}

fn target(a: &App) -> &Target {
    a.state.tools[ToolId::Target.index()]
        .as_any()
        .and_then(|t| t.downcast_ref::<Target>())
        .expect("the Target tool")
}

#[test]
fn a_click_selects_a_chip_shows_and_a_crumb_goes_back() {
    // No engine in the app: what a press reads from the store stays as it
    // was, so the checks are on the browser's own state.
    let (mut t, api, mut w) = browsing();
    on(&mut t, &api, &mut w, "Backups");
    press(&mut t, &api, &mut w, Action::Confirm);
    let mut a = lens_app(t, 173, 53);
    let (x, y) = find_cell(&a, "finance-vault.kdbx");
    a.click(x, y);
    a.settle();
    assert_eq!(
        br(target(&a)).selected().map(|n| n.name.as_str()),
        Some("finance-vault.kdbx")
    );
    let (x, y) = find_cell(&a, "interesting 3");
    a.click(x, y);
    a.settle();
    assert_eq!(br(target(&a)).chip, ShareChip::Interesting);
    let (x, y) = find_cell(&a, "all");
    a.click(x, y);
    a.settle();
    assert_eq!(br(target(&a)).chip, ShareChip::All);
    // A folder of the parent column.
    let (x, y) = find_cell(&a, "Invoices\\");
    a.click(x, y);
    a.settle();
    assert_eq!(br(target(&a)).path, ["Invoices"]);
    // The share in the path: its top.
    let (x, y) = find_cell(&a, "› Finance$");
    a.click(x + 2, y);
    a.settle();
    assert!(br(target(&a)).path.is_empty());
    // `← services` closes the browser.
    let (x, y) = find_cell(&a, "← services");
    a.click(x, y);
    a.settle();
    assert!(target(&a).browser.is_none());
    assert!(a.screen().contains("445 smb") || a.screen().contains("smb 445"));
}

#[test]
fn a_double_click_on_a_share_opens_it_and_the_wheel_scrolls_the_listing() {
    let mut t = shares_target();
    select(&mut t, "IT");
    let mut a = lens_app(t, 120, 40);
    let (x, y) = find_cell(&a, "Finance$");
    a.dbl(x, y);
    a.settle();
    let t = target(&a);
    assert!(t.browser.is_some(), "{}", a.screen());
    assert_eq!(br(t).share_name(), "Finance$");
    // The hosts page stays, and a host on it leaves the browser.
    let (x, y) = find_cell(&a, "shop.acme.test");
    a.click(x, y);
    a.settle();
    assert!(target(&a).browser.is_none());
}

// ---- helpers --------------------------------------------------------------------

#[test]
fn times_read_short_this_year_and_with_the_year_otherwise() {
    assert_eq!(shares::when(DEC14, 2026), "14 Dec 02:00");
    assert_eq!(shares::when(DEC14, 2027), "14 Dec 2026");
    assert_eq!(shares::when(0, 2026), " 1 Jan 1970");
    assert_eq!(shares::when(951_782_400, 2000), "29 Feb 00:00");
    assert_eq!(shares::year_of(DEC14), 2026);
    assert_eq!(shares::year_of(1_798_761_599), 2026);
    assert_eq!(shares::year_of(1_798_761_600), 2027);
    // Hostile times do not panic.
    let _ = shares::when(i64::MAX / 2, 2026);
    let _ = shares::when(i64::MIN / 2, 2026);
}

#[test]
fn sizes_read_in_binary_units() {
    assert_eq!(shares::fsize(282), "282 B");
    assert_eq!(shares::fsize(39_102), "38.1 KiB");
    assert_eq!(shares::fsize(4_831_838_208), "4.5 GiB");
    assert!(shares::fsize(u64::MAX).ends_with("TiB"));
}

#[test]
fn a_path_wraps_after_its_separators_and_words_at_spaces() {
    use super::super::super::shares_render::wrap;
    assert_eq!(
        wrap("\\\\fs01\\Finance$\\Invoices\\2026-Q4", 16, true),
        ["\\\\fs01\\Finance$\\", "Invoices\\2026-Q4"]
    );
    assert_eq!(
        wrap("the name looks like credentials", 12, false),
        ["the name", "looks like", "credentials"]
    );
    // A piece longer than a line is cut at the line's end, not dropped.
    assert_eq!(wrap("abcdefghij", 4, false), ["abcd", "efgh", "ij"]);
    assert!(wrap("x", 0, true).is_empty());
}

proptest::proptest! {
    /// Names are the target's: wrapping never panics, never loses a
    /// character that is not a space, and never draws past the column.
    #[test]
    fn wrap_keeps_every_character(text in "\\PC{0,80}", width in 1usize..40, path: bool) {
        use super::super::super::shares_render::wrap;
        use crate::tools::proxy::columns::cells;
        let lines = wrap(&text, width, path);
        let kept: String = lines.concat().chars().filter(|c| *c != ' ').collect();
        let want: String = text.chars().filter(|c| *c != ' ').collect();
        proptest::prop_assert_eq!(kept, want);
        for l in &lines {
            // A character wider than the column still gets its line, alone
            // (U+17D8 takes three cells).
            let drawn = l.chars().filter(|c| cells(c.encode_utf8(&mut [0; 4])) > 0);
            proptest::prop_assert!(cells(l) <= width || drawn.count() == 1, "{l:?}");
        }
    }
}

#[test]
fn an_intent_knows_its_path() {
    let i = Intent::Get {
        root: FINANCE,
        size: None,
        path: p(&["a", "b"]),
    };
    assert!(matches!(i, Intent::Get { ref path, .. } if path.len() == 2));
}

// ---- the MAP-E2 follow-ups ------------------------------------------------------

#[test]
fn path_rows_have_one_marker_column() {
    // A host that is only partly in scope: its paths used to carry `●`
    // beside their `•` / `◌`.
    for (w, h) in [(173, 53), (120, 40)] {
        let a = lens_app(mock_on_cart(), w, h);
        for line in a.screen().lines().filter(|l| !l.contains("visited")) {
            let rows = line.split('│').nth(1).unwrap_or("");
            assert!(
                !(rows.contains('●') && (rows.contains('•') || rows.contains('◌'))),
                "two marks on one row: {line}"
            );
        }
    }
    // The rule itself: `●` under a partly-in host is gone, a warning stays.
    let mark = super::super::path_mark;
    assert_eq!(mark(true, Mark::In, Mark::Partial), None);
    assert_eq!(mark(true, Mark::Partial, Mark::In), None);
    assert_eq!(mark(true, Mark::Out, Mark::In), Some(Mark::Out));
    assert_eq!(mark(true, Mark::Excluded, Mark::In), Some(Mark::Excluded));
    assert_eq!(mark(true, Mark::Excluded, Mark::Excluded), None);
    assert_eq!(mark(false, Mark::Out, Mark::In), None);
    let t = mock_on_cart();
    for r in t.surface.rows() {
        if matches!(r.kind, RowKind::Path { .. }) {
            assert!(
                !matches!(r.mark, Some(Mark::In | Mark::Partial)),
                "{}: {:?}",
                r.label,
                r.mark
            );
        }
    }
}

#[test]
fn the_rows_column_grows_with_the_width() {
    use super::super::super::surface_render::parts;
    use crate::shell::levels::Level;
    let mut t = mock_on_cart();
    t.surface.set_host_only(true);
    let width = |w: u16| parts(&t, Rect::new(0, 0, w, 40), Level::Three).tree.width;
    assert_eq!(width(110), 48, "never under its least");
    assert_eq!(width(142), 56, "40 % of a 173-column terminal's Map");
    assert_eq!(width(210), 84);
    // The card (and the message preview in it) keeps its room.
    for w in [110u16, 130, 142, 180, 240] {
        let p = parts(&t, Rect::new(0, 0, w, 40), Level::Three);
        assert!(p.card.is_some_and(|c| c.width >= 60), "{w}: {p:?}");
    }
}

#[test]
fn the_hosts_page_names_its_keys_while_it_has_them() {
    let mut a = lens_app(mock_on_cart(), 173, 53);
    a.act(Action::FocusPrev);
    a.settle();
    assert!(target(&a).keys_on_page(), "{}", a.screen());
    let last = a.screen().lines().last().unwrap_or("").to_owned();
    assert!(last.contains("its rows"), "{last}");
}

mod sources;
