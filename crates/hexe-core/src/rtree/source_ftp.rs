//! The FTP source (`MAP-SRC2`, user feedback F14): `nxc ftp <host> --ls
//! <dir>` for one folder, `--get <remote>` for one file. One root per
//! service, named `/`. Names compare exactly.
//!
//! Anonymous login is the normal case (`-u anonymous -p ''`); a stored
//! credential works like SMB. **A login crosses the wire in cleartext**,
//! so the confirm says so ([`TreeSource::notices`]). HEXE never uploads
//! (`--put` is not offered) and never spiders (F9).
//!
//! `nxc ftp --get` writes the file under its own basename in the working
//! directory. That name is the server's, so the run gets a fresh, empty
//! working directory ([`FTP_WORKDIR`]) inside the job directory: a file
//! named like one of HEXE's own (the output, the credential file) can
//! neither overwrite it nor be collected in its place.

use std::sync::Arc;

use super::browse::{Account, Refusal, What};
use super::model::RootKind;
use super::source::{check_login_text, Built, FixedLogin, Logins, SourceReq, TreeSource};
use crate::creds::{CredKind, FILE_MARKER};
use crate::tools::{CommandSpec, NxcFtpLs};

/// The empty directory, inside the job's, an FTP download runs in.
pub const FTP_WORKDIR: &str = "ftp-download";

/// What the confirm says before a stored login is sent (F14).
pub const FTP_CLEARTEXT_NOTICE: &str =
    "FTP is not encrypted: these credentials will cross the wire in cleartext.";

/// FTP, over `nxc ftp`.
#[derive(Debug, Clone, Copy)]
pub struct FtpSource;

impl TreeSource for FtpSource {
    fn kind(&self) -> RootKind {
        RootKind::Ftp
    }

    fn proto(&self) -> &'static str {
        "ftp"
    }

    fn default_port(&self) -> u16 {
        21
    }

    fn logins(&self) -> Logins {
        Logins {
            fixed: &[(FixedLogin::Anonymous, "anonymous")],
            credentials: &[CredKind::Password],
        }
    }

    fn notices(&self, account: &Account<'_>) -> Vec<String> {
        match account {
            Account::Credential(_) => vec![FTP_CLEARTEXT_NOTICE.to_owned()],
            _ => Vec::new(),
        }
    }

    fn identity(&self, account: &Account<'_>) -> Result<String, Refusal> {
        match account {
            // A bare FTP login with no user is anonymous too.
            Account::Anonymous | Account::Null => Ok("anonymous".to_owned()),
            Account::Guest => Err(Refusal::Credential("FTP has no guest login; use anonymous")),
            Account::Credential(c) => {
                if c.username.is_empty() {
                    return Err(Refusal::Credential("it has no user name"));
                }
                Ok(c.username.to_lowercase())
            }
        }
    }

    fn build(&self, req: &SourceReq<'_>) -> Result<Built, Refusal> {
        let mut spec = CommandSpec::new(req.program)
            .arg("ftp")
            .arg(req.target.to_owned())
            .arg("--port")
            .arg(req.port.to_string());
        let mut cred_file_arg = None;
        match req.account {
            Account::Anonymous | Account::Null => {
                spec = spec.args(["-u", "anonymous", "-p", ""]);
            }
            Account::Guest => return Err(Refusal::Credential("FTP has no guest login")),
            Account::Credential(c) => {
                if !matches!(c.kind, CredKind::Password) {
                    return Err(Refusal::Credential("an FTP login needs a password"));
                }
                check_login_text(&[&c.username, &c.domain])?;
                if c.username.is_empty() {
                    return Err(Refusal::Credential("it has no user name"));
                }
                if !c.has_secret {
                    return Err(Refusal::Credential("it has no secret stored"));
                }
                spec = spec.arg("-u").arg(c.username.clone()).arg("-p");
                cred_file_arg = Some(spec.args.len());
                spec = spec.arg(FILE_MARKER);
            }
        }
        let parser = |dir: &[String]| {
            Arc::new(NxcFtpLs {
                host: req.target.to_owned(),
                port: req.port,
                dir: dir.to_vec(),
                identity: Some(req.identity.to_owned()),
            })
        };
        // One `--flag=value` element each: a name that starts with `-`
        // never reads as an option.
        match req.what {
            What::List { dir } => {
                let path = if dir.is_empty() {
                    ".".to_owned()
                } else {
                    dir.join("/")
                };
                Ok(Built {
                    spec: spec.arg(format!("--ls={path}")),
                    cred_file_arg,
                    parser: parser(dir),
                    tool: crate::tools::NXC_FTP_LS_TOOL.to_owned(),
                    download_name: String::new(),
                    workdir: None,
                })
            }
            What::Get { path, .. } => {
                // nxc writes the file's own basename to the cwd.
                let name = path.last().cloned().unwrap_or_default();
                Ok(Built {
                    spec: spec.arg(format!("--get={}", path.join("/"))),
                    cred_file_arg,
                    parser: parser(path),
                    tool: crate::tools::NXC_FTP_LS_TOOL.to_owned(),
                    download_name: format!("{FTP_WORKDIR}/{name}"),
                    workdir: Some(FTP_WORKDIR.to_owned()),
                })
            }
        }
    }
}
