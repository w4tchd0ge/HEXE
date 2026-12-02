//! `rc4`: the RC4 stream cipher (ARC4), with RC4-drop as an argument.
//!
//! The cipher is the RustCrypto `rc4` crate. Its key length is a type
//! parameter, so the runtime length (1 to 256 bytes) is dispatched by a macro
//! to `Rc4<U1>` … `Rc4<U256>`; nothing of RC4 is written here. RC4 is its own
//! inverse, so one operation encrypts and decrypts. The options follow
//! CyberChef's `RC4` and `RC4 Drop`, with two differences the description
//! states: `drop` counts bytes (CyberChef's counts 32-bit words, 192 by
//! default), and the data is raw or hex (CyberChef also offers UTF-16 and
//! Base64; chain a Base64 operation for those).

use std::fmt;

use ::rc4::cipher::generic_array::ArrayLength;
use ::rc4::{KeyInit, Rc4, StreamCipher};
use serde_json::Value;

use super::cipher_io::{Io, BYTE_FORMATS, RAW_OR_HEX};
use super::{invalid, typed, CHECK_EVERY};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// The longest RC4 key, in bytes.
const MAX_KEY: usize = 256;

/// The most key-stream bytes `drop` may discard (CyberChef's default of 192
/// words is 768 bytes; RFC 6229 lists offsets up to 4096).
pub(super) const MAX_DROP: i64 = 1 << 20;

/// Key-stream bytes discarded per call of the cipher while dropping.
const SCRATCH: usize = 4096;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "1 to 256 bytes; it has no default",
        secret: true,
        required: true,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_KEY,
            formats: BYTE_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    },
    ArgSpec {
        key: "drop",
        label: "Drop",
        help: "Key-stream bytes to discard first (RC4-drop); CyberChef counts words of 4",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_DROP,
            default: 0,
        },
    },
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
            default: "raw",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "rc4",
    title: "RC4",
    group: OpGroup::Crypto,
    help: "RC4 stream cipher (encrypts and decrypts), with drop",
    description: "Encrypts or decrypts the input with RC4 (ARC4), a broken stream cipher kept \
        for old protocols and malware analysis: the key (1 to 256 bytes) seeds a key stream \
        that is XORed into the data, so the same step undoes itself. `drop` discards that many \
        bytes of key stream first (RC4-drop[n]); CyberChef's RC4 Drop counts 32-bit words \
        instead, 192 by default, which is a drop of 768 here. The input is bytes, or hex read \
        leniently; the output is bytes or hex, and need not be text.",
    names: &[],
    keywords: &[
        "arc4",
        "arcfour",
        "RC4 Drop",
        "stream cipher",
        "cipher",
        "legacy",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// A built `rc4`.
struct Rc4Op {
    key: Vec<u8>,
    drop: usize,
    io: Io,
}

impl fmt::Debug for Rc4Op {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rc4")
            .field("key_bytes", &self.key.len())
            .field("drop", &self.drop)
            .finish_non_exhaustive()
    }
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let key = args.bytes("key");
    if key.is_empty() || key.len() > MAX_KEY {
        return Err(invalid(
            "key",
            format!(
                "invalid key length: {} bytes (RC4 takes 1 to 256 bytes)",
                key.len()
            ),
        ));
    }
    Ok(Box::new(Rc4Op {
        key: key.to_vec(),
        // 0..=MAX_DROP by the argument's range.
        drop: usize::try_from(args.int("drop")).unwrap_or(0),
        io: Io {
            input_hex: args.choice("input") == "hex",
            output_hex: args.choice("output") == "hex",
        },
    }))
}

/// XORs the key stream of `key` (exactly `N` bytes) into `buf` after
/// discarding `drop` bytes of it, checking for cancellation every 64 KiB.
fn keystream<N: ArrayLength<u8>>(
    key: &[u8],
    drop: usize,
    buf: &mut [u8],
    cx: &OpCx<'_>,
) -> Result<(), OpError> {
    // The key length was checked at build and picks `N`, so this holds;
    // should it not, the message names nothing.
    let mut rc4 = Rc4::<N>::new_from_slice(key)
        .map_err(|_| OpError::Refused("unable to use this key".to_owned()))?;
    let mut scratch = [0u8; SCRATCH];
    let mut left = drop;
    let mut since_check = 0;
    while left > 0 {
        let n = left.min(SCRATCH);
        if let Some(part) = scratch.get_mut(..n) {
            rc4.apply_keystream(part);
        }
        left -= n;
        since_check += n;
        if since_check >= CHECK_EVERY {
            cx.check()?;
            since_check = 0;
        }
    }
    for chunk in buf.chunks_mut(CHECK_EVERY) {
        cx.check()?;
        rc4.apply_keystream(chunk);
    }
    Ok(())
}

/// Calls [`keystream`] with the `rc4` type for the key's length.
macro_rules! per_key_len {
    ($len:expr, $key:expr, $drop:expr, $buf:expr, $cx:expr, [$($n:literal => $u:ident),+ $(,)?]) => {
        match $len {
            $($n => keystream::<::rc4::consts::$u>($key, $drop, $buf, $cx),)+
            _ => Err(OpError::Refused("unable to use this key".to_owned())),
        }
    };
}

/// [`keystream`] for a key of any length from 1 to 256 bytes.
fn apply(key: &[u8], drop: usize, buf: &mut [u8], cx: &OpCx<'_>) -> Result<(), OpError> {
    per_key_len!(
        key.len(),
        key,
        drop,
        buf,
        cx,
        [
            1 => U1, 2 => U2, 3 => U3, 4 => U4, 5 => U5, 6 => U6,
            7 => U7, 8 => U8, 9 => U9, 10 => U10, 11 => U11, 12 => U12,
            13 => U13, 14 => U14, 15 => U15, 16 => U16, 17 => U17, 18 => U18,
            19 => U19, 20 => U20, 21 => U21, 22 => U22, 23 => U23, 24 => U24,
            25 => U25, 26 => U26, 27 => U27, 28 => U28, 29 => U29, 30 => U30,
            31 => U31, 32 => U32, 33 => U33, 34 => U34, 35 => U35, 36 => U36,
            37 => U37, 38 => U38, 39 => U39, 40 => U40, 41 => U41, 42 => U42,
            43 => U43, 44 => U44, 45 => U45, 46 => U46, 47 => U47, 48 => U48,
            49 => U49, 50 => U50, 51 => U51, 52 => U52, 53 => U53, 54 => U54,
            55 => U55, 56 => U56, 57 => U57, 58 => U58, 59 => U59, 60 => U60,
            61 => U61, 62 => U62, 63 => U63, 64 => U64, 65 => U65, 66 => U66,
            67 => U67, 68 => U68, 69 => U69, 70 => U70, 71 => U71, 72 => U72,
            73 => U73, 74 => U74, 75 => U75, 76 => U76, 77 => U77, 78 => U78,
            79 => U79, 80 => U80, 81 => U81, 82 => U82, 83 => U83, 84 => U84,
            85 => U85, 86 => U86, 87 => U87, 88 => U88, 89 => U89, 90 => U90,
            91 => U91, 92 => U92, 93 => U93, 94 => U94, 95 => U95, 96 => U96,
            97 => U97, 98 => U98, 99 => U99, 100 => U100, 101 => U101, 102 => U102,
            103 => U103, 104 => U104, 105 => U105, 106 => U106, 107 => U107, 108 => U108,
            109 => U109, 110 => U110, 111 => U111, 112 => U112, 113 => U113, 114 => U114,
            115 => U115, 116 => U116, 117 => U117, 118 => U118, 119 => U119, 120 => U120,
            121 => U121, 122 => U122, 123 => U123, 124 => U124, 125 => U125, 126 => U126,
            127 => U127, 128 => U128, 129 => U129, 130 => U130, 131 => U131, 132 => U132,
            133 => U133, 134 => U134, 135 => U135, 136 => U136, 137 => U137, 138 => U138,
            139 => U139, 140 => U140, 141 => U141, 142 => U142, 143 => U143, 144 => U144,
            145 => U145, 146 => U146, 147 => U147, 148 => U148, 149 => U149, 150 => U150,
            151 => U151, 152 => U152, 153 => U153, 154 => U154, 155 => U155, 156 => U156,
            157 => U157, 158 => U158, 159 => U159, 160 => U160, 161 => U161, 162 => U162,
            163 => U163, 164 => U164, 165 => U165, 166 => U166, 167 => U167, 168 => U168,
            169 => U169, 170 => U170, 171 => U171, 172 => U172, 173 => U173, 174 => U174,
            175 => U175, 176 => U176, 177 => U177, 178 => U178, 179 => U179, 180 => U180,
            181 => U181, 182 => U182, 183 => U183, 184 => U184, 185 => U185, 186 => U186,
            187 => U187, 188 => U188, 189 => U189, 190 => U190, 191 => U191, 192 => U192,
            193 => U193, 194 => U194, 195 => U195, 196 => U196, 197 => U197, 198 => U198,
            199 => U199, 200 => U200, 201 => U201, 202 => U202, 203 => U203, 204 => U204,
            205 => U205, 206 => U206, 207 => U207, 208 => U208, 209 => U209, 210 => U210,
            211 => U211, 212 => U212, 213 => U213, 214 => U214, 215 => U215, 216 => U216,
            217 => U217, 218 => U218, 219 => U219, 220 => U220, 221 => U221, 222 => U222,
            223 => U223, 224 => U224, 225 => U225, 226 => U226, 227 => U227, 228 => U228,
            229 => U229, 230 => U230, 231 => U231, 232 => U232, 233 => U233, 234 => U234,
            235 => U235, 236 => U236, 237 => U237, 238 => U238, 239 => U239, 240 => U240,
            241 => U241, 242 => U242, 243 => U243, 244 => U244, 245 => U245, 246 => U246,
            247 => U247, 248 => U248, 249 => U249, 250 => U250, 251 => U251, 252 => U252,
            253 => U253, 254 => U254, 255 => U255, 256 => U256,
        ]
    )
}

impl Operation for Rc4Op {
    fn id(&self) -> &str {
        SPEC.id
    }

    /// The key stream for the dropped bytes and the data, on a working copy.
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: Cost::linear(input_len.saturating_add(self.drop))
                .work
                .saturating_add(1),
            memory: u64::try_from(input_len)
                .unwrap_or(u64::MAX)
                .saturating_add(SCRATCH as u64),
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let mut data = self.io.read(input).into_owned();
        if self.io.written(data.len()) > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        apply(&self.key, self.drop, &mut data, cx)?;
        self.io.write(&data, cx.limit)
    }
}
