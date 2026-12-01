//! Comparer core tests: kinds and ranges on small inputs, word tokens, the
//! limits, and proptests (no panics, spans in bounds, the hunks describe a
//! valid alignment of both sides).

use proptest::prelude::*;

use super::*;

fn words(a: &str, b: &str) -> Comparison {
    compare(a.as_bytes(), b.as_bytes(), Mode::Words).unwrap()
}

fn bytes(a: &[u8], b: &[u8]) -> Comparison {
    compare(a, b, Mode::Bytes).unwrap()
}

/// `(kind, left text, right text)` per hunk.
fn show(c: &Comparison, a: &str, b: &str) -> Vec<(ChangeKind, String, String)> {
    c.hunks
        .iter()
        .map(|h| {
            (
                h.kind,
                a[h.left.clone()].to_owned(),
                b[h.right.clone()].to_owned(),
            )
        })
        .collect()
}

/// The invariants every comparison must hold (see the module docs).
fn check(c: &Comparison, a: &[u8], b: &[u8]) {
    assert_eq!(c.left_len, a.len());
    assert_eq!(c.right_len, b.len());
    let (mut pa, mut pb) = (0usize, 0usize);
    for h in &c.hunks {
        assert!(h.left.start <= h.left.end && h.left.end <= a.len(), "{h:?}");
        assert!(
            h.right.start <= h.right.end && h.right.end <= b.len(),
            "{h:?}"
        );
        assert!(h.left.start >= pa && h.right.start >= pb, "ordered: {h:?}");
        // The stretch before the hunk is equal on both sides.
        assert_eq!(h.left.start - pa, h.right.start - pb, "{h:?}");
        assert_eq!(a[pa..h.left.start], b[pb..h.right.start], "{h:?}");
        let kind = match (h.left.is_empty(), h.right.is_empty()) {
            (false, false) => ChangeKind::Modified,
            (false, true) => ChangeKind::Removed,
            (true, false) => ChangeKind::Added,
            (true, true) => panic!("empty hunk {h:?}"),
        };
        assert_eq!(h.kind, kind);
        pa = h.left.end;
        pb = h.right.end;
    }
    assert_eq!(a.len() - pa, b.len() - pb, "tail lengths");
    assert_eq!(a[pa..], b[pb..], "tail");
    for side in [Side::Left, Side::Right] {
        let len = if side == Side::Left { a.len() } else { b.len() };
        for s in c.spans(side) {
            assert!(!s.range.is_empty() && s.range.end <= len, "{s:?}");
        }
    }
}

#[test]
fn identical_items_have_no_hunks() {
    for mode in [Mode::Words, Mode::Bytes] {
        let c = compare(b"GET / HTTP/1.1\r\n\r\n", b"GET / HTTP/1.1\r\n\r\n", mode).unwrap();
        assert!(c.is_identical());
        assert!(!c.coarse);
    }
    assert!(bytes(b"", b"").is_identical());
}

#[test]
fn a_changed_word_is_modified_whole() {
    let (a, b) = (
        "Set-Cookie: session=abc123; Path=/",
        "Set-Cookie: session=zz9; Path=/",
    );
    let c = words(a, b);
    check(&c, a.as_bytes(), b.as_bytes());
    assert_eq!(
        show(&c, a, b),
        [(ChangeKind::Modified, "abc123".into(), "zz9".into())]
    );
    assert_eq!(
        c.counts(),
        Counts {
            modified: 1,
            removed: 0,
            added: 0
        }
    );
}

#[test]
fn removed_and_added_words() {
    let (a, b) = ("alpha beta gamma", "alpha gamma delta");
    let c = words(a, b);
    check(&c, a.as_bytes(), b.as_bytes());
    assert_eq!(
        show(&c, a, b),
        [
            (ChangeKind::Removed, "beta ".into(), String::new()),
            (ChangeKind::Added, String::new(), " delta".into()),
        ]
    );
    // Removed: the right range marks where the bytes would go.
    assert_eq!(c.hunks[0].right, 6..6);
    assert_eq!(c.hunks[1].left, 16..16);
    assert_eq!(c.spans(Side::Left).len(), 1);
    assert_eq!(c.spans(Side::Right).len(), 1);
    assert_eq!(c.spans(Side::Right)[0].hunk, 1);
}

#[test]
fn byte_mode_finds_single_bytes() {
    let (a, b) = ("Content-Length: 1234", "Content-Length: 1284");
    let c = bytes(a.as_bytes(), b.as_bytes());
    check(&c, a.as_bytes(), b.as_bytes());
    assert_eq!(
        show(&c, a, b),
        [(ChangeKind::Modified, "3".into(), "8".into())]
    );
    // The same in word mode marks the whole number.
    assert_eq!(
        show(&words(a, b), a, b),
        [(ChangeKind::Modified, "1234".into(), "1284".into())]
    );
}

#[test]
fn one_side_empty() {
    let c = bytes(b"", b"abc");
    assert_eq!(
        c.hunks,
        [Hunk {
            kind: ChangeKind::Added,
            left: 0..0,
            right: 0..3
        }]
    );
    let c = words("abc def", "");
    assert_eq!(
        c.hunks,
        [Hunk {
            kind: ChangeKind::Removed,
            left: 0..7,
            right: 0..0
        }]
    );
}

#[test]
fn binary_and_non_utf8_bytes_are_fine() {
    let a = [0xff, 0x00, 0xc3, 0x28, b'a', 0x80];
    let b = [0xff, 0x01, 0xc3, 0x28, b'b', 0x80, 0x80];
    for mode in [Mode::Words, Mode::Bytes] {
        let c = compare(&a, &b, mode).unwrap();
        check(&c, &a, &b);
        assert!(!c.is_identical());
    }
}

#[test]
fn word_tokens_split_as_documented() {
    let text = b"GET /a_b?x=1  \tz\r\n\xc3\xa9t\xc3\xa9!\n";
    let toks: Vec<&[u8]> = word_tokens(text, usize::MAX)
        .unwrap()
        .into_iter()
        .map(|r| &text[r])
        .collect();
    assert_eq!(
        toks,
        [
            &b"GET"[..],
            b"/",
            b"a_b",
            b"?",
            b"x",
            b"=",
            b"1",
            b"z",
            "été".as_bytes(),
            b"!",
        ]
    );
    assert_eq!(word_tokens(b"a b c", 2), None, "3 tokens > 2");
    assert_eq!(word_tokens(b"  \r\n", 0), Some(Vec::new()));
}

#[test]
fn whitespace_changes_show_in_word_mode() {
    let (a, b) = ("a b\r\nc", "a  b\nc");
    let c = words(a, b);
    check(&c, a.as_bytes(), b.as_bytes());
    assert_eq!(
        show(&c, a, b),
        [
            (ChangeKind::Added, String::new(), " ".into()),
            (ChangeKind::Removed, "\r".into(), String::new()),
        ]
    );
}

#[test]
fn a_changed_phrase_is_one_hunk() {
    let (a, b) = ("<p>Hello dear world</p>", "<p>Goodbye cruel world</p>");
    let c = words(a, b);
    check(&c, a.as_bytes(), b.as_bytes());
    assert_eq!(
        show(&c, a, b),
        [(
            ChangeKind::Modified,
            "Hello dear".into(),
            "Goodbye cruel".into()
        )]
    );
}

#[test]
fn inputs_over_the_limit_are_refused() {
    let limits = Limits {
        max_input: 4,
        ..Limits::default()
    };
    let err = compare_with(b"12345", b"1", Mode::Bytes, &limits).unwrap_err();
    assert_eq!(
        err,
        CompareError::TooLarge {
            side: Side::Left,
            len: 5,
            max: 4
        }
    );
    assert_eq!(err.to_string(), "item 1 is 5 bytes; the limit is 4");
    let limits = Limits {
        max_tokens: 1,
        ..Limits::default()
    };
    let err = compare_with(b"a", b"a b", Mode::Words, &limits).unwrap_err();
    assert_eq!(
        err,
        CompareError::TooManyWords {
            side: Side::Right,
            max: 1
        }
    );
    // Bytes mode does not count words.
    assert!(compare_with(b"a", b"a b", Mode::Bytes, &limits).is_ok());
}

#[test]
fn an_exhausted_budget_degrades_to_coarse_but_valid_hunks() {
    let a: Vec<u8> = (0..4000u32).map(|i| (i * 7 % 13) as u8).collect();
    let b: Vec<u8> = (0..4000u32).map(|i| (i * 5 % 11) as u8).collect();
    let limits = Limits {
        max_work: 1_000,
        ..Limits::default()
    };
    let c = compare_with(&a, &b, Mode::Bytes, &limits).unwrap();
    assert!(c.coarse);
    check(&c, &a, &b);
    // With the default budget the same pair is diffed exactly.
    let full = compare(&a, &b, Mode::Bytes).unwrap();
    assert!(!full.coarse);
    check(&full, &a, &b);
    assert!(full.hunks.len() > c.hunks.len());
}

#[test]
fn too_many_hunks_fold_into_the_last() {
    let a = b"a1a2a3a4a5a6";
    let b = b"a9a8a7a6a5a4";
    let limits = Limits {
        max_hunks: 2,
        ..Limits::default()
    };
    let c = compare_with(a, b, Mode::Bytes, &limits).unwrap();
    assert_eq!(c.hunks.len(), 2);
    assert!(c.coarse);
    check(&c, a, b);
    assert_eq!(c.hunks[1].left.end, a.len());
}

/// A large, mostly equal pair (a 2 MiB response with a few edits) is
/// exact and quick: prefix and suffix stripping do most of the work.
#[test]
fn large_similar_inputs_are_exact() {
    let a: Vec<u8> = (0..2 * 1024 * 1024u32)
        .map(|i| b'a' + (i % 26) as u8)
        .collect();
    let mut b = a.clone();
    b[1000] = b'#';
    b[1_500_000] = b'#';
    b.insert(2_000_000, b'+');
    let started = crate::test_clock::Work::start();
    let c = compare(&a, &b, Mode::Bytes).unwrap();
    assert!(!c.coarse);
    assert_eq!(c.hunks.len(), 3);
    check(&c, &a, &b);
    let c = compare(&a, &b, Mode::Words).unwrap();
    check(&c, &a, &b);
    assert!(started.cpu() < std::time::Duration::from_secs(20));
}

/// Adversarial: two unrelated 1 MiB buffers. The budget bounds the work
/// (a smaller one here, so the unoptimised test build stays quick; the
/// cost is linear in it).
#[test]
fn unrelated_large_inputs_stay_bounded() {
    let a: Vec<u8> = (0..1024 * 1024u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let b: Vec<u8> = (0..1024 * 1024u32)
        .map(|i| (i.wrapping_mul(40_503) >> 8) as u8)
        .collect();
    let limits = Limits {
        max_work: 2_000_000,
        ..Limits::default()
    };
    let started = crate::test_clock::Work::start();
    let c = compare_with(&a, &b, Mode::Bytes, &limits).unwrap();
    check(&c, &a, &b);
    assert!(c.coarse);
    let c = compare_with(&a, &b, Mode::Words, &limits).unwrap();
    check(&c, &a, &b);
    assert!(
        started.cpu() < std::time::Duration::from_secs(30),
        "{:?}",
        started.cpu()
    );
}

/// Bytes from a small alphabet so the sides share a lot.
fn small_alphabet() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        prop::sample::select(vec![b'a', b'b', b' ', b'\n', b'\r', b'=', 0xc3, 0xa9, 0xff]),
        0..120,
    )
}

proptest! {
    #[test]
    fn any_bytes_give_a_valid_alignment(a in small_alphabet(), b in small_alphabet()) {
        for mode in [Mode::Words, Mode::Bytes] {
            let c = compare(&a, &b, mode).unwrap();
            check(&c, &a, &b);
            prop_assert_eq!(c.is_identical(), a == b);
            prop_assert!(!c.coarse);
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic(
        a in prop::collection::vec(any::<u8>(), 0..300),
        b in prop::collection::vec(any::<u8>(), 0..300),
    ) {
        for mode in [Mode::Words, Mode::Bytes] {
            let c = compare(&a, &b, mode).unwrap();
            check(&c, &a, &b);
        }
    }

    #[test]
    fn tiny_limits_still_give_valid_hunks(
        a in small_alphabet(),
        b in small_alphabet(),
        work in 0u64..200,
        hunks in 0usize..4,
    ) {
        let limits = Limits { max_work: work, max_hunks: hunks, ..Limits::default() };
        for mode in [Mode::Words, Mode::Bytes] {
            let c = compare_with(&a, &b, mode, &limits).unwrap();
            check(&c, &a, &b);
            prop_assert!(c.hunks.len() <= hunks.max(1));
        }
    }

    /// Bytes mode with a full budget is minimal: the changed bytes are an
    /// edit distance, so they never exceed the trivial script.
    #[test]
    fn byte_mode_is_no_worse_than_replace_all(a in small_alphabet(), b in small_alphabet()) {
        let c = compare(&a, &b, Mode::Bytes).unwrap();
        let changed: usize = c.hunks.iter().map(|h| h.left.len() + h.right.len()).sum();
        prop_assert!(changed <= a.len() + b.len());
    }
}

/// Length of the longest common subsequence (quadratic; small inputs only).
fn lcs(a: &[u8], b: &[u8]) -> usize {
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            dp[i + 1][j + 1] = if x == y {
                dp[i][j] + 1
            } else {
                dp[i][j + 1].max(dp[i + 1][j])
            };
        }
    }
    dp[a.len()][b.len()]
}

proptest! {
    /// H3 QA: with the full budget byte mode is exactly minimal: the
    /// changed bytes are the edit distance `n + m - 2·LCS`, never coarse.
    #[test]
    fn byte_mode_is_minimal(a in small_alphabet(), b in small_alphabet()) {
        let c = compare(&a, &b, Mode::Bytes).unwrap();
        let changed: usize = c.hunks.iter().map(|h| h.left.len() + h.right.len()).sum();
        prop_assert!(!c.coarse);
        prop_assert_eq!(changed, a.len() + b.len() - 2 * lcs(&a, &b));
    }
}

/// QA-94: a set cancellation flag stops tokenising, interning and the
/// diff with `Cancelled`; an unset one changes nothing.
#[test]
fn a_cancelled_comparison_stops() {
    use std::sync::atomic::AtomicBool;
    let a: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let b: Vec<u8> = (0..200_000u32).map(|i| (i * 13 % 241) as u8).collect();
    let limits = Limits::default();
    let stop = AtomicBool::new(true);
    for mode in [Mode::Words, Mode::Bytes] {
        assert_eq!(
            compare_cancellable(&a, &b, mode, &limits, &stop),
            Err(CompareError::Cancelled),
            "{mode:?}"
        );
    }
    let go = AtomicBool::new(false);
    for (x, y) in [(&b"a b c"[..], &b"a x c"[..]), (&a[..1000], &b[..1000])] {
        for mode in [Mode::Words, Mode::Bytes] {
            assert_eq!(
                compare_cancellable(x, y, mode, &limits, &go),
                compare_with(x, y, mode, &limits)
            );
        }
    }
    // The diff itself: a set flag spends the budget at the first
    // checkpoint (coarse, cancelled) and touches no element.
    let d = myers::diff_cancellable(&a, &b, u64::MAX, Some(&stop));
    assert!(d.cancelled && d.coarse);
    let d = myers::diff_cancellable(&a[..1000], &b[..1000], MAX_WORK, Some(&go));
    assert!(!d.cancelled);
    assert_eq!(CompareError::Cancelled.to_string(), "cancelled");
}
