//! The piece store under the history (schema v9, `docs/design/piece-store.md`).
//!
//! A stored message is a *recipe* ([`crate::pieces::encode_recipe`]): the
//! row ids of its head-line pieces (`head_pieces`) and of its body pieces
//! (`pieces`), in message order. Pieces are immutable and content-addressed
//! (SHA-256 of the raw bytes), shared between messages and reference
//! counted; reassembly is concatenation, so the bytes read back are the
//! bytes stored.
//!
//! - [`PieceTx`] is the write side inside one transaction: it cuts a
//!   message, finds or inserts its pieces, and keeps the reference counts
//!   exact (increments and decrements are gathered per transaction and
//!   written once per piece by [`PieceTx::flush`]).
//! - [`PieceCache`] remembers `piece id → row id` on the writer, so the
//!   header lines every exchange repeats never reach the index. It only
//!   ever learns from committed transactions ([`PieceTx::finish`]) and is
//!   emptied when a transaction fails.
//! - **Packing is deferred.** An insert stores a new body piece as it came
//!   and never compresses: packing costs more than everything else an
//!   insert does. The piece's `codec` says where it stands:
//!   [`CODEC_RAW`] (final: the rules exclude it, or packing was tried and
//!   did not pay), [`CODEC_ZSTD`], or [`CODEC_PENDING`] (raw, not tried
//!   yet). The pending rows are the to-do list, found through the partial
//!   index `pieces_pending`, so it survives a quit or a crash and costs
//!   nothing when empty. [`pending_batch`], [`pack_batch`] and
//!   [`apply_packed`] are the three steps of the packer the store runs
//!   behind its inserts (read a batch, pack it outside every lock, write
//!   it back in one short transaction). Packing changes how a piece is
//!   stored, never what it is: its id, hash, length and reference count
//!   stay, so recipes, the writer's cache and cached search results are
//!   untouched by it. A reader takes `codec` and `bytes` from one row, so
//!   it sees a piece before or after, never half.
//! - [`read_recipe`] / [`read_prefix`] are the read side. The file is
//!   untrusted: a recipe that does not decode, a missing piece, a piece
//!   that does not unpack to its recorded length or a message that does not
//!   add up to its row's recorded length is [`HistoryError::Corrupt`] for
//!   that read, never a panic and never other bytes.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use rusqlite::{params, Connection};

use super::{HistoryError, HistoryResult};
use crate::pieces::codec::hint_for;
use crate::pieces::template::{locate, split, Anchor, MIN_SPLIT};
use crate::pieces::{
    cut_message, decode_recipe, default_workers, encode_recipe, pack, unpack_exact, Codec,
    CutParams, PackHint, PackParams, PieceId, PieceKind,
};

/// How the store cuts and packs messages: the one place the sizes live.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreParams {
    /// Body piece sizes (text 4 KiB average, binary 16 KiB average).
    pub cut: CutParams,
    /// When a body piece is compressed (64 B, 10 %).
    pub pack: PackParams,
}

/// Average text body piece.
pub(crate) const TEXT_AVG: usize = 4 * 1024;
/// Average binary body piece.
pub(crate) const BINARY_AVG: usize = 16 * 1024;

/// The store's cut and pack rules (design §4). The sizes are not an
/// on-disk format: a recipe names its pieces, so they can change later.
// Both averages are constants: powers of two between 64 B and 64 KiB,
// which is all `with_avgs` asks for (pinned by `store_params_are_valid`).
#[allow(clippy::expect_used)]
pub(crate) fn store_params() -> &'static StoreParams {
    static PARAMS: LazyLock<StoreParams> = LazyLock::new(|| StoreParams {
        cut: CutParams::with_avgs(TEXT_AVG, BINARY_AVG).expect("constant piece sizes are valid"),
        pack: PackParams::default(),
    });
    &PARAMS
}

/// Most pieces one recipe may name (a damaged recipe is refused before
/// anything is allocated for it).
pub(crate) const MAX_RECIPE_PIECES: usize = 4 * 1024 * 1024;

/// Most entries of each map of a [`PieceCache`] (about 64 B each).
const CACHE_ENTRIES: usize = 1 << 16;

/// Ids per batched reference-count statement.
const REF_BATCH: usize = 16;

/// A damaged-store error for one read: [`HistoryError::Corrupt`] carrying
/// `what` (a fixed text, never traffic).
pub(crate) fn damaged(what: &'static str) -> HistoryError {
    HistoryError::Corrupt(rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
        Some(what.to_owned()),
    ))
}

/// A search key for a piece: head-line and body pieces live in two tables,
/// so the row id is tagged with its table.
pub(crate) const fn head_key(id: u64) -> u64 {
    id << 1
}

/// See [`head_key`].
pub(crate) const fn body_key(id: u64) -> u64 {
    (id << 1) | 1
}

/// The writer's memory of `piece id → row id`, per table. Bounded: a full
/// map is emptied (the index answers until it fills again).
#[derive(Debug, Default)]
pub(crate) struct PieceCache {
    head: HashMap<PieceId, i64>,
    body: HashMap<PieceId, i64>,
    /// Template refinement (PS4): endpoint → the body pieces (row id,
    /// length) of its last response with a body. Starts empty at open and
    /// learns from committed inserts; bounded like the maps above.
    templates: HashMap<PieceId, Vec<(i64, usize)>>,
    /// Body pieces named by `templates`, all endpoints together.
    template_pieces: usize,
    /// Test hook: template bytes read back by committed transactions.
    #[cfg(test)]
    pub(crate) template_read: u64,
}

/// Most endpoints the template map remembers.
const TEMPLATE_ENDPOINTS: usize = 4096;
/// Most body pieces of a remembered response (a longer one is not used as
/// a template).
const TEMPLATE_PIECES: usize = 256;
/// Most body pieces the template map names in all (16 B each).
const TEMPLATE_PIECES_ALL: usize = 1 << 16;
/// Longest template region read back to compare a new region with.
const TEMPLATE_READ: usize = 256 * 1024;
/// Most template bytes one message may read back and copy in all
/// (QA-PS4-1); past it the rest of the message is cut plainly.
const TEMPLATE_BUDGET: usize = 8 * 1024 * 1024;
/// Template bytes a message may read beyond twice its body: the two whole
/// pieces at the edges of a region (64 KiB is the store's largest piece).
const TEMPLATE_SLACK: usize = 128 * 1024;

impl PieceCache {
    /// Forgets everything (after a failed transaction or a clear).
    pub(crate) fn clear(&mut self) {
        self.head.clear();
        self.body.clear();
        self.templates.clear();
        self.template_pieces = 0;
    }

    /// Remembers `body` as the template of `endpoint`, within the caps (a
    /// full map is emptied).
    fn learn_template(&mut self, endpoint: PieceId, body: Vec<(i64, usize)>) {
        if let Some(old) = self.templates.remove(&endpoint) {
            self.template_pieces = self.template_pieces.saturating_sub(old.len());
        }
        if self.templates.len() >= TEMPLATE_ENDPOINTS
            || self.template_pieces.saturating_add(body.len()) > TEMPLATE_PIECES_ALL
        {
            self.templates.clear();
            self.template_pieces = 0;
        }
        self.template_pieces += body.len();
        self.templates.insert(endpoint, body);
    }

    /// Takes what a committed transaction learned.
    pub(crate) fn apply(&mut self, done: PieceChanges) {
        if done.all_gone {
            self.clear();
        }
        for (endpoint, body) in done.templates {
            self.learn_template(endpoint, body);
        }
        #[cfg(test)]
        {
            self.template_read += done.template_read;
        }
        for id in &done.gone_head {
            self.head.remove(id);
        }
        for id in &done.gone_body {
            self.body.remove(id);
        }
        for (map, new) in [(&mut self.head, done.head), (&mut self.body, done.body)] {
            if map.len().saturating_add(new.len()) > CACHE_ENTRIES {
                map.clear();
            }
            map.extend(new.into_iter().take(CACHE_ENTRIES));
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.head.len() + self.body.len()
    }
}

/// What a transaction did to the pieces, for [`PieceCache::apply`] once it
/// has committed.
#[derive(Debug, Default)]
pub(crate) struct PieceChanges {
    head: Vec<(PieceId, i64)>,
    body: Vec<(PieceId, i64)>,
    gone_head: Vec<PieceId>,
    gone_body: Vec<PieceId>,
    /// Every piece was removed: the cache starts over.
    all_gone: bool,
    /// New body pieces left to the packer.
    pub(crate) pending: u64,
    /// Endpoint templates learned (PS4), last one per endpoint.
    templates: Vec<(PieceId, Vec<(i64, usize)>)>,
    /// Test hook: template bytes read back.
    #[cfg(test)]
    template_read: u64,
}

/// A piece used by the running transaction.
#[derive(Debug, Clone, Copy)]
struct Touched {
    /// Its row.
    id: i64,
    /// References gained in this transaction and not written yet.
    add: i64,
}

/// `pieces.codec`: stored raw, for good.
pub(crate) const CODEC_RAW: i64 = 0;
/// `pieces.codec`: one zstd frame.
pub(crate) const CODEC_ZSTD: i64 = 1;
/// `pieces.codec`: stored raw, packing not tried yet (read exactly like
/// [`CODEC_RAW`]).
pub(crate) const CODEC_PENDING: i64 = 2;

/// Most pieces the packer takes in one batch.
pub(crate) const PACK_BATCH_PIECES: usize = 128;
/// Most raw bytes the packer takes in one batch (the last piece may pass
/// it).
pub(crate) const PACK_BATCH_BYTES: usize = 2 * 1024 * 1024;

/// A message cut and hashed: its pieces in order.
pub(crate) struct Plan {
    pieces: Vec<(PieceKind, PieceId, Range<usize>)>,
    /// Where the head ends by the parser's rule, and where the body pieces
    /// start (for the pack hint).
    head_end: usize,
    body_start: usize,
    /// The length of the message the plan was made for.
    len: usize,
}

impl Plan {
    /// Cuts and hashes `message`.
    pub(crate) fn of(message: &[u8]) -> Self {
        let cut = cut_message(message, &store_params().cut);
        let (head_end, body_start) = (cut.head_end(), cut.body_start());
        let pieces = cut
            .map(|piece| {
                // `cut_message` yields ranges inside `message`.
                let raw = message.get(piece.range.clone()).unwrap_or_default();
                (piece.kind, PieceId::of(raw), piece.range)
            })
            .collect();
        Self {
            pieces,
            head_end,
            body_start,
            len: message.len(),
        }
    }

    /// The pack hint of the message the plan is for.
    fn hint(&self, message: &[u8]) -> PackHint {
        hint_for(
            message.get(..self.head_end).unwrap_or(message),
            message.get(self.body_start..).unwrap_or_default(),
        )
    }
}

/// What [`work_ahead`] did for a batch of messages: one plan per message,
/// in order.
#[derive(Default)]
pub(crate) struct Ahead {
    pub(crate) plans: Vec<Plan>,
}

/// Fewest messages for cutting and hashing on worker threads.
const AHEAD_MESSAGES: usize = 16;
/// Raw bytes to pack per worker thread, at least: starting a thread costs
/// more than packing a few pieces.
const PACK_THREAD_BYTES: usize = 16 * 1024;

/// Runs `f` over `items` on up to `workers` threads (the calling thread is
/// one of them). A result is `None` only when a worker failed; the caller
/// does that item's work itself.
fn par_map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let workers = workers.min(items.len());
    if workers <= 1 {
        return items.iter().map(|item| Some(f(item))).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else { break };
            done.push((at, f(item)));
        }
        done
    };
    let mut out: Vec<Option<R>> = items.iter().map(|_| None).collect();
    let parts = std::thread::scope(|scope| {
        let spawned: Vec<_> = (1..workers).map(|_| scope.spawn(work)).collect();
        let mut parts = vec![work()];
        // A worker that panicked leaves its items to the caller.
        parts.extend(spawned.into_iter().filter_map(|h| h.join().ok()));
        parts
    });
    for (at, r) in parts.into_iter().flatten() {
        if let Some(slot) = out.get_mut(at) {
            *slot = Some(r);
        }
    }
    out
}

/// Does the CPU work of storing `messages` before their transaction, and
/// on several threads for a batch: cuts and hashes each message. The write
/// lock is not held for it.
pub(crate) fn work_ahead(messages: &[&[u8]]) -> Ahead {
    let workers = if messages.len() >= AHEAD_MESSAGES {
        default_workers().min(messages.len() / (AHEAD_MESSAGES / 2))
    } else {
        1
    };
    let plans = par_map(messages, workers, |m| Plan::of(m))
        .into_iter()
        .zip(messages)
        .map(|(plan, m)| plan.unwrap_or_else(|| Plan::of(m)))
        .collect();
    Ahead { plans }
}

/// A body piece waiting to be packed, as [`pending_batch`] read it.
pub(crate) struct PendingPiece {
    id: i64,
    bytes: Vec<u8>,
    /// Its recorded length is its length. A row where it is not is damage
    /// (every read of it fails); the packer settles it without packing.
    sound: bool,
}

/// What became of a pending piece: its row id and, when packing paid, the
/// frame.
pub(crate) type PackedPiece = (i64, Option<Vec<u8>>);

/// Reads the next pieces waiting to be packed: at most
/// [`PACK_BATCH_PIECES`] and about [`PACK_BATCH_BYTES`].
pub(crate) fn pending_batch(conn: &Connection) -> HistoryResult<Vec<PendingPiece>> {
    // The literal `2` lets the planner use the partial index.
    let mut stmt = conn
        .prepare_cached("SELECT id, len, bytes FROM pieces WHERE codec = 2 ORDER BY id LIMIT ?")?;
    let limit = i64::try_from(PACK_BATCH_PIECES).unwrap_or(i64::MAX);
    let mut rows = stmt.query([limit])?;
    let mut out = Vec::new();
    let mut held = 0usize;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let len: i64 = row.get(1)?;
        // Anything that is not bytes, or absurdly long, is settled raw.
        let bytes = row.get_ref(2)?.as_blob().unwrap_or_default();
        let sound = usize::try_from(len).is_ok_and(|l| l == bytes.len())
            && bytes.len() <= crate::pieces::chunk::MAX_PIECE;
        let bytes = if sound { bytes.to_vec() } else { Vec::new() };
        held = held.saturating_add(bytes.len());
        out.push(PendingPiece { id, bytes, sound });
        if held >= PACK_BATCH_BYTES {
            break;
        }
    }
    Ok(out)
}

/// Packs a batch by the store's rules, on worker threads when there is
/// enough of it; holds no lock. `stop` is asked before each piece: the
/// pieces after a `true` are left out (they stay pending). A piece whose
/// packing failed is settled raw, so it is not tried for ever.
pub(crate) fn pack_batch(
    batch: &[PendingPiece],
    stop: &(dyn Fn() -> bool + Sync),
) -> Vec<PackedPiece> {
    let bytes: usize = batch.iter().map(|p| p.bytes.len()).sum();
    let workers = default_workers().min(bytes / PACK_THREAD_BYTES).max(1);
    let rules = &store_params().pack;
    let done = par_map(batch, workers, |piece| {
        if stop() {
            return None;
        }
        if !piece.sound {
            return Some(None);
        }
        // Eligible by the rules already (that is what pending means).
        let (stored, codec) = pack(&piece.bytes, PackHint::Unknown, rules);
        Some(matches!(codec, Codec::Zstd).then(|| stored.into_owned()))
    });
    batch
        .iter()
        .zip(done)
        .filter_map(|(piece, done)| match done {
            // A worker that failed: settled raw.
            None => Some((piece.id, None)),
            Some(None) => None,
            Some(Some(frame)) => Some((piece.id, frame)),
        })
        .collect()
}

/// Writes a packed batch back, inside the caller's transaction: a piece
/// becomes zstd, or raw for good. Only a row that is still pending is
/// touched (one collected meanwhile is not there, and ids are never
/// reused); reference counts, hashes and lengths are not. Returns how
/// many pieces were packed and how many were settled in all.
pub(crate) fn apply_packed(conn: &Connection, done: &[PackedPiece]) -> HistoryResult<(u64, u64)> {
    let mut zstd =
        conn.prepare_cached("UPDATE pieces SET codec = 1, bytes = ?1 WHERE id = ?2 AND codec = 2")?;
    let mut raw = conn.prepare_cached("UPDATE pieces SET codec = 0 WHERE id = ?1 AND codec = 2")?;
    let (mut packed, mut settled) = (0u64, 0u64);
    for (id, frame) in done {
        let changed = match frame {
            Some(frame) => {
                let n = zstd.execute(params![frame, id])?;
                packed += n as u64;
                n
            }
            None => raw.execute([id])?,
        };
        settled += changed as u64;
    }
    Ok((packed, settled))
}

/// The pieces' write side inside one transaction (see the module text).
pub(crate) struct PieceTx<'a> {
    conn: &'a Connection,
    cache: &'a PieceCache,
    head: HashMap<PieceId, Touched>,
    body: HashMap<PieceId, Touched>,
    /// References dropped in this transaction, by row id.
    drop_head: HashMap<i64, i64>,
    drop_body: HashMap<i64, i64>,
    gone_head: Vec<PieceId>,
    gone_body: Vec<PieceId>,
    all_gone: bool,
    /// Scratch: the piece ids of the message being stored.
    ids_head: Vec<u64>,
    ids_body: Vec<u64>,
    /// New body pieces this transaction left to the packer.
    pending: u64,
    /// Endpoint templates learned in this transaction (PS4), at most
    /// [`TEMPLATE_ENDPOINTS`] (more are not learned).
    templates: HashMap<PieceId, Vec<(i64, usize)>>,
    /// Test hook: template bytes read back in this transaction.
    #[cfg(test)]
    template_read: u64,
    /// Scratch: the lengths of the body pieces of the message being stored.
    body_lens: Vec<usize>,
    /// Test hook: every prefix lookup behaves as if this many other pieces
    /// shared the 8-byte prefix (they are compared by their whole hash).
    #[cfg(test)]
    pub(crate) lookups: u64,
}

impl<'a> PieceTx<'a> {
    /// The write side for the transaction on `conn`, reading `cache`.
    pub(crate) fn new(conn: &'a Connection, cache: &'a PieceCache) -> Self {
        Self {
            conn,
            cache,
            head: HashMap::new(),
            body: HashMap::new(),
            drop_head: HashMap::new(),
            drop_body: HashMap::new(),
            gone_head: Vec::new(),
            gone_body: Vec::new(),
            all_gone: false,
            ids_head: Vec::new(),
            ids_body: Vec::new(),
            pending: 0,
            templates: HashMap::new(),
            body_lens: Vec::new(),
            #[cfg(test)]
            template_read: 0,
            #[cfg(test)]
            lookups: 0,
        }
    }

    /// Stores `message`: cuts it, finds or inserts each piece, counts one
    /// reference per use, and returns its recipe.
    pub(crate) fn store_message(&mut self, message: &[u8]) -> HistoryResult<Vec<u8>> {
        self.store_planned(message, None, None)
    }

    /// [`Self::store_message`] with the cutting and hashing done before
    /// ([`work_ahead`]); a plan made for a message of another length is
    /// not used. A response passes its request's `endpoint`
    /// ([`endpoint_key`]): its new body pieces are then refined against
    /// the endpoint's previous response (template refinement, PS4), and it
    /// becomes the endpoint's template.
    pub(crate) fn store_planned(
        &mut self,
        message: &[u8],
        plan: Option<Plan>,
        endpoint: Option<PieceId>,
    ) -> HistoryResult<Vec<u8>> {
        let plan = match plan {
            Some(plan) if plan.len == message.len() => plan,
            _ => Plan::of(message),
        };
        // Worked out for the first new body piece (or the template).
        let mut hint: Option<PackHint> = None;
        let template = endpoint
            .and_then(|e| {
                self.templates
                    .get(&e)
                    .or_else(|| self.cache.templates.get(&e))
                    .cloned()
            })
            // A compressed body (gzip and the like) differs throughout
            // after its first change: not refined.
            .filter(|_| *hint.get_or_insert_with(|| plan.hint(message)) != PackHint::Compressed);
        let mut reads = TemplateReads::new(message.len().saturating_sub(plan.body_start));
        self.ids_head.clear();
        self.ids_body.clear();
        self.body_lens.clear();
        let first_body = plan
            .pieces
            .iter()
            .position(|p| p.0 == PieceKind::Body)
            .unwrap_or(plan.pieces.len());
        let mut i = 0;
        while let Some((kind, pid, range)) = plan.pieces.get(i) {
            // The plan's ranges lie inside `message`.
            let raw = message.get(range.clone()).unwrap_or_default();
            let pid = *pid;
            i += 1;
            if *kind == PieceKind::Head {
                let id = self.head_piece(pid, raw)?;
                self.ids_head.push(id);
                continue;
            }
            if let Some(id) = self.known(pid, false)? {
                self.ids_body.push(id);
                self.body_lens.push(raw.len());
                continue;
            }
            let Some(template) = template.as_deref() else {
                let id = self.new_body(pid, raw, message, &plan, &mut hint)?;
                self.ids_body.push(id);
                self.body_lens.push(raw.len());
                continue;
            };
            // A region: the run of new body pieces from here, up to the
            // next stored one (the right anchor).
            let start = i - 1;
            let mut right = None;
            while let Some((_, next, _)) = plan.pieces.get(i) {
                if let Some(id) = self.peek_body(*next)? {
                    right = Some(id);
                    break;
                }
                i += 1;
            }
            let run = plan.pieces.get(start..i).unwrap_or_default();
            let left = (start > first_body)
                .then(|| self.ids_body.last().copied())
                .flatten();
            match self.refine(message, &plan, run, left, right, template, &mut reads)? {
                Some(parts) => {
                    for part in parts {
                        let raw = message.get(part).unwrap_or_default();
                        let pid = PieceId::of(raw);
                        let id = match self.known(pid, false)? {
                            Some(id) => id,
                            None => self.new_body(pid, raw, message, &plan, &mut hint)?,
                        };
                        self.ids_body.push(id);
                        self.body_lens.push(raw.len());
                    }
                }
                None => {
                    for (_, pid, range) in run {
                        let raw = message.get(range.clone()).unwrap_or_default();
                        // Not stored before this run: only a repeat inside
                        // it is known (to this transaction).
                        let id = match self.body.get_mut(pid) {
                            Some(t) => {
                                t.add += 1;
                                t.id.unsigned_abs()
                            }
                            None => self.new_body(*pid, raw, message, &plan, &mut hint)?,
                        };
                        self.ids_body.push(id);
                        self.body_lens.push(raw.len());
                    }
                }
            }
        }
        #[cfg(test)]
        {
            self.template_read += reads.spent as u64;
        }
        if let Some(endpoint) = endpoint {
            // A response without a body (a 304, a redirect) keeps the
            // endpoint's template. The map holds one entry an endpoint and
            // stops learning new endpoints at the cache's cap.
            let room =
                self.templates.len() < TEMPLATE_ENDPOINTS || self.templates.contains_key(&endpoint);
            if room && (1..=TEMPLATE_PIECES).contains(&self.ids_body.len()) {
                let body = self
                    .ids_body
                    .iter()
                    .zip(&self.body_lens)
                    .map(|(&id, &len)| (i64::try_from(id).unwrap_or(i64::MAX), len))
                    .collect();
                self.templates.insert(endpoint, body);
            }
        }
        encode_recipe(&self.ids_head, &self.ids_body)
            .map_err(|_| damaged("a piece row id does not fit a recipe"))
    }

    /// Inserts new body piece `pid` (bytes `raw` of `message`) as it came;
    /// the packer takes it from there unless the rules rule it out already.
    fn new_body(
        &mut self,
        pid: PieceId,
        raw: &[u8],
        message: &[u8],
        plan: &Plan,
        hint: &mut Option<PackHint>,
    ) -> HistoryResult<u64> {
        let hint = *hint.get_or_insert_with(|| plan.hint(message));
        let min_len = store_params().pack.min_len.max(1);
        let tag = if hint == PackHint::Compressed || raw.len() < min_len {
            CODEC_RAW
        } else {
            CODEC_PENDING
        };
        self.insert_body(pid, raw, tag)
    }

    /// The new cut of a region of new body pieces (`run`, between the
    /// stored pieces `left` and `right`; `None` is the edge of the body)
    /// against the endpoint's `template`, as message ranges; `None` when
    /// it is the plain cut, the template cannot be read back or the
    /// message's template budget (`reads`) is spent.
    #[allow(clippy::too_many_arguments)]
    fn refine(
        &self,
        message: &[u8],
        plan: &Plan,
        run: &[(PieceKind, PieceId, Range<usize>)],
        left: Option<u64>,
        right: Option<u64>,
        template: &[(i64, usize)],
        reads: &mut TemplateReads,
    ) -> HistoryResult<Option<Vec<Range<usize>>>> {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            return Ok(None);
        };
        if reads.done {
            return Ok(None);
        }
        let (a, b) = (first.2.start, last.2.end);
        let anchor = |id: Option<u64>| id.and_then(|id| i64::try_from(id).ok());
        let (left, right) = (anchor(left), anchor(right));
        let span = locate(
            template,
            left.as_ref().map_or(Anchor::Edge, Anchor::Piece),
            right.as_ref().map_or(Anchor::Edge, Anchor::Piece),
            a.saturating_sub(plan.body_start),
            b.saturating_sub(a),
        );
        let Some(span) = span.filter(|s| s.range.len() <= TEMPLATE_READ) else {
            return Ok(None);
        };
        let Some(old) = reads.read(self.conn, template, span.range.clone())? else {
            return Ok(None);
        };
        let Some(new) = message.get(a..b) else {
            return Ok(None);
        };
        let inner: Vec<usize> = run.iter().skip(1).map(|p| p.2.start - a).collect();
        Ok(split(new, &inner, &old, &span.cuts, MIN_SPLIT).map(|s| {
            s.parts
                .into_iter()
                .map(|r| a + r.start..a + r.end)
                .collect()
        }))
    }

    /// The row of body piece `pid` if it is stored, without counting a
    /// reference (the caller stores it next and counts it then).
    fn peek_body(&mut self, pid: PieceId) -> HistoryResult<Option<u64>> {
        if let Some(t) = self.body.get(&pid) {
            return Ok(Some(t.id.unsigned_abs()));
        }
        let id = match self.cache.body.get(&pid) {
            Some(&id) => Some(id),
            None => lookup(self.conn, &pid, false)?,
        };
        Ok(id.map(|id| {
            self.body.insert(pid, Touched { id, add: 0 });
            id.unsigned_abs()
        }))
    }

    /// The row of head-line piece `pid`, inserted (and indexed) when new.
    fn head_piece(&mut self, pid: PieceId, raw: &[u8]) -> HistoryResult<u64> {
        if let Some(id) = self.known(pid, true)? {
            return Ok(id);
        }
        self.conn
            .prepare_cached("INSERT INTO head_pieces (hash, refcount, bytes) VALUES (?, 1, ?)")?
            .execute(params![pid.as_bytes().as_slice(), raw])?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .prepare_cached("INSERT INTO head_fts (rowid, line) VALUES (?, ?)")?
            .execute(params![id, head_fts_text(raw)])?;
        self.head.insert(pid, Touched { id, add: 0 });
        Ok(id.unsigned_abs())
    }

    /// Inserts body piece `pid` as it came, with codec `tag`.
    fn insert_body(&mut self, pid: PieceId, raw: &[u8], tag: i64) -> HistoryResult<u64> {
        self.conn
            .prepare_cached(
                "INSERT INTO pieces (hash, codec, len, refcount, bytes) VALUES (?, ?, ?, 1, ?)",
            )?
            .execute(params![
                pid.as_bytes().as_slice(),
                tag,
                i64::try_from(raw.len()).unwrap_or(i64::MAX),
                raw
            ])?;
        if tag == CODEC_PENDING {
            self.pending += 1;
        }
        let id = self.conn.last_insert_rowid();
        self.body.insert(pid, Touched { id, add: 0 });
        Ok(id.unsigned_abs())
    }

    /// The row of a piece that exists already, counting one more reference
    /// to it: from this transaction, the writer's cache, or the index.
    fn known(&mut self, pid: PieceId, head: bool) -> HistoryResult<Option<u64>> {
        let (touched, cache) = if head {
            (&mut self.head, &self.cache.head)
        } else {
            (&mut self.body, &self.cache.body)
        };
        if let Some(t) = touched.get_mut(&pid) {
            t.add += 1;
            return Ok(Some(t.id.unsigned_abs()));
        }
        let id = match cache.get(&pid) {
            Some(&id) => Some(id),
            None => {
                #[cfg(test)]
                {
                    self.lookups += 1;
                }
                lookup(self.conn, &pid, head)?
            }
        };
        let Some(id) = id else {
            return Ok(None);
        };
        touched.insert(pid, Touched { id, add: 1 });
        Ok(Some(id.unsigned_abs()))
    }

    /// Drops the references a stored recipe holds (a deleted or replaced
    /// message). A recipe that does not decode releases nothing: the row
    /// can still be deleted, at worst its pieces stay.
    pub(crate) fn release(&mut self, recipe: &[u8]) {
        let Ok((ids, head)) = decode_recipe(recipe, MAX_RECIPE_PIECES) else {
            return;
        };
        for (at, id) in ids.into_iter().enumerate() {
            let Ok(id) = i64::try_from(id) else { continue };
            let map = if at < head {
                &mut self.drop_head
            } else {
                &mut self.drop_body
            };
            *map.entry(id).or_insert(0) += 1;
        }
    }

    /// Writes the gathered reference counts: gains first, then losses, so a
    /// piece a replaced message still uses is never collected in between.
    /// A piece left without a reference is removed (with its index row).
    pub(crate) fn flush(&mut self) -> HistoryResult<()> {
        for head in [true, false] {
            let table = if head { "head_pieces" } else { "pieces" };
            let touched = if head { &mut self.head } else { &mut self.body };
            // Group the pieces by how much they gained (nearly always 1).
            let mut by_add: HashMap<i64, Vec<i64>> = HashMap::new();
            for t in touched.values_mut().filter(|t| t.add > 0) {
                by_add.entry(t.add).or_default().push(t.id);
                t.add = 0;
            }
            for (add, ids) in by_add {
                add_refs(self.conn, table, add, &ids)?;
            }
            let dropped = if head {
                std::mem::take(&mut self.drop_head)
            } else {
                std::mem::take(&mut self.drop_body)
            };
            if dropped.is_empty() {
                continue;
            }
            let mut dec = self.conn.prepare_cached(&format!(
                "UPDATE {table} SET refcount = refcount - ?1 WHERE id = ?2 \
                 RETURNING refcount, hash"
            ))?;
            let mut del = self
                .conn
                .prepare_cached(&format!("DELETE FROM {table} WHERE id = ?"))?;
            for (id, n) in dropped {
                let mut rows = dec.query(params![n, id])?;
                // A recipe naming a missing piece: nothing to release.
                let Some(row) = rows.next()? else { continue };
                let left: i64 = row.get(0)?;
                if left > 0 {
                    continue;
                }
                let hash = row
                    .get_ref(1)?
                    .as_blob()
                    .ok()
                    .and_then(|h| <[u8; 32]>::try_from(h).ok());
                drop(rows);
                del.execute([id])?;
                if head {
                    self.conn
                        .prepare_cached("DELETE FROM head_fts WHERE rowid = ?")?
                        .execute([id])?;
                }
                if let Some(hash) = hash {
                    let pid = PieceId(hash);
                    if head {
                        self.head.remove(&pid);
                        self.gone_head.push(pid);
                    } else {
                        self.body.remove(&pid);
                        self.gone_body.push(pid);
                    }
                }
            }
        }
        Ok(())
    }

    /// The transaction emptied the piece tables (a clear): nothing it
    /// touched or the cache knows exists any more.
    pub(crate) fn forget_all(&mut self) {
        self.head.clear();
        self.body.clear();
        self.drop_head.clear();
        self.drop_body.clear();
        self.templates.clear();
        self.all_gone = true;
    }

    /// What the transaction did, for the cache once it has committed. Call
    /// after [`Self::flush`].
    pub(crate) fn finish(self) -> PieceChanges {
        PieceChanges {
            head: self.head.into_iter().map(|(k, t)| (k, t.id)).collect(),
            body: self.body.into_iter().map(|(k, t)| (k, t.id)).collect(),
            gone_head: self.gone_head,
            gone_body: self.gone_body,
            all_gone: self.all_gone,
            pending: self.pending,
            templates: self.templates.into_iter().collect(),
            #[cfg(test)]
            template_read: self.template_read,
        }
    }
}

/// The text of a head-line piece as the head index holds it: lossy UTF-8
/// without the line terminator (an indexed needle never holds a line
/// break, see `HistoryQuery`'s text filter).
pub(crate) fn head_fts_text(raw: &[u8]) -> std::borrow::Cow<'_, str> {
    let line = raw.strip_suffix(b"\n").unwrap_or(raw);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    String::from_utf8_lossy(line)
}

/// The template reads of one message (QA-PS4-1): each template piece is
/// read and decoded at most once, and the bytes read plus the bytes copied
/// out stay within a budget of twice the body plus [`TEMPLATE_SLACK`], at
/// most [`TEMPLATE_BUDGET`]. Past it, or after a piece that cannot be read
/// back, the rest of the message is cut plainly (never an error).
struct TemplateReads {
    /// Template piece index → its bytes.
    pieces: HashMap<usize, Vec<u8>>,
    /// Budget left.
    left: usize,
    /// Bytes charged so far.
    spent: usize,
    /// No more refinement for this message.
    done: bool,
}

impl TemplateReads {
    /// The reads of a message whose body is `body_len` bytes long.
    fn new(body_len: usize) -> Self {
        Self {
            pieces: HashMap::new(),
            left: body_len
                .saturating_mul(2)
                .saturating_add(TEMPLATE_SLACK)
                .min(TEMPLATE_BUDGET),
            spent: 0,
            done: false,
        }
    }

    /// Charges `n` bytes; `false` (and done) when the budget cannot.
    fn charge(&mut self, n: usize) -> bool {
        if n > self.left {
            self.done = true;
            return false;
        }
        self.left -= n;
        self.spent += n;
        true
    }

    /// Bytes `range` of a template's body (its pieces, `(row id, length)`
    /// in order), from the body pieces that cover it. `None` when the
    /// budget is spent or a piece is gone, damaged or not its remembered
    /// length (a template is only a hint).
    fn read(
        &mut self,
        conn: &Connection,
        template: &[(i64, usize)],
        range: Range<usize>,
    ) -> HistoryResult<Option<Vec<u8>>> {
        let mut covering = Vec::new();
        let mut at = 0usize;
        for (index, &(id, len)) in template.iter().enumerate() {
            let end = at.saturating_add(len);
            if end > range.start && at < range.end {
                covering.push((index, id, len, at));
            }
            if end >= range.end {
                break;
            }
            at = end;
        }
        let mut stmt = conn.prepare_cached("SELECT codec, len, bytes FROM pieces WHERE id = ?")?;
        for &(index, id, len, _) in &covering {
            if self.pieces.contains_key(&index) {
                continue;
            }
            if !self.charge(len) {
                return Ok(None);
            }
            let mut rows = stmt.query([id])?;
            let raw = match rows.next()? {
                Some(row) => stored_body(row, 0, len).ok().filter(|r| r.len() == len),
                None => None,
            };
            let Some(raw) = raw else {
                self.done = true;
                return Ok(None);
            };
            self.pieces.insert(index, raw.into_owned());
        }
        if !self.charge(range.len()) {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(range.len());
        for (index, _, _, start) in covering {
            let Some(bytes) = self.pieces.get(&index) else {
                return Ok(None);
            };
            let from = range.start.saturating_sub(start).min(bytes.len());
            let to = range.end.saturating_sub(start).min(bytes.len());
            out.extend_from_slice(bytes.get(from..to).unwrap_or_default());
        }
        Ok((out.len() == range.len()).then_some(out))
    }
}

/// Finds piece `pid` through the index on the first 8 hash bytes; the
/// whole hash is compared, so two pieces sharing a prefix stay two pieces.
fn lookup(conn: &Connection, pid: &PieceId, head: bool) -> HistoryResult<Option<i64>> {
    let sql = if head {
        "SELECT id, hash FROM head_pieces WHERE substr(hash, 1, 8) = ?"
    } else {
        "SELECT id, hash FROM pieces WHERE substr(hash, 1, 8) = ?"
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let prefix = pid.as_bytes().get(..8).unwrap_or_default();
    let mut rows = stmt.query([prefix])?;
    while let Some(row) = rows.next()? {
        if row.get_ref(1)?.as_blob().ok() == Some(pid.as_bytes().as_slice()) {
            return Ok(Some(row.get(0)?));
        }
    }
    Ok(None)
}

/// Adds `add` references to each of `ids` (distinct rows of `table`), a
/// batch of [`REF_BATCH`] per statement. A row that is not there means the
/// writer's cache named a piece that is gone: the transaction fails (and
/// the cache is emptied by the caller) instead of writing a recipe that
/// cannot be read.
fn add_refs(conn: &Connection, table: &str, add: i64, ids: &[i64]) -> HistoryResult<()> {
    let marks = vec!["?"; REF_BATCH].join(", ");
    let mut many = conn.prepare_cached(&format!(
        "UPDATE {table} SET refcount = refcount + ? WHERE id IN ({marks})"
    ))?;
    let mut one = conn.prepare_cached(&format!(
        "UPDATE {table} SET refcount = refcount + ? WHERE id = ?"
    ))?;
    let mut changed = 0usize;
    let (chunks, rest) = ids.as_chunks::<REF_BATCH>();
    for chunk in chunks {
        many.raw_bind_parameter(1, add)?;
        for (i, id) in chunk.iter().enumerate() {
            many.raw_bind_parameter(i + 2, id)?;
        }
        changed += many.raw_execute()?;
    }
    for id in rest {
        changed += one.execute(params![add, id])?;
    }
    if changed == ids.len() {
        Ok(())
    } else {
        Err(damaged("a stored piece went missing while it was in use"))
    }
}

/// Head lines read during one pass over many rows. Nearly every message
/// repeats the header lines of the one before, so a pass that reads row
/// after row (the graph's pages, a sweep) looks each line up once. Sound
/// for as long as it is kept: a head-line piece is immutable and its id is
/// never reused. Bounded; when full it starts over.
#[derive(Default)]
pub(crate) struct HeadMemo {
    lines: HashMap<i64, Box<[u8]>>,
    bytes: usize,
}

/// Most bytes a [`HeadMemo`] holds.
const MEMO_BYTES: usize = 1 << 20;

impl HeadMemo {
    fn keep(&mut self, id: i64, line: &[u8]) {
        if line.len() > MEMO_BYTES {
            return;
        }
        if self.bytes.saturating_add(line.len()) > MEMO_BYTES {
            self.lines.clear();
            self.bytes = 0;
        }
        if self.lines.insert(id, line.into()).is_none() {
            self.bytes += line.len();
        }
    }
}

/// Reassembles the whole message of `recipe`, which must be exactly
/// `recorded` bytes long (the row's `req_len` / `resp_len`).
pub(crate) fn read_recipe(
    conn: &Connection,
    recipe: &[u8],
    recorded: u64,
) -> HistoryResult<Vec<u8>> {
    read_recipe_with(conn, recipe, recorded, &mut HeadMemo::default())
}

/// [`read_recipe`] for a pass over many rows (see [`HeadMemo`]).
pub(crate) fn read_recipe_with(
    conn: &Connection,
    recipe: &[u8],
    recorded: u64,
    memo: &mut HeadMemo,
) -> HistoryResult<Vec<u8>> {
    let recorded = usize::try_from(recorded).map_err(|_| damaged("a message length is absurd"))?;
    let out = read_into(conn, recipe, recorded, recorded, memo)?;
    if out.len() == recorded {
        Ok(out)
    } else {
        Err(damaged("a stored message is shorter than its row says"))
    }
}

/// The first `cap` bytes of the message of `recipe` (all of it when it is
/// shorter), reading only the pieces those bytes need. `recorded` is the
/// row's recorded length.
pub(crate) fn read_prefix(
    conn: &Connection,
    recipe: &[u8],
    recorded: u64,
    cap: usize,
) -> HistoryResult<Vec<u8>> {
    read_prefix_with(conn, recipe, recorded, cap, &mut HeadMemo::default())
}

/// [`read_prefix`] for a pass over many rows (see [`HeadMemo`]).
pub(crate) fn read_prefix_with(
    conn: &Connection,
    recipe: &[u8],
    recorded: u64,
    cap: usize,
    memo: &mut HeadMemo,
) -> HistoryResult<Vec<u8>> {
    let recorded = usize::try_from(recorded).map_err(|_| damaged("a message length is absurd"))?;
    let mut out = read_into(conn, recipe, recorded, cap.min(recorded), memo)?;
    out.truncate(cap);
    Ok(out)
}

/// Reads pieces of `recipe` until `want` bytes are there (or the recipe
/// ends); never more than `recorded` bytes in total.
fn read_into(
    conn: &Connection,
    recipe: &[u8],
    recorded: usize,
    want: usize,
    memo: &mut HeadMemo,
) -> HistoryResult<Vec<u8>> {
    // Pieces are never empty, so a message names at most one per byte.
    let (ids, head) = decode_recipe(recipe, MAX_RECIPE_PIECES.min(recorded))
        .map_err(|_| damaged("a stored recipe does not decode"))?;
    let mut out = Vec::new();
    if want == 0 {
        return Ok(out);
    }
    // Grown as pieces arrive: `recorded` comes from the file too.
    out.reserve(want.min(1 << 20));
    let mut head_stmt = conn.prepare_cached("SELECT bytes FROM head_pieces WHERE id = ?")?;
    let mut body_stmt = conn.prepare_cached("SELECT codec, len, bytes FROM pieces WHERE id = ?")?;
    for (at, id) in ids.into_iter().enumerate() {
        if out.len() >= want {
            break;
        }
        let id = i64::try_from(id).map_err(|_| damaged("a stored recipe does not decode"))?;
        let room = recorded - out.len().min(recorded);
        if at < head {
            if let Some(line) = memo.lines.get(&id) {
                if line.len() > room {
                    return Err(damaged("a stored message is longer than its row says"));
                }
                out.extend_from_slice(line);
                continue;
            }
            let mut rows = head_stmt.query([id])?;
            let row = rows
                .next()?
                .ok_or_else(|| damaged("a recipe names a missing piece"))?;
            let bytes = row
                .get_ref(0)?
                .as_blob()
                .map_err(|_| damaged("a stored piece is not bytes"))?;
            if bytes.len() > room {
                return Err(damaged("a stored message is longer than its row says"));
            }
            out.extend_from_slice(bytes);
            memo.keep(id, bytes);
        } else {
            let mut rows = body_stmt.query([id])?;
            let row = rows
                .next()?
                .ok_or_else(|| damaged("a recipe names a missing piece"))?;
            let raw = stored_body(row, 0, room)?;
            out.extend_from_slice(&raw);
        }
    }
    Ok(out)
}

/// Decodes the body piece in `row` (`codec, len, bytes` from column `at`)
/// to exactly its recorded length, which must not exceed `room`.
pub(crate) fn stored_body<'r>(
    row: &'r rusqlite::Row<'_>,
    at: usize,
    room: usize,
) -> HistoryResult<std::borrow::Cow<'r, [u8]>> {
    let codec = codec_of(row.get(at)?)?;
    let len: i64 = row.get(at + 1)?;
    let len = usize::try_from(len)
        .ok()
        .filter(|&l| l <= crate::pieces::chunk::MAX_PIECE)
        .ok_or_else(|| damaged("a stored piece has an absurd length"))?;
    if len > room {
        return Err(damaged("a stored message is longer than its row says"));
    }
    let stored = row
        .get_ref(at + 2)?
        .as_blob()
        .map_err(|_| damaged("a stored piece is not bytes"))?;
    unpack_exact(stored, codec, len).map_err(|_| damaged("a stored piece does not decode"))
}

/// The BLOB in column `at` of `row`, `None` for NULL; any other type is
/// damage.
pub(crate) fn opt_blob<'r>(
    row: &'r rusqlite::Row<'_>,
    at: usize,
) -> HistoryResult<Option<&'r [u8]>> {
    row.get_ref(at)?
        .as_blob_or_null()
        .map_err(|_| damaged("a stored value is not bytes"))
}

/// The codec of a stored tag: how its bytes are read. A pending piece is
/// raw.
pub(crate) fn codec_of(tag: i64) -> HistoryResult<Codec> {
    match tag {
        CODEC_RAW | CODEC_PENDING => Ok(Codec::Raw),
        CODEC_ZSTD => Ok(Codec::Zstd),
        _ => Err(damaged("a stored piece has an unknown codec")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn store_params_are_valid() {
        let p = store_params();
        assert_eq!(p.cut, CutParams::with_avgs(TEXT_AVG, BINARY_AVG).unwrap());
        assert_eq!(p.cut.body_text.avg(), 4096);
        assert_eq!(p.cut.body_binary.avg(), 16384);
        assert_eq!(p.pack, PackParams::default());
    }

    #[test]
    fn head_index_text_drops_the_terminator_only() {
        assert_eq!(head_fts_text(b"Host: a\r\n"), "Host: a");
        assert_eq!(head_fts_text(b"Host: a\n"), "Host: a");
        assert_eq!(head_fts_text(b"a\rb"), "a\rb");
        assert_eq!(head_fts_text(b"\r\n"), "");
        assert_eq!(head_fts_text(b"x\xff\r\n"), "x\u{fffd}");
    }

    /// Work done ahead of a transaction is the work the transaction would
    /// do: the same cuts and hashes, in message order, on any thread count.
    #[test]
    fn work_ahead_cuts_what_the_transaction_would() {
        let messages: Vec<Vec<u8>> = (0..48)
            .map(|i| {
                let mut m = format!("HTTP/1.1 200 OK\r\nX-N: {i}\r\n\r\n").into_bytes();
                m.extend_from_slice(format!("unique tail {i} ").repeat(900).as_bytes());
                m
            })
            .collect();
        let refs: Vec<&[u8]> = messages.iter().map(Vec::as_slice).collect();
        let ahead = work_ahead(&refs);
        assert_eq!(ahead.plans.len(), messages.len());
        for (plan, m) in ahead.plans.iter().zip(&messages) {
            assert_eq!(plan.pieces, Plan::of(m).pieces);
            assert_eq!(plan.len, m.len());
        }
        assert!(work_ahead(&[]).plans.is_empty());
    }

    /// The memo never holds more than its cap, counts what it holds, and
    /// skips a line larger than the cap without dropping the others.
    #[test]
    fn head_memo_stays_under_its_byte_cap() {
        let mut memo = HeadMemo::default();
        let line = vec![b'a'; 1000];
        for id in 0..5000 {
            memo.keep(id, &line);
            assert!(memo.bytes <= MEMO_BYTES);
            assert_eq!(
                memo.bytes,
                memo.lines.values().map(|l| l.len()).sum::<usize>()
            );
        }
        let held = memo.lines.len();
        assert!(held > 0);
        memo.keep(-1, &vec![b'b'; MEMO_BYTES + 1]);
        assert!(!memo.lines.contains_key(&-1));
        assert_eq!(memo.lines.len(), held);
        // A line seen again is not counted twice.
        let before = memo.bytes;
        memo.keep(4999, &line);
        assert_eq!(memo.bytes, before);
    }

    #[test]
    fn stored_codecs_read_as_raw_or_zstd() {
        assert_eq!(codec_of(CODEC_RAW).unwrap(), Codec::Raw);
        assert_eq!(codec_of(CODEC_PENDING).unwrap(), Codec::Raw);
        assert_eq!(codec_of(CODEC_ZSTD).unwrap(), Codec::Zstd);
        for tag in [-1, 3, 9, i64::MAX] {
            assert!(codec_of(tag).unwrap_err().is_corrupt());
        }
    }

    /// The packer's middle step: text is packed to a frame that unpacks to
    /// the piece, noise is settled raw, a damaged row is settled raw, and
    /// nothing after a stop is touched.
    #[test]
    fn pack_batch_packs_settles_and_stops() {
        let text = b"the same words again and again, ".repeat(200);
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let noise: Vec<u8> = (0..4000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        let batch = vec![
            PendingPiece {
                id: 1,
                bytes: text.clone(),
                sound: true,
            },
            PendingPiece {
                id: 2,
                bytes: noise,
                sound: true,
            },
            PendingPiece {
                id: 3,
                bytes: Vec::new(),
                sound: false,
            },
        ];
        let done = pack_batch(&batch, &|| false);
        assert_eq!(done.len(), 3);
        let frame = done[0].1.as_ref().unwrap();
        assert_eq!(
            &*unpack_exact(frame, Codec::Zstd, text.len()).unwrap(),
            &text[..]
        );
        assert_eq!((done[1].0, done[1].1.is_none()), (2, true));
        assert_eq!((done[2].0, done[2].1.is_none()), (3, true));
        assert!(pack_batch(&batch, &|| true).is_empty());
    }

    #[test]
    fn par_map_keeps_the_order_on_any_number_of_threads() {
        let items: Vec<u32> = (0..1000).collect();
        for workers in [0, 1, 2, 7, 5000] {
            let out = par_map(&items, workers, |n| n * 2);
            let want: Vec<Option<u32>> = items.iter().map(|n| Some(n * 2)).collect();
            assert_eq!(out, want, "{workers} workers");
        }
    }

    #[test]
    fn keys_tell_the_tables_apart() {
        assert_ne!(head_key(7), body_key(7));
        assert_eq!(head_key(7) >> 1, 7);
        assert_eq!(body_key(7) & 1, 1);
    }
}
