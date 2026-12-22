//! The `hexe:transmutation:v1:` share string (spec §7 sharing scheme): a
//! recipe's TOML bytes, gzip-compressed then base64-encoded behind a typed
//! prefix. The same `gzip → base64 → typed-prefix` shape the check share
//! string ([`crate::scanner::share`], `hexe:check:v1:`) uses, so a recipe is
//! shareable — or handed back by the Apprentice — as one copy-pasteable token
//! the operator imports.
//!
//! Decoding caps the inflated size so a crafted token cannot expand without
//! bound (zip-bomb safe); the decoded bytes are then handed to the ordinary
//! [`Recipe::from_toml`](super::Recipe::from_toml) loader, which applies its
//! own parse limits and validation.

use std::io::{Read, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;

use crate::ops::{OpLookup, OpRegistry};

use super::{Recipe, RecipeErrors, Secrets};

/// The typed prefix of a shared recipe (transmutation chain).
pub const PREFIX: &str = "hexe:transmutation:v1:";

/// Largest decoded (inflated) recipe a share string may expand to.
const MAX_DECODED: usize = 1 << 20;

/// Why a share string could not be decoded.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShareError {
    /// The string did not start with [`PREFIX`].
    #[error("not a `{PREFIX}…` transmutation share string")]
    BadPrefix,
    /// The base64 payload did not decode.
    #[error("invalid base64 in share string")]
    Base64,
    /// The gzip stream was malformed or truncated.
    #[error("invalid gzip stream in share string")]
    Gzip,
    /// The inflated recipe exceeded [`MAX_DECODED`].
    #[error("shared recipe is too large once decoded (over {MAX_DECODED} bytes)")]
    TooLarge,
}

/// Encodes a recipe's TOML bytes into a `hexe:transmutation:v1:` share string.
pub fn encode(toml_bytes: &[u8]) -> String {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    // Writing to an in-memory buffer cannot fail; fall back to raw on the
    // impossible error rather than panicking.
    let compressed = if encoder.write_all(toml_bytes).is_ok() {
        encoder.finish().unwrap_or_default()
    } else {
        Vec::new()
    };
    format!("{PREFIX}{}", STANDARD.encode(compressed))
}

/// Encodes a validated [`Recipe`] into a share string, **with every secret
/// argument withheld** (a placeholder the importer fills in).
pub fn encode_recipe(recipe: &Recipe) -> String {
    encode_recipe_with(recipe, &OpRegistry::installed(), Secrets::Strip)
}

/// [`encode_recipe`] against the operations `ops` holds; `Secrets::Include`
/// keeps the secrets (the operator's explicit choice).
pub fn encode_recipe_with(recipe: &Recipe, ops: &dyn OpLookup, secrets: Secrets) -> String {
    // A process step travels switched off (PT-L3.3).
    let recipe = recipe.with_process_steps_off();
    match secrets {
        Secrets::Strip => encode(&recipe.without_secrets(ops).to_toml()),
        Secrets::Include => encode(&recipe.to_toml()),
    }
}

/// Decodes a `hexe:transmutation:v1:` share string back to the recipe's TOML
/// bytes, enforcing the inflated-size cap. Never panics.
pub fn decode(share: &str) -> Result<Vec<u8>, ShareError> {
    let b64 = share.strip_prefix(PREFIX).ok_or(ShareError::BadPrefix)?;
    let compressed = STANDARD
        .decode(b64.trim())
        .map_err(|_| ShareError::Base64)?;
    let mut decoder = GzDecoder::new(compressed.as_slice());
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() + n > MAX_DECODED {
                    return Err(ShareError::TooLarge);
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(_) => return Err(ShareError::Gzip),
        }
    }
    Ok(out)
}

/// Decodes a share string and parses it as a validated recipe. A withheld
/// secret stays a placeholder ([`Recipe::missing_secrets`]).
pub fn decode_recipe(share: &str) -> Result<Recipe, DecodeError> {
    decode_recipe_with(share, &OpRegistry::installed())
}

/// [`decode_recipe`] against the operations `ops` holds.
pub fn decode_recipe_with(share: &str, ops: &dyn OpLookup) -> Result<Recipe, DecodeError> {
    let bytes = decode(share).map_err(DecodeError::Share)?;
    // A process step arrives off and unapproved, however it was written
    // (PT-L3.3).
    Recipe::from_toml_with(&bytes, ops)
        .map(|r| r.with_process_steps_off())
        .map_err(DecodeError::Recipe)
}

/// Either the share framing or the recipe content was rejected.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// The `hexe:transmutation:v1:` framing was invalid.
    #[error(transparent)]
    Share(ShareError),
    /// The decoded bytes were not a valid recipe.
    #[error(transparent)]
    Recipe(RecipeErrors),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{Recipe, RecipeOp};

    fn sample() -> Recipe {
        let mut r = Recipe::new("double-url-upper");
        r.operations.push(RecipeOp::new("url-encode"));
        r.operations.push(RecipeOp::new("upper-case"));
        r
    }

    #[test]
    fn round_trips_through_a_share_string() {
        let recipe = sample();
        let share = encode_recipe(&recipe);
        assert!(share.starts_with(PREFIX));
        let back = decode_recipe(&share).expect("valid share");
        assert_eq!(back, recipe);
    }

    #[test]
    fn rejects_a_foreign_prefix() {
        assert_eq!(decode("hexe:check:v1:AAAA"), Err(ShareError::BadPrefix));
        assert_eq!(decode("not a token"), Err(ShareError::BadPrefix));
    }

    #[test]
    fn rejects_bad_base64_and_gzip() {
        assert_eq!(decode(&format!("{PREFIX}!!!!")), Err(ShareError::Base64));
        let not_gzip = format!("{PREFIX}{}", STANDARD.encode(b"not gzip"));
        assert_eq!(decode(&not_gzip), Err(ShareError::Gzip));
    }
}
