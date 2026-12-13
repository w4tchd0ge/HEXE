//! SMB actions in Target › Services (S7): nxc results under the service
//! (folded over runs, shown escaped), the menu row and detail button for
//! Create finding from SMB result (prefilled, V3's path, no confirm,
//! `Alt+F`), by keyboard, mouse and snapshots. Plus the S6 minors folded
//! into S7 (QA-179, QA-181, QA-182).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::assets::{ServiceId, SmbLogin, SmbRecord, SmbResult, SmbShare, SmbSummary};
use hexe_core::findings::{Reference, Severity};
use hexe_core::jobs::JobId;

use super::*;
use crate::menu::Entry;
use crate::tools::findings::source::SourceExchange;
use crate::tools::target::services::{fixture, render as svc_render, Key, Results};

const SMB_SVC: ServiceId = ServiceId(22);
const SMB_ROW: &str = "Create finding from SMB result";

fn at(mins: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_793_527_200 + mins * 60)
}

/// The Services view with 445/tcp (`microsoft-ds`) added on 192.0.2.20,
/// expanded and selected.
fn on_smb() -> Target {
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, mut svcs) = fixture::data();
    svcs.push(fixture::service(22, 2, 445, "open", Some("microsoft-ds")));
    t.services.set_data(hosts, svcs);
    t.services.set_imports(fixture::imports());
    for _ in 0..2 {
        let i = t
            .services
            .rows()
            .iter()
            .position(|r| r.key == Key::Service(SMB_SVC))
            .or_else(|| {
                t.services
                    .rows()
                    .iter()
                    .position(|r| r.key == Key::Host(hexe_core::assets::HostId(2)))
            })
            .unwrap();
        t.services.select(i);
        t.services.expand();
    }
    let i = t
        .services
        .rows()
        .iter()
        .position(|r| r.key == Key::Service(SMB_SVC))
        .unwrap();
    t.services.select(i);
    t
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

/// Two runs: host info (signing off, SMBv1 on, a hostile OS banner) and
/// a null-session share listing with a writable share.
fn smb_records() -> Vec<SmbRecord> {
    let info = SmbResult {
        host: "192.0.2.20".into(),
        port: Some(445),
        name: Some("FS01".into()),
        domain: Some("corp.example".into()),
        os: Some("Windows Server 2016\u{1b}]52;c;aGk=\u{7}".into()),
        signing_required: Some(false),
        smbv1: Some(true),
        ..SmbResult::default()
    };
    let null = SmbLogin {
        domain: "corp.example".into(),
        ..SmbLogin::default()
    };
    let shares = SmbResult {
        host: "192.0.2.20".into(),
        port: Some(445),
        logins: vec![SmbLogin {
            ok: true,
            ..null.clone()
        }],
        shares: Some(vec![
            SmbShare {
                name: "IPC$".into(),
                read: true,
                write: false,
                remark: Some("Remote IPC".into()),
            },
            SmbShare {
                name: "Public\u{1b}[2J".into(),
                read: true,
                write: true,
                remark: None,
            },
        ]),
        shares_as: Some(SmbLogin { ok: true, ..null }),
        ..SmbResult::default()
    };
    vec![rec(9, 30, shares), rec(8, 20, info)]
}

fn smb_results() -> Results {
    Results::new(Vec::new(), Vec::new(), &smb_records())
}

fn item<'a>(m: &'a crate::menu::Menu, label: &str) -> &'a Entry {
    m.entries()
        .iter()
        .find(|e| e.label() == label)
        .unwrap_or_else(|| panic!("no {label:?} row"))
}

fn texts(t: &Target, width: u16) -> Vec<String> {
    svc_render::detail_lines(t, width)
        .iter()
        .map(|l| l.text())
        .collect()
}

#[test]
fn the_detail_shows_folded_smb_results_escaped() {
    let mut t = on_smb();
    t.services.set_results(SMB_SVC, smb_results());
    let lines = texts(&t, 100);
    let all = lines.join("\n");
    // UX §15.17 #6/F8: the verdict in the head, the run in a field.
    assert!(all.contains("SMB · 2 nxc runs · 1 High"), "{all}");
    assert!(all.contains("Last run    job #9"), "{all}");
    assert!(all.contains("not required"), "{all}");
    assert!(all.contains("enabled"), "{all}");
    assert!(all.contains("Sessions    null allowed"), "{all}");
    assert!(all.contains("2 listed · as null session"), "{all}");
    assert!(all.contains("READ,WRITE"), "{all}");
    assert!(!all.contains('\u{1b}'), "escaped: {all}");
    assert!(all.contains("\\x1b"), "{all}");
    assert!(all.contains(svc_render::SMB_FINDING_BUTTON), "{all}");
    // No results: no block.
    let mut t = on_smb();
    t.services.set_results(SMB_SVC, Results::default());
    assert!(!texts(&t, 100).join("\n").contains("SMB ·"));
}

#[test]
fn the_menu_row_explains_itself() {
    let mut t = on_smb();
    t.services.set_results(SMB_SVC, Results::default());
    let m = t.services_menu();
    assert_eq!(
        item(&m, SMB_ROW).reason(),
        Some(crate::tools::target::services::menu::NO_SMB)
    );
    let fine = Results::new(
        Vec::new(),
        Vec::new(),
        &[rec(
            3,
            1,
            SmbResult {
                host: "192.0.2.20".into(),
                port: Some(445),
                signing_required: Some(true),
                smbv1: Some(false),
                ..SmbResult::default()
            },
        )],
    );
    t.services.set_results(SMB_SVC, fine);
    let m = t.services_menu();
    assert_eq!(
        item(&m, SMB_ROW).reason(),
        Some(crate::tools::target::services::menu::SMB_FINE)
    );
    t.services.set_results(SMB_SVC, smb_results());
    let m = t.services_menu();
    assert_eq!(item(&m, SMB_ROW).reason(), None);
}

#[test]
fn smb_finding_is_prefilled_and_created_without_a_confirm() {
    let api = Fake::default();
    let mut t = on_smb();
    t.services.set_results(SMB_SVC, Results::default());
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesSmbFinding));
    assert_eq!(
        toasts(&reqs),
        ["No SMB result yet · run an nxc action first"]
    );
    t.services.set_results(SMB_SVC, smb_results());
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesSmbFinding));
    let [AppRequest::CreateFinding(src)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    // The run that showed the worst issue (the writable share) is evidence.
    assert!(matches!(
        src.exchange,
        SourceExchange::Job { job_id: 9, .. }
    ));
    let d = src.draft("tester");
    assert_eq!(d.title, "Weak SMB configuration on 192.0.2.20:445");
    assert_eq!(d.severity, Severity::High);
    for cwe in [924, 327, 287, 732] {
        assert!(d.references.contains(&Reference::Cwe(cwe)), "{cwe}");
    }
    assert_eq!(d.assets[0].service_ref.as_deref(), Some("22"));
    assert!(!d.description.contains('\u{1b}'));
    // Alt+F's source is the same draft.
    assert_eq!(t.finding_source().unwrap().draft("t").title, d.title);
    assert!(SmbSummary::from_records(&smb_records()).issues().len() == 4);
}

/// QA S7: `Alt+F` on a service whose nxc results show nothing risky but
/// whose TLS scan is weak records the TLS result, not "nothing risky".
#[test]
fn alt_f_source_falls_back_to_a_weak_tls_result() {
    let mut t = on_smb();
    let fine = SmbResult {
        host: "192.0.2.20".into(),
        port: Some(445),
        signing_required: Some(true),
        smbv1: Some(false),
        ..SmbResult::default()
    };
    let mut r = Results::new(Vec::new(), Vec::new(), &[rec(3, 1, fine)]);
    assert!(!r.weak_smb());
    assert_eq!(
        t.finding_source_title(&r),
        Err(crate::tools::target::SMB_NOTHING_RISKY)
    );
    r.tls = vec![super::s5::weak_tls()];
    assert!(t
        .finding_source_title(&r)
        .is_ok_and(|title| title.contains("TLS")));
    // Risky SMB results still come first.
    let both = Results::new(Vec::new(), vec![super::s5::weak_tls()], &smb_records());
    assert_eq!(
        t.finding_source_title(&both).as_deref(),
        Ok("Weak SMB configuration on 192.0.2.20:445")
    );
}

impl Target {
    /// The `Alt+F` source's draft title with `r` as the selected
    /// service's results.
    fn finding_source_title(&mut self, r: &Results) -> Result<String, &'static str> {
        self.services.set_results(SMB_SVC, r.clone());
        self.finding_source().map(|s| s.draft("t").title)
    }
}

#[test]
fn the_button_and_the_menu_work_by_mouse() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut t = on_smb();
    t.services.set_results(SMB_SVC, smb_results());
    let mut app = classic_app_with(t, 140, 50);
    let (x, y) = app.find_text(svc_render::SMB_FINDING_BUTTON);
    app.click(x + 2, y);
    assert!(
        !app.toast().contains("Nothing to record"),
        "{}",
        app.toast()
    );
    let (x, y) = app.find_text("445/tcp");
    app.right_click(x, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu");
    };
    let labels: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert!(labels.contains(&SMB_ROW), "{labels:?}");
}

#[test]
fn snapshots_s7() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = on_smb();
        t.services.set_observations(SMB_SVC, Vec::new());
        t.services.set_results(SMB_SVC, smb_results());
        let mut app = classic_app_with(t, w, h);
        app.settle();
        assert!(!app.screen().contains('\u{1b}'));
        assert_screen!(app, "target_services_s7_smb");
    }
}

// ---- S6 minors -----------------------------------------------------------------

/// QA-179: a pasted secret with a line break is refused with a reason,
/// not silently changed.
#[test]
fn qa179_a_pasted_line_break_is_refused() {
    use crate::tools::target::creds::{CredForm, FormHandled};
    let mut f = CredForm::new();
    f.focus(crate::tools::target::creds::CredField::Secret);
    let out = f.handle(&Action::Paste("pw\r\nzz".into()));
    assert!(matches!(out, FormHandled::Outcome(_)));
    let err = f.error.as_ref().map(|(_, m)| m.clone()).unwrap_or_default();
    assert!(err.contains("may not contain line breaks"), "{err}");
    assert_eq!(secret_len(&f), 0, "nothing was pasted");
    f.handle(&Action::Paste("pwzz".into()));
    assert_eq!(secret_len(&f), 4);
}

/// QA-182: Shift+Delete (legacy cut) in the secret field is refused like
/// Ctrl+X, and the secret stays.
#[test]
fn qa182_shift_delete_does_not_erase_the_secret() {
    use crate::keymap::chord::{Key as K, KeyChord};
    use crate::tools::target::creds::{CredField, CredForm, FormHandled};
    let mut f = CredForm::new();
    f.focus(CredField::Secret);
    f.handle(&Action::Paste("hunter22".into()));
    f.handle(&Action::SelectAll);
    let shift_del = KeyChord::new(
        Mods {
            shift: true,
            ..Mods::NONE
        },
        K::Delete,
    );
    assert_eq!(f.handle(&Action::Key(shift_del)), FormHandled::NoCopy);
    assert_eq!(secret_len(&f), 8);
}

fn secret_len(f: &crate::tools::target::creds::CredForm) -> usize {
    f.input(crate::tools::target::creds::CredField::Secret)
        .map_or(0, |i| i.text().chars().count())
}
