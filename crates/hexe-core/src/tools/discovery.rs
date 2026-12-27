//! Engine-level results produced by tool adapters.
//!
//! Discoveries are tool-agnostic; routing them into Target/Sitemap/Scope is the
//! job of those subsystems (G1/B6), which consume this type.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// One thing a tool discovered about the target surface.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Discovery {
    /// A live host, by name and/or address.
    Host {
        /// DNS name, if known.
        name: Option<String>,
        /// IP address, if known.
        ip: Option<IpAddr>,
    },
    /// A discovered subdomain.
    Subdomain {
        /// Fully qualified name.
        name: String,
        /// Passive source that reported it (e.g. `crtsh`), if known.
        source: Option<String>,
    },
    /// An open port on a host.
    OpenPort {
        /// Host address or name the port belongs to.
        host: String,
        /// Port number.
        port: u16,
        /// Transport protocol (`tcp`, `udp`, `sctp`).
        proto: String,
        /// Service name guess (e.g. `http`).
        service: Option<String>,
        /// Product banner (e.g. `nginx`).
        product: Option<String>,
        /// Product version.
        version: Option<String>,
        /// `ssl` when nmap saw the service inside TLS (L1; absent in
        /// results stored before it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tunnel: Option<String>,
    },
    /// A URL that responded (e.g. from content discovery).
    Url {
        /// Full URL.
        url: String,
        /// HTTP status code.
        status: Option<u16>,
        /// Response body length in bytes.
        length: Option<u64>,
        /// Word count of the response body.
        words: Option<u64>,
        /// Line count of the response body.
        lines: Option<u64>,
        /// `Content-Type` header value.
        content_type: Option<String>,
        /// Redirect location, if any.
        redirect: Option<String>,
    },
    /// A TLS scan of one endpoint (sslscan, S5).
    Tls(Box<crate::assets::TlsResult>),
    /// What nxc reported about one SMB endpoint (S7).
    Smb(Box<crate::assets::SmbResult>),
    /// One directory's listing on a remote tree (an SMB share's folder,
    /// `MAP-SRC`): merged into the remote tree store.
    RemoteListing(Box<crate::rtree::Filed>),
    /// The roots a tool listed on one service (NFS exports, the FTP root;
    /// `MAP-SRC2`): filed as roots of the remote tree.
    RemoteRoots(Box<crate::rtree::FiledRoots>),
    /// One file downloaded from a remote tree into the project's evidence
    /// folder (`MAP-SRC`).
    Download(Box<crate::rtree::Downloaded>),
    /// Entries of the tool's report that were dropped (L4, QA-176): kept
    /// with the results so a count can say what is missing.
    Dropped {
        /// What was dropped (`ffuf hits`).
        what: String,
        /// How many (`0` when only the fact is known, e.g. a cap).
        count: u64,
        /// Why (`malformed or not a valid URL`, `over the cap`).
        reason: DropReason,
    },
    /// Free-form note for output that has no richer shape.
    Note {
        /// The note text.
        text: String,
    },
}

/// Why [`Discovery::Dropped`] entries were dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DropReason {
    /// Malformed, or a URL that failed validation.
    Invalid,
    /// Over the tool's cap of kept entries.
    Capped,
}

impl DropReason {
    /// Plain words for the UI.
    pub fn text(self) -> &'static str {
        match self {
            Self::Invalid => "malformed or not a valid URL",
            Self::Capped => "over the cap",
        }
    }
}

/// Most results kept from one run of a tool that prints one per line
/// (subfinder, `[tools.<id>]`), the same as ffuf's cap. The job keeps its
/// raw output, so what is left out can still be read there.
pub const MAX_LINE_RESULTS: usize = 10_000;

impl Discovery {
    /// How many output lines were left out over [`MAX_LINE_RESULTS`];
    /// `None` when there were none.
    pub(crate) fn lines_over_cap(count: usize) -> Option<Self> {
        (count > 0).then(|| Self::Dropped {
            what: "lines".to_owned(),
            count: count as u64,
            reason: DropReason::Capped,
        })
    }

    /// Whether this is a result rather than a [`Self::Dropped`] count.
    pub fn is_result(&self) -> bool {
        !matches!(self, Self::Dropped { .. })
    }

    /// A [`Discovery::Url`] with only the URL known.
    pub fn bare_url(url: impl Into<String>) -> Self {
        Self::Url {
            url: url.into(),
            status: None,
            length: None,
            words: None,
            lines: None,
            content_type: None,
            redirect: None,
        }
    }

    /// A [`Discovery::Host`] from a string that may be a name or an IP.
    pub fn host_from(text: &str) -> Self {
        match text.parse::<IpAddr>() {
            Ok(ip) => Self::Host {
                name: None,
                ip: Some(ip),
            },
            Err(_) => Self::Host {
                name: Some(text.to_owned()),
                ip: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_from_distinguishes_ip_and_name() {
        assert_eq!(
            Discovery::host_from("10.0.0.1"),
            Discovery::Host {
                name: None,
                ip: Some(IpAddr::from([10, 0, 0, 1]))
            }
        );
        assert_eq!(
            Discovery::host_from("a.example"),
            Discovery::Host {
                name: Some("a.example".into()),
                ip: None
            }
        );
    }

    /// L1: results stored before `tunnel` existed still load.
    #[test]
    fn open_port_without_tunnel_still_loads() {
        let old = r#"{"kind":"open_port","host":"h","port":443,"proto":"tcp","service":"http","product":null,"version":null}"#;
        let d: Discovery = serde_json::from_str(old).unwrap();
        assert!(matches!(d, Discovery::OpenPort { tunnel: None, .. }));
    }

    #[test]
    fn serializes_with_kind_tag() {
        let json = serde_json::to_string(&Discovery::Note { text: "x".into() }).unwrap_or_default();
        assert_eq!(json, r#"{"kind":"note","text":"x"}"#);
    }

    /// MAP-SRC: a listing and a download survive the stored JSON (their
    /// own fields must not collide with the `kind` tag).
    #[test]
    fn remote_listing_and_download_round_trip() {
        use crate::rtree::{Downloaded, Entry, EntryKind, Filed, Listing, RootKind};
        let listing = Discovery::RemoteListing(Box::new(Filed {
            host: "127.0.0.3".into(),
            port: 445,
            tree: RootKind::SmbShare,
            root: "Finance$".into(),
            listing: Listing {
                dir: vec!["Backups".into()],
                tool: "nxc --dir".into(),
                entries: vec![Entry {
                    name: "a \"quoted\".bak".into(),
                    kind: EntryKind::File,
                    size: Some(u64::MAX),
                    mtime: Some(-1),
                }],
                ..Listing::default()
            },
        }));
        let download = Discovery::Download(Box::new(Downloaded {
            host: "127.0.0.3".into(),
            port: 445,
            tree: RootKind::SmbShare,
            root: "Finance$".into(),
            path: vec!["a".into()],
            identity: None,
            sha256: "00".repeat(32),
            len: 1,
            file: "h/s/a".into(),
        }));
        for d in [listing, download] {
            let json = serde_json::to_string(&d).unwrap();
            let back: Discovery = serde_json::from_str(&json).unwrap();
            assert_eq!(back, d, "{json}");
        }
    }

    #[test]
    fn tls_round_trips() {
        let d = Discovery::Tls(Box::new(crate::assets::TlsResult {
            host: "192.0.2.1".into(),
            port: Some(443),
            ..Default::default()
        }));
        let json = serde_json::to_string(&d).unwrap_or_default();
        assert!(
            json.starts_with(r#"{"kind":"tls","host":"192.0.2.1""#),
            "{json}"
        );
        let back: Discovery = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
    }
}
