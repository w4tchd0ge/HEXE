//! Compatibility pins for the operation-model migration (TX-T0): recipe
//! files, inline check recipes and `hexe:transmutation:v1:` share strings
//! written before it read exactly as before, and write back unchanged.

use super::*;
use crate::ops::builtins;

/// Recipe files as they exist today: the example project's seeded recipe,
/// the spec §7 shape with an off step and an argument, a three-step recipe
/// with regex arguments, and the `name` alias with no steps.
const FIXTURES: &[&str] = &[
    "id = \"url-encode\"\n\
     description = \"The example project's recipe: URL-encode the payload.\"\n\
     \n[[steps]]\nop = \"url-encode\"\n",
    "id = \"double-url-upper\"\n\n[[steps]]\nop = \"url-encode\"\nmode = \"all_chars\"\n\n\
     [[steps]]\nop = \"url-encode\"\n\n[[steps]]\nop = \"upper-case\"\nenabled = false\n",
    "id = \"jwt-payload\"\n\n[[steps]]\nop = \"find-replace\"\n\
     find = '^[^.]*\\.([^.]*)\\..*$'\nreplace = \"$1\"\nregex = true\n\n\
     [[steps]]\nop = \"base64-decode\"\n\n[[steps]]\nop = \"json-beautify\"\nindent = \"4\"\n",
    "name = \"empty\"\nsteps = []\n",
];

#[test]
fn existing_recipe_files_round_trip_unchanged() {
    for text in FIXTURES {
        let recipe = Recipe::from_toml(text.as_bytes()).expect(text);
        let written = recipe.to_toml();
        let back = Recipe::from_toml(&written).expect("its own output parses");
        assert_eq!(back, recipe);
        assert_eq!(back.to_toml(), written, "writing is stable");
        let shared = share::encode_recipe(&recipe);
        assert_eq!(share::decode_recipe(&shared).expect("decodes"), recipe);
        // Every one of them still builds in every context.
        for profile in [Profile::Workbench, Profile::Sample, Profile::Payload] {
            recipe
                .build(OpRegistry::builtin(), profile)
                .expect("builds");
        }
    }
}

#[test]
fn the_fixture_files_parse_to_the_same_model_as_before() {
    let r = Recipe::from_toml(FIXTURES[1].as_bytes()).expect("parses");
    assert_eq!(r.name, "double-url-upper");
    let ops: Vec<(&str, bool, usize)> = r
        .operations
        .iter()
        .map(|o| (o.op.as_str(), o.enabled, o.args.len()))
        .collect();
    assert_eq!(
        ops,
        [
            ("url-encode", true, 1),
            ("url-encode", true, 0),
            ("upper-case", false, 0)
        ]
    );
    let out = r
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds")
        .run(b"a b", &RunLimits::default());
    assert_eq!(out.output, b"%2561%2520%2562");
}

/// What every fixture produces, pinned: (input, output, steps that ran).
const FIXTURE_RUNS: [(&str, &str, usize); 4] = [
    ("a b&c", "a%20b%26c", 1),
    ("a b", "%2561%2520%2562", 2),
    (
        "eyJhbGciOiJub25lIn0.eyJhIjoxfQ.sig",
        "{\n    \"a\": 1\n}",
        3,
    ),
    ("unchanged", "unchanged", 0),
];

#[test]
fn every_fixture_produces_the_same_bytes_in_every_context() {
    for (text, (input, output, ran)) in FIXTURES.iter().zip(FIXTURE_RUNS) {
        let recipe = Recipe::from_toml(text.as_bytes()).expect(text);
        for profile in [Profile::Workbench, Profile::Sample, Profile::Payload] {
            let out = recipe
                .build(OpRegistry::builtin(), profile)
                .expect("builds")
                .run(input.as_bytes(), &RunLimits::default());
            assert!(out.status.is_complete(), "{text}: {:?}", out.status);
            assert_eq!(String::from_utf8_lossy(&out.output), output, "{text}");
            let count = out.steps.iter().filter(|s| s.runs == 1).count();
            assert_eq!(count, ran, "{text}");
        }
    }
}

/// The first fixture as a share string. Neither `to_toml` for this recipe nor
/// the share framing is touched by the migration, so this is the token hexe
/// wrote before it; an independent gzip reader decodes it to the fixture.
const V1_SHARE: &str = "hexe:transmutation:v1:H4sIAAAAAAAC/12NMQqAMBAE+7ziSGOlDxD8gZVoJRYhWTASc0cSQX+vgpX1zDDeUUf6SKFGtOyglUO2yUvxHF80riCcZpcAksQbbKkyJVgvaGka+i+k8ohirsDGNVqpec4FkpdFsfwXNy+lNLp1AAAA";

#[test]
fn a_pinned_v1_share_string_still_reads_and_is_written_the_same() {
    let recipe = share::decode_recipe(V1_SHARE).expect("decodes");
    assert_eq!(
        recipe,
        Recipe::from_toml(FIXTURES[0].as_bytes()).expect("parses")
    );
    // And the same recipe is still written to the same token.
    assert_eq!(share::encode_recipe(&recipe), V1_SHARE);
}

#[test]
fn every_builtin_operation_with_default_arguments_round_trips_and_builds() {
    let mut recipe = Recipe::new("all");
    // Every operation that runs as it is (no required argument, no key
    // derivation or brute force), up to the most a recipe may hold.
    for spec in builtins()
        .filter(|s| s.group != crate::ops::OpGroup::Flow)
        .filter(|s| {
            (s.build)(&serde_json::json!({}))
                .is_ok_and(|op| op.class() == crate::ops::OpClass::Plain)
        })
        .take(MAX_OPERATIONS)
    {
        recipe.operations.push(RecipeOp::new(spec.id));
    }
    let count = recipe.operations.len();
    assert!(count >= 23);
    let back = Recipe::from_toml(&recipe.to_toml()).expect("parses");
    assert_eq!(back, recipe);
    for profile in [Profile::Workbench, Profile::Sample, Profile::Payload] {
        let built = recipe
            .build(OpRegistry::builtin(), profile)
            .expect("no built-in is refused anywhere");
        assert_eq!(built.len(), count);
    }
}

#[test]
fn an_inline_check_recipe_step_reads_as_before() {
    let table: toml::Table =
        toml::from_str("op = \"url-encode\"\nmode = \"all_chars\"\n").expect("valid TOML");
    let op = op_from_toml_table(&table, 1).expect("a step");
    assert_eq!(op.op, "url-encode");
    assert_eq!(op.args.get("mode"), Some(&serde_json::json!("all_chars")));
    assert!(op.enabled);
}

#[test]
fn ids_are_read_leniently_and_written_canonically() {
    for written in ["url_encode", "URL-Encode", "url encode", "URL Encode"] {
        let text = format!("id = \"t\"\n\n[[steps]]\nop = \"{written}\"\n");
        let r = Recipe::from_toml(text.as_bytes()).expect(written);
        assert_eq!(r.operations[0].op, "url-encode");
    }
    // An in-memory recipe with a loose spelling validates, builds and is
    // written in the registry spelling.
    let mut r = Recipe::new("t");
    r.operations.push(RecipeOp::new("To_Base64"));
    r.validate().expect("valid");
    assert!(String::from_utf8_lossy(&r.to_toml()).contains("op = \"base64-encode\""));
    // An unknown id is still refused, as written.
    let err =
        Recipe::from_toml(b"id = \"t\"\n\n[[steps]]\nop = \"xor_it\"\n").expect_err("unknown");
    assert_eq!(err.to_string(), "step 1: unknown operation \"xor_it\"");
}
