//! The [`CheckRegistry`]: the set of loaded checks the insertion dropdown joins
//! against (spec §5, "the dropdown is a join").
//!
//! The registry holds compiled [`Check`]s — the built-in proof checks
//! ([`load_builtin_checks`]) plus any the project loads from its config
//! directory — and answers the one question the reveal UI (M6) asks:
//! *which checks' `contexts` intersect this point's [`Context`]?*
//! ([`CheckRegistry::checks_for`]). That filter is the whole join; the UI never
//! matches contexts by hand.

use crate::insertion::{contexts_match, Context, ContextQuery, InsertionPoint};

use super::check::{load_builtin_checks, Check};
use super::error::CheckLoadError;

/// A set of compiled checks, queried by insertion context.
///
/// Cheap to build from the built-ins ([`CheckRegistry::builtin`]); a project
/// adds its own with [`CheckRegistry::push`]. Cloning clones every check.
#[derive(Debug, Clone, Default)]
pub struct CheckRegistry {
    checks: Vec<Check>,
}

impl CheckRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in proof checks ([`load_builtin_checks`]). The `Err` is a
    /// build-time invariant (a shipped file is malformed) the tests exercise.
    pub fn builtin() -> Result<Self, CheckLoadError> {
        Ok(Self {
            checks: load_builtin_checks()?,
        })
    }

    /// Adds `check`, replacing any earlier one with the same id (a project
    /// check shadows a built-in of the same name, like keymap layers).
    pub fn push(&mut self, check: Check) {
        if let Some(slot) = self.checks.iter_mut().find(|c| c.id() == check.id()) {
            *slot = check;
        } else {
            self.checks.push(check);
        }
    }

    /// Every check, in registration order.
    pub fn all(&self) -> &[Check] {
        &self.checks
    }

    /// Number of checks.
    pub fn len(&self) -> usize {
        self.checks.len()
    }

    /// True when no check is loaded.
    pub fn is_empty(&self) -> bool {
        self.checks.is_empty()
    }

    /// The checks whose `contexts` intersect `context` — the dropdown join
    /// (`checks whose contexts ∩ the hovered point's context`, spec §5).
    /// Severity-ordered (highest first), then registration order, so the
    /// most serious check leads the "Quick scan for" list.
    pub fn checks_for(&self, context: &Context) -> Vec<&Check> {
        let mut out: Vec<&Check> = self
            .checks
            .iter()
            .filter(|c| c.plugins_available() && contexts_match(c.contexts(), context))
            .collect();
        // Stable sort by descending severity keeps registration order within a
        // severity band.
        out.sort_by_key(|c| std::cmp::Reverse(severity_rank(c)));
        out
    }

    /// The checks offered at `point`: the context join of
    /// [`checks_for`](Self::checks_for), plus **by-name** addressing — a
    /// check may list `header.Origin`, `cookie.session` or `param.next` to
    /// target one header, cookie or parameter (enabler E2). A label that is
    /// itself a taxonomy context (`param.name`, `cookie.value`) is never read
    /// as a name, so a check for parameter *names* is not offered on the value
    /// of a parameter that happens to be called `name`. Checks whose
    /// `[check.hints]` hold at the point ([`Check::hinted`]) come first
    /// (SC8.a); inside each group the ordering is
    /// [`checks_for`](Self::checks_for)'s. Hints only reorder: the offered
    /// set is the same with and without them, and nothing is sent.
    pub fn checks_for_point(&self, point: &InsertionPoint) -> Vec<&Check> {
        let mut out: Vec<&Check> = self
            .checks
            .iter()
            .filter(|c| c.plugins_available() && check_matches_point(c, point))
            .collect();
        // Stable: hinted checks lead, then severity, then registration
        // order. Each check's hints are read once per call.
        out.sort_by_cached_key(|c| {
            (
                std::cmp::Reverse(c.hinted(point)),
                std::cmp::Reverse(severity_rank(c)),
            )
        });
        out
    }

    /// The check with id `id`, if loaded.
    pub fn get(&self, id: &str) -> Option<&Check> {
        self.checks.iter().find(|c| c.id() == id)
    }
}

impl Check {
    /// True when this check is offered at `point` (the join of
    /// [`CheckRegistry::checks_for_point`] for one check; the rerun form
    /// flags a check that no longer fits a changed point).
    pub fn fits_point(&self, point: &InsertionPoint) -> bool {
        check_matches_point(self, point)
    }
}

/// True if any of `check`'s `contexts` matches `point` by context or by name.
fn check_matches_point(check: &Check, point: &InsertionPoint) -> bool {
    check.contexts().iter().any(|label| {
        let query = ContextQuery::parse(label);
        // A plugin label (`vendor.thing`) is what any unknown dotted label
        // parses as, so only the built-in taxonomy counts as "a context".
        let is_context =
            Context::from_taxonomy(label).is_some_and(|c| !matches!(c, Context::Plugin(_)));
        if is_context {
            query.matches(&point.context)
        } else {
            query.matches_point(point)
        }
    })
}

/// Ranks a check's severity for the dropdown order (higher = more serious).
fn severity_rank(check: &Check) -> u8 {
    use crate::findings::Severity::*;
    match check.severity() {
        Critical => 5,
        High => 4,
        Medium => 3,
        Low => 2,
        Info => 1,
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insertion::{Context, HeaderClass};

    #[test]
    fn join_filters_by_context() {
        let reg = CheckRegistry::builtin().expect("built-ins load");

        // A custom header value offers the reflected and time-blind checks
        // (both list `header.value:custom`), but NOT the Host-only check.
        let custom = reg.checks_for(&Context::HeaderValue(HeaderClass::Custom));
        let ids: Vec<&str> = custom.iter().map(|c| c.id()).collect();
        assert!(ids.contains(&"reflected-input"), "{ids:?}");
        assert!(ids.contains(&"time-blind"), "{ids:?}");
        assert!(ids.contains(&"cache-key-candidate"), "{ids:?}");
        assert!(!ids.contains(&"host-injection"), "{ids:?}");

        // The Host header offers host-injection and, since SC3 (plan §6),
        // external-interaction; nothing else, severity first.
        let host = reg.checks_for(&Context::HeaderHost);
        let host_ids: Vec<&str> = host.iter().map(|c| c.id()).collect();
        assert_eq!(host_ids, ["host-injection", "external-interaction"]);

        // A standard header value is offered the broad `header.value` checks,
        // never one that asks for `header.value:custom` or `header:Host`.
        let standard = reg.checks_for(&Context::HeaderValue(HeaderClass::Standard));
        let ids: Vec<&str> = standard.iter().map(|c| c.id()).collect();
        assert!(ids.contains(&"header-reflection"), "{ids:?}");
        assert!(!ids.contains(&"reflected-input"), "{ids:?}");
        assert!(!ids.contains(&"time-blind"), "{ids:?}");
        assert!(!ids.contains(&"path-traversal"), "{ids:?}");
        assert!(!ids.contains(&"host-injection"), "{ids:?}");

        // A JSON value is not a redirect or traversal sink.
        let json = reg.checks_for(&Context::BodyJsonValue("a.b".into()));
        let ids: Vec<&str> = json.iter().map(|c| c.id()).collect();
        assert!(ids.contains(&"json-type-confusion"), "{ids:?}");
        assert!(!ids.contains(&"open-redirect"), "{ids:?}");
    }

    #[test]
    fn param_value_checks_are_severity_ordered() {
        let reg = CheckRegistry::builtin().expect("built-ins load");
        let got = reg.checks_for(&Context::ParamValue);
        let ids: Vec<&str> = got.iter().map(|c| c.id()).collect();
        // The serious ones lead; `info` checks trail.
        let ranks: Vec<u8> = got.iter().map(|c| severity_rank(c)).collect();
        assert!(ranks.windows(2).all(|w| w[0] >= w[1]), "{ranks:?}");
        // The order the dropdown relies on (a stable sort): within one
        // severity, checks keep their registration order — never an order
        // that changes from one build to the next.
        let registered: Vec<&str> = reg.all().iter().map(|c| c.id()).collect();
        let pos = |id: &str| registered.iter().position(|r| *r == id);
        for w in got.windows(2) {
            if severity_rank(w[0]) == severity_rank(w[1]) {
                assert!(
                    pos(w[0].id()) < pos(w[1].id()),
                    "{} and {} share a severity but left registration order: {ids:?}",
                    w[0].id(),
                    w[1].id()
                );
            }
        }
        // Every offered check is a registered one, offered once.
        let mut uniq = ids.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), ids.len(), "{ids:?}");
        // The JSON-only check is not offered on a query parameter.
        assert!(!ids.contains(&"json-type-confusion"), "{ids:?}");
    }

    fn named_check(id: &str, contexts: &str) -> Check {
        let toml = format!(
            r#"
            [check]
            id = "{id}"
            kind = "single"
            contexts = {contexts}
            payloads = ["x"]
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "reflect"
            "#
        );
        Check::from_toml(toml.as_bytes(), &crate::scanner::NoFileResolver).expect("loads")
    }

    fn points(raw: &str) -> Vec<InsertionPoint> {
        let msg = crate::http::HttpMessage::request(raw.as_bytes().to_vec());
        crate::insertion::discover_with(
            &msg,
            crate::insertion::DiscoverOptions {
                headers: true,
                host: true,
                structural: false,
            },
        )
        .points
    }

    /// E2: a check may address one header, cookie or parameter by name.
    #[test]
    fn point_join_matches_by_name() {
        let mut reg = CheckRegistry::new();
        reg.push(named_check("origin", r#"["header.Origin"]"#));
        reg.push(named_check("session", r#"["cookie.session"]"#));
        reg.push(named_check("next", r#"["param.next", "body.form.next"]"#));
        reg.push(named_check("names", r#"["param.name"]"#));
        reg.push(named_check("any-param", r#"["param.value"]"#));

        let pts = points(
            "GET /p?next=/home&name=bob HTTP/1.1\r\nHost: h\r\nOrigin: https://a.test\r\n\
             Referer: https://a.test/\r\nCookie: session=abc; theme=dark\r\n\r\n",
        );
        let offered = |name: &str| -> Vec<&str> {
            let p = pts.iter().find(|p| p.name == name).expect(name);
            reg.checks_for_point(p).iter().map(|c| c.id()).collect()
        };
        assert_eq!(offered("Origin"), ["origin"]);
        assert!(offered("Referer").is_empty());
        assert_eq!(offered("session"), ["session"]);
        assert!(offered("theme").is_empty());
        assert_eq!(offered("next"), ["next", "any-param"]);
        // `param.name` targets parameter NAMES; it is not offered on the value
        // of the parameter called `name`.
        assert_eq!(offered("name"), ["any-param"]);
        // The context-only join never matched by name.
        let origin = pts.iter().find(|p| p.name == "Origin").unwrap();
        assert!(reg.checks_for(&origin.context).is_empty());
    }

    #[test]
    fn push_shadows_by_id() {
        let mut reg = CheckRegistry::builtin().expect("built-ins load");
        let before = reg.len();
        // Re-pushing an existing id replaces, not appends.
        let reflected = reg.get("reflected-input").cloned().expect("exists");
        reg.push(reflected);
        assert_eq!(reg.len(), before);
    }

    /// QA-2634: a `disabled` check still loads and still joins its point
    /// (the ground truth keeps scoring it); only offering surfaces hide it.
    #[test]
    fn a_disabled_check_loads_and_joins() {
        // QA-2641: SC5 re-enabled the two built-ins this used; no built-in
        // is disabled now, and a disabled check is shown with a test one.
        let reg = CheckRegistry::builtin().expect("built-ins load");
        assert!(reg.all().iter().all(|c| !c.is_disabled()));
        let toml = r#"
            [check]
            id = "off"
            kind = "single"
            contexts = ["param.value"]
            payloads = ["x"]
            disabled = true
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "reflect"
            "#;
        let off = Check::from_toml(toml.as_bytes(), &crate::scanner::NoFileResolver)
            .expect("a disabled check loads");
        assert!(off.is_disabled());
        let mut reg = reg;
        reg.push(off);
        assert!(
            reg.get("off").is_some_and(Check::is_disabled),
            "still loaded"
        );
        assert!(!named_check("on", r#"["param.value"]"#).is_disabled());
    }
}
