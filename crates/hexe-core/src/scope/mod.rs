//! Target scope (B6): which URLs, hosts and tool targets the user is
//! testing.
//!
//! A [`Scope`] is two ordered rule lists, `include` and `exclude`. A URL is
//! in scope when some enabled include rule matches it and **no** enabled
//! exclude rule does (exclude always wins). A [`ScopeRule`] constrains any
//! combination of protocol, host ([exact, `*.wildcard`, regex, IP, CIDR
//! v4/v6](HostMatcher)), port (single, list, ranges) and path (prefix or
//! regex); each part defaults to "any". The advanced scope-export format (protocol /
//! host-or-IP-range / port / file regexes) maps onto this, see [`json`].
//!
//! # Matching APIs (pure, no I/O)
//!
//! - [`Scope::is_in_scope`]: a full URL ([`UrlParts`]), strict: nothing is
//!   in scope without an include rule (scanner). [`Scope::in_scope_or_everything`]
//!   is the app's reading for intercept (B3), history (B4's
//!   `in_scope_only`) and the site map: with no enabled include rule,
//!   everything not excluded is in scope. Helpers:
//!   [`Scope::url_in_scope`], [`Scope::target_in_scope`],
//!   [`Scope::exchange_in_scope`].
//! - [`Scope::host_status`] / [`Scope::host_in_scope`]: one host, for tools.
//!   A host is in scope when an include rule names it (with any port, path
//!   or protocol). A rule for *any* host counts only when it has no path,
//!   port or protocol limit (a bare `*` include): `/app` or `:443` alone
//!   names no host, so it puts no host in tool scope (QA-310; URLs still
//!   match it). An exclude naming it with no other constraint makes it
//!   [`Excluded`](ScopeStatus::Excluded); one limited to a protocol or port
//!   makes it at best [`OutOfScope`](ScopeStatus::OutOfScope) (a tool would
//!   touch the excluded part). Path-only excludes are ignored here: tools
//!   are vetted per host, paths are enforced per URL.
//! - [`Scope::target_status`]: a tool target, which may also be a CIDR
//!   block, checked as a real range (see the method).
//! - [`Scope::connect_status`] / [`Scope::connect_in_scope`]: a `CONNECT
//!   host:port`, before TLS interception (treated as `https`).
//! - [`Scope::service_in_scope`]: one scheme, host and port, whatever the
//!   path (which rows count as a third party's).
//!
//! # Hosts are matched literally
//!
//! Hosts are normalised (lower-case, trailing dot stripped, canonical IPs,
//! IPv4-mapped IPv6 → IPv4, ambiguous forms refused; see [`NormHost`]) but
//! **never resolved**: a hostname that resolves to an in-scope IP is not in
//! scope, and vice versa. Hosts that fail normalisation are never in scope.
//! Excludes also match IPv6 transition forms through their embedded IPv4
//! address ([`NormHost::v4_alias`]).
//!
//! # Paths are matched in two views
//!
//! A request path is matched as [`normalize_path`] reads it and as the most
//! lenient server could ([`lenient_path`]: fully and repeatedly
//! percent-decoded, `;` parameters dropped). Excluded if either view meets
//! an exclude; in scope only if both views meet an include. Paths are
//! case-sensitive: to exclude `/Admin` on a case-insensitive server too,
//! use `re:(?i)/admin.*`.
//!
//! # Persistence
//!
//! `Scope` is serde-serialisable (for the project file) and round-trips
//! through a simple TOML list ([`Scope::to_toml`]) and the scope-export JSON
//! export ([`Scope::to_json`]).

mod hooks;
mod host;
pub mod json;
mod rule;

#[cfg(test)]
mod g1_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod tests;

use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

pub use hooks::{ScopeHooks, ScopeMode};
pub use host::{HostMatcher, IpNet, NormHost, Pattern, MAX_HOST_LEN};
pub use rule::{lenient_path, normalize_path, PathMatcher, PortMatcher, Protocol, ScopeRule};

use crate::http::HttpMessage;
use crate::intercept::ScopeCheck;
use crate::net::{Scheme, Target};
use crate::proxy::ProxyExchange;
use crate::tools::{Decision, TargetPolicy, ToolTarget, FUZZ_KEYWORD};
use host::{alias_ranges, ip_from_key, ip_key};

/// CIDR targets with at most this many addresses are also checked address
/// by address, so regex rules apply to them exactly.
pub const ENUMERATE_LIMIT: u128 = 1024;

/// Most rules (include and exclude together) a scope read from a file may
/// have. Every request is matched against every rule.
pub const MAX_RULES: usize = 10_000;

/// Most rules with a regex (host or path) a scope read from a file may
/// have. One regex may take up to a few MiB once compiled (the per-regex
/// size cap), so a 1 MiB file of `re:\w{20}` rules would otherwise need
/// tens of GiB and minutes to load, and slow every match.
pub const MAX_REGEX_RULES: usize = 128;

/// Errors from building, parsing or importing a scope.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScopeError {
    /// A host (or host pattern) is malformed or ambiguous.
    #[error("invalid host {host:?}: {reason}")]
    InvalidHost {
        /// The input.
        host: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// A CIDR block is malformed.
    #[error("invalid CIDR {cidr:?}: {reason}")]
    InvalidCidr {
        /// The input.
        cidr: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// A regex does not compile (or is too large).
    #[error("invalid regex {pattern:?}: {reason}")]
    InvalidRegex {
        /// The pattern.
        pattern: String,
        /// The compiler's message.
        reason: String,
    },
    /// A port spec is malformed.
    #[error("invalid port spec {0:?} (use 443, 80,443 or 8000-8100)")]
    InvalidPort(String),
    /// A path spec is malformed.
    #[error("invalid path spec {0:?} (use /prefix or re:<regex>)")]
    InvalidPath(String),
    /// The TOML scope list could not be read or written.
    #[error("scope TOML: {0}")]
    Toml(String),
    /// The scope-export JSON could not be read or written.
    #[error("scope JSON: {0}")]
    Json(String),
    /// More rules than [`MAX_RULES`], or regex rules than
    /// [`MAX_REGEX_RULES`].
    #[error("too many scope rules ({0})")]
    TooManyRules(String),
}

/// How a host, range or connection relates to the scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeStatus {
    /// Included and not excluded.
    InScope,
    /// Not (fully) included, or partly excluded: ask before acting.
    OutOfScope,
    /// Explicitly excluded: never act.
    Excluded,
}

/// The parts of a URL that scope rules look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UrlParts<'a> {
    /// `http` or `https`.
    pub scheme: Scheme,
    /// Host as received (normalised during matching; brackets allowed).
    pub host: &'a str,
    /// TCP port.
    pub port: u16,
    /// Request path; any query or fragment is ignored.
    pub path: &'a str,
}

impl<'a> UrlParts<'a> {
    /// Bundles the parts.
    pub fn new(scheme: Scheme, host: &'a str, port: u16, path: &'a str) -> Self {
        Self {
            scheme,
            host,
            port,
            path,
        }
    }

    /// Splits an absolute `http(s)://` URL. `None` for other schemes or an
    /// authority a parser could read two ways (`\`, whitespace, bad port).
    pub fn parse(url: &'a str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = Scheme::from_bytes(scheme.as_bytes())?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        if authority.contains('\\') || authority.contains(char::is_whitespace) {
            return None;
        }
        let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let (host, port) = split_host_port(authority)?;
        let port = match port {
            Some(p) => p,
            None => scheme.default_port(),
        };
        Some(Self::new(scheme, host, port, path))
    }
}

/// `host[:port]` / `[v6][:port]` → host (brackets kept) and optional port.
fn split_host_port(authority: &str) -> Option<(&str, Option<u16>)> {
    let port_of = |p: &str| -> Option<Option<u16>> {
        if p.is_empty() {
            return Some(None);
        }
        if p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok().map(Some)
    };
    if authority.starts_with('[') {
        let close = authority.find(']')?;
        let (host, after) = authority.split_at(close + 1);
        return match after.strip_prefix(':') {
            Some(p) => Some((host, port_of(p)?)),
            None if after.is_empty() => Some((host, None)),
            None => None,
        };
    }
    match authority.rsplit_once(':') {
        // `::ffff:10.0.0.1:80`: IPv6 must be bracketed in an authority, or
        // where the host ends is a guess.
        Some((h, _)) if h.contains(':') => None,
        Some((h, p)) => Some((h, port_of(p)?)),
        None => Some((authority, None)),
    }
}

/// Include and exclude rules. Exclude wins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Rules that bring URLs into scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<ScopeRule>,
    /// Rules that take URLs out of scope again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<ScopeRule>,
}

impl Scope {
    /// An empty scope (nothing is in scope).
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an include rule (builder style).
    pub fn include(mut self, rule: ScopeRule) -> Self {
        self.include.push(rule);
        self
    }

    /// Adds an exclude rule (builder style).
    pub fn exclude(mut self, rule: ScopeRule) -> Self {
        self.exclude.push(rule);
        self
    }

    /// True if no enabled include rule exists (nothing can be in scope).
    pub fn is_empty(&self) -> bool {
        !self.include.iter().any(|r| r.enabled)
    }

    fn includes(&self) -> impl Iterator<Item = &ScopeRule> {
        self.include.iter().filter(|r| r.enabled)
    }

    /// Include rules that put hosts in tool scope (QA-310): a rule for
    /// any host only when it has no path, port or protocol limit.
    fn host_includes(&self) -> impl Iterator<Item = &ScopeRule> {
        self.includes()
            .filter(|r| !r.host.is_any() || r.is_host_wide())
    }

    fn excludes(&self) -> impl Iterator<Item = &ScopeRule> {
        self.exclude.iter().filter(|r| r.enabled)
    }

    /// True if no rule at all is enabled: the app's reading
    /// ([`in_scope_or_everything`](Self::in_scope_or_everything)) then
    /// counts every URL as in scope.
    pub fn has_no_enabled_rule(&self) -> bool {
        self.is_empty() && self.excludes().next().is_none()
    }

    /// Is this URL in scope? Some include rule matches and no exclude does.
    pub fn is_in_scope(&self, url: &UrlParts<'_>) -> bool {
        self.decide(url, false)
    }

    /// Scope status of one URL for a request hexe sends on a tool's
    /// behalf (S5/L6 replay): `Excluded` if an exclude rule matches it
    /// (paths and ports included), `InScope` if [`is_in_scope`](Self::is_in_scope),
    /// else `OutOfScope`. Unlike [`host_status`](Self::host_status) a
    /// path- or port-limited rule counts.
    pub fn url_status(&self, url: &UrlParts<'_>) -> ScopeStatus {
        if !self.decide(url, true) {
            ScopeStatus::Excluded
        } else if self.is_in_scope(url) {
            ScopeStatus::InScope
        } else {
            ScopeStatus::OutOfScope
        }
    }

    /// The app's reading of the scope (target.md §6.1, T1), shared by
    /// intercept, the history's `in_scope_only` filter and the site map:
    /// with an enabled include rule this is [`is_in_scope`](Self::is_in_scope);
    /// with none, every URL that no enabled exclude rule matches is in
    /// scope ("empty scope means everything", with excludes still
    /// applying). Tool launches do not use it: they still ask while no
    /// include rule exists.
    pub fn in_scope_or_everything(&self, url: &UrlParts<'_>) -> bool {
        self.decide(url, self.is_empty())
    }

    /// [`in_scope_or_everything`](Self::in_scope_or_everything) for a
    /// request to `target` (its request-line path).
    pub fn request_in_scope_or_everything(&self, target: &Target, request: &HttpMessage) -> bool {
        let path = String::from_utf8_lossy(request.path().unwrap_or(b"/"));
        self.in_scope_or_everything(&UrlParts::new(
            target.scheme,
            &target.host,
            target.port,
            &path,
        ))
    }

    /// Not excluded, and included (`everything`: no include is needed).
    fn decide(&self, url: &UrlParts<'_>, everything: bool) -> bool {
        if everything && self.excludes().next().is_none() {
            return true;
        }
        let Ok(host) = NormHost::parse(url.host) else {
            // No exclude can name a host that does not normalise.
            return everything;
        };
        let strict = normalize_path(url.path);
        let lenient = lenient_path(url.path);
        let views = if strict == lenient {
            vec![strict]
        } else {
            vec![strict, lenient]
        };
        let excluded = self.excludes().any(|r| {
            views
                .iter()
                .any(|p| r.matches_as_exclude(url.scheme, &host, url.port, p))
        });
        // Every reading a server might take must be included.
        !excluded
            && (everything
                || views.iter().all(|p| {
                    self.includes()
                        .any(|r| r.matches(url.scheme, &host, url.port, p))
                }))
    }

    /// [`is_in_scope`](Self::is_in_scope) for an absolute URL string;
    /// unparseable URLs are out of scope.
    pub fn url_in_scope(&self, url: &str) -> bool {
        UrlParts::parse(url).is_some_and(|u| self.is_in_scope(&u))
    }

    /// [`is_in_scope`](Self::is_in_scope) for a service plus raw request
    /// path bytes (non-UTF-8 bytes are replaced before matching).
    pub fn target_in_scope(&self, target: &Target, path: &[u8]) -> bool {
        let path = String::from_utf8_lossy(path);
        self.is_in_scope(&UrlParts::new(
            target.scheme,
            &target.host,
            target.port,
            &path,
        ))
    }

    /// True when an enabled include rule names `target` (scheme, host and
    /// port), whatever path it is limited to: a request there that is not
    /// in scope is outside the rule's path or excluded, not on a host the
    /// scope never names (the wording of a withheld variable, QA-2431).
    pub fn includes_target(&self, target: &Target) -> bool {
        let Ok(host) = NormHost::parse(&target.host) else {
            return false;
        };
        self.includes().any(|r| {
            r.protocol.matches(target.scheme)
                && r.port.matches(target.port)
                && r.host.matches(&host)
        })
    }

    /// This scope with one more include rule naming exactly `target`'s
    /// scheme, host and port, any path (SCOPE-MAN: a quick scan the
    /// operator sent once, or with manual enforcement off). Nothing else is
    /// widened, and every exclude rule still wins. Fails only for a host
    /// that does not normalise (a name that could never match a rule).
    pub fn widened_for(&self, target: &Target) -> Result<Scope, ScopeError> {
        let rule = ScopeRule {
            host: HostMatcher::literal(&target.host)?,
            port: PortMatcher::single(target.port),
            protocol: match target.scheme {
                Scheme::Http => Protocol::Http,
                Scheme::Https => Protocol::Https,
            },
            comment: "sent once (manual scope enforcement)".to_owned(),
            ..ScopeRule::default()
        };
        Ok(self.clone().include(rule))
    }

    /// The first enabled exclude rule that matches a request to `target`
    /// (its request-line path, as [`decide`](Self::decide) reads it, both
    /// path readings), or `None` (SCOPE-MAN: a single cast while manual
    /// enforcement is on is refused, naming this rule).
    pub fn excluding_rule(&self, target: &Target, request: &HttpMessage) -> Option<&ScopeRule> {
        let host = NormHost::parse(&target.host).ok()?;
        let raw = String::from_utf8_lossy(request.path().unwrap_or(b"/"));
        let strict = normalize_path(&raw);
        let lenient = lenient_path(&raw);
        self.excludes().find(|r| {
            [&strict, &lenient]
                .iter()
                .any(|p| r.matches_as_exclude(target.scheme, &host, target.port, p))
        })
    }

    /// Is this request to `target` in scope? Uses the request-line path.
    pub fn request_in_scope(&self, target: &Target, request: &HttpMessage) -> bool {
        self.target_in_scope(target, request.path().unwrap_or(b"/"))
    }

    /// Is this proxied exchange in scope? For B4's `in_scope_only` filter
    /// and B7; nothing is stored on the exchange itself.
    pub fn exchange_in_scope(&self, exchange: &ProxyExchange) -> bool {
        self.request_in_scope(&exchange.target, &exchange.request)
    }

    /// Scope status of one host for tools (see the module docs).
    pub fn host_status(&self, host: &str) -> ScopeStatus {
        match NormHost::parse(host) {
            Ok(h) => self.norm_host_status(&h),
            Err(_) => ScopeStatus::OutOfScope,
        }
    }

    /// The rule behind [`host_status`](Self::host_status) (U9, `map.md`
    /// G8: the card's `Scope` fact says why): the host-wide exclude rule
    /// that matches it (`true`), else the first include rule that puts it in
    /// tool scope (`false`); `None` when no rule decides it (out of scope).
    pub fn host_rule(&self, host: &str) -> Option<(bool, &ScopeRule)> {
        let h = NormHost::parse(host).ok()?;
        if let Some(r) = self
            .excludes()
            .filter(|r| r.path.is_any() && r.is_host_wide())
            .find(|r| r.host.matches_or_alias(&h))
        {
            return Some((true, r));
        }
        if self.norm_host_status(&h) != ScopeStatus::InScope {
            return None;
        }
        self.host_includes()
            .find(|r| r.host.matches(&h))
            .map(|r| (false, r))
    }

    /// True if [`host_status`](Self::host_status) is `InScope`.
    pub fn host_in_scope(&self, host: &str) -> bool {
        self.host_status(host) == ScopeStatus::InScope
    }

    fn norm_host_status(&self, host: &NormHost) -> ScopeStatus {
        let mut partial = false;
        for r in self.excludes().filter(|r| r.path.is_any()) {
            if r.host.matches_or_alias(host) {
                if r.is_host_wide() {
                    return ScopeStatus::Excluded;
                }
                partial = true;
            }
        }
        if !partial && self.host_includes().any(|r| r.host.matches(host)) {
            ScopeStatus::InScope
        } else {
            ScopeStatus::OutOfScope
        }
    }

    /// Scope status of a `CONNECT host:port`, decided before any TLS is
    /// intercepted. The tunnel is treated as `https`; path constraints are
    /// ignored for includes (each request is checked again) and excludes
    /// only count when they cover every path.
    pub fn connect_status(&self, host: &str, port: u16) -> ScopeStatus {
        match NormHost::parse(host) {
            Ok(h) => self.service_status(Scheme::Https, &h, port),
            Err(_) => ScopeStatus::OutOfScope,
        }
    }

    /// True if [`connect_status`](Self::connect_status) is `InScope`.
    pub fn connect_in_scope(&self, host: &str, port: u16) -> bool {
        self.connect_status(host, port) == ScopeStatus::InScope
    }

    /// True when the scope covers the service `target` names (scheme, host
    /// and port): an enabled include rule matches it and no enabled exclude
    /// rule takes all of it out. A request there that is out of scope is so
    /// by its path. Unlike [`host_in_scope`](Self::host_in_scope), a rule
    /// about another port or protocol of the host says nothing about this
    /// service (SR8.a: what is not a third party).
    pub fn service_in_scope(&self, target: &Target) -> bool {
        NormHost::parse(&target.host).is_ok_and(|h| {
            self.service_status(target.scheme, &h, target.port) == ScopeStatus::InScope
        })
    }

    /// The rule behind [`connect_status`](Self::connect_status) and
    /// [`service_in_scope`](Self::service_in_scope).
    fn service_status(&self, scheme: Scheme, host: &NormHost, port: u16) -> ScopeStatus {
        let hit = |r: &ScopeRule| r.protocol.matches(scheme) && r.port.matches(port);
        if self
            .excludes()
            .filter(|r| r.path.is_any())
            .any(|r| hit(r) && r.host.matches_or_alias(host))
        {
            ScopeStatus::Excluded
        } else if self.includes().any(|r| hit(r) && r.host.matches(host)) {
            ScopeStatus::InScope
        } else {
            ScopeStatus::OutOfScope
        }
    }

    /// Scope status of a tool target host as produced by
    /// [`ToolTarget::hosts`](crate::tools::ToolTarget::hosts): a host, an
    /// IP, or a CIDR block `addr/prefix`.
    ///
    /// A block is a real range: `InScope` only if every address is covered
    /// by include rules and none is excluded; `Excluded` if it meets any
    /// host-wide exclude (a denied IP inside an allowed block denies the
    /// block); `OutOfScope` otherwise. Regex rules are evaluated per address
    /// for blocks of at most [`ENUMERATE_LIMIT`] addresses; for larger
    /// blocks a regex include never counts and a regex exclude makes the
    /// block `OutOfScope`. `name/prefix` (resolved by the tool) is
    /// `Excluded` if the name is, else `OutOfScope`.
    pub fn target_status(&self, target: &str) -> ScopeStatus {
        let Some((addr, _)) = target.split_once('/') else {
            return self.host_status(target);
        };
        match target.parse::<IpNet>() {
            Ok(net) => self.range_status(&net),
            Err(_) => match self.host_status(addr) {
                ScopeStatus::Excluded => ScopeStatus::Excluded,
                _ => ScopeStatus::OutOfScope,
            },
        }
    }

    /// Scope status of a whole CIDR block (see [`target_status`](Self::target_status)).
    pub fn range_status(&self, net: &IpNet) -> ScopeStatus {
        let (lo, hi) = net.range();
        let small = hi - lo < ENUMERATE_LIMIT;
        let addrs = || (lo..=hi).map(|k| NormHost::Ip(ip_from_key(k)));
        let mut partial = false;
        // An excluded block also excludes its IPv6 transition-form aliases.
        let meets = |(elo, ehi): (u128, u128)| {
            std::iter::once((elo, ehi))
                .chain(alias_ranges(elo, ehi))
                .any(|(a, b)| a <= hi && lo <= b)
        };
        for r in self.excludes().filter(|r| r.path.is_any()) {
            let hit = match &r.host {
                HostMatcher::Any => Some(true),
                HostMatcher::Exact(_) | HostMatcher::Wildcard(_) => Some(false),
                HostMatcher::Ip(ip) => {
                    let k = ip_key(*ip);
                    Some(meets((k, k)))
                }
                HostMatcher::Cidr(n) => Some(meets(n.range())),
                HostMatcher::Regex(_) if small => {
                    Some(addrs().any(|a| r.host.matches_or_alias(&a)))
                }
                HostMatcher::Regex(_) => None,
            };
            match hit {
                Some(true) if r.is_host_wide() => return ScopeStatus::Excluded,
                Some(true) | None => partial = true,
                Some(false) => {}
            }
        }
        if partial {
            return ScopeStatus::OutOfScope;
        }
        let intervals: Vec<(u128, u128)> = self
            .host_includes()
            .filter_map(|r| match &r.host {
                HostMatcher::Any => Some((0, u128::MAX)),
                HostMatcher::Ip(ip) => {
                    let k = ip_key(*ip);
                    Some((k, k))
                }
                HostMatcher::Cidr(n) => Some(n.range()),
                _ => None,
            })
            .collect();
        let covered = covers(lo, hi, intervals)
            || (small && addrs().all(|a| self.host_includes().any(|r| r.host.matches(&a))));
        if covered {
            ScopeStatus::InScope
        } else {
            ScopeStatus::OutOfScope
        }
    }

    /// The scope as a TOML document (`[[include]]` / `[[exclude]]` tables).
    pub fn to_toml(&self) -> Result<String, ScopeError> {
        toml::to_string_pretty(self).map_err(|e| ScopeError::Toml(e.to_string()))
    }

    /// Reads a scope from its TOML form; every rule is validated, and the
    /// rule counts are checked ([`Scope::check_limits`]) before any regex
    /// is compiled.
    pub fn from_toml(text: &str) -> Result<Self, ScopeError> {
        let err = |e: toml::de::Error| ScopeError::Toml(e.to_string());
        let table: toml::Table = toml::from_str(text).map_err(err)?;
        let lists = ["include", "exclude"].map(|k| match table.get(k) {
            Some(toml::Value::Array(a)) => a.as_slice(),
            _ => &[],
        });
        let total = lists.iter().map(|l| l.len()).sum();
        let regexes = lists
            .iter()
            .flat_map(|l| l.iter())
            .filter(|r| {
                ["host", "path"].iter().any(|k| {
                    r.get(k)
                        .and_then(toml::Value::as_str)
                        .is_some_and(|s| s.trim().starts_with("re:"))
                })
            })
            .count();
        check_counts(total, regexes)?;
        toml::Value::Table(table).try_into().map_err(err)
    }

    /// Errs if the scope has more than [`MAX_RULES`] rules or
    /// [`MAX_REGEX_RULES`] rules with a regex (enabled or not). Applied to
    /// every scope read from a file; editors should apply it before saving.
    pub fn check_limits(&self) -> Result<(), ScopeError> {
        let all = || self.include.iter().chain(&self.exclude);
        let regexes = all()
            .filter(|r| {
                matches!(r.host, HostMatcher::Regex(_)) || matches!(r.path, PathMatcher::Regex(_))
            })
            .count();
        check_counts(all().count(), regexes)
    }

    /// Scope-export JSON (see [`json::export`]).
    pub fn to_json(&self) -> String {
        json::export(self)
    }

    /// Reads the scope-export JSON (see [`json::import`]).
    pub fn from_json(text: &str) -> Result<Self, ScopeError> {
        json::import(text)
    }
}

/// The [`MAX_RULES`] / [`MAX_REGEX_RULES`] check.
fn check_counts(total: usize, regexes: usize) -> Result<(), ScopeError> {
    if total > MAX_RULES {
        return Err(ScopeError::TooManyRules(format!(
            "{total} rules, at most {MAX_RULES}"
        )));
    }
    if regexes > MAX_REGEX_RULES {
        return Err(ScopeError::TooManyRules(format!(
            "{regexes} regex rules, at most {MAX_REGEX_RULES}"
        )));
    }
    Ok(())
}

/// True if the union of `intervals` covers every key in `lo..=hi`.
fn covers(lo: u128, hi: u128, mut intervals: Vec<(u128, u128)>) -> bool {
    intervals.sort_unstable();
    let mut next = lo;
    for (s, e) in intervals {
        if s > next {
            break;
        }
        if e >= next {
            if e >= hi {
                return true;
            }
            next = e + 1;
        }
    }
    false
}

/// A scope shared between the proxy, tools and UI; cheap snapshots, atomic
/// replacement. Readers never see a half-edited scope.
#[derive(Debug, Clone, Default)]
pub struct SharedScope(Arc<RwLock<Arc<Scope>>>);

impl SharedScope {
    /// Wraps a scope.
    pub fn new(scope: Scope) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(scope))))
    }

    /// The current scope.
    pub fn get(&self) -> Arc<Scope> {
        // A panicking writer cannot leave a half-written `Arc`: recover.
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the scope.
    pub fn set(&self, scope: Scope) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(scope);
    }

    /// Edits a copy of the scope and swaps it in.
    pub fn update(&self, f: impl FnOnce(&mut Scope)) {
        let mut guard = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let mut next = Scope::clone(&guard);
        f(&mut next);
        *guard = Arc::new(next);
    }

    /// [`Scope::is_in_scope`] on the current scope.
    pub fn is_in_scope(&self, url: &UrlParts<'_>) -> bool {
        self.get().is_in_scope(url)
    }
}

/// B3's intercept condition "URL is in target scope".
impl ScopeCheck for Scope {
    fn in_scope(&self, target: &Target, request: &HttpMessage) -> bool {
        self.request_in_scope(target, request)
    }
}

/// Live scope for the intercept controller: edits apply to the next request.
impl ScopeCheck for SharedScope {
    fn in_scope(&self, target: &Target, request: &HttpMessage) -> bool {
        self.get().request_in_scope(target, request)
    }
}

impl From<Scope> for SharedScope {
    fn from(scope: Scope) -> Self {
        Self::new(scope)
    }
}

/// Checks a whole tool target: every host via `policy`, combined (most
/// restrictive wins), and `Denied` if any value has the ffuf `FUZZ` keyword
/// in its authority (host, port or userinfo), which no scope rule can
/// contain (see `tools/policy.rs`). Prefer this over per-host checks.
pub fn check_tool_target(policy: &dyn TargetPolicy, target: &ToolTarget) -> Decision {
    if target.values().iter().any(|v| fuzz_in_authority(v)) {
        return Decision::Denied;
    }
    target
        .hosts()
        .iter()
        .map(|h| policy.check(h))
        .reduce(Decision::combine)
        .unwrap_or(Decision::NeedsConfirmation)
}

/// True if `FUZZ` appears before the path of a URL (scheme included:
/// `FUZZ://a.example/` with the word `http://evil.example/?` retargets the
/// run), or anywhere in a non-URL (host / CIDR) target.
pub(crate) fn fuzz_in_authority(value: &str) -> bool {
    match value.split_once("://") {
        Some((scheme, rest)) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            scheme.contains(FUZZ_KEYWORD) || rest.get(..end).unwrap_or(rest).contains(FUZZ_KEYWORD)
        }
        None => value.contains(FUZZ_KEYWORD),
    }
}
