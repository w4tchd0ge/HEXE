//! Saving a message to a file (playtest E7): which bytes each choice takes
//! ([`part_bytes`]) and what the file is called by default
//! ([`default_file_name`]). Pure: the caller writes the file.
//!
//! The default name comes from the URL a **target** chose, so it is made
//! safe before anyone sees it ([`sanitize_file_name`]): no path separator,
//! no leading dot, only `A-Z a-z 0-9 . - _`, at most [`MAX_NAME_LEN`]
//! bytes. The user may type any path over it; the default alone is ours to
//! keep harmless.

use super::decode::{decode_body, DecodeLimits, DecodeStatus};
use super::{BodyKind, ContentCoding, HttpMessage};

/// The longest default file name (extension included).
pub const MAX_NAME_LEN: usize = 96;

/// The longest stem taken from a URL.
const MAX_STEM_LEN: usize = 64;

/// What of a message a save takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SavePart {
    /// Every byte: head and body as received.
    Whole,
    /// The start line and the headers, with the blank line that ends them.
    Headers,
    /// The body bytes as received (still chunked or compressed if they
    /// were).
    Body,
    /// The body with chunk framing and content codings undone.
    BodyDecoded,
}

impl SavePart {
    /// Every part, in menu order.
    pub const ALL: [SavePart; 4] = [Self::Whole, Self::Headers, Self::Body, Self::BodyDecoded];

    /// The part in a few words (`body, decoded`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Whole => "whole message",
            Self::Headers => "headers",
            Self::Body => "body as received",
            Self::BodyDecoded => "body, decoded",
        }
    }
}

/// Why a part cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SavePartError {
    /// The message has no body bytes.
    #[error("the message has no body")]
    NoBody,
    /// The decoded body is larger than the bound; a cut file would pass for
    /// the whole one, so nothing is written.
    #[error("the decoded body is over {limit} bytes; save the body as received")]
    TooLarge {
        /// The bound, in bytes.
        limit: u64,
    },
    /// The body does not decode (corrupt stream, a coding this build cannot
    /// undo).
    #[error("the body does not decode ({0}); save the body as received")]
    NotDecoded(String),
}

/// The bytes `part` of `msg` saves. `limits` bounds a decoded body (a
/// decompression bomb is refused, never written cut). CPU-heavy for
/// [`SavePart::BodyDecoded`]: run it off the UI thread.
pub fn part_bytes(
    msg: &HttpMessage,
    part: SavePart,
    limits: &DecodeLimits,
) -> Result<Vec<u8>, SavePartError> {
    let raw = msg.as_bytes();
    let body_start = msg.body_span().start.min(raw.len());
    match part {
        SavePart::Whole => Ok(raw.to_vec()),
        SavePart::Headers => Ok(raw.get(..body_start).unwrap_or(raw).to_vec()),
        SavePart::Body => match msg.body() {
            [] => Err(SavePartError::NoBody),
            body => Ok(body.to_vec()),
        },
        SavePart::BodyDecoded => {
            if msg.body().is_empty() {
                return Err(SavePartError::NoBody);
            }
            let decoded = decode_body(msg, limits);
            match decoded.status {
                DecodeStatus::Complete => Ok(decoded.bytes),
                DecodeStatus::Truncated { limit } => Err(SavePartError::TooLarge { limit }),
                DecodeStatus::Unsupported(c) => Err(SavePartError::NotDecoded(format!(
                    "{} is not supported",
                    coding_name(&c)
                ))),
                DecodeStatus::Failed(e) => Err(SavePartError::NotDecoded(e.to_string())),
            }
        }
    }
}

fn coding_name(c: &ContentCoding) -> String {
    match c {
        ContentCoding::Gzip => "gzip".to_owned(),
        ContentCoding::Deflate => "deflate".to_owned(),
        ContentCoding::Brotli => "br".to_owned(),
        ContentCoding::Zstd => "zstd".to_owned(),
        ContentCoding::Compress => "compress".to_owned(),
        ContentCoding::Other(name) => sanitize_file_name(name),
    }
}

/// `name` made safe as a file name: every byte outside `A-Z a-z 0-9 . - _`
/// becomes `_` (so no `/`, `\`, NUL, control or bidi character survives),
/// leading dots, dashes and underscores are dropped (no hidden file, no
/// `..`, nothing a command line reads as an option),
/// trailing dots too, and the rest is cut at [`MAX_NAME_LEN`] bytes. May
/// return an empty string: the caller supplies the fallback.
pub fn sanitize_file_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped
        .trim_start_matches(['.', '_', '-'])
        .trim_end_matches(['.', '_']);
    // ASCII only by now, so a byte cut is a char cut.
    trimmed.chars().take(MAX_NAME_LEN).collect()
}

/// The last path segment of `url` (an absolute URL or a request-target),
/// without query or fragment; `None` when the path has none (`/`).
fn last_segment(url: &str) -> Option<&str> {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let path = url.get(..end).unwrap_or(url);
    // An absolute URL: the path starts after the authority.
    let path = match path.find("://") {
        Some(i) => {
            let rest = path.get(i + 3..).unwrap_or("");
            rest.find('/').map_or("", |j| rest.get(j..).unwrap_or(""))
        }
        None => path,
    };
    path.rsplit('/').find(|s| !s.is_empty())
}

/// True if `stem` already ends in a short alphanumeric extension.
fn has_extension(stem: &str) -> bool {
    stem.rsplit_once('.').is_some_and(|(base, ext)| {
        !base.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

/// The extension for a body of `msg`'s kind.
fn body_extension(msg: &HttpMessage) -> &'static str {
    let d = msg.body_detection();
    let media = d.media_type.as_deref().unwrap_or("");
    match media {
        "application/pdf" => return "pdf",
        "application/zip" => return "zip",
        "image/png" => return "png",
        "image/jpeg" => return "jpg",
        "image/gif" => return "gif",
        "image/webp" => return "webp",
        "image/svg+xml" => return "svg",
        "text/css" => return "css",
        "text/csv" => return "csv",
        "text/plain" => return "txt",
        "application/javascript" | "text/javascript" | "application/x-javascript" => return "js",
        _ => {}
    }
    match d.kind {
        BodyKind::Json => "json",
        BodyKind::Html => "html",
        BodyKind::Xml => "xml",
        BodyKind::JavaScript => "js",
        BodyKind::Css => "css",
        BodyKind::FormUrlEncoded | BodyKind::PlainText => "txt",
        _ => "bin",
    }
}

/// The default file name for saving `part` of `msg` (`response`: it is a
/// response), named after the last path segment of `url` (the request's
/// URL or target; text a target chose, so it is sanitised).
///
/// - a body: the segment, with an extension by content type when it has
///   none (`report` → `report.json`); as received and still compressed it
///   also gets the coding's (`report.json.gz`), unless the bytes still
///   carry chunk framing, when they are not a bare coded stream (QA-2983);
/// - the whole message: `<segment>.response.http` / `.request.http`;
/// - the headers: `<segment>.response-headers.txt`.
///
/// With no usable segment the stem is `index`.
pub fn default_file_name(
    url: Option<&str>,
    msg: &HttpMessage,
    response: bool,
    part: SavePart,
) -> String {
    let stem = url
        .and_then(last_segment)
        .map(sanitize_file_name)
        .map(|s| s.chars().take(MAX_STEM_LEN).collect::<String>())
        .map(|s| s.trim_end_matches(['.', '_']).to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "index".to_owned());
    let side = if response { "response" } else { "request" };
    let name = match part {
        SavePart::Whole => format!("{stem}.{side}.http"),
        SavePart::Headers => format!("{stem}.{side}-headers.txt"),
        SavePart::Body | SavePart::BodyDecoded => {
            let mut name = if has_extension(&stem) {
                stem
            } else {
                format!("{stem}.{}", body_extension(msg))
            };
            if part == SavePart::Body {
                let detection = msg.body_detection();
                // QA-2983: a body still chunk-framed is not a bare coded
                // stream, so the coding's extension would name a file that
                // does not open as that coding; it is added only when the
                // bytes as received are the coded stream itself.
                let coding = if detection.chunked {
                    None
                } else {
                    detection.content_encoding.last().and_then(|c| match c {
                        ContentCoding::Gzip => Some("gz"),
                        ContentCoding::Brotli => Some("br"),
                        ContentCoding::Zstd => Some("zst"),
                        ContentCoding::Deflate => Some("zz"),
                        _ => None,
                    })
                };
                if let Some(ext) = coding.filter(|e| !name.ends_with(&format!(".{e}"))) {
                    name.push('.');
                    name.push_str(ext);
                }
            }
            name
        }
    };
    name.chars().take(MAX_NAME_LEN).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(head: &str, body: &[u8]) -> HttpMessage {
        let mut raw = head.as_bytes().to_vec();
        raw.extend_from_slice(body);
        HttpMessage::response(raw)
    }

    #[test]
    fn parts_are_exact_byte_ranges() {
        let m = resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n", b"ok");
        let l = DecodeLimits::default();
        assert_eq!(
            part_bytes(&m, SavePart::Whole, &l).as_deref(),
            Ok(m.as_bytes())
        );
        assert_eq!(
            part_bytes(&m, SavePart::Headers, &l).as_deref(),
            Ok(&b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n"[..])
        );
        assert_eq!(
            part_bytes(&m, SavePart::Body, &l).as_deref(),
            Ok(&b"ok"[..])
        );
        assert_eq!(
            part_bytes(&m, SavePart::BodyDecoded, &l).as_deref(),
            Ok(&b"ok"[..])
        );
        let empty = resp("HTTP/1.1 204 No Content\r\n\r\n", b"");
        assert_eq!(
            part_bytes(&empty, SavePart::Body, &l),
            Err(SavePartError::NoBody)
        );
        assert_eq!(
            part_bytes(&empty, SavePart::BodyDecoded, &l),
            Err(SavePartError::NoBody)
        );
        // A message with no blank line: the head is all of it.
        let odd = HttpMessage::response(b"HTTP/1.1 200 OK".to_vec());
        assert_eq!(
            part_bytes(&odd, SavePart::Headers, &l).as_deref(),
            Ok(&b"HTTP/1.1 200 OK"[..])
        );
    }

    #[test]
    fn a_decoded_body_is_whole_or_refused() {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&vec![b'a'; 100_000]).expect("write");
        let gz = enc.finish().expect("finish");
        let m = resp("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", &gz);
        let all = part_bytes(&m, SavePart::BodyDecoded, &DecodeLimits::default());
        assert_eq!(all.map(|b| b.len()), Ok(100_000));
        assert_eq!(
            part_bytes(&m, SavePart::Body, &DecodeLimits::default()),
            Ok(gz.clone())
        );
        // A bomb is refused, not written cut.
        assert_eq!(
            part_bytes(
                &m,
                SavePart::BodyDecoded,
                &DecodeLimits { max_output: 1000 }
            ),
            Err(SavePartError::TooLarge { limit: 1000 })
        );
        let mut cut = gz;
        cut.truncate(cut.len() / 2);
        let m = resp("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", &cut);
        assert!(matches!(
            part_bytes(&m, SavePart::BodyDecoded, &DecodeLimits::default()),
            Err(SavePartError::NotDecoded(_))
        ));
    }

    #[test]
    fn names_from_a_target_are_made_safe() {
        for (raw, want) in [
            ("report.pdf", "report.pdf"),
            ("../../etc/passwd", "etc_passwd"),
            ("..", ""),
            (".bashrc", "bashrc"),
            ("a/b\\c", "a_b_c"),
            ("na\u{202e}me\0.txt", "na_me_.txt"),
            ("  spaced name  ", "spaced_name"),
            ("-rf", "rf"),
            ("trailing...", "trailing"),
        ] {
            assert_eq!(sanitize_file_name(raw), want, "{raw:?}");
        }
        let long = sanitize_file_name(&"x".repeat(500));
        assert_eq!(long.len(), MAX_NAME_LEN);
        for name in ["../../x", "%2e%2e%2f", "a\nb", "\u{feff}x"] {
            let s = sanitize_file_name(name);
            assert!(
                !s.contains('/') && !s.contains('\\') && !s.starts_with('.'),
                "{s}"
            );
            assert!(s.is_ascii());
        }
    }

    #[test]
    fn default_names() {
        let json = resp(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n",
            b"\x1f\x8b",
        );
        let name = |url: Option<&str>, part| default_file_name(url, &json, true, part);
        let u = Some("https://shop.test/api/v1/report?id=7#top");
        assert_eq!(name(u, SavePart::BodyDecoded), "report.json");
        assert_eq!(name(u, SavePart::Body), "report.json.gz");
        assert_eq!(name(u, SavePart::Whole), "report.response.http");
        assert_eq!(name(u, SavePart::Headers), "report.response-headers.txt");
        assert_eq!(
            default_file_name(u, &json, false, SavePart::Whole),
            "report.request.http"
        );
        // An extension the URL has is kept.
        assert_eq!(
            name(Some("/static/app.min.js?v=3"), SavePart::BodyDecoded),
            "app.min.js"
        );
        // No segment, no URL: `index`.
        assert_eq!(
            name(Some("https://shop.test/"), SavePart::BodyDecoded),
            "index.json"
        );
        assert_eq!(
            name(Some("https://shop.test"), SavePart::BodyDecoded),
            "index.json"
        );
        assert_eq!(name(None, SavePart::Whole), "index.response.http");
        // A hostile segment: nothing of its path survives.
        assert_eq!(
            name(
                Some("/x/..%2f..%2f.ssh%2fauthorized_keys"),
                SavePart::BodyDecoded
            ),
            "2f.._2f.ssh_2fauthorized_keys.json"
        );
        let hostile = name(Some("/a/.%00..\\..\\evil"), SavePart::Whole);
        assert!(!hostile.contains('/') && !hostile.contains('\\') && !hostile.starts_with('.'));
        // Bounded, whatever the URL.
        let long = format!("/{}", "a".repeat(4000));
        assert!(name(Some(&long), SavePart::Whole).len() <= MAX_NAME_LEN);
        // A binary body with no type.
        let bin = resp("HTTP/1.1 200 OK\r\n\r\n", b"\x00\x01\x02\xff");
        assert_eq!(
            default_file_name(Some("/download"), &bin, true, SavePart::Body),
            "download.bin"
        );
    }

    /// QA-2983: a body as received that is still chunk-framed is not a
    /// bare gzip stream, so its default name takes no `.gz` (the file
    /// would not open as gzip); unframed, it keeps the coding's.
    #[test]
    fn qa2983_a_chunk_framed_body_gets_no_coding_extension() {
        let u = Some("https://shop.test/api/v1/report?id=7");
        let plain = resp(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n",
            b"\x1f\x8b",
        );
        assert_eq!(
            default_file_name(u, &plain, true, SavePart::Body),
            "report.json.gz"
        );
        let chunked = resp(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"2\r\n\x1f\x8b\r\n0\r\n\r\n",
        );
        assert_eq!(
            default_file_name(u, &chunked, true, SavePart::Body),
            "report.json",
            "a chunk-framed body is not a .gz file"
        );
        // The decoded part never carried the coding's extension.
        assert_eq!(
            default_file_name(u, &chunked, true, SavePart::BodyDecoded),
            "report.json"
        );
    }

    /// True when `name` is a safe single file name: never empty, no
    /// separator, no control character, no leading dot or dash, bounded.
    fn safe(name: &str) -> bool {
        !name.is_empty()
            && !name.contains(['/', '\\', '\0'])
            && !name.chars().any(char::is_control)
            && !name.starts_with(['.', '-'])
            && name.len() <= MAX_NAME_LEN
    }

    proptest::proptest! {
        /// Playtest E7 (QA): whatever a target writes in its URL, the
        /// sanitised name is safe (or empty, for the caller's fallback).
        #[test]
        fn sanitize_file_name_is_always_safe(name in proptest::prelude::any::<String>()) {
            let out = sanitize_file_name(&name);
            proptest::prop_assert!(out.is_empty() || safe(&out), "{out:?} from {name:?}");
            proptest::prop_assert!(out.is_ascii());
        }

        /// ... and the default name built from it is never empty.
        #[test]
        fn the_default_name_is_safe_and_never_empty(
            url in proptest::prelude::any::<String>(),
            response in proptest::prelude::any::<bool>(),
            part in 0usize..4,
        ) {
            let parts = [SavePart::Whole, SavePart::Headers, SavePart::Body, SavePart::BodyDecoded];
            let part = parts.get(part).copied().unwrap_or(SavePart::Whole);
            let msg = resp("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", b"x");
            let out = default_file_name(Some(&url), &msg, response, part);
            proptest::prop_assert!(safe(&out), "{out:?} from {url:?}");
            let abs = format!("https://h.test/{url}");
            let out = default_file_name(Some(&abs), &msg, response, part);
            proptest::prop_assert!(safe(&out), "{out:?} from {url:?}");
        }
    }
}
