//! L10 "Run action on matching services…": the batch follows the
//! Services filter and chips, the pick menu (intrusive and credential
//! actions refused), one confirm with the targets, the skipped services
//! and one sample command, the first-run review, the queued jobs with the
//! title's progress and one summary toast, Stop, the host menu's `Run on
//! this host's HTTP services ▸`, the empty state, the Jobs panel kept
//! quiet, and snapshots at 80×24 and 200×60.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use hexe_core::actions::{
    batch_choices, ActionRegistry, Availability, BatchItem, BatchPlan, CredEnv, PrepareEnv,
    RunOptions, TrustedActions,
};
use hexe_core::assets::{Host, HostId, Proto, Service, ServiceId, Tunnel};
use hexe_core::jobs::{JobId, JobState, JobSummary};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::sitemap::ScopeView;
use hexe_core::tools::Decision;

use super::*;
use crate::engine::actions::{ActionsReply, RunContext};
use crate::engine::jobs::JobsReply;
use crate::menu::{Entry, Menu, MenuTarget};
use crate::tools::jobs::notify::JobQuiet;
use crate::tools::target::actions::ServiceToggle;
use crate::tools::target::batch;
use crate::tools::target::services::Key as SvcKey;

/// An intrusive and a credential action beside the built-ins.
const USER: &str = r#"
[[actions]]
id = "u.spray"
label = "spray logins"
tool = "hydra"
class = "intrusive"
match = { service = ["http*"] }
args = ["{ip}"]

[[actions]]
id = "u.login"
label = "login check"
tool = "curl"
class = "active"
match = { service = ["http*"] }
args = ["-u", "{creds.user}", "{origin}"]
"#;

const FFUF: &str = "http.ffuf.common";

fn registry() -> ActionRegistry {
    ActionRegistry::load(Some(USER), &BTreeMap::new()).unwrap()
}

fn tools() -> BTreeMap<String, Availability> {
    registry()
        .tools()
        .map(|t| {
            (
                t.id.clone(),
                Availability::Present {
                    path: PathBuf::from(format!("/usr/bin/{}", t.id)),
                    version: None,
                },
            )
        })
        .collect()
}

fn host(id: i64, ip: &str) -> Host {
    let mut h = crate::tools::target::services::fixture::host(id, Some(ip), Vec::new());
    h.addresses = vec![ip.parse::<IpAddr>().unwrap()];
    h
}

fn service(id: i64, host: i64, port: u16, name: &str) -> Service {
    let mut s =
        crate::tools::target::services::fixture::service(id, host, port, "open", Some(name));
    s.proto = Proto::Tcp;
    if port == 443 || port == 8443 {
        s.tunnel = Some(Tunnel::Ssl);
    }
    s
}

/// Four hosts, seven HTTP services (five in `lab_scope`) and an ssh one.
fn lab() -> (Vec<Host>, Vec<Service>) {
    (
        vec![
            host(1, "192.0.2.10"),
            host(2, "192.0.2.20"),
            host(3, "192.0.2.30"),
            host(4, "198.51.100.7"),
        ],
        vec![
            service(10, 1, 80, "http"),
            service(11, 1, 443, "http"),
            service(12, 1, 22, "ssh"),
            service(20, 2, 8080, "http"),
            service(30, 3, 80, "http"),
            service(31, 3, 8000, "http"),
            service(40, 4, 80, "http"),
            service(41, 4, 8443, "http"),
        ],
    )
}

fn lab_scope() -> Scope {
    Scope::new().include(ScopeRule::host("192.0.2.0/24").unwrap())
}

fn view(api: &Fake, scope: Scope) -> Target {
    *api.scope.borrow_mut() = scope.clone();
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    t.tree
        .on_scope(ScopeView::new(Arc::new(scope.clone()), true), Some(api));
    let (hosts, svcs) = lab();
    t.services.set_data(hosts, svcs);
    t.services.set_scope(&scope);
    api.clear();
    t
}

fn ids(v: &[i64]) -> Vec<ServiceId> {
    v.iter().copied().map(ServiceId).collect()
}

/// The request id of the last call matching `want`.
fn request_of(api: &Fake, want: impl Fn(&Call) -> bool) -> RequestId {
    let calls = api.calls();
    let i = calls.iter().rposition(want).expect("call made");
    api.next.get() - u64::try_from(calls.len() - 1 - i).unwrap()
}

fn with_env<T>(scope: &Scope, trusted: &TrustedActions, f: impl FnOnce(&PrepareEnv) -> T) -> T {
    let tools = tools();
    let mut wordlists = BTreeMap::new();
    wordlists.insert(
        "common".to_owned(),
        PathBuf::from("/usr/share/seclists/common.txt"),
    );
    let problems = BTreeMap::new();
    let env = PrepareEnv {
        policy: scope,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &problems,
        trusted,
        creds: CredEnv::NONE,
        // Batches never carry a session (L11): refused in core.
        session: None,
    };
    f(&env)
}

fn pairs_of(services: &[ServiceId]) -> Vec<(Host, Service)> {
    let (hosts, svcs) = lab();
    services
        .iter()
        .map(|id| {
            let s = svcs.iter().find(|s| s.id == *id).unwrap().clone();
            let h = hosts.iter().find(|h| h.id == s.host_id).unwrap().clone();
            (h, s)
        })
        .collect()
}

/// Answers the last batch choices call as the engine would.
fn choices_reply(t: &mut Target, api: &Fake, scope: &Scope) -> Vec<AppRequest> {
    let calls = api.calls();
    let Some(Call::BatchChoices(services)) = calls
        .iter()
        .rev()
        .find(|c| matches!(c, Call::BatchChoices(_)))
        .cloned()
    else {
        panic!("no batch choices asked: {calls:?}");
    };
    let request = request_of(api, |c| matches!(c, Call::BatchChoices(_)));
    let reg = registry();
    let choices = with_env(scope, &TrustedActions::new(), |env| {
        batch_choices(&reg, &pairs_of(&services), env)
    });
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::BatchChoices {
                choices,
                run: Box::new(RunContext {
                    job_root: PathBuf::from("/tmp"),
                    ..RunContext::default()
                }),
            }),
        },
    )
}

/// The plan the engine would prepare for the last batch prepare call.
fn plan_for(api: &Fake, scope: &Scope, trusted: &TrustedActions) -> BatchPlan {
    let Some(Call::BatchPrepare(id, services)) = api
        .calls()
        .iter()
        .rev()
        .find(|c| matches!(c, Call::BatchPrepare(..)))
        .cloned()
    else {
        panic!("no batch prepared: {:?}", api.calls());
    };
    let reg = registry();
    let def = reg.get(&id).unwrap().clone();
    let items = with_env(scope, trusted, |env| {
        pairs_of(&services)
            .iter()
            .map(|(h, s)| {
                BatchItem::new(
                    h,
                    s,
                    hexe_core::actions::prepare_with(&def, h, s, env, &RunOptions::default()),
                )
            })
            .collect()
    });
    BatchPlan::new(&def, items).unwrap()
}

fn prepared_reply(t: &mut Target, api: &Fake, plan: BatchPlan) -> Vec<AppRequest> {
    let request = request_of(api, |c| matches!(c, Call::BatchPrepare(..)));
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::BatchPrepared(Box::new(Ok(plan)))),
        },
    )
}

fn pick_menu(reqs: &[AppRequest]) -> &Menu {
    reqs.iter()
        .find_map(|r| match r {
            AppRequest::OpenOverlay(o) => match o.as_ref() {
                crate::app::Overlay::Menu(m) => Some(m),
                _ => None,
            },
            _ => None,
        })
        .expect("the pick menu opened")
}

fn dialogs(reqs: &[AppRequest]) -> Vec<&crate::dialog::Dialog> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.as_ref()),
            _ => None,
        })
        .collect()
}

fn row_index(m: &Menu, label: &str) -> u16 {
    let mut n = 0u16;
    for e in m.entries() {
        if let Entry::Item(i) = e {
            if i.label.starts_with(label) {
                return n;
            }
            n += 1;
        }
    }
    panic!("{label} not in {:?}", m.entries());
}

fn answer(t: &mut Target, api: &Fake, d: &crate::dialog::Dialog, checked: bool) -> Vec<AppRequest> {
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with_checked(d.id, true, checked, Some(api), &mut cx);
    cx.take_requests()
}

/// The shown services of `t` through the whole flow up to the confirm.
fn to_confirm(t: &mut Target, api: &Fake, scope: &Scope) -> (Vec<AppRequest>, BatchPlan) {
    act(t, api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(t, api, scope);
    let n = row_index(pick_menu(&reqs), "ffuf: common paths");
    act(t, api, Action::Target(TargetCmd::BatchPick(n)));
    let plan = plan_for(api, scope, &TrustedActions::new());
    (prepared_reply(t, api, plan.clone()), plan)
}

fn job(id: i64, svc: i64, host: i64, state: JobState, results: usize) -> JobSummary {
    JobSummary {
        id: JobId(id),
        action_id: FFUF.into(),
        action_version: 0,
        label: "ffuf: common paths".into(),
        tool: "ffuf".into(),
        target: "x".into(),
        hosts: Vec::new(),
        state,
        queued: SystemTime::now() + Duration::from_secs(1),
        started: None,
        ended: None,
        exit_code: state
            .is_finished()
            .then_some(if state == JobState::Done { 0 } else { 2 }),
        signal: None,
        timed_out: false,
        display_command: "ffuf".into(),
        scope_decision: Decision::Allowed,
        scope_override: None,
        results,
        truncated: false,
        error: None,
        lines: 0,
        host_id: Some(HostId(host)),
        service_id: Some(ServiceId(svc)),
        rerunnable: true,
        import: None,
        urls: None,
    }
}

// ---- the filter -----------------------------------------------------------------

#[test]
fn the_batch_follows_the_filter_and_the_chips() {
    let api = Fake::default();
    let mut t = view(&api, lab_scope());
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(
        api.calls(),
        [Call::BatchChoices(ids(&[10, 11, 20, 30, 31, 40, 41]))]
    );
    // `name:http` plus the scope chip: the five shown.
    api.clear();
    t.services.toggle_filter(ServiceToggle::InScope);
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(
        api.calls(),
        [Call::BatchChoices(ids(&[10, 11, 20, 30, 31]))]
    );
    // Words narrow it too, collapsed hosts included.
    api.clear();
    t.services.set_text("8080");
    t.services.collapse_all();
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(api.calls(), [Call::BatchChoices(ids(&[20]))]);
}

#[test]
fn nothing_in_scope_is_the_empty_state() {
    let api = Fake::default();
    let mut t = view(
        &api,
        Scope::new().include(ScopeRule::host("10.9.9.9").unwrap()),
    );
    t.services.set_text("name:http");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(toasts(&reqs), ["No in-scope HTTP service · u adds a host"]);
    assert!(api.calls().is_empty());
    // Not every service HTTP: says what was shown.
    t.services.set_text("");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(toasts(&reqs), ["No in-scope service shown · u adds a host"]);
    // Nothing shown at all.
    t.services.set_text("nothing-like-this");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(toasts(&reqs), ["No service shown · u clears the filter"]);
}

// ---- the pick menu --------------------------------------------------------------------

#[test]
fn the_pick_menu_offers_matching_actions_and_never_batches_intrusive_or_credential_ones() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(&mut t, &api, &scope);
    let m = pick_menu(&reqs);
    let rows: Vec<(String, Option<&str>)> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.clone(), e.reason())),
            _ => None,
        })
        .collect();
    assert!(
        rows.contains(&("ffuf: common paths · 7 services".to_owned(), None)),
        "{rows:?}"
    );
    // ssh-only and SMB actions match none of them: not offered.
    assert!(rows.iter().all(|(l, _)| !l.contains("ssh")), "{rows:?}");
    let spray = rows.iter().find(|(l, _)| l.starts_with("spray")).unwrap();
    assert_eq!(spray.1, Some("intrusive"));
    let login = rows.iter().find(|(l, _)| l.starts_with("login")).unwrap();
    assert_eq!(login.1, Some("needs a credential"));
    // Chosen anyway (a disabled row explains): refused, nothing prepared.
    // QA-532: the short reason fits the 44-cell toast whole, never cut.
    for (label, want) in [("spray", "intrusive"), ("login", "needs a credential")] {
        api.clear();
        let n = row_index(m, label);
        let reqs = act(&mut t, &api, Action::Target(TargetCmd::BatchPick(n)));
        let toast = toasts(&reqs).join("");
        assert_eq!(toast, format!("Not batched · {want}"), "{toast}");
        assert!(crate::ui::width(&toast) + 2 <= 44, "{toast}");
        assert!(api.calls().is_empty(), "{label}: {:?}", api.calls());
    }
    // The core refuses an intrusive batch on its own too.
    let reg = registry();
    let def = reg.get("u.spray").unwrap();
    assert_eq!(
        BatchPlan::new(def, Vec::new()).unwrap_err(),
        hexe_core::actions::BatchRefusal::Intrusive
    );
}

// ---- the confirm ------------------------------------------------------------------------

#[test]
fn one_confirm_lists_the_targets_the_skips_and_one_sample_command() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    let (reqs, plan) = to_confirm(&mut t, &api, &scope);
    // Prepared on exactly the services shown that ffuf matches.
    assert!(api.calls().contains(&Call::BatchPrepare(
        FFUF.to_owned(),
        ids(&[10, 11, 20, 30, 31, 40, 41])
    )));
    assert_eq!(plan.runs().len(), 5);
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "Run ffuf: common paths on 5 services?");
    assert_eq!(
        d.message[1],
        "Targets: 192.0.2.10:80/tcp, 192.0.2.10:443/tcp, 192.0.2.20:8080/tcp, 192.0.2.30:80/tcp, 192.0.2.30:8000/tcp"
    );
    assert_eq!(
        d.message[2],
        "Skipped: 2 not in scope · a batch never overrides the scope"
    );
    assert!(d.message.contains(&batch::FIRST_RUN.to_owned()), "{d:?}");
    assert!(!d.destructive && d.review);
    // One exact command: the first target's.
    let code = d.code.as_ref().unwrap();
    assert_eq!(
        code.text,
        "/usr/bin/ffuf -u http://192.0.2.10/FUZZ -w /usr/share/seclists/common.txt -ac -t 40 -rate 100 -of json -o /tmp/hexe-job-XXXXXX/output -noninteractive",
    );
    assert!(
        code.after.iter().all(|a| !a.contains("E edits")),
        "{code:?}"
    );
    // First run: "don't ask again" is offered.
    assert_eq!(
        d.check.as_ref().map(|c| c.label.as_str()),
        Some(crate::tools::target::run::DONT_ASK_AGAIN)
    );
    // No: nothing queued.
    api.clear();
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with_checked(d.id, false, false, Some(&api), &mut cx);
    assert!(api.calls().is_empty());
    assert!(t.batch.progress().is_none());
}

#[test]
fn more_than_five_targets_say_how_many_more_and_a_trusted_action_has_no_review() {
    let api = Fake::default();
    let scope = lab_scope().include(ScopeRule::host("198.51.100.0/24").unwrap());
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(&mut t, &api, &scope);
    let n = row_index(pick_menu(&reqs), "ffuf: common paths");
    act(&mut t, &api, Action::Target(TargetCmd::BatchPick(n)));
    let untrusted = plan_for(&api, &scope, &TrustedActions::new());
    let s = untrusted.sample().unwrap();
    let mut trusted = TrustedActions::new();
    assert!(trusted.trust(s.action_id(), s.trust_key(), s.class()));
    let plan = plan_for(&api, &scope, &trusted);
    let reqs = prepared_reply(&mut t, &api, plan);
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "Run ffuf: common paths on 7 services?");
    assert!(d.message[1].ends_with(" +2 more"), "{}", d.message[1]);
    assert!(!d.message.iter().any(|m| m.starts_with("Skipped")));
    assert!(!d.message.contains(&batch::FIRST_RUN.to_owned()));
    assert!(d.check.is_none());
    assert_eq!(d.keys, "Enter runs all · Esc cancels");
}

#[test]
fn nothing_to_run_is_a_toast_not_a_confirm() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(&mut t, &api, &scope);
    let n = row_index(pick_menu(&reqs), "ffuf: common paths");
    act(&mut t, &api, Action::Target(TargetCmd::BatchPick(n)));
    // The scope changed meanwhile: every service out of it.
    let plan = plan_for(&api, &Scope::new(), &TrustedActions::new());
    let reqs = prepared_reply(&mut t, &api, plan);
    assert!(dialogs(&reqs).is_empty());
    assert_eq!(toasts(&reqs), ["Nothing to run · 7 not in scope"]);
}

// ---- running ----------------------------------------------------------------------------

/// Confirmed with the box ticked; returns the requests.
fn confirmed(t: &mut Target, api: &Fake, scope: &Scope) -> Vec<AppRequest> {
    t.services.set_text("name:http");
    let (reqs, _) = to_confirm(t, api, scope);
    let d = dialogs(&reqs)[0].clone();
    api.clear();
    answer(t, api, &d, true)
}

#[test]
fn confirmed_every_run_is_queued_the_title_counts_and_one_summary_toast_ends_it() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    let reqs = confirmed(&mut t, &api, &scope);
    let calls = api.calls();
    // "Don't ask again" ticked: trusted once, then five jobs.
    assert_eq!(calls[0], Call::ActionsTrust(FFUF.to_owned()));
    let submits: Vec<&Call> = calls
        .iter()
        .filter(|c| matches!(c, Call::JobsSubmit(..)))
        .collect();
    assert_eq!(submits.len(), 5);
    // The Jobs panel was told first, so no job's end is toasted alone.
    let quiet = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::QuietJobEnds(q) => Some(q.as_ref().clone()),
            _ => None,
        })
        .expect("the jobs are kept quiet");
    let JobQuiet::Begin {
        action_id, members, ..
    } = quiet
    else {
        panic!("{quiet:?}");
    };
    assert_eq!(action_id, FFUF);
    assert_eq!(members.len(), 5);
    assert_eq!(toasts(&reqs), ["Queued ffuf on 5 services · u shows them"]);
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 0/5"));

    // Job ids arrive with the submissions; one is refused.
    let first = api.next.get() - 4;
    for (k, r) in (first..first + 5).enumerate() {
        let result = if k == 4 {
            Err("the scope changed since you confirmed · run it again".to_owned())
        } else {
            Ok(JobsReply::Submitted(JobId(100 + i64::try_from(k).unwrap())))
        };
        let reqs = notice(&mut t, &api, EngineNotice::Jobs { request: r, result });
        if k == 4 {
            assert!(
                reqs.iter().any(|r| matches!(
                    r,
                    AppRequest::QuietJobEnds(q) if matches!(q.as_ref(), JobQuiet::Drop { .. })
                )),
                "{reqs:?}"
            );
        }
    }
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 1/5"));
    // Jobs end: progress, no toast until the last.
    let ends = [
        (100, 10, 1, JobState::Done, 200),
        (101, 11, 1, JobState::Done, 14),
        (102, 20, 2, JobState::Failed, 0),
    ];
    for (id, svc, h, state, n) in ends {
        let reqs = notice(
            &mut t,
            &api,
            EngineNotice::JobChanged(Box::new(job(id, svc, h, state, n))),
        );
        assert!(toasts(&reqs).is_empty(), "{reqs:?}");
    }
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 4/5"));
    // The title says so.
    let title = format!(
        "{} · {}",
        crate::tools::target::services::render::tree_title(&t.services),
        t.batch.progress().unwrap()
    );
    assert!(title.ends_with("· ffuf 4/5"), "{title}");
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::JobChanged(Box::new(job(103, 30, 3, JobState::Done, 0))),
    );
    assert_eq!(toasts(&reqs), ["ffuf · 214 URLs · 1 failed · 1 not queued"]);
    assert!(t.batch.progress().is_none());
}

#[test]
fn a_job_seen_before_its_reply_is_still_counted() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    confirmed(&mut t, &api, &scope);
    // Running (no reply yet): matched by action, service and time.
    notice(
        &mut t,
        &api,
        EngineNotice::JobChanged(Box::new(job(7, 10, 1, JobState::Running, 0))),
    );
    notice(
        &mut t,
        &api,
        EngineNotice::JobChanged(Box::new(job(7, 10, 1, JobState::Done, 3))),
    );
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 1/5"));
    // Another action's job on the same service is not ours.
    let mut other = job(8, 11, 1, JobState::Done, 1);
    other.action_id = "tls.sslscan".into();
    notice(&mut t, &api, EngineNotice::JobChanged(Box::new(other)));
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 1/5"));
}

#[test]
fn stop_cancels_the_rest_and_the_summary_says_stopped() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    confirmed(&mut t, &api, &scope);
    let first = api.next.get() - 4;
    // Three ids known; two submissions not answered yet.
    for k in 0..3u64 {
        notice(
            &mut t,
            &api,
            EngineNotice::Jobs {
                request: first + k,
                result: Ok(JobsReply::Submitted(JobId(200 + i64::try_from(k).unwrap()))),
            },
        );
    }
    notice(
        &mut t,
        &api,
        EngineNotice::JobChanged(Box::new(job(200, 10, 1, JobState::Done, 5))),
    );
    api.clear();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatchStop));
    assert_eq!(toasts(&reqs), ["Stopping ffuf · 4 jobs"]);
    assert_eq!(
        api.calls(),
        [Call::JobCancel(JobId(201)), Call::JobCancel(JobId(202))]
    );
    // A late id is cancelled as it arrives.
    api.clear();
    notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request: first + 3,
            result: Ok(JobsReply::Submitted(JobId(203))),
        },
    );
    assert_eq!(api.calls(), [Call::JobCancel(JobId(203))]);
    notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request: first + 4,
            result: Ok(JobsReply::Submitted(JobId(204))),
        },
    );
    let mut last = Vec::new();
    for (id, svc, h) in [(201, 11, 1), (202, 20, 2), (203, 30, 3), (204, 31, 3)] {
        last = notice(
            &mut t,
            &api,
            EngineNotice::JobChanged(Box::new(job(id, svc, h, JobState::Cancelled, 0))),
        );
    }
    assert_eq!(toasts(&last), ["ffuf stopped · 5 URLs · 4 cancelled"]);
    // Nothing runs any more.
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatchStop));
    assert_eq!(toasts(&reqs), ["No action runs on services"]);
}

/// QA-471: job notices were missed (`JobsResync`) after some of the
/// batch's jobs ended; the batch re-reads the job list, so it still ends
/// with its summary instead of staying `ffuf 2/5` and blocking every
/// later batch.
#[test]
fn qa471_missed_job_ends_are_read_back_after_a_resync() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    confirmed(&mut t, &api, &scope);
    let first = api.next.get() - 4;
    for k in 0..5u64 {
        notice(
            &mut t,
            &api,
            EngineNotice::Jobs {
                request: first + k,
                result: Ok(JobsReply::Submitted(JobId(300 + i64::try_from(k).unwrap()))),
            },
        );
    }
    notice(
        &mut t,
        &api,
        EngineNotice::JobChanged(Box::new(job(300, 10, 1, JobState::Done, 2))),
    );
    assert_eq!(t.batch.progress().as_deref(), Some("ffuf 1/5"));
    // The other four ended while the UI lagged: their notices are gone.
    api.clear();
    notice(&mut t, &api, EngineNotice::JobsResync);
    assert_eq!(api.calls(), [Call::JobsList]);
    let request = request_of(&api, |c| matches!(c, Call::JobsList));
    let list = vec![
        job(304, 31, 3, JobState::Done, 1),
        job(303, 30, 3, JobState::Failed, 0),
        job(302, 20, 2, JobState::Done, 4),
        job(301, 11, 1, JobState::Done, 0),
        job(300, 10, 1, JobState::Done, 2),
        // Someone else's job is ignored.
        JobSummary {
            action_id: "tls.sslscan".into(),
            ..job(299, 11, 1, JobState::Done, 9)
        },
    ];
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request,
            result: Ok(JobsReply::List(list)),
        },
    );
    assert_eq!(toasts(&reqs), ["ffuf · 7 URLs · 1 failed · u shows them"]);
    assert!(t.batch.progress().is_none());
    // A resync with no batch running asks nothing.
    api.clear();
    notice(&mut t, &api, EngineNotice::JobsResync);
    assert!(api.calls().is_empty());
}

#[test]
fn a_second_batch_waits_for_the_first() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    confirmed(&mut t, &api, &scope);
    api.clear();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(toasts(&reqs), ["ffuf runs on services · stop it first"]);
    assert!(api.calls().is_empty());
}

// ---- the Jobs panel -------------------------------------------------------------------------

#[test]
fn the_jobs_panel_keeps_a_batchs_job_ends_quiet() {
    use crate::tools::jobs::Jobs;
    let mut j = Jobs::default();
    let mut cx = cx_at(Instant::now());
    let since = SystemTime::now();
    let q = AppRequest::QuietJobEnds(Box::new(JobQuiet::Begin {
        batch: 1,
        action_id: FFUF.into(),
        members: vec![(HostId(1), ServiceId(10)), (HostId(2), ServiceId(20))],
        since,
    }));
    assert!(ToolView::receive(&mut j, &q, &mut cx));
    let toasted = |j: &mut Jobs, s: JobSummary| {
        let mut cx = cx_at(Instant::now());
        let mut running = s.clone();
        running.state = JobState::Running;
        j.notice(&EngineNotice::JobChanged(Box::new(running)), None, &mut cx);
        j.notice(&EngineNotice::JobChanged(Box::new(s)), None, &mut cx);
        !toasts(&cx.take_requests()).is_empty()
    };
    assert!(!toasted(&mut j, job(1, 10, 1, JobState::Done, 3)));
    // Not a member: told as usual.
    assert!(toasted(&mut j, job(2, 30, 3, JobState::Done, 3)));
    // A member that was never queued is dropped; the next run is told.
    ToolView::receive(
        &mut j,
        &AppRequest::QuietJobEnds(Box::new(JobQuiet::Drop {
            batch: 1,
            members: vec![(HostId(2), ServiceId(20))],
        })),
        &mut cx,
    );
    assert!(toasted(&mut j, job(3, 20, 2, JobState::Done, 3)));
    // Once claimed, a later run of the same service is told again.
    assert!(toasted(&mut j, job(4, 10, 1, JobState::Done, 3)));
}

// ---- the host menu -------------------------------------------------------------------------

fn select_host(t: &mut Target, id: i64) {
    let i = t
        .services
        .rows()
        .iter()
        .position(|r| r.key == SvcKey::Host(HostId(id)))
        .unwrap();
    t.services.select(i);
}

fn host_submenu(t: &Target) -> crate::menu::Submenu {
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    m.entries()
        .iter()
        .find_map(|e| match e {
            Entry::Submenu(s) if s.label == batch::HOST_SUBMENU => Some(s.clone()),
            _ => None,
        })
        .expect("the host submenu")
}

#[test]
fn the_host_menu_runs_on_its_http_services() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    select_host(&mut t, 1);
    assert_eq!(
        host_submenu(&t).disabled,
        Some(crate::tools::target::run::NO_ENGINE)
    );
    t.menu_refresh(Some(&api));
    // Its HTTP services only (not ssh).
    assert!(api.calls().contains(&Call::BatchChoices(ids(&[10, 11]))));
    assert_eq!(
        host_submenu(&t).disabled,
        Some(crate::tools::target::run::CHECKING)
    );
    choices_reply(&mut t, &api, &scope);
    let sub = host_submenu(&t);
    assert_eq!(sub.disabled, None);
    let menu = Menu::new(sub.entries.clone());
    let n = row_index(&menu, "ffuf: common paths · 2 services");
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::BatchHost(n)));
    assert_eq!(
        api.calls(),
        [Call::BatchPrepare(FFUF.to_owned(), ids(&[10, 11]))]
    );
    let plan = plan_for(&api, &scope, &TrustedActions::new());
    let reqs = prepared_reply(&mut t, &api, plan);
    assert_eq!(
        dialogs(&reqs)[0].title,
        "Run ffuf: common paths on 2 services?"
    );
}

#[test]
fn an_out_of_scope_host_shows_the_empty_state_and_a_host_without_http_says_so() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    select_host(&mut t, 4);
    t.menu_refresh(Some(&api));
    choices_reply(&mut t, &api, &scope);
    let sub = host_submenu(&t);
    assert!(sub
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::Item(_)))
        .all(|e| e.reason() == Some(batch::NOT_IN_SCOPE)));
    api.clear();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::BatchHost(0)));
    assert_eq!(toasts(&reqs), ["No in-scope HTTP service · u adds a host"]);
    assert!(api.calls().is_empty());
    // A host with no HTTP service: the submenu is disabled.
    let (mut hosts, mut svcs) = lab();
    hosts.push(host(5, "192.0.2.50"));
    svcs.push(service(50, 5, 22, "ssh"));
    t.services.set_data(hosts, svcs);
    select_host(&mut t, 5);
    assert_eq!(host_submenu(&t).disabled, Some(batch::NO_HTTP));
}

#[test]
fn the_palette_and_the_view_menu_offer_it() {
    assert!(TargetCmd::all().contains(&TargetCmd::ServicesBatch));
    assert!(TargetCmd::all().contains(&TargetCmd::ServicesBatchStop));
    assert!(!TargetCmd::all().contains(&TargetCmd::BatchPick(0)));
    assert_eq!(
        TargetCmd::ServicesBatch.meta(),
        (
            "target.services.run_on_matching",
            "Run action on matching services…",
            crate::action::Category::Target
        )
    );
    let api = Fake::default();
    let mut t = view(&api, lab_scope());
    t.services.set_text("no-such-host");
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert!(m
        .entries()
        .iter()
        .any(|e| e.label() == "Run action on matching services…"));
    // From the site map it switches to Services.
    t.view = View::SiteMap;
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    assert_eq!(t.view, View::Services);
}

// ---- the real app: snapshots ---------------------------------------------------------------

#[test]
fn snapshots_the_pick_menu_the_confirm_and_the_progress() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let scope = lab_scope();
        let mut t = view(&api, scope.clone());
        t.services.set_text("name:http");
        act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
        let reqs = choices_reply(&mut t, &api, &scope);
        let menu = pick_menu(&reqs).clone();
        let n = row_index(&menu, "ffuf: common paths");
        act(&mut t, &api, Action::Target(TargetCmd::BatchPick(n)));
        let plan = plan_for(&api, &scope, &TrustedActions::new());
        let reqs = prepared_reply(&mut t, &api, plan);
        let dialog = dialogs(&reqs)[0].clone();

        // The pick menu, as the app opens it.
        let mut app = classic_app_with(view(&Fake::default(), scope.clone()), w, h);
        app.settle();
        app.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(menu),
        )));
        // A notice (the engine's answer) opens it in the app, and every
        // notice redraws; a bare request does not.
        app.state.dirty = true;
        app.settle();
        let screen = app.screen();
        assert!(
            screen.contains("ffuf: common paths · 7 services"),
            "{screen}"
        );
        // UX §15.32 #2: the title says what it runs on.
        assert!(
            screen.contains(" Run on 7 shown · filter name:http "),
            "{screen}"
        );
        // #4: the count is never cut.
        assert!(!screen.contains("servic…"), "{screen}");
        assert_screen!(app, "target_l10_pick");
        app.keys("esc");

        // The confirm.
        app.request(AppRequest::Confirm(Box::new(dialog.clone())));
        let screen = app.screen();
        assert!(
            screen.contains("Run ffuf: common paths on 5 services?"),
            "{screen}"
        );
        assert_screen!(app, "target_l10_confirm");
        app.keys("esc");

        // Running: the title counts, the view menu offers Stop.
        answer(&mut t, &api, &dialog, false);
        let first = api.next.get() - 4;
        notice(
            &mut t,
            &api,
            EngineNotice::Jobs {
                request: first,
                result: Ok(JobsReply::Submitted(JobId(300))),
            },
        );
        for (id, svc, host) in [(300, 10, 1), (301, 11, 1), (302, 20, 2)] {
            notice(
                &mut t,
                &api,
                EngineNotice::JobChanged(Box::new(job(id, svc, host, JobState::Done, 1))),
            );
        }
        assert_eq!(t.batch.progress().as_deref(), Some("ffuf 3/5"));
        let mut app = classic_app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("ffuf 3/5"), "{screen}");
        // UX §15.32 #1 and #3: Stop leads the hints; the filter text stays
        // whole (the `clear` chip gives way first).
        let status = screen.lines().last().unwrap_or_default().to_owned();
        assert!(status.contains("Sh-S stop batch · / filter"), "{status}");
        assert!(screen.contains("Filter: name:http "), "{screen}");
        assert_screen!(app, "target_l10_running");
    }
}

// ---- L10 review fixes (UX §15.32, QA-473) ------------------------------------------------

#[test]
fn the_pick_title_names_the_count_and_the_filter() {
    assert_eq!(batch::pick_title(8, ""), "Run on 8 shown");
    assert_eq!(
        batch::pick_title(7, "name:http scope"),
        "Run on 7 shown · filter name:http scope"
    );
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    t.services.toggle_filter(ServiceToggle::InScope);
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(&mut t, &api, &scope);
    assert_eq!(
        pick_menu(&reqs).title.as_deref(),
        Some("Run on 5 shown · filter name:http scope")
    );
}

#[test]
fn pick_rows_cut_the_label_never_the_count() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    t.services.set_text("name:http");
    act(&mut t, &api, Action::Target(TargetCmd::ServicesBatch));
    let reqs = choices_reply(&mut t, &api, &scope);
    for e in pick_menu(&reqs).entries() {
        let Entry::Item(i) = e else { continue };
        assert!(i.label.ends_with(" services"), "{}", i.label);
        // The row fits the widest menu with its reason.
        let reason = e.reason().map_or(0, |r| r.chars().count() + 3);
        assert!(
            i.label.chars().count() + reason + 5 <= usize::from(crate::ui::menu::MAX_WIDTH),
            "{}",
            i.label
        );
    }
}

#[test]
fn while_a_batch_runs_every_services_menu_starts_with_stop() {
    let api = Fake::default();
    let scope = lab_scope();
    let mut t = view(&api, scope.clone());
    confirmed(&mut t, &api, &scope);
    let stop = |t: &Target| {
        let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
        m.entries().first().map(|e| e.label().to_owned())
    };
    select_host(&mut t, 2);
    assert_eq!(stop(&t).as_deref(), Some("Stop ffuf on services"));
    t.services.move_by(1);
    assert!(t.services.selection().1.is_some());
    assert_eq!(stop(&t).as_deref(), Some("Stop ffuf on services"));
    assert_eq!(t.hints()[0].verb, "stop batch");
    // The default key.
    assert_eq!(
        Action::from_id("target.services.stop_batch"),
        Some(Action::Target(TargetCmd::ServicesBatchStop))
    );
}

#[test]
fn qa473_the_jobs_panel_forgets_a_batch_once_it_ended() {
    use crate::tools::jobs::Jobs;
    let mut j = Jobs::default();
    let mut cx = cx_at(Instant::now());
    let begin = AppRequest::QuietJobEnds(Box::new(JobQuiet::Begin {
        batch: 9,
        action_id: FFUF.into(),
        members: vec![(HostId(1), ServiceId(10)), (HostId(2), ServiceId(20))],
        since: SystemTime::now(),
    }));
    ToolView::receive(&mut j, &begin, &mut cx);
    let end = AppRequest::QuietJobEnds(Box::new(JobQuiet::End { batch: 9 }));
    let toasted = |j: &mut Jobs, s: JobSummary| {
        let mut cx = cx_at(Instant::now());
        let mut running = s.clone();
        running.state = JobState::Running;
        j.notice(&EngineNotice::JobChanged(Box::new(running)), None, &mut cx);
        j.notice(&EngineNotice::JobChanged(Box::new(s)), None, &mut cx);
        !toasts(&cx.take_requests()).is_empty()
    };
    // Target hears the last end first and says End; the panel still
    // keeps that same end quiet, then forgets the batch.
    let mut running = job(1, 10, 1, JobState::Running, 0);
    j.notice(
        &EngineNotice::JobChanged(Box::new(running.clone())),
        None,
        &mut cx,
    );
    ToolView::receive(&mut j, &end, &mut cx);
    running.state = JobState::Done;
    let mut cx2 = cx_at(Instant::now());
    j.notice(&EngineNotice::JobChanged(Box::new(running)), None, &mut cx2);
    assert!(toasts(&cx2.take_requests()).is_empty());
    // The member whose end was missed is not kept quiet any more.
    assert!(toasted(&mut j, job(2, 20, 2, JobState::Done, 1)));
}
