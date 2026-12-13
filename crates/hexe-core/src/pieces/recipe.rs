//! A message as a recipe: head-line pieces, then body pieces.
//!
//! [`cut_message`] combines the head cutter ([`super::head`]) and the body
//! chunker ([`super::chunk`]): the ranges it yields are consecutive,
//! non-empty and cover the message exactly, so concatenating the pieces
//! gives the message back for any bytes.
//!
//! The body is chunked with one of two size sets, picked by a cheap look at
//! its first bytes ([`classify_body`]): text bodies change in small places
//! (tokens, ids) and want small pieces; binary bodies are either identical
//! or unrelated and want large ones.
//!
//! A piece's identity is the SHA-256 of its raw bytes ([`PieceId`]).
//!
//! **Recipe encoding** ([`encode_ids`]/[`decode_ids`]). A stored recipe is
//! the list of its pieces' row ids as LEB128 varints. Each entry is
//! `id << 1 | run`; with `run` set a second varint `n` follows and the
//! entry stands for the `n + 2` consecutive ids `id, id + 1, …`. Pieces
//! inserted together get consecutive row ids, so a body met again (a static
//! asset, a shared layout) costs a few bytes however many pieces it has.

use std::ops::Range;

use sha2::{Digest, Sha256};

use super::chunk::{chunks, ChunkParamError, ChunkParams, Chunks};
use super::head::{head_lines, HeadLines};

/// How much of a body [`classify_body`] looks at.
pub const CLASSIFY_SAMPLE: usize = 4096;

/// The identity of a piece: the SHA-256 of its raw bytes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PieceId(pub [u8; 32]);

impl PieceId {
    /// The id of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// The 32 hash bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::hash::Hash for PieceId {
    /// Feeds the first eight bytes only: the id is already a uniform hash,
    /// and the map's own keyed hasher still protects against chosen ids.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let [a, b, c, d, e, f, g, h, ..] = self.0;
        state.write_u64(u64::from_le_bytes([a, b, c, d, e, f, g, h]));
    }
}

impl std::fmt::Debug for PieceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PieceId(")?;
        for b in self.0.iter().take(6) {
            write!(f, "{b:02x}")?;
        }
        f.write_str("…)")
    }
}

/// Which part of the message a piece came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PieceKind {
    /// A head line (with its terminator).
    Head,
    /// A chunk of the body.
    Body,
}

/// One piece of a cut message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceRef {
    /// Where the piece sits in the message.
    pub range: Range<usize>,
    /// Head line or body chunk.
    pub kind: PieceKind,
}

/// What a body looks like to the chunker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyClass {
    /// Text (HTML, JSON, scripts, forms): small pieces.
    Text,
    /// Binary or compressed: large pieces.
    Binary,
}

/// Classifies a body from its first [`CLASSIFY_SAMPLE`] bytes: binary when
/// the sample holds a NUL byte, or when more than one byte in 32 is a C0
/// control other than tab, LF, FF, CR and ESC (or DEL). Bytes from `0x80`
/// up do not count: they are ordinary in UTF-8 and legacy text. An empty
/// body is text.
pub fn classify_body(body: &[u8]) -> BodyClass {
    let sample = body.get(..body.len().min(CLASSIFY_SAMPLE)).unwrap_or(body);
    let mut controls = 0usize;
    for &b in sample {
        match b {
            0 => return BodyClass::Binary,
            b'\t' | b'\n' | 0x0c | b'\r' | 0x1b => {}
            0x01..=0x1f | 0x7f => controls += 1,
            _ => {}
        }
    }
    if controls * 32 > sample.len() {
        BodyClass::Binary
    } else {
        BodyClass::Text
    }
}

/// Piece sizes for a message's body, by body class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CutParams {
    /// Sizes for text bodies.
    pub body_text: ChunkParams,
    /// Sizes for binary bodies.
    pub body_binary: ChunkParams,
}

impl CutParams {
    /// Sizes from two averages (each a power of two between 64 B and
    /// 64 KiB; see [`ChunkParams::with_avg`]).
    pub fn with_avgs(text: usize, binary: usize) -> Result<Self, ChunkParamError> {
        Ok(Self {
            body_text: ChunkParams::with_avg(text)?,
            body_binary: ChunkParams::with_avg(binary)?,
        })
    }

    /// The sizes used for a body of `class`.
    pub const fn for_class(&self, class: BodyClass) -> &ChunkParams {
        match class {
            BodyClass::Text => &self.body_text,
            BodyClass::Binary => &self.body_binary,
        }
    }
}

/// The pieces of one message, in order. See [`cut_message`].
#[derive(Debug, Clone)]
pub struct CutMessage<'a> {
    head: HeadLines<'a>,
    body: Chunks<'a>,
    body_start: usize,
    class: BodyClass,
}

impl CutMessage<'_> {
    /// Where the body pieces start: the end of the head, or earlier when a
    /// hostile head hit the head cutter's piece cap.
    pub const fn body_start(&self) -> usize {
        self.body_start
    }

    /// Where the head ends by the parser's rule.
    pub const fn head_end(&self) -> usize {
        self.head.head_end()
    }

    /// How the bytes from [`Self::body_start`] on were classified.
    pub const fn body_class(&self) -> BodyClass {
        self.class
    }
}

impl Iterator for CutMessage<'_> {
    type Item = PieceRef;

    fn next(&mut self) -> Option<PieceRef> {
        if let Some(range) = self.head.next() {
            return Some(PieceRef {
                range,
                kind: PieceKind::Head,
            });
        }
        let r = self.body.next()?;
        Some(PieceRef {
            range: self.body_start + r.start..self.body_start + r.end,
            kind: PieceKind::Body,
        })
    }
}

/// Cuts `message` into pieces: its head lines, then its body in
/// content-defined chunks. Never panics; allocates nothing; concatenating
/// the ranges gives `message`.
pub fn cut_message<'a>(message: &'a [u8], params: &CutParams) -> CutMessage<'a> {
    let head = head_lines(message);
    // Where the head cutter will stop (a second pass over the head only).
    let mut probe = head.clone();
    for _ in probe.by_ref() {}
    let body_start = probe.consumed();
    let body = message.get(body_start..).unwrap_or_default();
    let class = classify_body(body);
    CutMessage {
        head,
        body: chunks(body, params.for_class(class)),
        body_start,
        class,
    }
}

/// Why a recipe could not be encoded or decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RecipeError {
    /// A piece row id does not fit the encoding (above `i64::MAX`).
    #[error("piece row id {0} is too large for a recipe")]
    IdTooLarge(u64),
    /// The bytes end inside a number, or a number overflows 64 bits.
    #[error("recipe is damaged at byte {0}")]
    Damaged(usize),
    /// The recipe names more pieces than the caller allows.
    #[error("recipe names more than {0} pieces")]
    TooManyPieces(usize),
}

/// Largest id the encoding carries (ids are SQLite row ids).
const MAX_ID: u64 = i64::MAX as u64;

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get_varint(bytes: &[u8], pos: &mut usize) -> Result<u64, RecipeError> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*pos).ok_or(RecipeError::Damaged(*pos))?;
        let bits = u64::from(b & 0x7f);
        // The tenth byte may only carry the one remaining bit.
        if shift == 63 && bits > 1 {
            return Err(RecipeError::Damaged(*pos));
        }
        *pos += 1;
        value |= bits << shift;
        if b & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(RecipeError::Damaged(*pos))
}

/// Encodes a recipe (piece row ids in message order) as varints with runs
/// of consecutive ids folded (see the module text).
pub fn encode_ids(ids: &[u64]) -> Result<Vec<u8>, RecipeError> {
    let mut out = Vec::with_capacity(ids.len().min(1 << 16) + 2);
    let mut i = 0;
    while let Some(&first) = ids.get(i) {
        if first > MAX_ID {
            return Err(RecipeError::IdTooLarge(first));
        }
        let mut run = 1usize;
        while ids.get(i + run).copied() == first.checked_add(run as u64) {
            run += 1;
        }
        // The last id of the run must fit too.
        if first.saturating_add(run as u64 - 1) > MAX_ID {
            return Err(RecipeError::IdTooLarge(
                first.saturating_add(run as u64 - 1),
            ));
        }
        if run >= 2 {
            put_varint(&mut out, (first << 1) | 1);
            put_varint(&mut out, run as u64 - 2);
        } else {
            put_varint(&mut out, first << 1);
        }
        i += run;
    }
    Ok(out)
}

/// Decodes a recipe written by [`encode_ids`]. `max_pieces` bounds the
/// result *before* anything is allocated for a run, so a damaged or hostile
/// recipe is an error, never a huge allocation or a panic.
pub fn decode_ids(bytes: &[u8], max_pieces: usize) -> Result<Vec<u64>, RecipeError> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let at = pos;
        let head = get_varint(bytes, &mut pos)?;
        let first = head >> 1;
        let run = if head & 1 == 1 {
            get_varint(bytes, &mut pos)?
                .checked_add(2)
                .ok_or(RecipeError::Damaged(at))?
        } else {
            1
        };
        let room = (max_pieces - out.len().min(max_pieces)) as u64;
        if run > room {
            return Err(RecipeError::TooManyPieces(max_pieces));
        }
        // `first <= i64::MAX` (a shifted u64); a run past it is damage.
        let last = first.checked_add(run - 1).filter(|&l| l <= MAX_ID);
        let Some(last) = last else {
            return Err(RecipeError::Damaged(at));
        };
        out.extend(first..=last);
    }
    Ok(out)
}

/// Encodes a stored message recipe: the number of head-line pieces, the
/// head-line piece ids and the body piece ids
/// (`varint(head.len()) ++ ids(head) ++ ids(body)`; see [`encode_ids`]).
pub fn encode_recipe(head: &[u64], body: &[u64]) -> Result<Vec<u8>, RecipeError> {
    let mut out = Vec::with_capacity(4);
    put_varint(&mut out, head.len() as u64);
    out.extend_from_slice(&encode_ids(head)?);
    out.extend_from_slice(&encode_ids(body)?);
    Ok(out)
}

/// Decodes a recipe written by [`encode_recipe`]: the piece ids in message
/// order and how many of them, from the start, are head-line pieces.
/// `max_pieces` bounds the result before anything is allocated; a head
/// count larger than the number of ids is damage.
pub fn decode_recipe(bytes: &[u8], max_pieces: usize) -> Result<(Vec<u64>, usize), RecipeError> {
    let mut pos = 0;
    let head = get_varint(bytes, &mut pos)?;
    let ids = decode_ids(bytes.get(pos..).unwrap_or_default(), max_pieces)?;
    match usize::try_from(head) {
        Ok(head) if head <= ids.len() => Ok((ids, head)),
        _ => Err(RecipeError::Damaged(0)),
    }
}

/// The head-line piece ids of a recipe written by [`encode_recipe`],
/// appended to `out`; the body ids are not decoded. Returns how many were
/// appended. `max_pieces` bounds the head count before anything is
/// allocated; a recipe that ends before its head count, or a run that
/// crosses from the head ids into the body ids, is damage.
pub fn decode_recipe_head(
    bytes: &[u8],
    max_pieces: usize,
    out: &mut Vec<u64>,
) -> Result<usize, RecipeError> {
    let mut pos = 0;
    let head = get_varint(bytes, &mut pos)?;
    let head = usize::try_from(head)
        .ok()
        .filter(|&h| h <= max_pieces)
        .ok_or(RecipeError::TooManyPieces(max_pieces))?;
    let start = out.len();
    while out.len() - start < head {
        let at = pos;
        if pos >= bytes.len() {
            return Err(RecipeError::Damaged(at));
        }
        let tag = get_varint(bytes, &mut pos)?;
        let first = tag >> 1;
        let run = if tag & 1 == 1 {
            get_varint(bytes, &mut pos)?
                .checked_add(2)
                .ok_or(RecipeError::Damaged(at))?
        } else {
            1
        };
        let room = (head - (out.len() - start)) as u64;
        let last = first.checked_add(run - 1).filter(|&l| l <= MAX_ID);
        match last {
            Some(last) if run <= room => out.extend(first..=last),
            _ => return Err(RecipeError::Damaged(at)),
        }
    }
    Ok(head)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::pieces::head::{MAX_HEAD_PIECES, MAX_LINE};

    fn params(text: usize, binary: usize) -> CutParams {
        CutParams::with_avgs(text, binary).unwrap()
    }

    /// A stored recipe round-trips with its head count; a head count past
    /// the ids, a cut-off recipe and one over the cap are damage.
    #[test]
    fn stored_recipes_round_trip_and_reject_damage() {
        let cases: [(&[u64], &[u64]); 6] = [
            (&[], &[]),
            (&[1, 2, 3], &[]),
            (&[], &[9, 10, 11, 500]),
            (&[7, 7, 7, 2], &[2, 3, 4, u64::from(u32::MAX), 1]),
            (&[5], &[6]),
            (&[1, 2, 3, 4], &[5, 6, 7, 8]),
        ];
        for (head, body) in cases {
            let bytes = encode_recipe(head, body).unwrap();
            let (ids, heads) = decode_recipe(&bytes, 64).unwrap();
            assert_eq!(heads, head.len());
            assert_eq!(ids, [head, body].concat());
        }
        let bytes = encode_recipe(&[1, 2, 3], &[4, 5]).unwrap();
        assert!(decode_recipe(&bytes, 4).is_err(), "over the cap");
        assert!(decode_recipe(&[], 64).is_err(), "no head count");
        assert!(
            decode_recipe(&[0x7f], 64).is_err(),
            "head count past the ids"
        );
        let mut more_heads = bytes.clone();
        more_heads[0] = 6;
        assert!(decode_recipe(&more_heads, 64).is_err());
        for cut in 1..bytes.len() {
            // Shorter is other ids or damage, never a panic.
            let _ = decode_recipe(&bytes[..cut], 64);
        }
    }

    /// The head-only decoder gives the head ids `decode_recipe` gives,
    /// appends to what is there, and refuses damage and a head over the cap.
    #[test]
    fn head_only_decoding_matches_the_whole_decoder() {
        let cases: [(&[u64], &[u64]); 5] = [
            (&[], &[]),
            (&[1, 2, 3], &[]),
            (&[], &[9, 10]),
            (&[7, 7, 8, 9, 10, 2], &[11, 12]),
            (&[5], &[6, 7, 8]),
        ];
        for (head, body) in cases {
            let bytes = encode_recipe(head, body).unwrap();
            let mut out = vec![99];
            assert_eq!(
                decode_recipe_head(&bytes, 64, &mut out).unwrap(),
                head.len()
            );
            assert_eq!(out, [&[99][..], head].concat());
        }
        let bytes = encode_recipe(&[1, 2, 3], &[4]).unwrap();
        assert!(
            decode_recipe_head(&bytes, 2, &mut Vec::new()).is_err(),
            "cap"
        );
        assert!(decode_recipe_head(&[], 64, &mut Vec::new()).is_err());
        assert!(
            decode_recipe_head(&[3], 64, &mut Vec::new()).is_err(),
            "short"
        );
        // A run of 4 ids under a head count of 2 crosses into the body.
        let run = encode_recipe(&[1, 2, 3, 4], &[]).unwrap();
        let mut crossing = run.clone();
        crossing[0] = 2;
        assert!(decode_recipe_head(&crossing, 64, &mut Vec::new()).is_err());
        for cut in 0..bytes.len() {
            let _ = decode_recipe_head(&bytes[..cut], 64, &mut Vec::new());
        }
    }

    fn joined(msg: &[u8], p: &CutParams) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 0;
        for piece in cut_message(msg, p) {
            assert_eq!(piece.range.start, at, "pieces are consecutive");
            assert!(!piece.range.is_empty());
            at = piece.range.end;
            out.extend_from_slice(msg.get(piece.range).unwrap());
        }
        out
    }

    /// One whole message cut: head lines, then body chunks. On-disk
    /// format, like the chunker's cuts.
    #[test]
    fn a_cut_message_is_pinned() {
        let mut message =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-Trace: a\r\n\r\n".to_vec();
        message.extend_from_slice(&super::super::chunk::tests::pinned_input(1500));
        let params = CutParams::with_avgs(256, 1024).unwrap();
        let cut: Vec<(usize, bool)> = cut_message(&message, &params)
            .map(|p| (p.range.end, p.kind == PieceKind::Head))
            .collect();
        assert_eq!(cut, PINNED_MESSAGE);
    }

    const PINNED_MESSAGE: [(usize, bool); 10] = [
        (17, true),
        (42, true),
        (54, true),
        (56, true),
        (203, false),
        (668, false),
        (851, false),
        (1235, false),
        (1439, false),
        (1556, false),
    ];

    #[test]
    fn head_lines_then_body_chunks() {
        let p = params(64, 256);
        let mut msg = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec();
        let head_len = msg.len();
        for i in 0..400 {
            msg.extend_from_slice(format!("<li>item number {i}</li>\n").as_bytes());
        }
        let cut = cut_message(&msg, &p);
        assert_eq!(cut.body_start(), head_len);
        assert_eq!(cut.head_end(), head_len);
        assert_eq!(cut.body_class(), BodyClass::Text);
        let pieces: Vec<PieceRef> = cut.collect();
        let heads: Vec<&PieceRef> = pieces
            .iter()
            .filter(|p| p.kind == PieceKind::Head)
            .collect();
        assert_eq!(heads.len(), 3);
        assert!(pieces.iter().skip(3).all(|p| p.kind == PieceKind::Body));
        assert!(pieces.len() > 3 + 20, "the body is cut into many pieces");
        assert_eq!(joined(&msg, &p), msg);
    }

    #[test]
    fn edge_messages_reassemble() {
        let p = params(64, 64);
        for msg in [
            &b""[..],
            b"x",
            b"\n",
            b"\r\n\r\n",
            b"GET / HTTP/1.1\r\n\r\n",
            b"no line terminators and no body at all",
            b"A\nB\n\nbody with bare LF head",
        ] {
            assert_eq!(joined(msg, &p), msg);
        }
        let same = vec![b'a'; 50_000];
        assert_eq!(joined(&same, &p), same);
        let mut long_line = vec![b'q'; 100 * 1024];
        long_line.extend_from_slice(b"\r\n\r\nbody");
        assert_eq!(joined(&long_line, &p), long_line);
    }

    #[test]
    fn a_hostile_head_spills_into_the_body_chunker() {
        let p = params(64, 64);
        let msg = vec![b'h'; MAX_LINE * (MAX_HEAD_PIECES + 3)];
        let cut = cut_message(&msg, &p);
        assert_eq!(cut.body_start(), MAX_LINE * MAX_HEAD_PIECES);
        assert_eq!(cut.head_end(), msg.len());
        let pieces: Vec<PieceRef> = cut.collect();
        let heads = pieces.iter().filter(|p| p.kind == PieceKind::Head).count();
        assert_eq!(heads, MAX_HEAD_PIECES);
        assert_eq!(joined(&msg, &p), msg);
    }

    #[test]
    fn the_classifier_tells_text_from_binary() {
        assert_eq!(classify_body(b""), BodyClass::Text);
        assert_eq!(classify_body(b"{\"a\": [1, 2, 3]}\r\n"), BodyClass::Text);
        assert_eq!(
            classify_body("caf\u{e9} na\u{ef}ve \u{65e5}\u{672c}".as_bytes()),
            BodyClass::Text
        );
        assert_eq!(
            classify_body(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            BodyClass::Binary
        );
        assert_eq!(classify_body(&[1, 2, 3, 4, b'a', b'b']), BodyClass::Binary);
        // A NUL past the sample is not seen.
        let mut late = vec![b'a'; CLASSIFY_SAMPLE];
        late.push(0);
        assert_eq!(classify_body(&late), BodyClass::Text);
        // The binary sizes are used for a binary body.
        let p = params(64, 4096);
        let mut msg = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        msg.extend((0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
        let cut = cut_message(&msg, &p);
        assert_eq!(cut.body_class(), BodyClass::Binary);
        assert!(cut.filter(|p| p.kind == PieceKind::Body).count() < 40);
    }

    #[test]
    fn piece_ids_are_sha256() {
        // SHA-256 of the empty string and of "abc" (FIPS 180-2 vectors).
        assert_eq!(
            PieceId::of(b"").as_bytes().get(..4),
            Some(&[0xe3, 0xb0, 0xc4, 0x42][..])
        );
        assert_eq!(
            PieceId::of(b"abc").as_bytes().get(..4),
            Some(&[0xba, 0x78, 0x16, 0xbf][..])
        );
        assert_ne!(PieceId::of(b"a"), PieceId::of(b"b"));
        assert_eq!(
            format!("{:?}", PieceId::of(b"abc")),
            "PieceId(ba7816bf8f01…)"
        );
    }

    #[test]
    fn recipes_fold_runs() {
        assert_eq!(encode_ids(&[]).unwrap(), Vec::<u8>::new());
        assert_eq!(encode_ids(&[5]).unwrap(), vec![10]);
        // 7,8,9,10 → (7 << 1 | 1), 4 - 2.
        assert_eq!(encode_ids(&[7, 8, 9, 10]).unwrap(), vec![15, 2]);
        let ids = [3, 4, 9, 9, 10, 300, 1, 2, 3, 4, 5, 6];
        let enc = encode_ids(&ids).unwrap();
        assert_eq!(decode_ids(&enc, 100).unwrap(), ids);
        // A thousand consecutive pieces cost a few bytes.
        let run: Vec<u64> = (1_000_000..1_001_000).collect();
        let enc = encode_ids(&run).unwrap();
        assert!(enc.len() <= 6, "{} bytes", enc.len());
        assert_eq!(decode_ids(&enc, 1000).unwrap(), run);
        assert_eq!(decode_ids(&enc, 999), Err(RecipeError::TooManyPieces(999)));
        assert_eq!(
            encode_ids(&[u64::MAX]),
            Err(RecipeError::IdTooLarge(u64::MAX))
        );
        let top = i64::MAX as u64;
        assert_eq!(
            decode_ids(&encode_ids(&[top - 1, top]).unwrap(), 2).unwrap(),
            vec![top - 1, top]
        );
    }

    #[test]
    fn damaged_recipes_are_errors() {
        // Ends inside a number.
        assert_eq!(decode_ids(&[0x80], 10), Err(RecipeError::Damaged(1)));
        // A run with no length.
        assert_eq!(decode_ids(&[0x03], 10), Err(RecipeError::Damaged(1)));
        // An eleven-byte number.
        assert!(decode_ids(&[0xff; 11], 10).is_err());
        // A run claiming 2^60 pieces: refused before allocating.
        let mut huge = vec![0x03];
        put_varint(&mut huge, 1 << 60);
        assert_eq!(
            decode_ids(&huge, 1 << 20),
            Err(RecipeError::TooManyPieces(1 << 20))
        );
        // A run that walks past the largest id.
        let mut over = Vec::new();
        put_varint(&mut over, ((i64::MAX as u64) << 1) | 1);
        put_varint(&mut over, 0);
        assert_eq!(decode_ids(&over, 10), Err(RecipeError::Damaged(0)));
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

        #[test]
        fn cut_pieces_concatenate_to_the_message(
            head in crate::pieces::head::tests::messy_bytes(),
            body in proptest::collection::vec(proptest::num::u8::ANY, 0..3000),
            a in 0u32..11, b in 0usize..16, c in 0usize..8,
            d in 0u32..11,
        ) {
            let p = CutParams {
                body_text: crate::pieces::chunk::tests::params_from(a, b, c),
                body_binary: crate::pieces::chunk::tests::params_from(d, c, b),
            };
            let mut msg = head;
            msg.extend_from_slice(&body);
            proptest::prop_assert_eq!(joined(&msg, &p), msg);
        }

        #[test]
        fn recipes_round_trip(
            ids in proptest::collection::vec(
                proptest::prop_oneof![0u64..40, 0u64..=(i64::MAX as u64)], 0..200),
            consecutive in proptest::collection::vec((0u64..1_000_000, 1usize..40), 0..6),
        ) {
            let mut all = ids;
            for (start, n) in consecutive {
                all.extend(start..start + n as u64);
            }
            let enc = encode_ids(&all).unwrap();
            proptest::prop_assert_eq!(decode_ids(&enc, all.len()).unwrap(), all);
        }

        #[test]
        fn decoding_garbage_never_panics(
            bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..64),
        ) {
            if let Ok(ids) = decode_ids(&bytes, 4096) {
                proptest::prop_assert!(ids.len() <= 4096);
            }
        }
    }
}
