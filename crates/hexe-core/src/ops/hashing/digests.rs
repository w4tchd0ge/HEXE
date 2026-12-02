//! `sha224`, `sha384`, `sha512-224`, `sha512-256`, `sha3`, `keccak`,
//! `ripemd`: digests as lower-case hex. One module for the seven: they
//! differ only in the [`Algo`] they run. The last three take a `size`.

use serde_json::Value;

use super::algo::{hex, read_args, Algo};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

const KEYWORDS: &[&str] = &["hash", "digest"];

/// A digest operation: the hex text of one algorithm's digest.
#[derive(Debug)]
struct DigestOp {
    id: &'static str,
    algo: Algo,
}

impl Operation for DigestOp {
    fn id(&self) -> &str {
        self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        hex(&self.algo.digest(input, cx)?, cx.limit)
    }
}

fn fixed(id: &'static str, algo: Algo, args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    read_args(&[], args)?;
    Ok(Box::new(DigestOp { id, algo }))
}

/// Registry entry for SHA-224.
pub(super) const SHA224: OpSpec = OpSpec {
    id: "sha224",
    title: "SHA-224",
    group: OpGroup::Hashing,
    help: "SHA-224 digest as hex",
    description: "The SHA-224 digest of the input bytes (FIPS 180-4) as 56 lower-case hex \
                  digits. The input is hashed as bytes, valid UTF-8 or not.",
    names: &["SHA-224", "SHA2-224"],
    keywords: KEYWORDS,
    args: &[],
    build: |a| fixed("sha224", Algo::Sha224, a),
    summary: None,
};

/// Registry entry for SHA-384.
pub(super) const SHA384: OpSpec = OpSpec {
    id: "sha384",
    title: "SHA-384",
    group: OpGroup::Hashing,
    help: "SHA-384 digest as hex",
    description: "The SHA-384 digest of the input bytes (FIPS 180-4) as 96 lower-case hex \
                  digits. The input is hashed as bytes, valid UTF-8 or not.",
    names: &["SHA-384", "SHA2-384"],
    keywords: KEYWORDS,
    args: &[],
    build: |a| fixed("sha384", Algo::Sha384, a),
    summary: None,
};

/// Registry entry for SHA-512/224.
pub(super) const SHA512_224: OpSpec = OpSpec {
    id: "sha512-224",
    title: "SHA-512/224",
    group: OpGroup::Hashing,
    help: "SHA-512/224 digest as hex",
    description: "The SHA-512/224 digest of the input bytes (FIPS 180-4: SHA-512 with its own \
                  initial values, truncated) as 56 lower-case hex digits. The input is hashed \
                  as bytes, valid UTF-8 or not.",
    names: &["SHA-512/224", "SHA512/224"],
    keywords: KEYWORDS,
    args: &[],
    build: |a| fixed("sha512-224", Algo::Sha512_224, a),
    summary: None,
};

/// Registry entry for SHA-512/256.
pub(super) const SHA512_256: OpSpec = OpSpec {
    id: "sha512-256",
    title: "SHA-512/256",
    group: OpGroup::Hashing,
    help: "SHA-512/256 digest as hex",
    description: "The SHA-512/256 digest of the input bytes (FIPS 180-4: SHA-512 with its own \
                  initial values, truncated) as 64 lower-case hex digits. The input is hashed \
                  as bytes, valid UTF-8 or not.",
    names: &["SHA-512/256", "SHA512/256"],
    keywords: KEYWORDS,
    args: &[],
    build: |a| fixed("sha512-256", Algo::Sha512_256, a),
    summary: None,
};

const fn size(choices: &'static [Choice<'static>], default: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "size",
        label: "Size",
        help: "Digest length in bits",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice { choices, default },
    }
}

const fn bits(value: &'static str) -> Choice<'static> {
    Choice {
        value,
        label: value,
    }
}

const SIZES_3: &[Choice] = &[bits("512"), bits("384"), bits("256"), bits("224")];
const SHA3_ARGS: &[ArgSpec] = &[size(SIZES_3, "512")];
const RIPEMD_SIZES: &[Choice] = &[bits("320"), bits("256"), bits("160"), bits("128")];
const RIPEMD_ARGS: &[ArgSpec] = &[size(RIPEMD_SIZES, "320")];

/// Registry entry for SHA-3.
pub(super) const SHA3: OpSpec = OpSpec {
    id: "sha3",
    title: "SHA-3",
    group: OpGroup::Hashing,
    help: "SHA-3 digest as hex (224, 256, 384 or 512 bits)",
    description: "The SHA-3 digest of the input bytes (FIPS 202) as lower-case hex, in the \
                  chosen size; 512 bits unless set. This is the standard's padding: see Keccak \
                  for the pre-standard one. The input is hashed as bytes, valid UTF-8 or not.",
    names: &["SHA-3"],
    keywords: KEYWORDS,
    args: SHA3_ARGS,
    build: |a| {
        let args = read_args(SHA3_ARGS, a)?;
        let algo = match args.choice("size") {
            "224" => Algo::Sha3_224,
            "256" => Algo::Sha3_256,
            "384" => Algo::Sha3_384,
            _ => Algo::Sha3_512,
        };
        Ok(Box::new(DigestOp { id: "sha3", algo }))
    },
    summary: None,
};

/// Registry entry for Keccak.
pub(super) const KECCAK: OpSpec = OpSpec {
    id: "keccak",
    title: "Keccak",
    group: OpGroup::Hashing,
    help: "Keccak digest as hex (the pre-SHA-3 padding)",
    description: "The Keccak digest of the input bytes as lower-case hex, in the chosen size; \
                  512 bits unless set. This is Keccak as submitted to the SHA-3 competition \
                  (Keccak-256 is Ethereum's hash); the padding differs from SHA-3, so the \
                  digests do too. The input is hashed as bytes, valid UTF-8 or not.",
    names: &[],
    keywords: &["hash", "digest", "ethereum", "sha3"],
    args: SHA3_ARGS,
    build: |a| {
        let args = read_args(SHA3_ARGS, a)?;
        let algo = match args.choice("size") {
            "224" => Algo::Keccak224,
            "256" => Algo::Keccak256,
            "384" => Algo::Keccak384,
            _ => Algo::Keccak512,
        };
        Ok(Box::new(DigestOp { id: "keccak", algo }))
    },
    summary: None,
};

/// Registry entry for RIPEMD.
pub(super) const RIPEMD: OpSpec = OpSpec {
    id: "ripemd",
    title: "RIPEMD",
    group: OpGroup::Hashing,
    help: "RIPEMD digest as hex (128, 160, 256 or 320 bits)",
    description: "The RIPEMD digest of the input bytes as lower-case hex, in the chosen size; \
                  320 bits unless set (RIPEMD-160 is the one Bitcoin addresses use). The input \
                  is hashed as bytes, valid UTF-8 or not.",
    names: &[],
    keywords: &["hash", "digest", "ripemd160", "bitcoin"],
    args: RIPEMD_ARGS,
    build: |a| {
        let args = read_args(RIPEMD_ARGS, a)?;
        let algo = match args.choice("size") {
            "128" => Algo::Ripemd128,
            "160" => Algo::Ripemd160,
            "256" => Algo::Ripemd256,
            _ => Algo::Ripemd320,
        };
        Ok(Box::new(DigestOp { id: "ripemd", algo }))
    },
    summary: None,
};
