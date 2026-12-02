//! `hmac`: a keyed-hash message authentication code (RFC 2104) over any of
//! this group's digests, as lower-case hex.
//!
//! The key is a secret argument: it is masked wherever arguments are shown
//! and never appears in an error.

use serde_json::Value;

use super::algo::{emit, read_args, Algo};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Choice, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Longest key, in bytes. A key over the hash's block size is hashed first
/// (RFC 2104), so nothing is gained past this.
const MAX_KEY: usize = 4096;

const fn choice(value: &'static str, label: &'static str) -> Choice<'static> {
    Choice { value, label }
}

/// The hash choices; the values are [`Algo::named`]'s.
pub(super) const HASHES: &[Choice] = &[
    choice("md5", "MD5"),
    choice("sha1", "SHA-1"),
    choice("sha224", "SHA-224"),
    choice("sha256", "SHA-256"),
    choice("sha384", "SHA-384"),
    choice("sha512", "SHA-512"),
    choice("sha512_224", "SHA-512/224"),
    choice("sha512_256", "SHA-512/256"),
    choice("sha3_224", "SHA3-224"),
    choice("sha3_256", "SHA3-256"),
    choice("sha3_384", "SHA3-384"),
    choice("sha3_512", "SHA3-512"),
    choice("keccak224", "Keccak-224"),
    choice("keccak256", "Keccak-256"),
    choice("keccak384", "Keccak-384"),
    choice("keccak512", "Keccak-512"),
    choice("ripemd128", "RIPEMD-128"),
    choice("ripemd160", "RIPEMD-160"),
    choice("ripemd256", "RIPEMD-256"),
    choice("ripemd320", "RIPEMD-320"),
];

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "The secret key (hex unless another format is named)",
        secret: true,
        required: true,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_KEY,
            formats: &[
                ByteFormat::Hex,
                ByteFormat::Utf8,
                ByteFormat::Base64,
                ByteFormat::Latin1,
                ByteFormat::Decimal,
            ],
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    ArgSpec {
        key: "hash",
        label: "Hash",
        help: "The hash function; SHA-256 unless set (CyberChef defaults to MD5)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: HASHES,
            default: "sha256",
        },
    },
    ArgSpec {
        key: "output",
        label: "Output",
        help: "Hex text, or the raw bytes for a following step",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[choice("hex", "Hex"), choice("raw", "Raw bytes")],
            default: "hex",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "hmac",
    title: "HMAC",
    group: OpGroup::Hashing,
    help: "Keyed-hash MAC of the input as hex",
    description: "The HMAC (RFC 2104) of the input bytes under a secret key, with the chosen \
                  hash (SHA-256 unless set; CyberChef defaults to MD5, a poor default for a MAC, so a \
                  recipe from CyberChef names its hash), as lower-case hex or raw bytes. The key is given \
                  as hex, UTF-8, Base64, Latin-1 or decimal bytes and may be empty or any \
                  length. The input is authenticated as bytes, valid UTF-8 or not.",
    names: &[],
    keywords: &["mac", "hash", "signature", "keyed", "digest"],
    args: ARGS,
    build,
    summary: None,
};

struct HmacOp {
    algo: Algo,
    key: Vec<u8>,
    raw: bool,
}

// Written by hand so that the key never reaches a log line or a panic message.
impl std::fmt::Debug for HmacOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HmacOp")
            .field("algo", &self.algo)
            .field("key", &"<secret>")
            .field("raw", &self.raw)
            .finish()
    }
}

impl Operation for HmacOp {
    fn id(&self) -> &str {
        "hmac"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        emit(self.algo.hmac(&self.key, input, cx)?, self.raw, cx.limit)
    }
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = read_args(ARGS, raw)?;
    // Every choice value is a name `Algo` knows (a test walks them all).
    let algo = Algo::named(args.choice("hash")).unwrap_or(Algo::Sha256);
    Ok(Box::new(HmacOp {
        algo,
        key: args.bytes("key").to_vec(),
        raw: args.choice("output") == "raw",
    }))
}
