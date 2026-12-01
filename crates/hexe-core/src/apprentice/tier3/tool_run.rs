//! Apprentice **Tier 3** — the worker's confined external-tool shell
//! (`docs/design/apprentice-tier3.md` §3 D-T3.2/D-T3.6, §7 AT11).
//!
//! The worker may run an external FOSS tool (nmap/ffuf/nxc/sslscan…) against an
//! in-scope service — but **only through HEXE's own confirmed S3/S4 job
//! runner**, never a second runner and never a raw shell. The worker names *an
//! action and a target*; HEXE builds and vets the argv itself. This module is
//! the pure, model-free heart of that gate: it decides whether a worker-chosen
//! action may run against a target and hands back an [`ApprovedAction`] the
//! engine submits as a job, or a typed [`ToolRunRefusal`].
//!
//! The three invariants, enforced here in code (not by any prompt), each with
//! its own unit test:
//!
//! 1. **In-scope targets only (QA-310 tool scope).** [`approve_in_scope`]
//!    approves with **no scope override**, so a target that is out of scope
//!    ([`ApprovalError::NeedsScopeOverride`]) or excluded
//!    ([`ApprovalError::Denied`], surfaced already as a prepare `Blocked`) can
//!    never be approved — no autonomy posture or `AllowAlways` rule can inject
//!    an override, because the worker's approval simply carries none.
//! 2. **Non-intrusive only (D-T3.6).** [`prepare_worker_tool_run`] refuses an
//!    [`ActionClass::Intrusive`] action before it prepares anything; an
//!    intrusive tool is never runnable by the worker, whatever the posture.
//! 3. **No argv injection (L5).** The worker never supplies a command line or
//!    an argument — it names an action id and a target only. HEXE builds the
//!    argv from the action definition and runs the ordinary
//!    [`ActionRegistry::prepare_with`], so the L5 edit denylist and the scope
//!    check apply exactly as for a Run ▸ menu run.
//!
//! DNS lives in the engine: [`prepare_worker_tool_run`] returns a
//! [`PreparedAction`] that may still carry an [`unresolved name`]; the engine
//! resolves it (bounded, off the UI thread) and calls
//! [`PreparedAction::with_resolved`] before [`approve_in_scope`], exactly as
//! `ActionsApi::prepare_with` does for the operator.
//!
//! [`unresolved name`]: PreparedAction::unresolved_name

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::actions::{
    ActionClass, ActionRegistry, ApprovalError, ApprovedAction, Availability, PrepareEnv,
    PreparedAction, RunOptions, TrustedActions,
};
use crate::actions::{Approval, CredEnv};
use crate::assets::{Host, Service};
use crate::tools::TargetPolicy;

/// Why a worker-chosen tool run was refused (model-free; each maps to a bounded
/// digest the worker reads). Never panics on any input.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolRunRefusal {
    /// No action with that id exists.
    #[error("no action `{0}` exists")]
    UnknownAction(String),
    /// The action does not apply to the named service (the M9c mapping did not
    /// match: wrong port/protocol/name).
    #[error("action `{0}` does not apply to that service")]
    NotApplicable(String),
    /// The action is intrusive; the worker may never run it (D-T3.6).
    #[error(
        "action `{0}` is intrusive and is never run autonomously; only the operator can run it"
    )]
    Intrusive(String),
    /// The target is out of scope (or excluded): refused before any process
    /// spawns, with no override possible (QA-310, scope dominance).
    #[error("the target is out of tool scope: {0}")]
    OutOfScope(String),
    /// The command could not be built or vetted (missing tool, L5 denylist,
    /// bad value, …): the prepare `Blocked` reason, verbatim.
    #[error("{0}")]
    Blocked(String),
}

impl ToolRunRefusal {
    /// A stable short tag for the activity log / tests.
    pub fn tag(&self) -> &'static str {
        match self {
            Self::UnknownAction(_) => "unknown_action",
            Self::NotApplicable(_) => "not_applicable",
            Self::Intrusive(_) => "intrusive",
            Self::OutOfScope(_) => "out_of_scope",
            Self::Blocked(_) => "blocked",
        }
    }
}

/// Builds and vets the argv for a worker-chosen tool run, **without** sending
/// anything or resolving any name (pure; no DNS, no spawn). Returns the
/// prepared action (which the engine resolves and then [`approve_in_scope`]s),
/// or a typed refusal.
///
/// Enforces invariants 2 (intrusive refusal) and 3 (no argv injection — the
/// argv is the definition's own, run through the ordinary prepare with the L5
/// edit denylist); invariant 1 (scope dominance) is sealed by
/// [`approve_in_scope`]. `tools` is the tool-availability map the caller probed;
/// an unavailable tool surfaces as a prepare `Blocked`.
pub fn prepare_worker_tool_run(
    registry: &ActionRegistry,
    scope: &dyn TargetPolicy,
    action: &str,
    host: &Host,
    service: &Service,
    tools: &BTreeMap<String, Availability>,
    wordlists: &BTreeMap<String, PathBuf>,
) -> Result<PreparedAction, ToolRunRefusal> {
    let def = registry
        .get(action)
        .ok_or_else(|| ToolRunRefusal::UnknownAction(action.to_owned()))?;
    // The M9c mapping (445 → nxc, 80/443 → ffuf/sslscan, …) is exactly
    // `def.matcher.matches(service)`: the worker may only run an action that
    // applies to the named service.
    if !def.matcher.matches(service) {
        return Err(ToolRunRefusal::NotApplicable(action.to_owned()));
    }
    // D-T3.6: an intrusive action is never runnable by the worker, whatever the
    // posture, so it is refused before anything is built.
    if def.class == ActionClass::Intrusive {
        return Err(ToolRunRefusal::Intrusive(action.to_owned()));
    }
    // The worker passes no command line and no argument: HEXE builds the argv
    // from the definition (`RunOptions::default()`, no edits), and the ordinary
    // prepare runs the L5 edit denylist and the scope check. Trusted is empty
    // and credentials are none: the worker never supplies either. The caller's
    // configured `[wordlists]` are passed so a wordlist-based action (ffuf) can
    // run; the worker never chooses the list — the definition's own is used.
    let no_problems: BTreeMap<String, &'static str> = BTreeMap::new();
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: scope,
        tools,
        wordlists,
        wordlist_problems: &no_problems,
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    registry
        .prepare_with(action, host, service, &env, &RunOptions::default())
        .map_err(|b| ToolRunRefusal::Blocked(b.reason.to_string()))
}

/// Approves a prepared worker tool run **with no scope override** — the seal on
/// invariant 1 (scope dominance). The worker's approval carries no override, so
/// an out-of-scope or excluded target cannot be approved regardless of the
/// autonomy posture or any `AllowAlways` rule (those live a layer above and can
/// only make an in-scope run skip the prompt; they never put an override here).
///
/// Pass a `prepared` whose [`unresolved name`] the engine has already resolved
/// (via [`PreparedAction::with_resolved`]); a still-unresolved name is approved
/// on its name-only verdict, exactly as the operator path does.
///
/// [`unresolved name`]: PreparedAction::unresolved_name
pub fn approve_in_scope(prepared: PreparedAction) -> Result<ApprovedAction, ToolRunRefusal> {
    let action = prepared.action_id().to_owned();
    prepared
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .map_err(|e| match e {
            ApprovalError::Denied => {
                ToolRunRefusal::OutOfScope(format!("a target of `{action}` is excluded from scope"))
            }
            ApprovalError::NeedsScopeOverride => {
                ToolRunRefusal::OutOfScope(format!("a target of `{action}` is out of scope"))
            }
            // The worker always confirms the command (the autonomy policy is the
            // confirm), so these cannot arise here; map them conservatively.
            ApprovalError::NeedsConfirmation | ApprovalError::ScopeChanged => {
                ToolRunRefusal::Blocked(e.to_string())
            }
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use std::time::SystemTime;

    use crate::assets::{HostId, Proto, ServiceId, Tunnel};
    use crate::scope::{Scope, ScopeRule};

    /// A host with one address and (optionally) a validated name.
    fn host(addr: &str) -> Host {
        Host {
            id: HostId(1),
            addresses: vec![addr.parse::<IpAddr>().unwrap()],
            mac: None,
            hostnames: Vec::new(),
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".into(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            notes: String::new(),
        }
    }

    fn service(name: &str, port: u16, tls: bool) -> Service {
        Service {
            source: None,
            id: ServiceId(7),
            host_id: HostId(1),
            proto: Proto::Tcp,
            port,
            state: "open".into(),
            name: Some(name.to_owned()),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel: tls.then_some(Tunnel::Ssl),
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            seen_in_last_import: true,
        }
    }

    /// Every built-in tool present on disk (so prepare does not block on a
    /// missing binary); the vet never runs them.
    fn present(reg: &ActionRegistry) -> BTreeMap<String, Availability> {
        reg.tools()
            .map(|t| {
                (
                    t.id.clone(),
                    Availability::Present {
                        path: PathBuf::from(format!("/opt/bin/{}", t.id)),
                        version: Some("1.0".into()),
                    },
                )
            })
            .collect()
    }

    /// Scope including one address.
    fn scope_with(addr: &str) -> Scope {
        let mut s = Scope::new();
        s.include.push(ScopeRule::host(addr).unwrap());
        s
    }

    static NO_WORDLISTS: BTreeMap<String, PathBuf> = BTreeMap::new();

    /// The id of a non-intrusive built-in action that applies to `service` and
    /// needs no wordlist (so prepare does not block on a `[wordlists]` entry).
    fn first_action_for(reg: &ActionRegistry, service: &Service) -> String {
        reg.matching(service)
            .into_iter()
            .find(|d| d.class != ActionClass::Intrusive && d.wordlist.is_none())
            .map(|d| d.id.clone())
            .expect("a non-intrusive, no-wordlist built-in action applies")
    }

    #[test]
    fn in_scope_tool_run_is_approved() {
        let reg = ActionRegistry::builtin().unwrap();
        let svc = service("https", 443, true);
        let id = first_action_for(&reg, &svc);
        let scope = scope_with("192.0.2.10");
        let prepared = prepare_worker_tool_run(
            &reg,
            &scope,
            &id,
            &host("192.0.2.10"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect("in-scope prepare");
        assert!(prepared.unresolved_name().is_none());
        approve_in_scope(prepared).expect("an in-scope run is approved");
    }

    #[test]
    fn out_of_scope_target_is_refused_before_spawn() {
        let reg = ActionRegistry::builtin().unwrap();
        let svc = service("https", 443, true);
        let id = first_action_for(&reg, &svc);
        // Scope covers a *different* address, so the target is out of scope.
        let scope = scope_with("192.0.2.10");
        let prepared = prepare_worker_tool_run(
            &reg,
            &scope,
            &id,
            &host("198.51.100.9"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect("prepare still builds the command");
        // The seal: approving with no override refuses the out-of-scope target.
        let refusal = approve_in_scope(prepared).expect_err("out of scope must refuse");
        assert_eq!(refusal.tag(), "out_of_scope", "{refusal}");
    }

    #[test]
    fn excluded_target_is_blocked_at_prepare() {
        let reg = ActionRegistry::builtin().unwrap();
        let svc = service("https", 443, true);
        let id = first_action_for(&reg, &svc);
        let mut scope = scope_with("198.51.100.9");
        scope.exclude.push(ScopeRule::host("198.51.100.9").unwrap());
        let refusal = prepare_worker_tool_run(
            &reg,
            &scope,
            &id,
            &host("198.51.100.9"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect_err("an excluded target is blocked");
        assert_eq!(refusal.tag(), "blocked", "{refusal}");
    }

    #[test]
    fn intrusive_action_is_never_runnable_by_the_worker() {
        // A user intrusive action (nxc password spray shape; no real secret).
        let toml = r#"
[[actions]]
id = "smb.spray"
label = "SMB password spray"
tool = "nxc"
class = "intrusive"
match = { port = [445] }
args = ["smb", "{host}"]
output = "nxc-text"
"#;
        let reg = ActionRegistry::load(Some(toml), &BTreeMap::new()).unwrap();
        let svc = service("microsoft-ds", 445, false);
        let scope = scope_with("192.0.2.10");
        let refusal = prepare_worker_tool_run(
            &reg,
            &scope,
            "smb.spray",
            &host("192.0.2.10"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect_err("an intrusive action is refused");
        assert_eq!(refusal.tag(), "intrusive", "{refusal}");
    }

    #[test]
    fn unknown_or_non_matching_action_is_refused() {
        let reg = ActionRegistry::builtin().unwrap();
        let svc = service("https", 443, true);
        let scope = scope_with("192.0.2.10");
        // Unknown id.
        let r = prepare_worker_tool_run(
            &reg,
            &scope,
            "no.such.action",
            &host("192.0.2.10"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect_err("unknown action");
        assert_eq!(r.tag(), "unknown_action", "{r}");
        // A 443 action does not apply to a port-22 service.
        let https_id = first_action_for(&reg, &svc);
        let ssh = service("ssh", 22, false);
        let r = prepare_worker_tool_run(
            &reg,
            &scope,
            &https_id,
            &host("192.0.2.10"),
            &ssh,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect_err("a 443 action does not apply to ssh");
        assert_eq!(r.tag(), "not_applicable", "{r}");
    }

    #[test]
    fn worker_cannot_inject_a_denylisted_argument() {
        // The worker supplies no argv at all: the vet's `RunOptions::default()`
        // carries no edited args, so the argv is the definition's own. There is
        // no channel for a denylisted option/path, which this asserts by
        // construction — the approved command is exactly the definition's.
        let reg = ActionRegistry::builtin().unwrap();
        let svc = service("https", 443, true);
        let id = first_action_for(&reg, &svc);
        let scope = scope_with("192.0.2.10");
        let prepared = prepare_worker_tool_run(
            &reg,
            &scope,
            &id,
            &host("192.0.2.10"),
            &svc,
            &present(&reg),
            &NO_WORDLISTS,
        )
        .expect("prepare");
        // Not edited: the run used the definition's own command, never a
        // worker-supplied one (so the L5 denylist has nothing to refuse, and a
        // worker cannot smuggle `-oN`/`@file`/a new path in).
        assert!(!prepared.edited(), "the worker never edits the command");
        let approved = approve_in_scope(prepared).expect("approve");
        // The redacted command names only the definition's tool and target.
        assert!(
            !approved.prepared().redacted_command().is_empty(),
            "a command was built from the definition"
        );
    }
}
