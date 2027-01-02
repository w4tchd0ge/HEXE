//! [`Identity`] and the project's `identities.toml`.
//!
//! ```toml
//! [[identity]]
//! name = "admin"
//! origins = ["https://shop.example.com"]
//! hosts = ["shop.internal"]          # only when it is not the origin's own
//! remove_headers = ["X-Debug-User"]
//!
//! [identity.headers]
//! Authorization = "Bearer …"
//!
//! [identity.cookies]
//! session = "…"
//! ```
//!
//! The values are credentials: the file is written 0600 by its owner (the
//! engine, like `variables.toml`), [`Secret`] keeps them out of `Debug`, and
//! an error names the line, never its text.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use super::head;
use crate::creds::Secret;
use crate::http::HttpMessage;
use crate::net::{parse_authority, Scheme, Target};
use crate::vars::{normalise_origin, target_key};

/// The built-in identity's name.
pub const LOGGED_OUT: &str = "logged out";
/// Largest `identities.toml` read or written.
pub const MAX_FILE: usize = 512 * 1024;
/// Most identities a project keeps.
pub const MAX_IDENTITIES: usize = 64;
/// Longest name, in characters.
pub const MAX_NAME: usize = 32;
/// Most headers, cookies or removals one identity names (each).
pub const MAX_PARTS: usize = 64;
/// Longest header or cookie value, in bytes.
pub const MAX_VALUE: usize = 16 * 1024;

/// Why an identity or its file is refused. No message holds a value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IdentityError {
    /// Empty, too long, or with a character that cannot be shown.
    #[error("a name is 1 to {MAX_NAME} visible characters")]
    BadName,
    /// `logged out` is HEXE's own.
    #[error("`{LOGGED_OUT}` is built in")]
    Reserved,
    /// The name is taken for one of the origins.
    #[error("`{0}` exists for this origin")]
    Taken(String),
    /// No origin.
    #[error("`{0}` names no origin")]
    NoOrigin(String),
    /// Not `scheme://host[:port]`.
    #[error("`{0}` has an origin that is not scheme://host[:port]")]
    BadOrigin(String),
    /// Not an HTTP token.
    #[error("`{0}` names a header or cookie HTTP does not allow")]
    BadPart(String),
    /// A value with a line break or another byte that would change the
    /// request's framing.
    #[error("the value of `{0}` has a character that cannot be sent there")]
    BadValue(String),
    /// A header an identity may not set.
    #[error("an identity cannot change `{0}`")]
    Framing(String),
    /// Nothing set and nothing removed.
    #[error("`{0}` changes nothing")]
    Empty(String),
    /// Not `host[:port]`.
    #[error("`{0}` has a Host that is not host[:port]")]
    BadHost(String),
    /// A value holds a variable's name in place of its value: an identity's
    /// values are sent as they are.
    #[error(
        "`{0}` holds {{{{{1}}}}}, not its value · send the request once, then use the sent one"
    )]
    Placeholder(String, String),
    /// Over a cap.
    #[error("too many entries, or one is too long")]
    TooMuch,
    /// Not valid TOML or an unknown key; the line, never its text.
    #[error("identities.toml is not valid at line {0}")]
    Parse(usize),
    /// The file is over [`MAX_FILE`].
    #[error("identities.toml is too large")]
    TooLarge,
    /// The file did not load, so it is not written over.
    #[error("identities.toml did not load · fix it first")]
    NotLoaded,
}

/// Headers that frame or route the request: never an identity's.
const NOT_OURS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "expect",
];

/// True for the (lower-case) name of a header that frames or routes.
pub(super) fn framing(low: &str) -> bool {
    NOT_OURS.contains(&low)
}

/// Who a request is sent as.
#[derive(Debug, Clone)]
pub struct Identity {
    /// The name shown (`admin`).
    pub name: String,
    /// The origins it was made for, as [`target_key`] prints them. Empty
    /// only for [`Identity::logged_out`], which carries no credential.
    pub origins: Vec<String>,
    /// The `Host`s it was made with (`host[:port]`, lower case). Empty: the
    /// origin's own. One connection may serve several tenants, told apart by
    /// this alone.
    pub hosts: Vec<String>,
    /// Headers it sets.
    pub headers: Vec<(String, Secret)>,
    /// Cookies it sets.
    pub cookies: Vec<(String, Secret)>,
    /// The path of a cookie that is not for every one, by the cookie's name:
    /// it goes only to requests under it, as a browser sends it.
    pub cookie_paths: BTreeMap<String, String>,
    /// Headers it removes besides the request's own session headers.
    pub remove_headers: Vec<String>,
    /// Cookies it removes besides the request's own session cookies.
    pub remove_cookies: Vec<String>,
}

impl Identity {
    /// The built-in identity: it sets nothing, so a request sent as it has
    /// no session header or cookie.
    pub fn logged_out() -> Self {
        Self {
            name: LOGGED_OUT.to_owned(),
            origins: Vec::new(),
            hosts: Vec::new(),
            headers: Vec::new(),
            cookies: Vec::new(),
            cookie_paths: BTreeMap::new(),
            remove_headers: Vec::new(),
            remove_cookies: Vec::new(),
        }
    }

    /// An identity from a session read elsewhere (a browser page): `name`,
    /// the one `origin` it is for, and the headers and cookies it sets
    /// (with the paths of those not for every one). Checked like every other.
    pub fn from_session(
        name: &str,
        origin: &str,
        headers: Vec<(String, Secret)>,
        cookies: Vec<(String, Secret)>,
        cookie_paths: BTreeMap<String, String>,
    ) -> Result<Self, IdentityError> {
        Self {
            name: name.to_owned(),
            origins: vec![origin.to_owned()],
            hosts: Vec::new(),
            headers,
            cookies,
            cookie_paths,
            remove_headers: Vec::new(),
            remove_cookies: Vec::new(),
        }
        .checked()
    }

    /// True when an identity can hold the cookie `name` with `value`.
    pub fn carries_cookie(name: &str, value: &Secret) -> bool {
        token(name) && value_ok(name, value, true).is_ok()
    }

    /// True when an identity can hold the header `name` with `value`.
    pub fn carries_header(name: &str, value: &Secret) -> bool {
        let low = name.to_ascii_lowercase();
        token(name) && low != "cookie" && !framing(&low) && value_ok(name, value, false).is_ok()
    }

    /// The cookies it sends in `request`: a cookie with a path only under it
    /// (RFC 6265 §5.1.4). A path with `.` or `..` in it leads elsewhere on
    /// the server, so it is under none but `/`.
    pub(super) fn cookies_for<'a>(
        &'a self,
        request: &HttpMessage,
    ) -> impl Iterator<Item = &'a (String, Secret)> {
        let path = request_path(request);
        self.cookies.iter().filter(move |(name, _)| {
            let Some(own) = self.cookie_paths.get(name).filter(|p| *p != "/") else {
                return true;
            };
            path.as_deref().is_some_and(|p| {
                p.strip_prefix(own.as_str())
                    .is_some_and(|r| r.is_empty() || own.ends_with('/') || r.starts_with('/'))
            })
        })
    }

    /// True for the built-in one.
    pub fn is_logged_out(&self) -> bool {
        self.name == LOGGED_OUT
    }

    /// True when its credentials may go to `target`: exactly one of its
    /// origins (scheme, host and port).
    pub fn allows(&self, target: &Target) -> bool {
        if self.headers.is_empty() && self.cookies.is_empty() && self.origins.is_empty() {
            return true;
        }
        let key = target_key(target);
        self.origins.contains(&key)
    }

    /// Why its credentials may not go to `target` in `request`, whose
    /// `Host` may name another tenant than the one it was made for, or whose
    /// TLS name (SNI) may. `None`: they may.
    pub fn refusal(&self, target: &Target, request: &HttpMessage) -> Option<String> {
        if self.is_logged_out() {
            return None;
        }
        if !self.allows(target) {
            return Some(format!("made for {}", self.origins.join(", ")));
        }
        let named = match head::host(request, target) {
            Ok(h) => h,
            Err(e) => return Some(e.to_string()),
        };
        let own = [target.authority()];
        let hosts = if self.hosts.is_empty() {
            &own[..]
        } else {
            &self.hosts
        };
        let made = hosts.join(", ");
        let keys: Vec<_> = hosts
            .iter()
            .filter_map(|h| head::host_key(h, target))
            .collect();
        if !head::host_key(&named, target).is_some_and(|k| keys.contains(&k)) {
            return Some(format!("made for Host {made}, not {named}"));
        }
        let name = |h: &str| h.strip_suffix('.').unwrap_or(h).to_ascii_lowercase();
        let sni = name(target.sni());
        let same = sni == name(&target.host) || keys.iter().any(|(h, _)| *h == sni);
        (target.scheme == Scheme::Https && !same)
            .then(|| format!("made for {made}, not the TLS name {sni}"))
    }

    /// The hosts it is for, as they compare.
    fn effective_hosts(&self) -> Vec<String> {
        let of = |o: &String| o.split_once("://").map(|(_, h)| h.to_owned());
        let all: Vec<String> = if self.hosts.is_empty() {
            self.origins.iter().filter_map(of).collect()
        } else {
            self.hosts.clone()
        };
        let key = |h: String| h.strip_suffix('.').unwrap_or(&h).to_ascii_lowercase();
        all.into_iter().map(key).collect()
    }

    /// True when one replaces the other: the same name on a shared origin
    /// and a shared host.
    pub fn clashes(&self, other: &Self) -> bool {
        let hosts = other.effective_hosts();
        self.name.eq_ignore_ascii_case(&other.name)
            && self.origins.iter().any(|o| other.origins.contains(o))
            && self.effective_hosts().iter().any(|h| hosts.contains(h))
    }

    /// Checks every part and normalises the origins.
    pub fn checked(mut self) -> Result<Self, IdentityError> {
        let name = self.name.trim().to_owned();
        let visible = |c: char| !c.is_control() && !crate::http::display::is_hidden_char(c);
        if name.is_empty() || name.chars().count() > MAX_NAME || !name.chars().all(visible) {
            return Err(IdentityError::BadName);
        }
        if name.eq_ignore_ascii_case(LOGGED_OUT) {
            return Err(IdentityError::Reserved);
        }
        self.name = name;
        let parts = [
            self.headers.len(),
            self.cookies.len(),
            self.remove_headers.len(),
            self.remove_cookies.len(),
            self.origins.len(),
        ];
        if parts.iter().any(|n| *n > MAX_PARTS) {
            return Err(IdentityError::TooMuch);
        }
        if parts.iter().take(4).all(|n| *n == 0) {
            return Err(IdentityError::Empty(self.name));
        }
        if self.origins.is_empty() {
            return Err(IdentityError::NoOrigin(self.name));
        }
        for o in &mut self.origins {
            *o = normalise_origin(o).ok_or_else(|| IdentityError::BadOrigin(self.name.clone()))?;
        }
        self.origins.sort();
        self.origins.dedup();
        if self.hosts.len() > MAX_PARTS {
            return Err(IdentityError::TooMuch);
        }
        for h in &mut self.hosts {
            let ok = !h
                .contains(|c: char| c.is_whitespace() || c.is_control() || "/@,".contains(c))
                && parse_authority(h.as_bytes(), 0).is_some();
            if !ok {
                return Err(IdentityError::BadHost(self.name));
            }
            *h = h.to_ascii_lowercase();
        }
        self.hosts.sort();
        self.hosts.dedup();
        let bad_part = || IdentityError::BadPart(self.name.clone());
        let mut seen: Vec<String> = Vec::new();
        for name in self
            .headers
            .iter()
            .map(|(n, _)| n)
            .chain(&self.remove_headers)
        {
            let low = name.to_ascii_lowercase();
            if !token(name) || seen.contains(&low) {
                return Err(bad_part());
            }
            if low == "cookie" || NOT_OURS.contains(&low.as_str()) {
                return Err(IdentityError::Framing(name.clone()));
            }
            seen.push(low);
        }
        let mut seen: Vec<&String> = Vec::new();
        for name in self
            .cookies
            .iter()
            .map(|(n, _)| n)
            .chain(&self.remove_cookies)
        {
            if !token(name) || seen.contains(&name) {
                return Err(bad_part());
            }
            seen.push(name);
        }
        let ours = |n: &String| self.cookies.iter().any(|(c, _)| c == n);
        if !self
            .cookie_paths
            .iter()
            .all(|(n, p)| ours(n) && cookie_path(p))
        {
            return Err(bad_part());
        }
        for (name, value) in &self.headers {
            value_ok(name, value, false)?;
        }
        for (name, value) in &self.cookies {
            value_ok(name, value, true)?;
        }
        Ok(self)
    }
}

/// An RFC 9110 token, bounded.
fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// True for a cookie path that can be matched: `/…`, visible ASCII without
/// `;`, bounded.
pub fn cookie_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && path.bytes().all(|b| b.is_ascii_graphic() && b != b';')
}

fn value_ok(name: &str, value: &Secret, cookie: bool) -> Result<(), IdentityError> {
    if value.len() > MAX_VALUE {
        return Err(IdentityError::TooMuch);
    }
    let bad = |b: u8| (b < 0x20 && b != b'\t') || b == 0x7f || (cookie && b == b';');
    if value.expose().bytes().any(bad) {
        return Err(IdentityError::BadValue(name.to_owned()));
    }
    let names = crate::vars::undefined_in(value.expose().as_bytes(), &[]);
    if let Some(var) = names.into_iter().next() {
        return Err(IdentityError::Placeholder(name.to_owned(), var));
    }
    Ok(())
}

/// The path of the request's target, without its query; `None` when it has
/// a part that leads out of it.
fn request_path(request: &HttpMessage) -> Option<String> {
    let line = request
        .as_bytes()
        .split(|b| *b == b'\r' || *b == b'\n')
        .next()?;
    let target = String::from_utf8_lossy(line.split(|b| *b == b' ').nth(1)?);
    let target = target.split(['?', '#']).next()?;
    let path = match target.split_once("://") {
        Some((_, rest)) if !target.starts_with('/') => {
            rest.find('/').and_then(|i| rest.get(i..)).unwrap_or("/")
        }
        _ => target,
    };
    let low = path.to_ascii_lowercase();
    let low = low
        .replace("%2e", ".")
        .replace("%2f", "/")
        .replace("%5c", "/");
    // `/a/..;x/b` too: some servers drop what follows the `;`.
    let dots = |s: &str| matches!(s.split(';').next(), Some("." | ".."));
    (!low.split(['/', '\\']).any(dots)).then(|| path.to_owned())
}

/// The `Host` of `request` when it is not `target`'s own: what an identity
/// made from it is bound to ([`Identity::hosts`]).
pub fn other_hosts(target: &Target, request: &HttpMessage) -> Vec<String> {
    let own = head::host_key(&target.authority(), target);
    match head::host(request, target) {
        Ok(h) if head::host_key(&h, target) != own => vec![h.to_ascii_lowercase()],
        _ => Vec::new(),
    }
}

/// The project's identities (the built-in one is not in it).
#[derive(Debug, Clone, Default)]
pub struct IdentityFile {
    list: Vec<Identity>,
}

/// The file's shape. Plain strings, so it never derives `Debug`.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    identity: Vec<RawIdentity>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIdentity {
    name: String,
    origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    remove_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    remove_cookies: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    cookies: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    cookie_paths: BTreeMap<String, String>,
}

impl IdentityFile {
    /// Reads the file: capped, unknown keys refused, every entry checked.
    pub fn from_toml(text: &str) -> Result<Self, IdentityError> {
        if text.len() > MAX_FILE {
            return Err(IdentityError::TooLarge);
        }
        // The `toml` error quotes the line, which may hold a credential:
        // only its number leaves this function.
        let raw: RawFile = toml::from_str(text).map_err(|e| {
            let at = e.span().map_or(0, |s| s.start).min(text.len());
            let before = text.as_bytes().get(..at).unwrap_or_default();
            IdentityError::Parse(before.iter().filter(|b| **b == b'\n').count() + 1)
        })?;
        let mut out = Self::default();
        for r in raw.identity {
            let secret = |(n, v): (String, String)| (n, Secret::new(v));
            out.add(Identity {
                name: r.name,
                origins: r.origins,
                hosts: r.hosts,
                headers: r.headers.into_iter().map(secret).collect(),
                cookies: r.cookies.into_iter().map(secret).collect(),
                cookie_paths: r.cookie_paths,
                remove_headers: r.remove_headers,
                remove_cookies: r.remove_cookies,
            })?;
        }
        Ok(out)
    }

    /// The file as TOML. Holds the credentials: only for the 0600 file.
    pub fn to_toml(&self) -> String {
        let plain = |(n, v): &(String, Secret)| (n.clone(), v.expose().to_owned());
        let raw = RawFile {
            identity: self
                .list
                .iter()
                .map(|i| RawIdentity {
                    name: i.name.clone(),
                    origins: i.origins.clone(),
                    hosts: i.hosts.clone(),
                    remove_headers: i.remove_headers.clone(),
                    remove_cookies: i.remove_cookies.clone(),
                    headers: i.headers.iter().map(plain).collect(),
                    cookies: i.cookies.iter().map(plain).collect(),
                    cookie_paths: i.cookie_paths.clone(),
                })
                .collect(),
        };
        // Strings and string maps always serialise.
        toml::to_string(&raw).unwrap_or_default()
    }

    /// Every stored identity, in file order.
    pub fn list(&self) -> &[Identity] {
        &self.list
    }

    /// Adds a checked identity; the name must be free on its origins.
    pub fn add(&mut self, identity: Identity) -> Result<(), IdentityError> {
        let identity = identity.checked()?;
        if self.list.len() >= MAX_IDENTITIES {
            return Err(IdentityError::TooMuch);
        }
        if self.list.iter().any(|i| i.clashes(&identity)) {
            return Err(IdentityError::Taken(identity.name));
        }
        let mut next = self.clone();
        next.list.push(identity);
        next.fits()?;
        *self = next;
        Ok(())
    }

    /// [`add`](Self::add), replacing what has the name on one of its
    /// origins (a session made again after a new login).
    pub fn put(&mut self, identity: Identity) -> Result<(), IdentityError> {
        let identity = identity.checked()?;
        let mut next = self.clone();
        let at = next.list.iter().position(|i| i.clashes(&identity));
        next.list.retain(|i| !i.clashes(&identity));
        if next.list.len() >= MAX_IDENTITIES {
            return Err(IdentityError::TooMuch);
        }
        let at = at.unwrap_or(next.list.len()).min(next.list.len());
        next.list.insert(at, identity);
        next.fits()?;
        *self = next;
        Ok(())
    }

    /// [`put`](Self::put) for a session read from a page, which says nothing
    /// of the rest: the names the old one takes off stay, and where the old
    /// one is for more origins it keeps those.
    pub fn renew(&mut self, identity: Identity) -> Result<(), IdentityError> {
        let mut identity = identity.checked()?;
        let mut others = Vec::new();
        let new = identity.clone();
        for old in self.list.iter().filter(|i| i.clashes(&new)) {
            for n in &old.remove_headers {
                let set = |(h, _): &(String, Secret)| h.eq_ignore_ascii_case(n);
                let known = |h: &String| h.eq_ignore_ascii_case(n);
                if !identity.headers.iter().any(set) && !identity.remove_headers.iter().any(known) {
                    identity.remove_headers.push(n.clone());
                }
            }
            for n in &old.remove_cookies {
                let set = identity.cookies.iter().any(|(c, _)| c == n);
                if !set && !identity.remove_cookies.contains(n) {
                    identity.remove_cookies.push(n.clone());
                }
            }
            let mut rest = old.clone();
            rest.origins.retain(|o| !new.origins.contains(o));
            if !rest.origins.is_empty() {
                others.push(rest);
            }
        }
        let mut next = self.clone();
        next.put(identity)?;
        for rest in others {
            next.add(rest)?;
        }
        *self = next;
        Ok(())
    }

    /// Removes `name` made for `origin` and exactly `hosts`. True if it was
    /// there.
    pub fn remove(&mut self, name: &str, origin: &str, hosts: &[String]) -> bool {
        let n = self.list.len();
        self.list.retain(|i| {
            !(i.name == name && i.hosts == hosts && i.origins.iter().any(|o| o == origin))
        });
        self.list.len() != n
    }

    fn fits(&self) -> Result<(), IdentityError> {
        if self.to_toml().len() > MAX_FILE {
            return Err(IdentityError::TooLarge);
        }
        Ok(())
    }

    /// What can be sent to `target`: the identities made for its origin,
    /// then the built-in `logged out`.
    pub fn for_target(&self, target: &Target) -> Vec<Identity> {
        let mut out: Vec<Identity> = self
            .list
            .iter()
            .filter(|i| i.allows(target))
            .cloned()
            .collect();
        out.push(Identity::logged_out());
        out
    }
}

/// The identities the engine and the UI share.
#[derive(Debug, Clone, Default)]
pub struct SharedIdentities(Arc<RwLock<Arc<IdentityFile>>>);

impl SharedIdentities {
    /// The identities now (a cheap snapshot).
    pub fn get(&self) -> Arc<IdentityFile> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Replaces them.
    pub fn set(&self, file: IdentityFile) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(file);
    }
}
