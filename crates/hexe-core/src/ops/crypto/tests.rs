//! Known-answer, parity, refusal and no-panic tests for the crypto operations.
//!
//! External vectors: NIST SP 800-38A appendix F (AES ECB/CBC/CTR), the GCM
//! specification's test cases (McGrew & Viega, "The Galois/Counter Mode of
//! Operation", appendix B), RFC 7515 appendix A and RFC 7520 §4.2 and
//! RFC 8037 appendix A (JWS; `rfc_jws.toml`, extracted from the RFC text),
//! RFC 6070 and RFC 7914 §11 (PBKDF2), the Cryptopals set 1 exercises
//! (XOR). CyberChef's own pairs are in `testdata/cyberchef/crypto.toml`.

use std::sync::atomic::AtomicBool;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use proptest::prelude::*;
use serde_json::{json, Value};

use super::CATALOG;
use crate::ops::{
    lookup, ArgKind, Args, ArgsError, ByteFormat, OpCx, OpError, OpRegistry, OpSpec, Operation,
    SECRET_MASK,
};
use crate::recipe::{
    op_from_toml_table, Profile, Recipe, RecipeError, RecipeOp, RunFailure, RunLimits, RunStatus,
};

// ---- helpers ---------------------------------------------------------------

fn spec(id: &str) -> &'static OpSpec {
    lookup(id).unwrap_or_else(|| panic!("{id} is registered"))
}

/// Keys, IVs, salts and passphrases are required arguments: they have no
/// default. Where a test here does not name one, it is given explicitly as
/// what the test means by leaving it out: sixteen zero bytes for an AES key
/// or IV, the empty value elsewhere.
fn given(id: &str, args: Value) -> Value {
    let Value::Object(mut map) = args else {
        return args;
    };
    let zeros = matches!(id, "aes-encrypt" | "aes-decrypt");
    for arg in spec(id).args.iter().filter(|a| a.required) {
        map.entry(arg.key).or_insert_with(|| {
            Value::String(if zeros {
                "00".repeat(16)
            } else {
                String::new()
            })
        });
    }
    Value::Object(map)
}

/// [`given`] for a step read from a data file.
fn given_step(mut op: RecipeOp) -> RecipeOp {
    if let Value::Object(args) = given(&op.op.clone(), Value::Object(std::mem::take(&mut op.args)))
    {
        op.args = args;
    }
    op
}

fn build(id: &str, args: Value) -> Box<dyn Operation> {
    let args = given(id, args);
    (spec(id).build)(&args).unwrap_or_else(|e| panic!("{id} builds: {e}"))
}

fn refuse(id: &str, args: Value) -> ArgsError {
    let args = given(id, args);
    match (spec(id).build)(&args) {
        Ok(_) => panic!("{id} must not build from {args}"),
        Err(e) => e,
    }
}

fn run(id: &str, args: Value, input: &[u8]) -> Result<Vec<u8>, OpError> {
    build(id, args).apply(input)
}

fn text(id: &str, args: Value, input: &[u8]) -> String {
    String::from_utf8(run(id, args, input).unwrap_or_else(|e| panic!("{id}: {e}")))
        .expect("text out")
}

fn fails(id: &str, args: Value, input: &[u8]) -> String {
    run(id, args, input).expect_err("must fail").to_string()
}

fn unhex(s: &str) -> Vec<u8> {
    let digits: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).expect("ascii"), 16).expect("hex"))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A run context whose cancel flag is already set.
fn cancelled(flag: &AtomicBool) -> OpCx<'_> {
    OpCx {
        limit: usize::MAX,
        cancel: flag,
        deadline: None,
        memory: crate::ops::NO_MEMORY_BUDGET,
    }
}

fn one(op: &str, args: Value) -> Recipe {
    let mut r = Recipe::new("t");
    r.operations
        .push(RecipeOp::new(op).with_args(given(op, args)));
    r
}

/// Whether a one-step recipe is refused for its cost under `profile`.
fn too_costly(op: &str, args: Value, profile: Profile) -> bool {
    match one(op, args).build(OpRegistry::builtin(), profile) {
        Ok(_) => false,
        Err(e) => {
            assert!(
                matches!(e.first(), RecipeError::TooCostly { what: "work", .. }),
                "{e}"
            );
            true
        }
    }
}

/// Whether a one-step recipe is refused for its kind (key derivation, brute
/// force) under `profile`, whatever its parameters.
fn not_allowed(op: &str, args: Value, profile: Profile) -> bool {
    match one(op, args).build(OpRegistry::builtin(), profile) {
        Ok(_) => false,
        Err(e) => {
            assert!(matches!(e.first(), RecipeError::NotAllowed { .. }), "{e}");
            true
        }
    }
}

const IDS: [&str; 10] = [
    "xor",
    "xor-brute-force",
    "rot13",
    "rot47",
    "aes-encrypt",
    "aes-decrypt",
    "jwt-decode",
    "jwt-verify",
    "jwt-sign",
    "pbkdf2",
];

// ---- the group -------------------------------------------------------------

#[test]
fn the_catalog_lists_the_ten_operations_in_order() {
    let ids: Vec<&str> = CATALOG.iter().map(|s| s.id).collect();
    // The Tier-2 ciphers follow (`classic_catalog_order` at the end).
    assert_eq!(ids.get(..IDS.len()), Some(&IDS[..]));
    for id in IDS {
        assert_eq!(spec(id).group, crate::ops::OpGroup::Crypto);
    }
    // CyberChef's names resolve.
    for (name, id) in [
        ("XOR", "xor"),
        ("XOR Brute Force", "xor-brute-force"),
        ("ROT13", "rot13"),
        ("ROT47", "rot47"),
        ("AES Encrypt", "aes-encrypt"),
        ("AES Decrypt", "aes-decrypt"),
        ("JWT Decode", "jwt-decode"),
        ("JWT Verify", "jwt-verify"),
        ("JWT Sign", "jwt-sign"),
        ("Derive PBKDF2 key", "pbkdf2"),
    ] {
        let def = OpRegistry::builtin().resolve(name).expect(name);
        assert_eq!(def.meta().id, id);
    }
}

#[test]
fn every_operation_builds_from_nothing_and_from_its_defaults() {
    for id in IDS {
        let s = spec(id);
        let empty = build(id, json!({}));
        let defaults = build(id, s.default_args());
        for sample in [&b""[..], b"Hello, World!", b"\xFF\x00\x80 binary"] {
            assert_eq!(empty.apply(sample), defaults.apply(sample), "{id}");
        }
        assert_eq!(s.summarize(&s.default_args()), "", "{id}");
        assert!(s.help.len() <= 60, "{id}");
    }
}

/// What `ops::tests::strict_arguments` checks, for this group, with a value
/// no argument type accepts (that test's `7` is a valid whole number).
#[test]
fn arguments_are_strict() {
    for id in IDS {
        let s = spec(id);
        assert_eq!(
            refuse(id, json!({"flags": "g"})),
            ArgsError::UnknownArgument {
                key: "flags".into()
            }
        );
        assert_eq!(refuse(id, json!([])), ArgsError::NotAnObject);
        assert_eq!(refuse(id, Value::Null), ArgsError::NotAnObject);
        for arg in s.args {
            let e = refuse(id, json!({ arg.key: [] }));
            assert_eq!(e.key(), Some(arg.key), "{id} {}", arg.key);
        }
    }
}

#[test]
fn keys_passphrases_and_jwt_secrets_are_secret_arguments() {
    for (id, key) in [
        ("aes-encrypt", "key"),
        ("aes-decrypt", "key"),
        ("jwt-verify", "key"),
        ("jwt-sign", "key"),
        ("pbkdf2", "passphrase"),
    ] {
        let s = spec(id);
        let secret: Vec<&str> = s.args.iter().filter(|a| a.secret).map(|a| a.key).collect();
        assert_eq!(secret, [key], "{id}");
        // A key of sixteen 0x11 bytes: valid for AES, a secret for the rest.
        let written = "11111111111111111111111111111111";
        let raw = json!({ key: { "hex": written } });
        let args = Args::parse(s.args, &raw).expect("valid");
        assert!(args.has_secret());
        assert!(!format!("{args:?}").contains(written), "{id}");
        assert_eq!(
            args.to_shared_value("fill me in")[key],
            json!({"secret": "fill me in"})
        );
        let summary = s.summarize(&raw);
        assert!(
            summary.contains(SECRET_MASK) && !summary.contains(written),
            "{summary}"
        );
        // The built operation's Debug output carries no key either.
        let built = build(id, raw);
        let debug = format!("{built:?}");
        assert!(
            !debug.contains("1111") && !debug.contains("17, 17"),
            "{debug}"
        );
        // A withheld secret does not build.
        assert_eq!(
            refuse(id, json!({ key: { "secret": "fill me in" } })),
            ArgsError::Missing { key: key.into() }
        );
    }
    // An XOR key is an obfuscation constant, shared with the recipe.
    assert!(spec("xor").args.iter().all(|a| !a.secret));
}

// ---- CyberChef's own pairs -------------------------------------------------

fn cyberchef() -> toml::Table {
    toml::from_str(include_str!("../testdata/cyberchef/crypto.toml")).expect("valid TOML")
}

/// The value of `key` (a one-format byte table) in the first step of the
/// CyberChef case `name`.
fn cyberchef_key(name: &str) -> String {
    let data = cyberchef();
    let case = data["case"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|c| c["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("case {name}"));
    case["steps"][0]["key"]["utf8"]
        .as_str()
        .expect("a utf8 key")
        .to_owned()
}

#[test]
fn cyberchef_crypto_test_pairs_give_the_same_output() {
    let data = cyberchef();
    let cases = data["case"].as_array().expect("cases");
    // Every ROT13, ROT47, AES and JWT case upstream has, then (TX-T12) every
    // DES, Triple DES, Blowfish, Affine, A1Z26, Atbash, Vigenère, Rail Fence
    // and Bacon case.
    assert_eq!(cases.len(), 102 + 46 + 73);
    let mut different = 0;
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let mut r = Recipe::new("case");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            r.operations.push(given_step(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            ));
        }
        let built = r.build(OpRegistry::builtin(), Profile::Workbench);
        if let Some(refusal) = case.get("build_error") {
            // A deliberate difference: hexe refuses what CyberChef accepts,
            // or refuses the same thing earlier.
            assert!(case.get("why").is_some(), "{name}: say why");
            assert_eq!(
                built.expect_err(name).to_string(),
                refusal.as_str().expect("text"),
                "{name}"
            );
            different += 1;
            continue;
        }
        let out = built.unwrap_or_else(|e| panic!("{name}: {e}")).run(
            case["input"].as_str().expect("input").as_bytes(),
            &RunLimits::default(),
        );
        if let Some(refusal) = case.get("run_error") {
            assert!(case.get("why").is_some(), "{name}: say why");
            assert_eq!(
                RunFailure(out.status).to_string(),
                refusal.as_str().expect("text"),
                "{name}"
            );
            different += 1;
            continue;
        }
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        assert_eq!(
            String::from_utf8_lossy(&out.output),
            case["expected"].as_str().expect("expected"),
            "{name}"
        );
    }
    // 16 CFB/OFB cases, 2 without a key, 2 GCM with an empty IV, 4 ECDSA
    // signatures, a weak RSA key, an input too short for its IV.
    // TX-T12: 16 CFB/OFB cases, 4 without a key; 14 classical refusals
    // (bad a/b, rails, offset, keys; too few characters; a number past 26).
    assert_eq!(different, 26 + 20 + 14);
}

// ---- xor ---------------------------------------------------------------------

/// Cryptopals set 1, challenge 2 (fixed XOR) and challenge 5 (repeating-key
/// XOR), <https://cryptopals.com/sets/1>.
#[test]
fn xor_cryptopals_set_1() {
    let out = run(
        "xor",
        json!({"key": "686974207468652062756c6c277320657965"}),
        &unhex("1c0111001f010100061a024b53535009181c"),
    )
    .expect("xors");
    assert_eq!(hex(&out), "746865206b696420646f6e277420706c6179");

    let plain = b"Burning 'em, if you ain't quick and nimble\nI go crazy when I hear a cymbal";
    let out = run("xor", json!({"key": {"utf8": "ICE"}}), plain).expect("xors");
    assert_eq!(
        hex(&out),
        "0b3637272a2b2e63622c2e69692a23693a2a3c6324202d623d63343c2a26226324272765272a282b2f20\
         430a652e2c652a3124333a653e2b2027630c692b20283165286326302e27282f"
    );
}

/// The schemes and the null-preserving rule, worked by hand from CyberChef's
/// description of them (upstream has no test pairs for XOR).
#[test]
fn xor_schemes_match_cyberchefs_description() {
    let x = |args: Value, input: &[u8]| hex(&run("xor", args, input).expect("xors"));
    let input = [1u8, 2, 3, 4];
    assert_eq!(x(json!({"key": "ff"}), &input), "fefdfcfb");
    // The key byte becomes the input byte it was used on: ff, 01, 02, 03.
    assert_eq!(
        x(json!({"key": "ff", "scheme": "input_differential"}), &input),
        "fe030107"
    );
    // The key byte becomes the output byte it produced: ff, fe, fc, ff.
    assert_eq!(
        x(
            json!({"key": "ff", "scheme": "output_differential"}),
            &input
        ),
        "fefcfffb"
    );
    // Each byte with the next input byte, the last with zero; the key is unused.
    assert_eq!(
        x(json!({"key": "ff", "scheme": "cascade"}), &input),
        "03010704"
    );
    // A differential key of two bytes keeps two independent chains.
    assert_eq!(
        x(
            json!({"key": "ff00", "scheme": "input_differential"}),
            &input
        ),
        "fe020206"
    );
    // Null preserving: zero and a byte equal to its key byte stay.
    assert_eq!(
        x(
            json!({"key": {"utf8": "A"}, "null_preserving": true}),
            b"A\0B"
        ),
        "410003"
    );
    assert_eq!(x(json!({"key": {"utf8": "A"}}), b"A\0B"), "004103");
    // A kept byte does not update a differential key: 41 stays for `B`.
    assert_eq!(
        x(
            json!({"key": "41", "scheme": "input_differential", "null_preserving": true}),
            b"\0B"
        ),
        "0003"
    );
    // An empty key changes nothing; other key formats read the same bytes.
    assert_eq!(x(json!({}), b"\xFFab"), "ff6162");
    assert_eq!(
        x(json!({"key": {"decimal": "255"}}), &input),
        x(json!({"key": {"base64": "/w=="}}), &input)
    );
}

#[test]
fn xor_respects_the_cap_and_cancellation() {
    let op = build("xor", json!({"key": "aa"}));
    assert_eq!(op.apply_within(&[0; 10], 10).expect("fits").len(), 10);
    assert_eq!(
        op.apply_within(&[0; 10], 9),
        Err(OpError::OutputTooLarge { limit: 9 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    assert_eq!(
        refuse("xor", json!({"key": "abc"})).to_string(),
        "key: hex: odd number of digits"
    );
}

// ---- xor-brute-force ---------------------------------------------------------

/// Cryptopals set 1, challenge 3 (single-byte XOR cipher),
/// <https://cryptopals.com/sets/1/challenges/3>: the key is 0x58.
#[test]
fn xor_brute_force_cryptopals_single_byte() {
    let input = unhex("1b37373331363f78151b7f2b783431333d78397828372d363c78373e783a393b3736");
    // Most results are not text: the output is bytes.
    let all = run("xor-brute-force", json!({}), &input).expect("runs");
    let lines: Vec<&[u8]> = all.split(|b| *b == b'\n').collect();
    assert_eq!(lines.len(), 255, "every key but 00");
    assert!(all.starts_with(b"Key = 01: "));
    assert_eq!(
        lines[0x58 - 1],
        b"Key = 58: Cooking MC's like a pound of bacon"
    );

    // The crib ignores ASCII case, so key 78 (58 with the case bit) stays too.
    let found = run("xor-brute-force", json!({"crib": "BACON"}), &input).expect("runs");
    let lines: Vec<&[u8]> = found.split(|b| *b == b'\n').collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], b"Key = 58: Cooking MC's like a pound of bacon");
    assert!(lines[1].starts_with(b"Key = 78: cOOKING\0mc"));
}

/// The options, from CyberChef's description of them (upstream has no test
/// pairs for XOR Brute Force).
#[test]
fn xor_brute_force_options() {
    let secret: Vec<u8> = b"hello"
        .iter()
        .zip([0x12, 0x34].iter().cycle())
        .map(|(a, k)| a ^ k)
        .collect();
    let two = text(
        "xor-brute-force",
        json!({"key_length": 2, "crib": "hello"}),
        &secret,
    );
    // The key itself and the three that differ from it in the case bit.
    assert_eq!(two.lines().count(), 4);
    assert!(two.lines().any(|l| l == "Key = 1234: hello"), "{two}");

    let hexed = text("xor-brute-force", json!({"output_hex": true}), b"hello");
    assert_eq!(hexed.lines().next(), Some("Key = 01: 69 64 6d 6d 6e"));
    let bare = run(
        "xor-brute-force",
        json!({"print_key": false, "sample_length": 2, "sample_offset": 3}),
        b"hello",
    )
    .expect("runs");
    assert!(bare.starts_with(b"mn\n"));
    assert_eq!(bare.split(|b| *b == b'\n').count(), 255);
    // A line feed in a result is written `\n`, so a result is one line.
    let escaped = run(
        "xor-brute-force",
        json!({"crib": {"escaped": "\\n"}}),
        b"\x0b",
    )
    .expect("runs");
    assert_eq!(escaped, b"Key = 01: \\n");
    // Past the end of the input the sample is empty: one bare line per key.
    let empty = text("xor-brute-force", json!({"sample_offset": 99}), b"hello");
    assert_eq!(empty.lines().count(), 255);
    assert_eq!(empty.lines().next(), Some("Key = 01: "));
    // The schemes are XOR's.
    let diff = text(
        "xor-brute-force",
        json!({"scheme": "input_differential", "output_hex": true, "print_key": false}),
        &[1, 2, 3],
    );
    // Key 01: 01^01, then 02^01, then 03^02.
    assert_eq!(diff.lines().next(), Some("00 03 01"));
}

#[test]
fn xor_brute_force_declares_its_cost_and_is_refused_over_budget() {
    // 256^key_length × sample_length / 64 (+1 for the input).
    assert_eq!(
        build("xor-brute-force", json!({})).cost(0).work,
        256 * 100 / 64 + 1
    );
    let two = |sample: i64| json!({"key_length": 2, "sample_length": sample});
    assert_eq!(
        build("xor-brute-force", two(4096)).cost(0).work,
        (1 << 22) + 1
    );
    // Per payload and in a sample: refused outright, at its smallest too.
    for profile in [Profile::Payload, Profile::Sample] {
        assert!(not_allowed("xor-brute-force", two(4096), profile));
        assert!(not_allowed(
            "xor-brute-force",
            json!({"key_length": 1, "sample_length": 1}),
            profile
        ));
    }
    // The workbench: 2^28.
    assert!(too_costly(
        "xor-brute-force",
        two(262_144),
        Profile::Workbench
    ));
    assert!(!too_costly(
        "xor-brute-force",
        two(262_143),
        Profile::Workbench
    ));
    // The absolute caps.
    assert_eq!(
        refuse("xor-brute-force", json!({"key_length": 3})).key(),
        Some("key_length")
    );
    assert_eq!(
        refuse("xor-brute-force", json!({"key_length": 0})).key(),
        Some("key_length")
    );
    assert!((spec("xor-brute-force").build)(&json!({"sample_length": 1 << 20})).is_ok());
    assert_eq!(
        refuse("xor-brute-force", json!({"sample_length": (1 << 20) + 1})).key(),
        Some("sample_length")
    );
    // The output cap and cancellation.
    let op = build("xor-brute-force", json!({}));
    assert_eq!(
        op.apply_within(b"hello", 100),
        Err(OpError::OutputTooLarge { limit: 100 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(
        build("xor-brute-force", two(1024)).run(&[7; 2048], &cancelled(&flag)),
        Err(OpError::Cancelled)
    );
}

// ---- rot13 / rot47 -----------------------------------------------------------

/// The example of <https://en.wikipedia.org/wiki/ROT13>; CyberChef's own
/// pairs (every option) are in the case file.
#[test]
fn rot13_known_answer_and_bytes() {
    assert_eq!(
        text("rot13", json!({}), b"Why did the chicken cross the road?"),
        "Jul qvq gur puvpxra pebff gur ebnq?"
    );
    assert_eq!(
        text("rot13", json!({}), b"Gb trg gb gur bgure fvqr!"),
        "To get to the other side!"
    );
    // Non-ASCII and invalid UTF-8 pass through.
    assert_eq!(
        run("rot13", json!({}), "é\u{212A}a\u{FF}".as_bytes()).expect("runs"),
        "é\u{212A}n\u{FF}".as_bytes()
    );
    assert_eq!(
        run("rot13", json!({}), b"a\xFFb\xC3").expect("runs"),
        b"n\xFFo\xC3"
    );
    // Any amount is reduced: -1 is 25, and digits go by the amount modulo 10.
    assert_eq!(text("rot13", json!({"amount": -1}), b"abc"), "zab");
    assert_eq!(
        text(
            "rot13",
            json!({"amount": -1, "rotate_numbers": true}),
            b"a0"
        ),
        "z9"
    );
    assert_eq!(
        refuse("rot13", json!({"amount": 1.5})).key(),
        Some("amount")
    );
    let op = build("rot13", json!({}));
    assert_eq!(
        op.apply_within(b"abcd", 3),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

/// The example of <https://en.wikipedia.org/wiki/ROT13#Variants> (ROT47);
/// CyberChef's own pairs are in the case file.
#[test]
fn rot47_known_answer_and_bytes() {
    assert_eq!(
        text(
            "rot47",
            json!({}),
            b"The Quick Brown Fox Jumps Over The Lazy Dog."
        ),
        "%96 \"F:4< qC@H? u@I yF>AD ~G6C %96 {2KJ s@8]"
    );
    // Space, control bytes and bytes above 0x7E stay.
    assert_eq!(
        run("rot47", json!({}), b" \n\x7F\xFF!~").expect("runs"),
        b" \n\x7F\xFFPO"
    );
    assert_eq!(text("rot47", json!({"amount": -47}), b"%96"), "The");
    let op = build("rot47", json!({}));
    assert_eq!(
        op.apply_within(b"abcd", 3),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- aes -----------------------------------------------------------------------

/// NIST SP 800-38A appendix F: the four plaintext blocks every example uses.
const SP800_38A_PLAIN: &str = "6bc1bee22e409f96e93d7e117393172a ae2d8a571e03ac9c9eb76fac45af8e51 \
                               30c81c46a35ce411e5fbc1191a0a52ef f69f2445df4f9b17ad2b417be66c3710";
const KEY_128: &str = "2b7e151628aed2a6abf7158809cf4f3c";
const KEY_192: &str = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
const KEY_256: &str = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";

/// Encrypts the SP 800-38A plaintext, checks the ciphertext, and decrypts it.
fn sp800_38a(mode: &str, key: &str, iv: &str, cipher: &str) {
    let cipher: String = cipher.split_whitespace().collect();
    let enc = json!({"key": key, "iv": iv, "mode": mode, "input": "hex", "output": "hex"});
    assert_eq!(
        text("aes-encrypt", enc, SP800_38A_PLAIN.as_bytes()),
        cipher,
        "{mode} {} bits",
        key.len() * 4
    );
    let dec = json!({"key": key, "iv": iv, "mode": mode, "input": "hex", "output": "hex"});
    assert_eq!(
        text("aes-decrypt", dec, cipher.as_bytes()),
        SP800_38A_PLAIN.split_whitespace().collect::<String>()
    );
}

/// NIST SP 800-38A F.1.1, F.1.5 (ECB), F.2.1, F.2.3, F.2.5 (CBC), F.5.1,
/// F.5.5 (CTR). The examples have no padding.
#[test]
fn aes_nist_sp800_38a() {
    let iv = "000102030405060708090a0b0c0d0e0f";
    let counter = "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
    sp800_38a(
        "ecb_no_padding",
        KEY_128,
        iv,
        "3ad77bb40d7a3660a89ecaf32466ef97 f5d3d58503b9699de785895a96fdbaaf \
         43b1cd7f598ece23881b00e3ed030688 7b0c785e27e8ad3f8223207104725dd4",
    );
    sp800_38a(
        "ecb_no_padding",
        KEY_256,
        iv,
        "f3eed1bdb5d2a03c064b5a7e3db181f8 591ccb10d410ed26dc5ba74a31362870 \
         b6ed21b99ca6f4f9f153e7b1beafed1d 23304b7a39f9f3ff067d8d8f9e24ecc7",
    );
    sp800_38a(
        "cbc_no_padding",
        KEY_128,
        iv,
        "7649abac8119b246cee98e9b12e9197d 5086cb9b507219ee95db113a917678b2 \
         73bed6b8e3c1743b7116e69e22229516 3ff1caa1681fac09120eca307586e1a7",
    );
    sp800_38a(
        "cbc_no_padding",
        KEY_192,
        iv,
        "4f021db243bc633d7178183a9fa071e8 b4d9ada9ad7dedf4e5e738763f69145a \
         571b242012fb7ae07fa9baac3df102e0 08b0e27988598881d920a9e64f5615cd",
    );
    sp800_38a(
        "cbc_no_padding",
        KEY_256,
        iv,
        "f58c4c04d6e5f1ba779eabfb5f7bfbd6 9cfc4e967edb808d679f777bc6702c7d \
         39f23369a9d9bacfa530e26304231461 b2eb05e2c39be9fcda6c19078c6a9d1b",
    );
    sp800_38a(
        "ctr",
        KEY_128,
        counter,
        "874d6191b620e3261bef6864990db6ce 9806f66b7970fdff8617187bb9fffdff \
         5ae4df3edbd5d35e5b4f09020db03eab 1e031dda2fbe03d1792170a0f3009cee",
    );
    sp800_38a(
        "ctr",
        KEY_256,
        counter,
        "601ec313775789a5b7a7f504bbf3d228 f443e3ca4d62b59aca84e990cacaf5c5 \
         2b0930daa23de94ce87017ba2d84988d dfc9c58db67aada613c2dd08457941a6",
    );
}

/// One GCM test case: encrypt gives `cipher || tag`, and decrypting that, or
/// the ciphertext with the tag as an argument, gives the plaintext back.
fn gcm_case(key: &str, iv: &str, plain: &str, aad: &str, cipher: &str, tag: &str) {
    let common =
        json!({"key": key, "iv": iv, "mode": "gcm", "aad": aad, "input": "hex", "output": "hex"});
    assert_eq!(
        text("aes-encrypt", common.clone(), plain.as_bytes()),
        format!("{cipher}{tag}")
    );
    assert_eq!(
        text(
            "aes-decrypt",
            common.clone(),
            format!("{cipher}{tag}").as_bytes()
        ),
        plain
    );
    let mut with_tag = common;
    with_tag["tag"] = json!(tag);
    assert_eq!(text("aes-decrypt", with_tag, cipher.as_bytes()), plain);
}

/// The GCM specification (McGrew & Viega), appendix B: test cases 1 to 4
/// (AES-128), 7 and 8 (AES-192), 13 and 14 (AES-256).
#[test]
fn aes_gcm_specification_test_cases() {
    let zero_iv = "000000000000000000000000";
    let zero_block = "00000000000000000000000000000000";
    let k128 = zero_block;
    gcm_case(
        k128,
        zero_iv,
        "",
        "",
        "",
        "58e2fccefa7e3061367f1d57a4e7455a",
    );
    gcm_case(
        k128,
        zero_iv,
        zero_block,
        "",
        "0388dace60b6a392f328c2b971b2fe78",
        "ab6e47d42cec13bdf53a67b21257bddf",
    );
    let key = "feffe9928665731c6d6a8f9467308308";
    let iv = "cafebabefacedbaddecaf888";
    let plain = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72\
                 1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255";
    let cipher = "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e\
                  21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091473f5985";
    gcm_case(
        key,
        iv,
        plain,
        "",
        cipher,
        "4d5c2af327cd64a62cf35abd2ba6fab4",
    );
    // Test case 4: the first 60 bytes, with additional data.
    gcm_case(
        key,
        iv,
        &plain[..120],
        "feedfacedeadbeeffeedfacedeadbeefabaddad2",
        &cipher[..120],
        "5bc94fbc3221a5db94fae95ae7121a47",
    );
    let k192 = "000000000000000000000000000000000000000000000000";
    gcm_case(
        k192,
        zero_iv,
        "",
        "",
        "",
        "cd33b28ac773f74ba00ed1f312572435",
    );
    gcm_case(
        k192,
        zero_iv,
        zero_block,
        "",
        "98e7247c07f0fe411c267e4384b0f600",
        "2ff58d80033927ab8ef4d4587514f0fb",
    );
    let k256 = "0000000000000000000000000000000000000000000000000000000000000000";
    gcm_case(
        k256,
        zero_iv,
        "",
        "",
        "",
        "530f8afbc74536b9a963b4f1c4cb738b",
    );
    gcm_case(
        k256,
        zero_iv,
        zero_block,
        "",
        "cea7403d4d606b6e074ec5d3baf39d18",
        "d0d1c8a799996bf0265b98b5d48ab919",
    );
}

#[test]
fn aes_pkcs7_padding_rules() {
    let args = |mode: &str| json!({"key": KEY_128, "mode": mode});
    // An empty input is one block of padding; a whole block gains another.
    assert_eq!(text("aes-encrypt", args("cbc"), b"").len(), 32);
    assert_eq!(text("aes-encrypt", args("cbc"), &[0x41; 16]).len(), 64);
    assert_eq!(text("aes-encrypt", args("ecb"), &[0x41; 15]).len(), 32);
    for mode in ["cbc", "ecb"] {
        for len in [0usize, 1, 15, 16, 17, 31, 32] {
            let plain = vec![0x5A; len];
            let cipher = text("aes-encrypt", args(mode), &plain);
            assert_eq!(cipher.len(), (len / 16 + 1) * 32, "{mode} {len}");
            assert_eq!(
                run("aes-decrypt", args(mode), cipher.as_bytes()).expect("decrypts"),
                plain
            );
        }
    }
    // Without padding the length must fit, on both sides.
    assert_eq!(
        fails("aes-encrypt", args("cbc_no_padding"), &[0x41; 17]),
        "without padding the input must be a multiple of 16 bytes; \
         the last block is short at byte 16"
    );
    assert_eq!(
        fails(
            "aes-decrypt",
            args("cbc"),
            b"00112233445566778899aabbccddeeff00"
        ),
        "the ciphertext is not a multiple of 16 bytes; the last block is short at byte 16"
    );
    // No-padding decryption keeps the padding bytes.
    let cipher = text("aes-encrypt", args("ecb"), b"abc");
    let kept = run("aes-decrypt", args("ecb_no_padding"), cipher.as_bytes()).expect("decrypts");
    assert_eq!(kept, [&b"abc"[..], &[13; 13]].concat());
}

#[test]
fn aes_decrypt_failures_say_the_same_thing_and_never_the_key() {
    const UNABLE: &str = "unable to decrypt the input with these parameters";
    let cipher = text("aes-encrypt", json!({"key": KEY_128}), b"attack at dawn");
    // A wrong key (bad padding), a broken block, an empty ciphertext.
    let other = "000102030405060708090a0b0c0d0e0f";
    for (key, input) in [
        (other, cipher.as_str()),
        (KEY_128, "00000000000000000000000000000000"),
        (KEY_128, ""),
    ] {
        let e = run("aes-decrypt", json!({"key": key}), input.as_bytes()).expect_err("fails");
        assert_eq!(e, OpError::Refused(UNABLE.into()));
        assert!(!e.to_string().contains(key));
    }
    // GCM: a changed tag, ciphertext, additional data, IV or key.
    let gcm = |extra: Value| {
        let mut args =
            json!({"key": KEY_128, "iv": "cafebabefacedbaddecaf888", "mode": "gcm", "aad": "feed"});
        for (k, v) in extra.as_object().expect("object") {
            args[k] = v.clone();
        }
        args
    };
    let sealed = text("aes-encrypt", gcm(json!({})), b"attack at dawn");
    assert_eq!(
        text("aes-decrypt", gcm(json!({})), sealed.as_bytes()),
        "attack at dawn"
    );
    let mut flipped = sealed.clone().into_bytes();
    flipped[0] = if flipped[0] == b'0' { b'1' } else { b'0' };
    let last = flipped.len() - 1;
    let mut bad_tag = sealed.clone().into_bytes();
    bad_tag[last] = if bad_tag[last] == b'0' { b'1' } else { b'0' };
    for (args, input) in [
        (gcm(json!({})), flipped.as_slice()),
        (gcm(json!({})), bad_tag.as_slice()),
        (gcm(json!({"aad": "fee0"})), sealed.as_bytes()),
        (
            gcm(json!({"iv": "cafebabefacedbaddecaf889"})),
            sealed.as_bytes(),
        ),
        (gcm(json!({"key": other})), sealed.as_bytes()),
        (
            gcm(json!({"tag": "00000000000000000000000000000000"})),
            sealed.as_bytes(),
        ),
    ] {
        assert_eq!(
            run("aes-decrypt", args, input),
            Err(OpError::Refused(UNABLE.into()))
        );
    }
    // Too short for a tag.
    assert_eq!(
        fails("aes-decrypt", gcm(json!({})), b"0011"),
        "the input is too short to contain a tag of 16 bytes; it ends at byte 2"
    );
}

#[test]
fn aes_wrong_key_and_iv_lengths_are_argument_errors() {
    for id in ["aes-encrypt", "aes-decrypt"] {
        for (key, bytes) in [
            ("", 0),
            ("00112233445566778899aabbccddee", 15),
            ("0011223344556677889900112233445566", 17),
        ] {
            let e = refuse(id, json!({"key": key}));
            assert_eq!(e.key(), Some("key"));
            assert_eq!(
                e.to_string(),
                format!(
                    "key: invalid key length: {bytes} bytes (16 bytes = AES-128, \
                     24 bytes = AES-192, 32 bytes = AES-256)"
                )
            );
            assert!(key.is_empty() || !e.to_string().contains(key));
        }
        for key in [KEY_128, KEY_192, KEY_256] {
            assert!((spec(id).build)(&given(id, json!({"key": key}))).is_ok());
        }
        // An empty IV is refused, and the message says how to supply one.
        assert_eq!(
            refuse(id, json!({"iv": ""})).to_string(),
            "iv: CBC needs a 16 byte IV; none is drawn at random: enter one as hex, \
             e.g. 32 hex digits for 16 bytes"
        );
        assert_eq!(
            refuse(id, json!({"iv": "", "mode": "gcm"})).to_string(),
            "iv: GCM needs a 12 or 16 byte IV; none is drawn at random: enter one as hex, \
             e.g. 32 hex digits for 16 bytes"
        );
        assert_eq!(
            refuse(id, json!({"iv": "0011", "mode": "ctr"})).to_string(),
            "iv: CTR needs a 16 byte IV; 2 bytes given"
        );
        // ECB has no IV.
        assert!((spec(id).build)(&given(id, json!({"iv": "", "mode": "ecb"}))).is_ok());
        assert_eq!(
            refuse(id, json!({"tag_length": 11})).key(),
            Some("tag_length")
        );
        assert_eq!(refuse(id, json!({"mode": "cfb"})).key(), Some("mode"));
    }
    // Decrypt-only: an IV from the input need not be given; a 12-byte one is GCM's.
    assert!((spec("aes-decrypt").build)(&given(
        "aes-decrypt",
        json!({"iv": "", "iv_from_input": "from_start"})
    ))
    .is_ok());
    assert_eq!(
        refuse(
            "aes-decrypt",
            json!({"iv_from_input": "from_end", "iv_length": "12"})
        )
        .to_string(),
        "iv_length: CBC takes a 16 byte IV"
    );
    assert_eq!(
        refuse("aes-decrypt", json!({"mode": "gcm", "tag": "0011"})).to_string(),
        "tag: a GCM tag is 12 to 16 bytes; 2 given"
    );
}

#[test]
fn aes_gcm_tag_lengths_ivs_and_where_the_iv_goes() {
    let base = json!({"key": KEY_256, "iv": "cafebabefacedbaddecaf888", "mode": "gcm"});
    let with = |extra: Value| {
        let mut args = base.clone();
        for (k, v) in extra.as_object().expect("object") {
            args[k] = v.clone();
        }
        args
    };
    let full = text("aes-encrypt", with(json!({})), b"sixteen byte msg");
    for tag_length in 12..=16usize {
        let sealed = text(
            "aes-encrypt",
            with(json!({"tag_length": tag_length})),
            b"sixteen byte msg",
        );
        // A shorter tag is the start of the full one.
        assert_eq!(sealed, full[..32 + tag_length * 2]);
        assert_eq!(
            text(
                "aes-decrypt",
                with(json!({"tag_length": tag_length})),
                sealed.as_bytes()
            ),
            "sixteen byte msg"
        );
        // As an argument its own length counts.
        let (cipher, tag) = sealed.split_at(32);
        assert_eq!(
            text("aes-decrypt", with(json!({"tag": tag})), cipher.as_bytes()),
            "sixteen byte msg"
        );
    }
    // CyberChef's text form of the tag.
    let texted = text(
        "aes-encrypt",
        with(json!({"tag": "text"})),
        b"sixteen byte msg",
    );
    assert_eq!(texted, format!("{}\n\nTag: {}", &full[..32], &full[32..]));
    // The IV before or after; decryption takes it back from there.
    for (include, from) in [("prepend", "from_start"), ("append", "from_end")] {
        let sealed = text(
            "aes-encrypt",
            with(json!({"include_iv": include})),
            b"sixteen byte msg",
        );
        assert_eq!(sealed.len(), full.len() + 24);
        let args = json!({"key": KEY_256, "mode": "gcm", "iv_from_input": from, "iv_length": "12"});
        assert_eq!(
            text("aes-decrypt", args, sealed.as_bytes()),
            "sixteen byte msg"
        );
    }
    // Raw in, raw out.
    let raw = run(
        "aes-encrypt",
        with(json!({"output": "raw"})),
        b"sixteen byte msg",
    )
    .expect("runs");
    assert_eq!(hex(&raw), full);
    assert_eq!(
        run("aes-decrypt", with(json!({"input": "raw"})), &raw).expect("runs"),
        b"sixteen byte msg"
    );
}

/// Hex input is read as CyberChef reads it by default.
/// An empty message round-trips in every mode, with the IV in the output
/// or not (TX-T1R should-fix 4: CTR's 16-byte output of "" with the IV
/// prepended was refused as too short); ECB takes no IV from or into the
/// data (should-fix 5).
#[test]
fn aes_empty_plaintext_round_trips_and_ecb_takes_no_iv() {
    let key = "000102030405060708090a0b0c0d0e0f";
    let iv = "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
    for mode in [
        "cbc",
        "ctr",
        "gcm",
        "ecb",
        "cbc_no_padding",
        "ecb_no_padding",
    ] {
        let places: &[(&str, &str)] = if mode.starts_with("ecb") {
            &[("off", "off")]
        } else {
            &[
                ("off", "off"),
                ("prepend", "from_start"),
                ("append", "from_end"),
            ]
        };
        for (include, from) in places {
            let enc = json!({"key": key, "iv": iv, "mode": mode, "include_iv": include});
            let sealed = run("aes-encrypt", enc, b"").expect("encrypts");
            let dec = json!({"key": key, "iv": iv, "mode": mode, "iv_from_input": from});
            assert_eq!(
                run("aes-decrypt", dec, &sealed),
                Ok(Vec::new()),
                "{mode} {include}"
            );
        }
    }
    for mode in ["ecb", "ecb_no_padding"] {
        // Writing an IV ECB does not use is refused.
        for value in ["prepend", "append"] {
            let e = refuse(
                "aes-encrypt",
                json!({"key": key, "iv": "", "mode": mode, "include_iv": value}),
            );
            assert_eq!(e.key(), Some("include_iv"), "{mode} {value}");
            assert_eq!(
                e.to_string(),
                "include_iv: ECB uses no IV; choose IV not in output"
            );
        }
        // Taking one from the input drops those bytes, as CyberChef does
        // (its own tests decrypt ECB so): it builds, and says so.
        for value in ["from_start", "from_end"] {
            let op = build(
                "aes-decrypt",
                json!({"key": key, "iv": "", "mode": mode, "iv_from_input": value}),
            );
            assert_eq!(
                op.warning(),
                Some("ECB uses no IV: the IV bytes taken from the input are dropped")
            );
        }
        let plain = build("aes-decrypt", json!({"key": key, "iv": "", "mode": mode}));
        assert_eq!(plain.warning(), None);
    }
    // One byte short of the IV is still too short.
    let dec = json!({"key": key, "iv": "", "mode": "ctr", "iv_from_input": "from_start"});
    assert!(fails("aes-decrypt", dec, &[0; 15]).contains("too short to contain an IV"));
}

#[test]
fn aes_reads_hex_input_leniently() {
    let args = json!({"key": KEY_128, "mode": "ctr", "input": "hex", "output": "hex"});
    let tight = text("aes-encrypt", args.clone(), b"414243");
    let spellings: [&[u8]; 4] = [
        b"41 42 43",
        b"0x41,0x42,0x43",
        b"41:42:43\n",
        b"41\xFF42 43",
    ];
    for spelled in spellings {
        assert_eq!(
            text("aes-encrypt", args.clone(), spelled),
            tight,
            "{spelled:?}"
        );
    }
    // A lone digit is a byte of its own: `4 1` is 04 01.
    assert_eq!(
        text("aes-encrypt", args.clone(), b"4 1"),
        text("aes-encrypt", args, b"0401")
    );
}

#[test]
fn aes_respects_the_cap_the_cost_and_cancellation() {
    let enc = build("aes-encrypt", json!({"key": KEY_128, "output": "raw"}));
    // 32 bytes pad to 48.
    assert_eq!(enc.apply_within(&[0; 32], 48).expect("fits").len(), 48);
    assert_eq!(
        enc.apply_within(&[0; 32], 47),
        Err(OpError::OutputTooLarge { limit: 47 })
    );
    let hexed = build("aes-encrypt", json!({"key": KEY_128}));
    assert_eq!(hexed.apply_within(&[0; 32], 96).expect("fits").len(), 96);
    assert_eq!(
        hexed.apply_within(&[0; 32], 95),
        Err(OpError::OutputTooLarge { limit: 95 })
    );
    let dec = build(
        "aes-decrypt",
        json!({"key": KEY_128, "mode": "ctr", "input": "raw"}),
    );
    assert_eq!(
        dec.apply_within(&[0; 32], 31),
        Err(OpError::OutputTooLarge { limit: 31 })
    );
    assert_eq!(dec.apply_within(&[0; 32], 32).expect("fits").len(), 32);
    // The cost grows with the input and holds a working copy.
    assert!(enc.cost(1 << 20).work > enc.cost(1 << 10).work);
    assert!(enc.cost(1 << 20).memory >= 1 << 20);
    let flag = AtomicBool::new(true);
    assert_eq!(enc.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    assert_eq!(dec.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- jwt -----------------------------------------------------------------------

fn rfc() -> toml::Table {
    toml::from_str(include_str!("rfc_jws.toml")).expect("valid TOML")
}

fn vector(name: &str) -> String {
    rfc()[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name}"))
        .to_owned()
}

/// The payload every RFC 7515 appendix A example signs, indented.
const RFC7515_PAYLOAD: &str =
    "{\n    \"iss\": \"joe\",\n    \"exp\": 1300819380,\n    \"http://example.com/is_root\": true\n}";

/// RFC 7515 appendix A.1 (the token of RFC 7519 §3.1).
#[test]
fn jwt_decode_rfc7515_a1() {
    let token = vector("hs256_jws");
    assert_eq!(
        text("jwt-decode", json!({}), token.as_bytes()),
        RFC7515_PAYLOAD
    );
    assert_eq!(
        text("jwt-decode", json!({"part": "header"}), token.as_bytes()),
        "{\n    \"typ\": \"JWT\",\n    \"alg\": \"HS256\"\n}"
    );
    // The signature octets the RFC lists.
    assert_eq!(
        text("jwt-decode", json!({"part": "signature"}), token.as_bytes()),
        "7418dfb49799e0254ffa607dd8adbbba16d4254d69d6bff05b58055853848d79"
    );
    // Whitespace and a `Bearer ` prefix are ignored; `alg: none` decodes too.
    let bearer = format!("  Bearer {token}\n");
    assert_eq!(
        text("jwt-decode", json!({}), bearer.as_bytes()),
        RFC7515_PAYLOAD
    );
    assert_eq!(
        text("jwt-decode", json!({}), vector("none_jws").as_bytes()),
        RFC7515_PAYLOAD
    );
    // A payload that is not JSON comes out as its bytes (RFC 8037 A.4).
    assert_eq!(
        text("jwt-decode", json!({}), vector("ed25519_jws").as_bytes()),
        "Example of Ed25519 signing"
    );
}

#[test]
fn jwt_decode_refuses_what_is_not_a_token() {
    assert_eq!(
        run("jwt-decode", json!({}), b"ab\xFFcd"),
        Err(OpError::NotUtf8 { offset: 2 })
    );
    assert_eq!(
        fails("jwt-decode", json!({}), b"  a.b"),
        "not a JSON Web Token (expected 3 dot-separated segments, found 2); it starts at byte 2"
    );
    assert!(fails("jwt-decode", json!({}), b"").starts_with("not a JSON Web Token"));
    assert!(fails("jwt-decode", json!({}), b"a.b.c.d.e").contains("JWE"));
    let big = vec![b'a'; 256 * 1024 + 1];
    assert_eq!(
        fails("jwt-decode", json!({}), &big),
        "a token is at most 256 KiB; this input goes on at byte 262144"
    );
    // The cap, also while indenting.
    let token = vector("hs256_jws");
    let op = build("jwt-decode", json!({}));
    let n = RFC7515_PAYLOAD.len();
    assert_eq!(op.apply_within(token.as_bytes(), n).expect("fits").len(), n);
    assert_eq!(
        op.apply_within(token.as_bytes(), n - 1),
        Err(OpError::OutputTooLarge { limit: n - 1 })
    );
    assert!(op.cost(4096).memory >= 4096);
}

/// RFC 7515 A.1 (HS256, the key is the JWK's `k`), A.2 (RS256), A.3 (ES256);
/// RFC 7520 §4.2 (PS384); RFC 8037 A.4 (EdDSA). Keys as the JWKs the RFCs
/// print.
#[test]
fn jwt_verify_rfc_examples() {
    let hs_key: Value = serde_json::from_str(&vector("hs256_jwk")).expect("a JWK");
    let cases = [
        ("hs256", json!({"base64": hs_key["k"]}), "hs256_jws"),
        ("rs256", json!({"utf8": vector("rs256_jwk")}), "rs256_jws"),
        ("es256", json!({"utf8": vector("es256_jwk")}), "es256_jws"),
        ("ps384", json!({"utf8": vector("ps384_jwk")}), "ps384_jws"),
        (
            "eddsa",
            json!({"utf8": vector("ed25519_jwk")}),
            "ed25519_jws",
        ),
    ];
    for (algorithm, key, token) in cases {
        let token = vector(token);
        let args = json!({"key": key, "algorithm": algorithm});
        let out = text("jwt-verify", args.clone(), token.as_bytes());
        assert_eq!(
            out,
            text("jwt-decode", json!({}), token.as_bytes()),
            "{algorithm}"
        );
        // One changed character of the payload, or of the signature.
        let dot = token.find('.').expect("a dot") + 2;
        let mut payload = token.clone().into_bytes();
        payload[dot] = if payload[dot] == b'A' { b'B' } else { b'A' };
        let mut signature = token.clone().into_bytes();
        let last = signature.len() - 2;
        signature[last] = if signature[last] == b'A' { b'B' } else { b'A' };
        for broken in [payload, signature] {
            let e = run("jwt-verify", args.clone(), &broken).expect_err("must not verify");
            assert!(
                e == OpError::Refused("the signature does not verify".into())
                    || matches!(e, OpError::Invalid { .. }),
                "{algorithm}: {e}"
            );
        }
    }
    assert!(text(
        "jwt-verify",
        json!({"key": {"base64": hs_key["k"]}}),
        vector("hs256_jws").as_bytes()
    )
    .contains("\"iss\": \"joe\""));
}

/// `alg: none` is refused whatever algorithm is expected and whatever the
/// key (RFC 7515 A.5 is the unsecured token).
#[test]
fn jwt_verify_never_accepts_alg_none() {
    const UNSIGNED: &str = "the token is unsigned (alg \"none\"): it is never accepted";
    let none = vector("none_jws");
    assert_eq!(fails("jwt-verify", json!({}), none.as_bytes()), UNSIGNED);
    assert_eq!(
        fails(
            "jwt-verify",
            json!({"key": {"utf8": "secret"}}),
            none.as_bytes()
        ),
        UNSIGNED
    );
    assert_eq!(
        fails(
            "jwt-verify",
            json!({"key": {"utf8": vector("rs256_jwk")}, "algorithm": "rs256"}),
            none.as_bytes()
        ),
        UNSIGNED
    );
    // However it is spelled, and with a signature attached.
    for alg in ["None", "NONE", "nOnE"] {
        let header = URL_SAFE_NO_PAD.encode(format!("{{\"alg\":\"{alg}\"}}"));
        let token = format!("{header}.e30.c2ln");
        assert_eq!(fails("jwt-verify", json!({}), token.as_bytes()), UNSIGNED);
    }
    // There is no such choice.
    assert_eq!(
        refuse("jwt-verify", json!({"algorithm": "none"})).key(),
        Some("algorithm")
    );
    // What jwt-sign writes with `none` is refused as well.
    let forged = text(
        "jwt-sign",
        json!({"algorithm": "none"}),
        b"{\"admin\":true}",
    );
    assert!(forged.ends_with('.'));
    assert_eq!(fails("jwt-verify", json!({}), forged.as_bytes()), UNSIGNED);
}

/// Algorithm confusion: a token signed with HMAC under the bytes of an RSA
/// public key must not pass a check that expects RS256 with that key, and
/// the expected algorithm is the argument's, never the header's.
#[test]
fn jwt_verify_takes_the_algorithm_from_the_argument() {
    let public_pem = cyberchef_key("JWT Verify: RS");
    assert!(public_pem.starts_with("-----BEGIN PUBLIC KEY-----"));
    let forged = text(
        "jwt-sign",
        json!({"key": {"utf8": public_pem}, "algorithm": "hs256"}),
        b"{\"admin\":true}",
    );
    assert_eq!(
        fails(
            "jwt-verify",
            json!({"key": {"utf8": public_pem}, "algorithm": "rs256"}),
            forged.as_bytes()
        ),
        "the token's alg is \"HS256\", not the expected RS256"
    );
    // The forged token does verify as what it is: an HS256 token under those bytes.
    assert!(run(
        "jwt-verify",
        json!({"key": {"utf8": public_pem}, "algorithm": "hs256"}),
        forged.as_bytes()
    )
    .is_ok());
    // A real RS256 token is refused where HS256 is expected, and the other
    // way round, whatever the key.
    assert_eq!(
        fails(
            "jwt-verify",
            json!({"key": {"utf8": "k"}}),
            vector("rs256_jws").as_bytes()
        ),
        "the token's alg is \"RS256\", not the expected HS256"
    );
    assert_eq!(
        fails(
            "jwt-verify",
            json!({"key": {"utf8": "k"}, "algorithm": "hs384"}),
            vector("hs256_jws").as_bytes()
        ),
        "the token's alg is \"HS256\", not the expected HS384"
    );
    // A header without alg, and one with a long hostile alg (cut and escaped).
    let no_alg = format!("{}.e30.c2ln", URL_SAFE_NO_PAD.encode("{\"typ\":\"JWT\"}"));
    assert_eq!(
        fails("jwt-verify", json!({}), no_alg.as_bytes()),
        "the token's header has no alg; HS256 is expected"
    );
    let long = format!(
        "{}.e30.c2ln",
        URL_SAFE_NO_PAD.encode(format!("{{\"alg\":\"{}\\n\"}}", "x".repeat(100)))
    );
    let said = fails("jwt-verify", json!({}), long.as_bytes());
    assert!(said.len() < 100 && !said.contains('\n'), "{said}");
}

#[test]
fn jwt_verify_checks_time_claims_only_against_now() {
    let hs_key: Value = serde_json::from_str(&vector("hs256_jwk")).expect("a JWK");
    let token = vector("hs256_jws");
    let at = |now: i64| {
        run(
            "jwt-verify",
            json!({"key": {"base64": hs_key["k"]}, "now": now}),
            token.as_bytes(),
        )
    };
    // exp is 1300819380 (2011): not checked without `now`.
    assert!(at(0).is_ok());
    assert!(at(1_300_819_379).is_ok());
    assert_eq!(
        at(1_300_819_380),
        Err(OpError::Refused(
            "the signature verifies but the token expired (exp 1300819380, now 1300819380)".into()
        ))
    );
    let early = text("jwt-sign", json!({"key": {"utf8": "k"}}), b"{\"nbf\":2000}");
    let check = |now: i64| {
        run(
            "jwt-verify",
            json!({"key": {"utf8": "k"}, "now": now}),
            early.as_bytes(),
        )
    };
    assert!(check(2000).is_ok());
    assert_eq!(
        check(1999),
        Err(OpError::Refused(
            "the signature verifies but the token is not valid yet (nbf 2000, now 1999)".into()
        ))
    );
    assert_eq!(refuse("jwt-verify", json!({"now": -1})).key(), Some("now"));
}

/// CyberChef's HS256 test token ("JWT Verify: HS"), and what a lenient
/// base64 decoder would also take: each variant is refused before the
/// signature is looked at (TX-T1R must-fix 1).
#[test]
fn jwt_verify_takes_only_canonical_base64url_segments() {
    let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJTdHJpbmciOiJTb21lU3RyaW5nIiwiTnVtYmVyIjo0MiwiaWF0IjoxfQ.0ha6-j4FwvEIKPVZ-hf3S_R9Hy_UtXzq4dnedXcUrXk";
    let args = json!({"key": {"utf8": "secret_cat"}});
    assert!(run("jwt-verify", args.clone(), token.as_bytes()).is_ok());
    let (input, sig) = token.rsplit_once('.').expect("three segments");
    let (header, payload) = input.split_once('.').expect("three segments");
    let last = sig.len() - 1;
    assert_eq!(&sig[last..], "k");
    let variants = [
        (format!("{token}=="), "signature"),
        (
            format!("{input}.{}", sig.replace('-', "+").replace('_', "/")),
            "signature",
        ),
        (format!("{input}. {sig}"), "signature"),
        // k and l differ only in the two unused low bits of the last
        // character: the same bytes to a lenient decoder.
        (format!("{input}.{}l", &sig[..last]), "signature"),
        (format!("{header}. {payload}.{sig}"), "payload"),
        (format!("{header}=.{payload}.{sig}"), "header"),
    ];
    for (variant, segment) in variants {
        assert_eq!(
            fails("jwt-verify", args.clone(), variant.as_bytes()),
            format!(
                "the token's {segment} is not canonical base64url \
                 (no padding, no + or /, no whitespace)"
            ),
            "{variant}"
        );
    }
    // jwt-decode keeps reading leniently: it judges nothing.
    assert!(run("jwt-decode", json!({}), format!("{token}==").as_bytes()).is_ok());
    // Whitespace around the token and a Bearer prefix are still fine.
    assert!(run("jwt-verify", args, format!(" Bearer {token}\n").as_bytes()).is_ok());
}

/// `ring` verifies RS384 and PS256/384/512 only with keys of 2048 bits or
/// more, RS256 and RS512 from 1024: a smaller key is refused at build, not
/// reported later as a signature that does not verify (TX-T1R must-fix 2).
#[test]
fn jwt_verify_refuses_an_rsa_key_too_small_for_the_algorithm_at_build() {
    let jwk = |bytes: usize| {
        let mut n = vec![0xC5u8; bytes];
        n[bytes - 1] = 0x01;
        let key = json!({"kty": "RSA", "n": URL_SAFE_NO_PAD.encode(&n), "e": "AQAB"});
        json!({ "utf8": key.to_string() })
    };
    for (algorithm, min) in [
        ("rs256", 1024),
        ("rs384", 2048),
        ("rs512", 1024),
        ("ps256", 2048),
        ("ps384", 2048),
        ("ps512", 2048),
    ] {
        let at = |bits: usize| {
            (spec("jwt-verify").build)(&json!({"key": jwk(bits / 8), "algorithm": algorithm}))
        };
        assert!(at(min).is_ok(), "{algorithm} at {min} bits");
        let e = at(min - 8).expect_err("too small");
        assert_eq!(
            e.to_string(),
            format!(
                "key: {} takes an RSA key of at least {min} bits; this one has {}",
                algorithm.to_uppercase(),
                min - 8
            )
        );
        assert_eq!(at(1024).is_ok(), min == 1024, "{algorithm} at 1024 bits");
    }
}

/// With `now` set, an `exp` or `nbf` that is not a number cannot be
/// checked, so the token is refused (TX-T1R should-fix 3).
#[test]
fn jwt_verify_refuses_a_non_numeric_time_claim_when_checking_time() {
    for claim in [
        "{\"exp\":\"1\"}",
        "{\"nbf\":\"1\"}",
        "{\"exp\":null}",
        "{\"nbf\":[1]}",
    ] {
        let token = text("jwt-sign", json!({"key": {"utf8": "k"}}), claim.as_bytes());
        let name = if claim.contains("exp") { "exp" } else { "nbf" };
        assert_eq!(
            fails(
                "jwt-verify",
                json!({"key": {"utf8": "k"}, "now": 5}),
                token.as_bytes()
            ),
            format!(
                "the signature verifies but `{name}` is not a number of seconds, \
                 so it cannot be checked against now"
            ),
            "{claim}"
        );
        // Without `now` the time claims are not looked at.
        assert!(run(
            "jwt-verify",
            json!({"key": {"utf8": "k"}}),
            token.as_bytes()
        )
        .is_ok());
    }
}

/// Tokens made with `ring` directly for the algorithms no RFC example
/// covers and `jwt-sign` does not write (PS256, PS512, ES384), and with
/// `jwt-sign` for RS384 and RS512: these check the wiring of each algorithm
/// to its parameters, not the primitive.
#[test]
fn jwt_verify_every_algorithm_round_trips() {
    use ring::rand::SystemRandom;
    use ring::signature::{self, EcdsaKeyPair, KeyPair, RsaKeyPair};

    let rng = SystemRandom::new();
    let jwk = vector("rs256_jwk");
    let parsed: Value = serde_json::from_str(&jwk).expect("a JWK");
    let number = |m: &str| {
        URL_SAFE_NO_PAD
            .decode(parsed[m].as_str().expect("a member"))
            .expect("base64url")
    };
    let pair = RsaKeyPair::from_components(&ring::rsa::KeyPairComponents {
        public_key: ring::rsa::PublicKeyComponents {
            n: number("n"),
            e: number("e"),
        },
        d: number("d"),
        p: number("p"),
        q: number("q"),
        dP: number("dp"),
        dQ: number("dq"),
        qInv: number("qi"),
    })
    .expect("the RFC 7515 key");
    let token = |alg: &str, sign: &dyn Fn(&[u8]) -> Vec<u8>| {
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(format!("{{\"alg\":\"{alg}\"}}")),
            URL_SAFE_NO_PAD.encode("{\"sub\":\"a\"}")
        );
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(sign(input.as_bytes())))
    };
    let expect = "{\n    \"sub\": \"a\"\n}";

    let pss: [(&str, &str, &'static dyn signature::RsaEncoding); 3] = [
        ("PS256", "ps256", &signature::RSA_PSS_SHA256),
        ("PS384", "ps384", &signature::RSA_PSS_SHA384),
        ("PS512", "ps512", &signature::RSA_PSS_SHA512),
    ];
    for (alg, choice, padding) in pss {
        let t = token(alg, &|m| {
            let mut sig = vec![0; pair.public().modulus_len()];
            pair.sign(padding, &rng, m, &mut sig).expect("signs");
            sig
        });
        let args = json!({"key": {"utf8": jwk}, "algorithm": choice});
        assert_eq!(text("jwt-verify", args, t.as_bytes()), expect, "{alg}");
        // Not under PKCS#1 v1.5 with the same hash.
        let pkcs1 = json!({"key": {"utf8": jwk}, "algorithm": choice.replace("ps", "rs")});
        assert!(run("jwt-verify", pkcs1, t.as_bytes()).is_err());
    }

    for choice in ["rs384", "rs512"] {
        let sign = json!({"key": {"utf8": jwk}, "algorithm": choice});
        let t = text("jwt-sign", sign.clone(), b"{\"sub\":\"a\"}");
        assert_eq!(text("jwt-verify", sign, t.as_bytes()), expect, "{choice}");
    }

    let p384 = &signature::ECDSA_P384_SHA384_FIXED_SIGNING;
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(p384, &rng).expect("a key");
    let ec = EcdsaKeyPair::from_pkcs8(p384, pkcs8.as_ref(), &rng).expect("reads back");
    let t = token("ES384", &|m| {
        ec.sign(&rng, m).expect("signs").as_ref().to_vec()
    });
    // The public key as a raw uncompressed point.
    let point = json!({"hex": hex(ec.public_key().as_ref())});
    assert_eq!(
        text(
            "jwt-verify",
            json!({"key": point, "algorithm": "es384"}),
            t.as_bytes()
        ),
        expect
    );
    // A P-384 key is not an ES256 key.
    assert_eq!(
        refuse("jwt-verify", json!({"key": point, "algorithm": "es256"})).to_string(),
        "key: ES256 takes an uncompressed point on P-256; this key is not one"
    );
}

#[test]
fn jwt_keys_are_read_in_every_form_and_refusals_name_no_key_material() {
    // PEM `PUBLIC KEY` (CyberChef's keys) is covered by the case file. A JWK
    // of the wrong kind, a private key, garbage:
    let rsa = vector("rs256_jwk");
    let ec = vector("es256_jwk");
    for (algorithm, key, says) in [
        (
            "rs256",
            ec.as_str(),
            "key: the JWK's \"kty\" is not \"RSA\"",
        ),
        (
            "es256",
            rsa.as_str(),
            "key: the JWK's \"kty\" is not \"EC\"",
        ),
        (
            "es384",
            ec.as_str(),
            "key: the JWK's \"crv\" is not \"P-384\"",
        ),
        (
            "eddsa",
            ec.as_str(),
            "key: the JWK's \"kty\" is not \"OKP\"",
        ),
        ("rs256", "", "key: a key is needed: PEM, DER or a JWK"),
        ("rs256", "{\"kty\":\"RSA\"}", "key: the JWK has no \"n\""),
        (
            "rs256",
            "{not json",
            "key: it starts like a JWK but is not a JSON object",
        ),
        (
            "rs256",
            "-----BEGIN PUBLIC KEY-----\n!!!\n",
            "key: the PEM block is malformed",
        ),
        (
            "rs256",
            "hunter2hunter2",
            "key: not a public key in PEM, DER or JWK form",
        ),
        (
            "es256",
            "hunter2hunter2",
            "key: ES256 takes an uncompressed point on P-256; this key is not one",
        ),
        (
            "eddsa",
            "hunter2hunter2",
            "key: an Ed25519 public key is 32 bytes",
        ),
    ] {
        let e = refuse(
            "jwt-verify",
            json!({"key": {"utf8": key}, "algorithm": algorithm}),
        );
        assert_eq!(e.to_string(), says, "{algorithm}");
        assert!(!e.to_string().contains("hunter2"));
    }
    // The EC public key of CyberChef's test is not an RSA key, and a private
    // PEM is not what a check takes.
    let ec_pem = cyberchef_key("JWT Verify: ES");
    assert_eq!(
        refuse(
            "jwt-verify",
            json!({"key": {"utf8": ec_pem}, "algorithm": "rs256"})
        )
        .to_string(),
        "key: this is not a key for RS256"
    );
    let private_pem = cyberchef_key("JWT Sign: RS256");
    assert!(private_pem.starts_with("-----BEGIN RSA PRIVATE KEY-----"));
    assert_eq!(
        refuse(
            "jwt-verify",
            json!({"key": {"utf8": private_pem}, "algorithm": "rs256"})
        )
        .to_string(),
        "key: this is a private key; a signature is checked with the public key"
    );
    // Signing takes the private key.
    let public_pem = cyberchef_key("JWT Verify: RS");
    assert_eq!(
        refuse(
            "jwt-sign",
            json!({"key": {"utf8": public_pem}, "algorithm": "rs256"})
        )
        .to_string(),
        "key: this is a public key; signing takes the private key"
    );
    assert_eq!(
        refuse(
            "jwt-sign",
            json!({"key": {"utf8": "hunter2hunter2"}, "algorithm": "rs256"})
        )
        .to_string(),
        "key: the RSA private key was rejected (InvalidEncoding)"
    );
    assert_eq!(
        refuse(
            "jwt-sign",
            json!({"key": {"utf8": ec}, "algorithm": "eddsa"})
        )
        .to_string(),
        "key: the JWK's \"kty\" is not \"OKP\""
    );
    // A public JWK has no private exponent.
    let public_only: Value = {
        let mut v: Value = serde_json::from_str(&rsa).expect("a JWK");
        v.as_object_mut().expect("object").shift_remove("d");
        v
    };
    assert_eq!(
        refuse(
            "jwt-sign",
            json!({"key": {"utf8": public_only.to_string()}, "algorithm": "rs256"})
        )
        .to_string(),
        "key: the JWK has no \"d\""
    );
    // The same RSA key as PKCS#1 PEM signs what its JWK-less public half checks.
    let signed = text(
        "jwt-sign",
        json!({"key": {"utf8": private_pem}, "algorithm": "rs256"}),
        b"{}",
    );
    assert_eq!(signed.split('.').count(), 3);
}

/// RFC 7515 A.2 (RS256) and RFC 8037 A.4 (EdDSA) byte for byte: both
/// signatures are deterministic. The RFC headers carry no `typ`, which a
/// null member removes; the payloads are signed as they are.
#[test]
fn jwt_sign_rfc_examples_byte_for_byte() {
    let payload =
        b"{\"iss\":\"joe\",\r\n \"exp\":1300819380,\r\n \"http://example.com/is_root\":true}";
    let rs = json!({
        "key": {"utf8": vector("rs256_jwk")},
        "algorithm": "rs256",
        "header": "{\"typ\":null}",
        "payload": "raw",
    });
    assert_eq!(text("jwt-sign", rs, payload), vector("rs256_jws"));
    let ed = json!({
        "key": {"utf8": vector("ed25519_jwk")},
        "algorithm": "eddsa",
        "header": "{\"typ\":null}",
        "payload": "raw",
    });
    assert_eq!(
        text("jwt-sign", ed, b"Example of Ed25519 signing"),
        vector("ed25519_jws")
    );
    // RFC 7515 A.5, the unsecured token.
    let none = json!({"algorithm": "none", "header": "{\"typ\":null}", "payload": "raw"});
    assert_eq!(text("jwt-sign", none, payload), vector("none_jws"));
    // HS256 (CyberChef's pairs are in the case file): the RFC 7515 A.1 key
    // signs a token its own check accepts.
    let hs_key: Value = serde_json::from_str(&vector("hs256_jwk")).expect("a JWK");
    let hs = json!({"key": {"base64": hs_key["k"]}});
    let token = text("jwt-sign", hs.clone(), payload);
    assert!(text("jwt-verify", hs, token.as_bytes()).contains("\"iss\": \"joe\""));
}

#[test]
fn jwt_sign_header_payload_and_refusals() {
    let hs = |extra: Value, input: &[u8]| {
        let mut args = json!({"key": {"utf8": "k"}});
        for (k, v) in extra.as_object().expect("object") {
            args[k] = v.clone();
        }
        run("jwt-sign", args, input)
    };
    let header_of = |token: &[u8]| {
        let token = std::str::from_utf8(token).expect("text");
        let segment = token.split('.').next().expect("a header");
        String::from_utf8(URL_SAFE_NO_PAD.decode(segment).expect("base64url")).expect("text")
    };
    // The header: alg and typ, then the argument merged over them.
    let plain = hs(json!({}), b"{}").expect("signs");
    assert_eq!(header_of(&plain), "{\"alg\":\"HS256\",\"typ\":\"JWT\"}");
    let merged = hs(
        json!({"header": "{\"kid\":\"a\",\"typ\":\"at+jwt\"}"}),
        b"{}",
    )
    .expect("signs");
    assert_eq!(
        header_of(&merged),
        "{\"alg\":\"HS256\",\"typ\":\"at+jwt\",\"kid\":\"a\"}"
    );
    // A header may claim another alg; HS256 still signs.
    let lying = hs(json!({"header": "{\"alg\":\"RS256\"}"}), b"{}").expect("signs");
    assert_eq!(header_of(&lying), "{\"alg\":\"RS256\",\"typ\":\"JWT\"}");
    assert_eq!(
        std::str::from_utf8(&lying)
            .expect("text")
            .rsplit('.')
            .next()
            .map(str::len),
        Some(43),
        "an HMAC-SHA-256 signature"
    );
    for bad in ["", "[]", "{", "1"] {
        assert_eq!(
            refuse("jwt-sign", json!({"header": bad})).to_string(),
            "header: expected a JSON object such as {}"
        );
    }
    // The payload: minified JSON (number text kept), or the bytes as they are.
    let token = hs(json!({}), b"{ \"a\" : 1.0 ,\n \"b\":[ ] }").expect("signs");
    let payload = |token: &[u8]| {
        let token = std::str::from_utf8(token).expect("text");
        URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).expect("a payload"))
            .expect("base64url")
    };
    assert_eq!(payload(&token), b"{\"a\":1.0,\"b\":[]}");
    assert!(matches!(hs(json!({}), b"not json"), Err(OpError::Json(_))));
    let raw = hs(json!({"payload": "raw"}), b"\xFF not json").expect("signs");
    assert_eq!(payload(&raw), b"\xFF not json");
    // ECDSA and RSA-PSS are not offered.
    for algorithm in ["es256", "es384", "es512", "ps256"] {
        assert_eq!(
            refuse("jwt-sign", json!({"algorithm": algorithm})).key(),
            Some("algorithm")
        );
    }
    // The cap and cancellation.
    let op = build("jwt-sign", json!({"key": {"utf8": "k"}}));
    let n = plain.len();
    assert_eq!(op.apply_within(b"{}", n).expect("fits"), plain);
    assert_eq!(
        op.apply_within(b"{}", n - 1),
        Err(OpError::OutputTooLarge { limit: n - 1 })
    );
    assert_eq!(
        op.apply_within(b"{}", 10),
        Err(OpError::OutputTooLarge { limit: 10 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"{}", &cancelled(&flag)), Err(OpError::Cancelled));
    // An RSA signature costs more than an HMAC, and both grow with the input.
    let rsa = build(
        "jwt-sign",
        json!({"key": {"utf8": vector("rs256_jwk")}, "algorithm": "rs256"}),
    );
    assert!(rsa.cost(0).work > op.cost(0).work);
    assert!(op.cost(1 << 20).work > op.cost(0).work);
}

// ---- pbkdf2 --------------------------------------------------------------------

fn pbkdf2(pass: Value, salt: Value, iterations: u32, bits: u32, hash: &str) -> String {
    text(
        "pbkdf2",
        json!({"passphrase": pass, "salt": salt, "iterations": iterations, "key_size": bits, "hash": hash}),
        b"the input is not used",
    )
}

/// RFC 6070 (PBKDF2-HMAC-SHA1): every vector but the 16,777,216-iteration
/// one, which is over the iteration cap.
#[test]
fn pbkdf2_rfc6070() {
    let salt = json!({"utf8": "salt"});
    let p = |c: u32| pbkdf2(json!("password"), salt.clone(), c, 160, "sha1");
    assert_eq!(p(1), "0c60c80f961f0e71f3a9b524af6012062fe037a6");
    assert_eq!(p(2), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
    assert_eq!(p(4096), "4b007901b765489abead49d926f721d065a429c1");
    assert_eq!(
        pbkdf2(
            json!("passwordPASSWORDpassword"),
            json!({"utf8": "saltSALTsaltSALTsaltSALTsaltSALTsalt"}),
            4096,
            200,
            "sha1"
        ),
        "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"
    );
    // "pass\0word" and "sa\0lt": bytes, not text.
    assert_eq!(
        pbkdf2(
            json!({"hex": "7061737300776f7264"}),
            json!("7361006c74"),
            4096,
            128,
            "sha1"
        ),
        "56fa6aa75548099dcc37d7f03425e0c3"
    );
}

/// RFC 7914 §11 (PBKDF2-HMAC-SHA-256).
#[test]
fn pbkdf2_rfc7914() {
    assert_eq!(
        pbkdf2(json!("passwd"), json!({"utf8": "salt"}), 1, 512, "sha256"),
        "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
         49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
    );
    assert_eq!(
        pbkdf2(
            json!("Password"),
            json!({"utf8": "NaCl"}),
            80_000,
            512,
            "sha256"
        ),
        "4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56\
         a1d425a1225833549adb841b51c9b3176a272bdebba1d078478f62b397f33c8d"
    );
}

/// The other hashes: checked against the same crates the digests use, one
/// block computed by hand as HMAC(P, S || INT(1)) for a single iteration.
#[test]
fn pbkdf2_other_hashes_are_one_hmac_block_for_one_iteration() {
    use hmac::{KeyInit, Mac};
    let block = |salt: &[u8]| [salt, &[0, 0, 0, 1]].concat();
    let sha512 = {
        let mut mac = hmac::Hmac::<sha2::Sha512>::new_from_slice(b"password").expect("any key");
        mac.update(&block(b"salt"));
        hex(&mac.finalize().into_bytes())
    };
    assert_eq!(
        pbkdf2(json!("password"), json!({"utf8": "salt"}), 1, 512, "sha512"),
        sha512
    );
    // The PBKDF2-HMAC-SHA512 value for these inputs that is quoted all over
    // (no RFC lists one).
    assert_eq!(
        sha512,
        "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252\
         c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce"
    );
    let sha384 = {
        let mut mac = hmac::Hmac::<sha2::Sha384>::new_from_slice(b"password").expect("any key");
        mac.update(&block(b"salt"));
        hex(&mac.finalize().into_bytes())
    };
    assert_eq!(
        pbkdf2(json!("password"), json!({"utf8": "salt"}), 1, 384, "sha384"),
        sha384
    );
    let md5 = {
        let mut mac = hmac::Hmac::<md5::Md5>::new_from_slice(b"password").expect("any key");
        mac.update(&block(b"salt"));
        hex(&mac.finalize().into_bytes())
    };
    assert_eq!(
        pbkdf2(json!("password"), json!({"utf8": "salt"}), 1, 128, "md5"),
        md5
    );
    // A shorter key is the start of a longer one; the defaults are CyberChef's
    // (128 bits, 1 iteration, SHA-1) with an empty salt used as it is.
    assert_eq!(
        pbkdf2(json!("password"), json!({"utf8": "salt"}), 1, 64, "sha512"),
        sha512[..16]
    );
    let defaults = text("pbkdf2", json!({"passphrase": "password"}), b"");
    assert_eq!(defaults.len(), 32);
    assert_eq!(
        defaults,
        pbkdf2(json!("password"), json!(""), 1, 128, "sha1")
    );
    // The input is not read.
    assert_eq!(
        text(
            "pbkdf2",
            json!({"passphrase": "password"}),
            b"anything \xFF"
        ),
        defaults
    );
}

#[test]
fn pbkdf2_caps_and_charges_iterations_times_blocks() {
    let args = |iterations: i64| json!({"passphrase": "p", "iterations": iterations});
    // iterations × ⌈key_len / hash_len⌉ × the hash's units (+1), whatever
    // the input: 4 for SHA-1 and MD5, 9 for SHA-256, 11 for SHA-384 and
    // SHA-512, about 50 ns each in release like the other key derivations
    // (TX-T1R should-fix 6: it was declared at 2 a block, half its time).
    let op = build("pbkdf2", args(1000));
    assert_eq!(op.cost(0).work, 4001);
    assert_eq!(op.cost(1 << 20).work, 4001);
    let wide = build(
        "pbkdf2",
        json!({"iterations": 1000, "key_size": 512, "hash": "sha1"}),
    );
    assert_eq!(wide.cost(0).work, 1000 * 4 * 4 + 1);
    for (hash, units) in [("md5", 4), ("sha256", 9), ("sha384", 11), ("sha512", 11)] {
        let one = build("pbkdf2", json!({"iterations": 1000, "hash": hash}));
        assert_eq!(one.cost(0).work, 1000 * units + 1, "{hash}");
    }
    // Per payload and in a sample: refused outright, even for one iteration.
    for profile in [Profile::Payload, Profile::Sample] {
        assert!(not_allowed("pbkdf2", args(2_097_152), profile));
        assert!(not_allowed("pbkdf2", args(1), profile));
    }
    // One call cannot be interrupted: at most UNCANCELLABLE_WORK, refused at
    // build with the most iterations this key size and hash take.
    assert!(!too_costly("pbkdf2", args(8_388_607), Profile::Workbench));
    assert_eq!(
        refuse("pbkdf2", args(8_388_608)).to_string(),
        "iterations: at most 8388607 for a 128-bit key with SHA-1 in one call, which \
         cannot be interrupted; this is 8388608"
    );
    assert_eq!(refuse("pbkdf2", args(10_000_000)).key(), Some("iterations"));
    assert_eq!(
        refuse(
            "pbkdf2",
            json!({"iterations": 131_072, "key_size": 8192, "hash": "md5"})
        )
        .to_string(),
        "iterations: at most 131071 for a 8192-bit key with MD5 in one call, which \
         cannot be interrupted; this is 131072"
    );
    assert!((spec("pbkdf2").build)(&given(
        "pbkdf2",
        json!({"iterations": 131_071, "key_size": 8192, "hash": "md5"})
    ))
    .is_ok());
    // The absolute caps.
    assert_eq!(refuse("pbkdf2", args(10_000_001)).key(), Some("iterations"));
    assert_eq!(refuse("pbkdf2", args(0)).key(), Some("iterations"));
    assert_eq!(
        refuse("pbkdf2", json!({"key_size": 8200})).key(),
        Some("key_size")
    );
    assert_eq!(
        refuse("pbkdf2", json!({"key_size": 12})).to_string(),
        "key_size: expected a multiple of 8 bits"
    );
    assert!((spec("pbkdf2").build)(&given("pbkdf2", json!({"key_size": 8192}))).is_ok());
    // The output cap, before any derivation, and cancellation.
    let op = build("pbkdf2", json!({"passphrase": "p"}));
    assert_eq!(op.apply_within(b"", 32).expect("fits").len(), 32);
    assert_eq!(
        op.apply_within(b"", 31),
        Err(OpError::OutputTooLarge { limit: 31 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- properties ----------------------------------------------------------------

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..200),
        "[ -~éß😀%&<>=+/.]{0,64}".prop_map(String::into_bytes),
        "[0-9a-fA-Fx :]{0,64}".prop_map(String::into_bytes),
        "ey[A-Za-z0-9_-]{0,20}\\.[A-Za-z0-9_-]{0,20}\\.[A-Za-z0-9_-]{0,20}"
            .prop_map(String::into_bytes),
    ]
}

/// Arguments each of a valid type and range for `spec`: every choice, every
/// whole number in range (the cost parameters kept small so a case is quick),
/// byte values as arbitrary hex, the JWT header as some JSON or other text.
fn typed_args(spec: &'static OpSpec) -> BoxedStrategy<Value> {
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
                    Just("{}".to_owned()),
                    Just("{\"kid\":\"k\",\"typ\":null}".to_owned()),
                    "[ -~]{0,8}",
                ]
                .prop_map(Value::String)
                .boxed(),
                ArgKind::Int { min, max, .. } => {
                    let max = match a.key {
                        "iterations" => 3,
                        "sample_length" => 6,
                        "sample_offset" => 300,
                        _ => max,
                    };
                    (min..=max).prop_map(Value::from).boxed()
                }
                ArgKind::Bytes { max, formats, .. } => {
                    assert!(formats.contains(&ByteFormat::Hex), "{}", a.key);
                    let lengths = prop_oneof![
                        0..=max.min(40),
                        Just(12usize),
                        Just(16usize),
                        Just(24usize),
                        Just(32usize),
                    ];
                    lengths
                        .prop_flat_map(|n| prop::collection::vec(any::<u8>(), n.min(64)))
                        .prop_map(|b| json!({ "hex": hex(&b) }))
                        .boxed()
                }
                ArgKind::Toggle { .. } => Just(a.default_value()).boxed(),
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

fn spec_and_args() -> impl Strategy<Value = (&'static OpSpec, Value)> {
    prop::sample::select(CATALOG.iter().collect::<Vec<&'static OpSpec>>())
        .prop_flat_map(|spec| (Just(spec), typed_args(spec)))
}

proptest! {
    /// Arbitrary bytes with arbitrary valid arguments: a build either works
    /// or names the argument it refuses; a run never panics and never
    /// returns more than the cap.
    #[test]
    fn no_operation_panics_or_passes_the_cap(
        (spec, args) in spec_and_args(),
        input in bytes(),
        limit in 0usize..600,
    ) {
        match (spec.build)(&args) {
            Ok(op) => {
                let _ = format!("{op:?}");
                let _ = op.cost(input.len());
                if let Ok(out) = op.apply_within(&input, limit) {
                    prop_assert!(out.len() <= limit, "{}", spec.id);
                }
                let flag = AtomicBool::new(false);
                let cx = OpCx { limit: 1 << 22, cancel: &flag, deadline: None, memory: crate::ops::NO_MEMORY_BUDGET };
                prop_assert_eq!(op.run(&input, &cx), op.apply_within(&input, 1 << 22), "{}", spec.id);
            }
            Err(e) => prop_assert!(e.key().is_some(), "{}: {e}", spec.id),
        }
        let _ = spec.summarize(&args);
    }

    #[test]
    fn xor_standard_is_its_own_inverse_and_keeps_the_length(
        input in prop::collection::vec(any::<u8>(), 0..300),
        key in prop::collection::vec(any::<u8>(), 0..20),
        scheme in prop::sample::select(vec!["standard", "input_differential", "output_differential", "cascade"]),
        null_preserving: bool,
    ) {
        let args = json!({"key": hex(&key), "scheme": scheme, "null_preserving": null_preserving});
        let out = run("xor", args, &input).expect("xors");
        prop_assert_eq!(out.len(), input.len());
        let plain = json!({"key": hex(&key)});
        let once = run("xor", plain.clone(), &input).expect("xors");
        prop_assert_eq!(run("xor", plain, &once).expect("xors"), input.clone());
        // Input and output differential undo each other.
        let fwd = run("xor", json!({"key": hex(&key), "scheme": "input_differential"}), &input).expect("xors");
        let back = run("xor", json!({"key": hex(&key), "scheme": "output_differential"}), &fwd).expect("xors");
        prop_assert_eq!(back, input);
    }

    #[test]
    fn xor_brute_force_finds_the_key_it_was_made_with(
        plain in "[a-z]{4,12}",
        key in 1u8..=255,
    ) {
        let secret: Vec<u8> = plain.bytes().map(|b| b ^ key).collect();
        let out = text("xor-brute-force", json!({"crib": plain}), &secret);
        let line = format!("Key = {key:02x}: {plain}");
        prop_assert!(out.lines().any(|l| l == line));
    }

    #[test]
    fn rotations_are_undone_by_the_opposite_amount(
        input in prop::collection::vec(any::<u8>(), 0..200),
        amount in -1000i64..1000,
        lower: bool,
        upper: bool,
        numbers: bool,
    ) {
        let args = |amount: i64| json!({
            "amount": amount, "rotate_lower": lower, "rotate_upper": upper, "rotate_numbers": numbers,
        });
        let there = run("rot13", args(amount), &input).expect("rotates");
        prop_assert_eq!(run("rot13", args(-amount), &there).expect("rotates"), input.clone());
        let twice = run("rot13", json!({}), &run("rot13", json!({}), &input).expect("rotates"));
        prop_assert_eq!(twice.expect("rotates"), input.clone());
        let there = run("rot47", json!({"amount": amount}), &input).expect("rotates");
        prop_assert_eq!(run("rot47", json!({"amount": -amount}), &there).expect("rotates"), input.clone());
        let twice = run("rot47", json!({}), &run("rot47", json!({}), &input).expect("rotates"));
        prop_assert_eq!(twice.expect("rotates"), input);
    }

    #[test]
    fn aes_decrypt_undoes_encrypt(
        plain in prop::collection::vec(any::<u8>(), 0..100),
        key in prop::sample::select(vec![16usize, 24, 32])
            .prop_flat_map(|n| prop::collection::vec(any::<u8>(), n)),
        iv in prop::collection::vec(any::<u8>(), 16),
        mode in prop::sample::select(vec!["cbc", "ctr", "gcm", "ecb"]),
        short_iv: bool,
        hexed: bool,
        tag_length in 12i64..=16,
        aad in prop::collection::vec(any::<u8>(), 0..20),
    ) {
        let iv = if short_iv && mode == "gcm" { &iv[..12] } else { &iv[..] };
        let wire = if hexed { "hex" } else { "raw" };
        let enc = json!({
            "key": hex(&key), "iv": hex(iv), "mode": mode, "output": wire,
            "aad": hex(&aad), "tag_length": tag_length,
        });
        let sealed = run("aes-encrypt", enc, &plain).expect("encrypts");
        let dec = json!({
            "key": hex(&key), "iv": hex(iv), "mode": mode, "input": wire,
            "aad": hex(&aad), "tag_length": tag_length,
        });
        prop_assert_eq!(run("aes-decrypt", dec.clone(), &sealed).expect("decrypts"), plain);
        // Arbitrary bytes into the decryptor: an error or bytes, never a panic.
        let _ = run("aes-decrypt", dec, &aad);
    }

    #[test]
    fn jwt_sign_then_verify_and_decode(
        payload in prop::collection::vec(any::<u8>(), 0..120),
        key in prop::collection::vec(any::<u8>(), 0..40),
        algorithm in prop::sample::select(vec!["hs256", "hs384", "hs512"]),
    ) {
        // A leading NUL keeps the payload from being JSON, so it comes back as its bytes.
        let payload = [&[0u8][..], &payload].concat();
        let args = json!({"key": {"hex": hex(&key)}, "algorithm": algorithm});
        let mut sign = args.clone();
        sign["payload"] = json!("raw");
        let token = run("jwt-sign", sign, &payload).expect("signs");
        prop_assert_eq!(run("jwt-verify", args, &token).expect("verifies"), payload.clone());
        prop_assert_eq!(run("jwt-decode", json!({}), &token).expect("decodes"), payload);
        // Another key does not verify it.
        let other = json!({"key": {"hex": hex(&[&key[..], &[1]].concat())}, "algorithm": algorithm});
        prop_assert_eq!(
            run("jwt-verify", other, &token),
            Err(OpError::Refused("the signature does not verify".into()))
        );
    }

    #[test]
    fn pbkdf2_is_a_function_of_its_arguments_alone(
        pass in prop::collection::vec(any::<u8>(), 0..40),
        salt in prop::collection::vec(any::<u8>(), 0..40),
        iterations in 1i64..4,
        bytes in 1i64..80,
        hash in prop::sample::select(vec!["sha1", "sha256", "sha384", "sha512", "md5"]),
        input in prop::collection::vec(any::<u8>(), 0..40),
    ) {
        let args = json!({
            "passphrase": {"hex": hex(&pass)}, "salt": hex(&salt), "iterations": iterations,
            "key_size": bytes * 8, "hash": hash,
        });
        let out = run("pbkdf2", args.clone(), &input).expect("derives");
        prop_assert_eq!(out.len(), usize::try_from(bytes).expect("small") * 2);
        prop_assert_eq!(run("pbkdf2", args, b"").expect("derives"), out);
    }
}

// =============================================================================
// Tier 2 (TX-T12): legacy block and stream ciphers, classical ciphers.
//
// External vectors, each checked against the published source (TX-INT2,
// 2026-12-01): FIPS 81 tables B1 and C1 (appendices B and C: DES ECB and CBC,
// "Now is the time for all "), NIST SP 800-17 appendix B table 1 (DES
// variable-plaintext known answer), NIST SP 800-67 rev. 1 appendix B.1 (the
// Triple DES ECB example), Eric Young's Blowfish vectors as published by
// Schneier (schneier.com `vectors-2.txt`: the ecb table and the "chaining
// mode test data"), RFC 6229 section 2 (RC4 key streams). The classical ciphers have no standard:
// their pairs are CyberChef's, quoted in `testdata/cyberchef/crypto.toml`,
// plus textbook examples cited where they are used.
// =============================================================================

/// The Tier-2 operations of this group, in catalog order after Tier 1.
const CLASSIC_IDS: &[&str] = &[
    "des-encrypt",
    "des-decrypt",
    "triple-des-encrypt",
    "triple-des-decrypt",
    "blowfish-encrypt",
    "blowfish-decrypt",
    "rc4",
    "vigenere-encode",
    "vigenere-decode",
    "affine-encode",
    "affine-decode",
    "rail-fence-encode",
    "rail-fence-decode",
    "a1z26-encode",
    "a1z26-decode",
    "bacon-encode",
    "bacon-decode",
    "atbash",
];

#[test]
fn classic_catalog_order_names_and_secrets() {
    let ids: Vec<&str> = CATALOG.iter().map(|s| s.id).collect();
    assert_eq!(ids.get(IDS.len()..), Some(CLASSIC_IDS));
    for &id in CLASSIC_IDS {
        let s = spec(id);
        assert_eq!(s.group, crate::ops::OpGroup::Crypto);
        assert!(s.help.len() <= 60, "{id}");
        assert_eq!(s.summarize(&s.default_args()), "", "{id}");
        // Every secret is a required key that is never drawn at random.
        let secret: Vec<&str> = s.args.iter().filter(|a| a.secret).map(|a| a.key).collect();
        for key in &secret {
            let arg = s.args.iter().find(|a| a.key == *key).expect("arg");
            assert!(arg.required, "{id}.{key}");
            assert!(arg.random_len.is_none(), "{id}.{key}");
        }
        assert!(secret.is_empty() || secret == ["key"], "{id}: {secret:?}");
    }
    // CyberChef's names resolve.
    for (name, id) in [
        ("DES Encrypt", "des-encrypt"),
        ("DES Decrypt", "des-decrypt"),
        ("Triple DES Encrypt", "triple-des-encrypt"),
        ("Triple DES Decrypt", "triple-des-decrypt"),
        ("Blowfish Encrypt", "blowfish-encrypt"),
        ("Blowfish Decrypt", "blowfish-decrypt"),
        ("RC4", "rc4"),
        ("Vigenère Encode", "vigenere-encode"),
        ("Vigenère Decode", "vigenere-decode"),
        ("Affine Cipher Encode", "affine-encode"),
        ("Affine Cipher Decode", "affine-decode"),
        ("Rail Fence Cipher Encode", "rail-fence-encode"),
        ("Rail Fence Cipher Decode", "rail-fence-decode"),
        ("A1Z26 Cipher Encode", "a1z26-encode"),
        ("A1Z26 Cipher Decode", "a1z26-decode"),
        ("Bacon Cipher Encode", "bacon-encode"),
        ("Bacon Cipher Decode", "bacon-decode"),
        ("Atbash Cipher", "atbash"),
    ] {
        let def = OpRegistry::builtin().resolve(name).expect(name);
        assert_eq!(def.meta().id, id);
    }
}

// ---- des / triple-des / blowfish ---------------------------------------------

/// Encrypts `plain` (hex) to `cipher` (hex) and back with `enc` / `dec`.
fn block_kat(enc: &str, dec: &str, key: &str, iv: &str, mode: &str, plain: &str, cipher: &str) {
    let plain: String = plain.split_whitespace().collect();
    let cipher: String = cipher.split_whitespace().collect();
    let args = json!({"key": key, "iv": iv, "mode": mode, "input": "hex", "output": "hex"});
    assert_eq!(
        text(enc, args.clone(), plain.as_bytes()),
        cipher,
        "{enc} {mode}"
    );
    assert_eq!(text(dec, args, cipher.as_bytes()), plain, "{dec} {mode}");
}

/// FIPS 81: "Now is the time for all " under key 0123456789abcdef, table B1
/// (appendix B, ECB) and table C1 (appendix C, CBC, IV 1234567890abcdef);
/// NIST SP 800-17 appendix B table 1 (variable plaintext, key 0101…01),
/// round 0. Confirmed against both documents.
#[test]
fn des_fips81_and_sp800_17_known_answers() {
    let now = "4e6f772069732074 68652074696d6520 666f7220616c6c20";
    block_kat(
        "des-encrypt",
        "des-decrypt",
        "0123456789abcdef",
        "",
        "ecb_no_padding",
        now,
        "3fa40e8a984d4815 6a271787ab8883f9 893d51ec4b563b53",
    );
    block_kat(
        "des-encrypt",
        "des-decrypt",
        "0123456789abcdef",
        "1234567890abcdef",
        "cbc_no_padding",
        now,
        "e5c7cdde872bf27c 43e934008c389c0f 683788499a7c05f6",
    );
    block_kat(
        "des-encrypt",
        "des-decrypt",
        "0101010101010101",
        "",
        "ecb_no_padding",
        "8000000000000000",
        "95f8a5e5dd31d900",
    );
    // With padding, a whole block of 08 bytes follows: its ECB encryption
    // is the last block, and decryption takes it off again.
    let padded = text(
        "des-encrypt",
        json!({"key": "0123456789abcdef", "iv": "", "mode": "ecb", "input": "hex"}),
        now.as_bytes(),
    );
    let pad_block = text(
        "des-encrypt",
        json!({"key": "0123456789abcdef", "iv": "", "mode": "ecb_no_padding", "input": "hex"}),
        b"0808080808080808",
    );
    assert_eq!(
        padded,
        format!("3fa40e8a984d48156a271787ab8883f9893d51ec4b563b53{pad_block}")
    );
}

/// NIST SP 800-67 rev. 1 appendix B.1: the three-key example, keys and
/// blocks as published (its prose says "The quick brown fox jump", its hex
/// P1 5468652071756663 spells "The qufc"; the hex is what is tested).
/// Confirmed against the document. Two-key Triple DES is K1 K2 K1, and with K1 = K2 = K3
/// Triple DES is single DES.
#[test]
fn triple_des_sp800_67_example_and_key_forms() {
    let k1 = "0123456789abcdef";
    let k2 = "23456789abcdef01";
    let k3 = "456789abcdef0123";
    block_kat(
        "triple-des-encrypt",
        "triple-des-decrypt",
        &format!("{k1}{k2}{k3}"),
        "",
        "ecb_no_padding",
        "5468652071756663 6b2062726f776e20 666f78206a756d70",
        "a826fd8ce53b855f cce21c8112256fe6 68d5c05dd9b6b900",
    );
    let plain = b"two keys or three";
    let iv = "0001020304050607";
    let two = text(
        "triple-des-encrypt",
        json!({"key": format!("{k1}{k2}"), "iv": iv}),
        plain,
    );
    let three = text(
        "triple-des-encrypt",
        json!({"key": format!("{k1}{k2}{k1}"), "iv": iv}),
        plain,
    );
    assert_eq!(two, three);
    let triple = text(
        "triple-des-encrypt",
        json!({"key": format!("{k1}{k1}{k1}"), "iv": iv}),
        plain,
    );
    let single = text("des-encrypt", json!({"key": k1, "iv": iv}), plain);
    assert_eq!(triple, single);
}

/// Eric Young's Blowfish test vectors (schneier.com `vectors-2.txt`,
/// confirmed against it): the first three entries of its ecb table and the
/// cbc example of its "chaining mode test data" (key
/// 0123456789abcdeff0e1d2c3b4a59687, IV fedcba9876543210, "7654321 Now is
/// the time for " and its NUL, zero-filled to 32 bytes).
#[test]
fn blowfish_schneier_vectors() {
    for (key, plain, cipher) in [
        ("0000000000000000", "0000000000000000", "4ef997456198dd78"),
        ("ffffffffffffffff", "ffffffffffffffff", "51866fd5b85ecb8a"),
        ("3000000000000000", "1000000000000001", "7d856f9a613063f2"),
    ] {
        block_kat(
            "blowfish-encrypt",
            "blowfish-decrypt",
            key,
            "",
            "ecb_no_padding",
            plain,
            cipher,
        );
    }
    block_kat(
        "blowfish-encrypt",
        "blowfish-decrypt",
        "0123456789abcdeff0e1d2c3b4a59687",
        "fedcba9876543210",
        "cbc_no_padding",
        "37363534333231204e6f77206973207468652074696d6520666f722000000000",
        "6b77b4d63006dee605b156e27403979358deb9e7154616d959f1652bd5ff92cc",
    );
}

/// CTR XORs E(IV + i) into block i, the counter being the whole 64-bit block
/// (it wraps), and is its own inverse. CyberChef's DES CTR pair (made with
/// Go's `cipher.NewCTR`) is in the case file. *Differs from CyberChef* only
/// where the low 32 bits of the counter wrap: forge carries nothing into the
/// high half there.
#[test]
fn block64_ctr_counts_the_whole_block() {
    for (enc, key) in [
        ("des-encrypt", "0123456789abcdef"),
        ("triple-des-encrypt", "0123456789abcdef23456789abcdef01"),
        ("blowfish-encrypt", "0011223344556677"),
    ] {
        let stream = text(
            enc,
            json!({"key": key, "iv": "fffffffffffffffe", "mode": "ctr", "input": "hex"}),
            b"000000000000000000000000000000000000000000000000",
        );
        let blocks = text(
            enc,
            json!({"key": key, "iv": "", "mode": "ecb_no_padding", "input": "hex"}),
            b"fffffffffffffffe ffffffffffffffff 0000000000000000",
        );
        assert_eq!(stream, blocks, "{enc}");
        let dec = enc.replace("encrypt", "decrypt");
        let args = json!({"key": key, "iv": "0102030405060708", "mode": "ctr", "output": "raw"});
        let sealed = run(enc, args.clone(), b"odd length!").expect("encrypts");
        assert_eq!(sealed.len(), 11);
        let mut back = args;
        back["input"] = json!("raw");
        assert_eq!(run(&dec, back, &sealed).expect("decrypts"), b"odd length!");
    }
}

#[test]
fn block64_wrong_key_and_iv_lengths_are_argument_errors() {
    let key_error = |id: &str, key: &str| refuse(id, json!({"key": key, "iv": "0001020304050607"}));
    for (id, key, said) in [
        (
            "des-encrypt",
            "00112233445566",
            "invalid key length: 7 bytes (DES uses a key length of 8 bytes)",
        ),
        (
            "des-decrypt",
            "",
            "invalid key length: 0 bytes (DES uses a key length of 8 bytes)",
        ),
        (
            "triple-des-encrypt",
            "0011223344556677",
            "invalid key length: 8 bytes (Triple DES uses 24 bytes, or 16 for two-key Triple DES)",
        ),
        (
            "triple-des-decrypt",
            "00112233445566778899aabbccddeeff0011",
            "invalid key length: 18 bytes (Triple DES uses 24 bytes, or 16 for two-key Triple \
             DES)",
        ),
        (
            "blowfish-encrypt",
            "001122",
            "invalid key length: 3 bytes (Blowfish takes 4 to 56 bytes)",
        ),
    ] {
        let e = key_error(id, key);
        assert_eq!(e.key(), Some("key"), "{id}");
        assert_eq!(e.to_string(), format!("key: {said}"), "{id}");
    }
    // Longer than any key the cipher takes: refused by the argument's cap.
    for (id, bytes) in [
        ("des-encrypt", 9),
        ("triple-des-encrypt", 25),
        ("blowfish-decrypt", 57),
    ] {
        let e = key_error(id, &"ab".repeat(bytes));
        assert_eq!(e.key(), Some("key"), "{id}");
        assert!(!e.to_string().contains("abab"), "{e}");
    }
    // The IV: 8 bytes for CBC and CTR, anything (ignored) for ECB.
    for mode in ["cbc", "ctr", "cbc_no_padding"] {
        let e = refuse(
            "des-encrypt",
            json!({"key": "0011223344556677", "iv": "", "mode": mode}),
        );
        assert_eq!(e.key(), Some("iv"));
        assert!(e.to_string().contains("none is drawn at random"), "{e}");
        let e = refuse(
            "blowfish-decrypt",
            json!({"key": "0011223344556677", "iv": "0011", "mode": mode}),
        );
        assert!(
            e.to_string().ends_with("needs an 8 byte IV; 2 bytes given"),
            "{e}"
        );
    }
    for mode in ["ecb", "ecb_no_padding"] {
        for iv in ["", "0011"] {
            build(
                "des-encrypt",
                json!({"key": "0011223344556677", "iv": iv, "mode": mode}),
            );
        }
    }
}

#[test]
fn block64_padding_and_decrypt_failures_say_nothing_of_the_key() {
    const UNABLE: &str = "unable to decrypt the input with these parameters";
    let iv = "fedcba9876543210";
    for (enc, dec) in [
        ("des-encrypt", "des-decrypt"),
        ("triple-des-encrypt", "triple-des-decrypt"),
        ("blowfish-encrypt", "blowfish-decrypt"),
    ] {
        let key = if enc.starts_with("triple") {
            format!("0123456789abcdef{iv}")
        } else {
            "0123456789abcdef".to_owned()
        };
        let args = json!({"key": key, "iv": iv});
        // Padding: the empty message is one block, a whole block gets one more.
        assert_eq!(run(enc, args.clone(), b"").expect("encrypts").len(), 16);
        assert_eq!(
            run(enc, args.clone(), b"12345678").expect("encrypts").len(),
            32
        );
        let sealed = text(enc, args.clone(), b"");
        assert_eq!(text(dec, args.clone(), sealed.as_bytes()), "");
        // A wrong key (bad padding) and an empty ciphertext: the same refusal.
        let wrong = json!({"key": key.replace('0', "1"), "iv": iv});
        for (a, input) in [(wrong, sealed.as_bytes()), (args.clone(), &b""[..])] {
            let e = run(dec, a, input).expect_err("fails");
            assert_eq!(e, OpError::Refused(UNABLE.into()), "{dec}");
            assert!(!e.to_string().contains(&key));
        }
        // A short last block, padded or not.
        assert_eq!(
            fails(dec, args.clone(), b"00112233445566778899"),
            "the ciphertext is not a multiple of 8 bytes; the last block is short at byte 8"
        );
        let bare = json!({"key": key, "iv": iv, "mode": "ecb_no_padding"});
        assert_eq!(
            fails(enc, bare, b"0123456789"),
            "without padding the input must be a multiple of 8 bytes; the last block is short \
             at byte 8"
        );
        // Without padding, whatever the last block holds is kept.
        let raw = json!({"key": key, "iv": iv, "mode": "cbc_no_padding", "output": "raw"});
        let sealed = run(enc, raw.clone(), b"no pad!\x01").expect("encrypts");
        assert_eq!(sealed.len(), 8);
        let mut back = raw;
        back["input"] = json!("raw");
        assert_eq!(run(dec, back, &sealed).expect("decrypts"), b"no pad!\x01");
    }
}

#[test]
fn block64_respects_the_cap_the_cost_and_cancellation() {
    let enc = build(
        "des-encrypt",
        json!({"key": "0123456789abcdef", "iv": "0001020304050607", "output": "raw"}),
    );
    // 16 bytes pad to 24.
    assert_eq!(enc.apply_within(&[0; 16], 24).expect("fits").len(), 24);
    assert_eq!(
        enc.apply_within(&[0; 16], 23),
        Err(OpError::OutputTooLarge { limit: 23 })
    );
    let hexed = build(
        "blowfish-encrypt",
        json!({"key": "0123456789abcdef", "iv": "0001020304050607"}),
    );
    assert_eq!(hexed.apply_within(&[0; 16], 48).expect("fits").len(), 48);
    assert_eq!(
        hexed.apply_within(&[0; 16], 47),
        Err(OpError::OutputTooLarge { limit: 47 })
    );
    let ctr = build(
        "triple-des-decrypt",
        json!({"key": "0123456789abcdef0123456789abcdee", "iv": "0001020304050607",
               "mode": "ctr", "input": "raw"}),
    );
    assert_eq!(
        ctr.apply_within(&[0; 32], 31),
        Err(OpError::OutputTooLarge { limit: 31 })
    );
    assert_eq!(ctr.apply_within(&[0; 32], 32).expect("fits").len(), 32);
    // The cost grows with the input, Triple DES costs more than DES, and a
    // working copy is held.
    assert!(enc.cost(1 << 20).work > enc.cost(1 << 10).work);
    assert!(ctr.cost(1 << 20).work > enc.cost(1 << 20).work);
    assert!(enc.cost(1 << 20).memory >= 1 << 20);
    let flag = AtomicBool::new(true);
    for op in [&enc, &hexed, &ctr] {
        assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    }
    // Large input goes through in pieces: a few hundred KiB round-trip.
    let big = vec![0x5A; 300 * 1024];
    let sealed = ctr.apply(&big).expect("runs");
    assert_ne!(sealed, big);
    assert_eq!(ctr.apply(&sealed).expect("runs"), big);
}

#[test]
fn block64_keys_are_secret_and_never_printed() {
    for id in [
        "des-encrypt",
        "des-decrypt",
        "triple-des-encrypt",
        "triple-des-decrypt",
        "blowfish-encrypt",
        "blowfish-decrypt",
    ] {
        let s = spec(id);
        let written = "1111111111111111";
        let raw = json!({ "key": { "hex": written }, "iv": "0001020304050607" });
        let args = Args::parse(s.args, &raw).expect("valid");
        assert!(args.has_secret());
        assert!(!format!("{args:?}").contains(written), "{id}");
        let summary = s.summarize(&raw);
        assert!(
            summary.contains(SECRET_MASK) && !summary.contains(written),
            "{summary}"
        );
        if id.starts_with("triple") {
            continue; // eight bytes are not a Triple DES key
        }
        let debug = format!("{:?}", build(id, raw));
        assert!(
            !debug.contains("1111") && !debug.contains("17, 17"),
            "{debug}"
        );
        assert_eq!(
            refuse(
                id,
                json!({ "key": { "secret": "fill me in" }, "iv": "0001020304050607" })
            ),
            ArgsError::Missing { key: "key".into() }
        );
    }
}

proptest! {
    #[test]
    fn block64_round_trips(
        plain in prop::collection::vec(any::<u8>(), 0..80),
        key in prop::collection::vec(any::<u8>(), 56),
        iv in prop::collection::vec(any::<u8>(), 8),
        which in 0usize..3,
        key_len in 4usize..=56,
        mode in prop::sample::select(vec!["cbc", "ctr", "ecb"]),
        hexed: bool,
        junk in prop::collection::vec(any::<u8>(), 0..40),
    ) {
        let (enc, dec, key) = match which {
            0 => ("des-encrypt", "des-decrypt", &key[..8]),
            1 => (
                "triple-des-encrypt",
                "triple-des-decrypt",
                &key[..if key_len % 2 == 0 { 24 } else { 16 }],
            ),
            _ => ("blowfish-encrypt", "blowfish-decrypt", &key[..key_len]),
        };
        let wire = if hexed { "hex" } else { "raw" };
        let enc_args = json!({"key": hex(key), "iv": hex(&iv), "mode": mode, "output": wire});
        let sealed = run(enc, enc_args, &plain).expect("encrypts");
        let dec_args = json!({"key": hex(key), "iv": hex(&iv), "mode": mode, "input": wire});
        prop_assert_eq!(run(dec, dec_args.clone(), &sealed).expect("decrypts"), plain);
        // Arbitrary bytes into the decryptor: an error or bytes, never a panic.
        let _ = run(dec, dec_args, &junk);
    }
}

// ---- rc4 ---------------------------------------------------------------------

/// The key stream of `key` (hex) at `offset`, `len` bytes: RC4 of zeros.
fn rc4_stream(key: &str, offset: usize, len: usize) -> String {
    text(
        "rc4",
        json!({"key": key, "drop": offset, "output": "hex"}),
        &vec![0u8; len],
    )
}

/// RFC 6229 section 2 (confirmed against the RFC text): the key streams of the 40-, 64-, 128- and 256-bit keys
/// 0x0102…, at offsets 0, 16, 240, 768, 1536 and 4096 (reached with `drop`),
/// and of the 192-bit key c1091639… of the second table at offset 0.
#[test]
fn rc4_rfc6229_key_streams() {
    for (key, at0, at16, at240, at768, at1536, at4096) in [
        (
            "0102030405",
            "b2396305f03dc027ccc3524a0a1118a8",
            "6982944f18fc82d589c403a47a0d0919",
            "28cb1132c96ce286421dcaadb8b69eae",
            "eb62638d4f0ba1fe9fca20e05bf8ff2b",
            "d8729db41882259bee4f825325f5a130",
            "ff25b58995996707e51fbdf08b34d875",
        ),
        (
            "0102030405060708",
            "97ab8a1bf0afb96132f2f67258da15a8",
            "8263efdb45c4a18684ef87e6b19e5b09",
            "9636ebc9841926f4f7d1f362bddf6e18",
            "44173a103b6616c5d5ad1cee40c863d0",
            "8369e1a965610be887fbd0c79162aafb",
            "3fb46e2c8f0f068edce8cdcd7dfc5862",
        ),
        (
            "0102030405060708090a0b0c0d0e0f10",
            "9ac7cc9a609d1ef7b2932899cde41b97",
            "5248c4959014126a6e8a84f11d1a9e1c",
            "065902e4b620f6cc36c8589f66432f2b",
            "eccbe13de1fcc91c11a0b26c0bc8fa4d",
            "ffa0b514647ec04f6306b892ae661181",
            "a36a4c301ae8ac13610ccbc12256cacc",
        ),
        (
            "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20",
            "eaa6bd25880bf93d3f5d1e4ca2611d91",
            "cfa45c9f7e714b54bdfa80027cb14380",
            "114ae344ded71b35f2e60febad727fd8",
            "e7a7b9e9ec540d5ff43bdb12792d1b35",
            "3e34135c79db010200767651cf263073",
            "f3e4c0a2e02d1d01f7f0a74618af2b48",
        ),
    ] {
        assert_eq!(rc4_stream(key, 0, 32), format!("{at0}{at16}"), "{key}");
        for (offset, want) in [(240, at240), (768, at768), (1536, at1536), (4096, at4096)] {
            assert_eq!(rc4_stream(key, offset, 16), want, "{key} at {offset}");
        }
    }
    assert_eq!(
        rc4_stream("c109163908ebe51debb46227c6cc8b37641910833222772a", 0, 32),
        "54b64e6b5a20b5e2ec84593dc7989da7c135eee237a85465ff97dc03924f45ce"
    );
}

/// The examples of <https://en.wikipedia.org/wiki/RC4#Test_vectors>, with
/// the keys as text; RC4 undoes itself.
#[test]
fn rc4_text_keys_and_its_own_inverse() {
    for (key, plain, cipher) in [
        ("Key", "Plaintext", "bbf316e8d940af0ad3"),
        ("Wiki", "pedia", "1021bf0420"),
        ("Secret", "Attack at dawn", "45a01f645fc35b383552544b9bf5"),
    ] {
        let args = json!({"key": {"utf8": key}, "output": "hex"});
        assert_eq!(text("rc4", args, plain.as_bytes()), cipher);
        let back = json!({"key": {"utf8": key}, "input": "hex"});
        assert_eq!(text("rc4", back, cipher.as_bytes()), plain);
    }
    // CyberChef's RC4 Drop default (192 words) is a drop of 768 bytes.
    let dropped = rc4_stream("0102030405", 768, 16);
    assert_eq!(dropped, "eb62638d4f0ba1fe9fca20e05bf8ff2b");
}

#[test]
fn rc4_key_lengths_cap_cost_and_cancellation() {
    for len in [1, 2, 5, 16, 255, 256] {
        let key = hex(&vec![0xA5; len]);
        let sealed = run("rc4", json!({"key": key}), b"any length").expect("runs");
        assert_eq!(
            run("rc4", json!({"key": key}), &sealed).expect("runs"),
            b"any length"
        );
    }
    let e = refuse("rc4", json!({"key": ""}));
    assert_eq!(
        e.to_string(),
        "key: invalid key length: 0 bytes (RC4 takes 1 to 256 bytes)"
    );
    let e = refuse("rc4", json!({"key": hex(&[0xA5; 257])}));
    assert_eq!(e.key(), Some("key"));
    assert!(!e.to_string().contains("a5a5"), "{e}");
    assert_eq!(
        refuse("rc4", json!({"key": "01", "drop": -1})).key(),
        Some("drop")
    );
    assert_eq!(
        refuse("rc4", json!({"key": "01", "drop": (1 << 20) + 1})).key(),
        Some("drop")
    );
    build("rc4", json!({"key": "01", "drop": 1 << 20}));
    let op = build("rc4", json!({"key": "0102030405", "output": "hex"}));
    assert_eq!(op.apply_within(b"abcd", 8).expect("fits").len(), 8);
    assert_eq!(
        op.apply_within(b"abcd", 7),
        Err(OpError::OutputTooLarge { limit: 7 })
    );
    let dropping = build("rc4", json!({"key": "0102030405", "drop": 1 << 20}));
    assert!(dropping.cost(16).work > op.cost(16).work);
    assert!(op.cost(1 << 20).work > op.cost(16).work);
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    assert_eq!(
        dropping.run(b"", &cancelled(&flag)),
        Err(OpError::Cancelled)
    );
    // The key is secret and never printed.
    let debug = format!("{:?}", build("rc4", json!({"key": "1111111111"})));
    assert!(
        !debug.contains("1111") && !debug.contains("17, 17"),
        "{debug}"
    );
    let summary = spec("rc4").summarize(&json!({"key": "1111111111"}));
    assert!(
        summary.contains(SECRET_MASK) && !summary.contains("1111"),
        "{summary}"
    );
}

// ---- vigenere ----------------------------------------------------------------

/// The example of <https://en.wikipedia.org/wiki/Vigen%C3%A8re_cipher>
/// (ATTACKATDAWN under LEMON), and how case, other bytes and the key's
/// position behave; CyberChef's own pairs are in the case file.
#[test]
fn vigenere_known_answer_case_and_other_bytes() {
    assert_eq!(
        text("vigenere-encode", json!({"key": "LEMON"}), b"ATTACKATDAWN"),
        "LXFOPVEFRNHR"
    );
    assert_eq!(
        text("vigenere-decode", json!({"key": "lemon"}), b"LXFOPVEFRNHR"),
        "ATTACKATDAWN"
    );
    // Case is kept; spaces, punctuation and other bytes do not use up a key
    // letter; the key's case does not matter.
    assert_eq!(
        text(
            "vigenere-encode",
            json!({"key": "lEmOn"}),
            b"Attack at dawn!"
        ),
        "Lxfopv ef rnhr!"
    );
    assert_eq!(
        run("vigenere-encode", json!({"key": "b"}), b"a\xFF\xC3\xA9z").expect("runs"),
        b"b\xFF\xC3\xA9a"
    );
    for (key, said) in [
        ("", "key: no key entered: give one of letters"),
        ("abc1", "key: the key must consist only of letters"),
        ("é", "key: the key must consist only of letters"),
    ] {
        assert_eq!(
            refuse("vigenere-encode", json!({"key": key})).to_string(),
            said
        );
    }
    // The key is secret and never printed.
    let debug = format!("{:?}", build("vigenere-decode", json!({"key": "zebra"})));
    assert!(!debug.contains("zebra"), "{debug}");
    let summary = spec("vigenere-encode").summarize(&json!({"key": "zebra"}));
    assert!(
        summary.contains(SECRET_MASK) && !summary.contains("zebra"),
        "{summary}"
    );
    let op = build("vigenere-encode", json!({"key": "abc"}));
    assert_eq!(
        op.apply_within(b"abcd", 3),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- affine / atbash ---------------------------------------------------------

/// The example of <https://en.wikipedia.org/wiki/Affine_cipher>: AFFINE
/// CIPHER with a = 5, b = 8; a = 1 is a Caesar shift; `a` and `b` work
/// modulo 26.
#[test]
fn affine_known_answer_and_coefficients() {
    let args = json!({"a": 5, "b": 8});
    assert_eq!(
        text("affine-encode", args.clone(), b"AFFINE CIPHER"),
        "IHHWVC SWFRCP"
    );
    assert_eq!(
        text("affine-decode", args, b"IHHWVC SWFRCP"),
        "AFFINE CIPHER"
    );
    assert_eq!(
        text("affine-encode", json!({"a": 1, "b": 3}), b"Hello, xyz"),
        "Khoor, abc"
    );
    assert_eq!(
        text("affine-encode", json!({"a": 31, "b": 34}), b"affine"),
        text("affine-encode", json!({"a": 5, "b": 8}), b"affine")
    );
    assert_eq!(
        run("affine-decode", json!({"a": 3, "b": 1}), b"\xFF\x00b").expect("runs"),
        b"\xFF\x00a"
    );
    // `a` without an inverse modulo 26: refused, saying why.
    for a in [0, 2, 13, 26, 39, 52] {
        for id in ["affine-encode", "affine-decode"] {
            let e = refuse(id, json!({"a": a}));
            assert_eq!(e.key(), Some("a"), "{a}");
            assert!(e.to_string().contains("coprime to 26"), "{e}");
        }
    }
    for (a, b) in [(-1, 0), (1, -1)] {
        assert!(refuse("affine-encode", json!({"a": a, "b": b}))
            .key()
            .is_some());
    }
}

/// Atbash maps a ↔ z within each case and is its own inverse (the example
/// of <https://en.wikipedia.org/wiki/Atbash>, in Latin letters).
#[test]
fn atbash_known_answer_and_inverse() {
    assert_eq!(
        text("atbash", json!({}), b"abcxyz ABCXYZ 123"),
        "zyxcba ZYXCBA 123"
    );
    assert_eq!(text("atbash", json!({}), b"wizard"), "draziw");
    let bytes = b"\xFF\xFEmixed Bytes\x80";
    let once = run("atbash", json!({}), bytes).expect("runs");
    assert_eq!(run("atbash", json!({}), &once).expect("runs"), bytes);
    let op = build("atbash", json!({}));
    assert_eq!(
        op.apply_within(b"abcd", 3),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- rail-fence --------------------------------------------------------------

/// The example of <https://en.wikipedia.org/wiki/Rail_fence_cipher>
/// (WEAREDISCOVEREDRUNATONCE, three rails); characters, not bytes, move;
/// the offset counts modulo one zigzag period.
#[test]
fn rail_fence_known_answer_characters_and_offset() {
    let three = json!({"rails": 3});
    assert_eq!(
        text(
            "rail-fence-encode",
            three.clone(),
            b"WEAREDISCOVEREDRUNATONCE"
        ),
        "WECRUOERDSOEERNTNEAIVDAC"
    );
    assert_eq!(
        text("rail-fence-decode", three, b"WECRUOERDSOEERNTNEAIVDAC"),
        "WEAREDISCOVEREDRUNATONCE"
    );
    // A UTF-8 character moves whole.
    let mixed = "héllo wörld ✓".as_bytes();
    let sealed = run("rail-fence-encode", json!({"rails": 4}), mixed).expect("runs");
    assert!(std::str::from_utf8(&sealed).is_ok());
    assert_eq!(
        run("rail-fence-decode", json!({"rails": 4}), &sealed).expect("runs"),
        mixed
    );
    // Invalid UTF-8 is refused: moved byte by byte, \xC2 . \x80 would join
    // into one character and decoding would count other positions.
    for id in ["rail-fence-encode", "rail-fence-decode"] {
        assert_eq!(
            run(id, json!({"rails": 2}), b"ab\xC2c\x80"),
            Err(OpError::NotUtf8 { offset: 2 })
        );
    }
    // Offsets that differ by a whole period (2 · (rails − 1)) agree.
    for (o, p) in [(0, 6), (2, 8), (5, 1_000_001)] {
        let a = text(
            "rail-fence-encode",
            json!({"rails": 4, "offset": o}),
            b"12345678901234567890",
        );
        let b = text(
            "rail-fence-encode",
            json!({"rails": 4, "offset": p}),
            b"12345678901234567890",
        );
        assert_eq!(a, b, "{o} {p}");
    }
}

#[test]
fn rail_fence_refusals_cap_and_cancellation() {
    // Fewer characters than rails (CyberChef refuses that too, empty input
    // included).
    assert_eq!(
        fails("rail-fence-encode", json!({"rails": 3}), "ab".as_bytes()),
        "the text has 2 characters, fewer than the 3 rails; it ends at byte 2"
    );
    assert_eq!(
        fails("rail-fence-decode", json!({"rails": 3}), "éé".as_bytes()),
        "the text has 2 characters, fewer than the 3 rails; it ends at byte 4"
    );
    assert!(run("rail-fence-encode", json!({}), b"").is_err());
    assert_eq!(
        text("rail-fence-encode", json!({"rails": 3}), b"abc"),
        "abc"
    );
    for (args, key) in [
        (json!({"rails": 1}), "rails"),
        (json!({"rails": (1 << 20) + 1}), "rails"),
        (json!({"offset": -1}), "offset"),
    ] {
        assert_eq!(refuse("rail-fence-encode", args).key(), Some(key));
    }
    let op = build("rail-fence-decode", json!({"rails": 2}));
    assert_eq!(
        op.apply_within(b"abcd", 3),
        Err(OpError::OutputTooLarge { limit: 3 })
    );
    assert!(op.cost(1 << 20).memory >= 1 << 20);
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    // A large fence with many rails stays linear: 200 KiB over 100,000 rails.
    let big = vec![b'x'; 200 * 1024];
    let wide = build("rail-fence-encode", json!({"rails": 100_000}));
    assert_eq!(wide.apply(&big).expect("runs").len(), big.len());
}

// ---- a1z26 -------------------------------------------------------------------

/// A1Z26 from its definition (a = 1 … z = 26); CyberChef's own pairs are in
/// the case file.
#[test]
fn a1z26_known_answer_delimiters_and_strictness() {
    assert_eq!(
        text("a1z26-encode", json!({}), b"Hello, World! 42"),
        "8 5 12 12 15 23 15 18 12 4"
    );
    assert_eq!(text("a1z26-encode", json!({}), b"123 !"), "");
    assert_eq!(
        text("a1z26-encode", json!({"delimiter": "\\r\\n"}), b"abz"),
        "1\r\n2\r\n26"
    );
    assert_eq!(
        text("a1z26-decode", json!({"delimiter": ","}), b"8,5,12,12,15"),
        "hello"
    );
    // Whitespace around a number, leading zeros and a plus sign are read.
    assert_eq!(
        text("a1z26-decode", json!({}), b"08 +5 12 12 15\n"),
        "hello"
    );
    assert_eq!(text("a1z26-decode", json!({}), b""), "");
    // Not a whole number from 1 to 26: refused with where the piece starts.
    for (input, at) in [
        (&b"1 0x1a"[..], 2),
        (b"1 2.5", 2),
        (b"27", 0),
        (b"0", 0),
        (b"1  2", 2),
        (b"1 99999999999999999999999", 2),
        (b"\xFF", 0),
    ] {
        assert_eq!(
            fails("a1z26-decode", json!({}), input),
            format!("all numbers must be between 1 and 26; this piece is not one at byte {at}"),
        );
    }
    assert_eq!(
        refuse("a1z26-encode", json!({"delimiter": ""})).key(),
        Some("delimiter")
    );
    let op = build("a1z26-encode", json!({}));
    assert_eq!(op.apply_within(b"zz", 5).expect("fits"), b"26 26");
    assert_eq!(
        op.apply_within(b"zz", 4),
        Err(OpError::OutputTooLarge { limit: 4 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
}

// ---- bacon -------------------------------------------------------------------

/// Bacon's cipher from its definition, in both alphabets; CyberChef's own
/// pairs (every alphabet, translation and inversion) are in the case file.
#[test]
fn bacon_alphabets_translations_and_reading() {
    // Standard: I = J (01000), U = V (10011); W follows at 10100.
    assert_eq!(
        text("bacon-encode", json!({}), b"IJUVW"),
        "01000 01000 10011 10011 10100"
    );
    assert_eq!(
        text("bacon-encode", json!({"alphabet": "complete"}), b"IJUVW"),
        "01000 01001 10100 10101 10110"
    );
    assert_eq!(
        text(
            "bacon-encode",
            json!({"translation": "letters", "invert": true}),
            b"ab"
        ),
        "BBBBB BBBBA"
    );
    // Other bytes are dropped, or kept in place; a 0 or 1 in the text is a
    // symbol too, as in CyberChef.
    assert_eq!(text("bacon-encode", json!({}), b"a, 1!\xFF"), "00000");
    assert_eq!(
        text("bacon-encode", json!({"keep_extra": true}), b"a, 1!"),
        "00000, 1!"
    );
    assert_eq!(
        text(
            "bacon-encode",
            json!({"keep_extra": true, "invert": true, "translation": "letters"}),
            b"a 0"
        ),
        "BBBBB B"
    );
    // Reading: digits, A/B, case and first letters; a short last group is
    // dropped; a code past the alphabet is `?`.
    assert_eq!(text("bacon-decode", json!({}), b"00111 1111"), "H");
    assert_eq!(text("bacon-decode", json!({}), b"11111"), "?");
    assert_eq!(
        text(
            "bacon-decode",
            json!({"alphabet": "complete"}),
            b"11001 11010"
        ),
        "Z?"
    );
    assert_eq!(
        text(
            "bacon-decode",
            json!({"translation": "letters"}),
            b"aaBBb x"
        ),
        "H"
    );
    assert_eq!(
        text(
            "bacon-decode",
            json!({"translation": "case"}),
            b"heLLo, World"
        ),
        "GR"
    );
    assert_eq!(
        text(
            "bacon-decode",
            json!({"translation": "first_letter"}),
            b"apple Nut zoo\tmoon\nOrca"
        ),
        "O"
    );
    let op = build("bacon-encode", json!({}));
    assert_eq!(op.apply_within(b"ab", 11).expect("fits").len(), 11);
    assert_eq!(
        op.apply_within(b"ab", 10),
        Err(OpError::OutputTooLarge { limit: 10 })
    );
    let flag = AtomicBool::new(true);
    assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
    let dec = build("bacon-decode", json!({}));
    assert_eq!(
        dec.run(b"00000", &cancelled(&flag)),
        Err(OpError::Cancelled)
    );
}

proptest! {
    #[test]
    fn classical_ciphers_round_trip(
        input in prop::collection::vec(any::<u8>(), 0..200),
        key in "[a-zA-Z]{1,12}",
        a in prop::sample::select(vec![1i64, 3, 5, 7, 9, 11, 15, 17, 19, 21, 23, 25, 27, 1003]),
        b in 0i64..100,
        rails in 2i64..12,
        offset in 0i64..40,
        drop in 0i64..600,
        rc4_key in prop::collection::vec(any::<u8>(), 1..40),
    ) {
        let back = |enc: &str, dec: &str, args: Value| -> Vec<u8> {
            let sealed = run(enc, args.clone(), &input).expect("encodes");
            run(dec, args, &sealed).expect("decodes")
        };
        prop_assert_eq!(back("vigenere-encode", "vigenere-decode", json!({"key": key})), input.clone());
        prop_assert_eq!(back("affine-encode", "affine-decode", json!({"a": a, "b": b})), input.clone());
        prop_assert_eq!(back("atbash", "atbash", json!({})), input.clone());
        prop_assert_eq!(
            back("rc4", "rc4", json!({"key": hex(&rc4_key), "drop": drop})),
            input.clone()
        );
        // The rail fence moves characters: the input as text.
        let text = String::from_utf8_lossy(&input).into_owned().into_bytes();
        let fence = json!({"rails": rails, "offset": offset});
        match run("rail-fence-encode", fence.clone(), &text) {
            Ok(sealed) => {
                prop_assert_eq!(sealed.len(), text.len());
                prop_assert_eq!(run("rail-fence-decode", fence.clone(), &sealed).expect("decodes"), text);
            }
            Err(e) => prop_assert!(e.to_string().contains("fewer than the"), "{}", e),
        }
        if let Err(bad) = std::str::from_utf8(&input) {
            prop_assert_eq!(
                run("rail-fence-encode", fence, &input),
                Err(OpError::NotUtf8 { offset: bad.valid_up_to() })
            );
        }
        // A1Z26 and Bacon keep only the letters: lower case, and upper case
        // in the complete alphabet, come back.
        let letters: Vec<u8> = input.iter().copied().filter(u8::is_ascii_alphabetic).collect();
        let numbers = run("a1z26-encode", json!({"delimiter": "\\n"}), &input).expect("encodes");
        prop_assert_eq!(
            run("a1z26-decode", json!({"delimiter": "\\n"}), &numbers).expect("decodes"),
            letters.to_ascii_lowercase()
        );
        for translation in ["digits", "letters"] {
            let args = json!({"alphabet": "complete", "translation": translation});
            let sealed = run("bacon-encode", args.clone(), &letters).expect("encodes");
            prop_assert_eq!(
                run("bacon-decode", args, &sealed).expect("decodes"),
                letters.to_ascii_uppercase()
            );
        }
        // Arbitrary bytes into every decoder: bytes or an error, never a panic.
        for (id, args) in [
            ("a1z26-decode", json!({})),
            ("bacon-decode", json!({"translation": "first_letter"})),
            ("bacon-decode", json!({"translation": "case", "invert": true})),
            ("rail-fence-decode", json!({"rails": rails, "offset": offset})),
        ] {
            let _ = run(id, args, &input);
        }
    }
}

/// TX-INT2 regression: `json-minify` now passes an empty input through
/// (CyberChef), but `jwt-sign` with a JSON payload still refuses to sign an
/// empty or blank one, with the error JSON parsing gave before; a raw
/// payload may be empty.
#[test]
fn jwt_sign_refuses_an_empty_json_payload() {
    let key = json!({"key": {"utf8": "k"}});
    for (input, offset) in [(&b""[..], 0), (&b" \n"[..], 2)] {
        assert_eq!(
            run("jwt-sign", key.clone(), input),
            Err(OpError::Json(crate::ops::JsonError::Syntax {
                offset,
                reason: "expected a value",
            })),
            "{input:?}"
        );
    }
    assert_eq!(run("json-minify", json!({}), b""), Ok(Vec::new()));
    let raw = json!({"key": {"utf8": "k"}, "payload": "raw"});
    assert!(run("jwt-sign", raw, b"").is_ok());
}

/// TX-T2R: the 64-bit CTR counter differs from CyberChef's where the low 32
/// bits wrap; every DES, Triple DES and Blowfish operation says so, and the
/// difference is the one described (IV 00000000ffffffff: the second block
/// is E(0000000100000000), CyberChef's E(0)).
#[test]
fn block64_ctr_descriptions_name_the_cyberchef_difference() {
    for id in [
        "des-encrypt",
        "des-decrypt",
        "triple-des-encrypt",
        "triple-des-decrypt",
        "blowfish-encrypt",
        "blowfish-decrypt",
    ] {
        let d = spec(id).description;
        assert!(
            d.contains("differs from CyberChef") && d.contains("00000000ffffffff"),
            "{id}"
        );
    }
    let key = "0123456789abcdef";
    let ctr = text(
        "des-encrypt",
        json!({"key": key, "iv": "00000000ffffffff", "mode": "ctr", "input": "hex", "output": "hex"}),
        b"00000000000000000000000000000000",
    );
    let ecb = |block: &str| {
        text(
            "des-encrypt",
            json!({"key": key, "iv": "", "mode": "ecb_no_padding", "input": "hex", "output": "hex"}),
            block.as_bytes(),
        )
    };
    assert_eq!(
        ctr,
        format!("{}{}", ecb("00000000ffffffff"), ecb("0000000100000000"))
    );
    assert_ne!(&ctr[16..], ecb("0000000000000000"));
}
