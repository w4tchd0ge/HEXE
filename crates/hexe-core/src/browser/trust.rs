//! The managed browser's trust anchor (Q10, design note §4 and the user's
//! decision): **a certificate authority of its own per project**, pinned to
//! the managed browser at launch.
//!
//! ```text
//! <project>/browser/          0700
//! <project>/browser/ca/       0700
//!   hexe-ca-key.pem           0600  private key: never read by anything but
//!                                   the managed listener, never exported
//!   hexe-ca-cert.pem          0600  the CA certificate (public)
//! ```
//!
//! - The managed listener signs its leaves with this CA and presents the CA
//!   certificate in the chain; Chromium's `--ignore-certificate-errors-spki-list`
//!   is given [`pin`] (`base64(SHA-256(SPKI))` of the CA certificate), which
//!   matches any certificate in the presented chain.
//! - HEXE's main listener keeps the **user-level** CA, so a browser the user
//!   set up by hand keeps working across projects.
//! - A pin from one project never validates another project's traffic: each
//!   project's CA has its own key pair.
//! - The leaf cache lives in the [`CertAuthority`], so it is per CA.
//! - The key lives inside the project directory (owner-only) and goes with
//!   it: deleting a temporary project deletes its CA. Nothing here writes it
//!   anywhere else, and no API returns its bytes.
//!
//! Everything here blocks: run it on the blocking pool.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::cert::{CertAuthority, CertError};
use crate::project::{fsutil, ProjectDir};

/// Why the project CA could not be loaded or created.
#[derive(Debug, thiserror::Error)]
pub enum TrustError {
    /// The directory could not be created.
    #[error("cannot create {}: {source}", path.display())]
    Dir {
        /// The directory.
        path: PathBuf,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// The CA files are unusable (see [`CertError`]).
    #[error(transparent)]
    Cert(#[from] CertError),
}

/// Loads the project's own CA, creating it (and `<project>/browser/ca/`,
/// owner-only) on first use. Same key parameters as the user-level CA
/// (ECDSA P-256, see [`crate::cert`]); both files are written 0600.
pub fn load_or_create(project: &ProjectDir) -> Result<Arc<CertAuthority>, TrustError> {
    let dir = project.browser_ca_dir();
    fsutil::create_private_dir_all(&dir).map_err(|source| TrustError::Dir {
        path: dir.clone(),
        source,
    })?;
    for d in [project.browser_dir(), dir.clone()] {
        super::check_real_dir(&d).map_err(|source| TrustError::Dir {
            path: d.clone(),
            source,
        })?;
    }
    tighten(&project.browser_dir());
    tighten(&dir);
    Ok(Arc::new(CertAuthority::load_or_create_private(&dir)?))
}

/// The key pin Chromium is given for `ca`: standard base64 of SHA-256 over
/// the CA certificate's `SubjectPublicKeyInfo`.
pub fn pin(ca: &CertAuthority) -> String {
    ca.spki_pin()
}

/// Makes an existing directory owner-only (best effort: an existing
/// `browser/` made by an older build or by hand).
fn tighten(dir: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(dir) {
            if meta.is_dir() && meta.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::cert::{CERT_FILE, KEY_FILE};

    fn project() -> (tempfile::TempDir, ProjectDir) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = ProjectDir::new(tmp.path().join("p"));
        std::fs::create_dir(dir.path()).unwrap();
        (tmp, dir)
    }

    #[test]
    fn each_project_gets_its_own_ca_and_it_is_stable() {
        let (_a_tmp, a) = project();
        let (_b_tmp, b) = project();
        let ca_a = load_or_create(&a).unwrap();
        let ca_b = load_or_create(&b).unwrap();
        assert_ne!(ca_a.spki_sha256(), ca_b.spki_sha256(), "distinct keys");
        assert_ne!(pin(&ca_a), pin(&ca_b));
        // Reopening loads the same CA (the pin is stable for the project).
        let again = load_or_create(&a).unwrap();
        assert_eq!(again.spki_sha256(), ca_a.spki_sha256());
        assert_eq!(again.fingerprint_sha256(), ca_a.fingerprint_sha256());
        // The pin is base64 of 32 bytes.
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(pin(&ca_a))
            .unwrap();
        assert_eq!(raw, ca_a.spki_sha256());
    }

    /// Chromium's pin check: does any certificate of the presented chain
    /// have this SPKI hash? (`ignore_errors_cert_verifier.cc`, note §4.1.)
    fn chain_matches(chain: &[rustls_pki_types::CertificateDer<'_>], pin: [u8; 32]) -> bool {
        chain
            .iter()
            .any(|c| crate::cert::spki_sha256_of(c).is_ok_and(|h| h == pin))
    }

    #[test]
    fn a_pin_of_project_a_never_matches_project_b_chains() {
        let (_a_tmp, a) = project();
        let (_b_tmp, b) = project();
        let ca_a = load_or_create(&a).unwrap();
        let ca_b = load_or_create(&b).unwrap();
        let leaf_a = ca_a.leaf_for("target.test").unwrap();
        let leaf_b = ca_b.leaf_for("target.test").unwrap();
        // The presented chain is leaf + CA, so A's pin matches A's chain …
        assert_eq!(leaf_a.cert_chain().len(), 2);
        assert!(chain_matches(&leaf_a.cert_chain(), ca_a.spki_sha256()));
        // … and never B's (nor B's pin A's).
        assert!(!chain_matches(&leaf_b.cert_chain(), ca_a.spki_sha256()));
        assert!(!chain_matches(&leaf_a.cert_chain(), ca_b.spki_sha256()));
        // A leaf alone never carries the CA key: pinning needs the CA in
        // the chain, which is why the listener always sends it.
        assert!(!chain_matches(
            &[leaf_a.cert_der().clone()],
            ca_a.spki_sha256()
        ));
        // The leaf caches are per CA.
        assert_eq!(ca_a.cached_leaf_count(), 1);
        assert_eq!(ca_b.cached_leaf_count(), 1);
    }

    #[test]
    fn pin_is_the_sha256_of_the_certificate_spki() {
        let (_t, p) = project();
        let ca = load_or_create(&p).unwrap();
        let (_, x509) = x509_parser::parse_x509_certificate(ca.cert_der()).unwrap();
        let want = ring::digest::digest(&ring::digest::SHA256, x509.public_key().raw);
        assert_eq!(ca.spki_sha256().as_slice(), want.as_ref());
        assert_eq!(
            crate::cert::spki_sha256_of(ca.cert_der()).unwrap(),
            ca.spki_sha256()
        );
    }

    #[cfg(unix)]
    #[test]
    fn key_and_certificate_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, p) = project();
        load_or_create(&p).unwrap();
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(p.browser_dir()), 0o700);
        assert_eq!(mode(p.browser_ca_dir()), 0o700);
        assert_eq!(mode(p.browser_ca_dir().join(KEY_FILE)), 0o600);
        assert_eq!(mode(p.browser_ca_dir().join(CERT_FILE)), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_loose_browser_dir_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, p) = project();
        std::fs::create_dir(p.browser_dir()).unwrap();
        std::fs::set_permissions(p.browser_dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        load_or_create(&p).unwrap();
        let mode = std::fs::metadata(p.browser_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn the_key_stays_in_the_project() {
        // Nothing but the two PEM files appears, and only under the CA dir:
        // there is no export path (no other file is written anywhere).
        let (_t, p) = project();
        load_or_create(&p).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(p.browser_ca_dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, [CERT_FILE, KEY_FILE]);
        let top: Vec<_> = std::fs::read_dir(p.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(top, ["browser"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_garbage_device_fifo_or_huge_key_file_is_a_clean_error() {
        // QA-1764: never a hang, never an unbounded read, never a panic.
        let (_t, p) = project();
        load_or_create(&p).unwrap();
        let key = p.browser_ca_dir().join(KEY_FILE);
        let cert = p.browser_ca_dir().join(CERT_FILE);
        let good_cert = std::fs::read(&cert).unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\ngarbage\n").unwrap();
        assert!(load_or_create(&p).is_err());
        std::fs::remove_file(&key).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &key).unwrap();
        let err = load_or_create(&p).unwrap_err().to_string();
        assert!(err.contains("not a regular file"), "{err}");
        std::fs::remove_file(&key).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(&key)
            .status()
            .unwrap()
            .success());
        assert!(load_or_create(&p).is_err(), "a FIFO does not block");
        std::fs::remove_file(&key).unwrap();
        std::fs::write(&key, vec![b'A'; 1 << 20]).unwrap();
        let err = load_or_create(&p).unwrap_err().to_string();
        assert!(err.contains("more than a PEM file holds"), "{err}");
        // An unreadable key: the I/O error, not a panic.
        std::fs::remove_file(&key).unwrap();
        std::fs::write(&cert, &good_cert).unwrap();
        assert!(matches!(
            load_or_create(&p),
            Err(TrustError::Cert(CertError::Incomplete { .. }))
        ));
    }

    #[test]
    fn a_temporary_project_takes_its_ca_with_it() {
        let data = tempfile::tempdir().unwrap();
        let project = crate::project::temporary::create(data.path()).unwrap();
        let dir = project.dir().clone();
        load_or_create(&dir).unwrap();
        assert!(dir.browser_ca_dir().join(KEY_FILE).exists());
        crate::project::temporary::discard(project, data.path()).unwrap();
        assert!(!dir.browser_ca_dir().exists());
        assert!(!dir.path().exists());
    }
}
