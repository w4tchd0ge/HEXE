//! `csv-formula-cell` (SR8 record
//! `docs/design/scanner/checks/csv-formula-cell.md`; low · tentative, key
//! host + path): a CSV download with a cell a spreadsheet would evaluate.
//! If such a cell can come from user input, the export is open to formula
//! injection; whether it can is for the tester to find out, hence tentative.
//!
//! Starting with `=`, `+`, `-` or `@` is not enough: negative numbers,
//! phone numbers, handles, dashes and the `="00123"` idiom that keeps
//! leading zeros are ordinary data. A cell counts when a function call, an
//! operator or a cell reference follows. The cell is not quoted.

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The most bytes of one cell that are looked at.
const MAX_CELL: usize = 512;

/// How much of the body is looked at to tell text from binary.
const SNIFF: usize = 8 * 1024;

/// The check.
pub(super) fn check() -> Native {
    Native::new("csv-formula-cell", "Formula in a CSV export", judge)
}

/// True for a CSV (or TSV) download, by media type or, where that says
/// nothing (a generic download type), by the extension of its file name.
fn is_csv(resp: &HttpMessage) -> bool {
    match util::media_type(resp).as_deref() {
        Some(
            "text/csv"
            | "application/csv"
            | "text/x-csv"
            | "application/x-csv"
            | "text/comma-separated-values"
            | "text/tab-separated-values",
        ) => true,
        None
        | Some(
            "text/plain"
            | "application/octet-stream"
            | "binary/octet-stream"
            | "application/download"
            | "application/force-download"
            | "application/vnd.ms-excel",
        ) => util::first(resp, "content-disposition").is_some_and(|h| names_csv(h.value)),
        _ => false,
    }
}

/// True when a `Content-Disposition` names a file that ends in `.csv`.
fn names_csv(value: &[u8]) -> bool {
    value.split(|b| *b == b';').any(|param| {
        let Some(eq) = param.iter().position(|b| *b == b'=') else {
            return false;
        };
        let name = param[..eq].trim_ascii();
        let file = unquoted(param[eq + 1..].trim_ascii());
        (name.eq_ignore_ascii_case(b"filename") || name.eq_ignore_ascii_case(b"filename*"))
            && file.len() > 4
            && file[file.len() - 4..].eq_ignore_ascii_case(b".csv")
    })
}

/// True when `b` holds a control character no text file has.
fn is_binary(b: &[u8]) -> bool {
    b.iter()
        .any(|c| matches!(c, 0..=8 | 0x0E..=0x19 | 0x1C..=0x1F))
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response.filter(|r| is_csv(r)) else {
        return Vec::new();
    };
    let (body, base) = util::body(resp);
    // An error page behind a CSV content type is not an export.
    // Nor is an archive or a workbook that carries the type or name of one.
    if body.trim_ascii_start().starts_with(b"<") || is_binary(&body[..body.len().min(SNIFF)]) {
        return Vec::new();
    }
    let Some((start, end)) = formula_cell(body) else {
        return Vec::new();
    };
    vec![
        PassiveHit::new("Formula in a CSV export", Severity::Low, 0.45)
            .detail(
                "A cell of this CSV download starts a spreadsheet formula. If the cell can hold text another user entered, opening the file evaluates that text. Check where the column comes from. The cell is not quoted here.",
            )
            .span(FindingSide::Response, Span::new(base + start, base + end))
            .per_path(),
    ]
}

/// The first cell of `body` that reads as a formula. One pass; quoted cells
/// (RFC 4180, doubled quotes inside) may span lines.
fn formula_cell(body: &[u8]) -> Option<(usize, usize)> {
    let mut i = if body.starts_with(b"\xEF\xBB\xBF") {
        3
    } else {
        0
    };
    let line = &body[i..];
    let line = &line[..memchr::memchr(b'\n', line).unwrap_or(line.len())];
    let count = |d: u8| line.iter().filter(|b| **b == d).count();
    // The first line's most frequent candidate; a comma on a tie.
    let mut delimiter = b',';
    for other in *b"\t;" {
        if count(other) > count(delimiter) {
            delimiter = other;
        }
    }
    while i < body.len() {
        let quoted = body[i] == b'"';
        let start = i + usize::from(quoted);
        let mut end = start;
        if quoted {
            loop {
                match memchr::memchr(b'"', &body[end..]) {
                    None => {
                        end = body.len();
                        break;
                    }
                    Some(q) if body.get(end + q + 1) == Some(&b'"') => end += q + 2,
                    Some(q) => {
                        end += q;
                        break;
                    }
                }
            }
        } else {
            end +=
                memchr::memchr3(delimiter, b'\n', b'\r', &body[end..]).unwrap_or(body.len() - end);
        }
        let cell = &body[start..end.min(start + MAX_CELL)];
        if is_formula(cell) {
            return Some((start, start + cell.len()));
        }
        // On to the next cell: past whatever follows a closing quote.
        i = end
            + memchr::memchr2(delimiter, b'\n', &body[end..]).map_or(body.len() - end, |d| d + 1);
    }
    None
}

/// True when a spreadsheet would evaluate `cell` as more than a constant.
fn is_formula(cell: &[u8]) -> bool {
    // OWASP lists a leading tab and carriage return too: they are skipped by
    // spreadsheets, so the character after them decides.
    if is_binary(cell) {
        return false;
    }
    let cell = cell.trim_ascii_start();
    let Some((lead, rest)) = cell.split_first() else {
        return false;
    };
    match lead {
        b'=' => {
            let rest = rest.trim_ascii_start();
            let Some(first) = rest.first() else {
                return false;
            };
            if *first == b'"' {
                // `="00123"`: a constant written so that it stays text (its
                // quotes are doubled inside a quoted cell).
                return unquoted(rest.trim_ascii_end()).contains(&b'"');
            }
            (first.is_ascii_alphanumeric() || matches!(first, b'(' | b'+' | b'-' | b'@' | b'$'))
                && (rest
                    .iter()
                    .skip(1)
                    .any(|b| matches!(b, b'(' | b'|' | b'!' | b'+' | b'*' | b'/' | b'&' | b'^'))
                    || is_reference(rest))
        }
        // These start a formula too, but far more often a number, a phone
        // number, a handle or a bullet: a call of a known function, a
        // calculation with cell references or an external reference counts.
        b'+' | b'-' => is_call(rest) || is_calculation(rest) || is_external(rest),
        b'@' => is_call(rest),
        _ => false,
    }
}

/// `A1`, `$B$12`: a cell reference and nothing else.
fn is_reference(s: &[u8]) -> bool {
    let s = s.trim_ascii_end();
    let letters = s
        .iter()
        .take_while(|b| b.is_ascii_uppercase() || **b == b'$')
        .count();
    let digits = &s[letters..];
    (1..=5).contains(&letters)
        && (1..=7).contains(&digits.len())
        && digits.iter().all(u8::is_ascii_digit)
}

/// Functions whose call after `+`, `-` or `@` is a formula and not a word
/// with a remark in brackets: the everyday ones and those that reach outside
/// the sheet.
const FUNCTIONS: &[&[u8]] = &[
    b"ABS",
    b"AVERAGE",
    b"CALL",
    b"CELL",
    b"CHAR",
    b"CONCAT",
    b"CONCATENATE",
    b"COUNT",
    b"COUNTA",
    b"COUNTIF",
    b"HLOOKUP",
    b"HYPERLINK",
    b"IF",
    b"IFERROR",
    b"IMAGE",
    b"IMPORTDATA",
    b"IMPORTFEED",
    b"IMPORTHTML",
    b"IMPORTRANGE",
    b"IMPORTXML",
    b"INDEX",
    b"INDIRECT",
    b"INFO",
    b"MATCH",
    b"MAX",
    b"MIN",
    b"NOW",
    b"PRODUCT",
    b"RAND",
    b"ROUND",
    b"RTD",
    b"SUBTOTAL",
    b"SUM",
    b"SUMIF",
    b"SUMPRODUCT",
    b"TEXT",
    b"TODAY",
    b"VLOOKUP",
    b"WEBSERVICE",
];

/// A call of one of [`FUNCTIONS`], in either case, with its closing bracket.
fn is_call(s: &[u8]) -> bool {
    let n = s.iter().take_while(|b| b.is_ascii_alphanumeric()).count();
    s.get(n) == Some(&b'(')
        && s[n..].contains(&b')')
        && FUNCTIONS.iter().any(|f| s[..n].eq_ignore_ascii_case(f))
}

/// Cell references and numbers joined by operators, at least one of each
/// kind that matters: a reference and an operator (`A1+B1`, not `A1` or
/// `49-30-123`).
fn is_calculation(s: &[u8]) -> bool {
    let operator = |b: &u8| matches!(b, b'+' | b'-' | b'*' | b'/' | b'^');
    if !s.iter().any(operator) {
        return false;
    }
    let mut reference = false;
    s.split(operator).all(|term| {
        let term = term.trim_ascii();
        let is_ref = is_reference(term);
        reference |= is_ref;
        is_ref || (!term.is_empty() && term.iter().all(|b| b.is_ascii_digit() || *b == b'.'))
    }) && reference
}

/// `name|topic!item`: a reference to another program.
fn is_external(s: &[u8]) -> bool {
    let n = s.iter().take_while(|b| b.is_ascii_alphanumeric()).count();
    n > 0 && s.get(n) == Some(&b'|') && s[n..].contains(&b'!')
}

/// `s` without the quotes at both ends.
fn unquoted(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|b| *b != b'"').unwrap_or(s.len());
    let end = s.iter().rposition(|b| *b != b'"').map_or(start, |i| i + 1);
    &s[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_are_told_from_data() {
        for f in [
            &b"=SUM(A1:A3)"[..],
            b"=A1+B1",
            b"=B7",
            b"= 1+1",
            b"\t=SUM(A1)",
            b"@SUM(A1:A3)",
            b"-SUM(A1:A3)",
            b"+A1+B1",
            b"-$B$2*1.19",
            b"+app|'topic'!A1",
            b"=\"a\"&B1&\"c\"",
        ] {
            assert!(is_formula(f), "{}", String::from_utf8_lossy(f));
        }
        for d in [
            &b"-12.50"[..],
            b"+49 30 1234567",
            b"+1 (555) 010-0000",
            b"-",
            b"--",
            b"- see note (page 2)",
            b"@handle",
            b"=",
            b"=====",
            b"=> next",
            b"=\"00123\"",
            b"=\"\"00123\"\"",
            b"'=SUM(A1)",
            b"a=b(c)",
            b"-5(2)",
            b"-EBITDA(adj.)",
            b"-VAT(19%)",
            b"-A1",
            b"+49-30-1234567",
            b"-10/12",
            b"-n/a",
            b"=\x01(",
            b"",
        ] {
            assert!(!is_formula(d), "{}", String::from_utf8_lossy(d));
        }
    }

    #[test]
    fn cells_follow_the_quoting_rules() {
        let at = |s: &str| formula_cell(s.as_bytes()).map(|(a, b)| s[a..b].to_owned());
        assert_eq!(at("a,b\n1,=B1+C1\n").as_deref(), Some("=B1+C1"));
        assert_eq!(at("a;b\r\n1;\"=B1+C1\"\r\n").as_deref(), Some("=B1+C1"));
        // Inside a quoted cell nothing starts a new one.
        assert_eq!(at("a,b\n\"x,=B1+C1\n=B1\",2\n"), None);
        assert_eq!(at("a,b\n\"say \"\"hi\"\",=B1\",2\n"), None);
        // A semicolon in a comma file is text.
        assert_eq!(at("a,b,c\nx;=B1+C1,2,3\n"), None);
        assert_eq!(at("\u{feff}=B1+C1,2\n").as_deref(), Some("=B1+C1"));
    }

    /// SR8 review: the extension counts, not `.csv` somewhere in the name.
    #[test]
    fn only_a_csv_file_name_counts() {
        for v in [
            &b"attachment; filename=\"orders.csv\""[..],
            b"attachment; FileName=orders.CSV",
            b"attachment; filename*=UTF-8''orders.csv",
        ] {
            assert!(names_csv(v), "{}", String::from_utf8_lossy(v));
        }
        for v in [
            &b"attachment; filename=\"orders.csv.zip\""[..],
            b"attachment; filename=orders.csv.gz",
            b"attachment; filename=.csv",
            b"inline",
        ] {
            assert!(!names_csv(v), "{}", String::from_utf8_lossy(v));
        }
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_csv_is_read_safely(body in "([=+@\\-\",;\t\r\n(A1]|\\PC){0,120}") {
            if let Some((a, b)) = formula_cell(body.as_bytes()) {
                proptest::prop_assert!(a < b && b <= body.len());
            }
        }
    }
}
