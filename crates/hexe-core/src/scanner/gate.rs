//! The shared **scan gate** (roadmap §2 G1/G2): one object that carries the
//! live project [`SharedScope`] and a scan-level [`BudgetAccount`], so a single
//! engagement drives both the active [`ScanRunner`](super::runner::ScanRunner)
//! and the passive [`PassiveRunner`](super::passive::PassiveRunner) through one
//! scope and one request budget.
//!
//! **Why one object.** Today each runner takes its own scope attachment and the
//! whole-run request ceiling is tracked per profile run. A [`ScanGate`] unifies
//! both: a scope change mid-engagement applies to live passive judging and
//! active probes alike (the scope is a shared handle, so a `set`/`update` on it
//! is seen by every holder), and there is one place to audit "nothing out of
//! scope is ever touched". The budget is **one account per scan**: active probes
//! spend from it atomically — every send debits it, including sends on an error
//! path (a scope change that refuses a later step) — while passive checks send
//! nothing and spend nothing by construction.
//!
//! The gate does not replace the per-check `max_requests` hard cap; it sits
//! above it. A profile run clamps each member to the account's remaining budget,
//! so N checks over M points can never multiply past the ceiling, and a member
//! that finds no budget left is reported **`Inconclusive`** (it was never run),
//! never silently dropped.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::scope::SharedScope;

use super::check::Check;
use super::error::ScanError;

/// A scan-level request budget shared by every check in one scan.
///
/// Cheap to clone — all clones share one counter, so a debit on any clone is
/// seen by all (the active runner debits as it sends; the profile loop reads
/// the remaining budget to clamp and schedule). A budget with no limit
/// ([`BudgetAccount::unlimited`]) still counts spend for reporting but never
/// blocks a send.
#[derive(Clone, Debug)]
pub struct BudgetAccount {
    /// Requests spent so far across the whole scan.
    spent: Arc<AtomicUsize>,
    /// The ceiling, or `None` for no scan-level limit.
    limit: Option<usize>,
}

impl BudgetAccount {
    /// An account that never blocks a send (spend is still counted).
    pub fn unlimited() -> Self {
        Self {
            spent: Arc::new(AtomicUsize::new(0)),
            limit: None,
        }
    }

    /// An account that allows at most `limit` requests across the whole scan.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            spent: Arc::new(AtomicUsize::new(0)),
            limit: Some(limit),
        }
    }

    /// An account from an optional limit: `Some(n)` caps the scan at `n`
    /// requests, `None` is [`BudgetAccount::unlimited`].
    pub fn from_limit(limit: Option<usize>) -> Self {
        match limit {
            Some(n) => Self::with_limit(n),
            None => Self::unlimited(),
        }
    }

    /// The scan-level ceiling, or `None` when unlimited.
    pub fn limit(&self) -> Option<usize> {
        self.limit
    }

    /// Requests spent so far across the whole scan.
    pub fn spent(&self) -> usize {
        self.spent.load(Ordering::Acquire)
    }

    /// Requests still allowed, or `None` when unlimited. Saturates at zero: a
    /// run that overspent its clamp (nothing in-tree does, but a defensive
    /// floor) never reports negative headroom.
    pub fn remaining(&self) -> Option<usize> {
        self.limit.map(|l| l.saturating_sub(self.spent()))
    }

    /// True when a limit is set and no budget is left.
    pub fn is_exhausted(&self) -> bool {
        self.remaining() == Some(0)
    }

    /// Records that `n` requests were sent, atomically. Called once per actual
    /// probe send, so the account reflects true spend even when the enclosing
    /// run later returns an error (e.g. a scope change refuses a later step).
    pub fn debit(&self, n: usize) {
        if n > 0 {
            self.spent.fetch_add(n, Ordering::AcqRel);
        }
    }
}

impl Default for BudgetAccount {
    /// An [unlimited](BudgetAccount::unlimited) account.
    fn default() -> Self {
        Self::unlimited()
    }
}

/// The shared scope-and-budget gate for one scan (roadmap §2 G1).
///
/// Holds the live project scope and the scan-level budget account. Attach it to
/// the active runner with
/// [`ScanRunner::with_gate`](super::runner::ScanRunner::with_gate) and to the
/// passive runner with
/// [`PassiveRunner::with_gate`](super::passive::PassiveRunner::with_gate); both
/// then read the same scope, and the active runner spends from the same budget.
/// Cheap to clone (both members are shared handles).
#[derive(Clone, Debug)]
pub struct ScanGate {
    scope: SharedScope,
    budget: BudgetAccount,
}

impl ScanGate {
    /// A gate over `scope` with an [unlimited](BudgetAccount::unlimited) budget.
    pub fn new(scope: SharedScope) -> Self {
        Self {
            scope,
            budget: BudgetAccount::unlimited(),
        }
    }

    /// A gate over `scope` whose scan-level budget allows at most `limit`
    /// requests.
    pub fn with_budget_limit(scope: SharedScope, limit: usize) -> Self {
        Self {
            scope,
            budget: BudgetAccount::with_limit(limit),
        }
    }

    /// A gate over `scope` sharing an existing [`BudgetAccount`].
    pub fn with_budget(scope: SharedScope, budget: BudgetAccount) -> Self {
        Self { scope, budget }
    }

    /// The live project scope (a shared handle; a `set`/`update` on it is seen
    /// by every runner the gate is attached to).
    pub fn scope(&self) -> &SharedScope {
        &self.scope
    }

    /// The scan-level budget account (shared with every runner the gate is
    /// attached to).
    pub fn budget(&self) -> &BudgetAccount {
        &self.budget
    }
}

/// Which classes of probe checks may run (FIRSTRUN): `[scanner]
/// active_checks` and `[scanner] intrusive_checks`, as one live switch pair
/// every runner of an engine shares.
///
/// It is the one gate for "HEXE starts no active check": a
/// [`ScanRunner`](super::runner::ScanRunner) carrying it
/// ([`with_policy`](super::runner::ScanRunner::with_policy)) refuses a probe
/// check of a class that is off before anything is sent, whoever asked (a
/// menu, a rerun, a profile, an agent). Passive checks are not its business:
/// they send nothing. Cheap to clone; all clones share the switches, so a
/// config reload applies to runs started afterwards.
#[derive(Clone, Debug)]
pub struct ClassPolicy {
    active: Arc<AtomicBool>,
    intrusive: Arc<AtomicBool>,
}

impl Default for ClassPolicy {
    /// Active checks on, intrusive checks off (the settings' defaults).
    fn default() -> Self {
        Self::new(true, false)
    }
}

impl ClassPolicy {
    /// A policy with the two switches as given.
    pub fn new(active: bool, intrusive: bool) -> Self {
        Self {
            active: Arc::new(AtomicBool::new(active)),
            intrusive: Arc::new(AtomicBool::new(intrusive)),
        }
    }

    /// Sets both switches (a config reload).
    pub fn set(&self, active: bool, intrusive: bool) {
        self.active.store(active, Ordering::Release);
        self.intrusive.store(intrusive, Ordering::Release);
    }

    /// Checks that send requests may run.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Intrusive checks may run: their own switch is on **and** active
    /// checks are (an intrusive check is an active one).
    pub fn intrusive(&self) -> bool {
        self.active() && self.intrusive.load(Ordering::Acquire)
    }

    /// True if `check` may be offered and run: a passive check always, a
    /// probe check only while its class is on.
    pub fn offers(&self, check: &Check) -> bool {
        check.is_passive() || (self.active() && (!check.is_intrusive() || self.intrusive()))
    }

    /// `Err` with the refusal for a probe check whose class is off.
    pub fn permit(&self, check: &Check) -> Result<(), ScanError> {
        if check.is_passive() {
            return Ok(());
        }
        if !self.active() {
            return Err(ScanError::ActiveOff {
                check: check.id().to_owned(),
            });
        }
        if check.is_intrusive() && !self.intrusive() {
            return Err(ScanError::IntrusiveOff {
                check: check.id().to_owned(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::{Scope, ScopeRule};

    #[test]
    fn unlimited_never_exhausts_but_counts() {
        let a = BudgetAccount::unlimited();
        assert_eq!(a.remaining(), None);
        assert_eq!(a.limit(), None);
        a.debit(1_000);
        assert_eq!(a.spent(), 1_000);
        assert_eq!(a.remaining(), None);
        assert!(!a.is_exhausted());
    }

    #[test]
    fn limit_tracks_remaining_and_exhaustion() {
        let a = BudgetAccount::with_limit(3);
        assert_eq!(a.remaining(), Some(3));
        a.debit(1);
        assert_eq!(a.remaining(), Some(2));
        a.debit(2);
        assert_eq!(a.remaining(), Some(0));
        assert!(a.is_exhausted());
    }

    #[test]
    fn remaining_saturates_at_zero_on_overspend() {
        let a = BudgetAccount::with_limit(2);
        a.debit(5);
        assert_eq!(a.remaining(), Some(0));
        assert!(a.is_exhausted());
    }

    #[test]
    fn clones_share_one_counter() {
        let a = BudgetAccount::with_limit(10);
        let b = a.clone();
        a.debit(4);
        b.debit(3);
        // Both clones see the combined spend.
        assert_eq!(a.spent(), 7);
        assert_eq!(b.spent(), 7);
        assert_eq!(a.remaining(), Some(3));
        assert_eq!(b.remaining(), Some(3));
    }

    #[test]
    fn from_limit_maps_none_to_unlimited() {
        assert_eq!(BudgetAccount::from_limit(None).remaining(), None);
        assert_eq!(BudgetAccount::from_limit(Some(5)).remaining(), Some(5));
    }

    #[test]
    fn gate_shares_its_scope_handle() {
        let scope = SharedScope::new(Scope::new());
        let gate = ScanGate::new(scope.clone());
        // A change through the original handle is seen through the gate's.
        scope.set(Scope::new().include(ScopeRule::host("h.example").unwrap()));
        assert!(gate.scope().get().url_in_scope("http://h.example/"));
    }

    #[test]
    fn gate_budget_is_shared() {
        let gate = ScanGate::with_budget_limit(SharedScope::new(Scope::new()), 5);
        gate.budget().debit(2);
        assert_eq!(gate.budget().remaining(), Some(3));
    }
}
