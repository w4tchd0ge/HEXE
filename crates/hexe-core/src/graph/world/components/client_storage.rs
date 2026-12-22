//! A port's client-side storage as HEXE's browser captured it (BX6, G4,
//! design capability 3): `localStorage` and `sessionStorage` of the origin.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// One storage key: name, size, digest, JWT shape, and the value only after
/// "Capture values" (cut like [`super::browser_cookie::MAX_VALUE_CHARS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageKey {
    /// The key (page-reported).
    pub key: String,
    /// The value's length in bytes.
    pub size: u64,
    /// SHA-256 of the value, 64 lowercase hex.
    pub sha256: String,
    /// The value looks like a JWT.
    pub jwt: bool,
    /// The value (a secret: shown masked).
    pub value: Option<String>,
}

/// An origin's storage on its port entity. `merge` replaces: the latest
/// capture wins.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientStorage {
    /// `localStorage`.
    pub local: Vec<StorageKey>,
    /// `sessionStorage`.
    pub session: Vec<StorageKey>,
    /// When it was captured, Unix milliseconds.
    pub at_ms: i64,
}

impl Component for ClientStorage {
    const NAME: &'static str = "client_storage";
}

/// Registers [`ClientStorage`].
pub(super) fn register(r: &mut Registry) {
    r.component::<ClientStorage>().titled("Client storage");
}
