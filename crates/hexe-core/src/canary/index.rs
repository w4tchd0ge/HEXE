//! The single Aho-Corasick automaton over every active canary variant.
//!
//! All active canary × form variants compile into **one** automaton, so a scan
//! of a blob is one `O(blob length)` pass however many canaries/forms are
//! active. Overlapping iteration reports every matching variant (forms whose
//! bytes nest never hide one another). Building is the only place the automaton
//! is (re)constructed; [`super::CanaryEngine::scan`] never rebuilds.

use aho_corasick::{AhoCorasick, MatchKind};

use super::{Canary, CanaryId};

/// Upper bound on compiled variants, a guard against a pathological config
/// (thousands of canaries × forms). Extra variants are dropped from the
/// automaton; already-recorded hits are unaffected.
pub const MAX_VARIANTS: usize = 10_000;

/// Most bytes of all variants together (the automaton takes many times as
/// much): [`MAX_VARIANTS`] of a usual length, over 400 bytes each.
const MAX_PATTERN_BYTES: usize = 4 * 1024 * 1024;

/// Which canary/form a compiled pattern belongs to, plus the label to record.
#[derive(Debug, Clone)]
struct Owner {
    canary: CanaryId,
    form_index: usize,
    form_label: String,
}

/// One automaton match expanded to its owner(s).
#[derive(Debug, Clone)]
pub(super) struct Match {
    pub canary: CanaryId,
    pub form_index: usize,
    pub form_label: String,
    pub start: usize,
    pub end: usize,
}

/// The compiled automaton and the pattern → owners map.
pub(super) struct CanaryIndex {
    ac: Option<AhoCorasick>,
    /// `owners[pattern_id]` are every (canary, form) that produced that exact
    /// variant byte-string. Distinct canaries can (vanishingly rarely) collide;
    /// within one canary, duplicate variants are deduplicated at build time so a
    /// single appearance credits exactly one form.
    owners: Vec<Vec<Owner>>,
}

impl std::fmt::Debug for CanaryIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanaryIndex")
            .field("patterns", &self.owners.len())
            .field("compiled", &self.ac.is_some())
            .finish()
    }
}

impl CanaryIndex {
    /// Compiles the automaton over every active canary's variants.
    pub(super) fn build(canaries: &[Canary]) -> Self {
        let mut patterns: Vec<Vec<u8>> = Vec::new();
        let mut owners: Vec<Vec<Owner>> = Vec::new();
        // Deduplicate identical variant bytes into one pattern.
        let mut pattern_of: std::collections::HashMap<Vec<u8>, usize> =
            std::collections::HashMap::new();

        let mut pattern_bytes = 0usize;

        for canary in canaries.iter().filter(|c| c.active) {
            // Per-canary dedup: two forms yielding the same bytes (e.g.
            // url-encode == raw for an alphanumeric token) must not both credit
            // a single appearance.
            let mut seen_in_canary: std::collections::HashSet<Vec<u8>> =
                std::collections::HashSet::new();
            for (form_index, form) in canary.forms.iter().enumerate() {
                let Some(bytes) = form.variant(&canary.id) else {
                    tracing::debug!(canary = %canary.id, "canary: a form gives no variant, not matched");
                    continue;
                };
                if !seen_in_canary.insert(bytes.clone()) {
                    continue;
                }
                let owner = Owner {
                    canary: canary.id.clone(),
                    form_index,
                    form_label: form.label.clone(),
                };
                if let Some(&pid) = pattern_of.get(&bytes) {
                    owners[pid].push(owner);
                } else {
                    if patterns.len() >= MAX_VARIANTS {
                        break;
                    }
                    if pattern_bytes.saturating_add(bytes.len()) > MAX_PATTERN_BYTES {
                        tracing::warn!(canary = %canary.id, "canary: too many long forms, one is not matched");
                        continue;
                    }
                    pattern_bytes += bytes.len();
                    let pid = patterns.len();
                    pattern_of.insert(bytes.clone(), pid);
                    patterns.push(bytes);
                    owners.push(vec![owner]);
                }
            }
        }

        let ac = if patterns.is_empty() {
            None
        } else {
            // Standard match kind so overlapping iteration reports every
            // variant. Byte-exact (no case folding): a high-entropy token must
            // match precisely.
            AhoCorasick::builder()
                .match_kind(MatchKind::Standard)
                .build(&patterns)
                .ok()
        };
        Self { ac, owners }
    }

    /// Every variant match in `bytes`, overlapping ones included. Never panics
    /// on arbitrary bytes.
    pub(super) fn scan(&self, bytes: &[u8]) -> Vec<Match> {
        let Some(ac) = &self.ac else {
            return Vec::new();
        };
        if bytes.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for m in ac.find_overlapping_iter(bytes) {
            let pid = m.pattern().as_usize();
            let Some(owners) = self.owners.get(pid) else {
                continue;
            };
            for owner in owners {
                out.push(Match {
                    canary: owner.canary.clone(),
                    form_index: owner.form_index,
                    form_label: owner.form_label.clone(),
                    start: m.start(),
                    end: m.end(),
                });
            }
        }
        out
    }
}
