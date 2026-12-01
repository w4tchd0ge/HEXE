//! Resolve a request-editor selection to a graph node (QA-1244).
//!
//! The pivot popup is reachable from a row node (a history transaction, a
//! host, a finding). menu-layout §7.1 also wants it reachable from a **param /
//! cookie / value token under the caret** inside a request editor. This module
//! maps the editor's current selection — a byte [`Span`] over the authoritative
//! bytes (C1) — onto a [`NodeId`] through the shared insertion taxonomy
//! ([`crate::insertion`]): a value token becomes a `ParamValue` keyed by its
//! owning param name, a name/key token a bare `ParamName`, a cookie a `Cookie`.
//! Headers, path segments, custom ranges and empty selections are not graph
//! nodes here (`None`), so a stray selection never opens a meaningless pivot.

use crate::http::{HttpMessage, Span, TokenKind};
use crate::insertion::{Context, InsertionPoint};

use super::node::NodeId;

/// The entity-graph node a request-editor selection stands on, if it is a
/// pivotable param / cookie token. Pure; never panics on an out-of-range or
/// mid-character span (it simply resolves to `None`).
pub fn node_for_selection(msg: &HttpMessage, span: Span) -> Option<NodeId> {
    if span.is_empty() {
        return None;
    }
    // A value / cookie-value token resolves through the insertion taxonomy,
    // which carries the owning param name and the selected bytes as the value.
    if let Ok(point) = InsertionPoint::from_selection(msg, span) {
        if let Some(node) = node_for_point(&point) {
            return Some(node);
        }
    }
    // A name / key token is a bare param or cookie node on its own (discovery
    // marks only values as points, so `from_selection` classifies these as
    // `Custom`). Match the selected token directly — body JSON keys live in the
    // body token list, so both are chained, exactly as `classify_selection`.
    let token = msg
        .tokens()
        .iter()
        .chain(&msg.body_tokens().selectable)
        .find(|t| t.span == span)?;
    let text = || String::from_utf8_lossy(msg.span_bytes(span)).into_owned();
    match token.kind {
        TokenKind::QueryParamName | TokenKind::BodyParamName | TokenKind::JsonKey => {
            Some(NodeId::ParamName(text()))
        }
        TokenKind::CookieName => Some(NodeId::Cookie(text())),
        _ => None,
    }
}

/// Maps a classified insertion point onto a graph node (value contexts only;
/// name/key contexts never reach here — see [`node_for_selection`]).
fn node_for_point(point: &InsertionPoint) -> Option<NodeId> {
    match &point.context {
        Context::ParamValue
        | Context::BodyFormValue
        | Context::BodyMultipartValue
        | Context::BodyJsonValue(_) => Some(NodeId::ParamValue {
            name: point.name.clone(),
            value: String::from_utf8_lossy(&point.base_value).into_owned(),
        }),
        Context::CookieValue => Some(NodeId::Cookie(point.name.clone())),
        _ => None,
    }
}
