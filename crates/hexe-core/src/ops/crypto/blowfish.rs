//! `blowfish-encrypt` and `blowfish-decrypt`: Blowfish in CBC, CTR and ECB.
//!
//! The cipher is the RustCrypto `blowfish` crate, big-endian as Schneier
//! specified it, with a key of 4 to 56 bytes. The modes and the shared rules
//! are in [`super::block64`]. The options follow CyberChef's
//! `Blowfish Encrypt` / `Blowfish Decrypt`.

use serde_json::Value;

use super::block64::{self, input_arg, key_arg, output_arg, Algo, IV, MODE};
use crate::ops::{ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

const KEY_HELP: &str = "4 to 56 bytes; it has no default";

const ENCRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 56),
    IV,
    MODE,
    input_arg("raw"),
    output_arg("hex"),
];

const DECRYPT_ARGS: &[ArgSpec] = &[
    key_arg(KEY_HELP, 56),
    IV,
    MODE,
    input_arg("hex"),
    output_arg("raw"),
];

/// Registry entry for encryption.
pub(super) const ENCRYPT: OpSpec = OpSpec {
    id: "blowfish-encrypt",
    title: "Blowfish encrypt",
    group: OpGroup::Crypto,
    help: "Encrypt with Blowfish in CBC, CTR or ECB mode",
    description: "Encrypts the input with Blowfish (Schneier, 1993; big-endian), a 64-bit \
        block cipher with a key of 4 to 56 bytes. Modes: CBC and ECB (PKCS#7 padding, or none \
        when the input is a multiple of 8 bytes) and CTR (a 64-bit big-endian counter starting \
        at the IV). CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. The IV is always an argument of 8 bytes and \
        is never drawn at random; an empty IV is refused except in ECB, which uses none. The \
        input is bytes, or hex read leniently; it need not be text.",
    names: &[],
    keywords: &[
        "cipher",
        "bf-cbc",
        "cbc",
        "ctr",
        "ecb",
        "encryption",
        "schneier",
    ],
    args: ENCRYPT_ARGS,
    build: build_encrypt,
    summary: None,
};

/// Registry entry for decryption.
pub(super) const DECRYPT: OpSpec = OpSpec {
    id: "blowfish-decrypt",
    title: "Blowfish decrypt",
    group: OpGroup::Crypto,
    help: "Decrypt Blowfish in CBC, CTR or ECB mode",
    description: "Decrypts the input with Blowfish (Schneier, 1993; big-endian), a key of 4 to \
        56 bytes. Modes: CBC and ECB (PKCS#7 padding checked and removed, or kept in the \
        no-padding modes) and CTR. CTR counts over the whole 64-bit block and so differs from CyberChef, whose counter (forge's) carries nothing out of the low 32 bits: from the IV 00000000ffffffff the second block is E(0000000100000000) here and E(0) there. CFB and OFB are not available. The IV is an argument of 8 \
        bytes (ECB uses none). A failure says only that the input could not be decrypted with \
        these parameters. The input is hex read leniently, or bytes; the output need not be \
        text.",
    names: &[],
    keywords: &[
        "cipher",
        "bf-cbc",
        "cbc",
        "ctr",
        "ecb",
        "decryption",
        "schneier",
    ],
    args: DECRYPT_ARGS,
    build: build_decrypt,
    summary: None,
};

fn build_encrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(ENCRYPT.id, Algo::Blowfish, false, ENCRYPT_ARGS, args)
}

fn build_decrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    block64::build(DECRYPT.id, Algo::Blowfish, true, DECRYPT_ARGS, args)
}
