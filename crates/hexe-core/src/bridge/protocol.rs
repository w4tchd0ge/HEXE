//! The bridge's wire format, protocol v1 (`docs/design/hexglass.md` §5).
//!
//! UTF-8 JSON, one message per WebSocket text frame:
//!
//! ```text
//! request  { "v": 1, "id": 17, "type": "intercept.set", "body": { … } }
//! reply    { "v": 1, "re": 17, "type": "ok" | "error" | "welcome" | …, "body": { … } }
//! push     { "v": 1, "type": "event.intercept", "body": { … } }
//! ```
//!
//! Unknown fields are ignored; an unknown `type` fails loudly with
//! `unsupported_type`. Decoding never panics on hostile input (proptest below):
//! every way a frame can be wrong becomes a [`DecodeError`] the listener turns
//! into an `error` reply.

use serde_json::{json, Map, Value};

/// The one protocol version this HEXE speaks.
pub const VERSION: u64 = 1;
/// Largest text frame accepted, in bytes.
pub const MAX_FRAME: usize = 1 << 20;
/// Largest request id: `2^53 - 1`, so a JavaScript number holds it exactly.
pub const MAX_ID: u64 = (1 << 53) - 1;

/// Every request type a client may send.
///
/// None of them makes HEXE send anything to a target: see
/// [`RequestType::sends_to_target`] and the test that pins it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestType {
    /// The handshake answer.
    Hello,
    /// Keepalive.
    Ping,
    /// Project, scope generation, intercept state, menu letters.
    Status,
    /// Classify URLs against the scope.
    ScopeCheck,
    /// Ask the operator to include a host (Target's confirm + undo).
    ScopeAddHost,
    /// Turn HEXE's one intercept switch on or off.
    InterceptSet,
    /// Move the TUI to a place.
    HexeGo,
    /// Find the history rows of a page request.
    HistoryFind,
    /// Show a history row in Traffic.
    TrafficShow,
    /// Open a preloaded Recast tab (never sent).
    RecastOpen,
    /// Open a preloaded Ritual tab (never sent).
    RitualOpen,
    /// Record captured cookies, storage and endpoints.
    CaptureState,
    /// The active canary ids.
    CanaryWatchlist,
    /// A canary seen in the DOM.
    CanarySighting,
}

impl RequestType {
    /// Every request type, in protocol-table order.
    pub const ALL: [RequestType; 14] = [
        Self::Hello,
        Self::Ping,
        Self::Status,
        Self::ScopeCheck,
        Self::ScopeAddHost,
        Self::InterceptSet,
        Self::HexeGo,
        Self::HistoryFind,
        Self::TrafficShow,
        Self::RecastOpen,
        Self::RitualOpen,
        Self::CaptureState,
        Self::CanaryWatchlist,
        Self::CanarySighting,
    ];

    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hello => "hello",
            Self::Ping => "ping",
            Self::Status => "status",
            Self::ScopeCheck => "scope.check",
            Self::ScopeAddHost => "scope.add_host",
            Self::InterceptSet => "intercept.set",
            Self::HexeGo => "hexe.go",
            Self::HistoryFind => "history.find",
            Self::TrafficShow => "traffic.show",
            Self::RecastOpen => "recast.open",
            Self::RitualOpen => "ritual.open",
            Self::CaptureState => "capture.state",
            Self::CanaryWatchlist => "canary.watchlist",
            Self::CanarySighting => "canary.sighting",
        }
    }

    /// Parse a wire name.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// Whether handling this message makes HEXE send a request to a target.
    ///
    /// Always `false`: the bridge's invariant (§4). Recast and Ritual open
    /// preloaded tabs; turning intercept off forwards held requests exactly as
    /// `Ctrl+T` does, which is the operator's own switch, not a new send.
    pub const fn sends_to_target(self) -> bool {
        false
    }

    /// Whether the type acts on HEXE (as opposed to reading or reporting).
    /// The extension accepts these only from its popup, shortcuts and context
    /// menus, never from a content script (R3-1); `background/origin.js`
    /// mirrors this list and a test keeps the two equal.
    pub const fn is_control(self) -> bool {
        matches!(
            self,
            Self::ScopeAddHost
                | Self::InterceptSet
                | Self::HexeGo
                | Self::TrafficShow
                | Self::RecastOpen
                | Self::RitualOpen
                | Self::CaptureState
        )
    }
}

/// Error codes of an `error` reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// No common protocol version.
    UnsupportedVersion,
    /// Unknown message type.
    UnsupportedType,
    /// A field fails validation (`detail.field`).
    BadBody,
    /// Not authenticated.
    Unauthorized,
    /// The URL is outside the project scope.
    OutOfScope,
    /// A refused request has no history row.
    NotRecorded,
    /// No project is open.
    NoProject,
    /// Over a size cap.
    TooLarge,
    /// Over the message rate.
    RateLimited,
    /// HEXE cannot answer in time.
    Busy,
    /// The operator refused.
    Denied,
    /// A HEXE-side error.
    Internal,
}

impl ErrorCode {
    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedVersion => "unsupported_version",
            Self::UnsupportedType => "unsupported_type",
            Self::BadBody => "bad_body",
            Self::Unauthorized => "unauthorized",
            Self::OutOfScope => "out_of_scope",
            Self::NotRecorded => "not_recorded",
            Self::NoProject => "no_project",
            Self::TooLarge => "too_large",
            Self::RateLimited => "rate_limited",
            Self::Busy => "busy",
            Self::Denied => "denied",
            Self::Internal => "internal",
        }
    }
}

/// A decoded request.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// The client's id, echoed as `re`.
    pub id: u64,
    /// What is asked.
    pub kind: RequestType,
    /// The body, always a JSON object (`{}` when absent).
    pub body: Map<String, Value>,
}

/// A frame that is not a valid request. `re` is the id when one could be read,
/// so the error reply can name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    /// The id, if the frame carried a valid one.
    pub re: Option<u64>,
    /// The error code for the reply.
    pub code: ErrorCode,
    /// A short reason for the log and the reply's `message`.
    pub message: String,
    /// The offending field or type name, for `detail`.
    pub detail: Option<(&'static str, String)>,
}

impl DecodeError {
    fn new(re: Option<u64>, code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            re,
            code,
            message: message.into(),
            detail: None,
        }
    }

    fn field(re: Option<u64>, field: &str, message: impl Into<String>) -> Self {
        Self {
            detail: Some(("field", field.to_owned())),
            ..Self::new(re, ErrorCode::BadBody, message)
        }
    }

    /// The `error` reply for this failure.
    pub fn to_reply(&self) -> String {
        let detail = match &self.detail {
            Some((k, v)) => json!({ *k: v }),
            None => json!({}),
        };
        error(self.re, self.code, &self.message, detail)
    }
}

/// Decode one text frame into a request.
pub fn decode(frame: &str) -> Result<Request, DecodeError> {
    if frame.len() > MAX_FRAME {
        return Err(DecodeError::new(
            None,
            ErrorCode::TooLarge,
            "frame over 1 MiB",
        ));
    }
    let value: Value = serde_json::from_str(frame)
        .map_err(|_| DecodeError::new(None, ErrorCode::BadBody, "not JSON"))?;
    let Value::Object(mut obj) = value else {
        return Err(DecodeError::new(
            None,
            ErrorCode::BadBody,
            "not a JSON object",
        ));
    };

    // The id first, so every later error can name it.
    let id = match obj.get("id") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(id) if (1..=MAX_ID).contains(&id) => id,
            _ => {
                return Err(DecodeError::field(
                    None,
                    "id",
                    "id must be an integer in 1..2^53",
                ))
            }
        },
        Some(_) => {
            return Err(DecodeError::field(
                None,
                "id",
                "id must be an integer in 1..2^53",
            ))
        }
        None => return Err(DecodeError::field(None, "id", "a request needs an id")),
    };
    let re = Some(id);

    match obj.get("v") {
        Some(Value::Number(n)) if n.as_u64() == Some(VERSION) => {}
        _ => {
            return Err(DecodeError::new(
                re,
                ErrorCode::UnsupportedVersion,
                "only protocol v1 is spoken",
            ))
        }
    }

    let kind = match obj.get("type") {
        Some(Value::String(t)) => match RequestType::parse(t) {
            Some(kind) => kind,
            None => {
                let shown: String = t.chars().take(64).collect();
                return Err(DecodeError {
                    detail: Some(("type", shown)),
                    ..DecodeError::new(re, ErrorCode::UnsupportedType, "unknown message type")
                });
            }
        },
        _ => return Err(DecodeError::field(re, "type", "type must be a string")),
    };

    let body = match obj.remove("body") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        Some(_) => return Err(DecodeError::field(re, "body", "body must be an object")),
    };

    Ok(Request { id, kind, body })
}

fn envelope(re: Option<u64>, kind: &str, body: Value) -> String {
    let mut m = Map::new();
    m.insert("v".into(), json!(VERSION));
    if let Some(re) = re {
        m.insert("re".into(), json!(re));
    }
    m.insert("type".into(), json!(kind));
    m.insert("body".into(), body);
    Value::Object(m).to_string()
}

/// A successful reply of type `ok`.
pub fn ok(re: u64, body: Value) -> String {
    envelope(Some(re), "ok", body)
}

/// A reply with its own type (`welcome`, `pending_operator`, …).
pub fn reply(re: u64, kind: &str, body: Value) -> String {
    envelope(Some(re), kind, body)
}

/// An `error` reply. `re` is `None` when the frame had no readable id.
pub fn error(re: Option<u64>, code: ErrorCode, message: &str, detail: Value) -> String {
    envelope(
        re,
        "error",
        json!({ "code": code.as_str(), "message": message, "detail": detail }),
    )
}

/// A push (`event.*`, `challenge`), which answers no request.
pub fn push(kind: &str, body: Value) -> String {
    envelope(None, kind, body)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn err(frame: &str) -> DecodeError {
        decode(frame).unwrap_err()
    }

    #[test]
    fn every_type_round_trips_its_name() {
        for t in RequestType::ALL {
            assert_eq!(RequestType::parse(t.as_str()), Some(t));
            let r = decode(&format!(r#"{{"v":1,"id":5,"type":"{}"}}"#, t.as_str())).unwrap();
            assert_eq!((r.id, r.kind), (5, t));
            assert!(r.body.is_empty());
        }
    }

    /// The bridge's invariant (§4): no message makes HEXE send to a target.
    #[test]
    fn exposes_no_target_send() {
        assert!(RequestType::ALL.iter().all(|t| !t.sends_to_target()));
    }

    #[test]
    fn control_verbs_are_exactly_the_acting_ones() {
        let control: Vec<_> = RequestType::ALL
            .iter()
            .filter(|t| t.is_control())
            .map(|t| t.as_str())
            .collect();
        assert_eq!(
            control,
            [
                "scope.add_host",
                "intercept.set",
                "hexe.go",
                "traffic.show",
                "recast.open",
                "ritual.open",
                "capture.state"
            ]
        );
    }

    #[test]
    fn unknown_type_fails_loudly_and_names_it() {
        let e = err(r#"{"v":1,"id":2,"type":"nope","body":{}}"#);
        assert_eq!((e.re, e.code), (Some(2), ErrorCode::UnsupportedType));
        let reply: Value = serde_json::from_str(&e.to_reply()).unwrap();
        assert_eq!(reply["re"], 2);
        assert_eq!(reply["type"], "error");
        assert_eq!(reply["body"]["code"], "unsupported_type");
        assert_eq!(reply["body"]["detail"]["type"], "nope");
    }

    #[test]
    fn bad_frames_get_their_code() {
        assert_eq!(err("nope").code, ErrorCode::BadBody);
        assert_eq!(err("[1]").code, ErrorCode::BadBody);
        assert_eq!(
            err(r#"{"v":1,"type":"ping"}"#).detail,
            Some(("field", "id".into()))
        );
        assert_eq!(err(r#"{"v":1,"id":0,"type":"ping"}"#).re, None);
        assert_eq!(
            err(r#"{"v":1,"id":9007199254740992,"type":"ping"}"#).code,
            ErrorCode::BadBody
        );
        assert_eq!(
            err(r#"{"v":1,"id":1.5,"type":"ping"}"#).code,
            ErrorCode::BadBody
        );
        assert_eq!(
            err(r#"{"v":2,"id":3,"type":"ping"}"#).code,
            ErrorCode::UnsupportedVersion
        );
        assert_eq!(err(r#"{"id":3,"type":"ping"}"#).re, Some(3));
        assert_eq!(
            err(r#"{"v":1,"id":3,"type":7}"#).detail,
            Some(("field", "type".into()))
        );
        assert_eq!(
            err(r#"{"v":1,"id":3,"type":"ping","body":[]}"#).detail,
            Some(("field", "body".into()))
        );
        let big = format!(
            r#"{{"v":1,"id":3,"type":"ping","body":{{"x":"{}"}}}}"#,
            "a".repeat(MAX_FRAME)
        );
        assert_eq!(err(&big).code, ErrorCode::TooLarge);
    }

    #[test]
    fn unknown_fields_are_ignored_and_null_body_is_empty() {
        let r = decode(r#"{"v":1,"id":4,"type":"intercept.set","extra":true,"body":{"on":false}}"#)
            .unwrap();
        assert_eq!(r.body.get("on"), Some(&Value::Bool(false)));
        assert!(decode(r#"{"v":1,"id":4,"type":"ping","body":null}"#)
            .unwrap()
            .body
            .is_empty());
    }

    #[test]
    fn encoders_write_the_envelope() {
        let v: Value = serde_json::from_str(&ok(17, json!({"on": false, "forwarded": 3}))).unwrap();
        assert_eq!(
            v,
            json!({"v":1,"re":17,"type":"ok","body":{"on":false,"forwarded":3}})
        );
        let p: Value =
            serde_json::from_str(&push("event.intercept", json!({"on": true, "pending": 2})))
                .unwrap();
        assert!(p.get("re").is_none());
        assert_eq!(p["type"], "event.intercept");
        let e: Value =
            serde_json::from_str(&error(None, ErrorCode::Busy, "late", json!({}))).unwrap();
        assert!(e.get("re").is_none());
        assert_eq!(e["body"]["code"], "busy");
    }

    proptest! {
        #[test]
        fn decode_never_panics(s in ".{0,512}") {
            let _ = decode(&s);
        }

        #[test]
        fn decode_never_panics_on_near_valid(id in any::<i64>(), v in any::<i64>(), t in "[a-z._]{0,20}", body in ".{0,64}") {
            let frame = format!(r#"{{"v":{v},"id":{id},"type":"{t}","body":{body}}}"#);
            if let Err(e) = decode(&frame) {
                let reply: Value = serde_json::from_str(&e.to_reply()).unwrap();
                prop_assert_eq!(&reply["type"], "error");
            }
        }
    }
}
