//! Template refinement (PS4), measured: layout 4 (pieces + zstd) where a
//! body piece that would be new is split at the exact difference from the
//! same place of the previous message of the same endpoint, so the
//! unchanged prefix and suffix become shared pieces and only the
//! differing middle stays unique.
//!
//! # Definitions
//!
//! - **Endpoint:** method + host (lower case) + path without query or
//!   fragment, from the request ([`endpoint_key`]). The host is the
//!   authority of an absolute-form target, else the `Host` header.
//! - **Template:** the previous message of the same side (responses; with
//!   [`TemplateParams::requests`] also requests) of the same endpoint, in
//!   row order, as it was stored (its refined recipe).
//! - **Region:** a maximal run of body pieces of the plain cut that are
//!   not stored yet (their hash is unknown when the message comes in).
//! - **Same position:** the region is anchored on the piece before it (or
//!   the start of the body) and the piece after it (or the end of the
//!   body). The template region runs from the end of the left anchor's
//!   first occurrence in the template's body to the start of the right
//!   anchor's first occurrence after it. An anchor the template does not
//!   hold falls back to the same body offset.
//! - **Split:** `p` = the common prefix of region and template region,
//!   `s` = the common suffix of the rest. The template pieces lying wholly
//!   in the common prefix, from its start, are reused as they are (shared
//!   for free); so are those wholly in the common suffix, from its end.
//!   What is left of the prefix (or suffix) becomes one new piece when it
//!   is at least [`TemplateParams::min_split`] bytes, else it joins the
//!   middle. The middle keeps the plain cut's boundaries that fall inside
//!   it. A region whose split would equal the plain cut is left alone.
//!   Anchoring and split are the store's own code
//!   (`hexe_core::pieces::template::{locate, split}`).
//!
//! A refined piece is just another body piece in the recipe: the schema
//! does not change. Identical whole messages share a recipe here as in
//! every layout of the tool (the store would cut such a message again and
//! refine it against the newer template, with the same pieces in the
//! common case).

use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use hexe_core::pieces::template::{locate, split, Anchor};
use hexe_core::pieces::{cut_message, head_end, CutParams, PackParams, PieceId, PieceKind};

use super::load::Corpus;
use super::measure::{finish, intern, Baseline, Piece, PieceStats, Pieced};
use super::Res;

/// What the store's endpoint map would keep per endpoint beyond the
/// pieces: the key hash and the map entry.
pub const MAP_ENDPOINT_COST: u64 = 64;
/// What it would keep per body piece of an endpoint's last message: the
/// piece id and its length.
pub const MAP_PIECE_COST: u64 = 12;

/// One template-refined layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateParams {
    /// The smallest new prefix or suffix piece (smaller ones join the
    /// differing middle).
    pub min_split: usize,
    /// Refine requests against the previous request of the endpoint too.
    pub requests: bool,
}

/// What the refinement did, and what it would cost the store.
#[derive(Debug, Clone, Default)]
pub struct TemplateStats {
    /// The layout's parameters.
    pub min_split: usize,
    /// See [`TemplateParams::requests`].
    pub requests: bool,
    /// Distinct messages cut.
    pub messages: u64,
    /// Messages with at least one refined region.
    pub messages_refined: u64,
    /// Regions of new body pieces met in messages that had a template.
    pub regions: u64,
    /// Regions with a non-empty template region to compare.
    pub templated: u64,
    /// Regions cut differently from the plain cut.
    pub refined: u64,
    /// Template piece references reused: count and bytes.
    pub reused: (u64, u64),
    /// New prefix and suffix pieces cut at a difference: count and bytes
    /// (also counted when the bytes turned out to be stored already).
    pub split: (u64, u64),
    /// Bytes of the differing middles of refined regions.
    pub middle_bytes: u64,
    /// Template bytes compared: what the store would read back per insert.
    pub compared_bytes: u64,
    /// Time of the refinement step alone (part of the cut time): anchors,
    /// comparisons, hashing the new pieces.
    pub refine_time: Duration,
    /// Endpoints (per side) at the end.
    pub endpoints: u64,
    /// The store's endpoint map at the end, estimated: per endpoint
    /// [`MAP_ENDPOINT_COST`] plus [`MAP_PIECE_COST`] per body piece of its
    /// last message.
    pub map_bytes: u64,
    /// The bodies of every endpoint's last message: what a cache of them
    /// would hold instead of reading the template back.
    pub body_cache_bytes: u64,
}

/// The endpoint of a request (the store's rule).
pub use hexe_core::pieces::template::endpoint_key;

/// A message's body pieces: (piece index, length), in order.
type BodyPieces = Vec<(u32, usize)>;

/// The cut state of one template-refined layout.
struct Cutter<'c> {
    corpus: &'c Corpus,
    base: &'c Baseline,
    params: &'c CutParams,
    t: Option<TemplateParams>,
    index: HashMap<PieceId, u32>,
    list: Vec<Piece>,
    recipes: Vec<Option<Vec<u32>>>,
    heads: Vec<u32>,
    stats: TemplateStats,
}

impl Cutter<'_> {
    /// A stored message's body: its bytes and its body pieces (index,
    /// length), as the store's endpoint map would know them.
    fn template(&self, blob: u32) -> Option<(&[u8], BodyPieces)> {
        let recipe = self.recipes.get(blob as usize)?.as_deref()?;
        let heads = self.heads.get(blob as usize).copied().unwrap_or(0) as usize;
        let mut start = 0usize;
        for &k in recipe.get(..heads)? {
            start += self.list.get(k as usize)?.len();
        }
        let body = recipe
            .get(heads..)?
            .iter()
            .map(|&k| Some((k, self.list.get(k as usize)?.len())))
            .collect::<Option<Vec<_>>>()?;
        Some((self.corpus.blob(blob).get(start..)?, body))
    }

    /// Cuts distinct message `blob`, refining it against `template`.
    fn cut(&mut self, blob: u32, template: Option<u32>) -> Res<()> {
        let corpus = self.corpus;
        let bytes = corpus.blob(blob);
        let hint = self.base.hint(blob);
        let mut stats = std::mem::take(&mut self.stats);
        let cut: Vec<(Range<usize>, PieceKind, PieceId)> = cut_message(bytes, self.params)
            .map(|p| {
                let piece = bytes
                    .get(p.range.clone())
                    .ok_or("a piece lies outside its message")?;
                Ok((p.range, p.kind, PieceId::of(piece)))
            })
            .collect::<Res<_>>()?;
        let body_start = cut
            .iter()
            .find(|c| c.1 == PieceKind::Body)
            .map_or(bytes.len(), |c| c.0.start);
        let mut recipe: Vec<u32> = Vec::with_capacity(cut.len());
        let mut head = 0u32;
        let mut refined_any = false;
        let mut i = 0;
        while let Some((range, kind, id)) = cut.get(i) {
            let new_body = *kind == PieceKind::Body && !self.index.contains_key(id);
            if !new_body || template.is_none() || self.t.is_none() {
                head += u32::from(*kind == PieceKind::Head);
                let piece = Piece::new(blob, range.start, range.len(), *kind, hint);
                recipe.push(intern(&mut self.index, &mut self.list, *id, piece)?);
                i += 1;
                continue;
            }
            // A region: the run of new body pieces from here.
            let mut j = i;
            while cut
                .get(j)
                .is_some_and(|c| c.1 == PieceKind::Body && !self.index.contains_key(&c.2))
            {
                j += 1;
            }
            let started = Instant::now();
            stats.regions += 1;
            let plan = match template {
                Some(t) => self.plan(&mut stats, bytes, &cut, i..j, body_start, &recipe, t),
                None => None,
            };
            let parts: Vec<Range<usize>> = match plan {
                Some(parts) => {
                    refined_any = true;
                    stats.refined += 1;
                    parts
                }
                None => cut
                    .get(i..j)
                    .unwrap_or_default()
                    .iter()
                    .map(|c| c.0.clone())
                    .collect(),
            };
            // A part equal to a template piece is found by its hash.
            for r in parts {
                let piece = bytes.get(r.clone()).ok_or("a refined piece lies outside")?;
                let new = Piece::new(blob, r.start, r.len(), PieceKind::Body, hint);
                recipe.push(intern(
                    &mut self.index,
                    &mut self.list,
                    PieceId::of(piece),
                    new,
                )?);
            }
            stats.refine_time += started.elapsed();
            i = j;
        }
        stats.messages += 1;
        stats.messages_refined += u64::from(refined_any);
        if let Some(slot) = self.recipes.get_mut(blob as usize) {
            *slot = Some(recipe);
        }
        if let Some(slot) = self.heads.get_mut(blob as usize) {
            *slot = head;
        }
        self.stats = stats;
        Ok(())
    }

    /// The refined parts (message ranges) of region `run` of the plain
    /// `cut`, or `None` when refining changes nothing. `recipe` is the
    /// message's recipe so far (its last piece is the left anchor). The
    /// rule is the store's: `pieces::template::{locate, split}`.
    #[allow(clippy::too_many_arguments)]
    fn plan(
        &self,
        stats: &mut TemplateStats,
        bytes: &[u8],
        cut: &[(Range<usize>, PieceKind, PieceId)],
        run: Range<usize>,
        body_start: usize,
        recipe: &[u32],
        template: u32,
    ) -> Option<Vec<Range<usize>>> {
        let t = self.t?;
        let (first, last) = (cut.get(run.start)?, cut.get(run.end.checked_sub(1)?)?);
        let (a, b) = (first.0.start, last.0.end);
        let (tbody, tpieces) = self.template(template)?;
        let left = if a == body_start {
            Anchor::Edge
        } else {
            Anchor::Piece(recipe.last()?)
        };
        let right_id = cut.get(run.end).and_then(|c| self.index.get(&c.2));
        let right = right_id.map_or(Anchor::Edge, Anchor::Piece);
        let span = locate(&tpieces, left, right, a - body_start, b - a)?;
        let old = tbody.get(span.range.clone())?;
        stats.templated += 1;
        stats.compared_bytes += old.len() as u64;
        let inner: Vec<usize> = cut
            .get(run.start + 1..run.end)
            .unwrap_or_default()
            .iter()
            .map(|c| c.0.start - a)
            .collect();
        let s = split(bytes.get(a..b)?, &inner, old, &span.cuts, t.min_split)?;
        stats.reused.0 += s.reused.0 as u64;
        stats.reused.1 += s.reused.1 as u64;
        stats.split.0 += s.split.0 as u64;
        stats.split.1 += s.split.1 as u64;
        stats.middle_bytes += s.middle as u64;
        Some(
            s.parts
                .into_iter()
                .map(|r| a + r.start..a + r.end)
                .collect(),
        )
    }
}

/// Cuts the corpus with `params` in row order, refining each new body
/// region against the endpoint's previous message (`t`; `None` cuts
/// plainly, in row order, which must equal layout 4), and measures the
/// result like layouts 3 and 4.
pub fn pieces<'a>(
    corpus: &'a Corpus,
    base: &Baseline,
    params: &CutParams,
    pack_params: &PackParams,
    runs: usize,
    t: Option<TemplateParams>,
) -> Res<Pieced<'a>> {
    let blobs = corpus.blobs.len();
    let mut cutter = Cutter {
        corpus,
        base,
        params,
        t,
        index: HashMap::new(),
        list: Vec::new(),
        recipes: vec![None; blobs],
        heads: vec![0; blobs],
        stats: TemplateStats {
            min_split: t.map_or(0, |t| t.min_split),
            requests: t.is_some_and(|t| t.requests),
            ..TemplateStats::default()
        },
    };
    // (side, endpoint) → the last distinct message stored for it.
    let mut last: HashMap<(u8, PieceId), u32> = HashMap::new();
    let started = Instant::now();
    for row in &corpus.rows {
        let key = endpoint_key(corpus.blob(row.req));
        for (side, blob) in [(0u8, Some(row.req)), (1, row.resp)] {
            let Some(blob) = blob else { continue };
            let refine = side == 1 || t.is_some_and(|t| t.requests);
            let slot = key.filter(|_| refine).map(|k| (side, k));
            let done = cutter
                .recipes
                .get(blob as usize)
                .is_some_and(Option::is_some);
            if !done {
                let template = slot.and_then(|s| last.get(&s).copied());
                cutter.cut(blob, template)?;
            }
            if let Some(slot) = slot {
                last.insert(slot, blob);
            }
        }
    }
    // Messages no row names (none in a loaded corpus): cut plainly.
    for b in 0..blobs {
        if cutter.recipes.get(b).is_some_and(Option::is_none) {
            cutter.cut(u32::try_from(b).map_err(|_| "too many messages")?, None)?;
        }
    }
    let cut_time = started.elapsed();
    let mut stats = cutter.stats;
    stats.endpoints = last.len() as u64;
    for &blob in last.values() {
        let recipe = cutter
            .recipes
            .get(blob as usize)
            .and_then(Option::as_ref)
            .map_or(0, Vec::len);
        let heads = cutter.heads.get(blob as usize).copied().unwrap_or(0) as usize;
        let body =
            corpus.blob(blob).len() - head_end(corpus.blob(blob)).min(corpus.blob(blob).len());
        stats.map_bytes += MAP_ENDPOINT_COST + MAP_PIECE_COST * recipe.saturating_sub(heads) as u64;
        stats.body_cache_bytes += body as u64;
    }
    let recipes: Vec<Vec<u32>> = cutter
        .recipes
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect();
    let piece_stats = PieceStats {
        avg_text: params.body_text.avg(),
        avg_binary: params.body_binary.avg(),
        cut_time,
        template: t.map(|_| stats),
        ..PieceStats::default()
    };
    finish(
        corpus,
        base,
        piece_stats,
        cutter.list,
        recipes,
        cutter.heads,
        pack_params,
        runs,
    )
}
