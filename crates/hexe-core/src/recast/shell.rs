//! Shell-word splitting for pasted command lines (bytes in, byte words out).
//!
//! Two dialects:
//!
//! - **POSIX sh / bash**: whitespace separates words; `'…'` is literal;
//!   `"…"` honours `\` before `$`, `` ` ``, `"`, `\` and newline; `$'…'` is
//!   ANSI-C quoting (`\n`, `\xHH`, `\NNN`, `\uHHHH`, …, so words may hold
//!   any bytes); `\` escapes the next byte outside quotes and `\`+newline is
//!   a line continuation. No expansion of any kind happens.
//! - **Windows cmd** (Chrome/Firefox "Copy as cURL (cmd)"): `^` escapes the
//!   next character and `^`+newline is a continuation; the result is then
//!   split by the MSVCRT rules (`"…"` groups, `\"` is a literal quote).
//!
//! [`split`] picks the dialect: cmd when a line ends in `^` or the first
//! argument starts with `^"`.

/// Why a command line could not be split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShellError {
    /// A quote was opened and never closed.
    #[error("unterminated {0} quote")]
    Unterminated(&'static str),
}

/// True if `input` looks like a Windows cmd command line: a line ends in
/// the `^` continuation, or the first argument starts with `^"`. (A `^"`
/// further in could sit inside a POSIX-quoted value, so it does not count.)
pub(crate) fn is_cmd_style(input: &[u8]) -> bool {
    if input.windows(2).any(|w| w == b"^\n") || input.windows(3).any(|w| w == b"^\r\n") {
        return true;
    }
    let mut rest = input.trim_ascii_start();
    while let Some(b) = rest.first() {
        if is_space(*b) {
            break;
        }
        rest = rest.get(1..).unwrap_or_default();
    }
    rest.trim_ascii_start().starts_with(b"^\"")
}

/// Splits `input` into words, detecting the dialect.
pub(crate) fn split(input: &[u8]) -> Result<Vec<Vec<u8>>, ShellError> {
    if is_cmd_style(input) {
        Ok(split_cmd(input))
    } else {
        split_posix(input)
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// POSIX/bash splitting.
pub(crate) fn split_posix(s: &[u8]) -> Result<Vec<Vec<u8>>, ShellError> {
    let mut words = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        match c {
            c if is_space(c) => {
                words.extend(cur.take());
                i += 1;
            }
            b'\\' => match (s.get(i + 1), s.get(i + 2)) {
                (Some(b'\n'), _) => i += 2,
                (Some(b'\r'), Some(b'\n')) => i += 3,
                (Some(&n), _) => {
                    cur.get_or_insert_with(Vec::new).push(n);
                    i += 2;
                }
                (None, _) => i += 1,
            },
            b'\'' => {
                let rest = s.get(i + 1..).unwrap_or_default();
                let end = rest
                    .iter()
                    .position(|&b| b == b'\'')
                    .ok_or(ShellError::Unterminated("single"))?;
                cur.get_or_insert_with(Vec::new)
                    .extend_from_slice(rest.get(..end).unwrap_or_default());
                i += end + 2;
            }
            b'"' => {
                let w = cur.get_or_insert_with(Vec::new);
                i = double_quoted(s, i + 1, w)?;
            }
            b'$' if s.get(i + 1) == Some(&b'\'') => {
                let w = cur.get_or_insert_with(Vec::new);
                i = ansi_c(s, i + 2, w)?;
            }
            b'$' if s.get(i + 1) == Some(&b'"') => {
                let w = cur.get_or_insert_with(Vec::new);
                i = double_quoted(s, i + 2, w)?;
            }
            b'#' if cur.is_none() => {
                // A comment runs to the end of the line.
                while s.get(i).is_some_and(|&b| b != b'\n') {
                    i += 1;
                }
            }
            c => {
                cur.get_or_insert_with(Vec::new).push(c);
                i += 1;
            }
        }
    }
    words.extend(cur);
    Ok(words)
}

/// Reads a `"…"` body starting at `i` (after the quote) into `w`; returns
/// the index after the closing quote.
fn double_quoted(s: &[u8], mut i: usize, w: &mut Vec<u8>) -> Result<usize, ShellError> {
    loop {
        match s.get(i) {
            None => return Err(ShellError::Unterminated("double")),
            Some(b'"') => return Ok(i + 1),
            Some(b'\\') => match (s.get(i + 1), s.get(i + 2)) {
                (Some(b'\n'), _) => i += 2,
                (Some(b'\r'), Some(b'\n')) => i += 3,
                (Some(&n @ (b'$' | b'`' | b'"' | b'\\')), _) => {
                    w.push(n);
                    i += 2;
                }
                _ => {
                    w.push(b'\\');
                    i += 1;
                }
            },
            Some(&c) => {
                w.push(c);
                i += 1;
            }
        }
    }
}

/// Reads up to `max` digits of `radix` at `i`; returns (value, digits read).
fn digits(s: &[u8], i: usize, max: usize, radix: u32) -> (u32, usize) {
    let mut v: u32 = 0;
    let mut n = 0;
    while n < max {
        match s.get(i + n).and_then(|&b| (b as char).to_digit(radix)) {
            Some(d) => {
                v = v.saturating_mul(radix).saturating_add(d);
                n += 1;
            }
            None => break,
        }
    }
    (v, n)
}

fn push_char(w: &mut Vec<u8>, v: u32) {
    let c = char::from_u32(v).unwrap_or(char::REPLACEMENT_CHARACTER);
    let mut buf = [0u8; 4];
    w.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
}

/// Reads a `$'…'` body starting at `i` (after the quote) into `w`.
fn ansi_c(s: &[u8], mut i: usize, w: &mut Vec<u8>) -> Result<usize, ShellError> {
    loop {
        match s.get(i) {
            None => return Err(ShellError::Unterminated("$'")),
            Some(b'\'') => return Ok(i + 1),
            Some(b'\\') => {
                let Some(&e) = s.get(i + 1) else {
                    return Err(ShellError::Unterminated("$'"));
                };
                i += 2;
                match e {
                    b'n' => w.push(b'\n'),
                    b'r' => w.push(b'\r'),
                    b't' => w.push(b'\t'),
                    b'a' => w.push(0x07),
                    b'b' => w.push(0x08),
                    b'e' | b'E' => w.push(0x1b),
                    b'f' => w.push(0x0c),
                    b'v' => w.push(0x0b),
                    b'\\' | b'\'' | b'"' | b'?' => w.push(e),
                    b'x' => {
                        let (v, n) = digits(s, i, 2, 16);
                        if n == 0 {
                            w.extend_from_slice(b"\\x");
                        } else {
                            w.push(u8::try_from(v).unwrap_or(u8::MAX));
                            i += n;
                        }
                    }
                    b'u' | b'U' => {
                        let max = if e == b'u' { 4 } else { 8 };
                        let (v, n) = digits(s, i, max, 16);
                        if n == 0 {
                            w.push(b'\\');
                            w.push(e);
                        } else {
                            push_char(w, v);
                            i += n;
                        }
                    }
                    b'0'..=b'7' => {
                        let (v, n) = digits(s, i - 1, 3, 8);
                        w.push((v & 0xff) as u8);
                        i += n - 1;
                    }
                    b'c' => match s.get(i) {
                        Some(&c) => {
                            w.push(c & 0x1f);
                            i += 1;
                        }
                        None => return Err(ShellError::Unterminated("$'")),
                    },
                    other => {
                        w.push(b'\\');
                        w.push(other);
                    }
                }
            }
            Some(&c) => {
                w.push(c);
                i += 1;
            }
        }
    }
}

/// Windows cmd splitting: caret unescaping, then MSVCRT argument rules.
pub(crate) fn split_cmd(s: &[u8]) -> Vec<Vec<u8>> {
    let mut plain = Vec::with_capacity(s.len());
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        if c == b'^' {
            match (s.get(i + 1), s.get(i + 2)) {
                (Some(b'\r'), Some(b'\n')) => i += 3,
                (Some(&n), _) => {
                    if n != b'\n' {
                        plain.push(n);
                    }
                    i += 2;
                }
                (None, _) => i += 1,
            }
        } else {
            plain.push(c);
            i += 1;
        }
    }
    let s = plain;
    let mut words = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    let mut quoted = false;
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        match c {
            b'\\' => {
                let run = s
                    .get(i..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|&&b| b == b'\\')
                    .count();
                let w = cur.get_or_insert_with(Vec::new);
                if s.get(i + run) == Some(&b'"') {
                    w.extend(std::iter::repeat_n(b'\\', run / 2));
                    if run % 2 == 1 {
                        w.push(b'"');
                        i += run + 1;
                    } else {
                        i += run;
                    }
                } else {
                    w.extend(std::iter::repeat_n(b'\\', run));
                    i += run;
                }
            }
            b'"' => {
                cur.get_or_insert_with(Vec::new);
                quoted = !quoted;
                i += 1;
            }
            c if is_space(c) && !quoted => {
                words.extend(cur.take());
                i += 1;
            }
            c => {
                cur.get_or_insert_with(Vec::new).push(c);
                i += 1;
            }
        }
    }
    words.extend(cur);
    words
}

/// Quotes `bytes` as one POSIX shell word: `'…'` for printable UTF-8,
/// otherwise ANSI-C `$'…'` with `\xHH` escapes (byte-exact).
///
/// The `$'…'` form never contains a `'` (it is written `\x27`), so a shell
/// without ANSI-C quoting (dash, POSIX sh) reads it as `$` followed by one
/// plain single-quoted word: garbled, but never a command injection.
pub(crate) fn quote(bytes: &[u8]) -> String {
    let printable = std::str::from_utf8(bytes)
        .ok()
        .filter(|s| !s.chars().any(char::is_control));
    if let Some(s) = printable {
        return format!("'{}'", s.replace('\'', r"'\''"));
    }
    let mut out = String::with_capacity(bytes.len() + 3);
    out.push_str("$'");
    for &b in bytes {
        match b {
            b'\\' => out.push_str(r"\\"),
            // Never a literal `'`: see the doc comment.
            b'\'' => out.push_str(r"\x27"),
            b'\n' => out.push_str(r"\n"),
            b'\r' => out.push_str(r"\r"),
            b'\t' => out.push_str(r"\t"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn words(s: &str) -> Vec<String> {
        split(s.as_bytes())
            .unwrap()
            .into_iter()
            .map(|w| String::from_utf8(w).unwrap())
            .collect()
    }

    #[test]
    fn posix_quoting() {
        assert_eq!(words("a  'b c' \"d $e\""), ["a", "b c", "d $e"]);
        assert_eq!(words(r#"x"y"'z' '' """#), ["xyz", "", ""]);
        assert_eq!(words(r#""a\"b\\c\d""#), [r#"a"b\c\d"#]);
        assert_eq!(words(r"a\ b \'"), ["a b", "'"]);
        assert_eq!(words("a \\\n b \\\r\n c"), ["a", "b", "c"]);
        assert_eq!(words("# comment\na#b"), ["a#b"]);
        assert_eq!(words(r#"$"x""#), ["x"]);
    }

    #[test]
    fn ansi_c_quoting() {
        let w = split(br"$'a\nb\tc\x41\101\'\\\u00e9\cA\q\x'").unwrap();
        assert_eq!(w, vec![b"a\nb\tcAA'\\\xc3\xa9\x01\\q\\x".to_vec()]);
        let w = split(br"$'\x00\xff\0'").unwrap();
        assert_eq!(w, vec![vec![0, 0xff, 0]]);
        assert_eq!(words(r"pre$'\x41'post"), ["preApost"]);
    }

    #[test]
    fn unterminated_quotes() {
        assert_eq!(split(b"'a"), Err(ShellError::Unterminated("single")));
        assert_eq!(split(b"\"a"), Err(ShellError::Unterminated("double")));
        assert_eq!(split(b"$'a"), Err(ShellError::Unterminated("$'")));
        assert_eq!(split(b"$'a\\"), Err(ShellError::Unterminated("$'")));
    }

    #[test]
    fn cmd_dialect() {
        let s = "curl ^\"https://x/?a=1^&b=2^\" ^\r\n  -H ^\"a: b^\" ^\n  --data-raw ^\"^{^\\^\"k^\\^\":1^}^\"";
        assert!(is_cmd_style(s.as_bytes()));
        assert_eq!(
            words(s),
            [
                "curl",
                "https://x/?a=1&b=2",
                "-H",
                "a: b",
                "--data-raw",
                r#"{"k":1}"#
            ]
        );
        // `^` + newline + newline inside quotes is a literal newline.
        assert_eq!(words("x ^\"a^\n\nb^\""), ["x", "a\nb"]);
        assert_eq!(
            split_cmd(br#"a\\"b c" d\e"#),
            vec![br"a\b c".to_vec(), br"d\e".to_vec()]
        );
        assert!(is_cmd_style(b"curl ^\"https://x/^\""));
        assert!(!is_cmd_style(b"curl 'https://x/' -H 'a: ^\"b'"));
    }

    #[test]
    fn quote_round_trips() {
        for case in [
            &b"plain"[..],
            b"it's",
            b"",
            b"a\nb",
            b"\x00\xff\\'\"$`!",
            "é中".as_bytes(),
            b"\x7f",
        ] {
            let q = quote(case);
            assert_eq!(split(q.as_bytes()).unwrap(), vec![case.to_vec()], "{q}");
        }
    }
}
