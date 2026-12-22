//! The remote tree (MAP-SRC) through the assets store: the reads the Map
//! draws from, each on the blocking pool. The writes happen where a job's
//! results are filed (`results::link`); [`AssetStore::rtree_apply`] is the
//! direct way in for producers that are no job (link extraction, an
//! import, tests).

use std::sync::Arc;

use super::{lock, run_blocking, AssetStore, AssetsResult};
use crate::assets::ServiceId;
use crate::jobs::JobId;
use crate::rtree::store::{self, Filter};
use crate::rtree::{Diff, Hit, Listing, Node, NodeId, Root, RootId, RootKind};

/// Most rows one remote tree read returns.
pub const MAX_RTREE_WINDOW: usize = 2000;

impl AssetStore {
    /// The remote tree roots of `service` (`None`: of every service), by
    /// name, each with its counts and who may do what there.
    pub async fn rtree_roots(&self, service: Option<ServiceId>) -> AssetsResult<Vec<Root>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(store::roots(&lock(&inner.conn), service)?)).await
    }

    /// The root `id`.
    pub async fn rtree_root(&self, id: RootId) -> AssetsResult<Option<Root>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(store::root(&lock(&inner.conn), id)?)).await
    }

    /// The node `id`.
    pub async fn rtree_node(&self, id: NodeId) -> AssetsResult<Option<Node>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(store::node(&lock(&inner.conn), id)?)).await
    }

    /// A window of the children of `dir` (directories first, then by
    /// name), at most [`MAX_RTREE_WINDOW`]. No request is sent.
    pub async fn rtree_children(
        &self,
        dir: NodeId,
        offset: usize,
        limit: usize,
    ) -> AssetsResult<Vec<Node>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            Ok(store::children(
                &lock(&inner.conn),
                dir,
                offset,
                limit.min(MAX_RTREE_WINDOW),
            )?)
        })
        .await
    }

    /// The segments from the root's top down to `node`.
    pub async fn rtree_path(&self, node: NodeId) -> AssetsResult<Vec<String>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(store::path(&lock(&inner.conn), node)?)).await
    }

    /// The node at `dir` under `root`, if the store has it.
    pub async fn rtree_resolve(
        &self,
        root: RootId,
        dir: Vec<String>,
    ) -> AssetsResult<Option<NodeId>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(store::resolve(&lock(&inner.conn), root, &dir)?)).await
    }

    /// A flat answer (changed, interesting, not opened, or a find across
    /// every listed root), at most [`MAX_RTREE_WINDOW`] hits. From the
    /// store only.
    pub async fn rtree_flat(&self, filter: Filter, limit: usize) -> AssetsResult<Vec<Hit>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            Ok(store::flat(
                &lock(&inner.conn),
                &filter,
                limit.min(MAX_RTREE_WINDOW),
            )?)
        })
        .await
    }

    /// Merges `listing` into the root `name` of `kind` on `service`
    /// (made if unknown), in one transaction. `None`: the root's name is
    /// not valid or the service has too many roots.
    pub async fn rtree_apply(
        &self,
        service: ServiceId,
        kind: RootKind,
        name: String,
        listing: Listing,
        job: Option<JobId>,
        at_us: i64,
    ) -> AssetsResult<Option<(RootId, Diff)>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = super::Announce::new(&inner);
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let Some(root) = store::ensure_root(&tx, service, kind, &name, at_us)? else {
                return Ok(None);
            };
            let diff = store::apply(&tx, root, &listing, job, None, at_us)?;
            tx.commit()?;
            Ok(Some((root, diff)))
        })
        .await
    }
}
