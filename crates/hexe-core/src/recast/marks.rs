//! Change marks (Q3, `docs/ux/recast.md` §A.5): which lines of a Recast
//! request differ from the bytes the tab was created from
//! ([`RecastTab::original`](super::RecastTab::original)).
//!
//! A line diff over `\n`-separated lines (each line keeps its `\r`, so a
//! CRLF → LF change is a change), computed with the Comparer's budgeted
//! Myers diff so an inserted or deleted line marks only itself, never every
//! line after it. Pure and read-only: the bytes are never touched. Bounded:
//! inputs over [`MAX_MARK_BYTES`] or [`MAX_MARK_LINES`] give no marks
//! (`None`), and the diff's work budget caps adversarial inputs (a coarse
//! result over-marks, never under-marks).

use std::ops::Range;

/// Largest buffer (either side) change marks are computed for.
pub const MAX_MARK_BYTES: usize = 4 * 1024 * 1024;
/// Most lines (either side) change marks are computed for.
pub const MAX_MARK_LINES: usize = 100_000;
/// Work budget of the line diff.
const MAX_WORK: u64 = 2_000_000;

/// The `\n`-separated lines of `bytes` as byte ranges (the last line may be
/// empty, as the editor counts it).
fn lines(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..bytes.len());
    out
}

/// The 0-based line numbers of `current` that differ from `original`
/// (changed or inserted lines), ascending. `None` when either side is over
/// the bounds (no marks are drawn then). Equal buffers give an empty list.
pub fn changed_lines(original: &[u8], current: &[u8]) -> Option<Vec<usize>> {
    if original.len() > MAX_MARK_BYTES || current.len() > MAX_MARK_BYTES {
        return None;
    }
    if original == current {
        return Some(Vec::new());
    }
    let a = lines(original);
    let b = lines(current);
    if a.len() > MAX_MARK_LINES || b.len() > MAX_MARK_LINES {
        return None;
    }
    let a: Vec<&[u8]> = a.iter().filter_map(|r| original.get(r.clone())).collect();
    let b: Vec<&[u8]> = b.iter().filter_map(|r| current.get(r.clone())).collect();
    let diff = crate::compare::myers::diff_cancellable(&a, &b, MAX_WORK, None);
    let mut out = Vec::new();
    for (_, br) in diff.changes {
        out.extend(br);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQ: &[u8] = b"GET /a HTTP/1.1\r\nHost: h\r\nAccept: */*\r\n\r\n";

    #[test]
    fn equal_bytes_mark_nothing() {
        assert_eq!(changed_lines(REQ, REQ), Some(vec![]));
    }

    #[test]
    fn an_edited_line_is_marked_alone() {
        let edited = b"GET /b HTTP/1.1\r\nHost: h\r\nAccept: */*\r\n\r\n";
        assert_eq!(changed_lines(REQ, edited), Some(vec![0]));
    }

    #[test]
    fn an_inserted_line_marks_only_itself() {
        let edited = b"GET /a HTTP/1.1\r\nHost: h\r\nX-New: 1\r\nAccept: */*\r\n\r\n";
        assert_eq!(changed_lines(REQ, edited), Some(vec![2]));
    }

    #[test]
    fn a_deleted_line_marks_nothing_after_it() {
        let edited = b"GET /a HTTP/1.1\r\nAccept: */*\r\n\r\n";
        assert_eq!(changed_lines(REQ, edited), Some(vec![]));
    }

    #[test]
    fn crlf_to_lf_is_a_change_and_lf_only_works() {
        let lf = b"GET /a HTTP/1.1\nHost: h\nAccept: */*\n\n";
        assert_eq!(changed_lines(REQ, lf), Some(vec![0, 1, 2, 3]));
        let lf2 = b"GET /a HTTP/1.1\nHost: x\nAccept: */*\n\n";
        assert_eq!(changed_lines(lf, lf2), Some(vec![1]));
    }

    #[test]
    fn non_utf8_bytes_are_compared_as_bytes() {
        let a = b"POST / HTTP/1.1\r\n\r\n\xff\xfe\x00body";
        let b = b"POST / HTTP/1.1\r\n\r\n\xff\xfd\x00body";
        assert_eq!(changed_lines(a, b), Some(vec![2]));
    }

    #[test]
    fn a_huge_buffer_is_bounded() {
        let big = vec![b'a'; 10 * 1024 * 1024];
        let started = std::time::Instant::now();
        assert_eq!(changed_lines(&big, b"x"), None);
        let many = "x\n".repeat(MAX_MARK_LINES + 1);
        assert_eq!(changed_lines(many.as_bytes(), b"y"), None);
        // Under the caps but adversarial (every line differs): the budget
        // keeps it quick and nothing is under-marked.
        let a: String = (0..50_000).map(|i| format!("a{i}\n")).collect();
        let b: String = (0..50_000).map(|i| format!("b{i}\n")).collect();
        let marks = changed_lines(a.as_bytes(), b.as_bytes()).unwrap_or_default();
        assert_eq!(marks.len(), 50_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
