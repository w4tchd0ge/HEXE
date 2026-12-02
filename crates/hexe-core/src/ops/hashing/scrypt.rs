//! `scrypt`: the scrypt key derivation function (RFC 7914) of the input,
//! as hex.
//!
//! The `scrypt` crate's call cannot be cancelled and allocates
//! `128 × N × r` bytes at once, so the parameters are capped at build, the
//! cost is declared from them (see [`kdf`]) and everything that can refuse
//! does so before the call.
//!
//! `N` is written as its exponent, `log_n` (`N = 2^log_n`; CyberChef's
//! `N = 16384` is `log_n = 14`), because scrypt only defines powers of two
//! and an exponent cannot be written wrongly. The default is CyberChef's,
//! `log_n = 14`.

use serde_json::Value;

use super::algo::{emit, emitted_len, int_u32, read_args};
use super::kdf;
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, Choice, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Largest `log_n` built here (the design's cap: N ≤ 2^20).
pub(super) const MAX_LOG_N: i64 = 20;
/// The default `log_n`: N = 16384 (16 MiB with r = 8), CyberChef's default.
/// Key derivation is refused outright where a recipe runs per payload, so
/// the default need not fit there.
const DEFAULT_LOG_N: i64 = 14;
/// Largest block-size and parallelisation factors built here.
const MAX_FACTOR: i64 = 255;
/// Longest derived key, in bytes.
pub(super) const MAX_KEY_LEN: i64 = 1024;
/// Longest salt, in bytes.
const MAX_SALT: usize = 1024;

const ARGS: &[ArgSpec] = &[
    kdf::salt(MAX_SALT, "Any length (hex unless a format is named)"),
    kdf::int(
        "log_n",
        "N (as log2)",
        "CPU and memory cost: N = 2^log_n (14 is N = 16384)",
        (1, MAX_LOG_N, DEFAULT_LOG_N),
    ),
    kdf::int("r", "r", "Block size factor", (1, MAX_FACTOR, 8)),
    kdf::int("p", "p", "Parallelisation factor", (1, MAX_FACTOR, 1)),
    kdf::int(
        "key_length",
        "Key length",
        "Bytes to derive",
        (1, MAX_KEY_LEN, 64),
    ),
    ArgSpec {
        key: "output",
        label: "Output",
        help: "Hex text, or the raw bytes for a following step",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "hex",
                    label: "Hex",
                },
                Choice {
                    value: "raw",
                    label: "Raw bytes",
                },
            ],
            default: "hex",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "scrypt",
    title: "Scrypt",
    group: OpGroup::Hashing,
    help: "scrypt key derivation of the input password",
    description: "The scrypt key (RFC 7914) derived from the input, as lower-case hex or raw \
                  bytes. The input is the password, taken as bytes (valid UTF-8 or not). The \
                  salt is an argument and is never drawn at random; it is required: a step without it says so and \
                  does not build. N is written as its exponent (log_n 14 is N = 16384); the \
                  defaults are N = 16384, r = 8, p = 1 and a 64-byte key. It holds 128 × N × r \
                  bytes while it runs, so large parameters are refused where memory is limited; \
                  one call cannot be interrupted, so N × r × p is at most 2^23 (about two \
                  seconds).",
    names: &[],
    keywords: &["password", "hash", "kdf", "key", "derive"],
    args: ARGS,
    build,
    summary: None,
};

#[derive(Debug)]
struct Scrypt {
    salt: Vec<u8>,
    log_n: u32,
    r: u32,
    p: u32,
    key_len: usize,
    raw: bool,
}

impl Scrypt {
    /// `(work, memory)` of one call (design note §2: `N × r × p × 4` units;
    /// `128 × N × r` bytes).
    fn declared(&self) -> (u64, u64) {
        let n = 1u64.checked_shl(self.log_n).unwrap_or(u64::MAX);
        let (r, p) = (u64::from(self.r), u64::from(self.p));
        let work = n.saturating_mul(r).saturating_mul(p).saturating_mul(4);
        let memory = 128u64.saturating_mul(r).saturating_mul(n);
        (work, memory)
    }
}

impl Operation for Scrypt {
    fn class(&self) -> crate::ops::OpClass {
        crate::ops::OpClass::Kdf
    }

    fn id(&self) -> &str {
        "scrypt"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if self.salt.is_empty() {
            return Err(kdf::no_salt("a salt of any length"));
        }
        // RFC 7914 §2: N must be below 2^(128·r/8). Only r = 1 can break it
        // within the ranges built here.
        if u64::from(self.log_n) >= u64::from(self.r).saturating_mul(16) {
            return Err(kdf::refused(
                "log_n",
                "scrypt needs N below 2^(16 × r): with r = 1, log_n is at most 15",
            ));
        }
        // Everything that can refuse does so before the call, which cannot
        // be interrupted and allocates all of its memory at once.
        let (work, memory) = self.declared();
        kdf::within_ceiling(work, memory)?;
        if emitted_len(self.key_len, self.raw) > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;
        // The crate's `len` is only read by its password-hash wrapper (not
        // built here); the key length is the output buffer's.
        let log_n = u8::try_from(self.log_n).unwrap_or(u8::MAX);
        let params =
            ::scrypt::Params::new(log_n, self.r, self.p, ::scrypt::Params::RECOMMENDED_LEN)
                .map_err(|_| kdf::refused("log_n", "scrypt does not define these parameters"))?;
        let mut key = vec![0u8; self.key_len];
        ::scrypt::scrypt(input, &self.salt, &params, &mut key)
            .map_err(|_| kdf::refused("key_length", "scrypt cannot derive a key of this length"))?;
        emit(key, self.raw, cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        let (work, memory) = self.declared();
        // The derived key is PBKDF2 output: two compressions per 32 bytes.
        let key = u64::try_from(self.key_len / 16).unwrap_or(u64::MAX);
        kdf::cost(work.saturating_add(key), memory, input_len)
    }
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = read_args(ARGS, raw)?;
    let op = Scrypt {
        salt: args.bytes("salt").to_vec(),
        log_n: int_u32(&args, "log_n"),
        r: int_u32(&args, "r"),
        p: int_u32(&args, "p"),
        key_len: usize::try_from(args.int("key_length")).unwrap_or(0),
        raw: args.choice("output") == "raw",
    };
    // N x r x p x 4 units: N x r x p is at most a quarter of the ceiling.
    let (work, _) = op.declared();
    kdf::over_ceiling(
        "p",
        "N \u{d7} r \u{d7} p",
        work / 4,
        crate::ops::UNCANCELLABLE_WORK / 4,
    )?;
    Ok(Box::new(op))
}
