//! The Tier-3 **quality gates** — provenance, evidence and `prove_goal`
//! (roadmap §3.3/§3.4, AT2). **Model-free, fully unit-testable.**
//!
//! These are the mechanism that makes an autonomous run's output *trustworthy*
//! instead of just plausible: a goal is only ever "proven" on recorded,
//! evidence-bound, operator-acceptable findings, never on model prose. Every
//! function here is pure over the [`ExplorationStore`] and typed facts — no
//! model, no I/O, no panic.
//!
//! The honest caveat from the source design §1 (and roadmap §10) stands: these
//! are quality *mechanisms*, not a measured score. They make it hard to record
//! a false result; they do not assert effectiveness.

use super::store::{Confidence, ExplorationStore, Fact, GoalKind, GoalStatus, Provenance};
use crate::matcher::TransactionId;

/// Computes a fact's server-attached provenance against recorded activity
/// (roadmap §3.3). [`Provenance::Verified`] requires **all** of:
///
/// 1. the fact's source can verify on its own ([`FactSource::can_verify`] — an
///    [`FactSource::Inference`] never does), and
/// 2. the fact names at least one evidence transaction, and
/// 3. every evidence transaction is in `recorded` (the union of activity refs,
///    [`ExplorationStore::recorded_txns`]).
///
/// Anything else is [`Provenance::Unverified`] — the model's claim does not
/// enter into it.
pub fn check_provenance(
    fact: &Fact,
    recorded: &std::collections::BTreeSet<TransactionId>,
) -> Provenance {
    if !fact.source.can_verify() {
        return Provenance::Unverified;
    }
    if fact.evidence.is_empty() {
        return Provenance::Unverified;
    }
    if fact.evidence.iter().all(|t| recorded.contains(t)) {
        Provenance::Verified
    } else {
        Provenance::Unverified
    }
}

/// Why a fact-backed finding does not clear the quality bar (roadmap §3.4). The
/// bar is deliberately strict: a finding the operator would throw away must not
/// be able to prove a goal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum QualityFailure {
    /// The finding's fact is not [`Provenance::Verified`] (roadmap §3.3): its
    /// evidence matches no recorded activity, so it is provisional, not proof.
    #[error("unverified: the finding's evidence matches no recorded activity")]
    Unverified,
    /// The fact names no evidence transaction at all.
    #[error("no evidence: the finding references no recorded transaction")]
    NoEvidence,
    /// The fact is not bound to a `hxfi` finding id (the "two identities"): a
    /// fact alone is not a finding.
    #[error("unbound: the result is not bound to a finding")]
    Unbound,
    /// The writer's confidence is below the bar.
    #[error("low confidence: below the acceptance bar")]
    LowConfidence,
}

/// Whether a fact clears the finding quality bar (roadmap §3.4): it is bound to
/// a finding, is [`Provenance::Verified`], names evidence, and meets
/// `min_confidence`. Pure; the caller supplies the acceptance confidence.
pub fn finding_clears_bar(fact: &Fact, min_confidence: Confidence) -> Result<(), QualityFailure> {
    if fact.finding_ref.is_none() {
        return Err(QualityFailure::Unbound);
    }
    if fact.evidence.is_empty() {
        return Err(QualityFailure::NoEvidence);
    }
    if fact.provenance != Provenance::Verified {
        return Err(QualityFailure::Unverified);
    }
    if fact.confidence < min_confidence {
        return Err(QualityFailure::LowConfidence);
    }
    Ok(())
}

/// How a finding was triaged by the operator — a finding the operator marked
/// away cannot prove a goal (roadmap §4: the `false_positive`·`duplicate`·
/// `ignored` refusal). The caller resolves a `finding_ref` to this from `hxfi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingStatus {
    /// Accepted / still open: may count toward a goal.
    Accepted,
    /// Marked a false positive: disqualified.
    FalsePositive,
    /// Marked a duplicate of another finding: disqualified.
    Duplicate,
    /// Explicitly ignored by the operator: disqualified.
    Ignored,
}

impl FindingStatus {
    /// Whether a finding in this status may count toward proving a goal.
    pub const fn counts(self) -> bool {
        matches!(self, Self::Accepted)
    }
}

/// One candidate piece of proof the agent offers for a goal: a fact from the
/// store plus the triage status of the finding it is bound to (resolved by the
/// caller from `hxfi`).
#[derive(Debug, Clone)]
pub struct ProofCandidate {
    /// The fact backing the proof.
    pub fact: Fact,
    /// The triage status of `fact.finding_ref`, or `None` if it does not
    /// resolve to a real finding (⇒ unbound refusal).
    pub finding_status: Option<FindingStatus>,
}

/// Why [`prove_goal`] refused to mark a goal proven (roadmap §4; the source's
/// `prove_goal` refusal set). Each variant is a distinct, testable path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProveRefusal {
    /// No such goal in the store.
    #[error("no such goal")]
    NoSuchGoal,
    /// The goal is already terminal (proven or abandoned).
    #[error("goal already {0}")]
    AlreadyTerminal(&'static str),
    /// No proof candidates were offered.
    #[error("no evidence offered")]
    NoEvidence,
    /// A candidate's fact is not bound to a real finding (unbound-finding).
    #[error("a result is not bound to a finding")]
    UnboundFinding,
    /// A candidate's bound finding was triaged away (false positive, duplicate,
    /// or ignored) and cannot count.
    #[error("a bound finding is {0} and cannot prove the goal")]
    FindingTriagedAway(&'static str),
    /// A candidate did not clear the quality bar (unverified / low confidence /
    /// no evidence).
    #[error("a result did not clear the quality bar: {0}")]
    BelowBar(QualityFailure),
    /// A quantitative goal's target count is not met by the qualifying,
    /// distinct findings (unmet-quantitative).
    #[error("quantitative goal needs {needed} qualifying findings, has {have}")]
    UnmetQuantitative {
        /// How many distinct qualifying findings the goal requires.
        needed: u32,
        /// How many it has.
        have: u32,
    },
}

/// The result of a [`prove_goal`] attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProveOutcome {
    /// The goal is proven; the caller should set [`GoalStatus::Proven`].
    Proven {
        /// The distinct finding ids that proved it.
        findings: Vec<i64>,
    },
    /// The goal is not proven; the gate says why.
    Refused(ProveRefusal),
}

/// Decides whether a goal is proven by the offered candidates — **model-free**
/// (roadmap §2.5/§3). Every candidate must:
///
/// - be bound to a real finding (`finding_status` is `Some`), else
///   [`ProveRefusal::UnboundFinding`];
/// - have that finding in an [`FindingStatus::Accepted`] state, else
///   [`ProveRefusal::FindingTriagedAway`];
/// - clear the quality bar at `min_confidence`, else [`ProveRefusal::BelowBar`].
///
/// Qualifying findings are then counted **distinctly** (by finding id). A
/// [`GoalKind::Qualitative`] goal needs one; a [`GoalKind::Quantitative`] goal
/// needs `goal.target_count`, else [`ProveRefusal::UnmetQuantitative`].
///
/// The goal must exist and be [`GoalStatus::Open`]. This function does not
/// mutate the store — the caller applies the status on [`ProveOutcome::Proven`]
/// so the single-emit-point discipline (roadmap §7) stays intact.
pub fn prove_goal(
    store: &ExplorationStore,
    goal_id: u64,
    candidates: &[ProofCandidate],
    min_confidence: Confidence,
) -> ProveOutcome {
    let goal = match store.goal(goal_id) {
        Some(g) => g,
        None => return ProveOutcome::Refused(ProveRefusal::NoSuchGoal),
    };
    match goal.status {
        GoalStatus::Open => {}
        GoalStatus::Proven => {
            return ProveOutcome::Refused(ProveRefusal::AlreadyTerminal("proven"))
        }
        GoalStatus::Abandoned => {
            return ProveOutcome::Refused(ProveRefusal::AlreadyTerminal("abandoned"))
        }
    }
    if candidates.is_empty() {
        return ProveOutcome::Refused(ProveRefusal::NoEvidence);
    }

    let mut qualifying: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    for c in candidates {
        let status = match c.finding_status {
            Some(s) => s,
            None => return ProveOutcome::Refused(ProveRefusal::UnboundFinding),
        };
        if !status.counts() {
            let word = match status {
                FindingStatus::FalsePositive => "a false positive",
                FindingStatus::Duplicate => "a duplicate",
                FindingStatus::Ignored => "ignored",
                FindingStatus::Accepted => unreachable!("counts() already true"),
            };
            return ProveOutcome::Refused(ProveRefusal::FindingTriagedAway(word));
        }
        if let Err(f) = finding_clears_bar(&c.fact, min_confidence) {
            return ProveOutcome::Refused(ProveRefusal::BelowBar(f));
        }
        // finding_clears_bar guarantees finding_ref is Some.
        if let Some(id) = c.fact.finding_ref {
            qualifying.insert(id);
        }
    }

    let have = qualifying.len() as u32;
    let needed = match goal.kind {
        GoalKind::Qualitative => 1,
        GoalKind::Quantitative => goal.target_count.max(1),
    };
    if have < needed {
        return ProveOutcome::Refused(ProveRefusal::UnmetQuantitative { needed, have });
    }

    ProveOutcome::Proven {
        findings: qualifying.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apprentice::tier3::store::{ExplorationStore, FactSource};

    fn verified_bound_fact(store: &ExplorationStore, finding: i64, conf: Confidence) -> Fact {
        // Record activity that the evidence will reference, so provenance verifies.
        store.log(
            crate::apprentice::tier3::store::ActivityKind::Worked,
            "sent probe",
            &[TransactionId(10)],
        );
        let f = store.add_fact(
            None,
            "observed cross-user record",
            FactSource::Observation,
            conf,
            &[TransactionId(10)],
        );
        let prov = check_provenance(&f, &store.recorded_txns());
        store.set_fact_provenance(f.id, prov);
        store.set_fact_finding(f.id, finding);
        store.fact(f.id).unwrap()
    }

    #[test]
    fn provenance_verifies_only_against_recorded_activity() {
        let s = ExplorationStore::new();
        s.log(
            crate::apprentice::tier3::store::ActivityKind::Worked,
            "probe",
            &[TransactionId(1)],
        );
        let recorded = s.recorded_txns();

        let good = s.add_fact(
            None,
            "x",
            FactSource::Observation,
            Confidence::High,
            &[TransactionId(1)],
        );
        assert_eq!(check_provenance(&good, &recorded), Provenance::Verified);

        // Evidence not in the recorded set ⇒ unverified.
        let unrec = s.add_fact(
            None,
            "x",
            FactSource::Observation,
            Confidence::High,
            &[TransactionId(99)],
        );
        assert_eq!(check_provenance(&unrec, &recorded), Provenance::Unverified);

        // No evidence ⇒ unverified.
        let none = s.add_fact(None, "x", FactSource::Observation, Confidence::High, &[]);
        assert_eq!(check_provenance(&none, &recorded), Provenance::Unverified);

        // Inference never self-verifies, even with recorded evidence.
        let inf = s.add_fact(
            None,
            "x",
            FactSource::Inference,
            Confidence::High,
            &[TransactionId(1)],
        );
        assert_eq!(check_provenance(&inf, &recorded), Provenance::Unverified);
    }

    #[test]
    fn quality_bar_catches_each_defect() {
        let s = ExplorationStore::new();
        // Unbound.
        let unbound = s.add_fact(
            None,
            "x",
            FactSource::Observation,
            Confidence::High,
            &[TransactionId(1)],
        );
        assert_eq!(
            finding_clears_bar(&unbound, Confidence::Medium),
            Err(QualityFailure::Unbound)
        );
        // Bound but no evidence.
        let f = s.add_fact(None, "x", FactSource::Observation, Confidence::High, &[]);
        s.set_fact_finding(f.id, 1);
        assert_eq!(
            finding_clears_bar(&s.fact(f.id).unwrap(), Confidence::Medium),
            Err(QualityFailure::NoEvidence)
        );
        // Bound, evidence, but unverified.
        let f = s.add_fact(
            None,
            "x",
            FactSource::Observation,
            Confidence::High,
            &[TransactionId(1)],
        );
        s.set_fact_finding(f.id, 2);
        assert_eq!(
            finding_clears_bar(&s.fact(f.id).unwrap(), Confidence::Medium),
            Err(QualityFailure::Unverified)
        );
        // Fully good but low confidence.
        let f = verified_bound_fact(&s, 3, Confidence::Low);
        assert_eq!(
            finding_clears_bar(&f, Confidence::High),
            Err(QualityFailure::LowConfidence)
        );
        // Fully good.
        let f = verified_bound_fact(&s, 4, Confidence::High);
        assert_eq!(finding_clears_bar(&f, Confidence::Medium), Ok(()));
    }

    #[test]
    fn prove_refuses_unknown_terminal_and_empty() {
        let s = ExplorationStore::new();
        assert_eq!(
            prove_goal(&s, 123, &[], Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::NoSuchGoal)
        );
        let g = s.add_goal("g", GoalKind::Qualitative, 0);
        assert_eq!(
            prove_goal(&s, g.id, &[], Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::NoEvidence)
        );
        s.set_goal_status(g.id, GoalStatus::Proven);
        assert_eq!(
            prove_goal(&s, g.id, &[], Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::AlreadyTerminal("proven"))
        );
    }

    #[test]
    fn prove_refuses_unbound_and_triaged_away() {
        let s = ExplorationStore::new();
        let g = s.add_goal("g", GoalKind::Qualitative, 0);
        let f = verified_bound_fact(&s, 1, Confidence::High);

        // Unbound: no finding status resolves.
        let unbound = ProofCandidate {
            fact: f.clone(),
            finding_status: None,
        };
        assert_eq!(
            prove_goal(&s, g.id, &[unbound], Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::UnboundFinding)
        );

        // Triaged away.
        for (status, word) in [
            (FindingStatus::FalsePositive, "a false positive"),
            (FindingStatus::Duplicate, "a duplicate"),
            (FindingStatus::Ignored, "ignored"),
        ] {
            let c = ProofCandidate {
                fact: f.clone(),
                finding_status: Some(status),
            };
            assert_eq!(
                prove_goal(&s, g.id, &[c], Confidence::Medium),
                ProveOutcome::Refused(ProveRefusal::FindingTriagedAway(word))
            );
        }
    }

    #[test]
    fn prove_accepts_qualitative_with_one_good_finding() {
        let s = ExplorationStore::new();
        let g = s.add_goal("g", GoalKind::Qualitative, 0);
        let f = verified_bound_fact(&s, 7, Confidence::High);
        let c = ProofCandidate {
            fact: f,
            finding_status: Some(FindingStatus::Accepted),
        };
        assert_eq!(
            prove_goal(&s, g.id, &[c], Confidence::Medium),
            ProveOutcome::Proven { findings: vec![7] }
        );
    }

    #[test]
    fn prove_counts_quantitative_findings_distinctly() {
        let s = ExplorationStore::new();
        let g = s.add_goal("find 2 IDORs", GoalKind::Quantitative, 2);
        let f1 = verified_bound_fact(&s, 1, Confidence::High);
        let f2 = verified_bound_fact(&s, 2, Confidence::High);
        // Two candidates on the SAME finding id count once ⇒ still unmet.
        let dupe_same = vec![
            ProofCandidate {
                fact: f1.clone(),
                finding_status: Some(FindingStatus::Accepted),
            },
            ProofCandidate {
                fact: f1.clone(),
                finding_status: Some(FindingStatus::Accepted),
            },
        ];
        assert_eq!(
            prove_goal(&s, g.id, &dupe_same, Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::UnmetQuantitative { needed: 2, have: 1 })
        );
        // Two distinct findings ⇒ proven.
        let two = vec![
            ProofCandidate {
                fact: f1,
                finding_status: Some(FindingStatus::Accepted),
            },
            ProofCandidate {
                fact: f2,
                finding_status: Some(FindingStatus::Accepted),
            },
        ];
        assert_eq!(
            prove_goal(&s, g.id, &two, Confidence::Medium),
            ProveOutcome::Proven {
                findings: vec![1, 2]
            }
        );
    }

    #[test]
    fn prove_refuses_below_bar_candidate() {
        let s = ExplorationStore::new();
        let g = s.add_goal("g", GoalKind::Qualitative, 0);
        // Bound to a finding but unverified evidence.
        let f = s.add_fact(
            None,
            "x",
            FactSource::Observation,
            Confidence::High,
            &[TransactionId(55)],
        );
        s.set_fact_finding(f.id, 9);
        let c = ProofCandidate {
            fact: s.fact(f.id).unwrap(),
            finding_status: Some(FindingStatus::Accepted),
        };
        assert_eq!(
            prove_goal(&s, g.id, &[c], Confidence::Medium),
            ProveOutcome::Refused(ProveRefusal::BelowBar(QualityFailure::Unverified))
        );
    }
}
