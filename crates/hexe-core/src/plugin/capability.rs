//! Plugin capabilities (PC6, `docs/arch/plugin-contributions.md` §6.8): the
//! few things a plugin may do only after the user said yes.
//!
//! Everything a plugin could do before PC6 stays ungated. A capability is
//! **requested** in a directory plugin's `plugin.toml` (or, for a native
//! plugin, by [`Plugin::capabilities`](super::Plugin::capabilities)),
//! **granted** by the user in HEXE's consent dialog, and **checked** by the
//! registry when the plugin uses it ([`PluginRegistry::gate`]); a use
//! without a grant is refused with a reason, never a fault.
//!
//! [`PluginRegistry::gate`]: super::PluginRegistry::gate

use std::fmt;

/// Most `net:<host>` capabilities one plugin may request.
pub const MAX_NET_HOSTS: usize = 8;
/// Longest `net:` host name, in bytes.
pub const MAX_HOST_LEN: usize = 253;

/// One thing a plugin may do only with the user's grant.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Capability {
    /// `history.read`: query past exchanges beyond what its hooks saw.
    HistoryRead,
    /// `secrets`: read its own secret settings from the keychain.
    Secrets,
    /// `oracle.provider`: be chosen as the Oracle backend (PC7).
    OracleProvider,
    /// `net:<host>`: have HEXE send its requests to that exact host (PC7).
    Net(String),
    /// `send`: ask HEXE to send one request after HEXE's confirm (PC9).
    Send,
    /// `exec`: run as a program of its own (PC8).
    Exec,
}

/// Why a capability name was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapabilityError {
    /// A name outside the table (a typo must not silently mean "none").
    #[error("unknown capability \"{0}\"")]
    Unknown(String),
    /// A `net:` host with a wildcard, a scheme, a port, a path, upper
    /// case or any other character outside `[a-z0-9.-]`.
    #[error("net:{0} not allowed (exact names, no wildcard)")]
    BadHost(String),
}

impl Capability {
    /// Reads a capability as written in a manifest (`history.read`,
    /// `net:oast.acme.example`). Exact: no trimming, no case folding.
    pub fn parse(name: &str) -> Result<Self, CapabilityError> {
        Ok(match name {
            "history.read" => Self::HistoryRead,
            "secrets" => Self::Secrets,
            "oracle.provider" => Self::OracleProvider,
            "send" => Self::Send,
            "exec" => Self::Exec,
            other => match other.strip_prefix("net:") {
                Some(host) if valid_host(host) => Self::Net(host.to_owned()),
                Some(host) => return Err(CapabilityError::BadHost(host.to_owned())),
                None => return Err(CapabilityError::Unknown(other.to_owned())),
            },
        })
    }

    /// The name as a manifest writes it.
    pub fn name(&self) -> String {
        self.to_string()
    }

    /// True when this build of HEXE implements what the capability allows
    /// (`send` and `exec` are not built yet: listed, never granted).
    pub fn available(&self) -> bool {
        !matches!(self, Self::Send | Self::Exec)
    }

    /// The one plain sentence the consent dialog shows for it
    /// (`docs/ux/plugin-views.md` §13.4).
    pub fn sentence(&self) -> String {
        match self {
            Self::HistoryRead => {
                "read past exchanges from your history, beyond what its hooks saw".to_owned()
            }
            Self::Secrets => "read its own secret settings from the keychain".to_owned(),
            Self::OracleProvider => {
                "be your Oracle backend: it sees every payload and every interaction".to_owned()
            }
            Self::Net(host) => format!("have HEXE send requests to {host}"),
            Self::Send => "ask HEXE to send one request, after HEXE's own confirm".to_owned(),
            Self::Exec => "run as a program of its own".to_owned(),
        }
    }

    /// The short hint Extensions shows after the capability's row (§13.5).
    pub fn hint(&self) -> &'static str {
        match self {
            Self::HistoryRead => "reads past exchanges",
            Self::Secrets => "reads its own secrets",
            Self::OracleProvider => "sees every payload and interaction",
            Self::Net(_) => "HEXE sends requests there",
            Self::Send => "PC9 · not available yet",
            Self::Exec => "PC8 · not available yet",
        }
    }

    /// The design table's order (§6.8): what the dialog lists first.
    pub fn rank(&self) -> u8 {
        match self {
            Self::HistoryRead => 0,
            Self::Secrets => 1,
            Self::OracleProvider => 2,
            Self::Net(_) => 3,
            Self::Send => 4,
            Self::Exec => 5,
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HistoryRead => f.write_str("history.read"),
            Self::Secrets => f.write_str("secrets"),
            Self::OracleProvider => f.write_str("oracle.provider"),
            Self::Net(host) => write!(f, "net:{host}"),
            Self::Send => f.write_str("send"),
            Self::Exec => f.write_str("exec"),
        }
    }
}

/// True for a `net:` host: lower-case `[a-z0-9.-]`, 1 to
/// [`MAX_HOST_LEN`] bytes, labels of 1 to 63 bytes that neither start nor
/// end with `-`. No wildcard, scheme, port, path or hidden character can
/// pass, so a host on screen is always plain.
pub fn valid_host(host: &str) -> bool {
    (1..=MAX_HOST_LEN).contains(&host.len())
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// `caps` in the design table's order, `net:` hosts kept in the order
/// given (stable sort).
pub fn in_table_order(caps: &[Capability]) -> Vec<Capability> {
    let mut out = caps.to_vec();
    out.sort_by_key(Capability::rank);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back_as_written() {
        for name in [
            "history.read",
            "secrets",
            "oracle.provider",
            "net:oast.acme.example",
            "send",
            "exec",
        ] {
            let cap = Capability::parse(name).unwrap();
            assert_eq!(cap.to_string(), name);
        }
    }

    #[test]
    fn a_typo_or_a_loose_host_is_refused_with_the_exact_reason() {
        assert_eq!(
            Capability::parse("history").unwrap_err().to_string(),
            "unknown capability \"history\""
        );
        assert_eq!(
            Capability::parse("Secrets").unwrap_err().to_string(),
            "unknown capability \"Secrets\""
        );
        for host in [
            "*.x",
            "a b",
            "https://x",
            "x:443",
            "x/y",
            "X.com",
            "",
            "a..b",
            "-a.b",
            "a\u{200b}b",
        ] {
            assert_eq!(
                Capability::parse(&format!("net:{host}")).unwrap_err(),
                CapabilityError::BadHost(host.to_owned()),
                "{host:?}"
            );
        }
        assert!(valid_host(&"a.".repeat(126)[..251]));
        assert!(!valid_host(&"a".repeat(64)));
    }

    #[test]
    fn send_and_exec_are_not_available_yet() {
        assert!(!Capability::Send.available());
        assert!(!Capability::Exec.available());
        assert!(Capability::Secrets.available());
    }

    #[test]
    fn table_order_keeps_hosts_in_manifest_order() {
        let caps = vec![
            Capability::Net("b.example".into()),
            Capability::OracleProvider,
            Capability::Net("a.example".into()),
            Capability::HistoryRead,
        ];
        assert_eq!(
            in_table_order(&caps),
            vec![
                Capability::HistoryRead,
                Capability::OracleProvider,
                Capability::Net("b.example".into()),
                Capability::Net("a.example".into()),
            ]
        );
    }
}
