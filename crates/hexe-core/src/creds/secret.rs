//! [`Secret`]: a credential's secret value in memory.

use std::fmt;

use zeroize::Zeroizing;

/// Longest secret accepted (bytes): passwords, hashes and tokens are far
/// shorter; the bound keeps a pasted file out of the keychain.
pub const MAX_SECRET: usize = 64 * 1024;

/// A secret value. Wiped from memory on drop; `Debug` prints no part of
/// it; no `Display`, `Serialize` or `PartialEq` (so it cannot reach a log
/// line, a file or an assertion message by accident). Read it with
/// [`Secret::expose`] only where it is handed to the keychain or a tool.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Wraps `value`.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The value. Never log or show it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether it is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Its length in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(«redacted»)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_value() {
        let s = Secret::new("CANARY-hunter2");
        let shown = format!("{s:?} {:?} {:#?}", Some(&s), vec![s.clone()]);
        assert!(!shown.contains("CANARY"), "{shown}");
        assert_eq!(s.expose(), "CANARY-hunter2");
        assert_eq!(s.len(), 14);
        assert!(!s.is_empty());
    }
}
