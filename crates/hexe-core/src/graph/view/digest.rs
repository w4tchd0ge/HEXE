//! The Apprentice's `get_entity` digest over the world (EG5, spec §3).
//!
//! The digest keeps today's shape (a node, neighbour groups with a capped
//! sample, pivots, enrichment lines; every ref string the old `node_ref`
//! emitted for the same node) and adds the derived facts: tech items, the
//! scope reason, first and last seen, sources, canary counts and **tags**.
//! The user's note is never in it (spec question 5 = `tags`). No raw request
//! or response bytes; nothing here touches the target. The caller applies
//! its redaction (`redact_target`, the observer rules) as today.
//!
//! **Escaped** (QA-EG5-4): every text value that came from the network, a
//! file or the user (names, labels, tech, tags, sources, pivots, the ref
//! string itself) leaves through the editor's escape model
//! ([`crate::transmuter::selection::escape_display`]): control, ESC, bidi
//! and zero-width characters as visible `\xNN` / `\u{…}` escapes, cut to
//! [`DIGEST_CHARS`]. A ref that needs no escape is left whole, so the agent
//! can name it again.

use serde::Serialize;

use crate::apprentice::tools::{NeighborGroupView, NodeView, PivotView};

use super::super::derive::GraphResult;
use super::entity_ref::EntityRef;
use super::model::{EntityFact, EntityNode, ScopeState};
use super::WorldGraph;

/// Rows per list in a digest (today's `MAX_GRAPH_ROWS`).
pub const DIGEST_ROWS: usize = crate::apprentice::tools::MAX_GRAPH_ROWS;
/// Most tags a digest lists.
const DIGEST_TAGS: usize = 64;
/// Most chars of one digest text value.
const DIGEST_CHARS: usize = 128;
/// Most chars of a ref string that had to be escaped.
const REF_CHARS: usize = 512;

/// One canary's count on the entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CanaryDigest {
    /// The canary id.
    pub canary: String,
    /// Hits counted on the entity.
    pub hits: u64,
}

/// The bounded `get_entity` digest of an entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityDigest {
    /// The focused node (its `node` is the ref string).
    pub node: NodeView,
    /// Typed neighbour groups (counts and a capped sample).
    pub neighbors: Vec<NeighborGroupView>,
    /// Pivots.
    pub pivots: Vec<PivotView>,
    /// Reverse-enrichment lines (request nodes only).
    pub enrichment: Vec<String>,
    /// Technologies (`nginx 1.24.0 · Server header · claimed`).
    pub tech: Vec<String>,
    /// The scope reason (`rule *.acme.test`, `excluded by rule …`, `no
    /// rule includes it`), when a scope with an include rule is set.
    pub scope: Option<String>,
    /// First seen, Unix milliseconds.
    pub first_seen: Option<i64>,
    /// Last seen, Unix milliseconds.
    pub last_seen: Option<i64>,
    /// The tools that reported it.
    pub sources: Vec<String>,
    /// Canary counts.
    pub canaries: Vec<CanaryDigest>,
    /// The user's tags (never the note).
    pub tags: Vec<String>,
    /// True while the world is still building (counts are lower bounds).
    pub building: bool,
    /// False when the project holds nothing the ref names: no entity in
    /// the world and no stored row behind it (CQ-20). The caller answers
    /// "not found" then; the node view is only the ref echoed back.
    #[serde(skip)]
    pub held: bool,
}

/// A digest node view: kind word, ref string, label, detail.
fn node_view(n: &EntityNode) -> NodeView {
    NodeView {
        kind: match n.entity.to_node() {
            Some(id) => id.kind().tag().to_owned(),
            None => n.entity.kind_word().to_owned(),
        },
        node: safe_ref(&n.entity.to_string()),
        label: cut(&n.label),
        detail: n.detail.as_deref().map(cut),
    }
}

/// `s` escaped for the agent (control, bidi, zero-width as visible
/// escapes) and cut to [`DIGEST_CHARS`] (the `…` of a cut included: one
/// char is left for it).
fn cut(s: &str) -> String {
    crate::transmuter::selection::escape_display(s.as_bytes(), DIGEST_CHARS - 1)
}

/// True when `c` never reaches the agent raw.
fn needs_escape(c: char) -> bool {
    c.is_control() || crate::http::display::is_hidden_char(c)
}

/// A ref string as is when it is plain text (so it round-trips), else
/// escaped and cut to [`REF_CHARS`].
fn safe_ref(s: &str) -> String {
    if s.chars().any(needs_escape) {
        crate::transmuter::selection::escape_display(s.as_bytes(), REF_CHARS - 1)
    } else {
        s.to_owned()
    }
}

fn millis(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl WorldGraph<'_> {
    /// The `get_entity` digest of `r` (see the module doc).
    pub async fn digest(&self, r: &EntityRef) -> GraphResult<EntityDigest> {
        let view = self.resolve(r).await?;
        let neighbors = self.neighbors(r).await?;
        let pivots = self.pivots(r).await?;
        let enrichment = match r.node() {
            Some(crate::graph::NodeId::Request(id)) => self
                .enrich(*id)
                .await?
                .lines
                .into_iter()
                .map(|a| cut(&a.text))
                .take(DIGEST_ROWS)
                .collect(),
            _ => Vec::new(),
        };
        let card = self.card(r).await?;
        let held = self.holds(r, &view, &neighbors).await?;
        let mut digest = EntityDigest {
            node: node_view(&view.node),
            neighbors: neighbors
                .groups
                .into_iter()
                .take(DIGEST_ROWS)
                .map(|g| NeighborGroupView {
                    edge: cut(g.kind.label()),
                    total: g.total.label(),
                    sample: g.nodes.iter().take(DIGEST_ROWS).map(node_view).collect(),
                })
                .collect(),
            pivots: pivots
                .into_iter()
                .take(DIGEST_ROWS)
                .map(|p| PivotView {
                    group: cut(p.group.label()),
                    label: cut(&p.label),
                    count: p.count.map(|c| cut(&c.label())),
                })
                .collect(),
            enrichment,
            tech: Vec::new(),
            scope: None,
            first_seen: None,
            last_seen: None,
            sources: Vec::new(),
            canaries: Vec::new(),
            tags: Vec::new(),
            building: view.building,
            held,
        };
        for fact in card.facts() {
            match fact {
                EntityFact::Tech(items) => {
                    digest.tech = items
                        .iter()
                        .take(DIGEST_ROWS)
                        .map(|t| {
                            let v = t
                                .version
                                .as_deref()
                                .map(|v| format!(" {v}"))
                                .unwrap_or_default();
                            let claimed = if t.claimed { " · claimed" } else { "" };
                            cut(&format!("{}{v} · {}{claimed}", t.name, t.read_from))
                        })
                        .collect();
                }
                EntityFact::Scope {
                    state,
                    rule,
                    rules_enabled: true,
                } => {
                    digest.scope = Some(cut(&match (state, rule) {
                        (ScopeState::Excluded, Some(r)) => format!("excluded by rule {r}"),
                        (ScopeState::Excluded, None) => "excluded".to_owned(),
                        (ScopeState::In, Some(r)) => format!("rule {r}"),
                        (ScopeState::In, None) => "in scope".to_owned(),
                        (ScopeState::Neither, _) => "no rule includes it".to_owned(),
                    }));
                }
                EntityFact::Seen { first, last, .. } => {
                    digest.first_seen = Some(millis(*first));
                    digest.last_seen = Some(millis(*last));
                }
                EntityFact::Sources(s) => {
                    digest.sources = s.iter().take(DIGEST_ROWS).map(|x| cut(x)).collect();
                }
                EntityFact::Tags(tags) => {
                    digest.tags = tags.iter().take(DIGEST_TAGS).map(|(t, _)| cut(t)).collect();
                }
                // Never the note (spec question 5).
                _ => {}
            }
        }
        if let Some(section) = card.section(super::model::EntitySectionKind::Canary) {
            digest.canaries = section
                .rows
                .iter()
                .filter_map(|row| match row {
                    super::model::EntityRow::Canary(c) => Some(CanaryDigest {
                        canary: cut(&c.canary),
                        hits: c.hits,
                    }),
                    _ => None,
                })
                .take(DIGEST_ROWS)
                .collect();
        }
        Ok(digest)
    }

    /// Whether the project holds what `r` names (CQ-20): an entity (or a
    /// non-empty set) in the world, or, for what the world does not hold,
    /// a stored row behind it. A ref that only parses is not held: the
    /// old derivation labels any well-formed ref, so a label is no proof.
    async fn holds(
        &self,
        r: &EntityRef,
        view: &super::model::EntityView,
        neighbors: &super::model::EntityNeighbors,
    ) -> GraphResult<bool> {
        use super::model::Tracked;
        use crate::graph::NodeId;
        match &view.tracked {
            Tracked::Entity => return Ok(true),
            Tracked::Set(n) if *n > 0 => return Ok(true),
            _ => {}
        }
        // A request, a finding and an insertion point are a stored row (or
        // hang off one): the row decides.
        match r.to_node() {
            Some(n @ (NodeId::Request(_) | NodeId::Finding(_))) => {
                return Ok(self.graph.node(&n).await?.is_some());
            }
            Some(NodeId::InsertionPoint { request, .. }) => {
                return Ok(self.graph.node(&NodeId::Request(request)).await?.is_some());
            }
            // QA-CQ3-T1: `value:a=` (an empty value) is searched as the
            // text `a=`, which any `data=` matches. It is held only when
            // the world holds a param of that name.
            Some(NodeId::ParamValue { name, value }) if value.is_empty() => {
                let named = self
                    .resolve(&EntityRef::from_node(NodeId::ParamName(name)))
                    .await?;
                return Ok(matches!(named.tracked, Tracked::Set(n) if n > 0));
            }
            _ => {}
        }
        // Everything else is held when traffic was observed in it or a
        // stored row (a request, a finding) is linked to it. A neighbour
        // derived from the ref's own text (a service's `on host`, a value's
        // name) proves nothing.
        let observed = view.observed.as_ref().is_some_and(|(_, n)| n.value() > 0);
        let stored = neighbors.groups.iter().flat_map(|g| &g.nodes).any(|n| {
            matches!(
                n.entity.to_node(),
                Some(NodeId::Request(_) | NodeId::Finding(_))
            )
        });
        Ok(observed || stored)
    }
}
