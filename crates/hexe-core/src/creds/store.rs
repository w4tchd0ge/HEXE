//! [`CredStore`]: the project's credential references
//! (`<project>/credentials.toml`, 0600, written atomically) plus the
//! keychain that holds their secrets.
//!
//! Every method blocks (file I/O, keychain calls); run them on the
//! blocking pool.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::backend::SecretBackend;
use super::model::{CredError, CredentialDraft, CredentialId, CredentialRef};
use super::secret::Secret;
use crate::project::fsutil;

/// The file in the project directory.
pub const CREDS_FILE: &str = "credentials.toml";
/// Its format tag.
pub const FORMAT: &str = "hexe.credentials/v1";
/// Largest file read (bytes).
pub const MAX_FILE: u64 = 1024 * 1024;
/// Most credentials per project.
pub const MAX_CREDENTIALS: usize = 512;

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    #[serde(default, rename = "credential")]
    credentials: Vec<CredentialRef>,
}

/// What [`CredStore::delete`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    /// The removed reference.
    pub credential: CredentialRef,
    /// Whether the keychain entry went too (`Err`: it could not be
    /// removed and stays in the keychain; the reference is gone anyway).
    pub keychain: Result<(), CredError>,
}

/// The project's credentials: references on disk, secrets in a
/// [`SecretBackend`].
#[derive(Debug, Clone)]
pub struct CredStore {
    path: PathBuf,
    /// Prefix of every keychain account (the project's id), so two
    /// projects never share an entry.
    project_key: String,
    backend: Arc<dyn SecretBackend>,
    refs: Vec<CredentialRef>,
}

impl CredStore {
    /// Opens the references in `path` (a missing file is an empty list);
    /// secrets go to `backend` under `<project_key>/<id>`.
    pub fn open(
        path: impl Into<PathBuf>,
        project_key: impl Into<String>,
        backend: Arc<dyn SecretBackend>,
    ) -> Result<Self, CredError> {
        let path = path.into();
        let refs = read(&path)?;
        Ok(Self {
            path,
            project_key: project_key.into(),
            backend,
            refs,
        })
    }

    /// Opens `path` and, when it cannot be read, moves it aside
    /// (`credentials.toml.bad`) and starts empty; the error says so.
    pub fn open_or_quarantine(
        path: impl Into<PathBuf>,
        project_key: impl Into<String>,
        backend: Arc<dyn SecretBackend>,
    ) -> (Self, Option<String>) {
        let path = path.into();
        let project_key = project_key.into();
        match Self::open(path.clone(), project_key.clone(), Arc::clone(&backend)) {
            Ok(s) => (s, None),
            Err(e) => {
                let note = match fsutil::quarantine(&path) {
                    Ok(bad) => format!("{e} · moved aside to {}", bad.display()),
                    Err(q) => format!("{e} · could not move it aside: {q}"),
                };
                (
                    Self {
                        path,
                        project_key,
                        backend,
                        refs: Vec::new(),
                    },
                    Some(note),
                )
            }
        }
    }

    /// The file the references are kept in.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The keychain's name.
    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }

    /// Whether the keychain can be used now.
    pub fn probe(&self) -> Result<(), CredError> {
        self.backend.probe()
    }

    /// Every credential, in the order added.
    pub fn list(&self) -> &[CredentialRef] {
        &self.refs
    }

    /// Credential `id`.
    pub fn get(&self, id: CredentialId) -> Option<&CredentialRef> {
        self.refs.iter().find(|r| r.id == id)
    }

    fn account(&self, id: CredentialId) -> String {
        format!("{}/{id}", self.project_key)
    }

    /// Adds a credential: the secret goes to the keychain first, then the
    /// reference to the file (a failed write removes the secret again).
    pub fn add(
        &mut self,
        draft: &CredentialDraft,
        secret: &Secret,
    ) -> Result<CredentialRef, CredError> {
        let kind = draft.validate(Some(secret))?;
        if self.refs.len() >= MAX_CREDENTIALS {
            return Err(CredError::Invalid(format!(
                "at most {MAX_CREDENTIALS} credentials per project"
            )));
        }
        self.unique_label(draft.label.trim(), None)?;
        let now = crate::project::manifest::now_rfc3339();
        let r = CredentialRef {
            id: CredentialId::random()?,
            label: draft.label.trim().to_owned(),
            kind,
            username: draft.username.clone(),
            domain: draft.domain.clone(),
            key_file: (kind == super::CredKind::KeyFile).then(|| draft.key_file.trim().to_owned()),
            hosts: draft.host_list(),
            has_secret: !secret.is_empty(),
            created: now.clone(),
            updated: now,
        };
        if r.has_secret {
            self.backend.set(&self.account(r.id), secret)?;
        }
        let mut next = self.refs.clone();
        next.push(r.clone());
        if let Err(e) = write(&self.path, &next) {
            let _ = self.backend.delete(&self.account(r.id));
            return Err(e);
        }
        self.refs = next;
        tracing::info!(credential = %r.id, kind = r.kind.as_str(), "credential added");
        Ok(r)
    }

    /// Edits credential `id`; `secret` replaces the stored one (`None`
    /// keeps it). A changed kind never keeps it (QA-2906): the stored
    /// secret is a password, a hash, a token or a passphrase, and is not
    /// read as another kind, so `None` is refused then; an empty secret
    /// (a key file without a passphrase) removes the keychain entry.
    pub fn update(
        &mut self,
        id: CredentialId,
        draft: &CredentialDraft,
        secret: Option<&Secret>,
    ) -> Result<CredentialRef, CredError> {
        let kind = draft.validate(secret)?;
        let old = self.get(id).cloned().ok_or(CredError::NotFound)?;
        self.unique_label(draft.label.trim(), Some(id))?;
        if secret.is_none() && kind != old.kind {
            return Err(CredError::Invalid(format!(
                "kind changed · enter the new {}",
                kind.secret_title().to_ascii_lowercase()
            )));
        }
        if secret.is_none() && kind.secret_required() && !old.has_secret {
            return Err(CredError::Invalid(format!(
                "{} is empty",
                kind.secret_title().to_ascii_lowercase()
            )));
        }
        let mut r = old.clone();
        r.label = draft.label.trim().to_owned();
        r.kind = kind;
        r.username.clone_from(&draft.username);
        r.domain.clone_from(&draft.domain);
        r.key_file = (kind == super::CredKind::KeyFile).then(|| draft.key_file.trim().to_owned());
        r.hosts = draft.host_list();
        r.updated = crate::project::manifest::now_rfc3339();
        if let Some(s) = secret {
            if s.is_empty() {
                self.backend.delete(&self.account(id))?;
            } else {
                self.backend.set(&self.account(id), s)?;
            }
            r.has_secret = !s.is_empty();
        }
        let next: Vec<CredentialRef> = self
            .refs
            .iter()
            .map(|x| if x.id == id { r.clone() } else { x.clone() })
            .collect();
        write(&self.path, &next)?;
        self.refs = next;
        tracing::info!(credential = %id, secret_changed = secret.is_some(), "credential edited");
        Ok(r)
    }

    /// Deletes credential `id`: its keychain entry, then its reference.
    pub fn delete(&mut self, id: CredentialId) -> Result<Deleted, CredError> {
        let r = self.get(id).cloned().ok_or(CredError::NotFound)?;
        let keychain = if r.has_secret {
            self.backend.delete(&self.account(id))
        } else {
            Ok(())
        };
        let next: Vec<CredentialRef> = self.refs.iter().filter(|x| x.id != id).cloned().collect();
        write(&self.path, &next)?;
        self.refs = next;
        tracing::info!(credential = %id, keychain_removed = keychain.is_ok(), "credential deleted");
        Ok(Deleted {
            credential: r,
            keychain,
        })
    }

    /// Reads credential `id`'s secret and drops it: proves the keychain
    /// is unlocked (it may prompt) and holds the entry.
    pub fn test_unlock(&self, id: CredentialId) -> Result<(), CredError> {
        self.secret(id).map(drop)
    }

    /// Credential `id`'s secret, for a job (an empty one for a key file
    /// without passphrase).
    pub fn secret(&self, id: CredentialId) -> Result<Secret, CredError> {
        let r = self.get(id).ok_or(CredError::NotFound)?;
        if !r.has_secret {
            return Ok(Secret::new(String::new()));
        }
        self.backend.get(&self.account(id))
    }

    /// The references Coven may sync: none unless `include` (the user's
    /// explicit choice), and then references only (CO3/CO5 hook).
    pub fn coven_references(&self, include: bool) -> Vec<super::CovenCredentialRef> {
        if !include {
            return Vec::new();
        }
        self.refs
            .iter()
            .map(CredentialRef::coven_reference)
            .collect()
    }

    fn unique_label(&self, label: &str, except: Option<CredentialId>) -> Result<(), CredError> {
        if self
            .refs
            .iter()
            .any(|r| Some(r.id) != except && r.label.eq_ignore_ascii_case(label))
        {
            return Err(CredError::Invalid(format!(
                "a credential named {label:?} exists"
            )));
        }
        Ok(())
    }
}

fn read(path: &Path) -> Result<Vec<CredentialRef>, CredError> {
    let bytes = match fsutil::read_bounded(path, MAX_FILE) {
        Ok(b) => b,
        Err(fsutil::ReadError::NotFound) => return Ok(Vec::new()),
        Err(e) => return Err(CredError::Store(format!("{}: {e:?}", path.display()))),
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| CredError::Store(format!("{} is not UTF-8", path.display())))?;
    let file: File = toml::from_str(text)
        .map_err(|e| CredError::Store(format!("{}: {}", path.display(), e.message())))?;
    if file.format != FORMAT {
        return Err(CredError::Store(format!(
            "{}: unknown format \"{}\"",
            path.display(),
            crate::assets::validate::preview(&file.format, 40)
        )));
    }
    let mut out: Vec<CredentialRef> = Vec::new();
    for r in file.credentials.into_iter().take(MAX_CREDENTIALS) {
        // A hand-edited entry must pass the same checks as the form.
        let draft = CredentialDraft::of(&r);
        if draft.validate(None).is_err() || out.iter().any(|x| x.id == r.id) {
            tracing::warn!(credential = %r.id, "skipping an invalid credential reference");
            continue;
        }
        out.push(r);
    }
    Ok(out)
}

fn write(path: &Path, refs: &[CredentialRef]) -> Result<(), CredError> {
    let file = File {
        format: FORMAT.to_owned(),
        credentials: refs.to_vec(),
    };
    let text = toml::to_string(&file).map_err(|e| CredError::Store(e.to_string()))?;
    let body = format!(
        "# hexe credential references. Secrets are in the OS keychain, never here.\n{text}"
    );
    fsutil::write_bounded(path, body.as_bytes(), MAX_FILE)
        .map_err(|e| CredError::Store(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::super::backend::MemoryBackend;
    use super::super::CredKind;
    use super::*;

    const CANARY: &str = "CANARY-s6-hunter2";

    fn draft(label: &str) -> CredentialDraft {
        CredentialDraft {
            label: label.into(),
            kind: Some(CredKind::Password),
            username: "admin".into(),
            domain: "CORP".into(),
            key_file: String::new(),
            hosts: "192.0.2.10".into(),
        }
    }

    fn store(dir: &Path) -> (CredStore, Arc<MemoryBackend>) {
        let mem = Arc::new(MemoryBackend::new());
        let s = CredStore::open(dir.join(CREDS_FILE), "proj", mem.clone()).unwrap();
        (s, mem)
    }

    #[test]
    fn secrets_stay_in_the_keychain_and_refs_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mem) = store(dir.path());
        let r = s.add(&draft("lab"), &Secret::new(CANARY)).unwrap();
        assert_eq!(mem.accounts(), [format!("proj/{}", r.id)]);
        let text = std::fs::read_to_string(dir.path().join(CREDS_FILE)).unwrap();
        assert!(!text.contains(CANARY), "{text}");
        assert!(text.contains("hexe.credentials/v1") && text.contains("admin"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(CREDS_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(!format!("{s:?} {r:?}").contains(CANARY));
        assert_eq!(s.secret(r.id).unwrap().expose(), CANARY);
        s.test_unlock(r.id).unwrap();

        // Reopened: same refs, secret still found.
        let s2 = CredStore::open(dir.path().join(CREDS_FILE), "proj", mem.clone()).unwrap();
        assert_eq!(s2.list(), s.list());
        assert_eq!(s2.secret(r.id).unwrap().expose(), CANARY);

        // Another project never sees it.
        let other = CredStore::open(dir.path().join(CREDS_FILE), "other", mem.clone()).unwrap();
        assert_eq!(other.secret(r.id).unwrap_err(), CredError::Missing);
    }

    /// QA-2906: a secret is never read as another kind. A kind change
    /// without a secret is refused and changes nothing; with one, the
    /// keychain holds the new secret only; a key file without a passphrase
    /// leaves no entry behind.
    #[test]
    fn a_kind_change_never_keeps_the_stored_secret() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mem) = store(dir.path());
        let r = s.add(&draft("lab"), &Secret::new(CANARY)).unwrap();
        let account = format!("proj/{}", r.id);
        for kind in [CredKind::NtlmHash, CredKind::Token, CredKind::KeyFile] {
            let mut d = draft("lab");
            d.kind = Some(kind);
            d.key_file = "/home/u/.ssh/id".into();
            let e = s.update(r.id, &d, None).unwrap_err();
            assert!(
                matches!(&e, CredError::Invalid(m) if m.starts_with("kind changed · enter the new ")),
                "{kind:?}: {e}"
            );
            assert_eq!(s.get(r.id).unwrap().kind, CredKind::Password);
            assert_eq!(s.secret(r.id).unwrap().expose(), CANARY);
        }
        // The same kind keeps it, as before.
        s.update(r.id, &draft("lab"), None).unwrap();
        assert_eq!(s.secret(r.id).unwrap().expose(), CANARY);

        let mut d = draft("lab");
        d.kind = Some(CredKind::Token);
        let e = s.update(r.id, &d, Some(&Secret::new("tok"))).unwrap();
        assert_eq!(e.kind, CredKind::Token);
        assert_eq!(s.secret(r.id).unwrap().expose(), "tok");
        assert_eq!(mem.accounts(), [account], "one entry, overwritten");

        // To a key file with no passphrase: the token is removed.
        d.kind = Some(CredKind::KeyFile);
        d.key_file = "/home/u/.ssh/id".into();
        let e = s.update(r.id, &d, Some(&Secret::new(""))).unwrap();
        assert_eq!(e.kind, CredKind::KeyFile);
        assert!(!e.has_secret);
        assert!(mem.accounts().is_empty(), "{:?}", mem.accounts());
    }

    #[test]
    fn edit_delete_and_failures() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mem) = store(dir.path());
        let r = s.add(&draft("lab"), &Secret::new("one")).unwrap();
        assert!(
            s.add(&draft("LAB"), &Secret::new("x")).is_err(),
            "unique label"
        );
        let mut d = draft("lab2");
        d.username = "root".into();
        let e = s.update(r.id, &d, None).unwrap();
        assert_eq!(e.username, "root");
        assert_eq!(s.secret(r.id).unwrap().expose(), "one");
        s.update(r.id, &d, Some(&Secret::new("two"))).unwrap();
        assert_eq!(s.secret(r.id).unwrap().expose(), "two");

        mem.fail_with(Some(CredError::Locked("prompt dismissed".into())));
        assert!(matches!(s.test_unlock(r.id), Err(CredError::Locked(_))));
        assert!(s.add(&draft("x"), &Secret::new("y")).is_err());
        assert_eq!(s.list().len(), 1, "a failed keychain write adds nothing");
        let gone = s.delete(r.id).unwrap();
        assert!(gone.keychain.is_err(), "reported, ref removed anyway");
        assert!(s.list().is_empty());
        mem.fail_with(None);
        let r = s.add(&draft("y"), &Secret::new("z")).unwrap();
        assert!(s.delete(r.id).unwrap().keychain.is_ok());
        assert!(mem
            .accounts()
            .iter()
            .all(|a| !a.ends_with(&r.id.to_string())));
        assert_eq!(s.delete(r.id).unwrap_err(), CredError::NotFound);
    }

    #[test]
    fn coven_gets_nothing_unless_included() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = store(dir.path());
        s.add(&draft("lab"), &Secret::new(CANARY)).unwrap();
        assert!(s.coven_references(false).is_empty());
        let refs = s.coven_references(true);
        assert_eq!(refs.len(), 1);
        assert!(!format!("{refs:?}").contains(CANARY));
    }

    #[test]
    fn bad_files_are_refused_or_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDS_FILE);
        let mem: Arc<dyn SecretBackend> = Arc::new(MemoryBackend::new());
        std::fs::write(&path, "format = \"other\"\n").unwrap();
        assert!(CredStore::open(&path, "p", mem.clone()).is_err());
        let (s, note) = CredStore::open_or_quarantine(&path, "p", mem.clone());
        assert!(s.list().is_empty());
        assert!(note.unwrap().contains("moved aside"));
        assert!(!path.exists());
        // A hand-edited invalid entry is skipped, the rest kept.
        std::fs::write(
            &path,
            format!(
                "format = \"{FORMAT}\"\n[[credential]]\nid = \"{}\"\nlabel = \"ok\"\nkind = \"token\"\n\
                 [[credential]]\nid = \"{}\"\nlabel = \"bad\"\nkind = \"password\"\nusername = \"-oX\"\n",
                "a".repeat(32),
                "b".repeat(32)
            ),
        )
        .unwrap();
        let s = CredStore::open(&path, "p", mem).unwrap();
        assert_eq!(s.list().len(), 1);
        assert_eq!(s.list()[0].label, "ok");
    }
}
