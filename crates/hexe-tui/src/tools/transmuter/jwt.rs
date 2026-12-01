//! The JWT view's text: header, payload, time claims, signature and notes,
//! shown in a read-only editor (so it scrolls, selects and copies like any
//! panel). Signatures are never verified; the text says so.

use std::fmt::Write as _;

use hexe_core::transmuter::JwtParts;

/// Longest signature shown in hex (bytes); longer ones are cut with a note.
const MAX_SIGNATURE_HEX: usize = 512;

/// The JWT view of `jwt` at Unix time `now` (for `expired`).
pub fn jwt_text(jwt: &JwtParts, now: i64) -> String {
    let mut out = String::new();
    let mut head = vec!["Header".to_owned()];
    for (name, value) in [("alg", &jwt.alg), ("typ", &jwt.typ), ("kid", &jwt.kid)] {
        if let Some(v) = value {
            head.push(format!("{name} {v}"));
        }
    }
    let _ = writeln!(out, "{}", head.join(" · "));
    let _ = writeln!(out, "{}", jwt.header_pretty);
    let _ = writeln!(out);
    let _ = writeln!(out, "Payload");
    let _ = writeln!(out, "{}", jwt.payload_pretty);
    for c in &jwt.time_claims {
        let when = c.utc.clone().unwrap_or_else(|| c.unix.to_string());
        let state = match c.name.as_str() {
            "exp" if c.unix <= now => " · expired",
            "nbf" if c.unix > now => " · not valid yet",
            _ => "",
        };
        let _ = writeln!(out, "{:<4} {when}{state}", c.name);
    }
    let _ = writeln!(out);
    let n = jwt.signature.len();
    let _ = writeln!(out, "Signature · {n} bytes · not verified");
    let shown = jwt
        .signature
        .get(..MAX_SIGNATURE_HEX)
        .unwrap_or(&jwt.signature);
    let hex: String = shown.iter().map(|b| format!("{b:02x}")).collect();
    if !hex.is_empty() {
        let _ = writeln!(out, "{hex}");
    }
    if n > MAX_SIGNATURE_HEX {
        let _ = writeln!(out, "(first {MAX_SIGNATURE_HEX} bytes shown)");
    }
    if !jwt.notes.is_empty() {
        let _ = writeln!(out);
        for note in &jwt.notes {
            let mark = if note.is_finding() { "!" } else { "·" };
            let _ = writeln!(out, "{mark} {}", note.message());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::transmuter::jwt_decode;

    #[test]
    fn shows_header_payload_claims_signature_and_notes() {
        // {"alg":"none","typ":"JWT"} . {"sub":"1","exp":1000} . (empty)
        let t = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiIxIiwiZXhwIjoxMDAwfQ.";
        let j = match jwt_decode(t) {
            Ok(j) => j,
            Err(e) => panic!("{e}"),
        };
        let text = jwt_text(&j, 2000);
        assert!(text.starts_with("Header · alg none · typ JWT\n{"), "{text}");
        assert!(text.contains("\"sub\": \"1\""), "{text}");
        assert!(
            text.contains("exp  1970-01-01T00:16:40Z · expired"),
            "{text}"
        );
        assert!(
            text.contains("Signature · 0 bytes · not verified"),
            "{text}"
        );
        assert!(text.contains("! alg is \"none\""), "{text}");
        assert!(!jwt_text(&j, 10).contains("expired"));
    }
}
