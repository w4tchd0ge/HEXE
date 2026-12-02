//! Helpers shared by the date and time operations: typed argument reading,
//! the units and offset arguments, an exact decimal number (timestamps are
//! read and written without floating point), and the fixed list of date
//! layouts with their `time` format descriptions.
//!
//! Dates are UTC or a fixed `±hh:mm` offset: there are no named time zones
//! and no strftime or Moment.js format strings (`time` 0.3 without `chrono`,
//! decision TX-T2P). Years run from -9999 to 9999; anything outside is the
//! input's error. Nothing here reads the clock.

use std::fmt;

use serde_json::Value;
use time::format_description::well_known::iso8601::{Config, EncodedConfig};
use time::format_description::well_known::{Iso8601, Rfc2822, Rfc3339};
use time::format_description::OwnedFormatItem;
use time::parsing::Parsed;
use time::{Date, OffsetDateTime, PlainDateTime, UtcOffset};

use crate::ops::{ArgKind, ArgSpec, Args, ArgsError, Choice, OpError};

/// Longest input accepted: one date or timestamp, with room for
/// surrounding whitespace. Larger input is refused before it is read, so no
/// operation of this group loops over more than this.
pub(super) const MAX_INPUT: usize = 64 * 1024;

/// Earliest year an operation reads or writes.
pub(super) const MIN_YEAR: i32 = -9999;

/// Latest year an operation reads or writes.
pub(super) const MAX_YEAR: i32 = 9999;

/// What an out-of-range date fails with.
pub(super) const OUT_OF_RANGE: &str = "the date is outside the years -9999 to 9999";

/// Longest offset argument as written.
const MAX_OFFSET_TEXT: usize = 16;

/// Validates the wire arguments against `specs` and returns them typed.
pub(super) fn typed(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    if let Some(key) = args.missing() {
        return Err(ArgsError::Missing {
            key: key.to_owned(),
        });
    }
    Ok(args)
}

/// An [`ArgsError::Invalid`] for `key`.
pub(super) fn bad_arg(key: &str, reason: impl Into<String>) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason: reason.into(),
    }
}

/// A refusal of the input.
pub(super) fn refused(message: impl Into<String>) -> OpError {
    OpError::Refused(message.into())
}

/// The input as text with surrounding whitespace removed: refused over
/// [`MAX_INPUT`], [`OpError::NotUtf8`] at the first invalid byte.
pub(super) fn input_text(input: &[u8]) -> Result<&str, OpError> {
    if input.len() > MAX_INPUT {
        return Err(refused(
            "the input is over 64 KiB; one date or timestamp is expected",
        ));
    }
    std::str::from_utf8(input)
        .map(str::trim)
        .map_err(|e| OpError::NotUtf8 {
            offset: e.valid_up_to(),
        })
}

/// A checkbox argument.
pub(super) const fn flag(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default },
    }
}

/// A choice argument.
pub(super) const fn choice(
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

/// A fixed UTC offset argument (`UTC`, `+02:00`, `-0530`).
pub(super) const fn offset_arg(
    key: &'static str,
    label: &'static str,
    help: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_OFFSET_TEXT,
            default: "UTC",
        },
    }
}

// ---- Units ------------------------------------------------------------------

/// The unit a UNIX timestamp counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    /// Seconds.
    S,
    /// Milliseconds.
    Ms,
    /// Microseconds.
    Us,
    /// Nanoseconds.
    Ns,
}

/// The units, in form order (CyberChef's order).
pub(super) const UNIT_CHOICES: &[Choice<'static>] = &[
    Choice {
        value: "s",
        label: "Seconds (s)",
    },
    Choice {
        value: "ms",
        label: "Milliseconds (ms)",
    },
    Choice {
        value: "us",
        label: "Microseconds (µs)",
    },
    Choice {
        value: "ns",
        label: "Nanoseconds (ns)",
    },
];

/// The units argument.
pub(super) const fn units_arg(key: &'static str, label: &'static str) -> ArgSpec<'static> {
    choice(
        key,
        label,
        "What one count of the UNIX timestamp is",
        UNIT_CHOICES,
        "s",
    )
}

impl Unit {
    /// The unit of a units choice value.
    pub(super) fn from_value(key: &str, value: &str) -> Result<Unit, ArgsError> {
        match value {
            "s" => Ok(Unit::S),
            "ms" => Ok(Unit::Ms),
            "us" => Ok(Unit::Us),
            "ns" => Ok(Unit::Ns),
            _ => Err(bad_arg(key, "not a unit")),
        }
    }

    /// Nanoseconds in one unit, as a power of ten.
    pub(super) const fn ns_exponent(self) -> i32 {
        match self {
            Unit::S => 9,
            Unit::Ms => 6,
            Unit::Us => 3,
            Unit::Ns => 0,
        }
    }

    /// Nanoseconds in one unit.
    pub(super) const fn ns(self) -> i128 {
        match self {
            Unit::S => 1_000_000_000,
            Unit::Ms => 1_000_000,
            Unit::Us => 1_000,
            Unit::Ns => 1,
        }
    }
}

// ---- Offsets ----------------------------------------------------------------

/// Reads an offset argument: `UTC`, `GMT` or `Z` (any case) or empty is
/// UTC; otherwise a sign and hours, with optional minutes (`+2`, `+02`,
/// `+0200`, `+02:00`), at most 23:59 either way.
pub(super) fn parse_offset(key: &str, text: &str) -> Result<UtcOffset, ArgsError> {
    read_offset(text.trim()).ok_or_else(|| {
        bad_arg(
            key,
            "an offset is UTC or a sign and hours, optionally minutes (+02:00)",
        )
    })
}

/// [`parse_offset`] without the error.
fn read_offset(text: &str) -> Option<UtcOffset> {
    if text.is_empty()
        || ["utc", "gmt", "z"]
            .iter()
            .any(|n| text.eq_ignore_ascii_case(n))
    {
        return Some(UtcOffset::UTC);
    }
    let (negative, rest) = match text.as_bytes().first()? {
        b'+' => (false, text.get(1..)?),
        b'-' => (true, text.get(1..)?),
        _ => return None,
    };
    let digits: String = match rest.split_once(':') {
        Some((h, m)) if (1..=2).contains(&h.len()) && m.len() == 2 => format!("{h:0>2}{m}"),
        Some(_) => return None,
        None if (1..=2).contains(&rest.len()) => format!("{rest:0>2}00"),
        None if rest.len() == 4 => rest.to_owned(),
        None => return None,
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i8 = digits.get(..2)?.parse().ok()?;
    let minutes: i8 = digits.get(2..)?.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let sign = if negative { -1 } else { 1 };
    UtcOffset::from_hms(sign * hours, sign * minutes, 0).ok()
}

/// `+hh:mm`.
pub(super) fn offset_text(offset: UtcOffset) -> String {
    let (h, m, _) = offset.as_hms();
    let sign = if h < 0 || m < 0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", h.unsigned_abs(), m.unsigned_abs())
}

// ---- Exact decimals ---------------------------------------------------------

/// Largest number of decimal places a [`Dec`] keeps.
const MAX_SCALE: u32 = 38;

/// An exact decimal number, `mant / 10^scale`, normalised (no trailing
/// zero in the fraction). Timestamps are converted through it so that
/// nothing is rounded the way a float would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Dec {
    mant: i128,
    scale: u32,
}

/// A number too large for the arithmetic (more than about 38 digits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooLarge;

impl From<TooLarge> for OpError {
    fn from(_: TooLarge) -> OpError {
        refused("the number is too large")
    }
}

impl Dec {
    /// A whole number.
    pub(super) const fn int(v: i128) -> Dec {
        Dec { mant: v, scale: 0 }
    }

    /// Strips trailing zeros of the fraction.
    fn normalised(mut self) -> Dec {
        while self.scale > 0 && self.mant % 10 == 0 {
            self.mant /= 10;
            self.scale -= 1;
        }
        if self.mant == 0 {
            self.scale = 0;
        }
        self
    }

    /// `self × 10^exp`. Digits past [`MAX_SCALE`] decimal places are cut
    /// (toward zero).
    pub(super) fn scaled(self, exp: i32) -> Result<Dec, TooLarge> {
        if self.mant == 0 {
            return Ok(Dec::int(0));
        }
        let out = if exp >= 0 {
            let e = exp.unsigned_abs();
            if e <= self.scale {
                Dec {
                    mant: self.mant,
                    scale: self.scale - e,
                }
            } else {
                let factor = 10i128.checked_pow(e - self.scale).ok_or(TooLarge)?;
                Dec {
                    mant: self.mant.checked_mul(factor).ok_or(TooLarge)?,
                    scale: 0,
                }
            }
        } else {
            let scale = self.scale.saturating_add(exp.unsigned_abs());
            if scale > MAX_SCALE {
                let drop = scale - MAX_SCALE;
                let mant = 10i128.checked_pow(drop).map_or(0, |d| self.mant / d);
                Dec {
                    mant,
                    scale: MAX_SCALE,
                }
            } else {
                Dec {
                    mant: self.mant,
                    scale,
                }
            }
        };
        Ok(out.normalised())
    }

    /// `self + other`.
    pub(super) fn checked_add(self, other: Dec) -> Result<Dec, TooLarge> {
        let scale = self.scale.max(other.scale);
        let lift = |d: Dec| -> Result<i128, TooLarge> {
            let factor = 10i128.checked_pow(scale - d.scale).ok_or(TooLarge)?;
            d.mant.checked_mul(factor).ok_or(TooLarge)
        };
        let mant = lift(self)?.checked_add(lift(other)?).ok_or(TooLarge)?;
        Ok(Dec { mant, scale }.normalised())
    }

    /// The whole part, rounded toward zero.
    pub(super) fn trunc(self) -> i128 {
        match 10i128.checked_pow(self.scale) {
            Some(d) => self.mant / d,
            None => 0,
        }
    }

    /// The value when it is a whole number.
    pub(super) fn as_int(self) -> Option<i128> {
        (self.scale == 0).then_some(self.mant)
    }
}

impl fmt::Display for Dec {
    /// Plain decimal notation with every digit and no exponent (what
    /// BigNumber's `toFixed()` writes).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.mant.unsigned_abs().to_string();
        let sign = if self.mant < 0 { "-" } else { "" };
        let scale = usize::try_from(self.scale).unwrap_or(0);
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (whole, frac) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{whole}.{frac}")
    }
}

/// Reads a decimal number at the start of `text`: an optional sign, digits
/// with an optional fraction (at least one digit), and an optional
/// exponent (`e`, an optional sign, digits; taken only when digits follow).
/// Returns the number and how many bytes it took, or `None` when `text`
/// does not start with one.
pub(super) fn decimal_prefix(text: &str) -> Result<Option<(Dec, usize)>, TooLarge> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let negative = match bytes.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    let digits_from = |at: usize| {
        bytes
            .get(at..)
            .unwrap_or_default()
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let int_len = digits_from(i);
    let int_digits = text.get(i..i + int_len).unwrap_or_default();
    i += int_len;
    let mut frac_digits = "";
    if bytes.get(i) == Some(&b'.') {
        let frac_len = digits_from(i + 1);
        if int_len > 0 || frac_len > 0 {
            frac_digits = text.get(i + 1..i + 1 + frac_len).unwrap_or_default();
            i += 1 + frac_len;
        }
    }
    if int_len == 0 && frac_digits.is_empty() {
        return Ok(None);
    }
    let mut exponent: i64 = 0;
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let (sign, at) = match bytes.get(i + 1) {
            Some(b'-') => (-1, i + 2),
            Some(b'+') => (1, i + 2),
            _ => (1, i + 1),
        };
        let len = digits_from(at);
        if len > 0 {
            let written = text.get(at..at + len).unwrap_or_default();
            // Beyond a few thousand the value is out of every range anyway.
            let magnitude = written
                .trim_start_matches('0')
                .parse::<i64>()
                .unwrap_or(i64::MAX)
                .min(100_000);
            exponent = sign * magnitude;
            i = at + len;
        }
    }
    let frac_digits = frac_digits.trim_end_matches('0');
    let all = format!("{int_digits}{frac_digits}");
    let significant = all.trim_start_matches('0');
    let mant: i128 = if significant.is_empty() {
        0
    } else if significant.len() > 38 {
        return Err(TooLarge);
    } else {
        significant.parse().map_err(|_| TooLarge)?
    };
    let mant = if negative { -mant } else { mant };
    let frac_len = i64::try_from(frac_digits.len()).unwrap_or(i64::MAX);
    let exp = exponent.saturating_sub(frac_len).clamp(-200_000, 200_000);
    let exp = i32::try_from(exp).unwrap_or(0);
    Ok(Some((Dec::int(mant).scaled(exp)?, i)))
}

/// Reads `text` as exactly one decimal number (see [`decimal_prefix`]).
pub(super) fn decimal(text: &str) -> Result<Dec, OpError> {
    match decimal_prefix(text)? {
        Some((dec, len)) if len == text.len() => Ok(dec),
        _ => Err(refused("not a decimal number")),
    }
}

// ---- Instants ---------------------------------------------------------------

/// The instant `ns` nanoseconds after the UNIX epoch, in UTC, within the
/// years -9999 to 9999.
pub(super) fn from_unix_nanos(ns: i128) -> Result<OffsetDateTime, OpError> {
    OffsetDateTime::from_unix_timestamp_nanos(ns)
        .ok()
        .filter(|dt| (MIN_YEAR..=MAX_YEAR).contains(&dt.year()))
        .ok_or_else(|| refused(OUT_OF_RANGE))
}

/// `dt` seen at `offset`, still within the years -9999 to 9999.
pub(super) fn at_offset(dt: OffsetDateTime, offset: UtcOffset) -> Result<OffsetDateTime, OpError> {
    dt.checked_to_offset(offset)
        .filter(|dt| (MIN_YEAR..=MAX_YEAR).contains(&dt.year()))
        .ok_or_else(|| refused(OUT_OF_RANGE))
}

/// `a / b` rounded down (toward negative infinity); `b` is positive.
pub(super) fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if a % b != 0 && a < 0 {
        q - 1
    } else {
        q
    }
}

// ---- Layouts ----------------------------------------------------------------

/// A date layout: how a date is written or read. A fixed list, written as
/// `time` format descriptions compiled when an operation is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    /// Reading only: the first of RFC 3339, ISO 8601, `YYYY-MM-DD
    /// HH:mm:ss`, RFC 2822, the CyberChef layout and the verbose one that
    /// reads the input.
    Auto,
    /// `ddd D MMMM YYYY HH:mm:ss` plus `UTC` or the offset (CyberChef's
    /// From / To UNIX Timestamp).
    CyberChef,
    /// `DD/MM/YYYY HH:mm:ss`.
    Standard,
    /// `MM/DD/YYYY HH:mm:ss`.
    American,
    /// `YYYY-MM-DD HH:mm:ss`.
    International,
    /// `dddd Do MMMM YYYY HH:mm:ss Z z`.
    Verbose,
    /// UNIX seconds.
    UnixS,
    /// UNIX milliseconds.
    UnixMs,
    /// RFC 3339.
    Rfc3339,
    /// RFC 2822.
    Rfc2822,
    /// ISO 8601 (extended format, nanoseconds).
    Iso8601,
}

/// The layouts a date can be written in, in form order.
pub(super) const OUTPUT_LAYOUTS: &[Choice<'static>] = &[
    Choice {
        value: "cyberchef",
        label: "ddd D MMMM YYYY HH:mm:ss",
    },
    Choice {
        value: "standard",
        label: "DD/MM/YYYY HH:mm:ss",
    },
    Choice {
        value: "american",
        label: "MM/DD/YYYY HH:mm:ss",
    },
    Choice {
        value: "international",
        label: "YYYY-MM-DD HH:mm:ss",
    },
    Choice {
        value: "verbose",
        label: "dddd Do MMMM YYYY HH:mm:ss Z z",
    },
    Choice {
        value: "unix_s",
        label: "UNIX seconds",
    },
    Choice {
        value: "unix_ms",
        label: "UNIX milliseconds",
    },
    Choice {
        value: "rfc3339",
        label: "RFC 3339",
    },
    Choice {
        value: "rfc2822",
        label: "RFC 2822",
    },
    Choice {
        value: "iso8601",
        label: "ISO 8601",
    },
];

/// The layouts a date can be read in, in form order: [`OUTPUT_LAYOUTS`]
/// after `auto`.
pub(super) const INPUT_LAYOUTS: &[Choice<'static>] = &[
    Choice {
        value: "auto",
        label: "Automatic",
    },
    Choice {
        value: "cyberchef",
        label: "ddd D MMMM YYYY HH:mm:ss",
    },
    Choice {
        value: "standard",
        label: "DD/MM/YYYY HH:mm:ss",
    },
    Choice {
        value: "american",
        label: "MM/DD/YYYY HH:mm:ss",
    },
    Choice {
        value: "international",
        label: "YYYY-MM-DD HH:mm:ss",
    },
    Choice {
        value: "verbose",
        label: "dddd Do MMMM YYYY HH:mm:ss Z z",
    },
    Choice {
        value: "unix_s",
        label: "UNIX seconds",
    },
    Choice {
        value: "unix_ms",
        label: "UNIX milliseconds",
    },
    Choice {
        value: "rfc3339",
        label: "RFC 3339",
    },
    Choice {
        value: "rfc2822",
        label: "RFC 2822",
    },
    Choice {
        value: "iso8601",
        label: "ISO 8601",
    },
];

impl Layout {
    /// The layout of a layout choice value.
    pub(super) fn from_value(key: &str, value: &str) -> Result<Layout, ArgsError> {
        Ok(match value {
            "auto" => Layout::Auto,
            "cyberchef" => Layout::CyberChef,
            "standard" => Layout::Standard,
            "american" => Layout::American,
            "international" => Layout::International,
            "verbose" => Layout::Verbose,
            "unix_s" => Layout::UnixS,
            "unix_ms" => Layout::UnixMs,
            "rfc3339" => Layout::Rfc3339,
            "rfc2822" => Layout::Rfc2822,
            "iso8601" => Layout::Iso8601,
            _ => return Err(bad_arg(key, "not a date layout")),
        })
    }

    /// How a refusal names it.
    fn name(self) -> &'static str {
        match self {
            Layout::Auto => "any known layout",
            Layout::CyberChef => "ddd D MMMM YYYY HH:mm:ss",
            Layout::Standard => "DD/MM/YYYY HH:mm:ss",
            Layout::American => "MM/DD/YYYY HH:mm:ss",
            Layout::International => "YYYY-MM-DD HH:mm:ss",
            Layout::Verbose => "dddd Do MMMM YYYY HH:mm:ss Z",
            Layout::UnixS => "UNIX seconds",
            Layout::UnixMs => "UNIX milliseconds",
            Layout::Rfc3339 => "RFC 3339",
            Layout::Rfc2822 => "RFC 2822",
            Layout::Iso8601 => "ISO 8601",
        }
    }
}

/// ISO 8601 as written: extended format, a four-digit year, nanoseconds.
const ISO_WRITE: EncodedConfig = Config::DEFAULT.set_year_is_six_digits(false).encode();

/// The compiled format descriptions (version 2 syntax).
#[derive(Debug, Clone)]
pub(super) struct Layouts {
    cyberchef_out: OwnedFormatItem,
    cyberchef_ms_out: OwnedFormatItem,
    cyberchef_in: OwnedFormatItem,
    standard_out: OwnedFormatItem,
    standard_in: OwnedFormatItem,
    american_out: OwnedFormatItem,
    american_in: OwnedFormatItem,
    international_out: OwnedFormatItem,
    international_in: OwnedFormatItem,
    verbose_weekday: OwnedFormatItem,
    verbose_tail: OwnedFormatItem,
    verbose_in: OwnedFormatItem,
}

/// Compiles one description; they are constants, so a failure is a bug,
/// reported against `key` rather than panicking.
fn compile(key: &str, description: &str) -> Result<OwnedFormatItem, ArgsError> {
    time::format_description::parse_owned::<2>(description)
        .map_err(|_| bad_arg(key, "internal: a date layout does not compile"))
}

impl Layouts {
    /// Compiles every layout's descriptions.
    pub(super) fn compile(key: &str) -> Result<Layouts, ArgsError> {
        const HMS_IN: &str = "[hour padding:none]:[minute]:[second]";
        Ok(Layouts {
            cyberchef_out: compile(
                key,
                "[weekday repr:short] [day padding:none] [month repr:long] [year] \
                 [hour]:[minute]:[second]",
            )?,
            cyberchef_ms_out: compile(
                key,
                "[weekday repr:short] [day padding:none] [month repr:long] [year] \
                 [hour]:[minute]:[second].[subsecond digits:3]",
            )?,
            cyberchef_in: compile(
                key,
                &format!(
                    "[weekday repr:short case_sensitive:false] [day padding:none] \
                     [month repr:long case_sensitive:false] [year] {HMS_IN}\
                     [optional [.[subsecond]]]"
                ),
            )?,
            standard_out: compile(key, "[day]/[month]/[year] [hour]:[minute]:[second]")?,
            standard_in: compile(
                key,
                &format!("[day padding:none]/[month padding:none]/[year] {HMS_IN}"),
            )?,
            american_out: compile(key, "[month]/[day]/[year] [hour]:[minute]:[second]")?,
            american_in: compile(
                key,
                &format!("[month padding:none]/[day padding:none]/[year] {HMS_IN}"),
            )?,
            international_out: compile(key, "[year]-[month]-[day] [hour]:[minute]:[second]")?,
            international_in: compile(
                key,
                &format!(
                    "[year]-[month padding:none]-[day padding:none] {HMS_IN}\
                     [optional [.[subsecond]]]"
                ),
            )?,
            verbose_weekday: compile(key, "[weekday]")?,
            verbose_tail: compile(
                key,
                "[month repr:long] [year] [hour]:[minute]:[second] \
                 [offset_hour sign:mandatory]:[offset_minute]",
            )?,
            verbose_in: compile(
                key,
                &format!(
                    "[weekday case_sensitive:false] [day padding:none] \
                     [month repr:long case_sensitive:false] [year] {HMS_IN} \
                     [offset_hour sign:mandatory]:[offset_minute]"
                ),
            )?,
        })
    }

    /// `dt` written as `layout` (at its own offset). `Auto` writes as
    /// RFC 3339.
    pub(super) fn write(&self, layout: Layout, dt: OffsetDateTime) -> Result<String, OpError> {
        let fmt = |item: &OwnedFormatItem| {
            dt.format(item)
                .map_err(|e| refused(format!("cannot write the date: {e}")))
        };
        Ok(match layout {
            Layout::CyberChef => format!("{}{}", fmt(&self.cyberchef_out)?, zone_suffix(dt)),
            Layout::Standard => fmt(&self.standard_out)?,
            Layout::American => fmt(&self.american_out)?,
            Layout::International => fmt(&self.international_out)?,
            Layout::Verbose => {
                let mut out = format!(
                    "{} {} {}",
                    fmt(&self.verbose_weekday)?,
                    ordinal(dt.day()),
                    fmt(&self.verbose_tail)?
                );
                if dt.offset().is_utc() {
                    out.push_str(" UTC");
                }
                out
            }
            Layout::UnixS => floor_div(dt.unix_timestamp_nanos(), Unit::S.ns()).to_string(),
            Layout::UnixMs => floor_div(dt.unix_timestamp_nanos(), Unit::Ms.ns()).to_string(),
            Layout::Rfc3339 | Layout::Auto => dt
                .format(&Rfc3339)
                .map_err(|e| refused(format!("cannot write the date as RFC 3339: {e}")))?,
            Layout::Rfc2822 => dt
                .format(&Rfc2822)
                .map_err(|e| refused(format!("cannot write the date as RFC 2822: {e}")))?,
            Layout::Iso8601 => dt
                .format(&Iso8601::<ISO_WRITE>)
                .map_err(|e| refused(format!("cannot write the date as ISO 8601: {e}")))?,
        })
    }

    /// CyberChef's From UNIX Timestamp text for units below a second:
    /// milliseconds shown, then `UTC` or the offset.
    pub(super) fn write_cyberchef_ms(&self, dt: OffsetDateTime) -> Result<String, OpError> {
        let text = dt
            .format(&self.cyberchef_ms_out)
            .map_err(|e| refused(format!("cannot write the date: {e}")))?;
        Ok(format!("{text}{}", zone_suffix(dt)))
    }

    /// Reads `text` (already trimmed) as `layout`. A date without an
    /// offset of its own is at `offset`.
    pub(super) fn read(
        &self,
        layout: Layout,
        text: &str,
        offset: UtcOffset,
    ) -> Result<OffsetDateTime, OpError> {
        if text.is_empty() {
            return Err(refused("no date in the input"));
        }
        let dt = match layout {
            Layout::Auto => [
                Layout::Rfc3339,
                Layout::Iso8601,
                Layout::International,
                Layout::Rfc2822,
                Layout::CyberChef,
                Layout::Verbose,
            ]
            .into_iter()
            .find_map(|l| self.read_one(l, text, offset).ok())
            .ok_or_else(|| {
                refused(
                    "not a date in a known layout (RFC 3339, ISO 8601, YYYY-MM-DD HH:mm:ss, \
                     RFC 2822, ddd D MMMM YYYY HH:mm:ss)",
                )
            })?,
            _ => self.read_one(layout, text, offset)?,
        };
        if (MIN_YEAR..=MAX_YEAR).contains(&dt.year()) {
            Ok(dt)
        } else {
            Err(refused(OUT_OF_RANGE))
        }
    }

    /// [`read`](Self::read) for one layout other than `Auto`.
    fn read_one(
        &self,
        layout: Layout,
        text: &str,
        offset: UtcOffset,
    ) -> Result<OffsetDateTime, OpError> {
        let not = |why: &str| refused(format!("not a date as {}: {why}", layout.name()));
        let described = |item: &OwnedFormatItem, text: &str, offset: UtcOffset| {
            let (dt, own) = read_described(item, text).map_err(not)?;
            Ok::<_, OpError>(dt.assume_offset(own.unwrap_or(offset)))
        };
        match layout {
            Layout::Auto => Err(not("no layout")),
            Layout::Standard => described(&self.standard_in, text, offset),
            Layout::American => described(&self.american_in, text, offset),
            Layout::International => described(&self.international_in, text, offset),
            Layout::CyberChef => {
                let (rest, own) = split_zone_suffix(text);
                described(&self.cyberchef_in, rest, own.unwrap_or(offset))
            }
            Layout::Verbose => {
                let normal = verbose_tokens(text).ok_or_else(|| not("the words do not fit"))?;
                described(&self.verbose_in, &normal, offset)
            }
            Layout::UnixS | Layout::UnixMs => {
                let unit = if layout == Layout::UnixS {
                    Unit::S
                } else {
                    Unit::Ms
                };
                let ns = decimal(text)
                    .map_err(|_| not("not a decimal number"))?
                    .scaled(unit.ns_exponent())
                    .map_err(|_| refused(OUT_OF_RANGE))?
                    .trunc();
                from_unix_nanos(ns)
            }
            Layout::Rfc3339 => {
                OffsetDateTime::parse(text, &Rfc3339).map_err(|e| not(&e.to_string()))
            }
            Layout::Rfc2822 => OffsetDateTime::parse(text, &Rfc2822)
                .map(|dt| rfc2822_negative_zero_hours(text, dt))
                .map_err(|e| not(&e.to_string())),
            Layout::Iso8601 => OffsetDateTime::parse(text, &Iso8601::PARSING)
                .or_else(|_| {
                    PlainDateTime::parse(text, &Iso8601::PARSING).map(|d| d.assume_offset(offset))
                })
                .or_else(|_| {
                    Date::parse(text, &Iso8601::PARSING).map(|d| d.midnight().assume_offset(offset))
                })
                .map_err(|e| not(&e.to_string())),
        }
    }
}

/// Reads all of `text` with `item`: the date and time, and the offset when
/// the description has one. A weekday that is read must be the date's.
fn read_described(
    item: &OwnedFormatItem,
    text: &str,
) -> Result<(PlainDateTime, Option<UtcOffset>), &'static str> {
    let mut parsed = Parsed::new();
    let rest = parsed
        .parse_item(text.as_bytes(), item)
        .map_err(|_| "it does not fit the layout")?;
    if !rest.is_empty() {
        return Err("text follows the date");
    }
    let weekday = parsed.weekday();
    let offset = match parsed.offset_hour() {
        Some(_) => Some(UtcOffset::try_from(parsed).map_err(|_| "the offset is out of range")?),
        None => None,
    };
    let dt = PlainDateTime::try_from(parsed).map_err(|_| "no such date or time")?;
    if weekday.is_some_and(|w| w != dt.weekday()) {
        return Err("the weekday is not the date's");
    }
    Ok((dt, offset))
}

/// `time` 0.3.55 reads an RFC 2822 zone `-00mm` (e.g. `-0030`) as
/// `+00:mm`: the sign is only applied to the hours. When the text has such
/// a zone and the offset read is `+00:mm`, the same wall clock is put at
/// `-00:mm`.
fn rfc2822_negative_zero_hours(text: &str, dt: OffsetDateTime) -> OffsetDateTime {
    let offset = dt.offset();
    let (hours, minutes, _) = offset.as_hms();
    let zone = format!("-00{minutes:02}");
    if hours == 0 && minutes > 0 && text.split_whitespace().any(|w| w == zone) {
        if let Ok(negative) = UtcOffset::from_hms(0, -minutes, 0) {
            return dt.replace_offset(negative);
        }
    }
    dt
}

/// ` UTC` for UTC, else ` ±hh:mm`.
fn zone_suffix(dt: OffsetDateTime) -> String {
    if dt.offset().is_utc() {
        " UTC".to_owned()
    } else {
        format!(" {}", offset_text(dt.offset()))
    }
}

/// Splits a trailing ` UTC` (any case) or ` ±hh:mm` off `text`.
fn split_zone_suffix(text: &str) -> (&str, Option<UtcOffset>) {
    if let Some((rest, last)) = text.rsplit_once(' ') {
        if last.eq_ignore_ascii_case("utc") {
            return (rest.trim_end(), Some(UtcOffset::UTC));
        }
        if last.starts_with(['+', '-']) && last.contains(':') {
            if let Some(offset) = read_offset(last) {
                return (rest.trim_end(), Some(offset));
            }
        }
    }
    (text, None)
}

/// `1st`, `2nd`, `3rd`, `4th`, `11th`, `21st`.
fn ordinal(day: u8) -> String {
    let suffix = match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{day}{suffix}")
}

/// The verbose layout's words with the day's ordinal suffix removed and a
/// trailing zone abbreviation dropped (it is not read, as in Moment.js),
/// joined by single spaces; `None` when there are not six or seven words.
fn verbose_tokens(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().take(8).collect();
    if !(6..=7).contains(&words.len()) {
        return None;
    }
    let mut out: Vec<String> = Vec::with_capacity(6);
    for (n, word) in words.iter().take(6).enumerate() {
        if n == 1 {
            let lower = word.to_ascii_lowercase();
            let day = ["st", "nd", "rd", "th"]
                .iter()
                .find_map(|s| lower.strip_suffix(s))
                .unwrap_or(&lower);
            out.push(day.to_owned());
        } else {
            out.push((*word).to_owned());
        }
    }
    Some(out.join(" "))
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn decimals_read_exactly_and_print_like_to_fixed() {
        let d = |t: &str| decimal(t).expect("a number");
        assert_eq!(d("1276263039.5297693").to_string(), "1276263039.5297693");
        assert_eq!(d("-0.50").to_string(), "-0.5");
        assert_eq!(d("1e3").to_string(), "1000");
        assert_eq!(d("1.5E-2").to_string(), "0.015");
        assert_eq!(d(".5").to_string(), "0.5");
        assert_eq!(d("5.").to_string(), "5");
        assert_eq!(d("-0").to_string(), "0");
        // Zero times any power of ten is zero, not too large.
        assert_eq!(d("0e99999").to_string(), "0");
        assert_eq!(d("-0.0e-99999").to_string(), "0");
        assert!(decimal("").is_err());
        assert!(decimal("-").is_err());
        assert!(decimal("1e").is_err());
        assert!(decimal("1x").is_err());
        assert!(decimal(&"9".repeat(39)).is_err());
        assert_eq!(
            decimal_prefix("978346800abc").expect("fits"),
            Some((Dec::int(978_346_800), 9))
        );
        assert_eq!(
            decimal_prefix("12e").expect("fits"),
            Some((Dec::int(12), 2))
        );
    }

    #[test]
    fn decimals_scale_and_add() {
        let d = decimal("1.25").expect("a number");
        assert_eq!(d.scaled(2).expect("fits").as_int(), Some(125));
        assert_eq!(d.scaled(-2).expect("fits").to_string(), "0.0125");
        assert_eq!(d.scaled(0).expect("fits").trunc(), 1);
        assert_eq!(
            decimal("-1.75").expect("a number").trunc(),
            -1,
            "toward zero"
        );
        assert_eq!(
            d.checked_add(Dec::int(-2)).expect("fits").to_string(),
            "-0.75"
        );
        assert_eq!(Dec::int(i128::MAX).scaled(1), Err(TooLarge));
        assert_eq!(Dec::int(1).scaled(-100).expect("cut").to_string(), "0");
    }

    #[test]
    fn offsets_read_and_write() {
        for (text, want) in [
            ("UTC", "+00:00"),
            ("z", "+00:00"),
            ("", "+00:00"),
            ("+2", "+02:00"),
            ("+0530", "+05:30"),
            ("-05:00", "-05:00"),
            ("-0:30", "-00:30"),
        ] {
            let off = parse_offset("offset", text).expect(text);
            assert_eq!(offset_text(off), want, "{text}");
        }
        for bad in ["EST", "+24:00", "+05:60", "05:00", "+5:0", "+123", "+ab:cd"] {
            assert!(parse_offset("offset", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn floor_div_rounds_down() {
        assert_eq!(floor_div(7, 2), 3);
        assert_eq!(floor_div(-7, 2), -4);
        assert_eq!(floor_div(-8, 2), -4);
    }

    #[test]
    fn ordinals() {
        let got: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 31]
            .into_iter()
            .map(ordinal)
            .collect();
        assert_eq!(
            got,
            ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "31st"]
        );
    }
}
