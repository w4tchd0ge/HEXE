//! Conservative "smart decode": guesses the chain of decodings that turns an
//! encoded blob into something readable.
//!
//! Each step must (a) be suggested by the shape of the data, (b) succeed, and
//! (c) for base64/hex, produce plausible output (text-like UTF-8, JSON or a
//! known binary magic). Guessing stops at JSON, at a JWT (use
//! [`jwt_decode`](super::jwt_decode) instead), or when nothing applies.

use serde::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};

use super::{b64, Transform};

/// Hard stop on chain length (each step must also change the data).
const MAX_STEPS: usize = 8;
/// Shortest base64 run we will guess at (shorter strings collide with words).
const MIN_BASE64_LEN: usize = 8;
/// Shortest hex run we will guess at.
const MIN_HEX_LEN: usize = 6;
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
/// All-ASCII decoded output at least this long is plausible regardless of
/// how much punctuation it contains.
const LONG_ASCII_OUTPUT: usize = 16;

/// Guesses a decoding chain for `input`; empty when nothing looks encoded.
pub fn smart_decode(input: &[u8]) -> Vec<Transform> {
    guess(input, None).unwrap_or_default()
}

/// [`smart_decode`] for callers that must stay cheap (a UI thread): gives
/// up (`None`) instead of decompressing anything or looking at a buffer
/// longer than `limit`. A few KiB of base64 can hide a gzip bomb, so the
/// guess itself must not inflate.
pub fn smart_decode_within(input: &[u8], limit: usize) -> Option<Vec<Transform>> {
    guess(input, Some(limit))
}

fn guess(input: &[u8], limit: Option<usize>) -> Option<Vec<Transform>> {
    let mut chain = Vec::new();
    let mut current = input.to_vec();
    while chain.len() < MAX_STEPS {
        if let Some(limit) = limit {
            if current.len() > limit || current.starts_with(&GZIP_MAGIC) {
                return None;
            }
        }
        let Some((step, next)) = next_step(&current) else {
            break;
        };
        if next == current || next.is_empty() {
            break;
        }
        chain.push(step);
        current = next;
    }
    Some(chain)
}

/// True if `input` looks like a compact JWS: three base64url segments whose
/// first decodes to a JSON object with an `alg` member.
pub fn looks_like_jwt(input: &[u8]) -> bool {
    let t = input.trim_ascii();
    let mut parts = t.split(|&b| b == b'.');
    let (Some(h), Some(p), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let b64url = |seg: &[u8]| {
        seg.iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    if h.is_empty() || p.is_empty() || !b64url(h) || !b64url(p) || !b64url(s) {
        return false;
    }
    b64::decode(h).ok().is_some_and(|bytes| has_alg(&bytes))
}

/// True if `json` is a JSON object with an `alg` member, read without
/// building it (a small gzip or base64 blob can hold millions of values).
fn has_alg(json: &[u8]) -> bool {
    struct Alg;
    impl<'de> Visitor<'de> for Alg {
        type Value = bool;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            let mut found = false;
            while let Some(key) = map.next_key::<String>()? {
                found |= key == "alg";
                map.next_value::<IgnoredAny>()?;
            }
            Ok(found)
        }
    }
    let mut de = serde_json::Deserializer::from_slice(json);
    let found = de.deserialize_map(Alg);
    is_text(json) && de.end().is_ok() && found.unwrap_or(false)
}

/// True for UTF-8 (which skipping JSON values does not check).
fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

fn next_step(data: &[u8]) -> Option<(Transform, Vec<u8>)> {
    if looks_like_jwt(data) {
        return None;
    }
    if data.starts_with(&GZIP_MAGIC) {
        return try_step(Transform::GzipDecode, data);
    }
    let trimmed = data.trim_ascii();
    if trimmed.is_empty() || is_json_container(trimmed) {
        return None;
    }
    // Textual escapes: apply only if they change something.
    for t in [
        Transform::UrlDecode {
            strict: false,
            form: false,
        },
        Transform::HtmlDecode,
        Transform::UnicodeUnescape,
    ] {
        if let Some(found) = try_step(t, data) {
            return Some(found);
        }
    }
    // A bare number is a number, not hex or base64 ("41424344" is an ID far
    // more often than it is "ABCD").
    if trimmed.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if looks_hex(trimmed) {
        if let Some(found) = try_step(Transform::HexDecode, data).filter(|(_, o)| plausible(o)) {
            return Some(found);
        }
    }
    if looks_base64(trimmed) {
        if let Some(found) = try_step(Transform::Base64Decode, data).filter(|(_, o)| plausible(o)) {
            return Some(found);
        }
    }
    None
}

/// Applies `t`, keeping the result only if it succeeded and changed the data.
fn try_step(t: Transform, data: &[u8]) -> Option<(Transform, Vec<u8>)> {
    t.apply(data)
        .ok()
        .filter(|out| out != data)
        .map(|out| (t, out))
}

/// True if `t` is a whole JSON object or array. Checked without building
/// it: `[0,0,…]` takes two bytes per element here and dozens in a tree.
fn is_json_container(t: &[u8]) -> bool {
    matches!(t.first(), Some(b'{' | b'['))
        && is_text(t)
        && serde_json::from_slice::<IgnoredAny>(t).is_ok()
}

fn looks_hex(t: &[u8]) -> bool {
    t.len() >= MIN_HEX_LEN && t.len().is_multiple_of(2) && t.iter().all(u8::is_ascii_hexdigit)
}

/// Base64 alphabet (either variant), optional trailing `=`, line breaks
/// allowed; no spaces (to avoid matching prose).
fn looks_base64(t: &[u8]) -> bool {
    let body_end = t.iter().rposition(|&b| b != b'=').map_or(0, |p| p + 1);
    let (body, pad) = t.split_at(body_end);
    if pad.len() > 2 {
        return false;
    }
    let mut len = 0usize;
    for &b in body {
        match b {
            b'\r' | b'\n' => {}
            b if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_') => len += 1,
            _ => return false,
        }
    }
    len >= MIN_BASE64_LEN && len % 4 != 1
}

/// Decoded output worth showing: gzip, or UTF-8 text that reads like text.
///
/// Short base64/hex inputs decode to random-looking bytes that are quite
/// often valid, printable UTF-8 (e.g. `Question` → `B笶*'`), so beyond "no
/// control characters" we require at most a quarter non-ASCII characters and,
/// for short output, that at least half of it be ASCII letters, digits or
/// whitespace. Long all-ASCII output and JSON are accepted as-is: random bytes
/// essentially never produce them.
fn plausible(out: &[u8]) -> bool {
    if out.starts_with(&GZIP_MAGIC) {
        return true;
    }
    let Ok(s) = std::str::from_utf8(out) else {
        return false;
    };
    if s.is_empty()
        || s.chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return false;
    }
    let total = s.chars().count();
    let non_ascii = s.chars().filter(|c| !c.is_ascii()).count();
    if non_ascii * 4 > total {
        return false;
    }
    if (non_ascii == 0 && total >= LONG_ASCII_OUTPUT) || is_json_container(s.trim().as_bytes()) {
        return true;
    }
    let wordy = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
        .count();
    wordy * 2 >= total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transmuter::{Base64Variant, Chain};
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use proptest::prelude::*;
    use std::io::Write;

    const URL: Transform = Transform::UrlDecode {
        strict: false,
        form: false,
    };

    /// QA G2: the bounded guess never inflates: base64 of gzip (which the
    /// unbounded guess would gunzip) and over-limit buffers give up.
    #[test]
    fn bounded_guess_refuses_decompression_and_big_buffers() {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(&[0u8; 4096]).unwrap();
        let gz = e.finish().unwrap();
        let b64 = crate::transmuter::Transform::Base64Encode {
            variant: Base64Variant::Standard,
        }
        .apply(&gz)
        .unwrap();
        assert_eq!(
            smart_decode(&b64),
            vec![Transform::Base64Decode, Transform::GzipDecode]
        );
        assert_eq!(smart_decode_within(&b64, 1 << 20), None);
        assert_eq!(smart_decode_within(&gz, 1 << 20), None);
        assert_eq!(smart_decode_within(b"aGVsbG8gd29ybGQ=", 4), None);
        assert_eq!(
            smart_decode_within(b"aGVsbG8gd29ybGQ=", 64),
            Some(smart_decode(b"aGVsbG8gd29ybGQ="))
        );
    }

    fn final_output(input: &[u8]) -> Vec<u8> {
        let chain = Chain::new(smart_decode(input));
        let out = chain.apply(input);
        assert!(out.is_ok());
        out.last_output().unwrap_or(input).to_vec()
    }

    #[test]
    fn url_then_base64_then_json() {
        // base64('{"user":"admin","role":"x"}') with '=' URL-encoded.
        let input = b"eyJ1c2VyIjoiYWRtaW4iLCJyb2xlIjoieCJ9";
        assert_eq!(smart_decode(input), vec![Transform::Base64Decode]);
        let input = b"eyJ1c2VyIjoiYWRtaW4ifQ%3D%3D";
        assert_eq!(smart_decode(input), vec![URL, Transform::Base64Decode]);
        assert_eq!(final_output(input), br#"{"user":"admin"}"#);
    }

    #[test]
    fn nested_base64() {
        // base64(base64("hello world"))
        let input = b"YUdWc2JHOGdkMjl5YkdRPQ==";
        assert_eq!(
            smart_decode(input),
            vec![Transform::Base64Decode, Transform::Base64Decode]
        );
        assert_eq!(final_output(input), b"hello world");
    }

    #[test]
    fn hex_text() {
        assert_eq!(
            smart_decode(b"48656c6c6f2c20776f726c64"),
            vec![Transform::HexDecode]
        );
    }

    #[test]
    fn html_and_unicode_escapes() {
        assert_eq!(smart_decode(b"&lt;script&gt;"), vec![Transform::HtmlDecode]);
        assert_eq!(
            smart_decode(br"\u003cscript\u003e"),
            vec![Transform::UnicodeUnescape]
        );
    }

    #[test]
    fn gzip_base64() {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(b"compressed secret").unwrap();
        let gz = e.finish().unwrap();
        let input = crate::transmuter::b64::encode(&gz, Base64Variant::Standard);
        assert_eq!(
            smart_decode(&input),
            vec![Transform::Base64Decode, Transform::GzipDecode]
        );
        assert_eq!(final_output(&input), b"compressed secret");
    }

    #[test]
    fn url_safe_base64() {
        // base64url("<<???>> ok ??>> ok") = "PDw_Pz8-PiBvayA_Pz4-IG9r": both
        // URL-safe characters appear, and the output is long all-ASCII text.
        let input = b"PDw_Pz8-PiBvayA_Pz4-IG9r";
        assert_eq!(smart_decode(input), vec![Transform::Base64Decode]);
        assert_eq!(final_output(input), b"<<???>> ok ??>> ok");
        // Short punctuation-only output is too likely to be noise.
        assert!(smart_decode(b"PDw_Pz8-Pg").is_empty());
    }

    #[test]
    fn short_json_payloads_still_decode() {
        // base64('{"a":1}'): mostly punctuation, but valid JSON.
        assert_eq!(smart_decode(b"eyJhIjoxfQ=="), vec![Transform::Base64Decode]);
        // hex("admin1") and base64("admin1").
        assert_eq!(smart_decode(b"61646d696e31"), vec![Transform::HexDecode]);
        assert_eq!(smart_decode(b"YWRtaW4x"), vec![Transform::Base64Decode]);
    }

    /// Regression: these used to "decode" to garbage that happened to be
    /// printable UTF-8 (`Question` → `B笶*'`, `14060781` → `\u{5cd}:ӿ5`,
    /// `41424344` → `ABCD`); ~16% of 8-digit numbers were affected.
    #[test]
    fn rejects_garbage_that_happens_to_be_printable() {
        for s in [
            &b"Question"[..],
            b"Iloveyou",
            b"14060781",
            b"14064769",
            b"20202020",
            b"41424344",
            b"3132333435",
            b"31415926",
            b"abcdefgh",
            b"deadbeefcafe",
            b"0123456789abcdef",
            b"550e8400-e29b-41d4-a716-446655440000",
            b"550e8400e29b41d4a716446655440000",
            b"Zm9v",
            b"/usr/bin",
            b"/etc/passwd",
            b"/api/v1/user",
            b"text/html",
            b"application/json",
            b"max-age=3600",
            b"HelloWorld",
            b"TestTest",
        ] {
            assert!(
                smart_decode(s).is_empty(),
                "{:?} -> {:?}",
                String::from_utf8_lossy(s),
                smart_decode(s)
            );
        }
    }

    #[test]
    fn numbers_are_never_decoded() {
        for n in (0u64..100_000_000).step_by(9_973) {
            let s = n.to_string();
            assert!(smart_decode(s.as_bytes()).is_empty(), "{s}");
        }
        for n in (1_000_000_000u64..10_000_000_000).step_by(999_983) {
            let s = n.to_string();
            assert!(smart_decode(s.as_bytes()).is_empty(), "{s}");
        }
    }

    #[test]
    fn common_words_are_left_alone() {
        const WORDS: &str = "password username abcdefgh administrator authorization \
            application information something everything different important \
            together national business question interest children describe \
            security computer financial knowledge production available standard \
            material resource response activity actually tomorrow yesterday \
            whatever although continue possible personal language education \
            official director customer platform internet download register \
            checkout settings profile accounts keyboard terminal database \
            firewall localhost hostname sessionid redirect callback function \
            variable document location undefined anonymous javascript websocket \
            overview dashboard analytics marketing projects calendar contacts \
            messages employee products category shopping delivery shipping \
            discount payments invoices helpdesk feedback subscribe qwertyuiop \
            changeme sunshine princess football baseball superman starwars \
            trustno1 iloveyou jennifer testtest testuser rootroot adminadmin";
        for w in WORDS.split_whitespace() {
            let cap = format!("{}{}", w[..1].to_uppercase(), &w[1..]);
            for s in [w.to_owned(), cap, w.to_uppercase()] {
                assert!(
                    smart_decode(s.as_bytes()).is_empty(),
                    "{s} -> {:?}",
                    smart_decode(s.as_bytes())
                );
            }
        }
    }

    #[test]
    fn stops_at_jwt() {
        let jwt = b"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxIn0.c2ln";
        assert!(looks_like_jwt(jwt));
        assert!(smart_decode(jwt).is_empty());
        // URL-encoded JWT: decode the URL layer only.
        assert_eq!(
            smart_decode(b"eyJhbGciOiJub25lIn0%2EeyJzdWIiOiIxIn0%2E"),
            vec![URL]
        );
        assert!(!looks_like_jwt(b"a.b.c"));
        assert!(!looks_like_jwt(b"www.example.com"));
    }

    #[test]
    fn leaves_plain_values_alone() {
        for s in [
            &b""[..],
            b"hello",
            b"hello world",
            b"administrator",
            b"username",
            b"password",
            b"Authorization",
            b"12345678",
            b"1234567890",
            b"deadbeef",
            b"cafebabe",
            b"true",
            b"www.example.com",
            b"/api/v1/users",
            b"a&b",
            b"50% off",
            br#"{"a":"aGVsbG8="}"#,
            b"[1,2,3]",
            b"\x00\x01\x02\xff",
        ] {
            assert!(
                smart_decode(s).is_empty(),
                "{:?} -> {:?}",
                String::from_utf8_lossy(s),
                smart_decode(s)
            );
        }
    }

    /// Random lowercase / mixed-case 8–12 char tokens (IDs, words) must
    /// almost never be "decoded". Deterministic LCG so failures reproduce.
    #[test]
    fn random_short_tokens_false_positive_rate() {
        let mut state: u64 = 0x5eed_f9a2;
        let mut next = |n: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let (mut hits, total) = (0usize, 20_000usize);
        for i in 0..total {
            let len = 8 + usize::try_from(next(5)).unwrap();
            let alpha = if i % 2 == 0 { &ALPHA[..26] } else { ALPHA };
            let tok: Vec<u8> = (0..len)
                .map(|_| alpha[usize::try_from(next(alpha.len() as u64)).unwrap()])
                .collect();
            if !smart_decode(&tok).is_empty() {
                hits += 1;
            }
        }
        assert!(hits * 200 < total, "{hits}/{total} random tokens decoded");
    }

    #[test]
    fn json_stops_decoding() {
        // JSON containing escapes is left as-is.
        assert!(smart_decode(br#"{"q":"a%20b"}"#).is_empty());
    }

    proptest! {
        #[test]
        fn never_panics_and_chain_replays(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let chain = smart_decode(&data);
            prop_assert!(chain.len() <= MAX_STEPS);
            prop_assert!(Chain::new(chain).apply(&data).is_ok());
        }

        #[test]
        fn finds_base64_of_text(s in "[A-Za-z][A-Za-z0-9 ]{5,79}") {
            let enc = crate::transmuter::b64::encode(s.as_bytes(), Base64Variant::Standard);
            let chain = smart_decode(&enc);
            prop_assert_eq!(chain.first(), Some(&Transform::Base64Decode));
        }

        #[test]
        fn finds_base64_of_long_ascii(s in "[ -~]{16,80}") {
            let enc = crate::transmuter::b64::encode(s.as_bytes(), Base64Variant::UrlSafeNoPad);
            let chain = smart_decode(&enc);
            prop_assert_eq!(chain.first(), Some(&Transform::Base64Decode));
        }

    }
}
