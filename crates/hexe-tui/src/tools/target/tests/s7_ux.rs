//! UX §15.17 (the S7 review) must-fixes 1–5 and should-fixes 6–11 over
//! Target › Services: the SMB `Run ▸` rows in workflow order and uncut at
//! 80×24, kind-naming reasons that lead to a preset Add form, `Alt+F`
//! talking about nxc on SMB services, one share list per identity, the
//! short heads, share table, hanging issue rows, session wording, the
//! quick-action hint, and snapshots of every S7 surface. Plus QA-183 (a
//! cut nxc run is shown).
//!
//! No tool runs: the rows come from the real built-in registry with a
//! made-up nxc availability; no keychain is touched.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::actions::{
    ActionEntry, ActionRegistry, Availability, BlockReason, CredEnv, PrepareEnv, TrustedActions,
};
use hexe_core::assets::{ServiceId, SmbLogin, SmbRecord, SmbResult, SmbShare};
use hexe_core::creds::{CredKind, CredentialId, CredentialRef};
use hexe_core::findings::Severity;
use hexe_core::jobs::JobId;
use hexe_core::tools::AlwaysAllow;

use super::s3;
use super::*;
use crate::engine::actions::ActionsReply;
use crate::menu::Entry;
use crate::tools::target::run;
use crate::tools::target::services::{fixture, render as svc_render, Results};

const SMB_SVC: ServiceId = ServiceId(22);
const HOST_ADDR: &str = "192.0.2.20";

/// The SMB rows in workflow order (UX §15.17 #1).
const SMB_LABELS: [&str; 7] = [
    "nxc: host info",
    "nxc: signing check",
    "nxc: null session",
    "nxc: guest session",
    "nxc: shares (null session)",
    "nxc: shares (password)",
    "nxc: shares (NTLM hash)",
];

fn at(mins: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_793_527_200 + mins * 60)
}

fn password() -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([1; 16]),
        label: "lab admin".into(),
        kind: CredKind::Password,
        username: "admin".into(),
        domain: "CORP".into(),
        key_file: None,
        hosts: vec![HOST_ADDR.into()],
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

fn tools() -> BTreeMap<String, Availability> {
    BTreeMap::from([(
        "nxc".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/nxc"),
            version: Some("nxc 1.2.0".into()),
        },
    )])
}

fn with_env<T>(refs: &[CredentialRef], f: impl FnOnce(&PrepareEnv) -> T) -> T {
    let tools = tools();
    let wordlists = BTreeMap::new();
    let trusted = TrustedActions::new();
    f(&PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs,
            picked: None,
        },
    })
}

/// Target › Services on 445/tcp (`microsoft-ds` on 192.0.2.20), synced,
/// with the built-in registry's rows for `refs` delivered.
fn smb_rows(refs: &[CredentialRef]) -> (Target, Fake, Vec<ActionEntry>) {
    let api = Fake::default();
    let (hosts, mut svcs) = fixture::data();
    svcs.push(fixture::service(22, 2, 445, "open", Some("microsoft-ds")));
    let mut t = s3::services_on(&api, hosts, svcs, "445/tcp");
    let (h, s) = s3::selected(&t);
    let entries = with_env(refs, |env| {
        ActionRegistry::builtin().unwrap().actions_for(&s, &h, env)
    });
    let request = s3::last_id(&api, |c| matches!(c, Call::ActionsFor(_)));
    notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries: entries.clone(),
                run: Box::default(),
            }),
        },
    );
    (t, api, entries)
}

fn index_of(entries: &[ActionEntry], id: &str) -> u16 {
    u16::try_from(entries.iter().position(|e| e.def.id == id).unwrap()).unwrap()
}

fn dialog(reqs: &[AppRequest]) -> &crate::dialog::Dialog {
    reqs.iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.as_ref()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no dialog in {reqs:?}"))
}

fn answer(t: &mut Target, api: &Fake, id: crate::dialog::DialogId, yes: bool) {
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(id, yes, Some(api), &mut cx);
}

fn rec(job: i64, mins: u64, result: SmbResult) -> SmbRecord {
    SmbRecord {
        id: job,
        job_id: JobId(job),
        service_id: SMB_SVC,
        at: at(mins),
        result,
    }
}

fn share(name: &str, write: bool, remark: Option<&str>) -> SmbShare {
    SmbShare {
        name: name.into(),
        read: true,
        write,
        remark: remark.map(str::to_owned),
    }
}

/// Host info, then a null-session listing with `Public` writable (High),
/// then a credentialed listing as `CORP\admin` with `Public` writable
/// (Low) — the order the review ran them in (#4).
fn two_identities() -> Results {
    let info = SmbResult {
        host: HOST_ADDR.into(),
        port: Some(445),
        name: Some("FS01".into()),
        domain: Some("corp.example".into()),
        os: Some("Windows Server 2016".into()),
        signing_required: Some(false),
        smbv1: Some(false),
        ..SmbResult::default()
    };
    let null = SmbLogin {
        domain: "corp.example".into(),
        ok: true,
        ..SmbLogin::default()
    };
    let anon = SmbResult {
        host: HOST_ADDR.into(),
        port: Some(445),
        logins: vec![null.clone()],
        shares: Some(vec![
            share("IPC$", false, Some("Remote IPC")),
            share(
                "Public",
                true,
                Some("Team drop for everyone in the company"),
            ),
        ]),
        shares_as: Some(null),
        ..SmbResult::default()
    };
    let admin = SmbLogin {
        domain: "CORP".into(),
        user: "admin".into(),
        ok: true,
        ..SmbLogin::default()
    };
    let cred = SmbResult {
        host: HOST_ADDR.into(),
        port: Some(445),
        logins: vec![admin.clone()],
        shares: Some(vec![
            share("ADMIN$", true, Some("Remote Admin")),
            share("IPC$", false, Some("Remote IPC")),
        ]),
        shares_as: Some(admin),
        ..SmbResult::default()
    };
    Results::new(
        Vec::new(),
        Vec::new(),
        &[rec(11, 30, cred), rec(10, 20, anon), rec(9, 10, info)],
    )
}

fn texts(t: &Target, width: u16) -> Vec<String> {
    svc_render::detail_lines(t, width)
        .iter()
        .map(|l| l.text())
        .collect()
}

// ---- #1 order and labels ---------------------------------------------------------

/// #1: definition order within a class, the short labels, uncut at 80×24
/// with and without a stored credential.
#[test]
fn smb_run_rows_keep_workflow_order_and_fit_80x24() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for refs in [Vec::new(), vec![password()]] {
        let (t, _, _) = smb_rows(&refs);
        let rows = s3::run_menu(&t);
        let labels: Vec<&str> = rows
            .iter()
            .filter(|e| !matches!(e, Entry::Separator))
            .map(Entry::label)
            .collect();
        let order: Vec<usize> = SMB_LABELS
            .iter()
            .map(|want| {
                labels
                    .iter()
                    .position(|l| l.starts_with(want))
                    .unwrap_or_else(|| panic!("{want} not in {labels:?}"))
            })
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{labels:?}");
        let mut app = classic_app_with(t, 80, 24);
        app.settle();
        app.keys("alt+m");
        app.keys("enter");
        let screen = app.screen();
        for want in SMB_LABELS {
            assert!(screen.contains(want), "{want} cut:\n{screen}");
        }
    }
}

// ---- #2 kind-naming reasons ------------------------------------------------------

/// #2: no credentials → each share row names its kind; a password stored
/// → the hash row says `needs NTLM hash` and its button opens the Add form
/// with Kind = NTLM hash and Hosts = the host; saving says Run can use it.
#[test]
fn a_wrong_kind_row_names_the_kind_and_leads_to_a_preset_form() {
    let (t, _, _) = smb_rows(&[]);
    let rows = s3::run_menu(&t);
    assert_eq!(
        s3::row(&rows, "nxc: shares (password)").reason(),
        Some(run::NEEDS_PASSWORD)
    );
    assert_eq!(
        s3::row(&rows, "nxc: shares (NTLM hash)").reason(),
        Some(run::NEEDS_HASH)
    );

    let (mut t, api, entries) = smb_rows(&[password()]);
    let rows = s3::run_menu(&t);
    assert_eq!(
        s3::row(&rows, "nxc: shares (NTLM hash)").reason(),
        Some(run::NEEDS_HASH)
    );
    let hash = entries
        .iter()
        .find(|e| e.def.id == "smb.nxc.shares.hash")
        .unwrap();
    assert_eq!(
        hash.blocked_reason,
        Some(BlockReason::NoCredentialsOfKind(vec![CredKind::NtlmHash]))
    );
    let i = index_of(&entries, "smb.nxc.shares.hash");
    let reqs = cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let d = dialog(&reqs).clone();
    assert_eq!(d.confirm, run::ADD_CREDENTIAL);
    assert_eq!(d.selected, crate::dialog::Button::Confirm, "the default");
    assert!(
        d.message.concat().contains("NTLM hash credential"),
        "{:?}",
        d.message
    );
    answer(&mut t, &api, d.id, true);
    assert_eq!(t.view, View::Credentials);
    let Some(Modal::Cred(f)) = &t.modal else {
        panic!("no Add form");
    };
    assert_eq!(f.kind, CredKind::NtlmHash);
    assert_eq!(
        f.input(crate::tools::target::creds::CredField::Hosts)
            .map(|i| i.text()),
        Some(HOST_ADDR)
    );
    assert_eq!(f.for_host.as_deref(), Some(HOST_ADDR));
}

// ---- #3 Alt+F on SMB --------------------------------------------------------------

/// #3: an SMB service with no results takes the SMB path everywhere:
/// `Alt+F`, the row and the palette say nxc, never sslscan.
#[test]
fn alt_f_on_an_smb_service_talks_about_nxc() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let (mut t, api, _) = smb_rows(&[]);
    t.services.set_results(SMB_SVC, Results::default());
    assert_eq!(
        t.finding_source().map(|_| ()),
        Err(crate::tools::target::NO_SMB_RESULT)
    );
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesSmbFinding);
    assert_eq!(
        toasts(&reqs),
        [crate::tools::target::NO_SMB_RESULT.to_owned()]
    );
    let mut app = classic_app_with(t, 100, 30);
    app.settle();
    app.keys("alt+f");
    let toast = app.toast();
    assert_eq!(toast, crate::tools::target::NO_SMB_RESULT);
    assert!(!toast.contains("sslscan"), "{toast}");
    assert!(crate::ui::width(&toast) <= 48, "{toast}");

    // Nothing risky: the nxc words, whole, within the budget.
    let (mut t, _, _) = smb_rows(&[]);
    let fine = SmbResult {
        host: HOST_ADDR.into(),
        port: Some(445),
        signing_required: Some(true),
        smbv1: Some(false),
        ..SmbResult::default()
    };
    t.services.set_results(
        SMB_SVC,
        Results::new(Vec::new(), Vec::new(), &[rec(3, 1, fine)]),
    );
    let mut app = classic_app_with(t, 100, 30);
    app.settle();
    app.keys("alt+f");
    assert_eq!(app.toast(), crate::tools::target::SMB_NOTHING_RISKY);
    assert!(crate::ui::width(crate::tools::target::SMB_NOTHING_RISKY) <= 48);
}

// ---- #4 one share list per identity ----------------------------------------------

/// #4: a null listing (writable) then a credentialed listing: both
/// `Shares` fields drawn, anonymous first; one High and one Low writable
/// issue; the draft keeps High.
#[test]
fn a_credentialed_listing_does_not_downgrade_an_anonymous_one() {
    let (mut t, _, _) = smb_rows(&[]);
    t.services.set_results(SMB_SVC, two_identities());
    let lines = texts(&t, 120);
    let shares: Vec<&String> = lines.iter().filter(|l| l.starts_with("Shares")).collect();
    assert_eq!(shares.len(), 2, "{lines:#?}");
    assert!(
        shares[0].contains("2 listed · as null session"),
        "{shares:?}"
    );
    assert!(
        shares[1].contains("2 listed · as CORP\\admin"),
        "{shares:?}"
    );
    let all = lines.join("\n");
    assert!(
        all.contains("Writable share · Public (as null session)"),
        "{all}"
    );
    assert!(
        all.contains("Writable share · ADMIN$ (as CORP\\admin)"),
        "{all}"
    );
    let r = t.services.results(SMB_SVC).unwrap();
    let writable: Vec<Severity> = r
        .smb
        .issues()
        .iter()
        .filter(|i| i.kind == hexe_core::assets::SmbIssueKind::WritableShare)
        .map(|i| i.severity)
        .collect();
    assert_eq!(writable, [Severity::High, Severity::Low]);
    let d = t.finding_source().unwrap().draft("t");
    assert_eq!(d.severity, Severity::High);
}

// ---- #6–#10 should-fixes ----------------------------------------------------------

/// #6 and F8: short heads with the verdict, `Last run` as a field (TLS
/// too); #9: one `Sessions` row; #7: shares as a table, remarks cut, never
/// wrapped; #8: wrapped issue rows hang under the kind.
#[test]
fn smb_block_reads_as_a_table_at_the_pane_width() {
    let (mut t, _, _) = smb_rows(&[]);
    let mut r = two_identities();
    r.tls = vec![super::s5::weak_tls()];
    t.services.set_results(SMB_SVC, r);
    let all = texts(&t, 34).join("\n");
    assert!(all.contains("TLS scan\nLast run    job #7"), "{all}");
    t.services.set_results(SMB_SVC, two_identities());
    let lines = texts(&t, 34);
    let all = lines.join("\n");
    assert!(all.contains("SMB · 3 nxc runs · 1 High"), "{all}");
    assert!(all.contains("Last run    job #11"), "{all}");
    for l in &lines {
        assert!(crate::ui::width(l) <= 34, "{l:?}");
        assert!(!l.contains("newest job"), "{l}");
        assert!(
            !l.contains("Null login") && !l.contains("Guest login"),
            "{l}"
        );
    }
    // Share rows: one row each, READ in one column.
    let rows: Vec<&String> = lines.iter().filter(|l| l.contains("READ")).collect();
    assert!(rows.len() >= 4, "{all}");
    let col: Vec<usize> = rows.iter().filter_map(|l| l.find("READ")).collect();
    assert!(col.windows(2).all(|w| w[0] == w[1]), "{rows:#?}");
    assert!(
        !all.contains("\n            IPC\n"),
        "a remark never wraps: {all}"
    );
    // Issue continuation rows start under the kind, not the severity.
    let issues = lines.iter().position(|l| l.starts_with("Issues")).unwrap();
    let kind_col = lines[issues].find("Writable").unwrap();
    let next = &lines[issues + 1];
    let indent = next.len() - next.trim_start().len();
    assert_eq!(indent, kind_col, "{all}");

    // #9: the Sessions row, sides never tested left out.
    let lines = texts(&t, 120);
    assert!(
        lines.iter().any(|l| l == "Sessions    null allowed"),
        "{lines:#?}"
    );
}

/// #10: `M-f finding` before `i import` when the selection's results can
/// make a finding, not otherwise.
#[test]
fn the_status_bar_offers_the_finding_quick_action() {
    let (mut t, _, _) = smb_rows(&[]);
    t.services.set_results(SMB_SVC, Results::default());
    let hints = |t: &Target| -> Vec<&'static str> { t.hints().iter().map(|h| h.verb).collect() };
    assert!(!hints(&t).contains(&"finding"), "{:?}", hints(&t));
    t.services.set_results(SMB_SVC, two_identities());
    let h = hints(&t);
    let f = h.iter().position(|l| *l == "finding").unwrap();
    let i = h.iter().position(|l| *l == "import").unwrap();
    assert!(f < i, "{h:?}");
    let mut app = app_with(t, 120, 30);
    app.settle();
    assert!(app.screen().contains("finding"), "{}", app.screen());
}

/// F5: a non-HTTP service shows its URLs row only once it has URLs.
#[test]
fn the_urls_row_is_for_http_services() {
    let (mut t, _, _) = smb_rows(&[]);
    t.services.expand();
    let groups = |t: &Target| -> Vec<crate::tools::target::services::Group> {
        t.services
            .rows()
            .iter()
            .filter_map(|r| match r.key {
                crate::tools::target::services::Key::Group(s, g) if s == SMB_SVC => Some(g),
                _ => None,
            })
            .collect()
    };
    use crate::tools::target::services::Group;
    assert_eq!(groups(&t), [Group::Jobs, Group::Findings]);
    let r = Results {
        urls: super::s5::results().urls,
        ..Results::default()
    };
    t.services.set_results(SMB_SVC, r);
    assert_eq!(groups(&t), [Group::Urls, Group::Jobs, Group::Findings]);
}

// ---- QA-183 -------------------------------------------------------------------------

/// QA-183: a run a parser cap cut before its banner is not dropped: the
/// block shows it with `(cut)` and where the raw output is.
#[test]
fn qa183_a_cut_run_is_shown_not_dropped() {
    let (mut t, _, _) = smb_rows(&[]);
    let cut = SmbResult {
        host: HOST_ADDR.into(),
        port: Some(445),
        truncated: true,
        ..SmbResult::default()
    };
    t.services.set_results(
        SMB_SVC,
        Results::new(Vec::new(), Vec::new(), &[rec(7, 1, cut)]),
    );
    let all = texts(&t, 120).join("\n");
    assert!(all.contains("SMB · nxc"), "{all}");
    assert!(
        all.contains("Output      (cut) · job #7 hit a parser cap"),
        "{all}"
    );
    assert!(all.contains("raw output is in Jobs"), "{all}");
}

// ---- #5 snapshots -------------------------------------------------------------------

/// #5: the `Run ▸` submenu without and with a password stored, the
/// needs-hash info dialog, the password run's confirm, and the detail
/// scrolled to the Issues with both identities (#4), at 80×24.
#[test]
fn snapshots_s7_surfaces() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let (t, _, _) = smb_rows(&[]);
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.keys("alt+m");
    app.keys("enter");
    assert_screen!(app, "s7_run_submenu");

    let (t, _, _) = smb_rows(&[password()]);
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.keys("alt+m");
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains(run::NEEDS_HASH), "{screen}");
    assert_screen!(app, "s7_run_submenu_creds");

    let (mut t, api, entries) = smb_rows(&[password()]);
    let i = index_of(&entries, "smb.nxc.shares.hash");
    let reqs = cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let d = dialog(&reqs).clone();
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    assert!(
        app.screen().contains(run::ADD_CREDENTIAL),
        "{}",
        app.screen()
    );
    assert_screen!(app, "s7_needs_hash_info");

    let (t, _, _) = smb_rows(&[password()]);
    let (h, s) = s3::selected(&t);
    let refs = [password()];
    let tools = tools();
    let wordlists = BTreeMap::new();
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs: &refs,
            picked: Some(refs[0].id),
        },
    };
    let p = ActionRegistry::builtin()
        .unwrap()
        .prepare("smb.nxc.shares.password", &h, &s, &env)
        .unwrap();
    let run::RunStart::Ask { dialog, .. } = run::RunConfirm::start(p, ToolId::Target) else {
        panic!("a first run asks");
    };
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(dialog));
    let screen = app.screen();
    assert!(screen.contains("Credential: lab admin"), "{screen}");
    assert!(screen.contains("«cred-file:lab admin»"), "{screen}");
    assert_screen!(app, "s7_password_confirm");

    let (mut t, _, _) = smb_rows(&[]);
    t.services.set_observations(SMB_SVC, Vec::new());
    t.services.set_results(SMB_SVC, two_identities());
    t.services_panes.set_focus(SVC_DETAIL);
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    for _ in 0..80 {
        if app.screen().contains(svc_render::SMB_FINDING_BUTTON) {
            break;
        }
        app.keys("j");
    }
    let screen = app.screen();
    assert!(screen.contains(svc_render::SMB_FINDING_BUTTON), "{screen}");
    assert!(screen.contains("High"), "{screen}");
    assert!(screen.contains("Low"), "{screen}");
    assert_screen!(app, "s7_smb_issues");
}
