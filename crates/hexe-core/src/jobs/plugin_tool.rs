//! Plugin tools as jobs (PC10, design §6.12): a tool run is a job kind
//! that calls into the plugin on a worker thread instead of spawning a
//! process.
//!
//! [`PluginToolJob::start`] maps one explicit user-initiated run (rule 9:
//! nothing here ever starts a run by itself) to
//! [`PluginRegistry::run_tool`] on a worker thread, contained (rule 5).
//! Hexe mediates the input at the registry's single dispatch choke point
//! (decision 4): the `hosts` input is caged through the required scope
//! policy — only in-scope hosts reach the plugin — and the arguments are
//! validated against the tool's declared fields inside `run_tool`, which
//! also fills a missing non-required argument with its default. A request
//! defaults to `AlwaysConfirm`, so an unconfigured host set fails closed;
//! `AlwaysAllow` is an explicit trusted-automation/test choice only. The
//! output lines stream through the jobs redaction path
//! ([`redact_str`]) and the display cleaning into a bounded [`Scrollback`];
//! the findings become [`FindingDraft`]s (decision 6: drafts, never
//! stored, never filed into the Map — `JobImport::Filed` is for external
//! tools). No process is spawned, no shell is involved.
//!
//! The Jobs tab rows, the `Action` that starts a run and one run per
//! plugin at a time are the TUI follow-up; this module is the engine
//! surface they will call.

use std::sync::{Arc, Mutex, PoisonError};

use crate::findings::FindingDraft;
use crate::plugin::{PluginFinding, PluginRegistry, ToolArgs, ToolCallError, ToolInputData};
use crate::tools::term::strip_csi;
use crate::tools::{AlwaysConfirm, TargetPolicy};

use super::manager::JobsConfig;
use super::model::{redact_str, OutputLine, OutputPage, Redaction, Stream};
use super::scrollback::Scrollback;

/// What a user asked for: one run of one plugin tool.
#[derive(Debug, Clone)]
pub struct PluginToolRequest {
    /// The plugin that owns the tool.
    pub plugin_id: String,
    /// The tool's id within the plugin.
    pub tool_id: String,
    /// The contextual input hexe hands over (before the scope cage).
    pub input: ToolInputData,
    /// The arguments as the user gave them; `run_tool` validates them
    /// against the tool's declared fields.
    pub args: ToolArgs,
    /// Secrets to scrub from the output lines.
    pub redactions: Vec<Redaction>,
    /// The mandatory scope the `hosts` input is caged by (decision 4).
    /// The constructor uses `AlwaysConfirm`; replace it explicitly with a
    /// real policy, or `AlwaysAllow` only for trusted automation/tests.
    pub scope: Arc<dyn TargetPolicy>,
    /// Output lines kept in memory (the live pane's scrollback).
    pub scrollback_lines: usize,
}

impl PluginToolRequest {
    /// A run of `tool_id` of `plugin_id`: no input, no arguments, no
    /// redactions, the default scrollback, and a fail-closed `AlwaysConfirm`
    /// scope. No host is dispatched until a policy explicitly allows it.
    pub fn new(plugin_id: impl Into<String>, tool_id: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            tool_id: tool_id.into(),
            input: ToolInputData::default(),
            args: ToolArgs::new(),
            redactions: Vec::new(),
            scope: Arc::new(AlwaysConfirm),
            scrollback_lines: JobsConfig::default().scrollback_lines,
        }
    }
}

/// Why a plugin tool run was refused before it started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginToolError {
    /// No enabled plugin has this tool (unloaded, disabled or faulted).
    #[error("the tool is gone")]
    Gone,
}

/// What a finished run produced.
#[derive(Debug, Clone, Default)]
pub struct PluginToolOutcome {
    /// The plugin that owns the tool.
    pub plugin_id: String,
    /// The tool's id within the plugin.
    pub tool_id: String,
    /// The output lines, redacted, in order.
    pub lines: Vec<OutputLine>,
    /// The findings as drafts (the user's to promote; nothing is
    /// stored).
    pub drafts: Vec<FindingDraft>,
    /// Findings dropped because they did not fit the draft caps.
    pub dropped_findings: usize,
    /// Hosts the scope cage dropped from the input.
    pub dropped_hosts: Vec<String>,
    /// The run was refused before the plugin was called (bad arguments,
    /// no allowed host, or the tool went away meanwhile).
    pub refused: Option<String>,
    /// The contained panic's text, when the run faulted the plugin (the
    /// registry disabled it and recorded the fault); a hexe-side worker
    /// failure says so explicitly and disables nothing.
    pub fault: Option<String>,
}

/// A running or finished plugin tool run. Dropping it detaches the
/// worker; [`wait`](Self::wait) collects the outcome.
#[derive(Debug)]
pub struct PluginToolJob {
    plugin_id: String,
    tool_id: String,
    scrollback: Arc<Mutex<Scrollback>>,
    outcome: Arc<Mutex<Option<PluginToolOutcome>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl PluginToolJob {
    /// Starts the run on a worker thread and returns at once (rule 5).
    /// The tool must be registered and its plugin enabled now; the
    /// `hosts` input is caged through the request's scope policy before
    /// anything is dispatched.
    pub fn start(
        registry: &PluginRegistry,
        request: PluginToolRequest,
    ) -> Result<Self, PluginToolError> {
        let exists = registry.tools().iter().any(|t| {
            t.plugin_id == request.plugin_id && t.decl.id == request.tool_id && !t.faulted
        });
        if !exists {
            return Err(PluginToolError::Gone);
        }
        let scrollback = Arc::new(Mutex::new(Scrollback::new(request.scrollback_lines)));
        let outcome = Arc::new(Mutex::new(None));
        let registry = registry.clone();
        let plugin_id = request.plugin_id;
        let tool_id = request.tool_id;
        let input = request.input;
        let args = request.args;
        let redactions = request.redactions;
        let scope = request.scope;
        let worker_scrollback = Arc::clone(&scrollback);
        let worker_outcome = Arc::clone(&outcome);
        let worker_plugin = plugin_id.clone();
        let worker_tool = tool_id.clone();
        let worker = std::thread::spawn(move || {
            let collected = run_and_collect(
                &registry,
                &worker_plugin,
                &worker_tool,
                &input,
                &args,
                scope.as_ref(),
                &redactions,
                &worker_scrollback,
            );
            *worker_outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(collected);
        });
        Ok(Self {
            plugin_id,
            tool_id,
            scrollback,
            outcome,
            worker: Some(worker),
        })
    }

    /// The plugin that owns the tool.
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// The tool's id within the plugin.
    pub fn tool_id(&self) -> &str {
        &self.tool_id
    }

    /// The lines so far (redacted, bounded by the scrollback caps).
    pub fn output(&self) -> OutputPage {
        self.scrollback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .page(0)
    }

    /// Waits for the worker and returns what the run produced. The handle
    /// stays usable: [`output`](Self::output) still pages the scrollback.
    pub fn wait(&mut self) -> PluginToolOutcome {
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                // A panic in hexe's own collection code, not in the
                // plugin (the plugin call is contained inside
                // `run_tool`): say so, and disable nothing.
                let mut slot = self.outcome.lock().unwrap_or_else(PoisonError::into_inner);
                if slot.is_none() {
                    *slot = Some(PluginToolOutcome {
                        fault: Some(
                            "hexe: the tool worker panicked (not a plugin fault)".to_owned(),
                        ),
                        ..PluginToolOutcome::default()
                    });
                }
            }
        }
        self.outcome
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
    }
}

/// Runs the tool and collects what it produced into the scrollback and
/// the outcome. Runs on the job's worker thread.
#[allow(clippy::too_many_arguments)]
fn run_and_collect(
    registry: &PluginRegistry,
    plugin_id: &str,
    tool_id: &str,
    input: &ToolInputData,
    args: &ToolArgs,
    scope: &dyn TargetPolicy,
    redactions: &[Redaction],
    scrollback: &Arc<Mutex<Scrollback>>,
) -> PluginToolOutcome {
    let run = registry.run_tool_detailed(plugin_id, tool_id, input, args, scope);
    let mut outcome = PluginToolOutcome {
        plugin_id: plugin_id.to_owned(),
        tool_id: tool_id.to_owned(),
        dropped_hosts: run.dropped_hosts,
        ..PluginToolOutcome::default()
    };
    match run.result {
        Ok(output) => {
            for line in &output.lines {
                // The jobs redaction path first (it sees secrets split
                // by escape sequences too), then the display cleaning a
                // tool's output gets (L2): CSI sequences out, the escape
                // model shows what stays.
                let redacted = redact_str(line, redactions);
                let text = strip_csi(&redacted).into_owned();
                let line = scrollback
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Stream::Stdout, text);
                outcome.lines.push(line);
            }
            for finding in &output.findings {
                match draft_of(finding) {
                    Some(draft) => outcome.drafts.push(draft),
                    None => outcome.dropped_findings += 1,
                }
            }
        }
        Err(ToolCallError::ScopeDenied) => {
            outcome.refused = Some("no in-scope hosts remain".to_owned());
        }
        Err(ToolCallError::BadArg(reason)) => outcome.refused = Some(reason),
        Err(ToolCallError::Gone) => outcome.refused = Some("the tool is gone".to_owned()),
        Err(ToolCallError::Panicked(msg)) => outcome.fault = Some(msg),
    }
    outcome
}

/// A plugin finding as a draft: title, severity and detail carried
/// over, nothing stored (decision 6). `None` when the draft does not
/// fit the findings caps.
fn draft_of(finding: &PluginFinding) -> Option<FindingDraft> {
    let mut draft = FindingDraft::titled(finding.title.clone());
    draft.severity = finding.severity;
    draft.description = finding.detail.clone();
    draft.normalise().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::field::FieldValue;
    use crate::plugin::{
        Plugin, PluginHost, PluginMeta, Registrar, ToolDecl, ToolInput, ToolOutput, ToolProvider,
        API_VERSION,
    };
    use crate::tools::{AlwaysAllow, Decision};

    fn meta(id: &str) -> PluginMeta {
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }

    /// A native tool provider: what it declares, what it was asked.
    #[derive(Default)]
    struct Tools {
        ran: Mutex<Vec<(String, ToolInputData, ToolArgs)>>,
        panic: bool,
    }

    impl ToolProvider for Tools {
        fn tools(&self) -> Vec<ToolDecl> {
            vec![
                ToolDecl::new("permute", "Permute").input(ToolInput::Hosts),
                ToolDecl::new("echo", "Echo"),
            ]
        }

        fn run(&self, id: &str, input: &ToolInputData, args: &ToolArgs) -> ToolOutput {
            self.ran
                .lock()
                .unwrap()
                .push((id.to_owned(), input.clone(), args.clone()));
            assert!(!self.panic, "tool exploded");
            match id {
                "permute" => ToolOutput {
                    lines: input
                        .hosts
                        .iter()
                        .map(|h| format!("www.{h} hunter2"))
                        .collect(),
                    findings: vec![PluginFinding {
                        title: "Permuted".to_owned(),
                        severity: crate::findings::Severity::Low,
                        detail: "hosts permuted".to_owned(),
                        side: crate::plugin::FindingSide::Response,
                        span: None,
                    }],
                },
                _ => ToolOutput {
                    lines: vec!["ok".to_owned()],
                    findings: Vec::new(),
                },
            }
        }
    }

    struct ToolPlugin {
        id: String,
        provider: Arc<Tools>,
    }

    impl Plugin for ToolPlugin {
        fn meta(&self) -> PluginMeta {
            meta(&self.id)
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), crate::plugin::PluginError> {
            registrar.tool(self.provider.clone())
        }
    }

    fn host_with(provider: Arc<Tools>) -> (PluginRegistry, PluginHost) {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(Arc::new(ToolPlugin {
            id: "acme.tools".to_owned(),
            provider,
        }))
        .unwrap();
        (registry, host)
    }

    /// A scope that allows only `a.test`.
    #[derive(Debug)]
    struct OnlyA;

    impl TargetPolicy for OnlyA {
        fn check(&self, host: &str) -> Decision {
            if host == "a.test" {
                Decision::Allowed
            } else {
                Decision::Denied
            }
        }
    }

    #[test]
    fn a_run_streams_lines_through_redaction_into_scrollback_and_drafts() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider.clone());
        let mut request = PluginToolRequest::new("acme.tools", "permute");
        request.input.hosts = vec!["a.test".to_owned()];
        request.redactions = vec![Redaction {
            secret: "hunter2".to_owned(),
            label: "pw".to_owned(),
        }];
        request.scope = Arc::new(AlwaysAllow);
        let mut job = PluginToolJob::start(&registry, request).unwrap();
        assert_eq!(job.plugin_id(), "acme.tools");
        assert_eq!(job.tool_id(), "permute");
        let outcome = job.wait();
        assert_eq!(outcome.plugin_id, "acme.tools");
        assert!(outcome.refused.is_none());
        assert!(outcome.fault.is_none());
        assert!(outcome.dropped_hosts.is_empty());
        // The secret is scrubbed on the jobs redaction path.
        assert_eq!(outcome.lines.len(), 1);
        assert_eq!(outcome.lines[0].text, "www.a.test «cred:pw»");
        assert_eq!(outcome.lines[0].stream, Stream::Stdout);
        // The finding became a draft; nothing was stored.
        assert_eq!(outcome.drafts.len(), 1);
        assert_eq!(outcome.drafts[0].title, "Permuted");
        assert_eq!(outcome.drafts[0].description, "hosts permuted");
        assert_eq!(outcome.dropped_findings, 0);
        let ran = provider.ran.lock().unwrap();
        assert_eq!(ran.len(), 1);
        assert_eq!(ran[0].1.hosts, vec!["a.test".to_owned()]);
    }

    #[test]
    fn the_scope_cage_drops_hosts_the_policy_does_not_allow() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider.clone());
        let mut request = PluginToolRequest::new("acme.tools", "permute");
        request.input.hosts = vec!["a.test".to_owned(), "evil.test".to_owned()];
        request.scope = Arc::new(OnlyA);
        let outcome = PluginToolJob::start(&registry, request).unwrap().wait();
        assert_eq!(outcome.dropped_hosts, vec!["evil.test".to_owned()]);
        assert_eq!(outcome.lines.len(), 1);
        let ran = provider.ran.lock().unwrap();
        assert_eq!(ran[0].1.hosts, vec!["a.test".to_owned()]);
    }

    #[test]
    fn bad_arguments_are_refused_before_the_plugin_runs() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider.clone());
        let mut request = PluginToolRequest::new("acme.tools", "echo");
        request
            .args
            .insert("nope".to_owned(), FieldValue::Text("x".to_owned()));
        let outcome = PluginToolJob::start(&registry, request).unwrap().wait();
        assert!(outcome.refused.is_some(), "{outcome:?}");
        assert!(outcome.refused.unwrap().contains("unknown argument"));
        assert!(outcome.lines.is_empty());
        assert!(provider.ran.lock().unwrap().is_empty());
        assert!(!registry.is_disabled("acme.tools"));
    }

    #[test]
    fn a_panicking_tool_faults_the_run_and_disables_only_its_plugin() {
        let provider = Arc::new(Tools {
            panic: true,
            ..Tools::default()
        });
        let (registry, _host) = host_with(provider);
        let outcome = PluginToolJob::start(&registry, PluginToolRequest::new("acme.tools", "echo"))
            .unwrap()
            .wait();
        assert!(outcome.fault.is_some(), "{outcome:?}");
        assert!(outcome.fault.unwrap().contains("tool exploded"));
        assert!(registry.is_disabled("acme.tools"));
        // The tool is gone now.
        assert_eq!(
            PluginToolJob::start(&registry, PluginToolRequest::new("acme.tools", "echo"))
                .unwrap_err(),
            PluginToolError::Gone
        );
    }

    #[test]
    fn a_missing_tool_is_gone_at_start() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider);
        assert_eq!(
            PluginToolJob::start(&registry, PluginToolRequest::new("acme.tools", "nope"))
                .unwrap_err(),
            PluginToolError::Gone
        );
        assert_eq!(
            PluginToolJob::start(&registry, PluginToolRequest::new("other", "echo")).unwrap_err(),
            PluginToolError::Gone
        );
    }

    #[test]
    fn the_output_page_reads_the_scrollback_after_the_run() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider);
        let mut job =
            PluginToolJob::start(&registry, PluginToolRequest::new("acme.tools", "echo")).unwrap();
        let outcome = job.wait();
        assert_eq!(outcome.lines.len(), 1);
        // The page interface is the jobs one, over the same scrollback.
        let page = job.output();
        assert_eq!(page.total, 1);
        assert_eq!(page.lines.len(), 1);
        assert_eq!(page.lines[0].text, "ok");
        assert_eq!(page.lines[0].seq, outcome.lines[0].seq);
    }

    #[test]
    fn a_default_request_fails_closed_before_provider_dispatch() {
        let provider = Arc::new(Tools::default());
        let (registry, _host) = host_with(provider.clone());
        let mut request = PluginToolRequest::new("acme.tools", "permute");
        request.input.hosts = vec!["evil.test".to_owned()];
        // Deliberately do not replace request.scope: new() must not mean
        // "unscoped" or "allow everything".
        let outcome = PluginToolJob::start(&registry, request).unwrap().wait();
        assert_eq!(outcome.refused.as_deref(), Some("no in-scope hosts remain"));
        assert_eq!(outcome.dropped_hosts, ["evil.test".to_owned()]);
        assert!(outcome.lines.is_empty());
        assert!(provider.ran.lock().unwrap().is_empty());
        assert!(!registry.is_disabled("acme.tools"));
    }
}
