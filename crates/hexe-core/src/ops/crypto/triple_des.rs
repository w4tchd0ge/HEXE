//! `triple-des-encrypt` and `triple-des-decrypt`: Triple DES (EDE) in CBC,
//! CTR and ECB.
//!
//! The cipher is the RustCrypto `des` crate's `TdesEde3`; a 16-byte key is
//! two-key Triple DES, K1 K2 K1, as CyberChef extends it. The modes and the
//! shared rules are in [`super::block64`]. The options follow CyberChef's
//! `Triple DES Encrypt` / `Triple DES Decrypt`.

use serde_json::Value;

use super::block64::{self, input_arg, key_arg, output_arg, Algo, IV, MODE};
use crate::ops::{ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

const KEY_HELP: &str = "24 bytes (K1 K2 K3), or 16 for two-key K1 K2 K1; it has no default";

const ENCRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 24),
    IV,
    MODE,
    input_arg("raw"),
    output_arg("hex"),
];

const DECRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 24),
    IV,
    MODE,
    input_arg("hex"),
    output_arg("raw"),
];

/// Registry entry for encryption.
pub(super) const ENCRYPT: OpSpec = OpSpec {
    id: "triple-des-encrypt",
    title: "Triple DES encrypt",
    group: OpGroup::Crypto,
    help: "Encrypt with Triple DES in CBC, CTR or ECB mode",
    description: "Encrypts the input with Triple DES (TDEA, NIST SP 800-67): DES encrypt, \
        decrypt, encrypt with three 8-byte keys given as one 24-byte key, or with a 16-byte key \
        as two-key Triple DES (K1 K2 K1). Modes: CBC and ECB (PKCS#7 padding, or none when the \
        input is a multiple of 8 bytes) and CTR (a 64-bit big-endian counter starting at the \
        IV). CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. The IV is always an argument of 8 bytes and is \
        never drawn at random; an empty IV is refused except in ECB, which uses none. The input \
        is bytes, or hex read leniently; it need not be text.",
    names: &[],
    keywords: &[
        "3des",
        "tdea",
        "des-ede3",
        "cipher",
        "cbc",
        "ctr",
        "ecb",
        "encryption",
    ],
    args: ENCRYPT_ARGS,
    build: build_encrypt,
    summary: None,
};

/// Registry entry for decryption.
pub(super) const DECRYPT: OpSpec = OpSpec {
    id: "triple-des-decrypt",
    title: "Triple DES decrypt",
    group: OpGroup::Crypto,
    help: "Decrypt Triple DES in CBC, CTR or ECB mode",
    description: "Decrypts the input with Triple DES (TDEA, NIST SP 800-67): a 24-byte key, or \
        16 bytes for two-key Triple DES (K1 K2 K1). Modes: CBC and ECB (PKCS#7 padding checked \
        and removed, or kept in the no-padding modes) and CTR. CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. \
        The IV is an argument of 8 bytes (ECB uses none). A failure says only that the input \
        could not be decrypted with these parameters. The input is hex read leniently, or \
        bytes; the output need not be text.",
    names: &[],
    keywords: &[
        "3des",
        "tdea",
        "des-ede3",
        "cipher",
        "cbc",
        "ctr",
        "ecb",
        "decryption",
    ],
    args: DECRYPT_ARGS,
    build: build_decrypt,
    summary: None,
};

fn build_encrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(ENCRYPT.id, Algo::TripleDes, false, ENCRYPT_ARGS, args)
}

fn build_decrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(DECRYPT.id, Algo::TripleDes, true, DECRYPT_ARGS, args)
}
