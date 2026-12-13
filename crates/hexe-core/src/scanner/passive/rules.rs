//! The detect rules of a TOML `kind = "passive"` check (SC2.a): flat
//! `signature` members that read one side of an observed exchange — its
//! body, or one header's lines (`header = "…"`), or the lack of a header
//! (`missing = true`) — blended like the active `MatcherExpr`, with the
//! check's `[[check.raise]]` tables as grade floors.
//!
//! Every member is judged over the bytes already observed (nothing is
//! sent), so a negated member is a plain condition here: it gates the
//! expression and adds no confidence of its own (the active model caps a
//! negated probe at 0.5 because a miss on one probe is weak evidence; a
//! header an observed response does not carry is simply not there).

use regex::bytes::{Regex, RegexBuilder};

use crate::findings::{Severity, Side};
use crate::http::{HttpMessage, Span};

use super::super::error::CheckLoadError;
use super::super::spec::{MatcherSpec, ModeSpec, PatternSpec, RaiseSpec};
use super::MAX_PASSIVE_BODY;

/// Compiled-regex memory cap (as for the active `signature` matcher).
const REGEX_LIMIT: usize = 10 * (1 << 20);
/// The most members (and raises) one passive check may have.
const MAX_MEMBERS: usize = 32;

/// One compiled passive member.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    side: Side,
    header: Option<String>,
    missing: bool,
    patterns: Vec<(Regex, f64)>,
    body_only: bool,
    weight: f64,
    negate: bool,
    max_confidence: Option<f64>,
    /// What tells this member's issues apart (`header:<name>` or `#<n>`).
    label: String,
}

/// One compiled `[[check.raise]]` of a passive check.
#[derive(Debug, Clone)]
pub(crate) struct RaiseRule {
    when: Member,
    severity: Option<Severity>,
    confidence: Option<f64>,
}

/// The compiled detect expression of a passive check.
#[derive(Debug, Clone)]
pub(crate) struct PassiveRules {
    all: bool,
    members: Vec<Member>,
    raises: Vec<RaiseRule>,
    /// Issues are per host and path template (`dedup = "path"`).
    pub(crate) per_path: bool,
}

/// What the rules found on one exchange.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RulesHit {
    /// Blended confidence, raises applied.
    pub confidence: f64,
    /// The severity floor a raise set, if any.
    pub severity_floor: Option<Severity>,
    /// The evidence spans.
    pub spans: Vec<(Side, Span)>,
    /// The first matching member's label (the dedup item).
    pub item: String,
}

/// One member's outcome.
struct Outcome {
    holds: bool,
    confidence: f64,
    spans: Vec<(Side, Span)>,
}

fn invalid(id: &str, reason: impl Into<String>) -> CheckLoadError {
    CheckLoadError::Invalid {
        id: id.to_owned(),
        reason: reason.into(),
    }
}

/// True when `m` sets a key only a passive check reads.
pub(in crate::scanner) fn uses_passive_keys(m: &MatcherSpec) -> bool {
    m.in_.is_some() || m.header.is_some() || m.missing.is_some()
}

/// Compiles a passive check's detect members, raises and `dedup`.
pub(in crate::scanner) fn compile(
    id: &str,
    mode: ModeSpec,
    of: &[MatcherSpec],
    raises: &[RaiseSpec],
    dedup: Option<&str>,
) -> Result<PassiveRules, CheckLoadError> {
    if of.is_empty() {
        return Err(invalid(
            id,
            "`detect` needs at least one `[[detect.of]]` matcher",
        ));
    }
    if of.len() > MAX_MEMBERS || raises.len() > MAX_MEMBERS {
        return Err(invalid(
            id,
            format!("a passive check has at most {MAX_MEMBERS} members and raises"),
        ));
    }
    let members = of
        .iter()
        .enumerate()
        .map(|(i, m)| member(id, i, m))
        .collect::<Result<Vec<_>, _>>()?;
    let raises = raises
        .iter()
        .enumerate()
        .map(|(i, r)| {
            if r.severity.is_none() && r.confidence.is_none() {
                return Err(invalid(
                    id,
                    "a `[[check.raise]]` needs `severity` or `confidence`",
                ));
            }
            if r.payloads.is_some() {
                return Err(invalid(id, "a passive check has no payloads to raise"));
            }
            if let Some(c) = r.confidence {
                if !(0.0..=1.0).contains(&c) {
                    return Err(invalid(
                        id,
                        format!("raise `confidence = {c}` must be within 0.0..=1.0"),
                    ));
                }
            }
            Ok(RaiseRule {
                when: member(id, i, &r.if_)?,
                severity: r.severity,
                confidence: r.confidence,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let per_path = match dedup {
        None | Some("host") => false,
        Some("path") => true,
        Some(other) => {
            return Err(invalid(
                id,
                format!("unknown dedup `{other}` (use `host` or `path`)"),
            ))
        }
    };
    Ok(PassiveRules {
        all: mode == ModeSpec::All,
        members,
        raises,
        per_path,
    })
}

fn member(id: &str, index: usize, m: &MatcherSpec) -> Result<Member, CheckLoadError> {
    if m.kind != "signature" {
        return Err(invalid(
            id,
            format!(
                "a passive check reads observed traffic: `{}` needs probes; use `signature`",
                m.kind
            ),
        ));
    }
    let probe_only = [
        ("new_only", m.new_only.is_some()),
        ("refuse_generic", m.refuse_generic.is_some()),
        ("within_set", m.within_set.is_some()),
        ("min_matched", m.min_matched.is_some()),
        ("where", m.where_.is_some()),
        ("decoded", m.decoded.is_some()),
        ("dimensions", m.dimensions.is_some()),
        ("threshold_ms", m.threshold_ms.is_some()),
        ("samples", m.samples.is_some()),
        ("channels", m.channels.is_some()),
    ];
    if let Some((key, _)) = probe_only.iter().find(|(_, set)| *set) {
        return Err(invalid(
            id,
            format!("`{key}` does not apply to a passive check"),
        ));
    }
    let side = match m.in_.as_deref() {
        None | Some("response") => Side::Response,
        Some("request") => Side::Request,
        Some(other) => {
            return Err(invalid(
                id,
                format!("unknown `in = \"{other}\"` (use `request` or `response`)"),
            ))
        }
    };
    let header = match &m.header {
        None => None,
        Some(h) => {
            let h = h.trim();
            if h.is_empty() || !h.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
                return Err(invalid(
                    id,
                    format!("`header = {h:?}` is not a header name"),
                ));
            }
            Some(h.to_ascii_lowercase())
        }
    };
    let missing = m.missing.unwrap_or(false);
    if missing && header.is_none() {
        return Err(invalid(id, "`missing = true` needs the `header` it misses"));
    }
    let weight = m.weight.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&weight) {
        return Err(invalid(
            id,
            format!("`weight = {weight}` must be within 0.0..=1.0"),
        ));
    }
    if let Some(cap) = m.max_confidence {
        if !(0.0..=1.0).contains(&cap) {
            return Err(invalid(
                id,
                format!("`max_confidence = {cap}` must be within 0.0..=1.0"),
            ));
        }
    }
    let ci = m.case_insensitive.unwrap_or(false);
    let patterns = m
        .patterns
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|p| {
            let (pattern, w) = match p {
                PatternSpec::Plain(p) => (p.as_str(), weight),
                PatternSpec::Weighted(w) => (w.pattern.as_str(), w.weight.unwrap_or(weight)),
            };
            if !(0.0..=1.0).contains(&w) {
                return Err(invalid(
                    id,
                    format!("pattern weight {w} must be within 0.0..=1.0"),
                ));
            }
            RegexBuilder::new(pattern)
                .case_insensitive(ci)
                .size_limit(REGEX_LIMIT)
                .dfa_size_limit(REGEX_LIMIT)
                .build()
                .map(|re| (re, w))
                .map_err(|e| invalid(id, format!("pattern {pattern:?}: {e}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if header.is_none() && patterns.is_empty() {
        return Err(invalid(
            id,
            "a passive `signature` needs `patterns`, a `header`, or both",
        ));
    }
    if m.patterns.as_ref().is_some_and(Vec::is_empty) {
        return Err(invalid(id, "`patterns` must not be empty"));
    }
    let label = match &header {
        Some(h) => format!("header:{h}"),
        None => format!("#{index}"),
    };
    Ok(Member {
        side,
        header,
        missing,
        patterns,
        body_only: m.body_only.unwrap_or(true),
        weight,
        negate: m.negate.unwrap_or(false),
        max_confidence: m.max_confidence,
        label,
    })
}

/// The first line of `msg` (its start line), for evidence of a header
/// that is not there.
fn start_line(msg: &HttpMessage) -> Span {
    let raw = msg.as_bytes();
    let end = raw
        .iter()
        .take(16 * 1024)
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or_else(|| raw.len().min(16 * 1024));
    Span::new(0, end)
}

/// `msg`'s bytes a body-scoped member reads (at most [`MAX_PASSIVE_BODY`]
/// of the body) and their offset.
pub(crate) fn capped_body(msg: &HttpMessage) -> (&[u8], usize) {
    let span = msg.body_span();
    let end = span.end.min(span.start.saturating_add(MAX_PASSIVE_BODY));
    (msg.span_bytes(Span::new(span.start, end)), span.start)
}

impl Member {
    fn judge(&self, request: &HttpMessage, response: Option<&HttpMessage>) -> Outcome {
        let mut out = Outcome {
            holds: false,
            confidence: 0.0,
            spans: Vec::new(),
        };
        let msg = match self.side {
            Side::Request => Some(request),
            Side::Response => response,
        };
        let Some(msg) = msg else {
            // Nothing observed on that side: no member holds, negated or not.
            return out;
        };
        let mut best = 0.0_f64;
        let mut hit = false;
        match &self.header {
            Some(name) => {
                let mut any_line = false;
                for h in msg.headers_named(name) {
                    any_line = true;
                    let value = msg.span_bytes(h.value);
                    if self.patterns.is_empty() {
                        if !self.missing {
                            hit = true;
                            best = best.max(self.weight);
                            out.spans.push((self.side, h.line));
                        }
                        continue;
                    }
                    for (re, w) in &self.patterns {
                        if re.is_match(value) {
                            hit = true;
                            best = best.max(*w);
                            if !self.missing {
                                out.spans.push((self.side, h.line));
                            }
                            break;
                        }
                    }
                }
                if self.missing {
                    let found = if self.patterns.is_empty() {
                        any_line
                    } else {
                        hit
                    };
                    hit = !found;
                    best = self.weight;
                    out.spans.clear();
                    if hit {
                        out.spans.push((self.side, start_line(msg)));
                    }
                }
            }
            None => {
                let (hay, base) = if self.body_only {
                    capped_body(msg)
                } else {
                    let raw = msg.as_bytes();
                    let cap = msg.body_span().start.saturating_add(MAX_PASSIVE_BODY);
                    (raw.get(..cap.min(raw.len())).unwrap_or(raw), 0)
                };
                for (re, w) in &self.patterns {
                    if let Some(m) = re.find(hay) {
                        hit = true;
                        best = best.max(*w);
                        out.spans
                            .push((self.side, Span::new(base + m.start(), base + m.end())));
                    }
                }
            }
        }
        if self.negate {
            out.holds = !hit;
            out.confidence = self.weight;
            out.spans.clear();
        } else {
            out.holds = hit;
            out.confidence = best;
        }
        if let Some(cap) = self.max_confidence {
            out.confidence = out.confidence.min(cap);
        }
        out
    }
}

impl PassiveRules {
    /// Judges one exchange: `None` when the expression does not hold.
    pub(crate) fn judge(
        &self,
        request: &HttpMessage,
        response: Option<&HttpMessage>,
    ) -> Option<RulesHit> {
        let mut holding = 0usize;
        let mut sum = 0.0_f64;
        let mut weights = 0.0_f64;
        let mut gates = 0.0_f64;
        let mut spans = Vec::new();
        let mut item: Option<String> = None;
        for m in &self.members {
            let o = m.judge(request, response);
            if !o.holds {
                if self.all {
                    return None;
                }
                continue;
            }
            holding += 1;
            if m.negate {
                gates = gates.max(o.confidence);
                continue;
            }
            sum += o.confidence * m.weight;
            weights += m.weight;
            spans.extend(o.spans);
            item.get_or_insert_with(|| m.label.clone());
        }
        if holding == 0 {
            return None;
        }
        let mut confidence = if weights > 0.0 {
            sum / weights
        } else if item.is_some() {
            0.0
        } else {
            gates
        };
        let mut severity_floor = None;
        for r in &self.raises {
            if r.when.judge(request, response).holds {
                if let Some(c) = r.confidence {
                    confidence = confidence.max(c);
                }
                if let Some(s) = r.severity {
                    severity_floor = Some(severity_floor.map_or(s, |f: Severity| f.max(s)));
                }
            }
        }
        Some(RulesHit {
            confidence: confidence.clamp(0.0, 1.0),
            severity_floor,
            spans,
            item: item.unwrap_or_else(|| "-".to_owned()),
        })
    }
}
