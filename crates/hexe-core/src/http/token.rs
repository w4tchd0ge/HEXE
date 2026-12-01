//! Region and token classification of message offsets.
//!
//! Two granularities are exposed by [`HttpMessage`](super::HttpMessage):
//!
//! * [`Region`]s tile the whole buffer (every byte belongs to exactly one) and
//!   drive region-aware highlighting (C3). A line's terminator is classified
//!   with that line: the start-line's CRLF is `StartLine`, a header's CRLF is
//!   `HeaderValue` (as is trailing whitespace after the value), and the blank
//!   line is `BlankLine`.
//! * [`Token`]s are the semantic units a user wants to select with a
//!   double-click or "expand selection": a cookie value, a parameter name, a
//!   path segment and so on. Tokens may nest (a cookie value lies inside the
//!   `Cookie` header value); [`HttpMessage::token_at`](super::HttpMessage::token_at)
//!   returns the innermost one.
//!
//! # Selection expansion order (consumed by E1)
//!
//! Expanding a selection grows it through, in order:
//!
//! 1. the innermost token containing it (e.g. `CookieValue`),
//! 2. any enclosing, strictly larger token (e.g. the whole `HeaderValue`),
//! 3. the logical line (a header including folded continuations, the
//!    start-line, or one line of the body), excluding its terminator,
//! 4. the section: start-line, header block, blank line, or body,
//! 5. the whole message.
//!
//! [`HttpMessage::expand_selection`](super::HttpMessage::expand_selection)
//! implements one step of this order.
//!
//! Head tokens include the request-target's authority with its host and
//! port, the fragment, the reason phrase, `Set-Cookie` attributes and the
//! inside of a quoted cookie value (E1), so `"x y"` selects `x y` first.
//!
//! Head tokens, url-encoded and multipart body parameters live in
//! [`HttpMessage::tokens`](super::HttpMessage::tokens). Finer body tokens
//! (JSON keys and values, markup tags, attributes and text) come from the
//! lazily tokenized body ([`BodyTokens::selectable`](super::BodyTokens::selectable));
//! `token_at` and `expand_selection` consult both, so a JSON string value
//! expands to its enclosing object, then the line, then the body.

use super::span::Span;

/// Coarse classification of a byte offset; regions tile the whole buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    /// The request- or status-line, including its terminator.
    StartLine,
    /// A header field name.
    HeaderName,
    /// `:` and the whitespace around it.
    HeaderSeparator,
    /// A header value through the end of its line (terminator included).
    HeaderValue,
    /// The empty line that ends the head.
    BlankLine,
    /// The message body.
    Body,
}

/// What a [`Token`] denotes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TokenKind {
    /// Request method.
    Method,
    /// A non-empty path segment between slashes.
    PathSegment,
    /// Query parameter name.
    QueryParamName,
    /// Query parameter value.
    QueryParamValue,
    /// Protocol version on the start-line.
    Version,
    /// Response status code.
    StatusCode,
    /// Header field name.
    HeaderName,
    /// A whole (trimmed) header value.
    HeaderValue,
    /// Cookie name in `Cookie` or `Set-Cookie`.
    CookieName,
    /// Cookie value in `Cookie` or `Set-Cookie` (may contain `=`).
    CookieValue,
    /// The inside of a double-quoted cookie value (`x y` in `a="x y"`),
    /// nested in its [`TokenKind::CookieValue`].
    CookieValueContent,
    /// A `Set-Cookie` attribute name (`Path`, `HttpOnly`, …).
    CookieAttributeName,
    /// A `Set-Cookie` attribute value (`/` in `Path=/`).
    CookieAttributeValue,
    /// The authority of an absolute-form (`http://user@h:8080/`) or
    /// `CONNECT` (`h:443`) request-target.
    Authority,
    /// The host of an authority (`[::1]` keeps its brackets), in the
    /// request-target or a `Host` header value with a port or user info.
    Host,
    /// The port of an authority (digits only).
    Port,
    /// The request-target's fragment, after `#` (clients rarely send one).
    Fragment,
    /// A response's reason phrase (`Not Found`).
    ReasonPhrase,
    /// Body parameter name: a url-encoded name, or a multipart part's
    /// `name="…"` value (quotes excluded).
    BodyParamName,
    /// Body parameter value: a url-encoded value, or a multipart part body.
    BodyParamValue,
    /// A multipart part's `filename="…"` value (quotes excluded).
    MultipartFilename,
    /// A multipart part header's field name.
    PartHeaderName,
    /// A multipart part header's (trimmed) value.
    PartHeaderValue,
    /// A JSON object key, quotes excluded.
    JsonKey,
    /// A JSON value: a string's contents (quotes excluded), a number or
    /// literal, or a whole object/array including its brackets.
    JsonValue,
    /// An XML/HTML start- or end-tag name.
    MarkupTagName,
    /// An XML/HTML attribute name.
    MarkupAttrName,
    /// An XML/HTML attribute value, quotes excluded.
    MarkupAttrValue,
    /// XML/HTML text content (or CDATA contents), surrounding whitespace
    /// excluded.
    MarkupText,
}

/// A selectable semantic unit with its exact byte span (never empty).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    /// What the token is.
    pub kind: TokenKind,
    /// Where it is in the raw buffer.
    pub span: Span,
}
