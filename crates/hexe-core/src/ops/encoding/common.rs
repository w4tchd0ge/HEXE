//! Helpers shared by the data-format operations of this group: the
//! delimiter argument, typed argument reading, alphabet expansion, capped
//! output with cancellation, and splitting input on a delimiter.

use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Capped, OpCx, OpError};

/// Longest delimiter or prefix argument, in bytes.
pub(super) const MAX_DELIMITER: usize = 64;

/// Longest custom alphabet as written (ranges are expanded afterwards).
pub(super) const MAX_ALPHABET_TEXT: usize = 256;

/// The formats a delimiter may be written in (the convention of `fork`'s
/// `split` / `join`: escaped text by default).
pub(super) const DELIMITER_FORMATS: &[ByteFormat] = &[
    ByteFormat::Escaped,
    ByteFormat::Utf8,
    ByteFormat::Hex,
    ByteFormat::Base64,
];

/// The formats a custom alphabet may be written in.
pub(super) const ALPHABET_FORMATS: &[ByteFormat] = &[ByteFormat::Utf8, ByteFormat::Escaped];

/// A delimiter argument: bytes, written as escaped text by default.
pub(super) const fn delimiter(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_DELIMITER,
            formats: DELIMITER_FORMATS,
            default_format: ByteFormat::Escaped,
            default,
        },
    }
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

/// A whole-number argument.
pub(super) const fn int(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    (min, max, default): (i64, i64, i64),
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int { min, max, default },
    }
}

/// A custom-alphabet argument (empty = use the alphabet choice).
pub(super) const fn custom_alphabet(help: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "custom_alphabet",
        label: "Custom alphabet",
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_ALPHABET_TEXT,
            formats: ALPHABET_FORMATS,
            default_format: ByteFormat::Utf8,
            default: "",
        },
    }
}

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

/// An [`OpError::Invalid`] at `offset`.
pub(super) fn invalid(offset: usize, message: impl Into<String>) -> OpError {
    OpError::Invalid {
        offset,
        message: message.into(),
    }
}

/// A whole-number argument as a `usize` (0 when negative, which the spec's
/// range already rules out).
pub(super) fn usize_arg(args: &Args, key: &str) -> usize {
    usize::try_from(args.int(key)).unwrap_or(0)
}

/// The input as text, or [`OpError::NotUtf8`] at the first invalid byte.
pub(super) fn utf8(input: &[u8]) -> Result<&str, OpError> {
    std::str::from_utf8(input).map_err(|e| OpError::NotUtf8 {
        offset: e.valid_up_to(),
    })
}

/// Expands a custom alphabet as written: `a-z` is the inclusive range,
/// `\-` a literal `-`, every other byte itself. The result must be exactly
/// `size` distinct ASCII bytes.
pub(super) fn expand_alphabet(written: &[u8], size: usize) -> Result<Vec<u8>, ArgsError> {
    let key = "custom_alphabet";
    let mut out = Vec::with_capacity(size);
    let mut i = 0;
    while let Some(&b) = written.get(i) {
        if b == b'\\' && written.get(i + 1) == Some(&b'-') {
            out.push(b'-');
            i += 2;
            continue;
        }
        match (written.get(i + 1), written.get(i + 2)) {
            (Some(b'-'), Some(&end)) => {
                if end < b {
                    return Err(bad_arg(key, format!("range at {i} runs backwards")));
                }
                out.extend(b..=end);
                i += 3;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
        if out.len() > size {
            break;
        }
    }
    if out.len() != size {
        return Err(bad_arg(
            key,
            format!("the alphabet must have exactly {size} characters"),
        ));
    }
    let mut seen = [false; 256];
    for &b in &out {
        if !b.is_ascii() {
            return Err(bad_arg(key, "the alphabet must be ASCII"));
        }
        let slot = seen.get_mut(usize::from(b));
        match slot {
            Some(s) if !*s => *s = true,
            _ => return Err(bad_arg(key, "a character is in the alphabet twice")),
        }
    }
    Ok(out)
}

/// A reverse lookup table for an alphabet: byte → digit value.
pub(super) fn reverse_table(alphabet: &[u8]) -> [Option<u8>; 256] {
    let mut table = [None; 256];
    for (value, &b) in alphabet.iter().enumerate() {
        if let (Some(slot), Ok(v)) = (table.get_mut(usize::from(b)), u8::try_from(value)) {
            *slot = Some(v);
        }
    }
    table
}

/// How much work passes between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// A capped output buffer that also checks the run for cancellation at
/// least every 64 KiB written or [`work`](Self::work)ed.
#[derive(Debug)]
pub(super) struct Out<'a, 'b> {
    buf: Capped,
    cx: &'a OpCx<'b>,
    pending: usize,
}

impl<'a, 'b> Out<'a, 'b> {
    /// An empty output for `cx`, reserving `hint` bytes (capped).
    pub(super) fn new(cx: &'a OpCx<'b>, hint: usize) -> Self {
        Self {
            buf: Capped::new(cx.limit, hint),
            cx,
            pending: 0,
        }
    }

    /// Counts `n` units of work that wrote nothing.
    pub(super) fn work(&mut self, n: usize) -> Result<(), OpError> {
        self.pending = self.pending.saturating_add(n);
        if self.pending >= CHECK_EVERY {
            self.pending = 0;
            self.cx.check()?;
        }
        Ok(())
    }

    /// Appends `bytes` (fails at the cap).
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<(), OpError> {
        self.buf.push(bytes)?;
        self.work(bytes.len().max(1))
    }

    /// Appends one byte.
    pub(super) fn byte(&mut self, b: u8) -> Result<(), OpError> {
        self.buf.push_byte(b)?;
        self.work(1)
    }

    /// The finished output.
    pub(super) fn finish(self) -> Vec<u8> {
        self.buf.into_inner()
    }
}

/// The pieces of `input` between occurrences of `delimiter`, each with its
/// byte offset. An empty delimiter yields the whole input as one piece.
pub(super) fn pieces<'a>(
    input: &'a [u8],
    delimiter: &'a [u8],
) -> impl Iterator<Item = (usize, &'a [u8])> {
    let mut start = 0;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let rest = input.get(start..).unwrap_or_default();
        let found = if delimiter.is_empty() {
            None
        } else {
            find(rest, delimiter)
        };
        let at = start;
        match found {
            Some(pos) => {
                start = start.saturating_add(pos).saturating_add(delimiter.len());
                Some((at, rest.get(..pos).unwrap_or_default()))
            }
            None => {
                done = true;
                Some((at, rest))
            }
        }
    })
}

/// First position of `needle` (not empty) in `haystack`.
pub(super) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, tail) = needle.split_first()?;
    let mut from = 0;
    loop {
        let rest = haystack.get(from..)?;
        let pos = rest.iter().position(|&b| b == first)?;
        let at = from + pos;
        if haystack
            .get(at + 1..)
            .is_some_and(|after| after.starts_with(tail))
        {
            return Some(at);
        }
        from = at + 1;
    }
}

/// `piece` without leading and trailing ASCII whitespace, and how many
/// bytes were cut from its front.
pub(super) fn trimmed(piece: &[u8]) -> (usize, &[u8]) {
    let lead = piece.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let rest = piece.get(lead..).unwrap_or_default();
    (lead, rest.trim_ascii_end())
}

/// A finished output, refused when it is over the run's cap.
pub(super) fn check_out(out: Vec<u8>, cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    crate::ops::check_len(out, cx.limit)
}

/// Implements [`Operation`](crate::ops::Operation) for a type with an
/// inherent `fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError>`
/// and registry entry `$spec`; an optional third argument is an inherent
/// `fn cost_of(&self, input_len: usize) -> Cost`.
macro_rules! impl_operation {
    ($ty:ty, $spec:expr) => {
        impl $crate::ops::Operation for $ty {
            fn id(&self) -> &str {
                $spec.id
            }
            fn apply_within(
                &self,
                input: &[u8],
                limit: usize,
            ) -> Result<Vec<u8>, $crate::ops::OpError> {
                self.go(input, &$crate::ops::OpCx::capped(limit))
            }
            fn run(
                &self,
                input: &[u8],
                cx: &$crate::ops::OpCx<'_>,
            ) -> Result<Vec<u8>, $crate::ops::OpError> {
                self.go(input, cx)
            }
        }
    };
    ($ty:ty, $spec:expr, cost) => {
        impl $crate::ops::Operation for $ty {
            fn id(&self) -> &str {
                $spec.id
            }
            fn apply_within(
                &self,
                input: &[u8],
                limit: usize,
            ) -> Result<Vec<u8>, $crate::ops::OpError> {
                self.go(input, &$crate::ops::OpCx::capped(limit))
            }
            fn run(
                &self,
                input: &[u8],
                cx: &$crate::ops::OpCx<'_>,
            ) -> Result<Vec<u8>, $crate::ops::OpError> {
                self.go(input, cx)
            }
            fn cost(&self, input_len: usize) -> $crate::ops::Cost {
                self.cost_of(input_len)
            }
        }
    };
}
pub(super) use impl_operation;
