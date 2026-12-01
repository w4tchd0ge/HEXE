//! What the project keeps about a credential: a [`CredentialRef`] (id,
//! label, kind, user name, domain, key file, host hints), never the
//! secret.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::secret::{Secret, MAX_SECRET};
use crate::assets::Host;

/// Longest label (characters).
pub const MAX_LABEL: usize = 64;
/// Longest user name or domain (bytes).
pub const MAX_NAME: usize = 256;
/// Most host hints per credential.
pub const MAX_HOSTS: usize = 32;
/// Longest host hint (bytes).
pub const MAX_HOST: usize = 253;
/// Longest key file path (bytes).
pub const MAX_PATH: usize = 4096;

/// A credential's id: 128 random bits, written as 32 lowercase hex
/// digits. Stable across edits; the keychain entry is keyed by it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CredentialId([u8; 16]);

impl CredentialId {
    /// A fresh random id.
    pub fn random() -> Result<Self, CredError> {
        use ring::rand::SecureRandom as _;
        let mut b = [0u8; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut b)
            .map_err(|_| CredError::Invalid("no system randomness for a new id".into()))?;
        Ok(Self(b))
    }

    /// From sixteen bytes (tests).
    pub fn from_bytes(b: [u8; 16]) -> Self {
        Self(b)
    }
}

impl fmt::Display for CredentialId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for CredentialId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CredentialId({self})")
    }
}

impl FromStr for CredentialId {
    type Err = CredError;
    fn from_str(s: &str) -> Result<Self, CredError> {
        let bad = || CredError::Invalid("malformed credential id".into());
        if s.len() != 32 {
            return Err(bad());
        }
        let mut out = [0u8; 16];
        for (i, slot) in out.iter_mut().enumerate() {
            let pair = s.get(i * 2..i * 2 + 2).ok_or_else(bad)?;
            if !pair.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(bad());
            }
            *slot = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
        }
        Ok(Self(out))
    }
}

impl Serialize for CredentialId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CredentialId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// What kind of secret a credential holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CredKind {
    /// A password.
    Password,
    /// An NTLM hash (`NT` or `LM:NT`, hex), for pass-the-hash tools.
    NtlmHash,
    /// An API or bearer token.
    Token,
    /// A private key file (the path is kept in the project; the secret is
    /// its passphrase, which may be empty).
    KeyFile,
}

impl CredKind {
    /// Every kind, in the order the form cycles through them.
    pub const ALL: [CredKind; 4] = [Self::Password, Self::NtlmHash, Self::Token, Self::KeyFile];

    /// Name as stored.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::NtlmHash => "ntlm-hash",
            Self::Token => "token",
            Self::KeyFile => "key-file",
        }
    }

    /// Name as shown.
    pub fn title(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::NtlmHash => "NTLM hash",
            Self::Token => "Token",
            Self::KeyFile => "Key file",
        }
    }

    /// What the secret field is called for this kind.
    pub fn secret_title(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::NtlmHash => "Hash",
            Self::Token => "Token",
            Self::KeyFile => "Passphrase",
        }
    }

    /// The next kind (the form's cycle).
    pub fn next(self) -> Self {
        match self {
            Self::Password => Self::NtlmHash,
            Self::NtlmHash => Self::Token,
            Self::Token => Self::KeyFile,
            Self::KeyFile => Self::Password,
        }
    }

    /// Whether a secret must be given (a key file's passphrase may be
    /// empty).
    pub fn secret_required(self) -> bool {
        self != Self::KeyFile
    }
}

/// Why a credential operation failed. Never carries a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CredError {
    /// The keychain cannot be used (headless, no Secret Service, …).
    #[error("keychain unavailable: {0}")]
    Unavailable(String),
    /// The keychain is locked and was not unlocked (prompt dismissed).
    #[error("keychain locked: {0}")]
    Locked(String),
    /// The keychain has no secret for this credential.
    #[error("the keychain has no secret for this credential")]
    Missing,
    /// The keychain call failed.
    #[error("keychain: {0}")]
    Backend(String),
    /// A field is invalid (the message names it).
    #[error("{0}")]
    Invalid(String),
    /// No credential with that id.
    #[error("no such credential")]
    NotFound,
    /// The project's credential list could not be read or written.
    #[error("credential list: {0}")]
    Store(String),
}

/// A credential as the project keeps it: a reference to a keychain
/// entry, never the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRef {
    /// Its id.
    pub id: CredentialId,
    /// What the user calls it (shown as `«cred:<label>»` wherever the
    /// secret would be).
    pub label: String,
    /// Kind of secret.
    pub kind: CredKind,
    /// User name (`{creds.user}`), may be empty.
    #[serde(default)]
    pub username: String,
    /// Domain or realm (`{creds.domain}`), may be empty.
    #[serde(default)]
    pub domain: String,
    /// The key file of a [`CredKind::KeyFile`] credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    /// Hosts it is meant for (IPs, names, `*.suffix`): the run dialog
    /// lists matching credentials first. A hint, not a restriction.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Whether the keychain holds a secret for it.
    #[serde(default = "yes")]
    pub has_secret: bool,
    /// When it was added (RFC 3339).
    #[serde(default)]
    pub created: String,
    /// When it was last edited (RFC 3339).
    #[serde(default)]
    pub updated: String,
}

fn yes() -> bool {
    true
}

impl CredentialRef {
    /// `user`, `DOMAIN\user` or `—`, for lists.
    pub fn who(&self) -> String {
        match (self.domain.is_empty(), self.username.is_empty()) {
            (_, true) if self.domain.is_empty() => "—".to_owned(),
            (true, _) => self.username.clone(),
            (false, _) => format!("{}\\{}", self.domain, self.username),
        }
    }

    /// Whether one of its host hints names `host` (an address, a name,
    /// or `*.suffix` of a name; ASCII case-insensitive).
    pub fn matches_host(&self, host: &Host) -> bool {
        let addrs: Vec<String> = host.addresses.iter().map(ToString::to_string).collect();
        let names: Vec<String> = host
            .hostnames
            .iter()
            .map(|h| h.name.to_ascii_lowercase())
            .collect();
        self.hosts.iter().any(|hint| {
            let hint = hint.to_ascii_lowercase();
            if let Some(suffix) = hint.strip_prefix("*.") {
                names
                    .iter()
                    .any(|n| n.len() > suffix.len() && n.ends_with(&format!(".{suffix}")))
            } else {
                addrs.contains(&hint) || names.contains(&hint)
            }
        })
    }

    /// The reference as Coven may carry it (CO3/CO5), only when the user
    /// explicitly includes credentials: id, label, kind, user, domain and
    /// host hints. Never a secret (there is none here to begin with), and
    /// not the local key file path.
    pub fn coven_reference(&self) -> CovenCredentialRef {
        CovenCredentialRef {
            id: self.id,
            label: self.label.clone(),
            kind: self.kind,
            username: self.username.clone(),
            domain: self.domain.clone(),
            hosts: self.hosts.clone(),
        }
    }
}

/// What Coven may sync of a credential, and only on explicit inclusion
/// (see [`crate::creds`], "Coven").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CovenCredentialRef {
    /// Its id.
    pub id: CredentialId,
    /// Label.
    pub label: String,
    /// Kind.
    pub kind: CredKind,
    /// User name.
    pub username: String,
    /// Domain.
    pub domain: String,
    /// Host hints.
    pub hosts: Vec<String>,
}

/// The fields of a credential the user typed in the add/edit form.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CredentialDraft {
    /// Label.
    pub label: String,
    /// Kind (`None` is never valid; the form always has one).
    pub kind: Option<CredKind>,
    /// User name.
    pub username: String,
    /// Domain.
    pub domain: String,
    /// Key file path (key file credentials).
    pub key_file: String,
    /// Host hints, separated by commas or spaces.
    pub hosts: String,
}

/// Checks an argument-bound name (user name, domain): no control
/// characters, whitespace at either end, braces (template markers) or a
/// leading `-` (it would read as an option).
fn check_name(what: &str, v: &str) -> Result<(), CredError> {
    let bad = |why: &str| Err(CredError::Invalid(format!("{what} {why}")));
    if v.len() > MAX_NAME {
        return bad(&format!("is longer than {MAX_NAME} bytes"));
    }
    if v.chars().any(char::is_control) {
        return bad("contains control characters");
    }
    if v.trim() != v {
        return bad("starts or ends with a space");
    }
    if v.starts_with('-') {
        return bad("must not start with '-'");
    }
    if v.contains(['{', '}']) {
        return bad("must not contain braces");
    }
    Ok(())
}

impl CredentialDraft {
    /// From an existing reference (the edit form).
    pub fn of(r: &CredentialRef) -> Self {
        Self {
            label: r.label.clone(),
            kind: Some(r.kind),
            username: r.username.clone(),
            domain: r.domain.clone(),
            key_file: r.key_file.clone().unwrap_or_default(),
            hosts: r.hosts.join(", "),
        }
    }

    /// The host hints, split and trimmed.
    pub fn host_list(&self) -> Vec<String> {
        self.hosts
            .split([',', ' '])
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Checks every field and, for a new secret, the secret too.
    /// `secret` is `None` when an edit keeps the stored one.
    pub fn validate(&self, secret: Option<&Secret>) -> Result<CredKind, CredError> {
        let kind = self
            .kind
            .ok_or_else(|| CredError::Invalid("pick a kind".into()))?;
        let label = self.label.trim();
        if label.is_empty() {
            return Err(CredError::Invalid("label is empty".into()));
        }
        if label.chars().count() > MAX_LABEL {
            return Err(CredError::Invalid(format!(
                "label is longer than {MAX_LABEL} characters"
            )));
        }
        if label
            .chars()
            .any(|c| c.is_control() || c == '«' || c == '»')
        {
            return Err(CredError::Invalid(
                "label contains control characters or « »".into(),
            ));
        }
        check_name("user name", &self.username)?;
        check_name("domain", &self.domain)?;
        let hosts = self.host_list();
        if hosts.len() > MAX_HOSTS {
            return Err(CredError::Invalid(format!(
                "at most {MAX_HOSTS} host hints"
            )));
        }
        for h in &hosts {
            if h.len() > MAX_HOST || h.chars().any(|c| c.is_control() || !c.is_ascii()) {
                return Err(CredError::Invalid(format!(
                    "host hint \"{}\" is not a host",
                    crate::assets::validate::preview(h, 40)
                )));
            }
        }
        if kind == CredKind::KeyFile {
            let p = self.key_file.trim();
            if p.is_empty() {
                return Err(CredError::Invalid("key file path is empty".into()));
            }
            if p.len() > MAX_PATH || p.chars().any(char::is_control) {
                return Err(CredError::Invalid("key file path is not usable".into()));
            }
            if !std::path::Path::new(p).is_absolute() {
                return Err(CredError::Invalid("key file path must be absolute".into()));
            }
            check_name("key file path", p)?;
        }
        if let Some(s) = secret {
            if s.is_empty() && kind.secret_required() {
                return Err(CredError::Invalid(format!(
                    "{} is empty",
                    kind.secret_title().to_ascii_lowercase()
                )));
            }
            if s.len() > MAX_SECRET {
                return Err(CredError::Invalid(format!(
                    "{} is longer than {MAX_SECRET} bytes",
                    kind.secret_title().to_ascii_lowercase()
                )));
            }
            if s.expose().contains('\0') {
                return Err(CredError::Invalid(format!(
                    "{} contains a NUL byte",
                    kind.secret_title().to_ascii_lowercase()
                )));
            }
            // Output is scrubbed line by line: a secret spanning lines
            // could only be scrubbed piecewise.
            if s.expose().contains(['\n', '\r']) {
                return Err(CredError::Invalid(format!(
                    "{} contains a line break",
                    kind.secret_title().to_ascii_lowercase()
                )));
            }
            if kind == CredKind::NtlmHash && !valid_ntlm(s.expose()) {
                return Err(CredError::Invalid(
                    "hash must be 32 hex digits (NT) or LM:NT".into(),
                ));
            }
        }
        Ok(kind)
    }
}

/// `NT` or `LM:NT`, each 32 hex digits.
fn valid_ntlm(s: &str) -> bool {
    let hex32 = |p: &str| p.len() == 32 && p.bytes().all(|b| b.is_ascii_hexdigit());
    match s.split_once(':') {
        Some((lm, nt)) => hex32(lm) && hex32(nt),
        None => hex32(s),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn draft() -> CredentialDraft {
        CredentialDraft {
            label: "lab admin".into(),
            kind: Some(CredKind::Password),
            username: "admin".into(),
            domain: "CORP".into(),
            key_file: String::new(),
            hosts: "192.0.2.10, *.corp.test".into(),
        }
    }

    #[test]
    fn ids_round_trip_and_refuse_garbage() {
        let id = CredentialId::random().unwrap();
        assert_eq!(id.to_string().parse::<CredentialId>().unwrap(), id);
        for bad in ["", "xyz", &"A".repeat(32), &"0".repeat(31)] {
            assert!(bad.parse::<CredentialId>().is_err(), "{bad}");
        }
    }

    #[test]
    fn drafts_validate_every_field() {
        let ok = Secret::new("pw");
        assert_eq!(draft().validate(Some(&ok)), Ok(CredKind::Password));
        assert_eq!(draft().host_list(), ["192.0.2.10", "*.corp.test"]);
        type Edit = Box<dyn Fn(&mut CredentialDraft)>;
        let cases: Vec<(Edit, &str)> = vec![
            (Box::new(|d| d.label = " ".into()), "label is empty"),
            (Box::new(|d| d.label = "a\x1bb".into()), "control"),
            (Box::new(|d| d.label = "x«y".into()), "« »"),
            (Box::new(|d| d.username = "-oX".into()), "start with '-'"),
            (
                Box::new(|d| d.username = "{creds.password}".into()),
                "braces",
            ),
            (Box::new(|d| d.domain = "a\nb".into()), "control"),
            (Box::new(|d| d.hosts = "ü.test".into()), "not a host"),
            (Box::new(|d| d.kind = None), "pick a kind"),
            (
                Box::new(|d| d.kind = Some(CredKind::KeyFile)),
                "key file path is empty",
            ),
            (
                Box::new(|d| {
                    d.kind = Some(CredKind::KeyFile);
                    d.key_file = "rel/id_rsa".into();
                }),
                "absolute",
            ),
        ];
        for (edit, want) in cases {
            let mut d = draft();
            edit(&mut d);
            let e = d.validate(Some(&ok)).unwrap_err().to_string();
            assert!(e.contains(want), "{e} / {want}");
        }
        assert!(draft().validate(Some(&Secret::new(""))).is_err());
        assert!(draft().validate(Some(&Secret::new("a\0b"))).is_err());
        // QA S6: output is scrubbed per line; no secret may span lines.
        for s in ["line1\nline2", "a\rb", "trailing\n"] {
            let e = draft().validate(Some(&Secret::new(s))).unwrap_err();
            assert!(e.to_string().contains("line break"), "{e}");
        }
        assert!(draft().validate(None).is_ok());
        let mut key = draft();
        key.kind = Some(CredKind::KeyFile);
        key.key_file = "/home/u/.ssh/id_ed25519".into();
        assert!(key.validate(Some(&Secret::new(""))).is_ok());
        let mut h = draft();
        h.kind = Some(CredKind::NtlmHash);
        assert!(h.validate(Some(&Secret::new("nothex"))).is_err());
        assert!(h
            .validate(Some(&Secret::new("8846f7eaee8fb117ad06bdd830b7586c")))
            .is_ok());
        assert!(h
            .validate(Some(&Secret::new(format!(
                "{}:{}",
                "a".repeat(32),
                "B".repeat(32)
            ))))
            .is_ok());
    }

    #[test]
    fn host_hints_match_addresses_names_and_suffixes() {
        use crate::assets::{HostId, Hostname, HostnameSource};
        let r = CredentialRef {
            id: CredentialId::from_bytes([1; 16]),
            label: "x".into(),
            kind: CredKind::Password,
            username: "u".into(),
            domain: String::new(),
            key_file: None,
            hosts: vec!["192.0.2.10".into(), "*.Corp.test".into()],
            has_secret: true,
            created: String::new(),
            updated: String::new(),
        };
        let mut h = Host {
            id: HostId(1),
            addresses: vec!["192.0.2.11".parse().unwrap()],
            mac: None,
            hostnames: Vec::new(),
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".into(),
            scripts: Vec::new(),
            first_seen: std::time::SystemTime::UNIX_EPOCH,
            last_seen: std::time::SystemTime::UNIX_EPOCH,
            last_import: None,
            notes: String::new(),
        };
        assert!(!r.matches_host(&h));
        h.hostnames.push(Hostname {
            name: "DC1.corp.test".into(),
            source: HostnameSource::Scan,
            validated: true,
        });
        assert!(r.matches_host(&h));
        h.hostnames.clear();
        h.addresses = vec!["192.0.2.10".parse().unwrap()];
        assert!(r.matches_host(&h));
        assert_eq!(r.who(), "u");
        let coven = serde_json::to_string(&r.coven_reference()).unwrap();
        assert!(
            !coven.contains("has_secret") && !coven.contains("key_file"),
            "{coven}"
        );
    }
}
