//! `signature` — a regex/string set matches (spec §5), each pattern carrying a
//! weight so a strong signature outranks a weak one.

use regex::bytes::{Regex, RegexBuilder};

use crate::matcher::ctx::MatchCtx;
use crate::matcher::hit::{clamp01, EvidenceSpan, HitRecord, SetSummary};
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherBuildError, MatcherKind, MatcherMeta};

use super::abs_span;

/// Compiled-regex memory cap, matching the request engine's grep limit.
const REGEX_SIZE_LIMIT: usize = 10 * (1 << 20);

/// One weighted signature pattern.
#[derive(Debug, Clone)]
pub struct SignaturePattern {
    regex: Regex,
    weight: f64,
}

impl SignaturePattern {
    /// Compiles `pattern` (a byte regex) with `weight`. `weight` is clamped into
    /// `0.0..=1.0`. Regexes are size-bounded; a bad pattern is a build error.
    pub fn new(
        pattern: &str,
        weight: f64,
        case_insensitive: bool,
    ) -> Result<Self, MatcherBuildError> {
        let regex = RegexBuilder::new(pattern)
            .case_insensitive(case_insensitive)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map_err(|e| MatcherBuildError::BadPattern {
                pattern: pattern.to_owned(),
                message: e.to_string(),
            })?;
        Ok(Self {
            regex,
            weight: clamp01(weight),
        })
    }
}

/// The `signature` matcher.
#[derive(Debug, Clone)]
pub struct SignatureMatcher {
    meta: MatcherMeta,
    patterns: Vec<SignaturePattern>,
    body_only: bool,
    new_only: bool,
}

impl SignatureMatcher {
    /// A signature matcher over `patterns`. `body_only` restricts the search to
    /// the response body (otherwise the whole raw response is searched).
    pub fn new(patterns: Vec<SignaturePattern>, body_only: bool) -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.signature", "Signature", MatcherKind::Signature),
            patterns,
            body_only,
            new_only: false,
        }
    }

    /// Ignores a pattern the **baseline** response already matches, so text a
    /// page always shows (a help page quoting an error message) never counts.
    #[must_use]
    pub fn new_only(mut self, new_only: bool) -> Self {
        self.new_only = new_only;
        self
    }

    /// The part of a response this matcher searches, and its offset.
    fn haystack<'a>(&self, response: &'a crate::http::HttpMessage) -> (&'a [u8], usize) {
        if self.body_only {
            (response.body(), response.body_span().start)
        } else {
            (response.as_bytes(), 0usize)
        }
    }

    /// Compiles `(pattern, weight)` pairs into a signature matcher.
    pub fn from_patterns(
        patterns: &[(&str, f64)],
        case_insensitive: bool,
        body_only: bool,
    ) -> Result<Self, MatcherBuildError> {
        let compiled = patterns
            .iter()
            .map(|(p, w)| SignaturePattern::new(p, *w, case_insensitive))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::new(compiled, body_only))
    }

    /// The default (empty) signature matcher — never fires; a real one is built
    /// per check from its `patterns`.
    pub fn default_instance() -> Self {
        Self::new(Vec::new(), true)
    }
}

impl Matcher for SignatureMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        if self.patterns.is_empty() {
            return Verdict::miss(self.meta.id.clone());
        }
        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        let mut best_weight = 0.0_f64;
        let mut matched_tests = 0usize;
        // `new_only`: the patterns the baseline already matches are not news.
        let stale: Vec<bool> = if self.new_only {
            let (hay, _) = self.haystack(ctx.baseline.response);
            self.patterns
                .iter()
                .map(|p| p.regex.is_match(hay))
                .collect()
        } else {
            vec![false; self.patterns.len()]
        };
        for obs in &ctx.test {
            evidence.touch_txn(obs.txn);
            let (hay, base) = self.haystack(obs.response);
            let mut hit = false;
            for (pat, stale) in self.patterns.iter().zip(&stale) {
                if *stale {
                    continue;
                }
                if let Some(m) = pat.regex.find(hay) {
                    hit = true;
                    best_weight = best_weight.max(pat.weight);
                    if let Some(range) =
                        abs_span(obs.response, base + m.start(), m.end() - m.start())
                    {
                        evidence.add_span(EvidenceSpan::response(obs.txn, range));
                    }
                }
            }
            if hit {
                matched_tests += 1;
            }
        }
        let matched = matched_tests > 0;
        let confidence = if matched { best_weight } else { 0.0 };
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
