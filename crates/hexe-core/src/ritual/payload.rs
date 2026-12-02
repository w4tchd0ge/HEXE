//! Payload sets (checklist F3): lazy, restartable payload generators.
//!
//! Every [`PayloadSet`] is a [`PayloadSource`]: it reports a [`PayloadCount`]
//! without doing I/O and hands out iterators that can *start at any
//! position* ([`PayloadSource::iter_from`]), which is what lets an attack be
//! indexed by request number and resumed after a pause or restart.
//!
//! Nothing is materialised: numbers, character blocks and null payloads are
//! computed from their index, and files are streamed line by line (a line is
//! capped at [`MAX_LINE_LEN`], so a file without newlines cannot exhaust
//! memory). Iterators that read files do blocking I/O; the attack runner
//! drives them from a blocking thread.

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::oracle::OraclePayloads;

/// Longest line read from a wordlist or runtime file (1 MiB).
pub const MAX_LINE_LEN: usize = 1024 * 1024;
/// Largest single generated payload (character blocks), 16 MiB.
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024;

/// How many payloads a source will produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PayloadCount {
    /// Exactly this many.
    Exact(u64),
    /// At most this many (e.g. case modifications drop duplicates).
    AtMost(u64),
    /// Not known without iterating (files, custom generators).
    Unknown,
}

/// Why a payload source failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PayloadError {
    /// A file could not be opened or read.
    #[error("reading {}: {message}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The I/O error.
        message: String,
    },
    /// A line exceeded [`MAX_LINE_LEN`].
    #[error("{}: line {line} is longer than {MAX_LINE_LEN} bytes", path.display())]
    LineTooLong {
        /// The file.
        path: PathBuf,
        /// 1-based line number.
        line: u64,
    },
    /// The set's parameters are unusable (zero step, inverted range, …).
    #[error("invalid payload set: {0}")]
    Invalid(String),
    /// A custom (extension) generator failed.
    #[error("payload generator {name}: {message}")]
    Generator {
        /// The generator's name.
        name: String,
        /// What went wrong.
        message: String,
    },
    /// A source produced fewer payloads than it was counted with (a file
    /// shrank during the attack).
    #[error("payload set {} ended early: expected {expected} payloads", super::ordinal(.set))]
    Shrank {
        /// Index of the payload set.
        set: usize,
        /// The count taken when the attack was planned.
        expected: u64,
    },
}

/// A lazy stream of payloads.
pub type PayloadIter = Box<dyn Iterator<Item = Result<Vec<u8>, PayloadError>> + Send>;

/// A restartable payload generator. Implement this for extension-provided
/// payload types ([`PayloadSet::Custom`]).
///
/// Contract: iterators must be finite and deterministic, and
/// `iter_from(k)` must yield what `iter_from(0)` yields after skipping `k`
/// items (the default-free requirement that makes attacks resumable).
pub trait PayloadSource: Send + Sync + fmt::Debug {
    /// Short name for errors and the UI.
    fn name(&self) -> &str;
    /// How many payloads there will be. Must not do I/O.
    fn count(&self) -> PayloadCount;
    /// Payloads from position `start` (0-based) on. May do blocking I/O.
    fn iter_from(&self, start: u64) -> Result<PayloadIter, PayloadError>;
}

/// Number formatting for [`PayloadSet::Numbers`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NumberBase {
    /// Base 10.
    #[default]
    Decimal,
    /// Base 16, lowercase.
    Hex,
    /// Base 16, uppercase.
    HexUpper,
}

/// A sequential number range: `from`, `from ± step`, … up to and including
/// `to` (counting down when `to < from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NumberRange {
    /// First number.
    pub from: i64,
    /// Last number (inclusive; reached only if on the step grid).
    pub to: i64,
    /// Distance between numbers; must be > 0.
    pub step: u64,
    /// Output base.
    pub base: NumberBase,
    /// Zero-pad the digits to at least this many (sign not counted).
    pub min_digits: usize,
}

impl NumberRange {
    /// `from..=to` in steps of 1, decimal, unpadded.
    pub fn new(from: i64, to: i64) -> Self {
        Self {
            from,
            to,
            step: 1,
            base: NumberBase::Decimal,
            min_digits: 0,
        }
    }

    fn len(&self) -> u64 {
        if self.step == 0 {
            return 0;
        }
        let span = (i128::from(self.to) - i128::from(self.from)).unsigned_abs();
        let n = span / u128::from(self.step) + 1;
        // At most 2^64 values fit in i64's range; the one case that does not
        // fit u64 (full range, step 1) reads as `u64::MAX`. Never silent:
        // any count above `MAX_REQUESTS` is refused before an attack starts
        // (`AttackPlan::check_sendable`, CQ-11).
        u64::try_from(n).unwrap_or(u64::MAX)
    }

    fn at(&self, i: u64) -> Vec<u8> {
        let delta = i128::from(i) * i128::from(self.step);
        let v = if self.to >= self.from {
            i128::from(self.from) + delta
        } else {
            i128::from(self.from) - delta
        };
        let digits = match self.base {
            NumberBase::Decimal => format!("{}", v.unsigned_abs()),
            NumberBase::Hex => format!("{:x}", v.unsigned_abs()),
            NumberBase::HexUpper => format!("{:X}", v.unsigned_abs()),
        };
        let sign = if v < 0 { "-" } else { "" };
        format!("{sign}{digits:0>width$}", width = self.min_digits).into_bytes()
    }
}

/// A raw byte range for [`PayloadSet::Bytes`]: `from`, `from ± step`, … up
/// to and including `to` (counting down when `to < from`). Each payload is
/// exactly one raw byte (`0x00` included), never a textual form; encode it
/// with a processing rule or the point's encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByteRange {
    /// First byte.
    pub from: u8,
    /// Last byte (inclusive; reached only if on the step grid).
    pub to: u8,
    /// Distance between bytes; must be > 0.
    pub step: u8,
}

impl ByteRange {
    /// `from..=to` in steps of 1.
    pub const fn new(from: u8, to: u8) -> Self {
        Self { from, to, step: 1 }
    }

    /// Every byte, `0x00..=0xff`.
    pub const fn all() -> Self {
        Self::new(0x00, 0xff)
    }

    /// How many bytes the range yields (0 for a zero step).
    pub fn len(&self) -> u64 {
        if self.step == 0 {
            return 0;
        }
        u64::from(self.from.abs_diff(self.to)) / u64::from(self.step) + 1
    }

    /// True when the range yields nothing (a zero step).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `i`-th byte, if in range.
    fn at(&self, i: u64) -> Option<u8> {
        if i >= self.len() {
            return None;
        }
        let delta = i.checked_mul(u64::from(self.step))?;
        let v = if self.to >= self.from {
            u64::from(self.from).checked_add(delta)?
        } else {
            u64::from(self.from).checked_sub(delta)?
        };
        u8::try_from(v).ok()
    }
}

/// A case transformation for [`PayloadSet::CaseModification`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaseMode {
    /// The item unchanged.
    AsIs,
    /// All lowercase.
    Lower,
    /// All uppercase.
    Upper,
    /// First character uppercase, the rest lowercase (`Propername`).
    Capitalize,
    /// First character uppercase, the rest unchanged (`ProperName`).
    CapitalizeFirst,
}

impl CaseMode {
    fn apply(self, item: &[u8]) -> Vec<u8> {
        let Ok(s) = std::str::from_utf8(item) else {
            // Not UTF-8: ASCII-only mapping, other bytes untouched.
            let mut v = item.to_vec();
            match self {
                Self::AsIs => {}
                Self::Lower => v.make_ascii_lowercase(),
                Self::Upper => v.make_ascii_uppercase(),
                Self::Capitalize | Self::CapitalizeFirst => {
                    if self == Self::Capitalize {
                        v.make_ascii_lowercase();
                    }
                    if let Some(b) = v.first_mut() {
                        b.make_ascii_uppercase();
                    }
                }
            }
            return v;
        };
        let mut chars = s.chars();
        let first: String = chars
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        let rest = chars.as_str();
        match self {
            Self::AsIs => item.to_vec(),
            Self::Lower => s.to_lowercase().into_bytes(),
            Self::Upper => s.to_uppercase().into_bytes(),
            Self::Capitalize => format!("{first}{}", rest.to_lowercase()).into_bytes(),
            Self::CapitalizeFirst => format!("{first}{rest}").into_bytes(),
        }
    }
}

/// A payload set: one of the built-in generators or an extension's.
#[derive(Clone)]
#[non_exhaustive]
pub enum PayloadSet {
    /// A fixed list of payloads.
    SimpleList(Vec<Vec<u8>>),
    /// A wordlist file, streamed one line per payload (`\n` or `\r\n`
    /// stripped; empty lines are payloads too). Never loaded whole.
    Wordlist(PathBuf),
    /// Like [`Wordlist`](Self::Wordlist), but the file is only opened when
    /// the attack starts, so it can be written after the attack is
    /// configured (the "runtime file" source).
    RuntimeFile(PathBuf),
    /// A number range.
    Numbers(NumberRange),
    /// Raw single bytes over a range (the Quick Cast `%00`–`%ff` sweep,
    /// QC1): one payload per byte, computed from its index.
    Bytes(ByteRange),
    /// `base` repeated to every length `min_len, min_len + step, …, max_len`
    /// (bytes; the last repetition is cut to fit).
    CharBlocks {
        /// The repeated string.
        base: Vec<u8>,
        /// Shortest block.
        min_len: usize,
        /// Longest block (inclusive).
        max_len: usize,
        /// Length increment; must be > 0.
        step: usize,
    },
    /// Every item in each selected case, skipping outputs identical to an
    /// earlier one for the same item.
    CaseModification {
        /// The base items.
        items: Vec<Vec<u8>>,
        /// Modes, applied in order per item.
        modes: Vec<CaseMode>,
    },
    /// `count` empty payloads. With an empty (zero-width) insertion point
    /// this resends the base request unchanged `count` times.
    Null(u64),
    /// Fresh Oracle payloads, one minted per request by the runner
    /// (K6). As a source it yields `count` empty placeholders, so it plans
    /// like [`Null`](Self::Null); see [`super::oracle`].
    Oracle(OraclePayloads),
    /// An extension-provided generator.
    Custom(Arc<dyn PayloadSource>),
}

impl fmt::Debug for PayloadSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SimpleList(v) => f.debug_tuple("SimpleList").field(&v.len()).finish(),
            Self::Wordlist(p) => f.debug_tuple("Wordlist").field(p).finish(),
            Self::RuntimeFile(p) => f.debug_tuple("RuntimeFile").field(p).finish(),
            Self::Numbers(r) => f.debug_tuple("Numbers").field(r).finish(),
            Self::Bytes(r) => f.debug_tuple("Bytes").field(r).finish(),
            Self::CharBlocks {
                base,
                min_len,
                max_len,
                step,
            } => f
                .debug_struct("CharBlocks")
                .field("base_len", &base.len())
                .field("min_len", min_len)
                .field("max_len", max_len)
                .field("step", step)
                .finish(),
            Self::CaseModification { items, modes } => f
                .debug_struct("CaseModification")
                .field("items", &items.len())
                .field("modes", modes)
                .finish(),
            Self::Null(n) => f.debug_tuple("Null").field(n).finish(),
            Self::Oracle(c) => f.debug_tuple("Oracle").field(c).finish(),
            Self::Custom(s) => f.debug_tuple("Custom").field(&s.name()).finish(),
        }
    }
}

impl PayloadSet {
    /// A simple list from string items.
    pub fn list<I, S>(items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<[u8]>,
    {
        Self::SimpleList(items.into_iter().map(|s| s.as_ref().to_vec()).collect())
    }

    /// Checks parameters without doing I/O.
    pub fn validate(&self) -> Result<(), PayloadError> {
        match self {
            Self::Numbers(r) if r.step == 0 => {
                Err(PayloadError::Invalid("number step is 0".into()))
            }
            Self::Numbers(r) if r.min_digits > 64 => {
                Err(PayloadError::Invalid("more than 64 padding digits".into()))
            }
            Self::Bytes(r) if r.step == 0 => Err(PayloadError::Invalid("byte step is 0".into())),
            Self::CharBlocks {
                base,
                min_len,
                max_len,
                step,
            } => {
                if *step == 0 {
                    Err(PayloadError::Invalid("block length step is 0".into()))
                } else if base.is_empty() {
                    Err(PayloadError::Invalid("block base string is empty".into()))
                } else if min_len > max_len {
                    Err(PayloadError::Invalid(
                        "minimum block length exceeds maximum".into(),
                    ))
                } else if *max_len > MAX_PAYLOAD_LEN {
                    Err(PayloadError::Invalid(format!(
                        "block length {max_len} exceeds {MAX_PAYLOAD_LEN} bytes"
                    )))
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }
}

impl PayloadSource for PayloadSet {
    fn name(&self) -> &str {
        match self {
            Self::SimpleList(_) => "simple list",
            Self::Wordlist(_) => "wordlist",
            Self::RuntimeFile(_) => "runtime file",
            Self::Numbers(_) => "numbers",
            Self::Bytes(_) => "bytes",
            Self::CharBlocks { .. } => "character blocks",
            Self::CaseModification { .. } => "case modification",
            Self::Null(_) => "null payloads",
            Self::Oracle(_) => "oracle payloads",
            Self::Custom(s) => s.name(),
        }
    }

    fn count(&self) -> PayloadCount {
        let n = |x: usize| u64::try_from(x).unwrap_or(u64::MAX);
        match self {
            Self::SimpleList(v) => PayloadCount::Exact(n(v.len())),
            Self::Wordlist(_) | Self::RuntimeFile(_) => PayloadCount::Unknown,
            Self::Numbers(r) => PayloadCount::Exact(r.len()),
            Self::Bytes(r) => PayloadCount::Exact(r.len()),
            Self::CharBlocks {
                min_len,
                max_len,
                step,
                ..
            } => PayloadCount::Exact(if *step == 0 || min_len > max_len {
                0
            } else {
                n((max_len - min_len) / step + 1)
            }),
            Self::CaseModification { items, modes } => {
                PayloadCount::AtMost(n(items.len()).saturating_mul(n(modes.len())))
            }
            Self::Null(c) => PayloadCount::Exact(*c),
            Self::Oracle(c) => PayloadCount::Exact(c.count),
            Self::Custom(s) => s.count(),
        }
    }

    fn iter_from(&self, start: u64) -> Result<PayloadIter, PayloadError> {
        self.validate()?;
        let skip = usize::try_from(start).unwrap_or(usize::MAX);
        Ok(match self {
            Self::SimpleList(v) => {
                let v = v.clone();
                Box::new((skip..v.len()).filter_map(move |i| v.get(i).cloned().map(Ok)))
            }
            Self::Wordlist(path) | Self::RuntimeFile(path) => {
                let mut lines = LineIter::open(path)?;
                for _ in 0..start {
                    match lines.next() {
                        Some(Ok(_)) => {}
                        Some(Err(e)) => return Err(e),
                        None => break,
                    }
                }
                Box::new(lines)
            }
            Self::Numbers(r) => {
                let r = *r;
                Box::new((start..r.len()).map(move |i| Ok(r.at(i))))
            }
            Self::Bytes(r) => {
                let r = *r;
                Box::new((start..r.len()).filter_map(move |i| r.at(i).map(|b| Ok(vec![b]))))
            }
            Self::CharBlocks {
                base,
                min_len,
                max_len,
                step,
            } => {
                let (base, min_len, step) = (base.clone(), *min_len, *step);
                let count = (max_len - min_len) / step + 1;
                Box::new((skip..count).map(move |i| {
                    let len = min_len + i * step;
                    Ok(base.iter().copied().cycle().take(len).collect())
                }))
            }
            Self::CaseModification { items, modes } => {
                let (items, modes) = (items.clone(), modes.clone());
                Box::new(
                    items
                        .into_iter()
                        .flat_map(move |item| {
                            let mut seen: Vec<Vec<u8>> = Vec::with_capacity(modes.len());
                            for m in &modes {
                                let v = m.apply(&item);
                                if !seen.contains(&v) {
                                    seen.push(v);
                                }
                            }
                            seen
                        })
                        .skip(skip)
                        .map(Ok),
                )
            }
            Self::Null(c) => Box::new((start..*c).map(|_| Ok(Vec::new()))),
            Self::Oracle(c) => Box::new((start..c.count).map(|_| Ok(Vec::new()))),
            Self::Custom(s) => s.iter_from(start)?,
        })
    }
}

/// Streams lines of a file, each capped at [`MAX_LINE_LEN`].
struct LineIter {
    path: PathBuf,
    reader: BufReader<File>,
    line: u64,
    done: bool,
}

impl LineIter {
    /// Opens a regular file (symlinks are followed). Devices, FIFOs,
    /// sockets and directories are refused: a payload file is read twice
    /// (counted, then streamed) and must end, which `/dev/urandom`, a pipe
    /// or a terminal never do (the reads would block a thread for good).
    fn open(path: &Path) -> Result<Self, PayloadError> {
        let file = File::open(path).map_err(|e| io_err(path, &e))?;
        let meta = file.metadata().map_err(|e| io_err(path, &e))?;
        if !meta.is_file() {
            return Err(PayloadError::Io {
                path: path.to_owned(),
                message: "not a regular file".into(),
            });
        }
        Ok(Self {
            path: path.to_owned(),
            reader: BufReader::new(file),
            line: 0,
            done: false,
        })
    }
}

fn io_err(path: &Path, e: &std::io::Error) -> PayloadError {
    PayloadError::Io {
        path: path.to_owned(),
        message: e.to_string(),
    }
}

impl Iterator for LineIter {
    type Item = Result<Vec<u8>, PayloadError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let mut buf = Vec::new();
        let limit = u64::try_from(MAX_LINE_LEN).unwrap_or(u64::MAX) + 2;
        let read = (&mut self.reader).take(limit).read_until(b'\n', &mut buf);
        match read {
            Err(e) => {
                self.done = true;
                Some(Err(io_err(&self.path, &e)))
            }
            Ok(0) => {
                self.done = true;
                None
            }
            Ok(_) => {
                self.line += 1;
                let terminated = buf.last() == Some(&b'\n');
                if terminated {
                    buf.pop();
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                }
                if buf.len() > MAX_LINE_LEN {
                    self.done = true;
                    return Some(Err(PayloadError::LineTooLong {
                        path: self.path.clone(),
                        line: self.line,
                    }));
                }
                Some(Ok(buf))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::io::Write;

    use super::*;

    fn all(set: &PayloadSet, from: u64) -> Vec<String> {
        set.iter_from(from)
            .unwrap()
            .map(|r| String::from_utf8(r.unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn numbers_format_and_count() {
        let r = NumberRange {
            from: 8,
            to: 12,
            step: 2,
            base: NumberBase::Decimal,
            min_digits: 3,
        };
        let set = PayloadSet::Numbers(r);
        assert_eq!(set.count(), PayloadCount::Exact(3));
        assert_eq!(all(&set, 0), ["008", "010", "012"]);
        assert_eq!(all(&set, 2), ["012"]);
        let down = PayloadSet::Numbers(NumberRange {
            base: NumberBase::HexUpper,
            min_digits: 2,
            ..NumberRange::new(1, -1)
        });
        assert_eq!(all(&down, 0), ["01", "00", "-01"]);
        let hex = PayloadSet::Numbers(NumberRange {
            base: NumberBase::Hex,
            ..NumberRange::new(254, 256)
        });
        assert_eq!(all(&hex, 0), ["fe", "ff", "100"]);
        // The full i64 range saturates instead of overflowing.
        let huge = PayloadSet::Numbers(NumberRange::new(i64::MIN, i64::MAX));
        assert_eq!(huge.count(), PayloadCount::Exact(u64::MAX));
        assert_eq!(all(&huge, u64::MAX - 1), [(i64::MAX - 1).to_string()]);
        let bad = PayloadSet::Numbers(NumberRange {
            step: 0,
            ..NumberRange::new(0, 1)
        });
        assert!(bad.iter_from(0).is_err());
    }

    #[test]
    fn byte_ranges_are_raw_single_bytes() {
        let set = PayloadSet::Bytes(ByteRange::all());
        assert_eq!(set.count(), PayloadCount::Exact(256));
        let got: Vec<Vec<u8>> = set.iter_from(0).unwrap().map(Result::unwrap).collect();
        assert_eq!(got.len(), 256);
        assert!(got
            .iter()
            .enumerate()
            .all(|(i, p)| p.as_slice() == [i as u8]));
        // Resumable at any index.
        let tail: Vec<Vec<u8>> = set.iter_from(254).unwrap().map(Result::unwrap).collect();
        assert_eq!(tail, [vec![0xfe], vec![0xff]]);
        assert!(set.iter_from(256).unwrap().next().is_none());
        assert!(set.iter_from(u64::MAX).unwrap().next().is_none());
        // Stepped, and counting down.
        let stepped = PayloadSet::Bytes(ByteRange {
            from: 0x00,
            to: 0xff,
            step: 0x80,
        });
        let got: Vec<Vec<u8>> = stepped.iter_from(0).unwrap().map(Result::unwrap).collect();
        assert_eq!(got, [vec![0x00], vec![0x80]]);
        let down = PayloadSet::Bytes(ByteRange {
            from: 0x03,
            to: 0x00,
            step: 2,
        });
        assert_eq!(down.count(), PayloadCount::Exact(2));
        let got: Vec<Vec<u8>> = down.iter_from(0).unwrap().map(Result::unwrap).collect();
        assert_eq!(got, [vec![0x03], vec![0x01]]);
        let one = PayloadSet::Bytes(ByteRange::new(0x41, 0x41));
        assert_eq!(one.count(), PayloadCount::Exact(1));
        let bad = PayloadSet::Bytes(ByteRange {
            step: 0,
            ..ByteRange::all()
        });
        assert!(bad.validate().is_err());
        assert!(bad.iter_from(0).is_err());
        assert_eq!(bad.count(), PayloadCount::Exact(0));
    }

    #[test]
    fn char_blocks() {
        let set = PayloadSet::CharBlocks {
            base: b"ab".to_vec(),
            min_len: 1,
            max_len: 5,
            step: 2,
        };
        assert_eq!(set.count(), PayloadCount::Exact(3));
        assert_eq!(all(&set, 0), ["a", "aba", "ababa"]);
        assert_eq!(all(&set, 1), ["aba", "ababa"]);
        let too_big = PayloadSet::CharBlocks {
            base: b"a".to_vec(),
            min_len: 1,
            max_len: MAX_PAYLOAD_LEN + 1,
            step: 1,
        };
        assert!(too_big.validate().is_err());
    }

    #[test]
    fn case_modification_dedups_per_item() {
        let set = PayloadSet::CaseModification {
            items: vec![
                b"admin".to_vec(),
                b"\xc3\xa9t\xc3\xa9".to_vec(),
                b"x\xff".to_vec(),
            ],
            modes: vec![
                CaseMode::AsIs,
                CaseMode::Lower,
                CaseMode::Upper,
                CaseMode::Capitalize,
                CaseMode::CapitalizeFirst,
            ],
        };
        assert_eq!(set.count(), PayloadCount::AtMost(15));
        let got: Vec<Vec<u8>> = set.iter_from(0).unwrap().map(Result::unwrap).collect();
        assert_eq!(
            got,
            vec![
                b"admin".to_vec(),
                b"ADMIN".to_vec(),
                b"Admin".to_vec(),
                "été".as_bytes().to_vec(),
                "ÉTÉ".as_bytes().to_vec(),
                "Été".as_bytes().to_vec(),
                b"x\xff".to_vec(),
                b"X\xff".to_vec(),
            ]
        );
        assert_eq!(set.iter_from(6).unwrap().count(), 2);
    }

    #[test]
    fn null_and_simple_list() {
        assert_eq!(PayloadSet::Null(3).count(), PayloadCount::Exact(3));
        assert_eq!(all(&PayloadSet::Null(3), 1), ["", ""]);
        let l = PayloadSet::list(["a", "b", "c"]);
        assert_eq!(all(&l, 1), ["b", "c"]);
        assert!(all(&l, 99).is_empty());
    }

    #[test]
    fn wordlist_streams_lines_and_resumes() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"one\r\ntwo\n\nfour").unwrap();
        let set = PayloadSet::Wordlist(f.path().to_owned());
        assert_eq!(set.count(), PayloadCount::Unknown);
        assert_eq!(all(&set, 0), ["one", "two", "", "four"]);
        assert_eq!(all(&set, 2), ["", "four"]);
        assert!(all(&set, 9).is_empty());
        let missing = PayloadSet::RuntimeFile("/nonexistent/hexe/words".into());
        assert!(matches!(
            missing.iter_from(0).err(),
            Some(PayloadError::Io { .. })
        ));
    }

    #[test]
    fn symlinks_are_followed_but_devices_and_directories_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("words");
        std::fs::write(&real, b"a\nb\n").unwrap();
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert_eq!(all(&PayloadSet::Wordlist(link), 0), ["a", "b"]);
            for dev in ["/dev/zero", "/dev/urandom", "/dev/null"] {
                if Path::new(dev).exists() {
                    let err = PayloadSet::Wordlist(dev.into()).iter_from(0).err();
                    assert!(
                        matches!(err, Some(PayloadError::Io { ref message, .. }) if message == "not a regular file"),
                        "{dev}: {err:?}"
                    );
                }
            }
        }
        let err = PayloadSet::RuntimeFile(dir.path().to_owned())
            .iter_from(0)
            .err();
        assert!(matches!(err, Some(PayloadError::Io { .. })), "{err:?}");
    }

    #[test]
    fn line_cap_edges() {
        // Exactly at the cap (with CRLF) is fine; one byte more is not.
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&vec![b'x'; MAX_LINE_LEN]).unwrap();
        f.write_all(b"\r\n").unwrap();
        f.write_all(&vec![b'y'; MAX_LINE_LEN]).unwrap();
        let set = PayloadSet::Wordlist(f.path().to_owned());
        let got: Vec<_> = set.iter_from(0).unwrap().map(Result::unwrap).collect();
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|l| l.len() == MAX_LINE_LEN));
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&vec![b'x'; MAX_LINE_LEN + 1]).unwrap();
        f.write_all(b"\n").unwrap();
        let set = PayloadSet::Wordlist(f.path().to_owned());
        let got: Vec<_> = set.iter_from(0).unwrap().collect();
        assert!(matches!(
            got[..],
            [Err(PayloadError::LineTooLong { line: 1, .. })]
        ));
    }

    #[test]
    fn overlong_line_is_an_error_not_an_allocation() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"ok\n").unwrap();
        f.write_all(&vec![b'x'; MAX_LINE_LEN + 10]).unwrap();
        let set = PayloadSet::Wordlist(f.path().to_owned());
        let got: Vec<_> = set.iter_from(0).unwrap().collect();
        assert_eq!(got.len(), 2);
        assert!(matches!(
            got[1],
            Err(PayloadError::LineTooLong { line: 2, .. })
        ));
    }
}
