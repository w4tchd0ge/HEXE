//! Orchestration-from-node (M9c, QA-1213): an Orchestrate pivot fires a
//! service action on a node through the **existing** Target › Services Run ▸
//! runner — the same prepare → scope-confirm → argv-review → job path, never a
//! second runner. These tests drive `Target::orchestrate_with` with a fake
//! `TargetApi` (no real tool ever runs) and assert the run goes through that
//! path, and that an out-of-scope target hits the scope-override confirm
//! before anything is queued.

use hexe_core::graph::OrchestrateTarget;
use hexe_core::tools::{AlwaysAllow, AlwaysConfirm};

use super::s3;
use super::*;

/// An Orchestrate target for action `id` on the Target's selected service.
fn target(t: &Target, id: &str, tool: &str) -> OrchestrateTarget {
    let (host, service) = s3::selected(t);
    OrchestrateTarget {
        action_id: id.to_owned(),
        tool: tool.to_owned(),
        label: id.to_owned(),
        host,
        service,
        class: hexe_core::actions::ActionClass::Active,
    }
}

#[test]
fn orchestrate_fires_the_matching_tool_through_the_run_path() {
    let api = Fake::default();
    let mut t = s3::fixture_on(&api, "443/tcp");
    let target = target(&t, "tls.sslscan", "sslscan");

    // Selecting the Orchestrate pivot: re-asks for the service's rows (the
    // verdicts are part of them), prepares nothing yet.
    let mut cx = cx_at(Instant::now());
    t.orchestrate_with(target, Some(&api), &mut cx);
    assert!(
        api.calls().iter().any(|c| matches!(c, Call::ActionsFor(_))),
        "the run asks for the service's rows first"
    );
    assert!(
        !api.calls()
            .iter()
            .any(|c| matches!(c, Call::ActionsPrepare(_))),
        "nothing is prepared before the rows arrive: {:?}",
        api.calls()
    );

    // The rows arrive: the matching row runs through the ordinary prepare path.
    s3::answer_rows(&mut t, &api, &AlwaysAllow);
    assert_eq!(
        api.calls().last(),
        Some(&Call::ActionsPrepare("tls.sslscan".into())),
        "the matching action is prepared"
    );

    // A trusted, in-scope prepared command is handed off as a job unchanged.
    let p = s3::prepared(&AlwaysAllow, true, "tls.sslscan", &t);
    s3::deliver_prepared(&mut t, &api, p);
    assert!(
        matches!(api.calls().last(), Some(Call::JobsSubmit(id, _)) if id == "tls.sslscan"),
        "the run is queued as a job: {:?}",
        api.calls()
    );
}

#[test]
fn orchestrate_out_of_scope_hits_the_scope_confirm_before_any_job() {
    let api = Fake::default();
    let mut t = s3::fixture_on(&api, "443/tcp");
    // u.spray is intrusive and out of scope under AlwaysConfirm.
    let target = target(&t, "u.spray", "nxc");

    let mut cx = cx_at(Instant::now());
    t.orchestrate_with(target, Some(&api), &mut cx);
    // The rows come back under a policy that puts the target out of scope.
    s3::answer_rows(&mut t, &api, &AlwaysConfirm);
    assert_eq!(
        api.calls().last(),
        Some(&Call::ActionsPrepare("u.spray".into()))
    );

    // The prepared command does NOT run: it raises the out-of-scope confirm,
    // and nothing is queued until the user overrides.
    let p = s3::prepared(&AlwaysConfirm, false, "u.spray", &t);
    let reqs = s3::deliver_prepared(&mut t, &api, p);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("expected one out-of-scope confirm: {reqs:?}");
    };
    assert!(
        d.title.starts_with("Out of scope · run "),
        "the scope gate is in the path: {}",
        d.title
    );
    assert!(
        !api.calls()
            .iter()
            .any(|c| matches!(c, Call::JobsSubmit(..))),
        "an out-of-scope orchestration run is not queued without the override: {:?}",
        api.calls()
    );
}

#[test]
fn orchestrate_for_a_cred_needing_action_asks_for_a_credential() {
    // QA-1372: an Orchestrate pivot carries no credential, so a cred-needing
    // action with none usable is answered with an actionable message (where to
    // set one, then retry) and prepares/queues nothing — rather than dropping
    // into the generic Run ▸ "needs credentials" dialog mid-pivot.
    use crate::engine::actions::ActionsReply;
    use hexe_core::actions::{ActionEntry, ActionRegistry, Availability};

    let api = Fake::default();
    let mut t = s3::fixture_on(&api, "443/tcp");
    let (h, s) = s3::selected(&t);
    // A cred-needing nxc login (`{creds.file}`), delivered with no credential.
    let reg = ActionRegistry::load(
        Some(concat!(
            "[[actions]]\nid = \"c.login\"\nlabel = \"nxc: login\"\ntool = \"nxc\"\n",
            "class = \"intrusive\"\nmatch = { any = true }\n",
            "args = [\"smb\", \"{ip}\", \"-p\", \"{creds.file}\"]\ncred_kinds = [\"password\"]\n",
        )),
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    let def = reg
        .actions()
        .iter()
        .find(|d| d.id == "c.login")
        .expect("c.login loads")
        .clone();
    assert!(def.needs_credential(), "the action needs a credential");
    let entry = ActionEntry {
        def,
        availability: Availability::Present {
            path: std::path::PathBuf::from("/usr/bin/nxc"),
            version: Some("nxc 1.0".into()),
        },
        blocked_reason: None,
        credentials: Vec::new(),
    };

    let mut cx = cx_at(Instant::now());
    t.orchestrate_with(target(&t, "c.login", "nxc"), Some(&api), &mut cx);
    let request = s3::last_id(&api, |c| matches!(c, Call::ActionsFor(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries: vec![entry],
                run: Box::default(),
            }),
        },
    );
    assert!(
        toasts(&reqs)
            .iter()
            .any(|m| m.contains("needs a credential")),
        "an actionable credential message is shown: {reqs:?}"
    );
    assert!(
        !api.calls()
            .iter()
            .any(|c| matches!(c, Call::ActionsPrepare(_) | Call::JobsSubmit(..))),
        "nothing is prepared or queued without a credential: {:?}",
        api.calls()
    );
}

#[test]
fn orchestrate_for_a_gone_action_says_so_and_runs_nothing() {
    let api = Fake::default();
    let mut t = s3::fixture_on(&api, "443/tcp");
    // An action id that does not match this service: it cannot run here.
    let target = target(&t, "no.such.action", "ghost");

    let mut cx = cx_at(Instant::now());
    t.orchestrate_with(target, Some(&api), &mut cx);
    let reqs = s3::answer_rows(&mut t, &api, &AlwaysAllow);
    assert!(
        toasts(&reqs)
            .iter()
            .any(|m| m.contains("no longer applies")),
        "an action that no longer applies is explained: {reqs:?}"
    );
    assert!(
        !api.calls()
            .iter()
            .any(|c| matches!(c, Call::ActionsPrepare(_) | Call::JobsSubmit(..))),
        "nothing is prepared or queued: {:?}",
        api.calls()
    );
}
