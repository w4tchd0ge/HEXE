//! Browsing a share: the two commands that send traffic for the remote
//! tree, and the gate each passes.
//!
//! - **List one folder**: `nxc smb <ip> --port <p> … --share=<S>
//!   --dir=<path>`, parsed by [`NxcDir`] into one
//!   [`Listing`](super::Listing).
//! - **Download one file**: `nxc smb <ip> … --share=<S> --get-file
//!   \<path> download.bin`, written into the job's private directory and
//!   moved to the evidence folder by the job manager
//!   ([`super::evidence::collect`]).
//!
//! No recursive spidering exists here on purpose (user decision F9): one
//! press lists one folder.
//!
//! # The gate
//!
//! [`prepare`] validates every value, builds the exact argv and says what
//! the run [`Needs`]; nothing is spawned. In order:
//!
//! 1. **Scope**, always: an excluded host is refused; a host that is not
//!    in scope needs a per-run override every time, grant or not (the
//!    same rule as every other tool run).
//! 2. **The browse grant** ([`Grants`]): listing folders of one share of
//!    one host (its address and port) with one login is confirmed once;
//!    after that each listing
//!    of that share runs without asking, until the grant is dropped (the
//!    Map selects another host or closes; never persisted).
//! 3. A **download** is confirmed for every file, grant or not.
//!
//! [`Prepared::job_request`] refuses to produce a job when what the run
//! needs was not confirmed, so the UI can only ask, never skip. The job
//! manager re-checks scope at submit as for every job.
//!
//! # Hostile names
//!
//! Share and folder names came from the server. Each is one
//! [`valid_segment`]; the share and the path are passed as single argv
//! elements (`--share=<S>`, `--dir=<path>`), so a folder called
//! `--put-file` is a value, never an option; the file of a download
//! starts with `\`. There is no shell. Names holding one of HEXE's own
//! argv placeholders are refused.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::evidence::evidence_rel;
use super::model::{valid_root, valid_segment, Downloaded, RootKind, MAX_DEPTH, MAX_NAME};
use super::source::{SourceRegistry, SourceReq};
use crate::assets::{validate, Host, HostId, Service};
use crate::creds::{CredentialId, CredentialRef, Secret};
use crate::jobs::{JobCollect, JobMeta, JobRequest, JobScope, JobSecret, ScopeOverride};
use crate::scope::check_tool_target;
use crate::tools::{Decision, TargetPolicy, ToolTarget};

/// The action id of a folder listing job.
pub const DIR_ACTION: &str = "smb.nxc.dir";
/// The action id of a download job.
pub const GET_ACTION: &str = "smb.nxc.get";

/// Whether `action_id` names a browse listing or download job (of any
/// protocol: `smb.nxc.dir`, `nfs.nxc.get`, …). Such a job is never
/// re-runnable from its stored command: the command knows nothing of the
/// evidence step, the private directory or the parser, so re-running it
/// would fetch a file and drop it (QA-RT9). A job stored by an older
/// version carries a command but is still recognised here.
pub fn is_browse_action(action_id: &str) -> bool {
    action_id.ends_with(".nxc.dir") || action_id.ends_with(".nxc.get")
}
/// The name nxc writes a download to, inside the job's private directory.
pub const DOWNLOAD_NAME: &str = "download.bin";
/// Longest `--dir` / `--get-file` path, in bytes.
pub const MAX_PATH: usize = 4096;
/// Longest path a download is kept under, in bytes (the system's limit is
/// 4096; a copy's number and `.incomplete` need room).
pub const MAX_EVIDENCE_PATH: usize = 4000;
/// How long one listing may take.
pub const LIST_TIMEOUT: Duration = Duration::from_secs(120);
/// How long one download may take.
pub const GET_TIMEOUT: Duration = Duration::from_secs(1800);

/// Who to browse as.
#[derive(Debug, Clone, Copy)]
pub enum Account<'a> {
    /// A null session (`-u '' -p ''`).
    Null,
    /// The guest account (`-u guest -p ''`).
    Guest,
    /// An anonymous login (FTP; `-u anonymous -p ''`).
    Anonymous,
    /// A stored credential (a password or an NTLM hash).
    Credential(&'a CredentialRef),
}

/// A login, exactly: what a grant is for. Unlike [`Account::identity`]
/// it tells the guest account from a stored credential named `guest`, and
/// two credentials of one user apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Login {
    /// A null session.
    Null,
    /// The guest account.
    Guest,
    /// An anonymous login.
    Anonymous,
    /// This stored credential, by its id and by the user and domain it
    /// had when the grant was made: an edited credential keeps its id, and
    /// is confirmed again (RT15).
    Credential {
        /// The credential's id.
        id: CredentialId,
        /// Its user name when the grant was made, exactly: an FTP server
        /// tells `Svc` from `svc`.
        user: String,
        /// Its domain when the grant was made, exactly.
        domain: String,
    },
}

/// One root at one endpoint: what a grant covers, as the confirmation
/// names it (the address and the port, not only the host's row).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    /// The host.
    pub host: HostId,
    /// The address the run connects to.
    pub address: IpAddr,
    /// The service's port.
    pub port: u16,
    /// The kind of root.
    pub kind: RootKind,
    /// The root's name.
    pub root: String,
}

impl Place {
    /// The place with its name as this kind of tree compares names.
    fn key(&self) -> Self {
        Self {
            root: self.kind.fold(&self.root),
            ..self.clone()
        }
    }
}

impl Account<'_> {
    /// The login this account is.
    pub fn login(&self) -> Login {
        match self {
            Self::Null => Login::Null,
            Self::Guest => Login::Guest,
            Self::Anonymous => Login::Anonymous,
            Self::Credential(c) => Login::Credential {
                id: c.id,
                user: c.username.clone(),
                domain: c.domain.clone(),
            },
        }
    }

    /// The account as a key (`null`, `guest`, `domain\user` lower-cased),
    /// the form [`crate::assets::SmbLogin::identity`] uses.
    pub fn identity(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Guest => "guest".to_owned(),
            Self::Anonymous => "anonymous".to_owned(),
            Self::Credential(c) if c.domain.is_empty() => c.username.to_lowercase(),
            Self::Credential(c) => {
                format!("{}\\{}", c.domain.to_lowercase(), c.username.to_lowercase())
            }
        }
    }
}

/// What to do on the share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// List one folder (segments from the share's top; empty: the top).
    List {
        /// The folder.
        dir: Vec<String>,
    },
    /// Download one file.
    Get {
        /// The file, as segments from the share's top.
        path: Vec<String>,
        /// The project's evidence folder.
        evidence_root: PathBuf,
        /// The largest file kept.
        max_bytes: u64,
        /// Its size as the listing said, if it did.
        size: Option<u64>,
    },
}

/// One browse request.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// The host.
    pub host: &'a Host,
    /// Its service (SMB, NFS or FTP).
    pub service: &'a Service,
    /// The kind of root: which [source](super::source) runs it.
    pub kind: RootKind,
    /// The root's name (the share, export or ftp root).
    pub share: &'a str,
    /// Who to log in as.
    pub account: Account<'a>,
    /// List or download.
    pub what: What,
}

/// What [`prepare`] needs besides the request.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    /// The project's scope.
    pub policy: &'a dyn TargetPolicy,
    /// The resolved nxc binary.
    pub program: &'a Path,
    /// The session's browse grants.
    pub grants: &'a Grants,
    /// The registered sources (one per [`RootKind`]).
    pub sources: &'a SourceRegistry,
}

/// Why a browse request cannot run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The service is not on the host.
    #[error("the service is not on this host")]
    ServiceNotOnHost,
    /// The host has no address to connect to.
    #[error("the host has no address")]
    NoAddress,
    /// No source is registered for the root's kind.
    #[error("this kind of tree cannot be browsed")]
    NoSource,
    /// The share's name cannot be passed to the tool.
    #[error("the share name cannot be used: {0}")]
    BadShare(&'static str),
    /// A folder or file name cannot be passed to the tool.
    #[error("the path cannot be used: {0}")]
    BadPath(&'static str),
    /// The credential cannot be used.
    #[error("the credential cannot be used: {0}")]
    Credential(&'static str),
    /// The scope excludes the host.
    #[error("{target} is excluded by the scope")]
    ScopeDenied {
        /// The address.
        target: String,
    },
    /// The run needs a confirmation it did not get.
    #[error("not confirmed")]
    NotConfirmed(Needs),
}

/// What must happen before a prepared run may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// Nothing: a listing covered by a grant, in scope.
    Nothing,
    /// The user confirms (the first listing on a share, every download).
    Confirm,
    /// The user confirms a run against a host that is not in scope.
    ScopeOverride,
}

/// The session's browse grants: which login may list folders of which
/// root without asking again. In memory only, never persisted, never
/// reachable through the tree's agent surface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grants {
    by_place: HashMap<Place, Login>,
    /// Moves whenever grants are dropped, so a run confirmed before that
    /// cannot bring its grant back after it (RT6).
    dropped: u64,
}

impl Grants {
    /// Lets `login` list folders of `place` without asking (replacing
    /// another login's grant on it). Names compare as the kind does: an
    /// SMB share case-folded, an export or an FTP root exactly.
    pub fn grant(&mut self, place: &Place, login: Login) {
        self.by_place.insert(place.key(), login);
    }

    /// Whether a grant covers `login` at `place`.
    pub fn covers(&self, place: &Place, login: &Login) -> bool {
        self.login(place).as_ref() == Some(login)
    }

    /// The login granted at `place`, if any.
    pub fn login(&self, place: &Place) -> Option<Login> {
        self.by_place.get(&place.key()).cloned()
    }

    /// Drops every grant except those on `host`: the Map's selection
    /// moved to `host`.
    pub fn keep_only(&mut self, host: HostId) {
        self.by_place.retain(|p, _| p.host == host);
        self.dropped = self.dropped.wrapping_add(1);
    }

    /// Drops every grant (the Map closed, the project closed, the scope
    /// or a credential changed).
    pub fn clear(&mut self) {
        self.by_place.clear();
        self.dropped = self.dropped.wrapping_add(1);
    }

    /// No grant is held.
    pub fn is_empty(&self) -> bool {
        self.by_place.is_empty()
    }

    /// Takes over what `after` holds, unless grants were dropped here
    /// since `after` was copied from this.
    pub fn adopt(&mut self, after: Self) {
        if after.dropped == self.dropped {
            self.by_place.extend(after.by_place);
        }
    }
}

/// A browse run that passed every check but its confirmation.
#[derive(Debug, Clone)]
pub struct Prepared {
    request: JobRequest,
    needs: Needs,
    place: Place,
    login: Login,
    identity: String,
    list: bool,
    cred: Option<CredUse>,
    notices: Vec<String>,
}

#[derive(Debug, Clone)]
struct CredUse {
    id: CredentialId,
    label: String,
    username: String,
    domain: String,
    file_arg: usize,
}

/// How the user answered what a run [`Needs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmed {
    /// Not asked, or declined.
    No,
    /// Confirmed in the dialog just now.
    Yes,
}

impl Prepared {
    /// What must happen before it may run.
    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// Plain lines the confirm shows with the command: what the source
    /// wants the user to know before this run is sent (an FTP login is
    /// not encrypted; what else nxc does on an NFS call).
    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    /// The same run with one more plain line in its confirm.
    #[must_use]
    pub fn with_notice(mut self, line: impl Into<String>) -> Self {
        self.notices.push(line.into());
        self
    }

    /// The kind of root the run is on.
    pub fn kind(&self) -> RootKind {
        self.place.kind
    }

    /// What the run's grant covers.
    pub fn place(&self) -> &Place {
        &self.place
    }

    /// The login the run uses.
    pub fn login(&self) -> Login {
        self.login.clone()
    }

    /// The exact command, as the confirm shows it (the secret as
    /// `«cred:<label>»`).
    pub fn display_command(&self) -> String {
        let mut spec = self.request.spec.clone();
        if let Some(c) = &self.cred {
            if let Some(arg) = spec.args.get_mut(c.file_arg) {
                *arg = format!("«cred:{}»", c.label);
            }
        }
        spec.to_string()
    }

    /// The account, as a key.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// The share.
    pub fn share(&self) -> &str {
        &self.place.root
    }

    /// The host.
    pub fn host(&self) -> HostId {
        self.place.host
    }

    /// The address the run connects to.
    pub fn address(&self) -> IpAddr {
        self.place.address
    }

    /// Whether the run uses a stored credential (its secret must be read
    /// from the keychain and handed to [`Self::job_request`]).
    pub fn uses_credential(&self) -> bool {
        self.cred.is_some()
    }

    /// The stored credential the run logs in with, if any.
    pub fn credential(&self) -> Option<CredentialId> {
        self.cred.as_ref().map(|c| c.id)
    }

    /// Whether it lists a folder (else it downloads a file).
    pub fn is_listing(&self) -> bool {
        self.list
    }

    /// The job, once what the run needs is `confirmed`. A confirmed
    /// listing also records the grant in `grants`, so the next folder of
    /// the share does not ask. `secret` is the credential's, read by the
    /// engine after the confirmation.
    pub fn job_request(
        mut self,
        confirmed: Confirmed,
        secret: Option<Secret>,
        grants: &mut Grants,
    ) -> Result<JobRequest, Refusal> {
        if self.needs != Needs::Nothing && confirmed != Confirmed::Yes {
            return Err(Refusal::NotConfirmed(self.needs));
        }
        match self.needs {
            // The grant that made the question unnecessary must still be
            // there: it may have been dropped since this was prepared.
            Needs::Nothing if !grants.covers(&self.place, &self.login) => {
                return Err(Refusal::NotConfirmed(Needs::Confirm));
            }
            Needs::Nothing => {}
            Needs::Confirm => {
                if self.list {
                    grants.grant(&self.place, self.login.clone());
                }
            }
            Needs::ScopeOverride => {
                // Out of scope: confirmed for this run only, never granted.
                self.request.meta.scope.overridden = Some(ScopeOverride::now(format!(
                    "confirmed in the Map for {}",
                    self.place.address
                )));
            }
        }
        if let Some(c) = &self.cred {
            let Some(secret) = secret else {
                return Err(Refusal::Credential("its secret could not be read"));
            };
            self.request
                .meta
                .redactions
                .extend(crate::creds::scrub_list(
                    &secret,
                    &c.label,
                    &c.username,
                    &c.domain,
                ));
            self.request.meta.secrets.push(JobSecret {
                secret,
                label: c.label.clone(),
                file_args: vec![c.file_arg],
                argv_args: Vec::new(),
                env: None,
            });
        }
        Ok(self.request)
    }
}

/// HEXE's own argv placeholders: a name holding one is refused, because
/// the job manager would substitute it.
const PLACEHOLDERS: [&str; 4] = ["{output_file}", "{request_file}", "{recorder}", "{creds."];

fn segments_ok(segs: &[String]) -> Result<(), &'static str> {
    if segs.len() > MAX_DEPTH + 1 {
        return Err("it is too deep");
    }
    if !segs.iter().all(|s| valid_segment(s, MAX_NAME)) {
        return Err("a name in it has a separator, a control character or is too long");
    }
    if segs.iter().map(|s| s.len() + 1).sum::<usize>() > MAX_PATH {
        return Err("it is too long");
    }
    if segs
        .iter()
        .any(|s| PLACEHOLDERS.iter().any(|p| s.contains(p)))
    {
        return Err("a name in it reads like one of HEXE's own placeholders");
    }
    Ok(())
}

/// Builds and checks one browse run. Nothing is spawned.
pub fn prepare(req: &Request<'_>, env: &Env<'_>) -> Result<Prepared, Refusal> {
    if req.service.host_id != req.host.id {
        return Err(Refusal::ServiceNotOnHost);
    }
    let ip = req
        .host
        .addresses
        .first()
        .and_then(|a| validate::ip(&a.to_string()).ok())
        .ok_or(Refusal::NoAddress)?;
    let port = validate::port(u32::from(req.service.port)).map_err(|_| Refusal::NoAddress)?;
    // The source for this root's kind owns the protocol; the rest of this
    // function is the shared gate.
    let source = env.sources.get(req.kind).ok_or(Refusal::NoSource)?;
    if !valid_root(req.kind, req.share) {
        return Err(Refusal::BadShare(
            "it has a control character, a bad component or is too long",
        ));
    }
    if PLACEHOLDERS.iter().any(|p| req.share.contains(p)) {
        return Err(Refusal::BadShare(
            "it reads like one of HEXE's own placeholders",
        ));
    }
    let target = ip.to_string();
    let decision = match ToolTarget::parse(&target) {
        Ok(t) => check_tool_target(env.policy, &t),
        Err(_) => Decision::Denied,
    };
    if decision == Decision::Denied {
        return Err(Refusal::ScopeDenied { target });
    }
    // The path segments are checked by the same rule for every source
    // before the source sees them.
    match &req.what {
        What::List { dir } => segments_ok(dir).map_err(Refusal::BadPath)?,
        What::Get { path, .. } => segments_ok(path).map_err(Refusal::BadPath)?,
    }
    let identity = source.identity(&req.account)?;
    let built = source.build(&SourceReq {
        program: env.program,
        target: &target,
        port,
        root: req.share,
        account: &req.account,
        identity: &identity,
        what: &req.what,
    })?;
    let cred = match req.account {
        Account::Credential(c) => built.cred_file_arg.map(|file_arg| CredUse {
            id: c.id,
            label: c.label.clone(),
            username: c.username.clone(),
            domain: c.domain.clone(),
            file_arg,
        }),
        _ => None,
    };
    let display = display_path(req.kind, &target, req.share, path_of(&req.what));
    let scope = JobScope {
        decision,
        overridden: None,
    };
    let hosts = vec![target.clone()];
    let endpoint = format!("{target}:{port}");
    let (meta, list) = match &req.what {
        What::List { dir: _ } => {
            let mut meta = JobMeta::new(
                format!("{}.nxc.dir", source.proto()),
                format!("nxc: list {display}"),
                endpoint,
                hosts,
                scope,
            );
            meta.timeout = Some(LIST_TIMEOUT);
            meta.parser = Some(built.parser);
            (meta, true)
        }
        What::Get {
            path,
            evidence_root,
            max_bytes,
            size,
        } => {
            let rel = evidence_rel(&target, req.share, path)
                .ok_or(Refusal::BadPath("it names no file"))?;
            // Before anything is sent, not after the file has arrived.
            if evidence_root.join(&rel).as_os_str().len() > MAX_EVIDENCE_PATH {
                return Err(Refusal::BadPath(
                    "its place in the evidence folder would be too long",
                ));
            }
            let mut meta = JobMeta::new(
                format!("{}.nxc.get", source.proto()),
                format!("nxc: download {display}"),
                endpoint,
                hosts,
                scope,
            );
            meta.timeout = Some(GET_TIMEOUT);
            meta.collect = Some(JobCollect {
                file: built.download_name,
                evidence_root: evidence_root.clone(),
                rel,
                max_bytes: *max_bytes,
                expect: size.filter(|_| req.kind.exact_sizes()),
                proto: source.proto(),
                what: Downloaded {
                    host: target.clone(),
                    port,
                    tree: req.kind,
                    root: req.share.to_owned(),
                    path: path.clone(),
                    identity: Some(identity.clone()),
                    sha256: String::new(),
                    len: 0,
                    file: String::new(),
                },
            });
            (meta, false)
        }
    };
    let mut meta = meta;
    meta.host_id = Some(req.host.id);
    meta.service_id = Some(req.service.id);
    // nxc keeps its workspace and logs in the job directory even when the
    // binary has another name.
    meta.private_home = true;
    meta.workdir = built.workdir;
    meta.browse = true;
    let place = Place {
        host: req.host.id,
        address: ip,
        port,
        kind: req.kind,
        root: req.share.to_owned(),
    };
    let login = req.account.login();
    let needs = match decision {
        Decision::NeedsConfirmation => Needs::ScopeOverride,
        _ if list && env.grants.covers(&place, &login) => Needs::Nothing,
        _ => Needs::Confirm,
    };
    Ok(Prepared {
        request: JobRequest::new(built.spec, meta),
        needs,
        place,
        login,
        identity,
        list,
        cred,
        notices: source.notices(&req.account),
    })
}

/// The segments of the path a browse request names.
fn path_of(what: &What) -> &[String] {
    match what {
        What::List { dir } => dir,
        What::Get { path, .. } => path,
    }
}

/// A human path (job titles, the Map's path fact, copy), in the shape of
/// the protocol: SMB a UNC
/// (`\\host\share\a\b`), NFS and FTP a URL-ish path.
pub fn display_path(kind: RootKind, target: &str, root: &str, segs: &[String]) -> String {
    match kind {
        RootKind::SmbShare => {
            let mut s = format!("\\\\{target}\\{root}");
            for seg in segs {
                s.push('\\');
                s.push_str(seg);
            }
            s
        }
        RootKind::NfsExport => {
            let mut s = format!(
                "nfs://{target}{}",
                if root.starts_with('/') { "" } else { "/" }
            );
            s.push_str(root);
            for seg in segs {
                s.push('/');
                s.push_str(seg);
            }
            s
        }
        RootKind::Ftp => {
            let mut s = format!("ftp://{target}");
            for seg in segs {
                s.push('/');
                s.push_str(seg);
            }
            if segs.is_empty() {
                s.push('/');
            }
            s
        }
        RootKind::HttpOrigin => format!("{target}/{}", segs.join("/")),
    }
}
