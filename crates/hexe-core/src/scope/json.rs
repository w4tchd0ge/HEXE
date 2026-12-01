//! Proxy scope-export JSON import/export.
//!
//! The format is the `target.scope` object of a proxy's project-options export:
//!
//! ```json
//! {"target": {"scope": {"advanced_mode": true,
//!   "include": [{"enabled": true, "protocol": "https",
//!                "host": "^www\\.example\\.com$", "port": "^443$", "file": "^/app/.*"}],
//!   "exclude": [{"enabled": true, "prefix": "https://www.example.com/logout"}]}}}
//! ```
//!
//! Advanced entries carry regexes (`host` may instead be an IP, a CIDR block
//! or an `a.b.c.d-w.x.y.z` range); simple-mode entries carry a URL `prefix`
//! and optional `include_subdomains`. Both are imported; export always
//! writes advanced mode.
//!
//! The source format's regex semantics (whole-input vs. substring) are not pinned down,
//! so import errs on the safe side: **include** regexes are matched against
//! the whole input (the stricter reading) and **exclude** regexes that are
//! not anchored at both ends are matched as substrings (the broader
//! reading; any `|` counts as unanchored, since `^a|b$` anchors each
//! branch at one end only). Port regexes are expanded to explicit port
//! ranges (at most [`MAX_PORT_REGEXES`] distinct ones per file). Comments
//! are not part of the source format and are not exported.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};

use serde_json::{json, Map, Value};

use super::host::{ip_from_key, ip_key, HostMatcher, IpNet, NormHost, Pattern};
use super::rule::{PathMatcher, PortMatcher, Protocol, ScopeRule};
use super::{split_host_port, Scope, ScopeError};

/// Reads the proxy scope-export JSON (a full project-options export, a `{"scope":…}`
/// object, or the bare scope object). Entries whose port regex matches no
/// port are dropped (they could never match).
pub fn import(text: &str) -> Result<Scope, ScopeError> {
    let root: Value = serde_json::from_str(text).map_err(|e| ScopeError::Json(e.to_string()))?;
    let scope = root
        .pointer("/target/scope")
        .or_else(|| root.get("scope"))
        .unwrap_or(&root);
    if !scope.is_object() {
        return Err(ScopeError::Json("scope is not an object".into()));
    }
    let mut out = Scope::new();
    let mut ports = PortCache::default();
    for (key, exclude) in [("include", false), ("exclude", true)] {
        let Some(list) = scope.get(key) else {
            continue;
        };
        let list = list
            .as_array()
            .ok_or_else(|| ScopeError::Json(format!("`{key}` is not an array")))?;
        for (i, entry) in list.iter().enumerate() {
            let rules = entry_rules(entry, exclude, &mut ports)
                .map_err(|e| ScopeError::Json(format!("{key}[{i}]: {e}")))?;
            let target = if exclude {
                &mut out.exclude
            } else {
                &mut out.include
            };
            target.extend(rules);
            // Checked as it grows, so a hostile file stops after at most
            // one entry past the limits rather than compiling every regex.
            out.check_limits()?;
        }
    }
    Ok(out)
}

/// Writes the scope as advanced-mode scope-export JSON.
pub fn export(scope: &Scope) -> String {
    let list = |rules: &[ScopeRule]| -> Vec<Value> { rules.iter().map(export_rule).collect() };
    let doc = json!({
        "target": {"scope": {
            "advanced_mode": true,
            "exclude": list(&scope.exclude),
            "include": list(&scope.include),
        }}
    });
    // Serialising a `Value` cannot fail (string keys, finite numbers only).
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

fn export_rule(rule: &ScopeRule) -> Value {
    let host = match &rule.host {
        HostMatcher::Any => "^.*$".to_owned(),
        HostMatcher::Exact(n) => format!("^{}$", regex::escape(n)),
        HostMatcher::Wildcard(n) => format!(r"^.+\.{}$", regex::escape(n)),
        HostMatcher::Regex(p) => anchored(p.source()),
        HostMatcher::Ip(ip) => ip.to_string(),
        HostMatcher::Cidr(net) => net.to_string(),
    };
    let port = match &rule.port {
        PortMatcher::Any => String::new(),
        PortMatcher::Ports(r) => {
            let alts: Vec<String> = r
                .iter()
                .flat_map(|&(lo, hi)| port_range_regex(lo, hi))
                .collect();
            format!("^(?:{})$", alts.join("|"))
        }
    };
    let file = match &rule.path {
        PathMatcher::Any => "^/.*".to_owned(),
        PathMatcher::Prefix(p) => format!("^{}.*", regex::escape(p)),
        PathMatcher::Regex(p) => anchored(p.source()),
    };
    let mut m = Map::new();
    m.insert("enabled".into(), rule.enabled.into());
    m.insert("file".into(), file.into());
    m.insert("host".into(), host.into());
    m.insert("port".into(), port.into());
    m.insert("protocol".into(), rule.protocol.as_str().into());
    Value::Object(m)
}

/// `^(?:p)$` unless `p` is already anchored at both ends.
fn anchored(p: &str) -> String {
    if is_anchored(p) {
        p.to_owned()
    } else {
        format!("^(?:{p})$")
    }
}

/// True if `p` surely matches whole inputs only under a substring search.
/// Any `|` disqualifies it: in `^a|b$` the anchors bind to one branch each,
/// so a substring search finds `axyz` and `xyzb`.
fn is_anchored(p: &str) -> bool {
    p.starts_with('^')
        && p.ends_with('$')
        && !p.ends_with(r"\$")
        && p.len() >= 2
        && !p.contains('|')
}

/// Regex source with our whole-input matching that reproduces the source format's
/// reading chosen for this list (see the module docs).
fn import_regex(p: &str, exclude: bool) -> String {
    if exclude && !is_anchored(p) {
        format!("(?s:.*)(?:{p})(?s:.*)")
    } else {
        p.to_owned()
    }
}

fn entry_rules(
    entry: &Value,
    exclude: bool,
    ports: &mut PortCache,
) -> Result<Vec<ScopeRule>, ScopeError> {
    let obj = entry
        .as_object()
        .ok_or_else(|| ScopeError::Json("entry is not an object".into()))?;
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let text = |k: &str| -> Result<String, ScopeError> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.trim().to_owned()),
            Some(Value::Number(n)) => Ok(n.to_string()),
            Some(_) => Err(ScopeError::Json(format!("`{k}` is not a string"))),
        }
    };
    if obj.contains_key("prefix") {
        let subdomains = obj
            .get("include_subdomains")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut rules = simple_rules(&text("prefix")?, subdomains)?;
        for r in &mut rules {
            r.enabled = enabled;
        }
        return Ok(rules);
    }
    let protocol = match text("protocol")?.to_ascii_lowercase().as_str() {
        "" | "any" => Protocol::Any,
        "http" => Protocol::Http,
        "https" => Protocol::Https,
        other => return Err(ScopeError::Json(format!("unknown protocol {other:?}"))),
    };
    let Some(port) = ports.get(&text("port")?, exclude)? else {
        return Ok(Vec::new());
    };
    let path = import_file(&text("file")?, exclude)?;
    Ok(import_hosts(&text("host")?, exclude)?
        .into_iter()
        .map(|host| ScopeRule {
            enabled,
            protocol,
            host,
            port: port.clone(),
            path: path.clone(),
            comment: String::new(),
        })
        .collect())
}

fn simple_rules(prefix: &str, subdomains: bool) -> Result<Vec<ScopeRule>, ScopeError> {
    let (protocol, rest) = match prefix.split_once("://") {
        Some((s, rest)) => match s.to_ascii_lowercase().as_str() {
            "http" => (Protocol::Http, rest),
            "https" => (Protocol::Https, rest),
            other => return Err(ScopeError::Json(format!("unknown scheme {other:?}"))),
        },
        None => (Protocol::Any, prefix),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let (host, port) = split_host_port(authority).ok_or_else(|| ScopeError::InvalidHost {
        host: authority.to_owned(),
        reason: "invalid authority",
    })?;
    if host.is_empty() {
        return Err(ScopeError::Json("prefix has no host".into()));
    }
    let host: HostMatcher = host.parse()?;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let base = ScopeRule {
        protocol,
        host: host.clone(),
        port: port.map_or(PortMatcher::Any, PortMatcher::single),
        path: if path.is_empty() {
            PathMatcher::Any
        } else {
            path.parse()?
        },
        ..ScopeRule::default()
    };
    let mut rules = vec![base.clone()];
    if let (true, HostMatcher::Exact(n)) = (subdomains, host) {
        rules.push(ScopeRule {
            host: HostMatcher::Wildcard(n),
            ..base
        });
    }
    Ok(rules)
}

fn is_match_all(p: &str) -> bool {
    matches!(p, "" | ".*" | "^.*" | "^.*$" | ".*$")
}

fn import_hosts(p: &str, exclude: bool) -> Result<Vec<HostMatcher>, ScopeError> {
    if is_match_all(p) {
        return Ok(vec![HostMatcher::Any]);
    }
    if p.contains('/') {
        if let Ok(net) = p.parse::<IpNet>() {
            return Ok(vec![HostMatcher::Cidr(net)]);
        }
    }
    if let Some((a, b)) = p.split_once('-') {
        if let (Ok(NormHost::Ip(a)), Ok(NormHost::Ip(b))) = (NormHost::parse(a), NormHost::parse(b))
        {
            return range_to_cidrs(a, b).map(|v| v.into_iter().map(HostMatcher::Cidr).collect());
        }
    }
    if let Ok(NormHost::Ip(ip)) = NormHost::parse(p) {
        return Ok(vec![HostMatcher::Ip(ip)]);
    }
    if let Some(inner) = p.strip_prefix('^').and_then(|s| s.strip_suffix('$')) {
        for (lead, wildcard) in [(r".+\.", true), (r".*\.", true), ("", false)] {
            let Some(name) = inner.strip_prefix(lead).and_then(unescape_host) else {
                continue;
            };
            if let Ok(NormHost::Name(n)) = NormHost::parse(&name) {
                return Ok(vec![if wildcard {
                    HostMatcher::Wildcard(n)
                } else {
                    HostMatcher::Exact(n)
                }]);
            }
        }
    }
    Pattern::new(&import_regex(p, exclude), true).map(|r| vec![HostMatcher::Regex(r)])
}

/// `www\.example\.com` → `www.example.com`; `None` if any other regex
/// syntax (including a bare `.`) appears.
fn unescape_host(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(e @ ('.' | '-')) => out.push(e),
                _ => return None,
            },
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => out.push(c),
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Minimal CIDR cover of an inclusive address range (same family).
pub(crate) fn range_to_cidrs(a: IpAddr, b: IpAddr) -> Result<Vec<IpNet>, ScopeError> {
    if a.is_ipv4() != b.is_ipv4() {
        return Err(ScopeError::Json(format!("IP range {a}-{b} mixes families")));
    }
    let (mut lo, hi) = (ip_key(a), ip_key(b));
    if lo > hi {
        return Err(ScopeError::Json(format!("IP range {a}-{b} is reversed")));
    }
    let v4 = a.is_ipv4();
    let mut out = Vec::new();
    loop {
        // Largest aligned block starting at `lo` that stays within `hi`.
        let mut size_bits = if lo == 0 { 128 } else { lo.trailing_zeros() };
        if v4 {
            size_bits = size_bits.min(32);
        }
        while size_bits > 0 && block_end(lo, size_bits) > hi {
            size_bits -= 1;
        }
        let family_bits = if v4 { 32 } else { 128 };
        // `size_bits` ≤ family bits, so the prefix fits in a u8.
        let prefix = u8::try_from(family_bits - size_bits).unwrap_or(0);
        // Keep the family: `ip_from_key` would turn a v6 block inside
        // `::ffff:0:0/96` into IPv4 with a v6 prefix (`IpNet::new` maps it).
        let addr = if v4 {
            ip_from_key(lo)
        } else {
            IpAddr::V6(Ipv6Addr::from_bits(lo))
        };
        out.push(IpNet::new(addr, prefix)?);
        let end = block_end(lo, size_bits);
        if end >= hi {
            return Ok(out);
        }
        lo = end + 1;
    }
}

fn block_end(lo: u128, size_bits: u32) -> u128 {
    if size_bits >= 128 {
        u128::MAX
    } else {
        lo.saturating_add((1u128 << size_bits) - 1)
    }
}

/// Most distinct port regexes one import expands. Each expansion runs the
/// regex over all 65 536 ports (tens of ms in a debug build), so a crafted
/// file with thousands of distinct port regexes would stall the import.
pub const MAX_PORT_REGEXES: usize = 64;

/// Expanded port regexes of one import, keyed by (source, exclude).
#[derive(Default)]
struct PortCache(HashMap<(String, bool), Option<PortMatcher>>);

impl PortCache {
    fn get(&mut self, p: &str, exclude: bool) -> Result<Option<PortMatcher>, ScopeError> {
        if is_match_all(p) {
            return Ok(Some(PortMatcher::Any));
        }
        if let Ok(m) = p.parse::<PortMatcher>() {
            return Ok(Some(m));
        }
        let key = (p.to_owned(), exclude);
        if let Some(m) = self.0.get(&key) {
            return Ok(m.clone());
        }
        if self.0.len() >= MAX_PORT_REGEXES {
            return Err(ScopeError::Json(format!(
                "more than {MAX_PORT_REGEXES} distinct port regexes"
            )));
        }
        let m = expand_port_regex(p, exclude)?;
        self.0.insert(key, m.clone());
        Ok(m)
    }
}

fn expand_port_regex(p: &str, exclude: bool) -> Result<Option<PortMatcher>, ScopeError> {
    let re = Pattern::new(&import_regex(p, exclude), false)?;
    let mut ranges: Vec<(u16, u16)> = Vec::new();
    for port in 0..=u16::MAX {
        if re.is_match(&port.to_string()) {
            match ranges.last_mut() {
                Some(last) if u32::from(last.1) + 1 == u32::from(port) => last.1 = port,
                _ => ranges.push((port, port)),
            }
        }
    }
    Ok(PortMatcher::from_ranges(ranges))
}

fn import_file(p: &str, exclude: bool) -> Result<PathMatcher, ScopeError> {
    if is_match_all(p) || matches!(p, "^/.*" | "^/.*$" | "/.*") {
        return Ok(PathMatcher::Any);
    }
    Pattern::new(&import_regex(p, exclude), false).map(PathMatcher::Regex)
}

/// Regex alternatives matching exactly the decimal ports `lo..=hi`.
pub(crate) fn port_range_regex(lo: u16, hi: u16) -> Vec<String> {
    let mut out = Vec::new();
    let (lo, hi) = (u32::from(lo), u32::from(hi));
    for digits in 1..=5u32 {
        let dmin = if digits == 1 {
            0
        } else {
            10u32.pow(digits - 1)
        };
        let dmax = 10u32.pow(digits) - 1;
        let (a, b) = (lo.max(dmin), hi.min(dmax));
        if a <= b {
            same_len(&a.to_string(), &b.to_string(), &mut out, String::new());
        }
    }
    out
}

/// Patterns for `lo..=hi`, two decimal strings of equal length.
fn same_len(lo: &str, hi: &str, out: &mut Vec<String>, prefix: String) {
    if lo == hi {
        out.push(format!("{prefix}{lo}"));
        return;
    }
    let (Some(l0), Some(h0)) = (lo.chars().next(), hi.chars().next()) else {
        return;
    };
    let (lrest, hrest) = (lo.get(1..).unwrap_or(""), hi.get(1..).unwrap_or(""));
    let n = lrest.len();
    if n == 0 {
        out.push(format!("{prefix}[{l0}-{h0}]"));
        return;
    }
    if l0 == h0 {
        same_len(lrest, hrest, out, format!("{prefix}{l0}"));
        return;
    }
    let (zeros, nines) = ("0".repeat(n), "9".repeat(n));
    let (mut first, mut last) = (l0 as u8, h0 as u8);
    if lrest != zeros {
        same_len(lrest, &nines, out, format!("{prefix}{l0}"));
        first += 1;
    }
    let upper = hrest != nines;
    if upper {
        last -= 1;
    }
    if first <= last {
        out.push(format!(
            "{prefix}[{}-{}][0-9]{{{n}}}",
            first as char, last as char
        ));
    }
    if upper {
        same_len(&zeros, hrest, out, format!("{prefix}{h0}"));
    }
}
