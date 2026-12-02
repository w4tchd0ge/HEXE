//! `argon2`: the Argon2 password hash (RFC 9106; Argon2i, Argon2d or
//! Argon2id, version 0x13) of the input.
//!
//! The `argon2` crate's call cannot be cancelled and allocates `memory_kib`
//! KiB at once (it accepts up to `u32::MAX` KiB), so memory, passes and lanes
//! are capped at build, the cost is declared from them (see [`kdf`]) and
//! everything that can refuse does so before the parameters reach the crate.
//! Lanes are computed one after another (the crate's `parallel` feature is
//! never enabled); the result does not depend on that.
//!
//! The encoded form is the reference implementation's:
//! `$argon2<type>$v=19$m=<KiB>,t=<passes>,p=<lanes>$<salt>$<hash>`, salt and
//! hash in standard Base64 without padding. Like the reference it carries
//! neither the secret key nor the associated data.

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine;
use serde_json::Value;

use super::algo::{emit, emitted_len, int_u32, invalid, read_args};
use super::kdf;
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Choice, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation,
};

/// Most passes built here (the design's cap).
pub(super) const MAX_PASSES: i64 = 16;
/// Most lanes built here (the design's cap).
pub(super) const MAX_LANES: i64 = 8;
/// Smallest memory Argon2 defines (8 KiB per lane, one lane).
const MIN_MEMORY_KIB: i64 = 8;
/// Largest memory that can be written: 1 GiB. What may actually run is
/// decided by the profile's memory budget, which is far below it.
pub(super) const MAX_MEMORY_KIB: i64 = 1024 * 1024;
/// Shortest and longest hash, in bytes.
const HASH_LEN: (i64, i64) = (4, 1024);
/// Shortest salt Argon2 defines, in bytes.
const MIN_SALT: usize = 8;
/// Longest salt and secret key, in bytes.
const MAX_SALT: usize = 1024;
/// Longest associated data the crate carries, in bytes.
const MAX_ASSOCIATED: usize = 32;

const fn choice(value: &'static str, label: &'static str) -> Choice<'static> {
    Choice { value, label }
}

const fn choices(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    choices: &'static [Choice<'static>],
    default: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice { choices, default },
    }
}

const KEY_FORMATS: &[ByteFormat] = &[
    ByteFormat::Hex,
    ByteFormat::Utf8,
    ByteFormat::Base64,
    ByteFormat::Latin1,
];

const ARGS: &[ArgSpec] = &[
    kdf::salt(MAX_SALT, "At least 8 bytes (hex unless a format is named)"),
    kdf::int(
        "passes",
        "Iterations",
        "Passes over the memory (t)",
        (1, MAX_PASSES, 3),
    ),
    kdf::int(
        "memory_kib",
        "Memory (KiB)",
        "Memory in KiB (m), at least 8 per lane",
        (MIN_MEMORY_KIB, MAX_MEMORY_KIB, 4096),
    ),
    kdf::int("lanes", "Parallelism", "Lanes (p)", (1, MAX_LANES, 1)),
    kdf::int(
        "hash_length",
        "Hash length",
        "Bytes of hash",
        (HASH_LEN.0, HASH_LEN.1, 32),
    ),
    choices(
        "type",
        "Type",
        "The Argon2 variant",
        &[
            choice("argon2i", "Argon2i"),
            choice("argon2d", "Argon2d"),
            choice("argon2id", "Argon2id"),
        ],
        "argon2i",
    ),
    choices(
        "output",
        "Output",
        "The encoded hash string, the hash as hex, or its raw bytes",
        &[
            choice("encoded", "Encoded hash"),
            choice("hex", "Hex hash"),
            choice("raw", "Raw hash"),
        ],
        "encoded",
    ),
    ArgSpec {
        key: "key",
        label: "Secret key",
        help: "Optional secret (K, a pepper); empty for none",
        secret: true,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_SALT,
            formats: KEY_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    ArgSpec {
        key: "associated_data",
        label: "Associated data",
        help: "Optional data bound into the hash (X), at most 32 bytes",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_ASSOCIATED,
            formats: KEY_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "argon2",
    title: "Argon2",
    group: OpGroup::Hashing,
    help: "Argon2 hash of the input password",
    description: "The Argon2 hash (RFC 9106, version 19) of the input, as the encoded \
                  `$argon2…` string, hex or raw bytes. The input is the password, taken as \
                  bytes (valid UTF-8 or not). The salt is an argument of at least 8 bytes and \
                  is never drawn at random; it is required: a step without it does not build. Defaults: \
                  Argon2i, 3 iterations, 4096 KiB, 1 lane, 32 bytes. It holds the whole memory \
                  while it runs, so large values are refused where memory is limited; one call \
                  cannot be interrupted, so memory_kib × passes is at most 2^21. An \
                  optional secret key and associated data enter the hash but not the encoded \
                  string.",
    names: &[],
    keywords: &[
        "password", "hash", "kdf", "argon2i", "argon2d", "argon2id", "phc",
    ],
    args: ARGS,
    build,
    summary: None,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Encoded,
    Hex,
    Raw,
}

struct Argon2 {
    salt: Vec<u8>,
    key: Vec<u8>,
    associated: Vec<u8>,
    passes: u32,
    memory_kib: u32,
    lanes: u32,
    hash_len: usize,
    algorithm: ::argon2::Algorithm,
    output: Output,
}

// Written by hand so that the secret key never reaches a log line.
impl std::fmt::Debug for Argon2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Argon2")
            .field("algorithm", &self.algorithm)
            .field("passes", &self.passes)
            .field("memory_kib", &self.memory_kib)
            .field("lanes", &self.lanes)
            .field("hash_len", &self.hash_len)
            .field("output", &self.output)
            .field("key", &"<secret>")
            .finish_non_exhaustive()
    }
}

impl Argon2 {
    /// `(work, memory)` of one call (design note §2:
    /// `memory_kib × passes × 16` units; `memory_kib × 1024` bytes).
    fn declared(&self) -> (u64, u64) {
        let m = u64::from(self.memory_kib);
        (
            m.saturating_mul(u64::from(self.passes)).saturating_mul(16),
            m.saturating_mul(1024),
        )
    }

    /// The encoded string up to and including the `$` before the hash.
    fn header(&self) -> String {
        let mut text = format!(
            "${}$v=19$m={},t={},p={}$",
            self.algorithm.as_str(),
            self.memory_kib,
            self.passes,
            self.lanes
        );
        STANDARD_NO_PAD.encode_string(&self.salt, &mut text);
        text.push('$');
        text
    }
}

impl Operation for Argon2 {
    fn class(&self) -> crate::ops::OpClass {
        crate::ops::OpClass::Kdf
    }

    fn id(&self) -> &str {
        "argon2"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if self.salt.is_empty() {
            return Err(kdf::no_salt("at least 8 bytes"));
        }
        // RFC 9106 §3.1: at least 8 KiB of memory per lane.
        if self.memory_kib < self.lanes.saturating_mul(8) {
            return Err(kdf::refused(
                "memory_kib",
                format!(
                    "Argon2 needs 8 KiB per lane: at least {} for {} lanes",
                    self.lanes.saturating_mul(8),
                    self.lanes
                ),
            ));
        }
        // Everything that can refuse does so before the call, which cannot
        // be interrupted and allocates all of its memory at once.
        let (work, memory) = self.declared();
        kdf::within_ceiling(work, memory)?;
        let header = match self.output {
            Output::Encoded => self.header(),
            Output::Hex | Output::Raw => String::new(),
        };
        let out_len = match self.output {
            // Unpadded Base64: ⌈4n / 3⌉ characters.
            Output::Encoded => header
                .len()
                .saturating_add(self.hash_len.saturating_mul(4).div_ceil(3)),
            Output::Hex => emitted_len(self.hash_len, false),
            Output::Raw => self.hash_len,
        };
        if out_len > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;

        let failed = |_| OpError::Refused("argon2: the parameters were not accepted".to_owned());
        let data = ::argon2::AssociatedData::new(&self.associated).map_err(failed)?;
        let params = ::argon2::ParamsBuilder::new()
            .m_cost(self.memory_kib)
            .t_cost(self.passes)
            .p_cost(self.lanes)
            .output_len(self.hash_len)
            .data(data)
            .build()
            .map_err(failed)?;
        let context = ::argon2::Argon2::new_with_secret(
            &self.key,
            self.algorithm,
            ::argon2::Version::V0x13,
            params,
        )
        .map_err(failed)?;
        let mut hash = vec![0u8; self.hash_len];
        context
            .hash_password_into(input, &self.salt, &mut hash)
            .map_err(failed)?;
        match self.output {
            Output::Encoded => {
                let mut text = header;
                STANDARD_NO_PAD.encode_string(&hash, &mut text);
                Ok(text.into_bytes())
            }
            Output::Hex => emit(hash, false, cx.limit),
            Output::Raw => emit(hash, true, cx.limit),
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        let (work, memory) = self.declared();
        kdf::cost(work, memory, input_len)
    }
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = read_args(ARGS, raw)?;
    let salt = args.bytes("salt");
    if !salt.is_empty() && salt.len() < MIN_SALT {
        return Err(invalid(
            "salt",
            format!("Argon2 needs at least 8 bytes of salt, not {}", salt.len()),
        ));
    }
    // memory_kib x passes x 16 units: memory_kib x passes is at most a
    // sixteenth of the ceiling.
    let (memory_kib, passes) = (args.int("memory_kib"), args.int("passes"));
    kdf::over_ceiling(
        "passes",
        "memory_kib \u{d7} passes",
        u64::try_from(memory_kib.saturating_mul(passes)).unwrap_or(u64::MAX),
        crate::ops::UNCANCELLABLE_WORK / 16,
    )?;
    Ok(Box::new(Argon2 {
        salt: salt.to_vec(),
        key: args.bytes("key").to_vec(),
        associated: args.bytes("associated_data").to_vec(),
        passes: int_u32(&args, "passes"),
        memory_kib: int_u32(&args, "memory_kib"),
        lanes: int_u32(&args, "lanes"),
        hash_len: usize::try_from(args.int("hash_length")).unwrap_or(0),
        algorithm: match args.choice("type") {
            "argon2d" => ::argon2::Algorithm::Argon2d,
            "argon2id" => ::argon2::Algorithm::Argon2id,
            _ => ::argon2::Algorithm::Argon2i,
        },
        output: match args.choice("output") {
            "hex" => Output::Hex,
            "raw" => Output::Raw,
            _ => Output::Encoded,
        },
    }))
}
