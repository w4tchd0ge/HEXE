//! `bcrypt`: the bcrypt password hash of the input, as a `$2b$` string.
//!
//! The `bcrypt` crate is used for the raw function only
//! (`bcrypt::bcrypt(cost, salt, password) -> [u8; 24]`); this module does
//! what its feature-gated wrapper would: checks the cost, prepares the
//! password and writes the hash string.
//!
//! **Password rule** (OpenBSD `$2b$`, and what bcryptjs, CyberChef's
//! library, computes): a NUL byte is appended to the input, and the first
//! 72 bytes of the result are hashed. So input bytes past the 72nd are
//! ignored, and a 72-byte input is hashed without its terminator. The input
//! is taken as bytes: a NUL inside it is hashed like any other byte and does
//! not end the password (C `crypt()` implementations stop there).
//!
//! **Hash string**: `$2b$`, the cost as two digits, `$`, the 16 salt bytes
//! as 22 characters and the first 23 bytes of the raw output as 31
//! characters, both in bcrypt's own Base64 alphabet without padding.

use base64::engine::general_purpose::NO_PAD;
use base64::engine::GeneralPurpose;
use base64::Engine;
use serde_json::Value;

use super::algo::{int_u32, invalid, read_args};
use super::kdf;
use crate::ops::{ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Smallest cost bcrypt defines.
const MIN_COST: i64 = 4;
/// Largest cost built here (bcrypt itself allows 31): 2^15 x 1024 units is
/// [`UNCANCELLABLE_WORK`](crate::ops::UNCANCELLABLE_WORK), about 1.7 s; cost
/// 16 took 3.4 s and cannot be interrupted.
pub(super) const MAX_COST: i64 = 15;
/// CyberChef's default rounds.
const DEFAULT_COST: i64 = 10;
/// Bytes of salt bcrypt takes.
const SALT_LEN: usize = 16;
/// Bytes of password (terminator included) bcrypt uses.
const MAX_PASSWORD: usize = 72;
/// Length of the hash string.
const HASH_LEN: usize = 60;
/// Bytes of the raw output that the hash string carries.
const DIGEST_LEN: usize = 23;

/// bcrypt's Base64: its own alphabet (`./A-Za-z0-9`), no padding.
const BCRYPT_BASE64: GeneralPurpose = GeneralPurpose::new(&base64::alphabet::BCRYPT, NO_PAD);

const ARGS: &[ArgSpec] = &[
    kdf::int(
        "cost",
        "Cost (rounds)",
        "Work factor: 2^cost key expansions",
        (MIN_COST, MAX_COST, DEFAULT_COST),
    ),
    kdf::salt(SALT_LEN, "Exactly 16 bytes (hex unless a format is named)"),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "bcrypt",
    title: "Bcrypt",
    group: OpGroup::Hashing,
    help: "bcrypt hash of the input password ($2b$)",
    description: "The bcrypt hash of the input, as a 60-character `$2b$` string. The input is \
                  the password, taken as bytes (valid UTF-8 or not): a NUL is appended and the \
                  first 72 bytes are hashed, so longer passwords are cut there. The salt is an \
                  argument of exactly 16 bytes and is never drawn at random; without one the \
                  step fails when it runs. Cost 4 to 15, 10 unless set; each step up doubles \
                  the work.",
    names: &[],
    keywords: &["password", "hash", "kdf", "blowfish", "crypt"],
    args: ARGS,
    build,
    summary: None,
};

#[derive(Debug)]
struct Bcrypt {
    cost: u32,
    /// `None` until a salt is supplied.
    salt: Option<[u8; SALT_LEN]>,
}

impl Operation for Bcrypt {
    fn class(&self) -> crate::ops::OpClass {
        crate::ops::OpClass::Kdf
    }

    fn id(&self) -> &str {
        "bcrypt"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let Some(salt) = self.salt else {
            return Err(kdf::no_salt("exactly 16 bytes"));
        };
        // Everything that can refuse does so before the hash, which cannot
        // be interrupted.
        if HASH_LEN > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;
        let mut password = Vec::with_capacity(input.len().min(MAX_PASSWORD) + 1);
        password.extend(input.iter().take(MAX_PASSWORD));
        password.push(0);
        password.truncate(MAX_PASSWORD);
        // The crate asserts 1..=72 password bytes and a cost below 32: the
        // lines above and the argument's range (4..=15) guarantee both.
        let raw = ::bcrypt::bcrypt(self.cost, salt, &password);
        let mut out = format!("$2b${:02}$", self.cost);
        BCRYPT_BASE64.encode_string(salt, &mut out);
        BCRYPT_BASE64.encode_string(
            raw.iter().take(DIGEST_LEN).copied().collect::<Vec<u8>>(),
            &mut out,
        );
        Ok(out.into_bytes())
    }

    fn cost(&self, input_len: usize) -> Cost {
        // The password is at most 72 bytes: next to 2^cost key expansions
        // its length is nothing, so the cost is the arguments' alone.
        let _ = input_len;
        Cost {
            work: work(self.cost),
            memory: 0,
        }
    }
}

/// Work units of one hash at `cost` (design note §2: `2^cost × 1024`).
pub(super) fn work(cost: u32) -> u64 {
    1u64.checked_shl(cost)
        .unwrap_or(u64::MAX)
        .saturating_mul(1024)
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = read_args(ARGS, raw)?;
    let salt = args.bytes("salt");
    let salt = if salt.is_empty() {
        None
    } else {
        Some(<[u8; SALT_LEN]>::try_from(salt).map_err(|_| {
            invalid(
                "salt",
                format!("bcrypt needs exactly 16 bytes of salt, not {}", salt.len()),
            )
        })?)
    };
    Ok(Box::new(Bcrypt {
        cost: int_u32(&args, "cost"),
        salt,
    }))
}
