//! The upstream proxy (`docs/ux/upstream-proxy.md`): which proxy, if any, a
//! connection to a target goes through.
//!
//! [`Upstream`] is a handle shared by every client of the engine: the
//! configuration can change while they run, and applies to the next
//! connection. [`Upstream::route`] decides per target: the first rule that
//! matches, then the setting for the target's scheme, then direct.
//!
//! **Fail closed.** A value that cannot be read is kept as
//! [`Way::Unreadable`] and refuses what it would have decided. Nothing in
//! here or in the client falls back to a direct connection.
//!
//! **A refused login is not sent again** by any client until the user changes
//! it, tests the proxy or resumes the attack it paused (`login.rs`).
//!
//! The handshakes (HTTP `CONNECT`, SOCKS5) are in [`wire`].

mod login;
pub mod wire;

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use login::Login;
pub use login::Trial;

use super::{NetError, Scheme, Target};
use crate::browser::policy::{is_localhost_name, OwnListeners};
use crate::creds::Secret;
use crate::scope::{HostMatcher, NormHost, PortMatcher};

/// Most rules read from a configuration.
pub const MAX_RULES: usize = 256;
/// Longest user name or password SOCKS5 can carry (RFC 1929); the bound for
/// both kinds of proxy.
pub const MAX_LOGIN: usize = 255;

/// What a proxy speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProxyKind {
    /// An HTTP proxy: absolute-form requests and `CONNECT`.
    Http,
    /// SOCKS5 (RFC 1928); names are resolved by the proxy.
    Socks5,
}

impl ProxyKind {
    /// The URL scheme it is written with.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Socks5 => "socks5",
        }
    }

    const fn default_port(self) -> u16 {
        match self {
            Self::Http => 8080,
            Self::Socks5 => 1080,
        }
    }
}

/// Why a proxy address or a rule cannot be read. Never repeats the text: an
/// address may hold a password.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UpstreamError {
    /// A password in the address.
    #[error("the password does not go in the address · set it in Settings › Upstream proxy")]
    Password,
    /// `https://`.
    #[error("an https:// proxy is not supported yet · use http:// or socks5://")]
    TlsProxy,
    /// Not `http://` or `socks5://`.
    #[error("a proxy is http://host:port or socks5://host:port")]
    Scheme,
    /// No usable host or port.
    #[error("the proxy's host or port is not valid")]
    Host,
    /// The user name is empty, too long or has control characters.
    #[error("the proxy's user name is not valid")]
    User,
    /// A rule without its parts.
    #[error("a rule is: host[:port] [http|https] proxy, or direct")]
    RuleForm,
    /// The host pattern of a rule.
    #[error("the rule's host is not valid: {0}")]
    RuleHost(String),
    /// The ports of a rule.
    #[error("the rule's port is not valid")]
    RulePort,
    /// The rule with this number is for an address, the target is a name
    /// that no rule names, and the way would be direct. Only a lookup could
    /// tell whether the rule is meant.
    #[error(
        "rule {0} is for an address, and this name may lead there · HEXE does not look it up to \
         find out · add a rule for the name, or `* direct` as the last rule"
    )]
    AddressRule(usize),
}

/// Where a proxy is, and the user name for it. Its password is held apart
/// ([`Upstream::set_password`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProxyAddr {
    /// What it speaks.
    pub kind: ProxyKind,
    /// Name or IP literal, without brackets.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// The user name, if it wants a login.
    pub user: Option<String>,
}

impl ProxyAddr {
    fn host_port(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// The address without the user name: what errors and history say.
    pub fn label(&self) -> String {
        format!("{}://{}", self.kind.as_str(), self.host_port())
    }

    /// The keychain account of its password; `None` without a user name.
    pub fn account(&self) -> Option<String> {
        self.user.as_ref()?;
        Some(format!("upstream-proxy/{self}"))
    }
}

impl fmt::Display for ProxyAddr {
    /// As it is written in the configuration.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://", self.kind.as_str())?;
        if let Some(user) = &self.user {
            for b in user.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=".contains(&b) {
                    write!(f, "{}", char::from(b))?;
                } else {
                    write!(f, "%{b:02X}")?;
                }
            }
            f.write_str("@")?;
        }
        f.write_str(&self.host_port())
    }
}

/// Undoes `%xx`; anything else stays as it is.
fn percent_decoded(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hi = char::from(bytes.next()?).to_digit(16)?;
        let lo = char::from(bytes.next()?).to_digit(16)?;
        out.push(u8::try_from(hi * 16 + lo).ok()?);
    }
    String::from_utf8(out).ok()
}

/// The last word of `text`.
fn scheme_word(text: &str) -> &str {
    text.rsplit(char::is_whitespace).next().unwrap_or_default()
}

/// `text` (a proxy address or a rule as typed) with the password in it, if
/// any, replaced by `with`; empty takes its `:` away too. HEXE refuses such
/// an address, but its text is still shown.
pub fn without_password(text: &str, with: &str) -> String {
    let split = || {
        let at = text.rfind('@')?;
        let before = text.get(..at)?;
        // The login starts behind the scheme. Without one, a blank may be
        // part of the password: everything from the first `:` on goes.
        let login = match before.split_once("://") {
            Some((scheme, _)) if !scheme_word(scheme).contains(':') => scheme.len() + 3,
            _ => 0,
        };
        let colon = login + before.get(login..)?.find(':')?;
        Some((text.get(..colon)?, text.get(at..)?))
    };
    match split() {
        Some((user, rest)) if with.is_empty() => format!("{user}{rest}"),
        Some((user, rest)) => format!("{user}:{with}{rest}"),
        None => text.to_owned(),
    }
}

impl FromStr for ProxyAddr {
    type Err = UpstreamError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (scheme, rest) = s.trim().split_once("://").ok_or(UpstreamError::Scheme)?;
        let kind = match scheme.to_ascii_lowercase().as_str() {
            "http" => ProxyKind::Http,
            "socks5" | "socks5h" => ProxyKind::Socks5,
            "https" => return Err(UpstreamError::TlsProxy),
            _ => return Err(UpstreamError::Scheme),
        };
        let (login, at) = match rest.rsplit_once('@') {
            Some((login, at)) => (Some(login), at),
            None => (None, rest),
        };
        if login.is_some_and(|l| l.contains(':')) {
            return Err(UpstreamError::Password);
        }
        let user = match login {
            Some(l) => Some(
                percent_decoded(l)
                    .filter(|u| {
                        !u.is_empty()
                            && u.len() <= MAX_LOGIN
                            // `:` ends the name in HTTP's Basic login.
                            && !u.chars().any(|c| c.is_control() || c == ':')
                    })
                    .ok_or(UpstreamError::User)?,
            ),
            None => None,
        };
        let at = at.strip_suffix('/').unwrap_or(at);
        let (host, port) = super::parse_authority(at.as_bytes(), kind.default_port())
            .filter(|(_, port)| *port != 0)
            .ok_or(UpstreamError::Host)?;
        let host = NormHost::parse(&host)
            .map_err(|_| UpstreamError::Host)?
            .text();
        Ok(Self {
            kind,
            host,
            port,
            user,
        })
    }
}

/// What a setting or a rule says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Way {
    /// Connect to the target itself.
    #[default]
    Direct,
    /// Through this proxy.
    Proxy(Arc<ProxyAddr>),
    /// The value cannot be read: refuse, and say why.
    Unreadable(UpstreamError),
}

impl Way {
    /// Reads a setting: empty or `direct`, else a proxy address.
    pub fn read(s: &str) -> Self {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("direct") {
            return Self::Direct;
        }
        match s.parse() {
            Ok(p) => Self::Proxy(Arc::new(p)),
            Err(e) => Self::Unreadable(e),
        }
    }

    /// The proxy, if it is one.
    pub fn proxy(&self) -> Option<&Arc<ProxyAddr>> {
        match self {
            Self::Proxy(p) => Some(p),
            _ => None,
        }
    }
}

/// Which targets a rule is for, and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamRule {
    host: HostMatcher,
    ports: PortMatcher,
    scheme: Option<Scheme>,
    /// Where they go.
    pub way: Way,
}

impl UpstreamRule {
    /// A rule for every target that refuses: what an unreadable rule
    /// becomes, since nobody can tell which targets it was for.
    fn blocking(why: UpstreamError) -> Self {
        Self {
            host: HostMatcher::Any,
            ports: PortMatcher::Any,
            scheme: None,
            way: Way::Unreadable(why),
        }
    }

    fn is_for(&self, port: u16, scheme: Scheme) -> bool {
        self.ports.matches(port) && self.scheme.is_none_or(|s| s == scheme)
    }

    /// True for a rule that keeps targets at an address from going direct.
    pub fn guards_addresses(&self) -> bool {
        self.way != Way::Direct && matches!(self.host, HostMatcher::Ip(_) | HostMatcher::Cidr(_))
    }

    fn matches(&self, hosts: &[Option<NormHost>], port: u16, scheme: Scheme) -> bool {
        self.is_for(port, scheme)
            && (self.host.is_any()
                || hosts
                    .iter()
                    .flatten()
                    .any(|h| self.host.matches_or_alias(h)))
    }
}

impl FromStr for UpstreamRule {
    type Err = UpstreamError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let words: Vec<&str> = s.split_whitespace().collect();
        let (place, scheme, way) = match words.as_slice() {
            [place, way] => (*place, None, *way),
            [place, scheme, way] => (
                *place,
                Some(Scheme::from_bytes(scheme.as_bytes()).ok_or(UpstreamError::RuleForm)?),
                *way,
            ),
            _ => return Err(UpstreamError::RuleForm),
        };
        // `:` belongs to a regex and to an IPv6 address or block without
        // brackets.
        let (host, ports) = if place.starts_with("re:") {
            (place, "")
        } else if let Some(rest) = place.strip_prefix('[') {
            let (host, after) = rest.split_once(']').ok_or(UpstreamError::RuleForm)?;
            let ports = match after {
                "" => "",
                p => p.strip_prefix(':').ok_or(UpstreamError::RuleForm)?,
            };
            (host, ports)
        } else {
            match place.split_once(':') {
                Some((host, ports)) if !ports.contains(':') => (host, ports),
                _ => (place, ""),
            }
        };
        if host.is_empty() || (place.len() > host.len() && place.ends_with(':')) {
            return Err(UpstreamError::RuleForm);
        }
        let way = match Way::read(way) {
            Way::Unreadable(e) => return Err(e),
            way => way,
        };
        Ok(Self {
            host: host
                .parse()
                .map_err(|e: crate::scope::ScopeError| UpstreamError::RuleHost(e.to_string()))?,
            ports: ports.parse().map_err(|_| UpstreamError::RulePort)?,
            scheme,
            way,
        })
    }
}

/// The whole setting, read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpstreamConfig {
    /// For `http` targets.
    pub http: Way,
    /// For `https` targets.
    pub https: Way,
    /// Before those, the first match wins.
    pub rules: Vec<UpstreamRule>,
    /// Let the proxy resolve names whose address HEXE would have checked.
    pub allow_unchecked_names: bool,
    /// The configuration as a whole could not be read: refuse everything
    /// but loopback.
    pub blocked: bool,
}

impl UpstreamConfig {
    /// Reads the settings as written. Never fails: what cannot be read
    /// blocks what it would have decided.
    pub fn read(http: &str, https: &str, rules: &[String], allow_unchecked_names: bool) -> Self {
        let mut read: Vec<UpstreamRule> = rules
            .iter()
            .take(MAX_RULES)
            .map(|r| r.parse().unwrap_or_else(UpstreamRule::blocking))
            .collect();
        if rules.len() > MAX_RULES {
            read.push(UpstreamRule::blocking(UpstreamError::RuleForm));
        }
        Self {
            http: Way::read(http),
            https: Way::read(https),
            rules: read,
            allow_unchecked_names,
            blocked: false,
        }
    }

    /// Every proxy it names, each once.
    pub fn proxies(&self) -> Vec<Arc<ProxyAddr>> {
        let mut out: Vec<Arc<ProxyAddr>> = Vec::new();
        let ways = [&self.http, &self.https]
            .into_iter()
            .chain(self.rules.iter().map(|r| &r.way));
        for p in ways.filter_map(Way::proxy) {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// True if some target could go through a proxy, or be refused because
    /// of this setting.
    pub fn is_active(&self) -> bool {
        self.blocked
            || [&self.http, &self.https]
                .into_iter()
                .chain(self.rules.iter().map(|r| &r.way))
                .any(|w| *w != Way::Direct)
    }

    fn way(&self, target: &Target, also_known_as: Option<&str>) -> Way {
        let names = [
            Some(target.host.as_str()),
            target.sni_override.as_deref(),
            also_known_as,
        ];
        let mut hosts: Vec<Option<NormHost>> = names
            .into_iter()
            .flatten()
            .map(|h| NormHost::parse(h).ok())
            .collect();
        // A host no rule can be compared with could be one a rule was
        // written for.
        let comparable = matches!(hosts.first(), Some(Some(_)));
        let here = is_this_machine(&target.host);
        // `localhost` is a loopback address without asking anybody.
        if here && is_localhost_name(&target.host) {
            hosts.extend([
                Some(NormHost::Ip(Ipv4Addr::LOCALHOST.into())),
                Some(NormHost::Ip(Ipv6Addr::LOCALHOST.into())),
            ]);
        }
        let is_name = !here && matches!(hosts.first(), Some(Some(NormHost::Name(_))));
        // The first rule for an address that this name may lead to.
        let mut unsure = None;
        for (i, rule) in self.rules.iter().enumerate() {
            if rule.matches(&hosts, target.port, target.scheme) {
                return rule.way.clone();
            }
            if !comparable {
                return Way::Unreadable(UpstreamError::RuleHost(
                    "the target's host cannot be compared with it".into(),
                ));
            }
            if is_name
                && unsure.is_none()
                && rule.guards_addresses()
                && rule.is_for(target.port, target.scheme)
            {
                unsure = Some(i + 1);
            }
        }
        if here {
            return Way::Direct;
        }
        if self.blocked {
            return Way::Unreadable(UpstreamError::Scheme);
        }
        let way = match target.scheme {
            Scheme::Http => self.http.clone(),
            Scheme::Https => self.https.clone(),
        };
        match unsure {
            // A direct connection to an address the rule is for would not
            // be noticed, and a lookup to find out would tell the resolver.
            Some(n) if way == Way::Direct => Way::Unreadable(UpstreamError::AddressRule(n)),
            _ => way,
        }
    }
}

/// True for a target the global setting leaves alone: a loopback or
/// unspecified address, or a name under `localhost`.
fn is_this_machine(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(ip) => {
            let ip = ip.to_canonical();
            ip.is_loopback() || ip.is_unspecified()
        }
        Err(_) => is_localhost_name(host),
    }
}

/// What is known about a proxy's password.
#[derive(Debug, Clone)]
enum Password {
    /// Not read from the keychain yet.
    Loading,
    /// There is none (or it could not be read).
    Missing,
    /// This one, and what the proxy said to it.
    Known(Secret, Login),
}

impl Password {
    /// `password` in place of this one. The same one again keeps what the
    /// proxy said to it.
    fn replaced_by(&self, password: Option<Secret>) -> Self {
        match (password, self) {
            (None, _) => Self::Missing,
            (Some(new), Self::Known(old, login)) if new.expose() == old.expose() => {
                Self::Known(new, login.clone())
            }
            (Some(new), _) => Self::Known(new, Login::default()),
        }
    }
}

#[derive(Debug, Default)]
struct State {
    config: Arc<UpstreamConfig>,
    passwords: HashMap<Arc<ProxyAddr>, Password>,
    own: OwnListeners,
}

#[derive(Debug, Default)]
struct Shared {
    state: RwLock<State>,
    /// Counts changes, so a kept connection knows it is out of date.
    generation: AtomicU64,
    /// The last attempt to use a proxy failed.
    failing: AtomicBool,
}

/// The setting as every client of the engine sees it (cheap to clone).
/// Compared by identity.
#[derive(Clone, Default)]
pub struct Upstream(Arc<Shared>);

impl PartialEq for Upstream {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Upstream {}

impl fmt::Debug for Upstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upstream")
            .field("active", &self.is_active())
            .finish_non_exhaustive()
    }
}

/// The proxy one connection goes through, with its login.
#[derive(Clone)]
pub struct Hop {
    /// Where it is.
    pub addr: Arc<ProxyAddr>,
    password: Option<Password>,
    own: OwnListeners,
}

impl fmt::Debug for Hop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hop({})", self.addr.label())
    }
}

impl Hop {
    /// The error for a failure of this proxy.
    pub(crate) fn failed(&self, why: ProxyFailure) -> NetError {
        NetError::UpstreamProxy {
            proxy: self.addr.label(),
            why: Box::new(why),
            after_send: false,
        }
    }

    /// The error for a 407 to a request that was written without a tunnel.
    pub(crate) fn refused_after_send(&self, why: ProxyFailure) -> NetError {
        NetError::UpstreamProxy {
            proxy: self.addr.label(),
            why: Box::new(why),
            after_send: true,
        }
    }

    /// User name and password, if the proxy has a user name.
    pub(crate) fn login(&self) -> Result<Option<(&str, &str)>, ProxyFailure> {
        let Some(user) = self.addr.user.as_deref() else {
            return Ok(None);
        };
        let password = match &self.password {
            Some(Password::Known(s, _)) => s.expose(),
            Some(Password::Loading) => return Err(ProxyFailure::PasswordLoading),
            Some(Password::Missing) | None => return Err(ProxyFailure::NoPassword),
        };
        if password.len() > MAX_LOGIN || password.chars().any(char::is_control) {
            return Err(ProxyFailure::BadPassword);
        }
        Ok(Some((user, password)))
    }

    /// What is known about the login, if one is sent.
    fn known(&self) -> Option<&Login> {
        match &self.password {
            Some(Password::Known(_, login)) if self.addr.user.is_some() => Some(login),
            _ => None,
        }
    }

    /// Waits until the login may be sent; see [`Login::admit`]. The caller
    /// bounds the time.
    pub(crate) async fn admit(&self) -> Result<Option<Trial>, ProxyFailure> {
        self.login()?;
        match self.known() {
            Some(login) => login.admit().await,
            None => Ok(None),
        }
    }

    /// The proxy refused the login: nothing sends it again for now.
    pub(crate) fn refuse(&self) {
        if let Some(login) = self.known() {
            login.refuse();
        }
    }

    /// True if the proxy refused the login.
    pub(crate) fn is_refused(&self) -> bool {
        self.known().is_some_and(Login::is_refused)
    }

    /// True if no login is needed, or the proxy took it before.
    pub(crate) fn is_proven(&self) -> bool {
        self.addr.user.is_none() || self.known().is_some_and(Login::is_accepted)
    }

    /// True if dialling `addr` would reach one of HEXE's own listeners.
    pub(crate) fn is_own_listener(&self, addr: SocketAddr) -> bool {
        self.own.reached_by(addr)
    }
}

/// Why nothing got through a proxy. Holds no text the proxy sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProxyFailure {
    /// Its name does not resolve.
    #[error("its name could not be resolved")]
    Resolve,
    /// No connection to it.
    #[error("could not connect to it: {0}")]
    Connect(String),
    /// It is one of HEXE's own listeners.
    #[error("this is HEXE's own listener, so requests would go in a circle")]
    Loop,
    /// No answer in time.
    #[error("it did not answer in time")]
    Timeout,
    /// It closed or broke the connection.
    #[error("it closed the connection")]
    Closed,
    /// It answered something else than the protocol says.
    #[error("it does not answer like {0} proxy")]
    Protocol(&'static str),
    /// It wants a user name and password, and none is set.
    #[error("it wants a user name and password · set them in Settings › Upstream proxy")]
    LoginWanted,
    /// It did not take them.
    #[error(
        "it refused the user name or password · HEXE does not send them again until you change \
         them or test the proxy in Settings › Upstream proxy"
    )]
    LoginRefused,
    /// A user name without a password.
    #[error("no password is saved for its user · set it in Settings › Upstream proxy")]
    NoPassword,
    /// The keychain has not answered yet.
    #[error("its password is still being read from the keychain · try again")]
    PasswordLoading,
    /// The password cannot be sent.
    #[error("its password is too long or has control characters")]
    BadPassword,
    /// An HTTP proxy refused `CONNECT`.
    #[error("it refused the connection to the target with status {0}")]
    Status(u16),
    /// A SOCKS5 proxy could not or would not connect.
    #[error("no connection to the target: {0}")]
    Socks(&'static str),
    /// The target's name is too long for the protocol.
    #[error("the target's name cannot be sent to it")]
    TargetName,
}

impl ProxyFailure {
    /// True if the same request may get through a moment later. Not for a
    /// refused login: asking again can lock the account.
    pub fn may_pass(&self) -> bool {
        matches!(
            self,
            Self::Resolve | Self::Connect(_) | Self::Timeout | Self::Closed | Self::PasswordLoading
        )
    }

    /// True if the proxy refused the login (HTTP `407`, or the SOCKS5
    /// login): the next request would be refused too.
    pub fn is_login_refused(&self) -> bool {
        matches!(self, Self::LoginRefused | Self::LoginWanted)
    }
}

impl Upstream {
    /// A handle that starts with `config`. Passwords are
    /// [`loading`](Self::set_password) until they are set.
    pub fn new(config: UpstreamConfig) -> Self {
        let up = Self::default();
        up.set_config(config);
        up
    }

    fn read<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.0.state.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.state.write().unwrap_or_else(PoisonError::into_inner));
        self.0.generation.fetch_add(1, Ordering::Release);
    }

    /// Replaces the configuration; returns the proxies whose password has
    /// to be read now. An equal configuration changes nothing.
    pub fn set_config(&self, config: UpstreamConfig) -> Vec<Arc<ProxyAddr>> {
        if self.read(|s| *s.config == config) {
            return Vec::new();
        }
        let wanted: Vec<Arc<ProxyAddr>> = config
            .proxies()
            .into_iter()
            .filter(|p| p.user.is_some())
            .collect();
        let mut missing = Vec::new();
        self.change(|s| {
            s.passwords.retain(|p, _| wanted.contains(p));
            for p in wanted {
                if !s.passwords.contains_key(&p) {
                    s.passwords.insert(p.clone(), Password::Loading);
                    missing.push(p);
                }
            }
            s.config = Arc::new(config);
        });
        self.0.failing.store(false, Ordering::Relaxed);
        missing
    }

    /// The configuration now.
    pub fn config(&self) -> Arc<UpstreamConfig> {
        self.read(|s| s.config.clone())
    }

    /// Sets the password of `proxy` (`None`: there is none). Ignored for a
    /// proxy the configuration does not name any more.
    pub fn set_password(&self, proxy: &ProxyAddr, password: Option<Secret>) {
        self.change(|s| {
            if let Some(slot) = s
                .passwords
                .iter_mut()
                .find_map(|(p, slot)| (**p == *proxy).then_some(slot))
            {
                *slot = slot.replaced_by(password);
            }
        });
    }

    /// Lets a login that the proxy with this [label](ProxyAddr::label)
    /// refused be sent once more: the user asked for it.
    pub fn allow_login_again(&self, label: &str) {
        self.read(|s| {
            for (proxy, password) in &s.passwords {
                if let Password::Known(_, login) = password {
                    if proxy.label() == label {
                        login.allow_again();
                    }
                }
            }
        });
    }

    /// [`Self::set_password`] for what the keychain said: ignored when the
    /// user set one meanwhile.
    pub fn password_loaded(&self, proxy: &ProxyAddr, password: Option<Secret>) {
        self.change(|s| {
            if let Some(slot) = s
                .passwords
                .iter_mut()
                .find_map(|(p, slot)| (**p == *proxy).then_some(slot))
                .filter(|slot| matches!(slot, Password::Loading))
            {
                *slot = slot.replaced_by(password);
            }
        });
    }

    /// Each proxy with a user name, and whether its password is known
    /// (`None`: not read yet).
    pub fn passwords(&self) -> Vec<(Arc<ProxyAddr>, Option<bool>)> {
        self.read(|s| {
            s.config
                .proxies()
                .into_iter()
                .filter_map(|p| {
                    let state = match s.passwords.get(&p)? {
                        Password::Loading => None,
                        Password::Missing => Some(false),
                        Password::Known(..) => Some(true),
                    };
                    Some((p, state))
                })
                .collect()
        })
    }

    /// HEXE's own listeners: a proxy at one of them is refused.
    pub fn set_own_listeners(&self, addrs: Vec<SocketAddr>) {
        self.read(|s| s.own.set(addrs));
    }

    /// Adds a listener HEXE opened.
    pub fn add_own_listener(&self, addr: SocketAddr) {
        self.read(|s| s.own.add(addr));
    }

    /// Takes one out again: it does not listen any more, so another program
    /// may.
    pub fn remove_own_listener(&self, addr: SocketAddr) {
        self.read(|s| s.own.remove(addr));
    }

    /// True if some target could go through a proxy.
    pub fn is_active(&self) -> bool {
        self.read(|s| s.config.is_active())
    }

    /// True if the last attempt to use a proxy failed.
    pub fn is_failing(&self) -> bool {
        self.0.failing.load(Ordering::Relaxed)
    }

    /// Notes how using a proxy went.
    pub(crate) fn note(&self, ok: bool) {
        self.0.failing.store(!ok, Ordering::Relaxed);
    }

    /// Goes up with every change.
    pub(crate) fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::Acquire)
    }

    /// True if names whose address would be checked may go to the proxy.
    pub(crate) fn allows_unchecked_names(&self) -> bool {
        self.read(|s| s.config.allow_unchecked_names)
    }

    /// The proxy a connection to `target` goes through; `None` is direct.
    /// `also_known_as` is another name of the target that rules match (it
    /// is dialled by address, but the user knows it by name).
    pub fn route(
        &self,
        target: &Target,
        also_known_as: Option<&str>,
    ) -> Result<Option<Hop>, NetError> {
        self.read(|s| match s.config.way(target, also_known_as) {
            Way::Direct => Ok(None),
            Way::Proxy(addr) => Ok(Some(Hop {
                password: s.passwords.get(&addr).cloned(),
                own: s.own.clone(),
                addr,
            })),
            Way::Unreadable(_) if s.config.blocked => Err(NetError::Refused(
                "config.toml is missing, empty or did not load, and it may set an upstream proxy, \
                 so HEXE does not connect directly · fix the file, then reload"
                    .into(),
            )),
            Way::Unreadable(why @ UpstreamError::AddressRule(_)) => Err(NetError::Refused(
                format!("{}: upstream proxy: {why}", target.host),
            )),
            Way::Unreadable(why) => Err(NetError::Refused(format!(
                "the upstream proxy setting for this target cannot be read, so HEXE does not \
                 connect directly · {why}"
            ))),
        })
    }

    /// Connects to `proxy` and nothing else: SOCKS5 with greeting and
    /// login, an HTTP proxy only until it accepts the connection (it
    /// checks a login with the first request). A refused login may be tried
    /// once more after it. `Ok(true)`: a login was accepted.
    pub async fn test(&self, proxy: &ProxyAddr, timeout: Duration) -> Result<bool, NetError> {
        let hop = self.read(|s| Hop {
            addr: Arc::new(proxy.clone()),
            password: s
                .passwords
                .iter()
                .find_map(|(p, pw)| (**p == *proxy).then(|| pw.clone())),
            own: s.own.clone(),
        });
        if let Some(login) = hop.known() {
            login.allow_again();
        }
        let work = async {
            let mut tcp = wire::dial(&hop, None).await?;
            match hop.addr.kind {
                ProxyKind::Http => Ok(false),
                ProxyKind::Socks5 => {
                    let mut trial = hop.admit().await?;
                    wire::socks5_greet(&mut tcp, &hop, &mut trial).await
                }
            }
        };
        tokio::time::timeout(timeout, work)
            .await
            .unwrap_or(Err(ProxyFailure::Timeout))
            .map_err(|why| hop.failed(why))
    }
}

#[cfg(test)]
mod tests;
