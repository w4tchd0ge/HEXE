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

/// The set-summary note of a `refuse_generic` miss (SC6): the runner reads a
/// miss carrying it as inconclusive, not as "nothing found".
pub const TOO_GENERIC: &str =
    "the pattern matched every response, and they say different things after it";

/// How far after a match `refuse_generic` reads the answer's words.
const AFTER_MATCH: usize = 256;

/// How many words after a match make the answer's shape.
const SHAPE_WORDS: usize = 4;

/// The shape of the answer right after a match (`refuse_generic`): the next
/// few words of letters only, lowercased. Numbers, ids, balances and tokens
/// (any word with a digit, one letter, or longer than 24) are skipped, so
/// `applied (order #4001)` and `applied (order #4002)` are one answer while
/// `applied` and `already used` are two.
fn answer_shape(after: &[u8]) -> Vec<Vec<u8>> {
    after
        .split(|b| !b.is_ascii_alphanumeric())
        .filter(|w| (2..=24).contains(&w.len()) && w.iter().all(u8::is_ascii_alphabetic))
        .take(SHAPE_WORDS)
        .map(<[u8]>::to_ascii_lowercase)
        .collect()
}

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
    refuse_generic: bool,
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
            refuse_generic: false,
        }
    }

    /// Ignores a pattern the **baseline** response already matches, so text a
    /// page always shows (a help page quoting an error message) never counts.
    #[must_use]
    pub fn new_only(mut self, new_only: bool) -> Self {
        self.new_only = new_only;
        self
    }

    /// Over a response set (SC6 `limit-overrun`): when the patterns match
    /// **every** response but the answers differ in status or in the words
    /// right after the match (numbers, ids and tokens aside), the pattern
    /// names text a success and a refusal share. The member then misses with a [`TOO_GENERIC`] note,
    /// which the runner reads as inconclusive. A set of identical answers
    /// that all match is a real match.
    #[must_use]
    pub fn refuse_generic(mut self, refuse: bool) -> Self {
        self.refuse_generic = refuse;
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
        // `refuse_generic`: each matching response's status and the bytes
        // right after its first match.
        let mut answers: Vec<(Option<u16>, Vec<Vec<u8>>)> = Vec::new();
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
                    if !hit && self.refuse_generic {
                        let end = m.end().saturating_add(AFTER_MATCH).min(hay.len());
                        let after = hay.get(m.end()..end).unwrap_or_default();
                        answers.push((obs.status(), answer_shape(after)));
                    }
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
        let mut matched = matched_tests > 0;
        let generic = self.refuse_generic
            && ctx.test.len() > 1
            && matched_tests == ctx.test.len()
            && answers.windows(2).any(|w| w[0] != w[1]);
        if generic {
            matched = false;
            evidence.spans.clear();
        }
        let confidence = if matched { best_weight } else { 0.0 };
        if ctx.test.len() > 1 {
            evidence.set_summary = Some(SetSummary {
                total: ctx.test.len(),
                matched: matched_tests,
                note: generic.then(|| TOO_GENERIC.to_owned()),
            });
        }
        Verdict::new(self.meta.id.clone(), matched, confidence, evidence)
    }
}

#[cfg(test)]
mod refuse_generic_tests {
    //! SC6 `refuse_generic`: a marker that matches every response of a set
    //! whose answers differ right after it misses with a [`TOO_GENERIC`] note;
    //! identical matching answers still match.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::Duration;

    use super::*;
    use crate::http::HttpMessage;
    use crate::matcher::ctx::Observation;
    use crate::matcher::hit::TransactionId;
    use crate::net::Timings;

    fn page(status: u16, body: &str) -> HttpMessage {
        HttpMessage::response(
            format!(
                "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    }

    fn judge(m: &SignatureMatcher, pages: &[HttpMessage]) -> Verdict {
        let t = Timings {
            connect: None,
            tls: None,
            ttfb: Some(Duration::from_millis(1)),
            total: Duration::from_millis(2),
        };
        let obs: Vec<Observation<'_>> = pages
            .iter()
            .enumerate()
            .map(|(i, p)| Observation::new(p, t, TransactionId(i as i64 + 1)))
            .collect();
        let mut ctx = MatchCtx::single(obs[0], obs[0]);
        ctx.test = obs;
        m.evaluate(&ctx)
    }

    fn marker(refuse: bool) -> SignatureMatcher {
        SignatureMatcher::from_patterns(&[("Coupon", 1.0)], false, true)
            .unwrap()
            .refuse_generic(refuse)
    }

    #[test]
    fn identical_matching_answers_match() {
        let pages = vec![page(200, "<p>Coupon applied</p>"); 3];
        let v = judge(&marker(true), &pages);
        assert!(v.matched);
        assert_eq!(v.evidence.set_summary.unwrap().matched, 3);
    }

    #[test]
    fn differing_answers_that_all_match_are_too_generic() {
        let pages = vec![
            page(200, "<p>Coupon applied</p>"),
            page(200, "<p>Coupon already used</p>"),
            page(200, "<p>Coupon already used</p>"),
        ];
        let v = judge(&marker(true), &pages);
        assert!(!v.matched);
        assert!(v.evidence.spans.is_empty());
        let note = v.evidence.set_summary.unwrap().note.unwrap();
        assert!(note.starts_with(TOO_GENERIC));
        // Without the option the same set matches.
        assert!(judge(&marker(false), &pages).matched);
    }

    #[test]
    fn ids_and_numbers_after_the_marker_are_one_answer() {
        let pages = vec![
            page(200, "<p>Coupon applied (order #4001): 10% off</p>"),
            page(200, "<p>Coupon applied (order #4002): 10% off</p>"),
            page(200, "<p>Coupon applied (order #4003-a9f3c2d1): 10% off</p>"),
        ];
        assert!(judge(&marker(true), &pages).matched);
    }

    #[test]
    fn a_status_change_alone_is_a_different_answer() {
        let pages = vec![
            page(200, "<p>Coupon applied</p>"),
            page(409, "<p>Coupon applied</p>"),
        ];
        assert!(!judge(&marker(true), &pages).matched);
    }

    #[test]
    fn a_partial_match_is_judged_as_usual() {
        let pages = vec![
            page(200, "<p>Coupon applied</p>"),
            page(200, "<p>Already used</p>"),
        ];
        let v = judge(&marker(true), &pages);
        assert!(v.matched);
        assert!(v.evidence.set_summary.unwrap().note.is_none());
    }
}
