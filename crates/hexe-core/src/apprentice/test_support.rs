//! A canned [`ApprenticeTools`] for exercising the protocol and tool dispatch
//! without a live engine. The store-backed facade is tested over a real seeded
//! store on the TUI side; here we only need bounded, deterministic replies plus
//! a real [`NoteStore`] so the quarantine behaviour is genuine.

use super::handoff::HandoffLog;
use super::notes::{NoteStatus, NoteStore};
use super::tools::{
    AddNoteArgs, ApprenticeTools, EntitySummary, GetEntityArgs, HistoryDigest, HistoryHit,
    InsertionSummary, ListPointsArgs, NeighborGroupView, NodeView, NoteReceipt, PivotView,
    PointView, QueryHistoryArgs, ToolError,
};

/// A deterministic facade: fixed digests, a one-neighbour entity, one
/// insertion point, and a real quarantined-notes layer.
#[derive(Default)]
pub struct MockTools {
    /// The real notes layer (so `add_note` quarantines for real).
    pub notes: NoteStore,
    /// The real handoff log the dispatch records into (AP1).
    pub handoffs: HandoffLog,
    /// When set, `query_history` waits here like a held send waits for the
    /// operator; `client_gone` releases it (the facade's denial).
    pub park: Option<std::sync::Arc<tokio::sync::Notify>>,
    /// How often `client_gone` was called.
    pub gone: std::sync::atomic::AtomicUsize,
    /// How often `client_unwatched` was called.
    pub unwatched: std::sync::atomic::AtomicUsize,
}

impl ApprenticeTools for MockTools {
    fn client_gone(&self) {
        self.gone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(park) = &self.park {
            park.notify_one();
        }
    }

    fn client_unwatched(&self) {
        self.unwatched
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn query_history(&self, args: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
        if let Some(park) = &self.park {
            park.notified().await;
        }
        let limit = args
            .limit
            .unwrap_or(super::tools::DEFAULT_HISTORY_LIMIT)
            .min(super::tools::MAX_HISTORY_LIMIT) as usize;
        let rows = vec![HistoryHit {
            id: 1,
            source: "proxy".into(),
            method: "GET".into(),
            origin: "https://shop.example".into(),
            path: "/".into(),
            status: Some(200),
            mime: Some("html".into()),
            request_len: 42,
        }];
        let rows: Vec<_> = rows.into_iter().take(limit).collect();
        Ok(HistoryDigest {
            returned: rows.len(),
            truncated: false,
            rows,
        })
    }

    async fn get_entity(&self, args: GetEntityArgs) -> Result<EntitySummary, ToolError> {
        let node = super::tools::parse_node_ref(&args.node)?;
        Ok(EntitySummary {
            node: NodeView {
                kind: node.kind().tag().into(),
                node: super::tools::node_ref(&node),
                label: args.node.clone(),
                detail: None,
            },
            neighbors: vec![NeighborGroupView {
                edge: "request-to".into(),
                total: "1".into(),
                sample: vec![NodeView {
                    kind: "request".into(),
                    node: "request:1".into(),
                    label: "GET /".into(),
                    detail: Some("200".into()),
                }],
            }],
            pivots: vec![PivotView {
                group: "Related".into(),
                label: "same host".into(),
                count: Some("1".into()),
            }],
            enrichment: vec![],
            facts: Default::default(),
        })
    }

    async fn list_insertion_points(
        &self,
        args: ListPointsArgs,
    ) -> Result<InsertionSummary, ToolError> {
        Ok(InsertionSummary {
            request_id: args.request_id,
            returned: 1,
            truncated: false,
            points: vec![PointView {
                name: "id".into(),
                context: "param.value".into(),
                encoding: "url-form".into(),
                structural: false,
            }],
        })
    }

    async fn add_note(&self, args: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
        let note = self
            .notes
            .add(&args.node, args.title.as_deref(), &args.body);
        debug_assert_eq!(note.status, NoteStatus::Quarantined);
        Ok(NoteReceipt {
            id: note.id,
            source: note.source.tag().into(),
            status: note.status.label().into(),
            node: note.node,
        })
    }

    // cook_recipe uses the pure default trait implementation.

    fn handoffs(&self) -> Option<&HandoffLog> {
        Some(&self.handoffs)
    }
}
