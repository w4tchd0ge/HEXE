//! `reflect` — payload/canary echoed in the response (spec §5).
//!
//! Args: `where` (body / headers / any) and `decoded` (also look for the
//! pre-encoding `payload.raw` form, catching a target that decodes the probe
//! before reflecting it).
//!
//! A form the **baseline** response already contains (the page prints the
//! marker whatever the input) is not a reflection and is not searched for.

use crate::http::HttpMessage;
use crate::matcher::ctx::MatchCtx;
use crate::matcher::hit::{EvidenceSpan, HitRecord, SetSummary};
use crate::matcher::util::find;
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

use super::abs_span;

/// Where `reflect` looks for the echoed payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReflectWhere {
    /// The response body only.
    Body,
    /// The response headers only.
    Headers,
    /// Both body and headers.
    Any,
}

/// The `reflect` matcher.
#[derive(Debug, Clone)]
pub struct ReflectMatcher {
    meta: MatcherMeta,
    where_: ReflectWhere,
    decoded: bool,
    case_insensitive: bool,
}

impl ReflectMatcher {
    /// A reflect matcher. `where_` scopes the search; `decoded` also searches
    /// for `payload.raw`; `case_insensitive` folds ASCII case.
    pub fn new(where_: ReflectWhere, decoded: bool, case_insensitive: bool) -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.reflect", "Reflection", MatcherKind::Reflect),
            where_,
            decoded,
            case_insensitive,
        }
    }

    /// The default reflect matcher: body + headers, no decoded form, case
    /// sensitive.
    pub fn default_instance() -> Self {
        Self::new(ReflectWhere::Any, false, false)
    }

    /// The forms to search for: the transformed (as-sent) payload, plus the raw
    /// pre-encoding form when `decoded` is set and it differs.
    fn needles<'a>(&self, ctx: &'a MatchCtx<'_>) -> Vec<&'a [u8]> {
        let mut out: Vec<&[u8]> = Vec::new();
        if !ctx.payload.transformed.is_empty() {
            out.push(&ctx.payload.transformed);
        }
        if self.decoded && !ctx.payload.raw.is_empty() && ctx.payload.raw != ctx.payload.transformed
        {
            out.push(&ctx.payload.raw);
        }
        out
    }

    /// Finds the first occurrence of `needle` in `response` within scope,
    /// returning an absolute response byte range.
    fn find_in(&self, response: &HttpMessage, needle: &[u8]) -> Option<std::ops::Range<u32>> {
        if matches!(self.where_, ReflectWhere::Body | ReflectWhere::Any) {
            let body = response.body();
            if let Some(off) = find(body, needle, self.case_insensitive) {
                let start = response.body_span().start + off;
                if let Some(range) = abs_span(response, start, needle.len()) {
                    return Some(range);
                }
            }
        }
        if matches!(self.where_, ReflectWhere::Headers | ReflectWhere::Any) {
            for header in response.headers() {
                let bytes = &response.as_bytes()[header.value.range()];
                if let Some(off) = find(bytes, needle, self.case_insensitive) {
                    let start = header.value.start + off;
                    if let Some(range) = abs_span(response, start, needle.len()) {
                        return Some(range);
                    }
                }
            }
        }
        None
    }
}

impl Matcher for ReflectMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let mut needles = self.needles(ctx);
        // The baseline is a separate exchange (not one of the tests, which
        // stand in for it when no baseline was sent): what it already shows
        // is not an echo of the payload.
        if !ctx.test.iter().any(|t| t.txn == ctx.baseline.txn) {
            needles.retain(|n| self.find_in(ctx.baseline.response, n).is_none());
        }
        // Nor is what a calibration control (sent without the payload)
        // shows: text that appears whatever the input (QA-2601).
        for control in &ctx.controls {
            if ctx.test.iter().any(|t| t.txn == control.txn) {
                continue;
            }
            needles.retain(|n| self.find_in(control.response, n).is_none());
        }
        if needles.is_empty() {
            return Verdict::miss(self.meta.id.clone());
        }
        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        let mut matched_tests = 0usize;
        for obs in &ctx.test {
            evidence.touch_txn(obs.txn);
            let mut hit = false;
            for needle in &needles {
                if let Some(range) = self.find_in(obs.response, needle) {
                    evidence.add_span(EvidenceSpan::response(obs.txn, range));
                    hit = true;
                }
            }
            if hit {
                matched_tests += 1;
            }
        }
        let matched = matched_tests > 0;
        // Reflection is a strong, near-deterministic signal.
        let confidence = if matched { 0.9 } else { 0.0 };
        if ctx.test.len() > 1 {
            evidence.set_summary = Some(SetSummary {
                total: ctx.test.len(),
                matched: matched_tests,
                note: None,
            });
        }
        Verdict::new(self.meta.id.clone(), matched, confidence, evidence)
    }
}
