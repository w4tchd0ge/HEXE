//! Correlation: which client a hit belongs to.
//!
//! A hexe payload label is `<correlation 20><nonce 13>[<custom ≤16>]`, all
//! `[a-z0-9]` (`hexe_core::oast::payload`). The 20-char correlation id is a
//! one-way hash of the client's secret key under the frozen tag
//! `hexe-oast-correlation-v1`, so the server derives the same id from the key a
//! client authenticates with and needs no per-payload registration. This
//! module re-derives that hash (the server does not link hexe-core; a test in
//! `tests/e2e.rs` pins both derivations to each other) and finds candidate
//! labels in hostnames, request targets and SMTP text.

use ring::digest;

/// Length of a correlation id.
pub const CORRELATION_LEN: usize = 20;
/// Length of a payload id (correlation + nonce).
pub const ID_LEN: usize = 33;
/// Longest payload label (id + 16 chars of custom data).
pub const MAX_LABEL_LEN: usize = ID_LEN + 16;
/// Length of a client secret key in bytes.
pub const KEY_LEN: usize = 32;

/// The correlation-id hash tag (frozen: changing it orphans every payload).
const CORRELATION_TAG: &[u8] = b"hexe-oast-correlation-v1\0";
/// Domain separation for the stored key verifier (the server never stores
/// the key itself).
const VERIFIER_TAG: &[u8] = b"hexe-oracle-verifier-v1\0";

/// Domain separation for the access-token hash kept with stored responses.
const TOKEN_TAG: &[u8] = b"hexe-oracle-token-v1\0";

/// RFC 4648 base32hex, lower case (the `rs/xid` alphabet).
const BASE32HEX: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";

/// The correlation id of `key` (20 lower-case base32hex chars).
pub fn correlation_id(key: &[u8; KEY_LEN]) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(CORRELATION_TAG);
    ctx.update(key);
    let hash = ctx.finish();
    let mut out = base32hex(hash.as_ref().get(..12).unwrap_or_default());
    out.truncate(CORRELATION_LEN);
    out
}

/// What the server stores to recognise `key` on later polls.
pub fn verifier(key: &[u8; KEY_LEN]) -> [u8; 32] {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(VERIFIER_TAG);
    ctx.update(key);
    let hash = ctx.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(hash.as_ref());
    out
}

/// The hash that says which access token something was saved with (hex).
pub fn token_hash(token: &str) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(TOKEN_TAG);
    ctx.update(token.as_bytes());
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Constant-time equality of two verifiers (no early exit).
pub fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let diff = a
        .iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Constant-time equality of two byte strings of possibly different length
/// (the length is not secret; the contents are compared without early exit).
pub fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a
        .iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

fn base32hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32HEX[((acc >> bits) & 31) as usize]));
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(BASE32HEX[((acc << (5 - bits)) & 31) as usize]));
    }
    out
}

/// True when `id` has the shape of a correlation id.
pub fn is_correlation_shape(id: &str) -> bool {
    id.len() == CORRELATION_LEN && id.bytes().all(|b| BASE32HEX.contains(&b))
}

/// The correlation prefix of `label` if it has a payload label's shape
/// (case-folded): 33..=49 chars of `[a-z0-9]` whose first 20 are base32hex.
pub fn label_correlation(label: &[u8]) -> Option<String> {
    if label.len() < ID_LEN || label.len() > MAX_LABEL_LEN {
        return None;
    }
    if !label.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let lower: String = label
        .get(..CORRELATION_LEN)?
        .iter()
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect();
    is_correlation_shape(&lower).then_some(lower)
}

/// The payload `host` names: the label left of `domain`, as its correlation
/// id and the 13 characters after it (case-folded; more labels may stand
/// left of it). `None` for the domain itself, its other names and any other
/// host.
pub fn host_payload(host: &str, domain: &str) -> Option<(String, String)> {
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let left = host.strip_suffix(domain)?.strip_suffix('.')?;
    let label = left.rsplit('.').next()?;
    let correlation = label_correlation(label.as_bytes())?;
    let id = label.get(CORRELATION_LEN..ID_LEN)?;
    Some((correlation, id.to_owned()))
}

/// Every candidate correlation id in `text`, in order: each maximal run of
/// ASCII alphanumerics that has a payload label's shape. Bounded: at most
/// `max` candidates are returned and the scan is linear in `text`.
pub fn candidates(text: &[u8], max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for run in text.split(|b| !b.is_ascii_alphanumeric()) {
        if out.len() >= max {
            break;
        }
        if let Some(c) = label_correlation(run) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn correlation_is_xid_shaped() {
        let id = correlation_id(&[0x11; 32]);
        assert_eq!(id.len(), CORRELATION_LEN);
        assert!(is_correlation_shape(&id));
        assert!(id.ends_with('0') || id.ends_with('g'), "{id}");
        assert_ne!(id, correlation_id(&[0x12; 32]));
    }

    #[test]
    fn verifier_differs_from_key_and_correlation() {
        let key = [7u8; 32];
        let v = verifier(&key);
        assert_ne!(&v, &key);
        assert!(ct_eq(&v, &verifier(&key)));
        assert!(!ct_eq(&v, &verifier(&[8u8; 32])));
        assert!(ct_eq_bytes(b"abc", b"abc"));
        assert!(!ct_eq_bytes(b"abc", b"abd"));
        assert!(!ct_eq_bytes(b"abc", b"ab"));
    }

    #[test]
    fn finds_labels_in_hosts_and_text() {
        let corr = correlation_id(&[1; 32]);
        let label = format!("{corr}abcdefghijklm");
        let host = format!("x.{label}.oast.example");
        assert_eq!(candidates(host.as_bytes(), 4), vec![corr.clone()]);
        let upper = host.to_ascii_uppercase();
        assert_eq!(candidates(upper.as_bytes(), 4), vec![corr.clone()]);
        let with_custom = format!("/{label}0123456789abcdef/x");
        assert_eq!(candidates(with_custom.as_bytes(), 4), vec![corr.clone()]);
        // One char too many custom data: not a label.
        let too_long = format!("{label}0123456789abcdefg");
        assert!(candidates(too_long.as_bytes(), 4).is_empty());
        // Not base32hex in the prefix.
        assert!(label_correlation(b"zzzzzzzzzzzzzzzzzzzzabcdefghijklm").is_none());
        assert!(candidates(b"", 4).is_empty());
    }

    #[test]
    fn a_host_names_the_payload_left_of_the_domain() {
        let corr = correlation_id(&[1; 32]);
        let label = format!("{corr}abcdefghijklm");
        let found = Some((corr.clone(), "abcdefghijklm".to_owned()));
        for host in [
            format!("{label}.oast.test"),
            format!("{label}.OAST.test."),
            format!("{label}custom.oast.test"),
            format!("a.b.{label}.oast.test"),
        ] {
            assert_eq!(host_payload(&host, "oast.test"), found, "{host}");
            let upper = host.to_ascii_uppercase();
            assert_eq!(host_payload(&upper, "oast.test"), found, "{upper}");
        }
        for host in [
            "oast.test".to_owned(),
            "www.oast.test".to_owned(),
            label.clone(),
            format!("{label}.oast.test.example"),
            format!("{label}.xoast.test"),
            format!("{label}oast.test"),
            // Another name left of the domain: the payload is only below it.
            format!("{label}.www.oast.test"),
            format!("x{label}.oast.test"),
            String::new(),
        ] {
            assert_ne!(host_payload(&host, "oast.test"), found, "{host}");
        }
        assert_ne!(token_hash("a"), token_hash("b"));
        assert_eq!(token_hash("a").len(), 64);
    }

    proptest! {
        #[test]
        fn host_payload_never_panics(host in ".{0,300}", domain in "[a-z.]{0,20}") {
            let _ = host_payload(&host, &domain);
        }

        #[test]
        fn candidates_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let found = candidates(&bytes, 8);
            prop_assert!(found.len() <= 8);
            for c in found {
                prop_assert!(is_correlation_shape(&c));
            }
        }
    }
}
