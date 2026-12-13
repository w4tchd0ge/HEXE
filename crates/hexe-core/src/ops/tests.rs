//! Registry, adapter-equivalence, golden-vector and no-panic tests for the
//! operation engine (docs/ux/cauldron.md §16 "Core").

use proptest::prelude::*;
use serde_json::{json, Value};

use super::adapter::TransformOp;
use super::*;
use crate::transmuter::{
    Base64Variant, HtmlEncodeMode, Transform, UnicodeEscapeMode, UrlEncodeMode,
};

/// The built-in operations that transform bytes on their own (flow-control
/// steps are interpreted by the recipe executor and tested there).
fn plain() -> impl Iterator<Item = &'static OpSpec> {
    builtins().filter(|s| s.group != OpGroup::Flow)
}

/// A value for one required argument (it has no default): sixteen bytes, or
/// as many as the argument holds when that is fewer (a DES key and a 64-bit
/// block cipher's IV hold eight), written in the argument's default format;
/// every keyed operation accepts that as a key, an IV or a salt. Text-like
/// formats get digits and letters, required text is letters (a Vigenère key
/// is letters only). Nothing here names an operation.
fn filler(arg: &ArgSpec) -> Value {
    match arg.kind {
        ArgKind::Bytes {
            default_format,
            max,
            ..
        } => {
            let n = max.min(16);
            let bytes: Vec<u8> = match default_format {
                ByteFormat::Hex | ByteFormat::Base64 | ByteFormat::Decimal | ByteFormat::Binary => {
                    (0..16u8).take(n).collect()
                }
                _ => b"0123456789abcdef".iter().copied().take(n).collect(),
            };
            Value::String(default_format.encode(&bytes).unwrap_or_default())
        }
        ArgKind::Int { min, .. } => Value::Number(min.into()),
        ArgKind::Bool { .. } => Value::Bool(false),
        ArgKind::Choice { default, .. } => Value::String(default.to_owned()),
        ArgKind::Text { .. } => Value::String("abcdefghijklmnop".to_owned()),
        ArgKind::Toggle { .. } => Value::String("0123456789abcdef".to_owned()),
        // The PC2 kinds: no built-in operation declares one.
        ArgKind::Float { .. }
        | ArgKind::Path { .. }
        | ArgKind::List { .. }
        | ArgKind::Map { .. } => arg.default_value(),
    }
}

/// `args` with every required argument that is not in it filled in: the
/// generic tests build each operation from its defaults plus these.
pub(super) fn with_required(spec: &OpSpec, args: Value) -> Value {
    let Value::Object(mut map) = args else {
        return args;
    };
    for arg in spec.args.iter().filter(|a| a.required) {
        map.entry(arg.key).or_insert_with(|| filler(arg));
    }
    Value::Object(map)
}

/// Whether applying `op` to `len` bytes is quick enough for a property test
/// (key derivation and brute force have their own tests, with small
/// parameters).
fn quick(op: &dyn Operation, len: usize) -> bool {
    op.class() == OpClass::Plain && op.cost(len).work <= 1 << 14
}

fn op(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).unwrap().build)(&args).unwrap()
}

fn apply(id: &str, args: Value, input: &[u8]) -> Result<Vec<u8>, OpError> {
    op(id, args).apply(input)
}

fn ok(id: &str, args: Value, input: &str) -> String {
    String::from_utf8(apply(id, args, input.as_bytes()).unwrap()).unwrap()
}

/// The argument form shows each argument's help line: none may be empty,
/// flow-control steps included (TX-T1R should-fix 10).
#[test]
fn every_argument_of_every_operation_has_help() {
    let empty: Vec<String> = builtins()
        .flat_map(|spec| {
            spec.args
                .iter()
                .filter(|a| a.help.trim().is_empty())
                .map(move |a| format!("{}.{}", spec.id, a.key))
        })
        .collect();
    assert!(empty.is_empty(), "arguments without help: {empty:?}");
}

#[test]
fn registry_ids_are_unique_kebab_case_and_look_up() {
    let mut seen = std::collections::HashSet::new();
    for spec in plain() {
        assert!(seen.insert(spec.id), "duplicate id {}", spec.id);
        assert!(
            !spec.id.is_empty()
                && !spec.id.starts_with('-')
                && !spec.id.ends_with('-')
                && !spec.id.contains("--")
                && spec
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "not kebab-case: {}",
            spec.id
        );
        assert_eq!(lookup(spec.id).map(|s| s.id), Some(spec.id));
        assert!(!spec.title.is_empty());
        for arg in spec.args {
            // snake_case; digits are fine after the first character (`ipv4`).
            assert!(arg
                .key
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase));
            assert!(arg
                .key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
        }
    }
    assert!(lookup("no-such-op").is_none());
    assert!(lookup("").is_none());
}

#[test]
fn registry_is_in_catalog_group_order() {
    let order: Vec<usize> = plain()
        .map(|s| OpGroup::ALL.iter().position(|g| *g == s.group).unwrap())
        .collect();
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(order, sorted);
    for g in OpGroup::ALL {
        assert!(!g.title().is_empty());
    }
    // The groups that had operations before the registry was split keep them.
    for g in [
        OpGroup::Text,
        OpGroup::Encoding,
        OpGroup::Formats,
        OpGroup::Compression,
        OpGroup::Hashing,
    ] {
        assert!(plain().any(|s| s.group == g), "{g:?} is empty");
    }
}

#[test]
fn spec_v1_operations_and_sha512_present() {
    for id in [
        "find-replace",
        "upper-case",
        "lower-case",
        "base64-encode",
        "base64-decode",
        "base32-encode",
        "base32-decode",
        "url-encode",
        "url-decode",
        "hex-encode",
        "hex-decode",
        "html-encode",
        "html-decode",
        "json-beautify",
        "json-minify",
        "md5",
        "sha1",
        "sha256",
        "sha512",
    ] {
        assert!(lookup(id).is_some(), "{id} missing");
    }
}

#[test]
fn every_spec_builds_from_empty_and_from_its_defaults_identically() {
    let samples: [&[u8]; 4] = [
        b"",
        "Hello, World! <a&b> ß".as_bytes(),
        b"\xFF\x00{\"a\": [1]}",
        b"68656c6c6f",
    ];
    for spec in plain() {
        // A required argument has no default: without it the operation says
        // what to fill in, and with it everything else builds from defaults.
        if let Some(first) = spec.args.iter().find(|a| a.required) {
            let missing = (spec.build)(&json!({})).expect_err(spec.id);
            assert!(
                matches!(missing, ArgsError::Missing { .. }),
                "{}: {missing}",
                spec.id
            );
            assert_eq!(
                missing.to_string(),
                format!("fill in {}", missing.key().unwrap_or(first.key))
            );
            assert!(spec.default_args().get(first.key).is_none());
        }
        let empty = (spec.build)(&with_required(spec, json!({})))
            .unwrap_or_else(|e| panic!("{}: {e}", spec.id));
        let defaults = (spec.build)(&with_required(spec, spec.default_args()))
            .unwrap_or_else(|e| panic!("{} defaults: {e}", spec.id));
        assert_eq!(empty.id(), spec.id);
        assert_eq!(defaults.id(), spec.id);
        for s in samples {
            if quick(empty.as_ref(), s.len()) {
                assert_eq!(empty.apply(s), defaults.apply(s), "{} on {s:?}", spec.id);
            }
        }
        // Defaults summarise to nothing.
        if spec.summary.is_none() {
            assert_eq!(spec.summarize(&spec.default_args()), "", "{}", spec.id);
        }
    }
}

#[test]
fn strict_arguments() {
    for spec in plain() {
        let e = (spec.build)(&json!({"flags": "g"})).unwrap_err();
        assert_eq!(
            e,
            ArgsError::UnknownArgument {
                key: "flags".into()
            },
            "{}",
            spec.id
        );
        assert_eq!(e.to_string(), "unknown argument \"flags\"");
        assert_eq!(
            (spec.build)(&json!([])).unwrap_err(),
            ArgsError::NotAnObject
        );
        assert_eq!(
            (spec.build)(&Value::Null).unwrap_err(),
            ArgsError::NotAnObject
        );
        for arg in spec.args {
            // A list is the wrong type for every kind of argument (a number
            // would be a valid whole-number argument).
            let e = (spec.build)(&json!({ arg.key: [7] })).unwrap_err();
            assert_eq!(e.key(), Some(arg.key), "{} {}", spec.id, arg.key);
        }
    }
    assert_eq!(
        (lookup("base64-encode").unwrap().build)(&json!({"alphabet": "urlsafe"}))
            .unwrap_err()
            .to_string(),
        "alphabet: expected one of \"standard\", \"url_safe\""
    );
    assert_eq!(
        (lookup("url-decode").unwrap().build)(&json!({"form": "yes"}))
            .unwrap_err()
            .to_string(),
        "form: expected true or false"
    );
}

#[test]
fn generic_summaries() {
    let s = lookup("base64-encode").unwrap();
    assert_eq!(
        s.summarize(&json!({"alphabet": "url_safe", "padding": false})),
        "URL-safe · no Padding"
    );
    let s = lookup("upper-case").unwrap();
    assert_eq!(s.summarize(&json!({"ascii_only": true})), "ASCII only");
}

#[test]
fn golden_vectors() {
    assert_eq!(ok("base64-encode", json!({}), "hi?>"), "aGk/Pg==");
    assert_eq!(
        ok(
            "base64-encode",
            json!({"alphabet": "url_safe", "padding": false}),
            "hi?>"
        ),
        "aGk_Pg"
    );
    assert_eq!(ok("base64-decode", json!({}), "aGk_Pg"), "hi?>");
    assert_eq!(ok("base32-encode", json!({}), "foobar"), "MZXW6YTBOI======");
    assert_eq!(ok("base32-decode", json!({}), "mzxw6ytboi"), "foobar");
    assert_eq!(
        apply("base32-decode", json!({}), b"MZXW1===")
            .unwrap_err()
            .to_string(),
        "invalid base32: invalid character 0x31 at byte 4"
    );
    assert_eq!(ok("url-encode", json!({}), "a b&c"), "a%20b%26c");
    assert_eq!(
        ok("url-encode", json!({"mode": "all_chars"}), "ab"),
        "%61%62"
    );
    assert_eq!(ok("url-decode", json!({"form": true}), "a+b%41"), "a bA");
    assert_eq!(
        apply("url-decode", json!({"strict": true}), b"a%4")
            .unwrap_err()
            .to_string(),
        "invalid percent-escape at byte 1"
    );
    assert_eq!(ok("hex-encode", json!({}), "hi"), "6869");
    assert_eq!(ok("hex-decode", json!({}), "68:69"), "hi");
    assert_eq!(
        apply("hex-decode", json!({}), b"6g")
            .unwrap_err()
            .to_string(),
        "invalid hex digit 0x67 at byte 1"
    );
    assert_eq!(
        ok("html-encode", json!({}), "<a href='x'>"),
        "&lt;a href=&#x27;x&#x27;&gt;"
    );
    assert_eq!(ok("html-decode", json!({}), "&lt;&amp;&#x41;"), "<&A");
    assert_eq!(ok("unicode-escape", json!({}), "é"), "\\u00e9");
    assert_eq!(ok("unicode-unescape", json!({}), "\\u00e9"), "é");
    assert_eq!(ok("md5", json!({}), ""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(
        ok("sha1", json!({}), "abc"),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        ok("sha256", json!({}), "abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        ok("sha512", json!({}), "abc"),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
         2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
    assert_eq!(
        ok("json-minify", json!({}), "{ \"a\" : 1.0 }"),
        "{\"a\":1.0}"
    );
    assert_eq!(
        ok("json-beautify", json!({"indent": "tab"}), "[1]"),
        "[\n\t1\n]"
    );
    assert_eq!(
        ok("json-beautify", json!({"indent": "4"}), "[1]"),
        "[\n    1\n]"
    );
    assert_eq!(
        apply("json-minify", json!({}), b"{\"a\" 1}")
            .unwrap_err()
            .to_string(),
        "invalid JSON at byte 5: expected ':'"
    );
}

#[test]
fn decompression() {
    use std::io::Write;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(b"hello gzip").unwrap();
    let gz = gz.finish().unwrap();
    assert_eq!(apply("gzip-decode", json!({}), &gz).unwrap(), b"hello gzip");
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(b"hello zlib").unwrap();
    let z = z.finish().unwrap();
    assert_eq!(
        apply("deflate-decode", json!({}), &z).unwrap(),
        b"hello zlib"
    );
    let e = apply("gzip-decode", json!({}), b"not gzip").unwrap_err();
    assert!(e.to_string().starts_with("decompression failed"), "{e}");
    // A smaller limit is enforced after decompressing (the decompressor's
    // own 64 MiB cap bounds the work first).
    assert_eq!(
        op("gzip-decode", json!({})).apply_within(&gz, 4),
        Err(OpError::OutputTooLarge { limit: 4 })
    );
}

#[test]
fn decompression_bomb_reports_the_64_mib_cap() {
    use std::io::Write;
    // 65 concatenated gzip members of 1 MiB of zeros each (the decoder is
    // multi-member aware), so the test compresses only 1 MiB.
    let mut member = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    member.write_all(&vec![0u8; 1024 * 1024]).unwrap();
    let gz = member.finish().unwrap().repeat(65);
    let e = apply("gzip-decode", json!({}), &gz).unwrap_err();
    assert_eq!(e, OpError::OutputTooLarge { limit: MAX_OUTPUT });
    assert_eq!(e.to_string(), "output exceeds 64 MiB");
}

#[test]
fn case_mapping() {
    assert_eq!(ok("upper-case", json!({}), "straße ſ"), "STRASSE S");
    assert_eq!(
        ok("upper-case", json!({"ascii_only": true}), "straße ſ"),
        "STRAßE ſ"
    );
    assert_eq!(ok("lower-case", json!({}), "\u{212A}ΣΑΣ"), "kσας");
    assert_eq!(
        ok("lower-case", json!({"ascii_only": true}), "\u{212A}AB"),
        "\u{212A}ab"
    );
    assert_eq!(
        apply("upper-case", json!({}), b"a\xFFb\xC3").unwrap(),
        b"A\xFFB\xC3"
    );
    // Growth is refused before mapping: `ŉ` (2 bytes) → `ʼN` (3 bytes).
    let grow = "ŉ".repeat(10);
    assert_eq!(
        op("upper-case", json!({})).apply_within(grow.as_bytes(), 29),
        Err(OpError::OutputTooLarge { limit: 29 })
    );
    assert_eq!(
        op("upper-case", json!({}))
            .apply_within(grow.as_bytes(), 30)
            .unwrap()
            .len(),
        30
    );
}

#[test]
fn growing_encoders_stop_at_the_limit() {
    let input = vec![b'a'; 1024 * 1024];
    let html = op("html-encode", json!({"mode": "all_chars"}));
    assert_eq!(
        html.apply_within(&input, 4 * 1024 * 1024),
        Err(OpError::OutputTooLarge {
            limit: 4 * 1024 * 1024
        })
    );
    let url = op("url-encode", json!({"mode": "all_chars"}));
    assert_eq!(
        url.apply_within(&input, 3 * 1024 * 1024).unwrap().len(),
        3 * 1024 * 1024
    );
    assert!(url.apply_within(&input, 3 * 1024 * 1024 - 1).is_err());
    assert_eq!(
        OpError::OutputTooLarge { limit: MAX_OUTPUT }.to_string(),
        "output exceeds 64 MiB"
    );
}

#[test]
fn format_sizes() {
    assert_eq!(format_size(64 * 1024 * 1024), "64 MiB");
    assert_eq!(format_size(4096), "4 KiB");
    assert_eq!(format_size(1000), "1000 bytes");
    assert_eq!(format_size(1), "1 byte");
}

/// The Transmuter transform a mapped operation must equal (the §14.3
/// table, written out independently of the adapters).
fn mapped(id: &str, args: &Value) -> Option<Transform> {
    let s = |k: &str| args.get(k).and_then(Value::as_str);
    let b = |k: &str, d: bool| args.get(k).and_then(Value::as_bool).unwrap_or(d);
    let n = |k: &str, d: i64| args.get(k).and_then(Value::as_i64).unwrap_or(d);
    Some(match id {
        "base64-encode" => Transform::Base64Encode {
            variant: match (s("alphabet") == Some("url_safe"), b("padding", true)) {
                (false, true) => Base64Variant::Standard,
                (false, false) => Base64Variant::StandardNoPad,
                (true, true) => Base64Variant::UrlSafe,
                (true, false) => Base64Variant::UrlSafeNoPad,
            },
        },
        // Strict (the default) is the transform; lenient filters first.
        "base64-decode" if b("strict", true) => Transform::Base64Decode,
        "base32-encode" => Transform::Base32Encode,
        "base32-decode" => Transform::Base32Decode,
        "url-encode" => Transform::UrlEncode {
            mode: match s("mode") {
                Some("non_unreserved") => UrlEncodeMode::NonUnreserved,
                Some("all_chars") => UrlEncodeMode::AllChars,
                // CyberChef's two levels are not Transmuter modes.
                Some("uri" | "non_alphanumeric") => return None,
                _ => UrlEncodeMode::KeyChars,
            },
        },
        "url-decode" => Transform::UrlDecode {
            strict: b("strict", false),
            form: b("form", false),
        },
        // The default arguments are the transform (the delimiter and the
        // prefix only take their defaults in `valid_args`).
        "hex-encode" if n("bytes_per_line", 0) == 0 => Transform::HexEncode,
        "hex-decode" if s("mode") != Some("auto") => Transform::HexDecode,
        "hexdump-encode"
            if n("width", 16) == 16
                && !b("upper_case", false)
                && !b("final_length", false)
                && s("layout") != Some("compact") =>
        {
            Transform::HexDump
        }
        "html-encode" => Transform::HtmlEncode {
            mode: match s("mode") {
                Some("non_ascii") => HtmlEncodeMode::NonAscii,
                Some("all_chars") => HtmlEncodeMode::AllChars,
                _ => HtmlEncodeMode::KeyChars,
            },
        },
        "html-decode" => Transform::HtmlDecode,
        "unicode-escape" => Transform::UnicodeEscape {
            mode: match s("mode") {
                Some("all_chars") => UnicodeEscapeMode::AllChars,
                _ => UnicodeEscapeMode::NonAscii,
            },
        },
        "unicode-unescape" => Transform::UnicodeUnescape,
        "gzip-decode" => Transform::GzipDecode,
        "deflate-decode" => Transform::DeflateDecode,
        "md5" => Transform::Md5,
        "sha1" => Transform::Sha1,
        "sha256" => Transform::Sha256,
        "sha512" => Transform::Sha512,
        _ => return None,
    })
}

/// Valid arguments for an operation: each key present or not, each value
/// from its spec.
fn valid_args(spec: &'static OpSpec) -> BoxedStrategy<Value> {
    let fields: Vec<BoxedStrategy<Option<(String, Value)>>> = spec
        .args
        .iter()
        .map(|a| {
            let key = a.key.to_owned();
            let value: BoxedStrategy<Value> = match a.kind {
                ArgKind::Bool { .. } => any::<bool>().prop_map(Value::Bool).boxed(),
                ArgKind::Choice { choices, .. } => prop::sample::select(choices)
                    .prop_map(|c| Value::String(c.value.to_owned()))
                    .boxed(),
                ArgKind::Text { .. } => prop_oneof![
                    "[a-z$\\\\()|.*+?0-9{}]{0,8}",
                    "[ -~]{0,8}",
                    Just(String::new()),
                ]
                .prop_map(Value::String)
                .boxed(),
                ArgKind::Int { min, max, .. } => {
                    (min..=max).prop_map(|n| Value::Number(n.into())).boxed()
                }
                ArgKind::Bytes { .. } | ArgKind::Toggle { .. } => Just(a.default_value()).boxed(),
                // The PC2 kinds: no built-in operation declares one.
                ArgKind::Float { .. }
                | ArgKind::Path { .. }
                | ArgKind::List { .. }
                | ArgKind::Map { .. } => Just(a.default_value()).boxed(),
            };
            prop::option::of(value.prop_map(move |v| (key.clone(), v))).boxed()
        })
        .collect();
    fields
        .prop_map(|kv| Value::Object(kv.into_iter().flatten().collect()))
        .boxed()
}

/// Arbitrary (mostly invalid) JSON arguments.
fn any_args() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        "[a-z_$\\\\(]{0,6}".prop_map(Value::String),
    ];
    leaf.prop_recursive(2, 12, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("find".to_owned()),
                    Just("replace".to_owned()),
                    Just("regex".to_owned()),
                    Just("mode".to_owned()),
                    Just("indent".to_owned()),
                    Just("padding".to_owned()),
                    "[a-z_]{1,8}",
                ],
                inner,
                0..4
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

fn any_spec() -> impl Strategy<Value = &'static OpSpec> {
    prop::sample::select(plain().collect::<Vec<_>>())
}

fn spec_and_args() -> impl Strategy<Value = (&'static OpSpec, Value)> {
    any_spec().prop_flat_map(|spec| {
        (
            Just(spec),
            valid_args(spec).prop_map(move |args| with_required(spec, args)),
        )
    })
}

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..200),
        "[ -~éß😀%&<>=+/]{0,64}".prop_map(String::into_bytes),
        "[0-9a-fA-F%:\\\\xu{}]{0,64}".prop_map(String::into_bytes),
    ]
}

proptest! {
    #[test]
    fn adapters_equal_their_transform(
        (spec, args) in spec_and_args(),
        input in bytes(),
        chunk in 1usize..9,
    ) {
        let Some(t) = mapped(spec.id, &args) else { return Ok(()) };
        let built = (spec.build)(&args).unwrap();
        let want = t.apply(&input).map_err(OpError::from);
        prop_assert_eq!(built.apply(&input), want.clone(), "{}", spec.id);
        // The chunked path (tiny chunks) gives the same bytes.
        let chunked = TransformOp::new(spec.id, t, adapter_split(spec.id)).with_chunk(chunk);
        prop_assert_eq!(chunked.apply(&input), want, "{} chunk {}", spec.id, chunk);
    }

    #[test]
    fn valid_arguments_always_build_or_fail_typed((spec, args) in spec_and_args(), input in bytes()) {
        // Any operation may refuse a value its spec allows (a pattern that
        // does not compile, a key of the wrong length): always with a typed
        // error that names the argument, never a panic.
        match (spec.build)(&args) {
            Ok(op) => {
                if quick(op.as_ref(), input.len()) {
                    let _ = op.apply(&input);
                    let _ = op.apply_within(&input, input.len() / 2);
                }
                let _ = op.warning();
                let _ = op.cost(input.len());
            }
            Err(e) => {
                prop_assert!(e.key().is_some_and(|k| !k.is_empty()), "{}: {}", spec.id, e);
            }
        }
        let _ = spec.summarize(&args);
    }

    #[test]
    fn arbitrary_arguments_never_panic(spec in any_spec(), args in any_args(), input in bytes()) {
        let _ = spec.summarize(&args);
        if let Ok(op) = (spec.build)(&args) {
            if quick(op.as_ref(), input.len()) {
                let _ = op.apply_within(&input, 64);
            }
        }
    }

    #[test]
    fn output_never_exceeds_the_limit(
        (spec, args) in spec_and_args(),
        input in bytes(),
        limit in 0usize..300,
    ) {
        if let Ok(op) = (spec.build)(&args) {
            if quick(op.as_ref(), input.len()) {
                if let Ok(out) = op.apply_within(&input, limit) {
                    prop_assert!(out.len() <= limit, "{}", spec.id);
                }
            }
        }
    }

    #[test]
    fn codec_round_trips(input in prop::collection::vec(any::<u8>(), 0..200), url_safe: bool, padding: bool) {
        let b64 = apply("base64-encode", json!({"alphabet": if url_safe {"url_safe"} else {"standard"}, "padding": padding}), &input).unwrap();
        prop_assert_eq!(apply("base64-decode", json!({}), &b64).unwrap(), input.clone());
        let b32 = apply("base32-encode", json!({}), &input).unwrap();
        prop_assert_eq!(apply("base32-decode", json!({}), &b32).unwrap(), input.clone());
        let hex = apply("hex-encode", json!({}), &input).unwrap();
        prop_assert_eq!(apply("hex-decode", json!({}), &hex).unwrap(), input.clone());
        for mode in ["key_chars", "non_unreserved", "all_chars"] {
            let url = apply("url-encode", json!({"mode": mode}), &input).unwrap();
            prop_assert_eq!(apply("url-decode", json!({"strict": true}), &url).unwrap(), input.clone());
        }
    }

    #[test]
    fn text_round_trips(s in "[ -~éß😀<>&\"'\\\\]{0,64}") {
        for mode in ["key_chars", "non_ascii", "all_chars"] {
            let html = apply("html-encode", json!({"mode": mode}), s.as_bytes()).unwrap();
            prop_assert_eq!(apply("html-decode", json!({}), &html).unwrap(), s.as_bytes());
        }
        for mode in ["non_ascii", "all_chars"] {
            let esc = apply("unicode-escape", json!({"mode": mode}), s.as_bytes()).unwrap();
            prop_assert_eq!(apply("unicode-unescape", json!({}), &esc).unwrap(), s.as_bytes());
        }
        let lower = apply("lower-case", json!({"ascii_only": true}), s.as_bytes()).unwrap();
        prop_assert_eq!(lower, s.to_ascii_lowercase().into_bytes());
    }

    #[test]
    fn plain_find_replace_matches_str_replace(
        hay in "[abc ]{0,40}",
        find in "[abc]{1,3}",
        rep in "[xy$\\\\]{0,3}",
    ) {
        let out = apply("find-replace", json!({"find": find, "replace": rep}), hay.as_bytes()).unwrap();
        prop_assert_eq!(out, hay.replace(&find, &rep).into_bytes());
        let first = apply("find-replace", json!({"find": find, "replace": rep, "global": false}), hay.as_bytes()).unwrap();
        prop_assert_eq!(first, hay.replacen(&find, &rep, 1).into_bytes());
    }
}

#[test]
fn transmuter_transform_names_the_codec_an_op_adapts() {
    assert_eq!(
        transmuter_transform("url-encode", &json!({"mode": "all_chars"})),
        Some(Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars
        })
    );
    assert_eq!(
        transmuter_transform("base32-encode", &json!({})),
        Some(Transform::Base32Encode)
    );
    // Cauldron-only operations, unknown ids and bad arguments are not codecs.
    assert_eq!(
        transmuter_transform("find-replace", &json!({"find": "a"})),
        None
    );
    assert_eq!(transmuter_transform("upper-case", &json!({})), None);
    assert_eq!(transmuter_transform("nope", &json!({})), None);
    assert_eq!(
        transmuter_transform("url-encode", &json!({"mode": "bogus"})),
        None
    );
    // From text: values typed by the op's own argument specs.
    assert_eq!(
        transmuter_transform_text("url-encode", [("mode", "all_chars")]),
        Some(Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars
        })
    );
    assert_eq!(
        transmuter_transform_text("base32-encode", std::iter::empty()),
        Some(Transform::Base32Encode)
    );
    assert_eq!(
        transmuter_transform_text("base32-encode", [("nope", "1")]),
        None,
        "an unknown key is refused"
    );
    assert_eq!(
        transmuter_transform_text("find-replace", [("find", "a")]),
        None
    );
}

/// The split each adapter uses (mirrors the modules).
fn adapter_split(id: &str) -> super::adapter::Split {
    use super::adapter::Split;
    match id {
        "base64-encode" => Split::Triplet,
        "base32-encode" => Split::Quintet,
        "url-encode" | "hex-encode" => Split::Byte,
        "html-encode" | "unicode-escape" => Split::Utf8,
        _ => Split::No,
    }
}
