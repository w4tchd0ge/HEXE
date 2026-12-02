//! The engine behind DES, Triple DES and Blowfish: the 64-bit block ciphers
//! of the RustCrypto `cipher` 0.4 line (`des`, `blowfish`) in CBC, CTR and
//! ECB through `cbc` and `ctr`.
//!
//! Nothing here is hand-rolled: blocks go through the crates' block API, and
//! PKCS#7 padding through their padding API. The data is processed 64 KiB at
//! a time with a cancellation check in between. Nothing is random: the IV is
//! an argument. The options follow CyberChef's `DES Encrypt` and friends;
//! where hexe differs (no CFB/OFB, no empty IV, the no-padding modes offered
//! for encryption too, a 64-bit counter in CTR) the descriptions say so.

use std::fmt;

use ::des::cipher::block_padding::Pkcs7;
use ::des::cipher::consts::U8;
use ::des::cipher::{
    BlockCipher, BlockDecryptMut, BlockEncrypt, BlockEncryptMut, BlockSizeUser, InnerIvInit,
    KeyInit, KeyIvInit, StreamCipher,
};
use serde_json::Value;

use super::cipher_io::{Io, BYTE_FORMATS, RAW_OR_HEX, UNABLE};
use super::{invalid, typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, ByteFormat, Choice, Cost, OpCx, OpError, Operation};

/// The block size of every cipher here, in bytes.
pub(super) const BLOCK: usize = 8;

/// The three ciphers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Algo {
    /// DES (FIPS 46-3): an 8-byte key.
    Des,
    /// Triple DES, EDE with three keys (SP 800-67), or two (K1 K2 K1).
    TripleDes,
    /// Blowfish, big-endian as Schneier specified it: 4 to 56 key bytes.
    Blowfish,
}

impl Algo {
    /// The key as the cipher takes it, or the reason it does not (never
    /// quoting the key).
    fn key(self, key: &[u8]) -> Result<Vec<u8>, ArgsError> {
        let len = key.len();
        let reason = match self {
            Algo::Des if len == 8 => return Ok(key.to_vec()),
            Algo::Des => "DES uses a key length of 8 bytes",
            // Two-key Triple DES is K1 K2 K1, as CyberChef extends it.
            Algo::TripleDes if len == 24 => return Ok(key.to_vec()),
            Algo::TripleDes if len == 16 => {
                let mut k = key.to_vec();
                k.extend_from_slice(key.get(..8).unwrap_or_default());
                return Ok(k);
            }
            Algo::TripleDes => "Triple DES uses 24 bytes, or 16 for two-key Triple DES",
            Algo::Blowfish if (4..=56).contains(&len) => return Ok(key.to_vec()),
            Algo::Blowfish => "Blowfish takes 4 to 56 bytes",
        };
        Err(invalid(
            "key",
            format!("invalid key length: {len} bytes ({reason})"),
        ))
    }

    /// Work per 64 bytes, relative to one hash compression: DES is about
    /// twice one, Triple DES three DES, Blowfish about DES.
    fn weight(self) -> u64 {
        match self {
            Algo::Des | Algo::Blowfish => 2,
            Algo::TripleDes => 6,
        }
    }

    /// The fixed work of the key schedule (Blowfish encrypts 521 blocks).
    fn setup(self) -> u64 {
        match self {
            Algo::Blowfish => 128,
            Algo::Des | Algo::TripleDes => 1,
        }
    }
}

/// The key argument of a cipher of this family; `max` is the longest key it
/// takes.
pub(super) const fn key_arg(help: &'static str, max: usize) -> ArgSpec<'static> {
    ArgSpec {
        key: "key",
        label: "Key",
        help,
        secret: true,
        required: true,
        random_len: None,
        kind: ArgKind::Bytes {
            max,
            formats: BYTE_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    }
}

/// The IV argument, shared by every operation of the family.
pub(super) const IV: ArgSpec = ArgSpec {
    key: "iv",
    label: "IV",
    help: "8 bytes for CBC and CTR; never drawn at random; ECB ignores it; it has no default (give an empty one where none is used)",
    secret: false,
    required: true,
    random_len: Some(BLOCK),
    kind: ArgKind::Bytes {
        max: BLOCK,
        formats: BYTE_FORMATS,
        default_format: ByteFormat::Hex,
        default: "",
    },
};

/// The mode argument.
pub(super) const MODE: ArgSpec = ArgSpec {
    key: "mode",
    label: "Mode",
    help: "CBC and ECB pad with PKCS#7 unless the mode says no padding",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "cbc",
                label: "CBC",
            },
            Choice {
                value: "ctr",
                label: "CTR",
            },
            Choice {
                value: "ecb",
                label: "ECB",
            },
            Choice {
                value: "cbc_no_padding",
                label: "CBC, no padding",
            },
            Choice {
                value: "ecb_no_padding",
                label: "ECB, no padding",
            },
        ],
        default: "cbc",
    },
};

/// The input argument, raw or hex by `default`.
pub(super) const fn input_arg(default: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "input",
        label: "Input",
        help: "Hex input is read leniently: anything that is not a hex digit separates bytes",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default,
        },
    }
}

/// The output argument, raw or hex by `default`.
pub(super) const fn output_arg(default: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "output",
        label: "Output",
        help: "Hex is lower case without separators",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default,
        },
    }
}

/// A block cipher mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Cbc,
    Ctr,
    Ecb,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Cbc => "CBC",
            Mode::Ctr => "CTR",
            Mode::Ecb => "ECB",
        }
    }
}

/// A built encryption or decryption of this family.
struct Block64 {
    id: &'static str,
    algo: Algo,
    decrypt: bool,
    key: Vec<u8>,
    iv: Vec<u8>,
    mode: Mode,
    padding: bool,
    io: Io,
}

impl fmt::Debug for Block64 {
    /// Never the key or the IV.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Block64")
            .field("algo", &self.algo)
            .field("decrypt", &self.decrypt)
            .field("mode", &self.mode)
            .field("padding", &self.padding)
            .finish_non_exhaustive()
    }
}

/// Builds `id` (an operation of `algo`, decrypting or not) from `raw`
/// arguments validated against `specs`.
pub(super) fn build(
    id: &'static str,
    algo: Algo,
    decrypt: bool,
    specs: &[ArgSpec<'_>],
    raw: &Value,
) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(specs, raw)?;
    let key = algo.key(args.bytes("key"))?;
    let (mode, padding) = match args.choice("mode") {
        "ctr" => (Mode::Ctr, false),
        "ecb" => (Mode::Ecb, true),
        "cbc_no_padding" => (Mode::Cbc, false),
        "ecb_no_padding" => (Mode::Ecb, false),
        _ => (Mode::Cbc, true),
    };
    let iv = args.bytes("iv");
    if mode != Mode::Ecb && iv.len() != BLOCK {
        let how = if iv.is_empty() {
            "none is drawn at random: enter one as hex, e.g. 16 hex digits for 8 bytes".to_owned()
        } else {
            format!("{} bytes given", iv.len())
        };
        return Err(invalid(
            "iv",
            format!("{} needs an 8 byte IV; {how}", mode.name()),
        ));
    }
    Ok(Box::new(Block64 {
        id,
        algo,
        decrypt,
        key,
        iv: iv.to_vec(),
        mode,
        padding,
        io: Io {
            input_hex: args.choice("input") == "hex",
            output_hex: args.choice("output") == "hex",
        },
    }))
}

/// Runs `$body` with `$c` naming the cipher type of `$algo`.
macro_rules! per_algo {
    ($algo:expr, $c:ident => $body:expr) => {
        match $algo {
            Algo::Des => {
                type $c = ::des::Des;
                $body
            }
            Algo::TripleDes => {
                type $c = ::des::TdesEde3;
                $body
            }
            Algo::Blowfish => {
                type $c = ::blowfish::Blowfish;
                $body
            }
        }
    };
}

/// A key or IV the crate refused; build checked both, so this does not
/// happen, and should it, the message names nothing.
fn refused(decrypt: bool) -> OpError {
    OpError::Refused(if decrypt {
        UNABLE.to_owned()
    } else {
        "unable to encrypt the input".to_owned()
    })
}

/// Encrypts `data` block by block with `m` (the cipher itself for ECB, a
/// CBC encryptor for CBC), padding the end with PKCS#7 when `padding`; the
/// caller has checked that unpadded data is whole blocks.
fn encrypt_blocks<M>(
    mut m: M,
    data: &[u8],
    padding: bool,
    cx: &OpCx<'_>,
) -> Result<Vec<u8>, OpError>
where
    M: BlockEncryptMut + BlockSizeUser<BlockSize = U8>,
{
    let whole = data.len() - data.len() % BLOCK;
    let (body, tail) = data.split_at(whole);
    let mut out = Vec::with_capacity(whole + BLOCK);
    out.extend_from_slice(body);
    // CHECK_EVERY is a multiple of the block size, so chunks are whole blocks.
    for chunk in out.chunks_mut(CHECK_EVERY) {
        cx.check()?;
        for block in chunk.as_chunks_mut::<BLOCK>().0 {
            m.encrypt_block_mut(block.into());
        }
    }
    if padding {
        out.extend(m.encrypt_padded_vec_mut::<Pkcs7>(tail));
    }
    Ok(out)
}

/// Decrypts whole blocks of `data` with `m`, checking and removing PKCS#7
/// padding from the last block when `padding`.
fn decrypt_blocks<M>(
    mut m: M,
    data: &[u8],
    padding: bool,
    cx: &OpCx<'_>,
) -> Result<Vec<u8>, OpError>
where
    M: BlockDecryptMut + BlockSizeUser<BlockSize = U8>,
{
    if padding && data.is_empty() {
        // Padded ciphertext is at least one block.
        return Err(OpError::Refused(UNABLE.to_owned()));
    }
    let keep = if padding {
        data.len() - BLOCK
    } else {
        data.len()
    };
    let (body, last) = data.split_at(keep);
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(body);
    for chunk in out.chunks_mut(CHECK_EVERY) {
        cx.check()?;
        for block in chunk.as_chunks_mut::<BLOCK>().0 {
            m.decrypt_block_mut(block.into());
        }
    }
    if padding {
        let tail = m
            .decrypt_padded_vec_mut::<Pkcs7>(last)
            .map_err(|_| OpError::Refused(UNABLE.to_owned()))?;
        out.extend(tail);
    }
    Ok(out)
}

/// XORs `buf` with the CTR key stream of `c`, 64 KiB at a time. CTR is its
/// own inverse.
fn ctr_apply<C>(key: &[u8], iv: &[u8], buf: &mut [u8], cx: &OpCx<'_>) -> Result<(), OpError>
where
    C: BlockEncrypt + BlockCipher + KeyInit + BlockSizeUser<BlockSize = U8>,
{
    // Through the cipher: a Blowfish key is not the crate's nominal 56 bytes.
    let cipher = C::new_from_slice(key).map_err(|_| refused(false))?;
    let core = ctr::CtrCore::<C, ctr::flavors::Ctr64BE>::inner_iv_slice_init(cipher, iv)
        .map_err(|_| refused(false))?;
    let mut stream = ctr::Ctr64BE::<C>::from_core(core);
    for chunk in buf.chunks_mut(CHECK_EVERY) {
        cx.check()?;
        stream
            .try_apply_keystream(chunk)
            .map_err(|_| refused(false))?;
    }
    Ok(())
}

impl Block64 {
    fn encrypt(&self, data: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let (key, iv) = (self.key.as_slice(), self.iv.as_slice());
        let fail = |_| refused(false);
        per_algo!(self.algo, C => match self.mode {
            Mode::Ecb => encrypt_blocks(C::new_from_slice(key).map_err(fail)?, data, self.padding, cx),
            Mode::Cbc => encrypt_blocks(
                cbc::Encryptor::<C>::new_from_slices(key, iv).map_err(fail)?,
                data,
                self.padding,
                cx,
            ),
            Mode::Ctr => {
                let mut buf = data.to_vec();
                ctr_apply::<C>(key, iv, &mut buf, cx)?;
                Ok(buf)
            }
        })
    }

    fn decrypt(&self, data: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let (key, iv) = (self.key.as_slice(), self.iv.as_slice());
        let fail = |_| refused(true);
        per_algo!(self.algo, C => match self.mode {
            Mode::Ecb => decrypt_blocks(C::new_from_slice(key).map_err(fail)?, data, self.padding, cx),
            Mode::Cbc => decrypt_blocks(
                cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(fail)?,
                data,
                self.padding,
                cx,
            ),
            Mode::Ctr => {
                let mut buf = data.to_vec();
                ctr_apply::<C>(key, iv, &mut buf, cx)?;
                Ok(buf)
            }
        })
    }
}

impl Operation for Block64 {
    fn id(&self) -> &str {
        self.id
    }

    /// The cipher's work on a working copy of the data, plus hex text twice
    /// its size.
    fn cost(&self, input_len: usize) -> Cost {
        let linear = Cost::linear(input_len);
        Cost {
            work: linear
                .work
                .saturating_mul(self.algo.weight())
                .saturating_add(self.algo.setup()),
            memory: u64::try_from(input_len)
                .unwrap_or(u64::MAX)
                .saturating_add(64),
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let data = self.io.read(input);
        let n = data.len();
        let blocks = self.mode != Mode::Ctr;
        if blocks && !n.is_multiple_of(BLOCK) && (self.decrypt || !self.padding) {
            let message = if self.decrypt {
                "the ciphertext is not a multiple of 8 bytes; the last block is short"
            } else {
                "without padding the input must be a multiple of 8 bytes; the last block is short"
            };
            return Err(OpError::Invalid {
                offset: n - n % BLOCK,
                message: message.to_owned(),
            });
        }
        // What will be written, refused before any work is done: padding
        // adds up to a block, and a plaintext is never longer than its
        // ciphertext.
        let raw = match (self.decrypt, blocks && self.padding) {
            (false, true) => (n / BLOCK + 1) * BLOCK,
            (true, true) => n.saturating_sub(BLOCK),
            (_, false) => n,
        };
        if self.io.written(raw) > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let out = if self.decrypt {
            self.decrypt(&data, cx)?
        } else {
            self.encrypt(&data, cx)?
        };
        cx.check()?;
        self.io.write(&out, cx.limit)
    }
}
