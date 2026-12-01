//! Scope guard hook: may a tool be fired at a host?
//!
//! Spec §11: never run against a host unless it is in scope or the user
//! confirmed. [`Scope`] (B6) is the real policy: in scope → `Allowed`, out
//! of scope → `NeedsConfirmation` (never silently denied), explicitly
//! excluded → `Denied`. CIDR targets are checked as whole ranges (see
//! [`Scope::target_status`]). [`AlwaysConfirm`] is the fallback when no
//! scope is configured.
//!
//! # ffuf `FUZZ` in the host: refused
//!
//! ffuf substitutes raw wordlist entries, which may contain `/`, `#`, `@`
//! or `:` and so rewrite the whole authority (`https://FUZZ.a.example/` with
//! the word `evil.example/` targets `evil.example`). No host rule can
//! contain that, so a `FUZZ` keyword in the scheme or authority is `Denied`
//! rather than treated as a wildcard. Policies only see lower-cased hosts
//! (with any userinfo stripped), so the check runs on the raw target
//! values, for every policy, in [`ToolRunner::prepare`](super::ToolRunner::prepare)
//! and [`crate::scope::check_tool_target`]. ffuf's keyword is
//! case-sensitive, so a literal host such as `fuzz.example.com` is fine.

use std::fmt;

use crate::scope::{Scope, ScopeStatus, SharedScope, UrlParts};

/// Verdict for one host (or a whole run, see [`Decision::combine`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// In scope: may run without asking.
    Allowed,
    /// Not known to be in scope: the user must confirm first.
    NeedsConfirmation,
    /// Explicitly excluded: must not run.
    Denied,
}

impl Decision {
    /// Combines per-host decisions: the most restrictive wins.
    pub fn combine(self, other: Self) -> Self {
        use Decision::*;
        match (self, other) {
            (Denied, _) | (_, Denied) => Denied,
            (NeedsConfirmation, _) | (_, NeedsConfirmation) => NeedsConfirmation,
            (Allowed, Allowed) => Allowed,
        }
    }
}

/// Decides whether a host may be targeted.
pub trait TargetPolicy: Send + Sync + fmt::Debug {
    /// Checks one host (lower-cased, no port).
    fn check(&self, host: &str) -> Decision;

    /// Checks one HTTP URL hexe itself requests (S5/L6 replay). The
    /// default asks about its host only; [`Scope`] also applies path,
    /// port and scheme rules, so an exclude like `host/logout` or an
    /// include limited to `host/api` holds for a replay too.
    fn check_url(&self, url: &UrlParts<'_>) -> Decision {
        self.check(url.host)
    }
}

/// Default policy until scope exists: every host needs confirmation.
#[derive(Debug, Clone, Copy, Default)]
pub struct AlwaysConfirm;

impl TargetPolicy for AlwaysConfirm {
    fn check(&self, _host: &str) -> Decision {
        Decision::NeedsConfirmation
    }
}

/// Allows everything. For tests and explicitly trusted automation only.
#[derive(Debug, Clone, Copy, Default)]
pub struct AlwaysAllow;

impl TargetPolicy for AlwaysAllow {
    fn check(&self, _host: &str) -> Decision {
        Decision::Allowed
    }
}

impl From<ScopeStatus> for Decision {
    fn from(status: ScopeStatus) -> Self {
        match status {
            ScopeStatus::InScope => Self::Allowed,
            ScopeStatus::OutOfScope => Self::NeedsConfirmation,
            ScopeStatus::Excluded => Self::Denied,
        }
    }
}

impl TargetPolicy for Scope {
    fn check(&self, host: &str) -> Decision {
        self.target_status(host).into()
    }

    fn check_url(&self, url: &UrlParts<'_>) -> Decision {
        // The host's verdict still bounds it (a host-wide exclude wins).
        match self.check(url.host) {
            Decision::Denied => Decision::Denied,
            _ => self.url_status(url).into(),
        }
    }
}

impl TargetPolicy for SharedScope {
    fn check(&self, host: &str) -> Decision {
        self.get().check(host)
    }

    fn check_url(&self, url: &UrlParts<'_>) -> Decision {
        self.get().check_url(url)
    }
}

#[cfg(test)]
mod tests {
    use super::Decision::*;

    #[test]
    fn combine_is_most_restrictive() {
        assert_eq!(Allowed.combine(Allowed), Allowed);
        assert_eq!(Allowed.combine(NeedsConfirmation), NeedsConfirmation);
        assert_eq!(NeedsConfirmation.combine(Denied), Denied);
        assert_eq!(Denied.combine(Allowed), Denied);
    }
}
