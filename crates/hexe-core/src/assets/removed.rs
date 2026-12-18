//! What the user removed from the Map (playtest J1, J2): the rules that
//! keep old traffic out of the site map.
//!
//! Removing a host, a service or a path deletes its asset rows (see
//! [`super::AssetStore::remove`]); the captured traffic stays in history.
//! So that the removed rows do not come straight back from that history,
//! every removal leaves a [`RemovedRule`]: "requests to this host (port,
//! path) with an id at or below `cut` are not on the Map". A request made
//! after the removal has a larger id, so the asset comes back with it.
//!
//! A [`RemovedSet`] is the rules in a form [`crate::sitemap::SiteMap`]
//! can ask once per row: a hash lookup by host, then by port, then by
//! path.

use std::collections::HashMap;

/// One rule: what was removed, and up to which history id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedRule {
    /// The host (lower-cased; an address in its canonical spelling);
    /// `None` is every host.
    pub host: Option<String>,
    /// The port; `None` is every port of the host.
    pub port: Option<u16>,
    /// The path as the site map spells it (`""` is `/`); `None` is every
    /// path of the service.
    pub path: Option<String>,
    /// The path and everything below it (false: the path alone).
    pub subtree: bool,
    /// Rows with an id at or below this are hidden.
    pub cut: i64,
}

/// The key a host is filed and asked under: lower-cased, and an IP literal
/// in its canonical spelling without brackets (the Map's join rule).
pub fn host_key(host: &str) -> String {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// The path of a request target as the rules spell it: query and fragment
/// dropped, the bare `/` as `""`.
pub fn path_key(target: &str) -> &str {
    let end = target.find(['?', '#']).unwrap_or(target.len());
    match target.get(..end).unwrap_or(target) {
        "/" => "",
        p => p,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PortRules {
    /// Every path of the service, up to this id (0: no such rule).
    all: i64,
    /// One path alone.
    exact: HashMap<String, i64>,
    /// A path and what is below it.
    subtree: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HostRules {
    /// Every port of the host, up to this id.
    all: i64,
    ports: HashMap<u16, PortRules>,
}

/// The rules, indexed. See the [module docs](self).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemovedSet {
    /// Every host, up to this id.
    all: i64,
    hosts: HashMap<String, HostRules>,
    rules: usize,
}

impl RemovedSet {
    /// The set of `rules`.
    pub fn new(rules: impl IntoIterator<Item = RemovedRule>) -> Self {
        let mut set = Self::default();
        for r in rules {
            set.add(r);
        }
        set
    }

    /// Adds one rule (a rule with `cut` below 1 hides nothing).
    pub fn add(&mut self, rule: RemovedRule) {
        if rule.cut < 1 {
            return;
        }
        self.rules += 1;
        let Some(host) = rule.host else {
            self.all = self.all.max(rule.cut);
            return;
        };
        let h = self.hosts.entry(host_key(&host)).or_default();
        let Some(port) = rule.port else {
            h.all = h.all.max(rule.cut);
            return;
        };
        let p = h.ports.entry(port).or_default();
        match rule.path {
            None => p.all = p.all.max(rule.cut),
            Some(path) if rule.subtree => p.subtree.push((path, rule.cut)),
            Some(path) => {
                let cut = p.exact.entry(path).or_insert(0);
                *cut = (*cut).max(rule.cut);
            }
        }
    }

    /// True when no rule hides anything.
    pub fn is_empty(&self) -> bool {
        self.rules == 0
    }

    /// Rules held.
    pub fn len(&self) -> usize {
        self.rules
    }

    /// Whether the request `id` to `path` (see [`path_key`]) on
    /// `host:port` was removed from the Map.
    pub fn hides(&self, host: &str, port: u16, path: &str, id: i64) -> bool {
        if self.rules == 0 {
            return false;
        }
        if id <= self.all {
            return true;
        }
        if self.hosts.is_empty() {
            return false;
        }
        // Site map origins are already lower-cased; only another spelling
        // pays for the key.
        let h = match self.hosts.get(host) {
            Some(h) => h,
            None => match self.hosts.get(&host_key(host)) {
                Some(h) => h,
                None => return false,
            },
        };
        if id <= h.all {
            return true;
        }
        let Some(p) = h.ports.get(&port) else {
            return false;
        };
        if id <= p.all {
            return true;
        }
        if p.exact.get(path).is_some_and(|cut| id <= *cut) {
            return true;
        }
        p.subtree
            .iter()
            .any(|(root, cut)| id <= *cut && below(root, path))
    }

    /// [`Self::hides`] for a stored row given by its raw `request` (the
    /// entity graph's view of a row, which has no parsed URL): the path is
    /// read from the request-target, an absolute-form target losing its
    /// scheme and authority as the history's URL column does.
    pub fn hides_request(&self, host: &str, port: u16, request: &[u8], id: i64) -> bool {
        if self.rules == 0 {
            return false;
        }
        let target = request_target(request);
        self.hides(host, port, path_key(&target), id)
    }
}

/// The request-target of a raw request's first line, as path and query
/// (`/` for an absolute-form target without a path); empty when the line
/// has none. Lossy UTF-8, bounded by the first line.
fn request_target(request: &[u8]) -> String {
    let line_end = request
        .iter()
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or(request.len());
    let line = request.get(..line_end).unwrap_or_default();
    let mut parts = line.split(|b| *b == b' ').filter(|p| !p.is_empty());
    let _method = parts.next();
    let Some(target) = parts.next() else {
        return String::new();
    };
    let target = String::from_utf8_lossy(target);
    let lower = target.get(..8).unwrap_or(&target).to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let after = target.find("://").map_or(0, |i| i + 3);
        let rest = target.get(after..).unwrap_or_default();
        return match rest.find(['/', '?', '#']) {
            Some(i) if rest.get(i..i + 1) == Some("/") => rest.get(i..).unwrap_or("/").to_owned(),
            Some(i) => format!("/{}", rest.get(i..).unwrap_or_default()),
            None => "/".to_owned(),
        };
    }
    target.into_owned()
}

/// Whether `path` is `root` or lies below it (on a `/` boundary).
fn below(root: &str, path: &str) -> bool {
    match path.strip_prefix(root) {
        Some(rest) => rest.is_empty() || rest.starts_with('/') || root.is_empty(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // test code: failures should be loud
    use super::*;

    fn rule(host: Option<&str>, port: Option<u16>, path: Option<&str>, sub: bool) -> RemovedRule {
        RemovedRule {
            host: host.map(str::to_owned),
            port,
            path: path.map(str::to_owned),
            subtree: sub,
            cut: 10,
        }
    }

    #[test]
    fn an_empty_set_hides_nothing() {
        let s = RemovedSet::default();
        assert!(s.is_empty());
        assert!(!s.hides("a.test", 443, "/x", 1));
    }

    #[test]
    fn a_host_rule_hides_old_rows_of_every_port_and_lets_new_ones_back() {
        let s = RemovedSet::new([rule(Some("A.test"), None, None, false)]);
        assert!(s.hides("a.test", 443, "/x", 10));
        assert!(s.hides("a.test", 80, "", 3));
        assert!(!s.hides("a.test", 443, "/x", 11), "new traffic comes back");
        assert!(!s.hides("b.test", 443, "/x", 1));
    }

    #[test]
    fn a_service_rule_keeps_the_other_ports() {
        let s = RemovedSet::new([rule(Some("a.test"), Some(8443), None, false)]);
        assert!(s.hides("a.test", 8443, "/x", 1));
        assert!(!s.hides("a.test", 443, "/x", 1));
    }

    #[test]
    fn a_subtree_rule_stops_at_a_segment_boundary() {
        let s = RemovedSet::new([rule(Some("a.test"), Some(443), Some("/api"), true)]);
        assert!(s.hides("a.test", 443, "/api", 1));
        assert!(s.hides("a.test", 443, "/api/v1/users", 1));
        assert!(s.hides("a.test", 443, "/api/", 1));
        assert!(!s.hides("a.test", 443, "/apiary", 1));
        assert!(!s.hides("a.test", 443, "", 1));
    }

    #[test]
    fn an_exact_rule_hides_one_path_only() {
        let s = RemovedSet::new([rule(Some("a.test"), Some(443), Some("/api"), false)]);
        assert!(s.hides("a.test", 443, "/api", 1));
        assert!(!s.hides("a.test", 443, "/api/v1", 1));
        let root = RemovedSet::new([rule(Some("a.test"), Some(443), Some(""), false)]);
        assert!(root.hides("a.test", 443, "", 1));
        assert!(!root.hides("a.test", 443, "/x", 1));
    }

    #[test]
    fn everything_hides_every_host_up_to_the_cut() {
        let s = RemovedSet::new([rule(None, None, None, false)]);
        assert!(s.hides("x.test", 1, "/", 10));
        assert!(!s.hides("x.test", 1, "/", 11));
    }

    #[test]
    fn addresses_meet_in_their_canonical_spelling() {
        let s = RemovedSet::new([rule(Some("[2001:DB8:0::1]"), None, None, false)]);
        assert!(s.hides("2001:db8::1", 80, "", 1));
        assert!(s.hides("[2001:db8:0:0::1]", 80, "", 1));
    }

    #[test]
    fn a_rule_without_a_cut_is_not_kept() {
        let mut r = rule(Some("a.test"), None, None, false);
        r.cut = 0;
        assert!(RemovedSet::new([r]).is_empty());
    }

    #[test]
    fn a_raw_request_is_asked_by_its_target_path() {
        let s = RemovedSet::new([rule(Some("a.test"), Some(443), Some("/api"), true)]);
        let get = |t: &str| format!("GET {t} HTTP/1.1\r\nHost: a.test\r\n\r\n").into_bytes();
        assert!(s.hides_request("a.test", 443, &get("/api/v1?x=1"), 1));
        assert!(s.hides_request("a.test", 443, &get("https://a.test/api"), 1));
        assert!(s.hides_request("a.test", 443, &get("HTTPS://a.test:443/api/x"), 1));
        assert!(!s.hides_request("a.test", 443, &get("/apiary"), 1));
        assert!(!s.hides_request("a.test", 443, &get("https://a.test"), 1));
        assert!(!s.hides_request("a.test", 443, b"garbage", 1));
        assert!(
            !s.hides_request("a.test", 443, &get("/api"), 11),
            "newer row"
        );
        let root = RemovedSet::new([rule(Some("a.test"), Some(443), Some(""), false)]);
        assert!(root.hides_request("a.test", 443, &get("https://a.test"), 1));
        assert!(root.hides_request("a.test", 443, &get("https://a.test?q=1"), 1));
        assert!(root.hides_request("a.test", 443, &get("/"), 1));
    }

    #[test]
    fn path_key_drops_the_query_and_names_the_root() {
        assert_eq!(path_key("/"), "");
        assert_eq!(path_key("/?a=1"), "");
        assert_eq!(path_key("/a/b?x=1#f"), "/a/b");
        assert_eq!(path_key("*"), "*");
    }
}
