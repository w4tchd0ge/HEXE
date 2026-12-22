//! The NFS source (`MAP-SRC2`, user feedback F14): `nxc nfs <host>
//! --share=<export> --ls=/<path>` for one folder, `--get-file /<path>
//! download.bin` for one file. Names compare exactly.
//!
//! NFS has no login HEXE drives (nxc picks the uid), so every browse runs
//! as one identity, `nfs`. HEXE always passes `--share`, so the handle
//! nxc may have got from its own filesystem-root check is never used; it
//! never passes `--enum-shares` (recursive, F9), `--put-file` or
//! `--chmod`. nxc runs that root check itself on every `nxc nfs` call
//! (no flag turns it off), so the confirm says so
//! ([`TreeSource::notices`], user decision F15).
//!
//! **The port.** `nxc nfs --port` is the *portmapper's* port (default
//! 111), not the NFS port, and the prefix of each output line carries the
//! port nxc ended on. So a service row on 2049 runs without `--port`
//! (nxc asks the portmapper on 111), any other row passes its own port,
//! and the parser matches lines by host only.

use std::sync::Arc;

use super::browse::{Account, Refusal, What, DOWNLOAD_NAME};
use super::model::RootKind;
use super::source::{Built, FixedLogin, Logins, SourceReq, TreeSource};
use crate::tools::{CommandSpec, NxcNfsLs};

/// NFS, over `nxc nfs`.
#[derive(Debug, Clone, Copy)]
pub struct NfsSource;

/// The one identity an NFS browse runs as.
pub use crate::tools::nxc_roots::NFS_IDENTITY;

/// The NFS port: a service row on it is reached through the portmapper.
const NFS_PORT: u16 = 2049;

/// What the confirm says about nxc's own root check (F15).
pub const NFS_NOTICE: &str = "nxc also runs its own extra NFS check on each call: it tests whether the server lets it reach files outside the export. HEXE does not use that access.";

impl TreeSource for NfsSource {
    fn kind(&self) -> RootKind {
        RootKind::NfsExport
    }

    fn proto(&self) -> &'static str {
        "nfs"
    }

    fn default_port(&self) -> u16 {
        NFS_PORT
    }

    fn logins(&self) -> Logins {
        Logins {
            fixed: &[(FixedLogin::Null, "no login")],
            credentials: &[],
        }
    }

    fn notices(&self, _: &Account<'_>) -> Vec<String> {
        vec![NFS_NOTICE.to_owned()]
    }

    fn identity(&self, account: &Account<'_>) -> Result<String, Refusal> {
        match account {
            // NFS auth is by uid, not a login: only the one identity.
            Account::Null | Account::Anonymous => Ok(NFS_IDENTITY.to_owned()),
            Account::Guest => Err(Refusal::Credential("NFS has no guest login")),
            Account::Credential(_) => Err(Refusal::Credential(
                "NFS authenticates by uid, not a stored credential",
            )),
        }
    }

    fn build(&self, req: &SourceReq<'_>) -> Result<Built, Refusal> {
        let mut spec = CommandSpec::new(req.program)
            .arg("nfs")
            .arg(req.target.to_owned());
        // `--port` is the portmapper's: a row on the NFS port itself has
        // none to give, and nxc's default (111) finds it.
        if req.port != NFS_PORT {
            spec = spec.arg("--port").arg(req.port.to_string());
        }
        spec = spec.arg(format!("--share={}", req.root));
        let parser = |dir: &[String]| {
            Arc::new(NxcNfsLs {
                host: req.target.to_owned(),
                port: req.port,
                export: req.root.to_owned(),
                dir: dir.to_vec(),
                identity: Some(req.identity.to_owned()),
            })
        };
        // Paths are rooted in the export (`/`, `/a/b`), so a name that
        // starts with `-` never reads as an option.
        let (spec, dir) = match req.what {
            What::List { dir } => (spec.arg(format!("--ls=/{}", dir.join("/"))), dir),
            What::Get { path, .. } => (
                spec.arg("--get-file")
                    .arg(format!("/{}", path.join("/")))
                    .arg(DOWNLOAD_NAME),
                path,
            ),
        };
        Ok(Built {
            spec,
            cred_file_arg: None,
            parser: parser(dir),
            tool: crate::tools::NXC_NFS_LS_TOOL.to_owned(),
            download_name: DOWNLOAD_NAME.to_owned(),
            workdir: None,
        })
    }
}
