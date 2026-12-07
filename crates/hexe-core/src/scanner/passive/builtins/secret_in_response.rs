//! `secret-in-response` (plan §5; high · firm, certain for a PEM private-key
//! block; key host + the secret's hash): a key-shaped token (a cloud access
//! key id, a code-host token, a payments or chat API key) with a random
//! tail, or a private key (PEM, also inside a JSON string or base64), in a
//! response body. Placeholders (low entropy, `EXAMPLE`) and tokens a page
//! labels as an example are not reported. The secret never reaches the
//! issue's text: it is masked through [`crate::redact`].

use std::sync::OnceLock;

use base64::Engine as _;
use regex::bytes::Regex;
use sha2::{Digest as _, Sha256};

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new("secret-in-response", "Secret in a response", judge)
}

/// A token shape: its label, the regex, and where its random tail starts.
struct Shape {
    label: &'static str,
    re: Regex,
    prefix: usize,
}

struct Patterns {
    tokens: Vec<Shape>,
    pem: Regex,
    pem_b64: Regex,
}

fn patterns() -> Option<&'static Patterns> {
    static RE: OnceLock<Option<Patterns>> = OnceLock::new();
    RE.get_or_init(|| {
        let shape =
            |label, re: &str, prefix| Regex::new(re).ok().map(|re| Shape { label, re, prefix });
        Some(Patterns {
            tokens: vec![
                shape("Cloud access key id", r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b", 4)?,
                shape("Code-host token", r"\bgh[pousr]_[A-Za-z0-9]{36,255}\b", 4)?,
                shape(
                    "Code-host token",
                    r"\bgithub_pat_[A-Za-z0-9_]{60,255}\b",
                    11,
                )?,
                shape("Payments API key", r"\b[sr]k_live_[A-Za-z0-9]{20,99}\b", 8)?,
                shape("Chat API token", r"\bxox[abposr]-[A-Za-z0-9-]{10,200}\b", 5)?,
                shape("Cloud API key", r"\bAIza[A-Za-z0-9_-]{35}\b", 4)?,
            ],
            pem: Regex::new(r"-----BEGIN (?:(?:RSA|EC|DSA|OPENSSH|ENCRYPTED) )?PRIVATE KEY-----")
                .ok()?,
            // base64 of "-----BEGIN " then more base64.
            pem_b64: Regex::new(r"LS0tLS1CRUdJTi[A-Za-z0-9+/]{40,}").ok()?,
        })
    })
    .as_ref()
}

/// The masked form of a secret for the issue's text.
fn masked(secret: &[u8]) -> String {
    crate::redact::mask_secret(&String::from_utf8_lossy(secret))
}

/// The dedup item of a secret: a short hash, never the secret.
fn item(secret: &[u8]) -> String {
    let digest = Sha256::digest(secret);
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// Inline text markup that does not end a field (a label before
/// `<code>` still labels the token inside it).
const INLINE_TAGS: &[&[u8]] = &[
    b"code", b"kbd", b"samp", b"tt", b"pre", b"span", b"b", b"i", b"em", b"strong", b"var",
    b"mark", b"q",
];

/// The position of the last `<` in `window` that opens or closes a tag
/// other than inline text markup.
fn last_block_tag(window: &[u8]) -> Option<usize> {
    window.iter().enumerate().rev().find_map(|(i, &b)| {
        if b != b'<' {
            return None;
        }
        let rest = window.get(i + 1..).unwrap_or_default();
        let rest = rest.strip_prefix(b"/").unwrap_or(rest);
        let name: Vec<u8> = rest
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric())
            .map(u8::to_ascii_lowercase)
            .collect();
        if name.is_empty() || !name.first().is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
        (!INLINE_TAGS.contains(&name.as_slice())).then_some(i)
    })
}

/// True when the text before `at`, in the token's own field, labels the
/// token as an example: one of the label words, **as a word** (QA-2613:
/// `tracesSampleRate` in an analytics config is not a label).
fn labelled_example(hay: &[u8], at: usize) -> bool {
    let window = hay.get(at.saturating_sub(160)..at).unwrap_or_default();
    // QA-2619: the label belongs to the token's own field: only the text
    // after the last field separator (`,` `;` `{` `[` a line break) counts,
    // so `"traces_sample_rate":0.2,"storage":{"key":"…"}` is not a label
    // while `"sample_key":"…"` and `Example token: …` are. QA-2620: a tag
    // ends the field too (minified `<meta name="sample-rate" …><meta …>`),
    // except inline text markup (`Example token: <code>…`).
    let sep = window
        .iter()
        .rposition(|b| matches!(b, b',' | b';' | b'{' | b'[' | b'\n' | b'\r'));
    let tag = last_block_tag(window);
    let field = match sep.max(tag) {
        Some(i) => window.get(i + 1..).unwrap_or_default(),
        None => window,
    };
    let before = field.to_ascii_lowercase();
    [
        b"example".as_slice(),
        b"sample",
        b"not valid",
        b"placeholder",
        b"dummy",
    ]
    .iter()
    .any(|w| has_word(&before, w))
}

/// True when `word` occurs in `hay` with no letter or digit glued to its
/// front and no letter to its end (`sample` in `a sample:`, `sample_key`;
/// not in `tracessamplerate`).
fn has_word(hay: &[u8], word: &[u8]) -> bool {
    let mut from = 0;
    while let Some(i) = hay.get(from..).and_then(|h| util::find(h, word)) {
        let at = from + i;
        let end = at + word.len();
        let front = at == 0 || hay.get(at - 1).is_some_and(|b| !b.is_ascii_alphanumeric());
        let back = hay.get(end).is_none_or(|b| !b.is_ascii_alphabetic());
        if front && back {
            return true;
        }
        from = at + 1;
    }
    false
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let Some(p) = patterns() else {
        return Vec::new();
    };
    let (body, base) = util::body(resp);
    let mut out = Vec::new();

    if let Some(m) = p.pem.find(body) {
        out.push(
            PassiveHit::new("Private key in a response", Severity::High, 0.95)
                .detail("A response contains a PEM private-key block.")
                .span(
                    FindingSide::Response,
                    Span::new(base + m.start(), base + m.end()),
                )
                .item(item(m.as_bytes())),
        );
    } else if let Some(m) = p.pem_b64.find(body) {
        let text = m.as_bytes();
        let take = (text.len().min(96) / 4) * 4;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&text[..take])
            .unwrap_or_default();
        if util::find(&decoded, b"PRIVATE KEY").is_some() {
            out.push(
                PassiveHit::new("Private key in a response (base64)", Severity::High, 0.9)
                    .detail("A response contains a base64-encoded PEM private-key block.")
                    .span(
                        FindingSide::Response,
                        Span::new(base + m.start(), base + m.end()),
                    )
                    .item(item(text)),
            );
        }
    }

    for shape in &p.tokens {
        for m in shape.re.find_iter(body).take(16) {
            let token = m.as_bytes();
            let tail = token.get(shape.prefix..).unwrap_or_default();
            if util::entropy(tail) < 3.0 {
                continue;
            }
            if util::find_ci(token, b"example").is_some() || labelled_example(body, m.start()) {
                continue;
            }
            out.push(
                PassiveHit::new(
                    format!("{} in a response: {}", shape.label, masked(token)),
                    Severity::High,
                    0.8,
                )
                .detail(format!(
                    "A response contains what looks like a live {} ({}).",
                    shape.label.to_ascii_lowercase(),
                    masked(token)
                ))
                .span(
                    FindingSide::Response,
                    Span::new(base + m.start(), base + m.end()),
                )
                .item(item(token)),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::has_word;

    /// QA-2613: a label word counts only as a word.
    #[test]
    fn a_label_is_a_whole_word() {
        assert!(has_word(b"<p>example token (not valid): ", b"example"));
        assert!(has_word(b"\"sample_key\":\"", b"sample"));
        assert!(!has_word(
            b"{\"tracessamplerate\":0.2,\"storage\":",
            b"sample"
        ));
        assert!(!has_word(b"examples2", b"example"));
    }

    /// QA-2619: the label must sit in the token's own field.
    #[test]
    fn a_label_must_be_in_the_tokens_field() {
        let tok = b"AKIAQAQAQAQAQAQAQAQA";
        let near = |pre: &[u8]| {
            let mut h = pre.to_vec();
            let at = h.len();
            h.extend_from_slice(tok);
            super::labelled_example(&h, at)
        };
        assert!(!near(
            b"{\"traces_sample_rate\":0.2,\"storage\":{\"access_key_id\":\""
        ));
        assert!(near(b"{\"sample_key\":\""));
        assert!(near(b"<p>Example token (not valid): <code>"));
        // QA-2620: a neighbouring tag is another field.
        assert!(!near(
            b"<meta name=\"sample-rate\" content=\"0.2\"><meta name=\"aws-key\" content=\""
        ));
    }
}
