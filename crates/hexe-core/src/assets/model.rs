//! The asset model: hosts, their names and services, imports and the
//! per-import observations. Every string that came from a scan is
//! untrusted (render it escaped; validate before use as an argument).

use std::fmt;
use std::net::IpAddr;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// Row id of a [`Host`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostId(pub i64);

/// Row id of a [`Service`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServiceId(pub i64);

/// Row id of an [`ImportRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImportId(pub i64);

/// Where a hostname came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostnameSource {
    /// Reverse DNS (attacker-chosen: the target owns its PTR record).
    Ptr,
    /// Given by the tester (nmap `type="user"`).
    User,
    /// Reported by a scan without a type (grepable output, other types).
    Scan,
    /// Read from a TLS certificate.
    Cert,
    /// The host of URLs an ffuf report listed, added by the tester as a
    /// service ("Add as service", L8).
    Import,
    /// Found by a finished job and filed into the Map (playtest F4): a
    /// subfinder name, or the host of a Jobs-form ffuf run's own target.
    Job,
}

impl HostnameSource {
    /// Stable name for storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ptr => "ptr",
            Self::User => "user",
            Self::Scan => "scan",
            Self::Cert => "cert",
            Self::Import => "import",
            Self::Job => "job",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ptr" => Self::Ptr,
            "user" => Self::User,
            "scan" => Self::Scan,
            "cert" => Self::Cert,
            "import" => Self::Import,
            "job" => Self::Job,
            _ => return None,
        })
    }

    /// From nmap's `<hostname type>`.
    pub fn from_nmap(kind: Option<&str>) -> Self {
        match kind {
            Some(k) if k.eq_ignore_ascii_case("ptr") => Self::Ptr,
            Some(k) if k.eq_ignore_ascii_case("user") => Self::User,
            _ => Self::Scan,
        }
    }
}

/// A name of a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hostname {
    /// Lower-cased when [`Self::validated`], else exactly as reported.
    pub name: String,
    /// Where it came from.
    pub source: HostnameSource,
    /// Whether it passed [`super::validate::hostname`]; only validated
    /// names may ever reach an argument list or key a host.
    pub validated: bool,
}

/// A scanned host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// Its id.
    pub id: HostId,
    /// IP addresses (the first keys the host).
    pub addresses: Vec<IpAddr>,
    /// MAC address, if a scan saw one.
    pub mac: Option<String>,
    /// Names, by source.
    pub hostnames: Vec<Hostname>,
    /// Best OS guess.
    pub os: Option<String>,
    /// Its accuracy in percent.
    pub os_accuracy: Option<u8>,
    /// CPEs of the OS guess.
    pub os_cpe: Vec<String>,
    /// `up`, `down`, … as last reported.
    pub state: String,
    /// Host script results of the last scan that had any.
    pub scripts: Vec<ScriptOutput>,
    /// Earliest scan that saw it.
    pub first_seen: SystemTime,
    /// Latest scan that saw it.
    pub last_seen: SystemTime,
    /// The last import that listed it.
    pub last_import: Option<ImportId>,
    /// Tester notes.
    pub notes: String,
}

impl Host {
    /// The address or validated name a user would call it by.
    pub fn label(&self) -> String {
        match self.addresses.first() {
            Some(ip) => ip.to_string(),
            None => self
                .hostnames
                .iter()
                .find(|h| h.validated)
                .map(|h| h.name.clone())
                .unwrap_or_default(),
        }
    }
}

/// Transport protocol of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Proto {
    /// TCP.
    Tcp,
    /// UDP.
    Udp,
    /// SCTP.
    Sctp,
}

impl Proto {
    /// Stable lower-case name (nmap's).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
            Self::Sctp => "sctp",
        }
    }

    /// Inverse of [`Self::as_str`] (ASCII case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "tcp" => Self::Tcp,
            "udp" => Self::Udp,
            "sctp" => Self::Sctp,
            _ => return None,
        })
    }
}

impl fmt::Display for Proto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A tunnel a service runs inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tunnel {
    /// TLS/SSL (nmap `tunnel="ssl"`).
    Ssl,
}

impl Tunnel {
    /// Stable name.
    pub fn as_str(self) -> &'static str {
        "ssl"
    }

    /// From nmap's `tunnel` attribute.
    pub fn parse(s: &str) -> Option<Self> {
        s.eq_ignore_ascii_case("ssl").then_some(Self::Ssl)
    }
}

/// One NSE script result (untrusted text, capped at
/// [`crate::tools::MAX_SCRIPT_OUTPUT`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptOutput {
    /// Script id.
    pub id: String,
    /// Output text.
    pub output: String,
    /// Whether the output was cut at the cap.
    #[serde(default)]
    pub truncated: bool,
}

/// A port on a host, keyed by `(host, proto, port)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// Its id.
    pub id: ServiceId,
    /// Its host.
    pub host_id: HostId,
    /// Transport.
    pub proto: Proto,
    /// Port number.
    pub port: u16,
    /// `open`, `closed`, `filtered`, … as last reported.
    pub state: String,
    /// nmap service name (`http`).
    pub name: Option<String>,
    /// Product banner.
    pub product: Option<String>,
    /// Product version.
    pub version: Option<String>,
    /// Extra information.
    pub extrainfo: Option<String>,
    /// OS type guessed from the service.
    pub ostype: Option<String>,
    /// TLS tunnel, if any.
    pub tunnel: Option<Tunnel>,
    /// CPE names.
    pub cpe: Vec<String>,
    /// Script results of the last scan that had any.
    pub scripts: Vec<ScriptOutput>,
    /// Earliest scan that saw it.
    pub first_seen: SystemTime,
    /// Latest scan that saw it.
    pub last_seen: SystemTime,
    /// The last import that listed it.
    pub last_import: Option<ImportId>,
    /// `false` when the host's latest import did not list this port
    /// ("not seen in last import"); services are never deleted.
    pub seen_in_last_import: bool,
    /// Where a service that no scan reported came from (`ffuf import`:
    /// added from an ffuf report's URLs, L8); `None` for scanned ones.
    pub source: Option<String>,
}

/// Format of an imported file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportFormat {
    /// nmap `-oX`.
    NmapXml,
    /// nmap `-oG` (grepable).
    Gnmap,
    /// ffuf `-of json` (L8): hits filed under services by origin.
    FfufJson,
    /// An OpenAPI or Swagger description (OPENAPI): its paths as
    /// discovered URLs.
    OpenApi,
}

impl ImportFormat {
    /// Stable name for storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NmapXml => "nmap-xml",
            Self::Gnmap => "gnmap",
            Self::FfufJson => "ffuf-json",
            Self::OpenApi => "openapi",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "nmap-xml" => Some(Self::NmapXml),
            "gnmap" => Some(Self::Gnmap),
            "ffuf-json" => Some(Self::FfufJson),
            "openapi" => Some(Self::OpenApi),
            _ => None,
        }
    }
}

/// What an import changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportCounts {
    /// Hosts created.
    pub hosts_new: u32,
    /// Known hosts the file listed again.
    pub hosts_updated: u32,
    /// Hosts not imported (down and unknown, or no IP and no valid name).
    pub hosts_skipped: u32,
    /// Services created.
    pub services_new: u32,
    /// Known services whose fields changed.
    pub services_updated: u32,
    /// Services the file listed (new, changed or not).
    pub services_seen: u32,
    /// Hosts the scan reported down (L4; included in the updated or
    /// skipped count).
    pub hosts_down: u32,
    /// Up hosts skipped for having no usable address and no valid name
    /// (none, or `not an ip`; L4).
    pub hosts_unaddressed: u32,
    /// Up hosts skipped whose only address is a scoped IPv6 one
    /// (`fe80::1%eth0`, link-local; L4).
    pub hosts_zoned: u32,
    /// Ports dropped: not a port number (`99999`, `abc`, `0`) or an
    /// unknown protocol (L4).
    pub ports_skipped: u32,
    /// ffuf hits filed under a service (L8, new or updated).
    pub urls_kept: u32,
    /// Services that got at least one of them.
    pub urls_services: u32,
    /// ffuf entries that were malformed or whose URL failed validation.
    pub urls_invalid: u32,
    /// ffuf hits on an origin that matched no service and was skipped.
    pub urls_skipped: u32,
    /// ffuf hits over a cap (the report's or a service's).
    pub urls_capped: u32,
}

impl ImportCounts {
    /// Hosts the scan reported up.
    pub fn hosts_up(&self) -> u32 {
        (self.hosts_new + self.hosts_updated + self.hosts_skipped).saturating_sub(self.hosts_down)
    }

    /// Whether the import dropped anything it could not represent.
    pub fn dropped_any(&self) -> bool {
        self.hosts_unaddressed + self.hosts_zoned + self.ports_skipped > 0
            || self.urls_dropped() > 0
    }

    /// ffuf hits not filed (invalid, skipped origins, over a cap).
    pub fn urls_dropped(&self) -> u32 {
        self.urls_invalid
            .saturating_add(self.urls_skipped)
            .saturating_add(self.urls_capped)
    }
}

/// One imported file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecord {
    /// Its id.
    pub id: ImportId,
    /// The file's name (no directory).
    pub file_name: String,
    /// SHA-256 of the file's bytes (same file twice is a no-op).
    pub sha256: [u8; 32],
    /// Its format.
    pub format: ImportFormat,
    /// nmap version.
    pub scanner_version: Option<String>,
    /// nmap command line (untrusted text).
    pub nmap_args: Option<String>,
    /// Scan start, if the file says.
    pub started: Option<SystemTime>,
    /// When it was imported.
    pub imported_at: SystemTime,
    /// What it changed.
    pub counts: ImportCounts,
    /// ffuf origins whose hits matched no service and were skipped, the
    /// biggest first (at most [`MAX_NAMED_ORIGINS`], L8).
    pub skipped_origins: Vec<OriginCount>,
}

/// Most origins an [`ImportRecord`] or a [`crate::assets::UrlTally`]
/// names.
pub const MAX_NAMED_ORIGINS: usize = 5;

/// How many URLs went to one origin (`app.test:443`, or with the scheme
/// for an import's skipped origins). Built from validated URLs only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginCount {
    /// `host:port` (IPv6 bracketed), or `scheme://host:port`.
    pub origin: String,
    /// URLs on it.
    pub urls: u64,
}

impl OriginCount {
    /// The biggest [`MAX_NAMED_ORIGINS`] of `counts` (by URLs, then
    /// name).
    pub fn top(counts: impl IntoIterator<Item = (String, u64)>) -> Vec<Self> {
        let mut v: Vec<Self> = counts
            .into_iter()
            .map(|(origin, urls)| Self { origin, urls })
            .collect();
        v.sort_by(|a, b| b.urls.cmp(&a.urls).then_with(|| a.origin.cmp(&b.origin)));
        v.truncate(MAX_NAMED_ORIGINS);
        v
    }
}

impl ImportRecord {
    /// The SHA-256 as lower-case hex.
    pub fn sha256_hex(&self) -> String {
        self.sha256.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// What one import reported for one service: the history behind
/// [`Service`]'s current fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    /// The import.
    pub import_id: ImportId,
    /// The service.
    pub service_id: ServiceId,
    /// State then.
    pub state: String,
    /// Service name then.
    pub name: Option<String>,
    /// Product then.
    pub product: Option<String>,
    /// Version then.
    pub version: Option<String>,
}

/// Result of an import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The file was merged in.
    Imported(ImportRecord),
    /// The same bytes were imported before; nothing changed.
    Duplicate(ImportRecord),
}

impl ImportOutcome {
    /// The import record (new or the earlier one).
    pub fn record(&self) -> &ImportRecord {
        match self {
            Self::Imported(r) | Self::Duplicate(r) => r,
        }
    }
}

/// A URL a tool found on a service (ffuf, S5), keyed by `(service, url)`.
/// The URL passed [`super::validate::http_url`] and points at the
/// service's own host and port; the other fields are the tool's
/// (untrusted, capped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredUrl {
    /// Row id.
    pub id: i64,
    /// The service it was found on.
    pub service_id: ServiceId,
    /// Canonical URL ([`super::validate::HttpUrl`]'s display form).
    pub url: String,
    /// HTTP status.
    pub status: Option<u16>,
    /// Body length.
    pub length: Option<u64>,
    /// Body words.
    pub words: Option<u64>,
    /// Body lines.
    pub lines: Option<u64>,
    /// `Content-Type`.
    pub content_type: Option<String>,
    /// Redirect location.
    pub redirect: Option<String>,
    /// The job that found it last.
    pub job_id: Option<crate::jobs::JobId>,
    /// The ffuf import that filed it last, when no job did (L8).
    pub import_id: Option<ImportId>,
    /// The methods an API description names here (OPENAPI); empty for a
    /// URL no description lists.
    pub described: Vec<String>,
    /// First found.
    pub first_seen: SystemTime,
    /// Last found.
    pub last_seen: SystemTime,
}
