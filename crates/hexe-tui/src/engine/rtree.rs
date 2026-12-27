//! Map sources (MAP-SRC): the engine side of [`EngineHandle::rtree`].
//!
//! Two halves. **Reads** (`roots`, `children`, `node`, `flat`) answer from
//! the remote-tree store in the engagement DB and never send anything:
//! what the Map draws, what its chips filter and what find searches.
//! **Browsing** (`prepare`, then `submit`) is the only way a listing or a
//! download starts, and the checks are hexe-core's
//! ([`hexe_core::rtree::browse`]): scope first, then the session's
//! [`Grants`] (a share's first listing is confirmed once, a download every
//! time). The grants live here, in memory, and go when the Map leaves the
//! host ([`RtreeApi::leave`]). `submit` vets the scope again at that
//! moment ([`JobManager::submit_vetted`](hexe_core::jobs::JobManager)), so
//! a scope that got stricter since the confirm stops the run.
//!
//! Every call returns a [`RequestId`] at once and answers with one
//! [`EngineNotice::Rtree`]. A job's result reaches the store before its
//! final [`EngineNotice::JobChanged`], so the view reads again then.

use std::future::Future;
use std::path::PathBuf;
use std::sync::PoisonError;

use hexe_core::actions::Availability;
use hexe_core::assets::{AssetStore, Host, HostId, Service, ServiceId};
use hexe_core::creds::CredentialId;
use hexe_core::jobs::JobId;
use hexe_core::rtree::browse::{self, Account, Confirmed, Env, Grants, Prepared, Request, What};
use hexe_core::rtree::evidence::{DEFAULT_MAX_DOWNLOAD, EVIDENCE_DIR};
use hexe_core::rtree::store::Filter;
use hexe_core::rtree::{Hit, Node, NodeId, Root, RootId};

use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

/// The tool every browse run uses.
const NXC: &str = "nxc";

/// Who to browse as, by id (the engine looks the credential up).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseAs {
    /// A null session.
    Null,
    /// The guest account.
    Guest,
    /// An anonymous login (FTP).
    Anonymous,
    /// A stored credential.
    Credential(CredentialId),
}

/// What to do on a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Want {
    /// List one folder (segments from the share's top; empty: the top).
    List(Vec<String>),
    /// Download one file into the project's evidence folder.
    Get {
        /// The file.
        path: Vec<String>,
        /// Its size as the listing said, if it did.
        size: Option<u64>,
    },
}

/// One browse request ([`RtreeApi::prepare`]).
#[derive(Debug, Clone)]
pub struct Ask {
    /// The host.
    pub host: Host,
    /// Its service (SMB, NFS or FTP).
    pub service: Service,
    /// The kind of root.
    pub kind: hexe_core::rtree::RootKind,
    /// The root's name (share, export or ftp root).
    pub share: String,
    /// Who to log in as.
    pub account: BrowseAs,
    /// List or download.
    pub want: Want,
}

/// What an rtree request produced.
#[derive(Debug, Clone)]
pub enum RtreeReply {
    /// [`RtreeApi::roots`].
    Roots {
        /// The service asked for (`None`: every root of the project).
        service: Option<ServiceId>,
        /// Its roots (shares), by name.
        roots: Vec<Root>,
    },
    /// [`RtreeApi::children`]: one window of a folder, folders first.
    #[allow(dead_code)] // by id: the Map reads by path (`open`)
    Children {
        /// The folder.
        dir: NodeId,
        /// The folder itself (`None`: it is gone from the store).
        node: Option<Box<Node>>,
        /// The first row's index.
        offset: usize,
        /// The rows.
        rows: Vec<Node>,
    },
    /// [`RtreeApi::open`]: folder `path` of a root, from the store.
    Opened {
        /// The root.
        root: RootId,
        /// The folder, as segments from the root's top.
        path: Vec<String>,
        /// The folder itself (`None`: the store does not know it).
        node: Option<Box<Node>>,
        /// Its children, folders first (one window from the first).
        rows: Vec<Node>,
    },
    /// [`RtreeApi::node`], with its path from the root's top.
    #[allow(dead_code)] // by id: the Map reads by path (`open`)
    Node {
        /// The id asked for.
        id: NodeId,
        /// The node and its path (`None`: gone).
        found: Option<Box<(Node, Vec<String>)>>,
    },
    /// [`RtreeApi::flat`]: a chip's or a find's answer.
    Flat {
        /// What was asked.
        filter: Filter,
        /// The hits (capped by the store).
        hits: Vec<Hit>,
    },
    /// [`RtreeApi::prepare`]: the run passed every check but, perhaps,
    /// its confirmation ([`Prepared::needs`]). Nothing was sent.
    Prepared(Box<Prepared>),
    /// [`RtreeApi::submit`]: the run is queued as this job.
    Submitted {
        /// The job.
        job: JobId,
        /// Whether it lists a folder (else it downloads a file).
        #[allow(dead_code)] // the job's intent is the caller's
        listing: bool,
    },
}

/// Request-id access to the remote tree ([`EngineHandle::rtree`]).
#[derive(Debug, Clone, Copy)]
pub struct RtreeApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> RtreeApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn read<F, Fut>(&self, f: F) -> RequestId
    where
        F: FnOnce(AssetStore) -> Fut + Send + 'static,
        Fut: Future<Output = hexe_core::assets::AssetsResult<RtreeReply>> + Send + 'static,
    {
        let request = self.handle.next_request();
        let store = self.handle.inner.assets.clone();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => f(s).await.map_err(|e| e.to_string()),
                None => Err("assets are not available".to_owned()),
            };
            ui.deliver(EngineNotice::Rtree { request, result }).await;
        });
        request
    }

    /// The roots (shares) of `service`, or of the whole project. From the
    /// store; no request is sent.
    pub fn roots(&self, service: Option<ServiceId>) -> RequestId {
        self.read(move |s| async move {
            let roots = s.rtree_roots(service).await?;
            Ok(RtreeReply::Roots { service, roots })
        })
    }

    /// `limit` children of folder `dir` from `offset`. From the store.
    #[allow(dead_code)] // by id: the Map reads by path (`open`)
    pub fn children(&self, dir: NodeId, offset: usize, limit: usize) -> RequestId {
        self.read(move |s| async move {
            let node = s.rtree_node(dir).await?.map(Box::new);
            let rows = s.rtree_children(dir, offset, limit).await?;
            Ok(RtreeReply::Children {
                dir,
                node,
                offset,
                rows,
            })
        })
    }

    /// Folder `path` of `root` and up to `limit` of its children. From
    /// the store: nothing is listed on the target.
    pub fn open(&self, root: RootId, path: Vec<String>, limit: usize) -> RequestId {
        self.read(move |s| async move {
            let (node, rows) = match s.rtree_resolve(root, path.clone()).await? {
                Some(id) => (
                    s.rtree_node(id).await?.map(Box::new),
                    s.rtree_children(id, 0, limit).await?,
                ),
                None => (None, Vec::new()),
            };
            Ok(RtreeReply::Opened {
                root,
                path,
                node,
                rows,
            })
        })
    }

    /// One node and its path. From the store.
    #[allow(dead_code)] // by id: the Map reads by path (`open`)
    pub fn node(&self, id: NodeId) -> RequestId {
        self.read(move |s| async move {
            let found = match s.rtree_node(id).await? {
                Some(n) => Some(Box::new((n, s.rtree_path(id).await?))),
                None => None,
            };
            Ok(RtreeReply::Node { id, found })
        })
    }

    /// A chip's flat answer for one share, or a find over every listed
    /// share. From the store only: a find never sends a request.
    pub fn flat(&self, filter: Filter, limit: usize) -> RequestId {
        self.read(move |s| async move {
            let hits = s.rtree_flat(filter.clone(), limit).await?;
            Ok(RtreeReply::Flat { filter, hits })
        })
    }

    /// Checks one browse run (scope, names, the credential, the grant) and
    /// answers [`RtreeReply::Prepared`] with what it still needs. Nothing
    /// is sent and nothing is granted here.
    pub fn prepare(&self, ask: Ask) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let result = prepare(&handle, ask).await.map(RtreeReply::Prepared);
            handle
                .inner
                .ui
                .deliver(EngineNotice::Rtree { request, result })
                .await;
        });
        request
    }

    /// Queues a prepared run. `confirmed` is the user's answer in the
    /// dialog just now; a run that needs one and did not get it is
    /// refused, as is one whose grant was dropped or whose host the scope
    /// excludes by now.
    pub fn submit(&self, prepared: Prepared, confirmed: bool) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        // Copied now, not when the task first runs: a `leave` between the
        // two must count as after the confirm (TOOLS-1).
        let grants = handle
            .inner
            .browse_grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        tokio::spawn(async move {
            let result = submit(&handle, prepared, confirmed, grants).await;
            handle
                .inner
                .ui
                .deliver(EngineNotice::Rtree { request, result })
                .await;
        });
        request
    }

    /// The Map's selection is on `host` now (`None`: the Map was left or
    /// closed): every browse grant for another host is dropped.
    pub fn leave(&self, host: Option<HostId>) {
        let mut grants = self
            .handle
            .inner
            .browse_grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match host {
            Some(h) => grants.keep_only(h),
            None => grants.clear(),
        }
    }

    /// The stored credentials a share can be browsed with: passwords and
    /// NTLM hashes that have a secret, as the keychain's last snapshot has
    /// them (nothing is read here).
    pub fn accounts(&self) -> Vec<hexe_core::creds::CredentialRef> {
        use hexe_core::creds::CredKind;
        let (refs, _) = self.handle.inner.creds.snapshot();
        refs.iter()
            .filter(|c| c.has_secret && matches!(c.kind, CredKind::Password | CredKind::NtlmHash))
            .cloned()
            .collect()
    }

    /// The logins the source of `kind` roots takes (which fixed accounts,
    /// which kinds of stored credential).
    pub fn logins(
        &self,
        kind: hexe_core::rtree::RootKind,
    ) -> Option<hexe_core::rtree::source::Logins> {
        hexe_core::rtree::source::SourceRegistry::default().logins(kind)
    }

    /// The login `place` is being browsed with in this session (its
    /// grant), if any.
    #[allow(dead_code)] // the tests read the grants
    pub fn granted(&self, place: &browse::Place) -> Option<browse::Login> {
        self.handle
            .inner
            .browse_grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .login(place)
    }
}

/// Where downloads are kept: `<project>/evidence`.
fn evidence_root(handle: &EngineHandle) -> Option<PathBuf> {
    handle
        .inner
        .options
        .paths
        .as_ref()
        .map(|p| p.project_dir.join(EVIDENCE_DIR))
}

async fn prepare(handle: &EngineHandle, ask: Ask) -> Result<Box<Prepared>, String> {
    // No external tool runs in the example project (Q7): the full one
    // answers from its made-up trees, after the same gate.
    let made_up = handle.example_full();
    let program = if made_up {
        PathBuf::from(NXC)
    } else {
        handle.refuse_in_example("External tools are")?;
        nxc_program(handle).await?
    };
    let what = match ask.want {
        Want::List(dir) => What::List { dir },
        Want::Get { path, size } => What::Get {
            path,
            size,
            evidence_root: evidence_root(handle)
                .ok_or("A download needs an open project to keep the file in")?,
            max_bytes: DEFAULT_MAX_DOWNLOAD,
        },
    };
    let cred = match ask.account {
        BrowseAs::Credential(id) => {
            handle.inner.creds.ensure_snapshot().await;
            let (refs, _) = handle.inner.creds.snapshot();
            Some(
                refs.iter()
                    .find(|c| c.id == id)
                    .cloned()
                    .ok_or("The credential is no longer stored")?,
            )
        }
        _ => None,
    };
    let account = match (&ask.account, &cred) {
        (BrowseAs::Null, _) => Account::Null,
        (BrowseAs::Guest, _) => Account::Guest,
        (BrowseAs::Anonymous, _) => Account::Anonymous,
        (BrowseAs::Credential(_), Some(c)) => Account::Credential(c),
        (BrowseAs::Credential(_), None) => return Err("The credential is no longer stored".into()),
    };
    let scope = handle.inner.scope.clone();
    let grants = handle
        .inner
        .browse_grants
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let sources = hexe_core::rtree::source::SourceRegistry::default();
    browse::prepare(
        &Request {
            host: &ask.host,
            service: &ask.service,
            kind: ask.kind,
            share: &ask.share,
            account,
            what,
        },
        &Env {
            policy: &scope,
            program: &program,
            grants: &grants,
            sources: &sources,
        },
    )
    .map(|p| {
        Box::new(if made_up {
            p.with_notice(EXAMPLE_NOTICE)
        } else {
            p
        })
    })
    .map_err(|e| e.to_string())
}

/// What the confirm of a browse says in the full example project.
const EXAMPLE_NOTICE: &str = "Example project: nxc is not started, made-up data answers.";

/// Where nxc is installed.
async fn nxc_program(handle: &EngineHandle) -> Result<PathBuf, String> {
    let slot = &handle.inner.actions;
    let info = slot.tool_info(NXC);
    match slot.availability(vec![info]).await.remove(NXC) {
        Some(Availability::Present { path, .. }) => Ok(path),
        Some(Availability::Missing { hint }) => Err(format!("nxc is not installed · {hint}")),
        _ => Err("nxc could not be checked".to_owned()),
    }
}

async fn submit(
    handle: &EngineHandle,
    prepared: Prepared,
    confirmed: bool,
    // A copy of the grants as they were at the confirm: it counts only once
    // the run is queued (a run the scope refuses below grants nothing), and
    // not at all when the Map was left meanwhile (RT6).
    mut after: Grants,
) -> Result<RtreeReply, String> {
    let made_up = handle.example_full();
    if !made_up {
        handle.refuse_in_example("External tools are")?;
    }
    let confirmed = if confirmed {
        Confirmed::Yes
    } else {
        Confirmed::No
    };
    // Refused before the keychain is touched: an unconfirmed run never
    // reads a secret.
    if prepared.needs() != browse::Needs::Nothing && confirmed != Confirmed::Yes {
        return Err(browse::Refusal::NotConfirmed(prepared.needs()).to_string());
    }
    let held = |f: &mut dyn FnMut(&mut Grants)| {
        f(&mut handle
            .inner
            .browse_grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner));
    };
    // The secret leaves the keychain only here, into the job's file.
    let secret = match prepared.credential() {
        Some(id) => Some(handle.inner.creds.secret(id).await?),
        None => None,
    };
    let listing = prepared.is_listing();
    if prepared.needs() == browse::Needs::Nothing {
        // The grant that made the question unnecessary must be there now,
        // not when the keychain was asked.
        held(&mut |g| after = g.clone());
    }
    let job = prepared
        .job_request(confirmed, secret, &mut after)
        .map_err(|e| e.to_string())?;
    if made_up {
        let job = super::engagement::browse(handle, job).await?;
        held(&mut |g| g.adopt(std::mem::take(&mut after)));
        return Ok(RtreeReply::Submitted { job, listing });
    }
    let scope = handle.inner.scope.clone();
    let job = handle
        .inner
        .jobs
        .submit_vetted(job, &scope)
        .await
        .map_err(|e| e.to_string())?;
    held(&mut |g| g.adopt(std::mem::take(&mut after)));
    Ok(RtreeReply::Submitted { job, listing })
}
