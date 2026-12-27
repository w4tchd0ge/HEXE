//! Persisted client state: everything needed to restore a client after a
//! restart and keep receiving (and decrypting) its interactions.
//!
//! [`ClientState`] is the unit K4 persists with the project. It holds the
//! [`SecretKey`] plus backend-specific material in [`BackendState`] (for
//! interactsh: the server it registered with, the poll secret and the RSA
//! private key that unwraps the per-client AES key). All of it is a
//! credential: `Debug` redacts the secrets, bytes serialise as base64, and
//! the owning project file must be owner-only (K8 threat model).

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroize;

use super::SecretKey;

/// Secret bytes: redacted `Debug`, base64 serde, constant-time equality,
/// zeroed on drop.
#[derive(Clone, Default)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Wraps `bytes`.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// The raw bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Number of bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no bytes.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl PartialEq for SecretBytes {
    fn eq(&self, other: &Self) -> bool {
        // Length is not secret; the contents are compared without early exit.
        if self.0.len() != other.0.len() {
            return false;
        }
        let diff = self
            .0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        std::hint::black_box(diff) == 0
    }
}

impl Eq for SecretBytes {}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretBytes(<redacted {} bytes>)", self.0.len())
    }
}

impl Serialize for SecretBytes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut encoded = STANDARD.encode(&self.0);
        let out = s.serialize_str(&encoded);
        encoded.zeroize();
        out
    }
}

impl<'de> Deserialize<'de> for SecretBytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut s = String::deserialize(d)?;
        let decoded = STANDARD.decode(s.trim().as_bytes());
        s.zeroize();
        // No decoder detail: it can quote a symbol of the secret.
        decoded
            .map(Self)
            .map_err(|_| D::Error::custom("secret bytes are not valid base64"))
    }
}

/// Backend-specific state of a client.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
#[non_exhaustive]
pub enum BackendState {
    /// No backend state (memory / disabled backends; K3 derives everything
    /// from the key).
    #[default]
    None,
    /// A client registered with an interactsh server.
    Interactsh {
        /// The server's base URL as configured when registering
        /// (e.g. `https://oast.example`).
        server_url: String,
        /// The poll secret sent with every poll (a UUID string).
        secret_uuid: String,
        /// The client's RSA private key, PKCS#8 DER.
        rsa_private_key_pkcs8: SecretBytes,
    },
    /// A client of a `hexe-oracle` server (K3): everything else derives
    /// from the key.
    HexeOracle {
        /// The server's base URL as configured when registering.
        server_url: String,
    },
    /// A client of a plugin's Oracle provider (PC7): the key is hexe's,
    /// the provider names the payload domain.
    Plugin {
        /// The plugin id.
        plugin: String,
        /// The provider's name within the plugin.
        name: String,
        /// The payload domain the provider named for this client.
        domain: String,
    },
}

impl BackendState {
    /// Short backend name for messages (`none`, `interactsh`).
    pub fn name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Interactsh { .. } => "interactsh",
            Self::HexeOracle { .. } => "hexe-oracle",
            Self::Plugin { .. } => "plugin",
        }
    }
}

impl fmt::Debug for BackendState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Interactsh {
                server_url,
                rsa_private_key_pkcs8,
                ..
            } => f
                .debug_struct("Interactsh")
                .field("server_url", server_url)
                .field("secret_uuid", &"<redacted>")
                .field("rsa_private_key_pkcs8", rsa_private_key_pkcs8)
                .finish(),
            Self::HexeOracle { server_url } => f
                .debug_struct("HexeOracle")
                .field("server_url", server_url)
                .finish(),
            Self::Plugin {
                plugin,
                name,
                domain,
            } => f
                .debug_struct("Plugin")
                .field("plugin", plugin)
                .field("name", name)
                .field("domain", domain)
                .finish(),
        }
    }
}

/// Everything needed to restore a client (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientState {
    /// The client's secret key (payload partition).
    pub key: SecretKey,
    /// Backend-specific material.
    #[serde(default)]
    pub backend: BackendState,
}

impl ClientState {
    /// State with only a key (no backend material).
    pub fn new(key: SecretKey) -> Self {
        Self {
            key,
            backend: BackendState::None,
        }
    }

    /// What tells this client from any other: a hash over all of it (the
    /// key and the backend's material), which reveals neither. HEXE keeps it
    /// on the machine that made the client, so a client that came with a
    /// project folder is noticed (QA-3105).
    pub fn fingerprint(&self) -> Option<String> {
        let all = serde_json::to_vec(self).ok()?;
        Some(crate::project::consent::fingerprint(&[
            b"oracle-client",
            &all,
        ]))
    }
}

impl From<SecretKey> for ClientState {
    fn from(key: SecretKey) -> Self {
        Self::new(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interactsh_state() -> ClientState {
        ClientState {
            key: SecretKey::from_bytes(&[0x11; 32]).unwrap(),
            backend: BackendState::Interactsh {
                server_url: "https://oast.example".into(),
                secret_uuid: "0b5e2c6a-6d3c-4f1e-9a51-1f0c2b7d8e9f".into(),
                rsa_private_key_pkcs8: SecretBytes::new(vec![0xde, 0xad, 0xbe, 0xef]),
            },
        }
    }

    /// QA-3105: every part of a client counts, and the text names none.
    #[test]
    fn a_fingerprint_covers_the_key_and_the_backend_material() {
        let base = interactsh_state();
        let print = |s: &ClientState| s.fingerprint().unwrap();
        assert_eq!(print(&base), print(&interactsh_state()));
        let mut key = interactsh_state();
        key.key = SecretKey::from_bytes(&[0x12; 32]).unwrap();
        let mut backend = interactsh_state();
        backend.backend = BackendState::HexeOracle {
            server_url: "https://oast.example".into(),
        };
        assert_ne!(print(&base), print(&key));
        assert_ne!(print(&base), print(&backend));
        assert!(!print(&base).contains(&base.key.to_base64()));
    }

    #[test]
    fn serde_round_trip_with_base64_bytes() {
        let state = interactsh_state();
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"backend\":\"interactsh\""), "{json}");
        assert!(json.contains("\"3q2+7w==\""), "{json}");
        let back: ClientState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, state);

        let plain = ClientState::new(SecretKey::from_bytes(&[2; 32]).unwrap());
        let json = serde_json::to_string(&plain).unwrap();
        let back: ClientState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, plain);
        // A bare key (no `backend` field) restores as `None`.
        let key_only = format!(r#"{{"key":"{}"}}"#, plain.key.to_base64());
        let back: ClientState = serde_json::from_str(&key_only).unwrap();
        assert_eq!(back.backend, BackendState::None);
        // And through TOML (project files).
        let toml = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<ClientState>(&toml).unwrap(), state);
    }

    #[test]
    fn debug_redacts_secrets() {
        let state = interactsh_state();
        let BackendState::Interactsh { secret_uuid, .. } = &state.backend else {
            unreachable!()
        };
        for dbg in [format!("{state:?}"), format!("{state:#?}")] {
            assert!(!dbg.contains(secret_uuid.as_str()), "{dbg}");
            assert!(!dbg.contains("222"), "{dbg}"); // 0xde
            assert!(!dbg.contains("3q2+7w"), "{dbg}");
            assert!(!dbg.contains(&state.key.to_base64()), "{dbg}");
            assert!(dbg.contains("https://oast.example"), "{dbg}");
            assert!(dbg.contains("<redacted"), "{dbg}");
        }
    }

    #[test]
    fn bad_bytes_are_errors_without_echo() {
        let json = serde_json::to_string(&interactsh_state())
            .unwrap()
            .replace("3q2+7w==", "3q2+7w!!");
        let err = serde_json::from_str::<ClientState>(&json)
            .unwrap_err()
            .to_string();
        assert!(!err.contains("3q2"), "{err}");
        let unknown =
            r#"{"key":"ERERERERERERERERERERERERERERERERERERERERERE=","backend":{"backend":"x"}}"#;
        assert!(serde_json::from_str::<ClientState>(unknown).is_err());
    }

    #[test]
    fn secret_bytes_eq() {
        let a = SecretBytes::new(vec![1, 2, 3]);
        assert_eq!(a, a.clone());
        assert_ne!(a, SecretBytes::new(vec![1, 2, 4]));
        assert_ne!(a, SecretBytes::new(vec![1, 2]));
        assert_eq!(a.len(), 3);
        assert!(!a.is_empty());
        assert_eq!(BackendState::None.name(), "none");
        assert_eq!(interactsh_state().backend.name(), "interactsh");
    }
}
