//! `des-encrypt` and `des-decrypt`: DES in CBC, CTR and ECB.
//!
//! The cipher is the RustCrypto `des` crate; the modes and the shared rules
//! are in [`super::block64`]. The options follow CyberChef's `DES Encrypt` /
//! `DES Decrypt`.

use serde_json::Value;

use super::block64::{self, input_arg, key_arg, output_arg, Algo, IV, MODE};
use crate::ops::{ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

const KEY_HELP: &str = "8 bytes; it has no default";

const ENCRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 8),
    IV,
    MODE,
    input_arg("raw"),
    output_arg("hex"),
];

const DECRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 8),
    IV,
    MODE,
    input_arg("hex"),
    output_arg("raw"),
];

/// Registry entry for encryption.
pub(super) const ENCRYPT: OpSpec = OpSpec {
    id: "des-encrypt",
    title: "DES encrypt",
    group: OpGroup::Crypto,
    help: "Encrypt with DES in CBC, CTR or ECB mode",
    description: "Encrypts the input with DES (FIPS 46-3), an obsolete cipher with a 56-bit \
        key (8 bytes with parity bits, which are ignored). Modes: CBC and ECB (PKCS#7 padding, \
        or none when the input is a multiple of 8 bytes) and CTR (a 64-bit big-endian counter \
        starting at the IV). CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. The IV is always an argument of 8 \
        bytes and is never drawn at random; an empty IV is refused except in ECB, which uses \
        none. The input is bytes, or hex read leniently; it need not be text.",
    names: &[],
    keywords: &[
        "cipher",
        "des-cbc",
        "cbc",
        "ctr",
        "ecb",
        "encryption",
        "legacy",
    ],
    args: ENCRYPT_ARGS,
    build: build_encrypt,
    summary: None,
};

/// Registry entry for decryption.
pub(super) const DECRYPT: OpSpec = OpSpec {
    id: "des-decrypt",
    title: "DES decrypt",
    group: OpGroup::Crypto,
    help: "Decrypt DES in CBC, CTR or ECB mode",
    description: "Decrypts the input with DES (FIPS 46-3), an 8-byte key. Modes: CBC and ECB \
        (PKCS#7 padding checked and removed, or kept in the no-padding modes) and CTR. CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. The IV is an argument of 8 bytes (ECB uses none). A failure says \
        only that the input could not be decrypted with these parameters. The input is hex read \
        leniently, or bytes; the output need not be text.",
    names: &[],
    keywords: &[
        "cipher",
        "des-cbc",
        "cbc",
        "ctr",
        "ecb",
        "decryption",
        "legacy",
    ],
    args: DECRYPT_ARGS,
    build: build_decrypt,
    summary: None,
};

fn build_encrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(ENCRYPT.id, Algo::Des, false, ENCRYPT_ARGS, args)
}

fn build_decrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(DECRYPT.id, Algo::Des, true, DECRYPT_ARGS, args)
}
