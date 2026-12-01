//! [`ActionRegistry`]: the built-in actions plus the user's, the tools they
//! run, and the per-service queries the UI makes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use super::def::{parse_actions, parse_actions_at, ActionConfigError, ActionDef, ActionOrigin};
use super::prepare::{
    prepare, prepare_with, Availability, BlockReason, Blocked, CredEnv, PrepareEnv, PreparedAction,
    RunOptions,
};
use crate::assets::{Host, Service};
use crate::creds::{CredKind, CredentialId, CredentialRef};
use crate::tools::{
    detect, CommandSpec, Discovery, Ffuf, GenericToolConfig, HostOs, Nmap, Subfinder, Tool,
    ToolError, ToolOptions, ToolResult, ToolTarget,
};

/// The built-in actions, compiled in.
pub const DEFAULT_ACTIONS_TOML: &str = include_str!("../../assets/actions.default.toml");

/// How long a version probe may take.
pub const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// What hexe knows about a tool an action runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ToolInfo {
    /// Tool id (as actions name it).
    pub id: String,
    /// Executable name or path.
    pub binary: String,
    /// Arguments that print its version.
    pub version_args: Vec<String>,
    /// Install hint for this OS.
    pub install_hint: String,
}

impl ToolInfo {
    /// What hexe knows about tool `id` on `os`: the built-in adapters'
    /// hints, a small table for the other built-in action tools, else the
    /// binary of the same name with a generic hint.
    pub fn known(id: &str, os: HostOs) -> Self {
        let adapter: Option<&dyn Tool> = match id {
            "nmap" => Some(&Nmap),
            "ffuf" => Some(&Ffuf),
            "subfinder" => Some(&Subfinder),
            _ => None,
        };
        if let Some(t) = adapter {
            return Self {
                id: id.to_owned(),
                binary: t.binary().to_owned(),
                version_args: t.version_args(),
                install_hint: t.install_hint(os),
            };
        }
        let (binary, version, hint) = match (id, os) {
            ("sslscan", HostOs::MacOs) => ("sslscan", "--version", "brew install sslscan"),
            ("sslscan", _) => (
                "sslscan",
                "--version",
                "sudo apt install sslscan  (or build from github.com/rbsec/sslscan)",
            ),
            ("nxc", _) => (
                "nxc",
                "--version",
                "pipx install git+https://github.com/Pennyw0rth/NetExec",
            ),
            ("swaks", HostOs::MacOs) => ("swaks", "--version", "brew install swaks"),
            ("swaks", _) => ("swaks", "--version", "sudo apt install swaks"),
            ("smtp-user-enum", _) => (
                "smtp-user-enum",
                "-h",
                "sudo apt install smtp-user-enum  (Kali; or pipx install smtp-user-enum)",
            ),
            _ => {
                return Self {
                    id: id.to_owned(),
                    binary: id.to_owned(),
                    version_args: vec!["--version".to_owned()],
                    install_hint: format!("install `{id}` and make sure it is on PATH"),
                }
            }
        };
        Self {
            id: id.to_owned(),
            binary: binary.to_owned(),
            version_args: vec![version.to_owned()],
            install_hint: hint.to_owned(),
        }
    }

    /// From a `[tools.<id>]` entry: its binary (a path is fine there),
    /// version arguments and install hint.
    pub fn from_generic(id: &str, c: &GenericToolConfig) -> Self {
        Self {
            id: id.to_owned(),
            binary: c.binary.clone(),
            version_args: c
                .version_args
                .clone()
                .unwrap_or_else(|| vec!["--version".to_owned()]),
            install_hint: c
                .install_hint
                .clone()
                .unwrap_or_else(|| format!("install `{}` and make sure it is on PATH", c.binary)),
        }
    }
}

/// [`ToolInfo`] as a [`Tool`], so presence detection is
/// [`crate::tools::detect`]. It only probes: commands come from
/// [`prepare`], never from [`Tool::command`].
#[derive(Debug, Clone)]
struct ProbeTool(ToolInfo);

impl Tool for ProbeTool {
    fn id(&self) -> &str {
        &self.0.id
    }
    fn display_name(&self) -> &str {
        &self.0.id
    }
    fn binary(&self) -> &str {
        &self.0.binary
    }
    fn install_hint(&self, _os: HostOs) -> String {
        self.0.install_hint.clone()
    }
    fn version_args(&self) -> Vec<String> {
        self.0.version_args.clone()
    }
    fn command(&self, _target: &ToolTarget, _opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        Err(ToolError::InvalidCommand(
            "action tools run through the action registry".into(),
        ))
    }
    fn parse(&self, _output: &[u8]) -> Result<ToolResult, ToolError> {
        Err(ToolError::parse(
            &self.0.id,
            "action output is parsed by the job runner",
        ))
    }
    fn into_discoveries(&self, _result: &ToolResult) -> Vec<Discovery> {
        Vec::new()
    }
}

/// One row of a service's "Run ▸" menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionEntry {
    /// The action.
    pub def: Arc<ActionDef>,
    /// Whether its tool is installed (and which version).
    pub availability: Availability,
    /// Why it cannot run on this service now (`None`: it can, possibly
    /// after confirmations).
    pub blocked_reason: Option<BlockReason>,
    /// For actions that need a credential (S6): the project's
    /// credentials to pick from, the ones hinted for this host first
    /// (at most [`MAX_CHOICES`]). Empty otherwise.
    pub credentials: Vec<CredChoice>,
}

/// Most credentials offered per `Run ▸` row.
pub const MAX_CHOICES: usize = 32;

/// One credential a run can use (the run dialog's pick list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredChoice {
    /// The credential.
    pub id: CredentialId,
    /// Its label.
    pub label: String,
    /// `user` / `DOMAIN\user`.
    pub who: String,
    /// Its kind.
    pub kind: CredKind,
    /// Whether one of its host hints names this host.
    pub for_host: bool,
    /// Why this action cannot run with it (`None`: it can).
    pub blocked_reason: Option<BlockReason>,
}

/// Every action hexe can offer, and the tools behind them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActionRegistry {
    actions: Vec<Arc<ActionDef>>,
    tools: BTreeMap<String, ToolInfo>,
}

impl ActionRegistry {
    /// The built-in actions alone.
    pub fn builtin() -> Result<Self, ActionConfigError> {
        Self::load(None, &BTreeMap::new())
    }

    /// The built-ins plus the `[[actions]]` of `user_config` (the whole
    /// `config.toml` text; other keys are ignored). Tools named by a
    /// `[tools.<id>]` entry use its binary, version arguments and hint.
    /// A user action may not reuse a built-in id. Errors carry the
    /// position in `user_config` (or in the built-in file, a build bug
    /// the tests catch).
    pub fn load(
        user_config: Option<&str>,
        generic: &BTreeMap<String, GenericToolConfig>,
    ) -> Result<Self, ActionConfigError> {
        let mut actions = parse_actions(DEFAULT_ACTIONS_TOML, ActionOrigin::Builtin)?;
        if let Some(text) = user_config {
            for (def, offset) in parse_actions_at(text, ActionOrigin::User)? {
                if actions.iter().any(|d| d.id == def.id) {
                    return Err(ActionConfigError::at(
                        text,
                        offset,
                        format!(
                            "action id `{}` is a built-in action; pick another id",
                            def.id
                        ),
                    ));
                }
                actions.push(def);
            }
        }
        let os = HostOs::current();
        let mut tools = BTreeMap::new();
        for def in &actions {
            tools
                .entry(def.tool.clone())
                .or_insert_with(|| match generic.get(&def.tool) {
                    Some(c) => ToolInfo::from_generic(&def.tool, c),
                    None => ToolInfo::known(&def.tool, os),
                });
        }
        // QA-2357: the Run a tool form's tools too (the built-ins and every
        // `[tools.<id>]`, offered there whether an action uses them or not),
        // so the startup probe knows which of them are installed. Only
        // availability is recorded: no action is added for them (S3).
        for id in ["nmap", "ffuf", "subfinder"] {
            tools
                .entry(id.to_owned())
                .or_insert_with(|| ToolInfo::known(id, os));
        }
        for (id, c) in generic {
            tools
                .entry(id.clone())
                .or_insert_with(|| ToolInfo::from_generic(id, c));
        }
        Ok(Self {
            actions: actions.into_iter().map(Arc::new).collect(),
            tools,
        })
    }

    /// Every action, built-ins first, in file order.
    pub fn actions(&self) -> &[Arc<ActionDef>] {
        &self.actions
    }

    /// The action `id`.
    pub fn get(&self, id: &str) -> Option<&Arc<ActionDef>> {
        self.actions.iter().find(|d| d.id == id)
    }

    /// The tool `id` (every tool an action names has one).
    pub fn tool(&self, id: &str) -> Option<&ToolInfo> {
        self.tools.get(id)
    }

    /// The tools the actions run.
    pub fn tools(&self) -> impl Iterator<Item = &ToolInfo> {
        self.tools.values()
    }

    /// The actions that apply to `service`, by class (passive, active,
    /// intrusive), then in definition order: built-ins in file order, then
    /// the user's `[[actions]]` in theirs (UX §15.17 #1: the order is the
    /// workflow, a label sort put `SMB …` above `host info`).
    pub fn matching(&self, service: &Service) -> Vec<&Arc<ActionDef>> {
        let mut out: Vec<&Arc<ActionDef>> = self
            .actions
            .iter()
            .filter(|d| d.matcher.matches(service))
            .collect();
        // Stable: definition order within a class.
        out.sort_by_key(|d| d.class);
        out
    }

    /// The tools the actions applying to `service` run.
    pub fn tools_for(&self, service: &Service) -> BTreeSet<String> {
        self.matching(service)
            .iter()
            .map(|d| d.tool.clone())
            .collect()
    }

    /// The menu rows for `service` on `host`: each matching action with its
    /// tool's availability and, if it cannot run, why.
    pub fn actions_for(
        &self,
        service: &Service,
        host: &Host,
        env: &PrepareEnv,
    ) -> Vec<ActionEntry> {
        self.matching(service)
            .into_iter()
            .map(|def| {
                let availability = env
                    .tools
                    .get(&def.tool)
                    .cloned()
                    .unwrap_or(Availability::Unknown);
                let credentials = if def.needs_credential() && env.creds.unavailable.is_none() {
                    choices(def, host, service, env)
                } else {
                    Vec::new()
                };
                // A row with credentials can run if any of them can; it
                // shows the first one's reason otherwise.
                let blocked_reason = if credentials.is_empty() {
                    prepare(def, host, service, env).err().map(|b| b.reason)
                } else if credentials.iter().any(|c| c.blocked_reason.is_none()) {
                    None
                } else {
                    credentials.first().and_then(|c| c.blocked_reason.clone())
                };
                ActionEntry {
                    def: Arc::clone(def),
                    availability,
                    blocked_reason,
                    credentials,
                }
            })
            .collect()
    }

    /// Prepares action `id` on `service` of `host` (see
    /// [`super::prepare()`]).
    pub fn prepare(
        &self,
        id: &str,
        host: &Host,
        service: &Service,
        env: &PrepareEnv,
    ) -> Result<PreparedAction, Blocked> {
        let def = self.get(id).ok_or_else(|| Blocked {
            action_id: id.to_owned(),
            reason: BlockReason::UnknownAction(id.to_owned()),
        })?;
        prepare(def, host, service, env)
    }

    /// [`Self::prepare`] with the user's choices for this run (see
    /// [`super::prepare_with()`]).
    pub fn prepare_with(
        &self,
        id: &str,
        host: &Host,
        service: &Service,
        env: &PrepareEnv,
        options: &RunOptions,
    ) -> Result<PreparedAction, Blocked> {
        let def = self.get(id).ok_or_else(|| Blocked {
            action_id: id.to_owned(),
            reason: BlockReason::UnknownAction(id.to_owned()),
        })?;
        prepare_with(def, host, service, env, options)
    }
}

/// The credentials `def` may run with on `host`, hinted ones first, each
/// checked with a prepare of its own.
fn choices(def: &ActionDef, host: &Host, service: &Service, env: &PrepareEnv) -> Vec<CredChoice> {
    // S7: only the kinds the action takes (`-p` vs `-H`).
    let mut refs: Vec<&CredentialRef> = env
        .creds
        .refs
        .iter()
        .filter(|r| def.accepts_kind(r.kind))
        .collect();
    refs.sort_by_key(|r| !r.matches_host(host));
    refs.into_iter()
        .take(MAX_CHOICES)
        .map(|r| {
            let picked = PrepareEnv {
                session: None,
                creds: CredEnv {
                    picked: Some(r.id),
                    ..env.creds
                },
                ..*env
            };
            CredChoice {
                id: r.id,
                label: r.label.clone(),
                who: r.who(),
                kind: r.kind,
                for_host: r.matches_host(host),
                blocked_reason: prepare(def, host, service, &picked).err().map(|b| b.reason),
            }
        })
        .collect()
}

/// Looks for each of `tools` off the async threads (PATH lookup on the
/// blocking pool, version probe bounded by `timeout`).
pub async fn detect_tools<'a>(
    tools: impl IntoIterator<Item = &'a ToolInfo>,
    timeout: Duration,
) -> BTreeMap<String, Availability> {
    let mut out = BTreeMap::new();
    for info in tools {
        let probe = ProbeTool(info.clone());
        out.insert(info.id.clone(), detect(&probe, timeout).await.into());
    }
    out
}
