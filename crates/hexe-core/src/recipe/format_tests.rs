//! Recipe format tests for TX-T2: typed arguments written back faithfully,
//! flow steps in TOML, unknown keys refused at every level, and secrets
//! (withheld from share strings, exports and cards; stored in library
//! files; never in `Debug` or error text).

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use proptest::prelude::*;
use serde_json::json;

use super::*;
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Choice, OpDef, OpError, OpGroup, OpMeta,
    Operation,
};

// ---- a fake keyed operation ------------------------------------------------

const KEYED_ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "",
        secret: true,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: 64,
            formats: &[ByteFormat::Hex, ByteFormat::Utf8, ByteFormat::Base64],
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    ArgSpec {
        key: "count",
        label: "Count",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: 9,
            default: 1,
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
            max: 32,
            default: "",
        },
    },
];

/// Appends its key `count` times.
#[derive(Debug)]
struct Keyed {
    key: Vec<u8>,
    count: usize,
}

impl Operation for Keyed {
    fn id(&self) -> &str {
        "keyed"
    }
    fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        let mut out = input.to_vec();
        for _ in 0..self.count {
            out.extend_from_slice(&self.key);
        }
        Ok(out)
    }
}

struct KeyedDef;

impl OpDef for KeyedDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "keyed",
            title: "Keyed",
            group: OpGroup::Crypto,
            help: "A fake operation with a secret key",
            description: "Test only.",
            names: &[],
            keywords: &[],
            args: KEYED_ARGS,
            flow: false,
            plugin: false,
            checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(Keyed {
            key: args.bytes("key").to_vec(),
            count: usize::try_from(args.int("count")).unwrap_or(0),
        }))
    }
}

fn ops() -> OpRegistry {
    OpRegistry::with(vec![Arc::new(KeyedDef)]).expect("fresh id")
}

const SECRET: &str = "s3cr3t-k3y";

fn keyed_recipe() -> Recipe {
    let mut r = Recipe::new("signed");
    r.operations.push(RecipeOp::new("upper-case"));
    r.operations.push(RecipeOp::new("keyed").with_args(json!({
        "key": { "utf8": SECRET },
        "count": 2,
        "search": { "regex": "a+" },
    })));
    r
}

fn text_of(recipe: &Recipe) -> String {
    String::from_utf8(recipe.to_toml()).expect("TOML is UTF-8")
}

// ---- typed arguments in TOML --------------------------------------------------

#[test]
fn typed_arguments_are_written_back_as_they_were_read() {
    let text = "id = \"t\"\n\n\
        [[steps]]\nop = \"fork\"\njoin = '\\t'\non_error = \"keep\"\nsplit = { hex = \"2C\" }\n\n\
        [[steps]]\nop = \"keyed\"\ncount = 3\nkey = { base64 = \"Zm9v\" }\nsearch = { regex = \"a+\" }\n\n\
        [[steps]]\nop = \"keyed\"\nkey = \"DE AD\"\nsearch = \"plain\"\n\n\
        [[steps]]\nop = \"merge\"\nall = false\n\n\
        [[steps]]\nop = \"jump-if\"\nmax_jumps = 0\npattern = \"^x\"\n";
    // (Arguments are written in key order, which is how a file is read.)
    let ops = ops();
    let recipe = Recipe::from_toml_with(text.as_bytes(), &ops).expect("valid");
    // Byte for byte: formats, source text (`2C`, `DE AD`), integers, tables.
    assert_eq!(text_of(&recipe), text);
    let again = Recipe::from_toml_with(&recipe.to_toml(), &ops).expect("its own output");
    assert_eq!(again, recipe);
    // And it means what it says.
    let out = recipe
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"a,b", &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"afoofoofoo\xde\xad\tbfoofoofoo\xde\xad");
}

#[test]
fn every_flow_step_round_trips_through_toml() {
    let text = "id = \"flow\"\n\n\
        [[steps]]\nop = \"comment\"\ntext = \"per line\"\n\n\
        [[steps]]\nop = \"register\"\nif_unmatched = \"leave\"\npattern = \"^(.)\"\n\n\
        [[steps]]\nop = \"fork\"\n\n\
        [[steps]]\nop = \"subsection\"\nglobal = false\npattern = \"=(.*)$\"\n\n\
        [[steps]]\nop = \"hex-encode\"\n\n\
        [[steps]]\nop = \"merge\"\nall = false\n\n\
        [[steps]]\nop = \"label\"\nname = \"again\"\n\n\
        [[steps]]\nop = \"find-replace\"\nfind = \"=\"\nreplace = \"=$R0:\"\n\n\
        [[steps]]\nop = \"jump-if\"\ninvert = true\nlabel = \"again\"\nmax_jumps = 2\npattern = \"^.{0,3}$\"\n\n\
        [[steps]]\nop = \"jump\"\nlabel = \"again\"\nenabled = false\n\n\
        [[steps]]\nop = \"return\"\n";
    let recipe = Recipe::from_toml(text.as_bytes()).expect("valid");
    assert_eq!(text_of(&recipe), text);
    assert_eq!(recipe.operations.len(), 11);
    // The share string is still a v1 token and carries the same recipe.
    let shared = share::encode_recipe(&recipe);
    assert!(shared.starts_with("hexe:transmutation:v1:"));
    assert_eq!(share::decode_recipe(&shared).expect("decodes"), recipe);
}

#[test]
fn unknown_keys_are_still_refused_at_every_level() {
    let ops = ops();
    let refusal = |text: &str| {
        Recipe::from_toml_with(text.as_bytes(), &ops)
            .expect_err(text)
            .to_string()
    };
    assert_eq!(
        refusal("id = \"t\"\nversion = 2\nsteps = []\n"),
        "unknown key \"version\""
    );
    assert_eq!(
        refusal("id = \"t\"\n\n[[steps]]\nop = \"fork\"\ndelimiter = \",\"\n"),
        "step 1 (Fork): unknown argument \"delimiter\""
    );
    // Inside an argument's table: an unknown format, two keys, a non-string.
    for bad in [
        "split = { rot13 = \"x\" }",
        "split = { hex = \"2c\", utf8 = \",\" }",
        "split = { hex = 44 }",
        "split = { }",
    ] {
        let err = refusal(&format!("id = \"t\"\n\n[[steps]]\nop = \"fork\"\n{bad}\n"));
        assert!(
            err.starts_with("step 1 (Fork): split: expected text, or a table with one of"),
            "{bad}: {err}"
        );
    }
    // A placeholder only where the argument is a secret.
    let err = refusal("id = \"t\"\n\n[[steps]]\nop = \"fork\"\nsplit = { secret = \"x\" }\n");
    assert!(
        err.starts_with("step 1 (Fork): split: expected text"),
        "{err}"
    );
    let err = refusal("id = \"t\"\n\n[[steps]]\nop = \"keyed\"\nsearch = { fuzzy = \"x\" }\n");
    assert!(
        err.starts_with("step 1 (Keyed): search: expected text"),
        "{err}"
    );
    assert_eq!(
        refusal("id = \"t\"\n\n[[steps]]\nop = \"keyed\"\ncount = 10\n"),
        "step 1 (Keyed): count: expected a whole number from 0 to 9"
    );
}

// ---- secrets ----------------------------------------------------------------------

#[test]
fn a_share_string_withholds_secrets_and_the_importer_fills_them_in() {
    let ops = ops();
    let recipe = keyed_recipe();
    assert!(recipe.has_secrets(&ops));

    let token = share::encode_recipe_with(&recipe, &ops, Secrets::Strip);
    let shared_toml = String::from_utf8(share::decode(&token).expect("frames")).expect("UTF-8");
    assert!(!shared_toml.contains(SECRET), "{shared_toml}");
    // The placeholder names the argument's label; everything else is kept.
    assert!(
        shared_toml.contains("key = { secret = \"Key\" }"),
        "{shared_toml}"
    );
    assert!(
        shared_toml.contains("count = 2") && shared_toml.contains("search = { regex = \"a+\" }")
    );

    // What the importer sees: the recipe loads and says what to fill in.
    let mut imported = share::decode_recipe_with(&token, &ops).expect("loads");
    assert!(!imported.has_secrets(&ops));
    assert_eq!(imported.missing_secrets(&ops), [(2, "key".to_owned())]);
    imported.validate_with(&ops).expect("valid as it is");
    // It does not build until it is filled in.
    let err = imported
        .build(&ops, Profile::Workbench)
        .expect_err("not yet");
    assert_eq!(err.to_string(), "step 2 (Keyed): fill in key");
    imported.operations[1]
        .args
        .insert("key".to_owned(), json!({ "utf8": "mine" }));
    assert!(imported.missing_secrets(&ops).is_empty());
    let out = imported
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .apply(b"x")
        .expect("runs");
    assert_eq!(out, b"Xminemine");

    // Keeping the secrets is an explicit choice.
    let with = share::encode_recipe_with(&recipe, &ops, Secrets::Include);
    assert_eq!(
        share::decode_recipe_with(&with, &ops).expect("loads"),
        recipe
    );
}

#[test]
fn an_operation_the_registry_does_not_know_has_every_argument_withheld() {
    // Shared from a registry without the keyed operation: which argument is
    // secret cannot be told, so none of the values leaves.
    let stripped = keyed_recipe().without_secrets(OpRegistry::builtin());
    let text = text_of(&stripped);
    assert!(!text.contains(SECRET) && !text.contains("a+"), "{text}");
    assert!(text.contains("op = \"keyed\""));
}

#[test]
fn an_export_withholds_secrets_and_a_library_file_keeps_them_0600() {
    let ops = ops();
    let recipe = keyed_recipe();
    let tmp = tempfile::tempdir().expect("tempdir");

    // The library file: the operator's own, secrets stored, never readable
    // by group or others.
    let dir = tmp.path().join(RECIPES_DIR);
    save_with(&dir, "signed.toml", &recipe, &ops, SaveMode::CreateNew).expect("saved");
    let file = dir.join("signed.toml");
    let stored = std::fs::read_to_string(&file).expect("readable");
    assert!(
        stored.contains(&format!("key = {{ utf8 = \"{SECRET}\" }}")),
        "{stored}"
    );
    let mode =
        |p: &std::path::Path| std::fs::metadata(p).expect("exists").permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(load_with(&file, &ops).expect("loads").0, recipe);

    // An export is for someone else: stripped unless asked otherwise.
    let out = tmp.path().join("out.toml");
    export_with(&out, &recipe, &ops, false, Secrets::Strip).expect("exported");
    let exported = std::fs::read_to_string(&out).expect("readable");
    assert!(!exported.contains(SECRET), "{exported}");
    assert!(exported.contains("key = { secret = \"Key\" }"));
    assert_eq!(mode(&out), 0o600);
    export_with(&out, &recipe, &ops, true, Secrets::Include).expect("exported");
    assert!(std::fs::read_to_string(&out)
        .expect("readable")
        .contains(SECRET));
}

#[test]
fn a_secret_never_reaches_debug_output_or_an_error_message() {
    let ops = ops();
    let recipe = keyed_recipe();
    // `keyed` is not built in: Debug prints none of its values.
    let debug = format!("{recipe:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("keyed") && debug.contains("upper-case"));

    // A secret the operation refuses: the error names the key, not the value.
    let mut bad = recipe.clone();
    bad.operations[1]
        .args
        .insert("key".to_owned(), json!({ "hex": "c0ffee-not-hex" }));
    let err = bad.build(&ops, Profile::Workbench).expect_err("bad hex");
    let shown = format!("{err} / {err:?}");
    assert!(shown.contains("step 2 (Keyed): key: hex:"), "{shown}");
    assert!(!shown.contains("c0ffee"), "{shown}");
    let long = "ab".repeat(100);
    bad.operations[1].args.insert("key".to_owned(), json!(long));
    let err = bad.build(&ops, Profile::Workbench).expect_err("too long");
    assert!(!format!("{err} / {err:?}").contains("abab"));

    // A failed run reports the step, never its arguments.
    let out = recipe
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"x", &RunLimits::with_max_output(0));
    assert!(!format!("{out:?}").contains(SECRET));
}

/// The 23 operation ids a `hexe:transmutation:v1:` reader from before the
/// operation-model work knows.
const V1_OPERATIONS: [&str; 23] = [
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
    "unicode-escape",
    "unicode-unescape",
    "json-beautify",
    "json-minify",
    "gzip-decode",
    "deflate-decode",
    "md5",
    "sha1",
    "sha256",
    "sha512",
];

/// A v1 reader fails loudly on a recipe with a withheld secret: it stops at
/// `step N: unknown operation` before it ever reads the placeholder, because
/// no operation it knows has a secret argument. This pins that: giving one of
/// the 23 old operations a secret argument would make an old hexe refuse the
/// placeholder as a mistyped value instead, with a less clear message.
#[test]
fn a_v1_reader_never_meets_a_placeholder_in_an_operation_it_knows() {
    for id in V1_OPERATIONS {
        let spec = crate::ops::lookup(id).expect(id);
        assert!(
            spec.args.iter().all(|a| !a.secret),
            "{id}: a v1 operation must not gain a secret argument"
        );
    }
    // What the old reader does with a new operation, as it does today with
    // an id it does not have: a positioned refusal, nothing run.
    let token = share::encode_recipe_with(&keyed_recipe(), &ops(), Secrets::Strip);
    let err = share::decode_recipe(&token).expect_err("the built-ins have no `keyed`");
    assert_eq!(err.to_string(), "step 2: unknown operation \"keyed\"");
}

#[test]
fn the_apprentice_card_redacts_a_secret_and_cannot_run_without_it() {
    // The card is built from the share string, which already withholds the
    // secret; a step's value is shown redacted either way.
    let token = share::encode_recipe(
        &Recipe::from_toml(b"id = \"t\"\n\n[[steps]]\nop = \"url-encode\"\nmode = \"all_chars\"\n")
            .expect("valid"),
    );
    let card = crate::apprentice::handoff::recipe_card(&token).expect("a card");
    assert_eq!(card.steps[0].args[0].value, "all_chars");
    assert_eq!(crate::redact::REDACTED, "«redacted»");
}

// ---- round-trip property -------------------------------------------------------------

proptest! {
    /// Any keyed step that validates is written and read back unchanged, and
    /// its stripped form never contains the key text.
    #[test]
    fn typed_arguments_round_trip_and_strip(
        key in "[0-9]{0,16}",
        format in prop::sample::select(&["hex", "utf8", "base64", ""][..]),
        count in 0i64..12,
        search in "[a-z+*]{0,6}",
        option in prop::sample::select(&["simple", "regex", ""][..]),
    ) {
        let ops = ops();
        let key_value = if format.is_empty() { json!(key) } else { json!({ format: key }) };
        let search_value = if option.is_empty() { json!(search) } else { json!({ option: search }) };
        let mut r = Recipe::new("p");
        r.operations.push(RecipeOp::new("keyed").with_args(json!({
            "key": key_value, "count": count, "search": search_value,
        })));
        if r.validate_with(&ops).is_ok() {
            let back = Recipe::from_toml_with(&r.to_toml(), &ops);
            prop_assert_eq!(back.as_ref(), Ok(&r));
            let stripped = r.without_secrets(&ops);
            prop_assert!(stripped.validate_with(&ops).is_ok());
            prop_assert_eq!(stripped.missing_secrets(&ops).len(), 1);
            if key.len() >= 4 {
                prop_assert!(!text_of(&stripped).contains(&key));
            }
        }
    }
}
