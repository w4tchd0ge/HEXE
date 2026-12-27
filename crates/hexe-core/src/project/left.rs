//! `<project>/left.json`: where the user left the project.
//!
//! ```json
//! {"format": "hexe.left", "version": 1, "view": "traffic.proxy",
//!  "opened_ms": 1, "closed_ms": 2, "hits_seen": 7}
//! ```
//!
//! HEXE opens a project in the view it was left in, and one line says what
//! waits there (`docs/ux/no-dashboard.md`). The file holds a view's name
//! and three numbers, nothing captured. It is written on change (a crash
//! must not lose it), atomically and owner-only. It is a convenience, so
//! nothing about it is an error for the user: a missing, corrupt, too
//! large or too new file reads as "not known", and the project opens in
//! Traffic.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::fsutil;

/// The file's name inside a project directory.
pub const LEFT_FILE: &str = "left.json";
/// The `format` value of the file.
pub const FORMAT: &str = "hexe.left";
/// The file version this build writes.
pub const VERSION: u32 = 1;
/// Largest file read (bytes).
pub const MAX_LEFT_FILE: u64 = 4 * 1024;
/// Longest view name kept (bytes, ASCII).
pub const MAX_VIEW: usize = 64;

/// Where the project was left, and up to what the user had seen it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LeftOff {
    /// The view that was open, by the name the app gave it.
    pub view: String,
    /// When the project was opened (Unix ms).
    pub opened_ms: u64,
    /// When it was closed in good order (Unix ms); 0 while it is open and
    /// after a crash.
    pub closed_ms: u64,
    /// The newest Oracle hit the user had a chance to see (its arrival
    /// number, so no clock is compared).
    pub hits_seen: Option<i64>,
}

#[derive(Serialize)]
struct Out<'a> {
    format: &'a str,
    version: u32,
    #[serde(flatten)]
    left: &'a LeftOff,
}

#[derive(Deserialize)]
struct In {
    format: String,
    version: u32,
    #[serde(flatten)]
    left: LeftOff,
}

/// Decodes file contents; `None` for anything this build cannot use.
pub fn decode(bytes: &[u8]) -> Option<LeftOff> {
    if bytes.len() as u64 > MAX_LEFT_FILE {
        return None;
    }
    let file: In = serde_json::from_slice(bytes).ok()?;
    if file.format != FORMAT || file.version > VERSION {
        return None;
    }
    let mut left = file.left;
    if !valid_view(&left.view) {
        left.view.clear();
    }
    left.hits_seen = left.hits_seen.map(|n| n.max(0));
    Some(left)
}

/// Whether `view` can be a view's name: short, ASCII, no signs beyond
/// `.`, `_` and `-`.
fn valid_view(view: &str) -> bool {
    view.len() <= MAX_VIEW
        && view
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Encodes `left` as file contents.
pub fn encode(left: &LeftOff) -> Vec<u8> {
    let mut left = left.clone();
    if !valid_view(&left.view) {
        left.view.clear();
    }
    // Strings and integers only: this cannot fail, and an empty file reads
    // as "not known".
    serde_json::to_vec(&Out {
        format: FORMAT,
        version: VERSION,
        left: &left,
    })
    .unwrap_or_default()
}

/// Reads `path`; `None` when it is missing or cannot be used (logged).
/// The next write replaces such a file.
pub fn load(path: &Path) -> Option<LeftOff> {
    let bytes = match fsutil::read_bounded(path, MAX_LEFT_FILE) {
        Ok(b) => b,
        Err(fsutil::ReadError::NotFound) => return None,
        Err(e) => {
            tracing::warn!(error = ?e, "where the project was left is not readable");
            return None;
        }
    };
    let left = decode(&bytes);
    if left.is_none() {
        tracing::warn!("where the project was left is not known: left.json does not parse");
    }
    left
}

/// Writes `left` to `path` (atomic, 0600).
pub fn save(path: &Path, left: &LeftOff) -> std::io::Result<()> {
    fsutil::write_atomic(path, &encode(left))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sample() -> LeftOff {
        LeftOff {
            view: "traffic.proxy".to_owned(),
            opened_ms: 10,
            closed_ms: 20,
            hits_seen: Some(7),
        }
    }

    #[test]
    fn it_round_trips_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LEFT_FILE);
        assert_eq!(load(&path), None);
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path), Some(sample()));
    }

    #[test]
    fn files_it_cannot_use_read_as_not_known() {
        let newer = br#"{"format":"hexe.left","version":2,"view":"x"}"#;
        let other = br#"{"format":"hexe.recast","version":1,"view":"x"}"#;
        for bytes in [
            &b""[..],
            b"{",
            b"null",
            b"\xff\xfe\x00",
            newer,
            other,
            &vec![b' '; 5000][..],
        ] {
            assert_eq!(decode(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn a_hostile_view_name_is_dropped() {
        let long = "a".repeat(MAX_VIEW + 1);
        for view in ["\u{1b}[31m", "../x", "a b", long.as_str()] {
            let left = LeftOff {
                view: view.to_owned(),
                ..sample()
            };
            assert_eq!(decode(&encode(&left)).unwrap().view, "", "{view:?}");
            let raw = serde_json::json!({"format": FORMAT, "version": 1, "view": view});
            let raw = serde_json::to_vec(&raw).unwrap();
            assert_eq!(decode(&raw).unwrap().view, "", "{view:?}");
        }
    }

    #[test]
    fn missing_and_unknown_fields_are_fine() {
        let left = decode(br#"{"format":"hexe.left","version":1,"later":[1]}"#).unwrap();
        assert_eq!(left, LeftOff::default());
    }

    proptest! {
        #[test]
        fn decoding_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
            let _ = decode(&bytes);
        }
    }
}
