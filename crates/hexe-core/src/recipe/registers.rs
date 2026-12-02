//! Register references in step arguments: `$R0` … `$R99`
//! (docs/design/transmutations-engine.md §5.1 rows 9–13).
//!
//! A reference is `$R` followed by one or two digits. Preceded by an odd
//! number of backslashes it is escaped: one backslash is removed and the
//! token stays as text. Preceded by an even number, the backslashes stay as
//! they are and the register's value follows. Substitution is textual, on
//! the argument as written, before the argument's own format is decoded.

use std::sync::Arc;

/// One register at run time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum Slot {
    /// Its `register` step has not run (it was jumped over).
    #[default]
    Unset,
    /// Its step ran, found no match and was told to leave references as
    /// written (`if_unmatched = "leave"`).
    Left,
    /// Its value.
    Set(Arc<[u8]>),
}

/// The run-time register table: index = register number.
pub(super) type Registers = Vec<Slot>;

/// Why a reference could not be resolved when its step ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unresolved {
    /// The register holds bytes that are not UTF-8, so it cannot enter text.
    NotText(usize),
    /// The register's step never ran.
    NeverSet(usize),
}

/// Most registers in scope at one step (`$R0` … `$R99`).
pub(super) const MAX_REGISTERS: usize = 100;
/// Largest register value, in bytes.
pub(super) const MAX_REGISTER_BYTES: usize = 64 * 1024;

/// One `$R<n>` token found in a text.
struct Token {
    /// Byte offset of the first backslash before the `$` (or of the `$`).
    start: usize,
    /// Backslashes directly before the `$`.
    slashes: usize,
    /// Byte offset just after the digits.
    end: usize,
    /// The register number.
    number: usize,
}

/// Every reference in `text`, left to right.
fn tokens(text: &str) -> Vec<Token> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let is_ref = b.get(i) == Some(&b'$')
            && b.get(i + 1) == Some(&b'R')
            && b.get(i + 2).is_some_and(u8::is_ascii_digit);
        if !is_ref {
            i += 1;
            continue;
        }
        let mut end = i + 3;
        if b.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        let number = b
            .get(i + 2..end)
            .unwrap_or_default()
            .iter()
            .fold(0usize, |n, d| n * 10 + usize::from(d - b'0'));
        let floor = out.last().map_or(0, |t: &Token| t.end);
        let slashes = b
            .get(floor..i)
            .unwrap_or_default()
            .iter()
            .rev()
            .take_while(|c| **c == b'\\')
            .count();
        out.push(Token {
            start: i - slashes,
            slashes,
            end,
            number,
        });
        i = end;
    }
    out
}

/// Whether `text` holds any reference (live or escaped) given `in_scope`
/// registers at this step. An unescaped reference to a register that is not
/// in scope is an error carrying its number: a typo is caught at build
/// time instead of being sent as a payload.
pub(super) fn scan(text: &str, in_scope: usize) -> Result<bool, usize> {
    let found = tokens(text);
    for t in &found {
        if t.slashes % 2 == 0 && t.number >= in_scope {
            return Err(t.number);
        }
    }
    Ok(!found.is_empty())
}

/// `text` with every live reference replaced by its register's value and
/// every escaped one unescaped. A reference stays as written only when its
/// `register` step ran and was told to leave it ([`Slot::Left`]); one whose
/// step never ran is an error, as is a value that is not UTF-8.
pub(super) fn substitute(text: &str, registers: &Registers) -> Result<String, Unresolved> {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for t in tokens(text) {
        out.push_str(text.get(copied..t.start).unwrap_or_default());
        let token = text.get(t.start + t.slashes..t.end).unwrap_or_default();
        let slashes = text.get(t.start..t.start + t.slashes).unwrap_or_default();
        if t.slashes % 2 == 1 {
            // Escaped: drop one backslash, keep the token as text.
            out.push_str(slashes.get(1..).unwrap_or_default());
            out.push_str(token);
        } else {
            out.push_str(slashes);
            match registers.get(t.number) {
                Some(Slot::Set(value)) => out.push_str(
                    std::str::from_utf8(value).map_err(|_| Unresolved::NotText(t.number))?,
                ),
                Some(Slot::Left) => out.push_str(token),
                Some(Slot::Unset) | None => return Err(Unresolved::NeverSet(t.number)),
            }
        }
        copied = t.end;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs(values: &[Option<&str>]) -> Registers {
        values
            .iter()
            .map(|v| v.map_or(Slot::Left, |s| Slot::Set(Arc::from(s.as_bytes()))))
            .collect()
    }

    #[test]
    fn a_reference_is_dollar_r_and_one_or_two_digits() {
        let r = regs(&[Some("zero"), Some("one")]);
        assert_eq!(substitute("a$R0b$R1c", &r), Ok("azerobonec".into()));
        // Two digits at most: `$R012` is register 1 followed by `2`.
        assert_eq!(substitute("$R012", &r), Ok("one2".into()));
        // Not references.
        for text in ["$R", "$Rx", "$r0", "R0", "$ R0", "$"] {
            assert_eq!(substitute(text, &r), Ok(text.into()));
            assert_eq!(scan(text, 2), Ok(false));
        }
    }

    #[test]
    fn an_odd_number_of_backslashes_escapes_and_loses_one() {
        let r = regs(&[Some("v")]);
        assert_eq!(substitute("\\$R0", &r), Ok("$R0".into()));
        assert_eq!(substitute("\\\\\\$R0", &r), Ok("\\\\$R0".into()));
    }

    #[test]
    fn an_even_number_of_backslashes_stays_and_the_value_follows() {
        let r = regs(&[Some("v")]);
        assert_eq!(substitute("\\\\$R0", &r), Ok("\\\\v".into()));
        assert_eq!(substitute("x\\\\\\\\$R0", &r), Ok("x\\\\\\\\v".into()));
        // Backslashes that belong to an earlier token are not counted twice.
        assert_eq!(substitute("$R0\\$R0", &r), Ok("v$R0".into()));
    }

    #[test]
    fn a_register_left_unmatched_stays_as_written_and_one_never_set_is_an_error() {
        let r = regs(&[None, Some("one")]);
        assert_eq!(substitute("$R0-$R1", &r), Ok("$R0-one".into()));
        // Its step never ran (jumped over), or the number is past the table.
        assert_eq!(substitute("$R1-$R7", &r), Err(Unresolved::NeverSet(7)));
        let unset: Registers = vec![Slot::Unset];
        assert_eq!(substitute("$R0", &unset), Err(Unresolved::NeverSet(0)));
        // Escaped, it is text whatever the table holds.
        assert_eq!(substitute("\\$R0", &unset), Ok("$R0".into()));
    }

    #[test]
    fn a_value_that_is_not_utf8_is_refused_by_number() {
        let r: Registers = vec![Slot::Set(Arc::from(&[0xffu8][..]))];
        assert_eq!(substitute("k=$R0", &r), Err(Unresolved::NotText(0)));
    }

    #[test]
    fn scan_refuses_an_unescaped_reference_out_of_scope() {
        assert_eq!(scan("$R0 $R1", 2), Ok(true));
        assert_eq!(scan("$R5", 2), Err(5));
        assert_eq!(scan("\\$R5", 2), Ok(true), "escaped: text, any number");
        assert_eq!(scan("plain", 2), Ok(false));
    }
}
