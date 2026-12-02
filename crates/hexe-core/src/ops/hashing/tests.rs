//! Tests of the hashing group.
//!
//! Known answers come from outside: RFC 1321 (MD5), RFC 3174 (SHA-1),
//! FIPS 180-4 (SHA-2) and FIPS 202 (SHA-3) examples, the Keccak team's
//! known-answer tests, the RIPEMD authors' vectors, RFC 2202 and RFC 4231
//! (HMAC), NIST's HMAC-SHA3 examples, the CRC-32 check value, the bcrypt
//! vectors published with the `bcrypt` crate, jBCrypt and Openwall, RFC 7914
//! (scrypt) and RFC 9106 (Argon2). CyberChef's own pairs are quoted as data
//! in `testdata/cyberchef/hashing.toml`.

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;
use serde_json::{json, Value};

use super::{algo, argon2, bcrypt, hmac, kdf, scrypt};
use crate::ops::{lookup, ArgsError, Cost, OpCx, OpError, OpRegistry, Operation};
use crate::recipe::{
    op_from_toml_table, Profile, Recipe, RecipeError, RecipeOp, RunLimits, RunStatus,
};

// ---- helpers -------------------------------------------------------------

/// Keys and salts are required arguments: they have no default. Where a test
/// here does not name one, the empty value is given explicitly (which is what
/// the test means by leaving it out).
fn given(id: &str, args: Value) -> Value {
    let Value::Object(mut map) = args else {
        return args;
    };
    for arg in lookup(id)
        .expect("registered")
        .args
        .iter()
        .filter(|a| a.required)
    {
        map.entry(arg.key)
            .or_insert_with(|| Value::String(String::new()));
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

fn built(id: &str, args: Value) -> Box<dyn Operation> {
    let args = given(id, args);
    (lookup(id).expect("registered").build)(&args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(id: &str, args: Value) -> ArgsError {
    let args = given(id, args);
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

fn text(id: &str, args: Value, input: &[u8]) -> String {
    String::from_utf8(built(id, args).apply(input).expect("applies")).expect("text")
}

fn digest(id: &str, input: &[u8]) -> String {
    text(id, json!({}), input)
}

fn sized(id: &str, size: &str, input: &[u8]) -> String {
    text(id, json!({ "size": size }), input)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A one-step recipe.
fn one(op: &str, args: Value) -> Recipe {
    let mut r = Recipe::new("t");
    r.operations
        .push(RecipeOp::new(op).with_args(given(op, args)));
    r
}

/// Which budget refuses the one-step recipe under `profile`, if any.
fn too_costly(op: &str, args: Value, profile: Profile) -> Option<&'static str> {
    match one(op, args).build(OpRegistry::builtin(), profile) {
        Ok(_) => None,
        Err(errors) => match errors.first() {
            RecipeError::TooCostly { what, .. } => Some(what),
            // Key derivation is refused outright outside the workbench.
            RecipeError::NotAllowed { .. } => Some("class"),
            other => panic!("{op}: {other}"),
        },
    }
}

// ---- the digests that were here before ------------------------------------

#[test]
fn md5_rfc1321() {
    assert_eq!(digest("md5", b""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(digest("md5", b"abc"), "900150983cd24fb0d6963f7d28e17f72");
}

#[test]
fn sha1_rfc3174() {
    assert_eq!(
        digest("sha1", b"abc"),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        digest("sha1", b""),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
}

#[test]
fn sha256_fips180() {
    assert_eq!(
        digest("sha256", b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        digest("sha256", b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn sha512_fips180() {
    assert_eq!(
        digest("sha512", b"abc"),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
         2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
}

// ---- SHA-2: FIPS 180-4 examples ("abc", NIST CSRC example values) -----------

#[test]
fn sha224_fips180() {
    assert_eq!(
        digest("sha224", b"abc"),
        "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"
    );
    assert_eq!(
        digest("sha224", b""),
        "d14a028c2a3a2bc9476102bb288234c415a2b01f828ea62ac5b3e42f"
    );
}

#[test]
fn sha384_fips180() {
    assert_eq!(
        digest("sha384", b"abc"),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed\
         8086072ba1e7cc2358baeca134c825a7"
    );
}

#[test]
fn sha512_224_and_sha512_256_fips180() {
    assert_eq!(
        digest("sha512-224", b"abc"),
        "4634270f707b6a54daae7530460842e20e37ed265ceee9a43e8924aa"
    );
    assert_eq!(
        digest("sha512-256", b"abc"),
        "53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23"
    );
}

// ---- SHA-3: FIPS 202 examples (NIST CSRC example values, "" and "abc") -------

#[test]
fn sha3_fips202() {
    assert_eq!(
        sized("sha3", "224", b"abc"),
        "e642824c3f8cf24ad09234ee7d3c766fc9a3a5168d0c94ad73b46fdf"
    );
    assert_eq!(
        sized("sha3", "224", b""),
        "6b4e03423667dbb73b6e15454f0eb1abd4597f9a1b078e3f5b5a6bc7"
    );
    assert_eq!(
        sized("sha3", "256", b"abc"),
        "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
    );
    assert_eq!(
        sized("sha3", "256", b""),
        "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
    );
    assert_eq!(
        sized("sha3", "384", b"abc"),
        "ec01498288516fc926459f58e2c6ad8df9b473cb0fc08c2596da7cf0e49be4b2\
         98d88cea927ac7f539f1edf228376d25"
    );
    let abc512 = "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e\
                  10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0";
    assert_eq!(sized("sha3", "512", b"abc"), abc512);
    // 512 is the default size (CyberChef's).
    assert_eq!(digest("sha3", b"abc"), abc512);
}

// ---- Keccak: the Keccak team's known answers for the empty message ----------
// (ShortMsgKAT_224/256/384/512.txt, Len = 0)

#[test]
fn keccak_team_known_answers() {
    assert_eq!(
        sized("keccak", "224", b""),
        "f71837502ba8e10837bdd8d365adb85591895602fc552b48b7390abd"
    );
    assert_eq!(
        sized("keccak", "256", b""),
        "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
    );
    assert_eq!(
        sized("keccak", "384", b""),
        "2c23146a63a29acf99e73b88f8c24eaa7dc60aa771780ccc006afbfa8fe2479b\
         2dd2b21362337441ac12b515911957ff"
    );
    let empty512 = "0eab42de4c3ceb9235fc91acffe746b29c29a8c366b7c60e4e67c466f36a4304\
                    c00fa9caf9d87976ba469bcbe06713b435f091ef2769fb160cdab33d3670680e";
    assert_eq!(sized("keccak", "512", b""), empty512);
    assert_eq!(digest("keccak", b""), empty512);
    // Keccak-256 is not SHA3-256: the padding differs.
    assert_ne!(sized("keccak", "256", b""), sized("sha3", "256", b""));
}

// ---- RIPEMD: the authors' vectors (Dobbertin, Bosselaers, Preneel) ----------

#[test]
fn ripemd_authors_vectors() {
    assert_eq!(
        sized("ripemd", "160", b""),
        "9c1185a5c5e9fc54612808977ee8f548b2258d31"
    );
    assert_eq!(
        sized("ripemd", "160", b"abc"),
        "8eb208f7e05d987a9b044a8e98c6b087f15a0bfc"
    );
    assert_eq!(
        sized("ripemd", "160", b"message digest"),
        "5d0689ef49d2fae572b881b123a85ffa21595f36"
    );
    assert_eq!(
        sized("ripemd", "128", b"abc"),
        "c14a12199c66e4ba84636b0f69144c77"
    );
    assert_eq!(
        sized("ripemd", "256", b"abc"),
        "afbd6e228b9d8cbbcef5ca2d03e6dba10ac0bc7dcbe4680e1e42d2e975459b65"
    );
    let abc320 = "de4c01b3054f8930a79d09ae738e92301e5a17085beffdc1b8d116713e74f82fa942d64cdbc4682d";
    assert_eq!(sized("ripemd", "320", b"abc"), abc320);
    // 320 is the default size (CyberChef's).
    assert_eq!(digest("ripemd", b"abc"), abc320);
}

// ---- HMAC --------------------------------------------------------------------

fn mac(hash: &str, key: &[u8], input: &[u8]) -> String {
    text(
        "hmac",
        json!({ "hash": hash, "key": { "hex": hex(key) } }),
        input,
    )
}

#[test]
fn hmac_rfc2202() {
    // Test case 1: MD5 with 16 bytes of 0x0b, SHA-1 with 20.
    assert_eq!(
        mac("md5", &[0x0b; 16], b"Hi There"),
        "9294727a3638bb1c13f48ef8158bfc9d"
    );
    assert_eq!(
        mac("sha1", &[0x0b; 20], b"Hi There"),
        "b617318655057264e28bc0b6fb378c8ef146be00"
    );
    // Test case 2.
    let what = b"what do ya want for nothing?";
    assert_eq!(
        mac("md5", b"Jefe", what),
        "750c783e6ab0b503eaa86e310a5db738"
    );
    assert_eq!(
        mac("sha1", b"Jefe", what),
        "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
    );
}

#[test]
fn hmac_rfc4231() {
    // Test case 1.
    let key = [0x0b; 20];
    assert_eq!(
        mac("sha224", &key, b"Hi There"),
        "896fb1128abbdf196832107cd49df33f47b4b1169912ba4f53684b22"
    );
    assert_eq!(
        mac("sha256", &key, b"Hi There"),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        mac("sha384", &key, b"Hi There"),
        "afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59c\
         faea9ea9076ede7f4af152e8b2fa9cb6"
    );
    assert_eq!(
        mac("sha512", &key, b"Hi There"),
        "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cde\
         daa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"
    );
    // Test case 2: a key shorter than the output.
    assert_eq!(
        mac("sha256", b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    // Test case 6: a key longer than the block (hashed first).
    assert_eq!(
        mac(
            "sha256",
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

/// NIST's HMAC-SHA3 example values (csrc.nist.gov, "HMAC_SHA3-224.pdf" …
/// "HMAC_SHA3-512.pdf", the "keylen < blocklen" samples): the key is the
/// bytes 00, 01, 02 … of the digest's own length.
#[test]
fn hmac_sha3_nist_examples() {
    let key: Vec<u8> = (0u8..64).collect();
    let message = b"Sample message for keylen<blocklen";
    assert_eq!(
        mac("sha3_224", &key[..28], message),
        "332cfd59347fdb8e576e77260be4aba2d6dc53117b3bfb52c6d18c04"
    );
    assert_eq!(
        mac("sha3_256", &key[..32], message),
        "4fe8e202c4f058e8dddc23d8c34e467343e23555e24fc2f025d598f558f67205"
    );
    assert_eq!(
        mac("sha3_384", &key[..48], message),
        "d588a3c51f3f2d906e8298c1199aa8ff6296218127f6b38a90b6afe2c5617725\
         bc99987f79b22a557b6520db710b7f42"
    );
    assert_eq!(
        mac("sha3_512", &key[..64], message),
        "4efd629d6c71bf86162658f29943b1c308ce27cdfa6db0d9c3ce81763f9cbce5\
         f7ebe9868031db1a8f8eb7b6b95e5c5e3f657a8996c86a2f6527e307f0213196"
    );
}

#[test]
fn hmac_every_hash_builds_and_gives_its_digest_length() {
    let lengths = [
        ("md5", 16),
        ("sha1", 20),
        ("sha224", 28),
        ("sha256", 32),
        ("sha384", 48),
        ("sha512", 64),
        ("sha512_224", 28),
        ("sha512_256", 32),
        ("sha3_224", 28),
        ("sha3_256", 32),
        ("sha3_384", 48),
        ("sha3_512", 64),
        ("keccak224", 28),
        ("keccak256", 32),
        ("keccak384", 48),
        ("keccak512", 64),
        ("ripemd128", 16),
        ("ripemd160", 20),
        ("ripemd256", 32),
        ("ripemd320", 40),
    ];
    assert_eq!(hmac::HASHES.len(), lengths.len());
    assert_eq!(algo::NAMED.len(), lengths.len());
    for choice in hmac::HASHES {
        // Every choice is an algorithm, and the right one.
        let algorithm = algo::Algo::named(choice.value).expect(choice.value);
        let (_, len) = lengths
            .iter()
            .find(|(name, _)| *name == choice.value)
            .expect(choice.value);
        let args = json!({ "hash": choice.value, "key": { "utf8": "k" }, "output": "raw" });
        let raw = built("hmac", args).apply(b"m").expect("applies");
        assert_eq!(raw.len(), *len, "{}", choice.value);
        // The plain digest has the same length, and hex is twice it.
        let cx = OpCx::capped(1024);
        assert_eq!(algorithm.digest(b"m", &cx).expect("digest").len(), *len);
        assert_eq!(mac(choice.value, b"k", b"m"), hex(&raw), "{}", choice.value);
    }
    // The default hash is SHA-256, and an empty key is a key.
    assert_eq!(
        digest("hmac", b""),
        "b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad"
    );
}

#[test]
fn the_keys_are_secret_and_never_shown() {
    for (id, key) in [("hmac", "key"), ("argon2", "key")] {
        let spec = lookup(id).expect("registered");
        let arg = spec.args.iter().find(|a| a.key == key).expect("the key");
        assert!(arg.secret, "{id}");
        // A bad key is refused by position, never quoted.
        let err = refused(id, json!({ key: { "hex": "c0ffee-not-hex" } }));
        assert_eq!(err.key(), Some(key));
        assert!(!err.to_string().contains("c0ffee"), "{err}");
        // A withheld key does not build.
        assert_eq!(
            refused(id, json!({ key: { "secret": "the key" } })),
            ArgsError::Missing { key: key.into() }
        );
        // Nor does the built operation print it.
        let op = built(id, json!({ key: { "utf8": "hunter2hunter2" } }));
        let shown = format!("{op:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("68756e746572"),
            "{shown}"
        );
        // The collapsed row masks it.
        let row = spec.summarize(&json!({ key: { "utf8": "hunter2hunter2" } }));
        assert!(!row.contains("hunter2"), "{row}");
    }
}

// ---- CRC-32 ------------------------------------------------------------------

#[test]
fn crc32_check_value() {
    // The catalogue's check value for CRC-32/ISO-HDLC ("123456789").
    assert_eq!(digest("crc32", b"123456789"), "cbf43926");
    assert_eq!(digest("crc32", b""), "00000000");
    // CyberChef, CRCChecksum.mjs "CRC-32: all bytes" (bytes 00..ff).
    let all: Vec<u8> = (0u8..=255).collect();
    assert_eq!(digest("crc32", &all), "29058c73");
    // CyberChef's names for it resolve here.
    for name in ["CRC-32", "CRC Checksum", "crc32"] {
        assert_eq!(
            crate::ops::resolve_builtin(name).map(|s| s.id),
            Some("crc32")
        );
    }
}

// ---- long inputs and cancellation ----------------------------------------------

#[test]
fn a_long_input_hashes_in_chunks_and_can_be_cancelled() {
    // FIPS 180-4 / RIPEMD authors: one million "a".
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        sized("ripemd", "160", &million),
        "52783243c1697bdbe16d37f97f68f08325dc1528"
    );
    assert_eq!(
        digest("sha224", &million),
        "20794655980c91d8bbb4c1ea97618a4bf03f42581948b2ee4ee7ad67"
    );
    let cancel = AtomicBool::new(true);
    let cx = OpCx {
        limit: 1024,
        cancel: &cancel,
        deadline: None,
        memory: crate::ops::NO_MEMORY_BUDGET,
    };
    for (id, args) in [
        ("sha224", json!({})),
        ("sha3", json!({})),
        ("ripemd", json!({})),
        ("hmac", json!({})),
        ("crc32", json!({})),
        (
            "bcrypt",
            json!({ "salt": "000102030405060708090a0b0c0d0e0f", "cost": 4 }),
        ),
        ("scrypt", json!({ "salt": "00", "log_n": 1 })),
        (
            "argon2",
            json!({ "salt": "0001020304050607", "memory_kib": 8 }),
        ),
    ] {
        assert_eq!(
            built(id, args).run(&million, &cx),
            Err(OpError::Cancelled),
            "{id}"
        );
    }
}

#[test]
fn the_output_cap_is_enforced_before_any_work() {
    for (id, args, len) in [
        ("sha384", json!({}), 96),
        ("sha3", json!({ "size": "224" }), 56),
        ("keccak", json!({}), 128),
        ("ripemd", json!({ "size": "128" }), 32),
        ("hmac", json!({}), 64),
        ("hmac", json!({ "output": "raw" }), 32),
        ("crc32", json!({}), 8),
        (
            "bcrypt",
            json!({ "salt": "000102030405060708090a0b0c0d0e0f", "cost": 4 }),
            60,
        ),
        ("scrypt", json!({ "salt": "00", "log_n": 1, "r": 1 }), 128),
        (
            "scrypt",
            json!({ "salt": "00", "log_n": 1, "r": 1, "output": "raw", "key_length": 33 }),
            33,
        ),
        (
            "argon2",
            json!({ "salt": "0001020304050607", "memory_kib": 8, "passes": 1, "output": "hex" }),
            64,
        ),
        (
            "argon2",
            json!({ "salt": "0001020304050607", "memory_kib": 8, "passes": 1, "output": "raw" }),
            32,
        ),
        (
            // "$argon2i$v=19$m=8,t=1,p=1$" + 11 + "$" + 43.
            "argon2",
            json!({ "salt": "0001020304050607", "memory_kib": 8, "passes": 1 }),
            81,
        ),
    ] {
        let op = built(id, args);
        assert_eq!(
            op.apply_within(b"x", len).map(|out| out.len()),
            Ok(len),
            "{id}"
        );
        assert_eq!(
            op.apply_within(b"x", len - 1),
            Err(OpError::OutputTooLarge { limit: len - 1 }),
            "{id}"
        );
    }
}

// ---- bcrypt ------------------------------------------------------------------

/// bcrypt's Base64 (`./A-Za-z0-9`, no padding), for reading a vector's salt.
fn bcrypt_salt(text: &str) -> Vec<u8> {
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    use base64::Engine;
    let config = GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireNone);
    GeneralPurpose::new(&base64::alphabet::BCRYPT, config)
        .decode(text)
        .expect("a bcrypt salt")
}

/// Hashes `password` with the cost and salt of a published hash string and
/// expects the same string. `$2a$` and `$2b$` compute the same hash for
/// these passwords (they differ only in how implementations before 2014
/// counted lengths over 255 bytes); hexe always writes `$2b$`.
fn bcrypt_vector(password: &[u8], published: &str) {
    let cost: i64 = published[4..6].parse().expect("cost");
    let salt = bcrypt_salt(&published[7..29]);
    assert_eq!(salt.len(), 16);
    let ours = text(
        "bcrypt",
        json!({ "cost": cost, "salt": { "hex": hex(&salt) } }),
        password,
    );
    assert_eq!(ours, format!("$2b${}", &published[4..]), "{published}");
}

#[test]
fn bcrypt_published_vectors() {
    // Published with the `bcrypt` crate (its lib.rs tests): generated by
    // Python's bcrypt ($2b$), by node and by an online tool ($2a$).
    bcrypt_vector(
        b"correctbatteryhorsestapler",
        "$2b$04$EGdrhbKUv8Oc9vGiXX0HQOxSg445d458Muh7DAHskb6QbtCvdxcie",
    );
    bcrypt_vector(
        b"correctbatteryhorsestapler",
        "$2a$04$n4Uy0eSnMfvnESYL.bLwuuj0U/ETSsoTpRT9GVk5bektyVVa5xnIi",
    );
    bcrypt_vector(
        b"password",
        "$2a$04$UuTkLRZZ6QofpDOlMz32MuuxEHA43WOemOYHPz6.SjsVsyO1tDU96",
    );
    // jBCrypt's TestBCrypt.java (the vectors OpenBSD's bcrypt agrees with).
    bcrypt_vector(
        b"",
        "$2a$06$DCq7YPn5Rq63x1Lad4cll.TV4S6ytwfsfvkgY8jIucDrjc8deX1s.",
    );
    bcrypt_vector(
        b"a",
        "$2a$06$m0CrhHm10qJ3lXRY.5zDGO3rS2KdeeWLuGmsfGlMfOxih58VYVfxe",
    );
    // Openwall crypt_blowfish's test vectors.
    bcrypt_vector(
        b"U*U",
        "$2a$05$CCCCCCCCCCCCCCCCCCCCC.E5YPO9kmyuRGyh0XouQYb4YMJKvyOeW",
    );
}

#[test]
fn bcrypt_hashes_the_first_72_bytes_of_password_plus_nul() {
    // Openwall crypt_blowfish: the 72-byte password with a tail that must
    // not change the hash.
    let long = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\
                 chars after 72 are ignored";
    let published = "$2a$05$abcdefghijklmnopqrstuu5s2v8.iXieOjg/.AySBTTZIIVFJeBui";
    bcrypt_vector(long, published);
    bcrypt_vector(&long[..72], published);

    let args = json!({ "cost": 4, "salt": "000102030405060708090a0b0c0d0e0f" });
    let hash = |password: &[u8]| text("bcrypt", args.clone(), password);
    // Bytes past the 72nd are ignored …
    assert_eq!(hash(&[b'a'; 72]), hash(&[b'a'; 73]));
    assert_eq!(hash(&[b'a'; 72]), hash(&[b'a'; 500]));
    // … and the 72nd is not.
    assert_ne!(hash(&[b'a'; 71]), hash(&[b'a'; 72]));
    // A NUL inside the input is a byte like any other (bcryptjs; a C
    // `crypt()` would stop at it), and so is a byte that is not UTF-8.
    assert_ne!(hash(b"a\0b"), hash(b"a"));
    assert_ne!(hash(b"a\0b"), hash(b"a\0c"));
    assert_ne!(hash(b"\xff"), hash(b"\xfe"));
    // The string: `$2b$`, two cost digits, `$`, 22 + 31 characters.
    let out = hash(b"pw");
    assert_eq!(out.len(), 60);
    assert!(out.starts_with("$2b$04$..CA.uOD/eaGAOmJB.yMBu"), "{out}");
}

#[test]
fn bcrypt_refuses_a_missing_or_wrong_salt_and_a_cost_out_of_range() {
    // No salt: the operation builds (it can be added to a recipe first) and
    // refuses to run, saying how to supply one.
    let err = built("bcrypt", json!({}))
        .apply(b"pw")
        .expect_err("no salt");
    let OpError::Args(args) = &err else {
        panic!("{err}")
    };
    assert_eq!(args.key(), Some("salt"));
    assert_eq!(
        err.to_string(),
        "salt: no salt: supply exactly 16 bytes, e.g. salt = { hex = \"…\" } or \
         { utf8 = \"…\" } (nothing is drawn at random when the recipe runs)"
    );
    // A salt of the wrong length is refused at build, by name.
    let err = refused("bcrypt", json!({ "salt": "00010203" }));
    assert_eq!(err.key(), Some("salt"));
    assert_eq!(
        err.to_string(),
        "salt: bcrypt needs exactly 16 bytes of salt, not 4"
    );
    assert_eq!(
        refused("bcrypt", json!({ "salt": { "utf8": "seventeen bytes!!" } })).key(),
        Some("salt")
    );
    // Cost 4..=15 (16 is over what one uncancellable call may take).
    let salt = "000102030405060708090a0b0c0d0e0f";
    for cost in [3, 16, 17, 31, -1] {
        let err = refused("bcrypt", json!({ "cost": cost, "salt": salt }));
        assert_eq!(err.key(), Some("cost"), "{cost}");
    }
    assert_eq!(bcrypt::MAX_COST, 15);
    built("bcrypt", json!({ "cost": 15, "salt": salt }));
}

#[test]
fn bcrypt_cost_is_declared_and_refused_by_the_small_profiles() {
    let salt = "000102030405060708090a0b0c0d0e0f";
    let at = |cost: i64| json!({ "cost": cost, "salt": salt });
    // 2^cost × 1024 units (design note §2), whatever the password.
    assert_eq!(
        built("bcrypt", at(10)).cost(0),
        Cost {
            work: 1 << 20,
            memory: 0
        }
    );
    assert_eq!(bcrypt::work(16), 1 << 26);
    assert_eq!(
        built("bcrypt", at(4)).cost(1 << 30),
        built("bcrypt", at(4)).cost(0)
    );
    // Sample (2^20 units a run): the default cost 10 is exactly its budget
    // and builds; cost 11 does not.
    assert_eq!(
        too_costly("bcrypt", json!({}), Profile::Sample),
        Some("class")
    );
    assert_eq!(too_costly("bcrypt", at(10), Profile::Sample), Some("class"));
    assert_eq!(too_costly("bcrypt", at(11), Profile::Sample), Some("class"));
    // Payload (2^22 units a run): cost 12 fits, cost 13 does not.
    assert_eq!(
        too_costly("bcrypt", at(12), Profile::Payload),
        Some("class")
    );
    assert_eq!(
        too_costly("bcrypt", at(13), Profile::Payload),
        Some("class")
    );
    // The workbench takes every cost that builds.
    assert_eq!(too_costly("bcrypt", at(15), Profile::Workbench), None);
}

// ---- scrypt ------------------------------------------------------------------
// The RFC 7914 §12 vectors 2 and 3 run once, in the CyberChef data file
// (CyberChef quotes the same RFC vectors); vector 1 has an empty salt, which
// hexe refuses (see there), and vector 4 needs 1 GiB.

#[test]
fn scrypt_output_forms_and_key_length() {
    let args = |more: Value| {
        let mut args = json!({ "salt": { "utf8": "NaCl" }, "log_n": 4, "r": 1, "p": 1 });
        for (k, v) in more.as_object().expect("an object") {
            args[k] = v.clone();
        }
        args
    };
    let hex64 = text("scrypt", args(json!({})), b"password");
    assert_eq!(hex64.len(), 128);
    let raw = built("scrypt", args(json!({ "output": "raw" })))
        .apply(b"password")
        .expect("applies");
    assert_eq!(hex(&raw), hex64);
    // A shorter key is a prefix (PBKDF2 output), a salt in another format
    // is the same salt.
    let short = text("scrypt", args(json!({ "key_length": 20 })), b"password");
    assert_eq!(short, hex64[..40]);
    let same = text(
        "scrypt",
        args(json!({ "salt": { "hex": "4e61436c" } })),
        b"password",
    );
    assert_eq!(same, hex64);
    // The password is bytes: invalid UTF-8 is hashed as it is.
    assert_ne!(
        text("scrypt", args(json!({})), b"\xff"),
        text("scrypt", args(json!({})), b"\xfe")
    );
}

#[test]
fn scrypt_refuses_bad_parameters_before_any_work() {
    // No salt.
    let err = built("scrypt", json!({}))
        .apply(b"pw")
        .expect_err("no salt");
    assert!(
        matches!(&err, OpError::Args(e) if e.key() == Some("salt")),
        "{err}"
    );
    // Ranges: N ≤ 2^20, r and p 1..=255, key 1..=1024 bytes.
    assert_eq!(scrypt::MAX_LOG_N, 20);
    assert_eq!(scrypt::MAX_KEY_LEN, 1024);
    for (key, value) in [
        ("log_n", 21),
        ("log_n", 0),
        ("r", 0),
        ("r", 256),
        ("p", 0),
        ("p", 256),
        ("key_length", 0),
        ("key_length", 1025),
    ] {
        let err = refused("scrypt", json!({ "salt": "00", key: value }));
        assert_eq!(err.key(), Some(key), "{key} = {value}");
    }
    built(
        "scrypt",
        json!({ "salt": "00", "log_n": 20, "key_length": 1024 }),
    );
    // RFC 7914: N < 2^(16 r). Both arguments are in range, so this is found
    // when it runs, and names the argument.
    let op = built("scrypt", json!({ "salt": "00", "log_n": 16, "r": 1 }));
    let err = op.apply(b"pw").expect_err("N too large for r");
    assert!(
        matches!(&err, OpError::Args(e) if e.key() == Some("log_n")),
        "{err}"
    );
    built(
        "scrypt",
        json!({ "salt": "00", "log_n": 15, "r": 1, "key_length": 1 }),
    )
    .apply(b"pw")
    .expect("N = 2^15 with r = 1 is defined");
    // Applied directly (no recipe, so no budget): 1 GiB is refused by the
    // operation itself, before anything is allocated.
    let op = built("scrypt", json!({ "salt": "00", "log_n": 20, "r": 8 }));
    assert_eq!(
        op.apply(b"pw"),
        Err(OpError::Cost {
            what: "memory",
            need: 1 << 30,
            have: 256 * 1024 * 1024,
        })
    );
    // Work over what one call may take (2^12 × 255 × 255 × 4 units) does
    // not even build.
    assert_eq!(
        refused(
            "scrypt",
            json!({ "salt": "00", "log_n": 12, "r": 255, "p": 255 })
        )
        .key(),
        Some("p")
    );
}

#[test]
fn scrypt_cost_is_declared_and_refused_by_the_budgets() {
    // The defaults (N = 16384, r = 8, p = 1, 64 bytes): N × r × p × 4 units
    // (+ 4 for the key, + 1 for the password) and 128 × N × r bytes.
    assert_eq!(
        built("scrypt", json!({})).cost(0),
        Cost {
            work: 16384 * 8 * 4 + 4 + 1,
            memory: 128 * 16384 * 8,
        }
    );
    // The defaults build in the workbench; key derivation is refused
    // outright in a sample and per payload, whatever its parameters.
    assert_eq!(too_costly("scrypt", json!({}), Profile::Workbench), None);
    for profile in [Profile::Payload, Profile::Sample] {
        assert_eq!(too_costly("scrypt", json!({}), profile), Some("class"));
        assert_eq!(
            too_costly("scrypt", json!({ "log_n": 1 }), profile),
            Some("class")
        );
    }
    // CyberChef's default N = 16384 is 16 MiB: over a payload's 8 MiB,
    // within a sample's 64 MiB.
    let cyberchef = json!({ "log_n": 14 });
    assert_eq!(
        too_costly("scrypt", cyberchef.clone(), Profile::Payload),
        Some("class")
    );
    assert_eq!(
        too_costly("scrypt", cyberchef, Profile::Sample),
        Some("class")
    );
    // Sample: N = 16384 with p = 2 is 2^20 units (+ 5), over its 2^20.
    assert_eq!(
        too_costly("scrypt", json!({ "log_n": 14, "p": 2 }), Profile::Sample),
        Some("class")
    );
    // Workbench (256 MiB a call): N = 2^18 is exactly that and fits; N = 2^19
    // and the RFC's 1 GiB vector do not; nor does absurd work.
    assert_eq!(
        too_costly("scrypt", json!({ "log_n": 18 }), Profile::Workbench),
        None
    );
    assert_eq!(
        too_costly("scrypt", json!({ "log_n": 19 }), Profile::Workbench),
        Some("memory")
    );
    assert_eq!(
        too_costly("scrypt", json!({ "log_n": 20 }), Profile::Workbench),
        Some("memory")
    );
    // Absurd work does not build at all (one call cannot be interrupted).
    assert_eq!(
        refused(
            "scrypt",
            json!({ "salt": "00", "log_n": 12, "r": 255, "p": 255 })
        )
        .key(),
        Some("p")
    );
}

// ---- Argon2 ------------------------------------------------------------------

/// RFC 9106 §5: password 32 × 01, salt 16 × 02, secret 8 × 03, associated
/// data 12 × 04, m = 32 KiB, t = 3, p = 4, a 32-byte tag.
fn rfc9106(variant: &str) -> String {
    text(
        "argon2",
        json!({
            "type": variant,
            "salt": { "hex": hex(&[2; 16]) },
            "key": { "hex": hex(&[3; 8]) },
            "associated_data": { "hex": hex(&[4; 12]) },
            "memory_kib": 32,
            "passes": 3,
            "lanes": 4,
            "hash_length": 32,
            "output": "hex",
        }),
        &[1; 32],
    )
}

#[test]
fn argon2_rfc9106() {
    assert_eq!(
        rfc9106("argon2d"),
        "512b391b6f1162975371d30919734294f868e3be3984f3c1a13a4db9fabe4acb"
    );
    assert_eq!(
        rfc9106("argon2i"),
        "c814d9d1dc7f37aa13f0d77f2494bda1c8de6b016dd388d29952a4c4672b6ce8"
    );
    assert_eq!(
        rfc9106("argon2id"),
        "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
    );
}

#[test]
fn argon2_output_forms() {
    let args = |output: &str| {
        json!({
            "salt": { "utf8": "somesalt" },
            "memory_kib": 64,
            "passes": 2,
            "lanes": 2,
            "hash_length": 24,
            "type": "argon2id",
            "output": output,
        })
    };
    let hex24 = text("argon2", args("hex"), b"password");
    assert_eq!(hex24.len(), 48);
    let raw = built("argon2", args("raw"))
        .apply(b"password")
        .expect("applies");
    assert_eq!(hex(&raw), hex24);
    // The encoded form is the reference implementation's: parameters, then
    // salt and hash in unpadded standard Base64.
    use base64::engine::general_purpose::STANDARD_NO_PAD;
    use base64::Engine;
    assert_eq!(
        text("argon2", args("encoded"), b"password"),
        format!(
            "$argon2id$v=19$m=64,t=2,p=2$c29tZXNhbHQ${}",
            STANDARD_NO_PAD.encode(&raw)
        )
    );
    // The password is bytes: invalid UTF-8 is hashed as it is.
    assert_ne!(
        text("argon2", args("hex"), b"\xff"),
        text("argon2", args("hex"), b"\xfe")
    );
}

#[test]
fn argon2_refuses_bad_parameters_before_any_work() {
    // No salt.
    let err = built("argon2", json!({}))
        .apply(b"pw")
        .expect_err("no salt");
    assert!(
        matches!(&err, OpError::Args(e) if e.key() == Some("salt")),
        "{err}"
    );
    assert!(err.to_string().contains("at least 8 bytes"), "{err}");
    // A salt under 8 bytes is refused at build, by name.
    let err = refused("argon2", json!({ "salt": "00010203040506" }));
    assert_eq!(
        err.to_string(),
        "salt: Argon2 needs at least 8 bytes of salt, not 7"
    );
    // Caps: passes ≤ 16, lanes ≤ 8, memory 8 KiB..=1 GiB, hash 4..=1024.
    assert_eq!((argon2::MAX_PASSES, argon2::MAX_LANES), (16, 8));
    assert_eq!(argon2::MAX_MEMORY_KIB, 1024 * 1024);
    let salt = "0001020304050607";
    for (key, value) in [
        ("passes", 17),
        ("passes", 0),
        ("lanes", 9),
        ("lanes", 0),
        ("memory_kib", 7),
        ("memory_kib", 1024 * 1024 + 1),
        ("memory_kib", i64::from(u32::MAX)),
        ("hash_length", 3),
        ("hash_length", 1025),
    ] {
        let err = refused("argon2", json!({ "salt": salt, key: value }));
        assert_eq!(err.key(), Some(key), "{key} = {value}");
    }
    assert_eq!(
        refused("argon2", json!({ "associated_data": hex(&[0; 33]) })).key(),
        Some("associated_data")
    );
    // 8 KiB per lane: both arguments are in range, so this is found when it
    // runs, and names the argument.
    let op = built(
        "argon2",
        json!({ "salt": salt, "memory_kib": 39, "lanes": 5 }),
    );
    let err = op.apply(b"pw").expect_err("too little memory per lane");
    assert_eq!(
        err.to_string(),
        "memory_kib: Argon2 needs 8 KiB per lane: at least 40 for 5 lanes"
    );
    built(
        "argon2",
        json!({ "salt": salt, "memory_kib": 40, "lanes": 5, "passes": 1 }),
    )
    .apply(b"pw")
    .expect("8 KiB per lane is enough");
    // Applied directly (no recipe, so no budget): 1 GiB is refused by the
    // operation itself, before the parameters reach the crate.
    let op = built(
        "argon2",
        json!({ "salt": salt, "memory_kib": 1024 * 1024, "passes": 1 }),
    );
    assert_eq!(
        op.apply(b"pw"),
        Err(OpError::Cost {
            what: "memory",
            need: 1 << 30,
            have: 256 * 1024 * 1024,
        })
    );
}

#[test]
fn argon2_cost_is_declared_and_refused_by_the_budgets() {
    let at = |memory_kib: i64, passes: i64| json!({ "memory_kib": memory_kib, "passes": passes });
    // The defaults (4096 KiB, 3 passes): memory_kib × passes × 16 units (+ 1
    // for the password) and memory_kib × 1024 bytes.
    assert_eq!(
        built("argon2", json!({})).cost(0),
        Cost {
            work: 4096 * 3 * 16 + 1,
            memory: 4096 * 1024,
        }
    );
    // Payload (8 MiB a call): 8 MiB fits, one KiB more does not, and 64 MiB
    // is the design note's example of a check being refused.
    assert_eq!(
        too_costly("argon2", at(8 * 1024, 3), Profile::Payload),
        Some("class")
    );
    assert_eq!(
        too_costly("argon2", at(8 * 1024 + 1, 3), Profile::Payload),
        Some("class")
    );
    assert_eq!(
        too_costly("argon2", at(64 * 1024, 3), Profile::Payload),
        Some("class")
    );
    assert_eq!(
        too_costly("argon2", at(64 * 1024, 3), Profile::Workbench),
        None
    );
    // Sample (2^20 units a run): 64 MiB fits its memory but not its work.
    assert_eq!(
        too_costly("argon2", at(64 * 1024, 3), Profile::Sample),
        Some("class")
    );
    assert_eq!(
        too_costly("argon2", at(4096, 15), Profile::Sample),
        Some("class")
    );
    assert_eq!(
        too_costly("argon2", at(4096, 16), Profile::Sample),
        Some("class")
    );
    // Workbench (256 MiB a call, 2^28 units a run): 256 MiB fits, one KiB
    // more does not; nor does 1 GiB.
    assert_eq!(
        too_costly("argon2", at(256 * 1024, 3), Profile::Workbench),
        None
    );
    assert_eq!(
        too_costly("argon2", at(256 * 1024 + 1, 3), Profile::Workbench),
        Some("memory")
    );
    assert_eq!(
        too_costly("argon2", at(1024 * 1024, 1), Profile::Workbench),
        Some("memory")
    );
    // 256 MiB with 8 passes is the most work one call may take.
    assert_eq!(
        too_costly("argon2", at(256 * 1024, 8), Profile::Workbench),
        None
    );
}

#[test]
fn the_direct_ceilings_are_one_uncancellable_call_and_the_workbench_memory() {
    // Work: what one call that cannot be interrupted may take (TX-T1R
    // should-fix 6), below the workbench's whole-run budget. Memory: the
    // workbench's per-call budget.
    let budgets = Profile::Workbench.budgets();
    let work = crate::ops::UNCANCELLABLE_WORK;
    assert!(work < budgets.work);
    assert_eq!(kdf::MEMORY_CEILING, budgets.memory);
    assert!(kdf::within_ceiling(work, budgets.memory).is_ok());
    assert!(kdf::within_ceiling(work + 1, 0).is_err());
    assert!(kdf::within_ceiling(0, budgets.memory + 1).is_err());
}

/// Each key derivation refuses, at build, parameters whose one call would
/// go over [`UNCANCELLABLE_WORK`](crate::ops::UNCANCELLABLE_WORK), naming
/// the parameter and its maximum; the largest that fits builds. The QA
/// review measured scrypt p = 255 at 8.0 s and bcrypt cost 16 at 3.7 s.
#[test]
fn one_uncancellable_call_is_held_to_the_ceiling_at_build() {
    let salt = "000102030405060708090a0b0c0d0e0f";
    let ceiling = crate::ops::UNCANCELLABLE_WORK;
    // bcrypt: cost 15 is exactly the ceiling; 16 is out of range.
    assert_eq!(bcrypt::work(15), ceiling);
    built("bcrypt", json!({ "cost": 15, "salt": salt }));
    assert_eq!(
        refused("bcrypt", json!({ "cost": 16, "salt": salt })).key(),
        Some("cost")
    );
    // scrypt: N x r x p is at most 2^23.
    let e = refused(
        "scrypt",
        json!({ "salt": salt, "log_n": 14, "r": 8, "p": 255 }),
    );
    assert_eq!(
        e.to_string(),
        "p: N \u{d7} r \u{d7} p is at most 8388608 in one call, which cannot be interrupted; \
         this is 33423360"
    );
    built(
        "scrypt",
        json!({ "salt": salt, "log_n": 14, "r": 8, "p": 64 }),
    );
    assert!(refused(
        "scrypt",
        json!({ "salt": salt, "log_n": 14, "r": 8, "p": 65 })
    )
    .to_string()
    .starts_with("p: "));
    // argon2: memory_kib x passes is at most 2^21.
    let at = |memory_kib: i64, passes: i64| json!({ "salt": salt, "memory_kib": memory_kib, "passes": passes });
    built("argon2", at(256 * 1024, 8));
    assert_eq!(
        refused("argon2", at(256 * 1024, 9)).to_string(),
        "passes: memory_kib \u{d7} passes is at most 2097152 in one call, which cannot be \
         interrupted; this is 2359296"
    );
    for (id, args) in [
        ("bcrypt", json!({ "cost": 15, "salt": salt })),
        (
            "scrypt",
            json!({ "salt": salt, "log_n": 14, "r": 8, "p": 64 }),
        ),
        ("argon2", at(256 * 1024, 8)),
    ] {
        assert!(built(id, args).cost(72).work <= ceiling + 72, "{id}");
    }
}

// (That a call over the work left is never entered is tested with a counting
// fake in `recipe::flow_tests` and `ops::model_tests`; with real key
// derivation it would need seconds of hashing in the workbench.)

// ---- CyberChef's own pairs ---------------------------------------------------

#[test]
fn cyberchef_hashing_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/hashing.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 40);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let mut r = Recipe::new("case");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            r.operations.push(given_step(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            ));
        }
        let out = r
            .build(OpRegistry::builtin(), Profile::Workbench)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .run(
                case["input"].as_str().expect("input").as_bytes(),
                &RunLimits::default(),
            );
        if let Some(refusal) = case.get("run_error") {
            // A deliberate difference: hexe refuses what CyberChef computes.
            assert!(case.get("why").is_some(), "{name}: say why");
            let RunStatus::Failed { error, .. } = &out.status else {
                panic!("{name}: {:?}", out.status)
            };
            assert_eq!(error.to_string(), refusal.as_str().expect("text"), "{name}");
            continue;
        }
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        assert_eq!(
            String::from_utf8_lossy(&out.output),
            case["expected"].as_str().expect("expected"),
            "{name}"
        );
    }
}

// ---- hostile input -------------------------------------------------------------

fn any_input() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..300),
        "[ -~éß😀\\x00]{0,64}".prop_map(String::into_bytes),
    ]
}

fn any_bytes_arg(len: impl Into<prop::collection::SizeRange>) -> impl Strategy<Value = Value> {
    prop::collection::vec(any::<u8>(), len).prop_map(|bytes| json!({ "hex": hex(&bytes) }))
}

/// Applies `op` at the limit and under it: never a panic, never more than
/// the limit, and the same bytes whenever both fit.
fn check_capped(op: &dyn Operation, input: &[u8], limit: usize) -> Result<(), TestCaseError> {
    let full = op.apply(input);
    match op.apply_within(input, limit) {
        Ok(out) => {
            prop_assert!(out.len() <= limit);
            prop_assert_eq!(Ok(out), full);
        }
        Err(OpError::OutputTooLarge { limit: l }) => {
            prop_assert_eq!(l, limit);
            prop_assert!(full.map_or(true, |out| out.len() > limit));
        }
        Err(other) => prop_assert_eq!(Err(other), full),
    }
    Ok(())
}

proptest! {
    #[test]
    fn digests_never_panic_and_respect_the_cap(
        id in prop::sample::select(vec![
            "sha224", "sha384", "sha512-224", "sha512-256", "sha3", "keccak", "ripemd", "crc32",
        ]),
        pick in any::<prop::sample::Index>(),
        input in any_input(),
        limit in 0usize..200,
    ) {
        let spec = lookup(id).expect("registered");
        let mut args = serde_json::Map::new();
        if let Some(crate::ops::ArgKind::Choice { choices, .. }) = spec.args.first().map(|a| a.kind) {
            args.insert("size".to_owned(), json!(pick.get(choices).value));
        }
        let op = built(id, Value::Object(args));
        let out = op.apply(&input).expect("a digest never fails");
        prop_assert!(out.iter().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn hmac_never_panics_and_respects_the_cap(
        hash in prop::sample::select(hmac::HASHES),
        key in any_bytes_arg(0..200),
        raw: bool,
        input in any_input(),
        limit in 0usize..200,
    ) {
        let output = if raw { "raw" } else { "hex" };
        let op = built("hmac", json!({ "hash": hash.value, "key": key, "output": output }));
        prop_assert!(op.apply(&input).is_ok());
        check_capped(op.as_ref(), &input, limit)?;
    }
}

proptest! {
    // The password hashes are slow unoptimised: few cases, small parameters.
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn bcrypt_never_panics_and_respects_the_cap(
        salt in any_bytes_arg(16),
        input in any_input(),
        limit in 0usize..100,
    ) {
        let op = built("bcrypt", json!({ "cost": 4, "salt": salt }));
        let out = op.apply(&input).expect("hashes");
        prop_assert_eq!(out.len(), 60);
        prop_assert!(out.starts_with(b"$2b$04$"));
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn scrypt_never_panics_and_respects_the_cap(
        salt in any_bytes_arg(0..40),
        (log_n, r, p) in (1i64..=5, 1i64..=3, 1i64..=3),
        key_length in 1i64..=100,
        raw: bool,
        input in any_input(),
        limit in 0usize..250,
    ) {
        let output = if raw { "raw" } else { "hex" };
        let op = built("scrypt", json!({
            "salt": salt, "log_n": log_n, "r": r, "p": p,
            "key_length": key_length, "output": output,
        }));
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn argon2_never_panics_and_respects_the_cap(
        salt in any_bytes_arg(8..40),
        key in any_bytes_arg(0..40),
        associated in any_bytes_arg(0..=32),
        (memory_kib, passes, lanes) in (8i64..=96, 1i64..=2, 1i64..=8),
        hash_length in 4i64..=100,
        variant in prop::sample::select(vec!["argon2i", "argon2d", "argon2id"]),
        output in prop::sample::select(vec!["encoded", "hex", "raw"]),
        input in any_input(),
        limit in 0usize..300,
    ) {
        let op = built("argon2", json!({
            "salt": salt, "key": key, "associated_data": associated,
            "memory_kib": memory_kib, "passes": passes, "lanes": lanes,
            "hash_length": hash_length, "type": variant, "output": output,
        }));
        check_capped(op.as_ref(), &input, limit)?;
    }
}
