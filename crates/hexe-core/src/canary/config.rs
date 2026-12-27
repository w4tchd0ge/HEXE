//! `canary.toml`: the plaintext/git-friendly canary definitions (spec §3, §10).
//!
//! Definitions belong with scope and recipes in the engagement repo — small,
//! diffable, shareable — so they live in a TOML file, not the traffic DB. Hits
//! are a view derived over the history store and never written here.
//!
//! ```toml
//! [[canary]]
//! id = "cnry_7fQ2xZabcd"
//! label = "admin-id-probe"
//! active = true
//! match = ["defaults", "base64 -> url-encode"]
//! oast = "c9tq…"   # optional (BX7): the Oracle payload planted with it
//! ```
//!
//! The `match` list names match-set forms: the `defaults` preset (the eight
//! [`preset_forms`](super::preset_forms)) and/or transmutation chains written as
//! `step -> step`. Loading is lenient — an unresolvable spec is dropped with a
//! log line, never a hard failure — so a config written by a newer hexe still
//! opens.

use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::project::fsutil::{self, ReadError};
use crate::transmuter::{
    Base64Variant, Chain, HtmlEncodeMode, Transform, UnicodeEscapeMode, UrlEncodeMode,
};

use super::{preset_forms, Canary, CanaryId, MatchForm};
use crate::oast::PayloadId;

/// File name in the project directory.
pub const CANARY_FILE: &str = "canary.toml";

/// Largest `canary.toml` written (definitions are tiny).
pub const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Largest `canary.toml` read: earlier builds wrote one over
/// [`MAX_FILE_BYTES`], and it must still load (CRASHFILES-7).
pub const MAX_FILE_BYTES_READ: u64 = 1024 * 1024;

/// The `defaults` preset keyword.
pub const DEFAULTS: &str = "defaults";

/// One canary's on-disk form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanaryConfig {
    /// The `cnry_…` token.
    pub id: String,
    /// Human label.
    #[serde(default)]
    pub label: String,
    /// Whether it matches new traffic.
    #[serde(default = "default_true")]
    pub active: bool,
    /// Match-set form specs (`defaults`, chain strings).
    #[serde(rename = "match", default)]
    pub match_specs: Vec<String>,
    /// The Oracle payload id paired with it (BX7, G6), if any. A value that
    /// is not a payload id is dropped with a log line when loading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oast: Option<String>,
}

fn default_true() -> bool {
    true
}

/// The whole file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanaryFile {
    /// The canaries, in file order.
    #[serde(rename = "canary", default)]
    pub canaries: Vec<CanaryConfig>,
}

/// Errors reading or writing `canary.toml`.
#[derive(Debug, Error)]
pub enum FileError {
    /// The file is larger than [`MAX_FILE_BYTES_READ`].
    #[error("canary.toml is too large ({0} bytes)")]
    TooLarge(u64),
    /// The file is not valid TOML / has the wrong shape.
    #[error("canary.toml is not valid: {0}")]
    Corrupt(String),
    /// An I/O error.
    #[error("canary.toml I/O error: {0}")]
    Io(String),
}

impl CanaryConfig {
    /// Serialises a runtime [`Canary`], collapsing the leading preset to
    /// `defaults` sugar when the forms begin with it.
    pub fn from_canary(canary: &Canary) -> Self {
        let preset = preset_forms();
        let mut specs = Vec::new();
        let rest =
            if canary.forms.len() >= preset.len() && canary.forms[..preset.len()] == preset[..] {
                specs.push(DEFAULTS.to_owned());
                &canary.forms[preset.len()..]
            } else {
                &canary.forms[..]
            };
        for form in rest {
            specs.push(form.label.clone());
        }
        Self {
            id: canary.id.to_string(),
            label: canary.label.clone(),
            active: canary.active,
            match_specs: specs,
            oast: canary.oast.as_ref().map(|p| p.as_str().to_owned()),
        }
    }

    /// Resolves to a runtime [`Canary`]; `None` if the id is not a valid token.
    /// Unresolvable form specs are skipped; a canary left with no forms gets the
    /// raw form so it still matches its own token.
    pub fn to_canary(&self) -> Option<Canary> {
        let id = CanaryId::parse(&self.id).ok()?;
        let mut forms = Vec::new();
        for spec in &self.match_specs {
            match resolve_spec(spec) {
                Some(mut fs) => forms.append(&mut fs),
                None => tracing::warn!(spec = %spec, "canary: unresolvable match form, skipped"),
            }
        }
        if forms.is_empty() {
            forms.push(MatchForm::raw());
        }
        Some(Canary {
            id,
            label: self.label.clone(),
            active: self.active,
            forms,
            // A canary read from `canary.toml` is a user canary; scan-owned
            // tracer canaries (SC8.c) are never written there.
            owner: None,
            oast: self
                .oast
                .as_deref()
                .and_then(|p| match PayloadId::parse(p) {
                    Ok(id) => Some(id),
                    Err(_) => {
                        tracing::warn!("canary: `oast` is not an Oracle payload id, unpaired");
                        None
                    }
                }),
        })
    }
}

/// Expands one match spec into forms: `defaults` → the preset, else one chain.
pub fn resolve_spec(spec: &str) -> Option<Vec<MatchForm>> {
    let spec = spec.trim();
    if spec.eq_ignore_ascii_case(DEFAULTS) {
        return Some(preset_forms());
    }
    let mut steps = Vec::new();
    for token in spec.split("->") {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        steps.extend(resolve_token(token)?);
    }
    // An all-empty spec (e.g. "raw") is the identity form.
    Some(vec![MatchForm::new(spec, Chain::new(steps))])
}

/// Maps one chain step name to its transform(s). Accepts the preset names, a
/// few aliases, and any [`Transform::id`].
fn resolve_token(token: &str) -> Option<Vec<Transform>> {
    let t = token.to_ascii_lowercase();
    let out = match t.as_str() {
        "raw" | "identity" | "none" => vec![],
        "url-encode" | "url_encode" | "url" => vec![Transform::UrlEncode {
            mode: UrlEncodeMode::NonUnreserved,
        }],
        "url-encode-all" | "url_encode_all" | "url-all" => vec![Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars,
        }],
        "double-url" | "double_url" | "double-url-encode" => vec![
            Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            },
            Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            },
        ],
        "base64" | "b64" => vec![Transform::Base64Encode {
            variant: Base64Variant::Standard,
        }],
        "base32" | "b32" => vec![Transform::Base32Encode],
        "hex" => vec![Transform::HexEncode],
        "html-entity" | "html" | "html_entity" => vec![Transform::HtmlEncode {
            mode: HtmlEncodeMode::AllChars,
        }],
        "unicode-escape" | "unicode" | "unicode_escape" => vec![Transform::UnicodeEscape {
            mode: UnicodeEscapeMode::AllChars,
        }],
        _ => return Transform::from_id(token).map(|t| vec![t]),
    };
    Some(out)
}

/// Decodes `canary.toml` bytes.
pub fn decode(bytes: &[u8]) -> Result<CanaryFile, FileError> {
    let text = std::str::from_utf8(bytes).map_err(|e| FileError::Corrupt(e.to_string()))?;
    toml::from_str(text).map_err(|e| FileError::Corrupt(e.to_string()))
}

/// Encodes a canary file to TOML.
pub fn encode(file: &CanaryFile) -> Result<String, FileError> {
    toml::to_string_pretty(file).map_err(|e| FileError::Corrupt(e.to_string()))
}

/// Loads canaries from `path`; a missing file yields none.
pub fn load(path: &Path) -> Result<Vec<Canary>, FileError> {
    let bytes = match fsutil::read_bounded(path, MAX_FILE_BYTES_READ) {
        Ok(b) => b,
        Err(ReadError::NotFound) => return Ok(Vec::new()),
        Err(ReadError::TooLarge(n)) => return Err(FileError::TooLarge(n)),
        Err(ReadError::NotAFile) => return Err(FileError::Io("not a regular file".into())),
        Err(ReadError::Io(e)) => return Err(FileError::Io(e.to_string())),
    };
    let file = decode(&bytes)?;
    Ok(file
        .canaries
        .iter()
        .filter_map(CanaryConfig::to_canary)
        .collect())
}

/// Writes `canaries` to `path` atomically (0600). A scan-owned canary (the
/// stored-input tracer's, SC8.c) is never written: it belongs to its scan
/// task, which keeps its plants in the task book. A file over
/// [`MAX_FILE_BYTES`] is refused with the old one untouched, unless it is no
/// larger than that one.
pub fn save(path: &Path, canaries: &[Canary]) -> Result<(), FileError> {
    let file = CanaryFile {
        canaries: canaries
            .iter()
            .filter(|c| !c.is_scan_owned())
            .map(CanaryConfig::from_canary)
            .collect(),
    };
    let text = encode(&file)?;
    fsutil::write_shrinking(path, text.as_bytes(), MAX_FILE_BYTES)
        .map_err(|e| FileError::Io(e.to_string()))
}
