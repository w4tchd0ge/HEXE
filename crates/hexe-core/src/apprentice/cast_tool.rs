//! `propose_cast` (QC4, `docs/ux/quick-cast.md` "Ask Apprentice…"): the
//! Tier-1 tool through which the Apprentice proposes a **Cast** for the
//! operator to review in Quick Cast's configurator.
//!
//! Modelled on `cook_recipe`: typed arguments (`deny_unknown_fields` at every
//! level) mirroring the Cast grammar, validated by building a real
//! [`Cast`] (so the core rules apply unchanged), with size caps checked on
//! the raw JSON **before** anything is copied out of it. The result is a
//! [`CastProposal`] HEXE builds from the validated Cast — its TOML
//! ([`Cast::to_toml`]) and a bounded preview — never from model prose. The
//! tool touches nothing: no request is built, nothing is sent or saved. A
//! `file` payload is refused (the model never names a local path).

use serde::Deserialize;
use serde_json::{json, Value};

use super::tools::ToolError;
use crate::cast::{
    slug, BaseSpec, Cast, CastSpec, EncodingChoice, InsertMode, OptionsSpec, PayloadSpec,
    MAX_ENCODE_STEPS, MAX_NAME_LEN,
};
use crate::insertion::Encoding;
use crate::ritual::PayloadCount;
use crate::transmuter::Transform;

/// Most `list` items a proposal may carry.
pub const MAX_ITEMS: usize = 256;
/// Longest `list` item, in bytes.
pub const MAX_ITEM_BYTES: usize = 256;
/// Most bytes all `list` items together may hold.
pub const MAX_LIST_BYTES: usize = 16 * 1024;
/// Most characters of a `chars` set.
pub const MAX_CHARS: usize = 256;
/// Most requests a proposed Cast may send (the operator can widen it in the
/// configurator; a proposal stays small).
pub const MAX_REQUESTS: u64 = 10_000;
/// Longest rationale, in characters.
pub const MAX_RATIONALE: usize = 512;
/// Longest escaped first/last payload preview, in characters.
pub const MAX_PREVIEW: usize = 48;
/// Longest Cast TOML a proposal carries.
pub const MAX_TOML: usize = 32 * 1024;

/// Arguments to `propose_cast`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposeCastArgs {
    /// The Cast's name (its id is the slug).
    pub name: String,
    /// Why this Cast suits the point (short; shown on the card).
    #[serde(default)]
    pub rationale: Option<String>,
    /// The payload source.
    pub payloads: ProposedPayloads,
    /// Where the payload goes (default `replace`).
    #[serde(default)]
    pub insert: InsertMode,
    /// The point's encoding or none (default `context`).
    #[serde(default)]
    pub encoding: EncodingChoice,
    /// Transmuter transform ids applied to each payload, in order.
    #[serde(default)]
    pub encode: Vec<String>,
}

/// The payload kinds a proposal may use (no `file`).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProposedPayloads {
    /// Single raw bytes `from..=to`.
    Bytes {
        /// First byte (default 0).
        #[serde(default)]
        from: u8,
        /// Last byte (default 255).
        #[serde(default = "byte_max")]
        to: u8,
        /// Step (default 1).
        #[serde(default = "one_u8")]
        step: u8,
    },
    /// A number range.
    Numbers {
        /// First number.
        from: i64,
        /// Last number (inclusive).
        to: i64,
        /// Step (default 1).
        #[serde(default = "one_u64")]
        step: u64,
        /// `dec`, `hex` or `HEX` (default `dec`).
        #[serde(default)]
        base: BaseSpec,
        /// Zero-pad to at least this many digits.
        #[serde(default)]
        min_digits: usize,
    },
    /// One payload per character.
    Chars {
        /// The characters.
        set: String,
    },
    /// A short fixed list.
    List {
        /// The payloads.
        items: Vec<String>,
    },
}

const fn byte_max() -> u8 {
    0xff
}
const fn one_u8() -> u8 {
    1
}
const fn one_u64() -> u64 {
    1
}

/// A validated proposal: what the card and the configurator are built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastProposal {
    /// The Cast's name.
    pub name: String,
    /// Its id (the slug of the name).
    pub id: String,
    /// The rationale, trimmed (at most [`MAX_RATIONALE`] characters).
    pub rationale: Option<String>,
    /// Requests one run sends.
    pub requests: u64,
    /// `bytes 0x00–0xff`, `numbers 1–100 · hex`, `chars · 12`, `list · 5 items`.
    pub payloads: String,
    /// `replace`, `append`, `prepend` or `wrap`.
    pub insert: String,
    /// `context` or `none`.
    pub encoding: String,
    /// The encode chain's transform ids.
    pub encode: Vec<String>,
    /// The first payload after the encode chain, escaped (`\xNN`); the
    /// point's own encoding (`encoding = "context"`) is not applied (no
    /// point is known here; the card says so).
    pub first: Option<String>,
    /// The last payload after the encode chain, escaped.
    pub last: Option<String>,
    /// The validated Cast as TOML (round-trips through [`Cast::from_toml`]).
    pub toml: String,
}

/// Builds and validates a proposal from the raw tool arguments. Caps are
/// checked on `arguments` before it is deserialised; every Cast rule
/// (name, encode ids, counts) is the core's own ([`Cast::from_spec`]).
pub fn propose_cast(arguments: Value) -> Result<CastProposal, ToolError> {
    precheck(&arguments)?;
    let args: ProposeCastArgs = serde_json::from_value(arguments)
        .map_err(|e| ToolError::BadArgs(format!("{e} · {GRAMMAR}")))?;
    let name = args.name.trim().to_owned();
    // QA (QC4): the name becomes a menu row and a file's `name` once the
    // operator saves it; bidi overrides / zero-width characters (not
    // control characters, so the Cast rules let them through) would let
    // model text reorder or hide what that row reads.
    for (field, text) in [
        ("name", Some(name.as_str())),
        ("rationale", args.rationale.as_deref()),
    ] {
        if text.is_some_and(|t| t.chars().any(crate::jobs::redact::is_format)) {
            return Err(ToolError::BadArgs(format!(
                "{field}: invisible or direction-changing characters (bidi, zero-width) are refused"
            )));
        }
    }
    let rationale = match args.rationale.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(r) => {
            if r.chars().count() > MAX_RATIONALE {
                return Err(ToolError::BadArgs(format!(
                    "rationale: at most {MAX_RATIONALE} characters"
                )));
            }
            Some(r.to_owned())
        }
    };
    if args.encode.len() > MAX_ENCODE_STEPS {
        return Err(ToolError::BadArgs(format!(
            "encode: at most {MAX_ENCODE_STEPS} transforms"
        )));
    }
    let encode = args
        .encode
        .iter()
        .map(|id| canonical_transform(id))
        .collect::<Result<Vec<_>, _>>()?;
    let (payloads, summary) = payload_spec(args.payloads);
    let spec = CastSpec {
        id: slug(&name),
        name,
        description: rationale.clone(),
        insert: args.insert,
        encoding: args.encoding,
        encode,
        recipe: None,
        payloads,
        options: OptionsSpec::default(),
    };
    let cast = Cast::from_spec(spec, None).map_err(|e| ToolError::BadArgs(e.to_string()))?;
    let requests = match cast.request_count() {
        PayloadCount::Exact(n) if n > MAX_REQUESTS => {
            return Err(ToolError::BadArgs(format!(
                "{n} requests, a proposal sends at most {MAX_REQUESTS} · narrow the range"
            )))
        }
        PayloadCount::Exact(n) => n,
        PayloadCount::AtMost(_) | PayloadCount::Unknown => {
            return Err(ToolError::BadArgs("the request count is unknown".into()))
        }
    };
    let toml = cast
        .to_toml()
        .map_err(|e| ToolError::Internal(e.to_string()))?;
    if toml.len() > MAX_TOML {
        return Err(ToolError::BadArgs(format!(
            "the Cast is too large ({} bytes of TOML, at most {MAX_TOML})",
            toml.len()
        )));
    }
    let preview = cast.preview(&Encoding::None);
    let shown = |b: Option<Vec<u8>>| b.map(|b| escape_preview(&b, MAX_PREVIEW));
    Ok(CastProposal {
        name: cast.name().to_owned(),
        id: cast.id().to_owned(),
        rationale,
        requests,
        payloads: summary,
        insert: cast.insert().id().to_owned(),
        encoding: match cast.spec().encoding {
            EncodingChoice::Context => "context",
            EncodingChoice::None => "none",
        }
        .to_owned(),
        encode: cast.spec().encode.clone(),
        first: shown(preview.first),
        last: shown(preview.last),
        toml,
    })
}

/// The bounded reply the model gets: what HEXE kept, and that nothing ran.
pub fn reply(p: &CastProposal) -> Value {
    json!({
        "name": p.name,
        "id": p.id,
        "requests": p.requests,
        "first": p.first,
        "last": p.last,
        "preview": "first/last after the encode chain, before the point's own encoding",
        "state": "proposed · the operator reviews it in Quick Cast; nothing was sent or saved",
    })
}

/// The argument grammar, for error messages.
const GRAMMAR: &str = "propose_cast takes {name, rationale?, payloads: {kind: bytes|numbers|chars|list, …}, insert?: replace|append|prepend|wrap, encoding?: context|none, encode?: [transform ids]}";

/// Size and shape checks on the raw arguments, before deserialising.
fn precheck(arguments: &Value) -> Result<(), ToolError> {
    let Some(obj) = arguments.as_object() else {
        return Err(ToolError::BadArgs(format!(
            "arguments must be an object · {GRAMMAR}"
        )));
    };
    if let Some(name) = obj.get("name").and_then(Value::as_str) {
        if name.chars().count() > MAX_NAME_LEN {
            return Err(ToolError::BadArgs(format!(
                "name: at most {MAX_NAME_LEN} characters"
            )));
        }
    }
    if let Some(r) = obj.get("rationale").and_then(Value::as_str) {
        if r.len() > MAX_RATIONALE * 4 {
            return Err(ToolError::BadArgs(format!(
                "rationale: at most {MAX_RATIONALE} characters"
            )));
        }
    }
    let Some(p) = obj.get("payloads") else {
        return Ok(()); // serde names the missing field
    };
    let Some(p) = p.as_object() else {
        return Err(ToolError::BadArgs(
            "payloads must be an object such as {\"kind\": \"list\", \"items\": [\"'\"]}".into(),
        ));
    };
    if p.get("kind").and_then(Value::as_str) == Some("file") {
        return Err(ToolError::BadArgs(
            "payloads of kind `file` are refused: the Apprentice never names a local path · propose a `list` of short markers or a `bytes`/`chars` range instead".into(),
        ));
    }
    if let Some(items) = p.get("items").and_then(Value::as_array) {
        if items.len() > MAX_ITEMS {
            return Err(ToolError::BadArgs(format!(
                "payloads.items: {} items, at most {MAX_ITEMS}",
                items.len()
            )));
        }
        let mut total = 0usize;
        for (i, item) in items.iter().enumerate() {
            let len = item.as_str().map_or(0, str::len);
            if len > MAX_ITEM_BYTES {
                return Err(ToolError::BadArgs(format!(
                    "payloads.items[{i}]: {len} bytes, at most {MAX_ITEM_BYTES} · use short markers"
                )));
            }
            total = total.saturating_add(len);
        }
        if total > MAX_LIST_BYTES {
            return Err(ToolError::BadArgs(format!(
                "payloads.items: {total} bytes in all, at most {MAX_LIST_BYTES}"
            )));
        }
    }
    if let Some(set) = p.get("set").and_then(Value::as_str) {
        if set.len() > MAX_CHARS * 4 || set.chars().count() > MAX_CHARS {
            return Err(ToolError::BadArgs(format!(
                "payloads.set: at most {MAX_CHARS} characters"
            )));
        }
    }
    if let Some(encode) = obj.get("encode").and_then(Value::as_array) {
        if encode.len() > MAX_ENCODE_STEPS {
            return Err(ToolError::BadArgs(format!(
                "encode: at most {MAX_ENCODE_STEPS} transforms"
            )));
        }
    }
    Ok(())
}

/// The registry id for a transform the model wrote (`url_encode_all` and
/// case are accepted, like `cook_recipe`'s op ids); an unknown one names
/// what exists.
fn canonical_transform(id: &str) -> Result<String, ToolError> {
    let norm: String = id
        .trim()
        .chars()
        .take(64)
        .map(|c| match c {
            '_' | ' ' => '-',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    match Transform::from_id(&norm) {
        Some(t) => Ok(t.id().to_owned()),
        None => {
            let have: Vec<&str> = Transform::CATALOG.iter().map(Transform::id).collect();
            Err(ToolError::BadArgs(format!(
                "encode: unknown transform `{}` · HEXE has {}",
                crate::apprentice::handoff::clamp(id, 64),
                have.join(", ")
            )))
        }
    }
}

/// The core payload spec and the card's one-line summary.
fn payload_spec(p: ProposedPayloads) -> (PayloadSpec, String) {
    match p {
        ProposedPayloads::Bytes { from, to, step } => {
            let mut s = format!("bytes 0x{from:02x}–0x{to:02x}");
            if step != 1 {
                s.push_str(&format!(" · step {step}"));
            }
            (PayloadSpec::Bytes { from, to, step }, s)
        }
        ProposedPayloads::Numbers {
            from,
            to,
            step,
            base,
            min_digits,
        } => {
            let mut s = format!("numbers {from}–{to}");
            if step != 1 {
                s.push_str(&format!(" · step {step}"));
            }
            match base {
                BaseSpec::Dec => {}
                BaseSpec::Hex => s.push_str(" · hex"),
                BaseSpec::HexUpper => s.push_str(" · HEX"),
            }
            if min_digits > 0 {
                s.push_str(&format!(" · {min_digits} digits"));
            }
            (
                PayloadSpec::Numbers {
                    from,
                    to,
                    step,
                    base,
                    min_digits,
                },
                s,
            )
        }
        ProposedPayloads::Chars { set } => {
            let s = format!("chars · {}", set.chars().count());
            (PayloadSpec::Chars { set }, s)
        }
        ProposedPayloads::List { items } => {
            let s = match items.len() {
                1 => "list · 1 item".to_owned(),
                n => format!("list · {n} items"),
            };
            (PayloadSpec::List { items }, s)
        }
    }
}

/// `bytes` escaped for a card: printable ASCII as is (`\` doubled), every
/// other byte (UTF-8 included) as `\xNN`; cut to `max` characters with `…`.
pub fn escape_preview(bytes: &[u8], max: usize) -> String {
    let mut out = String::new();
    for &b in bytes {
        let piece = match b {
            b'\\' => "\\\\".to_owned(),
            0x20..=0x7e => char::from(b).to_string(),
            _ => format!("\\x{b:02x}"),
        };
        if out.len() + piece.len() > max {
            out.push('…');
            return out;
        }
        out.push_str(&piece);
    }
    out
}

/// The `propose_cast` input schema.
pub fn schema() -> Value {
    let transforms: Vec<&str> = Transform::CATALOG.iter().map(Transform::id).collect();
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "maxLength": MAX_NAME_LEN, "description": "short menu name, e.g. \"Quote breakers\"" },
            "rationale": { "type": "string", "maxLength": MAX_RATIONALE, "description": "one or two sentences: why this suits the point" },
            "payloads": {
                "type": "object",
                "description": format!(
                    "exactly one kind: {{\"kind\":\"bytes\",\"from\":0,\"to\":255,\"step\":1}} · {{\"kind\":\"numbers\",\"from\":1,\"to\":100,\"step\":1,\"base\":\"dec|hex|HEX\",\"min_digits\":0}} · {{\"kind\":\"chars\",\"set\":\"'\\\"<>\"}} · {{\"kind\":\"list\",\"items\":[\"'\",\"\\\"\"]}} (at most {MAX_ITEMS} items of {MAX_ITEM_BYTES} bytes). No file payloads. At most {MAX_REQUESTS} requests."
                ),
                "properties": {
                    "kind": { "type": "string", "enum": ["bytes", "numbers", "chars", "list"] },
                },
                "required": ["kind"],
            },
            "insert": { "type": "string", "enum": ["replace", "append", "prepend", "wrap"], "description": "where the payload goes relative to the selection (default replace)" },
            "encoding": { "type": "string", "enum": ["context", "none"], "description": "context: the point's own encoding (default) · none: exactly the bytes" },
            "encode": {
                "type": "array",
                "maxItems": MAX_ENCODE_STEPS,
                "items": { "type": "string", "enum": transforms },
                "description": "Transmuter transforms applied to each payload, in order",
            },
        },
        "required": ["name", "payloads"],
        "additionalProperties": false,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn bad(v: Value) -> String {
        match propose_cast(v) {
            Err(ToolError::BadArgs(m)) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_payload_kind_builds_a_real_cast() {
        let p = propose_cast(json!({
            "name": "Byte sweep", "payloads": {"kind": "bytes", "from": 0, "to": 255},
            "encode": ["url-encode-all"], "encoding": "none",
        }))
        .unwrap();
        assert_eq!(p.id, "byte-sweep");
        assert_eq!(p.requests, 256);
        assert_eq!(p.payloads, "bytes 0x00–0xff");
        assert_eq!(p.first.as_deref(), Some("%00"));
        assert_eq!(p.last.as_deref(), Some("%FF"));
        assert_eq!(p.encoding, "none");
        let back = Cast::from_toml(p.toml.as_bytes()).unwrap();
        assert_eq!(back.request_count(), PayloadCount::Exact(256));

        let p = propose_cast(json!({
            "name": "Ids", "payloads": {"kind": "numbers", "from": 1, "to": 20, "base": "hex", "min_digits": 2},
        }))
        .unwrap();
        assert_eq!(p.requests, 20);
        assert_eq!(p.payloads, "numbers 1–20 · hex · 2 digits");
        assert_eq!(p.first.as_deref(), Some("01"));
        assert_eq!(p.last.as_deref(), Some("14"));

        let p = propose_cast(json!({
            "name": "Quotes", "rationale": "  breaks out of a quoted string  ",
            "payloads": {"kind": "chars", "set": "'\"`"}, "insert": "append",
        }))
        .unwrap();
        assert_eq!(p.requests, 3);
        assert_eq!(p.insert, "append");
        assert_eq!(
            p.rationale.as_deref(),
            Some("breaks out of a quoted string")
        );
        assert!(p
            .toml
            .contains("description = \"breaks out of a quoted string\""));

        let p = propose_cast(json!({
            "name": "Markers", "payloads": {"kind": "list", "items": ["'", "\u{1b}[2J"]},
            "encode": ["URL_ENCODE"],
        }))
        .unwrap();
        assert_eq!(p.payloads, "list · 2 items");
        assert_eq!(p.encode, vec!["url-encode".to_owned()]);
        // Control bytes never reach the card raw.
        assert_eq!(p.last.as_deref(), Some("%1B%5B2J"));
        assert!(reply(&p)["state"]
            .as_str()
            .unwrap()
            .contains("nothing was sent"));
    }

    #[test]
    fn a_file_payload_is_refused_with_what_to_do_instead() {
        let m = bad(json!({"name": "w", "payloads": {"kind": "file", "path": "/etc/passwd"}}));
        assert!(m.contains("never names a local path"), "{m}");
        assert!(m.contains("list"), "{m}");
    }

    #[test]
    fn unknown_keys_and_bad_shapes_are_refused() {
        let m =
            bad(json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "run": true}));
        assert!(m.contains("unknown field `run`"), "{m}");
        let m =
            bad(json!({"name": "x", "payloads": {"kind": "list", "items": ["a"], "path": "/x"}}));
        assert!(m.contains("unknown field `path`"), "{m}");
        let m = bad(json!({"name": "x", "payloads": {"kind": "wordlist"}}));
        assert!(m.contains("unknown variant"), "{m}");
        let m = bad(json!({"name": "x", "payloads": {"kind": "bytes", "to": 300}}));
        assert!(m.contains("300"), "{m}");
        let m = bad(json!({"name": "x", "payloads": {"kind": "bytes", "step": 0}}));
        assert!(m.contains("step"), "{m}");
        let m = bad(json!({"name": "x", "payloads": {"kind": "list", "items": []}}));
        assert!(m.contains("empty"), "{m}");
        let m = bad(json!({"name": "", "payloads": {"kind": "list", "items": ["a"]}}));
        assert!(m.contains("cast.name"), "{m}");
        let m = bad(json!({"name": "a\u{7}b", "payloads": {"kind": "list", "items": ["a"]}}));
        assert!(m.contains("control"), "{m}");
        assert!(bad(json!([1, 2])).contains("object"));
        assert!(bad(json!({"name": "x", "payloads": 3})).contains("object"));
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "insert": "around"}),
        );
        assert!(m.contains("unknown variant"), "{m}");
    }

    #[test]
    fn an_unknown_transform_names_what_exists() {
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "encode": ["rot13"]}),
        );
        assert!(m.contains("unknown transform `rot13`"), "{m}");
        assert!(m.contains("url-encode-all"), "{m}");
    }

    #[test]
    fn hostile_sizes_are_refused_before_they_are_copied() {
        let items: Vec<String> = (0..=MAX_ITEMS).map(|i| i.to_string()).collect();
        let m = bad(json!({"name": "x", "payloads": {"kind": "list", "items": items}}));
        assert!(m.contains("at most 256"), "{m}");
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a".repeat(MAX_ITEM_BYTES + 1)]}}),
        );
        assert!(m.contains("items[0]"), "{m}");
        let items: Vec<String> = (0..100).map(|_| "b".repeat(200)).collect();
        let m = bad(json!({"name": "x", "payloads": {"kind": "list", "items": items}}));
        assert!(m.contains("in all"), "{m}");
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "chars", "set": "c".repeat(MAX_CHARS + 1)}}),
        );
        assert!(m.contains("payloads.set"), "{m}");
        let m = bad(json!({"name": "n".repeat(81), "payloads": {"kind": "list", "items": ["a"]}}));
        assert!(m.contains("name"), "{m}");
        let m = bad(
            json!({"name": "x", "rationale": "r".repeat(MAX_RATIONALE + 1), "payloads": {"kind": "list", "items": ["a"]}}),
        );
        assert!(m.contains("rationale"), "{m}");
        let m =
            bad(json!({"name": "x", "payloads": {"kind": "numbers", "from": 0, "to": 1_000_000}}));
        assert!(m.contains("at most 10000"), "{m}");
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "numbers", "from": i64::MIN, "to": i64::MAX}}),
        );
        assert!(m.contains("payloads"), "{m}");
        let m = bad(
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "encode": vec!["url-encode"; 17]}),
        );
        assert!(m.contains("at most 16"), "{m}");
    }

    /// QA (QC4): bidi / zero-width text in the name or the rationale is
    /// refused (it would spoof the menu row the saved Cast becomes).
    #[test]
    fn format_characters_in_text_are_refused() {
        for name in ["safe\u{202e}txt", "a\u{200b}b", "\u{2066}x\u{2069}"] {
            let m = bad(json!({"name": name, "payloads": {"kind": "list", "items": ["a"]}}));
            assert!(m.starts_with("name: invisible"), "{m}");
        }
        let m = bad(json!({
            "name": "ok", "rationale": "why\u{feff}", "payloads": {"kind": "list", "items": ["a"]},
        }));
        assert!(m.starts_with("rationale: invisible"), "{m}");
        // Payload bytes stay free (escaped on the card, they are the point).
        let p = propose_cast(json!({
            "name": "ok", "payloads": {"kind": "list", "items": ["\u{202e}"]}, "encoding": "none",
        }))
        .unwrap();
        assert_eq!(p.first.as_deref(), Some("\\xe2\\x80\\xae"));
    }

    /// QA (QC4): hostile shapes never panic and never allocate past the
    /// caps (non-string items, huge numbers, nested junk, odd types).
    #[test]
    fn hostile_shapes_are_errors_not_panics() {
        let deep = (0..200).fold(json!(1), |v, _| json!([v]));
        for v in [
            json!(null),
            json!({}),
            json!({"name": 1, "payloads": {"kind": "list", "items": ["a"]}}),
            json!({"name": "x", "payloads": {"kind": "list", "items": [1, {"a": 2}]}}),
            json!({"name": "x", "payloads": {"kind": "list", "items": deep}}),
            json!({"name": "x", "payloads": {"kind": "numbers", "from": 1, "to": 2, "min_digits": u64::MAX}}),
            json!({"name": "x", "payloads": {"kind": "numbers", "from": 0, "to": 5, "step": 0}}),
            json!({"name": "x", "payloads": {"kind": "numbers", "from": 5, "to": 0}}),
            json!({"name": "x", "payloads": {"kind": "bytes", "from": 9, "to": 1}}),
            json!({"name": "x", "payloads": {"kind": "chars", "set": ""}}),
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "encode": "url-encode"}),
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "encode": [7]}),
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "encode": ["../../etc/passwd"]}),
            json!({"name": "x", "payloads": {"kind": "FILE", "path": "/etc/passwd"}}),
            json!({"name": "x", "payloads": {"kind": "list", "items": ["a"]}, "options": {"concurrency": 64}}),
        ] {
            match propose_cast(v.clone()) {
                Err(ToolError::BadArgs(_)) => {}
                Ok(p) => assert!(!p.toml.contains("file"), "{v}: {p:?}"),
                Err(e) => panic!("{v}: {e:?}"),
            }
        }
    }

    #[test]
    fn previews_are_escaped_and_capped() {
        assert_eq!(
            escape_preview(b"a\\b\x00\xe2\x80\xae", 64),
            "a\\\\b\\x00\\xe2\\x80\\xae"
        );
        let long = escape_preview(&[b'z'; 100], 10);
        assert_eq!(long, format!("{}…", "z".repeat(10)));
    }

    #[test]
    fn the_schema_lists_the_grammar_and_no_file_kind() {
        let s = schema().to_string();
        assert!(s.contains("\"bytes\"") && s.contains("\"list\""));
        assert!(!s.contains("\"file\""));
        assert!(s.contains("url-encode-all"));
        assert!(s.len() < 8 * 1024);
    }
}
