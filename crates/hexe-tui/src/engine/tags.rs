//! Tags on the engine's boundary (TAGS): the tags of history rows and the
//! project's one list of names, which the tags of Map entities share. A
//! row's note is stored here too ([`EngineHandle::note_row`]).
//!
//! Every call runs on a spawned task and answers with one
//! [`EngineNotice::Tags`]. The rows that changed also arrive as
//! [`EngineNotice::HistoryTagged`], for every list that shows them.
//!
//! A rename or a delete covers both stores: history in one transaction,
//! then the Map's entities in one step of the world task. If the second
//! fails the answer says so.

use std::sync::Arc;

use hexe_core::graph::view as graph;
use hexe_core::history::tags::RowTags;
use hexe_core::history::{HistoryId, HistoryStore};

use super::{EngineHandle, EngineNotice, Inner, RequestId};

/// A name of the project's list and how much carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagUse {
    /// The tag.
    pub name: String,
    /// Requests that carry it.
    pub rows: u64,
    /// Map entities that carry it.
    pub entities: usize,
}

/// What a tag call produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagReply {
    /// The rows asked about, with their tags now.
    Rows(Vec<RowTags>),
    /// The project's names, the most recently used first, then those only
    /// the Map has.
    Names(Vec<TagUse>),
    /// This row's note is stored (`None`: it has none now). Every list that
    /// shows the row takes it from here.
    Noted {
        /// The row.
        id: HistoryId,
        /// Its note.
        note: Option<String>,
    },
    /// `from` is `to` now (`None`: gone) on this many rows and entities.
    Retagged {
        /// The tag it was.
        from: String,
        /// The tag it is; `None`: deleted.
        to: Option<String>,
        /// Requests changed.
        rows: usize,
        /// Map entities changed.
        entities: usize,
    },
}

/// Most names [`EngineHandle::known_tags`] gives, whatever is asked.
pub const MAX_KNOWN: usize = 256;

impl EngineHandle {
    /// Adds `names` (as typed) to `rows` and gives those rows' tags. For a
    /// caller without the tags dialog (HEXE's browser): the length,
    /// character and count rules are the store's, so they are the field's.
    pub async fn add_tags(
        &self,
        rows: Vec<HistoryId>,
        names: Vec<String>,
    ) -> Result<Vec<RowTags>, String> {
        let store = self.inner.history.clone().ok_or(NO_HISTORY)?;
        store.tag(rows, names).await.map_err(said)
    }

    /// The project's tag names, the most recently used first, then those
    /// only the Map has: `limit` at most, never more than [`MAX_KNOWN`].
    /// Every one is a name [`Self::add_tags`] takes.
    pub async fn known_tags(&self, limit: usize) -> Result<Vec<String>, String> {
        let store = self.inner.history.clone().ok_or(NO_HISTORY)?;
        let names = all_names(&self.inner, &store).await?.into_iter();
        Ok(names
            .map(|t| t.name)
            .filter(|n| hexe_core::tag::is_valid(n))
            .take(limit.min(MAX_KNOWN))
            .collect())
    }

    /// Adds `names` (as typed) to `rows`.
    pub fn tag_rows(&self, rows: Vec<HistoryId>, names: Vec<String>) -> RequestId {
        self.tag_call(move |_, store| async move {
            let rows = store.tag(rows, names).await.map_err(said)?;
            Ok(TagReply::Rows(rows))
        })
    }

    /// Takes `name` (as stored) off `rows`.
    pub fn untag_rows(&self, rows: Vec<HistoryId>, name: String) -> RequestId {
        self.tag_call(move |_, store| async move {
            let rows = store.untag(rows, name).await.map_err(said)?;
            Ok(TagReply::Rows(rows))
        })
    }

    /// Stores `text` as the note of row `id`; an empty one removes it.
    pub fn note_row(&self, id: HistoryId, text: String) -> RequestId {
        self.tag_call(move |_, store| async move {
            let note = Some(text).filter(|t| !t.is_empty());
            match store.set_comment(id, note.clone()).await.map_err(said)? {
                true => Ok(TagReply::Noted { id, note }),
                false => Err("that request is gone".to_owned()),
            }
        })
    }

    /// The tags of `rows`.
    pub fn row_tags(&self, rows: Vec<HistoryId>) -> RequestId {
        self.tag_call(move |_, store| async move {
            Ok(TagReply::Rows(store.tags_of(rows).await.map_err(said)?))
        })
    }

    /// Every name of the project.
    pub fn tag_names(&self) -> RequestId {
        self.tag_call(|inner, store| async move {
            Ok(TagReply::Names(all_names(&inner, &store).await?))
        })
    }

    /// Renames `from` (as stored) to `to` (as typed) everywhere, or with
    /// `None` deletes it.
    pub fn retag(&self, from: String, to: Option<String>) -> RequestId {
        self.tag_call(move |inner, store| async move {
            let to = to
                .map(|t| hexe_core::tag::normalise(&t))
                .transpose()
                .map_err(|e| e.to_string())?;
            let rows = match &to {
                Some(to) => store.rename_tag(from.clone(), to.clone()).await,
                None => store.delete_tag(from.clone()).await,
            }
            .map_err(said)?;
            let entities = map_retag(&inner, from.clone(), to.clone())
                .await
                .map_err(|e| format!("Changed on requests, not on the Map · {e}"))?;
            Ok(TagReply::Retagged {
                from,
                to,
                rows,
                entities,
            })
        })
    }

    fn tag_call<F>(
        &self,
        work: impl FnOnce(Arc<Inner>, HistoryStore) -> F + Send + 'static,
    ) -> RequestId
    where
        F: std::future::Future<Output = Result<TagReply, String>> + Send + 'static,
    {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let ui = inner.ui.clone();
            let result = match inner.history.clone() {
                Some(store) => work(inner, store).await,
                None => Err(NO_HISTORY.to_owned()),
            };
            ui.deliver(EngineNotice::Tags { request, result }).await;
        });
        request
    }
}

/// Said while there is no history store.
const NO_HISTORY: &str = "history is not available";

/// Every name with what carries it. Without the Map (still loading, busy)
/// its own names are missing from the list, no more.
async fn all_names(inner: &Inner, store: &HistoryStore) -> Result<Vec<TagUse>, String> {
    let named = store.tag_names().await.map_err(said)?.into_iter();
    let mut out: Vec<TagUse> = named
        .map(|t| TagUse {
            name: t.name,
            rows: t.rows,
            entities: 0,
        })
        .collect();
    for (name, entities) in map_names(inner).await.unwrap_or_default() {
        match out.iter_mut().find(|t| t.name == name) {
            Some(t) => t.entities = entities,
            None => out.push(TagUse {
                name,
                rows: 0,
                entities,
            }),
        }
    }
    Ok(out)
}

fn said(e: hexe_core::history::HistoryError) -> String {
    e.to_string()
}

/// The Map's names and how many entities carry each.
async fn map_names(inner: &Inner) -> Option<Vec<(String, usize)>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let queued = inner.world.submit_covered(move |world, _| {
        let names = graph::tag_names(world);
        let counted = names
            .into_iter()
            .map(|n| (graph::tagged_entities(world, &n), n))
            .map(|(count, name)| (name, count))
            .collect();
        let _ = tx.send(counted);
        hexe_core::graph::world::Commands::new()
    });
    if !queued {
        return None;
    }
    rx.await.ok()
}

async fn map_retag(inner: &Inner, from: String, to: Option<String>) -> Result<usize, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let queued = inner.world.submit_covered(move |world, coverage| {
        let plan = graph::plan_retag(world, &coverage.overlay, &from, to.as_deref());
        let (commands, answer) = match plan {
            Ok((commands, n)) => (commands, Ok(n)),
            Err(e) => (hexe_core::graph::world::Commands::new(), Err(e.to_string())),
        };
        let _ = tx.send(answer);
        commands
    });
    if !queued {
        return Err("the graph is busy, try again".to_owned());
    }
    rx.await
        .unwrap_or_else(|_| Err("the graph stopped before saving".to_owned()))
}

/// Puts a tag just set on a Map entity at the top of the names.
pub(super) async fn note_map_tag(inner: &Inner, tag: String) {
    if let Some(store) = inner.history.clone() {
        if let Err(e) = store.use_tag_name(tag).await {
            tracing::debug!(error = %e, "a Map tag was not added to the list of names");
        }
    }
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
