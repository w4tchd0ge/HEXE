//! HTTP message model: raw bytes are authoritative, parsed fields are views.
//!
//! [`HttpMessage`] owns the exact bytes of a request or response. Start-line,
//! headers, cookies, parameters and body are parsed lazily by a lenient,
//! never-failing parser ([`parse::parse`]) and cached; every field is a
//! [`Span`] into the raw buffer, so highlighting, token-aware selection and
//! insertion points address bytes precisely, and binary or non-UTF-8 content
//! survives untouched. Text is only ever a lossy display view.
//!
//! Mutation ([`HttpMessage::replace_span`], [`HttpMessage::set_header`], …)
//! rewrites bytes and invalidates the cache. Nothing is "fixed up" behind the
//! user's back: `Content-Length` is only recalculated on explicit request via
//! [`HttpMessage::with_updated_content_length`].
//!
//! Body content is classified by [`body::detect`] (`Content-Type` first, then
//! sniffing) and tokenized span-exactly by [`body::tokenize`]; both are cached
//! per message ([`HttpMessage::body_detection`], [`HttpMessage::body_tokens`]).
//!
//! [`decode`] derives the *decoded body view* (chunk framing removed, then
//! `Content-Encoding` reversed, under one output cap) without touching the
//! raw bytes.
//!
//! [`display`] maps byte offsets to and from (line, display column) for
//! editors: CRLF as one break, tabs and wide characters by cell width, and
//! invalid UTF-8 as per-byte `\xNN` escapes so the map stays 1:1.

pub mod body;
pub mod brief;
pub mod decode;
pub mod display;
mod h2;
mod message;
pub mod multipart;
pub mod parse;
pub mod save;
mod span;
pub mod token;
mod typed;

pub use body::{
    BinaryKind, BodyKind, BodyLimits, BodyToken, BodyTokenKind, BodyTokens, Bom, ContentCoding,
    Detection, DetectionSource, SkipReason, TokenizeStatus,
};
pub use decode::{
    decode_body, decoded_view, BodyDecodeError, DecodeLimits, DecodeStatus, DecodeStep,
    DecodedBody, DecodedView,
};
pub use display::{DisplayOptions, DisplayPos, Glyph, GlyphKind, Glyphs, LineIndex};
pub use message::{BodyMut, DeclaredLength, HttpMessage, LengthMismatch};
pub use multipart::{Multipart, MultipartPart};
pub use parse::{
    BodyParamFormat, Cookie, Header, HttpVersion, Line, LineEnding, LineEndingStyle, MessageKind,
    Param, ParsedMessage, RequestLine, SetCookie, StartLine, StatusLine,
};
pub use span::Span;
pub use token::{Region, Token, TokenKind};
pub use typed::EditSource;

/// Detects what `msg`'s body contains (`Content-Type` first, then sniffing).
/// Equivalent to `msg.body_detection().clone()`.
pub fn detect_body_kind(msg: &HttpMessage) -> Detection {
    msg.body_detection().clone()
}

/// Errors from editing an [`HttpMessage`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HttpError {
    /// An edit addressed bytes outside the buffer (or an inverted span).
    #[error("span {}..{} is out of bounds for a {len}-byte message", span.start, span.end)]
    SpanOutOfBounds {
        /// The offending span.
        span: Span,
        /// The buffer length.
        len: usize,
    },
    /// Two edits in one batch overlap.
    #[error("edit at {}..{} overlaps a previous edit", span.start, span.end)]
    OverlappingEdits {
        /// The second of the overlapping spans.
        span: Span,
    },
}

#[cfg(test)]
mod c5_tests;
#[cfg(test)]
mod e1_tests;
#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod tests;
