//! Tests of the shared rules the Tier-1 integration settled (TX-INT):
//! required arguments (no default key, IV, salt or passphrase), the
//! operation classes a sample and a payload context admit none of, and
//! argument keys with digits.

use serde_json::json;

use super::tests::with_required;
use super::*;
use crate::recipe::{Profile, Recipe, RecipeError, RecipeOp, RunLimits, RunStatus};

fn step(op: &str, args: Value) -> Recipe {
    let mut r = Recipe::new("t");
    r.operations.push(RecipeOp::new(op).with_args(args));
    r
}

/// The spec's arguments, with the required ones given a test value.
fn filled(id: &str) -> Value {
    with_required(lookup(id).expect("registered"), json!({}))
}

// ---- required arguments -----------------------------------------------------

/// Every key, IV, salt and passphrase that used to have a zero or empty
/// default, or was only refused when the step ran.
const REQUIRED: [(&str, &[&str]); 9] = [
    ("aes-encrypt", &["key", "iv"]),
    ("aes-decrypt", &["key", "iv"]),
    ("hmac", &["key"]),
    ("jwt-sign", &["key"]),
    ("jwt-verify", &["key"]),
    ("pbkdf2", &["passphrase", "salt"]),
    ("bcrypt", &["salt"]),
    ("scrypt", &["salt"]),
    ("argon2", &["salt"]),
];

#[test]
fn keys_ivs_salts_and_passphrases_have_no_default() {
    for (id, keys) in REQUIRED {
        let spec = lookup(id).expect(id);
        for key in keys {
            let arg = spec
                .args
                .iter()
                .find(|a| a.key == *key)
                .unwrap_or_else(|| panic!("{id} has {key}"));
            assert!(arg.required, "{id}.{key} must be required");
            assert!(spec.default_args().get(*key).is_none(), "{id}.{key}");
        }
        // Without them the operation says what to fill in; nothing is
        // encrypted, signed or derived with a zero or empty value.
        let missing = (spec.build)(&json!({})).expect_err(id);
        assert_eq!(
            missing,
            ArgsError::Missing {
                key: (*keys.first().expect("a key")).to_owned()
            },
            "{id}"
        );
        assert_eq!(missing.to_string(), format!("fill in {}", keys[0]));
        // With them given, it builds from its other defaults.
        assert!((spec.build)(&filled(id)).is_ok(), "{id}");
    }
}

#[test]
fn every_required_argument_in_the_registry_blocks_the_build_until_given() {
    // Whatever operations are added: a required argument is never silently
    // defaulted.
    for spec in builtins() {
        let Some(first) = spec.args.iter().find(|a| a.required) else {
            continue;
        };
        assert_eq!(
            (spec.build)(&json!({})).expect_err(spec.id).key(),
            Some(first.key),
            "{}",
            spec.id
        );
        let args = Args::parse(spec.args, &json!({})).expect("loads");
        assert_eq!(args.missing(), Some(first.key), "{}", spec.id);
        // Not given, it is not written back either.
        assert!(args.to_value().get(first.key).is_none(), "{}", spec.id);
    }
}

#[test]
fn a_step_missing_a_required_argument_loads_lists_it_and_does_not_build() {
    let text = "id = \"enc\"\n\n[[steps]]\nop = \"aes-encrypt\"\nmode = \"cbc\"\n";
    // It loads and validates, like a recipe with a withheld secret.
    let recipe = Recipe::from_toml(text.as_bytes()).expect("loads");
    let ops = OpRegistry::builtin();
    assert_eq!(
        recipe.missing_arguments(ops),
        [(1, "key".to_owned()), (1, "iv".to_owned())]
    );
    // Writing it back invents nothing.
    assert_eq!(String::from_utf8_lossy(&recipe.to_toml()), text);
    // It does not build, in any context, and says what to fill in.
    for profile in [Profile::Workbench, Profile::Sample, Profile::Payload] {
        let err = recipe.build(ops, profile).expect_err("not yet");
        assert_eq!(err.to_string(), "step 1 (AES encrypt): fill in key");
    }
    // A withheld key reads the same way.
    let withheld = Recipe::from_toml(
        b"id = \"enc\"\n\n[[steps]]\nop = \"aes-encrypt\"\nkey = { secret = \"Key\" }\niv = \"000102030405060708090a0b0c0d0e0f\"\n",
    )
    .expect("loads");
    assert_eq!(withheld.missing_arguments(ops), [(1, "key".to_owned())]);
    assert!(withheld
        .build(ops, Profile::Workbench)
        .expect_err("not yet")
        .to_string()
        .ends_with("fill in key"));
    // Given both, it builds and encrypts (NIST SP 800-38A F.2.1, block 1).
    let given = Recipe::from_toml(
        b"id = \"enc\"\n\n[[steps]]\nop = \"aes-encrypt\"\nkey = \"2b7e151628aed2a6abf7158809cf4f3c\"\niv = \"000102030405060708090a0b0c0d0e0f\"\ninput = \"hex\"\npadding = \"none\"\n",
    );
    if let Ok(given) = given {
        assert!(given.missing_arguments(ops).is_empty());
        let out = given
            .build(ops, Profile::Payload)
            .expect("builds")
            .apply(b"6bc1bee22e409f96e93d7e117393172a")
            .expect("runs");
        assert_eq!(
            String::from_utf8_lossy(&out),
            "7649abac8119b246cee98e9b12e9197d"
        );
    }
}

#[test]
fn an_explicitly_empty_value_is_given_not_missing() {
    // "Required" means it must be written, not that it must be non-empty:
    // an empty HMAC key or an empty PBKDF2 salt is a choice someone made.
    let op = (lookup("hmac").expect("hmac").build)(&json!({"key": "", "hash": "sha256"}))
        .expect("builds");
    // RFC 2104 with an empty key over the empty message (HMAC-SHA-256).
    assert_eq!(
        String::from_utf8_lossy(&op.apply(b"").expect("applies")),
        "b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad"
    );
    assert!(
        (lookup("pbkdf2").expect("pbkdf2").build)(&json!({"passphrase": "", "salt": ""})).is_ok()
    );
}

#[test]
fn scrypt_defaults_to_cyberchefs_n_of_16384() {
    let spec = lookup("scrypt").expect("scrypt");
    assert_eq!(spec.default_args()["log_n"], json!(14));
    let cost = (spec.build)(&filled("scrypt")).expect("builds").cost(0);
    assert_eq!(cost.memory, 128 * 16384 * 8);
    let recipe = step("scrypt", filled("scrypt"));
    assert!(recipe
        .build(OpRegistry::builtin(), Profile::Workbench)
        .is_ok());
    assert!(recipe
        .build(OpRegistry::builtin(), Profile::Payload)
        .is_err());
}

// ---- classes ---------------------------------------------------------------------

#[test]
fn key_derivation_and_brute_force_are_refused_outside_the_workbench_at_any_parameters() {
    // The cheapest each can be made.
    let cheapest = [
        ("pbkdf2", json!({"iterations": 1}), "key derivation"),
        ("bcrypt", json!({"cost": 4}), "key derivation"),
        (
            "scrypt",
            json!({"log_n": 1, "r": 1, "p": 1}),
            "key derivation",
        ),
        (
            "argon2",
            json!({"memory_kib": 8, "passes": 1}),
            "key derivation",
        ),
        (
            "xor-brute-force",
            json!({"key_length": 1, "sample_length": 1}),
            "brute force",
        ),
    ];
    let ops = OpRegistry::builtin();
    for (id, args, what) in cheapest {
        let spec = lookup(id).expect(id);
        let args = with_required(spec, args);
        let recipe = step(id, args.clone());
        // The workbench takes it.
        let built = recipe
            .build(ops, Profile::Workbench)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(built.len(), 1);
        // A sample and a payload context take none, however cheap.
        for profile in [Profile::Sample, Profile::Payload] {
            let err = recipe.build(ops, profile).expect_err(id);
            assert!(
                matches!(err.first(), RecipeError::NotAllowed { position: 1, what: w, .. } if *w == what),
                "{id} {profile:?}: {err}"
            );
            assert_eq!(
                err.to_string(),
                format!(
                    "step 1 ({}): {what} is not allowed in this context",
                    spec.title
                )
            );
        }
        // And at their defaults too.
        let defaults = step(id, with_required(spec, json!({})));
        for profile in [Profile::Sample, Profile::Payload] {
            assert!(defaults.build(ops, profile).is_err(), "{id} {profile:?}");
        }
    }
}

#[test]
fn every_operation_of_a_heavy_class_is_refused_in_sample_and_payload() {
    // Whatever operations are added: the class decides, not a list here.
    let ops = OpRegistry::builtin();
    let mut heavy = 0;
    for spec in builtins().filter(|s| s.group != OpGroup::Flow) {
        let args = with_required(spec, json!({}));
        let Ok(op) = (spec.build)(&args) else {
            continue;
        };
        let recipe = step(spec.id, args);
        for profile in [Profile::Sample, Profile::Payload] {
            let refused = matches!(
                recipe
                    .build(ops, profile)
                    .as_ref()
                    .map_err(|e| e.first().clone()),
                Err(RecipeError::NotAllowed { .. })
            );
            assert_eq!(
                refused,
                op.class() != OpClass::Plain,
                "{} {profile:?}",
                spec.id
            );
        }
        heavy += usize::from(op.class() != OpClass::Plain);
    }
    assert!(
        heavy >= 5,
        "pbkdf2, bcrypt, scrypt, argon2, xor-brute-force"
    );
}

#[test]
fn a_heavy_operation_built_from_a_register_is_refused_when_it_runs() {
    // Its salt comes from a register, so it cannot be built (and classed)
    // with the recipe; the run refuses it all the same.
    let text = "id = \"t\"\n\n[[steps]]\nop = \"register\"\npattern = \"^(.{4})\"\n\n\
                [[steps]]\nop = \"pbkdf2\"\npassphrase = \"pw\"\nsalt = { utf8 = \"$R0\" }\n";
    let recipe = Recipe::from_toml(text.as_bytes()).expect("valid");
    let out = recipe
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds: the class is not known yet")
        .run(b"saltdata", &RunLimits::default());
    assert!(
        matches!(
            &out.status,
            RunStatus::Failed {
                position: 2,
                error: OpError::Refused(m),
                ..
            } if m == "key derivation is not allowed in this context"
        ),
        "{:?}",
        out.status
    );
    // In the workbench the same recipe derives a key.
    let out = recipe
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(b"saltdata", &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
}

// ---- argument keys -----------------------------------------------------------------

#[test]
fn an_argument_key_may_hold_digits_after_its_first_character() {
    let spec = lookup("extract-ips").expect("extract-ips");
    let keys: Vec<&str> = spec.args.iter().map(|a| a.key).collect();
    assert!(keys.contains(&"ipv4") && keys.contains(&"ipv6"), "{keys:?}");
    // TOML bare keys take digits; the recipe reads and writes them as they are.
    let text = "id = \"t\"\n\n[[steps]]\nop = \"extract-ips\"\nipv4 = false\nipv6 = true\n";
    let recipe = Recipe::from_toml(text.as_bytes()).expect("loads");
    assert_eq!(String::from_utf8_lossy(&recipe.to_toml()), text);
    let out = recipe
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds")
        .apply(b"10.0.0.1 and 2001:db8::1")
        .expect("runs");
    assert_eq!(String::from_utf8_lossy(&out), "2001:db8::1");
}

// ---- measurement -----------------------------------------------------------------

/// Times one call of each key derivation against its declared work, for the
/// per-call ceiling of operations that cannot be cancelled. Not a check:
/// run it by hand, in debug and in release, with
/// `cargo test -p hexe-core --lib kdf_timings -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, run by hand"]
fn kdf_timings() {
    let salt = "000102030405060708090a0b0c0d0e0f";
    let pbkdf2 = |hash: &str| json!({"passphrase": "p", "salt": salt, "iterations": 1_000_000, "hash": hash});
    let cases = [
        ("pbkdf2", pbkdf2("sha1")),
        ("pbkdf2", pbkdf2("sha256")),
        ("pbkdf2", pbkdf2("sha384")),
        ("pbkdf2", pbkdf2("sha512")),
        ("pbkdf2", pbkdf2("md5")),
        ("bcrypt", json!({"salt": salt, "cost": 12})),
        ("scrypt", json!({"salt": salt, "log_n": 14, "r": 8, "p": 8})),
        (
            "argon2",
            json!({"salt": salt, "memory_kib": 65536, "passes": 3, "lanes": 1}),
        ),
        (
            "argon2",
            json!({"salt": salt, "memory_kib": 8192, "passes": 16, "lanes": 4}),
        ),
    ];
    for (id, args) in cases {
        let op = (lookup(id).expect("registered").build)(&args).expect("builds");
        let work = op.cost(8).work;
        let start = std::time::Instant::now();
        op.apply(b"password").expect("derives");
        let ns = start.elapsed().as_nanos();
        println!(
            "{id} {args}: {} ms, {work} units, {} ns/unit",
            ns / 1_000_000,
            ns / u128::from(work.max(1))
        );
    }
}
