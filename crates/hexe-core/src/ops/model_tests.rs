//! Tests of the operation model itself: the registry (ids, metadata, lenient
//! lookup, search), typed arguments and byte formats, secrets, and the run
//! profiles' refusals (with a fake costly operation and a fake plugin one).

use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::recipe::{Profile, Recipe, RecipeError, RecipeOp, RunLimits, RunStatus};

// ---- registry ----------------------------------------------------------

#[test]
fn every_builtin_has_group_help_and_description() {
    let mut ids = std::collections::HashSet::new();
    for spec in builtins() {
        assert!(ids.insert(spec.id), "duplicate id {}", spec.id);
        assert!(OpGroup::ALL.contains(&spec.group));
        assert!(!spec.title.is_empty(), "{}: no title", spec.id);
        assert!(
            !spec.help.is_empty() && !spec.help.contains('\n') && spec.help.len() <= 60,
            "{}: help must be one short line",
            spec.id
        );
        assert!(!spec.description.is_empty(), "{}: no description", spec.id);
        assert_eq!(spec.id, normalise_id(spec.id), "{}: not canonical", spec.id);
    }
    // No exact total here: every lane adds operations.
    assert!(ids.len() >= 32);
    assert_eq!(OpRegistry::builtin().len(), ids.len());
    assert_eq!(builtins().filter(|s| s.group == OpGroup::Flow).count(), 9);
}

#[test]
fn random_fill_is_only_offered_on_byte_arguments_within_their_cap() {
    let mut offered = Vec::new();
    for spec in builtins() {
        for arg in spec.args {
            let Some(len) = arg.random_len else { continue };
            match arg.kind {
                ArgKind::Bytes { max, .. } => {
                    assert!(
                        len > 0 && len <= max,
                        "{}.{}: {len} of {max}",
                        spec.id,
                        arg.key
                    );
                }
                _ => panic!(
                    "{}.{}: random fill on a non-byte argument",
                    spec.id, arg.key
                ),
            }
            assert!(
                !arg.secret,
                "{}.{}: a secret is never drawn",
                spec.id, arg.key
            );
            offered.push(format!("{}.{}", spec.id, arg.key));
        }
    }
    // Salts and IVs (TX-T8): the form's `random` button.
    for want in [
        "aes-encrypt.iv",
        "pbkdf2.salt",
        "bcrypt.salt",
        "argon2.salt",
    ] {
        assert!(
            offered.iter().any(|o| o == want),
            "{want} not offered: {offered:?}"
        );
    }
}

#[test]
fn ids_resolve_however_they_are_spelled() {
    let reg = OpRegistry::builtin();
    for written in ["url-encode", "url_encode", "URL Encode", " Url_Encode "] {
        let def = reg.resolve(written).expect(written);
        assert_eq!(def.meta().id, "url-encode");
    }
    assert!(reg.lookup("url_encode").is_none(), "lookup is exact");
    assert!(reg.resolve("no-such-op").is_none());
}

#[test]
fn a_unique_alias_resolves_and_a_shared_one_does_not() {
    let reg = OpRegistry::builtin();
    for (name, id) in [
        ("To Base64", "base64-encode"),
        ("From Base64", "base64-decode"),
        ("to_hex", "hex-encode"),
        ("From Hex", "hex-decode"),
        ("Gunzip", "gzip-decode"),
    ] {
        assert_eq!(reg.resolve(name).expect(name).meta().id, id);
    }
    // `hash` is a search word of all four digests: it names none of them.
    assert!(reg.resolve("hash").is_none());
    // An id always wins over an alias.
    assert_eq!(reg.resolve("md5").expect("md5").meta().id, "md5");
}

#[test]
fn no_alias_shadows_an_id() {
    for spec in builtins() {
        for alias in spec.names {
            let norm = normalise_id(alias);
            assert!(
                lookup(&norm).is_none_or(|other| other.id == spec.id),
                "{}: alias {alias:?} is another operation's id",
                spec.id
            );
        }
    }
}

#[test]
fn catalog_is_grouped_in_group_order() {
    let catalog = OpRegistry::builtin().catalog();
    assert_eq!(catalog.len(), builtins().count());
    let groups: Vec<OpGroup> = catalog.iter().map(|e| e.group).collect();
    let mut sorted = groups.clone();
    sorted.sort();
    assert_eq!(groups, sorted);
    assert_eq!(catalog[0].id, "find-replace");
}

#[test]
fn search_ranks_title_before_alias_before_id_before_help() {
    let reg = OpRegistry::builtin();
    // Empty query: the whole catalog, in catalog order.
    let all = reg.search("  ");
    assert_eq!(all.len(), builtins().count());
    assert_eq!(all[0].entry.id, "find-replace");

    // A title match leads and carries the matched title characters.
    let hits = reg.search("base64");
    assert_eq!(hits[0].tier, MatchTier::Title);
    assert!(hits[0].entry.id.starts_with("base64-"));
    assert!(!hits[0].matched.is_empty());
    let tiers: Vec<MatchTier> = hits.iter().map(|h| h.tier).collect();
    let mut sorted = tiers.clone();
    sorted.sort();
    assert_eq!(tiers, sorted, "tiers are in order");

    // A CyberChef name finds the operation through its alias.
    let hits = reg.search("gunzip");
    assert_eq!(hits[0].entry.id, "gzip-decode");
    assert_eq!(hits[0].tier, MatchTier::Alias);

    // Words only in the help line still find it, last.
    let hits = reg.search("percent-enc");
    assert!(hits
        .iter()
        .any(|h| h.entry.id == "url-encode" && h.tier == MatchTier::Help));

    assert!(reg.search("zzzzqqqq").is_empty());
}

// ---- arguments ---------------------------------------------------------

const FORMATS: &[ByteFormat] = &ByteFormat::ALL;

const SPECS: &[ArgSpec] = &[
    ArgSpec {
        key: "count",
        label: "Count",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: 16,
            default: 10,
        },
    },
    ArgSpec {
        key: "key",
        label: "Key",
        help: "",
        secret: true,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: 32,
            formats: FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    ArgSpec {
        key: "split",
        label: "Split",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: 8,
            formats: &[ByteFormat::Escaped, ByteFormat::Hex],
            default_format: ByteFormat::Escaped,
            default: "\\n",
        },
    },
    ArgSpec {
        key: "search",
        label: "Search",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Toggle {
            options: &[
                Choice {
                    value: "simple",
                    label: "Simple",
                },
                Choice {
                    value: "regex",
                    label: "Regex",
                },
            ],
            default_option: "simple",
            max: 16,
            default: "",
        },
    },
];

#[test]
fn byte_formats_decode_known_values() {
    let ok = |f: ByteFormat, s: &str| f.decode(s).expect(s);
    assert_eq!(
        ok(ByteFormat::Hex, "DE ad:be\nEF"),
        [0xde, 0xad, 0xbe, 0xef]
    );
    assert_eq!(ok(ByteFormat::Base64, "Zm9vYg=="), b"foob");
    assert_eq!(ok(ByteFormat::Base64, "Zm9vYg"), b"foob");
    assert_eq!(ok(ByteFormat::Base64, "-_-_"), [0xfb, 0xff, 0xbf]);
    assert_eq!(ok(ByteFormat::Utf8, "é"), [0xc3, 0xa9]);
    assert_eq!(ok(ByteFormat::Latin1, "é"), [0xe9]);
    assert_eq!(
        ok(ByteFormat::Escaped, "a\\n\\r\\t\\0\\\\\\xfFé"),
        [b'a', b'\n', b'\r', b'\t', 0, b'\\', 0xff, 0xc3, 0xa9]
    );
    assert_eq!(ok(ByteFormat::Decimal, "1, 2,255  0"), [1, 2, 255, 0]);
    assert_eq!(ok(ByteFormat::Binary, "00000001 11111111"), [1, 255]);
    for f in ByteFormat::ALL {
        assert_eq!(ok(f, ""), b"", "{f:?}: empty text is no bytes");
        assert_eq!(ByteFormat::from_name(f.name()), Some(f));
    }
}

#[test]
fn random_fill_gives_the_length_asked_and_refuses_a_huge_one() {
    let a = random_fill(16).expect("os rng");
    let b = random_fill(16).expect("os rng");
    assert_eq!(a.len(), 16);
    assert_ne!(a, b, "two draws of 128 bits differ");
    assert!(random_fill(4097).is_none());
    assert_eq!(random_fill(0), Some(Vec::new()));
}

#[test]
fn byte_formats_write_bytes_as_the_form_shows_them() {
    let li = b"li";
    assert_eq!(ByteFormat::Hex.encode(li).as_deref(), Ok("6c 69"));
    assert_eq!(ByteFormat::Utf8.encode(li).as_deref(), Ok("li"));
    assert_eq!(ByteFormat::Decimal.encode(li).as_deref(), Ok("108 105"));
    assert_eq!(ByteFormat::Binary.encode(&[5]).as_deref(), Ok("00000101"));
    assert_eq!(ByteFormat::Base64.encode(li).as_deref(), Ok("bGk="));
    assert_eq!(
        ByteFormat::Escaped.encode(b"a\n\\\xff").as_deref(),
        Ok("a\\n\\\\\\xff")
    );
    assert_eq!(ByteFormat::Latin1.encode(&[0xe9]).as_deref(), Ok("\u{e9}"));
    assert!(ByteFormat::Utf8.encode(&[0xff]).is_err());
}

#[test]
fn byte_formats_refuse_bad_text_without_echoing_it() {
    for (f, s) in [
        (ByteFormat::Hex, "abc"),
        (ByteFormat::Hex, "zz"),
        (ByteFormat::Hex, "1 2"),
        (ByteFormat::Base64, "!!!!"),
        (ByteFormat::Latin1, "€"),
        (ByteFormat::Escaped, "\\q"),
        (ByteFormat::Escaped, "\\x4"),
        (ByteFormat::Escaped, "trailing\\"),
        (ByteFormat::Decimal, "256"),
        (ByteFormat::Decimal, "-1"),
        (ByteFormat::Decimal, "x"),
        (ByteFormat::Binary, "0101"),
        (ByteFormat::Binary, "0000000a"),
    ] {
        let err = f.decode(s).expect_err(s);
        assert!(err.starts_with(f.name()), "{err}");
        assert!(!err.contains(s), "{err} echoes the text");
    }
}

#[test]
fn args_fill_defaults_and_read_every_kind() {
    let args = Args::parse(SPECS, &json!({})).expect("defaults are valid");
    assert_eq!(args.int("count"), 10);
    assert_eq!(args.bytes("key"), b"");
    assert_eq!(args.bytes("split"), b"\n");
    assert_eq!(args.toggle("search"), ("simple", ""));

    let raw = json!({
        "count": 3,
        "key": { "base64": "Zm9v" },
        "split": { "hex": "0D 0A" },
        "search": { "regex": "a+" },
    });
    let args = Args::parse(SPECS, &raw).expect("valid");
    assert_eq!(args.int("count"), 3);
    assert_eq!(args.bytes("key"), b"foo");
    assert_eq!(args.bytes("split"), b"\r\n");
    assert_eq!(args.toggle("search"), ("regex", "a+"));
    // Absent or mistyped keys never panic.
    assert_eq!(args.text("count"), "");
    assert_eq!(args.int("nope"), 0);
    assert!(!args.flag("nope"));
}

#[test]
fn args_round_trip_keeps_the_source_text_and_the_form() {
    for raw in [
        json!({"count": 3, "key": {"base64": "Zm9v"}, "split": {"hex": "0D 0A"}, "search": {"regex": "a+"}}),
        json!({"count": 16, "key": "DE AD", "split": "\\t", "search": "plain"}),
        // The default format written as a table stays a table.
        json!({"count": 1, "key": {"hex": "de:ad"}, "split": {"escaped": "\\x00"}, "search": {"simple": "x"}}),
    ] {
        let args = Args::parse(SPECS, &raw).expect("valid");
        assert_eq!(args.to_value(), raw);
        assert_eq!(
            Args::parse(SPECS, &args.to_value()).expect("re-reads"),
            args
        );
    }
}

#[test]
fn args_refusals_are_typed_and_name_the_key() {
    let err = |raw: Value| Args::parse(SPECS, &raw).expect_err("refused");
    assert_eq!(err(json!([])), ArgsError::NotAnObject);
    assert_eq!(
        err(json!({"nope": 1})),
        ArgsError::UnknownArgument { key: "nope".into() }
    );
    for raw in [
        json!({"count": 0}),
        json!({"count": 17}),
        json!({"count": 1.5}),
        json!({"count": "3"}),
    ] {
        assert_eq!(
            err(raw).to_string(),
            "count: expected a whole number from 1 to 16"
        );
    }
    assert_eq!(
        err(json!({"split": {"base64": "AA=="}})).to_string(),
        "split: expected text, or a table with one of \"escaped\", \"hex\""
    );
    assert_eq!(
        err(json!({"split": {"hex": "00", "escaped": "x"}})).key(),
        Some("split")
    );
    assert_eq!(
        err(json!({"split": "123456789"})),
        ArgsError::TooLong {
            key: "split".into(),
            max: 8
        }
    );
    assert_eq!(
        err(json!({"search": {"fuzzy": "x"}})).to_string(),
        "search: expected text, or a table with one of \"simple\", \"regex\""
    );
    assert_eq!(err(json!({"search": 5})).key(), Some("search"));
}

#[test]
fn secrets_never_reach_errors_debug_or_shared_values() {
    // A bad secret value: the error names the key and the position only.
    let e = Args::parse(SPECS, &json!({"key": "c0ffee-not-hex"})).expect_err("bad hex");
    assert!(!e.to_string().contains("c0ffee"), "{e}");

    let args = Args::parse(SPECS, &json!({"key": "c0ffee"})).expect("valid");
    assert!(args.has_secret());
    let debug = format!("{args:?}");
    assert!(
        !debug.contains("c0ffee") && debug.contains("<secret>"),
        "{debug}"
    );

    // Shared: the secret is a placeholder, everything else is kept.
    let shared = args.to_shared_value("the key");
    assert_eq!(shared["key"], json!({"secret": "the key"}));
    assert_eq!(shared["count"], json!(10));
    assert!(!shared.to_string().contains("c0ffee"));

    // A placeholder loads, round-trips, and blocks the build.
    let held = Args::parse(SPECS, &shared).expect("a placeholder loads");
    assert_eq!(held.missing(), Some("key"));
    assert_eq!(held.to_value()["key"], json!({"secret": "the key"}));
    assert_eq!(
        parse_args::<NoArgs>(SPECS, &shared).expect_err("not buildable"),
        ArgsError::Missing { key: "key".into() }
    );
    // Only a secret argument may be withheld.
    assert!(Args::parse(SPECS, &json!({"split": {"secret": "x"}})).is_err());
}

#[test]
fn the_collapsed_row_masks_a_secret() {
    let s = summarize_generic(SPECS, &json!({"key": "c0ffee", "count": 3}));
    assert_eq!(s, format!("Count 3 · Key {SECRET_MASK}"));
}

// ---- definitions, cost and profiles --------------------------------------

/// A fake operation whose cost comes from its arguments, like a KDF.
#[derive(Debug)]
struct Costly {
    work: u64,
    memory: u64,
}

impl Operation for Costly {
    fn id(&self) -> &str {
        "costly"
    }
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        check_len(input.to_vec(), limit)
    }
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: self.work.saturating_add(Cost::linear(input_len).work),
            memory: self.memory,
        }
    }
}

const COSTLY_ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "work",
        label: "Work",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: i64::MAX,
            default: 0,
        },
    },
    ArgSpec {
        key: "memory",
        label: "Memory",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: i64::MAX,
            default: 0,
        },
    },
];

struct FakeDef {
    id: &'static str,
    plugin: bool,
}

impl OpDef for FakeDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: self.id,
            title: "Costly",
            group: if self.plugin {
                OpGroup::Plugins
            } else {
                OpGroup::Crypto
            },
            help: "A fake operation with a declared cost",
            description: "Test only.",
            names: &[],
            keywords: &[],
            args: COSTLY_ARGS,
            flow: false,
            plugin: self.plugin,
            checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(Costly {
            work: u64::try_from(args.int("work")).unwrap_or(0),
            memory: u64::try_from(args.int("memory")).unwrap_or(0),
        }))
    }
}

fn registry() -> OpRegistry {
    OpRegistry::with(vec![
        Arc::new(FakeDef {
            id: "costly",
            plugin: false,
        }),
        Arc::new(FakeDef {
            id: "plugin.demo.costly",
            plugin: true,
        }),
    ])
    .expect("fresh ids")
}

fn one(op: &str, args: Value) -> Recipe {
    let mut r = Recipe::new("t");
    r.operations.push(RecipeOp::new(op).with_args(args));
    r
}

#[test]
fn the_registry_takes_definitions_and_refuses_a_taken_id() {
    let reg = registry();
    assert_eq!(reg.len(), builtins().count() + 2);
    assert_eq!(reg.resolve("Costly").expect("resolves").meta().id, "costly");
    let last = reg.catalog().pop().expect("not empty");
    assert_eq!(
        (last.id.as_str(), last.plugin),
        ("plugin.demo.costly", true)
    );
    assert_eq!(last.group, OpGroup::Plugins);
    let dup = OpRegistry::with(vec![Arc::new(FakeDef {
        id: "md5",
        plugin: false,
    })]);
    assert_eq!(dup.err(), Some(RegisterError::Taken("md5".into())));
    // The built-in lookup does not know it.
    assert!(OpRegistry::builtin().resolve("costly").is_none());
}

#[test]
fn op_def_run_is_build_then_run() {
    let def = OpRegistry::builtin()
        .lookup("hex-encode")
        .expect("built in");
    let args = Args::parse(def.meta().args, &json!({})).expect("no arguments");
    let out = def.run(b"hi", &args, &OpCx::capped(16)).expect("runs");
    assert_eq!(out, b"6869");
    assert_eq!(
        def.run(b"hi", &args, &OpCx::capped(3)),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
}

#[test]
fn an_argument_only_cost_over_the_profile_is_refused_at_build() {
    let reg = registry();
    // 2^22 work units: fine in the workbench, too much for a sample or per payload.
    let r = one("costly", json!({"work": 1 << 22}));
    assert!(r.build(&reg, Profile::Workbench).is_ok());
    assert!(r.build(&reg, Profile::Sample).is_err());
    let err = r.build(&reg, Profile::Payload).expect_err("refused");
    assert_eq!(
        err.first(),
        &RecipeError::TooCostly {
            position: 1,
            title: "Costly".into(),
            what: "work",
            need: (1 << 22) + 1,
            have: 1 << 22,
        }
    );
    assert_eq!(
        err.to_string(),
        "step 1 (Costly): work 4194305 is over the limit of 4194304 here"
    );
    // Memory is a per-call ceiling: 64 MiB fits a sample, 65 MiB does not.
    let mib = |n: i64| json!({"memory": n * 1024 * 1024});
    assert!(one("costly", mib(64)).build(&reg, Profile::Sample).is_ok());
    assert!(one("costly", mib(65)).build(&reg, Profile::Sample).is_err());
    assert!(one("costly", mib(256))
        .build(&reg, Profile::Workbench)
        .is_ok());
    assert!(one("costly", mib(257))
        .build(&reg, Profile::Workbench)
        .is_err());
    assert!(one("costly", mib(9)).build(&reg, Profile::Payload).is_err());
}

#[test]
fn work_is_charged_before_each_call_and_never_overdrawn() {
    let reg = registry();
    // Three steps of 2,000,000 units: the payload budget (4,194,304) covers two
    // (each call also pays one unit for its one byte of output).
    let mut r = Recipe::new("t");
    for _ in 0..3 {
        r.operations
            .push(RecipeOp::new("costly").with_args(json!({"work": 2_000_000})));
    }
    let out = r
        .build(&reg, Profile::Payload)
        .expect("each step alone fits")
        .run(b"x", &RunLimits::default());
    match out.status {
        RunStatus::Failed {
            position,
            error: OpError::Cost { what, need, have },
            ..
        } => {
            assert_eq!((position, what, need), (3, "work", 2_000_001));
            assert_eq!(have, (1 << 22) - 2 * 2_000_002);
        }
        other => panic!("{other:?}"),
    }
    // The same recipe is fine where the budget is larger.
    let out = r
        .build(&reg, Profile::Workbench)
        .expect("builds")
        .run(b"x", &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
}

#[test]
fn plugin_operations_build_only_in_the_workbench() {
    let reg = registry();
    let r = one("plugin.demo.costly", json!({}));
    assert!(r.build(&reg, Profile::Workbench).is_ok());
    for profile in [Profile::Sample, Profile::Payload] {
        let err = r.build(&reg, profile).expect_err("refused");
        assert_eq!(
            err.to_string(),
            "step 1: plugin_ops_outside_workbench is off ([transmutations] in config.toml): \
             plugin operation \"plugin.demo.costly\" runs only in the recipe view"
        );
    }
    // And a lookup that does not hold it cannot build it anywhere.
    let err = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect_err("unknown");
    assert_eq!(
        err.to_string(),
        "step 1: plugin demo not loaded or off · load it in Extensions"
    );
}

#[test]
fn the_profile_caps_the_output_whatever_the_limits_ask() {
    // 2 MiB through a pass-through step: over the payload profile's 1 MiB.
    let big = vec![b'a'; 2 * 1024 * 1024];
    let r = one("costly", json!({}));
    let built = r.build(&registry(), Profile::Payload).expect("builds");
    assert_eq!(built.profile(), Profile::Payload);
    let out = built.run(&big, &RunLimits::default());
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            error: OpError::OutputTooLarge { limit: 1_048_576 },
            ..
        }
    ));
    // A payload run has no wall-clock deadline: a past one is ignored.
    let past = RunLimits {
        deadline: Some(std::time::Instant::now()),
        ..RunLimits::default()
    };
    assert_eq!(built.run(b"x", &past).status, RunStatus::Ran);
    let workbench = r.build(&registry(), Profile::Workbench).expect("builds");
    assert!(matches!(
        workbench.run(b"x", &past).status,
        RunStatus::TimedOut { position: 1 }
    ));
}

// ---- hostile input -------------------------------------------------------

mod fuzz {
    use proptest::prelude::*;
    use serde_json::Value;

    use super::{Args, ByteFormat, SPECS};

    fn any_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<i64>().prop_map(|n| Value::Number(n.into())),
            "\\PC{0,24}".prop_map(Value::String),
        ];
        leaf.prop_recursive(2, 16, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
                prop::collection::vec(
                    (
                        prop_oneof![
                            Just("count".to_owned()),
                            Just("key".to_owned()),
                            Just("split".to_owned()),
                            Just("search".to_owned()),
                            Just("secret".to_owned()),
                            Just("hex".to_owned()),
                            "[a-z]{0,6}",
                        ],
                        inner
                    ),
                    0..4
                )
                .prop_map(|kv| Value::Object(kv.into_iter().collect())),
            ]
        })
    }

    proptest! {
        #[test]
        fn args_parse_never_panics_and_what_parses_round_trips(raw in any_json()) {
            if let Ok(args) = Args::parse(SPECS, &raw) {
                let again = Args::parse(SPECS, &args.to_value());
                prop_assert_eq!(again.as_ref(), Ok(&args));
                let _ = Args::parse(SPECS, &args.to_shared_value("hint"));
            }
        }

        #[test]
        fn byte_formats_never_panic(text in "\\PC{0,64}") {
            for f in ByteFormat::ALL {
                let _ = f.decode(&text);
            }
        }

        /// TX-T8: the form's format switch writes the same bytes in
        /// another format; every format but `utf8` can write any bytes.
        #[test]
        fn encoding_then_decoding_gives_the_bytes_back(bytes in prop::collection::vec(any::<u8>(), 0..48)) {
            for f in ByteFormat::ALL {
                match f.encode(&bytes) {
                    Ok(text) => prop_assert_eq!(f.decode(&text), Ok(bytes.clone()), "{}", f.name()),
                    Err(e) => {
                        prop_assert_eq!(f, ByteFormat::Utf8);
                        prop_assert!(std::str::from_utf8(&bytes).is_err());
                        prop_assert_eq!(e, "these bytes are not valid UTF-8");
                    }
                }
            }
        }
    }
}

#[test]
fn a_withheld_secret_blocks_the_build_of_a_builtin() {
    // No built-in has a secret yet; the definition-level guard is what a
    // later one relies on.
    let def = OpRegistry::builtin().lookup("md5").expect("built in");
    let args = Args::parse(SPECS, &json!({"key": {"secret": "k"}})).expect("loads");
    assert_eq!(
        def.build(&args).expect_err("blocked"),
        ArgsError::Missing { key: "key".into() }
    );
}
