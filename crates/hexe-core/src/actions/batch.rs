//! One action on many services (L10): which actions may run as a batch,
//! the per-service preparations split into the runs and the skipped
//! services, and the approval of the runs.
//!
//! Every service of a batch is prepared exactly as a single run is
//! ([`super::prepare_with`]: validation, the edit rules, the scope gate on
//! the connected address and on names, retargeting arguments). A batch
//! asks once for all of them and offers no scope override, so a service
//! whose run would need one (out of scope, or arguments that point the
//! run elsewhere) is skipped and listed, never run. Intrusive actions and
//! actions that need a stored credential or put a secret in argv are
//! never batched ([`BatchRefusal`]).

use std::fmt;
use std::sync::Arc;

use super::def::{ActionClass, ActionDef};
use super::prepare::{
    prepare, Approval, ApprovalError, ApprovedAction, Availability, BlockReason, Blocked,
    PrepareEnv, PreparedAction,
};
use super::registry::ActionRegistry;
use crate::assets::{Host, HostId, Service, ServiceId};
use crate::tools::Decision;

/// Most services one batch runs on.
pub const MAX_BATCH: usize = 256;

/// Why an action is never run on many services at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchRefusal {
    /// Intrusive actions always ask, one service at a time.
    Intrusive,
    /// It needs a stored credential (picked per run).
    Credential,
    /// It puts a secret on the command line (warned per run).
    SecretInArgv,
    /// It sends the user's session from history (L11, QA-462): a secret,
    /// chosen and confirmed per run.
    Session,
}

impl BatchRefusal {
    /// The refusal for `def`, if it may not be batched.
    pub fn of(def: &ActionDef) -> Option<Self> {
        if def.class == ActionClass::Intrusive {
            Some(Self::Intrusive)
        } else if def.secret_in_argv {
            Some(Self::SecretInArgv)
        } else if def.needs_credential() {
            Some(Self::Credential)
        } else {
            None
        }
    }

    /// The refusal for a prepared run (defence in depth: the definition
    /// was checked already).
    fn of_prepared(p: &PreparedAction) -> Option<Self> {
        if p.class() == ActionClass::Intrusive {
            Some(Self::Intrusive)
        } else if p.secret_in_argv() {
            Some(Self::SecretInArgv)
        } else if p.credential().is_some() {
            Some(Self::Credential)
        } else if p.uses_session() {
            Some(Self::Session)
        } else {
            None
        }
    }

    /// The menu's short reason (at most 19 cells).
    pub fn short(self) -> &'static str {
        match self {
            Self::Intrusive => "intrusive",
            Self::Credential => "needs a credential",
            Self::SecretInArgv => "secret in argv",
            Self::Session => "carries a session",
        }
    }
}

impl fmt::Display for BatchRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Intrusive => {
                "intrusive actions are never run on many services · run it from one service"
            }
            Self::Credential => {
                "actions that need a credential run one service at a time · run it from one service"
            }
            Self::SecretInArgv => {
                "actions that put a secret on the command line run one service at a time"
            }
            Self::Session => "a run with your session runs one service at a time",
        })
    }
}

/// One action offered for a batch: it matches at least one service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchChoice {
    /// The action.
    pub def: Arc<ActionDef>,
    /// How many of the services it matches.
    pub matches: usize,
    /// Whether its tool is installed.
    pub availability: Availability,
    /// Why it is never batched, if it is not.
    pub refusal: Option<BatchRefusal>,
    /// A reason that blocks it on every service (tool missing, wordlist
    /// not usable), if one does.
    pub blocked: Option<BlockReason>,
}

/// The actions that match at least one of `services`, by class, then in
/// definition order (as a service's `Run ▸` rows), each with how many it
/// matches and why it cannot be batched, if it cannot.
pub fn batch_choices(
    registry: &ActionRegistry,
    services: &[(Host, Service)],
    env: &PrepareEnv,
) -> Vec<BatchChoice> {
    let mut out: Vec<BatchChoice> = Vec::new();
    let mut defs: Vec<&Arc<ActionDef>> = registry.actions().iter().collect();
    defs.sort_by_key(|d| d.class);
    for def in defs {
        let matching: Vec<&(Host, Service)> = services
            .iter()
            .filter(|(_, s)| def.matcher.matches(s))
            .collect();
        let Some((host, service)) = matching.first() else {
            continue;
        };
        let availability = env
            .tools
            .get(&def.tool)
            .cloned()
            .unwrap_or(Availability::Unknown);
        let refusal = BatchRefusal::of(def);
        // Only the reasons every service shares; the rest show per
        // service in the confirm.
        let blocked = match refusal {
            Some(_) => None,
            None => prepare(def, host, service, env)
                .err()
                .map(|b| b.reason)
                .filter(is_shared),
        };
        out.push(BatchChoice {
            def: Arc::clone(def),
            matches: matching.len(),
            availability,
            refusal,
            blocked,
        });
    }
    out
}

/// Whether `why` blocks an action on every service alike.
fn is_shared(why: &BlockReason) -> bool {
    matches!(
        why,
        BlockReason::ToolMissing { .. }
            | BlockReason::ToolUnchecked { .. }
            | BlockReason::WordlistMissing { .. }
            | BlockReason::WordlistInvalid { .. }
            | BlockReason::UnknownAction(_)
    )
}

/// One service's preparation for a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchItem {
    /// The host.
    pub host: HostId,
    /// The service.
    pub service: ServiceId,
    /// How the service is named when skipped (`192.0.2.10:80/tcp`).
    pub target: String,
    /// The vetted run, or why it is blocked.
    pub result: Result<PreparedAction, Blocked>,
}

impl BatchItem {
    /// `host`'s `service` prepared as `result`, named as the tools target
    /// it.
    pub fn new(host: &Host, service: &Service, result: Result<PreparedAction, Blocked>) -> Self {
        let target = match &result {
            Ok(p) => p.target_label().to_owned(),
            Err(_) => {
                let name = super::target_spelling(host).unwrap_or_else(|| "?".to_owned());
                format!("{name}:{}/{}", service.port, service.proto)
            }
        };
        Self {
            host: host.id,
            service: service.id,
            target,
            result,
        }
    }
}

/// Why a service of a batch does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipWhy {
    /// A target is out of scope or excluded (batches have no override).
    NotInScope,
    /// Arguments point the run elsewhere (it would need an override).
    Retargets,
    /// The run is blocked on this service.
    Blocked(BlockReason),
}

impl SkipWhy {
    /// The words after the count (`2 not in scope`).
    pub fn words(&self) -> String {
        match self {
            Self::NotInScope => "not in scope".to_owned(),
            Self::Retargets => "point elsewhere".to_owned(),
            Self::Blocked(BlockReason::NoAddress) => "no address".to_owned(),
            Self::Blocked(BlockReason::UnsafeValue { .. }) => "unsafe value".to_owned(),
            Self::Blocked(BlockReason::ScopeDenied { .. }) => "not in scope".to_owned(),
            Self::Blocked(_) => "blocked".to_owned(),
        }
    }
}

/// A service a batch skips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchSkip {
    /// The host.
    pub host: HostId,
    /// The service.
    pub service: ServiceId,
    /// How it is named.
    pub target: String,
    /// Why.
    pub why: SkipWhy,
}

/// A batch ready to confirm: the runs (each in scope, nothing to
/// override) and the services skipped, with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPlan {
    action_id: String,
    label: String,
    tool: String,
    runs: Vec<PreparedAction>,
    skipped: Vec<BatchSkip>,
}

impl BatchPlan {
    /// Splits `items` (each service of the batch, prepared for `def`) into
    /// runs and skips. Refused when `def` may not be batched, or when any
    /// run turns out intrusive or to use a credential.
    pub fn new(def: &ActionDef, items: Vec<BatchItem>) -> Result<Self, BatchRefusal> {
        if let Some(r) = BatchRefusal::of(def) {
            return Err(r);
        }
        let mut runs = Vec::new();
        let mut skipped = Vec::new();
        for item in items {
            let skip = |why| BatchSkip {
                host: item.host,
                service: item.service,
                target: item.target.clone(),
                why,
            };
            match item.result {
                Ok(p) => {
                    if let Some(r) = BatchRefusal::of_prepared(&p) {
                        return Err(r);
                    }
                    if p.scope().decision != Decision::Allowed {
                        skipped.push(skip(SkipWhy::NotInScope));
                    } else if !p.retargets().is_empty() {
                        skipped.push(skip(SkipWhy::Retargets));
                    } else {
                        runs.push(p);
                    }
                }
                Err(b) => {
                    let why = match b.reason {
                        BlockReason::ScopeDenied { .. } => SkipWhy::NotInScope,
                        other => SkipWhy::Blocked(other),
                    };
                    skipped.push(skip(why));
                }
            }
        }
        Ok(Self {
            action_id: def.id.clone(),
            label: def.label.clone(),
            tool: def.tool.clone(),
            runs,
            skipped,
        })
    }

    /// The action.
    pub fn action_id(&self) -> &str {
        &self.action_id
    }

    /// Its label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Its tool id.
    pub fn tool(&self) -> &str {
        &self.tool
    }

    /// The runs, in the order of the services.
    pub fn runs(&self) -> &[PreparedAction] {
        &self.runs
    }

    /// The services skipped, with why.
    pub fn skipped(&self) -> &[BatchSkip] {
        &self.skipped
    }

    /// The run whose command the confirm shows (the first).
    pub fn sample(&self) -> Option<&PreparedAction> {
        self.runs.first()
    }

    /// The skips counted by reason, in first-seen order (`[(2, "not in
    /// scope")]`).
    pub fn skip_counts(&self) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        for s in &self.skipped {
            let w = s.why.words();
            match out.iter_mut().find(|(_, x)| *x == w) {
                Some((n, _)) => *n += 1,
                None => out.push((1, w)),
            }
        }
        out
    }

    /// Whether the action is not trusted yet in this project (or its
    /// command was edited): the confirm shows the first-run review.
    pub fn first_run(&self) -> bool {
        self.runs
            .iter()
            .any(PreparedAction::needs_command_confirmation)
    }

    /// Whether the confirm may offer "don't ask again" (the first-run
    /// review, for an action that allows it).
    pub fn may_offer_dont_ask(&self) -> bool {
        self.first_run()
            && self
                .sample()
                .is_some_and(PreparedAction::may_offer_dont_ask)
    }

    /// The runs approved, the command confirmed once for all of them and
    /// no scope override (none of them needs one).
    pub fn approve(self) -> Result<Vec<ApprovedAction>, ApprovalError> {
        self.runs
            .into_iter()
            .map(|p| {
                p.approve(Approval {
                    command_confirmed: true,
                    scope_override: None,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeMap;
    use std::net::IpAddr;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use super::*;
    use crate::actions::{prepare_with, CredEnv, RunOptions, TrustedActions};
    use crate::assets::{Proto, Tunnel};
    use crate::scope::{Scope, ScopeRule};

    const USER: &str = r#"
[[actions]]
id = "u.web"
label = "web check"
tool = "true"
class = "active"
match = { service = ["http*"] }
args = ["{origin}"]

[[actions]]
id = "u.spray"
label = "spray"
tool = "true"
class = "intrusive"
match = { service = ["http*"] }
args = ["{ip}"]

[[actions]]
id = "u.creds"
label = "login"
tool = "true"
class = "active"
match = { service = ["http*"] }
args = ["{ip}", "-u", "{creds.user}"]

[[actions]]
id = "u.elsewhere"
label = "proxied"
tool = "ffuf"
class = "active"
match = { service = ["http*"] }
args = ["-u", "{scheme}://{ip}:{port}/FUZZ", "-x", "http://127.0.0.1:8080"]
output = "none"

[[actions]]
id = "u.ssh"
label = "ssh only"
tool = "true"
class = "passive"
match = { service = ["ssh"] }
args = ["{ip}"]
"#;

    fn host(id: i64, ip: &str) -> Host {
        Host {
            id: HostId(id),
            addresses: vec![ip.parse::<IpAddr>().unwrap()],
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

    fn service(id: i64, host: i64, name: &str, port: u16) -> Service {
        Service {
            source: None,
            id: ServiceId(id),
            host_id: HostId(host),
            proto: Proto::Tcp,
            port,
            state: "open".into(),
            name: Some(name.to_owned()),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel: (port == 443).then_some(Tunnel::Ssl),
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            seen_in_last_import: true,
        }
    }

    fn registry() -> ActionRegistry {
        ActionRegistry::load(Some(USER), &BTreeMap::new()).unwrap()
    }

    fn tools(reg: &ActionRegistry) -> BTreeMap<String, Availability> {
        reg.tools()
            .map(|t| {
                (
                    t.id.clone(),
                    Availability::Present {
                        path: PathBuf::from(format!("/opt/bin/{}", t.id)),
                        version: None,
                    },
                )
            })
            .collect()
    }

    fn pairs() -> Vec<(Host, Service)> {
        let a = host(1, "192.0.2.10");
        let b = host(2, "192.0.2.20");
        let c = host(3, "198.51.100.7");
        vec![
            (a.clone(), service(10, 1, "http", 80)),
            (a.clone(), service(11, 1, "http", 443)),
            (a, service(12, 1, "ssh", 22)),
            (b, service(20, 2, "http", 8080)),
            (c, service(30, 3, "http", 80)),
        ]
    }

    fn scope() -> Scope {
        Scope::new().include(ScopeRule::host("192.0.2.0/24").unwrap())
    }

    fn plan(id: &str, scope: &Scope, trusted: &TrustedActions) -> Result<BatchPlan, BatchRefusal> {
        let reg = registry();
        let tools = tools(&reg);
        let wordlists = BTreeMap::new();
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
        let def = reg.get(id).unwrap();
        let items = pairs()
            .iter()
            .filter(|(_, s)| def.matcher.matches(s))
            .map(|(h, s)| {
                BatchItem::new(h, s, prepare_with(def, h, s, &env, &RunOptions::default()))
            })
            .collect();
        BatchPlan::new(def, items)
    }

    #[test]
    fn choices_are_the_actions_that_match_one_service_with_their_counts_and_refusals() {
        let reg = registry();
        let tools = tools(&reg);
        let wordlists = BTreeMap::new();
        let problems = BTreeMap::new();
        let trusted = TrustedActions::new();
        let scope = scope();
        let env = PrepareEnv {
            policy: &scope,
            tools: &tools,
            wordlists: &wordlists,
            wordlist_problems: &problems,
            trusted: &trusted,
            creds: CredEnv::NONE,
            // Batches never carry a session (L11): refused in core.
            session: None,
        };
        let only_http: Vec<(Host, Service)> = pairs()
            .into_iter()
            .filter(|(_, s)| s.name.as_deref() == Some("http"))
            .collect();
        let choices = batch_choices(&reg, &only_http, &env);
        let ids: Vec<&str> = choices.iter().map(|c| c.def.id.as_str()).collect();
        assert!(ids.contains(&"u.web"));
        // ssh matches none of them: not offered.
        assert!(!ids.contains(&"u.ssh"));
        let web = choices.iter().find(|c| c.def.id == "u.web").unwrap();
        assert_eq!(web.matches, 4);
        assert_eq!(web.refusal, None);
        assert_eq!(web.blocked, None);
        let spray = choices.iter().find(|c| c.def.id == "u.spray").unwrap();
        assert_eq!(spray.refusal, Some(BatchRefusal::Intrusive));
        let creds = choices.iter().find(|c| c.def.id == "u.creds").unwrap();
        assert_eq!(creds.refusal, Some(BatchRefusal::Credential));
        // Intrusive last (by class), as in the Run ▸ rows.
        assert_eq!(ids.last(), Some(&"u.spray"));
    }

    #[test]
    fn a_missing_tool_blocks_the_choice() {
        let reg = registry();
        let mut tools = tools(&reg);
        tools.insert(
            "true".to_owned(),
            Availability::Missing {
                hint: "get it".to_owned(),
            },
        );
        let wordlists = BTreeMap::new();
        let problems = BTreeMap::new();
        let trusted = TrustedActions::new();
        let scope = scope();
        let env = PrepareEnv {
            policy: &scope,
            tools: &tools,
            wordlists: &wordlists,
            wordlist_problems: &problems,
            trusted: &trusted,
            creds: CredEnv::NONE,
            // Batches never carry a session (L11): refused in core.
            session: None,
        };
        let choices = batch_choices(&reg, &pairs(), &env);
        let web = choices.iter().find(|c| c.def.id == "u.web").unwrap();
        assert!(matches!(web.blocked, Some(BlockReason::ToolMissing { .. })));
    }

    #[test]
    fn out_of_scope_services_are_skipped_never_overridden() {
        let p = plan("u.web", &scope(), &TrustedActions::new()).unwrap();
        let runs: Vec<&str> = p.runs().iter().map(PreparedAction::target_label).collect();
        assert_eq!(
            runs,
            [
                "192.0.2.10:80/tcp",
                "192.0.2.10:443/tcp",
                "192.0.2.20:8080/tcp"
            ]
        );
        assert_eq!(p.skip_counts(), [(1, "not in scope".to_owned())]);
        assert_eq!(p.skipped()[0].target, "198.51.100.7:80/tcp");
        // An excluded one is skipped the same way.
        let excluded = scope().exclude(ScopeRule::host("192.0.2.20").unwrap());
        let p = plan("u.web", &excluded, &TrustedActions::new()).unwrap();
        assert_eq!(p.runs().len(), 2);
        assert_eq!(p.skip_counts(), [(2, "not in scope".to_owned())]);
        // Approved without any override.
        let approved = p.approve().unwrap();
        assert!(approved.iter().all(|a| a.scope_override().is_none()));
        assert_eq!(approved.len(), 2);
    }

    #[test]
    fn intrusive_and_credential_actions_are_refused() {
        let t = TrustedActions::new();
        assert_eq!(
            plan("u.spray", &scope(), &t).unwrap_err(),
            BatchRefusal::Intrusive
        );
        assert_eq!(
            plan("u.creds", &scope(), &t).unwrap_err(),
            BatchRefusal::Credential
        );
        assert!(BatchRefusal::Intrusive.to_string().contains("never"));
        assert!(BatchRefusal::Intrusive.short().len() <= 19);
        assert!(BatchRefusal::Credential.short().len() <= 19);
        assert!(BatchRefusal::SecretInArgv.short().len() <= 19);
    }

    #[test]
    fn retargeting_arguments_skip_every_service() {
        let p = plan("u.elsewhere", &scope(), &TrustedActions::new()).unwrap();
        assert!(p.runs().is_empty());
        assert_eq!(
            p.skip_counts(),
            [
                (3, "point elsewhere".to_owned()),
                (1, "not in scope".to_owned())
            ]
        );
    }

    #[test]
    fn the_first_run_review_follows_the_trust() {
        let p = plan("u.web", &scope(), &TrustedActions::new()).unwrap();
        assert!(p.first_run());
        assert!(p.may_offer_dont_ask());
        let mut t = TrustedActions::new();
        let s = p.sample().unwrap();
        assert!(t.trust(s.action_id(), s.trust_key(), s.class()));
        let p = plan("u.web", &scope(), &t).unwrap();
        assert!(!p.first_run());
        assert!(!p.may_offer_dont_ask());
    }

    /// QA-472: every run of a batch is re-checked on its own at submit: a
    /// host taken out of (or excluded from) scope after the confirm fails
    /// its recheck while the others pass; none carries an override.
    #[test]
    fn qa472_each_approved_run_is_rechecked_against_the_scope_at_submit() {
        let approved = plan("u.web", &scope(), &TrustedActions::new())
            .unwrap()
            .approve()
            .unwrap();
        assert_eq!(approved.len(), 3);
        let now = scope().exclude(ScopeRule::host("192.0.2.20").unwrap());
        let verdicts: Vec<(String, bool)> = approved
            .iter()
            .map(|a| {
                (
                    a.prepared().target_label().to_owned(),
                    a.recheck_scope(&now).is_ok(),
                )
            })
            .collect();
        assert_eq!(
            verdicts,
            [
                ("192.0.2.10:80/tcp".to_owned(), true),
                ("192.0.2.10:443/tcp".to_owned(), true),
                ("192.0.2.20:8080/tcp".to_owned(), false),
            ]
        );
        // The include rule removed altogether: nothing passes.
        assert!(approved
            .iter()
            .all(|a| a.recheck_scope(&Scope::new()).is_err()));
    }

    /// QA-472: a host-less include limited to a path or a port puts no
    /// host in tool scope (QA-310), so a batch skips every service; an
    /// excluded port is skipped too.
    #[test]
    fn qa472_path_only_includes_and_excluded_ports_skip_the_service() {
        for limit in ["path", "port"] {
            let mut r = ScopeRule::default();
            match limit {
                "path" => r.path = "/app".parse().unwrap(),
                _ => r.port = "80".parse().unwrap(),
            }
            let p = plan("u.web", &Scope::new().include(r), &TrustedActions::new()).unwrap();
            assert!(p.runs().is_empty(), "{limit}: {:?}", p.runs());
            assert_eq!(p.skip_counts(), [(4, "not in scope".to_owned())], "{limit}");
        }
        let port = ScopeRule {
            port: "8080".parse().unwrap(),
            ..ScopeRule::default()
        };
        let p = plan("u.web", &scope().exclude(port), &TrustedActions::new()).unwrap();
        let runs: Vec<&str> = p.runs().iter().map(PreparedAction::target_label).collect();
        assert!(!runs.contains(&"192.0.2.20:8080/tcp"), "{runs:?}");
        assert!(p
            .skipped()
            .iter()
            .any(|s| s.target == "192.0.2.20:8080/tcp" && s.why == SkipWhy::NotInScope));
    }

    /// QA-472: a host known only by a name in scope is skipped when the
    /// name resolves outside the scope (or to an excluded address), and
    /// runs when it resolves inside.
    #[test]
    fn qa472_a_name_resolving_elsewhere_is_skipped() {
        let reg = registry();
        let tools = tools(&reg);
        let (wordlists, problems) = (BTreeMap::new(), BTreeMap::new());
        let trusted = TrustedActions::new();
        let sc = Scope::new()
            .include(ScopeRule::host("app.example").unwrap())
            .include(ScopeRule::host("192.0.2.0/24").unwrap())
            .exclude(ScopeRule::host("192.0.2.66").unwrap());
        let env = PrepareEnv {
            policy: &sc,
            tools: &tools,
            wordlists: &wordlists,
            wordlist_problems: &problems,
            trusted: &trusted,
            creds: CredEnv::NONE,
            session: None,
        };
        let mut h = host(9, "192.0.2.1");
        h.addresses.clear();
        h.hostnames = vec![crate::assets::Hostname {
            name: "app.example".into(),
            source: crate::assets::HostnameSource::User,
            validated: true,
        }];
        let s = service(90, 9, "http", 80);
        let def = reg.get("u.web").unwrap();
        let item = |addr: &str| {
            let p = prepare_with(def, &h, &s, &env, &RunOptions::default()).unwrap();
            assert_eq!(p.unresolved_name(), Some("app.example"));
            let ip: IpAddr = addr.parse().unwrap();
            BatchItem::new(&h, &s, p.with_resolved(&[ip], &sc))
        };
        let p = BatchPlan::new(
            def,
            vec![item("198.51.100.7"), item("192.0.2.66"), item("192.0.2.5")],
        )
        .unwrap();
        assert_eq!(p.runs().len(), 1, "{:?}", p.skipped());
        assert_eq!(p.skip_counts(), [(2, "not in scope".to_owned())]);
    }
}
