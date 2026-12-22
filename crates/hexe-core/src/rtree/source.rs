//! The source seam (`MAP-SRC2`): the one protocol-specific part of
//! browsing a remote tree. The gate ([`super::browse`]) — scope, the
//! confirm-once grant, the per-file download rule, evidence with a
//! SHA-256 — is shared by every source; a [`TreeSource`] adds only the
//! three things that differ by protocol:
//!
//! 1. the account it logs in as (which [`Account`]s it takes, and the
//!    argv for each),
//! 2. the argv that selects a root and lists one folder or fetches one
//!    file,
//! 3. the [parser](crate::tools::Tool) that reads the output back into a
//!    [`Listing`](super::Listing).
//!
//! SMB is the first source ([`SmbSource`]); NFS and FTP follow. A new
//! source is one `impl TreeSource` registered in [`SourceRegistry`]; it
//! needs no change to the gate or the Map view, which both work from the
//! [`RootKind`]-labelled tree, not from a protocol.
//!
//! None of this spiders (user decision F9): one press lists one folder.
//! Nothing here writes to the target — no source offers an upload, a
//! recursive enumeration or a filesystem-root escape.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use super::browse::{Account, Refusal, What, DOWNLOAD_NAME};
use super::model::RootKind;
use crate::creds::{CredKind, FILE_MARKER};
use crate::tools::{CommandSpec, Tool};

/// The request a source turns into a command: everything protocol-agnostic
/// that [`super::browse::prepare`] has already validated.
#[derive(Debug, Clone, Copy)]
pub struct SourceReq<'a> {
    /// The resolved nxc binary.
    pub program: &'a Path,
    /// The address the run connects to (its string form).
    pub target: &'a str,
    /// The port.
    pub port: u16,
    /// The root's name (share / export / ftp root; untrusted, already a
    /// valid segment, or empty for the one implicit FTP root).
    pub root: &'a str,
    /// The account, already accepted by [`TreeSource::identity`].
    pub account: &'a Account<'a>,
    /// The account's identity key.
    pub identity: &'a str,
    /// List a folder or fetch a file.
    pub what: &'a What,
}

/// What a source built: the command, where its credential file argument
/// sits (so the gate can scrub the secret into it), and the parser.
pub struct Built {
    /// The full command (program, subcommand, login, selection, op).
    pub spec: CommandSpec,
    /// The index in `spec.args` of the credential-file marker, if the run
    /// uses a stored credential.
    pub cred_file_arg: Option<usize>,
    /// The parser for the output of a listing.
    pub parser: Arc<dyn Tool>,
    /// The tool name stored with the listing (`nxc --dir`, `nxc nfs --ls`,
    /// `nxc ftp --ls`).
    pub tool: String,
    /// For a download: the name the tool writes the file under, inside the
    /// job directory (SMB/NFS choose [`DOWNLOAD_NAME`]; FTP writes the
    /// remote file's own basename to the cwd). Unused for a listing.
    pub download_name: String,
    /// A fresh, empty sub-directory of the job directory the tool runs
    /// in, for a tool that names the file it writes after the remote one
    /// (FTP): nothing of HEXE's is there to overwrite or to collect by
    /// mistake. `download_name` then starts with it.
    pub workdir: Option<String>,
}

impl std::fmt::Debug for Built {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Built")
            .field("spec", &self.spec)
            .field("cred_file_arg", &self.cred_file_arg)
            .field("tool", &self.tool)
            .field("download_name", &self.download_name)
            .finish_non_exhaustive()
    }
}

/// A login that needs no stored credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FixedLogin {
    /// A null session.
    Null,
    /// The guest account.
    Guest,
    /// An anonymous login.
    Anonymous,
}

/// The logins a source takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Logins {
    /// The logins without a stored credential, each with its word in the
    /// picker, the default first.
    pub fixed: &'static [(FixedLogin, &'static str)],
    /// The kinds of stored credential it can log in with.
    pub credentials: &'static [CredKind],
}

/// One protocol that backs remote-tree roots.
pub trait TreeSource: Send + Sync {
    /// The kind of root it produces and browses.
    fn kind(&self) -> RootKind;

    /// The nxc subcommand and the stored tool prefix (`smb`, `nfs`, `ftp`).
    fn proto(&self) -> &'static str;

    /// The service port the source serves by default.
    fn default_port(&self) -> u16;

    /// The logins the source takes, in the order the picker offers them.
    fn logins(&self) -> Logins;

    /// Plain lines the confirm shows above the command for a run as
    /// `account`: what the user should know before it is sent (FTP: the
    /// login is not encrypted; NFS: what else nxc does on each call).
    fn notices(&self, _account: &Account<'_>) -> Vec<String> {
        Vec::new()
    }

    /// Validates `account` for this source and returns its identity key
    /// (`null`, `guest`, `anonymous`, `domain\user`, `nfs`). A source
    /// refuses an account it cannot use.
    fn identity(&self, account: &Account<'_>) -> Result<String, Refusal>;

    /// Builds the command and names the parser. `req.what` says list or
    /// fetch. The path segments were validated by the gate; the source
    /// joins them with its own separator and passes each selection as one
    /// argv element, never a shell string.
    fn build(&self, req: &SourceReq<'_>) -> Result<Built, Refusal>;
}

/// The built-in sources, by kind. The gate looks a source up by the
/// root's [`RootKind`]; a test can register another.
pub struct SourceRegistry {
    by_kind: HashMap<RootKind, Arc<dyn TreeSource>>,
}

impl std::fmt::Debug for SourceRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceRegistry")
            .field("kinds", &self.by_kind.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Default for SourceRegistry {
    fn default() -> Self {
        let mut r = Self {
            by_kind: HashMap::new(),
        };
        r.register(Arc::new(SmbSource));
        r.register(Arc::new(super::source_nfs::NfsSource));
        r.register(Arc::new(super::source_ftp::FtpSource));
        r
    }
}

impl SourceRegistry {
    /// Adds or replaces the source for its kind.
    pub fn register(&mut self, source: Arc<dyn TreeSource>) {
        self.by_kind.insert(source.kind(), source);
    }

    /// The logins the source for `kind` takes, if one is registered.
    pub fn logins(&self, kind: RootKind) -> Option<Logins> {
        self.by_kind.get(&kind).map(|s| s.logins())
    }

    /// The source for `kind`, if one is registered.
    pub fn get(&self, kind: RootKind) -> Option<Arc<dyn TreeSource>> {
        self.by_kind.get(&kind).cloned()
    }
}

/// Shared argument checks: a credential's user name and domain must not
/// smuggle an option or a placeholder into argv.
pub(crate) fn check_login_text(values: &[&str]) -> Result<(), Refusal> {
    for v in values {
        if v.starts_with('-') || v.contains(['{', '}']) || v.chars().any(char::is_control) {
            return Err(Refusal::Credential(
                "its user name or domain is not safe as an argument",
            ));
        }
    }
    Ok(())
}

/// SMB, the first source: `nxc smb <host> --port <p> <login> --share=<S>
/// --dir=<path>` / `--get-file \<path> download.bin`. Names compare
/// case-folded, as Windows does.
#[derive(Debug, Clone, Copy)]
pub struct SmbSource;

impl TreeSource for SmbSource {
    fn kind(&self) -> RootKind {
        RootKind::SmbShare
    }

    fn proto(&self) -> &'static str {
        "smb"
    }

    fn default_port(&self) -> u16 {
        445
    }

    fn logins(&self) -> Logins {
        Logins {
            fixed: &[(FixedLogin::Guest, "guest"), (FixedLogin::Null, "null")],
            credentials: &[CredKind::Password, CredKind::NtlmHash],
        }
    }

    fn identity(&self, account: &Account<'_>) -> Result<String, Refusal> {
        match account {
            Account::Anonymous => Err(Refusal::Credential("SMB has no anonymous login")),
            _ => Ok(account.identity()),
        }
    }

    fn build(&self, req: &SourceReq<'_>) -> Result<Built, Refusal> {
        let mut spec = CommandSpec::new(req.program)
            .arg("smb")
            .arg(req.target.to_owned())
            .arg("--port")
            .arg(req.port.to_string());
        let mut cred_file_arg = None;
        match req.account {
            Account::Null => spec = spec.args(["-u", "", "-p", ""]),
            Account::Guest => spec = spec.args(["-u", "guest", "-p", ""]),
            Account::Anonymous => return Err(Refusal::Credential("SMB has no anonymous login")),
            Account::Credential(c) => {
                let flag = match c.kind {
                    CredKind::Password => "-p",
                    CredKind::NtlmHash => "-H",
                    CredKind::Token => return Err(Refusal::Credential("a token is no SMB login")),
                    CredKind::KeyFile => {
                        return Err(Refusal::Credential("a key file is no SMB login"))
                    }
                };
                check_login_text(&[&c.username, &c.domain])?;
                if c.username.is_empty() {
                    return Err(Refusal::Credential("it has no user name"));
                }
                if !c.has_secret {
                    return Err(Refusal::Credential("it has no secret stored"));
                }
                if !c.domain.is_empty() {
                    spec = spec.arg("-d").arg(c.domain.clone());
                }
                spec = spec.arg("-u").arg(c.username.clone()).arg(flag);
                cred_file_arg = Some(spec.args.len());
                spec = spec.arg(FILE_MARKER);
            }
        }
        spec = spec.arg(format!("--share={}", req.root));
        // nxc prints times in the local zone of the machine it runs on.
        spec.env.push(("TZ".to_owned(), "UTC".to_owned()));
        match req.what {
            What::List { dir } => {
                spec = spec.arg(format!("--dir={}", dir.join("\\")));
                Ok(Built {
                    spec,
                    cred_file_arg,
                    parser: Arc::new(crate::tools::NxcDir {
                        host: req.target.to_owned(),
                        port: req.port,
                        share: req.root.to_owned(),
                        dir: dir.clone(),
                        identity: Some(req.identity.to_owned()),
                    }),
                    tool: crate::tools::NXC_DIR_TOOL.to_owned(),
                    download_name: DOWNLOAD_NAME.to_owned(),
                    workdir: None,
                })
            }
            What::Get { path, .. } => {
                spec = spec
                    .arg("--get-file")
                    .arg(format!("\\{}", path.join("\\")))
                    .arg(DOWNLOAD_NAME);
                Ok(Built {
                    spec,
                    cred_file_arg,
                    // The download is collected by the job manager, not
                    // parsed; any parser is unused.
                    parser: Arc::new(crate::tools::NxcDir {
                        host: req.target.to_owned(),
                        port: req.port,
                        share: req.root.to_owned(),
                        dir: path.clone(),
                        identity: Some(req.identity.to_owned()),
                    }),
                    tool: crate::tools::NXC_DIR_TOOL.to_owned(),
                    download_name: DOWNLOAD_NAME.to_owned(),
                    workdir: None,
                })
            }
        }
    }
}
