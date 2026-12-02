//! Regression tests for the TX-T0 review round: secrets, the registry's
//! refusals, names versus keywords, the decompressors' cap and the payload
//! work budget.

use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::recipe::{masked_args, Profile, Recipe, RecipeOp, RunLimits, RunStatus};

struct Def {
    id: &'static str,
    names: &'static [&'static str],
}

impl OpDef for Def {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: self.id,
            title: "Test",
            group: OpGroup::Plugins,
            help: "Test only",
            description: "Test only.",
            names: self.names,
            keywords: &["hash"],
            args: &[],
            flow: false,
            plugin: true,
            checks: &[],
        }
    }
    fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Err(ArgsError::NotAnObject)
    }
}

fn def(id: &'static str, names: &'static [&'static str]) -> Arc<dyn OpDef> {
    Arc::new(Def { id, names })
}

// ---- 1: secrets ------------------------------------------------------------

#[test]
fn a_recipe_step_masks_secret_arguments_in_debug_output() {
    const SPECS: &[ArgSpec] = &[
        ArgSpec {
            key: "key",
            label: "Key",
            help: "",
            secret: true,
            required: false,
            random_len: None,
            kind: ArgKind::Text {
                max: 64,
                default: "",
            },
        },
        ArgSpec {
            key: "mode",
            label: "Mode",
            help: "",
            secret: false,
            required: false,
            random_len: None,
            kind: ArgKind::Text {
                max: 64,
                default: "",
            },
        },
    ];
    let Value::Object(args) = json!({"key": "hunter2", "mode": "cbc"}) else {
        unreachable!("an object literal")
    };
    let shown = masked_args(&args, SPECS);
    assert_eq!(shown["key"], json!(SECRET_MASK));
    assert_eq!(shown["mode"], json!("cbc"));
    // The step's own Debug goes through the same mask (and prints the rest).
    let op = RecipeOp::new("url-encode").with_args(json!({"mode": "all_chars"}));
    let debug = format!("{op:?}");
    assert!(
        debug.contains("url-encode") && debug.contains("all_chars"),
        "{debug}"
    );
}

// ---- 3 and 5: registration ---------------------------------------------------

#[test]
fn an_added_definition_cannot_shadow_or_imitate_a_builtin() {
    let refused = |d: Arc<dyn OpDef>| OpRegistry::with(vec![d]).expect_err("refused");
    // Not in canonical spelling: it would be found by exact match first.
    for id in ["URL_Encode", "Url-Encode", "url encode", " x", ""] {
        assert_eq!(
            refused(def(id, &[])),
            RegisterError::NotCanonical(id.into()),
            "{id:?}"
        );
    }
    // A built-in's id, or one of its names, however spelled.
    assert_eq!(
        refused(def("url-encode", &[])),
        RegisterError::Taken("url-encode".into())
    );
    assert_eq!(
        refused(def("to-base64", &[])),
        RegisterError::Taken("to-base64".into())
    );
    assert_eq!(
        refused(def("plugin.x.b64", &["To Base64"])),
        RegisterError::Taken("To Base64".into())
    );
    assert_eq!(
        refused(def("plugin.x.enc", &["URL_ENCODE"])),
        RegisterError::Taken("URL_ENCODE".into())
    );
    // Two added definitions cannot claim the same name either.
    let twice = OpRegistry::with(vec![
        def("plugin.a.op", &["Shared Name"]),
        def("plugin.b.op", &["shared_name"]),
    ]);
    assert_eq!(
        twice.err(),
        Some(RegisterError::Taken("shared_name".into()))
    );
}

#[test]
fn an_added_definitions_names_resolve_like_a_builtins() {
    let reg = OpRegistry::with(vec![def("plugin.demo.rot", &["Rotate It"])]).expect("fresh");
    for written in [
        "plugin.demo.rot",
        "Plugin.Demo.Rot",
        "rotate_it",
        "Rotate It",
    ] {
        assert_eq!(
            reg.resolve(written).expect(written).meta().id,
            "plugin.demo.rot"
        );
    }
    // Its keyword does not resolve, and the built-ins are untouched.
    assert!(reg.resolve("hash").is_none());
    assert_eq!(
        reg.resolve("url_encode").expect("built in").meta().id,
        "url-encode"
    );
}

// ---- 4: names versus keywords --------------------------------------------------

#[test]
fn search_keywords_never_load_as_operation_ids() {
    let reg = OpRegistry::builtin();
    // Every search keyword of every operation, unless the same word is also
    // some operation's id or name (`regex` is a keyword of Find & replace and
    // the id of the regex extractor): no list here goes stale when
    // operations are added.
    let taken: std::collections::HashSet<String> = builtins()
        .flat_map(|s| std::iter::once(&s.id).chain(s.names))
        .map(|n| normalise_id(n))
        .collect();
    let words: Vec<&str> = builtins()
        .flat_map(|s| s.keywords.iter().copied())
        .filter(|w| !taken.contains(&normalise_id(w)))
        .collect();
    assert!(words.contains(&"sed") && words.contains(&"zlib") && words.len() > 20);
    for word in words {
        assert!(reg.resolve(word).is_none(), "{word} resolves");
        assert!(resolve_builtin(word).is_none(), "{word} resolves");
        assert!(
            crate::apprentice::tools::canonical_op(word).is_none(),
            "{word}"
        );
        let text = format!("id = \"t\"\n\n[[steps]]\nop = \"{word}\"\n");
        assert!(Recipe::from_toml(text.as_bytes()).is_err(), "{word} loads");
    }
    // They still find operations in a search.
    assert!(reg
        .search("sed")
        .iter()
        .any(|h| h.entry.id == "find-replace"));
}

#[test]
fn resolvable_names_are_unique_across_the_registry() {
    let mut seen = std::collections::HashMap::new();
    for spec in builtins() {
        for name in std::iter::once(&spec.id).chain(spec.names) {
            let norm = normalise_id(name);
            if let Some(other) = seen.insert(norm.clone(), spec.id) {
                assert_eq!(other, spec.id, "{norm} names both {other} and {}", spec.id);
            }
        }
    }
    // Every name resolves to its own operation.
    for spec in builtins() {
        for name in spec.names {
            assert_eq!(resolve_builtin(name).map(|s| s.id), Some(spec.id), "{name}");
        }
    }
}

// ---- 6: decompressors -------------------------------------------------------------

#[test]
fn a_decompressor_stops_at_the_steps_cap_and_declares_its_memory() {
    use std::io::Write;
    // 8 MiB of zeros, about 8 KiB compressed.
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&vec![0u8; 8 * 1024 * 1024])
        .expect("in memory");
    let bomb = enc.finish().expect("in memory");
    let spec = lookup("gzip-decode").expect("built in");
    let op = (spec.build)(&json!({})).expect("builds");
    assert_eq!(
        op.apply_within(&bomb, 1024),
        Err(OpError::OutputTooLarge { limit: 1024 })
    );
    assert_eq!(
        op.apply_within(&bomb, 16 * 1024 * 1024).map(|v| v.len()),
        Ok(8 * 1024 * 1024)
    );
    // The declared memory is real and fits every profile.
    let memory = op.cost(bomb.len()).memory;
    assert!(memory > 0 && memory <= Profile::Payload.budgets().memory);
    let deflate = (lookup("deflate-decode").expect("built in").build)(&json!({})).expect("builds");
    assert!(deflate.cost(0).memory > 0);
    // In a payload recipe the bomb fails at the profile's 1 MiB.
    let mut r = Recipe::new("t");
    r.operations.push(RecipeOp::new("gzip-decode"));
    let out = r
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds")
        .run(&bomb, &RunLimits::default());
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            error: OpError::OutputTooLarge { limit: 1_048_576 },
            ..
        }
    ));
}

// ---- 7: serde messages ---------------------------------------------------------------

#[test]
fn a_serde_refusal_never_quotes_the_value() {
    #[derive(Debug, serde::Deserialize)]
    struct WantsFlag {
        #[allow(dead_code)]
        key: bool,
    }
    const SPECS: &[ArgSpec] = &[ArgSpec {
        key: "key",
        label: "Key",
        help: "",
        secret: true,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: 64,
            default: "",
        },
    }];
    let err = parse_args::<WantsFlag>(SPECS, &json!({"key": "hunter2"})).expect_err("mismatch");
    assert_eq!(err.to_string(), ": the arguments do not fit the operation");
}

// ---- 8: the text bridge ----------------------------------------------------------------

#[test]
fn the_text_bridge_types_values_and_refuses_unknown_keys() {
    use crate::transmuter::Transform;
    assert_eq!(
        transmuter_transform_text("url-decode", [("form", "true"), ("strict", "false")]),
        Some(Transform::UrlDecode {
            strict: false,
            form: true
        })
    );
    assert_eq!(
        transmuter_transform_text("url-decode", [("form", "yes")]),
        None
    );
    assert_eq!(
        transmuter_transform_text("url-decode", [("nope", "1")]),
        None
    );
    // A flow step is not a transform.
    assert_eq!(
        transmuter_transform_text("jump", [("max_jumps", "3")]),
        None
    );
}

/// The paths no built-in reaches yet: whole numbers are parsed, bytes and
/// toggles stay text in their default format, and a secret argument makes
/// the bridge refuse (a card shows a mask, never the value).
#[test]
fn the_text_bridge_types_every_kind_and_refuses_a_secret() {
    const SPECS: &[ArgSpec] = &[
        ArgSpec {
            key: "count",
            label: "Count",
            help: "",
            secret: false,
            required: false,
            random_len: None,
            kind: ArgKind::Int {
                min: 0,
                max: 99,
                default: 1,
            },
        },
        ArgSpec {
            key: "pad",
            label: "Pad",
            help: "",
            secret: false,
            required: false,
            random_len: None,
            kind: ArgKind::Bytes {
                max: 8,
                formats: &[ByteFormat::Hex, ByteFormat::Utf8],
                default_format: ByteFormat::Hex,
                default: "",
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
                options: &[Choice {
                    value: "simple",
                    label: "Simple",
                }],
                default_option: "simple",
                max: 8,
                default: "",
            },
        },
        ArgSpec {
            key: "key",
            label: "Key",
            help: "",
            secret: true,
            required: false,
            random_len: None,
            kind: ArgKind::Text {
                max: 64,
                default: "",
            },
        },
    ];
    let typed = typed_text_args(SPECS, [("count", "42"), ("pad", "00ff"), ("search", "a b")])
        .expect("no secret among them");
    assert_eq!(typed, json!({"count": 42, "pad": "00ff", "search": "a b"}));
    // What it produced is what the strict parser accepts.
    let args = Args::parse(SPECS, &typed).expect("valid");
    assert_eq!(
        (args.int("count"), args.bytes("pad")),
        (42, &[0x00, 0xff][..])
    );
    assert_eq!(args.toggle("search"), ("simple", "a b"));
    // Not a number: kept as text, so the parser refuses it by name.
    let bad = typed_text_args(SPECS, [("count", "many")]).expect("typed");
    assert_eq!(
        Args::parse(SPECS, &bad).expect_err("refused").key(),
        Some("count")
    );
    // A secret, even masked, is never passed on as a value.
    assert_eq!(
        typed_text_args(SPECS, [("count", "1"), ("key", SECRET_MASK)]),
        None
    );
    assert_eq!(typed_text_args(SPECS, [("key", "hunter2")]), None);
}

// ---- 9: the payload work budget ----------------------------------------------------------

#[test]
fn a_payload_recipe_that_ran_before_the_budgets_still_runs() {
    // Before TX-T0 a check's recipe was bounded only by 100 steps and 1 MiB
    // per step. That whole shape fits the payload work budget.
    // A call pays for its input and for its output.
    let per_step = 2 * Cost::linear(1024 * 1024).work;
    assert!(100 * per_step <= Profile::Payload.budgets().work);
    // And a 1 MiB value through eight steps runs.
    let mut r = Recipe::new("t");
    for _ in 0..4 {
        r.operations
            .push(RecipeOp::new("upper-case").with_args(json!({"ascii_only": true})));
        r.operations
            .push(RecipeOp::new("lower-case").with_args(json!({"ascii_only": true})));
    }
    let big = vec![b'a'; 1024 * 1024];
    let out = r
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds")
        .apply(&big)
        .expect("runs");
    assert_eq!(out, big);
}
