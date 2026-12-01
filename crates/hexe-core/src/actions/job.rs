//! The bridge from an approved action to the job queue (S4): one function,
//! [`ApprovedAction::job_request`].

use std::sync::Arc;

use super::def::OutputParser;
use super::prepare::ApprovedAction;
use crate::creds::Secret;
use crate::jobs::{
    JobMeta, JobRecorder, JobRequest, JobScope, JobSecret, JobSession, ScopeOverride,
};
use crate::tools::{Ffuf, Nmap, Nxc, Sslscan, Tool};

impl ApprovedAction {
    /// The job that runs this action: the vetted `CommandSpec` unchanged,
    /// with the action's id, version (its fingerprint's first 32 bits),
    /// label, target, the hosts it connects to (the scope-checked IP and
    /// hostname argument), its host and service, the scope verdict and any
    /// override (who, when), the parser for its output and its timeout.
    pub fn job_request(&self) -> JobRequest {
        let p = self.prepared();
        let scope = JobScope {
            // At least NeedsConfirmation when arguments retarget the run
            // (QA-153), as `jobs::vet` says for the same request.
            decision: p.run_decision(),
            overridden: self.scope_override().map(|o| {
                let at_us =
                    o.at.duration_since(std::time::SystemTime::UNIX_EPOCH)
                        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX));
                let reason = match (o.targets.is_empty(), p.retargets().is_empty()) {
                    (true, _) => {
                        "confirmed in the run dialog: its arguments point the run elsewhere"
                            .to_owned()
                    }
                    (false, true) => {
                        format!("confirmed in the run dialog for {}", o.targets.join(", "))
                    }
                    (false, false) => format!(
                        "confirmed in the run dialog for {}; its arguments point the run elsewhere",
                        o.targets.join(", ")
                    ),
                };
                ScopeOverride {
                    by: o.by.clone(),
                    at_us,
                    reason,
                }
            }),
        };
        let hosts = p.scope().targets.iter().map(|(t, _)| t.clone()).collect();
        let mut meta = JobMeta::new(p.action_id(), p.label(), p.target_label(), hosts, scope);
        meta.action_version = p
            .fingerprint()
            .get(..8)
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .unwrap_or(0);
        meta.host_id = Some(p.host_id());
        meta.service_id = Some(p.service_id());
        meta.timeout = Some(p.timeout());
        // L11b: live recording — the manager starts the private recorder
        // and points `-replay-proxy` at it.
        meta.recorder = p.recorder().map(|r| JobRecorder {
            arg: r.arg,
            generated: r.generated.clone(),
            scheme: r.scheme,
            host: r.host.clone(),
            port: r.port,
        });
        // User decision (S7): an nxc action runs with a private home even
        // when its binary has another name (`[tools.nxc] path`).
        meta.private_home = p.output() == OutputParser::NxcText;
        meta.parser = match p.output() {
            OutputParser::NmapXml => Some(Arc::new(Nmap) as Arc<dyn Tool>),
            OutputParser::FfufJson => Some(Arc::new(Ffuf) as Arc<dyn Tool>),
            OutputParser::SslscanXml => Some(Arc::new(Sslscan) as Arc<dyn Tool>),
            OutputParser::NxcText => Some(Arc::new(Nxc) as Arc<dyn Tool>),
            // Line parsers arrive with S8: raw only.
            _ => None,
        };
        JobRequest::new(p.spec().clone(), meta)
    }

    /// [`Self::job_request`] with the credential's `secret` (read from the
    /// keychain by the engine) attached: the job manager writes it to a
    /// 0600 file / env var / marked argument at spawn time, and every
    /// stored or shown form, output line and result is scrubbed of it and
    /// its encodings ([`crate::creds::scrub_list`]). Without a credential
    /// this is [`Self::job_request`].
    pub fn job_request_with_secret(&self, secret: Secret) -> JobRequest {
        self.job_request_with(Some(secret), None)
    }

    /// [`Self::job_request`] with what the engine read for it: the
    /// credential's `secret` (S6, see [`Self::job_request_with_secret`])
    /// and the session `request` (L11: the template built at submit from
    /// [`super::PreparedAction::session`], written by the job manager as
    /// a 0600 file; its credential values are added to the redactions,
    /// [`super::session_redactions`]). A run with a session but without
    /// its request is refused by the job manager.
    pub fn job_request_with(&self, secret: Option<Secret>, request: Option<Vec<u8>>) -> JobRequest {
        let mut req = self.job_request();
        if let (Some(s), Some(bytes)) = (self.prepared().session(), request) {
            req.meta
                .redactions
                .extend(super::session_redactions(&bytes));
            req.meta.session = Some(JobSession {
                request: zeroize::Zeroizing::new(bytes),
                file_arg: s.file_arg,
                generated: s.generated.clone(),
                shown: s.source.shown(),
            });
        }
        let (Some(c), Some(secret)) = (self.prepared().credential(), secret) else {
            return req;
        };
        req.meta.redactions.extend(crate::creds::scrub_list(
            &secret,
            &c.label,
            &c.username,
            &c.domain,
        ));
        req.meta.secrets.push(JobSecret {
            secret,
            label: c.label.clone(),
            file_args: c.file_args.clone(),
            argv_args: c.argv_args.clone(),
            env: c.env.clone(),
        });
        req
    }
}
