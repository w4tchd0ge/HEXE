//! Layout accounting, reassembly and search timings over a [`Corpus`].
//!
//! # Layouts
//!
//! 1. **current** — whole-message blobs deduplicated by SHA-256, as the
//!    store keeps them today.
//! 2. **blobs + zstd** — the same blobs, each packed by the piece codec's
//!    rules (`pieces::codec::pack`).
//! 3. **pieces** — every message cut by `pieces::cut_message`, pieces
//!    deduplicated by SHA-256, stored raw.
//! 4. **pieces + zstd** — layout 3 with each piece packed by the codec.
//!
//! # Size model
//!
//! Stored bytes are split into **heads** and **bodies** (the payload
//! bytes), **recipes** (what a message row needs to name its bytes) and
//! **overhead** (keys and SQLite cells). The model is an estimate, the
//! same for every layout:
//!
//! - a blob or piece row costs its payload plus [`HASH_KEY`] (the 32-byte
//!   SHA-256 key) plus [`ROW_COST`] (table cell header, row id, length,
//!   refcount and codec columns, and the unique hash index's cell);
//! - layouts 1 and 2: a message is named by its 32-byte hash (recipes),
//!   and each hash also sits in a `messages_*_hash` index
//!   ([`MSG_INDEX_COST`] per message);
//! - layouts 3 and 4: a message's recipe is the list of its pieces' row
//!   ids encoded by `pieces::encode_ids` (LEB128 varints, runs of
//!   consecutive ids folded), stored inline in the message row, once per
//!   row (identical messages each carry their recipe); piece row ids are
//!   handed out in first-use order;
//! - every message additionally costs [`MSG_CELL_COST`] of row cell.
//!
//! For layout 2 a packed blob's bytes are split between heads and bodies
//! pro rata to the raw head and body lengths.
//!
//! The copy of every head in the `entries_fts` index is the same for all
//! four layouts and is reported beside the table, not inside it.
//!
//! # Dirty pieces
//!
//! A **dirty piece** is a body piece referenced exactly once in the whole
//! corpus whose two immediate neighbours in its (only) recipe are both
//! shared pieces (referenced more than once; head or body). A **dirty
//! run** is a maximal run of once-referenced body pieces bounded on both
//! sides by shared pieces; a dirty piece is a dirty run of length one.
//! Shares are of the uncompressed stored body bytes of layout 3.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use hexe_core::pieces::codec::hint_for;
use hexe_core::pieces::{
    classify_body, cut_message, decode_ids, encode_ids, find_ci, head_end, observe_stored, pack,
    unpack, BodyClass, Codec, CutParams, Needle, PackHint, PackParams, PieceId, PieceKind,
    RecipeRef, RowSearch, ScanError, ScanOptions,
};

use super::load::Corpus;
use super::Res;

/// Bytes of a blob's or piece's SHA-256 key.
pub const HASH_KEY: u64 = 32;
/// Estimated SQLite cost of one blob or piece row beyond payload and key.
pub const ROW_COST: u64 = 24;
/// Estimated cost of one entry in a `messages_*_hash` index (layouts 1, 2).
pub const MSG_INDEX_COST: u64 = 40;
/// Estimated cell cost of one message reference in its row.
pub const MSG_CELL_COST: u64 = 6;
/// The head text indexed per message is bounded (as in `history::entry`).
const HEAD_INDEX_BYTES: u64 = 64 * 1024;
/// No stored piece or blob decodes to more than this.
pub const DECODE_CAP: usize = 1 << 30;

/// Stored bytes of one layout, by what they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sizes {
    /// Head payload bytes.
    pub heads: u64,
    /// Body payload bytes.
    pub bodies: u64,
    /// Bytes naming each message's content.
    pub recipes: u64,
    /// Keys and row costs.
    pub overhead: u64,
}

impl Sizes {
    /// Everything together.
    pub const fn total(&self) -> u64 {
        self.heads + self.bodies + self.recipes + self.overhead
    }
}

/// What the tool knows about one distinct message.
#[derive(Debug, Clone, Copy)]
struct BlobInfo {
    head: usize,
    refs: u64,
    hint: PackHint,
}

/// Corpus facts and layouts 1 and 2.
#[derive(Debug, Default)]
pub struct Baseline {
    /// History rows measured.
    pub rows: u64,
    /// Message references (a request per row, plus the responses).
    pub messages: u64,
    /// Distinct whole messages (today's blobs).
    pub blobs: u64,
    /// Bytes of every message of every row (before any deduplication).
    pub logical_bytes: u64,
    /// Distinct messages with a text / binary / empty body: count, bytes.
    pub text_bodies: (u64, u64),
    /// See `text_bodies`.
    pub binary_bodies: (u64, u64),
    /// Distinct messages without a body.
    pub empty_bodies: u64,
    /// Distinct messages whose body is compressed on the wire or by format.
    pub wire_compressed: (u64, u64),
    /// Layout 1.
    pub current: Sizes,
    /// Layout 2.
    pub current_zstd: Sizes,
    /// Blobs layout 2 stores as zstd.
    pub blobs_zstd: u64,
    /// The `entries_fts` copy of the heads: every head of every row.
    pub head_index: u64,
    /// Median time to read every message of every row, layout 1.
    pub reassemble: Duration,
    /// The same for layout 2 (with decompression).
    pub reassemble_zstd: Duration,
    /// Time to pack every blob for layout 2.
    pub pack_time: Duration,
    infos: Vec<BlobInfo>,
}

impl Baseline {
    /// The packing hint of distinct message `blob`'s body.
    pub(super) fn hint(&self, blob: u32) -> PackHint {
        self.infos
            .get(blob as usize)
            .map_or(PackHint::Unknown, |i| i.hint)
    }
}

/// The median of `samples` (zero when empty).
pub fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples.get(samples.len() / 2).copied().unwrap_or_default()
}

/// Runs `f` `runs` times (at least once) and returns the median time.
fn timed(runs: usize, mut f: impl FnMut() -> Res<()>) -> Res<Duration> {
    let mut samples = Vec::new();
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        f()?;
        samples.push(start.elapsed());
    }
    Ok(median(samples))
}

/// Every message reference of the corpus, in row order.
fn message_refs(corpus: &Corpus) -> impl Iterator<Item = u32> + '_ {
    corpus
        .rows
        .iter()
        .flat_map(|r| std::iter::once(r.req).chain(r.resp))
}

/// Measures layouts 1 and 2.
pub fn baseline(corpus: &Corpus, pack_params: &PackParams, runs: usize) -> Res<Baseline> {
    let mut infos: Vec<BlobInfo> = corpus
        .blobs
        .iter()
        .map(|b| {
            let head = head_end(b);
            let (h, body) = b.split_at_checked(head).unwrap_or((b, &[]));
            BlobInfo {
                head,
                refs: 0,
                hint: hint_for(h, body),
            }
        })
        .collect();
    let mut base = Baseline {
        rows: corpus.rows.len() as u64,
        blobs: corpus.blobs.len() as u64,
        ..Baseline::default()
    };
    for b in message_refs(corpus) {
        let info = infos
            .get_mut(b as usize)
            .ok_or("a row names an unknown message")?;
        info.refs += 1;
        base.messages += 1;
        base.logical_bytes += corpus.blob(b).len() as u64;
        base.head_index += (info.head as u64).min(HEAD_INDEX_BYTES);
    }
    let row_overhead =
        base.blobs * (HASH_KEY + ROW_COST) + base.messages * (MSG_INDEX_COST + MSG_CELL_COST);
    let recipes = base.messages * HASH_KEY;
    base.current = Sizes {
        recipes,
        overhead: row_overhead,
        ..Sizes::default()
    };
    base.current_zstd = base.current;

    let mut packed: Vec<Option<Vec<u8>>> = Vec::with_capacity(corpus.blobs.len());
    let pack_start = Instant::now();
    for (blob, info) in corpus.blobs.iter().zip(&infos) {
        let (head, body) = (info.head as u64, (blob.len() - info.head) as u64);
        base.current.heads += head;
        base.current.bodies += body;
        match classify_body(blob.get(info.head..).unwrap_or_default()) {
            _ if body == 0 => base.empty_bodies += 1,
            BodyClass::Text => {
                base.text_bodies.0 += 1;
                base.text_bodies.1 += body;
            }
            BodyClass::Binary => {
                base.binary_bodies.0 += 1;
                base.binary_bodies.1 += body;
            }
        }
        if info.hint == PackHint::Compressed && body > 0 {
            base.wire_compressed.0 += 1;
            base.wire_compressed.1 += body;
        }
        let (stored, codec) = pack(blob, info.hint, pack_params);
        let z = stored.len() as u64;
        // Pro rata split of the stored bytes between head and body.
        let z_head = if blob.is_empty() {
            0
        } else {
            (u128::from(z) * u128::from(head) / blob.len() as u128) as u64
        };
        base.current_zstd.heads += z_head;
        base.current_zstd.bodies += z - z_head;
        if codec == Codec::Zstd {
            base.blobs_zstd += 1;
            packed.push(Some(stored.into_owned()));
        } else {
            packed.push(None);
        }
    }
    base.pack_time = pack_start.elapsed();

    let mut buf: Vec<u8> = Vec::new();
    let mut sink = 0u64;
    base.reassemble = timed(runs, || {
        for b in message_refs(corpus) {
            buf.clear();
            buf.extend_from_slice(corpus.blob(b));
            sink = sink.wrapping_add(buf.len() as u64);
        }
        Ok(())
    })?;
    base.reassemble_zstd = timed(runs, || {
        for b in message_refs(corpus) {
            buf.clear();
            match packed.get(b as usize).and_then(Option::as_deref) {
                Some(z) => {
                    let raw = unpack(z, Codec::Zstd, DECODE_CAP)
                        .map_err(|e| format!("layout 2: a packed blob does not decode: {e}"))?;
                    buf.extend_from_slice(&raw);
                }
                None => buf.extend_from_slice(corpus.blob(b)),
            }
            if buf.len() != corpus.blob(b).len() {
                return Err("layout 2: a blob decoded to the wrong length".to_owned());
            }
            sink = sink.wrapping_add(buf.len() as u64);
        }
        Ok(())
    })?;
    std::hint::black_box(sink);
    // Byte-exact check, once, outside the timings.
    for (blob, z) in corpus.blobs.iter().zip(&packed) {
        if let Some(z) = z {
            let raw = unpack(z, Codec::Zstd, DECODE_CAP)
                .map_err(|e| format!("layout 2: a packed blob does not decode: {e}"))?;
            if raw.as_ref() != blob.as_slice() {
                return Err("layout 2: a blob did not decode to its bytes".to_owned());
            }
        }
    }
    base.infos = infos;
    Ok(base)
}

/// One distinct piece: where its bytes are (its first occurrence).
#[derive(Debug, Clone, Copy)]
pub(super) struct Piece {
    blob: u32,
    start: u32,
    len: u32,
    kind: PieceKind,
    refs: u64,
    hint: PackHint,
}

impl Piece {
    /// A piece first met at `start..start + len` of distinct message
    /// `blob`; a head line never takes the body's packing hint.
    pub(super) fn new(
        blob: u32,
        start: usize,
        len: usize,
        kind: PieceKind,
        hint: PackHint,
    ) -> Self {
        Self {
            blob,
            // A blob is at most 2^31 bytes (SQLite's limit).
            start: start as u32,
            len: len as u32,
            kind,
            refs: 0,
            hint: match kind {
                PieceKind::Head => PackHint::Unknown,
                PieceKind::Body => hint,
            },
        }
    }

    /// Its length in bytes.
    pub(super) fn len(&self) -> usize {
        self.len as usize
    }
}

/// Dirty pieces and runs (see the module text).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dirty {
    /// Dirty pieces.
    pub pieces: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Dirty runs (of any length).
    pub runs: u64,
    /// Bytes of the pieces in dirty runs.
    pub run_bytes: u64,
    /// The dirty pieces' bytes as layout 4 stores them (after zstd).
    pub stored_bytes: u64,
    /// The dirty runs' bytes as layout 4 stores them.
    pub run_stored_bytes: u64,
}

/// The numbers of layouts 3 and 4 for one pair of piece sizes.
#[derive(Debug, Clone, Default)]
pub struct PieceStats {
    /// Average size for text bodies.
    pub avg_text: usize,
    /// Average size for binary bodies.
    pub avg_binary: usize,
    /// Distinct pieces.
    pub pieces: u64,
    /// Distinct head-line pieces.
    pub head_pieces: u64,
    /// Distinct body pieces.
    pub body_pieces: u64,
    /// Piece references in all recipes of all rows.
    pub piece_refs: u64,
    /// Distinct pieces referenced more than once.
    pub shared_pieces: u64,
    /// Bytes of those pieces (each counted once).
    pub shared_bytes: u64,
    /// Bytes of all distinct pieces (uncompressed).
    pub unique_bytes: u64,
    /// Bytes of the distinct head-line pieces: the head index over unique
    /// header lines.
    pub unique_head_bytes: u64,
    /// Pieces layout 4 stores as zstd.
    pub zstd_pieces: u64,
    /// Layout 3.
    pub raw: Sizes,
    /// Layout 4.
    pub zstd: Sizes,
    /// Logical bytes over uncompressed distinct piece bytes.
    pub dedup_ratio: f64,
    /// Dirty pieces and runs.
    pub dirty: Dirty,
    /// Time to cut and hash every distinct message.
    pub cut_time: Duration,
    /// Time to pack every distinct piece.
    pub pack_time: Duration,
    /// Median time to reassemble every message of every row, layout 3.
    pub reassemble: Duration,
    /// The same for layout 4 (with decompression).
    pub reassemble_zstd: Duration,
    /// Set for a template-refined layout (PS4, `piece_store/template.rs`).
    pub template: Option<super::template::TemplateStats>,
}

/// A corpus cut into pieces with one pair of sizes.
#[derive(Debug)]
pub struct Pieced<'a> {
    pub(super) corpus: &'a Corpus,
    pieces: Vec<Piece>,
    /// Layout 4's stored bytes of the pieces it compresses.
    packed: Vec<Option<Box<[u8]>>>,
    /// Per distinct message: its piece indexes.
    recipes: Vec<Vec<u32>>,
    /// Per distinct message: how many leading pieces are head lines.
    heads: Vec<u32>,
    /// Per distinct message: its encoded recipe (row id = index + 1).
    encoded: Vec<Vec<u8>>,
    /// The numbers.
    pub stats: PieceStats,
}

impl<'a> Pieced<'a> {
    /// How many times the rows reference piece `index`.
    pub(super) fn refs(&self, index: u32) -> u64 {
        self.pieces.get(index as usize).map_or(0, |p| p.refs)
    }

    /// How many distinct pieces there are.
    pub(super) fn piece_count(&self) -> u32 {
        self.pieces.len() as u32
    }

    /// Piece `index` as layout 4 stores it: codec and stored bytes.
    pub(super) fn stored(&self, index: u32) -> Res<(Codec, &[u8])> {
        match self.packed.get(index as usize).and_then(Option::as_deref) {
            Some(z) => Ok((Codec::Zstd, z)),
            None => self.bytes(index).map(|b| (Codec::Raw, b)),
        }
    }

    /// The encoded recipe of distinct message `blob` (piece id = index + 1).
    pub(super) fn encoded_recipe(&self, blob: u32) -> &[u8] {
        self.encoded.get(blob as usize).map_or(&[], Vec::as_slice)
    }

    /// The raw bytes of piece `index`.
    pub(super) fn bytes(&self, index: u32) -> Res<&'a [u8]> {
        let p = self.pieces.get(index as usize).ok_or("unknown piece")?;
        let (start, len) = (p.start as usize, p.len as usize);
        self.corpus
            .blob(p.blob)
            .get(start..start + len)
            .ok_or_else(|| "a piece lies outside its message".to_owned())
    }

    /// The bytes of piece `index` as layout 4 reads them: decoded when the
    /// piece is stored compressed. `decode` gains the time spent decoding.
    fn bytes_zstd(&self, index: u32, decode: &Cell<Duration>) -> Res<Cow<'a, [u8]>> {
        match self.packed.get(index as usize).and_then(Option::as_deref) {
            Some(z) => {
                let start = Instant::now();
                let raw = unpack(z, Codec::Zstd, DECODE_CAP)
                    .map(Cow::into_owned)
                    .map_err(|e| format!("layout 4: a packed piece does not decode: {e}"));
                decode.set(decode.get() + start.elapsed());
                raw.map(Cow::Owned)
            }
            None => self.bytes(index).map(Cow::Borrowed),
        }
    }

    /// The recipe of distinct message `blob` (empty for an unknown one).
    fn recipe(&self, blob: u32) -> RecipeRef<'_, u32> {
        let keys = self
            .recipes
            .get(blob as usize)
            .map_or(&[][..], Vec::as_slice);
        RecipeRef::new(keys, self.head_count(blob))
    }

    /// How many leading pieces of distinct message `blob` are head lines.
    pub(super) fn head_count(&self, blob: u32) -> usize {
        self.heads.get(blob as usize).copied().unwrap_or(0) as usize
    }

    /// True when piece `index` was first met as a head line.
    pub(super) fn is_head(&self, index: u32) -> bool {
        self.pieces
            .get(index as usize)
            .is_some_and(|p| p.kind == PieceKind::Head)
    }
}

/// Cuts the corpus with `params` and measures layouts 3 and 4.
pub fn pieces<'a>(
    corpus: &'a Corpus,
    base: &Baseline,
    params: &CutParams,
    pack_params: &PackParams,
    runs: usize,
) -> Res<Pieced<'a>> {
    let mut stats = PieceStats {
        avg_text: params.body_text.avg(),
        avg_binary: params.body_binary.avg(),
        ..PieceStats::default()
    };
    let mut index: HashMap<PieceId, u32> = HashMap::new();
    let mut list: Vec<Piece> = Vec::new();
    let mut recipes: Vec<Vec<u32>> = Vec::with_capacity(corpus.blobs.len());
    let mut heads: Vec<u32> = Vec::with_capacity(corpus.blobs.len());

    // Cut and hash every distinct message.
    let cut_start = Instant::now();
    for (b, blob) in corpus.blobs.iter().enumerate() {
        let info = base.infos.get(b).ok_or("baseline and corpus differ")?;
        let blob_index = u32::try_from(b).map_err(|_| "too many messages")?;
        let mut recipe = Vec::new();
        let mut head = 0u32;
        for piece in cut_message(blob, params) {
            head += u32::from(piece.kind == PieceKind::Head);
            let bytes = blob
                .get(piece.range.clone())
                .ok_or("a piece lies outside its message")?;
            let new = Piece::new(
                blob_index,
                piece.range.start,
                bytes.len(),
                piece.kind,
                info.hint,
            );
            recipe.push(intern(&mut index, &mut list, PieceId::of(bytes), new)?);
        }
        recipes.push(recipe);
        heads.push(head);
    }
    stats.cut_time = cut_start.elapsed();
    drop(index);
    finish(corpus, base, stats, list, recipes, heads, pack_params, runs)
}

/// The index of the distinct piece with hash `id`: the existing one, or
/// `new` appended to `list`.
pub(super) fn intern(
    index: &mut HashMap<PieceId, u32>,
    list: &mut Vec<Piece>,
    id: PieceId,
    new: Piece,
) -> Res<u32> {
    let next = u32::try_from(list.len()).map_err(|_| "too many pieces")?;
    Ok(*index.entry(id).or_insert_with(|| {
        list.push(new);
        next
    }))
}

/// Packs and measures a cut corpus (layouts 3 and 4). `recipes` and
/// `heads` hold, per distinct message, its piece indexes into `list` and
/// how many leading ones are head lines; reference counts are taken from
/// the recipes and the rows here.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish<'a>(
    corpus: &'a Corpus,
    base: &Baseline,
    mut stats: PieceStats,
    mut list: Vec<Piece>,
    recipes: Vec<Vec<u32>>,
    heads: Vec<u32>,
    pack_params: &PackParams,
    runs: usize,
) -> Res<Pieced<'a>> {
    for (recipe, info) in recipes.iter().zip(&base.infos) {
        for &at in recipe {
            let p = list
                .get_mut(at as usize)
                .ok_or("a recipe names an unknown piece")?;
            p.refs += info.refs;
        }
    }

    // Pack every distinct piece.
    let mut packed: Vec<Option<Box<[u8]>>> = Vec::with_capacity(list.len());
    let mut zstd_payload = (0u64, 0u64);
    let pack_start = Instant::now();
    for p in &list {
        let (start, len) = (p.start as usize, p.len as usize);
        let bytes = corpus
            .blob(p.blob)
            .get(start..start + len)
            .ok_or("a piece lies outside its message")?;
        let (stored, codec) = pack(bytes, p.hint, pack_params);
        match p.kind {
            PieceKind::Head => zstd_payload.0 += stored.len() as u64,
            PieceKind::Body => zstd_payload.1 += stored.len() as u64,
        }
        if codec == Codec::Zstd {
            stats.zstd_pieces += 1;
            packed.push(Some(stored.into_owned().into_boxed_slice()));
        } else {
            packed.push(None);
        }
    }
    stats.pack_time = pack_start.elapsed();

    // Sizes.
    stats.pieces = list.len() as u64;
    for p in &list {
        let len = u64::from(p.len);
        stats.unique_bytes += len;
        stats.piece_refs += p.refs;
        match p.kind {
            PieceKind::Head => {
                stats.head_pieces += 1;
                stats.unique_head_bytes += len;
                stats.raw.heads += len;
            }
            PieceKind::Body => {
                stats.body_pieces += 1;
                stats.raw.bodies += len;
            }
        }
        if p.refs > 1 {
            stats.shared_pieces += 1;
            stats.shared_bytes += len;
        }
    }
    let mut encoded: Vec<Vec<u8>> = Vec::with_capacity(recipes.len());
    let mut ids: Vec<u64> = Vec::new();
    for (recipe, info) in recipes.iter().zip(&base.infos) {
        ids.clear();
        ids.extend(recipe.iter().map(|&i| u64::from(i) + 1));
        let enc = encode_ids(&ids).map_err(|e| format!("recipe encoding: {e}"))?;
        stats.raw.recipes += enc.len() as u64 * info.refs;
        encoded.push(enc);
    }
    stats.raw.overhead = stats.pieces * (HASH_KEY + ROW_COST) + base.messages * MSG_CELL_COST;
    stats.zstd = Sizes {
        heads: zstd_payload.0,
        bodies: zstd_payload.1,
        ..stats.raw
    };
    stats.dedup_ratio = if stats.unique_bytes == 0 {
        1.0
    } else {
        base.logical_bytes as f64 / stats.unique_bytes as f64
    };
    stats.dirty = dirty(&list, &recipes, &|i| match packed
        .get(i as usize)
        .and_then(Option::as_deref)
    {
        Some(z) => z.len() as u64,
        None => list.get(i as usize).map_or(0, |p| u64::from(p.len)),
    });

    let mut pieced = Pieced {
        corpus,
        pieces: list,
        packed,
        recipes,
        heads,
        encoded,
        stats,
    };
    pieced.verify()?;
    pieced.time_reassembly(runs)?;
    Ok(pieced)
}

/// Counts dirty pieces and runs over the recipes of the distinct messages.
fn dirty(pieces: &[Piece], recipes: &[Vec<u32>], stored: &dyn Fn(u32) -> u64) -> Dirty {
    let mut out = Dirty::default();
    let get = |i: u32| pieces.get(i as usize);
    let shared = |i: u32| get(i).is_some_and(|p| p.refs > 1);
    // A once-referenced piece sits in one recipe of a once-referenced
    // message, so walking the distinct messages meets it exactly once.
    let once_body = |i: u32| get(i).is_some_and(|p| p.refs == 1 && p.kind == PieceKind::Body);
    for recipe in recipes {
        let mut i = 1;
        while i + 1 < recipe.len() {
            let before = recipe.get(i - 1).copied();
            let here = recipe.get(i).copied();
            let (Some(before), Some(here)) = (before, here) else {
                break;
            };
            if !(shared(before) && once_body(here)) {
                i += 1;
                continue;
            }
            // A run of once-referenced body pieces starts here.
            let mut end = i;
            let (mut bytes, mut kept) = (0u64, 0u64);
            while let Some(&p) = recipe.get(end).filter(|&&p| once_body(p)) {
                bytes += get(p).map_or(0, |p| u64::from(p.len));
                kept += stored(p);
                end += 1;
            }
            if recipe.get(end).is_some_and(|&p| shared(p)) {
                out.runs += 1;
                out.run_bytes += bytes;
                out.run_stored_bytes += kept;
                if end == i + 1 {
                    out.pieces += 1;
                    out.bytes += bytes;
                    out.stored_bytes += kept;
                }
            }
            i = end.max(i + 1);
        }
    }
    out
}

impl Pieced<'_> {
    /// Reassembles every distinct message from both piece layouts (through
    /// the encoded recipe) and compares it byte for byte.
    fn verify(&self) -> Res<()> {
        let decode = Cell::new(Duration::ZERO);
        let mut raw: Vec<u8> = Vec::new();
        let mut z: Vec<u8> = Vec::new();
        for (b, blob) in self.corpus.blobs.iter().enumerate() {
            let enc = self.encoded.get(b).ok_or("a recipe is missing")?;
            let ids =
                decode_ids(enc, blob.len().max(1)).map_err(|e| format!("recipe decoding: {e}"))?;
            raw.clear();
            z.clear();
            for id in ids {
                let index = id
                    .checked_sub(1)
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or("bad piece id")?;
                raw.extend_from_slice(self.bytes(index)?);
                z.extend_from_slice(&self.bytes_zstd(index, &decode)?);
            }
            if raw != *blob || z != *blob {
                return Err(format!(
                    "REASSEMBLY MISMATCH: distinct message {b} of {} does not reassemble to its bytes",
                    self.corpus.blobs.len()
                ));
            }
        }
        Ok(())
    }

    /// Times the reassembly of every message of every row, both layouts.
    fn time_reassembly(&mut self, runs: usize) -> Res<()> {
        let corpus = self.corpus;
        let mut buf: Vec<u8> = Vec::new();
        let mut sink = 0u64;
        let decode = Cell::new(Duration::ZERO);
        let mut run = |zstd: bool| -> Res<()> {
            for b in message_refs(corpus) {
                let enc = self.encoded.get(b as usize).ok_or("a recipe is missing")?;
                let ids = decode_ids(enc, corpus.blob(b).len().max(1))
                    .map_err(|e| format!("recipe decoding: {e}"))?;
                buf.clear();
                for id in ids {
                    let index = id
                        .checked_sub(1)
                        .and_then(|i| u32::try_from(i).ok())
                        .ok_or("bad piece id")?;
                    if zstd {
                        buf.extend_from_slice(&self.bytes_zstd(index, &decode)?);
                    } else {
                        buf.extend_from_slice(self.bytes(index)?);
                    }
                }
                sink = sink.wrapping_add(buf.len() as u64);
            }
            Ok(())
        };
        let raw = timed(runs, || run(false))?;
        let zstd = timed(runs, || run(true))?;
        std::hint::black_box(sink);
        self.stats.reassemble = raw;
        self.stats.reassemble_zstd = zstd;
        Ok(())
    }
}

/// Today's body search for one needle: `find_ci` over the request and the
/// response bytes of every row.
#[derive(Debug, Clone, Default)]
pub struct FullScan {
    /// Ids of the matching rows, in row order.
    pub ids: Vec<i64>,
    /// Bytes the scan looked at (up to the end of the first match in each
    /// message, the whole message otherwise).
    pub bytes: u64,
    /// Median wall time.
    pub time: Duration,
}

/// Bytes `find_ci` looks at in `hay`, and whether it matched.
fn scan(hay: &[u8], needle: &[u8]) -> (bool, u64) {
    match find_ci(hay, needle) {
        Some(at) => (true, (at + needle.len()) as u64),
        None if hay.len() < needle.len() => (false, 0),
        None => (false, hay.len() as u64),
    }
}

/// Runs the full scan for `needle`.
pub fn full_scan(corpus: &Corpus, needle: &[u8], runs: usize) -> Res<FullScan> {
    let mut out = FullScan::default();
    out.time = timed(runs, || {
        out.ids.clear();
        out.bytes = 0;
        for row in &corpus.rows {
            let (mut hit, bytes) = scan(corpus.blob(row.req), needle);
            out.bytes += bytes;
            if let (false, Some(resp)) = (hit, row.resp) {
                let (h, bytes) = scan(corpus.blob(resp), needle);
                out.bytes += bytes;
                hit = h;
            }
            if hit {
                out.ids.push(row.id);
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// The piece scan for one needle over one cut of the corpus.
#[derive(Debug, Clone, Default)]
pub struct PieceScanResult {
    /// Matching rows (equal to the full scan's, or the tool has failed).
    pub hits: u64,
    /// Bytes looked at: each needed piece once, plus candidate checks.
    pub bytes: u64,
    /// Distinct pieces scanned (head lines; bodies only when rows were
    /// left undecided, and then only those the rows name).
    pub pieces: u64,
    /// Rows the head lines did not decide.
    pub undecided: u64,
    /// Candidates of a long needle checked with the whole needle.
    pub verified: u64,
    /// Median wall time over layout 3 (pieces in memory, raw).
    pub time: Duration,
    /// Median wall time over layout 4, decompression included.
    pub time_zstd: Duration,
    /// The decompression part of `time_zstd`, summed over the workers.
    pub decode_time: Duration,
}

/// A scan error as the tool's text.
pub(super) fn scan_error(e: ScanError<String>) -> String {
    match e {
        ScanError::Source(e) => e,
        other => format!("a stored piece could not be scanned: {other}"),
    }
}

/// The options of a piece scan with `workers` threads.
pub(super) fn scan_options(workers: usize) -> ScanOptions {
    ScanOptions {
        workers,
        piece_cap: DECODE_CAP,
        ..ScanOptions::default()
    }
}

/// Searches `needle` through the pieces in two passes (head lines, then
/// the bodies the undecided rows name), decoding and scanning on
/// `workers` threads. Fails loudly (ids and counts only) when the
/// matching rows differ from `full`.
pub fn piece_scan(
    pieced: &Pieced<'_>,
    needle: &[u8],
    full: &FullScan,
    runs: usize,
    workers: usize,
) -> Res<PieceScanResult> {
    let corpus = pieced.corpus;
    let opts = scan_options(workers);
    let count = pieced.pieces.len() as u32;
    let mut out = PieceScanResult::default();
    let mut times = [Vec::new(), Vec::new()];
    let mut decodes = Vec::new();
    for zstd in [false, true] {
        for _ in 0..runs.max(1) {
            let decode = Cell::new(Duration::ZERO);
            let start = Instant::now();
            let mut search = RowSearch::<u32, i64>::new(needle);
            let stored = |k: u32| -> Res<(u32, Codec, &[u8])> {
                if zstd {
                    pieced.stored(k).map(|(codec, bytes)| (k, codec, bytes))
                } else {
                    pieced.bytes(k).map(|bytes| (k, Codec::Raw, bytes))
                }
            };
            let fetch = |k: u32| {
                if zstd {
                    pieced.bytes_zstd(k, &decode)
                } else {
                    pieced.bytes(k).map(Cow::Borrowed)
                }
            };
            // Pass 1: the head lines.
            let heads = (0..count).filter(|&k| pieced.is_head(k)).map(stored);
            let mut spent = observe_stored(search.searcher(), heads, &opts)
                .map_err(scan_error)?
                .decode;
            let mut ids = Vec::new();
            for row in &corpus.rows {
                let resp = row.resp.map(|r| pieced.recipe(r));
                if search.head_pass(row.id, pieced.recipe(row.req), resp, fetch)? {
                    ids.push(row.id);
                }
            }
            // Pass 2: the body pieces the undecided rows name (all of
            // them when they were too many to list).
            let undecided = search.undecided();
            if undecided > 0 {
                let wanted: Vec<u32> = match search.take_wanted() {
                    Some(wanted) => {
                        let mut wanted: Vec<u32> = wanted.into_iter().collect();
                        wanted.sort_unstable();
                        wanted
                    }
                    None => (0..count).filter(|&k| !pieced.is_head(k)).collect(),
                };
                spent += observe_stored(search.searcher(), wanted.into_iter().map(stored), &opts)
                    .map_err(scan_error)?
                    .decode;
                ids.clear();
                for row in &corpus.rows {
                    let resp = row.resp.map(|r| pieced.recipe(r));
                    if search.body_pass(row.id, pieced.recipe(row.req), resp, fetch)? {
                        ids.push(row.id);
                    }
                }
            }
            let took = start.elapsed();
            if ids != full.ids {
                let what = format!(
                    "avg {}/{}, {}",
                    pieced.stats.avg_text,
                    pieced.stats.avg_binary,
                    if zstd { "pieces+zstd" } else { "pieces" }
                );
                return Err(search_mismatch(&what, &ids, &full.ids));
            }
            let stats = search.stats();
            out.hits = ids.len() as u64;
            out.bytes = stats.bytes_scanned;
            out.pieces = stats.pieces_scanned;
            out.undecided = undecided;
            out.verified = stats.verified;
            if zstd {
                times[1].push(took);
                decodes.push(spent + decode.get());
            } else {
                times[0].push(took);
            }
        }
    }
    let [raw, zstd] = times;
    out.time = median(raw);
    out.time_zstd = median(zstd);
    out.decode_time = median(decodes);
    Ok(out)
}

/// How fast one thread scans the distinct pieces for the needles, in
/// MiB/s: with `find_ci` (the store's rule as it is written today) and
/// with the automaton the piece scan uses. Both give the same answers
/// (property-tested in the library); only the speed differs.
pub fn engine_speed(pieced: &Pieced<'_>, needles: &[&[u8]]) -> Res<(f64, f64)> {
    let count = pieced.pieces.len() as u32;
    let mut speeds = [0f64; 2];
    for (slot, plain) in speeds.iter_mut().zip([true, false]) {
        let (mut bytes, mut time) = (0u64, Duration::ZERO);
        for needle in needles.iter().filter(|n| !n.is_empty()) {
            let needle = if plain {
                Needle::plain(needle)
            } else {
                Needle::new(needle)
            };
            let start = Instant::now();
            for k in 0..count {
                bytes += needle.scan(pieced.bytes(k)?).scanned as u64;
            }
            time += start.elapsed();
        }
        *slot = bytes as f64 / (1024.0 * 1024.0) / time.as_secs_f64().max(1e-9);
    }
    let [plain, automaton] = speeds;
    Ok((plain, automaton))
}

/// The loud failure text of a search mismatch: entry ids and counts only.
/// `what` names the scan that disagreed with the in-memory full scan.
pub(super) fn search_mismatch(what: &str, other: &[i64], full: &[i64]) -> String {
    let only = |a: &[i64], b: &[i64]| -> Vec<i64> {
        let b: std::collections::HashSet<i64> = b.iter().copied().collect();
        a.iter().copied().filter(|id| !b.contains(id)).collect()
    };
    let (missed, extra) = (only(full, other), only(other, full));
    let show = |ids: &[i64]| -> String {
        let head: Vec<String> = ids.iter().take(10).map(i64::to_string).collect();
        let more = if ids.len() > 10 { ", …" } else { "" };
        format!("{} ({}{more})", ids.len(), head.join(", "))
    };
    format!(
        "SEARCH MISMATCH ({what}): full scan {} rows, piece scan {} rows; \
         entry ids only in the full scan: {}; only in the piece scan: {}",
        full.len(),
        other.len(),
        show(&missed),
        show(&extra),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(kind: PieceKind, refs: u64, len: u32) -> Piece {
        Piece {
            blob: 0,
            start: 0,
            len,
            kind,
            refs,
            hint: PackHint::Unknown,
        }
    }

    #[test]
    fn dirty_pieces_and_runs_follow_the_definition() {
        use PieceKind::{Body, Head};
        let pieces = [
            piece(Head, 5, 10),  // 0 shared head line
            piece(Body, 1, 100), // 1 once
            piece(Body, 4, 50),  // 2 shared body
            piece(Body, 1, 7),   // 3 once
            piece(Body, 1, 9),   // 4 once
            piece(Body, 1, 11),  // 5 once, at the end of its recipe
            piece(Head, 1, 13),  // 6 a once-referenced head line
            piece(Body, 1, 17),  // 7 once, after a once-referenced piece
        ];
        let recipes = vec![
            // shared, once, shared: a dirty piece (and a run of one).
            vec![0, 1, 2],
            // shared, once, once, shared: a run of two, no dirty piece.
            vec![0, 3, 4, 2],
            // Nothing after it: not dirty.
            vec![2, 5],
            // Not preceded by a shared piece: not dirty.
            vec![6, 7, 2],
            vec![],
            vec![0],
        ];
        assert_eq!(
            dirty(&pieces, &recipes, &|i| u64::from(i) + 1),
            Dirty {
                pieces: 1,
                bytes: 100,
                runs: 2,
                run_bytes: 116,
                // Stored sizes here are index + 1: piece 1; pieces 1, 3, 4.
                stored_bytes: 2,
                run_stored_bytes: 11,
            }
        );
    }

    #[test]
    fn the_median_is_the_middle_sample() {
        let d = Duration::from_millis;
        assert_eq!(median(vec![d(9), d(1), d(5)]), d(5));
        assert_eq!(median(vec![]), Duration::ZERO);
    }
}
