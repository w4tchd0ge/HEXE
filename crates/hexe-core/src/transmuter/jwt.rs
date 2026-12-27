//! JSON Web Token (JWS compact serialisation) decoding for display.
//!
//! Splits `header.payload.signature`, base64url-decodes each part,
//! pretty-prints the JSON and reports `alg` and time claims. Signatures are
//! **not** verified. Security-relevant oddities (`alg: none`, empty signature)
//! are surfaced as [`JwtNote`]s so the UI can flag them.

use serde_json::Value;
use thiserror::Error;

use super::b64;

/// Time claims reported as timestamps, in display order.
const TIME_CLAIMS: [&str; 3] = ["iat", "nbf", "exp"];

/// Which part of a JWT a problem was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwtSegment {
    /// The JOSE header (first segment).
    Header,
    /// The claims/payload (second segment).
    Payload,
    /// The signature (third segment).
    Signature,
}

/// Why a string could not be decoded as a JWT.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JwtError {
    /// Not three dot-separated segments.
    #[error("expected 3 dot-separated segments, found {0}")]
    SegmentCount(usize),
    /// Five segments: an encrypted JWE, which cannot be decoded without a key.
    #[error("token has 5 segments (JWE); encrypted tokens are not supported")]
    Jwe,
    /// A segment is empty where content is required.
    #[error("{0:?} segment is empty")]
    EmptySegment(JwtSegment),
    /// A segment is not valid base64url.
    #[error("{segment:?} segment is not valid base64url: {reason}")]
    Base64 {
        /// Which segment.
        segment: JwtSegment,
        /// Decoder message.
        reason: String,
    },
    /// The header is not a JSON object.
    #[error("header is not a JSON object")]
    HeaderNotJson,
}

/// A security-relevant observation about a decoded token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwtNote {
    /// `alg` is `none` (any case): the token is unsigned.
    AlgNone,
    /// The signature segment is empty.
    EmptySignature,
    /// The header has no `alg` (or it is not a string).
    MissingAlg,
    /// The payload is not JSON (shown as text instead).
    NonJsonPayload,
    /// A time claim is present but not a number.
    NonNumericTimeClaim(String),
}

impl JwtNote {
    /// Whether the note is worth raising as a security finding.
    pub fn is_finding(&self) -> bool {
        matches!(self, JwtNote::AlgNone | JwtNote::EmptySignature)
    }

    /// One-line human-readable description.
    pub fn message(&self) -> String {
        match self {
            JwtNote::AlgNone => {
                "alg is \"none\": token is unsigned; check whether the server accepts it".into()
            }
            JwtNote::EmptySignature => {
                "signature is empty; check whether the server skips verification".into()
            }
            JwtNote::MissingAlg => "header has no string \"alg\"".into(),
            JwtNote::NonJsonPayload => "payload is not JSON".into(),
            JwtNote::NonNumericTimeClaim(name) => format!("\"{name}\" is not a numeric date"),
        }
    }
}

/// A numeric date claim (`exp`, `iat`, `nbf`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeClaim {
    /// Claim name.
    pub name: String,
    /// Seconds since the Unix epoch (fractions truncated toward −∞).
    pub unix: i64,
    /// `YYYY-MM-DDTHH:MM:SSZ`, or `None` if outside years 0000–9999.
    pub utc: Option<String>,
}

/// A decoded JWT.
#[derive(Debug, Clone, PartialEq)]
pub struct JwtParts {
    /// Parsed header object.
    pub header: Value,
    /// Header, pretty-printed (original key order).
    pub header_pretty: String,
    /// Parsed payload, if it is JSON.
    pub payload: Option<Value>,
    /// Payload pretty-printed, or as (lossy UTF-8) text if not JSON.
    pub payload_pretty: String,
    /// Raw signature bytes.
    pub signature: Vec<u8>,
    /// The `alg` header, if a string.
    pub alg: Option<String>,
    /// The `typ` header, if a string.
    pub typ: Option<String>,
    /// The `kid` header, if a string.
    pub kid: Option<String>,
    /// `iat`, `nbf` and `exp`, where present and numeric.
    pub time_claims: Vec<TimeClaim>,
    /// Observations; see [`JwtNote::is_finding`].
    pub notes: Vec<JwtNote>,
}

impl JwtParts {
    /// The claim named `name`, if present.
    pub fn time_claim(&self, name: &str) -> Option<&TimeClaim> {
        self.time_claims.iter().find(|c| c.name == name)
    }

    /// Whether `exp` is at or before `now` (Unix seconds); `None` without `exp`.
    pub fn is_expired_at(&self, now: i64) -> Option<bool> {
        self.time_claim("exp").map(|c| c.unix <= now)
    }

    /// Whether any note is finding-worthy.
    pub fn has_findings(&self) -> bool {
        self.notes.iter().any(JwtNote::is_finding)
    }
}

fn decode_segment(seg: &str, which: JwtSegment) -> Result<Vec<u8>, JwtError> {
    b64::decode(seg.as_bytes()).map_err(|e| JwtError::Base64 {
        segment: which,
        reason: e.to_string(),
    })
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

/// Strips surrounding whitespace and an optional `Bearer ` prefix.
fn strip_token(input: &str) -> &str {
    let t = input.trim();
    match t.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("bearer ") => t.get(7..).unwrap_or_default().trim(),
        _ => t,
    }
}

/// Decodes a compact JWS (`header.payload.signature`) without verifying it.
/// Leading/trailing whitespace and a `Bearer ` prefix are ignored.
pub fn jwt_decode(token: &str) -> Result<JwtParts, JwtError> {
    let token = strip_token(token);
    let segments: Vec<&str> = token.split('.').collect();
    let (h, p, s) = match segments.as_slice() {
        [h, p, s] => (*h, *p, *s),
        [_, _, _, _, _] => return Err(JwtError::Jwe),
        other => return Err(JwtError::SegmentCount(other.len())),
    };
    if h.is_empty() {
        return Err(JwtError::EmptySegment(JwtSegment::Header));
    }

    let header_bytes = decode_segment(h, JwtSegment::Header)?;
    let header: Value =
        serde_json::from_slice(&header_bytes).map_err(|_| JwtError::HeaderNotJson)?;
    if !header.is_object() {
        return Err(JwtError::HeaderNotJson);
    }
    let payload_bytes = decode_segment(p, JwtSegment::Payload)?;
    let signature = decode_segment(s, JwtSegment::Signature)?;

    let mut notes = Vec::new();
    let header_str = |k: &str| header.get(k).and_then(Value::as_str).map(str::to_owned);
    let alg = header_str("alg");
    match &alg {
        Some(a) if a.eq_ignore_ascii_case("none") => notes.push(JwtNote::AlgNone),
        Some(_) => {}
        None => notes.push(JwtNote::MissingAlg),
    }
    if signature.is_empty() {
        notes.push(JwtNote::EmptySignature);
    }

    let payload: Option<Value> = serde_json::from_slice(&payload_bytes).ok();
    let payload_pretty = match &payload {
        Some(v) => pretty(v),
        None => {
            notes.push(JwtNote::NonJsonPayload);
            String::from_utf8_lossy(&payload_bytes).into_owned()
        }
    };

    let mut time_claims = Vec::new();
    if let Some(obj) = payload.as_ref().and_then(Value::as_object) {
        for name in TIME_CLAIMS {
            let Some(v) = obj.get(name) else { continue };
            match numeric_date(v) {
                Some(unix) => time_claims.push(TimeClaim {
                    name: name.to_owned(),
                    unix,
                    utc: format_unix_utc(unix),
                }),
                None => notes.push(JwtNote::NonNumericTimeClaim(name.to_owned())),
            }
        }
    }

    Ok(JwtParts {
        header_pretty: pretty(&header),
        typ: header_str("typ"),
        kid: header_str("kid"),
        header,
        payload,
        payload_pretty,
        signature,
        alg,
        time_claims,
        notes,
    })
}

/// A JSON number as whole Unix seconds (floats floored, clamped to `i64`).
fn numeric_date(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if v.as_u64().is_some() {
        return Some(i64::MAX);
    }
    let f = v.as_f64()?.floor();
    // `as` saturates for out-of-range floats; NaN cannot come from JSON.
    #[allow(clippy::cast_possible_truncation)]
    Some(f as i64)
}

/// Formats Unix seconds as `YYYY-MM-DDTHH:MM:SSZ` (proleptic Gregorian, UTC);
/// `None` outside years 0000–9999.
pub fn format_unix_utc(secs: i64) -> Option<String> {
    const MIN: i64 = -62_167_219_200; // 0000-01-01T00:00:00Z
    const MAX: i64 = 253_402_300_799; // 9999-12-31T23:59:59Z
    if !(MIN..=MAX).contains(&secs) {
        return None;
    }
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    ))
}

/// Days since 1970-01-01 → (year, month, day). Howard Hinnant's algorithm;
/// inputs are bounded by [`format_unix_utc`] so nothing overflows.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The jwt.io sample HS256 token (secret `your-256-bit-secret`).
    const HS256: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.\
        eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.\
        SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";

    #[test]
    fn decodes_hs256() {
        let jwt = jwt_decode(HS256).unwrap();
        assert_eq!(jwt.alg.as_deref(), Some("HS256"));
        assert_eq!(jwt.typ.as_deref(), Some("JWT"));
        assert_eq!(jwt.kid, None);
        assert_eq!(
            jwt.header_pretty,
            "{\n  \"alg\": \"HS256\",\n  \"typ\": \"JWT\"\n}"
        );
        assert_eq!(
            jwt.payload_pretty,
            "{\n  \"sub\": \"1234567890\",\n  \"name\": \"John Doe\",\n  \"iat\": 1516239022\n}"
        );
        assert_eq!(jwt.signature.len(), 32);
        assert_eq!(
            jwt.time_claims,
            vec![TimeClaim {
                name: "iat".into(),
                unix: 1_516_239_022,
                utc: Some("2018-01-18T01:30:22Z".into()),
            }]
        );
        assert!(jwt.notes.is_empty());
        assert!(!jwt.has_findings());
        assert_eq!(jwt.is_expired_at(0), None);
    }

    #[test]
    fn bearer_prefix_and_whitespace() {
        let jwt = jwt_decode(&format!("  Bearer {HS256}\n")).unwrap();
        assert_eq!(jwt.alg.as_deref(), Some("HS256"));
    }

    #[test]
    fn alg_none_with_empty_signature() {
        // {"alg":"none","typ":"JWT"} . {"sub":"admin","exp":4102444800,"nbf":0} .
        let token = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.\
            eyJzdWIiOiJhZG1pbiIsImV4cCI6NDEwMjQ0NDgwMCwibmJmIjowfQ.";
        let jwt = jwt_decode(token).unwrap();
        assert_eq!(jwt.alg.as_deref(), Some("none"));
        assert_eq!(jwt.notes, vec![JwtNote::AlgNone, JwtNote::EmptySignature]);
        assert!(jwt.has_findings());
        assert!(jwt.notes.iter().all(|n| !n.message().is_empty()));
        assert_eq!(
            jwt.time_claim("exp").and_then(|c| c.utc.clone()).as_deref(),
            Some("2100-01-01T00:00:00Z")
        );
        assert_eq!(
            jwt.time_claim("nbf").and_then(|c| c.utc.clone()).as_deref(),
            Some("1970-01-01T00:00:00Z")
        );
        assert_eq!(jwt.is_expired_at(0), Some(false));
        assert_eq!(jwt.is_expired_at(4_102_444_800), Some(true));
    }

    #[test]
    fn alg_none_is_case_insensitive() {
        // {"alg":"NoNe"}
        let jwt = jwt_decode("eyJhbGciOiJOb05lIn0.e30.").unwrap();
        assert!(jwt.notes.contains(&JwtNote::AlgNone));
    }

    #[test]
    fn missing_alg_and_non_json_payload() {
        // {} . "hello" (not JSON) . "sig"
        let jwt = jwt_decode("e30.aGVsbG8.c2ln").unwrap();
        assert_eq!(jwt.payload, None);
        assert_eq!(jwt.payload_pretty, "hello");
        assert_eq!(
            jwt.notes,
            vec![JwtNote::MissingAlg, JwtNote::NonJsonPayload]
        );
        assert!(!jwt.has_findings());
    }

    #[test]
    fn non_numeric_and_float_time_claims() {
        // {"alg":"HS256"} . {"exp":"tomorrow","iat":1.9} . sig
        let jwt =
            jwt_decode("eyJhbGciOiJIUzI1NiJ9.eyJleHAiOiJ0b21vcnJvdyIsImlhdCI6MS45fQ.c2ln").unwrap();
        assert_eq!(jwt.time_claim("iat").map(|c| c.unix), Some(1));
        assert!(jwt
            .notes
            .contains(&JwtNote::NonNumericTimeClaim("exp".into())));
    }

    #[test]
    fn malformed_tokens() {
        assert_eq!(jwt_decode("abc"), Err(JwtError::SegmentCount(1)));
        assert_eq!(jwt_decode("a.b"), Err(JwtError::SegmentCount(2)));
        assert_eq!(jwt_decode("a.b.c.d"), Err(JwtError::SegmentCount(4)));
        assert_eq!(jwt_decode("a.b.c.d.e"), Err(JwtError::Jwe));
        assert_eq!(jwt_decode(""), Err(JwtError::SegmentCount(1)));
        assert_eq!(
            jwt_decode(".e30.c2ln"),
            Err(JwtError::EmptySegment(JwtSegment::Header))
        );
        assert!(matches!(
            jwt_decode("e30!.e30.c2ln"),
            Err(JwtError::Base64 {
                segment: JwtSegment::Header,
                ..
            })
        ));
        assert!(matches!(
            jwt_decode("e30.e30.c"),
            Err(JwtError::Base64 {
                segment: JwtSegment::Signature,
                ..
            })
        ));
        // "aGVsbG8" = "hello": not a JSON header.
        assert_eq!(jwt_decode("aGVsbG8.e30.c2ln"), Err(JwtError::HeaderNotJson));
        // "WzFd" = "[1]": JSON but not an object.
        assert_eq!(jwt_decode("WzFd.e30.c2ln"), Err(JwtError::HeaderNotJson));
    }

    #[test]
    fn timestamp_formatting() {
        assert_eq!(format_unix_utc(0).as_deref(), Some("1970-01-01T00:00:00Z"));
        assert_eq!(format_unix_utc(-1).as_deref(), Some("1969-12-31T23:59:59Z"));
        assert_eq!(
            format_unix_utc(951_782_400).as_deref(),
            Some("2000-02-29T00:00:00Z")
        );
        assert_eq!(
            format_unix_utc(253_402_300_799).as_deref(),
            Some("9999-12-31T23:59:59Z")
        );
        assert_eq!(
            format_unix_utc(-62_167_219_200).as_deref(),
            Some("0000-01-01T00:00:00Z")
        );
        assert_eq!(format_unix_utc(253_402_300_800), None);
        assert_eq!(format_unix_utc(i64::MIN), None);
        assert_eq!(format_unix_utc(i64::MAX), None);
    }

    #[test]
    fn huge_time_claims_do_not_panic() {
        // {"alg":"x"} . {"exp":1e300,"iat":18446744073709551615,"nbf":-1e300}
        let payload = b64::encode(
            br#"{"exp":1e300,"iat":18446744073709551615,"nbf":-1e300}"#,
            super::super::Base64Variant::UrlSafeNoPad,
        );
        let token = format!(
            "eyJhbGciOiJ4In0.{}.c2ln",
            String::from_utf8(payload).unwrap()
        );
        let jwt = jwt_decode(&token).unwrap();
        assert_eq!(jwt.time_claims.len(), 3);
        assert!(jwt.time_claims.iter().all(|c| c.utc.is_none()));
    }

    #[test]
    fn deeply_nested_payload_never_overflows_the_stack() {
        // RUSTSEC-2026-0650: `jwt_decode` parses the (untrusted) JWT payload
        // into a `serde_json::Value` (see `jwt_decode`), so a crafted payload
        // must never overflow the stack — it returns, whatever the nesting.
        // Two shapes: plain nesting, which serde_json's recursion limit
        // rejects, and the `$serde_json::private::RawValue` magic key that
        // older serde_json (with the `raw_value` feature) let bypass that
        // limit. Both must come back as a value or an error, never abort the
        // process. Depth stays well past serde_json's 128-level cap.
        let plain = {
            let mut p = vec![b'['; 100_000];
            p.resize(200_000, b']');
            p
        };
        let raw_value_key = {
            let key = br#"{"$serde_json::private::RawValue":"#;
            let mut p = Vec::new();
            for _ in 0..50_000 {
                p.extend_from_slice(key);
            }
            p.extend_from_slice(b"null");
            p.resize(p.len() + 50_000, b'}');
            p
        };
        for payload in [plain, raw_value_key] {
            let seg = b64::encode(&payload, super::super::Base64Variant::UrlSafeNoPad);
            let token = format!(
                "eyJhbGciOiJIUzI1NiJ9.{}.c2ln",
                String::from_utf8(seg).unwrap()
            );
            // The header is valid, so decoding returns; the over-deep payload
            // is simply not valid JSON and is kept verbatim. The point is that
            // the call returns at all.
            let jwt = jwt_decode(&token).expect("the header is valid JSON");
            assert!(jwt.payload.is_none(), "over-deep payload is not JSON");
        }
    }

    #[test]
    fn padded_and_standard_alphabet_segments_decode() {
        // Some issuers (incorrectly) pad segments or use the standard alphabet.
        let jwt = jwt_decode("eyJhbGciOiJIUzI1NiJ9.e30=.c2ln").unwrap();
        assert_eq!(jwt.alg.as_deref(), Some("HS256"));
        assert_eq!(jwt.signature, b"sig");
        // Signature 0xfb 0xff in the standard alphabet with padding.
        let jwt = jwt_decode("eyJhbGciOiJIUzI1NiJ9.e30.+/8=").unwrap();
        assert_eq!(jwt.signature, [0xfb, 0xff]);
        let jwt = jwt_decode("eyJhbGciOiJIUzI1NiJ9.e30.-_8").unwrap();
        assert_eq!(jwt.signature, [0xfb, 0xff]);
    }

    #[test]
    fn bearer_prefix_variants() {
        for t in [
            format!("bearer {HS256}"),
            format!("BEARER {HS256}"),
            format!("Bearer    {HS256}"),
            format!("\tBearer {HS256}\r\n"),
        ] {
            assert_eq!(
                jwt_decode(&t).unwrap().alg.as_deref(),
                Some("HS256"),
                "{t:?}"
            );
        }
        // Only a whole "Bearer " word is stripped.
        assert!(jwt_decode(&format!("Bearerx{HS256}")).is_err());
        assert_eq!(jwt_decode("Bearer "), Err(JwtError::SegmentCount(1)));
        // A non-ASCII char straddling byte 7 must not panic.
        assert!(jwt_decode("Bearer\u{e9}x.y.z").is_err());
    }

    #[test]
    fn jwe_is_detected_not_decoded() {
        // Header {"alg":"A128KW","enc":"A128CBC-HS256"}, five segments.
        let jwe = "eyJhbGciOiJBMTI4S1ciLCJlbmMiOiJBMTI4Q0JDLUhTMjU2In0.\
            6KB707dM9YTIgHtLvtgWQ8mKwboJW3of9locizkDTHzBC2IlrT1oOQ.\
            AxY8DCtDaGlsbGljb3RoZQ.\
            KDlTtXchhZTGufMYmOYGS4HffxPSUrfmqCHXaI9wOGY.\
            U0m_YmjN04DJvceFICbCVQ";
        assert_eq!(jwt_decode(jwe), Err(JwtError::Jwe));
        assert_eq!(jwt_decode(&format!("Bearer {jwe}")), Err(JwtError::Jwe));
        assert!(!super::super::looks_like_jwt(jwe.as_bytes()));
    }

    #[test]
    fn alg_none_with_signature_is_still_a_finding() {
        // {"alg":"none"} . {} . "sig": signature present but alg none.
        let jwt = jwt_decode("eyJhbGciOiJub25lIn0.e30.c2ln").unwrap();
        assert_eq!(jwt.notes, vec![JwtNote::AlgNone]);
        assert!(jwt.has_findings());
        // A signed alg with an empty signature is a finding on its own.
        let jwt = jwt_decode("eyJhbGciOiJIUzI1NiJ9.e30.").unwrap();
        assert_eq!(jwt.notes, vec![JwtNote::EmptySignature]);
        assert!(jwt.has_findings());
        assert!(!JwtNote::MissingAlg.is_finding());
        assert!(!JwtNote::NonJsonPayload.is_finding());
    }

    #[test]
    fn expiry_boundary_follows_rfc7519() {
        // {"alg":"HS256"} . {"exp":1000}. RFC 7519 §4.1.4: valid only while
        // now < exp, so now == exp is already expired.
        let jwt = jwt_decode("eyJhbGciOiJIUzI1NiJ9.eyJleHAiOjEwMDB9.c2ln").unwrap();
        assert_eq!(jwt.is_expired_at(999), Some(false));
        assert_eq!(jwt.is_expired_at(1000), Some(true));
        assert_eq!(jwt.is_expired_at(i64::MAX), Some(true));
        assert_eq!(jwt.is_expired_at(i64::MIN), Some(false));
        // A non-numeric exp is not a time claim, so expiry is unknown.
        let jwt =
            jwt_decode("eyJhbGciOiJIUzI1NiJ9.eyJleHAiOiJ0b21vcnJvdyIsImlhdCI6MS45fQ.c2ln").unwrap();
        assert_eq!(jwt.is_expired_at(0), None);
    }

    #[test]
    fn civil_dates_match_reference_points() {
        for (secs, s) in [
            (68_169_600, "1972-02-29T00:00:00Z"),
            (946_684_799, "1999-12-31T23:59:59Z"),
            (946_684_800, "2000-01-01T00:00:00Z"),
            (1_709_164_800, "2024-02-29T00:00:00Z"),
            (2_147_483_647, "2038-01-19T03:14:07Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
            (-2_208_988_800, "1900-01-01T00:00:00Z"),
            (-62_135_596_800, "0001-01-01T00:00:00Z"),
        ] {
            assert_eq!(format_unix_utc(secs).as_deref(), Some(s), "{secs}");
        }
    }

    proptest::proptest! {
        /// Every in-range date is well-formed and days map monotonically.
        #[test]
        fn civil_dates_are_well_formed(secs in -62_167_219_200i64..=253_402_300_799) {
            let s = format_unix_utc(secs).unwrap();
            proptest::prop_assert_eq!(s.len(), 20);
            let day = secs.div_euclid(86_400);
            let (y, m, d) = civil_from_days(day);
            proptest::prop_assert!((0..=9999).contains(&y));
            proptest::prop_assert!((1..=12).contains(&m));
            proptest::prop_assert!((1..=31).contains(&d));
            proptest::prop_assert!(civil_from_days(day + 1) > (y, m, d));
        }

        #[test]
        fn never_panics(s in "\\PC*") {
            let _ = jwt_decode(&s);
        }

        #[test]
        fn never_panics_on_dotted_base64(a in "[A-Za-z0-9_-]{0,40}", b in "[A-Za-z0-9_-]{0,40}", c in "[A-Za-z0-9_-]{0,40}") {
            let _ = jwt_decode(&format!("{a}.{b}.{c}"));
        }
    }
}
