//! `asn1-parse`: an indented tree of ASN.1 DER given as hex (CyberChef's
//! "Parse ASN.1 hex string").
//!
//! The walk is HEXE's own so that it can be capped as it goes: one element
//! at a time, each header read by `der-parser` (`der_read_element_header`)
//! and each primitive value checked and decoded by it
//! (`der_read_element_content_as`, the DER rules: minimal integers, boolean
//! 00/FF, string alphabets, time zones). Nesting is capped at
//! [`MAX_DEPTH`] (an OCTET or BIT STRING that holds DER counts as a level),
//! elements at [`MAX_ELEMENTS`], and the report at the run's output cap.
//! `parse_der_recursive` is not used: it builds the whole tree before any
//! of it can be shown, with no element cap and no cancellation.

use der_parser::ber::{BerObjectContent, Length};
use der_parser::der::{der_read_element_content_as, der_read_element_header, Class, Tag};
use serde_json::Value;

use super::common::{
    check_input, decode_hex, dotted, escape_bytes, escape_line, hex, hex_offset, invalid, oid_name,
    typed, Report, MAX_INPUT,
};
use crate::contain::contained;
use crate::ops::{ArgKind, ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Deepest nesting shown (an encapsulating string counts as a level).
pub(super) const MAX_DEPTH: usize = 64;

/// Most elements read in one run, encapsulation attempts included.
pub(super) const MAX_ELEMENTS: usize = 100_000;

/// Largest `truncate_length`.
const MAX_TRUNCATE: i64 = 1 << 20;

/// Largest integer shown in decimal (longer ones are hex).
const MAX_DECIMAL_INT: usize = 8;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "start_index",
        label: "Starting index",
        help: "Where to start, in hex digits (whitespace not counted); even",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: 2 * MAX_INPUT as i64,
            default: 0,
        },
    },
    ArgSpec {
        key: "truncate_length",
        label: "Truncate values longer than",
        help: "Bytes; a longer hex value shows its two ends; 0 never truncates",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_TRUNCATE,
            default: 32,
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "asn1-parse",
    title: "Parse ASN.1 hex string",
    group: OpGroup::PublicKey,
    help: "Indented tree of ASN.1 DER given as hex",
    description: "Reads hex (either case, whitespace ignored) as ASN.1 DER (X.690) and writes \
        one line per element, indented by nesting: SEQUENCE, SET and tagged elements with their \
        contents below, INTEGER in decimal (hex when over 8 bytes), OBJECT IDENTIFIER with its \
        name where known, strings quoted, times as written, an OCTET STRING or BIT STRING that \
        holds DER shown as \"encapsulates\" with its tree. Every element from the starting \
        index to the end is shown. The input must be strict DER: an element that claims more \
        bytes than follow, an indefinite length or a non-minimal encoding fails at its offset \
        in the input. Hex values longer than the truncation length show their first and last \
        half of it. Nesting is capped at 64 levels and 100,000 elements; input over 1 MiB is \
        refused. Any byte that is not a hex digit or whitespace (so any non-UTF-8 byte) is an \
        error.",
    names: &["Parse ASN.1 hex string"],
    keywords: &["asn1", "der", "ber", "x690", "tlv", "dump"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `asn1-parse`.
#[derive(Debug, Clone, Copy)]
struct Asn1Parse {
    /// First DER byte shown.
    start: usize,
    /// Longest hex value shown whole, in bytes (0: no limit).
    truncate: usize,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let start_digits = usize::try_from(args.int("start_index")).unwrap_or(0);
    if start_digits % 2 != 0 {
        return Err(ArgsError::Invalid {
            key: "start_index".to_owned(),
            reason: "must be even (a byte is two hex digits)".to_owned(),
        });
    }
    Ok(Box::new(Asn1Parse {
        start: start_digits / 2,
        truncate: usize::try_from(args.int("truncate_length")).unwrap_or(0),
    }))
}

impl Operation for Asn1Parse {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx)
    }

    /// Linear in the input, but a two-byte element can be a line of up to
    /// 150 bytes at depth: the work is the report's, not the input's. It
    /// holds the decoded DER (half the input).
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: u64::try_from(input_len / 8)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            memory: u64::try_from(input_len / 2).unwrap_or(u64::MAX),
        }
    }
}

/// Why a walk stopped: malformed DER at a DER offset, or a run error.
enum Fail {
    At(usize, String),
    Run(OpError),
}

impl From<OpError> for Fail {
    fn from(e: OpError) -> Self {
        Fail::Run(e)
    }
}

impl Asn1Parse {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        check_input(input)?;
        let der = decode_hex(input, cx)?;
        if der.is_empty() && self.start == 0 {
            return Ok(Vec::new());
        }
        let Some(data) = der.get(self.start..).filter(|d| !d.is_empty()) else {
            return Err(invalid(
                hex_offset(input, self.start),
                format!(
                    "the starting index is past the end ({} bytes of DER)",
                    der.len()
                ),
            ));
        };
        let mut r = Report::new(cx, input.len().saturating_mul(2));
        let mut walk = Walk {
            truncate: self.truncate,
            elements: 0,
        };
        // The walk is ours, but it drives `der-parser` over hostile bytes:
        // a panic in there costs this run, not the session.
        let walked = contained(|| walk.elements(&mut r, data, self.start, 0))
            .map_err(|panic| OpError::Refused(format!("ASN.1 parser failed: {panic}")))?;
        match walked {
            Ok(()) => Ok(r.finish()),
            Err(Fail::Run(e)) => Err(e),
            Err(Fail::At(at, message)) => Err(invalid(hex_offset(input, at), message)),
        }
    }
}

/// One primitive element as read.
struct Element<'d> {
    tag: Tag,
    length: Length,
    content: &'d [u8],
    /// DER offset of its header.
    at: usize,
    /// DER offset of its content.
    inner: usize,
}

/// The state of one walk.
struct Walk {
    truncate: usize,
    elements: usize,
}

impl Walk {
    /// Writes every element of `data` (which starts at DER offset `base`).
    fn elements(
        &mut self,
        r: &mut Report<'_, '_>,
        data: &[u8],
        base: usize,
        depth: usize,
    ) -> Result<(), Fail> {
        let mut i = 0;
        while let Some(rest) = data.get(i..).filter(|d| !d.is_empty()) {
            i += self.element(r, rest, base + i, depth)?;
        }
        Ok(())
    }

    /// Writes the element at the start of `data` (DER offset `at`) and
    /// returns its encoded length.
    fn element(
        &mut self,
        r: &mut Report<'_, '_>,
        data: &[u8],
        at: usize,
        depth: usize,
    ) -> Result<usize, Fail> {
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(Fail::Run(OpError::Refused(format!(
                "more than {MAX_ELEMENTS} ASN.1 elements"
            ))));
        }
        if depth >= MAX_DEPTH {
            return Err(Fail::At(
                at,
                format!("nested deeper than {MAX_DEPTH} levels"),
            ));
        }
        // DER forbids the indefinite length (0x80); `der-parser` refuses it
        // inside the header read, so it is recognised here first and said
        // plainly (TX-T2R).
        if indefinite_length(data) {
            return Err(Fail::At(at, INDEFINITE.to_owned()));
        }
        let (rest, header) = der_read_element_header(data)
            .map_err(|e| Fail::At(at, format!("bad DER header: {}", der_message(&e))))?;
        let header_len = data.len() - rest.len();
        let len = match header.length() {
            Length::Definite(n) => n,
            Length::Indefinite => return Err(Fail::At(at, INDEFINITE.to_owned())),
        };
        let Some(content) = rest.get(..len) else {
            return Err(Fail::At(
                at,
                format!(
                    "element claims {len} bytes of content and {} follow",
                    rest.len()
                ),
            ));
        };
        let inner = at + header_len;
        let indent = depth * 2;
        let tag = header.tag();
        let class = header.class();
        if header.is_constructed() {
            let name = match class {
                Class::Universal => match tag {
                    Tag::Sequence | Tag::Set => universal_name(tag),
                    Tag(8) | Tag(11) => universal_name(tag),
                    _ => {
                        return Err(Fail::At(
                            at,
                            format!("constructed {} (BER, not DER)", universal_name(tag)),
                        ))
                    }
                },
                other => tagged_name(other, tag),
            };
            if content.is_empty() {
                r.line(indent, &format!("{name} {{}}"))?;
            } else {
                r.line(indent, &name)?;
                self.elements(r, content, inner, depth + 1)?;
            }
        } else if class == Class::Universal {
            let element = Element {
                tag,
                length: header.length(),
                content,
                at,
                inner,
            };
            self.primitive(r, &element, depth)?;
        } else {
            let name = tagged_name(class, tag);
            let value = if !content.is_empty() && content.iter().all(|b| (0x20..0x7f).contains(b)) {
                format!("'{}'", escape_bytes(content))
            } else {
                self.hex_value(content)
            };
            r.line(indent, &format!("{name} {value}"))?;
        }
        Ok(header_len + len)
    }

    /// Writes a primitive universal element.
    fn primitive(
        &mut self,
        r: &mut Report<'_, '_>,
        element: &Element<'_>,
        depth: usize,
    ) -> Result<(), Fail> {
        let &Element {
            tag,
            length,
            content,
            at,
            inner,
        } = element;
        let indent = depth * 2;
        let name = universal_name(tag);
        let decodable = matches!(
            tag,
            Tag::Boolean
                | Tag::Integer
                | Tag::BitString
                | Tag::OctetString
                | Tag::Null
                | Tag::Oid
                | Tag::Enumerated
                | Tag::RelativeOid
                | Tag::Utf8String
                | Tag::NumericString
                | Tag::PrintableString
                | Tag::T61String
                | Tag::VideotexString
                | Tag::Ia5String
                | Tag::UtcTime
                | Tag::GeneralizedTime
                | Tag::GraphicString
                | Tag::VisibleString
                | Tag::GeneralString
                | Tag::UniversalString
                | Tag::BmpString
                | Tag::ObjectDescriptor
        );
        if !decodable {
            return Ok(r.line(indent, &format!("{name} {}", self.hex_value(content)))?);
        }
        let (_, value) = der_read_element_content_as(content, tag, length, false, 1)
            .map_err(|e| Fail::At(at, format!("{name}: {}", der_message(&e))))?;
        let line = match value {
            BerObjectContent::Boolean(b) => format!("{name} {}", if b { "TRUE" } else { "FALSE" }),
            BerObjectContent::Integer(_) => format!("{name} {}", self.integer(content)),
            BerObjectContent::Enum(n) => format!("{name} {n}"),
            BerObjectContent::Null => name.to_owned(),
            BerObjectContent::OID(oid) => format!("{name} {}", oid_name(&oid)),
            BerObjectContent::RelativeOID(oid) => {
                format!("{name} {}", dotted(&oid))
            }
            BerObjectContent::OctetString(bytes) => {
                if self.encapsulates(r, &name, bytes, inner, depth)? {
                    return Ok(());
                }
                format!("{name} {}", self.hex_value(bytes))
            }
            BerObjectContent::BitString(unused, bits) => {
                if unused == 0 && self.encapsulates(r, &name, bits.data, inner + 1, depth)? {
                    return Ok(());
                }
                let note = if unused == 0 {
                    String::new()
                } else {
                    format!("({unused} unused bits) ")
                };
                format!("{name} {note}{}", self.hex_value(bits.data))
            }
            BerObjectContent::BmpString(bytes) => {
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&pair| u16::from_be_bytes(pair))
                    .collect();
                format!(
                    "{name} '{}'",
                    escape_line(&String::from_utf16_lossy(&units))
                )
            }
            BerObjectContent::UniversalString(bytes) => {
                let text: String = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&quad| char::from_u32(u32::from_be_bytes(quad)).unwrap_or('\u{fffd}'))
                    .collect();
                format!("{name} '{}'", escape_line(&text))
            }
            BerObjectContent::UTCTime(_) | BerObjectContent::GeneralizedTime(_) => {
                format!("{name} {}", escape_bytes(content))
            }
            _ => format!("{name} '{}'", escape_bytes(content)),
        };
        Ok(r.line(indent, &line)?)
    }

    /// Writes `name, encapsulates` and the tree of `bytes` when they are
    /// one DER element exactly (as jsrsasign's dump decides), and says
    /// whether it did. A tree that turns out malformed further down is not
    /// shown: the caller writes the bytes as hex instead.
    fn encapsulates(
        &mut self,
        r: &mut Report<'_, '_>,
        name: &str,
        bytes: &[u8],
        at: usize,
        depth: usize,
    ) -> Result<bool, Fail> {
        let single = der_read_element_header(bytes).is_ok_and(
            |(rest, header)| matches!(header.length(), Length::Definite(n) if n == rest.len()),
        );
        if !single {
            return Ok(false);
        }
        let mut aside = Report::with_limit(r.cx(), r.room(), bytes.len().saturating_mul(4));
        aside.line(depth * 2, &format!("{name}, encapsulates"))?;
        match self.elements(&mut aside, bytes, at, depth + 1) {
            Ok(()) => {
                r.push_bytes(&aside.finish())?;
                Ok(true)
            }
            Err(Fail::At(..)) => Ok(false),
            Err(run) => Err(run),
        }
    }

    /// An INTEGER: decimal up to eight bytes, else hex.
    fn integer(&self, content: &[u8]) -> String {
        if content.len() <= MAX_DECIMAL_INT {
            let negative = content.first().is_some_and(|b| b & 0x80 != 0);
            let mut v: i64 = if negative { -1 } else { 0 };
            for &b in content {
                v = (v << 8) | i64::from(b);
            }
            v.to_string()
        } else {
            format!("0x{}", self.hex_value(content))
        }
    }

    /// Hex of a value, shortened to its two ends past the truncation length.
    fn hex_value(&self, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return "(empty)".to_owned();
        }
        if self.truncate == 0 || bytes.len() <= self.truncate {
            return hex(bytes);
        }
        let half = (self.truncate / 2).max(1);
        let head = bytes.get(..half).unwrap_or_default();
        let tail = bytes
            .get(bytes.len().saturating_sub(half)..)
            .unwrap_or_default();
        format!("{}..({} bytes)..{}", hex(head), bytes.len(), hex(tail))
    }
}

/// The name of a universal tag (X.680 §8.6).
fn universal_name(tag: Tag) -> String {
    let name = match tag.0 {
        0 => "END OF CONTENTS",
        1 => "BOOLEAN",
        2 => "INTEGER",
        3 => "BIT STRING",
        4 => "OCTET STRING",
        5 => "NULL",
        6 => "OBJECT IDENTIFIER",
        7 => "ObjectDescriptor",
        8 => "EXTERNAL",
        9 => "REAL",
        10 => "ENUMERATED",
        11 => "EMBEDDED PDV",
        12 => "UTF8String",
        13 => "RELATIVE-OID",
        14 => "TIME",
        16 => "SEQUENCE",
        17 => "SET",
        18 => "NumericString",
        19 => "PrintableString",
        20 => "TeletexString",
        21 => "VideotexString",
        22 => "IA5String",
        23 => "UTCTime",
        24 => "GeneralizedTime",
        25 => "GraphicString",
        26 => "VisibleString",
        27 => "GeneralString",
        28 => "UniversalString",
        29 => "CHARACTER STRING",
        30 => "BMPString",
        n => return format!("[UNIVERSAL {n}]"),
    };
    name.to_owned()
}

/// The name of a tag of another class: `[0]`, `[APPLICATION 1]`,
/// `[PRIVATE 2]`.
fn tagged_name(class: Class, tag: Tag) -> String {
    match class {
        Class::ContextSpecific => format!("[{}]", tag.0),
        Class::Application => format!("[APPLICATION {}]", tag.0),
        Class::Private => format!("[PRIVATE {}]", tag.0),
        Class::Universal => universal_name(tag),
    }
}

/// The refusal of an indefinite length.
const INDEFINITE: &str = "indefinite length (BER, not DER)";

/// Whether the element at the start of `data` has the indefinite length
/// octet 0x80 after its tag (one byte, or a high tag number's 0x1f and the
/// base-128 bytes that follow it).
fn indefinite_length(data: &[u8]) -> bool {
    let Some(&first) = data.first() else {
        return false;
    };
    let mut i = 1;
    if first & 0x1f == 0x1f {
        while data.get(i).is_some_and(|b| b & 0x80 != 0) {
            i += 1;
        }
        i += 1;
    }
    data.get(i) == Some(&0x80)
}

/// A `der-parser` error in plain words (its `Display` prints `Debug`
/// text such as `DerConstraintFailed(IndefiniteLength)`).
fn der_message(e: &der_parser::nom::Err<der_parser::error::Error>) -> String {
    use der_parser::error::{DerConstraint as C, Error as E};
    let e = match e {
        der_parser::nom::Err::Incomplete(_) => return "truncated".to_owned(),
        der_parser::nom::Err::Error(e) | der_parser::nom::Err::Failure(e) => e,
    };
    match e {
        E::DerConstraintFailed(c) => match c {
            C::IndefiniteLength => INDEFINITE,
            C::Constructed => "constructed where DER requires primitive",
            C::NotConstructed => "primitive where DER requires constructed",
            C::MissingTimeZone => "time without a time zone",
            C::MissingSeconds => "time without seconds",
            C::UnusedBitsNotZero => "unused bits of a BIT STRING are not zero",
            C::InvalidBoolean => "a DER BOOLEAN is 00 or ff",
            C::IntegerEmpty => "empty INTEGER",
            C::IntegerLeadingZeroes => "INTEGER with a redundant leading 00",
            C::IntegerLeadingFF => "INTEGER with a redundant leading ff",
        }
        .to_owned(),
        E::Incomplete(_) => "truncated".to_owned(),
        E::InvalidLength => "invalid length".to_owned(),
        E::InvalidTag | E::UnknownTag(_) => "invalid tag".to_owned(),
        E::IndefiniteLengthUnexpected => INDEFINITE.to_owned(),
        E::IntegerTooLarge => "INTEGER too large".to_owned(),
        E::IntegerNegative => "negative INTEGER where none is allowed".to_owned(),
        E::StringInvalidCharset => "characters outside the string type's set".to_owned(),
        E::InvalidDateTime => "invalid date and time".to_owned(),
        E::BerMaxDepth => "nested too deeply".to_owned(),
        E::InvalidValue { msg, .. } => format!("invalid value ({msg})"),
        _ => "invalid encoding".to_owned(),
    }
}
