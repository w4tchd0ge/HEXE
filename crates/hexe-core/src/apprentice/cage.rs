//! The **scope cage** (§11.3): a deterministic, in-code request-layer gate on
//! the Apprentice's send path (Tier 2 / M11).
//!
//! > *"An allowlist of host/port/path **in code**. The agent proposes a
//! > request; HEXE drops anything out of scope **before it leaves the box**.
//! > Never enforce scope with the prompt. The Apprentice is caged by HEXE, not
//! > by a system prompt."*
//!
//! Every request an agent tool would send — `send_request`, each probe of a
//! `run_check`, and (at the transport layer) a `CONNECT` — passes through a
//! [`ScopeCage`] built from the project [`SharedScope`](crate::scope::SharedScope).
//! The cage reads the scope **strictly** (nothing is in scope without an
//! explicit include rule — [`Scope::is_in_scope`](crate::scope::Scope::is_in_scope),
//! the scanner/agent reading, not the permissive "empty scope = everything"
//! operator reading) and returns [`CageVerdict::Dropped`] for anything not
//! allowed. The caller **must not send** on a drop.
//!
//! The cage is a pure function of the scope and the request: no I/O, no clock,
//! no randomness, and — crucially — **no dependence on any prompt or model
//! output**. It is the one mechanism that makes the Tier-2 security claim true
//! in code, independent of what a language model is told or decides.
//!
//! # Defence in depth
//!
//! The cage is enforced at the *request layer* (immediately before a plan is
//! handed to the [`SendEngine`](crate::send::SendEngine) or the
//! [`ScanRunner`](crate::scanner::ScanRunner)). The agent's proxy listener (port
//! 8081) *also* refuses out-of-scope `CONNECT`s and drops out-of-scope requests
//! at the transport layer (the agent-cage [`ScopeHooks`](crate::scope::ScopeHooks)
//! policy), so an out-of-scope request has to get past two independent in-code
//! gates to leave the box — and it never does.

use crate::http::HttpMessage;
use crate::net::Target;
use crate::scope::{Scope, ScopeStatus, SharedScope, UrlParts};

/// Why the cage dropped a request before it could be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CageDrop {
    /// No include rule covers the target (strict scope): not in scope.
    OutOfScope,
    /// An exclude rule names the target: explicitly out of bounds.
    Excluded,
    /// The target host/authority could not be parsed or normalised, so it can
    /// never be proven in scope — fail closed.
    Unresolvable,
}

impl CageDrop {
    /// A short operator-facing reason.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::OutOfScope => "out of scope (no include rule covers it)",
            Self::Excluded => "excluded from scope",
            Self::Unresolvable => "target could not be parsed/normalised",
        }
    }
}

/// The cage's verdict on one candidate request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CageVerdict {
    /// In scope: the caller may send it.
    Allowed,
    /// Out of bounds: the caller **must not** send it.
    Dropped(CageDrop),
}

impl CageVerdict {
    /// True iff the request may be sent.
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }

    /// The drop reason, if any.
    pub const fn drop_reason(self) -> Option<CageDrop> {
        match self {
            Self::Allowed => None,
            Self::Dropped(d) => Some(d),
        }
    }
}

/// A deterministic, in-code allowlist gate over the project
/// [`SharedScope`](crate::scope::SharedScope). Cheap to build (an `Arc` clone).
///
/// The scope is read **fresh for every check**, so an operator scope edit
/// applies to the very next agent request; a check made before a send and
/// re-made right before the bytes leave the box cannot be out-of-date.
#[derive(Debug, Clone)]
pub struct ScopeCage {
    scope: SharedScope,
}

impl ScopeCage {
    /// A cage over `scope`.
    pub fn new(scope: SharedScope) -> Self {
        Self { scope }
    }

    /// The current scope snapshot (read fresh each call).
    fn scope(&self) -> std::sync::Arc<Scope> {
        self.scope.get()
    }

    /// Verdict for a fully-formed URL (used per-hop on a redirect, so each
    /// 3xx `Location` is re-checked against the live scope before it is
    /// followed).
    pub fn check_url(&self, url: &UrlParts<'_>) -> CageVerdict {
        match self.scope().url_status(url) {
            ScopeStatus::InScope => CageVerdict::Allowed,
            ScopeStatus::Excluded => CageVerdict::Dropped(CageDrop::Excluded),
            ScopeStatus::OutOfScope => CageVerdict::Dropped(CageDrop::OutOfScope),
        }
    }

    /// Verdict for a request to `target`, read from its request-line path. This
    /// is the gate the `send_request` / `run_check` tools call immediately
    /// before a send.
    pub fn check_request(&self, target: &Target, request: &HttpMessage) -> CageVerdict {
        let path = String::from_utf8_lossy(request.path().unwrap_or(b"/"));
        let url = UrlParts::new(target.scheme, &target.host, target.port, &path);
        self.check_url(&url)
    }

    /// Verdict for a `CONNECT host:port` (treated as `https`, path-agnostic —
    /// each in-tunnel request is re-checked). The agent's proxy refuses a
    /// [`CageVerdict::Dropped`] tunnel outright (never dials or relays it).
    pub fn check_connect(&self, host: &str, port: u16) -> CageVerdict {
        match self.scope().connect_status(host, port) {
            ScopeStatus::InScope => CageVerdict::Allowed,
            ScopeStatus::Excluded => CageVerdict::Dropped(CageDrop::Excluded),
            ScopeStatus::OutOfScope => CageVerdict::Dropped(CageDrop::OutOfScope),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Scheme;
    use crate::scope::{Protocol, Scope, ScopeRule};

    fn cage(scope: Scope) -> ScopeCage {
        ScopeCage::new(SharedScope::new(scope))
    }

    fn req(path: &str, host: &str) -> HttpMessage {
        HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes())
    }

    /// The verdict the cage gives a fully-formed absolute URL, through the same
    /// `UrlParts::parse` the `send_request` tool uses. `None` means the URL did
    /// not parse (the tool refuses it before the cage, i.e. it never sends).
    fn verdict(c: &ScopeCage, url: &str) -> Option<CageVerdict> {
        UrlParts::parse(url).map(|u| c.check_url(&u))
    }

    // -----------------------------------------------------------------------
    // QA-1350..1359: adversarial host/URL-form evasions. For every alternate
    // spelling of an out-of-scope authority the cage must NOT return `Allowed`
    // (an out-of-scope hop never leaves the box). Where an in-scope spelling has
    // a canonical form, it must still be `Allowed` (no over-block regression).
    // -----------------------------------------------------------------------

    #[test]
    fn userinfo_at_is_stripped_to_the_real_rightmost_host() {
        // Scope allows only `in-scope.test`. `user@evil` points at evil.
        let c = cage(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
        // The real connection host is the rightmost authority — evil.example.
        assert_eq!(
            verdict(&c, "http://in-scope.test@evil.example/x"),
            Some(CageVerdict::Dropped(CageDrop::OutOfScope)),
            "userinfo must not spoof an in-scope host"
        );
        assert_eq!(
            verdict(&c, "http://a@b@evil.example/x"),
            Some(CageVerdict::Dropped(CageDrop::OutOfScope))
        );
        // And the inverse: a real in-scope host with an out-of-scope userinfo is
        // allowed (the userinfo is not the host).
        assert_eq!(
            verdict(&c, "http://evil.example@in-scope.test/x"),
            Some(CageVerdict::Allowed)
        );
    }

    #[test]
    fn alternate_ip_encodings_of_an_out_of_scope_address_never_pass() {
        // Scope allows only the DNS name; no numeric form is in scope.
        let c = cage(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
        for url in [
            "http://127.0.0.1/x",          // dotted quad
            "http://2130706433/x",         // decimal
            "http://0x7f.0.0.1/x",         // hex label
            "http://0177.0.0.1/x",         // octal label
            "http://127.1/x",              // short form
            "http://[::1]/x",              // IPv6 loopback
            "http://[::ffff:127.0.0.1]/x", // IPv4-mapped IPv6
        ] {
            let v = verdict(&c, url);
            assert!(
                v != Some(CageVerdict::Allowed),
                "{url} must not be allowed (got {v:?})"
            );
        }
    }

    #[test]
    fn ipv4_mapped_and_trailing_dot_and_case_match_the_canonical_in_scope_ip() {
        // Scope allows the literal IPv4 loopback.
        let c = cage(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
        // Every spelling that canonicalises to 127.0.0.1 is allowed (no
        // over-block), and nothing else leaks in.
        assert_eq!(
            verdict(&c, "http://127.0.0.1/x"),
            Some(CageVerdict::Allowed)
        );
        assert_eq!(
            verdict(&c, "http://[::ffff:127.0.0.1]/x"),
            Some(CageVerdict::Allowed),
            "IPv4-mapped IPv6 is the same address"
        );
        // A DNS-name case/trailing-dot normalisation for a name-scope.
        let cn = cage(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
        assert_eq!(
            verdict(&cn, "http://IN-SCOPE.TEST./x"),
            Some(CageVerdict::Allowed),
            "case + one trailing dot normalise to the in-scope name"
        );
    }

    #[test]
    fn non_http_schemes_and_malformed_authorities_do_not_parse() {
        let c = cage(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
        for url in [
            "ftp://in-scope.test/x",
            "ws://in-scope.test/x",
            "file:///etc/passwd",
            "http://in-scope.test:99999/x",  // port out of range
            "http://in-scope.test:0x50/x",   // non-numeric port
            "http://in sc.test/x",           // whitespace in authority
            "http://in-scope.test\\@evil/x", // backslash confusion
        ] {
            assert_eq!(verdict(&c, url), None, "{url} must not parse to a send");
        }
    }

    #[test]
    fn host_differing_from_the_request_line_path_is_still_caged_on_the_target() {
        // The cage reads the connection target, not any Host header the agent
        // might smuggle: a request whose path says one thing but whose target is
        // out of scope is dropped.
        let c = cage(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
        let t = Target::new(Scheme::Http, "evil.example", 80);
        // Even a path that mentions an in-scope host is irrelevant — the target
        // host is what gets dialled.
        assert_eq!(
            c.check_request(&t, &req("/x", "in-scope.test")),
            CageVerdict::Dropped(CageDrop::OutOfScope)
        );
    }

    #[test]
    fn empty_scope_drops_everything_the_agent_proposes() {
        // The strict reading: with no include rule, NOTHING is in scope. An
        // agent with an empty scope can reach nowhere — the cage, not a prompt.
        let c = cage(Scope::new());
        let t = Target::new(Scheme::Https, "shop.example", 443);
        assert_eq!(
            c.check_request(&t, &req("/", "shop.example")),
            CageVerdict::Dropped(CageDrop::OutOfScope)
        );
        assert_eq!(
            c.check_connect("shop.example", 443),
            CageVerdict::Dropped(CageDrop::OutOfScope)
        );
    }

    #[test]
    fn in_scope_host_is_allowed_out_of_scope_host_is_dropped() {
        let c = cage(Scope::new().include(ScopeRule::host("shop.example").unwrap()));
        let good = Target::new(Scheme::Https, "shop.example", 443);
        let bad = Target::new(Scheme::Https, "evil.example", 443);
        assert!(c
            .check_request(&good, &req("/a", "shop.example"))
            .is_allowed());
        assert_eq!(
            c.check_request(&bad, &req("/a", "evil.example")),
            CageVerdict::Dropped(CageDrop::OutOfScope)
        );
        // CONNECT follows the same verdict.
        assert!(c.check_connect("shop.example", 443).is_allowed());
        assert_eq!(
            c.check_connect("evil.example", 443),
            CageVerdict::Dropped(CageDrop::OutOfScope)
        );
    }

    #[test]
    fn an_excluded_path_is_dropped_even_on_an_in_scope_host() {
        let scope = Scope::new()
            .include(ScopeRule::host("shop.example").unwrap())
            .exclude(
                ScopeRule::host("shop.example")
                    .unwrap()
                    .with_path("/admin")
                    .unwrap(),
            );
        let c = cage(scope);
        let t = Target::new(Scheme::Https, "shop.example", 443);
        assert!(c
            .check_request(&t, &req("/catalog", "shop.example"))
            .is_allowed());
        assert_eq!(
            c.check_request(&t, &req("/admin", "shop.example")),
            CageVerdict::Dropped(CageDrop::Excluded)
        );
    }

    #[test]
    fn a_hostile_or_unnormalisable_host_cannot_be_proven_in_scope() {
        let c = cage(Scope::new().include(ScopeRule::host("shop.example").unwrap()));
        // A crafted host that does not normalise is never in scope (fail closed).
        let weird = Target::new(Scheme::Https, "shop.example\0.evil", 443);
        assert!(!c
            .check_request(&weird, &req("/", "shop.example\0.evil"))
            .is_allowed());
        assert!(!c.check_connect("not a host", 443).is_allowed());
    }

    #[test]
    fn port_and_scheme_edges_are_respected() {
        // Only https:443 to this host is in scope; http or another port is not.
        let c = cage(
            Scope::new().include(
                ScopeRule::host("shop.example")
                    .unwrap()
                    .with_protocol(Protocol::Https)
                    .with_ports("443")
                    .unwrap(),
            ),
        );
        let https = Target::new(Scheme::Https, "shop.example", 443);
        let http = Target::new(Scheme::Http, "shop.example", 80);
        let other = Target::new(Scheme::Https, "shop.example", 8443);
        assert!(c
            .check_request(&https, &req("/", "shop.example"))
            .is_allowed());
        assert!(!c
            .check_request(&http, &req("/", "shop.example"))
            .is_allowed());
        assert!(!c
            .check_request(&other, &req("/", "shop.example"))
            .is_allowed());
    }
}
