//! `pbkdf2`: derive a key from a passphrase with PBKDF2-HMAC (RFC 8018).
//!
//! The derivation is the `pbkdf2` crate's over `hmac`. The arguments are
//! CyberChef's (`Derive PBKDF2 key`), with one difference: an empty salt is
//! an empty salt, never a random one. The work, iterations times output
//! blocks, is declared as the cost and so charged before the call.

use std::fmt;

use serde_json::Value;

use super::{invalid, push_hex, typed};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Capped, Choice, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation, UNCANCELLABLE_WORK,
};

/// Most iterations accepted (docs/design/transmutations-engine.md §2).
pub(super) const MAX_ITERATIONS: i64 = 10_000_000;

/// Largest derived key, in bits.
pub(super) const MAX_KEY_BITS: i64 = 8192;

/// Cap on the passphrase and on the salt, in bytes.
const MAX_INPUT: usize = 4096;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "passphrase",
        label: "Passphrase",
        help: "What the key is derived from; the operation's input is not used",
        secret: true,
        required: true,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_INPUT,
            formats: &[
                ByteFormat::Utf8,
                ByteFormat::Latin1,
                ByteFormat::Hex,
                ByteFormat::Base64,
            ],
            default_format: ByteFormat::Utf8,
            default: "",
        },
    },
    ArgSpec {
        key: "key_size",
        label: "Key size",
        help: "Bits of key to derive; a multiple of 8",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 8,
            max: MAX_KEY_BITS,
            default: 128,
        },
    },
    ArgSpec {
        key: "iterations",
        label: "Iterations",
        help: "Rounds of HMAC per output block; the cost grows with it",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: MAX_ITERATIONS,
            default: 1,
        },
    },
    ArgSpec {
        key: "hash",
        label: "Hashing function",
        help: "The hash inside HMAC",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "sha1",
                    label: "SHA-1",
                },
                Choice {
                    value: "sha256",
                    label: "SHA-256",
                },
                Choice {
                    value: "sha384",
                    label: "SHA-384",
                },
                Choice {
                    value: "sha512",
                    label: "SHA-512",
                },
                Choice {
                    value: "md5",
                    label: "MD5",
                },
            ],
            default: "sha1",
        },
    },
    ArgSpec {
        key: "salt",
        label: "Salt",
        help: "Used as given; an empty salt is an empty salt, none is drawn at random",
        secret: false,
        required: true,
        random_len: Some(16),
        kind: ArgKind::Bytes {
            max: MAX_INPUT,
            formats: &[
                ByteFormat::Hex,
                ByteFormat::Utf8,
                ByteFormat::Latin1,
                ByteFormat::Base64,
            ],
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "pbkdf2",
    title: "Derive PBKDF2 key",
    group: OpGroup::Crypto,
    help: "Derive a key from a passphrase (PBKDF2-HMAC), as hex",
    description: "Derives a key from the passphrase argument with PBKDF2 (RFC 8018) over \
        HMAC-SHA-1, SHA-256, SHA-384, SHA-512 or MD5 and writes it as lower-case hex. The \
        operation's input is not used. The salt is used exactly as given: an empty salt is an \
        empty salt (CyberChef draws a random one instead; hexe never does, so a run can be \
        repeated). The cost is the iterations times the output blocks, charged before the \
        derivation starts. One call cannot be interrupted, so it is held to about two \
        seconds: at most 8,388,607 iterations for one block of SHA-1 or MD5 (3,728,270 for \
        SHA-256, 3,050,402 for SHA-384 and SHA-512), fewer for a longer key, which the \
        refusal states; at most 8192 bits.",
    names: &["Derive PBKDF2 key"],
    keywords: &[
        "kdf",
        "key derivation",
        "password",
        "passphrase",
        "pkcs5",
        "hmac",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// The hash inside HMAC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
    Md5,
}

impl Hash {
    /// Bytes of one output block.
    fn len(self) -> usize {
        match self {
            Hash::Md5 => 16,
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    /// Work units of one iteration for one output block (two compressions):
    /// what it takes in release at about 50 ns a unit, the unit of the other
    /// key derivations (measured 2026-11-30, `ops::int_tests::kdf_timings`:
    /// SHA-1 197 ns, MD5 208 ns, SHA-256 427 ns, SHA-384 and SHA-512 555 ns).
    fn units(self) -> u64 {
        match self {
            Hash::Sha1 | Hash::Md5 => 4,
            Hash::Sha256 => 9,
            Hash::Sha384 | Hash::Sha512 => 11,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Hash::Md5 => "MD5",
            Hash::Sha1 => "SHA-1",
            Hash::Sha256 => "SHA-256",
            Hash::Sha384 => "SHA-384",
            Hash::Sha512 => "SHA-512",
        }
    }
}

/// A built `pbkdf2`.
struct Pbkdf2 {
    passphrase: Vec<u8>,
    salt: Vec<u8>,
    hash: Hash,
    iterations: u32,
    /// Bytes of key.
    key_len: usize,
}

impl fmt::Debug for Pbkdf2 {
    /// Never the passphrase.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pbkdf2")
            .field("hash", &self.hash)
            .field("iterations", &self.iterations)
            .field("key_len", &self.key_len)
            .finish_non_exhaustive()
    }
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let bits = args.int("key_size");
    if bits % 8 != 0 {
        return Err(invalid("key_size", "expected a multiple of 8 bits"));
    }
    let op = Pbkdf2 {
        passphrase: args.bytes("passphrase").to_vec(),
        salt: args.bytes("salt").to_vec(),
        hash: match args.choice("hash") {
            "sha256" => Hash::Sha256,
            "sha384" => Hash::Sha384,
            "sha512" => Hash::Sha512,
            "md5" => Hash::Md5,
            _ => Hash::Sha1,
        },
        // Both are within their ranges by the parser.
        iterations: u32::try_from(args.int("iterations")).unwrap_or(1),
        key_len: usize::try_from(bits / 8).unwrap_or(1),
    };
    // One call cannot be interrupted: the iterations are capped so that it
    // stays within the ceiling for this key size and hash.
    let max = op.max_iterations();
    if u64::from(op.iterations) > max {
        return Err(invalid(
            "iterations",
            format!(
                "at most {max} for a {bits}-bit key with {} in one call, which cannot be \
                 interrupted; this is {}",
                op.hash.name(),
                op.iterations
            ),
        ));
    }
    Ok(Box::new(op))
}

impl Pbkdf2 {
    /// Output blocks of the derived key.
    fn blocks(&self) -> u64 {
        u64::try_from(self.key_len.div_ceil(self.hash.len())).unwrap_or(u64::MAX)
    }

    /// The most iterations one call may take for this key size and hash
    /// ([`UNCANCELLABLE_WORK`]).
    fn max_iterations(&self) -> u64 {
        (UNCANCELLABLE_WORK - 1) / self.blocks().saturating_mul(self.hash.units()).max(1)
    }
}

impl Operation for Pbkdf2 {
    fn class(&self) -> crate::ops::OpClass {
        crate::ops::OpClass::Kdf
    }

    fn id(&self) -> &str {
        SPEC.id
    }

    /// The hash's units ([`Hash::units`]) per iteration and output block,
    /// whatever the input (which is not read).
    fn cost(&self, _input_len: usize) -> Cost {
        Cost {
            work: u64::from(self.iterations)
                .saturating_mul(self.blocks())
                .saturating_mul(self.hash.units())
                .saturating_add(1),
            memory: 0,
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, _input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The derivation cannot be interrupted: a caller that applies the
        // built operation directly is held to the same ceiling as a recipe.
        let work = self.cost(0).work;
        if work > UNCANCELLABLE_WORK {
            return Err(OpError::Cost {
                what: "work",
                need: work,
                have: UNCANCELLABLE_WORK,
            });
        }
        if self.key_len.saturating_mul(2) > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;
        let mut key = vec![0u8; self.key_len];
        let (pass, salt, rounds) = (&self.passphrase, &self.salt, self.iterations);
        match self.hash {
            Hash::Sha1 => ::pbkdf2::pbkdf2_hmac::<sha1::Sha1>(pass, salt, rounds, &mut key),
            Hash::Sha256 => ::pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pass, salt, rounds, &mut key),
            Hash::Sha384 => ::pbkdf2::pbkdf2_hmac::<sha2::Sha384>(pass, salt, rounds, &mut key),
            Hash::Sha512 => ::pbkdf2::pbkdf2_hmac::<sha2::Sha512>(pass, salt, rounds, &mut key),
            Hash::Md5 => ::pbkdf2::pbkdf2_hmac::<md5::Md5>(pass, salt, rounds, &mut key),
        }
        let mut out = Capped::new(cx.limit, key.len() * 2);
        push_hex(&mut out, &key)?;
        Ok(out.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A derivation over the ceiling never starts, even when applied
    /// directly to an operation the build would have refused (TX-T1R
    /// should-fix 7: scrypt and Argon2 had this guard, PBKDF2 did not).
    #[test]
    fn a_direct_apply_over_the_ceiling_is_refused_before_any_work() {
        let op = Pbkdf2 {
            passphrase: b"p".to_vec(),
            salt: Vec::new(),
            hash: Hash::Sha512,
            iterations: 10_000_000,
            key_len: 1024,
        };
        let need = op.cost(0).work;
        assert!(need > UNCANCELLABLE_WORK);
        assert_eq!(
            op.apply(b""),
            Err(OpError::Cost {
                what: "work",
                need,
                have: UNCANCELLABLE_WORK,
            })
        );
    }
}
