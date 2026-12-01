//! L11: ffuf with your session: the `-request` rewrite, what the confirm
//! and the stored command show, the job request's session and its
//! redactions, and `vet` telling hexe's `-request` from the user's.

use super::*;
use crate::history::HistoryId;
use crate::jobs::{vet, JobRequest, RECORDER, RECORDER_SHOWN, REQUEST_FILE};

const CANARY_SID: &str = "L11CanarySid-0123456789";
const CANARY_TOK: &str = "L11CanaryTok-9876543210";

fn source() -> SessionSource {
    SessionSource {
        id: HistoryId(1234),
        method: "GET".into(),
        path: "/account".into(),
        carried: vec!["Cookie".into(), "Authorization".into()],
    }
}

fn request_bytes() -> Vec<u8> {
    format!(
        "GET /FUZZ HTTP/1.1\r\nHost: www.example\r\nCookie: sid={CANARY_SID}\r\nAuthorization: Bearer {CANARY_TOK}\r\n\r\n"
    )
    .into_bytes()
}

fn named() -> Host {
    host(&["192.0.2.10"], &[("www.example", HostnameSource::User)])
}

fn prepared(
    reg: &ActionRegistry,
    id: &str,
    h: &Host,
    s: &Service,
    src: Option<&SessionSource>,
    options: &RunOptions,
) -> Result<PreparedAction, Blocked> {
    let fx = Fixture::new(reg);
    let mut env = fx.env(&AlwaysAllow);
    env.session = src;
    reg.prepare_with(id, h, s, &env, options)
}

fn session_on() -> RunOptions {
    RunOptions {
        session: true,
        record_live: false,
        ..RunOptions::default()
    }
}

/// L11b: `Record hits: live` on its own.
fn live_on() -> RunOptions {
    RunOptions {
        record_live: true,
        ..RunOptions::default()
    }
}

/// L11b: a session template plus live recording — the two combine.
fn session_and_live() -> RunOptions {
    RunOptions {
        session: true,
        record_live: true,
        ..RunOptions::default()
    }
}

#[test]
fn live_recording_appends_a_private_replay_proxy() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = named();
    let s = service("http", 443, true);
    // Offered for an ffuf run, off by default.
    let off = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        None,
        &RunOptions::default(),
    )
    .unwrap();
    assert!(off.live_offered());
    assert!(!off.records_live());
    assert!(!off.spec().args.iter().any(|a| a == RECORDER));
    // Ticked: `-replay-proxy {recorder}` is appended, confined to the
    // service's origin, and it is hexe's own (not retargeting).
    let p = prepared(&reg, "http.ffuf.common", &h, &s, None, &live_on()).unwrap();
    assert!(p.records_live());
    let r = p.recorder().unwrap();
    assert_eq!(&p.spec().args[r.generated[0]], "-replay-proxy");
    assert_eq!(&p.spec().args[r.arg], RECORDER);
    assert_eq!(r.scheme, crate::net::Scheme::Https);
    assert_eq!((r.host.as_str(), r.port), ("www.example", 443));
    assert!(p.retargets().is_empty(), "hexe's own is not retargeting");
    assert!(!p.needs_scope_override());
    // Shown as `«live recorder»` (POSIX-quoted), never the marker or a URL.
    let shown = p.display_command();
    assert!(shown.contains("-replay-proxy '«live recorder»'"), "{shown}");
    assert_eq!(RECORDER_SHOWN, "«live recorder»");
    assert!(!shown.contains(RECORDER), "{shown}");
    // Not ffuf: asking for live recording is refused.
    let b = prepared(&reg, "tls.sslscan", &h, &s, None, &live_on()).unwrap_err();
    assert_eq!(b.reason, BlockReason::RecorderNotApplicable);
}

/// L11b canary: a session + live run carries the recorder and the session,
/// vets clean, and no secret (nor a raw marker or a proxy URL) reaches the
/// argv or the stored command.
#[test]
fn session_and_live_combine_without_leaking_secrets() {
    let reg = ActionRegistry::builtin().unwrap();
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &named(),
        &service("http", 443, true),
        Some(&source()),
        &session_and_live(),
    )
    .unwrap();
    assert!(p.uses_session() && p.records_live());
    // The session `-request` file and the recorder `-replay-proxy` both.
    let args = &p.spec().args;
    assert_eq!(args[0], "-request");
    assert_eq!(args[1], REQUEST_FILE);
    assert!(args
        .windows(2)
        .any(|w| w[0] == "-replay-proxy" && w[1] == RECORDER));
    let approved = p
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    let req: JobRequest = approved.job_request_with(None, Some(request_bytes()));
    assert!(req.meta.session.is_some());
    let rec = req.meta.recorder.as_ref().unwrap();
    assert!(rec.well_formed(&req.spec.args));
    assert_eq!((rec.host.as_str(), rec.port), ("www.example", 443));
    // Stored forms: the template's name and `«live recorder»`, no secret,
    // no raw marker, no recorder URL (it does not exist until spawn).
    for text in [req.display_command(), req.argv_redacted().join(" ")] {
        assert!(text.contains("«session template #1234»"), "{text}");
        assert!(text.contains(RECORDER_SHOWN), "{text}");
        assert!(
            !text.contains(CANARY_SID) && !text.contains(CANARY_TOK),
            "{text}"
        );
        assert!(
            !text.contains(REQUEST_FILE) && !text.contains(RECORDER),
            "{text}"
        );
        assert!(!text.contains("127.0.0.1"), "{text}");
    }
    // vet: in scope — hexe's own `-request` and `-replay-proxy` are not the
    // user's retargeting.
    assert_eq!(vet(&req, &AlwaysAllow), Decision::Allowed);
    // A user `-replay-proxy` the recorder does not account for still asks.
    let mut forged = req.clone();
    forged.spec.args.push("-replay-proxy".into());
    forged.spec.args.push("http://evil:9".into());
    assert_eq!(vet(&forged, &AlwaysAllow), Decision::NeedsConfirmation);
}

#[test]
fn offered_only_for_ffuf_with_a_template() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = named();
    let s = service("http", 443, true);
    let src = source();
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        Some(&src),
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(p.session_offer(), Some(&src));
    assert!(!p.uses_session(), "off by default");
    assert!(p.spec().args.contains(&"-u".to_owned()));
    // No template: nothing offered.
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        None,
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(p.session_offer(), None);
    // Not ffuf: nothing offered, and asking for it is refused.
    let p = prepared(
        &reg,
        "tls.sslscan",
        &h,
        &s,
        Some(&src),
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(p.session_offer(), None);
    let b = prepared(&reg, "tls.sslscan", &h, &s, Some(&src), &session_on()).unwrap_err();
    assert_eq!(b.reason, BlockReason::SessionNotApplicable);
    // Ticked, but the template is gone since.
    let b = prepared(&reg, "http.ffuf.common", &h, &s, None, &session_on()).unwrap_err();
    assert_eq!(b.reason, BlockReason::NoSessionTemplate);
}

#[test]
fn ticked_swaps_u_for_a_request_file_and_never_shows_the_path() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = named();
    let s = service("http", 443, true);
    let src = source();
    let p = prepared(&reg, "http.ffuf.common", &h, &s, Some(&src), &session_on()).unwrap();
    let args = &p.spec().args;
    assert_eq!(args[0], "-request");
    assert_eq!(args[1], REQUEST_FILE);
    assert_eq!(&args[args.len() - 2..], ["-request-proto", "https"]);
    assert!(!args.iter().any(|a| a == "-u"), "{args:?}");
    let use_ = p.session().unwrap();
    assert_eq!(use_.origin, "https://www.example/");
    assert_eq!(use_.path, "/FUZZ");
    // The pin: the scanned address the name's history may be under.
    assert_eq!(use_.pin, Some("192.0.2.10".parse().unwrap()));
    assert_eq!(use_.generated, [0, 1, args.len() - 2, args.len() - 1]);
    // Same scope targets as the `-u` run: the address and the name.
    let plain = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        Some(&src),
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(p.scope(), plain.scope());
    // hexe's own -request is not retargeting.
    assert!(p.retargets().is_empty(), "{:?}", p.retargets());
    assert!(!p.needs_scope_override());
    // Always asks, never "don't ask again".
    assert!(p.needs_command_confirmation());
    assert!(!p.may_offer_dont_ask());
    // The confirm names the template, never a path or a placeholder.
    for shown in [
        p.display_command().to_owned(),
        p.display_command_with_output("/tmp/hexe-job-XXXXXX/output"),
    ] {
        assert!(
            shown.contains("-request '«session template #1234»'"),
            "{shown}"
        );
        assert!(!shown.contains(REQUEST_FILE), "{shown}");
        assert!(shown.ends_with("-request-proto https"), "{shown}");
    }
    // Plain http keeps http.
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &service("http", 8080, false),
        Some(&src),
        &session_on(),
    )
    .unwrap();
    assert_eq!(p.session().unwrap().origin, "http://www.example:8080/");
    assert!(p.display_command().ends_with("-request-proto http"));
}

#[test]
fn an_edited_path_is_carried_and_an_edit_adding_request_is_refused() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = host(&["192.0.2.10"], &[]);
    let s = service("http", 8443, true);
    let src = source();
    let edited = |args: &[&str], session: bool| RunOptions {
        args: Some(args.iter().map(|a| (*a).to_owned()).collect()),
        session,
        ..RunOptions::default()
    };
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        Some(&src),
        &edited(
            &[
                "-u",
                "{origin}/api/FUZZ?x=1",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            true,
        ),
    )
    .unwrap();
    let u = p.session().unwrap();
    assert_eq!(u.origin, "https://192.0.2.10:8443/");
    assert_eq!(u.path, "/api/FUZZ?x=1");
    assert_eq!(u.pin, None, "an address needs no pin");
    // The user may not add -request (a local file, another target)…
    for bad in [
        &[
            "-u",
            "{origin}/FUZZ",
            "-request",
            "req.txt",
            "-o",
            "{output_file}",
        ][..],
        &[
            "-request",
            "req.txt",
            "-w",
            "{wordlist}",
            "-o",
            "{output_file}",
        ][..],
        &[
            "-u",
            "{origin}/FUZZ",
            "-request-proto",
            "http",
            "-o",
            "{output_file}",
        ][..],
    ] {
        let b = prepared(
            &reg,
            "http.ffuf.common",
            &h,
            &s,
            Some(&src),
            &edited(bad, false),
        )
        .unwrap_err();
        assert!(
            matches!(b.reason, BlockReason::InvalidCommand(_)),
            "{bad:?}: {b}"
        );
    }
    // …and an edit without one `-u {origin}/…` cannot take a session.
    let b = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        Some(&src),
        &edited(
            &[
                "-u",
                "{scheme}://{ip}:{port}/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            true,
        ),
    )
    .unwrap_err();
    assert_eq!(b.reason, BlockReason::SessionNotApplicable);
}

#[test]
fn a_definition_cannot_smuggle_the_marker() {
    let reg = user(
        r#"
[[actions]]
id = "u.smuggle"
label = "smuggle"
tool = "ffuf"
class = "active"
match = { any = true }
args = ["-u", "{origin}/FUZZ", "-H", "X: {{request_file}}"]
"#,
    )
    .unwrap();
    let b = prepared(
        &reg,
        "u.smuggle",
        &named(),
        &service("http", 80, false),
        None,
        &RunOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(b.reason, BlockReason::InvalidCommand(_)), "{b}");
}

#[test]
fn the_job_request_carries_the_file_masked_and_vets_clean() {
    let reg = ActionRegistry::builtin().unwrap();
    let src = source();
    let p = prepared(
        &reg,
        "http.ffuf.common",
        &named(),
        &service("http", 443, true),
        Some(&src),
        &session_on(),
    )
    .unwrap();
    let approved = p
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    // Without its request the job has a dangling marker (refused by the
    // manager) and no session.
    let bare = approved.job_request();
    assert!(bare.meta.session.is_none());
    let req: JobRequest = approved.job_request_with(None, Some(request_bytes()));
    let s = req.meta.session.as_ref().unwrap();
    assert_eq!(s.request.as_slice(), request_bytes().as_slice());
    assert_eq!(s.shown, "«session template #1234»");
    assert!(s.well_formed(&req.spec.args));
    assert!(!format!("{s:?}").contains(CANARY_SID), "Debug hides it");
    assert!(req.carries_secrets(), "never kept for re-runs");
    // Stored forms: the template's name, no path, no secret.
    let stored = [req.display_command(), req.argv_redacted().join(" ")];
    for text in &stored {
        assert!(text.contains("«session template #1234»"), "{text}");
        assert!(!text.contains(CANARY_SID) && !text.contains(CANARY_TOK));
        assert!(!text.contains(REQUEST_FILE), "{text}");
    }
    // The cookie and token are scrubbed from output by the shared rules.
    let scrubbed = crate::jobs::redact_str(
        &format!("{{\"Cookie\":\"sid={CANARY_SID}\",\"Authorization\":\"Bearer {CANARY_TOK}\"}}"),
        &req.meta.redactions,
    );
    assert!(!scrubbed.contains(CANARY_SID), "{scrubbed}");
    assert!(!scrubbed.contains(CANARY_TOK), "{scrubbed}");
    // vet: in scope, hexe's -request is not the user's retargeting.
    assert_eq!(vet(&req, &AlwaysAllow), Decision::Allowed);
    assert!(!req.user_args().iter().any(|a| a.starts_with("-request")));
    // A -request the session does not account for still retargets.
    let mut forged = req.clone();
    forged.spec.args.push("-request".into());
    forged.spec.args.push("/etc/passwd".into());
    assert_eq!(vet(&forged, &AlwaysAllow), Decision::NeedsConfirmation);
    // So does a session whose arguments are not hexe's shape.
    let mut bent = req.clone();
    if let Some(s) = bent.meta.session.as_mut() {
        s.generated = vec![2, 3, 4, 5];
    }
    assert!(!bent
        .meta
        .session
        .as_ref()
        .unwrap()
        .well_formed(&bent.spec.args));
    assert_eq!(vet(&bent, &AlwaysAllow), Decision::NeedsConfirmation);
}

/// L10 review (QA-470): with a session template in history for the
/// service's origin, a batch (prepared as the engine does: no session
/// asked for) batches, and no approved batch job's argv or command has
/// `-request` or the session file. A session run itself is refused by
/// `BatchPlan::new` (QA-462).
#[test]
fn qa470_a_batch_job_never_carries_the_session_even_with_a_template() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = named();
    let s = service("http", 443, true);
    let src = source();
    let def = reg.get("http.ffuf.common").unwrap();
    let plain = prepared(
        &reg,
        "http.ffuf.common",
        &h,
        &s,
        Some(&src),
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(plain.session_offer(), Some(&src), "a template is there");
    assert!(!plain.uses_session());
    let items = vec![crate::actions::BatchItem::new(&h, &s, Ok(plain))];
    let plan = crate::actions::BatchPlan::new(def, items).unwrap();
    let approved = plan.approve().unwrap();
    assert_eq!(approved.len(), 1);
    for a in approved {
        assert!(a.prepared().session().is_none());
        let req = a.job_request();
        assert!(
            !req.spec
                .args
                .iter()
                .any(|x| x.starts_with("-request") || x == REQUEST_FILE),
            "{:?}",
            req.spec.args
        );
        assert!(!req.display_command().contains("-request"));
    }
}
