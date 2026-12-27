//! Local certificate authority for TLS interception.
//!
//! [`CertAuthority`] owns a self-signed root CA that the user installs in their
//! browser / OS trust store, and mints short-lived per-host leaf certificates
//! signed by it for the MITM proxy. The CA is persisted as two PEM files in a
//! caller-chosen directory (normally the config dir, never the repo):
//!
//! - [`KEY_FILE`]: PKCS#8 private key, created with mode `0600` on unix;
//! - [`CERT_FILE`]: the CA certificate.
//!
//! Loading is strict: a corrupt, incomplete or mismatched pair is reported as
//! a typed [`CertError`] and is **never** silently regenerated, since that
//! would invalidate the trust the user already granted.
//!
//! # Key algorithm
//!
//! Both the CA and the leaves use **ECDSA P-256 with SHA-256**. It is accepted
//! by every browser and TLS stack we care about (Chrome, Firefox/NSS, Safari,
//! Edge, curl/OpenSSL, rustls, Java ≥ 7), it is what most public CAs now issue,
//! and key generation is effectively free — which matters because the proxy
//! generates a fresh key per intercepted host on the connection path. RSA-2048
//! key generation costs tens to hundreds of milliseconds and is not supported
//! by the `ring` backend at all; the only clients that need RSA are legacy
//! (pre-2012) ones that are out of scope.

mod host;

pub use host::{HostError, LeafHost, MAX_HOST_LEN};

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use lru::LruCache;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, SanType, SerialNumber, PKCS_ECDSA_P256_SHA256,
};
use ring::rand::{SecureRandom, SystemRandom};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use time::{Duration, OffsetDateTime};

/// File name of the CA private key inside the CA directory.
pub const KEY_FILE: &str = "hexe-ca-key.pem";
/// File name of the CA certificate inside the CA directory.
pub const CERT_FILE: &str = "hexe-ca-cert.pem";
/// Default number of leaf certificates kept in the in-memory LRU cache.
pub const DEFAULT_LEAF_CACHE_CAPACITY: NonZeroUsize = match NonZeroUsize::new(1024) {
    Some(n) => n,
    None => NonZeroUsize::MIN,
};

/// Validity of the root CA from its creation.
const CA_VALIDITY: Duration = Duration::days(3650);
/// Validity of a leaf certificate from "now" (Apple caps TLS leaves at 398 days).
const LEAF_VALIDITY: Duration = Duration::days(365);
/// Back-dating applied to every `notBefore` to tolerate client clock skew.
const CLOCK_SKEW: Duration = Duration::days(1);
/// A cached leaf this close to expiry is re-minted instead of served.
const LEAF_REFRESH_MARGIN: Duration = Duration::days(1);
/// Common-name upper bound from X.520 (`ub-common-name`).
const MAX_CN_LEN: usize = 64;

/// Errors from creating, loading or using the local CA.
#[derive(Debug, thiserror::Error)]
pub enum CertError {
    /// Filesystem error while reading or writing CA material.
    #[error("{op} {}: {source}", path.display())]
    Io {
        /// What we were doing (`"read"`, `"write"`, …).
        op: &'static str,
        /// The path involved.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// Only one of the key / certificate files exists.
    #[error(
        "CA directory is incomplete: {} exists but {} is missing; \
         restore the missing file or remove both to generate a new CA",
        present.display(),
        missing.display()
    )]
    Incomplete {
        /// The file that exists.
        present: PathBuf,
        /// The file that is missing.
        missing: PathBuf,
    },
    /// The key file could not be parsed as a PEM private key.
    #[error("invalid CA private key in {}: {reason}", path.display())]
    InvalidKey {
        /// The key file.
        path: PathBuf,
        /// Parser detail.
        reason: String,
    },
    /// The certificate file could not be parsed as a PEM X.509 certificate.
    #[error("invalid CA certificate in {}: {reason}", path.display())]
    InvalidCert {
        /// The certificate file.
        path: PathBuf,
        /// Parser detail.
        reason: String,
    },
    /// The certificate parses but is not a CA (no `basicConstraints CA:TRUE`
    /// or no `keyCertSign` usage).
    #[error("certificate in {} is not a signing CA", path.display())]
    NotCa {
        /// The certificate file.
        path: PathBuf,
    },
    /// The private key does not belong to the certificate.
    #[error("CA private key does not match the CA certificate's public key")]
    KeyMismatch,
    /// The requested leaf host is invalid.
    #[error("invalid host: {0}")]
    InvalidHost(#[from] HostError),
    /// The CA certificate has expired; leaves it signs would be rejected.
    /// Remove the CA files to generate (and re-trust) a new one.
    #[error("the CA certificate expired at {not_after}; remove it to generate a new CA")]
    CaExpired {
        /// The CA's `notAfter`.
        not_after: OffsetDateTime,
    },
    /// The system RNG failed.
    #[error("system random number generator failed")]
    Rng,
    /// Certificate or key generation failed inside `rcgen`.
    #[error("certificate generation failed: {0}")]
    Generate(#[from] rcgen::Error),
}

/// Convenience alias for CA results.
pub type Result<T, E = CertError> = std::result::Result<T, E>;

/// A per-host leaf certificate and its private key, ready for `rustls`.
pub struct LeafCert {
    host: LeafHost,
    cert: CertificateDer<'static>,
    ca_cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    not_after: OffsetDateTime,
}

impl LeafCert {
    /// The normalised host this leaf was issued for.
    pub fn host(&self) -> &LeafHost {
        &self.host
    }

    /// DER of the leaf certificate alone.
    pub fn cert_der(&self) -> &CertificateDer<'static> {
        &self.cert
    }

    /// Chain to present to clients: leaf followed by the CA certificate.
    pub fn cert_chain(&self) -> Vec<CertificateDer<'static>> {
        vec![self.cert.clone(), self.ca_cert.clone()]
    }

    /// PKCS#8 private key of the leaf, as a `rustls` key type.
    pub fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(self.key.clone_key())
    }

    /// Expiry (`notAfter`) of the leaf certificate.
    pub fn not_after(&self) -> OffsetDateTime {
        self.not_after
    }
}

impl fmt::Debug for LeafCert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LeafCert")
            .field("host", &self.host)
            .field("not_after", &self.not_after)
            .field("key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// The local root CA plus a bounded cache of leaf certificates it has signed.
///
/// Safe to share across tasks (`Arc<CertAuthority>`); leaf minting happens
/// outside the cache lock.
pub struct CertAuthority {
    issuer: Issuer<'static, KeyPair>,
    cert_der: CertificateDer<'static>,
    cert_pem: String,
    common_name: String,
    not_after: OffsetDateTime,
    fingerprint: [u8; 32],
    /// SHA-256 over the CA certificate's `SubjectPublicKeyInfo` (the key pin).
    spki_sha256: [u8; 32],
    rng: SystemRandom,
    cache: Mutex<LruCache<LeafHost, Arc<LeafCert>>>,
}

impl fmt::Debug for CertAuthority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CertAuthority")
            .field("common_name", &self.common_name)
            .field("fingerprint", &self.fingerprint_hex())
            .field("not_after", &self.not_after)
            .finish_non_exhaustive()
    }
}

impl CertAuthority {
    /// Load the CA from `dir`, or generate and persist a new one if neither
    /// file exists. Uses [`DEFAULT_LEAF_CACHE_CAPACITY`].
    pub fn load_or_create(dir: &Path) -> Result<Self> {
        Self::load_or_create_with_capacity(dir, DEFAULT_LEAF_CACHE_CAPACITY)
    }

    /// Like [`load_or_create`](Self::load_or_create) with an explicit leaf
    /// cache capacity.
    pub fn load_or_create_with_capacity(dir: &Path, cache_capacity: NonZeroUsize) -> Result<Self> {
        Self::load_or_create_inner(dir, cache_capacity, 0o644)
    }

    /// Like [`load_or_create`](Self::load_or_create), but a new certificate
    /// file is written owner-only (`0600`) too: for a CA kept with a
    /// project's secrets (the managed browser's per-project CA, Q10), where
    /// every file hexe writes is owner-only and nothing is meant to be
    /// installed elsewhere.
    pub fn load_or_create_private(dir: &Path) -> Result<Self> {
        Self::load_or_create_inner(dir, DEFAULT_LEAF_CACHE_CAPACITY, 0o600)
    }

    fn load_or_create_inner(
        dir: &Path,
        cache_capacity: NonZeroUsize,
        cert_mode: u32,
    ) -> Result<Self> {
        let key_path = dir.join(KEY_FILE);
        let cert_path = dir.join(CERT_FILE);
        let key_exists = exists(&key_path)?;
        let cert_exists = exists(&cert_path)?;
        match (key_exists, cert_exists) {
            (true, true) => Self::load(&key_path, &cert_path, cache_capacity),
            (false, false) => Self::create(dir, &key_path, &cert_path, cache_capacity, cert_mode),
            (true, false) => Err(CertError::Incomplete {
                present: key_path,
                missing: cert_path,
            }),
            (false, true) => Err(CertError::Incomplete {
                present: cert_path,
                missing: key_path,
            }),
        }
    }

    fn create(
        dir: &Path,
        key_path: &Path,
        cert_path: &Path,
        cache_capacity: NonZeroUsize,
        cert_mode: u32,
    ) -> Result<Self> {
        let rng = SystemRandom::new();
        let mut suffix = [0u8; 4];
        rng.fill(&mut suffix).map_err(|_| CertError::Rng)?;
        let common_name = format!("HEXE CA {}", hex(&suffix));

        let now = OffsetDateTime::now_utc();
        let mut params = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, common_name.as_str());
        dn.push(DnType::OrganizationName, "HEXE");
        params.distinguished_name = dn;
        params.serial_number = Some(random_serial(&rng)?);
        params.not_before = now - CLOCK_SKEW;
        params.not_after = now + CA_VALIDITY;
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];

        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
        let cert = params.self_signed(&key)?;
        let cert_pem = cert.pem();
        let not_after = params.not_after;

        create_dir(dir)?;
        write_new_file(key_path, key.serialize_pem().as_bytes(), 0o600, &rng)?;
        write_new_file(cert_path, cert_pem.as_bytes(), cert_mode, &rng)?;

        let cert_der = cert.der().clone();
        let spki_sha256 = spki_sha256_of(&cert_der).map_err(|reason| CertError::InvalidCert {
            path: cert_path.to_owned(),
            reason,
        })?;
        Ok(Self {
            fingerprint: sha256(&cert_der),
            spki_sha256,
            issuer: Issuer::new(params, key),
            cert_der,
            cert_pem,
            common_name,
            not_after,
            rng,
            cache: Mutex::new(LruCache::new(cache_capacity)),
        })
    }

    fn load(key_path: &Path, cert_path: &Path, cache_capacity: NonZeroUsize) -> Result<Self> {
        tighten_key(key_path);
        let key_pem = read_to_string(key_path)?;
        let cert_pem = read_to_string(cert_path)?;

        let key = KeyPair::from_pem(&key_pem).map_err(|e| CertError::InvalidKey {
            path: key_path.to_owned(),
            reason: e.to_string(),
        })?;
        let invalid_cert = |reason: String| CertError::InvalidCert {
            path: cert_path.to_owned(),
            reason,
        };
        let cert_der = CertificateDer::from_pem_slice(cert_pem.as_bytes())
            .map_err(|e| invalid_cert(e.to_string()))?;

        let (common_name, not_after, spki_sha256) = {
            let (_, x509) = x509_parser::parse_x509_certificate(&cert_der)
                .map_err(|e| invalid_cert(e.to_string()))?;
            let spki_sha256 = sha256(x509.public_key().raw);
            let is_ca = x509
                .basic_constraints()
                .map_err(|e| invalid_cert(e.to_string()))?
                .is_some_and(|bc| bc.value.ca);
            let can_sign = x509
                .key_usage()
                .map_err(|e| invalid_cert(e.to_string()))?
                .is_none_or(|ku| ku.value.key_cert_sign());
            if !is_ca || !can_sign {
                return Err(CertError::NotCa {
                    path: cert_path.to_owned(),
                });
            }
            if x509.public_key().subject_public_key.data.as_ref() != key.public_key_raw() {
                return Err(CertError::KeyMismatch);
            }
            let common_name = x509
                .subject()
                .iter_common_name()
                .next()
                .and_then(|cn| cn.as_str().ok())
                .unwrap_or_default()
                .to_owned();
            let not_after =
                OffsetDateTime::from_unix_timestamp(x509.validity().not_after.timestamp())
                    .map_err(|e| invalid_cert(e.to_string()))?;
            (common_name, not_after, spki_sha256)
        };

        let issuer =
            Issuer::from_ca_cert_der(&cert_der, key).map_err(|e| invalid_cert(e.to_string()))?;
        Ok(Self {
            fingerprint: sha256(&cert_der),
            spki_sha256,
            issuer,
            cert_pem: pem_encode(&cert_der),
            cert_der,
            common_name,
            not_after,
            rng: SystemRandom::new(),
            cache: Mutex::new(LruCache::new(cache_capacity)),
        })
    }

    /// The CA certificate as PEM text, for the user to install.
    pub fn cert_pem(&self) -> &str {
        &self.cert_pem
    }

    /// The CA certificate as DER bytes (e.g. for a `.cer`/`.crt` download).
    pub fn cert_der(&self) -> &CertificateDer<'static> {
        &self.cert_der
    }

    /// The CA subject common name, e.g. `HEXE CA 1a2b3c4d`.
    pub fn common_name(&self) -> &str {
        &self.common_name
    }

    /// Expiry (`notAfter`) of the CA certificate.
    pub fn not_after(&self) -> OffsetDateTime {
        self.not_after
    }

    /// SHA-256 over the CA certificate's DER encoding.
    pub fn fingerprint_sha256(&self) -> [u8; 32] {
        self.fingerprint
    }

    /// SHA-256 fingerprint as colon-separated uppercase hex (`AB:CD:…`), the
    /// format browsers show in their certificate viewers.
    pub fn fingerprint_hex(&self) -> String {
        self.fingerprint
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    }

    /// SHA-256 over the CA certificate's DER `SubjectPublicKeyInfo`: what a
    /// key pin names (Q10). Public: derived from the certificate alone.
    pub fn spki_sha256(&self) -> [u8; 32] {
        self.spki_sha256
    }

    /// [`spki_sha256`](Self::spki_sha256) as standard padded base64, the
    /// form Chromium's `--ignore-certificate-errors-spki-list` takes.
    pub fn spki_pin(&self) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(self.spki_sha256)
    }

    /// Number of leaf certificates currently cached.
    pub fn cached_leaf_count(&self) -> usize {
        self.lock_cache().len()
    }

    /// Return a leaf certificate for `host`, minting and caching one if needed.
    ///
    /// `host` may be a DNS name or an IP literal (IPv6 with or without
    /// brackets); it is normalised first, so `Example.com.` and `example.com`
    /// share one cache entry.
    pub fn leaf_for(&self, host: &str) -> Result<Arc<LeafCert>> {
        let host = LeafHost::parse(host)?;
        let now = OffsetDateTime::now_utc();
        // Leaves are clamped to the CA's expiry, so an expired CA would mint
        // certificates whose notAfter precedes notBefore. Fail loudly instead.
        if self.not_after <= now {
            return Err(CertError::CaExpired {
                not_after: self.not_after,
            });
        }
        if let Some(hit) = self.lock_cache().get(&host) {
            if hit.not_after - now > LEAF_REFRESH_MARGIN {
                return Ok(Arc::clone(hit));
            }
        }
        // Mint outside the lock so concurrent handshakes for other hosts are
        // not serialised behind signing.
        let fresh = Arc::new(self.mint_leaf(host.clone(), now)?);
        let mut cache = self.lock_cache();
        // Another task may have raced us; keep whichever is already cached so
        // all callers observe one Arc per host.
        if let Some(existing) = cache.get(&host) {
            if existing.not_after - now > LEAF_REFRESH_MARGIN {
                return Ok(Arc::clone(existing));
            }
        }
        cache.put(host, Arc::clone(&fresh));
        Ok(fresh)
    }

    fn mint_leaf(&self, host: LeafHost, now: OffsetDateTime) -> Result<LeafCert> {
        let mut params = CertificateParams::default();
        let host_text = host.to_string();
        let mut dn = DistinguishedName::new();
        if host_text.len() <= MAX_CN_LEN {
            dn.push(DnType::CommonName, host_text.as_str());
        }
        params.distinguished_name = dn;
        params.subject_alt_names = vec![match &host {
            LeafHost::Ip(ip) => SanType::IpAddress(*ip),
            LeafHost::Dns(name) => SanType::DnsName(name.clone().try_into()?),
        }];
        params.serial_number = Some(random_serial(&self.rng)?);
        params.not_before = now - CLOCK_SKEW;
        params.not_after = (now + LEAF_VALIDITY).min(self.not_after);
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;

        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
        let cert = params.signed_by(&key, &self.issuer)?;
        Ok(LeafCert {
            host,
            cert: cert.der().clone(),
            ca_cert: self.cert_der.clone(),
            key: PrivatePkcs8KeyDer::from(key.serialize_der()),
            not_after: params.not_after,
        })
    }

    fn lock_cache(&self) -> MutexGuard<'_, LruCache<LeafHost, Arc<LeafCert>>> {
        // The cache holds only immutable Arcs; a panic while holding the lock
        // cannot leave it logically inconsistent, so recover from poisoning.
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Takes the group's and others' access to an existing CA key away (a
/// restored backup, a loose umask): whoever reads it can sign for any site
/// the user's browser visits. A failure is logged; the key still loads.
#[cfg(unix)]
fn tighten_key(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return; // reading it reports the error
    };
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 == 0 {
        return;
    }
    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        Ok(()) => tracing::warn!(
            path = %path.display(),
            "the CA key was open to other users (mode {mode:03o}); set to 600"
        ),
        Err(error) => tracing::warn!(
            path = %path.display(), %error,
            "the CA key is open to other users (mode {mode:03o}) and could not be closed"
        ),
    }
}

#[cfg(not(unix))]
fn tighten_key(_path: &Path) {}

fn exists(path: &Path) -> Result<bool> {
    path.try_exists().map_err(|source| CertError::Io {
        op: "stat",
        path: path.to_owned(),
        source,
    })
}

/// Largest CA PEM file read (a P-256 key or certificate is well under 4 KiB).
const MAX_PEM: u64 = 64 * 1024;

/// Reads a CA PEM file: a regular file of at most [`MAX_PEM`] bytes, opened
/// non-blocking, so a FIFO, `/dev/zero` or a huge file planted in a
/// project's `browser/ca/` is a clean error, not a hang or an
/// out-of-memory (QA-1764).
fn read_to_string(path: &Path) -> Result<String> {
    use crate::project::fsutil::{read_bounded, ReadError};
    let io = |source| CertError::Io {
        op: "read",
        path: path.to_owned(),
        source,
    };
    let bytes = read_bounded(path, MAX_PEM).map_err(|e| match e {
        ReadError::Io(e) => io(e),
        ReadError::NotFound => io(io::ErrorKind::NotFound.into()),
        ReadError::TooLarge(n) => io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{n} bytes, more than a PEM file holds ({MAX_PEM})"),
        )),
        ReadError::NotAFile => io(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        )),
    })?;
    String::from_utf8(bytes).map_err(|e| io(io::Error::new(io::ErrorKind::InvalidData, e)))
}

/// Create `dir` (and parents), restricting newly created directories to the
/// owner on unix.
fn create_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|source| CertError::Io {
        op: "create directory",
        path: dir.to_owned(),
        source,
    })
}

/// Write `bytes` to a uniquely named temp file created with `mode` (unix)
/// from the start, then publish it at `path` **without clobbering**: a crash
/// never leaves a torn file, and if another process created `path` first we
/// fail with [`io::ErrorKind::AlreadyExists`] instead of overwriting its CA
/// (which would pair one process's key with the other's certificate).
fn write_new_file(path: &Path, bytes: &[u8], mode: u32, rng: &SystemRandom) -> Result<()> {
    let io_err = |op, p: &Path| {
        let p = p.to_owned();
        move |source| CertError::Io {
            op,
            path: p,
            source,
        }
    };
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut nonce = [0u8; 8];
    rng.fill(&mut nonce).map_err(|_| CertError::Rng)?;
    let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", hex(&nonce)));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = opts.open(&tmp).map_err(io_err("create", &tmp))?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(io_err("write", &tmp))
        .and_then(|()| {
            drop(file);
            publish_no_clobber(&tmp, path).map_err(io_err("create", path))
        });
    // Best effort: the temp file may hold key material, never leave it behind.
    let _ = fs::remove_file(&tmp);
    written
}

/// Atomically make `tmp` visible at `path` unless `path` already exists.
///
/// `hard_link` fails with `AlreadyExists` if `path` exists, which makes it a
/// portable no-clobber rename. Filesystems without hard links (FAT, some
/// network mounts) fall back to an existence check plus `rename`, which is
/// only racy in that rare configuration.
fn publish_no_clobber(tmp: &Path, path: &Path) -> io::Result<()> {
    match fs::hard_link(tmp, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            if path.try_exists()? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(tmp, path)
        }
    }
}

/// Random positive 128-bit serial (top bit cleared so DER needs no padding).
fn random_serial(rng: &SystemRandom) -> Result<SerialNumber> {
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes).map_err(|_| CertError::Rng)?;
    bytes[0] &= 0x7f;
    bytes[0] |= 0x01 << 6; // never a leading zero byte
    Ok(SerialNumber::from_slice(&bytes))
}

/// SHA-256 over the DER `SubjectPublicKeyInfo` of certificate `der`.
pub fn spki_sha256_of(der: &[u8]) -> std::result::Result<[u8; 32], String> {
    let (_, x509) = x509_parser::parse_x509_certificate(der).map_err(|e| e.to_string())?;
    Ok(sha256(x509.public_key().raw))
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Encode DER as a PEM `CERTIFICATE` block with LF line endings.
fn pem_encode(der: &[u8]) -> String {
    let config = pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF);
    pem::encode_config(&pem::Pem::new("CERTIFICATE", der.to_vec()), config)
}
