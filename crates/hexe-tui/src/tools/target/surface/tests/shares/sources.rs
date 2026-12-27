//! MAP-SRC2 (`docs/ux/map.md` §33): NFS exports and the FTP root under
//! their services, browsed with the SMB browser. The view picks no
//! protocol: its words come from the root's kind, its account picker, the
//! command and the lines of the confirm from the root's source. The last
//! test plugs a source the view has never heard of into the same view.

use std::rc::Rc;
use std::sync::Arc as StdArc;

use hexe_core::creds::{CredKind, CredentialId, CredentialRef};
use hexe_core::rtree::browse::Refusal;
use hexe_core::rtree::source::{
    Built as SourceBuilt, FixedLogin, Logins, SourceRegistry, SourceReq, TreeSource,
};
use hexe_core::rtree::source_ftp::FTP_CLEARTEXT_NOTICE;
use hexe_core::rtree::source_nfs::NFS_NOTICE;

use super::*;

const FTP: ServiceId = ServiceId(8);
const NFS: ServiceId = ServiceId(10);
const NAS: &str = "nas.corp.acme.test";

fn src_root(
    id: i64,
    service: ServiceId,
    kind: RootKind,
    name: &str,
    (read, write): (bool, bool),
    identity: &str,
) -> Root {
    Root {
        id: RootId(id),
        service,
        kind,
        name: name.to_owned(),
        share_type: None,
        remark: (kind == RootKind::NfsExport).then(|| "10.0.0.0/24".to_owned()),
        top: RNodeId(id * 1000),
        access: vec![Access {
            identity: identity.to_owned(),
            read,
            write,
            at_us: LISTED_US,
        }],
        first_seen_us: LISTED_US,
        last_seen_us: LISTED_US,
        changed: 0,
        interesting: 0,
        unopened: 0,
        listed: false,
    }
}

fn nas_roots() -> Vec<Root> {
    let mut all = roots();
    all.extend([
        src_root(
            20,
            NFS,
            RootKind::NfsExport,
            "/export/data",
            (true, true),
            "nfs",
        ),
        src_root(
            21,
            NFS,
            RootKind::NfsExport,
            "/srv/backup",
            (true, false),
            "nfs",
        ),
        src_root(22, FTP, RootKind::Ftp, "/", (true, false), "anonymous"),
    ]);
    all
}

/// The mock plus a NAS with ftp, rpcbind and nfs, and what nxc listed.
fn nas_target() -> Target {
    let mut t = mock_target();
    t.services.set_data(
        vec![
            host(1, "192.0.2.10", "shop.acme.test", HostnameSource::Cert),
            host(2, "192.0.2.20", "fs01.corp.acme.test", HostnameSource::Scan),
            host(3, "192.0.2.30", NAS, HostnameSource::Scan),
        ],
        vec![
            service(1, 1, 22, "ssh", Some("OpenSSH"), Some("9.7p1")),
            service(2, 1, 80, "http", Some("nginx"), None),
            service(3, 1, 443, "https", Some("nginx"), Some("1.24.0")),
            service(4, 1, 8080, "http", Some("Jetty"), Some("11")),
            service(5, 2, 445, "smb", Some("Windows Server 2016"), None),
            service(6, 2, 3389, "rdp", None, None),
            service(7, 2, 5985, "winrm", None, None),
            service(8, 3, 21, "ftp", Some("vsftpd"), Some("3.0.5")),
            service(9, 3, 111, "rpcbind", None, None),
            service(10, 3, 2049, "nfs", None, None),
        ],
    );
    let mut x = extras();
    x.shares = nas_roots();
    t.surface.set_extras(StdArc::new(x));
    t.surface_refresh();
    // The NAS has no traffic: open its row, as a press would.
    select(&mut t, NAS);
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    t
}

fn nas_world() -> World {
    let mut w = world();
    w.roots = nas_roots();
    w
}

fn share_row<'a>(t: &'a Target, label: &str) -> &'a Row {
    t.surface
        .rows()
        .iter()
        .find(|r| r.label == label && matches!(r.kind, RowKind::Share { .. }))
        .unwrap_or_else(|| panic!("no root row {label}: {:?}", labels(t)))
}

fn select_root(t: &mut Target, label: &str) {
    let i = t
        .surface
        .rows()
        .iter()
        .position(|r| r.label == label && matches!(r.kind, RowKind::Share { .. }))
        .unwrap_or_else(|| panic!("no root row {label}: {:?}", labels(t)));
    t.surface.select(i);
    t.sync_pins();
}

fn code(d: &crate::dialog::Dialog) -> String {
    d.code.as_ref().map(|c| c.text.clone()).unwrap_or_default()
}

/// The app with `d` open over the Map, as the user sees the question.
fn asking_app(t: Target, d: crate::dialog::Dialog) -> App {
    let mut a = lens_app(t, 120, 40);
    a.request(AppRequest::Confirm(Box::new(d)));
    a.settle();
    assert!(
        matches!(a.state.overlay, Some(crate::app::Overlay::Dialog(_))),
        "the question is open"
    );
    a
}

fn tree_of(a: &App) -> String {
    crate::tree::snapshot(a.state.window_view().expect("a view").tree())
}

fn cred(n: u8, kind: CredKind, user: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([n; 16]),
        label: format!("{user}-cred"),
        kind,
        username: user.to_owned(),
        domain: String::new(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

#[test]
fn exports_and_the_ftp_root_are_rows_under_their_services() {
    let t = nas_target();
    let nfs = row(&t, "2049 nfs");
    assert!(nfs.expanded);
    assert!(
        nfs.detail.contains("2 exports · 2 readable"),
        "{}",
        nfs.detail
    );
    let ftp = row(&t, "21 ftp");
    assert!(
        ftp.detail.contains("1 FTP root · 1 readable"),
        "{}",
        ftp.detail
    );
    // SMB reads as before.
    assert!(row(&t, "445 smb").detail.contains("5 shares · 3 readable"));
    let data = share_row(&t, "/export/data");
    assert_eq!((data.detail.as_str(), data.warn), ("read", Some("write")));
    assert_eq!(share_row(&t, "/srv/backup").detail, "read");
    assert!(matches!(
        share_row(&t, "/").kind,
        RowKind::Share {
            listed: Some(false),
            ..
        }
    ));
    // The card names the kind and the place in the kind's own shape.
    for (label, kind, place) in [
        (
            "/export/data",
            "export",
            "nfs://nas.corp.acme.test/export/data",
        ),
        ("/", "FTP root", "ftp://nas.corp.acme.test/"),
    ] {
        let mut t = nas_target();
        select_root(&mut t, label);
        // The wide status line says the same place, never a UNC (real-app
        // run: `\\\\nas\\/export/projects`).
        let mut wide = nas_target();
        select_root(&mut wide, label);
        let w = lens_app(wide, 173, 53).screen();
        assert!(w.contains(&format!("Map › {place}")), "{w}");
        assert!(!w.contains("\\\\nas"), "{w}");
        let a = lens_app(t, 120, 40);
        let s = a.screen();
        assert!(s.contains(kind), "{kind}: {s}");
        assert!(s.contains(place), "{place}: {s}");
        assert!(s.contains("URL") && !s.contains("UNC"), "{s}");
        assert_screen!(a, format!("sources_card_{}", kind.replace(' ', "_")));
    }
}

/// `/export/data` opened: the question of its first listing.
fn nfs_asked() -> (Target, Fake, World, crate::dialog::Dialog) {
    let mut t = nas_target();
    let api = Fake::default();
    let mut w = nas_world();
    select_root(&mut t, "/export/data");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("the first listing of an export is confirmed");
    (t, api, w, d)
}

/// The FTP root opened: the question as anonymous, or after `Account…`
/// as the stored login.
fn ftp_asked(login: bool) -> (Target, Fake, World, crate::dialog::Dialog) {
    let mut t = nas_target();
    let api = Fake::default();
    let mut w = nas_world();
    for c in [
        cred(7, CredKind::Password, "svc_ftp"),
        // A hash is no FTP login: never offered here.
        cred(8, CredKind::NtlmHash, "administrator"),
    ] {
        w.creds.push(c.clone());
        api.accounts.borrow_mut().push(c);
    }
    select_root(&mut t, "/");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("the first listing");
    if !login {
        return (t, api, w, d);
    }
    let mut cx = ToolCx::default();
    t.on_dialog_extra_with(d.id, 0, Some(&api as &dyn TargetApi), &mut cx);
    let mut reqs = cx.take_requests();
    reqs.extend(pump(&mut t, &api, &mut w));
    let d2 = dialog(&reqs).expect("asked again");
    (t, api, w, d2)
}

#[test]
fn an_export_is_browsed_through_the_same_question_which_says_what_nxc_also_does() {
    let (mut t, api, mut w, d) = nfs_asked();
    assert_eq!(d.title, format!("Browse /export/data on {NAS}?"));
    assert_eq!(d.message[0], "As no login · in scope");
    assert!(d
        .message
        .iter()
        .any(|m| m == "Asked once for this export, until you leave the host."));
    // F15: one plain line about nxc's own check, last.
    assert_eq!(d.message.last().map(String::as_str), Some(NFS_NOTICE));
    let c = code(&d);
    assert!(
        c.contains("nfs 192.0.2.30 --share=/export/data --ls=/"),
        "{c}"
    );
    assert!(!c.contains("--port") && !c.contains("--enum-shares"), "{c}");
    // NFS has one login: no account button.
    assert!(d.extras.is_empty(), "{:?}", d.extras);
    assert_eq!(br(&t).accounts.len(), 1);
    assert!(br(&t).jobs.is_empty(), "nothing ran before the answer");
    // The question is in the tree too, word for word.
    let (shown, _, _, d0) = nfs_asked();
    let a = asking_app(shown, d0);
    let tree = tree_of(&a);
    assert!(tree.contains(NFS_NOTICE), "{tree}");
    assert!(tree.contains("--share=/export/data"), "{tree}");
    assert_screen!(a, "sources_nfs_ask");
    insta::assert_snapshot!("tree__sources_nfs_ask_120x40", tree);
    // Yes: one job; the next folder of the export does not ask.
    answer(&mut t, &api, &mut w, &d, true);
    assert_eq!(br(&t).jobs.len(), 1);
    assert!(!tree_of(&lens_app(t, 120, 40)).contains(NFS_NOTICE));
}

#[test]
fn ftp_is_anonymous_first_and_a_stored_login_warns_about_cleartext() {
    let (t, _api, _w, d) = ftp_asked(false);
    assert_eq!(d.title, format!("Browse / on {NAS}?"));
    assert_eq!(d.message[0], "As anonymous · in scope");
    assert!(d
        .message
        .iter()
        .any(|m| m == "Asked once for this FTP root, until you leave the host."));
    assert!(
        !d.message.iter().any(|m| m.contains("cleartext")),
        "an anonymous login has no secret: {:?}",
        d.message
    );
    let c = code(&d);
    assert!(
        c.contains("ftp 192.0.2.30 --port 21 -u anonymous -p '' --ls=."),
        "{c}"
    );
    let labels: Vec<_> = br(&t).accounts.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(labels, ["anonymous", "svc_ftp"]);
    let a = asking_app(t, d);
    assert!(!tree_of(&a).contains("cleartext"));
    assert_screen!(a, "sources_ftp_ask_anonymous");
    // `Account…`: the stored login, and the line that it is not encrypted.
    let (t, _api, _w, d2) = ftp_asked(true);
    assert_eq!(d2.message[0], "As svc_ftp · in scope");
    assert_eq!(
        d2.message.last().map(String::as_str),
        Some(FTP_CLEARTEXT_NOTICE)
    );
    assert!(FTP_CLEARTEXT_NOTICE.contains("credentials will cross the wire in cleartext"));
    let c = code(&d2);
    assert!(c.contains("-u svc_ftp -p '«cred:svc_ftp-cred»'"), "{c}");
    assert!(!c.contains("--put"), "{c}");
    assert!(br(&t).jobs.is_empty(), "nothing ran in between");
    let a = asking_app(t, d2);
    let tree = tree_of(&a);
    assert!(tree.contains(FTP_CLEARTEXT_NOTICE), "{tree}");
    assert_screen!(a, "sources_ftp_ask_login");
    insta::assert_snapshot!("tree__sources_ftp_ask_login_120x40", tree);
}

#[test]
fn a_download_from_an_ftp_root_asks_per_file_like_a_share() {
    let mut t = nas_target();
    let api = Fake::default();
    let mut w = nas_world();
    // The root's top, as the store has it after a listing.
    let mut top = dir(22_000, "", Some(1));
    top.parent = None;
    top.root = RootId(22);
    let mut f = file(22_001, "passwords.txt", 120);
    f.root = RootId(22);
    w.roots[7].listed = true;
    select_root(&mut t, "/");
    // (the world answers `Open` for Finance$ only: give the browser the rows)
    press(&mut t, &api, &mut w, Action::Confirm);
    let b = t.browser.as_mut().expect("the browser");
    b.dir = Some(top);
    let mut sub = dir(22_002, "pub", None);
    sub.root = RootId(22);
    b.rows = vec![f, sub];
    b.asking = None;
    // A folder of a root that is not a share reads with `/` (real-app run:
    // `atlas\` in an export).
    assert_eq!(
        b.shown(1).map(|s| s.name),
        Some("pub/".to_owned()),
        "the folder's name"
    );
    let reqs = press(&mut t, &api, &mut w, share(ShareCmd::Download));
    let d = dialog(&reqs).expect("every download asks");
    assert_eq!(d.title, "Download passwords.txt?");
    assert!(
        d.message.iter().any(|m| m.contains("from the FTP root")),
        "{:?}",
        d.message
    );
    assert!(d.message.iter().any(|m| m == "Asked for every file."));
    assert!(code(&d).ends_with("--get=passwords.txt"), "{}", code(&d));
}

/// A source the view has never heard of.
#[derive(Debug)]
struct Fake9p;
impl TreeSource for Fake9p {
    fn kind(&self) -> RootKind {
        RootKind::NfsExport
    }
    fn proto(&self) -> &'static str {
        "fake9p"
    }
    fn default_port(&self) -> u16 {
        564
    }
    fn logins(&self) -> Logins {
        Logins {
            fixed: &[(FixedLogin::Null, "glenda"), (FixedLogin::Guest, "none")],
            credentials: &[],
        }
    }
    fn notices(&self, _: &Account<'_>) -> Vec<String> {
        vec!["The fake source says hello.".to_owned()]
    }
    fn identity(&self, account: &Account<'_>) -> Result<String, Refusal> {
        Ok(match account {
            Account::Guest => "none".to_owned(),
            _ => "glenda".to_owned(),
        })
    }
    fn build(&self, req: &SourceReq<'_>) -> Result<SourceBuilt, Refusal> {
        Ok(SourceBuilt {
            spec: hexe_core::tools::CommandSpec::new(req.program)
                .arg("fake9p")
                .arg(req.root.to_owned())
                .arg(req.identity.to_owned()),
            cred_file_arg: None,
            parser: StdArc::new(hexe_core::tools::NxcDir {
                host: req.target.to_owned(),
                port: req.port,
                share: req.root.to_owned(),
                dir: Vec::new(),
                identity: None,
            }),
            tool: "fake9p".to_owned(),
            download_name: browse::DOWNLOAD_NAME.to_owned(),
            workdir: None,
        })
    }
}

/// The seam, on the view's side: a source registered with the engine
/// shows up in the Map with its own logins, its own lines in the confirm
/// and its own command, and runs through the same gate — and nothing in
/// `crates/hexe-tui/src/tools/target` names it.
#[test]
fn a_source_the_view_never_heard_of_shows_up_and_browses() {
    let mut sources = SourceRegistry::default();
    sources.register(StdArc::new(Fake9p));
    let sources = Rc::new(sources);
    let mut t = nas_target();
    let api = Fake::default();
    *api.sources.borrow_mut() = Some(sources.clone());
    let mut w = nas_world();
    w.sources = sources;
    // Its roots are rows like any other.
    assert!(row(&t, "2049 nfs").detail.contains("2 exports"));
    select_root(&mut t, "/srv/backup");
    let reqs = press(&mut t, &api, &mut w, Action::Confirm);
    let d = dialog(&reqs).expect("the same question");
    assert_eq!(d.message[0], "As glenda · in scope");
    assert_eq!(
        d.message.last().map(String::as_str),
        Some("The fake source says hello.")
    );
    assert!(
        code(&d).ends_with("fake9p /srv/backup glenda"),
        "{}",
        code(&d)
    );
    // Its picker is its own.
    let labels: Vec<_> = br(&t).accounts.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(labels, ["glenda", "none"]);
    let mut cx = ToolCx::default();
    t.on_dialog_extra_with(d.id, 0, Some(&api as &dyn TargetApi), &mut cx);
    let mut reqs = cx.take_requests();
    reqs.extend(pump(&mut t, &api, &mut w));
    let d2 = dialog(&reqs).expect("asked again");
    assert_eq!(d2.message[0], "As none · in scope");
    assert!(code(&d2).ends_with("fake9p /srv/backup none"));
    // The gate is the shared one: No queues nothing, Yes one job, and the
    // grant is for this root only.
    assert!(answer(&mut t, &api, &mut w, &d2, false).is_empty());
    assert!(br(&t).jobs.is_empty());
    let reqs = press(&mut t, &api, &mut w, share(ShareCmd::Relist));
    let d3 = dialog(&reqs).expect("asked");
    answer(&mut t, &api, &mut w, &d3, true);
    assert_eq!(br(&t).jobs.len(), 1);
    let place = |root: &str| browse::Place {
        host: HostId(3),
        address: std::net::Ipv4Addr::new(192, 0, 2, 30).into(),
        port: br(&t).service.port,
        kind: RootKind::NfsExport,
        root: root.to_owned(),
    };
    assert!(w.grants.login(&place("/srv/backup")).is_some());
    assert!(w.grants.login(&place("/export/data")).is_none());
    // The view's code names no protocol and no source.
    for file in ["shares.rs", "shares_nodes.rs", "shares_render.rs"] {
        let src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/tools/target")
                .join(file),
        )
        .expect("the view's source");
        for word in [
            "NfsSource",
            "FtpSource",
            "SmbSource",
            "fake9p",
            "\"nfs\"",
            "\"ftp\"",
        ] {
            assert!(!src.contains(word), "{file} names {word}");
        }
    }
}
