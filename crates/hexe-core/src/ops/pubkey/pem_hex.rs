//! `pem-to-hex` and `hex-to-pem` (RFC 7468 textual encoding): CyberChef's
//! "PEM to Hex" and "Hex to PEM".
//!
//! Framing follows CyberChef (every `-----BEGIN <label>-----` needs its own
//! `-----END <label>-----`); the Base64 body is decoded and encoded by the
//! `pem` crate.

use pem::{EncodeConfig, LineEnding, Pem};
use serde_json::Value;

use super::common::{check_input, decode_hex, hex, is_label, pem_blocks, typed, Report, MAX_LABEL};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Registry entry of `pem-to-hex`.
pub(super) const TO_HEX: OpSpec = OpSpec {
    id: "pem-to-hex",
    title: "PEM to hex",
    group: OpGroup::PublicKey,
    help: "DER inside PEM blocks, as hex",
    description: "Finds every PEM block (RFC 7468: -----BEGIN <label>----- ... -----END \
        <label>-----, any label, on one line or many) and writes the DER it holds as lower-case \
        hex, one block per line. A BEGIN line without its END line is an error naming the \
        missing footer (as CyberChef). The body is Base64 with whitespace ignored and optional \
        RFC 1421 headers before a blank line; any other character in it is an error (CyberChef \
        drops it). Text outside the blocks is ignored; input with no block gives empty output. \
        Bytes are read as they are: a block that is not UTF-8 fails. Input over 1 MiB is \
        refused.",
    names: &["PEM to Hex"],
    keywords: &["pem", "der", "certificate", "key", "x509"],
    args: &[],
    build: build_to_hex,
    summary: None,
};

const FROM_HEX_ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "header",
        label: "Header string",
        help: "The label in -----BEGIN <label>-----",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_LABEL,
            default: "CERTIFICATE",
        },
    },
    ArgSpec {
        key: "line_ending",
        label: "Line ending",
        help: "CRLF as CyberChef, or LF",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "crlf",
                    label: "CRLF",
                },
                Choice {
                    value: "lf",
                    label: "LF",
                },
            ],
            default: "crlf",
        },
    },
];

/// Registry entry of `hex-to-pem`.
pub(super) const FROM_HEX: OpSpec = OpSpec {
    id: "hex-to-pem",
    title: "Hex to PEM",
    group: OpGroup::PublicKey,
    help: "Hex DER as a PEM block",
    description: "Reads hex (either case, whitespace ignored) and writes one PEM block (RFC \
        7468) with the given label: -----BEGIN <label>-----, the Base64 of the bytes in lines \
        of 64, -----END <label>-----, each line ended by CRLF (as CyberChef) or LF. The label \
        is printable ASCII with single spaces or hyphens inside (RFC 7468), at most 128 \
        characters. The bytes are not checked to be DER. Any byte that is not a hex digit or \
        whitespace (so any non-UTF-8 byte) is an error; empty input gives empty output.",
    names: &["Hex to PEM"],
    keywords: &["pem", "der", "certificate", "base64", "x509"],
    args: FROM_HEX_ARGS,
    build: build_from_hex,
    summary: None,
};

/// A built `pem-to-hex`.
#[derive(Debug, Clone, Copy)]
struct PemToHex;

fn build_to_hex(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(&[], args)?;
    Ok(Box::new(PemToHex))
}

impl Operation for PemToHex {
    fn id(&self) -> &str {
        TO_HEX.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx)
    }
}

impl PemToHex {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        check_input(input)?;
        let mut r = Report::new(cx, input.len());
        for (i, block) in pem_blocks(input, cx)?.iter().enumerate() {
            if i > 0 {
                r.push("\n")?;
            }
            r.push(&hex(&block.contents))?;
        }
        Ok(r.finish())
    }
}

/// A built `hex-to-pem`.
#[derive(Debug, Clone)]
struct HexToPem {
    label: String,
    crlf: bool,
}

fn build_from_hex(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(FROM_HEX_ARGS, args)?;
    let label = args.text("header");
    if !is_label(label.as_bytes()) {
        return Err(ArgsError::Invalid {
            key: "header".to_owned(),
            reason: "a PEM label is printable ASCII, no leading or trailing space or hyphen, \
                     no two in a row"
                .to_owned(),
        });
    }
    Ok(Box::new(HexToPem {
        label: label.to_owned(),
        crlf: args.choice("line_ending") != "lf",
    }))
}

impl Operation for HexToPem {
    fn id(&self) -> &str {
        FROM_HEX.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx)
    }
}

impl HexToPem {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let der = decode_hex(input, cx)?;
        if der.is_empty() {
            return Ok(Vec::new());
        }
        // Refuse before encoding: Base64 grows by a third, plus the lines.
        let eol = if self.crlf { 2 } else { 1 };
        let b64 = der.len().div_ceil(3).saturating_mul(4);
        let size = b64
            .saturating_add(b64.div_ceil(64).saturating_mul(eol))
            .saturating_add(2 * self.label.len() + 30 + 2 * eol);
        if size > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;
        let ending = if self.crlf {
            LineEnding::CRLF
        } else {
            LineEnding::LF
        };
        let text = pem::encode_config(
            &Pem::new(self.label.as_str(), der),
            EncodeConfig::new().set_line_ending(ending),
        );
        crate::ops::check_len(text.into_bytes(), cx.limit)
    }
}
