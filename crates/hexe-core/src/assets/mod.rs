//! Assets (S1): hosts and services from nmap scans, the data behind the
//! Target tab's Services view (S2) and service actions (S3–S5).
//!
//! A [`Host`] is keyed by its IP address (a host without one by a
//! validated hostname); a [`Service`] by `(host, proto, port)`. Scans come
//! in as files: nmap XML (`-oX`, [`crate::tools::parse_nmap_xml`]) or
//! grepable output (`-oG`, [`parse_gnmap`]). Each file becomes an
//! [`ImportRecord`]; re-importing updates the fields a newer scan reports,
//! appends one [`Observation`] per service and never deletes anything (a
//! port the host's latest import did not list is
//! [`Service::seen_in_last_import`] `false`). The same bytes twice are a
//! no-op ([`ImportOutcome::Duplicate`]).
//!
//! # Untrusted data
//!
//! Everything in a scan file is the scanned hosts' (or the file author's)
//! to choose. Imports are capped ([`MAX_IMPORT_BYTES`],
//! [`crate::tools::NmapLimits`]), parsed off the async threads and merged
//! in one transaction, so a malformed file imports nothing. Hostnames are
//! stored [`Hostname::validated`] `false` unless they pass the strict
//! checks in [`validate`], which S3 also applies to every argv template
//! value. Text is stored as reported; the UI renders it escaped.
//!
//! # Storage
//!
//! [`AssetStore`] keeps `<project>/assets.sqlite` (0600, WAL,
//! `application_id` `"hxas"`, migrations like findings'). The `jobs` table is
//! the jobs manager's ([`crate::jobs`], S4: [`AssetStore::insert_job`] and
//! friends).
//!
//! # Job results (S5)
//!
//! When a job linked to a service finishes, [`AssetStore::finish_job`]
//! files its parsed results under the service in the same transaction:
//! ffuf hits become [`DiscoveredUrl`]s (only URLs that pass
//! [`validate::http_url`] and point at the service's own address or
//! validated name and port; upserted by URL, at most
//! [`MAX_URLS_PER_SERVICE`]), sslscan reports become [`TlsRecord`]s
//! ([`TlsResult`] with hexe's [`TlsResult::assess`]ment). Both survive a
//! project reload ([`AssetStore::discovered_urls`],
//! [`AssetStore::tls_results`]).
//!
//! # ffuf imports (L8)
//!
//! An ffuf `-of json` report run outside hexe imports like a scan:
//! each hit is filed by origin under the service whose host owns the
//! URL's address or validated name on that port (the match job results
//! use). Origins that match no service are asked about first
//! ([`OriginPolicy`]): added as a host and service (source `ffuf
//! import`) or skipped and counted. [`batch`] expands globs and `-oA`
//! sets and completes paths.
//!
//! # SMB results (S7)
//!
//! nxc runs (`nxc-text` parser, [`crate::tools::parse_nxc_smb`]) become
//! [`SmbRecord`]s ([`SmbResult`]: host banner, signing, SMBv1, logins,
//! shares) under the service, filed like TLS results (only a result for
//! the service's own address or validated name and port).
//! [`SmbSummary::from_records`] folds a service's runs; its
//! [`SmbSummary::issues`] and [`SmbSummary::finding_draft`] feed the
//! Services detail and "Create finding".

pub mod batch;
mod gnmap;
pub mod hosts_line;
mod model;
pub mod removed;
mod smb;
pub mod sniff;
mod store;
mod tls;
pub mod validate;

pub use batch::{
    Asked, BatchOutcome, Completion, FileOutcome, ImportSet, OriginPolicy, SetOutcome, SkippedFile,
    UnmatchedOrigin,
};
pub use gnmap::{parse_gnmap, parse_gnmap_with};
pub use model::{
    DiscoveredUrl, Host, HostId, Hostname, HostnameSource, ImportCounts, ImportFormat, ImportId,
    ImportOutcome, ImportRecord, Observation, OriginCount, Proto, ScriptOutput, Service, ServiceId,
    Tunnel, MAX_NAMED_ORIGINS,
};
pub use removed::{RemovedRule, RemovedSet};
pub use smb::{
    FromJob, SmbIssue, SmbIssueKind, SmbLogin, SmbRecord, SmbResult, SmbShare, SmbShares,
    SmbSummary,
};
pub use store::{
    api_server, detect_format, natural_cmp, ApiImport, ApiOperation, ApiOutcome, ApiSource,
    AssetOptions, AssetStore, AssetsError, AssetsEvent, AssetsResult, FinishedJob, LegacyAbsorb,
    Removal, RemoveTarget, StoredBlob, StoredRemoval, UrlTally, API_SOURCE, DB_FILE,
    MAX_IMPORT_BYTES, MAX_LISTED_REMOVALS, MAX_REMOVED_RULES, MAX_REMOVE_TARGETS, MAX_SMB_RESULTS,
    MAX_TLS_RESULTS, MAX_URLS_PER_SERVICE,
};
pub use tls::{
    CipherStrength, TlsCert, TlsCipher, TlsFindingTarget, TlsIssue, TlsIssueKind, TlsProtocol,
    TlsRecord, TlsResult,
};
pub use validate::{HttpUrl, ValueError};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_api;
#[cfg(test)]
mod tests_events;
#[cfg(test)]
mod tests_f4;
#[cfg(test)]
mod tests_l4;
#[cfg(test)]
mod tests_l8;
#[cfg(test)]
mod tests_remove;
