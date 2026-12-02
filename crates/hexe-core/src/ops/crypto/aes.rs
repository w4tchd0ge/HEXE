//! `aes-encrypt` and `aes-decrypt`: AES-128/192/256 in CBC, CTR, GCM and ECB.
//!
//! The ciphers are the RustCrypto crates (`aes`, `cbc`, `ctr`, `aes-gcm`);
//! ECB is the block cipher applied block by block through the same padding
//! API. Nothing here is hand-rolled, and nothing is random: the IV is an
//! argument. The options follow CyberChef's `AES Encrypt` / `AES Decrypt`;
//! where hexe differs (no CFB/OFB, no empty IV, the GCM tag appended by
//! default) the descriptions say so.

use std::borrow::Cow;
use std::fmt;

use ::aes::cipher::block_padding::{NoPadding, Pkcs7};
use ::aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyInit, KeyIvInit, StreamCipher};
use ::aes::{Aes128, Aes192, Aes256};
use aes_gcm::aead::consts::{U12, U13, U14, U15, U16};
use aes_gcm::aead::generic_array::typenum::Unsigned;
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::AeadInPlace;
use aes_gcm::AesGcm;
use serde_json::Value;

use super::{invalid, push_hex, typed};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Capped, Choice, Cost, OpCx, OpError, OpGroup,
    OpSpec, Operation,
};

/// The AES block size, in bytes.
const BLOCK: usize = 16;

/// Cap on the additional authenticated data, in bytes.
const MAX_AAD: usize = 64 * 1024;

/// What a decryption that does not work out says. It is the same for a bad
/// key, bad padding and a bad tag, and names no argument value.
const UNABLE: &str = "unable to decrypt the input with these parameters";

const BYTE_FORMATS: &[ByteFormat] = &[
    ByteFormat::Hex,
    ByteFormat::Utf8,
    ByteFormat::Latin1,
    ByteFormat::Base64,
];

const KEY: ArgSpec = ArgSpec {
    key: "key",
    label: "Key",
    help: "16, 24 or 32 bytes: AES-128, AES-192 or AES-256; it has no default",
    secret: true,
    required: true,
    random_len: None,
    kind: ArgKind::Bytes {
        // Longer than any valid key, so that a wrong length gets the
        // message that lists the valid ones.
        max: 64,
        formats: BYTE_FORMATS,
        default_format: ByteFormat::Hex,
        default: "",
    },
};

const IV: ArgSpec = ArgSpec {
    key: "iv",
    label: "IV",
    help: "16 bytes for CBC and CTR, 12 or 16 for GCM; never drawn at random; ECB ignores it; it has no default (give an empty one where none is used)",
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

const MODE: ArgSpec = ArgSpec {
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
                value: "gcm",
                label: "GCM",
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

const RAW_OR_HEX: &[Choice] = &[
    Choice {
        value: "raw",
        label: "Raw",
    },
    Choice {
        value: "hex",
        label: "Hex",
    },
];

const AAD: ArgSpec = ArgSpec {
    key: "aad",
    label: "Additional data",
    help: "GCM only: authenticated with the message, not encrypted",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bytes {
        max: MAX_AAD,
        formats: BYTE_FORMATS,
        default_format: ByteFormat::Hex,
        default: "",
    },
};

const TAG_LENGTH: ArgSpec = ArgSpec {
    key: "tag_length",
    label: "Tag length",
    help: "GCM only: bytes in the authentication tag",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 12,
        max: 16,
        default: 16,
    },
};

const ENCRYPT_ARGS: &[ArgSpec] = &[
    KEY,
    IV,
    MODE,
    ArgSpec {
        key: "input",
        label: "Input",
        help: "Hex input is read leniently: anything that is not a hex digit separates bytes",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default: "raw",
        },
    },
    ArgSpec {
        key: "output",
        label: "Output",
        help: "Hex is lower case without separators",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default: "hex",
        },
    },
    AAD,
    ArgSpec {
        key: "include_iv",
        label: "Include IV",
        help: "Write the IV before or after the ciphertext",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "off",
                    label: "IV not in output",
                },
                Choice {
                    value: "prepend",
                    label: "IV prepended",
                },
                Choice {
                    value: "append",
                    label: "IV appended",
                },
            ],
            default: "off",
        },
    },
    ArgSpec {
        key: "tag",
        label: "GCM tag",
        help: "Appended to the ciphertext, or as a `Tag:` line after a blank line",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "append",
                    label: "Tag appended",
                },
                Choice {
                    value: "text",
                    label: "Tag as text",
                },
            ],
            default: "append",
        },
    },
    TAG_LENGTH,
];

const DECRYPT_ARGS: &[ArgSpec] = &[
    KEY,
    IV,
    MODE,
    ArgSpec {
        key: "input",
        label: "Input",
        help: "Hex input is read leniently: anything that is not a hex digit separates bytes",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default: "hex",
        },
    },
    ArgSpec {
        key: "output",
        label: "Output",
        help: "Hex is lower case without separators",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: RAW_OR_HEX,
            default: "raw",
        },
    },
    ArgSpec {
        key: "tag",
        label: "GCM tag",
        help: "12 to 16 bytes; empty takes the tag from the end of the input",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: BLOCK,
            formats: BYTE_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    AAD,
    ArgSpec {
        key: "iv_from_input",
        label: "IV from input",
        help: "Take the IV from the start or the end of the input instead of the argument",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "off",
                    label: "IV from the argument",
                },
                Choice {
                    value: "from_start",
                    label: "IV from start",
                },
                Choice {
                    value: "from_end",
                    label: "IV from end",
                },
            ],
            default: "off",
        },
    },
    ArgSpec {
        key: "iv_length",
        label: "IV length",
        help: "Bytes of IV taken from the input; 12 is for GCM only",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "16",
                    label: "16-byte IV",
                },
                Choice {
                    value: "12",
                    label: "12-byte IV",
                },
            ],
            default: "16",
        },
    },
    TAG_LENGTH,
];

/// Registry entry for encryption.
pub(super) const ENCRYPT: OpSpec = OpSpec {
    id: "aes-encrypt",
    title: "AES encrypt",
    group: OpGroup::Crypto,
    help: "Encrypt with AES in CBC, CTR, GCM or ECB mode",
    description: "Encrypts the input with AES (FIPS 197); the key length picks AES-128, \
        AES-192 or AES-256. Modes: CBC and ECB (PKCS#7 padding, or none when the input is a \
        multiple of 16 bytes), CTR (a 128-bit big-endian counter starting at the IV) and GCM. \
        CFB and OFB are not available. The IV is always an argument and is never drawn at \
        random: 16 bytes for CBC and CTR, 12 or 16 for GCM; an empty IV is refused. In GCM the \
        tag is appended to the ciphertext, or written CyberChef's way as a `Tag:` line after a \
        blank line. The input is bytes, or hex read leniently; it need not be text.",
    names: &[],
    keywords: &[
        "cipher",
        "rijndael",
        "cbc",
        "ctr",
        "gcm",
        "ecb",
        "encryption",
    ],
    args: ENCRYPT_ARGS,
    build: build_encrypt,
    summary: None,
};

/// Registry entry for decryption.
pub(super) const DECRYPT: OpSpec = OpSpec {
    id: "aes-decrypt",
    title: "AES decrypt",
    group: OpGroup::Crypto,
    help: "Decrypt AES in CBC, CTR, GCM or ECB mode",
    description: "Decrypts the input with AES (FIPS 197); the key length picks AES-128, \
        AES-192 or AES-256. Modes: CBC and ECB (PKCS#7 padding checked and removed, or kept in \
        the no-padding modes), CTR and GCM. CFB and OFB are not available. The IV is an \
        argument (16 bytes for CBC and CTR, 12 or 16 for GCM) or is taken from the start or the \
        end of the input. In GCM the tag is an argument, or the last bytes of the input when \
        the argument is empty; a tag that does not verify gives no output. A failure says only \
        that the input could not be decrypted with these parameters. The input is hex read \
        leniently, or bytes; the output need not be text.",
    names: &[],
    keywords: &[
        "cipher",
        "rijndael",
        "cbc",
        "ctr",
        "gcm",
        "ecb",
        "decryption",
    ],
    args: DECRYPT_ARGS,
    build: build_decrypt,
    summary: None,
};

/// A block cipher mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Cbc,
    Ctr,
    Gcm,
    Ecb,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Cbc => "CBC",
            Mode::Ctr => "CTR",
            Mode::Gcm => "GCM",
            Mode::Ecb => "ECB",
        }
    }

    /// Whether the mode works on whole blocks.
    fn is_block(self) -> bool {
        matches!(self, Mode::Cbc | Mode::Ecb)
    }
}

/// Where the IV of a decryption comes from, and of an encryption goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Off,
    Start,
    End,
}

/// What both directions share.
struct Common {
    key: Vec<u8>,
    iv: Vec<u8>,
    mode: Mode,
    padding: bool,
    input_hex: bool,
    output_hex: bool,
    aad: Vec<u8>,
    tag_length: usize,
}

impl fmt::Debug for Common {
    /// Never the key, the IV or the additional data.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Aes")
            .field("bits", &(self.key.len() * 8))
            .field("mode", &self.mode)
            .field("padding", &self.padding)
            .finish_non_exhaustive()
    }
}

/// A built `aes-encrypt`.
#[derive(Debug)]
struct Encrypt {
    common: Common,
    include_iv: Place,
    tag_as_text: bool,
}

/// A built `aes-decrypt`.
#[derive(Debug)]
struct Decrypt {
    common: Common,
    /// Empty: the tag is the end of the input.
    tag: Vec<u8>,
    iv_from: Place,
    iv_length: usize,
}

/// How to supply the IV a mode needs, for the error of an IV of `given` bytes.
fn iv_error(mode: Mode, given: usize) -> ArgsError {
    let needs = if mode == Mode::Gcm {
        "a 12 or 16 byte IV"
    } else {
        "a 16 byte IV"
    };
    let how = if given == 0 {
        "none is drawn at random: enter one as hex, e.g. 32 hex digits for 16 bytes".to_owned()
    } else {
        format!("{given} bytes given")
    };
    invalid("iv", format!("{} needs {needs}; {how}", mode.name()))
}

/// Whether `len` bytes are an IV `mode` takes.
fn iv_fits(mode: Mode, len: usize) -> bool {
    match mode {
        Mode::Cbc | Mode::Ctr => len == BLOCK,
        Mode::Gcm => len == 12 || len == BLOCK,
        Mode::Ecb => true,
    }
}

/// The arguments both directions share. `iv_from_argument` is false when a
/// decryption takes its IV from the input.
fn common(args: &Args, iv_from_argument: bool) -> Result<Common, ArgsError> {
    let key = args.bytes("key");
    if ![16, 24, 32].contains(&key.len()) {
        return Err(invalid(
            "key",
            format!(
                "invalid key length: {} bytes (16 bytes = AES-128, 24 bytes = AES-192, \
                 32 bytes = AES-256)",
                key.len()
            ),
        ));
    }
    let (mode, padding) = match args.choice("mode") {
        "ctr" => (Mode::Ctr, false),
        "gcm" => (Mode::Gcm, false),
        "ecb" => (Mode::Ecb, true),
        "cbc_no_padding" => (Mode::Cbc, false),
        "ecb_no_padding" => (Mode::Ecb, false),
        _ => (Mode::Cbc, true),
    };
    let iv = args.bytes("iv");
    if iv_from_argument && !iv_fits(mode, iv.len()) {
        return Err(iv_error(mode, iv.len()));
    }
    Ok(Common {
        key: key.to_vec(),
        iv: iv.to_vec(),
        mode,
        padding,
        input_hex: args.choice("input") == "hex",
        output_hex: args.choice("output") == "hex",
        aad: args.bytes("aad").to_vec(),
        // 12..=16 by the argument's range.
        tag_length: usize::try_from(args.int("tag_length")).unwrap_or(BLOCK),
    })
}

fn build_encrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCRYPT_ARGS, args)?;
    let common = common(&args, true)?;
    let include_iv = match args.choice("include_iv") {
        "prepend" => Place::Start,
        "append" => Place::End,
        _ => Place::Off,
    };
    // ECB has no IV: writing one would hand out bytes that mean nothing.
    if common.mode == Mode::Ecb && include_iv != Place::Off {
        return Err(invalid(
            "include_iv",
            "ECB uses no IV; choose IV not in output",
        ));
    }
    Ok(Box::new(Encrypt {
        common,
        include_iv,
        tag_as_text: args.choice("tag") == "text",
    }))
}

fn build_decrypt(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECRYPT_ARGS, args)?;
    let iv_from = match args.choice("iv_from_input") {
        "from_start" => Place::Start,
        "from_end" => Place::End,
        _ => Place::Off,
    };
    let mut common = common(&args, iv_from == Place::Off)?;
    // ECB has no IV: the bytes taken as one from the input are dropped.
    // CyberChef does the same (its own tests decrypt ECB with the IV from
    // the input), so it is kept, and said by `warning`.
    let iv_length = if args.choice("iv_length") == "12" {
        12
    } else {
        BLOCK
    };
    if iv_from != Place::Off && !iv_fits(common.mode, iv_length) {
        return Err(invalid(
            "iv_length",
            format!("{} takes a 16 byte IV", common.mode.name()),
        ));
    }
    let tag = args.bytes("tag");
    if common.mode == Mode::Gcm && !tag.is_empty() {
        if !(12..=BLOCK).contains(&tag.len()) {
            return Err(invalid(
                "tag",
                format!("a GCM tag is 12 to 16 bytes; {} given", tag.len()),
            ));
        }
        common.tag_length = tag.len();
    }
    Ok(Box::new(Decrypt {
        common,
        tag: tag.to_vec(),
        iv_from,
        iv_length,
    }))
}

/// A cipher call that did not work out; it says nothing about why.
#[derive(Debug, Clone, Copy)]
struct Failed;

/// Runs `$body` with `$c` naming the AES of the key's length (the key is
/// 16, 24 or 32 bytes by build).
macro_rules! per_key {
    ($key:expr, $c:ident => $body:expr) => {
        match $key.len() {
            16 => {
                type $c = Aes128;
                $body
            }
            24 => {
                type $c = Aes192;
                $body
            }
            _ => {
                type $c = Aes256;
                $body
            }
        }
    };
}

/// Runs `$body` with `$t` naming the type-level size for `$n`.
macro_rules! per_size {
    ($n:expr, $t:ident, [$($len:literal => $ty:ty),+], $body:expr) => {
        match $n {
            $($len => {
                type $t = $ty;
                $body
            })+
            _ => Err(Failed),
        }
    };
}

/// Runs `$f` with the AES-GCM of these key, IV and tag lengths.
macro_rules! per_gcm {
    ($key:expr, $iv:expr, $tag_len:expr, $f:ident ( $($arg:expr),* )) => {
        per_key!($key, C => per_size!($iv.len(), N, [12 => U12, 16 => U16],
            per_size!($tag_len, T, [12 => U12, 13 => U13, 14 => U14, 15 => U15, 16 => U16],
                $f::<AesGcm<C, N, T>>($($arg),*))))
    };
}

/// Encrypts `buf` in place and returns the tag.
fn gcm_seal<A: AeadInPlace + KeyInit>(
    key: &[u8],
    iv: &[u8],
    aad: &[u8],
    buf: &mut [u8],
) -> Result<Vec<u8>, Failed> {
    if iv.len() != A::NonceSize::USIZE {
        return Err(Failed);
    }
    let cipher = A::new_from_slice(key).map_err(|_| Failed)?;
    cipher
        .encrypt_in_place_detached(GenericArray::from_slice(iv), aad, buf)
        .map(|tag| tag.to_vec())
        .map_err(|_| Failed)
}

/// Decrypts `buf` in place after checking `tag` (in constant time, by the
/// crate). On a bad tag `buf` holds no plaintext.
fn gcm_open<A: AeadInPlace + KeyInit>(
    key: &[u8],
    iv: &[u8],
    aad: &[u8],
    buf: &mut [u8],
    tag: &[u8],
) -> Result<(), Failed> {
    if iv.len() != A::NonceSize::USIZE || tag.len() != A::TagSize::USIZE {
        return Err(Failed);
    }
    let cipher = A::new_from_slice(key).map_err(|_| Failed)?;
    cipher
        .decrypt_in_place_detached(
            GenericArray::from_slice(iv),
            aad,
            buf,
            GenericArray::from_slice(tag),
        )
        .map_err(|_| Failed)
}

/// CTR is its own inverse: XORs `buf` with the key stream.
fn ctr_apply(key: &[u8], iv: &[u8], buf: &mut [u8]) -> Result<(), Failed> {
    per_key!(key, C => ctr::Ctr128BE::<C>::new_from_slices(key, iv)
        .map_err(|_| Failed)?
        .try_apply_keystream(buf)
        .map_err(|_| Failed))
}

/// CBC or ECB encryption of `data`, padded with PKCS#7 or not at all (the
/// caller has checked the length then).
fn block_encrypt(c: &Common, iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Failed> {
    let key = c.key.as_slice();
    match (c.mode, c.padding) {
        (Mode::Cbc, true) => per_key!(key, C => cbc::Encryptor::<C>::new_from_slices(key, iv)
            .map(|e| e.encrypt_padded_vec_mut::<Pkcs7>(data))
            .map_err(|_| Failed)),
        (Mode::Cbc, false) => per_key!(key, C => cbc::Encryptor::<C>::new_from_slices(key, iv)
            .map(|e| e.encrypt_padded_vec_mut::<NoPadding>(data))
            .map_err(|_| Failed)),
        (_, true) => per_key!(key, C => C::new_from_slice(key)
            .map(|e| e.encrypt_padded_vec_mut::<Pkcs7>(data))
            .map_err(|_| Failed)),
        (_, false) => per_key!(key, C => C::new_from_slice(key)
            .map(|e| e.encrypt_padded_vec_mut::<NoPadding>(data))
            .map_err(|_| Failed)),
    }
}

/// CBC or ECB decryption of `data` (a whole number of blocks).
fn block_decrypt(c: &Common, iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Failed> {
    let key = c.key.as_slice();
    match (c.mode, c.padding) {
        (Mode::Cbc, true) => per_key!(key, C => cbc::Decryptor::<C>::new_from_slices(key, iv)
            .map_err(|_| Failed)?
            .decrypt_padded_vec_mut::<Pkcs7>(data)
            .map_err(|_| Failed)),
        (Mode::Cbc, false) => per_key!(key, C => cbc::Decryptor::<C>::new_from_slices(key, iv)
            .map_err(|_| Failed)?
            .decrypt_padded_vec_mut::<NoPadding>(data)
            .map_err(|_| Failed)),
        (_, true) => per_key!(key, C => C::new_from_slice(key)
            .map_err(|_| Failed)?
            .decrypt_padded_vec_mut::<Pkcs7>(data)
            .map_err(|_| Failed)),
        (_, false) => per_key!(key, C => C::new_from_slice(key)
            .map_err(|_| Failed)?
            .decrypt_padded_vec_mut::<NoPadding>(data)
            .map_err(|_| Failed)),
    }
}

/// Reads hex the way CyberChef does by default: `0x` and every byte that is
/// not a hex digit separate runs of digits, each run is read two digits at a
/// time, and a last single digit of a run is a byte of its own.
fn lenient_hex(input: &[u8]) -> Vec<u8> {
    fn nibble(b: u8) -> Option<u8> {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    }
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut high: Option<u8> = None;
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        let prefix = b == b'0' && matches!(input.get(i + 1), Some(b'x' | b'X'));
        match nibble(b).filter(|_| !prefix) {
            Some(n) => match high.take() {
                Some(h) => out.push(h << 4 | n),
                None => high = Some(n),
            },
            None => {
                out.extend(high.take());
                if prefix {
                    i += 1;
                }
            }
        }
        i += 1;
    }
    out.extend(high);
    out
}

impl Common {
    /// The input as bytes.
    fn read<'a>(&self, input: &'a [u8]) -> Cow<'a, [u8]> {
        if self.input_hex {
            Cow::Owned(lenient_hex(input))
        } else {
            Cow::Borrowed(input)
        }
    }

    /// `n` raw bytes as they are written: doubled by hex.
    fn written(&self, n: usize) -> usize {
        if self.output_hex {
            n.saturating_mul(2)
        } else {
            n
        }
    }

    /// Appends `bytes` raw or as hex.
    fn write(&self, out: &mut Capped, bytes: &[u8]) -> Result<(), OpError> {
        if self.output_hex {
            push_hex(out, bytes)
        } else {
            out.push(bytes)
        }
    }

    /// A working copy of the data, and hex text twice its size.
    fn cost(&self, input_len: usize) -> Cost {
        let linear = Cost::linear(input_len);
        Cost {
            work: linear.work.saturating_mul(2),
            memory: u64::try_from(input_len)
                .unwrap_or(u64::MAX)
                .saturating_add(64),
        }
    }
}

impl Operation for Encrypt {
    fn id(&self) -> &str {
        ENCRYPT.id
    }

    fn cost(&self, input_len: usize) -> Cost {
        self.common.cost(input_len)
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let c = &self.common;
        let data = c.read(input);
        let n = data.len();
        if c.mode.is_block() && !c.padding && !n.is_multiple_of(BLOCK) {
            return Err(OpError::Invalid {
                offset: n - n % BLOCK,
                message: "without padding the input must be a multiple of 16 bytes; \
                          the last block is short"
                    .to_owned(),
            });
        }
        // What will be written, refused before any work is done.
        let gcm = c.mode == Mode::Gcm;
        let mut raw = if c.mode.is_block() && c.padding {
            (n / BLOCK + 1) * BLOCK
        } else {
            n
        };
        if self.include_iv != Place::Off {
            raw = raw.saturating_add(c.iv.len());
        }
        if gcm && !self.tag_as_text {
            raw = raw.saturating_add(c.tag_length);
        }
        let mut total = c.written(raw);
        if gcm && self.tag_as_text {
            total = total.saturating_add(b"\n\nTag: ".len() + c.written(c.tag_length));
        }
        if total > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }

        // The key and IV lengths were checked at build, so the ciphers take
        // them; should one not, the message still names nothing.
        let failed = |_: Failed| OpError::Refused("unable to encrypt the input".to_owned());
        let mut tag = Vec::new();
        let body = match c.mode {
            Mode::Cbc | Mode::Ecb => block_encrypt(c, &c.iv, &data).map_err(failed)?,
            Mode::Ctr => {
                let mut buf = data.into_owned();
                ctr_apply(&c.key, &c.iv, &mut buf).map_err(failed)?;
                buf
            }
            Mode::Gcm => {
                let mut buf = data.into_owned();
                tag = per_gcm!(
                    c.key,
                    c.iv,
                    c.tag_length,
                    gcm_seal(&c.key, &c.iv, &c.aad, &mut buf)
                )
                .map_err(failed)?;
                buf
            }
        };
        cx.check()?;

        let mut out = Capped::new(cx.limit, total);
        if self.include_iv == Place::Start {
            c.write(&mut out, &c.iv)?;
        }
        c.write(&mut out, &body)?;
        if gcm && !self.tag_as_text {
            c.write(&mut out, &tag)?;
        }
        if self.include_iv == Place::End {
            c.write(&mut out, &c.iv)?;
        }
        if gcm && self.tag_as_text {
            out.push(b"\n\nTag: ")?;
            c.write(&mut out, &tag)?;
        }
        Ok(out.into_inner())
    }
}

/// An input that is too short to hold what is taken from it.
fn too_short(len: usize, what: &str, bytes: usize) -> OpError {
    OpError::Invalid {
        offset: len,
        message: format!("the input is too short to contain {what} of {bytes} bytes; it ends"),
    }
}

impl Operation for Decrypt {
    fn id(&self) -> &str {
        DECRYPT.id
    }

    fn warning(&self) -> Option<&'static str> {
        (self.common.mode == Mode::Ecb && self.iv_from != Place::Off)
            .then_some("ECB uses no IV: the IV bytes taken from the input are dropped")
    }

    fn cost(&self, input_len: usize) -> Cost {
        self.common.cost(input_len)
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let c = &self.common;
        let data = c.read(input);
        let mut rest: &[u8] = &data;

        // The IV: the argument, or the first or last bytes of the input.
        let iv: &[u8] = match self.iv_from {
            Place::Off => &c.iv,
            place => {
                // An empty message leaves the IV alone where a mode can
                // encrypt nothing to nothing (CTR, GCM, no padding); a padded
                // block mode needs a block more, which CyberChef reports as
                // too short too (its "IV from input, with too short input").
                let needs_more = c.mode.is_block() && c.padding;
                if rest.len() < self.iv_length || (needs_more && rest.len() == self.iv_length) {
                    return Err(too_short(rest.len(), "an IV", self.iv_length));
                }
                let cut = if place == Place::Start {
                    self.iv_length
                } else {
                    rest.len() - self.iv_length
                };
                let (head, tail) = rest.split_at(cut);
                if place == Place::Start {
                    rest = tail;
                    head
                } else {
                    rest = head;
                    tail
                }
            }
        };

        // The GCM tag: the argument, or the last bytes of what is left.
        let tag: &[u8] = if c.mode != Mode::Gcm {
            &[]
        } else if self.tag.is_empty() {
            if rest.len() < c.tag_length {
                return Err(too_short(rest.len(), "a tag", c.tag_length));
            }
            let (head, tail) = rest.split_at(rest.len() - c.tag_length);
            rest = head;
            tail
        } else {
            &self.tag
        };

        if c.mode.is_block() && !rest.len().is_multiple_of(BLOCK) {
            return Err(OpError::Invalid {
                offset: rest.len() - rest.len() % BLOCK,
                message: "the ciphertext is not a multiple of 16 bytes; the last block is short"
                    .to_owned(),
            });
        }
        // The plaintext is never longer than the ciphertext.
        if c.written(rest.len().saturating_sub(BLOCK)) > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }

        let failed = |_: Failed| OpError::Refused(UNABLE.to_owned());
        let plain = match c.mode {
            Mode::Cbc | Mode::Ecb => block_decrypt(c, iv, rest).map_err(failed)?,
            Mode::Ctr => {
                let mut buf = rest.to_vec();
                ctr_apply(&c.key, iv, &mut buf).map_err(failed)?;
                buf
            }
            Mode::Gcm => {
                let mut buf = rest.to_vec();
                per_gcm!(
                    c.key,
                    iv,
                    tag.len(),
                    gcm_open(&c.key, iv, &c.aad, &mut buf, tag)
                )
                .map_err(failed)?;
                buf
            }
        };
        cx.check()?;

        let mut out = Capped::new(cx.limit, c.written(plain.len()));
        c.write(&mut out, &plain)?;
        Ok(out.into_inner())
    }
}
